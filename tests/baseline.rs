//! Phase 01 capability baseline: both locked VPin readers must agree on a
//! generated table. The fixture is original and carries no donor content.
use anyhow::{Context, Result};
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use vpin::vpx::{
    self,
    collection::Collection,
    gameitem::{GameItemEnum, dragpoint::DragPoint, gate::Gate, kicker::Kicker, wall::Wall},
    material::Material,
    sound::{OutputTarget, SoundData, WaveForm},
};

fn fixture(path: &Path) -> Result<()> {
    vpx::new_minimal_vpx(path)?;
    let mut table = vpx::read(path)?;
    table.version = vpx::version::Version::new(1080);
    table.add_game_item(GameItemEnum::Gate(Gate {
        name: "Gate1".into(),
        height: 51.,
        length: 100.,
        show_bracket: true,
        is_visible: true,
        ..Default::default()
    }));
    table.add_game_item(GameItemEnum::Kicker(Kicker {
        name: "Kicker1".into(),
        ..Default::default()
    }));
    table.add_game_item(GameItemEnum::Wall(Wall {
        name: "Wall1".into(),
        is_top_bottom_visible: true,
        drag_points: [(0., 0.), (50., 50.), (0., 50.), (50., 0.)]
            .into_iter()
            .map(|(x, y)| DragPoint {
                x,
                y,
                smooth: false,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }));
    let mut material = Material::default();
    material.name = "ProbeMat".into();
    table.gamedata.materials = Some(vec![material]);
    table.collections.push(Collection {
        name: "ProbeCollection".into(),
        items: vec!["Wall1".to_string()],
        fire_events: true,
        stop_single_events: false,
        group_elements: false,
    });
    table.sounds.push(SoundData {
        name: "Bell".into(),
        path: "Bell.wav".into(),
        wave_form: WaveForm::default(),
        data: vec![0; 8],
        internal_name: String::new(),
        fade: 0,
        volume: 0,
        balance: 0,
        output_target: OutputTarget::Table,
    });
    table.gamedata.sounds_size = table.sounds.len() as u32;
    table.set_script("Sub Gate1_Hit()\r\nEnd Sub\r\n".into());
    vpx::write(path, &table)?;
    Ok(())
}

fn run(args: &[&str]) -> Result<(i32, String, String)> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .arg("--vpin-differential")
        .args(args)
        .output()?;
    Ok((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[test]
fn both_locked_readers_agree_on_a_generated_1080_table() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Baseline.vpx");
    fixture(&path)?;
    let before = fs::read(&path)?;
    let (code, stdout, stderr) = run(&[path.to_str().context("path")?])?;
    assert_eq!(code, 0, "{stderr}\n{stdout}");
    let report: Value = serde_json::from_str(&stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["outcome"], "identical");
    assert_eq!(report["fixture"]["format_version"], 1080);
    assert_eq!(report["fixture"]["unchanged"], true);
    assert_eq!(report["readers"]["native"], "vpin 0.42.0");
    assert!(
        report["readers"]["embedded"]
            .as_str()
            .is_some_and(|r| r.contains("0.40.6") && r.contains("0.43.1")),
        "{}",
        report["readers"]
    );
    assert_eq!(report["mismatches"].as_array().map(Vec::len), Some(0));
    assert!(report["first_mismatch"].is_null());
    assert_eq!(report["script"]["identical"], true);
    assert_eq!(report["compared"]["binary_hashes_equal"], true);
    assert!(report["compared"]["json_files"].as_u64().unwrap_or(0) >= 6);
    assert!(report["compared"]["json_fields"].as_u64().unwrap_or(0) >= 100);
    assert_eq!(
        report["integrity"]["mac_valid"], true,
        "{}",
        report["integrity"]
    );
    assert_eq!(report["integrity"]["verify_exit_code"], 0);
    assert_eq!(
        fs::read(&path)?,
        before,
        "fixture changed during comparison"
    );

    let (again_code, again, _) = run(&[path.to_str().context("path")?])?;
    assert_eq!(again_code, 0);
    assert_eq!(again, stdout, "report is not deterministic");
    Ok(())
}

#[test]
fn differential_writes_the_report_once_and_refuses_overwrite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Baseline.vpx");
    fixture(&path)?;
    let report = dir.path().join("report.json");
    let (code, stdout, stderr) = run(&[
        path.to_str().context("path")?,
        "--json",
        report.to_str().context("report")?,
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(fs::read_to_string(&report)?.trim(), stdout.trim());
    let (code, _, stderr) = run(&[
        path.to_str().context("path")?,
        "--json",
        report.to_str().context("report")?,
    ])?;
    assert_eq!(code, 4);
    assert!(stderr.contains("VPX_DIFFERENTIAL_OUTPUT_ERROR"), "{stderr}");
    Ok(())
}

#[test]
fn differential_rejects_missing_arguments_and_non_tables() -> Result<()> {
    let (code, _, stderr) = run(&[])?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("VPX_DIFFERENTIAL_INVALID_INPUT"),
        "{stderr}"
    );
    let dir = tempfile::tempdir()?;
    let broken = dir.path().join("broken.vpx");
    fs::write(&broken, b"not a compound file")?;
    let (code, _, stderr) = run(&[broken.to_str().context("path")?])?;
    assert_eq!(code, 4);
    assert!(
        stderr.contains("VPX_DIFFERENTIAL_EXECUTION_ERROR"),
        "{stderr}"
    );
    assert_eq!(fs::read(&broken)?, b"not a compound file");
    Ok(())
}
