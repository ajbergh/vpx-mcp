use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::Semaphore,
    time::timeout,
};

const OUTPUT_LIMIT: usize = 512 * 1024;
const TIMEOUT_SECS: u64 = 120;
const SLOT_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
pub enum Operation {
    Version,
    Info,
    GameData,
    GameItems,
    Images,
    Sounds,
    Materials,
    Collections,
    RomName,
    Contents,
    Verify,
    Audit,
    Compare,
    OptimizePreview,
    Extract,
    Assemble,
}

impl Operation {
    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Version => &["--version"],
            Self::Info => &["info", "show"],
            Self::GameData => &["gamedata", "show"],
            Self::GameItems => &["gameitems", "list"],
            Self::Images => &["images", "list"],
            Self::Sounds => &["sounds", "list"],
            Self::Materials => &["materials", "list"],
            Self::Collections => &["collections", "list"],
            Self::RomName => &["romname", "--json"],
            Self::Contents => &["ls"],
            Self::Verify => &["verify", "--json"],
            Self::Audit => &["audit"],
            Self::Compare => &["table", "diff"],
            Self::OptimizePreview => &["optimize", "--dry-run"],
            Self::Extract => &["extract", "--output-dir"],
            Self::Assemble => &["assemble"],
        }
    }

    fn expected_paths(self) -> usize {
        match self {
            Self::Version => 0,
            Self::Compare | Self::Extract | Self::Assemble => 2,
            _ => 1,
        }
    }

    fn cli_args(self, paths: &[PathBuf]) -> Vec<OsString> {
        match self {
            Self::Extract => vec![
                "extract".into(),
                "--output-dir".into(),
                paths[0].as_os_str().to_os_string(),
                paths[1].as_os_str().to_os_string(),
            ],
            Self::Assemble => vec![
                "assemble".into(),
                paths[0].as_os_str().to_os_string(),
                paths[1].as_os_str().to_os_string(),
            ],
            _ => {
                let mut args: Vec<OsString> = self.args().iter().map(OsString::from).collect();
                args.extend(paths.iter().map(|path| path.as_os_str().to_os_string()));
                args
            }
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CommandReport {
    pub command: String,
    pub exit_code: Option<i32>,
    /// True only when the subprocess exited with code 0; not a gameplay guarantee.
    pub exit_success: bool,
    /// Interprets expected diagnostic exits without claiming that every code 1 is a finding.
    pub status: String,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    /// Parsed JSON when stdout is a complete valid JSON document; otherwise null.
    pub json: Option<Value>,
}

#[derive(Clone)]
pub struct Backend {
    exe: PathBuf,
    slots: Arc<Semaphore>,
}

impl Backend {
    pub fn executable(&self) -> &Path {
        &self.exe
    }

    pub fn new() -> Result<Self> {
        let exe = dunce::canonicalize(std::env::current_exe()?)
            .context("Cannot resolve the embedded VPXTool executable")?;
        Ok(Self {
            exe,
            slots: Arc::new(Semaphore::new(2)),
        })
    }

    pub async fn run(&self, operation: Operation, paths: &[PathBuf]) -> Result<CommandReport> {
        if paths.len() != operation.expected_paths() {
            bail!("Internal operation argument mismatch");
        }
        let _permit = match timeout(SLOT_WAIT, self.slots.acquire()).await {
            Ok(Ok(permit)) => permit,
            Ok(Err(_)) => bail!("Embedded VPXTool slots are unavailable"),
            Err(_) => bail!(
                "Server busy after waiting {}s for an active operation to finish; retry",
                SLOT_WAIT.as_secs()
            ),
        };
        let mut cmd = Command::new(&self.exe);
        cmd.arg("--internal-vpxtool")
            .args(operation.cli_args(paths))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1")
            .env("CLICOLOR", "0")
            .env("RUST_LOG", "warn")
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .context("Failed to start the embedded VPXTool backend")?;
        let stdout = child.stdout.take().context("Missing stdout pipe")?;
        let stderr = child.stderr.take().context("Missing stderr pipe")?;
        let (exit, (out, out_cut), (err, err_cut)) =
            timeout(Duration::from_secs(TIMEOUT_SECS), async move {
                tokio::try_join!(child.wait(), read_bounded(stdout), read_bounded(stderr))
            })
            .await
            .context("embedded VPXTool timed out")??;
        let exit_code = exit.code();
        let truncated = out_cut || err_cut;
        let json = if !out_cut {
            serde_json::from_slice(&out).ok()
        } else {
            None
        };
        // `verify` reports findings with exit 3 (and an unreadable table with
        // 4); `audit` and `compare` still use 1 for a report with findings.
        let status = if exit.success() {
            "completed"
        } else if matches!(exit_code, Some(1) | Some(3))
            && matches!(
                operation,
                Operation::Audit | Operation::Compare | Operation::Verify
            )
        {
            "diagnostic_nonzero_review_output"
        } else {
            "command_failed"
        };
        Ok(CommandReport {
            command: operation.args().join(" "),
            exit_code,
            exit_success: exit.success(),
            status: status.into(),
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            truncated,
            json,
        })
    }
}

async fn read_bounded(mut input: impl AsyncRead + Unpin) -> std::io::Result<(Vec<u8>, bool)> {
    let mut result = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = input.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        let retain = n.min(OUTPUT_LIMIT.saturating_sub(result.len()));
        result.extend_from_slice(&chunk[..retain]);
        truncated |= retain < n;
    }
    Ok((result, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_always_passes_dry_run() {
        assert_eq!(
            Operation::OptimizePreview.args(),
            &["optimize", "--dry-run"]
        );
        assert_eq!(Operation::Compare.expected_paths(), 2);
    }

    #[test]
    fn project_operations_use_fixed_argument_order() {
        let output = PathBuf::from("staging");
        let source = PathBuf::from("source.vpx");
        assert_eq!(
            Operation::Extract.cli_args(&[output.clone(), source.clone()]),
            ["extract", "--output-dir", "staging", "source.vpx"].map(OsString::from),
        );
        assert_eq!(
            Operation::Assemble.cli_args(&[PathBuf::from("src"), PathBuf::from("out.vpx")]),
            ["assemble", "src", "out.vpx"].map(OsString::from),
        );
    }

    #[test]
    fn index_timestamp_preserves_existing_format() {
        // Use values that also fit Windows SystemTime's 100 ns resolution.
        for (value, expected) in [
            ("1970-01-01T00:00:00+00:00", "1970-01-01T00:00:00+00:00"),
            (
                "1970-01-01T00:00:00.120+00:00",
                "1970-01-01T00:00:00.120+00:00",
            ),
            (
                "1970-01-01T00:00:00.012340+00:00",
                "1970-01-01T00:00:00.012340+00:00",
            ),
            (
                "1969-12-31T19:00:00.123456700-05:00",
                "1970-01-01T00:00:00.123456700+00:00",
            ),
            (
                "1969-12-31T23:59:59.120+00:00",
                "1969-12-31T23:59:59.120+00:00",
            ),
        ] {
            let timestamp: vpxtool::indexer::IsoSystemTime =
                serde_json::from_value(serde_json::json!(value)).unwrap();
            assert_eq!(
                serde_json::to_value(timestamp).unwrap(),
                serde_json::json!(expected)
            );
        }
    }

    #[tokio::test]
    async fn bounds_output() -> Result<()> {
        let bytes = vec![b'x'; OUTPUT_LIMIT + 99];
        let (captured, truncated) = read_bounded(bytes.as_slice()).await?;
        assert_eq!(captured.len(), OUTPUT_LIMIT);
        assert!(truncated);
        Ok(())
    }
}
