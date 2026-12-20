//! Six binary-dependent deltas on one generated 1080 table.
//! The opt-in reference check is development-only and accepts no table inputs.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use vpin::vpx::{
    self,
    gameitem::{GameItemEnum, dragpoint::DragPoint, gate::Gate, kicker::Kicker, wall::Wall},
    sound::{OutputTarget, SoundData, WaveForm},
};

const CHECKS: [&str; 6] = [
    "compressed-overlap",
    "gate-clearance",
    "kicker-surface",
    "short-timer",
    "wall-crossing",
    "wav-retrigger",
];

fn fixture(path: &Path) -> Result<()> {
    vpx::new_minimal_vpx(path)?;
    let mut table = vpx::read(path)?;
    table.version = vpx::version::Version::new(1080);
    let mut gate = Gate {
        name: "Gate1".into(),
        height: 51.,
        length: 100.,
        show_bracket: true,
        is_visible: true,
        ..Default::default()
    };
    gate.timer.is_enabled = true;
    gate.timer.interval = 16;
    let kicker = Kicker {
        name: "Kicker1".into(),
        surface: "Raised".into(),
        legacy_mode: false,
        fall_through: false,
        ..Default::default()
    };
    let wall = Wall {
        name: "Raised".into(),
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
    };
    table.add_game_item(GameItemEnum::Gate(gate));
    table.add_game_item(GameItemEnum::Kicker(kicker));
    table.add_game_item(GameItemEnum::Wall(wall));
    for (name, ext) in [("Bell", "wav"), ("Voice", "mp3")] {
        // Sound checks operate on metadata. The payload is inert.
        table.sounds.push(SoundData {
            name: name.into(),
            path: format!("{name}.{ext}"),
            wave_form: WaveForm::default(),
            data: vec![0; 8],
            internal_name: String::new(),
            fade: 0,
            volume: 0,
            balance: 0,
            output_target: OutputTarget::Table,
        });
    }
    table.gamedata.sounds_size = 2;
    table.set_script(
        "Sub Gate1_Hit()\r\nPlaySound \"Bell\"\r\nPlaySound \"Voice\"\r\nEnd Sub\r\n".into(),
    );
    vpx::write(path, &table)?;
    Ok(())
}

fn rust_scan(root: &Path) -> Result<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .arg("--analyze-compatibility")
        .env("VPX_TABLES_ROOT", root)
        .env(
            "VPX_SCRIPT_ROOTS",
            json!({"app":root.join("app"),"pref":root.join("pref")}).to_string(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(
        json!({
            "schema_version":1,"path":"Test.vpx","detectors":CHECKS,
            "profiles":[{"id":"desktop","player_build":7328,"platform":"windows",
                         "application_root":"app","preferences_root":"pref"}],
        })
        .to_string()
        .as_bytes(),
    )?;
    let result = child.wait_with_output()?;
    let report: Value = serde_json::from_slice(&result.stdout)?;
    assert!(result.status.success(), "{report}");
    Ok(report)
}

fn verify(reference: Option<&Path>) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir_all(root.join("app/scripts"))?;
    fs::create_dir(root.join("pref"))?;
    let path = root.join("Test.vpx");
    fixture(&path)?;
    let before = fs::read(&path)?;
    let expected = BTreeSet::from(CHECKS);
    if let Some(exe) = reference {
        let output = Command::new(exe)
            .args(["scan", "-deep", "-audio", "-verify"])
            .arg(&path)
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: Value = serde_json::from_slice(&output.stdout)?;
        let deltas = result["tables"][0]["version_delta"].as_object().unwrap();
        assert_eq!(
            deltas.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            expected
        );
    }
    let report = rust_scan(root)?;
    assert_eq!(report, rust_scan(root)?);
    let snap = &report["profiles"][0]["snapshot"];
    assert_eq!(snap["checks"].as_array().unwrap().len(), CHECKS.len());
    let found = snap["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["check_id"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(found, expected);
    assert_eq!(fs::read(path)?, before);
    Ok(())
}

#[test]
fn generated_binary_deltas() -> Result<()> {
    verify(None)
}

#[test]
#[ignore = "requires an explicitly trusted pinned upstream reference executable"]
fn compare_binary_deltas_with_reference() -> Result<()> {
    let path = env::var_os("VPXCOMPAT_REFERENCE").context("set VPXCOMPAT_REFERENCE")?;
    verify(Some(&Path::new(&path).canonicalize()?))
}
