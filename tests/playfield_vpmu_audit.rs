//! CLI coverage for `--validate-playfield-image` and `--vpmu-audit`.
//! Every fixture is generated; no proprietary asset is used.
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use vpin::vpx::image::ImageData;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_ASSETS_ROOT")
        .env_remove("VPX_TABLES_ROOT")
        .env_remove("VPX_CONTROLLER_PROFILE")
        .env_remove("VPX_CONTROLLER_PROFILES")
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", text(&output.stdout)))
}

fn playfield_table(directory: &Path) -> anyhow::Result<PathBuf> {
    let path = directory.join("Playfield.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.gamedata.left = 0.0;
    table.gamedata.top = 0.0;
    table.gamedata.right = 1000.0;
    table.gamedata.bottom = 2000.0;
    table.gamedata.image = "Playfield".into();
    let image = image::RgbaImage::from_pixel(2000, 4000, image::Rgba([1, 2, 3, 255]));
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut png, image::ImageFormat::Png)?;
    table.add_or_replace_image(ImageData {
        name: "Playfield".into(),
        path: "playfield.png".into(),
        width: 2000,
        height: 4000,
        jpeg: Some(vpin::vpx::pinbinary::PinBinary {
            name: "Playfield".into(),
            path: "playfield.png".into(),
            internal_name: None,
            data: png.into_inner(),
        }),
        ..Default::default()
    });
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

#[test]
fn playfield_image_cli_reports_clean_and_warning_exit_codes() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let table = playfield_table(directory.path())?;
    let image = directory.path().join("playfield.png");
    image::RgbaImage::from_pixel(2000, 4000, image::Rgba([1, 2, 3, 255]))
        .save_with_format(&image, image::ImageFormat::Png)?;

    let output = run(&[
        "--validate-playfield-image",
        table.to_str().unwrap(),
        "--image",
        image.to_str().unwrap(),
        "--registration",
        "0,0,1000,2000",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["dimension_check"]["suspected_2x_texture"], true);
    assert!(report["warnings"].as_array().unwrap().is_empty());

    let warning = run(&[
        "--validate-playfield-image",
        table.to_str().unwrap(),
        "--image",
        image.to_str().unwrap(),
        "--registration",
        "0,0,500,2000",
        "--json",
    ]);
    assert_eq!(warning.status.code(), Some(3), "{}", text(&warning.stderr));
    let report = json(&warning);
    assert!(
        report["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning["code"] == "registration-bounds-mismatch")
    );

    let invalid = run(&[
        "--validate-playfield-image",
        table.to_str().unwrap(),
        "--image",
        image.to_str().unwrap(),
        "--registration",
        "1,2,3",
    ]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(text(&invalid.stderr).contains("VPX_PLAYFIELD_AUDIT_INVALID_INPUT"));
    Ok(())
}

#[test]
fn vpmu_audit_cli_reports_warnings_and_rejects_unknown_profile() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("VpmuAudit.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.set_script(
        "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  FrameTimer.Interval = -1\r\nEnd Sub\r\n"
            .to_string(),
    );
    vpin::vpx::write(&path, &table)?;

    let output = run(&[
        "--vpmu-audit",
        path.to_str().unwrap(),
        "--profile",
        "spike3-acdc-087",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["profile"]["id"], "spike3-acdc-087");
    let rules: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["rule"].as_str().unwrap_or_default())
        .collect();
    assert!(rules.contains(&"missing-tilt-handler"), "{rules:?}");
    assert!(rules.contains(&"frametimer-per-frame"), "{rules:?}");

    let invalid = run(&[
        "--vpmu-audit",
        path.to_str().unwrap(),
        "--profile",
        "does-not-exist",
    ]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(text(&invalid.stderr).contains("VPX_VPMU_AUDIT_INVALID_INPUT"));
    Ok(())
}
