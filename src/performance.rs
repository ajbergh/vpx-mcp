use crate::{
    assets::{self, AssetQuery},
    change_plan::{self, Fingerprint},
    mesh_inspect::{self, AuditQuery, AuditTotals},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

const ASSET_PAGE_SIZE: usize = 100;
const MESH_PAGE_SIZE: usize = 16;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub expected_source_sha256: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub mesh: AuditTotals,
    pub mesh_coverage: String,
    pub image_count: usize,
    pub image_encoded_bytes: usize,
    pub image_lzw_bytes: usize,
    pub estimated_rgba32_bytes: usize,
    pub sound_count: usize,
    pub sound_payload_bytes: usize,
    pub known_pcm_seconds: Option<f64>,
    pub estimates: Vec<String>,
}

fn checked_add(total: &mut usize, amount: usize) -> Result<()> {
    *total = total
        .checked_add(amount)
        .context("Performance audit aggregate overflow")?;
    Ok(())
}

fn verify_source(path: &Path, expected: &Fingerprint) -> Result<()> {
    if change_plan::fingerprint(path)? != *expected {
        bail!("Source changed during performance audit");
    }
    Ok(())
}

pub fn audit(path: &Path, query: &Query) -> Result<Report> {
    if query.expected_source_sha256.len() != 64
        || !query
            .expected_source_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        bail!("expected_source_sha256 must be a SHA-256 hex digest");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != query.expected_source_sha256.to_ascii_lowercase() {
        bail!("Source revision mismatch");
    }

    let mut mesh = AuditTotals::default();
    let mut mesh_coverage = "complete".to_owned();
    let mut next_index = Some(0);
    while let Some(start_index) = next_index {
        let page = mesh_inspect::audit(
            path,
            &AuditQuery {
                expected_source_sha256: Some(source.sha256.clone()),
                start_index: Some(start_index),
                limit: Some(MESH_PAGE_SIZE),
            },
        )?;
        next_index = page.next_index;
        if next_index.is_some_and(|next| next <= start_index) {
            mesh_coverage = "incomplete".into();
            break;
        }
        checked_add(&mut mesh.scanned_slots, page.page_totals.scanned_slots)?;
        checked_add(
            &mut mesh.non_primitive_slots,
            page.page_totals.non_primitive_slots,
        )?;
        checked_add(&mut mesh.primitive_slots, page.page_totals.primitive_slots)?;
        checked_add(
            &mut mesh.built_in_primitives,
            page.page_totals.built_in_primitives,
        )?;
        checked_add(
            &mut mesh.inspected_meshes,
            page.page_totals.inspected_meshes,
        )?;
        checked_add(
            &mut mesh.unreadable_slots,
            page.page_totals.unreadable_slots,
        )?;
        checked_add(
            &mut mesh.unsupported_meshes,
            page.page_totals.unsupported_meshes,
        )?;
        checked_add(&mut mesh.mesh_vertices, page.page_totals.mesh_vertices)?;
        checked_add(&mut mesh.mesh_triangles, page.page_totals.mesh_triangles)?;
        checked_add(
            &mut mesh.decoded_mesh_bytes,
            page.page_totals.decoded_mesh_bytes,
        )?;
        checked_add(
            &mut mesh.primitive_stream_bytes,
            page.page_totals.primitive_stream_bytes,
        )?;
        checked_add(&mut mesh.unused_vertices, page.page_totals.unused_vertices)?;
        checked_add(
            &mut mesh.degenerate_triangles,
            page.page_totals.degenerate_triangles,
        )?;
        checked_add(
            &mut mesh.duplicate_index_triangles,
            page.page_totals.duplicate_index_triangles,
        )?;
        checked_add(
            &mut mesh.nonmanifold_index_edges,
            page.page_totals.nonmanifold_index_edges,
        )?;
        checked_add(&mut mesh.nonunit_normals, page.page_totals.nonunit_normals)?;
        checked_add(
            &mut mesh.animation_frames,
            page.page_totals.animation_frames,
        )?;
        if page.page_totals.unreadable_slots > 0 || page.page_totals.unsupported_meshes > 0 {
            mesh_coverage = "incomplete".into();
        }
    }

    let mut image_count = 0usize;
    let mut image_encoded_bytes = 0usize;
    let mut image_lzw_bytes = 0usize;
    let mut estimated_rgba32_bytes = 0usize;
    let mut image_start = Some(0);
    while let Some(start_index) = image_start {
        let page = assets::images(
            path,
            &AssetQuery {
                start_index: Some(start_index),
                limit: Some(ASSET_PAGE_SIZE),
                ..Default::default()
            },
        )?;
        image_start = page.next_index;
        for image in page.entries {
            image_count = image_count.checked_add(1).context("Image count overflow")?;
            if let Some(bytes) = image.encoded_bytes {
                checked_add(&mut image_encoded_bytes, bytes)?;
            }
            if let Some(bytes) = image.lzw_bytes {
                checked_add(&mut image_lzw_bytes, bytes)?;
            }
            let estimate = (image.stored_width as usize)
                .checked_mul(image.stored_height as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .context("Estimated image memory overflow")?;
            checked_add(&mut estimated_rgba32_bytes, estimate)?;
        }
    }

    let mut sound_count = 0usize;
    let mut sound_payload_bytes = 0usize;
    let mut known_pcm_seconds = Some(0.0f64);
    let mut sound_start = Some(0);
    while let Some(start_index) = sound_start {
        let page = assets::sounds(
            path,
            &AssetQuery {
                start_index: Some(start_index),
                limit: Some(ASSET_PAGE_SIZE),
                ..Default::default()
            },
        )?;
        sound_start = page.next_index;
        for sound in page.entries {
            sound_count = sound_count.checked_add(1).context("Sound count overflow")?;
            checked_add(&mut sound_payload_bytes, sound.payload_bytes)?;
            match sound.wav_header {
                Some(header)
                    if header.format_tag == 1
                        && header.channels > 0
                        && header.sample_rate_hz > 0
                        && header.bits_per_sample > 0 =>
                {
                    let bytes_per_second = f64::from(header.channels)
                        * f64::from(header.sample_rate_hz)
                        * f64::from(header.bits_per_sample)
                        / 8.0;
                    if bytes_per_second.is_finite() && bytes_per_second > 0.0 {
                        if let Some(total) = known_pcm_seconds.as_mut() {
                            *total += sound.payload_bytes as f64 / bytes_per_second;
                            if !total.is_finite() {
                                known_pcm_seconds = None;
                            }
                        }
                    } else {
                        known_pcm_seconds = None;
                    }
                }
                _ => known_pcm_seconds = None,
            }
        }
    }
    verify_source(path, &source)?;

    Ok(Report {
        schema_version: 1,
        source,
        mesh,
        mesh_coverage,
        image_count,
        image_encoded_bytes,
        image_lzw_bytes,
        estimated_rgba32_bytes,
        sound_count,
        sound_payload_bytes,
        known_pcm_seconds,
        estimates: vec![
            "RGBA32 image bytes are width*height*4 estimates; runtime formats, mipmaps, and GPU residency are unknown.".into(),
            "Mesh bytes cover inspected static base-mesh vertex/index buffers; animation and runtime overhead are excluded.".into(),
            "PCM duration is reported only when every sound is recognized as integer PCM WAV.".into(),
            "Static sizes do not predict FPS, frame time, or actual runtime memory.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_empty_fixture_and_rejects_stale_revision() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("empty.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let report = audit(
            &path,
            &Query {
                expected_source_sha256: before.sha256.clone(),
            },
        )?;
        assert_eq!(report.schema_version, 1);
        assert_eq!(report.source, before);
        assert_eq!(report.mesh.scanned_slots, 0);
        assert_eq!(report.mesh_coverage, "complete");
        assert_eq!(report.image_count, 0);
        assert_eq!(report.estimated_rgba32_bytes, 0);
        assert_eq!(report.sound_count, 0);
        assert_eq!(report.known_pcm_seconds, Some(0.0));
        assert_eq!(change_plan::fingerprint(&path)?, report.source);
        assert!(
            audit(
                &path,
                &Query {
                    expected_source_sha256: "0".repeat(64),
                }
            )
            .is_err()
        );
        Ok(())
    }
}
