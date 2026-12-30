use std::fs::metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

mod atomicwrite;
mod backglass;
pub mod capture;
pub mod fixprint;
mod frontend;
mod hash;
pub mod patcher;
pub mod playlog;
mod term_progress;

pub mod config;

pub mod controller;
pub mod expanded_warnings;
pub mod gamedata_resilience;
pub mod indexer;
pub mod menu;
pub mod optimize;
pub mod script_sidecar;

pub mod cli;
pub mod scores;
pub mod streams;
pub mod vpinball_config;
pub mod vpxz;

/// Human-readable description of how a child process ended, naming the signal
/// when it was killed (e.g. a segfault) rather than exiting with a code. On Unix
/// a signal death has no exit code (`ExitStatus::code()` is `None`), which is why
/// an unhandled crash otherwise shows up as an "unknown" exit.
pub(crate) fn describe_exit(status: ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("exited with code {code}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            let name = match signal {
                2 => " (SIGINT)",
                4 => " (SIGILL)",
                6 => " (SIGABRT)",
                8 => " (SIGFPE)",
                9 => " (SIGKILL)",
                11 => " (SIGSEGV, crash)",
                15 => " (SIGTERM)",
                _ => "",
            };
            return format!("was killed by signal {signal}{name}");
        }
    }
    "exited with an unknown status".to_string()
}

/// Whether the process was terminated by a signal (e.g. crashed) rather than
/// exiting on its own. Always `false` on non-Unix platforms.
pub(crate) fn was_killed_by_signal(status: ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().is_some()
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        false
    }
}

pub fn strip_cr_lf(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

fn path_exists(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let original = path.as_ref();
    // One shared table-path rule: a relative path resolves against
    // VPX_TABLES_ROOT when that variable is set, otherwise the current
    // directory. Absolute paths are used as given.
    let resolved;
    let path = if original.is_relative()
        && let Some(root) = std::env::var_os("VPX_TABLES_ROOT").filter(|value| !value.is_empty())
    {
        resolved = PathBuf::from(root).join(original);
        resolved.as_path()
    } else {
        original
    };
    match open_with_retry(path, |path| metadata(path)) {
        Ok(md) => {
            if !md.is_file() && !md.is_dir() && md.is_symlink() {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a file", path.display()),
                ))
            } else {
                Ok(path.to_path_buf())
            }
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(error),
        Err(msg) => {
            let warning = if path != original {
                format!(
                    "Failed to read metadata for {} (relative table path resolved against VPX_TABLES_ROOT to {}): {}",
                    original.display(),
                    path.display(),
                    msg
                )
            } else {
                format!("Failed to read metadata for {}: {}", path.display(), msg)
            };
            Err(io::Error::new(io::ErrorKind::InvalidInput, warning))
        }
    }
}

/// How often a table held open by another process is retried before giving up.
const LOCK_RETRIES: u32 = 3;
const LOCK_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

/// True when an open failed because another process holds the file.
///
/// On Windows a table open in Visual Pinball or being read by another command
/// reports a sharing violation (32), lock violation (33) or access denied (5);
/// the wording of the underlying message ("cannot find the file specified") does
/// not mention the lock.
fn is_file_in_use(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5) | Some(32) | Some(33))
        || error.kind() == io::ErrorKind::PermissionDenied
        || error.kind() == io::ErrorKind::WouldBlock
}

/// Opens a file, retrying briefly while another process holds it and reporting a
/// clear message (kind `WouldBlock`, exit code 2) when it stays locked.
pub(crate) fn open_with_retry<T>(
    path: &Path,
    open: impl Fn(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match open(path) {
            Ok(value) => return Ok(value),
            Err(error) if is_file_in_use(&error) => {
                attempt += 1;
                if attempt >= LOCK_RETRIES {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        format!(
                            "cannot open {}: file is in use by another process (Visual Pinball or another VPXTool command running?)",
                            path.display()
                        ),
                    ));
                }
                std::thread::sleep(LOCK_RETRY_DELAY);
            }
            Err(error) => return Err(error),
        }
    }
}

fn os_independent_file_name(file_path: String) -> Option<String> {
    // we can't use path here as this uses the system path encoding
    // we might have to parse windows paths on mac/linux
    if file_path.is_empty() {
        return None;
    }
    file_path.rsplit(['/', '\\']).next().map(|f| f.to_string())
}

/// Path to file that will be removed when it goes out of scope
struct RemoveOnDrop {
    path: PathBuf,
}
impl RemoveOnDrop {
    fn new(path: PathBuf) -> Self {
        RemoveOnDrop { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if self.path.exists() {
            // silently ignore any errors
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn test_describe_exit_reports_signal() {
        use std::os::unix::process::ExitStatusExt;
        // Killed by SIGSEGV (a crash) -> no exit code, report the signal.
        let crashed = ExitStatus::from_raw(11);
        let desc = describe_exit(crashed);
        assert!(desc.contains("signal 11"), "{desc}");
        assert!(desc.contains("SIGSEGV"), "{desc}");
        assert!(was_killed_by_signal(crashed));
        // Normal exit with a code.
        let exited = ExitStatus::from_raw(2 << 8);
        assert_eq!(describe_exit(exited), "exited with code 2");
        assert!(!was_killed_by_signal(exited));
    }

    #[test]
    fn test_os_independent_file_name_windows() {
        let file_path = "C:\\Users\\user\\Desktop\\file.txt";
        let result = os_independent_file_name(file_path.to_string());
        assert_eq!(result, Some("file.txt".to_string()));
    }

    #[test]
    fn test_os_independent_file_unix() {
        let file_path = "/users/joe/file.txt";
        let result = os_independent_file_name(file_path.to_string());
        assert_eq!(result, Some("file.txt".to_string()));
    }

    #[test]
    fn test_os_independent_file_name_no_extension() {
        let file_path = "C:\\Users\\user\\Desktop\\file";
        let result = os_independent_file_name(file_path.to_string());
        assert_eq!(result, Some("file".to_string()));
    }

    #[test]
    fn test_os_independent_file_name_no_path() {
        let file_path = "file.txt";
        let result = os_independent_file_name(file_path.to_string());
        assert_eq!(result, Some("file.txt".to_string()));
    }

    #[test]
    fn test_os_independent_file_name_no_path_no_extension() {
        let file_path = "file";
        let result = os_independent_file_name(file_path.to_string());
        assert_eq!(result, Some("file".to_string()));
    }

    #[test]
    fn test_os_independent_file_name_empty() {
        let file_path = "";
        let result = os_independent_file_name(file_path.to_string());
        assert_eq!(result, None);
    }
}
