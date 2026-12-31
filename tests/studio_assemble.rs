use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn fixture_root() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("temp workspace");
    copy_tree(Path::new("fixtures/studio/practice"), root.path());
    root
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn run(root: &Path, proposals: Option<&Path>) -> Output {
    let mut command = Command::new(binary());
    command.args(["--studio", "assemble", "--root"]);
    command.arg(root);
    if let Some(proposals) = proposals {
        command.args(["--proposals"]);
        command.arg(proposals);
    }
    command.output().expect("run studio assemble")
}

fn read_json(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn snapshot(root: &Path) -> Value {
    let output = Command::new(binary())
        .args(["--studio", "snapshot", "--root"])
        .arg(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn proposal(snapshot: &Value, component_id: &str, changes: Vec<Value>) -> Value {
    let component = &snapshot["components"][component_id];
    let mut reads = serde_json::Map::new();
    for dependency in component["reads"].as_array().unwrap() {
        let key = dependency.as_str().unwrap();
        reads.insert(key.to_owned(), snapshot["input_digests"][key].clone());
    }
    let own_key = format!("component:{component_id}");
    reads.insert(own_key.clone(), snapshot["input_digests"][own_key].clone());
    json!({
        "schema_version": 1,
        "task_id": component_id,
        "attempt": 1,
        "owner": component_id,
        "base_revision": snapshot["revision"],
        "read_dependencies": reads,
        "owned_ids": component["owns"],
        "changes": changes,
        "asset_digests": {},
        "checks": [],
        "assumptions": []
    })
}

fn proposal_file(root: &Path, values: &[Value]) -> PathBuf {
    let path = PathBuf::from("proposal-input.json");
    fs::write(root.join(&path), serde_json::to_vec(values).unwrap()).unwrap();
    path
}

fn published_pointer(root: &Path) -> Value {
    read_json(root.join("runs/current.json"))
}

fn assert_published(root: &Path, output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    for key in [
        "schema_version",
        "snapshot_revision",
        "run",
        "normalized_design_sha256",
        "semantic_snapshot_sha256",
        "candidate_sha256",
        "tool_sha256",
        "receipt_sha256",
    ] {
        assert!(
            report.get(key).is_some(),
            "missing report field {key}: {report}"
        );
    }
    assert_eq!(report["schema_version"], 1);
    let run = report["run"].as_str().unwrap();
    let candidate = root
        .join("runs/revisions")
        .join(run)
        .join("build/candidate.vpx");
    assert!(candidate.is_file(), "missing {}", candidate.display());
    assert_eq!(published_pointer(root)["run"], run);
    report
}

#[test]
fn assemble_publishes_frozen_fixture_and_is_permutation_stable() {
    let first_root = fixture_root();
    let first_snapshot = snapshot(first_root.path());
    let mut proposals: Vec<_> = ["ramp", "inserts"]
        .into_iter()
        .map(|id| {
            proposal(
                &first_snapshot,
                id,
                first_snapshot["components"][id]["devices"]
                    .as_array()
                    .unwrap()
                    .clone(),
            )
        })
        .collect();
    let first_proposals = proposal_file(first_root.path(), &proposals);
    let first = assert_published(
        first_root.path(),
        &run(first_root.path(), Some(&first_proposals)),
    );

    let second_root = fixture_root();
    let second_snapshot = snapshot(second_root.path());
    assert_eq!(first_snapshot["revision"], second_snapshot["revision"]);
    proposals.reverse();
    let second_proposals = proposal_file(second_root.path(), &proposals);
    let second = assert_published(
        second_root.path(),
        &run(second_root.path(), Some(&second_proposals)),
    );

    for key in ["normalized_design_sha256", "semantic_snapshot_sha256"] {
        assert_eq!(first[key], second[key], "unstable {key}");
    }
}

#[test]
fn assemble_rejects_missing_dependencies_and_preserves_current_pointer() {
    let root = fixture_root();
    let good = assert_published(root.path(), &run(root.path(), None));
    let old_pointer = published_pointer(root.path());
    let snap = snapshot(root.path());
    let mut invalid = proposal(
        &snap,
        "ramp",
        snap["components"]["ramp"]["devices"]
            .as_array()
            .unwrap()
            .clone(),
    );
    invalid["read_dependencies"]["layout"] = json!("0".repeat(64));
    let proposals = proposal_file(root.path(), &[invalid]);
    let failed = run(root.path(), Some(&proposals));
    assert_eq!(failed.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&failed.stderr).contains("read dependencies"));
    assert_eq!(published_pointer(root.path()), old_pointer);
    assert!(good["run"].is_string());
}

#[test]
fn assemble_rechecks_disjoint_proposals_after_an_input_revision_changes() {
    let root = fixture_root();
    let old = snapshot(root.path());
    let inserts = &old["components"]["inserts"]["devices"];
    let inserts = proposal(&old, "inserts", inserts.as_array().unwrap().clone());
    let file = root.path().join("components/ramp.json");
    let mut ramp = read_json(&file);
    ramp["devices"][0]["points"][0] = json!([310.0, 1430.0]);
    fs::write(file, serde_json::to_vec(&ramp).unwrap()).unwrap();
    let proposals = proposal_file(root.path(), &[inserts]);
    let published = assert_published(root.path(), &run(root.path(), Some(&proposals)));
    assert_ne!(published["snapshot_revision"], old["revision"]);
}

#[test]
fn assemble_rejects_native_name_collision_and_preserves_current_pointer() {
    let root = fixture_root();
    assert_published(root.path(), &run(root.path(), None));
    let old_pointer = published_pointer(root.path());
    let file = root.path().join("layout.json");
    let mut layout = read_json(&file);
    for id in ["FlipperLeft_", "FlipperLeft-"] {
        layout["devices"].as_array_mut().unwrap().push(json!({
            "kind": "light", "id": id, "x": 250.0, "y": 250.0,
            "radius": 5.0, "color": [255, 255, 255], "intensity": 1.0,
        }));
    }
    fs::write(file, serde_json::to_vec(&layout).unwrap()).unwrap();
    let failed = run(root.path(), None);
    assert_eq!(failed.status.code(), Some(2));
    let errors = String::from_utf8_lossy(&failed.stderr);
    assert!(errors.contains("native name"), "{errors}");
    assert_eq!(published_pointer(root.path()), old_pointer);
}

#[test]
fn assemble_preserves_the_good_candidate_when_layout_or_compilation_fails() {
    let root = fixture_root();
    assert_published(root.path(), &run(root.path(), None));
    let old_pointer = published_pointer(root.path());
    let snap = snapshot(root.path());
    for (id, reason) in [("ramp", "overlapping_colliders"), ("inserts", "intensity")] {
        let mut devices = snap["components"][id]["devices"]
            .as_array()
            .unwrap()
            .clone();
        if id == "ramp" {
            devices[0]["points"][0] = json!([340.0, 1600.0]);
        } else {
            devices[0]["intensity"] = json!(100.0);
        }
        let proposals = proposal_file(root.path(), &[proposal(&snap, id, devices)]);
        let failed = run(root.path(), Some(&proposals));
        assert_eq!(failed.status.code(), Some(2));
        let errors = String::from_utf8_lossy(&failed.stderr);
        assert!(errors.contains(reason), "expected {reason}: {errors}");
        assert_eq!(published_pointer(root.path()), old_pointer);
    }
}

fn task(root: &Path, action: &str, operands: &[&str]) -> Output {
    Command::new(binary())
        .args(["--studio", "tasks", action])
        .arg(root)
        .args(operands)
        .output()
        .expect("run Studio tasks")
}

fn success(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("Studio output JSON")
}

#[test]
fn journal_submissions_publish_and_gate_integration_on_the_active_candidate() {
    let fixture = fixture_root();
    let root = fixture.path();
    assert_eq!(task(root, "status", &[]).status.code(), Some(2));
    assert!(!root.join("runs").exists());
    success(task(root, "init", &[]));
    let lease = success(task(root, "claim", &["ramp", "specialist", "120"]));
    assert_eq!(lease["owner"], "ramp");
    assert_eq!(lease["worker"], "specialist");
    let token = lease["token"].as_u64().unwrap().to_string();
    let snap = snapshot(root);
    let mut devices = snap["components"]["ramp"]["devices"]
        .as_array()
        .unwrap()
        .clone();
    devices[0]["points"][0] = json!([310.0, 1430.0]);
    let proposal = proposal(&snap, "ramp", devices);
    fs::write(
        root.join("ramp.json"),
        serde_json::to_vec(&proposal).unwrap(),
    )
    .unwrap();
    let submit = ["ramp", &token, "ramp-one", "ramp.json"];
    assert_eq!(success(task(root, "submit", &submit))["replayed"], false);
    assert_eq!(success(task(root, "submit", &submit))["replayed"], true);
    let transition = ["ramp", &token];
    assert_eq!(success(task(root, "validate", &transition)), "validated");
    assert_eq!(task(root, "integrate", &transition).status.code(), Some(2));
    let proposals = success(task(root, "proposals", &[]));
    let file = proposal_file(root, proposals.as_array().unwrap());
    assert_published(root, &run(root, Some(&file)));
    assert_eq!(success(task(root, "integrate", &transition)), "integrated");
    let status = success(task(root, "status", &[]));
    assert!(
        status["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|task| task["id"] == "ramp" && task["state"] == "integrated")
    );
}

fn visual_check(root: &Path) -> (Option<i32>, Value) {
    let output = Command::new(binary())
        .args(["--studio", "visual-check", "--root"])
        .arg(root)
        .output()
        .expect("run studio visual-check");
    let value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    (output.status.code(), value)
}

fn has_issue(area: &Value, wanted: &str) -> bool {
    area["issues"]
        .as_array()
        .is_some_and(|issues| issues.iter().any(|item| item == wanted))
}

#[test]
fn visual_check_detects_seeded_defects_and_invalidates_stale_bakes() {
    let root = fixture_root();
    assert_published(&root.path().to_path_buf(), &run(root.path(), None));
    let (code, baseline) = visual_check(root.path());
    assert_eq!(code, Some(0), "{baseline}");
    assert_eq!(baseline["status"], "pass");
    assert_eq!(baseline["evidence"], "synthetic");
    assert_eq!(baseline["issues"], json!([]));
    for name in ["InsertLeft", "InsertCenter", "InsertRight"] {
        assert_eq!(baseline["inserts"][name]["iou"], 1.0, "{name}");
    }
    for name in ["GIUpper", "GILower"] {
        assert_eq!(baseline["gi_zones"][name]["iou"], 1.0, "{name}");
    }
    assert_eq!(
        baseline["candidate_texture_sha256"].as_str().map(str::len),
        Some(64)
    );
    assert_eq!(baseline["texture_sha256"].as_str().map(str::len), Some(64));
    for (name, landmark) in baseline["landmarks"].as_object().expect("landmarks") {
        assert_eq!(landmark["issue"], Value::Null, "{name}");
    }
    let bake = baseline["bake_input_sha256"].clone();

    // A geometry-only change that keeps landmarks valid still changes the bake input.
    let layout_path = root.path().join("layout.json");
    let mut layout = read_json(&layout_path);
    layout["devices"][5]["x"] = json!(170.0);
    fs::write(&layout_path, serde_json::to_vec_pretty(&layout).unwrap()).unwrap();
    assert_published(&root.path().to_path_buf(), &run(root.path(), None));
    let (code, moved) = visual_check(root.path());
    assert_eq!(code, Some(0), "{moved}");
    assert_eq!(moved["status"], "pass");
    assert_ne!(moved["bake_input_sha256"], bake);
    assert_ne!(moved["geometry_sha256"], baseline["geometry_sha256"]);

    // Seed a shifted insert and a removed GI zone in the fixture copy.
    let inserts_path = root.path().join("components/inserts.json");
    let mut inserts = read_json(&inserts_path);
    for device in inserts["devices"].as_array_mut().unwrap() {
        if device["id"] == "InsertLeft" {
            device["x"] = json!(393.0);
        }
    }
    fs::write(&inserts_path, serde_json::to_vec_pretty(&inserts).unwrap()).unwrap();
    let gi_path = root.path().join("components/gi.json");
    let mut gi = read_json(&gi_path);
    gi["devices"]
        .as_array_mut()
        .unwrap()
        .retain(|device| device["id"] != "GILower");
    gi["owns"]
        .as_array_mut()
        .unwrap()
        .retain(|id| id != "GILower");
    fs::write(&gi_path, serde_json::to_vec_pretty(&gi).unwrap()).unwrap();
    assert_published(&root.path().to_path_buf(), &run(root.path(), None));
    let (code, failed) = visual_check(root.path());
    assert_eq!(code, Some(3), "{failed}");
    assert_eq!(failed["status"], "fail");
    assert!(has_issue(
        &failed["inserts"]["InsertLeft"],
        "shifted_insert"
    ));
    assert!(has_issue(&failed["inserts"]["InsertLeft"], "mask_mismatch"));
    assert!(failed["inserts"]["InsertLeft"]["iou"].as_f64().unwrap() < 0.98);
    assert_eq!(failed["inserts"]["InsertRight"]["issues"], json!([]));
    assert!(has_issue(&failed["gi_zones"]["GILower"], "missing_gi_zone"));
    assert_eq!(failed["gi_zones"]["GILower"]["iou"], 0.0);
    assert_eq!(failed["gi_zones"]["GIUpper"]["issues"], json!([]));
}
