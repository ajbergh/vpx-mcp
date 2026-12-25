//! Phase 06: evidence intake for one synthetic board photographed at an angle.
//! The photograph is not supplied; the traced pixel positions and the known
//! VPU landmarks are generated from one projective transform.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

/// Synthetic board: raw pixel -> VPU through a mild perspective.
fn to_vpu(pixel: [f64; 2]) -> [f64; 2] {
    let [a, b, c, d, e, f, g, h] = [1.05, 0.03, 15.0, 0.02, 1.02, 25.0, 0.00008, 0.00012];
    let w = g * pixel[0] + h * pixel[1] + 1.0;
    [
        (a * pixel[0] + b * pixel[1] + c) / w,
        (d * pixel[0] + e * pixel[1] + f) / w,
    ]
}

fn fit_landmarks() -> Vec<([f64; 2], &'static str)> {
    vec![
        ([120.0, 90.0], "landmark.playfield_top_left"),
        ([880.0, 110.0], "landmark.playfield_top_right"),
        ([140.0, 1760.0], "landmark.playfield_bottom_left"),
        ([900.0, 1790.0], "landmark.playfield_bottom_right"),
        ([500.0, 900.0], "landmark.center_post"),
        ([300.0, 1500.0], "landmark.left_flipper_pivot"),
    ]
}

fn landmark(
    id: &str,
    role: &str,
    pixel: [f64; 2],
    vpu: Option<[f64; 2]>,
    confidence: f64,
) -> Value {
    json!({
        "id": id,
        "role": role,
        "pixel": pixel,
        "known_vpu": vpu,
        "confidence": confidence,
    })
}

fn board(extra: Vec<Value>) -> Value {
    let mut landmarks: Vec<Value> = fit_landmarks()
        .into_iter()
        .map(|(pixel, id)| landmark(id, "fit", pixel, Some(to_vpu(pixel)), 0.95))
        .collect();
    landmarks.extend(extra);
    json!({
        "schema_version": 1,
        "sources": [{
            "id": "photo.top",
            "kind": "photo",
            "sha256": "a".repeat(64),
            "crop": [0.0, 0.0, 1024.0, 1900.0],
            "confidence": 0.9,
        }],
        "landmarks": landmarks,
        "ball_diameter_pixels": 60.0,
        "uncertainty_pixels": 1.5,
    })
}

fn run(request: &Value) -> Result<(i32, Value, String)> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .arg("--evidence-check")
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

fn issue_codes(report: &Value) -> Vec<String> {
    report["issues"]
        .as_array()
        .map(|issues| {
            issues
                .iter()
                .map(|issue| issue["code"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_consistent_board_registers_within_tolerance() -> Result<()> {
    let (code, report, stderr) = run(&board(Vec::new()))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "registered", "{report}");
    assert_eq!(report["registration"]["within_tolerance"], true);
    assert_eq!(report["registration"]["fit_landmarks"], 6);
    assert_eq!(report["scale"]["consistent"], true, "{report}");
    assert!(report["registration"]["residual_p95_vpu"].as_f64().unwrap() < 0.01);
    assert!(issue_codes(&report).is_empty());
    assert!(report["measurement_requests"].as_array().map(Vec::len) == Some(0));
    assert_eq!(report["sources"][0]["provenance_complete"], true);
    Ok(())
}

#[test]
fn a_swapped_landmark_is_detected_and_named() -> Result<()> {
    // The held-out landmark is recorded at the position of another feature.
    let wrong = to_vpu([860.0, 1200.0]);
    let (code, report, stderr) = run(&board(vec![landmark(
        "landmark.drain",
        "held_out",
        [360.0, 1650.0],
        Some(wrong),
        0.9,
    )]))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    let codes = issue_codes(&report);
    assert!(
        codes.contains(&"suspected_swapped_landmark".to_owned()),
        "{codes:?}"
    );
    let flagged = report["issues"]
        .as_array()
        .and_then(|issues| {
            issues
                .iter()
                .find(|issue| issue["code"] == "suspected_swapped_landmark")
        })
        .and_then(|issue| issue["landmark"].as_str())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(flagged, "landmark.drain");
    let request = report["measurement_requests"]
        .as_array()
        .and_then(|requests| {
            requests
                .iter()
                .find(|request| request["target"] == "landmark.drain")
        })
        .expect("measurement request");
    assert!(
        request["asked"]
            .as_str()
            .unwrap_or_default()
            .contains("Confirm which physical feature")
    );

    // Swapping a fitted landmark is found by the leave-one-out refit.
    let mut swapped = board(Vec::new());
    let landmarks = swapped["landmarks"].as_array().cloned().expect("landmarks");
    let mut edited: Vec<Value> = landmarks;
    let original = edited[4]["pixel"].clone();
    edited[4]["pixel"] = edited[5]["pixel"].clone();
    edited[5]["pixel"] = original;
    swapped["landmarks"] = json!(edited);
    let (code, report, stderr) = run(&swapped)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    assert!(
        issue_codes(&report).contains(&"suspected_swapped_landmark".to_owned()),
        "{report}"
    );
    Ok(())
}

#[test]
fn a_wrong_scale_is_reported_with_a_measurement_request() -> Result<()> {
    let mut request = board(Vec::new());
    // The declared ball is far too small for the fitted plane.
    request["ball_diameter_pixels"] = json!(25.0);
    let (code, report, stderr) = run(&request)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    assert_eq!(report["scale"]["consistent"], false);
    let codes = issue_codes(&report);
    assert!(codes.contains(&"scale_mismatch".to_owned()), "{codes:?}");
    let asks = report["measurement_requests"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(asks.iter().any(|request| request["id"] == "remeasure_ball"));
    assert!(
        report["scale"]["implied_vpu_per_pixel"].as_f64().unwrap()
            < report["scale"]["ball_vpu_per_pixel"].as_f64().unwrap(),
        "{report}"
    );
    assert!((report["scale"]["ball_vpu_per_inch"].as_f64().unwrap() - 47.0588).abs() < 0.01);
    Ok(())
}

#[test]
fn an_ambiguous_switch_pair_and_a_low_confidence_switch_need_evidence() -> Result<()> {
    let (code, report, stderr) = run(&board(vec![
        landmark("switch.left_lane", "switch", [400.0, 1300.0], None, 0.95),
        landmark("switch.right_lane", "switch", [412.0, 1310.0], None, 0.95),
        landmark("switch.mystery", "switch", [700.0, 600.0], None, 0.35),
    ]))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    let codes = issue_codes(&report);
    assert!(
        codes.contains(&"ambiguous_switch_pair".to_owned()),
        "{codes:?}"
    );
    assert!(codes.contains(&"ambiguous_switch".to_owned()), "{codes:?}");
    assert_eq!(report["registration"]["within_tolerance"], true);
    let requests = report["measurement_requests"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        requests
            .iter()
            .any(|request| request["id"] == "separate_switches")
    );
    assert!(
        requests
            .iter()
            .any(|request| request["id"] == "confirm_switch")
    );
    Ok(())
}

#[test]
fn too_few_correspondences_and_stale_source_bytes_are_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("board.txt");
    std::fs::write(&source, b"original bytes")?;
    let mut request = board(Vec::new());
    request["landmarks"] = json!(
        fit_landmarks()
            .into_iter()
            .take(3)
            .map(|(pixel, id)| landmark(id, "fit", pixel, Some(to_vpu(pixel)), 0.95))
            .collect::<Vec<_>>()
    );
    let (code, report, stderr) = run(&request)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    assert!(issue_codes(&report).contains(&"insufficient_correspondences".to_owned()));
    assert!(report["registration"].is_null());
    assert!(report["scale"].is_null());

    // A source whose bytes no longer match its recorded digest is flagged.
    let mut request = board(Vec::new());
    request["sources"] = json!([{
        "id": "manual.launch",
        "kind": "manual_page",
        "sha256": "b".repeat(64),
        "path": source.to_str().expect("path"),
        "page": 12,
        "confidence": 0.8,
    }]);
    let (code, report, stderr) = run(&request)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["sources"][0]["digest_matches"], false);
    assert!(issue_codes(&report).contains(&"source_digest_mismatch".to_owned()));
    assert_eq!(std::fs::read(&source)?, b"original bytes");
    Ok(())
}

#[test]
fn invalid_requests_use_a_stable_exit_code() -> Result<()> {
    let mut request = board(Vec::new());
    request["schema_version"] = json!(7);
    let (code, _, stderr) = run(&request)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("VPX_EVIDENCE_INVALID_INPUT"), "{stderr}");
    let mut request = board(Vec::new());
    request["landmarks"][0]["role"] = json!("guess");
    let (code, _, stderr) = run(&request)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unsupported landmark role"), "{stderr}");
    Ok(())
}
