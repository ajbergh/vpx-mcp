//! Generated inputs. No player, host script execution or online data.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn scan(root: &Path, command: &str, request: &Value, exit: i32) -> Value {
    let mut proc = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    proc.arg(command)
        .env("VPX_TABLES_ROOT", root)
        .env(
            "VPX_SCRIPT_ROOTS",
            json!({"app":root.join("app"),"prefs":root.join("prefs")}).to_string(),
        )
        .env_remove("VPX_COMMUNITY_INDEX")
        .env_remove("VPX_COMMUNITY_SHA256");
    let path = root.join("index.json");
    if let Ok(bytes) = fs::read(&path) {
        proc.env("VPX_COMMUNITY_INDEX", path)
            .env("VPX_COMMUNITY_SHA256", hash(&bytes));
    }
    let mut child = proc
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(
        result.status.code(),
        Some(exit),
        "{} {}",
        String::from_utf8_lossy(&result.stderr),
        String::from_utf8_lossy(&result.stdout)
    );
    if exit == 2 {
        assert!(result.stdout.is_empty());
        Value::Null
    } else {
        serde_json::from_slice(&result.stdout).unwrap()
    }
}
fn setup() -> (tempfile::TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("app/scripts")).unwrap();
    fs::create_dir(root.join("prefs")).unwrap();
    vpin::vpx::new_minimal_vpx(root.join("Test.vpx")).unwrap();
    let req = json!({"schema_version":1,"path":"Test.vpx","profiles":[{"id":"modern","platform":"windows","player_build":7328,"application_root":"app","preferences_root":"prefs"}]});
    (dir, req)
}
const SCAN: &str = "--analyze-compatibility";
#[test]
fn sidecars_pages_profiles_and_partial_results() {
    let (dir, mut req) = setup();
    let root = dir.path();
    let table = root.join("Test.vpx");
    let script = root.join("Test.vbs");
    let side = b"SaveValue \"a\",\"b\",1\r\nTable1.Rotation = 3\r\n";
    fs::write(&script, side).unwrap();
    fs::copy(&table, root.join("Old.vpx")).unwrap();
    fs::write(root.join("Old.vbs"), [b"\r\n".as_slice(), side].concat()).unwrap();
    req["detectors"] = json!(["camera", "saved-values"]);
    req["limit"] = json!(1);
    let first = scan(root, SCAN, &req, 0);
    assert_eq!(
        first,
        scan(root, "--generate-compatibility-snapshot", &req, 0)
    );
    let a = &first["profiles"][0];
    assert_eq!(a["next_offset"], 1);
    assert_eq!(
        a["evidence"][0]["playtest"]["deployment_sha256"],
        a["deployment_sha256"]
    );
    req["offset"] = json!(1);
    let next = scan(root, SCAN, &req, 0);
    assert_eq!(next["profiles"][0]["snapshot"], a["snapshot"]);
    assert_ne!(next["profiles"][0]["evidence"], a["evidence"]);
    assert!(next["profiles"][0]["next_offset"].is_null());
    let pair = json!({"candidate":req,"base_path":"Old.vpx"});
    let r = scan(root, "--compare-table-compatibility", &pair, 0);
    assert_eq!(r["profiles"][0]["comparison"]["counts"]["existing"], 2);
    assert_eq!(r["profiles"][0]["selection_changed"], true);
    fs::write(&script, b"SaveValue \"a\",\"b\",1\r\nExecute cmd").unwrap();
    let r = scan(root, "--compare-table-compatibility", &pair, 3);
    assert_eq!(r["profiles"][0]["comparison"]["counts"]["unassessed"], 1);
    let other = json!({"id":"unknown","platform":"windows","player_build":9999});
    req["profiles"].as_array_mut().unwrap().push(other);
    let partial = scan(root, SCAN, &req, 3);
    assert_eq!(partial["profiles"][1]["snapshot"]["findings"], json!([]));
    assert_eq!(
        partial["profiles"][1]["scripts"]["coverage_complete"],
        false
    );
    req["domain"] = json!("rendering");
    scan(root, SCAN, &req, 2);
    req["domain"] = Value::Null;
    req["detectors"] = json!(["camera", "camera"]);
    scan(root, SCAN, &req, 2);
    req["path"] = json!("../bad.vpx");
    scan(root, SCAN, &req, 2);
}
#[test]
fn trusted_hash_index_and_folder_precedence() {
    let (dir, mut req) = setup();
    let root = dir.path();
    req["detectors"] = json!(["community", "folder-script"]);
    let folder = root.join(root.file_name().unwrap()).with_extension("vbs");
    let source = b"' original";
    fs::write(&folder, source).unwrap();
    let first = scan(root, SCAN, &req, 3);
    assert_eq!(
        first["profiles"][0]["snapshot"]["findings"][0]["check_id"],
        "folder-script"
    );
    let replacement = b"' approved";
    let target = hash(replacement);
    let index = root.join("index.json");
    let row = json!({"original":hash(source),"replacement":target});
    fs::write(
        &index,
        json!({"schema_version":1,"entries":[row]}).to_string(),
    )
    .unwrap();
    scan(root, SCAN, &req, 3);
    fs::write(root.join(format!("{target}.vbs")), replacement).unwrap();
    let ok = scan(root, SCAN, &req, 0);
    assert_eq!(
        ok["profiles"][0]["snapshot"]["findings"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    fs::write(root.join("Test.vbs"), replacement).unwrap();
    let clear = scan(root, SCAN, &req, 0);
    assert_eq!(clear["profiles"][0]["snapshot"]["findings"], json!([]));
    fs::write(
        index,
        json!({"schema_version":1,"entries":[row,row]}).to_string(),
    )
    .unwrap();
    scan(root, SCAN, &req, 3);
}
#[test]
#[ignore = "generated end-to-end benchmark"]
fn benchmark_profiles() {
    let (dir, mut req) = setup();
    let root = dir.path();
    fs::write(
        root.join("Test.vbs"),
        b"Table1.Rotation = 2\r\n".repeat(50000),
    )
    .unwrap();
    for n in [1, 8] {
        req["profiles"]=Value::Array((0..n).map(|i|json!({"id":format!("p{i}"),"player_build":7328,"platform":"windows","application_root":"app","preferences_root":"prefs"})).collect());
        let t = std::time::Instant::now();
        let report = scan(root, SCAN, &req, 3);
        assert_eq!(report, scan(root, SCAN, &req, 3));
        println!(
            "{n} profiles x 41 checks, two isolated runs: {:?}",
            t.elapsed()
        );
    }
}
