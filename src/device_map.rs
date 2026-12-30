//! Device inventory contract and device map (C4 of the conversion workflow).
//!
//! An inventory (`vpx-device-inventory-v1`) is produced outside this tool and is
//! treated as opaque input: rooted path, SHA-256 recorded, never edited. A
//! device map (`vpx-device-map-v1`) binds a table, a script, an inventory and a
//! controller description to `device → object` rows. `plan` proposes rows and
//! never writes a map; `audit` checks a map against the table and the script.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Largest inventory or map file read.
const MAX_INPUT: u64 = 4 * 1024 * 1024;
/// Default and maximum rows in one response.
const MAX_ROWS: usize = 5000;
/// Default nearest-neighbour distance limit, in table units.
const DEFAULT_MAX_DISTANCE: f32 = 60.0;
/// Default margin under which a second candidate makes a row ambiguous.
const DEFAULT_AMBIGUITY_MARGIN: f32 = 0.25;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Position {
    /// Screen the coordinates belong to, for example `device-test`.
    pub screen: String,
    /// Normalised 0..1 coordinate on that screen.
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InventoryDevice {
    /// The number the controller API takes.
    pub number: u32,
    /// Manual reference, for example `8-SW-25`.
    #[serde(default)]
    pub manual: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    /// Emulator node the device is wired to, when the inventory records it.
    #[serde(default)]
    pub node: Option<u32>,
    /// Index inside that node, when the inventory records it.
    #[serde(default)]
    pub index: Option<u32>,
    /// True when the inventory says the device is wired; carried, never assumed.
    #[serde(default)]
    pub wired: Option<bool>,
    #[serde(default)]
    pub position: Option<Position>,
}

/// Where the inventory was produced. Carried for provenance, never interpreted.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InventorySource {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub generator: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub generated: Option<String>,
}

/// A named screen the inventory positions refer to.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InventoryScreen {
    /// Screen id the device positions name, for example `device-test`.
    pub id: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Coordinate convention note, for example `normalised 0..1, origin top-left`.
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub schema_version: u32,
    pub system: String,
    pub rom: String,
    /// Provenance recorded by the producer; never used for planning.
    #[serde(default)]
    pub source: Option<InventorySource>,
    /// Screens the positions refer to, with their coordinate convention.
    #[serde(default)]
    pub screens: Vec<InventoryScreen>,
    /// True when the inventory covers every device the emulator knows.
    #[serde(default = "default_true")]
    pub complete: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub switches: Vec<InventoryDevice>,
    #[serde(default)]
    pub drivers: Vec<InventoryDevice>,
    #[serde(default)]
    pub lamps: Vec<InventoryDevice>,
    /// GI outputs; carried for the inventory contract, not mapped by this tool.
    #[serde(default)]
    pub gi: Vec<InventoryDevice>,
    /// Sound outputs; carried for the inventory contract, not mapped by this tool.
    #[serde(default)]
    pub sounds: Vec<InventoryDevice>,
}

fn default_true() -> bool {
    true
}

impl Inventory {
    /// Every device of a mapped kind (switch, driver, lamp), with its kind.
    /// `gi` and `sounds` are accepted for the contract but never mapped.
    pub fn devices(&self) -> impl Iterator<Item = (&'static str, &InventoryDevice)> {
        self.switches
            .iter()
            .map(|device| ("switch", device))
            .chain(self.drivers.iter().map(|device| ("driver", device)))
            .chain(self.lamps.iter().map(|device| ("lamp", device)))
    }

    /// One device by `kind.number` key.
    pub fn device(&self, kind: &str, number: u32) -> Option<&InventoryDevice> {
        self.devices()
            .find(|(device_kind, device)| *device_kind == kind && device.number == number)
            .map(|(_, device)| device)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    /// Screen the transform was fitted on.
    pub screen: String,
    /// `x_table = a * x_screen + tx`, `y_table = b * y_screen + ty`.
    pub a: f32,
    pub b: f32,
    pub tx: f32,
    pub ty: f32,
    /// How the transform was obtained: `identity-table-size`, `supplied` or
    /// `fitted`.
    pub basis: String,
    /// Correspondence samples the transform was fitted from; null for a
    /// supplied or table-size transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<u32>,
    /// Root-mean-square residual of a fit, in table units; null when the
    /// transform was not fitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rms_units: Option<f32>,
}

impl Transform {
    fn apply(&self, position: &Position) -> (f32, f32) {
        (self.a * position.x + self.tx, self.b * position.y + self.ty)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TableRef {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MapRow {
    /// switch, driver or lamp.
    pub kind: String,
    /// Device number in the target system.
    pub number: u32,
    /// Source-system device number the current script uses for this object.
    /// Optional explicit anchor for script renumbering (C11); when absent the
    /// old number is derived from the script symbol table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_number: Option<u32>,
    #[serde(default)]
    pub manual: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Table object the device is bound to.
    pub object: String,
    #[serde(default)]
    pub object_type: Option<String>,
    /// explicit, position or manual.
    #[serde(rename = "match")]
    pub match_basis: String,
    #[serde(default)]
    pub confidence: Option<String>,
    #[serde(default)]
    pub distance_units: Option<f32>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DeviceMap {
    pub schema_version: u32,
    pub table: TableRef,
    /// SHA-256 of the script the map was made against; null for a table that is
    /// not converted yet, which skips the script cross-check.
    #[serde(default)]
    pub script_sha256: Option<String>,
    #[serde(default)]
    pub controller: Option<String>,
    #[serde(default)]
    pub inventory_sha256: Option<String>,
    #[serde(default)]
    pub system: Option<String>,
    #[serde(default)]
    pub rom: Option<String>,
    #[serde(default)]
    pub transform: Option<Transform>,
    pub rows: Vec<MapRow>,
    #[serde(default)]
    pub accepted_by: String,
    #[serde(default)]
    pub generated_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub object: String,
    pub distance_units: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlanRow {
    pub kind: String,
    pub number: u32,
    #[serde(default)]
    pub manual: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    pub object: String,
    pub object_type: String,
    pub distance_units: Option<f32>,
    #[serde(default)]
    pub alternatives: Vec<Alternative>,
    /// explicit, position or manual.
    #[serde(rename = "match")]
    pub match_basis: String,
    /// high, medium or low.
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Unresolved {
    pub kind: String,
    pub number: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Ambiguous {
    pub kind: String,
    pub number: u32,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DeviceMapPlan {
    pub schema_version: u32,
    pub system: String,
    pub rom: String,
    pub inventory_sha256: String,
    /// False when the inventory says it does not cover every device.
    pub inventory_complete: bool,
    pub transform: Transform,
    pub rows: Vec<PlanRow>,
    pub unresolved: Vec<Unresolved>,
    pub ambiguous: Vec<Ambiguous>,
}

/// Which table object types may stand for each device kind.
pub(crate) fn acceptable_types(kind: &str) -> &'static [&'static str] {
    match kind {
        "switch" => &["Trigger", "HitTarget", "Kicker"],
        "driver" => &["Flipper", "Kicker", "Wall", "Primitive"],
        "lamp" => &["Light"],
        _ => &[],
    }
}

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let metadata =
        std::fs::metadata(path).with_context(|| format!("Cannot read {}", path.display()))?;
    if metadata.len() > MAX_INPUT {
        bail!("{} exceeds the 4 MiB input limit", path.display());
    }
    Ok(std::fs::read(path)?)
}

fn input_path(root: &Path, relative: &str) -> Result<std::path::PathBuf> {
    crate::asset_plan::resolve_file(root, relative)
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Reads an inventory file below the assets root.
pub fn read_inventory(root: &Path, relative: &str) -> Result<(Inventory, String)> {
    let path = input_path(root, relative)?;
    let bytes = read_bounded(&path)?;
    let inventory: Inventory =
        serde_json::from_slice(&bytes).context("Inventory is not a device inventory")?;
    if inventory.schema_version != 1 {
        bail!("Inventory has an unsupported schema_version");
    }
    if inventory.system.trim().is_empty() || inventory.rom.trim().is_empty() {
        bail!("Inventory must name a system and a rom");
    }
    Ok((inventory, sha256(&bytes)))
}

/// Reads a device map file below the assets root.
pub fn read_map(root: &Path, relative: &str) -> Result<DeviceMap> {
    let path = input_path(root, relative)?;
    let bytes = read_bounded(&path)?;
    let map: DeviceMap = serde_json::from_slice(&bytes).context("File is not a device map")?;
    if map.schema_version != 1 || map.rows.len() > MAX_ROWS {
        bail!("Device map has an unsupported schema_version or too many rows");
    }
    Ok(map)
}

fn table_index(path: &Path) -> Result<crate::object_index::ObjectIndex> {
    crate::object_index::index(
        path,
        &crate::object_index::Query {
            limit: crate::object_index::MAX_LIMIT,
            ..Default::default()
        },
    )
}

fn default_transform(index: &crate::object_index::ObjectIndex, screen: &str) -> Transform {
    Transform {
        screen: screen.to_string(),
        a: index.table.width.unwrap_or(1000.0),
        b: index.table.height.unwrap_or(2000.0),
        tx: 0.0,
        ty: 0.0,
        basis: "identity-table-size".into(),
        samples: None,
        rms_units: None,
    }
}

/// Options for `plan`.
#[derive(Debug, Clone)]
pub struct PlanOptions {
    /// `kind.number` → object name, decided by a reviewer.
    pub hints: BTreeMap<String, String>,
    /// Explicit transform; when absent one is fitted from `samples` or derived
    /// from the table size.
    pub transform: Option<(f32, f32, f32, f32)>,
    /// Correspondence samples `kind.number` → known object name; an affine
    /// transform is fitted from the device coordinates and the object positions.
    pub samples: BTreeMap<String, String>,
    pub screen: String,
    pub max_distance: f32,
    pub ambiguity_margin: f32,
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self {
            hints: BTreeMap::new(),
            transform: None,
            samples: BTreeMap::new(),
            screen: "device-test".into(),
            max_distance: DEFAULT_MAX_DISTANCE,
            ambiguity_margin: DEFAULT_AMBIGUITY_MARGIN,
        }
    }
}

/// Least-squares slope and intercept of `y = slope * x + intercept`. `None`
/// when the points do not vary in `x`.
fn fit_line(points: &[(f32, f32)]) -> Option<(f32, f32)> {
    let count = points.len() as f32;
    let mean_x = points.iter().map(|(x, _)| *x).sum::<f32>() / count;
    let mean_y = points.iter().map(|(_, y)| *y).sum::<f32>() / count;
    let variance = points
        .iter()
        .map(|(x, _)| (x - mean_x) * (x - mean_x))
        .sum::<f32>();
    if !variance.is_finite() || variance < 1e-9 {
        return None;
    }
    let covariance = points
        .iter()
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum::<f32>();
    let slope = covariance / variance;
    Some((slope, mean_y - slope * mean_x))
}

/// Fits `x_table = a * x_screen + tx`, `y_table = b * y_screen + ty` from
/// correspondence samples (`kind.number` → known object name). The fit needs at
/// least two samples and variation on both screen axes; it never guesses.
pub fn fit_transform(
    index: &crate::object_index::ObjectIndex,
    inventory: &Inventory,
    samples: &BTreeMap<String, String>,
    screen: &str,
) -> Result<Transform> {
    if samples.len() < 2 {
        bail!("an affine fit needs at least two samples");
    }
    let mut xs: Vec<(f32, f32)> = Vec::new();
    let mut ys: Vec<(f32, f32)> = Vec::new();
    for (key, object_name) in samples {
        let Some((kind, number)) = key.split_once('.') else {
            bail!("sample key '{key}' must be `kind.number`");
        };
        let number: u32 = number
            .parse()
            .with_context(|| format!("sample key '{key}' has no device number"))?;
        let device = inventory.device(kind, number).with_context(|| {
            format!("sample '{key}' names a device that is not in the inventory")
        })?;
        let position = device
            .position
            .as_ref()
            .with_context(|| format!("sample '{key}' names a device without coordinates"))?;
        if position.screen != screen {
            bail!(
                "sample '{key}' is on screen '{}' but the transform is for '{screen}'",
                position.screen
            );
        }
        let item = index
            .items
            .iter()
            .find(|item| item.name.eq_ignore_ascii_case(object_name))
            .with_context(|| {
                format!("sample '{key}' names object '{object_name}', which is not in the table")
            })?;
        let (Some(ox), Some(oy)) = (item.x, item.y) else {
            bail!(
                "sample '{key}' names object '{}', which has no single position",
                item.name
            );
        };
        xs.push((position.x, ox));
        ys.push((position.y, oy));
    }
    let (a, tx) = fit_line(&xs).context("the samples do not vary in screen x")?;
    let (b, ty) = fit_line(&ys).context("the samples do not vary in screen y")?;
    let rms_units = xs
        .iter()
        .zip(ys.iter())
        .map(|((sx, ox), (sy, oy))| {
            let dx = a * sx + tx - ox;
            let dy = b * sy + ty - oy;
            dx * dx + dy * dy
        })
        .sum::<f32>()
        / xs.len() as f32;
    let rms_units = rms_units.max(0.0).sqrt();
    if !a.is_finite() || !b.is_finite() || !tx.is_finite() || !ty.is_finite() {
        bail!("the samples do not produce a finite transform");
    }
    Ok(Transform {
        screen: screen.to_string(),
        a,
        b,
        tx,
        ty,
        basis: "fitted".into(),
        samples: Some(samples.len() as u32),
        rms_units: Some(rms_units),
    })
}

fn items_distance(a: (f32, f32), b: (f32, f32)) -> Option<f32> {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    let squared = dx * dx + dy * dy;
    squared.is_finite().then(|| squared.sqrt())
}

/// Proposes `device → object` rows for a table. Never writes a map.
///
/// Every device with coordinates gets its nearest acceptable object; a second
/// candidate within the ambiguity margin marks the device ambiguous and a
/// nearest object beyond the distance limit leaves it unresolved. Nothing is
/// guessed: a device without coordinates needs a hint.
pub fn plan(
    table: &Path,
    inventory: &Inventory,
    inventory_sha256: &str,
    options: &PlanOptions,
) -> Result<DeviceMapPlan> {
    let index = table_index(table)?;
    let transform = match options.transform {
        Some((a, b, tx, ty)) => Transform {
            screen: options.screen.clone(),
            a,
            b,
            tx,
            ty,
            basis: "supplied".into(),
            samples: None,
            rms_units: None,
        },
        None if !options.samples.is_empty() => {
            fit_transform(&index, inventory, &options.samples, &options.screen)?
        }
        None => default_transform(&index, &options.screen),
    };
    let mut rows: Vec<PlanRow> = Vec::new();
    let mut unresolved: Vec<Unresolved> = Vec::new();
    let mut ambiguous: Vec<Ambiguous> = Vec::new();
    let mut claimed: BTreeSet<String> = BTreeSet::new();
    for (kind, device) in inventory.devices() {
        let key = format!("{kind}.{}", device.number);
        if let Some(object) = options.hints.get(&key) {
            match index
                .items
                .iter()
                .find(|item| item.name.eq_ignore_ascii_case(object))
            {
                Some(item) => {
                    claimed.insert(item.name.to_ascii_lowercase());
                    rows.push(PlanRow {
                        kind: kind.to_string(),
                        number: device.number,
                        manual: device.manual.clone(),
                        name: device.name.clone(),
                        object: item.name.clone(),
                        object_type: item.item_type.clone(),
                        distance_units: None,
                        alternatives: Vec::new(),
                        match_basis: "explicit".into(),
                        confidence: "high".into(),
                    });
                }
                None => unresolved.push(Unresolved {
                    kind: kind.to_string(),
                    number: device.number,
                    reason: format!("hint names '{object}', which is not in the table"),
                }),
            }
            continue;
        }
        if !plan_from_position(
            kind,
            device,
            &index,
            &transform,
            options,
            &mut claimed,
            &mut rows,
            &mut unresolved,
            &mut ambiguous,
        ) {
            continue;
        }
    }
    Ok(DeviceMapPlan {
        schema_version: 1,
        system: inventory.system.clone(),
        rom: inventory.rom.clone(),
        inventory_sha256: inventory_sha256.to_string(),
        inventory_complete: inventory.complete,
        transform,
        rows,
        unresolved,
        ambiguous,
    })
}

/// Nearest-object matching for one device that has coordinates. Returns false
/// when the device could not be placed (it is recorded in `unresolved` or
/// `ambiguous` instead).
#[allow(clippy::too_many_arguments)]
fn plan_from_position(
    kind: &str,
    device: &InventoryDevice,
    index: &crate::object_index::ObjectIndex,
    transform: &Transform,
    options: &PlanOptions,
    claimed: &mut BTreeSet<String>,
    rows: &mut Vec<PlanRow>,
    unresolved: &mut Vec<Unresolved>,
    ambiguous: &mut Vec<Ambiguous>,
) -> bool {
    let Some(position) = &device.position else {
        unresolved.push(Unresolved {
            kind: kind.to_string(),
            number: device.number,
            reason: "no-coordinates".into(),
        });
        return false;
    };
    if position.screen != transform.screen {
        unresolved.push(Unresolved {
            kind: kind.to_string(),
            number: device.number,
            reason: format!(
                "position is on screen '{}' but the transform is for '{}'",
                position.screen, transform.screen
            ),
        });
        return false;
    }
    let (x, y) = transform.apply(position);
    let mut candidates: Vec<(f32, &crate::object_index::ItemRow)> = index
        .items
        .iter()
        .filter(|item| acceptable_types(kind).contains(&item.item_type.as_str()))
        .filter(|item| !claimed.contains(&item.name.to_ascii_lowercase()))
        .filter_map(|item| {
            let (ox, oy) = (item.x?, item.y?);
            items_distance((x, y), (ox, oy)).map(|distance| (distance, item))
        })
        .collect();
    if candidates.is_empty() {
        unresolved.push(Unresolved {
            kind: kind.to_string(),
            number: device.number,
            reason: "no-object-of-acceptable-type".into(),
        });
        return false;
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (best_distance, best) = candidates[0];
    if best_distance > options.max_distance {
        unresolved.push(Unresolved {
            kind: kind.to_string(),
            number: device.number,
            reason: format!(
                "beyond-threshold ({best_distance:.1} > {:.1})",
                options.max_distance
            ),
        });
        return false;
    }
    if let Some((second_distance, _)) = candidates.get(1)
        && *second_distance <= best_distance * (1.0 + options.ambiguity_margin)
    {
        ambiguous.push(Ambiguous {
            kind: kind.to_string(),
            number: device.number,
            candidates: candidates
                .iter()
                .take(3)
                .map(|(_, item)| item.name.clone())
                .collect(),
        });
        return false;
    }
    claimed.insert(best.name.to_ascii_lowercase());
    rows.push(PlanRow {
        kind: kind.to_string(),
        number: device.number,
        manual: device.manual.clone(),
        name: device.name.clone(),
        object: best.name.clone(),
        object_type: best.item_type.clone(),
        distance_units: Some(best_distance),
        alternatives: candidates
            .iter()
            .skip(1)
            .take(3)
            .map(|(distance, item)| Alternative {
                object: item.name.clone(),
                distance_units: *distance,
            })
            .collect(),
        match_basis: "position".into(),
        confidence: if best_distance <= options.max_distance / 3.0 {
            "high".into()
        } else {
            "medium".into()
        },
    });
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuditFinding {
    /// Stable finding code, for example `object-missing`.
    pub code: String,
    pub severity: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeviceMapAudit {
    pub schema_version: u32,
    /// `clean` when no finding exists.
    pub status: String,
    pub table_sha256: String,
    #[serde(default)]
    pub script_sha256: Option<String>,
    /// Rows checked against the table.
    pub rows_checked: usize,
    pub findings: Vec<AuditFinding>,
    /// What could not be checked and why.
    pub notes: Vec<String>,
}

fn finding(
    code: &str,
    message: String,
    kind: Option<&str>,
    number: Option<u32>,
    object: Option<&str>,
) -> AuditFinding {
    finding_severity(code, "warning", message, kind, number, object)
}

fn info_finding(
    code: &str,
    message: String,
    kind: Option<&str>,
    number: Option<u32>,
    object: Option<&str>,
) -> AuditFinding {
    finding_severity(code, "info", message, kind, number, object)
}

fn finding_severity(
    code: &str,
    severity: &str,
    message: String,
    kind: Option<&str>,
    number: Option<u32>,
    object: Option<&str>,
) -> AuditFinding {
    AuditFinding {
        code: code.to_string(),
        severity: severity.into(),
        message,
        kind: kind.map(str::to_string),
        number,
        object: object.map(str::to_string),
    }
}

fn map_symbol_kind(symbol_kind: &str) -> Option<&'static str> {
    match symbol_kind {
        "switch" | "pulse" => Some("switch"),
        "driver" => Some("driver"),
        "lamp" | "setlamp" => Some("lamp"),
        _ => None,
    }
}

fn used_numbers(script: &str) -> Result<BTreeMap<String, BTreeSet<u32>>> {
    let sites = crate::script_symbols::all_sites(script, "vpm-compatible")?;
    let mut used: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for site in &sites {
        if let (Some(argument), Some(kind)) = (site.argument, map_symbol_kind(&site.kind)) {
            used.entry(kind.to_string()).or_default().insert(argument);
        }
    }
    Ok(used)
}

/// Checks a device map against the table, the script symbols and optionally a
/// controller profile and an inventory.
///
/// `expect_converted` says the script digest difference to the map is the
/// conversion itself: the `stale-script` finding is replaced by a note and the
/// symbol cross-check runs against the current script, which is what a
/// converted table's numbers have to match.
pub fn audit(
    table: &Path,
    map: &DeviceMap,
    profile: Option<&crate::controller_profiles::ControllerProfile>,
    inventory: Option<&Inventory>,
    expect_converted: bool,
) -> Result<DeviceMapAudit> {
    let index = table_index(table)?;
    let table_sha = index.table.sha256.clone();
    let mut findings: Vec<AuditFinding> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if map.table.sha256 != table_sha {
        findings.push(finding(
            "stale-table",
            format!(
                "map is bound to {} but the table is {table_sha}",
                map.table.sha256
            ),
            None,
            None,
            None,
        ));
    }
    let (script, _warnings) = crate::gamedata_resilience::read_script(table)?;
    let script_sha = sha256(script.as_bytes());
    let cross_check = match &map.script_sha256 {
        Some(expected) if *expected == script_sha => {
            if expect_converted {
                notes.push(
                    "--expect-converted was given but the script still matches the map's script_sha256"
                        .into(),
                );
            }
            true
        }
        Some(expected) if expect_converted => {
            notes.push(format!(
                "the map is bound to script {expected} and the table now has {script_sha}; --expect-converted was given, so the conversion is expected and the symbol cross-check uses the current script"
            ));
            true
        }
        Some(expected) => {
            findings.push(finding(
                "stale-script",
                format!("map is bound to script {expected} but the table has {script_sha}"),
                None,
                None,
                None,
            ));
            true
        }
        None => {
            notes.push("map carries no script_sha256; the script cross-check was skipped".into());
            false
        }
    };
    let used = if cross_check {
        used_numbers(&script)?
    } else {
        BTreeMap::new()
    };
    let mut objects: BTreeMap<String, (String, u32)> = BTreeMap::new();
    let mut numbers: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut manuals: BTreeMap<String, (String, u32)> = BTreeMap::new();
    for row in &map.rows {
        audit_row(
            row,
            &index,
            profile,
            &mut objects,
            &mut numbers,
            &mut manuals,
            &mut findings,
        );
    }
    if profile.is_none() {
        notes.push(
            "no controller profile supplied; device-range was not checked (set VPX_CONTROLLER_PROFILES to a profile file/directory, pass --profile <id|profile.json>, or use a bundled profile id)".into(),
        );
    }
    let mut accepted_numbers = numbers.clone();
    for row in &map.rows {
        if let Some(old_number) = row.old_number {
            accepted_numbers
                .entry(row.kind.clone())
                .or_default()
                .insert(old_number);
        }
    }
    let callback_names = if profile.is_some() {
        crate::script_symbols::callback_names(&script)?
    } else {
        BTreeSet::new()
    };
    if cross_check {
        let mut rest_reported: BTreeSet<u32> = BTreeSet::new();
        for (kind, used_numbers) in &used {
            for number in used_numbers {
                let rest_state = if matches!(kind.as_str(), "switch" | "pulse") {
                    profile.and_then(|profile| {
                        profile.rest_state(*number).map(|state| {
                            (
                                profile.id.clone(),
                                state.role.to_string(),
                                state.polarity.to_string(),
                                state.note.to_string(),
                            )
                        })
                    })
                } else {
                    None
                };
                if let Some((profile_id, role, polarity, note)) = &rest_state
                    && rest_reported.insert(*number)
                {
                    let polarity = if polarity.trim().is_empty() {
                        String::new()
                    } else {
                        format!(", polarity {}", polarity.trim())
                    };
                    let detail = if note.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", note.trim())
                    };
                    findings.push(info_finding(
                        "rest-switch",
                        format!(
                            "switch {number} is used by the script; profile {profile_id} records it as a rest-state switch ({role}{polarity}), not a playfield input{detail}"
                        ),
                        Some("switch"),
                        Some(*number),
                        None,
                    ));
                }
                if !accepted_numbers
                    .get(kind)
                    .is_some_and(|mapped| mapped.contains(number))
                {
                    let suffix = rest_state
                        .as_ref()
                        .map(|(_, role, _, _)| format!(" (rest-state switch: {role})"))
                        .unwrap_or_default();
                    findings.push(finding(
                        "number-unmapped",
                        format!("{kind} {number} is used by the script but has no map row{suffix}"),
                        Some(kind),
                        Some(*number),
                        None,
                    ));
                }
            }
        }
        if let Some(profile) = profile {
            for note in &profile.signature_notes {
                if callback_names.contains(&note.name.to_ascii_lowercase()) {
                    notes.push(format!(
                        "profile {} signature note: {} {} ({}){}",
                        profile.id,
                        note.name,
                        note.signature,
                        if note.kind.trim().is_empty() {
                            "callback"
                        } else {
                            note.kind.trim()
                        },
                        if note.note.trim().is_empty() {
                            String::new()
                        } else {
                            format!(" - {}", note.note.trim())
                        }
                    ));
                }
            }
        }
        let mut seen_targets: BTreeSet<(String, u32)> = BTreeSet::new();
        for row in &map.rows {
            if !seen_targets.insert((row.kind.clone(), row.number)) {
                continue;
            }
            let used_row = used.get(&row.kind).is_some_and(|numbers_used| {
                numbers_used.contains(&row.number)
                    || map
                        .rows
                        .iter()
                        .filter(|other| other.kind == row.kind && other.number == row.number)
                        .any(|other| {
                            other
                                .old_number
                                .is_some_and(|old| numbers_used.contains(&old))
                        })
            });
            if !used_row {
                findings.push(finding(
                    "number-unused",
                    format!(
                        "{} {} is mapped but never used by the script",
                        row.kind, row.number
                    ),
                    Some(&row.kind),
                    Some(row.number),
                    None,
                ));
            }
        }
    }
    if let Some(inventory) = inventory {
        for (kind, device) in inventory.devices() {
            if !numbers
                .get(kind)
                .is_some_and(|mapped| mapped.contains(&device.number))
            {
                findings.push(finding(
                    "device-missing-row",
                    format!(
                        "{kind} {} is in the inventory but has no map row",
                        device.number
                    ),
                    Some(kind),
                    Some(device.number),
                    None,
                ));
            }
        }
    }
    Ok(DeviceMapAudit {
        schema_version: 1,
        status: if findings.iter().any(|finding| finding.severity != "info") {
            "findings".into()
        } else {
            "clean".into()
        },
        table_sha256: table_sha,
        script_sha256: Some(script_sha),
        rows_checked: map.rows.len(),
        findings,
        notes,
    })
}

/// Checks one row against the table and updates the object, number and manual
/// indexes.
#[allow(clippy::too_many_arguments)]
fn audit_row(
    row: &MapRow,
    index: &crate::object_index::ObjectIndex,
    profile: Option<&crate::controller_profiles::ControllerProfile>,
    objects: &mut BTreeMap<String, (String, u32)>,
    numbers: &mut BTreeMap<String, BTreeSet<u32>>,
    manuals: &mut BTreeMap<String, (String, u32)>,
    findings: &mut Vec<AuditFinding>,
) {
    let Some(item) = index
        .items
        .iter()
        .find(|item| item.name.eq_ignore_ascii_case(&row.object))
    else {
        findings.push(finding(
            "object-missing",
            format!("mapped object '{}' is not in the table", row.object),
            Some(&row.kind),
            Some(row.number),
            Some(&row.object),
        ));
        return;
    };
    let key = item.name.to_ascii_lowercase();
    if let Some((other_kind, other_number)) = objects.get(&key) {
        findings.push(finding(
            "object-shared",
            format!(
                "object '{}' is mapped to both {other_kind} {other_number} and {} {}",
                item.name, row.kind, row.number
            ),
            Some(&row.kind),
            Some(row.number),
            Some(&item.name),
        ));
    } else {
        objects.insert(key, (row.kind.clone(), row.number));
    }
    if !acceptable_types(&row.kind).contains(&item.item_type.as_str()) {
        findings.push(finding(
            "object-type-mismatch",
            format!(
                "{} {} is mapped to a {} object; acceptable types are {}",
                row.kind,
                row.number,
                item.item_type,
                acceptable_types(&row.kind).join(", ")
            ),
            Some(&row.kind),
            Some(row.number),
            Some(&item.name),
        ));
    }
    numbers
        .entry(row.kind.clone())
        .or_default()
        .insert(row.number);
    if let Some(manual) = &row.manual {
        let key = manual.to_ascii_lowercase();
        if let Some((other_kind, other_number)) = manuals.get(&key) {
            findings.push(finding(
                "duplicate-manual-reference",
                format!(
                    "manual reference {manual} is used by {other_kind} {other_number} and {} {}",
                    row.kind, row.number
                ),
                Some(&row.kind),
                Some(row.number),
                Some(&item.name),
            ));
        } else {
            manuals.insert(key, (row.kind.clone(), row.number));
        }
    }
    if let Some(profile) = profile
        && let Some(range) = profile.ranges.for_kind(&row.kind)
        && !range.contains(row.number)
        && !(row.kind == "switch" && profile.rest_state(row.number).is_some())
    {
        findings.push(finding(
            "device-range",
            format!(
                "{} {} is outside {} ({}-{})",
                row.kind, row.number, profile.id, range.low, range.high
            ),
            Some(&row.kind),
            Some(row.number),
            Some(&item.name),
        ));
    }
}

// ---------------------------------------------------------------------------
// CLI: `vpx-mcp --device-map plan|audit …`

pub(crate) enum CliFailure {
    InvalidInput(String),
    Execution(String),
    Output(String),
}

enum Mode {
    Plan(PlanCli),
    Audit(AuditCli),
}

struct PlanCli {
    table: std::path::PathBuf,
    inventory: std::path::PathBuf,
    hints: BTreeMap<String, String>,
    samples: BTreeMap<String, String>,
    transform: Option<(f32, f32, f32, f32)>,
    screen: Option<String>,
    max_distance: Option<f32>,
    ambiguity_margin: Option<f32>,
    json: Option<std::path::PathBuf>,
}

struct AuditCli {
    table: std::path::PathBuf,
    map: std::path::PathBuf,
    profile: Option<String>,
    inventory: Option<std::path::PathBuf>,
    expect_converted: bool,
    json: Option<std::path::PathBuf>,
}

/// Entry point for `--device-map plan|audit …`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let mode = match args.first().and_then(|value| value.to_str()) {
        Some("plan") => "plan",
        Some("audit") => "audit",
        _ => {
            eprintln!("VPX_DEVICE_MAP_INVALID_INPUT: first argument must be `plan` or `audit`");
            return 2;
        }
    };
    let rest: Vec<std::ffi::OsString> = args.into_iter().skip(1).collect();
    let outcome = parse_mode(mode, rest).and_then(|mode| match mode {
        Mode::Plan(options) => run_plan(&options),
        Mode::Audit(options) => run_audit(&options),
    });
    match outcome {
        Ok(code) => code,
        Err(CliFailure::InvalidInput(message)) => {
            eprintln!("VPX_DEVICE_MAP_INVALID_INPUT: {message}");
            2
        }
        Err(CliFailure::Execution(message)) => {
            eprintln!("VPX_DEVICE_MAP_EXECUTION_ERROR: {message}");
            4
        }
        Err(CliFailure::Output(message)) => {
            eprintln!("VPX_DEVICE_MAP_OUTPUT_ERROR: {message}");
            4
        }
    }
}

fn parse_mode(mode: &str, args: Vec<std::ffi::OsString>) -> std::result::Result<Mode, CliFailure> {
    let parsed = if mode == "plan" {
        parse_plan(args)
    } else {
        parse_audit(args)
    };
    parsed.map_err(|error| CliFailure::InvalidInput(format!("{error:#}")))
}

fn run_plan(options: &PlanCli) -> std::result::Result<u8, CliFailure> {
    let table = resolve_path(&options.table)?;
    let (root, relative) = rooted("VPX_ASSETS_ROOT", &options.inventory)?;
    let (inventory, sha) = read_inventory(&root, &relative)
        .map_err(|error| CliFailure::Execution(format!("{error:#}")))?;
    let mut plan_options = PlanOptions {
        hints: options.hints.clone(),
        samples: options.samples.clone(),
        ..Default::default()
    };
    if let Some((a, b, tx, ty)) = options.transform {
        plan_options.transform = Some((a, b, tx, ty));
    }
    if let Some(screen) = &options.screen {
        plan_options.screen = screen.clone();
    }
    if let Some(limit) = options.max_distance {
        plan_options.max_distance = limit;
    }
    if let Some(margin) = options.ambiguity_margin {
        plan_options.ambiguity_margin = margin;
    }
    let plan = plan(&table, &inventory, &sha, &plan_options)
        .map_err(|error| CliFailure::Execution(format!("{error:#}")))?;
    emit(&plan, options.json.as_deref(), 0)
}

fn load_profile_spec(
    spec: &str,
) -> std::result::Result<crate::controller_profiles::ControllerProfile, CliFailure> {
    let path = Path::new(spec);
    let looks_like_file =
        spec.ends_with(".json") || spec.contains('/') || spec.contains('\\') || path.is_file();
    if looks_like_file {
        let resolved = if path.is_file() {
            path.to_path_buf()
        } else {
            let (root, relative) = rooted("VPX_ASSETS_ROOT", path)?;
            root.join(relative)
        };
        return crate::controller_profiles::load_file(&resolved)
            .map_err(|error| CliFailure::InvalidInput(format!("{error:#}")));
    }
    crate::controller_profiles::find_spec(spec)
        .map_err(|error| CliFailure::Execution(format!("{error:#}")))
}

fn run_audit(options: &AuditCli) -> std::result::Result<u8, CliFailure> {
    let table = resolve_path(&options.table)?;
    let (map_root, map_relative) = rooted("VPX_ASSETS_ROOT", &options.map)?;
    let map = read_map(&map_root, &map_relative)
        .map_err(|error| CliFailure::Execution(format!("{error:#}")))?;
    let profile = match &options.profile {
        Some(spec) => Some(load_profile_spec(spec)?),
        // Without an explicit profile the map's ROM is matched against the
        // bundled profiles; a map whose ROM matches none stays unchecked.
        None => match map.rom.as_deref() {
            Some(rom) => crate::controller_profiles::for_rom(rom)
                .map_err(|error| CliFailure::Execution(format!("{error:#}")))?,
            None => None,
        },
    };
    let inventory = match &options.inventory {
        Some(path) => {
            let (root, relative) = rooted("VPX_ASSETS_ROOT", path)?;
            Some(
                read_inventory(&root, &relative)
                    .map_err(|error| CliFailure::Execution(format!("{error:#}")))?
                    .0,
            )
        }
        None => None,
    };
    let report = audit(
        &table,
        &map,
        profile.as_ref(),
        inventory.as_ref(),
        options.expect_converted,
    )
    .map_err(|error| CliFailure::Execution(format!("{error:#}")))?;
    let exit = if report
        .findings
        .iter()
        .any(|finding| finding.severity != "info")
    {
        3
    } else {
        0
    };
    emit(&report, options.json.as_deref(), exit)
}

fn resolve_path(path: &Path) -> std::result::Result<std::path::PathBuf, CliFailure> {
    crate::cli_path::resolve_table_file(path)
        .map_err(|error| CliFailure::InvalidInput(format!("{error:#}")))
}

/// Splits a CLI file path into `(root, relative)` for the rooted readers.
/// `VPX_ASSETS_ROOT` is the root when the path is relative or below it;
/// otherwise the file's own directory is the root, so a caller can name any
/// file without setting the variable.
pub(crate) fn rooted(
    root_env: &str,
    path: &Path,
) -> std::result::Result<(std::path::PathBuf, String), CliFailure> {
    if let Some(root) = std::env::var_os(root_env).map(std::path::PathBuf::from) {
        if path.is_relative() {
            return Ok((root, path.to_string_lossy().replace('\\', "/")));
        }
        let canonical = dunce::canonicalize(&root).unwrap_or_else(|_| root.clone());
        for candidate in [canonical.as_path(), root.as_path()] {
            if let Ok(relative) = path.strip_prefix(candidate) {
                return Ok((root.clone(), relative.to_string_lossy().replace('\\', "/")));
            }
        }
    }
    let absolute = dunce::canonicalize(path).map_err(|error| {
        CliFailure::InvalidInput(format!("Cannot resolve {}: {error}", path.display()))
    })?;
    let parent = absolute.parent().map(Path::to_path_buf).ok_or_else(|| {
        CliFailure::InvalidInput(format!("{} has no directory", absolute.display()))
    })?;
    let name = absolute
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| {
            CliFailure::InvalidInput(format!("{} has no file name", absolute.display()))
        })?;
    Ok((parent, name))
}

fn emit<T: Serialize>(
    report: &T,
    json: Option<&Path>,
    exit: u8,
) -> std::result::Result<u8, CliFailure> {
    let text = serde_json::to_string_pretty(report)
        .map_err(|error| CliFailure::Output(format!("{error}")))?;
    if let Some(path) = json {
        if path.exists() {
            return Err(CliFailure::Output(format!(
                "{} already exists",
                path.display()
            )));
        }
        std::fs::write(path, format!("{text}\n"))
            .map_err(|error| CliFailure::Output(format!("{}: {error}", path.display())))?;
    }
    println!("{text}");
    Ok(exit)
}

/// `kind.number=Object` → `(kind.number, Object)`.
fn mapping(text: &str, option: &str) -> Result<(String, String)> {
    let Some((key, object)) = text.split_once('=') else {
        bail!("{option} expects `kind.number=Object`");
    };
    let key = key.trim();
    let object = object.trim();
    if !key.contains('.') || key.starts_with('.') || key.ends_with('.') || object.is_empty() {
        bail!("{option} expects `kind.number=Object`");
    }
    Ok((key.to_string(), object.to_string()))
}

fn transform_arg(text: &str) -> Result<(f32, f32, f32, f32)> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        bail!("--transform expects `a,b,tx,ty`");
    }
    let mut values = [0.0f32; 4];
    for (value, part) in values.iter_mut().zip(&parts) {
        *value = part
            .parse::<f32>()
            .with_context(|| format!("--transform value '{part}' is not a number"))?;
        if !value.is_finite() {
            bail!("--transform values must be finite");
        }
    }
    Ok((values[0], values[1], values[2], values[3]))
}

fn threshold_arg(text: &str, option: &str) -> Result<f32> {
    let value: f32 = text
        .parse()
        .with_context(|| format!("{option} value '{text}' is not a number"))?;
    if !value.is_finite() || value < 0.0 {
        bail!("{option} must be a finite non-negative number");
    }
    Ok(value)
}

fn parse_plan(args: Vec<std::ffi::OsString>) -> Result<Mode> {
    let mut args = args.into_iter();
    let mut table: Option<std::path::PathBuf> = None;
    let mut inventory: Option<std::path::PathBuf> = None;
    let mut hints = BTreeMap::new();
    let mut samples = BTreeMap::new();
    let mut transform = None;
    let mut screen = None;
    let mut max_distance = None;
    let mut ambiguity_margin = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--table" => table = Some(std::path::PathBuf::from(next("--table")?)),
            "--inventory" => inventory = Some(std::path::PathBuf::from(next("--inventory")?)),
            "--hint" => {
                let (key, object) = mapping(&next("--hint")?, "--hint")?;
                hints.insert(key, object);
            }
            "--sample" => {
                let (key, object) = mapping(&next("--sample")?, "--sample")?;
                samples.insert(key, object);
            }
            "--transform" => transform = Some(transform_arg(&next("--transform")?)?),
            "--screen" => screen = Some(next("--screen")?),
            "--max-distance" => {
                max_distance = Some(threshold_arg(&next("--max-distance")?, "--max-distance")?)
            }
            "--ambiguity-margin" => {
                let value = threshold_arg(&next("--ambiguity-margin")?, "--ambiguity-margin")?;
                if value >= 1.0 {
                    bail!("--ambiguity-margin must be below 1");
                }
                ambiguity_margin = Some(value);
            }
            "--json" => json = Some(std::path::PathBuf::from(next("--json")?)),
            other if !other.starts_with("--") => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
            other => bail!("unknown option {other}"),
        }
    }
    Ok(Mode::Plan(PlanCli {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path or --table is required"))?,
        inventory: inventory.ok_or_else(|| anyhow::anyhow!("--inventory is required"))?,
        hints,
        samples,
        transform,
        screen,
        max_distance,
        ambiguity_margin,
        json,
    }))
}

fn parse_audit(args: Vec<std::ffi::OsString>) -> Result<Mode> {
    let mut args = args.into_iter();
    let mut table: Option<std::path::PathBuf> = None;
    let mut map: Option<std::path::PathBuf> = None;
    let mut profile = None;
    let mut inventory = None;
    let mut expect_converted = false;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--table" => table = Some(std::path::PathBuf::from(next("--table")?)),
            "--map" => map = Some(std::path::PathBuf::from(next("--map")?)),
            "--profile" | "--profile-file" => profile = Some(next(&text)?),
            "--inventory" => inventory = Some(std::path::PathBuf::from(next("--inventory")?)),
            "--expect-converted" => expect_converted = true,
            "--json" => json = Some(std::path::PathBuf::from(next("--json")?)),
            other if !other.starts_with("--") => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
            other => bail!("unknown option {other}"),
        }
    }
    Ok(Mode::Audit(AuditCli {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path or --table is required"))?,
        map: map.ok_or_else(|| anyhow::anyhow!("--map is required"))?,
        profile,
        inventory,
        expect_converted,
        json,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(9) = True\r\n  PulseSw 30\r\n  Controller.Switch(55) = True\r\n\
  SolCallback(3) = \"SolLFlipper\"\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\nEnd Sub\r\n";

    fn table(script: &str, triggers: &[(&str, f32, f32)]) -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("Map.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut vpx = vpin::vpx::read(&path)?;
        vpx.set_script(script.to_string());
        for (name, x, y) in triggers {
            let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
            trigger.name = (*name).to_string();
            trigger.center.x = *x;
            trigger.center.y = *y;
            vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
        }
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = "l41".to_string();
        light.center.x = 100.0;
        light.center.y = 200.0;
        vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
        vpin::vpx::write(&path, &vpx)?;
        Ok(path)
    }

    /// An inventory that follows `schemas/device-inventory-v1.schema.json` §6.1.
    fn inventory() -> Result<Inventory> {
        let text = serde_json::json!({
            "schema_version": 1,
            "system": "spike3",
            "rom": "acdr_087h",
            "source": {
                "project": "kiki",
                "generator": "tools/profilegen/build_inventory.py",
                "profile": "AC_DC_REMASTERED/0.87.0",
                "generated": "2026-12-20T00:00:00Z"
            },
            "screens": [
                { "id": "device-test", "width": 1024, "height": 1024,
                  "note": "normalised 0..1, origin top-left" }
            ],
            "switches": [
                { "number": 9, "manual": "8-SW-25", "name": "Left Flipper Button",
                  "node": 8, "index": 23, "role": "flipper_lower_left", "wired": true,
                  "position": { "screen": "device-test", "x": 0.271, "y": 0.665 } },
                { "number": 22, "manual": "8-SW-30", "name": "Right Slingshot",
                  "position": { "screen": "device-test", "x": 0.5, "y": 0.5 } },
                { "number": 30, "manual": "8-SW-31", "name": "Bumper",
                  "position": { "screen": "device-test", "x": 0.26, "y": 0.665 } }
            ],
            "drivers": [
                { "number": 3, "manual": "8-DR-5", "name": "Left Flipper", "role": "coil",
                  "position": { "screen": "device-test", "x": 0.30, "y": 0.74 } }
            ],
            "lamps": [
                { "number": 1, "manual": "1-LP-0", "name": "Coin Enable", "kind": "digital",
                  "position": null }
            ],
            "gi": [ { "number": 5, "name": "GI Red" } ],
            "sounds": [],
            "complete": false,
            "notes": "generated fixture"
        });
        serde_json::from_value(text).context("the §6.1 inventory shape must parse")
    }

    fn samples() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("switch.9".to_string(), "Sw9".to_string()),
            ("switch.22".to_string(), "Sw22".to_string()),
        ])
    }

    fn fixture() -> Result<std::path::PathBuf> {
        table(
            SCRIPT,
            &[
                ("Sw9", 271.0, 1330.0),
                ("Sw22", 500.0, 1000.0),
                ("Sw30", 260.0, 1330.0),
            ],
        )
    }

    #[test]
    fn the_contract_inventory_parses_and_maps_only_switch_driver_lamp() -> Result<()> {
        let inventory = inventory()?;
        assert_eq!(
            inventory
                .source
                .as_ref()
                .and_then(|source| source.project.as_deref()),
            Some("kiki")
        );
        assert_eq!(inventory.screens[0].id, "device-test");
        assert!(!inventory.complete);
        assert_eq!(
            inventory.devices().count(),
            5,
            "gi and sounds are not mapped"
        );
        assert_eq!(inventory.gi.len(), 1);
        let device = inventory.device("switch", 9).expect("switch 9");
        assert_eq!(device.node, Some(8));
        assert_eq!(device.wired, Some(true));
        assert!(inventory.device("gi", 5).is_none());
        Ok(())
    }

    #[test]
    fn fit_transform_recovers_the_affine_map_from_correspondences() -> Result<()> {
        let path = fixture()?;
        let index = table_index(&path)?;
        let transform = fit_transform(&index, &inventory()?, &samples(), "device-test")?;
        assert_eq!(transform.basis, "fitted");
        assert_eq!(transform.samples, Some(2));
        assert!((transform.a - 1000.0).abs() < 0.5, "a = {}", transform.a);
        assert!((transform.b - 2000.0).abs() < 0.5, "b = {}", transform.b);
        assert!(transform.tx.abs() < 0.5, "tx = {}", transform.tx);
        assert!(transform.ty.abs() < 0.5, "ty = {}", transform.ty);
        assert!(
            transform.rms_units.expect("rms") < 0.5,
            "{:?}",
            transform.rms_units
        );
        Ok(())
    }

    #[test]
    fn a_sample_without_enough_correspondences_or_off_screen_is_refused() -> Result<()> {
        let path = fixture()?;
        let index = table_index(&path)?;
        let samples = BTreeMap::from([("lamp.1".to_string(), "l41".to_string())]);
        let error = fit_transform(&index, &inventory()?, &samples, "device-test")
            .expect_err("one sample is not a fit");
        assert!(error.to_string().contains("at least two"), "{error}");
        let error = fit_transform(&index, &inventory()?, &self::samples(), "other-screen")
            .expect_err("samples must be on the transform screen");
        assert!(error.to_string().contains("other-screen"), "{error}");
        Ok(())
    }

    #[test]
    fn plan_fits_the_transform_and_keeps_unresolved_rows() -> Result<()> {
        let path = fixture()?;
        let inventory = inventory()?;
        let plan = plan(
            &path,
            &inventory,
            &"a".repeat(64),
            &PlanOptions {
                samples: samples(),
                ..Default::default()
            },
        )?;
        assert_eq!(plan.transform.basis, "fitted");
        assert_eq!(plan.rows.len(), 3);
        let objects: Vec<&str> = plan.rows.iter().map(|row| row.object.as_str()).collect();
        assert_eq!(objects, ["Sw9", "Sw22", "Sw30"]);
        assert!(plan.rows.iter().all(|row| row.match_basis == "position"));
        assert!(plan.rows.iter().all(|row| row.confidence == "high"));
        assert!(plan.ambiguous.is_empty(), "{:?}", plan.ambiguous);
        let reasons: Vec<&str> = plan
            .unresolved
            .iter()
            .map(|row| row.reason.as_str())
            .collect();
        assert!(reasons.contains(&"no-coordinates"), "{reasons:?}");
        assert!(
            reasons.contains(&"no-object-of-acceptable-type"),
            "{reasons:?}"
        );
        assert!(!plan.inventory_complete);
        Ok(())
    }

    #[test]
    fn a_close_second_candidate_makes_a_row_ambiguous() -> Result<()> {
        let path = table(
            "Option Explicit\r\nSub Main()\r\nEnd Sub\r\n",
            &[("TwinA", 700.0, 1700.0), ("TwinB", 705.0, 1700.0)],
        )?;
        let inventory: Inventory = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "system": "spike3",
            "rom": "acdr_087h",
            "switches": [
                { "number": 50, "position": { "screen": "device-test", "x": 0.7025, "y": 0.85 } }
            ]
        }))?;
        let plan = plan(
            &path,
            &inventory,
            &"b".repeat(64),
            &PlanOptions {
                transform: Some((1000.0, 2000.0, 0.0, 0.0)),
                ..Default::default()
            },
        )?;
        assert_eq!(plan.transform.basis, "supplied");
        assert!(plan.rows.is_empty(), "{:?}", plan.rows);
        assert_eq!(plan.ambiguous.len(), 1);
        assert_eq!(plan.ambiguous[0].candidates.len(), 2);
        Ok(())
    }

    fn map_for(path: &Path, script_sha256: Option<String>) -> Result<DeviceMap> {
        let index = table_index(path)?;
        let row = |kind: &str, number: u32, manual: Option<&str>, object: &str| MapRow {
            kind: kind.to_string(),
            number,
            old_number: None,
            manual: manual.map(str::to_string),
            name: None,
            object: object.to_string(),
            object_type: None,
            match_basis: "explicit".into(),
            confidence: Some("high".into()),
            distance_units: None,
            note: String::new(),
        };
        Ok(DeviceMap {
            schema_version: 1,
            table: TableRef {
                path: "Map.vpx".into(),
                sha256: index.table.sha256.clone(),
            },
            script_sha256,
            controller: Some("vpmu".into()),
            inventory_sha256: None,
            system: Some("spike3".into()),
            rom: Some("acdr_087h".into()),
            transform: None,
            rows: vec![
                row("switch", 9, Some("8-SW-25"), "Sw9"),
                row("switch", 22, Some("8-SW-25"), "Sw22"),
                row("switch", 30, None, "Sw30"),
                row("switch", 40, None, "Missing"),
                row("lamp", 41, None, "Sw30"),
                row("driver", 3, None, "l41"),
                row("lamp", 961, None, "l41"),
            ],
            accepted_by: String::new(),
            generated_by: "test".into(),
        })
    }

    #[test]
    fn audit_reports_structural_findings_with_stable_codes() -> Result<()> {
        let path = fixture()?;
        let script_sha = sha256(SCRIPT.as_bytes());
        let map = map_for(&path, Some(script_sha))?;
        let profile = crate::controller_profiles::find("spike3-acdc-087")?;
        let inventory = inventory()?;
        let report = audit(&path, &map, Some(&profile), Some(&inventory), false)?;
        assert_eq!(report.status, "findings");
        let codes: BTreeSet<&str> = report
            .findings
            .iter()
            .map(|finding| finding.code.as_str())
            .collect();
        for expected in [
            "object-missing",
            "object-shared",
            "object-type-mismatch",
            "number-unmapped",
            "number-unused",
            "device-missing-row",
            "duplicate-manual-reference",
            "device-range",
        ] {
            assert!(
                codes.contains(expected),
                "{expected} missing from {codes:?}"
            );
        }
        // switch 55 is used by the script and has no row.
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.code == "number-unmapped" && finding.number == Some(55))
        );
        // inventory lamp 1 has no row.
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.code == "device-missing-row"
                    && finding.kind.as_deref() == Some("lamp"))
        );
        Ok(())
    }

    #[test]
    fn audit_without_a_script_digest_skips_the_cross_check_and_says_so() -> Result<()> {
        let path = fixture()?;
        let map = map_for(&path, None)?;
        let report = audit(&path, &map, None, None, false)?;
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("script cross-check was skipped"))
        );
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("no controller profile"))
        );
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.code != "number-unmapped" && finding.code != "number-unused")
        );
        Ok(())
    }

    #[test]
    fn a_stale_table_digest_is_reported() -> Result<()> {
        let path = fixture()?;
        let mut map = map_for(&path, None)?;
        map.table.sha256 = "c".repeat(64);
        let report = audit(&path, &map, None, None, false)?;
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.code == "stale-table")
        );
        Ok(())
    }

    #[test]
    fn audit_reports_rest_switches_and_signature_notes() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(9) = True\r\n  Controller.Switch(11) = True\r\nEnd Sub\r\n\
Sub SolAutoPlunger(Enabled)\r\nEnd Sub\r\n";
        let path = table(script, &[("Sw9", 271.0, 1330.0)])?;
        let index = table_index(&path)?;
        let map = DeviceMap {
            schema_version: 1,
            table: TableRef {
                path: "Map.vpx".into(),
                sha256: index.table.sha256.clone(),
            },
            script_sha256: Some(sha256(script.as_bytes())),
            controller: Some("vpmu".into()),
            inventory_sha256: None,
            system: Some("spike3".into()),
            rom: Some("acdr_087h".into()),
            transform: None,
            rows: vec![MapRow {
                kind: "switch".into(),
                number: 9,
                old_number: None,
                manual: None,
                name: None,
                object: "Sw9".into(),
                object_type: None,
                match_basis: "explicit".into(),
                confidence: Some("high".into()),
                distance_units: None,
                note: String::new(),
            }],
            accepted_by: String::new(),
            generated_by: "test".into(),
        };
        let profile = crate::controller_profiles::find("spike3-acdc-087")?;
        let report = audit(&path, &map, Some(&profile), None, false)?;
        let rest: Vec<&AuditFinding> = report
            .findings
            .iter()
            .filter(|finding| finding.code == "rest-switch")
            .collect();
        assert_eq!(rest.len(), 1, "{:?}", report.findings);
        assert_eq!(rest[0].severity, "info");
        assert_eq!(rest[0].number, Some(11));
        assert!(rest[0].message.contains("rest-state switch (eos)"));
        // The existing number-unmapped finding is kept and names the rest state.
        assert!(report.findings.iter().any(|finding| {
            finding.code == "number-unmapped"
                && finding.number == Some(11)
                && finding.message.contains("rest-state switch")
        }));
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("SolAutoPlunger") && note.contains("(p, e)")),
            "{:?}",
            report.notes
        );
        Ok(())
    }

    #[test]
    fn expect_converted_replaces_the_stale_script_finding_with_a_note() -> Result<()> {
        let path = fixture()?;
        // A map made against a different script: the conversion has renumbered it.
        let map = map_for(&path, Some("d".repeat(64)))?;
        let stale = audit(&path, &map, None, None, false)?;
        assert!(
            stale
                .findings
                .iter()
                .any(|finding| finding.code == "stale-script"),
            "{:?}",
            stale.findings
        );
        let converted = audit(&path, &map, None, None, true)?;
        assert!(
            converted
                .findings
                .iter()
                .all(|finding| finding.code != "stale-script"),
            "{:?}",
            converted.findings
        );
        assert!(
            converted
                .notes
                .iter()
                .any(|note| note.contains("--expect-converted was given")),
            "{:?}",
            converted.notes
        );
        // The symbol cross-check still runs against the current script.
        assert!(
            converted
                .findings
                .iter()
                .any(|finding| finding.code == "number-unmapped"),
            "{:?}",
            converted.findings
        );
        // A matching script keeps the note honest about having nothing to excuse.
        let matching = map_for(&path, Some(sha256(SCRIPT.as_bytes())))?;
        let report = audit(&path, &matching, None, None, true)?;
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("still matches")),
            "{:?}",
            report.notes
        );
        Ok(())
    }

    #[test]
    fn audit_accepts_old_number_anchors_and_pulse_setlamp_symbol_kinds() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(21) = True\r\n  PulseSw 22\r\n\
  SolCallback(19) = \"SolLFlipper\"\r\n  Lampz.MassAssign(41) = \"l41\"\r\n\
  SetLamp 41, 1\r\nEnd Sub\r\nSub SolLFlipper(Enabled)\r\nEnd Sub\r\n";
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Old.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut file = vpin::vpx::read(&path)?;
        file.set_script(script.to_string());
        for name in ["Sw21", "Sw22"] {
            let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
            trigger.name = name.to_string();
            file.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
        }
        let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
        flipper.name = "LeftFlipper".to_string();
        file.add_game_item(vpin::vpx::gameitem::GameItemEnum::Flipper(flipper));
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = "l41".to_string();
        file.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
        vpin::vpx::write(&path, &file)?;
        let make = |kind: &str, number: u32, old: u32, object: &str| MapRow {
            kind: kind.into(),
            number,
            old_number: Some(old),
            manual: None,
            name: None,
            object: object.into(),
            object_type: None,
            match_basis: "explicit".into(),
            confidence: Some("high".into()),
            distance_units: None,
            note: String::new(),
        };
        let map = DeviceMap {
            schema_version: 1,
            table: TableRef {
                path: "Old.vpx".into(),
                sha256: sha256(&std::fs::read(&path)?),
            },
            script_sha256: Some(sha256(script.as_bytes())),
            controller: Some("vpmu".into()),
            inventory_sha256: None,
            system: Some("spike3".into()),
            rom: Some("acdr_087h".into()),
            transform: None,
            rows: vec![
                make("switch", 9, 21, "Sw21"),
                make("switch", 8, 22, "Sw22"),
                make("driver", 3, 19, "LeftFlipper"),
                make("lamp", 7, 41, "l41"),
            ],
            accepted_by: String::new(),
            generated_by: "test".into(),
        };
        let profile = crate::controller_profiles::find("spike3-acdc-087")?;
        let report = audit(&path, &map, Some(&profile), None, false)?;
        assert!(
            report.findings.is_empty(),
            "pre-renumber map should audit clean: {:?}",
            report.findings
        );
        assert_eq!(report.status, "clean");
        Ok(())
    }

    #[test]
    fn rest_switch_findings_are_reported_once_and_rest_state_is_exempt_from_range() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(11) = True\r\n  PulseSw 11\r\n  Controller.Switch(1024) = True\r\nEnd Sub\r\n";
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Rest.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut file = vpin::vpx::read(&path)?;
        file.set_script(script.to_string());
        for name in ["Sw11", "Sw1024"] {
            let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
            trigger.name = name.to_string();
            file.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
        }
        vpin::vpx::write(&path, &file)?;
        let map = DeviceMap {
            schema_version: 1,
            table: TableRef {
                path: "Rest.vpx".into(),
                sha256: sha256(&std::fs::read(&path)?),
            },
            script_sha256: Some(sha256(script.as_bytes())),
            controller: Some("vpmu".into()),
            inventory_sha256: None,
            system: Some("spike3".into()),
            rom: Some("acdr_087h".into()),
            transform: None,
            rows: [("Sw11", 11), ("Sw1024", 1024)]
                .iter()
                .map(|(object, number)| MapRow {
                    kind: "switch".into(),
                    number: *number,
                    old_number: None,
                    manual: None,
                    name: None,
                    object: (*object).into(),
                    object_type: None,
                    match_basis: "explicit".into(),
                    confidence: Some("high".into()),
                    distance_units: None,
                    note: String::new(),
                })
                .collect(),
            accepted_by: String::new(),
            generated_by: "test".into(),
        };
        let profile = crate::controller_profiles::find("spike3-acdc-087")?;
        let report = audit(&path, &map, Some(&profile), None, false)?;
        let rest: Vec<&AuditFinding> = report
            .findings
            .iter()
            .filter(|finding| finding.code == "rest-switch")
            .collect();
        assert_eq!(
            rest.len(),
            2,
            "one per switch number: {:?}",
            report.findings
        );
        assert_eq!(rest[0].number, Some(11));
        assert_eq!(rest[1].number, Some(1024));
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.code != "device-range"),
            "documented rest switches are exempt from device-range: {:?}",
            report.findings
        );
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.severity == "info"),
            "only info findings remain: {:?}",
            report.findings
        );
        assert_eq!(report.status, "clean");
        Ok(())
    }
}
