//! Headless `capture` coverage for WW-01: non-interactive player/config
//! resolution and the generated `-CaptureAttract <spec.json>` invocation.
//!
//! No real Visual Pinball run: the "player" is a generated stub that parses the
//! capture spec, copies it for inspection and writes a tiny PNG to the spec's
//! playfield output path.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const TINY_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn stub_player(dir: &Path) -> anyhow::Result<PathBuf> {
    #[cfg(windows)]
    {
        let path = dir.join("stub-player.cmd");
        let body = format!(
            "@echo off\r\n\
             setlocal\r\n\
             set \"SPEC=\"\r\n\
             :loop\r\n\
             if \"%~1\"==\"\" goto done\r\n\
             if /I \"%~1\"==\"-CaptureAttract\" set \"SPEC=%~2\"\r\n\
             shift\r\n\
             goto loop\r\n\
             :done\r\n\
             if not defined SPEC exit /b 2\r\n\
             powershell -NoProfile -ExecutionPolicy Bypass -Command \"$s = Get-Content -Raw -LiteralPath $env:SPEC | ConvertFrom-Json; Copy-Item -LiteralPath $env:SPEC -Destination $env:SPEC_COPY -Force; if ($env:ENV_DUMP) {{ $lines = @(); foreach ($k in @('SDL_VIDEODRIVER','SDL_RENDER_DRIVER')) {{ $v = [Environment]::GetEnvironmentVariable($k); if ($null -eq $v) {{ $lines += ($k + '=<unset>') }} else {{ $lines += ($k + '=set:' + $v) }} }}; [IO.File]::WriteAllLines($env:ENV_DUMP, $lines) }}; [IO.File]::WriteAllBytes($s.displays[0].file, [Convert]::FromBase64String('{TINY_PNG_BASE64}'))\"\r\n\
             exit /b %ERRORLEVEL%\r\n"
        );
        std::fs::write(&path, body)?;
        Ok(path)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("stub-player.sh");
        let body = format!(
            "#!/bin/sh\n\
             spec=\"\"\n\
             while [ $# -gt 0 ]; do\n\
               if [ \"$1\" = \"-CaptureAttract\" ]; then spec=\"$2\"; fi\n\
               shift\n\
             done\n\
             [ -n \"$spec\" ] || exit 2\n\
             python3 - \"$spec\" <<'PY'\n\
             import base64, json, os, sys\n\
             spec = json.load(open(sys.argv[1], encoding='utf-8'))\n\
             open(os.environ['SPEC_COPY'], 'w', encoding='utf-8').write(json.dumps(spec))\n\
             env_dump = os.environ.get('ENV_DUMP')\n\
             if env_dump:\n\
                 with open(env_dump, 'w', encoding='utf-8') as f:\n\
                     for key in ('SDL_VIDEODRIVER', 'SDL_RENDER_DRIVER'):\n\
                         value = os.environ.get(key)\n\
                         f.write(key + '=' + ('<unset>' if value is None else 'set:' + value) + '\\n')\n\
             open(spec['displays'][0]['file'], 'wb').write(base64.b64decode('{TINY_PNG_BASE64}'))\n\
             PY\n"
        );
        std::fs::write(&path, body)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }
}

fn run_capture(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> anyhow::Result<Output> {
    let mut command = Command::new(binary());
    command.arg("capture").args(args).current_dir(dir);
    command.env_remove("VPX_PLAYER_EXE");
    for (key, value) in env {
        command.env(key, value);
    }
    Ok(command.output()?)
}

fn make_table(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let table = dir.join(name);
    std::fs::write(&table, b"placeholder table for capture test")?;
    Ok(table)
}

#[test]
fn capture_with_explicit_player_generates_spec_and_writes_png() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Stub.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            table.to_str().unwrap(),
        ],
        &[("SPEC_COPY", spec_copy.to_str().unwrap())],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(
        text(&output.stdout).contains("--vpinball"),
        "{}",
        text(&output.stdout)
    );
    // The generated spec is a headless still capture targeting an explicit file.
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert_eq!(spec["version"], 1, "{spec}");
    assert_eq!(spec["mode"], "still", "{spec}");
    assert_eq!(spec["hide"], true, "{spec}");
    assert_eq!(spec["playfieldViewMode"], "desktop", "{spec}");
    assert_eq!(spec["displays"][0]["id"], "playfield", "{spec}");
    assert!(
        spec["table"].as_str().unwrap().ends_with("Stub.vpx"),
        "{spec}"
    );
    // The requested PNG is written to media/table.png and is a real PNG.
    let image = dir.path().join("media/table.png");
    let bytes = std::fs::read(&image)?;
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "not a png: {image:?}"
    );
    Ok(())
}

#[test]
fn capture_uses_vpx_player_exe_without_a_config_file_and_writes_jpg() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "EnvStub.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let output = run_capture(
        dir.path(),
        &["--format", "jpg", table.to_str().unwrap()],
        &[
            ("VPX_PLAYER_EXE", stub.to_str().unwrap()),
            ("SPEC_COPY", spec_copy.to_str().unwrap()),
        ],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(
        text(&output.stdout).contains("VPX_PLAYER_EXE"),
        "{}",
        text(&output.stdout)
    );
    let bytes = std::fs::read(dir.path().join("media/table.jpg"))?;
    assert!(bytes.starts_with(&[0xFF, 0xD8]), "not a jpeg");
    Ok(())
}

#[test]
fn capture_reports_missing_explicit_player_and_ini_with_a_remedy() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = make_table(dir.path(), "Stub.vpx")?;
    let missing_player = dir.path().join("missing-player.exe");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            missing_player.to_str().unwrap(),
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_ne!(output.status.code(), Some(0));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("missing-player.exe"), "{stderr}");
    assert!(stderr.contains("--vpinball"), "{stderr}");
    assert!(!stderr.contains("not a terminal"), "{stderr}");

    let stub = stub_player(dir.path())?;
    let missing_ini = dir.path().join("missing.ini");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--vpinball-ini",
            missing_ini.to_str().unwrap(),
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_ne!(output.status.code(), Some(0));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("missing.ini"), "{stderr}");
    assert!(stderr.contains("--vpinball-ini"), "{stderr}");
    Ok(())
}

/// WW-01: empty launch-template env values remove inherited SDL_* variables
/// instead of leaving the parent's values in the player process.
#[test]
fn capture_removes_inherited_env_vars_named_by_empty_template_values() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "EnvCleared.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let env_dump = dir.path().join("env-dump.txt");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            table.to_str().unwrap(),
        ],
        &[
            ("SPEC_COPY", spec_copy.to_str().unwrap()),
            ("ENV_DUMP", env_dump.to_str().unwrap()),
            ("SDL_VIDEODRIVER", "inherited-driver"),
            ("SDL_RENDER_DRIVER", "inherited-render"),
        ],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let dump = std::fs::read_to_string(&env_dump)?;
    assert!(
        dump.contains("SDL_VIDEODRIVER=<unset>"),
        "inherited SDL_VIDEODRIVER was not removed: {dump}"
    );
    assert!(
        dump.contains("SDL_RENDER_DRIVER=<unset>"),
        "inherited SDL_RENDER_DRIVER was not removed: {dump}"
    );
    assert!(!dump.contains("inherited-driver"), "{dump}");
    assert!(!dump.contains("inherited-render"), "{dump}");
    Ok(())
}

/// WW-01: capture help distinguishes a missing explicit --vpinball-ini
/// (fails) from a missing auto-discovered/configured ini (omitted).
#[test]
fn capture_help_distinguishes_missing_explicit_and_discovered_ini() -> anyhow::Result<()> {
    let output = Command::new(binary())
        .args(["capture", "--help"])
        .output()?;
    assert!(output.status.success(), "{}", text(&output.stderr));
    let help = text(&output.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        help.contains("explicitly supplied --vpinball-ini must exist"),
        "{help}"
    );
    assert!(
        help.contains("auto-discovered or configured ini that does not exist is omitted"),
        "{help}"
    );
    Ok(())
}
