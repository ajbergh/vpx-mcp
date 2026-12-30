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
Dim ShooterSensed\r\n\
Sub Shooter()\r\n\
  If ShooterSensed Then\r\n\
    SoundPlungerReleaseBall\r\n\
  Else\r\n\
    SoundPlungerReleaseNoBall\r\n\
  End If\r\n\
  Flasher1.filter = \"Additive\"\r\n\
End Sub\r\n";

fn table(name: &str, script: &str, light: Option<&str>) -> anyhow::Result<PathBuf> {
    table_with_items(
        name,
        script,
        &light.into_iter().collect::<Vec<_>>(),
        &[],
        &[],
        &[],
        &[],
    )
}

fn table_with_items(
    name: &str,
    script: &str,
    lights: &[&str],
    timers: &[&str],
    triggers: &[&str],
    bumpers: &[&str],
    spinners: &[&str],
) -> anyhow::Result<PathBuf> {
    use vpin::vpx::gameitem::GameItemEnum;
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    for light_name in lights {
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = (*light_name).to_string();
        vpx.add_game_item(GameItemEnum::Light(light));
    }
    for timer_name in timers {
        let mut timer = vpin::vpx::gameitem::timer::Timer::default();
        timer.name = (*timer_name).to_string();
        vpx.add_game_item(GameItemEnum::Timer(timer));
    }
    for trigger_name in triggers {
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = (*trigger_name).to_string();
        vpx.add_game_item(GameItemEnum::Trigger(trigger));
    }
    for bumper_name in bumpers {
        let mut bumper = vpin::vpx::gameitem::bumper::Bumper::default();
        bumper.name = (*bumper_name).to_string();
        vpx.add_game_item(GameItemEnum::Bumper(bumper));
    }
    for spinner_name in spinners {
        let mut spinner = vpin::vpx::gameitem::spinner::Spinner::default();
        spinner.name = (*spinner_name).to_string();
        vpx.add_game_item(GameItemEnum::Spinner(spinner));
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
    // The configured-script rules could not be consulted without VPX_SCRIPT_ROOTS.
    let not_run = report["rules_not_run"].as_array().expect("not run");
    assert_eq!(not_run.len(), 3, "{not_run:?}");
    let not_run_rules: Vec<&str> = not_run
        .iter()
        .map(|entry| entry["rule"].as_str().unwrap_or_default())
        .collect();
    assert!(not_run_rules.contains(&"script.globalplugin-collision"));
    assert!(not_run_rules.contains(&"script.core-vbs-collision"));
    assert!(not_run_rules.contains(&"script.solcallback-builtin-collision"));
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
    assert_eq!(rules.len(), 20, "{rules:?}");
    assert!(
        rules
            .iter()
            .any(|rule| rule["id"] == "script.core-vbs-collision")
    );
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
    std::fs::write(
        dir.path().join("core.vbs"),
        "Sub CoreHelper()\r\nEnd Sub\r\n",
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
fn core_system_script_collisions_name_the_script_and_signature() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("globalplugin.vbs"), "")?;
    std::fs::write(
        dir.path().join("core.vbs"),
        "Sub SolAutoPlunger(p, e)\r\nEnd Sub\r\nSub SameSignature(a, b)\r\nEnd Sub\r\n",
    )?;
    std::fs::write(
        dir.path().join("spike2.vbs"),
        "Sub SpikeHelper(x)\r\nEnd Sub\r\n",
    )?;
    std::fs::write(
        dir.path().join("VPMKeys.vbs"),
        "Sub KeyHelper(x, y)\r\nEnd Sub\r\n",
    )?;
    let script = "Sub SolAutoPlunger(Enabled)\r\nEnd Sub\r\n\
Sub SameSignature(first, second)\r\nEnd Sub\r\n\
Sub SpikeHelper()\r\nEnd Sub\r\n\
Sub KeyHelper(only)\r\nEnd Sub\r\n";
    let path = table("Collisions.vpx", script, None)?;
    let roots = serde_json::json!({ "app": dir.path().display().to_string() });
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(path.to_str().unwrap())
        .env("VPX_SCRIPT_ROOTS", roots.to_string())
        .output()?;
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let findings: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|finding| finding["rule"] == "script.core-vbs-collision")
        .collect();
    assert_eq!(findings.len(), 4, "{report}");
    let mismatch = findings
        .iter()
        .find(|finding| finding["line"] == 1)
        .expect("SolAutoPlunger finding");
    let message = mismatch["message"].as_str().unwrap_or_default();
    assert!(message.contains("core.vbs"), "{message}");
    assert!(message.contains("(p, e)"), "{message}");
    assert!(message.contains("(Enabled)"), "{message}");
    assert!(message.contains("Wrong number of arguments"), "{message}");
    let same = findings
        .iter()
        .find(|finding| finding["line"] == 3)
        .expect("SameSignature finding");
    assert!(
        same["message"]
            .as_str()
            .unwrap_or_default()
            .contains("same signature"),
        "{same}"
    );
    assert!(
        findings.iter().any(|finding| finding["message"]
            .as_str()
            .unwrap_or_default()
            .contains("spike2.vbs")),
        "{findings:?}"
    );
    assert!(
        findings.iter().any(|finding| finding["message"]
            .as_str()
            .unwrap_or_default()
            .contains("VPMKeys.vbs")),
        "{findings:?}"
    );
    assert!(
        report["rules_not_run"].as_array().unwrap().is_empty(),
        "{report}"
    );
    Ok(())
}

#[test]
fn latin1_core_script_still_reports_collisions_and_sixteen_root_limit_is_reported()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    // A Windows-1252/ Latin-1 comment byte must not make the rule fail open.
    let mut core = Vec::new();
    core.extend_from_slice(b"' caf\xe9\r\nSub SolAutoPlunger(p, e)\r\nEnd Sub\r\n");
    std::fs::write(dir.path().join("core.vbs"), &core)?;
    let path = table(
        "Latin1.vpx",
        "Sub SolAutoPlunger(Enabled)\r\nEnd Sub\r\n",
        None,
    )?;
    let roots = serde_json::json!({ "app": dir.path().display().to_string() });
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(path.to_str().unwrap())
        .env("VPX_SCRIPT_ROOTS", roots.to_string())
        .output()?;
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    assert!(
        rules_of(&report).contains(&"script.core-vbs-collision".to_string()),
        "{report}"
    );

    // More than 16 aliases is refused with a reason instead of silently
    // scanning an alphabetical subset.
    let mut many = serde_json::Map::new();
    for index in 0..17 {
        many.insert(
            format!("alias{index:02}"),
            serde_json::Value::String(format!("C:/roots/{index}")),
        );
    }
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(path.to_str().unwrap())
        .env(
            "VPX_SCRIPT_ROOTS",
            serde_json::Value::Object(many).to_string(),
        )
        .output()?;
    let report = json(&output);
    let reasons: Vec<&str> = report["rules_not_run"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["reason"].as_str())
        .collect();
    assert!(
        reasons.iter().any(|reason| reason.contains("at most 16")),
        "{reasons:?}"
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
    assert_eq!(missing.status.code(), Some(2));
    assert!(text(&missing.stderr).contains("VPX_SCRIPT_LINT_INVALID_INPUT"));
}

#[test]
fn class_scoped_methods_do_not_collide_with_globals_or_core_scripts() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("globalplugin.vbs"),
        "Sub Class_Initialize()\r\nEnd Sub\r\nSub SharedMethod()\r\nEnd Sub\r\n",
    )?;
    std::fs::write(
        dir.path().join("core.vbs"),
        "Sub Class_Initialize()\r\nEnd Sub\r\nSub SharedMethod()\r\nEnd Sub\r\n",
    )?;
    let script = "Class FirstClass\r\n\
  Private Sub Class_Initialize()\r\n\
  End Sub\r\n\
  Sub SharedMethod()\r\n\
  End Sub\r\n\
  Sub Twice()\r\n\
  End Sub\r\n\
  Sub Twice()\r\n\
  End Sub\r\n\
End Class\r\n\
Class SecondClass\r\n\
  Private Sub Class_Initialize()\r\n\
  End Sub\r\n\
  Sub SharedMethod()\r\n\
  End Sub\r\n\
End Class\r\n";
    let path = table("Classes.vpx", script, None)?;
    let roots = serde_json::json!({ "app": dir.path().display().to_string() });
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(path.to_str().unwrap())
        .env("VPX_SCRIPT_ROOTS", roots.to_string())
        .output()?;
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let rules = rules_of(&report);
    assert!(
        !rules.iter().any(|rule| rule == "script.core-vbs-collision"),
        "{report}"
    );
    assert!(
        !rules
            .iter()
            .any(|rule| rule == "script.globalplugin-collision"),
        "{report}"
    );
    let duplicates: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.duplicate-procedure")
        .collect();
    assert_eq!(duplicates.len(), 1, "{report}");
    assert_eq!(duplicates[0]["line"], 8, "{duplicates:?}");
    assert_eq!(report["summary"]["warning"], 1, "{report}");
    Ok(())
}

#[test]
fn script_lint_baseline_exclusions_and_severity_overrides_support_ci_checks() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let base_script =
        "Sub Trap()\r\n  vpmTimer.Add 500, \"Late\"\r\nEnd Sub\r\nSub Trap()\r\nEnd Sub\r\n";
    let path = table_with_items(
        "Baseline.vpx",
        base_script,
        &[],
        &["PulseTimer"],
        &[],
        &[],
        &[],
    )?;
    let baseline_path = dir.path().join("lint.baseline.json");
    let first = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--json",
        baseline_path.to_str().unwrap(),
    ]);
    assert_eq!(first.status.code(), Some(3), "{}", text(&first.stderr));
    let first_report = json(&first);
    assert_eq!(first_report["findings"].as_array().unwrap().len(), 2);
    assert_eq!(first_report["summary"]["total"], 2, "{first_report}");
    assert_eq!(first_report["summary"]["warning"], 2, "{first_report}");

    // No new findings: exit 0 while keeping existing counts.
    let clean = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--baseline",
        baseline_path.to_str().unwrap(),
    ]);
    assert_eq!(clean.status.code(), Some(0), "{}", text(&clean.stderr));
    let clean_report = json(&clean);
    assert_eq!(
        clean_report["baseline"]["new_findings"], 0,
        "{clean_report}"
    );
    assert_eq!(
        clean_report["baseline"]["existing_findings"], 2,
        "{clean_report}"
    );
    assert_eq!(
        clean_report["baseline"]["resolved_findings"], 0,
        "{clean_report}"
    );
    assert!(
        clean_report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding["baseline_state"] == "existing")
    );

    // A new trap fails the baseline gate and --new-only returns just it.
    let new_script = format!("{base_script}Flasher1.filter = \"additive\"\r\n");
    let new_path = table_with_items(
        "NewTrap.vpx",
        &new_script,
        &[],
        &["PulseTimer"],
        &[],
        &[],
        &[],
    )?;
    let failing = run(&[
        "--script-lint",
        new_path.to_str().unwrap(),
        "--baseline",
        baseline_path.to_str().unwrap(),
    ]);
    assert_eq!(failing.status.code(), Some(3), "{}", text(&failing.stderr));
    let failing_report = json(&failing);
    assert_eq!(
        failing_report["baseline"]["new_findings"], 1,
        "{failing_report}"
    );
    assert_eq!(
        failing_report["baseline"]["existing_findings"], 2,
        "{failing_report}"
    );
    let new_only = run(&[
        "--script-lint",
        new_path.to_str().unwrap(),
        "--baseline",
        baseline_path.to_str().unwrap(),
        "--new-only",
    ]);
    assert_eq!(
        new_only.status.code(),
        Some(3),
        "{}",
        text(&new_only.stderr)
    );
    let new_only_report = json(&new_only);
    let findings = new_only_report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{new_only_report}");
    assert_eq!(
        findings[0]["rule"], "script.flasher-filter-case",
        "{findings:?}"
    );
    assert_eq!(findings[0]["baseline_state"], "new", "{findings:?}");

    // Exclusions and severity overrides change findings and summary counts.
    let overridden = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--exclude",
        "script.duplicate-procedure",
        "--severity",
        "script.vpmtimer-add=info",
    ]);
    assert_eq!(
        overridden.status.code(),
        Some(3),
        "{}",
        text(&overridden.stderr)
    );
    let report = json(&overridden);
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["rule"], "script.vpmtimer-add", "{findings:?}");
    assert_eq!(findings[0]["severity"], "info", "{findings:?}");
    assert_eq!(report["summary"]["info"], 1, "{report}");
    assert_eq!(report["summary"]["warning"], 0, "{report}");
    assert_eq!(report["summary"]["excluded"], 1, "{report}");

    let bad_rule = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--exclude",
        "no.such-rule",
    ]);
    assert_eq!(
        bad_rule.status.code(),
        Some(2),
        "{}",
        text(&bad_rule.stderr)
    );
    let bad_level = run(&[
        "--script-lint",
        path.to_str().unwrap(),
        "--severity",
        "script.vpmtimer-add=loud",
    ]);
    assert_eq!(
        bad_level.status.code(),
        Some(2),
        "{}",
        text(&bad_level.stderr)
    );
    Ok(())
}

#[test]
fn timer_references_require_matching_timer_items() -> anyhow::Result<()> {
    let script = "Const cGameName = \"rom\"\r\n\
Sub Foo_Timer()\r\nEnd Sub\r\n\
Sub Init()\r\n  vpmTimer.PulseSw 1\r\n  Bar.Interval = 100\r\nEnd Sub\r\n";
    let missing = table_with_items("NoTimers.vpx", script, &[], &[], &[], &[], &[])?;
    let output = run(&["--script-lint", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let timer_findings: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.timer-missing")
        .collect();
    assert_eq!(timer_findings.len(), 3, "{report}");
    assert!(
        timer_findings
            .iter()
            .any(|finding| finding["object"] == "PulseTimer"
                && finding["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("This table has no timer named PulseTimer")),
        "{timer_findings:?}"
    );
    assert!(
        timer_findings
            .iter()
            .any(|finding| finding["object"] == "Foo" && finding["line"] == 2),
        "{timer_findings:?}"
    );
    assert!(
        timer_findings
            .iter()
            .any(|finding| finding["object"] == "Bar" && finding["line"] == 6),
        "{timer_findings:?}"
    );

    // With the stored Timer items the same script is clean.
    let complete = table_with_items(
        "HasTimers.vpx",
        script,
        &[],
        &["Foo", "PulseTimer", "Bar"],
        &[],
        &[],
        &[],
    )?;
    let output = run(&["--script-lint", complete.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["findings"].as_array().unwrap().len(), 0, "{report}");
    Ok(())
}

#[test]
fn solcallback_handlers_colliding_with_system_builtins_are_reported_without_duplicates()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("globalplugin.vbs"), "")?;
    std::fs::write(
        dir.path().join("core.vbs"),
        "Sub SolLFlipper(ByVal state)\r\nEnd Sub\r\nSub OwnHelper(x)\r\nEnd Sub\r\n",
    )?;
    let script = "Sub Init()\r\n\
  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  SolCallback(1) = \"SolLFlipper\"\r\n\
  SolCallback(2) = \"TableOnly\"\r\n\
End Sub\r\n";
    let path = table_with_items("Callbacks.vpx", script, &[], &[], &[], &[], &[])?;
    let roots = serde_json::json!({ "app": dir.path().display().to_string() });
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(path.to_str().unwrap())
        .env("VPX_SCRIPT_ROOTS", roots.to_string())
        .output()?;
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let collisions: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.solcallback-builtin-collision")
        .collect();
    assert_eq!(collisions.len(), 1, "{report}");
    assert_eq!(collisions[0]["object"], "SolLFlipper", "{collisions:?}");
    assert_eq!(collisions[0]["line"], 3, "{collisions:?}");
    assert!(
        collisions[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("core.vbs"),
        "{collisions:?}"
    );

    // A table-declared routine is already handled by script.core-vbs-collision,
    // so the callback rule does not duplicate it.
    let declared = table_with_items(
        "Declared.vpx",
        "Sub SolLFlipper(state)\r\nEnd Sub\r\n\
Sub Init()\r\n  SolCallback(1) = \"SolLFlipper\"\r\nEnd Sub\r\n",
        &[],
        &[],
        &[],
        &[],
        &[],
    )?;
    let output = Command::new(binary())
        .arg("--script-lint")
        .arg(declared.to_str().unwrap())
        .env("VPX_SCRIPT_ROOTS", roots.to_string())
        .output()?;
    let report = json(&output);
    let rules = rules_of(&report);
    assert!(
        !rules
            .iter()
            .any(|rule| rule == "script.solcallback-builtin-collision"),
        "{report}"
    );
    assert!(
        rules.iter().any(|rule| rule == "script.core-vbs-collision"),
        "{report}"
    );
    Ok(())
}

#[test]
fn handlers_must_match_table_objects_and_unreferenced_geometry_is_info() -> anyhow::Result<()> {
    let script = "Sub sw1_Hit()\r\nEnd Sub\r\n\
Sub Missing_Hit()\r\nEnd Sub\r\n\
Sub Ghost_UnHit()\r\nEnd Sub\r\n\
Sub Sling1_Slingshot()\r\nEnd Sub\r\n\
Sub Spin1_Spin()\r\nEnd Sub\r\n";
    let path = table_with_items(
        "Handlers.vpx",
        script,
        &[],
        &[],
        &["Sw1"],
        &["Bumper1"],
        &[],
    )?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let missing: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.handler-object-missing")
        .collect();
    assert_eq!(missing.len(), 4, "{report}");
    assert!(
        missing
            .iter()
            .any(|finding| finding["object"] == "Missing" && finding["line"] == 3),
        "{missing:?}"
    );
    assert!(
        missing.iter().all(|finding| finding["object"] != "sw1"),
        "{missing:?}"
    );
    let unreferenced: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "object.unreferenced-event-geometry")
        .collect();
    assert_eq!(unreferenced.len(), 1, "{report}");
    assert_eq!(unreferenced[0]["object"], "Bumper1", "{unreferenced:?}");
    assert_eq!(unreferenced[0]["severity"], "info");

    // Matching objects and a referenced bumper make a clean control.
    let clean_script = "Sub sw1_Hit()\r\nEnd Sub\r\n\
Sub Sling1_Slingshot()\r\nEnd Sub\r\n\
Sub Spin1_Spin()\r\nEnd Sub\r\n\
Sub Init()\r\n  Bumper1.Visible = True\r\nEnd Sub\r\n";
    let clean = table_with_items(
        "CleanHandlers.vpx",
        clean_script,
        &[],
        &[],
        &["Sw1", "Sling1"],
        &["Bumper1"],
        &["Spin1"],
    )?;
    let output = run(&["--script-lint", clean.to_str().unwrap()]);
    let report = json(&output);
    let rules = rules_of(&report);
    assert!(
        !rules
            .iter()
            .any(|rule| rule == "script.handler-object-missing"),
        "{report}"
    );
    assert!(
        !rules
            .iter()
            .any(|rule| rule == "object.unreferenced-event-geometry"),
        "{report}"
    );
    Ok(())
}

#[test]
fn vpm_options_after_controller_initialization_are_reported() -> anyhow::Result<()> {
    let late = "Option Explicit\r\n\
Const cGameName = \"rom\"\r\n\
Sub Init()\r\n\
  Controller.GameName = cGameName\r\n\
  UseLamps = True\r\n\
  UseSolenoids = 2\r\n\
End Sub\r\n";
    let path = table_with_items("LateOptions.vpx", late, &[], &[], &[], &[], &[])?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let ordering: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.vpm-option-order")
        .collect();
    assert_eq!(ordering.len(), 2, "{report}");
    assert!(
        ordering
            .iter()
            .all(|finding| finding["line"] == 5 || finding["line"] == 6)
    );

    let clean = "Option Explicit\r\n\
Const cGameName = \"rom\"\r\n\
Const UseLamps = True\r\n\
Const UseSolenoids = 2\r\n\
Const UseVPMModSol = False\r\n\
Sub Init()\r\n\
  vpmInit Me\r\n\
  Controller.GameName = cGameName\r\n\
End Sub\r\n";
    let path = table_with_items("OrderedOptions.vpx", clean, &[], &[], &[], &[], &[])?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["findings"].as_array().unwrap().len(), 0, "{report}");

    let after_init = "Option Explicit\r\n\
Sub Init()\r\n\
  vpmInit Me\r\n\
  UseVPMModSol = True\r\n\
End Sub\r\n";
    let path = table_with_items("AfterInit.vpx", after_init, &[], &[], &[], &[], &[])?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    let report = json(&output);
    let ordering: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.vpm-option-order")
        .collect();
    assert_eq!(ordering.len(), 1, "{report}");
    assert_eq!(ordering[0]["line"], 4);
    Ok(())
}

#[test]
fn duplicate_global_consts_are_reported_but_scopes_are_separate() -> anyhow::Result<()> {
    let bad = "Option Explicit\r\nConst cGameName = \"rom\"\r\n\
Const cGameName = \"rom2\"\r\n";
    let path = table_with_items("Consts.vpx", bad, &[], &[], &[], &[], &[])?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let report = json(&output);
    let redefinitions: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "script.const-redefinition")
        .collect();
    assert_eq!(redefinitions.len(), 1, "{report}");
    assert_eq!(redefinitions[0]["line"], 3, "{redefinitions:?}");
    assert!(
        redefinitions[0]["fix"]
            .as_str()
            .unwrap_or_default()
            .contains("Remove or rename")
    );

    let scoped = "Const Shared = 1\r\n\
Class First\r\n  Const Shared = 2\r\nEnd Class\r\n\
Class Second\r\n  Const Shared = 3\r\nEnd Class\r\n\
Sub A()\r\n  Const Local = 1\r\nEnd Sub\r\n\
Sub B()\r\n  Const Local = 2\r\nEnd Sub\r\n\
Dim Again\r\nDim Again\r\n";
    let path = table_with_items("ScopedConsts.vpx", scoped, &[], &[], &[], &[], &[])?;
    let output = run(&["--script-lint", path.to_str().unwrap()]);
    let report = json(&output);
    let rules = rules_of(&report);
    assert!(
        !rules.iter().any(|rule| rule == "script.const-redefinition"),
        "{report}"
    );
    assert!(
        rules
            .iter()
            .any(|rule| rule == "script.duplicate-declaration"),
        "{report}"
    );
    Ok(())
}
