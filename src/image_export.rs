//! Image payload export by name (C5 of the conversion workflow).
//!
//! Writes exactly one stored image payload to a fresh file. The bytes are the
//! stored ones: the original encoded file for an imported image, or the stored
//! LZW bitmap data for a legacy bitmap. Nothing is re-encoded, and a linked
//! (external) image is reported instead of writing a placeholder.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// One image payload written to a fresh file.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExportedImage {
    pub schema_version: u32,
    /// The image name as stored.
    pub name: String,
    /// Stored image index in the table.
    pub index: usize,
    /// File the payload was written to.
    pub file: String,
    /// Bytes written.
    pub bytes: usize,
    /// SHA-256 of the written bytes, lowercase hex.
    pub sha256: String,
    /// `encoded` (original file bytes) or `lzw-bitmap` (stored bitmap data).
    pub stored_form: String,
    /// Extension inferred from the stored import path, not from content.
    pub import_extension: Option<String>,
    pub stored_width: u32,
    pub stored_height: u32,
    /// True when the image is linked to an external file.
    pub linked: bool,
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn extension(image: &vpin::vpx::image::ImageData) -> Option<String> {
    let path = image.path.trim();
    if path.is_empty() {
        return None;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .filter(|ext| !ext.is_empty() && ext.len() <= 8)
}

/// Reads the stored payload of one image by name and writes it to `out`.
///
/// The name match is ASCII case-insensitive and exact; two images with the same
/// name are refused rather than guessed. `out` must not exist yet.
pub fn export(table: &Path, name: &str, out: &Path) -> Result<ExportedImage> {
    if name.trim().is_empty() || name.len() > 256 {
        bail!("image name must contain 1–256 bytes");
    }
    let mut file = vpin::vpx::open(table).context("Cannot open VPX")?;
    let images = file.read_images().context("Cannot read images")?;
    let matches: Vec<(usize, &vpin::vpx::image::ImageData)> = images
        .iter()
        .enumerate()
        .filter(|(_, image)| image.name.eq_ignore_ascii_case(name))
        .collect();
    let (index, image) = match matches.as_slice() {
        [] => bail!("no image named '{name}' in the table"),
        [(index, image)] => (*index, *image),
        _ => bail!(
            "{} images are named '{name}'; the name is ambiguous",
            matches.len()
        ),
    };
    if image.link.is_some() && image.jpeg.is_none() && image.bits.is_none() {
        bail!(
            "image '{name}' is linked to an external file ({:?}); no payload is stored in the table",
            image.link
        );
    }
    let (payload, stored_form): (&[u8], &str) = if let Some(jpeg) = &image.jpeg {
        (jpeg.data.as_slice(), "encoded")
    } else if let Some(bits) = &image.bits {
        (bits.lzw_compressed_data.as_slice(), "lzw-bitmap")
    } else {
        bail!("image '{name}' stores no payload");
    };
    if out.exists() {
        bail!("{} already exists", out.display());
    }
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
    }
    std::fs::write(out, payload).with_context(|| format!("Cannot write {}", out.display()))?;
    Ok(ExportedImage {
        schema_version: 1,
        name: image.name.clone(),
        index,
        file: out
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        bytes: payload.len(),
        sha256: sha256(payload),
        stored_form: stored_form.to_string(),
        import_extension: extension(image),
        stored_width: image.width,
        stored_height: image.height,
        linked: image.is_link(),
    })
}

/// Entry point for `--export-image <table> --name <name> --out <fresh file>`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_EXPORT_IMAGE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_EXPORT_IMAGE_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let exported = match export(&table, &options.name, &options.out) {
        Ok(exported) => exported,
        Err(error) => {
            eprintln!("VPX_EXPORT_IMAGE_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    match serde_json::to_string_pretty(&exported) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(error) => {
            eprintln!("VPX_EXPORT_IMAGE_OUTPUT_ERROR: {error}");
            4
        }
    }
}

struct Options {
    table: std::path::PathBuf,
    name: String,
    out: std::path::PathBuf,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut name = None;
    let mut out = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |argument: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{argument} requires a value"))
        };
        match text.as_str() {
            "--name" => {
                if name.replace(next("--name")?).is_some() {
                    anyhow::bail!("--name may be supplied once");
                }
            }
            "--out" => {
                if out
                    .replace(std::path::PathBuf::from(next("--out")?))
                    .is_some()
                {
                    anyhow::bail!("--out may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    anyhow::bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        name: name.ok_or_else(|| anyhow::anyhow!("--name is required"))?,
        out: out.ok_or_else(|| anyhow::anyhow!("--out is required"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_with_image() -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("Media.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        let png: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        let mut image = vpin::vpx::image::ImageData::default();
        image.name = "Playfield".to_string();
        image.path = "playfield.png".to_string();
        image.width = 1;
        image.height = 1;
        image.jpeg = Some(vpin::vpx::pinbinary::PinBinary {
            name: "playfield.png".to_string(),
            internal_name: None,
            path: "playfield.png".to_string(),
            data: png,
        });
        table.images.push(image);
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    #[test]
    fn a_named_image_is_written_with_the_stored_bytes() -> Result<()> {
        let table = table_with_image()?;
        let dir = tempfile::tempdir()?;
        let out = dir.path().join("pf.png");
        let exported = export(&table, "playfield", &out)?;
        assert_eq!(exported.name, "Playfield");
        assert_eq!(exported.stored_form, "encoded");
        assert_eq!(exported.import_extension.as_deref(), Some("png"));
        assert_eq!(exported.bytes, 12);
        assert_eq!(std::fs::read(&out)?.len(), 12);
        assert_eq!(exported.sha256.len(), 64);
        assert!(export(&table, "playfield", &out).is_err(), "no clobber");
        assert!(export(&table, "missing", &dir.path().join("x.png")).is_err());
        Ok(())
    }
}
