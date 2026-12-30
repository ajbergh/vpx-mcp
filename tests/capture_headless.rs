//! Headless `capture` coverage: WW-01 non-interactive player/config resolution
//! and the generated `-CaptureAttract <spec.json>` invocation, plus WF-01
//! viewport/crop/startup-wait controls, WF-05 timing/progress/during-play
//! planning and WF-11 output paths.
//!
//! No real Visual Pinball run: the "player" is a generated stub that parses the
//! capture spec, copies it for inspection and writes a tiny PNG (or a caller
//! supplied frame file) to the spec's playfield output path.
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
             powershell -NoProfile -ExecutionPolicy Bypass -Command \"$s = Get-Content -Raw -LiteralPath $env:SPEC | ConvertFrom-Json; Copy-Item -LiteralPath $env:SPEC -Destination $env:SPEC_COPY -Force; if ($env:ENV_DUMP) {{ $lines = @(); foreach ($k in @('SDL_VIDEODRIVER','SDL_RENDER_DRIVER')) {{ $v = [Environment]::GetEnvironmentVariable($k); if ($null -eq $v) {{ $lines += ($k + '=<unset>') }} else {{ $lines += ($k + '=set:' + $v) }} }}; [IO.File]::WriteAllLines($env:ENV_DUMP, $lines) }}; if ($env:STUB_EMIT_PROGRESS) {{ Write-Output ('VPXCAPTURE ' + (ConvertTo-Json @{{phase='render'; frame=1}} -Compress)) }}; if ($env:STUB_WRITE_BEFORE_SLEEP) {{ if ($env:STUB_FRAME_FILE) {{ Copy-Item -LiteralPath $env:STUB_FRAME_FILE -Destination $s.displays[0].file -Force }} else {{ [IO.File]::WriteAllBytes($s.displays[0].file, [Convert]::FromBase64String('{TINY_PNG_BASE64}')) }} }}; if ($env:STUB_SLEEP) {{ Start-Sleep -Seconds ([int]$env:STUB_SLEEP) }}; if (-not $env:STUB_WRITE_BEFORE_SLEEP) {{ if ($env:STUB_FRAME_FILE) {{ Copy-Item -LiteralPath $env:STUB_FRAME_FILE -Destination $s.displays[0].file -Force }} else {{ [IO.File]::WriteAllBytes($s.displays[0].file, [Convert]::FromBase64String('{TINY_PNG_BASE64}')) }} }}\"\r\n\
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
             import base64, json, os, shutil, sys, time\n\
             spec = json.load(open(sys.argv[1], encoding='utf-8'))\n\
             open(os.environ['SPEC_COPY'], 'w', encoding='utf-8').write(json.dumps(spec))\n\
             env_dump = os.environ.get('ENV_DUMP')\n\
             if env_dump:\n\
                 with open(env_dump, 'w', encoding='utf-8') as f:\n\
                     for key in ('SDL_VIDEODRIVER', 'SDL_RENDER_DRIVER'):\n\
                         value = os.environ.get(key)\n\
                         f.write(key + '=' + ('<unset>' if value is None else 'set:' + value) + '\\n')\n\
             if os.environ.get('STUB_EMIT_PROGRESS'):\n\
                 print('VPXCAPTURE {{\"phase\":\"render\",\"frame\":1}}', flush=True)\n\
             if os.environ.get('STUB_WRITE_BEFORE_SLEEP'):\n\
                 if os.environ.get('STUB_FRAME_FILE'):\n\
                     shutil.copyfile(os.environ['STUB_FRAME_FILE'], spec['displays'][0]['file'])\n\
                 else:\n\
                     open(spec['displays'][0]['file'], 'wb').write(base64.b64decode('{TINY_PNG_BASE64}'))\n\
             if os.environ.get('STUB_SLEEP'):\n\
                 time.sleep(float(os.environ['STUB_SLEEP']))\n\
             if not os.environ.get('STUB_WRITE_BEFORE_SLEEP'):\n\
                 if os.environ.get('STUB_FRAME_FILE'):\n\
                     shutil.copyfile(os.environ['STUB_FRAME_FILE'], spec['displays'][0]['file'])\n\
                 else:\n\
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

fn make_minimal_table(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let table = dir.join(name);
    vpin::vpx::new_minimal_vpx(&table)?;
    Ok(table)
}

fn make_framed_png(
    path: &Path,
    width: u32,
    height: u32,
    playfield: (u32, u32, u32, u32),
) -> anyhow::Result<()> {
    let mut image = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
    let (x0, y0, w, h) = playfield;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            image.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
        }
    }
    image.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

fn progress_events(output: &Output) -> Vec<serde_json::Value> {
    text(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().strip_prefix("VPXCAPTURE "))
        .filter_map(|json| serde_json::from_str(json).ok())
        .collect()
}

fn event<'a>(events: &'a [serde_json::Value], name: &str) -> &'a serde_json::Value {
    events
        .iter()
        .find(|event| event["event"] == name)
        .unwrap_or_else(|| panic!("missing progress event '{name}': {events:?}"))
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
    // The generated spec is a headless still capture targeting an explicit file
    // with a portrait playfield viewport and border crop enabled by default.
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert_eq!(spec["version"], 1, "{spec}");
    assert_eq!(spec["mode"], "still", "{spec}");
    assert_eq!(spec["hide"], true, "{spec}");
    assert_eq!(spec["playfieldViewMode"], "desktop", "{spec}");
    assert_eq!(spec["startupWaitSeconds"], 4, "{spec}");
    assert_eq!(spec["width"], 1080, "{spec}");
    assert_eq!(spec["height"], 1920, "{spec}");
    assert_eq!(spec["crop"], true, "{spec}");
    assert_eq!(spec["displays"][0]["id"], "playfield", "{spec}");
    assert_eq!(spec["displays"][0]["width"], 1080, "{spec}");
    assert_eq!(spec["displays"][0]["height"], 1920, "{spec}");
    assert!(
        spec["table"].as_str().unwrap().ends_with("Stub.vpx"),
        "{spec}"
    );
    // The requested PNG is written to the table-specific default
    // media/<vpx-stem>.png and is a real PNG.
    let image = dir.path().join("media/Stub.png");
    let bytes = std::fs::read(&image)?;
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "not a png: {image:?}"
    );
    assert!(!dir.path().join("media/table.png").exists());

    // Structured progress events report output, spec path, timing and geometry.
    let events = progress_events(&output);
    let start = event(&events, "capture_start");
    assert_eq!(start["specFormat"], "vpinball-capture-spec-v1", "{start}");
    assert!(
        start["spec"]
            .as_str()
            .unwrap()
            .ends_with("capture-spec.json"),
        "{start}"
    );
    assert_eq!(start["geometry"]["requestedWidth"], 1080, "{start}");
    assert_eq!(start["geometry"]["requestedHeight"], 1920, "{start}");
    assert_eq!(start["timing"]["startupWaitSeconds"], 4, "{start}");
    let complete = event(&events, "capture_complete");
    assert_eq!(complete["width"], 1, "{complete}");
    assert_eq!(complete["height"], 1, "{complete}");
    assert_eq!(complete["geometry"]["view"], "desktop", "{complete}");
    assert_eq!(complete["timing"]["mode"], "attract", "{complete}");
    assert!(
        complete["output"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .ends_with("media/Stub.png"),
        "{complete}"
    );
    assert!(
        complete["spec"]
            .as_str()
            .unwrap()
            .ends_with("capture-spec.json"),
        "{complete}"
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
    let bytes = std::fs::read(dir.path().join("media/EnvStub.jpg"))?;
    assert!(bytes.starts_with(&[0xFF, 0xD8]), "not a jpeg");
    assert!(!dir.path().join("media/table.jpg").exists());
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

/// WF-01: explicit view, dimensions, crop and startup-wait options are
/// validated and forwarded to the generated spec/report.
#[test]
fn capture_forwards_view_dimensions_crop_and_startup_wait_options() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Portrait.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--view",
            "cabinet",
            "--width",
            "720",
            "--height",
            "1280",
            "--crop",
            "--startup-wait",
            "2",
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
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert_eq!(spec["playfieldViewMode"], "cabinet", "{spec}");
    assert_eq!(spec["width"], 720, "{spec}");
    assert_eq!(spec["height"], 1280, "{spec}");
    assert_eq!(spec["displays"][0]["width"], 720, "{spec}");
    assert_eq!(spec["displays"][0]["height"], 1280, "{spec}");
    assert_eq!(spec["crop"], true, "{spec}");
    assert_eq!(spec["startupWaitSeconds"], 2, "{spec}");

    let events = progress_events(&output);
    let complete = event(&events, "capture_complete");
    assert_eq!(complete["geometry"]["view"], "cabinet", "{complete}");
    assert_eq!(complete["geometry"]["requestedWidth"], 720, "{complete}");
    assert_eq!(complete["geometry"]["requestedHeight"], 1280, "{complete}");
    assert_eq!(complete["geometry"]["crop"], true, "{complete}");
    assert_eq!(complete["timing"]["startupWaitSeconds"], 2, "{complete}");

    // The report includes useful geometry, output, spec and timing fields.
    let stdout = text(&output.stdout).replace('\\', "/");
    assert!(
        stdout.contains("Capture complete for Portrait.vpx"),
        "{stdout}"
    );
    assert!(stdout.contains("media/Portrait.png"), "{stdout}");
    assert!(stdout.contains("capture-spec.json"), "{stdout}");
    Ok(())
}

/// WF-01: invalid viewport/startup-wait options fail with a clear message.
#[test]
fn capture_validates_viewport_and_startup_wait_options() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "InvalidOptions.vpx")?;
    let stub_arg = stub.to_str().unwrap();
    let table_arg = table.to_str().unwrap();

    let invalid_view = run_capture(
        dir.path(),
        &["--vpinball", stub_arg, "--view", "bogus", table_arg],
        &[],
    )?;
    assert_ne!(invalid_view.status.code(), Some(0));
    assert!(
        text(&invalid_view.stderr).contains("bogus")
            || text(&invalid_view.stderr).contains("possible values"),
        "{}",
        text(&invalid_view.stderr)
    );

    for (args, expected) in [
        (vec!["--width", "0"], "--width"),
        (vec!["--width", "20000"], "--width"),
        (vec!["--height", "0"], "--height"),
        (vec!["--height", "20000"], "--height"),
        (vec!["--wait-seconds", "301"], "300"),
        (vec!["--after-seconds", "301"], "300"),
        (vec!["--startup-wait", "301"], "300"),
        (vec!["--crop", "--no-crop"], "cannot be used with"),
    ] {
        let mut command_args = vec!["--vpinball", stub_arg];
        command_args.extend(args.iter().copied());
        command_args.push(table_arg);
        let output = run_capture(dir.path(), &command_args, &[])?;
        assert_ne!(
            output.status.code(),
            Some(0),
            "args={args:?} stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains(expected),
            "args={args:?} expected '{expected}' in stderr: {stderr}"
        );
    }

    // Single dimension derives the other using the 9:16 portrait aspect.
    let derived = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub_arg,
            "--format",
            "png",
            "--width",
            "720",
            table_arg,
        ],
        &[],
    )?;
    assert_eq!(
        derived.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&derived.stdout),
        text(&derived.stderr)
    );
    let complete = progress_events(&derived);
    let complete = event(&complete, "capture_complete");
    assert_eq!(complete["geometry"]["requestedWidth"], 720, "{complete}");
    assert_eq!(complete["geometry"]["requestedHeight"], 1280, "{complete}");
    Ok(())
}

/// WF-01: uniform black borders are cropped after decode by default, and
/// --no-crop preserves the full frame.
#[test]
fn capture_crops_uniform_black_borders_after_decode() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let frame = dir.path().join("framed.png");
    make_framed_png(&frame, 300, 240, (50, 40, 100, 160))?;
    let table = make_table(dir.path(), "Framed.vpx")?;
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
        &[
            ("SPEC_COPY", spec_copy.to_str().unwrap()),
            ("STUB_FRAME_FILE", frame.to_str().unwrap()),
        ],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let cropped = dir.path().join("media/Framed.png");
    assert_eq!(image::image_dimensions(&cropped)?, (100, 160));
    let events = progress_events(&output);
    let complete = event(&events, "capture_complete");
    assert_eq!(complete["width"], 100, "{complete}");
    assert_eq!(complete["height"], 160, "{complete}");
    assert_eq!(complete["geometry"]["sourceWidth"], 300, "{complete}");
    assert_eq!(complete["geometry"]["sourceHeight"], 240, "{complete}");
    assert_eq!(complete["geometry"]["cropped"], true, "{complete}");
    assert_eq!(complete["geometry"]["cropRect"]["x"], 50, "{complete}");
    assert_eq!(complete["geometry"]["cropRect"]["y"], 40, "{complete}");

    let table = make_table(dir.path(), "Uncropped.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--crop",
            "--no-crop",
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_ne!(output.status.code(), Some(0));

    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--no-crop",
            table.to_str().unwrap(),
        ],
        &[("STUB_FRAME_FILE", frame.to_str().unwrap())],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert_eq!(
        image::image_dimensions(dir.path().join("media/Uncropped.png"))?,
        (300, 240)
    );
    Ok(())
}

/// WF-05: --after-seconds/--startup-wait aliases and structured progress
/// events, including forwarding vpinball VPXCAPTURE progress lines.
#[test]
fn capture_timing_aliases_emit_progress_events_and_forward_player_progress() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Timed.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--after-seconds",
            "7",
            table.to_str().unwrap(),
        ],
        &[
            ("SPEC_COPY", spec_copy.to_str().unwrap()),
            ("STUB_EMIT_PROGRESS", "1"),
        ],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert_eq!(spec["startupWaitSeconds"], 7, "{spec}");
    let events = progress_events(&output);
    let start = event(&events, "capture_start");
    assert_eq!(start["timing"]["startupWaitSeconds"], 7, "{start}");
    assert_eq!(start["timing"]["afterSeconds"], 7, "{start}");
    assert_eq!(start["timing"]["mode"], "attract", "{start}");
    let player = event(&events, "player_progress");
    assert_eq!(player["progress"]["phase"], "render", "{player}");
    assert_eq!(player["progress"]["frame"], 1, "{player}");
    let complete = event(&events, "capture_complete");
    assert_eq!(complete["timing"]["startupWaitSeconds"], 7, "{complete}");
    assert!(
        complete["timing"]["elapsedSeconds"].is_number(),
        "{complete}"
    );
    Ok(())
}

/// WF-05: timeout behavior still kills a slow player and reports the timeout.
#[test]
fn capture_timeout_reports_bounded_timing_failure() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Slow.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--timeout",
            "1",
            "--wait-seconds",
            "2",
            table.to_str().unwrap(),
        ],
        &[("STUB_SLEEP", "3")],
    )?;
    assert_ne!(output.status.code(), Some(0));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("did not finish within 1s"),
        "stderr={stderr} stdout={}",
        text(&output.stdout)
    );
    assert!(stderr.contains("capturing a frame"), "stderr={stderr}");
    let events = progress_events(&output);
    let timeout = event(&events, "capture_timeout");
    assert_eq!(timeout["timeoutSeconds"], 1, "{timeout}");
    assert_eq!(timeout["timing"]["startupWaitSeconds"], 2, "{timeout}");
    Ok(())
}

/// WF-05: --during-play records a validated planned runtime self-driver
/// request in the spec and report instead of claiming attract mode executed it.
#[test]
fn capture_during_play_records_validated_planned_request() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "DuringPlay.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--during-play",
            "--wait-seconds",
            "3",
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
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert_eq!(spec["mode"], "still", "{spec}");
    assert_eq!(spec["duringPlay"]["requested"], true, "{spec}");
    assert_eq!(spec["duringPlay"]["planned"], true, "{spec}");
    assert_eq!(spec["duringPlay"]["executed"], false, "{spec}");
    assert_eq!(spec["duringPlay"]["mode"], "self-driver", "{spec}");
    assert_eq!(spec["duringPlay"]["delaySeconds"], 3, "{spec}");
    let events = progress_events(&output);
    let start = event(&events, "capture_start");
    assert_eq!(start["timing"]["mode"], "during-play-planned", "{start}");
    assert_eq!(start["timing"]["duringPlay"], true, "{start}");
    assert_eq!(start["timing"]["planned"], true, "{start}");
    assert_eq!(
        start["timing"]["selfDriver"], "runtime-self-driver",
        "{start}"
    );
    assert_eq!(start["duringPlay"]["planned"], true, "{start}");
    let complete = event(&events, "capture_complete");
    assert_eq!(complete["duringPlay"]["planned"], true, "{complete}");
    assert_eq!(complete["duringPlay"]["executed"], false, "{complete}");
    Ok(())
}

/// WF-11: same-folder tables get distinct table-specific default output paths.
#[test]
fn capture_default_paths_do_not_collide_for_same_folder_tables() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table_a = make_table(dir.path(), "WhiteWood 0.1.vpx")?;
    let table_b = make_table(dir.path(), "WhiteWood 0.2.vpx")?;
    for table in [&table_a, &table_b] {
        let output = run_capture(
            dir.path(),
            &[
                "--vpinball",
                stub.to_str().unwrap(),
                "--format",
                "png",
                table.to_str().unwrap(),
            ],
            &[],
        )?;
        assert_eq!(
            output.status.code(),
            Some(0),
            "stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
    }
    let image_a = dir.path().join("media/WhiteWood 0.1.png");
    let image_b = dir.path().join("media/WhiteWood 0.2.png");
    assert!(image_a.is_file(), "{image_a:?}");
    assert!(image_b.is_file(), "{image_b:?}");
    assert!(!dir.path().join("media/table.png").exists());
    assert_ne!(std::fs::read(&image_a)?, Vec::<u8>::new());
    assert_ne!(std::fs::read(&image_b)?, Vec::<u8>::new());
    Ok(())
}

/// WF-11: batch capture resolves one default output per table in one folder.
#[test]
fn capture_batch_writes_distinct_default_paths_for_same_folder_tables() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    make_minimal_table(dir.path(), "BatchA.vpx")?;
    make_minimal_table(dir.path(), "BatchB.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--tables-folder",
            dir.path().to_str().unwrap(),
            "--format",
            "png",
        ],
        &[],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(dir.path().join("media/BatchA.png").is_file());
    assert!(dir.path().join("media/BatchB.png").is_file());
    assert!(!dir.path().join("media/table.png").exists());
    Ok(())
}

/// WF-11: --out writes an explicit path (including a new parent folder).
#[test]
fn capture_explicit_out_path() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Explicit.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--out",
            "custom/shot.png",
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let explicit = dir.path().join("custom/shot.png");
    assert!(explicit.is_file());
    assert!(std::fs::read(&explicit)?.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(!dir.path().join("media/Explicit.png").exists());
    Ok(())
}

/// WF-11: --legacy-media-name keeps media/table.<ext> compatibility.
#[test]
fn capture_legacy_media_name_compatibility() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Legacy.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--legacy-media-name",
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(dir.path().join("media/table.png").is_file());
    assert!(!dir.path().join("media/Legacy.png").exists());

    // --out and --legacy-media-name are mutually exclusive.
    let conflict = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--out",
            "explicit.png",
            "--legacy-media-name",
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_ne!(conflict.status.code(), Some(0));
    let stderr = text(&conflict.stderr);
    assert!(
        stderr.contains("cannot be used with") || stderr.contains("--out"),
        "{stderr}"
    );
    Ok(())
}

/// WF-11: batch capture refuses duplicate resolved output paths instead of
/// silently overwriting (legacy media/table.<ext> with same-folder tables).
#[test]
fn capture_batch_refuses_duplicate_resolved_output_paths() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    make_minimal_table(dir.path(), "DupA.vpx")?;
    make_minimal_table(dir.path(), "DupB.vpx")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--tables-folder",
            dir.path().to_str().unwrap(),
            "--format",
            "png",
            "--legacy-media-name",
        ],
        &[("SPEC_COPY", spec_copy.to_str().unwrap())],
    )?;
    assert_ne!(output.status.code(), Some(0));
    let stderr = text(&output.stderr).to_lowercase().replace('\\', "/");
    assert!(stderr.contains("duplicate"), "{stderr}");
    assert!(stderr.contains("refus"), "{stderr}");
    assert!(stderr.contains("media/table.png"), "{stderr}");
    assert!(stderr.contains("dupa.vpx"), "{stderr}");
    assert!(stderr.contains("dupb.vpx"), "{stderr}");
    assert!(!dir.path().join("media/table.png").exists());
    assert!(!spec_copy.exists(), "no player should have been launched");
    Ok(())
}

/// WF-11: explicit --out is only valid for a single table, not batch capture.
#[test]
fn capture_batch_rejects_explicit_out() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    make_minimal_table(dir.path(), "Only.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--tables-folder",
            dir.path().to_str().unwrap(),
            "--out",
            "one.png",
        ],
        &[],
    )?;
    assert_ne!(output.status.code(), Some(0));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("--out") && stderr.contains("single VPXPATH"),
        "{stderr}"
    );
    Ok(())
}

/// Capture reviewer fix: dimensions (including derived ones) are bounded by
/// vpinball's 8192 limit, skip/failure paths emit terminal events, and player
/// progress is forwarded live before a timeout kills the player.
#[test]
fn capture_viewport_boundary_terminal_events_and_live_progress() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Events.vpx")?;
    let stub_arg = stub.to_str().unwrap();
    let table_arg = table.to_str().unwrap();

    // 8193 is over vpinball's pinned 8192 limit.
    let over = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub_arg,
            "--format",
            "png",
            "--width",
            "8193",
            table_arg,
        ],
        &[],
    )?;
    assert_ne!(over.status.code(), Some(0));
    assert!(
        text(&over.stderr).contains("8192"),
        "stderr={}",
        text(&over.stderr)
    );

    // Derived dimension must also be validated: 8192x9/16 is too small and
    // 8192x16/9 is too large.
    for (flag, value, bad) in [
        ("--width", "8192", "--height"),
        ("--height", "64", "--width"),
    ] {
        let output = run_capture(
            dir.path(),
            &[
                "--vpinball",
                stub_arg,
                "--format",
                "png",
                flag,
                value,
                table_arg,
            ],
            &[],
        )?;
        assert_ne!(output.status.code(), Some(0), "{flag} {value}");
        assert!(
            text(&output.stderr).contains(bad),
            "flag={flag} value={value} stderr={}",
            text(&output.stderr)
        );
    }

    // First capture succeeds; second without --force emits capture_skipped.
    let first = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub_arg,
            "--format",
            "png",
            "--wait-seconds",
            "0",
            "--no-crop",
            table_arg,
        ],
        &[],
    )?;
    assert_eq!(
        first.status.code(),
        Some(0),
        "stderr={}",
        text(&first.stderr)
    );
    let skipped = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub_arg,
            "--format",
            "png",
            "--wait-seconds",
            "0",
            "--no-crop",
            table_arg,
        ],
        &[],
    )?;
    assert_eq!(
        skipped.status.code(),
        Some(0),
        "stderr={}",
        text(&skipped.stderr)
    );
    let events = progress_events(&skipped);
    let skip_event = event(&events, "capture_skipped");
    assert_eq!(
        skip_event["reason"],
        "output exists; pass --force to regenerate"
    );

    // A non-zero player exit emits capture_error.
    let missing_frame = dir.path().join("missing-frame.png");
    let failed = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub_arg,
            "--format",
            "jpg",
            "--wait-seconds",
            "0",
            "--no-crop",
            "--out",
            dir.path().join("failed.jpg").to_str().unwrap(),
            table_arg,
        ],
        &[("STUB_FRAME_FILE", missing_frame.to_str().unwrap())],
    )?;
    assert_ne!(failed.status.code(), Some(0));
    let events = progress_events(&failed);
    let error_event = event(&events, "capture_error");
    assert!(
        error_event["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{error_event}"
    );

    // Live progress: the player prints VPXCAPTURE before sleeping, and the
    // timeout kills it; player_progress must already have been forwarded.
    let slow = make_table(dir.path(), "LiveProgress.vpx")?;
    let timed = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub_arg,
            "--format",
            "png",
            "--timeout",
            "1",
            "--wait-seconds",
            "2",
            slow.to_str().unwrap(),
        ],
        &[("STUB_SLEEP", "3"), ("STUB_EMIT_PROGRESS", "1")],
    )?;
    assert_ne!(timed.status.code(), Some(0));
    let events = progress_events(&timed);
    let player = event(&events, "player_progress");
    assert_eq!(player["progress"]["phase"], "render", "{player}");
    let timeout = event(&events, "capture_timeout");
    assert_eq!(timeout["timeoutSeconds"], 1, "{timeout}");
    Ok(())
}

/// Capture reviewer fix: the default 60s timeout is raised when a long valid
/// startup wait would otherwise exceed it; explicit timeouts are never changed.
#[test]
fn capture_default_timeout_tracks_startup_wait() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "Startup.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--startup-wait",
            "300",
            "--no-crop",
            table.to_str().unwrap(),
        ],
        &[],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let events = progress_events(&output);
    let start = event(&events, "capture_start");
    assert_eq!(
        start["timing"]["timeoutSeconds"].as_f64(),
        Some(360.0),
        "{start}"
    );
    Ok(())
}

/// Capture reviewer fix: a timeout with an already-written frame salvages it
/// as `captured-after-hang` instead of discarding it.
#[test]
fn capture_timeout_with_written_frame_salvages_frame() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "HangAfterFrame.vpx")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--wait-seconds",
            "0",
            "--no-crop",
            "--timeout",
            "2",
            table.to_str().unwrap(),
        ],
        &[("STUB_SLEEP", "5"), ("STUB_WRITE_BEFORE_SLEEP", "1")],
    )?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let cropped = dir.path().join("media/HangAfterFrame.png");
    assert!(cropped.is_file(), "{}", cropped.display());
    let events = progress_events(&output);
    let complete = event(&events, "capture_complete");
    assert_eq!(complete["status"], "captured-after-hang", "{complete}");
    Ok(())
}

/// Capture reviewer fix: failures after capture_start (here frame conversion)
/// emit a terminal capture_error event.
#[test]
fn capture_post_start_conversion_failure_emits_terminal_error() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let stub = stub_player(dir.path())?;
    let table = make_table(dir.path(), "BadFrame.vpx")?;
    let bad_frame = dir.path().join("bad-frame.png");
    std::fs::write(&bad_frame, b"not a png")?;
    let output = run_capture(
        dir.path(),
        &[
            "--vpinball",
            stub.to_str().unwrap(),
            "--format",
            "png",
            "--wait-seconds",
            "0",
            "--no-crop",
            table.to_str().unwrap(),
        ],
        &[("STUB_FRAME_FILE", bad_frame.to_str().unwrap())],
    )?;
    assert_ne!(output.status.code(), Some(0));
    let events = progress_events(&output);
    let error_event = event(&events, "capture_error");
    assert!(
        error_event["error"]
            .as_str()
            .is_some_and(|message| message.contains("convert captured frame")),
        "{error_event}"
    );
    Ok(())
}
