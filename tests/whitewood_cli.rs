//! White-wood roadmap coverage for the embedded VPXTool CLI:
//! WW-04 sidecar script warnings on table commands, WW-05 metadata semantics
//! of extracted image/sound `path` fields, and WW-06 enriched unknown-key
//! warnings from assemble. Every fixture is generated; no proprietary assets.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn run_with_env(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(binary());
    command.args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run vpx-mcp")
}

fn editor_env() -> Vec<(&'static str, &'static str)> {
    #[cfg(windows)]
    {
        vec![("VISUAL", ""), ("EDITOR", "cmd.exe /c exit 0")]
    }
    #[cfg(not(windows))]
    {
        vec![("VISUAL", ""), ("EDITOR", "/bin/true")]
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn normalized_help(bytes: &[u8]) -> String {
    text(bytes).split_whitespace().collect::<Vec<_>>().join(" ")
}

const SCRIPT: &str = "Option Explicit\r\n\
Dim Controller\r\n\
Const cGameName = \"ww_rom\"\r\n\
Sub Main()\r\n\
End Sub\r\n";

const TINY_PNG: [u8; 68] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
    0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1,
    39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn table(dir: &Path, name: &str, script: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_owned());
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

fn table_with_image(dir: &Path, name: &str, image_path: &str) -> anyhow::Result<PathBuf> {
    let path = table(dir, name, SCRIPT)?;
    let mut vpx = vpin::vpx::read(&path)?;
    let mut image = vpin::vpx::image::ImageData::default();
    image.name = "Playfield".to_string();
    image.path = image_path.to_string();
    image.width = 1;
    image.height = 1;
    image.jpeg = Some(vpin::vpx::pinbinary::PinBinary {
        name: "Playfield".to_string(),
        internal_name: None,
        path: image_path.to_string(),
        data: TINY_PNG.to_vec(),
    });
    vpx.images.push(image);
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

fn extract_table(dir: &Path, table: &Path, out_name: &str) -> anyhow::Result<PathBuf> {
    let out = dir.join(out_name);
    let output = run(&[
        "extract",
        "-o",
        out.to_str().unwrap(),
        table.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    Ok(out)
}

/// WW-04: assemble warns when the output table has a same-name sidecar.
#[test]
fn assemble_warns_when_the_output_table_has_a_sidecar() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table(dir.path(), "Source.vpx", SCRIPT)?;
    let extracted = extract_table(dir.path(), &table, "extracted")?;
    let assembled = dir.path().join("Assembled.vpx");
    let sidecar = assembled.with_extension("vbs");
    std::fs::write(&sidecar, b"Option Explicit\r\n")?;

    let output = run(&[
        "assemble",
        extracted.to_str().unwrap(),
        assembled.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(text(&output.stdout).contains("Successfully assembled"));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Assembled.vbs"), "{stderr}");
    assert!(stderr.contains("Visual Pinball loads instead"), "{stderr}");
    Ok(())
}

/// WW-04: romname/script show keep their exact stdout and warn on stderr.
#[test]
fn romname_and_script_show_warn_about_a_sidecar_without_polluting_stdout() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table(dir.path(), "Shadowed.vpx", SCRIPT)?;
    let sidecar = table.with_extension("vbs");
    // romname reads the effective (sidecar) script when one is present; keep
    // the same constant so the JSON assertion checks the output stays parseable.
    std::fs::write(&sidecar, SCRIPT)?;

    let rom = run(&["romname", "--json", table.to_str().unwrap()]);
    assert_eq!(rom.status.code(), Some(0), "{}", text(&rom.stderr));
    let rom_json: serde_json::Value = serde_json::from_slice(&rom.stdout)?;
    assert_eq!(rom_json["rom"], "ww_rom");
    let stderr = text(&rom.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");

    let shown = run(&["script", "show", table.to_str().unwrap()]);
    assert_eq!(shown.status.code(), Some(0), "{}", text(&shown.stderr));
    assert_eq!(text(&shown.stdout), format!("{SCRIPT}\n"));
    let stderr = text(&shown.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");
    Ok(())
}

/// WW-04: the other table-open commands report the same sidecar warning on
/// stderr while keeping their normal stdout report.
#[test]
fn other_table_open_commands_warn_about_a_sidecar() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table(dir.path(), "Shadowed.vpx", SCRIPT)?;
    let sidecar = table.with_extension("vbs");
    std::fs::write(&sidecar, b"Option Explicit\r\n")?;
    let table_arg = table.to_str().unwrap();

    let cases: &[(&[&str], &str)] = &[
        (&["ls", table_arg], "gamedata.json"),
        (&["ls", "--streams", table_arg], "GameStg/GameData"),
        (&["audit", table_arg], "Shadowed.vpx"),
        (&["gameitems", "list", table_arg], "NAME"),
        (&["gamedata", "show", table_arg], "\"left\""),
        (&["images", "list", table_arg], "NAME"),
        (&["sounds", "list", table_arg], "NAME"),
        (&["collections", "list", table_arg], "NAME"),
        (&["materials", "list", table_arg], "NAME"),
        (&["info", "show", table_arg], "Table Name"),
    ];
    for (args, expected_stdout) in cases {
        let output = run(args);
        let stdout = text(&output.stdout);
        let stderr = text(&output.stderr);
        assert!(
            stdout.contains(expected_stdout),
            "{args:?}: stdout={stdout} stderr={stderr}"
        );
        assert!(
            stderr.contains("VPX_SIDECAR_SCRIPT_WARNING") && stderr.contains("Shadowed.vbs"),
            "{args:?}: {stderr}"
        );
    }
    Ok(())
}

/// WW-04: remaining table-open/diff/edit commands warn about a sidecar on
/// stderr, including edit commands with a non-interactive stub editor.
#[test]
fn additional_table_commands_warn_about_a_sidecar() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let other = table(dir.path(), "Other.vpx", SCRIPT)?;
    let table = table(dir.path(), "Shadowed.vpx", SCRIPT)?;
    let sidecar = table.with_extension("vbs");
    std::fs::write(&sidecar, SCRIPT)?;
    let table_arg = table.to_str().unwrap();
    let other_arg = other.to_str().unwrap();

    let diff = run(&["table", "diff", table_arg, other_arg]);
    let stderr = text(&diff.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");

    let info_diff = run(&["info", "diff", table_arg]);
    let stderr = text(&info_diff.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");

    for args in [&["diff", table_arg][..], &["script", "diff", table_arg][..]] {
        let output = run(args);
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains("VPX_SIDECAR_SCRIPT_WARNING") && stderr.contains("Shadowed.vbs"),
            "{args:?}: {stderr}"
        );
    }

    let editor = editor_env();
    for args in [
        &["script", "edit", table_arg][..],
        &["info", "edit", table_arg][..],
    ] {
        let output = run_with_env(args, &editor);
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains("VPX_SIDECAR_SCRIPT_WARNING") && stderr.contains("Shadowed.vbs"),
            "{args:?}: {stderr}"
        );
    }
    Ok(())
}

/// WW-04: importvbs --dry-run and patch warn about a sidecar even when they
/// do not write a table.
#[test]
fn importvbs_dry_run_and_patch_warn_about_a_sidecar() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table(dir.path(), "Shadowed.vpx", SCRIPT)?;
    let sidecar = table.with_extension("vbs");
    std::fs::write(&sidecar, SCRIPT)?;
    let table_arg = table.to_str().unwrap();

    let dry_run = run(&["importvbs", "--dry-run", table_arg]);
    assert_eq!(
        dry_run.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&dry_run.stdout),
        text(&dry_run.stderr)
    );
    assert!(text(&dry_run.stdout).contains("DRY RUN"));
    let stderr = text(&dry_run.stderr);
    assert!(stderr.contains("VPX_IMPORTVBS_WARNING"), "{stderr}");
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");
    assert_eq!(
        stderr.matches("VPX_SIDECAR_SCRIPT_WARNING").count(),
        1,
        "sidecar warning should be emitted once: {stderr}"
    );

    let missing_patch = dir.path().join("missing.dif");
    let output_vpx = dir.path().join("Patched.vpx");
    let patched = run(&[
        "patch",
        table_arg,
        missing_patch.to_str().unwrap(),
        output_vpx.to_str().unwrap(),
    ]);
    let stderr = text(&patched.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");
    assert!(
        !output_vpx.exists(),
        "patch must not create output on failure"
    );
    Ok(())
}

/// WW-04: extract warns about a source sidecar before it refuses or touches
/// the output directory.
#[test]
fn extract_warns_about_a_sidecar_before_existing_directory_refusal() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table(dir.path(), "Shadowed.vpx", SCRIPT)?;
    let sidecar = table.with_extension("vbs");
    std::fs::write(&sidecar, SCRIPT)?;
    let existing = dir.path().join("existing");
    std::fs::create_dir_all(&existing)?;
    let sentinel = existing.join("keep.txt");
    std::fs::write(&sentinel, b"keep")?;

    let output = run(&[
        "extract",
        "-o",
        existing.to_str().unwrap(),
        table.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");
    assert!(
        stderr.contains("output directory exists; pass --force to overwrite"),
        "{stderr}"
    );
    assert!(
        sentinel.is_file(),
        "refusal must leave the existing folder intact"
    );
    Ok(())
}

/// WW-05: extract and assemble help state that image/sound `path` values are
/// metadata and files are matched by name.
#[test]
fn extract_and_assemble_help_document_path_metadata_semantics() {
    for command in ["extract", "assemble"] {
        let output = run(&[command, "--help"]);
        assert!(output.status.success(), "{}", text(&output.stderr));
        let help = normalized_help(&output.stdout);
        assert!(help.contains("metadata"), "{command}: {help}");
        assert!(
            help.contains("matches extracted files by name"),
            "{command}: {help}"
        );
        assert!(
            help.contains("stale absolute Windows paths"),
            "{command}: {help}"
        );
        assert!(help.contains("round-trip unchanged"), "{command}: {help}");
    }
}

/// WW-05: an absolute Windows `path` in images.json round-trips through
/// assemble unchanged; matching uses the extracted file name, not `path`.
#[test]
fn absolute_image_path_metadata_round_trips_without_editing() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let absolute = r"C:\Users\builder\Desktop\playfield.png";
    let table = table_with_image(dir.path(), "StalePath.vpx", absolute)?;
    let extracted = extract_table(dir.path(), &table, "StalePath")?;

    let images_json = extracted.join("images.json");
    let before: serde_json::Value = serde_json::from_slice(&std::fs::read(&images_json)?)?;
    assert_eq!(before[0]["path"], absolute, "{before}");
    assert_eq!(before[0]["name"], "Playfield", "{before}");
    assert!(extracted.join("images").join("Playfield.png").is_file());

    let assembled = dir.path().join("Rebuilt.vpx");
    let output = run(&[
        "assemble",
        extracted.to_str().unwrap(),
        assembled.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let after: serde_json::Value = serde_json::from_slice(&std::fs::read(&images_json)?)?;
    assert_eq!(after[0]["path"], absolute, "{after}");

    let rebuilt = vpin::vpx::read(&assembled)?;
    assert_eq!(rebuilt.images.len(), 1);
    assert_eq!(rebuilt.images[0].name, "Playfield");
    assert_eq!(rebuilt.images[0].path, absolute);
    let jpeg = rebuilt.images[0].jpeg.as_ref().expect("image payload");
    assert_eq!(jpeg.data, TINY_PNG);
    Ok(())
}

/// WW-06: an unknown gamedata.json key warns with the source file, key, value,
/// fix hint, suggestion and allowed-key guidance, and the assembled table is
/// still written.
#[test]
fn assemble_reports_unknown_gamedata_key_with_file_key_value_and_hint() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table(dir.path(), "UnknownKey.vpx", SCRIPT)?;
    let extracted = extract_table(dir.path(), &table, "UnknownKey")?;
    let gamedata_path = extracted.join("gamedata.json");
    let mut gamedata: serde_json::Value = serde_json::from_slice(&std::fs::read(&gamedata_path)?)?;
    gamedata["backglass_image_full_full_single_screen"] =
        serde_json::json!("legacy-backglass-texture");
    std::fs::write(&gamedata_path, serde_json::to_vec_pretty(&gamedata)?)?;

    let assembled = dir.path().join("UnknownKeyOut.vpx");
    let output = run(&[
        "assemble",
        extracted.to_str().unwrap(),
        assembled.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(assembled.is_file());
    let stderr = text(&output.stderr);
    assert!(stderr.contains("VPX_EXPANDED_JSON_WARNING"), "{stderr}");
    assert!(stderr.contains("gamedata.json"), "{stderr}");
    assert!(
        stderr.contains("backglass_image_full_full_single_screen"),
        "{stderr}"
    );
    assert!(stderr.contains("legacy-backglass-texture"), "{stderr}");
    assert!(stderr.contains("fix:"), "{stderr}");
    assert!(
        stderr.contains("did you mean `backglass_image_full_single_screen`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("allowed keys for gamedata.json"),
        "{stderr}"
    );
    assert_eq!(
        stderr
            .matches("unknown key `backglass_image_full_full_single_screen`")
            .count(),
        1,
        "warning should be emitted once: {stderr}"
    );
    Ok(())
}

/// WW-06: unknown keys in other expanded JSON indexes also name the file,
/// key, value and a fix hint.
#[test]
fn assemble_reports_unknown_images_json_key_with_file_key_value_and_hint() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = table_with_image(
        dir.path(),
        "UnknownImageKey.vpx",
        r"C:\Users\builder\Desktop\playfield.png",
    )?;
    let extracted = extract_table(dir.path(), &table, "UnknownImageKey")?;
    let images_path = extracted.join("images.json");
    let mut images: serde_json::Value = serde_json::from_slice(&std::fs::read(&images_path)?)?;
    images[0]["legacy_import_path"] = serde_json::json!(r"C:\stale\playfield.png");
    std::fs::write(&images_path, serde_json::to_vec_pretty(&images)?)?;

    let assembled = dir.path().join("UnknownImageKeyOut.vpx");
    let output = run(&[
        "assemble",
        extracted.to_str().unwrap(),
        assembled.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let stderr = text(&output.stderr);
    assert!(stderr.contains("VPX_EXPANDED_JSON_WARNING"), "{stderr}");
    assert!(stderr.contains("images.json"), "{stderr}");
    assert!(stderr.contains("[0].legacy_import_path"), "{stderr}");
    assert!(stderr.contains("stale"), "{stderr}");
    assert!(stderr.contains("playfield.png"), "{stderr}");
    assert!(stderr.contains("fix:"), "{stderr}");
    assert!(stderr.contains("allowed keys for images.json"), "{stderr}");
    Ok(())
}
