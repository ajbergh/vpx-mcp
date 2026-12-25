//! Phase 09 (non-Blender slice): pinned catalog resolution, aliases,
//! dependencies, mesh validation and the placement manifest.
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(request: &Path, assets: &Path) -> Result<(i32, Option<Value>, String)> {
    let output = Command::new(binary())
        .arg("--vpw-parts")
        .arg("--request")
        .arg(request)
        .arg("--assets-root")
        .arg(assets)
        .env_remove("VPX_ASSETS_ROOT")
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((
        output.status.code().unwrap_or(-1),
        serde_json::from_str(&stdout).ok(),
        stderr,
    ))
}

/// A unit square at z=1: one triangle, bounds 1 x 1 x 0 in VPX units.
const SQUARE: &str =
    "v 0 0 1\nv 1 0 1\nv 0 1 1\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n";

/// A taller variant so the bounds differ from the square.
const TALL: &str =
    "v 0 0 2\nv 1 0 2\nv 0 3 2\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n";

fn assets(root: &Path, mesh: &str, tall: &str) -> Result<()> {
    fs::create_dir_all(root.join("parts"))?;
    fs::create_dir_all(root.join("textures"))?;
    fs::write(root.join("parts/flipper.obj"), mesh)?;
    fs::write(root.join("parts/post.obj"), tall)?;
    fs::write(root.join("textures/rubber.png"), b"not really a png")?;
    Ok(())
}

fn catalog(mesh: &str, tall: &str) -> Value {
    json!({
        "id": "vpw-parts-2026-12-24",
        "pinned_at": "2026-12-24",
        "parts": [
            {
                "id": "vpw.flipper.standard",
                "manufacturer": "VPW",
                "kind": "flipper",
                "aliases": ["Left Flipper", "flipper-standard"],
                "file": "parts/flipper.obj",
                "sha256": sha(mesh.as_bytes()),
                "dimensions": [1.0, 1.0, 0.0],
                "pivot": [0.0, 0.0, 1.0],
                "dependencies": ["textures/rubber.png"],
                "attribution": "VPW",
                "license": "CC-BY-4.0"
            },
            {
                "id": "vpw.post.short",
                "manufacturer": "VPW",
                "kind": "post",
                "aliases": ["Post", "short post"],
                "file": "parts/post.obj",
                "sha256": sha(tall.as_bytes()),
                "dimensions": [1.0, 3.0, 0.0],
                "dependencies": ["textures/rubber.png", "textures/missing.png"],
                "attribution": "VPW",
                "license": "CC-BY-4.0"
            },
            {
                "id": "generic.post.short",
                "manufacturer": "Generic",
                "kind": "post",
                "aliases": ["Post"],
                "file": "parts/post.obj",
                "sha256": sha(tall.as_bytes()),
                "attribution": "Generic",
                "license": "MIT"
            }
        ]
    })
}

fn write_request(dir: &Path, request: &Value) -> Result<std::path::PathBuf> {
    let path = dir.join("request.json");
    fs::write(&path, serde_json::to_vec_pretty(request)?)?;
    Ok(path)
}

#[test]
fn a_vpw_part_is_resolved_by_alias_with_dependencies_and_unchanged_collision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("assets");
    assets(&root, SQUARE, TALL)?;
    let request = write_request(
        dir.path(),
        &json!({
            "schema_version": 1,
            "triangle_budget": 100,
            "catalog": catalog(SQUARE, TALL),
            "placements": [{
                "id": "plastic.left",
                "part": "left_flipper",
                "kind": "flipper",
                "at": [100.0, 200.0, 1.0],
                "rotation_deg": 12.5,
                "mirror": true,
                "max_dimensions": [50.0, 50.0, 50.0],
                "surface": "left_flipper_surface"
            }]
        }),
    )?;
    let (code, report, stderr) = run(&request, &root)?;
    assert_eq!(code, 0, "{stderr}");
    let report = report.expect("report");
    assert_eq!(report["status"], "resolved");
    assert_eq!(report["collision_unchanged"], true);
    assert_eq!(report["unique_meshes"], 1);
    assert_eq!(report["catalog"]["id"], "vpw-parts-2026-12-24");
    let placement = &report["placements"][0];
    assert_eq!(placement["part"], "vpw.flipper.standard");
    assert_eq!(placement["manufacturer"], "VPW");
    assert_eq!(placement["sha256"], placement["observed_sha256"]);
    assert_eq!(placement["transform"]["mirrored"], true);
    assert_eq!(placement["transform"]["rotation_deg"], 12.5);
    assert_eq!(placement["transform"]["pivot"], json!([0.0, 0.0, 1.0]));
    assert_eq!(placement["collision_owner"], "plastic.left");
    assert_eq!(placement["deduplicated"], false);
    assert_eq!(
        placement["dependencies"],
        json!([{"file": "textures/rubber.png", "present": true}])
    );
    assert_eq!(placement["mesh"]["triangles"], 1);
    assert_eq!(placement["mesh"]["vertices"], 3);
    // The mesh asset reports VPX coordinates; the plan keeps them verbatim and
    // the bounds check compares extents, so a flat plane stays flat.
    let low = placement["mesh"]["vpx_min"].as_array().expect("min");
    let high = placement["mesh"]["vpx_max"].as_array().expect("max");
    assert_eq!((low[0].as_f64(), high[0].as_f64()), (Some(0.0), Some(1.0)));
    assert_eq!((low[1].as_f64(), high[1].as_f64()), (Some(0.0), Some(1.0)));
    assert_eq!(high[2].as_f64(), low[2].as_f64());
    Ok(())
}

#[test]
fn aliases_ambiguity_kinds_and_missing_parts_are_reported() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("assets");
    assets(&root, SQUARE, TALL)?;
    let request = write_request(
        dir.path(),
        &json!({
            "schema_version": 1,
            "triangle_budget": 100,
            "catalog": catalog(SQUARE, TALL),
            "placements": [
                {"id": "post.one", "part": "post", "kind": "post", "at": [10.0, 10.0, 0.0]},
                {"id": "post.two", "part": "post", "kind": "post", "at": [20.0, 10.0, 0.0]},
                {"id": "wrong.kind", "part": "left flipper", "kind": "post", "at": [30.0, 10.0, 0.0]},
                {"id": "absent", "part": "ramp.wire.long", "kind": "wire", "at": [40.0, 10.0, 0.0]}
            ]
        }),
    )?;
    let (code, report, stderr) = run(&request, &root)?;
    assert_eq!(code, 3, "{stderr}");
    let report = report.expect("report");
    assert_eq!(report["status"], "blocked");
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or(""))
        .collect();
    // `Post` is claimed by the VPW and the Generic part: the VPW part wins.
    assert_eq!(
        report["placements"][0]["part"], "vpw.post.short",
        "{report}"
    );
    assert!(codes.contains(&"kind_mismatch"), "{codes:?}");
    assert!(codes.contains(&"missing_part"), "{codes:?}");
    assert!(!codes.contains(&"ambiguous_alias"), "{codes:?}");

    // Without a VPW candidate the alias stays ambiguous.
    let mut ambiguous = catalog(SQUARE, TALL);
    ambiguous["parts"][0]["manufacturer"] = json!("Generic");
    ambiguous["parts"][2]["aliases"] = json!(["Left Flipper", "Post"]);
    ambiguous["parts"][2]["kind"] = json!("flipper");
    let request = write_request(
        dir.path(),
        &json!({
            "schema_version": 1,
            "triangle_budget": 100,
            "catalog": ambiguous,
            "placements": [{"id": "flipper.one", "part": "Left Flipper", "kind": "flipper", "at": [0.0, 0.0, 0.0]}]
        }),
    )?;
    let (code, report, _) = run(&request, &root)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let issue = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .find(|issue| issue["code"] == "ambiguous_alias")
        .expect("ambiguous alias");
    assert_eq!(
        issue["ids"],
        json!(["flipper.one", "vpw.flipper.standard", "generic.post.short"])
    );
    assert!(report["placements"][0]["part"].is_null());
    Ok(())
}

#[test]
fn dependencies_hashes_dimensions_duplicates_and_ownership_are_checked() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("assets");
    assets(&root, SQUARE, TALL)?;
    // The VPW post no longer matches its pinned digest and lost its attribution.
    let mut catalog_value = catalog(SQUARE, TALL);
    catalog_value["parts"][1]["dimensions"] = json!([9.0, 9.0, 9.0]);
    catalog_value["parts"][1]["sha256"] = json!(sha(b"a different original"));
    catalog_value["parts"][1]["attribution"] = json!("");
    let request = write_request(
        dir.path(),
        &json!({
            "schema_version": 1,
            "triangle_budget": 1,
            "catalog": catalog_value,
            "placements": [
                {"id": "post.one", "part": "vpw.post.short", "kind": "post", "at": [0.0, 0.0, 0.0],
                 "mirror": true, "max_dimensions": [1.0, 1.0, 1.0], "surface": "post_surface"},
                {"id": "post.two", "part": "vpw.post.short", "kind": "post", "at": [50.0, 0.0, 0.0],
                 "surface": "post_surface"},
                {"id": "post.three", "part": "vpw.post.short", "kind": "post", "at": [90.0, 0.0, 0.0]}
            ]
        }),
    )?;
    let (code, report, stderr) = run(&request, &root)?;
    assert_eq!(code, 3, "{stderr}");
    let report = report.expect("report");
    let issues = report["issues"].as_array().expect("issues");
    let has = |code: &str| issues.iter().any(|issue| issue["code"] == code);
    assert!(has("missing_dependency"), "{issues:?}");
    assert!(has("hash_mismatch"), "{issues:?}");
    assert!(has("bounds_mismatch"), "{issues:?}");
    assert!(has("incompatible_dimensions"), "{issues:?}");
    assert!(has("missing_attribution"), "{issues:?}");
    assert!(has("duplicate_collision_owner"), "{issues:?}");
    // Three placements share one mesh: every report says so, one unique mesh.
    assert_eq!(report["unique_meshes"], 1);
    for placement in report["placements"].as_array().expect("placements") {
        assert_eq!(placement["deduplicated"], true, "{placement}");
        assert_eq!(placement["collision_owner"], placement["id"]);
    }
    assert_eq!(report["placements"][0]["transform"]["mirrored"], true);
    assert_eq!(report["placements"][1]["transform"]["mirrored"], false);
    // A single triangle does not exceed a budget of one triangle.
    assert!(!has("oversized_mesh"), "{issues:?}");
    Ok(())
}

#[test]
fn a_tampered_mesh_and_a_missing_mesh_are_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("assets");
    assets(&root, SQUARE, TALL)?;
    let mut catalog_value = catalog(SQUARE, TALL);
    // The pinned digest no longer matches the file on disk.
    catalog_value["parts"][0]["sha256"] = json!(sha(b"the old bytes"));
    let request = write_request(
        dir.path(),
        &json!({
            "schema_version": 1,
            "triangle_budget": 100,
            "catalog": catalog_value,
            "placements": [{"id": "flipper.one", "part": "vpw.flipper.standard", "kind": "flipper", "at": [0.0, 0.0, 0.0]}]
        }),
    )?;
    let (code, report, _) = run(&request, &root)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    assert_eq!(report["issues"][0]["code"], "hash_mismatch");
    assert_eq!(report["placements"][0]["sha256"], sha(b"the old bytes"));
    assert_eq!(
        report["placements"][0]["observed_sha256"],
        sha(SQUARE.as_bytes())
    );

    // The mesh file itself is gone.
    fs::remove_file(root.join("parts/flipper.obj"))?;
    let (code, report, _) = run(&request, &root)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let issues = report["issues"].as_array().expect("issues");
    assert!(
        issues
            .iter()
            .any(|issue| issue["code"] == "missing_mesh_file"),
        "{issues:?}"
    );
    assert!(report["placements"][0]["mesh"].is_null());
    Ok(())
}

#[test]
fn invalid_requests_and_duplicate_catalog_entries_are_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("assets");
    assets(&root, SQUARE, TALL)?;

    // A duplicate part id is reported.
    let mut catalog_value = catalog(SQUARE, TALL);
    let duplicate = catalog_value["parts"][0].clone();
    catalog_value["parts"]
        .as_array_mut()
        .expect("parts")
        .push(duplicate);
    let request = write_request(
        dir.path(),
        &json!({"schema_version": 1, "catalog": catalog_value, "placements": []}),
    )?;
    let (code, report, _) = run(&request, &root)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    assert_eq!(report["issues"][0]["code"], "duplicate_part_id");

    // A malformed digest and an unknown field are invalid input.
    let mut bad_digest = catalog(SQUARE, TALL);
    bad_digest["parts"][0]["sha256"] = json!("too short");
    let request = write_request(
        dir.path(),
        &json!({"schema_version": 1, "catalog": bad_digest, "placements": []}),
    )?;
    let (code, _, stderr) = run(&request, &root)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_PARTS_INVALID_INPUT"), "{stderr}");
    assert!(stderr.contains("64 character hex sha256"), "{stderr}");

    let request = write_request(
        dir.path(),
        &json!({"schema_version": 1, "catalog": catalog(SQUARE, TALL), "placements": [], "extra": true}),
    )?;
    let (code, _, stderr) = run(&request, &root)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("unknown field"), "{stderr}");

    // Traversal in a catalog path is refused rather than read.
    let mut traversal = catalog(SQUARE, TALL);
    traversal["parts"][0]["file"] = json!("../outside.obj");
    let request = write_request(
        dir.path(),
        &json!({
            "schema_version": 1,
            "catalog": traversal,
            "placements": [{"id": "flipper.one", "part": "vpw.flipper.standard", "kind": "flipper", "at": [0.0, 0.0, 0.0]}]
        }),
    )?;
    let (code, report, _) = run(&request, &root)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    assert_eq!(report["issues"][0]["code"], "missing_mesh_file");
    assert!(
        report["issues"][0]["message"]
            .as_str()
            .unwrap_or("")
            .contains("traversal")
    );
    Ok(())
}
