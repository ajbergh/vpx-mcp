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
const MAX_MESH_OPTIMIZATION_CANDIDATES: usize = 64;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MeshOptimizationCandidate {
    pub priority_rank: usize,
    pub index: usize,
    pub item_name: String,
    pub unused_vertex_count: usize,
    pub unused_vertex_buffer_bytes: usize,
    pub next_step: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ResourceTradeoff {
    pub domain: String,
    pub item_count: usize,
    pub stored_payload_bytes: usize,
    pub estimated_decoded_bytes: Option<usize>,
    pub measurement_basis: String,
    pub review_guidance: String,
}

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
    pub mesh_optimization_candidates: Vec<MeshOptimizationCandidate>,
    pub mesh_optimization_candidates_total: usize,
    pub mesh_optimization_candidates_truncated: bool,
    pub image_count: usize,
    pub image_encoded_bytes: usize,
    pub image_lzw_bytes: usize,
    pub estimated_rgba32_bytes: usize,
    pub sound_count: usize,
    pub sound_payload_bytes: usize,
    pub known_pcm_seconds: Option<f64>,
    pub resource_tradeoffs: Vec<ResourceTradeoff>,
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
    let mut mesh_optimization_candidates = Vec::new();
    let mut mesh_optimization_candidates_total = 0usize;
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
        for row in page.entries {
            let Some(summary) = row.summary else {
                continue;
            };
            if row.use_3d_mesh != Some(true)
                || summary.animation_frames > 0
                || summary.unused_vertices == 0
            {
                continue;
            }
            mesh_optimization_candidates_total = mesh_optimization_candidates_total
                .checked_add(1)
                .context("Mesh optimization candidate count overflow")?;
            let unused_vertex_buffer_bytes = summary
                .unused_vertices
                .checked_mul(32)
                .context("Unused mesh vertex byte count overflow")?;
            mesh_optimization_candidates.push(MeshOptimizationCandidate {
                priority_rank: 0,
                index: row.index,
                item_name: row.name.context("Mesh candidate is missing its item name")?,
                unused_vertex_count: summary.unused_vertices,
                unused_vertex_buffer_bytes,
                next_step: "Review with vpx_preview_mesh_optimization; this byte count covers unused decoded vertex records only, not guaranteed final savings.".into(),
            });
        }
    }
    mesh_optimization_candidates.sort_by(|left, right| {
        right
            .unused_vertex_buffer_bytes
            .cmp(&left.unused_vertex_buffer_bytes)
            .then_with(|| left.index.cmp(&right.index))
    });
    mesh_optimization_candidates.truncate(MAX_MESH_OPTIMIZATION_CANDIDATES);
    for (index, candidate) in mesh_optimization_candidates.iter_mut().enumerate() {
        candidate.priority_rank = index + 1;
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

    let resource_tradeoffs = vec![
        ResourceTradeoff {
            domain: "mesh".into(),
            item_count: mesh.inspected_meshes,
            stored_payload_bytes: mesh.primitive_stream_bytes,
            estimated_decoded_bytes: Some(mesh.decoded_mesh_bytes),
            measurement_basis:
                "Stored primitive stream bytes and statically decoded base-mesh buffers; animation and runtime overhead are excluded."
                    .into(),
            review_guidance:
                "Review ranked unused-vertex candidates with vpx_preview_mesh_optimization; candidate bytes are not guaranteed final savings."
                    .into(),
        },
        ResourceTradeoff {
            domain: "image".into(),
            item_count: image_count,
            stored_payload_bytes: image_encoded_bytes,
            estimated_decoded_bytes: Some(estimated_rgba32_bytes),
            measurement_basis:
                "Encoded inline payload bytes versus stored width*height*4 RGBA32 estimate; runtime formats, mipmaps, and GPU residency are unknown."
                    .into(),
            review_guidance:
                "Compare storage and estimated decode cost before considering format or resolution changes; no quality or memory target is inferred."
                    .into(),
        },
        ResourceTradeoff {
            domain: "sound".into(),
            item_count: sound_count,
            stored_payload_bytes: sound_payload_bytes,
            estimated_decoded_bytes: None,
            measurement_basis:
                "Stored payload bytes; no general decoded-audio memory estimate is available. Known PCM duration is reported separately."
                    .into(),
            review_guidance:
                "Review stored payload sizes and recognized WAV profiles; do not infer decoded memory or recommend codec changes from this report."
                    .into(),
        },
    ];

    Ok(Report {
        schema_version: 3,
        source,
        mesh,
        mesh_coverage,
        mesh_optimization_candidates_truncated: mesh_optimization_candidates_total
            > mesh_optimization_candidates.len(),
        mesh_optimization_candidates_total,
        mesh_optimization_candidates,
        image_count,
        image_encoded_bytes,
        image_lzw_bytes,
        estimated_rgba32_bytes,
        sound_count,
        sound_payload_bytes,
        known_pcm_seconds,
        resource_tradeoffs,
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
    use vpin::vpx::{
        gameitem::{GameItemEnum, primitive::Primitive},
        image::ImageData,
        sound::{OutputTarget, SoundData, WaveForm},
    };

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
        assert_eq!(report.schema_version, 3);
        assert_eq!(report.source, before);
        assert_eq!(report.mesh.scanned_slots, 0);
        assert_eq!(report.mesh_coverage, "complete");
        assert_eq!(report.image_count, 0);
        assert_eq!(report.estimated_rgba32_bytes, 0);
        assert_eq!(report.sound_count, 0);
        assert_eq!(report.known_pcm_seconds, Some(0.0));
        assert_eq!(report.resource_tradeoffs.len(), 3);
        assert_eq!(report.resource_tradeoffs[0].domain, "mesh");
        assert_eq!(report.resource_tradeoffs[0].stored_payload_bytes, 0);
        assert_eq!(
            report.resource_tradeoffs[0].estimated_decoded_bytes,
            Some(0)
        );
        assert_eq!(report.resource_tradeoffs[1].domain, "image");
        assert_eq!(
            report.resource_tradeoffs[1].estimated_decoded_bytes,
            Some(0)
        );
        assert_eq!(report.resource_tradeoffs[2].domain, "sound");
        assert_eq!(report.resource_tradeoffs[2].estimated_decoded_bytes, None);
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

    #[test]
    fn ranks_mesh_preview_candidates_by_unused_vertex_buffer_bytes() -> Result<()> {
        fn mesh(name: &str, vertices: usize) -> GameItemEnum {
            let mut primitive = Primitive::default();
            primitive.name = name.into();
            primitive.use_3d_mesh = true;
            primitive.num_vertices = Some(vertices as u32);
            primitive.num_indices = Some(3);
            let mut vertex_data = Vec::new();
            for index in 0..vertices {
                let x = index as f32;
                for value in [x, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
                    vertex_data.extend(value.to_le_bytes());
                }
            }
            primitive.vertices_data = Some(vertex_data);
            primitive.indices_data = Some(
                [0u16, 1, 2]
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            GameItemEnum::Primitive(Box::new(primitive))
        }

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("meshes.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.add_game_item(mesh("SmallerCandidate", 4));
        table.add_game_item(mesh("LargerCandidate", 6));
        vpin::vpx::write(&path, &table)?;
        let source = change_plan::fingerprint(&path)?;
        let report = audit(
            &path,
            &Query {
                expected_source_sha256: source.sha256.clone(),
            },
        )?;

        assert_eq!(report.schema_version, 3);
        assert_eq!(report.mesh_optimization_candidates_total, 2);
        assert!(!report.mesh_optimization_candidates_truncated);
        assert_eq!(
            report.mesh_optimization_candidates[0].item_name,
            "LargerCandidate"
        );
        assert_eq!(report.mesh_optimization_candidates[0].priority_rank, 1);
        assert_eq!(
            report.mesh_optimization_candidates[0].unused_vertex_count,
            3
        );
        assert_eq!(
            report.mesh_optimization_candidates[0].unused_vertex_buffer_bytes,
            96
        );
        assert!(
            report.mesh_optimization_candidates[0]
                .next_step
                .contains("not guaranteed final savings")
        );
        let mesh_tradeoff = report
            .resource_tradeoffs
            .iter()
            .find(|tradeoff| tradeoff.domain == "mesh")
            .context("Mesh resource tradeoff missing")?;
        assert_eq!(mesh_tradeoff.item_count, report.mesh.inspected_meshes);
        assert_eq!(
            mesh_tradeoff.stored_payload_bytes,
            report.mesh.primitive_stream_bytes
        );
        assert_eq!(
            mesh_tradeoff.estimated_decoded_bytes,
            Some(report.mesh.decoded_mesh_bytes)
        );
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }

    #[test]
    fn compares_stored_and_estimated_resource_measures_by_domain() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("resources.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.add_or_replace_image(ImageData {
            name: "Texture".into(),
            width: 10,
            height: 5,
            ..Default::default()
        });
        table.sounds.push(SoundData {
            name: "Bell".into(),
            path: "Bell.wav".into(),
            wave_form: WaveForm::default(),
            data: vec![1, 2, 3, 4],
            internal_name: String::new(),
            fade: 0,
            volume: 0,
            balance: 0,
            output_target: OutputTarget::Table,
        });
        table.gamedata.sounds_size = 1;
        vpin::vpx::write(&path, &table)?;
        let source = change_plan::fingerprint(&path)?;

        let report = audit(
            &path,
            &Query {
                expected_source_sha256: source.sha256.clone(),
            },
        )?;

        let image = report
            .resource_tradeoffs
            .iter()
            .find(|row| row.domain == "image")
            .context("Image resource profile missing")?;
        assert_eq!(image.item_count, 1);
        assert_eq!(image.stored_payload_bytes, 0);
        assert_eq!(image.estimated_decoded_bytes, Some(200));
        let sound = report
            .resource_tradeoffs
            .iter()
            .find(|row| row.domain == "sound")
            .context("Sound resource profile missing")?;
        assert_eq!(sound.item_count, 1);
        assert_eq!(sound.stored_payload_bytes, 4);
        assert_eq!(sound.estimated_decoded_bytes, None);
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }
}
