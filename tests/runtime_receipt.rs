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

fn headless_simulation() -> Value {
    json!({
        "protocol": "vpxsim/1",
        "duration_ms": 1000,
        "frame_ms": 16.6667,
        "physics_step_ms": 1.0,
        "seed": 1,
        "script_timeout_ms": 1000,
        "stop_on_script_error": true,
        "sampling_every_ms": 100,
        "sampling_include": ["balls"],
        "actions_generated": 1,
        "state_events": 1,
        "marker_events": 0,
        "action_events": 1,
        "script_error_count": 0,
        "unknown_event_count": 0,
        "frames": 60,
        "physics_steps": 1000,
        "engine_version": "10.9-test",
        "engine_build": 9001
    })
}

fn headless_request() -> Value {
    let mut value = request();
    value["scenario"]["id"] = json!("headless:Stub");
    value["scenario"]["player_build"] = json!(9001);
    value["scenario"]["steps"] = json!([
        {"id": "down", "kind": "input", "name": "LeftFlipper", "value": 1, "deadline_ms": 0},
        {"id": "wait1", "kind": "observation", "name": "wait1", "value": 1, "deadline_ms": 100},
        {"id": "where", "kind": "observation", "name": "where", "value": 1, "deadline_ms": 450}
    ]);
    value["receipt"] = json!({
        "source": "headless_sim",
        "candidate_sha256": digest("a"),
        "effective_script_sha256": digest("b"),
        "platform": "windows",
        "result": "completed",
        "injected_diagnostics": true,
        "includes": ["sim.jsonl"],
        "events": [
            {"t_ms": 0, "kind": "input", "name": "LeftFlipper", "value": 1, "planned": true},
            {"t_ms": 100, "kind": "observation", "name": "wait1", "value": 1},
            {"t_ms": 150, "kind": "observation", "name": "where", "value": 1}
        ],
        "engine_build": 9001,
        "engine_version": "10.9-test",
        "protocol": "vpxsim/1",
        "simulation": headless_simulation(),
        "note": "Headless simulation evidence only (engine/script/physics): not rendering, capture, controller/NVRAM or full player compatibility certification."
    });
    value
}

#[test]
fn headless_sim_receipts_are_validated_as_simulation_evidence_only() -> Result<()> {
    let (code, report, stderr) = run(&headless_request())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "simulation_diagnostic", "{report}");
    assert_eq!(report["source"], "headless_sim");
    assert_eq!(report["issues"], json!([]));
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["injected_diagnostics"], true);
    assert_eq!(report["minimum_player_build"], 0);
    assert_eq!(report["scenario_player_build"], 9001);
    assert_eq!(report["receipt_player_build"], 0);
    assert_eq!(report["simulation"], headless_simulation());
    assert_eq!(report["simulation"]["protocol"], "vpxsim/1");
    assert_eq!(report["simulation"]["engine_build"], 9001);
    assert_eq!(report["simulation"]["engine_version"], "10.9-test");
    assert_eq!(report["simulation"]["physics_step_ms"], 1.0);
    assert_eq!(report["simulation"]["frames"], 60);
    assert_eq!(
        report["not_applicable"],
        json!([
            "rendering",
            "captures",
            "controller_emulation",
            "nvram",
            "full_player_compatibility"
        ])
    );
    assert!(
        report["note"]
            .as_str()
            .unwrap_or_default()
            .contains("engine/script/physics evidence only"),
        "{report}"
    );

    // An unmodified headless run verifies as simulation evidence, still not as
    // a player/runtime replay.
    let mut clean = headless_request();
    clean["receipt"]["injected_diagnostics"] = json!(false);
    clean["receipt"]["events"] = json!([
        {"t_ms": 0, "kind": "observation", "name": "where", "value": 1}
    ]);
    clean["scenario"]["steps"] = json!([
        {"id": "where", "kind": "observation", "name": "where", "value": 1, "deadline_ms": 0}
    ]);
    let (code, report, stderr) = run(&clean)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "simulation_verified", "{report}");
    assert_eq!(report["issues"], json!([]));
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["injected_diagnostics"], false);

    clean["receipt"]["simulation"]["script_error_count"] = json!(1);
    let (code, report, stderr) = run(&clean)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "rejected", "{report}");
    assert_eq!(report["issues"], json!(["script_errors_observed"]));
    Ok(())
}

#[test]
fn headless_receipts_reject_player_only_claims_and_preserve_failed_results() -> Result<()> {
    // Captures, NVRAM and player/control evidence are not applicable to a
    // headless simulation and reject the receipt rather than becoming evidence.
    let mut claims = headless_request();
    claims["receipt"]["captures"] = json!([{
        "file": "lcd/lcd1-00.png",
        "window": "scoreview",
        "step": "lcd1",
        "sha256": digest("c"),
        "metadata": null
    }]);
    claims["receipt"]["nvram"] = json!({
        "path": null,
        "source": "unresolved",
        "before": {"exists": false},
        "after": {"exists": false},
        "changed": false,
        "state": "unresolved"
    });
    claims["receipt"]["stop"] = json!({
        "requested": "kill",
        "path": "killed",
        "close_sent": false,
        "killed": true,
        "exited_by_itself": false,
        "close_wait_ms": 100
    });
    let (code, report, stderr) = run(&claims)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "rejected", "{report}");
    let issues = report["issues"].as_array().expect("issues");
    assert!(
        issues.contains(&json!("captures_not_applicable")),
        "{issues:?}"
    );
    assert!(
        issues.contains(&json!("nvram_not_applicable")),
        "{issues:?}"
    );
    assert!(
        issues.contains(&json!("player_evidence_not_applicable")),
        "{issues:?}"
    );
    assert_eq!(report["captures"], json!([]));
    assert!(report.get("nvram").is_none(), "{report}");
    assert!(report.get("stop").is_none(), "{report}");
    assert_eq!(report["runtime_tested"], false);

    for (result, issue) in [
        ("failed", "simulation_failed"),
        ("protocol_error", "protocol_error"),
        ("crash", "crash_observed"),
        ("timeout", "timeout"),
    ] {
        let mut failed = headless_request();
        failed["receipt"]["result"] = json!(result);
        let (code, report, stderr) = run(&failed)?;
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(report["verdict"], "rejected", "{report}");
        let issues = report["issues"].as_array().expect("issues");
        assert!(issues.contains(&json!(issue)), "{result}: {issues:?}");
    }

    // Scenario platform/engine minimum mismatches reject simulation evidence.
    let mut platform = headless_request();
    platform["receipt"]["platform"] = json!("other");
    let (_, report, _) = run(&platform)?;
    assert_eq!(report["verdict"], "rejected");
    assert!(
        report["issues"]
            .as_array()
            .expect("issues")
            .contains(&json!("platform_mismatch")),
        "{report}"
    );
    let mut engine = headless_request();
    engine["scenario"]["player_build"] = json!(9002);
    let (_, report, _) = run(&engine)?;
    assert_eq!(report["verdict"], "rejected");
    assert!(
        report["issues"]
            .as_array()
            .expect("issues")
            .contains(&json!("engine_profile_mismatch")),
        "{report}"
    );
    Ok(())
}

#[test]
fn headless_and_player_evidence_cannot_be_smuggled_across_sources() -> Result<()> {
    // A headless evidence document relabelled as a player receipt is invalid.
    let mut as_player = headless_request();
    as_player["receipt"]["source"] = json!("player");
    let (code, _, stderr) = run(&as_player)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_RECEIPT_INVALID_INPUT"), "{stderr}");
    assert!(
        stderr.contains("headless_sim simulation evidence requires source 'headless_sim'"),
        "{stderr}"
    );

    // A player receipt may not carry headless simulation fields.
    let mut player_with_simulation = request();
    player_with_simulation["receipt"]["simulation"] = headless_simulation();
    let (code, _, stderr) = run(&player_with_simulation)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("headless_sim simulation evidence requires source 'headless_sim'"),
        "{stderr}"
    );

    let mut player_build_claim = headless_request();
    player_build_claim["receipt"]["player_build"] = json!(7328);
    let (code, _, stderr) = run(&player_build_claim)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("headless_sim receipt must not set player_build"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn malformed_headless_simulation_evidence_is_invalid_input() -> Result<()> {
    let mut missing_simulation = headless_request();
    missing_simulation["receipt"]
        .as_object_mut()
        .unwrap()
        .remove("simulation");
    let (code, _, stderr) = run(&missing_simulation)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_RECEIPT_INVALID_INPUT"), "{stderr}");
    assert!(
        stderr.contains("headless_sim receipt needs simulation evidence"),
        "{stderr}"
    );

    let mut missing_protocol = headless_request();
    missing_protocol["receipt"]
        .as_object_mut()
        .unwrap()
        .remove("protocol");
    let (code, _, stderr) = run(&missing_protocol)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_RECEIPT_INVALID_INPUT"), "{stderr}");
    assert!(
        stderr.contains("headless_sim receipt needs protocol 'vpxsim/1'"),
        "{stderr}"
    );

    let mut bad_protocol = headless_request();
    bad_protocol["receipt"]["protocol"] = json!("vpxsim/2");
    let (code, _, stderr) = run(&bad_protocol)?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("unsupported headless_sim receipt protocol"),
        "{stderr}"
    );

    let mut bad_sim_protocol = headless_request();
    bad_sim_protocol["receipt"]["simulation"]["protocol"] = json!("vpxsim/2");
    let (code, _, stderr) = run(&bad_sim_protocol)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("simulation evidence protocol"), "{stderr}");

    let mut bad_step = headless_request();
    bad_step["receipt"]["simulation"]["physics_step_ms"] = json!(2.0);
    let (code, _, stderr) = run(&bad_step)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("physics_step_ms must be 1"), "{stderr}");

    let mut bad_duration = headless_request();
    bad_duration["receipt"]["simulation"]["duration_ms"] = json!(0);
    let (code, _, stderr) = run(&bad_duration)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duration_ms must be between"), "{stderr}");

    let mut bad_sampling = headless_request();
    bad_sampling["receipt"]["simulation"]["sampling_include"] = json!(["balls", "balls"]);
    let (code, _, stderr) = run(&bad_sampling)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duplicate category"), "{stderr}");

    let mut bad_engine = headless_request();
    bad_engine["receipt"]["engine_build"] = json!(9002);
    let (code, _, stderr) = run(&bad_engine)?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("contradicts simulation.engine_build"),
        "{stderr}"
    );
    Ok(())
}
