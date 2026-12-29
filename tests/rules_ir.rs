use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, process::Command};

fn run(args: &[&str]) -> Result<(i32, Value, String)> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(args)
        .output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if stdout.trim_start().starts_with('{') {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

fn rules() -> Value {
    json!({
        "schema_version": 1,
        "balls": 3,
        "modes": [{"id": "multiball", "timeout_ms": 30000, "scoring_multiplier": 2}],
        "combos": [{"id": "orbit", "award": 250, "window_ms": 4000}],
        "events": [
            {"event": "BumperTop_Hit", "rules": [{"id": "bumper_award", "award": 100, "start_mode": "multiball"}]},
            {"event": "RolloverLane_Hit", "rules": [{"id": "lane_combo", "combo": "orbit"}]},
            {"event": "SkillShot_Hit", "rules": [{"id": "skill", "skill_shot": true, "add_balls": 1}]},
            {"event": "Lock_Hit", "rules": [{"id": "lock", "lock_ball": true, "stop_mode": "multiball"}]},
            {"event": "Unlock_Hit", "rules": [{"id": "unlock", "unlock_ball": true}]}
        ]
    })
}

#[test]
fn typed_rules_compile_to_deterministic_vbscript() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rules.json");
    fs::write(&path, serde_json::to_vec_pretty(&rules())?)?;
    let out = dir.path().join("rules.vbs");
    let (code, report, stderr) = run(&[
        "--rules-compile",
        "--rules",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert_eq!(report["events"], 5);
    assert_eq!(report["rules"], 5);
    assert_eq!(report["modes"], 1);
    assert_eq!(report["combos"], 1);
    let text = fs::read_to_string(&out)?;
    assert!(text.contains("Option Explicit"));
    assert!(text.contains("Sub RulesInit()"));
    assert!(text.contains("RulesBallsRemaining = 3"));
    assert!(text.contains("Sub RulesNewBall()"));
    assert!(text.contains("Sub RulesBallServed()"));
    assert!(text.contains("Sub RulesBallDrained()"));
    assert!(text.contains("Function RulesModeMultiplier()"));
    assert!(text.contains("RulesModeMultiplier = RulesModeMultiplier * 2"));
    assert!(text.contains("Sub RulesTick(ByVal elapsedMs)"));
    assert!(text.contains("Sub RulesOnEvent(ByVal eventName)"));
    assert!(text.contains("Case \"bumpertop_hit\""));
    assert!(text.contains("RulesMode_multiball = True"));
    assert!(text.contains("RulesScore = RulesScore + 100 * RulesModeMultiplier()"));
    assert!(text.contains("RulesSkillShotActive = False"));
    assert!(text.contains("RulesScore = RulesScore + 1000 * RulesModeMultiplier()"));
    assert!(text.contains("RulesBallsLocked = RulesBallsLocked + 1"));
    assert!(text.contains("RulesBallsInPlay = RulesBallsInPlay + 1"));
    assert!(text.contains("RulesCombo_orbit = True"));
    // Action order per rule: mode transitions precede the award.
    let mode_pos = text.find("RulesMode_multiball = True").expect("mode start");
    let award_pos = text
        .find("RulesScore = RulesScore + 100 * RulesModeMultiplier()")
        .expect("award");
    assert!(
        mode_pos < award_pos,
        "mode must start before the award is scored"
    );
    // Lock/unlock mutate the inventory only inside their guards.
    assert!(text.contains(
        "If RulesBallsInPlay > 0 Then\r\n                RulesBallsInPlay = RulesBallsInPlay - 1"
    ));
    assert!(text.contains(
        "If RulesBallsLocked > 0 Then\r\n                RulesBallsLocked = RulesBallsLocked - 1"
    ));
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            assert!(index > 0 && text.as_bytes()[index - 1] == b'\r');
        }
    }

    // Recompiling to the same path is no-clobber.
    let (code, _, stderr) = run(&[
        "--rules-compile",
        "--rules",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 4);
    assert!(stderr.contains("already exists"), "{stderr}");

    // The same input produces byte-identical output in a new file.
    let out2 = dir.path().join("rules2.vbs");
    let (code, _, stderr) = run(&[
        "--rules-compile",
        "--rules",
        path.to_str().unwrap(),
        "--out",
        out2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(fs::read(&out)?, fs::read(&out2)?);
    Ok(())
}

#[test]
fn duplicate_events_unknown_modes_and_unsafe_ids_are_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rules.json");
    let cases = [
        (
            "duplicate event",
            json!({"schema_version": 1, "events": [
                {"event": "BumperTop_Hit", "rules": []},
                {"event": "bumpertop_hit", "rules": []}
            ]}),
        ),
        (
            "unknown mode",
            json!({"schema_version": 1, "events": [
                {"event": "X_Hit", "rules": [{"id": "r", "start_mode": "missing"}]}
            ]}),
        ),
        (
            "duplicate rule id",
            json!({"schema_version": 1, "events": [
                {"event": "A_Hit", "rules": [{"id": "same"}]},
                {"event": "B_Hit", "rules": [{"id": "same"}]}
            ]}),
        ),
        (
            "unsafe event id",
            json!({"schema_version": 1, "events": [
                {"event": "Bad\"Event", "rules": []}
            ]}),
        ),
        (
            "bad balls",
            json!({"schema_version": 1, "balls": 0, "events": [{"event": "X_Hit", "rules": []}]}),
        ),
        (
            "empty event rules",
            json!({"schema_version": 1, "events": [{"event": "X_Hit", "rules": []}]}),
        ),
        (
            "start and stop same mode",
            json!({"schema_version": 1, "modes": [{"id": "m"}], "events": [
                {"event": "X_Hit", "rules": [{"id": "r", "start_mode": "m", "stop_mode": "m"}]}
            ]}),
        ),
        (
            "stop mode never started",
            json!({"schema_version": 1, "modes": [{"id": "m"}], "events": [
                {"event": "X_Hit", "rules": [{"id": "r", "stop_mode": "m"}]}
            ]}),
        ),
    ];
    for (label, value) in cases {
        fs::write(&path, serde_json::to_vec_pretty(&value)?)?;
        let out = dir.path().join("reject.vbs");
        let (code, _, stderr) = run(&[
            "--rules-compile",
            "--rules",
            path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])?;
        assert_eq!(code, 2, "{label}: {stderr}");
        assert!(!out.exists(), "{label}");
    }
    Ok(())
}
