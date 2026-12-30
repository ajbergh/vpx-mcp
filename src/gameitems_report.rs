//! Structured, filterable game-item listing (WW-10).
//!
//! The embedded `gameitems list` prints a wide aligned table. This module powers
//! a JSON-friendly `--list-game-items` CLI form that exposes the same stored
//! fields plus script-handler coverage, so generators and CI checks can query
//! objects without parsing columns.
use crate::change_plan;
use crate::script_analysis::{declaration, scan_statements};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_LIMIT: usize = 2000;
pub const MAX_LIMIT: usize = 20_000;

#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Exact case-insensitive type match, for example `Wall` or `Light`.
    pub item_type: Option<String>,
    /// Case-insensitive substring match on the item name.
    pub name: Option<String>,
    /// Keep only items with no detected script handler.
    pub without_handlers: bool,
    /// Keep only items with at least one detected script handler.
    pub with_handlers: bool,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GameItemRow {
    pub index: usize,
    pub name: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physics_material: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    /// Declared `Sub`/`Function`/`Property` names beginning with `<name>_`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub script_handlers: Vec<String>,
    /// True when at least one `<name>_*` procedure is declared in the script.
    pub has_script_handler: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub schema_version: u32,
    pub table: String,
    pub table_sha256: String,
    pub filters: Filters,
    /// Number of stored game items before filtering.
    pub total_items: usize,
    /// Number of items matching the filter before pagination.
    pub matched_items: usize,
    pub returned_items: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    pub items: Vec<GameItemRow>,
    pub script_handler_count: usize,
    pub items_without_handlers: usize,
    pub runtime_tested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Filters {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub without_handlers: bool,
    #[serde(default)]
    pub with_handlers: bool,
    pub offset: usize,
    pub limit: usize,
}

fn script_handlers(path: &Path) -> Result<BTreeSet<String>> {
    let (script, _) = crate::gamedata_resilience::read_script(path)?;
    if script.len() > 8 * 1024 * 1024 {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let mut declared: BTreeSet<String> = BTreeSet::new();
    scan_statements(&script, |_, tokens| {
        if let Some((name, _)) = declaration(tokens) {
            declared.insert(name.to_string());
        }
    })?;
    Ok(declared)
}

fn handlers_for(declared: &BTreeSet<String>, item_name: &str) -> Vec<String> {
    // Objects may contain underscores in their names, so match the complete
    // `<item name>_` prefix rather than splitting on the last underscore.
    let prefix = format!("{}_", item_name.to_ascii_lowercase());
    let mut matches: Vec<String> = declared
        .iter()
        .filter(|procedure| {
            let lower = procedure.to_ascii_lowercase();
            lower.starts_with(&prefix) && lower.len() > prefix.len()
        })
        .cloned()
        .collect();
    matches.sort();
    matches
}

fn validate_query(query: &Query) -> Result<()> {
    if query.offset > MAX_LIMIT {
        bail!("offset exceeds {MAX_LIMIT}");
    }
    if query.limit == 0 || query.limit > MAX_LIMIT {
        bail!("limit must be 1–{MAX_LIMIT}");
    }
    if query.without_handlers && query.with_handlers {
        bail!("without_handlers and with_handlers cannot be combined");
    }
    if query
        .item_type
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        bail!("type filter must not be empty");
    }
    Ok(())
}

/// Lists game items with optional type/name/handler filters and pagination.
pub fn list(path: &Path, query: &Query) -> Result<Report> {
    validate_query(query)?;
    let mut file = vpin::vpx::open(path).context("Cannot open VPX")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    let declared = script_handlers(path)?;
    let wanted_type = query
        .item_type
        .as_ref()
        .map(|value| value.trim().to_string());
    let wanted_name = query
        .name
        .as_ref()
        .map(|value| value.trim().to_ascii_lowercase());
    let mut rows = Vec::new();
    let total_items = items.len();
    for (index, item) in items.iter().enumerate() {
        let item_type = item.type_name().to_string();
        if let Some(wanted) = &wanted_type
            && !item_type.eq_ignore_ascii_case(wanted)
        {
            continue;
        }
        let name = item.name().to_string();
        if let Some(wanted) = &wanted_name
            && !name.to_ascii_lowercase().contains(wanted)
        {
            continue;
        }
        let script_handlers = handlers_for(&declared, &name);
        let has_handler = !script_handlers.is_empty();
        if query.without_handlers && has_handler {
            continue;
        }
        if query.with_handlers && !has_handler {
            continue;
        }
        rows.push(GameItemRow {
            index,
            name,
            item_type,
            visible: item.is_visible(),
            locked: item.is_locked(),
            layer: item
                .editor_layer_name()
                .as_deref()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .or_else(|| item.editor_layer().map(|layer| layer.to_string())),
            part_group: item.part_group_name().map(str::to_string),
            physics_material: item.physics_material().map(str::to_string),
            images: item
                .images()
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            materials: item
                .materials()
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            script_handlers,
            has_script_handler: has_handler,
        });
    }
    let matched_items = rows.len();
    let page: Vec<GameItemRow> = rows
        .into_iter()
        .skip(query.offset)
        .take(query.limit)
        .collect();
    let returned_items = page.len();
    let next_offset =
        (query.offset + returned_items < matched_items).then_some(query.offset + returned_items);
    let items_without_handlers = items
        .iter()
        .filter(|item| handlers_for(&declared, item.name()).is_empty())
        .count();
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        table: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        table_sha256: change_plan::fingerprint(path)?.sha256,
        filters: Filters {
            item_type: wanted_type,
            name: query.name.clone(),
            without_handlers: query.without_handlers,
            with_handlers: query.with_handlers,
            offset: query.offset,
            limit: query.limit,
        },
        total_items,
        matched_items,
        returned_items,
        next_offset,
        items: page,
        script_handler_count: declared.len(),
        items_without_handlers,
        runtime_tested: false,
    })
}

struct Options {
    table: PathBuf,
    query: Query,
    json: Option<PathBuf>,
}

fn parse(args: Vec<OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut query = Query {
        limit: DEFAULT_LIMIT,
        ..Query::default()
    };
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
            "--json" => {
                let path = PathBuf::from(next("--json")?);
                if json.replace(path).is_some() {
                    anyhow::bail!("--json may be supplied once");
                }
            }
            "--type" => query.item_type = Some(next("--type")?),
            "--name" => query.name = Some(next("--name")?),
            "--without-handlers" => query.without_handlers = true,
            "--with-handlers" => query.with_handlers = true,
            "--offset" => query.offset = next("--offset")?.parse()?,
            "--limit" => query.limit = next("--limit")?.parse()?,
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                if table.replace(PathBuf::from(other)).is_some() {
                    anyhow::bail!("exactly one table path is accepted");
                }
            }
        }
    }
    validate_query(&query)?;
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        query,
        json,
    })
}

fn write_fresh(path: &Path, text: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create fresh JSON output {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

/// Entry point for `--list-game-items <table.vpx> [--json <fresh file>]
/// [--type <item type>] [--name <substring>] [--without-handlers]
/// [--with-handlers] [--offset N] [--limit N]`.
pub fn cli(args: Vec<OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_GAME_ITEMS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_GAME_ITEMS_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match list(&table, &options.query) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_GAME_ITEMS_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_GAME_ITEMS_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let document = format!("{text}\n");
    if let Some(path) = &options.json
        && let Err(error) = write_fresh(path, &document)
    {
        eprintln!("VPX_GAME_ITEMS_OUTPUT_ERROR: {error:#}");
        return 4;
    }
    print!("{document}");
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::GameItemEnum;

    fn fixture() -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("Items.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.set_script(
            "Option Explicit\r\nSub LeftFlipper_Hit()\r\nEnd Sub\r\nSub Sw1_Hit()\r\nEnd Sub\r\nSub Deep_Target_Hit()\r\nEnd Sub\r\n"
                .to_string(),
        );
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = "L1".to_string();
        table.add_game_item(GameItemEnum::Light(light));
        let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
        flipper.name = "LeftFlipper".to_string();
        table.add_game_item(GameItemEnum::Flipper(flipper));
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = "Sw1".to_string();
        table.add_game_item(GameItemEnum::Trigger(trigger));
        let mut deep = vpin::vpx::gameitem::trigger::Trigger::default();
        deep.name = "Deep_Target".to_string();
        table.add_game_item(GameItemEnum::Trigger(deep));
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    #[test]
    fn filters_and_handlers_are_reported() -> Result<()> {
        let path = fixture()?;
        let report = list(
            &path,
            &Query {
                limit: DEFAULT_LIMIT,
                ..Query::default()
            },
        )?;
        assert_eq!(report.total_items, 4);
        assert_eq!(report.matched_items, 4);
        let flipper = report
            .items
            .iter()
            .find(|row| row.name == "LeftFlipper")
            .expect("flipper");
        assert_eq!(flipper.script_handlers, vec!["LeftFlipper_Hit"]);
        assert!(flipper.has_script_handler);
        let deep = report
            .items
            .iter()
            .find(|row| row.name == "Deep_Target")
            .expect("underscored object");
        assert_eq!(deep.script_handlers, vec!["Deep_Target_Hit"]);
        let light = report
            .items
            .iter()
            .find(|row| row.name == "L1")
            .expect("light");
        assert!(!light.has_script_handler);

        let lights = list(
            &path,
            &Query {
                item_type: Some("Light".into()),
                limit: DEFAULT_LIMIT,
                ..Query::default()
            },
        )?;
        assert_eq!(lights.matched_items, 1);
        assert_eq!(lights.items[0].name, "L1");

        let without = list(
            &path,
            &Query {
                without_handlers: true,
                limit: DEFAULT_LIMIT,
                ..Query::default()
            },
        )?;
        assert_eq!(without.matched_items, 1);
        assert_eq!(without.items[0].name, "L1");
        assert_eq!(without.items_without_handlers, 1);

        let with = list(
            &path,
            &Query {
                with_handlers: true,
                limit: 2,
                ..Query::default()
            },
        )?;
        assert_eq!(with.matched_items, 3);
        assert_eq!(with.returned_items, 2);
        assert_eq!(with.next_offset, Some(2));
        Ok(())
    }
}
