//! Phase 09 (non-Blender slice): pinned VPW part catalog resolution, alias
//! lookup, dependency resolution, mesh validation and a placement plan.
//!
//! The planner is read-only: it resolves requested parts from a pinned catalog,
//! checks the original digests, validates the mesh bounds against the declared
//! dimensions and the triangle budget, resolves material dependencies, and emits
//! a placement manifest that states exactly one collision owner per physical
//! surface. It never opens or writes a table, so enabling visuals cannot change
//! the collision or hardware manifests.
use crate::mesh_asset;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const MAX_REQUEST_BYTES: u64 = 1024 * 1024;
const MAX_PARTS: usize = 2048;
const MAX_PLACEMENTS: usize = 2048;
/// Declared dimensions and the measured mesh bounds may differ by rounding.
const DIMENSION_TOLERANCE_VPU: f64 = 1.0;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub catalog: Catalog,
    #[serde(default)]
    pub placements: Vec<Placement>,
    /// Triangles above this budget are reported as an oversized mesh.
    #[serde(default = "default_triangle_budget")]
    pub triangle_budget: usize,
}

fn default_triangle_budget() -> usize {
    12000
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub id: String,
    /// Pin of the catalog snapshot (commit, tag or date) that was indexed.
    pub pinned_at: String,
    pub parts: Vec<Part>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    /// Manufacturer of the part; `VPW` parts are preferred when an alias is
    /// ambiguous.
    pub manufacturer: String,
    pub kind: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Rooted path below `VPX_ASSETS_ROOT` of the mesh (OBJ, GLB or glTF).
    pub file: String,
    /// Digest of the original asset; a mismatch means the hash was not preserved.
    pub sha256: String,
    #[serde(default)]
    pub dimensions: Option<[f64; 3]>,
    #[serde(default)]
    pub pivot: Option<[f64; 3]>,
    /// True when the asset is authored mirrored already.
    #[serde(default)]
    pub mirrored: bool,
    /// Texture or material files the mesh needs, rooted below the same root.
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub id: String,
    /// Requested part id or alias.
    pub part: String,
    pub kind: String,
    /// Pivot position on the playfield in VPU.
    pub at: [f64; 3],
    #[serde(default)]
    pub rotation_deg: f64,
    /// Request a handedness flip of the placed instance.
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub max_dimensions: Option<[f64; 3]>,
    /// Key of the physical surface this placement collides on. Two placements
    /// may not claim the same surface.
    #[serde(default)]
    pub surface: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `resolved` when no issue was found, otherwise `blocked`.
    pub status: &'static str,
    pub catalog: CatalogSummary,
    pub placements: Vec<PlacementReport>,
    pub unique_meshes: usize,
    pub issues: Vec<Issue>,
    /// The planner never opens a table, so collision and hardware stay as built.
    pub collision_unchanged: bool,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct CatalogSummary {
    pub id: String,
    pub pinned_at: String,
    pub parts: usize,
    pub aliases: usize,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PlacementReport {
    pub id: String,
    pub requested: String,
    pub part: Option<String>,
    pub manufacturer: Option<String>,
    pub kind: Option<String>,
    pub file: Option<String>,
    pub sha256: Option<String>,
    /// Digest of the file as found on disk, when it could be read.
    pub observed_sha256: Option<String>,
    /// True when another part or placement uses the same mesh digest.
    pub deduplicated: bool,
    pub transform: Transform,
    pub mesh: Option<MeshReport>,
    pub dependencies: Vec<DependencyReport>,
    pub collision_owner: String,
}

#[derive(Debug, Serialize)]
pub struct Transform {
    pub at: [f64; 3],
    pub rotation_deg: f64,
    /// Handedness flip relative to the authored asset.
    pub mirrored: bool,
    pub pivot: [f64; 3],
}

#[derive(Debug, Serialize)]
pub struct MeshReport {
    pub vertices: usize,
    pub triangles: usize,
    pub vpx_min: [f32; 3],
    pub vpx_max: [f32; 3],
}

#[derive(Debug, Serialize)]
pub struct DependencyReport {
    pub file: String,
    pub present: bool,
}

/// Normalises a part name or alias for lookup: case and separators do not
/// matter, so `Left Flipper`, `left-flipper` and `left_flipper` are the same.
fn normalize(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn finite(value: f64, what: &str) -> Result<f64> {
    if !value.is_finite() || value.abs() > 100_000.0 {
        bail!("{what} must be a finite VPU value");
    }
    Ok(value)
}

fn validate(request: &Request) -> Result<()> {
    if request.schema_version != 1 {
        bail!("schema_version must be 1");
    }
    if request.catalog.id.trim().is_empty() || request.catalog.pinned_at.trim().is_empty() {
        bail!("the catalog needs an id and a pinned_at value");
    }
    if request.catalog.parts.is_empty() || request.catalog.parts.len() > MAX_PARTS {
        bail!("the catalog must list 1 to {MAX_PARTS} parts");
    }
    if request.placements.len() > MAX_PLACEMENTS {
        bail!("at most {MAX_PLACEMENTS} placements are accepted");
    }
    if request.triangle_budget == 0 || request.triangle_budget > 500_000 {
        bail!("triangle_budget must be between 1 and 500000");
    }
    for part in &request.catalog.parts {
        if part.id.trim().is_empty() || part.file.trim().is_empty() {
            bail!("every catalog part needs an id and a file");
        }
        if part.sha256.len() != 64 || !part.sha256.chars().all(|ch| ch.is_ascii_hexdigit()) {
            bail!("part '{}' needs a 64 character hex sha256", part.id);
        }
        if let Some(dimensions) = part.dimensions {
            for value in dimensions {
                finite(value, "part dimension")?;
            }
        }
        if let Some(pivot) = part.pivot {
            for value in pivot {
                finite(value, "part pivot")?;
            }
        }
    }
    for placement in &request.placements {
        if placement.id.trim().is_empty() || placement.part.trim().is_empty() {
            bail!("every placement needs an id and a requested part");
        }
        for value in placement.at {
            finite(value, "placement position")?;
        }
        finite(placement.rotation_deg, "placement rotation")?;
        if let Some(values) = placement.max_dimensions {
            for value in values {
                if !value.is_finite() || value <= 0.0 {
                    bail!("placement '{}' has an invalid max_dimensions", placement.id);
                }
            }
        }
    }
    Ok(())
}

/// Index of normalised names to the parts that claim them.
fn alias_index(catalog: &Catalog) -> (BTreeMap<String, Vec<usize>>, Vec<Issue>) {
    let mut index: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut issues = Vec::new();
    let mut seen_ids = BTreeSet::new();
    for (position, part) in catalog.parts.iter().enumerate() {
        if !seen_ids.insert(part.id.to_ascii_lowercase()) {
            issues.push(Issue {
                code: "duplicate_part_id",
                message: format!("the catalog lists '{}' more than once", part.id),
                ids: vec![part.id.clone()],
            });
        }
        let mut names: BTreeSet<String> = BTreeSet::new();
        names.insert(normalize(&part.id));
        for alias in &part.aliases {
            names.insert(normalize(alias));
        }
        for name in names {
            if name.is_empty() {
                continue;
            }
            let entry = index.entry(name).or_default();
            if !entry.contains(&position) {
                entry.push(position);
            }
        }
    }
    (index, issues)
}

/// Resolves one requested name, preferring a same-manufacturer VPW part.
fn resolve_part<'a>(
    request: &'a Request,
    index: &BTreeMap<String, Vec<usize>>,
    placement: &Placement,
    issues: &mut Vec<Issue>,
) -> Option<&'a Part> {
    let key = normalize(&placement.part);
    let Some(candidates) = index.get(&key) else {
        issues.push(Issue {
            code: "missing_part",
            message: format!(
                "placement '{}' asks for '{}' which the pinned catalog does not list",
                placement.id, placement.part
            ),
            ids: vec![placement.id.clone(), placement.part.clone()],
        });
        return None;
    };
    let of_kind: Vec<&Part> = candidates
        .iter()
        .map(|position| &request.catalog.parts[*position])
        .filter(|part| part.kind.eq_ignore_ascii_case(&placement.kind))
        .collect();
    if of_kind.is_empty() {
        issues.push(Issue {
            code: "kind_mismatch",
            message: format!(
                "placement '{}' asks for kind '{}' but '{}' is not of that kind",
                placement.id, placement.kind, placement.part
            ),
            ids: vec![placement.id.clone(), placement.part.clone()],
        });
        return None;
    }
    if of_kind.len() == 1 {
        return Some(of_kind[0]);
    }
    let preferred: Vec<&Part> = of_kind
        .iter()
        .copied()
        .filter(|part| part.manufacturer.eq_ignore_ascii_case("VPW"))
        .collect();
    if preferred.len() == 1 {
        return Some(preferred[0]);
    }
    let mut ids = vec![placement.id.clone()];
    ids.extend(of_kind.iter().map(|part| part.id.clone()));
    issues.push(Issue {
        code: "ambiguous_alias",
        message: format!(
            "'{}' matches {} parts of kind '{}'; qualify the id or add a distinct alias",
            placement.part,
            of_kind.len(),
            placement.kind
        ),
        ids,
    });
    None
}

/// Reads one asset file below `root`, refusing absolute paths and traversal.
fn rooted(root: &Path, relative: &str) -> Result<std::path::PathBuf> {
    if relative.starts_with('/') || relative.contains("..") || relative.contains(':') {
        bail!("asset paths must be relative and free of traversal: {relative}");
    }
    Ok(root.join(relative.replace('\\', "/")))
}

/// Records the declared-dimension and placement-envelope checks for one mesh.
fn check_dimensions(
    part: &Part,
    placement: &Placement,
    mesh: &MeshReport,
    issues: &mut Vec<Issue>,
) {
    let measured = [
        f64::from(mesh.vpx_max[0]) - f64::from(mesh.vpx_min[0]),
        f64::from(mesh.vpx_max[1]) - f64::from(mesh.vpx_min[1]),
        f64::from(mesh.vpx_max[2]) - f64::from(mesh.vpx_min[2]),
    ];
    if let Some(declared) = part.dimensions {
        let mismatch =
            (0..3).any(|axis| (declared[axis] - measured[axis]).abs() > DIMENSION_TOLERANCE_VPU);
        if mismatch {
            issues.push(Issue {
                code: "bounds_mismatch",
                message: format!(
                    "part '{}' declares {:?} but the mesh measures {:?}",
                    part.id, declared, measured
                ),
                ids: vec![placement.id.clone(), part.id.clone()],
            });
        }
    }
    if let Some(limit) = placement.max_dimensions {
        let oversized = (0..3).any(|axis| measured[axis] > limit[axis] + DIMENSION_TOLERANCE_VPU);
        if oversized {
            issues.push(Issue {
                code: "incompatible_dimensions",
                message: format!(
                    "placement '{}' allows {:?} but '{}' measures {:?}",
                    placement.id, limit, part.id, measured
                ),
                ids: vec![placement.id.clone(), part.id.clone()],
            });
        }
    }
}

/// Resolves one placement: catalog lookup, digest check, dependencies and mesh.
fn resolve_placement(
    request: &Request,
    root: &Path,
    index: &BTreeMap<String, Vec<usize>>,
    placement: &Placement,
    digest_use: &mut BTreeMap<String, usize>,
    issues: &mut Vec<Issue>,
) -> PlacementReport {
    let mut report = PlacementReport {
        id: placement.id.clone(),
        requested: placement.part.clone(),
        part: None,
        manufacturer: None,
        kind: None,
        file: None,
        sha256: None,
        observed_sha256: None,
        deduplicated: false,
        transform: Transform {
            at: placement.at,
            rotation_deg: placement.rotation_deg,
            mirrored: placement.mirror,
            pivot: [0.0; 3],
        },
        mesh: None,
        dependencies: Vec::new(),
        collision_owner: placement.id.clone(),
    };
    let Some(part) = resolve_part(request, index, placement, issues) else {
        return report;
    };
    report.part = Some(part.id.clone());
    report.manufacturer = Some(part.manufacturer.clone());
    report.kind = Some(part.kind.clone());
    report.file = Some(part.file.clone());
    report.sha256 = Some(part.sha256.to_ascii_lowercase());
    report.transform.pivot = part.pivot.unwrap_or([0.0; 3]);
    report.transform.mirrored = placement.mirror;
    if part.mirrored {
        issues.push(Issue {
            code: "mirror_on_authored_asset",
            message: format!(
                "part '{}' is authored mirrored; the requested flip inverts it again",
                part.id
            ),
            ids: vec![placement.id.clone(), part.id.clone()],
        });
    }
    if part.attribution.as_deref().unwrap_or("").trim().is_empty()
        || part.license.as_deref().unwrap_or("").trim().is_empty()
    {
        issues.push(Issue {
            code: "missing_attribution",
            message: format!(
                "part '{}' has no attribution or licence recorded in the catalog",
                part.id
            ),
            ids: vec![placement.id.clone(), part.id.clone()],
        });
    }
    for dependency in &part.dependencies {
        let present = rooted(root, dependency).is_ok_and(|path| path.is_file());
        if !present {
            issues.push(Issue {
                code: "missing_dependency",
                message: format!(
                    "placement '{}' needs '{}' which is not in the asset root",
                    placement.id, dependency
                ),
                ids: vec![placement.id.clone(), dependency.clone()],
            });
        }
        report.dependencies.push(DependencyReport {
            file: dependency.clone(),
            present,
        });
    }
    inspect_placement_mesh(
        request,
        root,
        part,
        placement,
        digest_use,
        &mut report,
        issues,
    );
    report
}

/// Reads the mesh, verifies the original digest and validates the bounds.
fn inspect_placement_mesh(
    request: &Request,
    root: &Path,
    part: &Part,
    placement: &Placement,
    digest_use: &mut BTreeMap<String, usize>,
    report: &mut PlacementReport,
    issues: &mut Vec<Issue>,
) {
    let path = match rooted(root, &part.file) {
        Ok(path) => path,
        Err(error) => {
            issues.push(Issue {
                code: "missing_mesh_file",
                message: format!("placement '{}': {error}", placement.id),
                ids: vec![placement.id.clone(), part.id.clone()],
            });
            return;
        }
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) if bytes.len() <= 8 * 1024 * 1024 => bytes,
        Ok(_) => {
            issues.push(Issue {
                code: "oversized_mesh",
                message: format!("'{}' is larger than the 8 MiB mesh ceiling", part.file),
                ids: vec![placement.id.clone(), part.id.clone()],
            });
            return;
        }
        Err(_) => {
            issues.push(Issue {
                code: "missing_mesh_file",
                message: format!(
                    "placement '{}' cannot read '{}' below the asset root",
                    placement.id, part.file
                ),
                ids: vec![placement.id.clone(), part.id.clone()],
            });
            return;
        }
    };
    let observed = crate::change_plan::sha(&bytes);
    report.observed_sha256 = Some(observed.clone());
    if observed != part.sha256.to_ascii_lowercase() {
        issues.push(Issue {
            code: "hash_mismatch",
            message: format!(
                "part '{}' no longer matches its pinned digest: the original hash was not preserved",
                part.id
            ),
            ids: vec![placement.id.clone(), part.id.clone()],
        });
    }
    let uses = digest_use.entry(observed).or_insert(0);
    *uses += 1;
    report.deduplicated = *uses > 1;
    match mesh_asset::load(root, &part.file) {
        Ok(mesh) => {
            let summary = mesh.summary;
            let mesh = MeshReport {
                vertices: summary.vertices,
                triangles: summary.triangles,
                vpx_min: summary.vpx_min,
                vpx_max: summary.vpx_max,
            };
            if mesh.triangles > request.triangle_budget {
                issues.push(Issue {
                    code: "oversized_mesh",
                    message: format!(
                        "part '{}' has {} triangles, above the {} budget",
                        part.id, mesh.triangles, request.triangle_budget
                    ),
                    ids: vec![placement.id.clone(), part.id.clone()],
                });
            }
            check_dimensions(part, placement, &mesh, issues);
            report.mesh = Some(mesh);
        }
        Err(error) => {
            issues.push(Issue {
                code: "invalid_mesh",
                message: format!("part '{}' could not be validated: {error}", part.id),
                ids: vec![placement.id.clone(), part.id.clone()],
            });
        }
    }
}

/// Resolves a request against the pinned catalog without touching a table.
pub fn plan(request: &Request, root: &Path) -> Result<Report> {
    validate(request)?;
    let (index, mut issues) = alias_index(&request.catalog);
    let aliases: usize = request
        .catalog
        .parts
        .iter()
        .map(|part| part.aliases.len())
        .sum();
    let mut placements = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut seen_surfaces: BTreeMap<String, String> = BTreeMap::new();
    let mut digest_use: BTreeMap<String, usize> = BTreeMap::new();
    for placement in &request.placements {
        if !seen_ids.insert(placement.id.to_ascii_lowercase()) {
            issues.push(Issue {
                code: "duplicate_placement_id",
                message: format!("placement '{}' is listed twice", placement.id),
                ids: vec![placement.id.clone()],
            });
        }
        if let Some(surface) = &placement.surface {
            let key = surface.to_ascii_lowercase();
            if let Some(owner) = seen_surfaces.get(&key) {
                issues.push(Issue {
                    code: "duplicate_collision_owner",
                    message: format!(
                        "surface '{surface}' is claimed by '{owner}' and '{}'; one collision owner per surface",
                        placement.id
                    ),
                    ids: vec![owner.clone(), placement.id.clone()],
                });
            } else {
                seen_surfaces.insert(key, placement.id.clone());
            }
        }
        placements.push(resolve_placement(
            request,
            root,
            &index,
            placement,
            &mut digest_use,
            &mut issues,
        ));
    }
    // A shared digest is flagged on every report that uses it, so the manifest
    // is symmetric regardless of placement order.
    let shared: BTreeSet<String> = digest_use
        .iter()
        .filter(|(_, uses)| **uses > 1)
        .map(|(digest, _)| digest.clone())
        .collect();
    for report in &mut placements {
        if report
            .observed_sha256
            .as_ref()
            .is_some_and(|digest| shared.contains(digest))
        {
            report.deduplicated = true;
        }
    }
    let unique_meshes = digest_use.values().filter(|uses| **uses > 0).count();
    Ok(Report {
        schema_version: 1,
        status: if issues.is_empty() {
            "resolved"
        } else {
            "blocked"
        },
        catalog: CatalogSummary {
            id: request.catalog.id.clone(),
            pinned_at: request.catalog.pinned_at.clone(),
            parts: request.catalog.parts.len(),
            aliases,
        },
        placements,
        unique_meshes,
        issues,
        collision_unchanged: true,
        note: "Placement plan only: parts are resolved from a pinned catalog and validated without opening a table, so the collision and hardware manifests are unchanged. Blender jobs, plastic extrusion and wire sweeps remain external and unauthorised.",
    })
}

fn parse_args(
    args: Vec<std::ffi::OsString>,
) -> Result<(std::path::PathBuf, Option<std::path::PathBuf>)> {
    let mut request: Option<std::path::PathBuf> = None;
    let mut assets: Option<std::path::PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--vpw-parts" => {}
            "--request" => {
                request = Some(std::path::PathBuf::from(
                    args.next().context("--request needs a path")?,
                ))
            }
            "--assets-root" => {
                assets = Some(std::path::PathBuf::from(
                    args.next().context("--assets-root needs a path")?,
                ))
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    Ok((
        request.context("--request <parts request json> is required")?,
        assets,
    ))
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let (request_path, assets) = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_PARTS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match fs::metadata(&request_path) {
        Ok(metadata) if metadata.len() <= MAX_REQUEST_BYTES => match fs::read(&request_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("VPX_PARTS_INVALID_INPUT: {error}");
                return 2;
            }
        },
        Ok(_) => {
            eprintln!("VPX_PARTS_INVALID_INPUT: the request is larger than 1 MiB");
            return 2;
        }
        Err(error) => {
            eprintln!("VPX_PARTS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let request: Request = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_PARTS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let root = assets.or_else(|| std::env::var_os("VPX_ASSETS_ROOT").map(std::path::PathBuf::from));
    let Some(root) = root else {
        eprintln!("VPX_PARTS_INVALID_INPUT: set VPX_ASSETS_ROOT or pass --assets-root");
        return 2;
    };
    let report = match plan(&request, &root) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_PARTS_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    match serde_json::to_string_pretty(&report) {
        Ok(text) => {
            println!("{text}");
            if report.status == "resolved" { 0 } else { 3 }
        }
        Err(error) => {
            eprintln!("VPX_PARTS_OUTPUT_ERROR: {error}");
            4
        }
    }
}
