//! FR-14 coverage: the read-only CFB stream inventory through the embedded
//! `ls --streams` CLI. Every fixture is a generated table.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn table(name: &str) -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script("Option Explicit\r\nSub Main()\r\nEnd Sub\r\n".to_string());
    let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
    trigger.name = "StreamTrigger".to_string();
    vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn stored_streams(path: &Path) -> anyhow::Result<BTreeMap<String, (u64, String)>> {
    let mut compound = cfb::open(path)?;
    let mut paths = Vec::new();
    for entry in compound.walk_storage("/")? {
        if entry.is_stream() {
            paths.push(entry.path().to_path_buf());
        }
    }
    let mut result = BTreeMap::new();
    for path in paths {
        let display = path.to_string_lossy().replace('\\', "/");
        let mut stream = compound.open_stream(&path)?;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes)?;
        result.insert(
            display,
            (bytes.len() as u64, format!("{:x}", Sha256::digest(&bytes))),
        );
    }
    Ok(result)
}

#[test]
fn ls_streams_lists_exact_sizes_and_digests_without_modifying_the_table() -> anyhow::Result<()> {
    let path = table("Streams.vpx")?;
    let before = std::fs::read(&path)?;
    let expected = stored_streams(&path)?;
    let output = run(&["ls", "--streams", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(text(&output.stderr).is_empty(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    let mut lines = stdout.lines();
    let header: Vec<&str> = lines
        .next()
        .expect("header line")
        .split_whitespace()
        .collect();
    assert_eq!(header, ["PATH", "STORED_BYTES", "SHA-256"]);
    let mut listed = BTreeMap::new();
    for line in lines {
        let cells: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(cells.len(), 3, "{line}");
        let bytes: u64 = cells[1].parse()?;
        assert_eq!(cells[2].len(), 64, "{line}");
        listed.insert(cells[0].to_string(), (bytes, cells[2].to_string()));
    }
    assert_eq!(listed, expected);
    assert!(listed.contains_key("/GameStg/GameData"));
    assert!(listed.contains_key("/GameStg/Version"));
    assert!(
        listed
            .keys()
            .any(|path| path.starts_with("/GameStg/GameItem"))
    );
    assert_eq!(std::fs::read(&path)?, before, "ls --streams is read-only");

    // Plain `ls` keeps the extracted-table path listing.
    let plain = run(&["ls", path.to_str().unwrap()]);
    assert_eq!(plain.status.code(), Some(0), "{}", text(&plain.stderr));
    let plain_stdout = text(&plain.stdout);
    assert!(plain_stdout.contains("gamedata.json"), "{plain_stdout}");
    assert!(
        !plain_stdout.contains("/GameStg/GameData"),
        "{plain_stdout}"
    );
    Ok(())
}

#[test]
fn ls_streams_reports_invalid_input_and_unreadable_containers() -> anyhow::Result<()> {
    let path = table("Valid.vpx")?;
    let missing_path = path.with_file_name("Missing.vpx");
    let missing = run(&["ls", "--streams", missing_path.to_str().unwrap()]);
    assert_eq!(missing.status.code(), Some(2), "{}", text(&missing.stderr));

    let dir = tempfile::tempdir()?;
    let junk = dir.path().join("Junk.vpx");
    std::fs::write(&junk, b"not a compound file")?;
    let unreadable = run(&["ls", "--streams", junk.to_str().unwrap()]);
    assert_eq!(
        unreadable.status.code(),
        Some(4),
        "{}",
        text(&unreadable.stderr)
    );
    assert!(
        text(&unreadable.stderr).contains("compound file"),
        "{}",
        text(&unreadable.stderr)
    );

    let other = dir.path().join("Other.cfb");
    {
        let mut compound = cfb::create(&other)?;
        let mut stream = compound.create_stream("/Other")?;
        std::io::Write::write_all(&mut stream, b"data")?;
        compound.flush()?;
    }
    let unsupported = run(&["ls", "--streams", other.to_str().unwrap()]);
    assert_eq!(
        unsupported.status.code(),
        Some(4),
        "{}",
        text(&unsupported.stderr)
    );
    assert!(
        text(&unsupported.stderr).contains("missing /GameStg"),
        "{}",
        text(&unsupported.stderr)
    );
    Ok(())
}
