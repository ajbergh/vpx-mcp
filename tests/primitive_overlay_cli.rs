//! CLI integration coverage for `--primitive-validate` and
//! `--overlay-objects` using small generated OBJ, PNG and VPX fixtures.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use vpin::vpx::gameitem::GameItemEnum;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_TABLES_ROOT")
        .env_remove("VPX_ASSETS_ROOT")
        .env_remove("VPX_OUTPUT_ROOT")
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not JSON: {error}\nstdout={}\nstderr={}",
            text(&output.stdout),
            text(&output.stderr)
        )
    })
}

const TRIANGLE: &str =
    "v 0 0 0\nv 2 0 0\nv 0 3 4\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n";

#[test]
fn primitive_validate_cli_reports_json_and_exit_codes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let obj = dir.path().join("part.obj");
    std::fs::write(&obj, TRIANGLE)?;
    std::fs::write(
        dir.path().join("part.json"),
        r#"{"texture":"atlas.png","atlas":{"image":"atlas.png"}}"#,
    )?;
    let textures = dir.path().join("textures");
    std::fs::create_dir(&textures)?;
    std::fs::write(textures.join("atlas.png"), b"fixture")?;

    let output = run(&[
        "--primitive-validate",
        obj.to_str().unwrap(),
        "--textures",
        textures.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["valid"], true);
    assert_eq!(report["counts"]["vertices"], 3);
    assert_eq!(report["counts"]["faces"], 1);
    assert_eq!(report["counts"]["normals"], 1);
    assert_eq!(report["counts"]["uvs"], 3);
    assert_eq!(report["bounds"]["min"], serde_json::json!([0.0, 0.0, 0.0]));
    assert_eq!(report["bounds"]["max"], serde_json::json!([2.0, 3.0, 4.0]));
    assert_eq!(report["size"], serde_json::json!([2.0, 3.0, 4.0]));
    assert_eq!(report["center"], serde_json::json!([1.0, 1.5, 2.0]));
    assert_eq!(
        report["pivot_suggestion"]["translation_to_origin"],
        serde_json::json!([-1.0, -1.5, -2.0])
    );
    assert_eq!(report["topology"]["open_edges"], 3);
    assert_eq!(report["metadata"]["present"], true);
    assert_eq!(report["textures"]["missing"], serde_json::json!([]));
    let first_stdout = text(&output.stdout);
    let second = run(&[
        "--primitive-validate",
        obj.to_str().unwrap(),
        "--textures",
        textures.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(first_stdout, text(&second.stdout), "deterministic JSON");

    std::fs::remove_file(textures.join("atlas.png"))?;
    let invalid_texture = run(&[
        "--primitive-validate",
        obj.to_str().unwrap(),
        "--textures",
        textures.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(invalid_texture.status.code(), Some(2));
    let report = json(&invalid_texture);
    assert_eq!(report["valid"], false);
    assert_eq!(
        report["textures"]["missing"],
        serde_json::json!(["atlas.png"])
    );

    let bad = dir.path().join("bad.obj");
    std::fs::write(&bad, "not an obj\n")?;
    let output = run(&["--primitive-validate", bad.to_str().unwrap(), "--json"]);
    assert_eq!(output.status.code(), Some(2));

    let missing = dir.path().join("missing.obj");
    let output = run(&["--primitive-validate", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    Ok(())
}

fn write_table(path: &Path) -> anyhow::Result<()> {
    vpin::vpx::new_minimal_vpx(path)?;
    let mut table = vpin::vpx::read(path)?;
    table.gamedata.left = 0.0;
    table.gamedata.top = 0.0;
    table.gamedata.right = 100.0;
    table.gamedata.bottom = 200.0;
    let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
    trigger.name = "Sw13".to_string();
    trigger.center.x = 50.0;
    trigger.center.y = 100.0;
    trigger.radius = 10.0;
    table.add_game_item(GameItemEnum::Trigger(trigger));
    let mut light = vpin::vpx::gameitem::light::Light::default();
    light.name = "L41".to_string();
    light.center.x = 20.0;
    light.center.y = 180.0;
    table.add_game_item(GameItemEnum::Light(light));
    vpin::vpx::write(path, &table)?;
    Ok(())
}

#[test]
fn overlay_objects_cli_writes_png_summary_and_refuses_clobber() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = dir.path().join("Overlay.vpx");
    write_table(&table)?;
    let image = dir.path().join("playfield.png");
    image::RgbaImage::from_pixel(100, 200, image::Rgba([20, 40, 60, 255])).save(&image)?;
    let out = dir.path().join("overlay.png");
    let output = run(&[
        "--overlay-objects",
        table.to_str().unwrap(),
        "--image",
        image.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let summary = json(&output);
    assert_eq!(summary["schema_version"], 1);
    assert_eq!(summary["table"]["width"], 100.0);
    assert_eq!(summary["table"]["height"], 200.0);
    assert_eq!(summary["output"]["width"], 100);
    assert_eq!(summary["output"]["height"], 200);
    assert_eq!(summary["counts"]["markers_rendered"], 2);
    assert_eq!(summary["counts"]["truncated"], false);
    assert_eq!(summary["markers"][0]["name"], "Sw13");
    assert_eq!(summary["markers"][0]["pixel_x"], 50);
    assert_eq!(summary["markers"][0]["pixel_y"], 100);
    assert!(out.is_file());
    let decoded = image::open(&out)?;
    assert_eq!((decoded.width(), decoded.height()), (100, 200));
    let before = std::fs::read(&out)?;

    let clobber = run(&[
        "--overlay-objects",
        table.to_str().unwrap(),
        "--image",
        image.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(clobber.status.code(), Some(4));
    assert_eq!(std::fs::read(&out)?, before, "existing output untouched");

    let filtered_out = dir.path().join("filtered.png");
    let filtered = run(&[
        "--overlay-objects",
        table.to_str().unwrap(),
        "--image",
        image.to_str().unwrap(),
        "--out",
        filtered_out.to_str().unwrap(),
        "--types",
        "trigger",
        "--json",
    ]);
    assert_eq!(filtered.status.code(), Some(0));
    let summary = json(&filtered);
    assert_eq!(summary["counts"]["markers_rendered"], 1);
    assert_eq!(summary["markers"][0]["type"], "Trigger");

    let missing_image = dir.path().join("missing.png");
    let output = run(&[
        "--overlay-objects",
        table.to_str().unwrap(),
        "--image",
        missing_image.to_str().unwrap(),
        "--out",
        dir.path().join("never.png").to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    Ok(())
}

#[test]
fn overlay_objects_cli_accepts_relative_table_through_tables_root() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = dir.path().join("Overlay.vpx");
    write_table(&table)?;
    let elsewhere = tempfile::tempdir()?;
    let image = elsewhere.path().join("pf.png");
    image::RgbaImage::from_pixel(80, 160, image::Rgba([10, 20, 30, 255])).save(&image)?;
    let out: PathBuf = elsewhere.path().join("out.png");
    let output = Command::new(binary())
        .args([
            "--overlay-objects",
            "Overlay.vpx",
            "--image",
            image.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--json",
        ])
        .env("VPX_TABLES_ROOT", dir.path())
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(out.is_file());
    Ok(())
}
