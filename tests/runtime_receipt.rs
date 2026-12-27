//! Phase 05: scenario data and the read-only runtime receipt importer. The
//! receipts here are fixtures; no player was launched.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn digest(byte: &str) -> String {
    byte.repeat(64)
}

fn scenario_steps() -> Vec<Value> {
    vec![
        json!({"id": "launch.input", "kind": "input", "name": "plunger_release", "deadline_ms": 2000}),
        json!({"id": "launch.clears_lane", "kind": "observation", "name": "ball_in_play", "value": 1, "deadline_ms": 4000}),
        json!({"id": "flipper.left", "kind": "input", "name": "flipper_left_down", "deadline_ms": 5000}),
        json!({"id": "score.target", "kind": "observation", "name": "score_at_least", "value": 100, "deadline_ms": 9000}),
        json!({"id": "drain.first", "kind": "observation", "name": "drain_count", "value": 1, "deadline_ms": 15000}),
        json!({"id": "next.ball", "kind": "observation", "name": "ball_in_play", "value": 2, "deadline_ms": 20000}),
    ]
}

fn request() -> Value {
    json!({
        "schema_version": 1,
        "scenario": {
            "id": "strip.full_cycle",
            "candidate_sha256": digest("a"),
            "effective_script_sha256": digest("b"),
            "player_build": 7328,
            "platform": "windows",
            "steps": scenario_steps(),
        },
        "receipt": {
            "candidate_sha256": digest("a"),
            "effective_script_sha256": digest("b"),
            "player_build": 7328,
            "platform": "windows",
            "result": "completed",
            "injected_diagnostics": false,
            "includes": ["core.vbs"],
            "events": [
                {"t_ms": 400, "kind": "input", "name": "plunger_release"},
                {"t_ms": 900, "kind": "observation", "name": "ball_in_play", "value": 1},
                {"t_ms": 2500, "kind": "input", "name": "flipper_left_down"},
                {"t_ms": 3100, "kind": "observation", "name": "score_at_least", "value": 100},
                {"t_ms": 8000, "kind": "observation", "name": "drain_count", "value": 1},
                {"t_ms": 8600, "kind": "observation", "name": "ball_in_play", "value": 2},
            ],
        },
    })
}

fn run(request: &Value) -> Result<(i32, Value, String)> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .arg("--runtime-receipt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(serde_json::to_string(request)?.as_bytes())?;
    let output = child.wait_with_output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if code == 0 {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

#[test]
fn a_newer_10_9_build_is_accepted_and_an_older_one_is_rejected() -> Result<()> {
    // Build 7328 is the minimum supported 10.9 build: a newer 10.9 build is
    // accepted for a scenario that only requires 7328.
    let mut newer = request();
    newer["receipt"]["player_build"] = json!(7441);
    let (code, report, stderr) = run(&newer)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "replay_verified", "{report}");
    assert_eq!(report["runtime_tested"], true);
    assert_eq!(report["minimum_player_build"], 7328);
    assert_eq!(report["scenario_player_build"], 7328);
    assert_eq!(report["receipt_player_build"], 7441);

    // An older receipt build is a profile mismatch.
    let mut older = request();
    older["receipt"]["player_build"] = json!(7200);
    let (code, report, _) = run(&older)?;
    assert_eq!(code, 0);
    assert_eq!(report["verdict"], "rejected", "{report}");
    assert_eq!(report["issues"], json!(["player_profile_mismatch"]));
    assert_eq!(report["runtime_tested"], false);

    // A scenario below the minimum supported build is invalid input.
    let mut below = request();
    below["scenario"]["player_build"] = json!(7000);
    let (code, _, stderr) = run(&below)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_RECEIPT_INVALID_INPUT"), "{stderr}");
    assert!(
        stderr.contains("minimum supported 10.9 build 7328"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn a_complete_unmodified_replay_is_verified() -> Result<()> {
    let (code, report, stderr) = run(&request())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "replay_verified", "{report}");
    assert_eq!(report["issues"], json!([]));
    assert_eq!(report["runtime_tested"], true);
    assert_eq!(report["injected_diagnostics"], false);
    assert_eq!(report["missing_observations"], json!([]));
    assert_eq!(report["steps"].as_array().map(Vec::len), Some(6));
    let score = report["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"] == "score.target")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(score["matched"], 3100);
    assert_eq!(score["within_deadline"], true);
    Ok(())
}

#[test]
fn injected_diagnostics_are_recorded_separately() -> Result<()> {
    let mut injected = request();
    injected["receipt"]["injected_diagnostics"] = json!(true);
    let (code, report, stderr) = run(&injected)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "diagnostic_replay");
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["injected_diagnostics"], true);
    assert_eq!(report["issues"], json!([]));
    Ok(())
}

#[test]
fn stale_hashes_crash_timeout_and_missing_observations_are_rejected() -> Result<()> {
    // Stale effective script.
    let mut stale = request();
    stale["receipt"]["effective_script_sha256"] = json!(digest("c"));
    let (_, report, _) = run(&stale)?;
    assert_eq!(report["verdict"], "rejected");
    assert_eq!(report["issues"], json!(["stale_script"]));
    assert_eq!(report["runtime_tested"], false);

    // Stale candidate.
    let mut stale = request();
    stale["receipt"]["candidate_sha256"] = json!(digest("d"));
    let (_, report, _) = run(&stale)?;
    assert_eq!(report["issues"], json!(["stale_candidate"]));

    // Crash.
    let mut crash = request();
    crash["receipt"]["result"] = json!("crash");
    let (_, report, _) = run(&crash)?;
    assert_eq!(report["issues"], json!(["crash_observed"]));

    // Timeout.
    let mut timed_out = request();
    timed_out["receipt"]["result"] = json!("timeout");
    timed_out["receipt"]["events"] = json!([]);
    let (_, report, _) = run(&timed_out)?;
    let issues = report["issues"].as_array().cloned().unwrap_or_default();
    assert!(issues.contains(&json!("timeout")), "{report}");
    assert!(issues.contains(&json!("missing_observation")), "{report}");
    assert!(issues.contains(&json!("missing_input")), "{report}");
    assert_eq!(
        report["missing_observations"],
        json!([
            "launch.clears_lane",
            "score.target",
            "drain.first",
            "next.ball"
        ])
    );
    assert_eq!(
        report["missing_inputs"],
        json!(["launch.input", "flipper.left"])
    );

    // An observation that arrives after its deadline.
    let mut late = request();
    let events = late["receipt"]["events"]
        .as_array()
        .cloned()
        .expect("events");
    late["receipt"]["events"] = json!(
        events
            .into_iter()
            .map(|mut event| {
                if event["name"] == "drain_count" {
                    event["t_ms"] = json!(16000);
                }
                event
            })
            .collect::<Vec<_>>()
    );
    let (_, report, _) = run(&late)?;
    assert!(
        report["issues"]
            .as_array()
            .expect("issues")
            .contains(&json!("observation_after_deadline")),
        "{report}"
    );
    let drain = report["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"] == "drain.first")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(drain["within_deadline"], false);
    Ok(())
}

#[test]
fn invalid_requests_use_a_stable_exit_code() -> Result<()> {
    let mut bad_schema = request();
    bad_schema["schema_version"] = json!(3);
    let (code, _, stderr) = run(&bad_schema)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("VPX_RECEIPT_INVALID_INPUT"), "{stderr}");

    let mut bad_kind = request();
    bad_kind["scenario"]["steps"][0]["kind"] = json!("guess");
    let (code, _, stderr) = run(&bad_kind)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unsupported step kind"), "{stderr}");

    let mut duplicate = request();
    duplicate["scenario"]["steps"][1]["id"] = json!("launch.input");
    let (code, _, stderr) = run(&duplicate)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duplicate scenario step id"), "{stderr}");
    Ok(())
}

#[test]
fn captures_are_validated_and_a_mock_receipt_stays_rejected() -> Result<()> {
    // A player receipt may reference captures; they are reported as data.
    let mut with_capture = request();
    with_capture["receipt"]["captures"] = json!([{
        "file": "lcd/lcd1-00.png",
        "window": "scoreview",
        "step": "lcd1",
        "sha256": digest("c"),
        "metadata": { "rect": [2260, 0, 3440, 760], "basis": "sidecar" }
    }]);
    let (code, report, stderr) = run(&with_capture)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "replay_verified", "{report}");
    assert_eq!(report["captures"].as_array().map(Vec::len), Some(1));
    assert_eq!(report["captures"][0]["window"], "scoreview");
    assert_eq!(report["captures"][0]["step"], "lcd1");
    assert_eq!(report["captures"][0]["metadata"]["basis"], "sidecar");

    // A mock receipt stays rejected even when captures are attached.
    let mut mock = with_capture.clone();
    mock["receipt"]["source"] = json!("mock");
    let (code, report, _) = run(&mock)?;
    assert_eq!(code, 0);
    assert_eq!(report["verdict"], "rejected", "{report}");
    let issues = report["issues"].as_array().expect("issues");
    assert!(issues.contains(&json!("synthetic_source")), "{issues:?}");
    assert!(issues.contains(&json!("synthetic_captures")), "{issues:?}");

    // A capture with an unknown window or a bad digest is invalid input.
    let mut bad_window = with_capture.clone();
    bad_window["receipt"]["captures"][0]["window"] = json!("cabinet");
    let (code, _, stderr) = run(&bad_window)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_RECEIPT_INVALID_INPUT"), "{stderr}");
    assert!(stderr.contains("unsupported capture window"), "{stderr}");

    let mut bad_digest = with_capture.clone();
    bad_digest["receipt"]["captures"][0]["sha256"] = json!("not-a-digest");
    let (code, _, stderr) = run(&bad_digest)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("lowercase SHA-256"), "{stderr}");

    let mut traversal = with_capture;
    traversal["receipt"]["captures"][0]["file"] = json!("../outside.png");
    let (code, _, stderr) = run(&traversal)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("must be relative"), "{stderr}");
    Ok(())
}
