//! CLI coverage for the VPW table-conventions audit
//! (`vpx-mcp --table-conventions <table>` / `vpx_audit_table_conventions`).
//!
//! Every fixture is a generated table; no proprietary asset is used.
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn table(
    timers: &[(&str, i32, Option<&str>)],
    flashers: &[&str],
    script: &str,
) -> anyhow::Result<std::path::PathBuf> {
    use vpin::vpx::gameitem::{GameItemEnum, flasher::Flasher, timer::Timer};
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join("Conventions.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    for (name, interval, layer) in timers {
        let mut timer = Timer::default();
        timer.name = (*name).to_string();
        timer.timer.interval = *interval;
        timer.editor_layer_name = layer.map(str::to_string);
        vpx.add_game_item(GameItemEnum::Timer(timer));
    }
    for name in flashers {
        let mut flasher = Flasher::default();
        flasher.name = (*name).to_string();
        vpx.add_game_item(GameItemEnum::Flasher(flasher));
    }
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

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", text(&output.stdout)))
}

fn findings_of<'a>(report: &'a serde_json::Value, rule: &str) -> Vec<&'a serde_json::Value> {
    report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|finding| finding["rule"] == rule)
        .collect()
}

#[test]
fn conventions_report_timer_layer_and_flasher_findings() -> anyhow::Result<()> {
    let path = table(
        &[
            ("GameTimer", 10, None),
            ("FastTimer", 1, Some("Timers")),
            ("LooseTimer", 5, Some("Lights")),
        ],
        &["f109", "f125"],
        "Sub Init()\r\n  SolCallback(9) = \"SolLFlipper\"\r\nEnd Sub\r\n",
    )?;
    let output = run(&["--table-conventions", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["timers"], 3);
    assert_eq!(report["flashers"], 2);

    let interval_one = findings_of(&report, "timer.interval-one");
    assert_eq!(interval_one.len(), 1, "{report}");
    assert_eq!(interval_one[0]["object"], "FastTimer");
    assert_eq!(interval_one[0]["severity"], "warning");

    let sub_frame = findings_of(&report, "timer.sub-frame-period");
    assert_eq!(sub_frame.len(), 1, "{report}");
    assert_eq!(sub_frame[0]["object"], "LooseTimer");
    assert_eq!(sub_frame[0]["severity"], "info");

    let layer = findings_of(&report, "layer.timer-outside-timer-layer");
    assert_eq!(layer.len(), 1, "{report}");
    assert_eq!(layer[0]["object"], "LooseTimer");
    assert!(layer[0]["message"].as_str().unwrap().contains("Lights"));

    let naming = findings_of(&report, "naming.flasher-solenoid");
    assert_eq!(naming.len(), 1, "{report}");
    assert_eq!(naming[0]["object"], "f125");
    assert_eq!(naming[0]["severity"], "info");
    assert!(!naming[0]["source"].as_str().unwrap_or_default().is_empty());

    for rule in [
        "timer.interval-one",
        "timer.sub-frame-period",
        "layer.timer-outside-timer-layer",
        "naming.flasher-solenoid",
    ] {
        assert!(
            report["rules_run"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == rule),
            "{rule} not in rules_run: {report}"
        );
    }
    assert_eq!(report["rules_not_run"].as_array().map(Vec::len), Some(0));
    Ok(())
}

#[test]
fn rules_that_could_not_run_say_why() -> anyhow::Result<()> {
    // No timers and no flashers.
    let bare = table(&[], &[], "")?;
    let output = run(&["--table-conventions", bare.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    let not_run: Vec<&str> = report["rules_not_run"]
        .as_array()
        .expect("rules_not_run")
        .iter()
        .map(|entry| entry["rule"].as_str().unwrap_or_default())
        .collect();
    assert!(
        not_run.contains(&"layer.timer-outside-timer-layer"),
        "{not_run:?}"
    );
    assert!(not_run.contains(&"naming.flasher-solenoid"), "{not_run:?}");

    // A flasher but no SolCallback registration.
    let no_script = table(&[("GameTimer", 10, None)], &["f109"], "")?;
    let output = run(&["--table-conventions", no_script.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert!(
        report["rules_not_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["rule"] == "naming.flasher-solenoid"
                && entry["reason"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("SolCallback")),
        "{report}"
    );
    Ok(())
}

#[test]
fn the_rule_table_can_be_listed_and_input_is_validated() -> anyhow::Result<()> {
    let rules = run(&["--table-conventions", "--rules"]);
    assert_eq!(rules.status.code(), Some(0), "{}", text(&rules.stderr));
    let table = json(&rules);
    assert_eq!(table["rules"].as_array().map(Vec::len), Some(4));
    assert!(
        table["note"]
            .as_str()
            .unwrap_or_default()
            .contains("licence")
    );

    let none = run(&["--table-conventions"]);
    assert_eq!(none.status.code(), Some(2));
    assert!(text(&none.stderr).contains("VPX_TABLE_CONVENTIONS_INVALID_INPUT"));
    let missing = run(&["--table-conventions", "no-such-table.vpx"]);
    assert_eq!(missing.status.code(), Some(4));
    assert!(text(&missing.stderr).contains("VPX_TABLE_CONVENTIONS_EXECUTION_ERROR"));
    Ok(())
}
