//! Phase 09 (Blender slice): typed background Blender jobs.
//!
//! The CLI tests run without Blender: they cover request validation and the
//! honest report a missing tool produces. The real headless run is exercised
//! only when `VPX_BLENDER_EXE` or `BLENDER_EXECUTABLE` points at a Blender
//! executable, because public CI has no Blender.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn run(request: &Path, out_root: &Path, blender: Option<&Path>) -> Result<(i32, Value, String)> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    command
        .arg("--blender-jobs")
        .arg("--request")
        .arg(request)
        .arg("--out-root")
        .arg(out_root);
    if let Some(blender) = blender {
        command.arg("--blender").arg(blender);
    }
    command.env_remove("VPX_BLENDER_EXE");
    command.env_remove("BLENDER_EXECUTABLE");
    let output = command.output()?;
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

fn plastic_request() -> Value {
    json!({
        "schema_version": 1,
        "job_id": "plastic.ramp_left",
        "attribution": "vpx-mcp design compiler",
        "license": "MIT",
        "geometry": {
            "kind": "plastic_extrusion",
            "contour": [[120.0, 320.0], [260.0, 320.0], [300.0, 480.0], [100.0, 480.0]],
            "thickness": 6.0
        },
        "expect": {"size": [200.0, 160.0, 6.0], "origin": [100.0, 320.0, 0.0]}
    })
}

fn write_request(dir: &Path, value: &Value) -> Result<PathBuf> {
    let path = dir.join("job.json");
    fs::write(&path, serde_json::to_vec_pretty(value)?)?;
    Ok(path)
}

#[test]
fn a_missing_tool_is_reported_as_blocked_without_running_anything() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let request = write_request(dir.path(), &plastic_request())?;
    let out = dir.path().join("run");
    let (code, report, stderr) = run(&request, &out, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "blocked");
    assert_eq!(report["kind"], "plastic_extrusion");
    assert_eq!(report["blender"]["headless"], true);
    assert_eq!(report["blender"]["executable"], Value::Null);
    assert_eq!(report["collision_unchanged"], true);
    assert_eq!(report["issues"][0]["code"], "missing_blender");
    assert!(report["output"].is_null());
    // The script and the receipt are still written, so the plan is inspectable.
    assert!(out.join("job.py").is_file());
    assert!(out.join("receipt.json").is_file());
    let script = fs::read_to_string(out.join("job.py"))?;
    assert!(
        script.contains("extrude_face_region"),
        "the script is generated"
    );
    assert_eq!(
        report["script"]["sha256"].as_str().map(str::len),
        Some(64),
        "the script digest is reported"
    );
    Ok(())
}

#[test]
fn invalid_requests_and_occupied_directories_are_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;

    let mut degenerate = plastic_request();
    degenerate["geometry"]["contour"] = json!([[10.0, 10.0], [20.0, 20.0], [30.0, 30.0]]);
    let request = write_request(dir.path(), &degenerate)?;
    let (code, _, stderr) = run(&request, &dir.path().join("run-degenerate"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("degenerate"), "{stderr}");

    let mut unknown = plastic_request();
    unknown["geometry"]["bevel"] = json!(2.0);
    let request = write_request(dir.path(), &unknown)?;
    let (code, _, stderr) = run(&request, &dir.path().join("run-unknown"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unknown field"), "{stderr}");

    let bad_path = dir.path().join("missing.json");
    let (code, _, _) = run(&bad_path, &dir.path().join("run-missing"), None)?;
    assert_eq!(code, 2);

    let request = write_request(dir.path(), &plastic_request())?;
    let occupied = dir.path().join("occupied");
    fs::create_dir_all(&occupied)?;
    fs::write(occupied.join("previous.obj"), "x")?;
    let (code, _, stderr) = run(&request, &occupied, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("not empty"), "{stderr}");
    Ok(())
}

#[test]
fn a_real_headless_blender_run_generates_a_stable_asset_when_blender_is_available() -> Result<()> {
    let Some(blender) = std::env::var_os("VPX_BLENDER_EXE")
        .or_else(|| std::env::var_os("BLENDER_EXECUTABLE"))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        eprintln!("skipped: no VPX_BLENDER_EXE or BLENDER_EXECUTABLE in this environment");
        return Ok(());
    };
    let dir = tempfile::tempdir()?;
    let request = write_request(dir.path(), &plastic_request())?;
    let first_out = dir.path().join("run-1");
    let second_out = dir.path().join("run-2");
    let (code, first, stderr) = run(&request, &first_out, Some(&blender))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(first["status"], "generated", "{first}");
    assert_eq!(first["issues"], json!([]));
    assert!(first["blender"]["version"].as_str().is_some());
    let output = first["output"].as_object().context("output")?;
    assert_eq!(
        output["triangles"], 12,
        "a quadrilateral plastic is 12 triangles"
    );
    assert_eq!(output["vertices"], 24);
    assert_eq!(output["winding"], "outward");
    assert_eq!(output["vpx_min"], json!([100.0, 320.0, 0.0]));
    assert_eq!(output["vpx_max"], json!([300.0, 480.0, 6.0]));
    // Trapezoid contour: parallel sides 140 and 200 VPU, height 160 VPU, 6 thick.
    let volume = output["signed_volume"].as_f64().context("volume")?;
    assert!((volume - 163_200.0).abs() < 1.0, "{volume}");

    let (code, second, stderr) = run(&request, &second_out, Some(&blender))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        first["output"]["sha256"], second["output"]["sha256"],
        "the same job yields byte-identical mesh output"
    );
    assert_eq!(first["script"]["sha256"], second["script"]["sha256"]);
    assert_eq!(
        output["uv"]["seam_edges"], 12,
        "box-projected plastic seams"
    );
    assert_eq!(output["uv"]["degenerate_triangles"], 0);

    // A neutral proxy is a box of the requested size, placed at the origin.
    let proxy = json!({
        "schema_version": 1,
        "job_id": "proxy.flasher_cap_left",
        "attribution": "vpx-mcp design compiler",
        "license": "MIT",
        "geometry": {"kind": "neutral_proxy", "size": [40.0, 30.0, 20.0], "origin": [120.0, 400.0, 10.0]},
        "max_triangles": 32,
        "expect": {"size": [40.0, 30.0, 20.0], "origin": [120.0, 400.0, 10.0]}
    });
    let proxy_request = write_request(dir.path(), &proxy)?;
    let (code, report, stderr) = run(
        &proxy_request,
        &dir.path().join("run-proxy"),
        Some(&blender),
    )?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "generated", "{report}");
    assert_eq!(report["kind"], "neutral_proxy");
    let output = report["output"].as_object().context("proxy output")?;
    assert_eq!(output["triangles"], 12);
    assert_eq!(output["vpx_min"], json!([120.0, 400.0, 10.0]));
    assert_eq!(output["vpx_max"], json!([160.0, 430.0, 30.0]));
    assert_eq!(output["winding"], "outward");
    assert_eq!(output["uv"]["seam_edges"], 12);
    assert_eq!(output["uv"]["degenerate_triangles"], 0);
    let volume = output["signed_volume"].as_f64().context("volume")?;
    assert!((volume - 24_000.0).abs() < 1.0, "{volume}");
    Ok(())
}
