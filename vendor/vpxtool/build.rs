use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use walkdir::WalkDir;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = Path::new("src");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut files = ["Cargo.toml", "UPSTREAM.json", "build.rs"]
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    for entry in WalkDir::new(source) {
        let entry = entry?;
        if entry.file_type().is_file() {
            files.push(entry.into_path());
        }
    }
    // Match scripts/vpxtool_provenance.py on every checkout platform.
    let mut files = files
        .into_iter()
        .map(|path| {
            let name = path.to_str().unwrap();
            (name.replace('\\', "/"), path)
        })
        .collect::<Vec<_>>();
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let mut hash = Sha256::new();
    for (name, path) in files {
        println!("cargo:rerun-if-changed={}", path.display());
        let contents = fs::read_to_string(path)?.replace("\r\n", "\n");
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(Sha256::digest(contents.as_bytes()));
    }
    let hex: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    println!("cargo:rustc-env=VPXTOOL_SOURCE_SHA256={hex}");
    Ok(())
}
