//! Static stored-name relationships, not semantic VBScript or runtime validation.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};
use vpin::vpx::{self, gamedata::GameData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Image,
    Material,
    PhysicsMaterial,
    PartGroup,
    GameItem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Unique,
    Ambiguous,
    NotFoundInCatalog,
    CatalogUnavailable,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReferenceQuery {
    pub target_kind: Option<Kind>,
    /// Exact target name, ASCII case-insensitive.
    pub target_name: Option<String>,
    /// Exact source object name, ASCII case-insensitive.
    pub source_name: Option<String>,
    pub resolution: Option<Resolution>,
    /// Zero-based edge index in the unfiltered static graph.
    pub start_index: Option<usize>,
    /// 1–100 matching edges (default 50).
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Edge {
    pub index: usize,
    pub source_kind: String,
    /// Source index within its own catalog; null for table-level settings.
    pub source_index: Option<usize>,
    pub source_name: String,
    pub relation: String,
    pub target_kind: Kind,
    pub target_name: String,
    pub resolution: Resolution,
    /// Null when no target catalog is available.
    pub candidate_count: Option<usize>,
    /// Source/target display names were shortened, but matching used full names.
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ReferencePage {
    pub schema_version: u32,
    pub total_edges: usize,
    pub matching_edges: usize,
    pub edges: Vec<Edge>,
    pub next_index: Option<usize>,
}

#[derive(Default)]
struct Names {
    counts: HashMap<String, usize>,
}

impl Names {
    fn add(&mut self, name: &str) {
        if !name.is_empty() {
            *self.counts.entry(name.to_ascii_lowercase()).or_default() += 1;
        }
    }

    fn count(&self, name: &str) -> usize {
        self.counts.get(&name.to_ascii_lowercase()).copied().unwrap_or(0)
    }
}

#[derive(Default)]
struct Catalogs {
    images: Names,
    materials: Names,
    physics: Option<Names>,
    groups: Names,
    items: Names,
}

impl Catalogs {
    fn material_names(&mut self, data: &GameData) {
        if let Some(modern) = &data.materials {
            let mut physics = Names::default();
            for m in modern {
                self.materials.add(&m.name);
                physics.add(&m.name);
            }
            self.physics = Some(physics);
        } else {
            for m in &data.materials_old { self.materials.add(&m.name); }
            self.physics = data.materials_physics_old.as_ref().map(|all| {
                let mut names = Names::default();
                for m in all { names.add(&m.name); }
                names
            });
        }
    }

    fn resolve(&self, kind: Kind, name: &str) -> (Resolution, Option<usize>) {
        let catalog = match kind {
            Kind::Image => Some(&self.images),
            Kind::Material => Some(&self.materials),
            Kind::PhysicsMaterial => self.physics.as_ref(),
            Kind::PartGroup => Some(&self.groups),
            Kind::GameItem => Some(&self.items),
        };
        match catalog.map(|names| names.count(name)) {
            None => (Resolution::CatalogUnavailable, None),
            Some(0) => (Resolution::NotFoundInCatalog, Some(0)),
            Some(1) => (Resolution::Unique, Some(1)),
            Some(n) => (Resolution::Ambiguous, Some(n)),
        }
    }
}

fn bounded(name: &str, truncated: &mut bool) -> String {
    let mut end = name.len().min(256);
    while !name.is_char_boundary(end) { end -= 1; }
    *truncated |= end < name.len();
    name[..end].to_owned()
}

fn validate(q: &ReferenceQuery) -> Result<()> {
    if !(1..=100).contains(&q.limit.unwrap_or(50)) {
        bail!("limit must be 1–100");
    }
    for name in [&q.target_name, &q.source_name].into_iter().flatten() {
        if name.trim().is_empty() || name.len() > 256 || name.contains(['\r', '\n']) {
            bail!("Name filters must contain 1–256 bytes on a single line");
        }
    }
    Ok(())
}

struct Collector<'a> {
    q: &'a ReferenceQuery,
    catalogs: &'a Catalogs,
    result: ReferencePage,
}

impl<'a> Collector<'a> {
    fn new(q: &'a ReferenceQuery, catalogs: &'a Catalogs) -> Self {
        Self { q, catalogs, result: ReferencePage { schema_version: 1, total_edges: 0,
            matching_edges: 0, edges: Vec::new(), next_index: None } }
    }

    fn edge(&mut self, source_kind: &str, source_index: Option<usize>, source_name: &str,
            relation: &str, kind: Kind, target: &str) {
        if target.is_empty() { return; }
        let index = self.result.total_edges;
        self.result.total_edges += 1;
        let (resolution, candidate_count) = self.catalogs.resolve(kind, target);
        if self.q.target_kind.is_some_and(|k| k != kind)
            || self.q.target_name.as_ref().is_some_and(|s| !s.eq_ignore_ascii_case(target))
            || self.q.source_name.as_ref().is_some_and(|s| !s.eq_ignore_ascii_case(source_name))
            || self.q.resolution.is_some_and(|r| r != resolution) { return; }
        self.result.matching_edges += 1;
        if index < self.q.start_index.unwrap_or(0) { return; }
        if self.result.edges.len() >= self.q.limit.unwrap_or(50) {
            if self.result.next_index.is_none() { self.result.next_index = Some(index); }
            return;
        }
        let mut truncated = false;
        self.result.edges.push(Edge { index, source_kind: source_kind.into(), source_index,
            source_name: bounded(source_name, &mut truncated), relation: relation.into(),
            target_kind: kind, target_name: bounded(target, &mut truncated), resolution,
            candidate_count, truncated });
    }
}

pub fn graph(path: &Path, q: &ReferenceQuery) -> Result<ReferencePage> {
    validate(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let data = file.read_gamedata()?;
    let mut catalogs = Catalogs::default();
    catalogs.material_names(&data);
    // Drop the media payload vector before parsing other streams.
    for image in file.read_images()? { catalogs.images.add(&image.name); }
    let items = file.read_gameitems()?;
    for item in &items {
        catalogs.items.add(item.name());
        if item.type_name() == "PartGroup" { catalogs.groups.add(item.name()); }
    }
    let collections = file.read_collections()?;
    let mut c = Collector::new(q, &catalogs);
    // Explicit table references; no inferred defaults or runtime dependencies.
    c.edge("table", None, &data.name, "playfield_image", Kind::Image, &data.image);
    c.edge("table", None, &data.name, "playfield_material", Kind::Material, &data.playfield_material);
    c.edge("table", None, &data.name, "ball_image", Kind::Image, &data.ball_image);
    c.edge("table", None, &data.name, "ball_image_front", Kind::Image, &data.ball_image_front);
    for (index, item) in items.iter().enumerate() {
        let name = item.name();
        for image in item.images() { c.edge("game_item", Some(index), name, "image", Kind::Image, image); }
        for material in item.materials() { c.edge("game_item", Some(index), name, "material", Kind::Material, material); }
        if let Some(material) = item.physics_material() {
            c.edge("game_item", Some(index), name, "physics_material", Kind::PhysicsMaterial, material);
        }
        if let Some(group) = item.part_group_name() {
            c.edge("game_item", Some(index), name, "part_group", Kind::PartGroup, group);
        }
    }
    for (index, collection) in collections.iter().enumerate() {
        for name in &collection.items {
            c.edge("collection", Some(index), &collection.name, "member", Kind::GameItem, name);
        }
    }
    Ok(c.result)
}

pub fn reverse(path: &Path, q: &ReferenceQuery) -> Result<ReferencePage> {
    if q.target_name.is_none() { bail!("target_name is required for reverse reference lookup"); }
    graph(path, q)
}

pub fn missing(path: &Path, mut q: ReferenceQuery) -> Result<ReferencePage> {
    if q.resolution.is_some_and(|r| r != Resolution::NotFoundInCatalog) {
        bail!("Missing reference lookup only supports not_found_in_catalog");
    }
    q.resolution = Some(Resolution::NotFoundInCatalog);
    graph(path, &q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{gameitem::{GameItemEnum, flipper::Flipper}, collection::Collection};

    #[test]
    fn distinguishes_duplicate_missing_and_unavailable_catalogs() {
        let mut catalogs = Catalogs::default();
        catalogs.images.add("Texture");
        catalogs.images.add("TEXTURE");
        catalogs.materials.add("Rubber");
        assert_eq!(catalogs.resolve(Kind::Image, "texture"), (Resolution::Ambiguous, Some(2)));
        assert_eq!(catalogs.resolve(Kind::Material, "rubber"), (Resolution::Unique, Some(1)));
        assert_eq!(catalogs.resolve(Kind::Image, "missing"), (Resolution::NotFoundInCatalog, Some(0)));
        assert_eq!(catalogs.resolve(Kind::PhysicsMaterial, "Rubber"), (Resolution::CatalogUnavailable, None));
    }

    #[test]
    fn filters_paginate_and_count_all_matches() {
        let catalogs = Catalogs::default();
        let q = ReferenceQuery { target_name: Some("texture".into()), limit: Some(1), ..Default::default() };
        let mut c = Collector::new(&q, &catalogs);
        c.edge("game_item", Some(0), "Left", "image", Kind::Image, "Texture");
        c.edge("game_item", Some(1), "Middle", "image", Kind::Image, "Different");
        c.edge("game_item", Some(2), "Right", "image", Kind::Image, "TEXTURE");
        assert_eq!(c.result.total_edges, 3);
        assert_eq!(c.result.matching_edges, 2);
        assert_eq!(c.result.edges[0].index, 0);
        assert_eq!(c.result.next_index, Some(2));
    }

    #[test]
    fn generated_fixture_detects_dangling_reference_and_preserves_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("references.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.add_game_item(GameItemEnum::Flipper(Flipper {
            name: "Left".into(), image: Some("MissingTexture".into()), ..Default::default()
        }));
        table.collections.push(Collection {
            name: "Flippers".into(), items: vec!["Left".into(), "Absent".into()],
            fire_events: true, stop_single_events: false, group_elements: true,
        });
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        let q = ReferenceQuery { target_kind: Some(Kind::Image), target_name: Some("missingtexture".into()), ..Default::default() };
        let p = reverse(&path, &q)?;
        assert_eq!(p.matching_edges, 1);
        assert_eq!(p.edges[0].resolution, Resolution::NotFoundInCatalog);
        let q = ReferenceQuery { target_kind: Some(Kind::GameItem), ..Default::default() };
        let p = missing(&path, q)?;
        assert_eq!(p.matching_edges, 1);
        assert_eq!(p.edges[0].target_name, "Absent");
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }
}
