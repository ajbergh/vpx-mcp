//! CLI coverage for `--playfield-preview`.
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

fn write_png(path: &Path, width: u32, height: u32, color: [u8; 3]) -> anyhow::Result<()> {
    let image = image::RgbaImage::from_pixel(
        width,
        height,
        image::Rgba([color[0], color[1], color[2], 255]),
    );
    image.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

fn playfield_table(directory: &Path, width: u32, height: u32) -> anyhow::Result<PathBuf> {
    let path = directory.join("Playfield.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.gamedata.left = 0.0;
    table.gamedata.top = 0.0;
    table.gamedata.right = 100.0;
    table.gamedata.bottom = 200.0;
    table.gamedata.image = "Playfield".into();
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut png, image::ImageFormat::Png)?;
    table.add_or_replace_image(ImageData {
        name: "Playfield".into(),
        path: "playfield.png".into(),
        width,
        height,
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
fn preview_cli_writes_fresh_bounded_outputs_and_plan_preview() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let table = playfield_table(directory.path(), 200, 400)?;
    let proposed = directory.path().join("proposed.png");
    write_png(&proposed, 200, 400, [200, 40, 20])?;
    let before = std::fs::read(&table)?;
    let out = directory.path().join("preview.png");
    let diff = directory.path().join("diff.png");
    let plan = directory.path().join("plan.json");

    let output = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--diff-out",
        diff.to_str().unwrap(),
        "--plan-out",
        plan.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["preview_only"], true);
    assert_eq!(report["selected_image"]["name"], "Playfield");
    assert_eq!(report["selected_image"]["index"], 0);
    assert_eq!(
        report["selected_image"]["selection_basis"],
        "gamedata-image"
    );
    assert_eq!(report["selected_image"]["stored_form"], "encoded");
    assert_eq!(report["selected_image"]["decoded_width"], 200);
    assert_eq!(report["selected_image"]["decoded_height"], 400);
    assert_eq!(report["proposed_image"]["width"], 200);
    assert_eq!(report["proposed_image"]["height"], 400);
    assert_eq!(report["proposed_sha256"].as_str().map(str::len), Some(64));
    assert!(
        report["warnings"].as_array().unwrap().is_empty(),
        "{report}"
    );
    assert_eq!(
        report["metrics_comparison"]["reference"]["same_dimensions"],
        true
    );
    assert!(
        report["metrics_comparison"]["reference"]["mean_absolute_channel_error"]
            .as_f64()
            .unwrap()
            > 50.0
    );
    assert!(
        report["metrics_comparison"]["reference"]["path"]
            .as_str()
            .unwrap()
            .ends_with("#Playfield")
    );
    assert_eq!(report["outputs"]["preview"]["layout"], "side_by_side");
    assert_eq!(report["outputs"]["preview"]["current_panel"]["width"], 200);
    assert_eq!(report["outputs"]["preview"]["proposed_panel"]["width"], 200);
    assert!(report["outputs"]["preview"]["width"].as_u64().unwrap() <= 1050);
    assert!(report["outputs"]["preview"]["height"].as_u64().unwrap() <= 820);
    assert_eq!(report["outputs"]["diff"]["width"], 200);
    assert_eq!(report["outputs"]["diff"]["height"], 400);
    assert_eq!(report["outputs"]["diff"]["proposed_resized"], false);
    assert!(report["outputs"]["plan"]["sha256"].as_str().unwrap().len() == 64);

    let preview = image::open(&out)?;
    assert_eq!(
        preview.width(),
        report["outputs"]["preview"]["width"].as_u64().unwrap() as u32
    );
    assert!(diff.is_file());
    let diff_image = image_metrics_decode(&diff)?;
    assert_eq!(diff_image.dimensions(), (200, 400));
    assert!(diff_image.get_pixel(0, 0)[0] > 100);
    let plan_json: serde_json::Value = serde_json::from_slice(&std::fs::read(&plan)?)?;
    assert_eq!(plan_json["preview_only"], true);
    assert_eq!(plan_json["apply_enabled"], false);
    assert_eq!(plan_json["operation"], "playfield_replacement_preview");
    assert_eq!(plan_json["asset_replacement_policy"]["compatible"], true);
    assert_eq!(
        plan_json["asset_replacement_policy"]["expected_edit"]["expected_name"],
        "Playfield"
    );
    assert_eq!(std::fs::read(&table)?, before, "table unchanged");

    let clobber = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(clobber.status.code(), Some(4), "{}", text(&clobber.stderr));
    assert!(text(&clobber.stderr).contains("VPX_PLAYFIELD_PREVIEW_OUTPUT_ERROR"));
    assert_eq!(std::fs::read(&table)?, before, "table still unchanged");
    Ok(())
}

#[test]
fn preview_cli_warns_on_dimension_mismatch_and_bounds_diff() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let table = playfield_table(directory.path(), 200, 400)?;
    let proposed = directory.path().join("small.png");
    write_png(&proposed, 100, 100, [200, 40, 20])?;
    let out = directory.path().join("preview.png");
    let diff = directory.path().join("diff.png");
    let output = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--diff-out",
        diff.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let codes: Vec<&str> = report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap_or_default())
        .collect();
    assert!(
        codes.contains(&"stored-image-dimensions-mismatch"),
        "{codes:?}"
    );
    assert!(
        codes.contains(&"playfield-aspect-ratio-mismatch"),
        "{codes:?}"
    );
    assert!(
        codes.contains(&"proposed-dimensions-differ-from-current"),
        "{codes:?}"
    );
    assert_eq!(report["dimensions"]["same_dimensions"], false);
    assert_eq!(report["dimensions"]["proposed_width"], 100);
    assert_eq!(report["dimensions"]["proposed_height"], 100);
    assert_eq!(
        report["metrics_comparison"]["reference"]["same_dimensions"],
        false
    );
    assert_eq!(
        report["metrics_comparison"]["reference"]["mean_absolute_channel_error"],
        serde_json::Value::Null
    );
    assert_eq!(report["outputs"]["diff"]["width"], 200);
    assert_eq!(report["outputs"]["diff"]["height"], 400);
    assert_eq!(report["outputs"]["diff"]["proposed_resized"], true);
    assert!(report["outputs"]["diff"]["width"].as_u64().unwrap() <= 1024);
    assert!(report["outputs"]["diff"]["height"].as_u64().unwrap() <= 1024);
    assert!(image::open(&diff)?.width() <= 1024);
    Ok(())
}

#[test]
fn preview_cli_validates_inputs_image_name_and_no_clobber() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let table = playfield_table(directory.path(), 200, 400)?;
    let proposed = directory.path().join("proposed.png");
    write_png(&proposed, 200, 400, [20, 220, 40])?;
    let out = directory.path().join("preview.png");

    let explicit = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--image-name",
        "playfield",
        "--out",
        out.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        explicit.status.code(),
        Some(0),
        "{}",
        text(&explicit.stderr)
    );
    let report = json(&explicit);
    assert_eq!(
        report["selected_image"]["selection_basis"],
        "explicit-image-name"
    );
    assert_eq!(report["selected_image"]["name"], "Playfield");

    let missing_name = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--image-name",
        "DoesNotExist",
        "--out",
        directory.path().join("other.png").to_str().unwrap(),
    ]);
    assert_eq!(missing_name.status.code(), Some(2));
    assert!(text(&missing_name.stderr).contains("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT"));

    let same_outputs = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--out",
        directory.path().join("same.png").to_str().unwrap(),
        "--diff-out",
        directory.path().join("same.png").to_str().unwrap(),
    ]);
    assert_eq!(same_outputs.status.code(), Some(2));
    assert!(text(&same_outputs.stderr).contains("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT"));

    let missing_image = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        directory.path().join("missing.png").to_str().unwrap(),
        "--out",
        directory.path().join("missing-out.png").to_str().unwrap(),
    ]);
    assert_eq!(missing_image.status.code(), Some(2));
    assert!(text(&missing_image.stderr).contains("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT"));

    let bad_extension = directory.path().join("proposed.gif");
    std::fs::write(&bad_extension, b"GIF89a")?;
    let extension = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        bad_extension.to_str().unwrap(),
        "--out",
        directory.path().join("ext-out.png").to_str().unwrap(),
    ]);
    assert_eq!(extension.status.code(), Some(2));
    assert!(text(&extension.stderr).contains("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT"));

    let existing_diff = directory.path().join("existing-diff.png");
    std::fs::write(&existing_diff, b"existing")?;
    let clobber = run(&[
        "--playfield-preview",
        table.to_str().unwrap(),
        "--image",
        proposed.to_str().unwrap(),
        "--out",
        directory.path().join("fresh.png").to_str().unwrap(),
        "--diff-out",
        existing_diff.to_str().unwrap(),
    ]);
    assert_eq!(clobber.status.code(), Some(4));
    assert!(text(&clobber.stderr).contains("VPX_PLAYFIELD_PREVIEW_OUTPUT_ERROR"));
    assert!(std::fs::read(existing_diff)? == b"existing");
    Ok(())
}

fn image_metrics_decode(path: &Path) -> anyhow::Result<image::RgbaImage> {
    Ok(image::open(path)?.to_rgba8())
}
