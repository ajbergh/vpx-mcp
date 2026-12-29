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

fn hardware() -> Value {
    json!({
        "schema_version": 1,
        "controller": "vpinmame",
        "switches": [
            {"id": "sw.lane", "number": 15, "device": "kicker.drain"},
            {"id": "sw.plunger", "number": 16}
        ],
        "coils": [{"id": "coil.flipper_left", "number": 1}],
        "lamps": [{"id": "lamp.start", "number": 3}]
    })
}

#[test]
fn controller_codegen_writes_deterministic_binding_helpers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("hardware.json");
    fs::write(&path, serde_json::to_vec_pretty(&hardware())?)?;
    let out = dir.path().join("bindings.vbs");
    let (code, report, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "generated");
    assert_eq!(report["switches"], 2);
    assert_eq!(report["coils"], 1);
    assert_eq!(report["lamps"], 1);
    let text = fs::read_to_string(&out)?;
    assert!(text.contains("Function HwSwitchNumber(ByVal id)"));
    assert!(text.contains("Case \"sw.lane\": HwSwitchNumber = 15"));
    assert!(text.contains("Case \"coil.flipper_left\": HwCoilNumber = 1"));
    assert!(text.contains("Case \"lamp.start\": HwLampNumber = 3"));
    assert!(text.contains("' Controller family: vpinmame"));
    assert!(!text.contains("\r\n\n"));
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            assert!(index > 0 && text.as_bytes()[index - 1] == b'\r');
        }
    }
    assert!(text.contains("End Function\r\n\r\nFunction HwCoilNumber"));

    // No-clobber.
    let (code, _, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 4);
    assert!(stderr.contains("already exists"), "{stderr}");

    // Unsafe ids and missing/unknown controllers are refused.
    for bad in [
        json!({"schema_version": 1, "controller": "vpinmame", "switches": [{"id": "sw.bad\"id", "number": 1}]}),
        json!({"schema_version": 1, "controller": "vpinmame", "switches": [{"id": "sw.lane", "number": 1}], "coils": [{"id": "sw.lane", "number": 2}]}),
        json!({"schema_version": 1, "switches": []}),
        json!({"schema_version": 1, "controller": "unknown", "switches": []}),
        json!({"schema_version": 2, "controller": "vpinmame", "switches": []}),
    ] {
        fs::write(&path, serde_json::to_vec_pretty(&bad)?)?;
        let out = dir.path().join("reject.vbs");
        let (code, _, stderr) = run(&[
            "--controller-codegen",
            "--hardware",
            path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])?;
        assert_eq!(code, 2, "{stderr}");
        assert!(!out.exists());
        let _ = fs::remove_file(&out);
    }
    fs::write(&path, serde_json::to_vec_pretty(&hardware())?)?;

    // Duplicate numbers are invalid input.
    let mut bad = hardware();
    bad["switches"][1]["number"] = json!(15);
    fs::write(&path, serde_json::to_vec_pretty(&bad)?)?;
    let out2 = dir.path().join("second.vbs");
    let (code, _, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        out2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duplicate switch number"), "{stderr}");
    Ok(())
}

#[test]
fn controller_codegen_can_validate_an_adapter_manifest_with_mock_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("hardware.json");
    let hardware = json!({
        "schema_version": 1,
        "controller": "vpinmame",
        "rom": "test_rom",
        "switches": [
            {"id": "sw.left", "number": 1},
            {"id": "sw.drain", "number": 2, "event": "Drain_Hit"}
        ],
        "coils": [{"id": "coil.flipper", "number": 1}],
        "lamps": [{"id": "lamp.start", "number": 1}]
    });
    fs::write(&path, serde_json::to_vec_pretty(&hardware)?)?;
    let out = dir.path().join("bindings.vbs");
    let adapter = dir.path().join("adapter.json");
    let (code, report, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--adapter-out",
        adapter.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["adapter_status"], "pass");
    assert_eq!(report["adapter_issues"], 0);
    assert!(report["adapter_trace"].as_u64().unwrap_or(0) >= 2);
    assert_eq!(report["adapter_manifest"], adapter.display().to_string());
    let manifest: Value = serde_json::from_slice(&fs::read(&adapter)?)?;
    assert_eq!(manifest["rom"], "test_rom");
    assert_eq!(manifest["mock_inputs"].as_array().map(Vec::len), Some(2));

    // A manifest without ROM or drain binding is reported blocked (exit 3).
    let mut bad = hardware.clone();
    bad.as_object_mut().unwrap().remove("rom");
    bad["switches"] = json!([{"id": "sw.left", "number": 1}]);
    let bad_path = dir.path().join("bad-hardware.json");
    fs::write(&bad_path, serde_json::to_vec_pretty(&bad)?)?;
    let bad_out = dir.path().join("bad.vbs");
    let bad_adapter = dir.path().join("bad-adapter.json");
    let (code, report, _) = run(&[
        "--controller-codegen",
        "--hardware",
        bad_path.to_str().unwrap(),
        "--out",
        bad_out.to_str().unwrap(),
        "--adapter-out",
        bad_adapter.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["adapter_status"], "blocked");
    assert!(report["adapter_issues"].as_u64().unwrap_or(0) >= 2);
    Ok(())
}

#[test]
fn controller_codegen_validates_outputs_before_writing_and_derives_device_events() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("hardware.json");
    let hardware = json!({
        "schema_version": 1,
        "controller": "vpinmame",
        "rom": "test_rom",
        "switches": [
            {"id": "sw.1", "number": 1, "device": "drain", "event": ""},
            {"id": "sw.2", "number": 2, "event": "Shot_Hit"}
        ]
    });
    fs::write(&path, serde_json::to_vec_pretty(&hardware)?)?;

    // Existing --out is refused before creating adapter manifest.
    let existing = dir.path().join("exists.vbs");
    fs::write(&existing, b"keep")?;
    let adapter = dir.path().join("adapter-a.json");
    let (code, _, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        existing.to_str().unwrap(),
        "--adapter-out",
        adapter.to_str().unwrap(),
    ])?;
    assert_eq!(code, 4);
    assert!(stderr.contains("already exists"), "{stderr}");
    assert!(!adapter.exists());
    assert_eq!(fs::read(&existing)?, b"keep");

    // Colliding --out and --adapter-out are refused without overwriting either.
    let same = dir.path().join("same.out");
    let (code, _, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        same.to_str().unwrap(),
        "--adapter-out",
        same.to_str().unwrap(),
    ])?;
    assert_eq!(code, 4);
    assert!(stderr.contains("must be different paths"), "{stderr}");
    assert!(!same.exists());

    // Empty event falls back to id and the device mapping supplies drain detection.
    let out = dir.path().join("bindings.vbs");
    let adapter2 = dir.path().join("adapter-b.json");
    let (code, report, stderr) = run(&[
        "--controller-codegen",
        "--hardware",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--adapter-out",
        adapter2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["adapter_status"], "pass");
    let manifest: Value = serde_json::from_slice(&fs::read(&adapter2)?)?;
    assert_eq!(manifest["switches"][0]["event"], "sw.1");
    assert!(
        manifest["switches"][0]["function"]
            .as_str()
            .is_some_and(|f| f.contains("drain"))
    );
    Ok(())
}
