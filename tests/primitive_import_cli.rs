//! CLI coverage for the primitive authoring import pipeline.
//!
//! Builds a real minimal extracted tree with vpin, imports one OBJ primitive,
//! then reads the tree back with vpin to prove the generated JSON, sidecar mesh
//! and images index are assemble-compatible.
use serde_json::Value;
use std::fs;
use std::process::Command;

const TINY_PNG: [u8; 68] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
    0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1,
    39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const CUBE: &str = "o cube\nv 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nv 0 0 4\nv 2 0 4\nv 2 2 4\nv 0 2 4\n\
vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\n\
f 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/4/1\n\
f 5/1/1 6/2/1 7/3/1\nf 5/1/1 7/3/1 8/4/1\n\
f 1/1/1 2/2/1 6/3/1\nf 1/1/1 6/3/1 5/4/1\n\
f 2/1/1 3/2/1 7/3/1\nf 2/1/1 7/3/1 6/4/1\n\
f 3/1/1 4/2/1 8/3/1\nf 3/1/1 8/3/1 7/4/1\n\
f 4/1/1 1/2/1 5/3/1\nf 4/1/1 5/3/1 8/4/1\n";

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn primitive_import_cli_generates_assemblable_tree_and_refuses_clobber() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let table_path = workspace.path().join("Fixture.vpx");
    vpin::vpx::new_minimal_vpx(&table_path)?;
    let table = vpin::vpx::read(&table_path)?;
    let tree = workspace.path().join("tree");
    vpin::vpx::expanded::write(&table, &tree, &Default::default())?;
    assert!(tree.join("gameitems.json").is_file());

    let source = workspace.path().join("src");
    fs::create_dir_all(&source)?;
    let obj = source.join("piece.obj");
    let obj_text = format!("mtllib piece.mtl\n{CUBE}");
    fs::write(&obj, obj_text)?;
    fs::write(source.join("piece.mtl"), "newmtl piece\nmap_Kd atlas.png\n")?;
    fs::write(source.join("atlas.png"), TINY_PNG)?;

    let out_arg = tree.to_str().unwrap();
    let obj_arg = obj.to_str().unwrap();
    let source_arg = source.to_str().unwrap();
    let output = run(&[
        "--primitive-import",
        obj_arg,
        "--name",
        "CliPart",
        "--out-dir",
        out_arg,
        "--textures",
        source_arg,
        "--pivot",
        "1,1,1",
        "--scale",
        "1,2,3",
        "--rot",
        "0,0,90",
        "--json",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["status"], "imported", "{report}");
    assert_eq!(report["exit_code"], 0);
    assert_eq!(
        report["generated"]["item_json"],
        "gameitems/Primitive.CliPart.json"
    );
    assert_eq!(
        report["generated"]["mesh"],
        "gameitems/Primitive.CliPart.obj"
    );
    assert_eq!(
        report["generated"]["images"][0]["destination"],
        "images/atlas.png"
    );
    assert_eq!(
        report["texture_references"],
        serde_json::json!(["atlas.png"])
    );
    assert_eq!(
        report["pivot"]["position_vpx"],
        serde_json::json!([1.0, 1.0, -1.0])
    );
    assert_eq!(
        report["bounds"]["source"]["min"],
        serde_json::json!([0.0, 0.0, 0.0])
    );
    assert_eq!(
        report["bounds"]["source"]["max"],
        serde_json::json!([2.0, 2.0, 4.0])
    );
    assert_eq!(
        report["bounds"]["vpx_local"]["min"],
        serde_json::json!([-1.0, -1.0, -3.0])
    );
    assert_eq!(
        report["bounds"]["vpx_local"]["max"],
        serde_json::json!([1.0, 1.0, 1.0])
    );
    assert_eq!(report["counts"]["vertices"], 8);
    assert_eq!(report["counts"]["triangles"], 12);

    let item_path = tree.join("gameitems/Primitive.CliPart.json");
    assert!(item_path.is_file());
    assert!(tree.join("gameitems/Primitive.CliPart.obj").is_file());
    assert_eq!(fs::read(tree.join("images/atlas.png"))?, TINY_PNG.to_vec());

    // Read the imported tree back through vpin; this assembles the JSON shape,
    // sidecar OBJ axis conversion and image catalog together.
    let reconstructed = vpin::vpx::expanded::read(&tree)?;
    let primitive = reconstructed
        .gameitems
        .iter()
        .find_map(|item| match item {
            vpin::vpx::gameitem::GameItemEnum::Primitive(primitive)
                if primitive.name == "CliPart" =>
            {
                Some(primitive)
            }
            _ => None,
        })
        .expect("imported primitive is present");
    assert!(primitive.use_3d_mesh);
    assert_eq!(
        primitive.mesh_file_name.as_deref(),
        Some("Primitive.CliPart.obj")
    );
    assert_eq!(primitive.position.x, 1.0);
    assert_eq!(primitive.position.y, 1.0);
    assert_eq!(primitive.position.z, -1.0);
    assert_eq!(primitive.size.x, 1.0);
    assert_eq!(primitive.size.y, 2.0);
    assert_eq!(primitive.size.z, 3.0);
    assert_eq!(&primitive.rot_and_tra[..3], &[0.0, 0.0, 90.0]);
    assert_eq!(primitive.image, "atlas");
    assert_eq!(primitive.is_visible, true);
    assert_eq!(primitive.is_collidable, true);

    let mesh = primitive
        .read_mesh()?
        .expect("imported primitive has mesh data");
    // vpin's OBJ normalizer deduplicates (position, UV, normal) corners.
    assert!(mesh.vertices.len() >= 8, "{}", mesh.vertices.len());
    assert_eq!(mesh.indices.len(), 12);
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for vertex in &mesh.vertices {
        min_z = min_z.min(vertex.vertex.z);
        max_z = max_z.max(vertex.vertex.z);
    }
    // Tree OBJ local Z is -1..3; assembly reflects Z into VPX-native -3..1.
    assert!((min_z + 3.0).abs() < 1e-5, "{min_z}");
    assert!((max_z - 1.0).abs() < 1e-5, "{max_z}");
    assert!(
        reconstructed
            .images
            .iter()
            .any(|image| image.name == "atlas")
    );

    // The generated tree passes the bounded assemble validator.
    let validated = run(&["--assemble-validate", out_arg, "--json", "-"]);
    assert_eq!(
        validated.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&validated.stdout),
        text(&validated.stderr)
    );

    // No-clobber: second import without --force exits 2 and leaves files alone.
    let item_before = fs::read(&item_path)?;
    let refused = run(&[
        "--primitive-import",
        obj_arg,
        "--name",
        "CliPart",
        "--out-dir",
        out_arg,
        "--textures",
        source_arg,
    ]);
    assert_eq!(refused.status.code(), Some(2), "{}", text(&refused.stderr));
    assert!(text(&refused.stderr).contains("already exists"));
    assert_eq!(fs::read(&item_path)?, item_before);
    Ok(())
}

#[test]
fn primitive_import_cli_exit_codes_cover_invalid_and_findings() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tree = workspace.path().join("tree");
    fs::create_dir_all(tree.join("gameitems"))?;
    fs::write(tree.join("gameitems.json"), "[]")?;
    fs::write(tree.join("images.json"), "[]")?;
    let source = workspace.path().join("piece.obj");
    fs::write(&source, CUBE)?;
    let out_arg = tree.to_str().unwrap();
    let source_arg = source.to_str().unwrap();

    // Bore intrusion finding is written and exits 3.
    let intruding = run(&[
        "--primitive-import",
        source_arg,
        "--name",
        "BoreHit",
        "--out-dir",
        out_arg,
        "--pivot",
        "1,1,1",
        "--bore",
        "2,4,z",
    ]);
    assert_eq!(
        intruding.status.code(),
        Some(3),
        "stdout={} stderr={}",
        text(&intruding.stdout),
        text(&intruding.stderr)
    );
    let report: Value = serde_json::from_slice(&intruding.stdout)?;
    assert_eq!(report["status"], "imported_with_findings");
    assert_eq!(report["bore"]["clear"], false);
    assert_eq!(report["bore"]["intrusion_vertices"], 4);
    assert_eq!(report["findings"][0]["code"], "bore.intrusion");
    assert!(tree.join("gameitems/Primitive.BoreHit.json").is_file());

    // Invalid OBJ exits 2 without writing.
    let bad = workspace.path().join("bad.obj");
    fs::write(&bad, "v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3\n")?;
    let invalid = run(&[
        "--primitive-import",
        bad.to_str().unwrap(),
        "--name",
        "BadPart",
        "--out-dir",
        out_arg,
    ]);
    assert_eq!(invalid.status.code(), Some(2), "{}", text(&invalid.stderr));
    assert!(!tree.join("gameitems/Primitive.BadPart.json").exists());

    // Missing options exit 2.
    let missing = run(&["--primitive-import", source_arg]);
    assert_eq!(missing.status.code(), Some(2));
    Ok(())
}
