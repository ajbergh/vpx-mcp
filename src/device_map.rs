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
    #[serde(default)]
    pub position: Option<Position>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub schema_version: u32,
    pub system: String,
    pub rom: String,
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
}

fn default_true() -> bool {
    true
}

impl Inventory {
    /// Every device of every kind, with its kind.
    pub fn devices(&self) -> impl Iterator<Item = (&'static str, &InventoryDevice)> {
        self.switches
            .iter()
            .map(|device| ("switch", device))
            .chain(self.drivers.iter().map(|device| ("driver", device)))
            .chain(self.lamps.iter().map(|device| ("lamp", device)))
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
    /// How the transform was obtained: `identity-table-size` or `supplied`.
    pub basis: String,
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
    pub number: u32,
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
fn acceptable_types(kind: &str) -> &'static [&'static str] {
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
    }
}

/// Options for `plan`.
#[derive(Debug, Clone)]
pub struct PlanOptions {
    /// `kind.number` → object name, decided by a reviewer.
    pub hints: BTreeMap<String, String>,
    /// Explicit transform; when absent one is derived from the table size.
    pub transform: Option<(f32, f32, f32, f32)>,
    pub screen: String,
    pub max_distance: f32,
    pub ambiguity_margin: f32,
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self {
            hints: BTreeMap::new(),
            transform: None,
            screen: "device-test".into(),
            max_distance: DEFAULT_MAX_DISTANCE,
            ambiguity_margin: DEFAULT_AMBIGUITY_MARGIN,
        }
    }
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
        },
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
    AuditFinding {
        code: code.to_string(),
        severity: "warning".into(),
        message,
        kind: kind.map(str::to_string),
        number,
        object: object.map(str::to_string),
    }
}

fn used_numbers(script: &str) -> Result<BTreeMap<String, BTreeSet<u32>>> {
    let symbols = crate::script_symbols::extract(
        script,
        "vpm-compatible",
        0,
        crate::script_symbols::MAX_LIMIT,
    )?;
    let mut used: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for site in &symbols.sites {
        if let Some(argument) = site.argument {
            used.entry(site.kind.clone()).or_default().insert(argument);
        }
    }
    Ok(used)
}

/// Checks a device map against the table, the script symbols and optionally a
/// controller profile and an inventory.
pub fn audit(
    table: &Path,
    map: &DeviceMap,
    profile: Option<&crate::controller_profiles::ControllerProfile>,
    inventory: Option<&Inventory>,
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
        Some(expected) if *expected != script_sha => {
            findings.push(finding(
                "stale-script",
                format!("map is bound to script {expected} but the table has {script_sha}"),
                None,
                None,
                None,
            ));
            true
        }
        Some(_) => true,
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
        notes.push("no controller profile supplied; device-range was not checked".into());
    }
    if cross_check {
        for (kind, used_numbers) in &used {
            for number in used_numbers {
                if !numbers
                    .get(kind)
                    .is_some_and(|mapped| mapped.contains(number))
                {
                    findings.push(finding(
                        "number-unmapped",
                        format!("{kind} {number} is used by the script but has no map row"),
                        Some(kind),
                        Some(*number),
                        None,
                    ));
                }
            }
        }
        for (kind, mapped) in &numbers {
            for number in mapped {
                if !used.get(kind).is_some_and(|used| used.contains(number)) {
                    findings.push(finding(
                        "number-unused",
                        format!("{kind} {number} is mapped but never used by the script"),
                        Some(kind),
                        Some(*number),
                        None,
                    ));
                }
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
        status: if findings.is_empty() {
            "clean".into()
        } else {
            "findings".into()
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

// `table_sha` is used by the audit through `table_index`; the free helper is
// kept for callers that only need the digest (a future `--device-map` CLI).
