//! CLI coverage for the Windows-dialect script lint
//! (`vpx-mcp --script-lint <table>` / `vpx_audit_script_dialect`).
//!
//! Every fixture is a generated table; no proprietary asset is used.
use std::path::PathBuf;
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

const TRAPPED_SCRIPT: &str = "Option Explicit\r\n\
Sub Shooter()\r\n\
  If ShooterSensed Then SoundPlungerReleaseBall Else SoundPlungerReleaseNoBall\r\n\
  If ShooterSensed Then a = 1 Else a = 2\r\n\
  Set mat = table.GetMaterial(\"m\", 1, 1, 1, 1, 1, 1, 1, ba, gl, cc)\r\n\
  x = ba And 255\r\n\
  Flasher1.filter = \"additive\"\r\n\
  vpmTimer.Add 500, \"Late\"\r\n\
End Sub\r\n\
Sub Shooter()\r\n\
End Sub\r\n\
Sub Bad(on)\r\n\
End Sub\r\n";

const CLEAN_SCRIPT: &str = "Option Explicit\r\n\
Sub Shooter()\r\n\
  If ShooterSensed Then\r\n\
    SoundPlungerReleaseBall\r\n\
  Else\r\n\
    SoundPlungerReleaseNoBall\r\n\
  End If\r\n\
  Flasher1.filter = \"Additive\"\r\n\
End Sub\r\n";

fn table(name: &str, script: &str, light: Option<&str>) -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    if let Some(light_name) = light {
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = light_name.to_string();
        vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
    }
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_SCRIPT_ROOTS")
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

fn rules_of(report: &serde_json::Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|finding| finding["rule"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn script_lint_reports_the_dialect_traps_with_fix_and_source() -> anyhow::Result<()> {
    let path = table("Trapped.vpx", TRAPPED_SCRIPT, Some("9_Rail"))?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    let rules = rules_of(&report);
    for expected in [
        "dialect.then-bare-else",
        "dialect.getmaterial-color-arith",
        "dialect.reserved-parameter",
        "script.duplicate-procedure",
        "script.vpmtimer-add",
        "script.flasher-filter-case",
        "object.name-identifier",
    ] {
        assert!(
            rules.contains(&expected.to_string()),
            "{expected} in {rules:?}"
        );
    }
    // The legal one-line assignment is not flagged: exactly one then-bare-else.
    assert_eq!(
        rules
            .iter()
            .filter(|rule| *rule == "dialect.then-bare-else")
            .count(),
        1,
        "{rules:?}"
    );
    let line = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["rule"] == "dialect.then-bare-else")
        .expect("then-bare-else finding");
    assert_eq!(line["line"], 3, "{line}");
    assert!(
        !line["fix"].as_str().unwrap_or_default().is_empty(),
        "{line}"
    );
    assert!(
        line["source"]
            .as_str()
            .unwrap_or_default()
            .contains("vbs_lint.py"),
        "{line}"
    );
    // globalplugin.vbs could not be consulted without VPX_SCRIPT_ROOTS.
    let not_run = report["rules_not_run"].as_array().expect("not run");
    assert_eq!(not_run.len(), 1, "{not_run:?}");
    assert_eq!(not_run[0]["rule"], "script.globalplugin-collision");
    assert!(!report["rules_run"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn a_clean_script_exits_zero_and_json_is_written_once() -> anyhow::Result<()> {
    let path = table("Clean.vpx", CLEAN_SCRIPT, Some("Flasher1"))?;
    let report_path = path.with_extension("lint.json");
    let output = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));
    assert!(report_path.is_file());
    let clobber = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(clobber.status.code(), Some(4), "{}", text(&clobber.stderr));
    assert!(text(&clobber.stderr).contains("VPX_SCRIPT_LINT_OUTPUT_ERROR"));
    Ok(())
}

#[test]
fn the_rule_table_can_be_listed() -> anyhow::Result<()> {
    let output = run(&["--script-lint", "--rules"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let table = json(&output);
    let rules = table["rules"].as_array().expect("rules");
    assert_eq!(rules.len(), 9, "{rules:?}");
    for rule in rules {
        assert!(!rule["id"].as_str().unwrap_or_default().is_empty());
        assert!(!rule["why"].as_str().unwrap_or_default().is_empty());
        assert!(!rule["fix"].as_str().unwrap_or_default().is_empty());
        assert!(!rule["source"].as_str().unwrap_or_default().is_empty());
    }
    assert!(
        table["note"]
            .as_str()
            .unwrap_or_default()
            .contains("licence")
    );
    Ok(())
}

#[test]
fn globalplugin_collisions_are_checked_when_script_roots_are_set() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("globalplugin.vbs"),
        "Sub Shared()\r\nEnd Sub\r\n",
    )?;
    let path = table("Shared.vpx", "Sub Shared()\r\nEnd Sub\r\n", None)?;
    let roots = serde_json::json!({ "app": dir.path().display().to_string() });
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(path.to_str().unwrap())
        .env("VPX_SCRIPT_ROOTS", roots.to_string())
        .output()?;
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    assert!(
        rules_of(&report).contains(&"script.globalplugin-collision".to_string()),
        "{report}"
    );
    assert!(
        report["rules_not_run"].as_array().unwrap().is_empty(),
        "{report}"
    );
    Ok(())
}

#[test]
fn script_lint_rejects_invalid_input() {
    let none = run(&["--script-lint"]);
    assert_eq!(none.status.code(), Some(2));
    assert!(text(&none.stderr).contains("VPX_SCRIPT_LINT_INVALID_INPUT"));
    let unknown = run(&["--script-lint", "--bogus"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(text(&unknown.stderr).contains("unknown option"));
    let missing = run(&["--script-lint", "no-such-table.vpx"]);
    assert_eq!(missing.status.code(), Some(4));
    assert!(text(&missing.stderr).contains("VPX_SCRIPT_LINT_EXECUTION_ERROR"));
}
