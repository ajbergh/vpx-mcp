//! Versioned read-only catalogs. Indexes refer to file order, not stable IDs.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::{self, collection::Collection, gameitem::GameItemEnum};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemQuery {
    /// ASCII case-insensitive substring of the object name.
    pub name_contains: Option<String>,
    /// Exact type name, ignoring ASCII case (e.g. Flipper, Light).
    pub item_type: Option<String>,
    /// Exact image, material, physics material or part-group reference, ignoring ASCII case.
    pub reference: Option<String>,
    /// Zero-based source index; continue with next_index.
    pub start_index: Option<usize>,
    /// Maximum rows, 1–25 (default 20).
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    pub index: usize,
    pub name: String,
    pub item_type: String,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub editor_layer: Option<u32>,
    pub editor_layer_name: Option<String>,
    pub part_group: Option<String>,
    pub images: Vec<String>,
    pub materials: Vec<String>,
    pub physics_material: Option<String>,
    /// Some display strings or reference lists were shortened.
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ItemPage {
    pub schema_version: u32,
    pub total_items: usize,
    pub items: Vec<Item>,
    pub next_index: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ItemDetail {
    pub schema_version: u32,
    pub item: Item,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct CollectionInfo {
    pub index: usize,
    pub name: String,
    pub name_truncated: bool,
    pub member_count: usize,
    pub fire_events: bool,
    pub stop_single_events: bool,
    pub group_elements: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct CollectionPage {
    pub schema_version: u32,
    pub total_collections: usize,
    pub collections: Vec<CollectionInfo>,
    pub next_index: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Member {
    pub index: usize,
    pub name: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MemberPage {
    pub schema_version: u32,
    pub collection: CollectionInfo,
    pub members: Vec<Member>,
    pub next_index: Option<usize>,
}

fn bounded(s: &str, truncated: &mut bool) -> String {
    let mut end = s.len().min(256);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    *truncated |= end < s.len();
    s[..end].to_owned()
}

fn references(values: Vec<&str>, truncated: &mut bool) -> Vec<String> {
    *truncated |= values.len() > 16;
    values
        .into_iter()
        .take(16)
        .map(|s| bounded(s, truncated))
        .collect()
}

fn item_row(index: usize, item: &GameItemEnum) -> Item {
    let mut truncated = false;
    Item {
        index,
        name: bounded(item.name(), &mut truncated),
        item_type: item.type_name(),
        visible: item.is_visible(),
        locked: item.is_locked(),
        editor_layer: item.editor_layer(),
        editor_layer_name: item
            .editor_layer_name()
            .as_deref()
            .map(|s| bounded(s, &mut truncated)),
        part_group: item.part_group_name().map(|s| bounded(s, &mut truncated)),
        images: references(item.images(), &mut truncated),
        materials: references(item.materials(), &mut truncated),
        physics_material: item.physics_material().map(|s| bounded(s, &mut truncated)),
        truncated,
    }
}

fn validate_query(query: &ItemQuery) -> Result<()> {
    check_limit(query.limit.unwrap_or(20), 25)?;
    for q in [&query.name_contains, &query.item_type, &query.reference]
        .into_iter()
        .flatten()
    {
        if q.trim().is_empty() || q.len() > 256 || q.contains(['\r', '\n']) {
            bail!("Filters must contain 1–256 bytes on a single line");
        }
    }
    Ok(())
}

fn check_limit(limit: usize, max: usize) -> Result<()> {
    if !(1..=max).contains(&limit) {
        bail!("limit must be 1–{max}");
    }
    Ok(())
}

fn matches(item: &GameItemEnum, query: &ItemQuery) -> bool {
    if let Some(name) = &query.name_contains {
        if !item
            .name()
            .to_ascii_lowercase()
            .contains(name.to_ascii_lowercase().as_str())
        {
            return false;
        }
    }
    if let Some(kind) = &query.item_type {
        if !item.type_name().eq_ignore_ascii_case(kind) {
            return false;
        }
    }
    if let Some(reference) = &query.reference {
        if !item
            .images()
            .into_iter()
            .chain(item.materials())
            .chain(item.physics_material())
            .chain(item.part_group_name())
            .any(|s| s.eq_ignore_ascii_case(reference))
        {
            return false;
        }
    }
    true
}

fn item_page(items: &[GameItemEnum], query: &ItemQuery) -> Result<ItemPage> {
    validate_query(query)?;
    let mut rows = Vec::new();
    let mut next_index = None;
    for (index, item) in items
        .iter()
        .enumerate()
        .skip(query.start_index.unwrap_or(0))
    {
        if !matches(item, query) {
            continue;
        }
        if rows.len() == query.limit.unwrap_or(20) {
            next_index = Some(index);
            break;
        }
        rows.push(item_row(index, item));
    }
    Ok(ItemPage {
        schema_version: 1,
        total_items: items.len(),
        items: rows,
        next_index,
    })
}

pub fn find_items(path: &Path, query: &ItemQuery) -> Result<ItemPage> {
    validate_query(query)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    item_page(&file.read_gameitems()?, query)
}

pub fn get_item(path: &Path, index: usize) -> Result<ItemDetail> {
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let items = file.read_gameitems()?;
    let item = items.get(index).context("Game item index out of range")?;
    Ok(ItemDetail {
        schema_version: 1,
        item: item_row(index, item),
    })
}

fn collection_row(index: usize, c: &Collection) -> CollectionInfo {
    let mut name_truncated = false;
    let name = bounded(&c.name, &mut name_truncated);
    CollectionInfo {
        index,
        name,
        name_truncated,
        member_count: c.items.len(),
        fire_events: c.fire_events,
        stop_single_events: c.stop_single_events,
        group_elements: c.group_elements,
    }
}

pub fn collections(path: &Path, start: usize, limit: usize) -> Result<CollectionPage> {
    check_limit(limit, 100)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let all = file.read_collections()?;
    let rows: Vec<_> = all
        .iter()
        .enumerate()
        .skip(start)
        .take(limit)
        .map(|(i, c)| collection_row(i, c))
        .collect();
    let end = start.saturating_add(rows.len());
    Ok(CollectionPage {
        schema_version: 1,
        total_collections: all.len(),
        collections: rows,
        next_index: (end < all.len()).then_some(end),
    })
}

pub fn members(path: &Path, index: usize, start: usize, limit: usize) -> Result<MemberPage> {
    check_limit(limit, 100)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let all = file.read_collections()?;
    let c = all.get(index).context("Collection index out of range")?;
    Ok(member_page(index, c, start, limit))
}

fn member_page(index: usize, c: &Collection, start: usize, limit: usize) -> MemberPage {
    let members: Vec<_> = c
        .items
        .iter()
        .enumerate()
        .skip(start)
        .take(limit)
        .map(|(index, s)| {
            let mut truncated = false;
            let name = bounded(s, &mut truncated);
            Member {
                index,
                name,
                truncated,
            }
        })
        .collect();
    let end = start.saturating_add(members.len());
    MemberPage {
        schema_version: 1,
        collection: collection_row(index, c),
        members,
        next_index: (end < c.items.len()).then_some(end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::flipper::Flipper;

    fn flipper(name: &str, image: &str) -> GameItemEnum {
        GameItemEnum::Flipper(Flipper {
            name: name.into(),
            image: Some(image.into()),
            material: "Rubber".into(),
            ..Default::default()
        })
    }

    #[test]
    fn combined_filters_and_source_index_pagination() -> Result<()> {
        let items = vec![
            flipper("Left", "Texture"),
            flipper("Other", "Different"),
            flipper("Right", "texture"),
        ];
        let mut query = ItemQuery {
            item_type: Some("flipper".into()),
            reference: Some("TEXTURE".into()),
            limit: Some(1),
            ..Default::default()
        };
        let first = item_page(&items, &query)?;
        assert_eq!(first.total_items, 3);
        assert_eq!(first.items[0].index, 0);
        assert_eq!(first.next_index, Some(2));
        query.start_index = first.next_index;
        let second = item_page(&items, &query)?;
        assert_eq!(second.items[0].name, "Right");
        assert_eq!(second.items[0].images, ["texture"]);
        assert_eq!(second.next_index, None);
        query.name_contains = Some("missing".into());
        assert!(item_page(&items, &query)?.items.is_empty());
        query.limit = Some(26);
        assert!(item_page(&items, &query).is_err());
        Ok(())
    }

    #[test]
    fn collection_order_and_utf8_bounds() {
        let c = Collection {
            name: "Lights".into(),
            items: vec!["A".into(), "B".into(), "é".repeat(200)],
            fire_events: true,
            stop_single_events: false,
            group_elements: true,
        };
        let first = member_page(0, &c, 0, 2);
        assert_eq!(first.collection.member_count, 3);
        assert_eq!(first.next_index, Some(2));
        let last = member_page(0, &c, 2, 2);
        assert_eq!(last.members[0].index, 2);
        assert!(last.members[0].truncated);
        assert_eq!(last.members[0].name.len(), 256);
        assert_eq!(last.next_index, None);
    }

    #[test]
    fn reads_generated_vpx_without_mutation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catalog.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.add_game_item(flipper("TestFlipper", "Texture"));
        table.collections.push(Collection {
            name: "Flippers".into(),
            items: vec!["TestFlipper".into()],
            fire_events: true,
            stop_single_events: false,
            group_elements: true,
        });
        table.gamedata.collections_size = table.collections.len() as u32;
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        assert_eq!(
            find_items(&path, &ItemQuery::default())?.items[0].name,
            "TestFlipper"
        );
        assert_eq!(get_item(&path, 0)?.item.images, ["Texture"]);
        assert!(get_item(&path, 10).is_err());
        assert_eq!(collections(&path, 0, 10)?.collections[0].name, "Flippers");
        assert_eq!(members(&path, 0, 0, 10)?.members[0].name, "TestFlipper");
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }
}
