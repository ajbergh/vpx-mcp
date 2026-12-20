//! Static stored-name relationships, not semantic VBScript or runtime validation.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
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

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MissingReferenceGroup {
    pub source_kind: String,
    pub relation: String,
    pub count: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MissingReferenceSummary {
    pub matching_edges: usize,
    pub groups: Vec<MissingReferenceGroup>,
    pub groups_truncated: bool,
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
        self.counts
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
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
            for m in &data.materials_old {
                self.materials.add(&m.name);
            }
            self.physics = data.materials_physics_old.as_ref().map(|all| {
                let mut names = Names::default();
                for m in all {
                    names.add(&m.name);
                }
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
    while !name.is_char_boundary(end) {
        end -= 1;
    }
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
        Self {
            q,
            catalogs,
            result: ReferencePage {
                schema_version: 1,
                total_edges: 0,
                matching_edges: 0,
                edges: Vec::new(),
                next_index: None,
            },
        }
    }

    fn edge(
        &mut self,
        source_kind: &str,
        source_index: Option<usize>,
        source_name: &str,
        relation: &str,
        kind: Kind,
        target: &str,
    ) {
        if target.is_empty() {
            return;
        }
        let index = self.result.total_edges;
        self.result.total_edges += 1;
        let (resolution, candidate_count) = self.catalogs.resolve(kind, target);
        if self.q.target_kind.is_some_and(|k| k != kind)
            || self
                .q
                .target_name
                .as_ref()
                .is_some_and(|s| !s.eq_ignore_ascii_case(target))
            || self
                .q
                .source_name
                .as_ref()
                .is_some_and(|s| !s.eq_ignore_ascii_case(source_name))
            || self.q.resolution.is_some_and(|r| r != resolution)
        {
            return;
        }
        self.result.matching_edges += 1;
        if index < self.q.start_index.unwrap_or(0) {
            return;
        }
        if self.result.edges.len() >= self.q.limit.unwrap_or(50) {
            if self.result.next_index.is_none() {
                self.result.next_index = Some(index);
            }
            return;
        }
        let mut truncated = false;
        self.result.edges.push(Edge {
            index,
            source_kind: source_kind.into(),
            source_index,
            source_name: bounded(source_name, &mut truncated),
            relation: relation.into(),
            target_kind: kind,
            target_name: bounded(target, &mut truncated),
            resolution,
            candidate_count,
            truncated,
        });
    }
}

pub fn graph(path: &Path, q: &ReferenceQuery) -> Result<ReferencePage> {
    validate(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let data = file.read_gamedata()?;
    let mut catalogs = Catalogs::default();
    catalogs.material_names(&data);
    // Drop the media payload vector before parsing other streams.
    for image in file.read_images()? {
        catalogs.images.add(&image.name);
    }
    let items = file.read_gameitems()?;
    for item in &items {
        catalogs.items.add(item.name());
        if item.type_name() == "PartGroup" {
            catalogs.groups.add(item.name());
        }
    }
    let collections = file.read_collections()?;
    let mut c = Collector::new(q, &catalogs);
    visit_stored(&data, &items, &collections, |sk, si, sn, r, k, t| {
        c.edge(sk, si, sn, r, k, t)
    });
    Ok(c.result)
}

/// Explicit named surface fields exposed by the pinned VPin item types.
/// These are stored relationships, not a runtime surface resolver.
pub(crate) fn surface(item: &vpx::gameitem::GameItemEnum) -> Option<&str> {
    use vpx::gameitem::GameItemEnum as I;
    let value = match item {
        I::Bumper(v) => &v.surface,
        I::Decal(v) => &v.surface,
        I::Flipper(v) => &v.surface,
        I::Gate(v) => &v.surface,
        I::Kicker(v) => &v.surface,
        I::Light(v) => &v.surface,
        I::Plunger(v) => &v.surface,
        I::Spinner(v) => &v.surface,
        I::Trigger(v) => &v.surface,
        _ => return None,
    };
    (!value.is_empty()).then_some(value.as_str())
}

fn visit_stored(
    data: &GameData,
    items: &[vpx::gameitem::GameItemEnum],
    collections: &[vpx::collection::Collection],
    mut emit: impl FnMut(&str, Option<usize>, &str, &str, Kind, &str),
) {
    // Explicit table references; no inferred defaults or runtime dependencies.
    emit(
        "table",
        None,
        &data.name,
        "playfield_image",
        Kind::Image,
        &data.image,
    );
    emit(
        "table",
        None,
        &data.name,
        "playfield_material",
        Kind::Material,
        &data.playfield_material,
    );
    emit(
        "table",
        None,
        &data.name,
        "ball_image",
        Kind::Image,
        &data.ball_image,
    );
    emit(
        "table",
        None,
        &data.name,
        "ball_image_front",
        Kind::Image,
        &data.ball_image_front,
    );
    emit(
        "table",
        None,
        &data.name,
        "backglass_desktop_image",
        Kind::Image,
        &data.backglass_image_full_desktop,
    );
    emit(
        "table",
        None,
        &data.name,
        "backglass_fullscreen_image",
        Kind::Image,
        &data.backglass_image_full_fullscreen,
    );
    emit(
        "table",
        None,
        &data.name,
        "backglass_single_screen_image",
        Kind::Image,
        data.backglass_image_full_single_screen
            .as_deref()
            .unwrap_or(""),
    );
    emit(
        "table",
        None,
        &data.name,
        "color_grade_image",
        Kind::Image,
        &data.image_color_grade,
    );
    emit(
        "table",
        None,
        &data.name,
        "environment_image",
        Kind::Image,
        data.env_image.as_deref().unwrap_or(""),
    );
    emit(
        "table",
        None,
        &data.name,
        "screen_shot",
        Kind::Image,
        &data.screen_shot,
    );
    for (index, item) in items.iter().enumerate() {
        let name = item.name();
        if let Some(surface) = surface(item) {
            emit(
                "game_item",
                Some(index),
                name,
                "surface",
                Kind::GameItem,
                surface,
            );
        }
        for image in item.images() {
            emit("game_item", Some(index), name, "image", Kind::Image, image);
        }
        for material in item.materials() {
            emit(
                "game_item",
                Some(index),
                name,
                "material",
                Kind::Material,
                material,
            );
        }
        if let Some(material) = item.physics_material() {
            emit(
                "game_item",
                Some(index),
                name,
                "physics_material",
                Kind::PhysicsMaterial,
                material,
            );
        }
        if let Some(group) = item.part_group_name() {
            emit(
                "game_item",
                Some(index),
                name,
                "part_group",
                Kind::PartGroup,
                group,
            );
        }
    }
    for (index, collection) in collections.iter().enumerate() {
        for name in &collection.items {
            emit(
                "collection",
                Some(index),
                &collection.name,
                "member",
                Kind::GameItem,
                name,
            );
        }
    }
}

pub fn reverse(path: &Path, q: &ReferenceQuery) -> Result<ReferencePage> {
    if q.target_name.is_none() {
        bail!("target_name is required for reverse reference lookup");
    }
    graph(path, q)
}

pub fn missing(path: &Path, mut q: ReferenceQuery) -> Result<ReferencePage> {
    if q.resolution
        .is_some_and(|r| r != Resolution::NotFoundInCatalog)
    {
        bail!("Missing reference lookup only supports not_found_in_catalog");
    }
    q.resolution = Some(Resolution::NotFoundInCatalog);
    graph(path, &q)
}

pub fn missing_summary(path: &Path, target_kind: Kind) -> Result<MissingReferenceSummary> {
    const MAX_GROUPS: usize = 100;

    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let data = file.read_gamedata()?;
    let mut catalogs = Catalogs::default();
    catalogs.material_names(&data);
    for image in file.read_images()? {
        catalogs.images.add(&image.name);
    }
    let items = file.read_gameitems()?;
    for item in &items {
        catalogs.items.add(item.name());
        if item.type_name() == "PartGroup" {
            catalogs.groups.add(item.name());
        }
    }
    let collections = file.read_collections()?;
    let mut counts = BTreeMap::<(String, String), usize>::new();
    let mut matching_edges = 0usize;
    visit_stored(
        &data,
        &items,
        &collections,
        |source_kind, _, _, relation, kind, target| {
            if !target.is_empty()
                && kind == target_kind
                && catalogs.resolve(kind, target).0 == Resolution::NotFoundInCatalog
            {
                matching_edges += 1;
                *counts
                    .entry((source_kind.to_owned(), relation.to_owned()))
                    .or_default() += 1;
            }
        },
    );

    let groups_truncated = counts.len() > MAX_GROUPS;
    let groups = counts
        .into_iter()
        .take(MAX_GROUPS)
        .map(|((source_kind, relation), count)| MissingReferenceGroup {
            source_kind,
            relation,
            count,
        })
        .collect();
    Ok(MissingReferenceSummary {
        matching_edges,
        groups,
        groups_truncated,
    })
}

// Unified graph keeps the existing static tool's response contract intact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnifiedKind {
    Image,
    Material,
    PhysicsMaterial,
    PartGroup,
    GameItem,
    Sound,
    /// Table, collection or game item candidate (see matched_owner_kind).
    ScriptOwner,
    ExternalComponent,
    ExternalFile,
    DofEvent,
}

impl From<Kind> for UnifiedKind {
    fn from(k: Kind) -> Self {
        match k {
            Kind::Image => Self::Image,
            Kind::Material => Self::Material,
            Kind::PhysicsMaterial => Self::PhysicsMaterial,
            Kind::PartGroup => Self::PartGroup,
            Kind::GameItem => Self::GameItem,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Stored,
    Lexical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnifiedResolution {
    Unique,
    Ambiguous,
    NotFoundInCatalog,
    CatalogUnavailable,
    ExternalNotChecked,
}

impl From<Resolution> for UnifiedResolution {
    fn from(r: Resolution) -> Self {
        match r {
            Resolution::Unique => Self::Unique,
            Resolution::Ambiguous => Self::Ambiguous,
            Resolution::NotFoundInCatalog => Self::NotFoundInCatalog,
            Resolution::CatalogUnavailable => Self::CatalogUnavailable,
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnifiedQuery {
    pub target_kind: Option<UnifiedKind>,
    pub target_name: Option<String>,
    pub source_name: Option<String>,
    /// Exact name on either end of an edge; useful for one-hop impact review.
    pub related_name: Option<String>,
    pub evidence: Option<Evidence>,
    pub resolution: Option<UnifiedResolution>,
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UnifiedEdge {
    pub index: usize,
    pub evidence: Evidence,
    pub source_kind: String,
    pub source_index: Option<usize>,
    pub source_name: String,
    pub source_line: Option<usize>,
    pub relation: String,
    /// Event suffix, member name or recognized API category, when applicable.
    pub detail: Option<String>,
    pub target_kind: UnifiedKind,
    pub target_name: String,
    pub resolution: UnifiedResolution,
    pub candidate_count: Option<usize>,
    pub matched_owner_kind: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct UnifiedPage {
    pub schema_version: u32,
    pub analysis_mode: String,
    pub total_edges: usize,
    pub stored_edges: usize,
    pub lexical_edges: usize,
    pub unique_resolutions: usize,
    pub ambiguous_resolutions: usize,
    pub not_found_resolutions: usize,
    pub catalog_unavailable_resolutions: usize,
    pub external_not_checked: usize,
    /// Recognized API candidates omitted because the argument was dynamic,
    /// unsupported or not a simple literal of the expected kind.
    pub omitted_api_candidates: usize,
    pub matching_edges: usize,
    pub edges: Vec<UnifiedEdge>,
    pub next_index: Option<usize>,
}

struct UnifiedCollector<'a> {
    q: &'a UnifiedQuery,
    page: UnifiedPage,
}

impl<'a> UnifiedCollector<'a> {
    fn new(q: &'a UnifiedQuery) -> Self {
        Self {
            q,
            page: UnifiedPage {
                schema_version: 1,
                analysis_mode: "stored_and_lexical_candidates".into(),
                total_edges: 0,
                stored_edges: 0,
                lexical_edges: 0,
                unique_resolutions: 0,
                ambiguous_resolutions: 0,
                not_found_resolutions: 0,
                catalog_unavailable_resolutions: 0,
                external_not_checked: 0,
                omitted_api_candidates: 0,
                matching_edges: 0,
                edges: Vec::new(),
                next_index: None,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn edge(
        &mut self,
        evidence: Evidence,
        source_kind: &str,
        source_index: Option<usize>,
        source_name: &str,
        source_line: Option<usize>,
        relation: &str,
        detail: Option<&str>,
        target_kind: UnifiedKind,
        target: &str,
        resolution: UnifiedResolution,
        count: Option<usize>,
        owner_kind: Option<&str>,
    ) {
        if target.is_empty() {
            return;
        }
        let index = self.page.total_edges;
        self.page.total_edges += 1;
        match evidence {
            Evidence::Stored => self.page.stored_edges += 1,
            Evidence::Lexical => self.page.lexical_edges += 1,
        }
        match resolution {
            UnifiedResolution::Unique => self.page.unique_resolutions += 1,
            UnifiedResolution::Ambiguous => self.page.ambiguous_resolutions += 1,
            UnifiedResolution::NotFoundInCatalog => self.page.not_found_resolutions += 1,
            UnifiedResolution::CatalogUnavailable => self.page.catalog_unavailable_resolutions += 1,
            UnifiedResolution::ExternalNotChecked => self.page.external_not_checked += 1,
        }
        if self.q.target_kind.is_some_and(|k| k != target_kind)
            || self.q.evidence.is_some_and(|e| e != evidence)
            || self.q.resolution.is_some_and(|r| r != resolution)
            || self
                .q
                .target_name
                .as_ref()
                .is_some_and(|s| !s.eq_ignore_ascii_case(target))
            || self
                .q
                .source_name
                .as_ref()
                .is_some_and(|s| !s.eq_ignore_ascii_case(source_name))
            || self.q.related_name.as_ref().is_some_and(|s| {
                !s.eq_ignore_ascii_case(source_name) && !s.eq_ignore_ascii_case(target)
            })
        {
            return;
        }
        self.page.matching_edges += 1;
        if index < self.q.start_index.unwrap_or(0) {
            return;
        }
        if self.page.edges.len() >= self.q.limit.unwrap_or(50) {
            if self.page.next_index.is_none() {
                self.page.next_index = Some(index);
            }
            return;
        }
        let mut truncated = false;
        self.page.edges.push(UnifiedEdge {
            index,
            evidence,
            source_kind: source_kind.into(),
            source_index,
            source_name: bounded(source_name, &mut truncated),
            source_line,
            relation: relation.into(),
            detail: detail.map(|s| bounded(s, &mut truncated)),
            target_kind,
            target_name: bounded(target, &mut truncated),
            resolution,
            candidate_count: count,
            matched_owner_kind: owner_kind.map(str::to_owned),
            truncated,
        });
    }
}

fn validate_unified(q: &UnifiedQuery) -> Result<()> {
    if !(1..=100).contains(&q.limit.unwrap_or(50)) {
        bail!("limit must be 1–100");
    }
    for name in [&q.target_name, &q.source_name, &q.related_name]
        .into_iter()
        .flatten()
    {
        if name.trim().is_empty() || name.len() > 256 || name.contains(['\r', '\n']) {
            bail!("Name filters must contain 1–256 bytes on a single line");
        }
    }
    Ok(())
}

fn count_resolution(n: usize) -> UnifiedResolution {
    match n {
        0 => UnifiedResolution::NotFoundInCatalog,
        1 => UnifiedResolution::Unique,
        _ => UnifiedResolution::Ambiguous,
    }
}

pub fn unified(path: &Path, q: &UnifiedQuery) -> Result<UnifiedPage> {
    validate_unified(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let data = file.read_gamedata()?;
    let mut catalogs = Catalogs::default();
    catalogs.material_names(&data);
    for image in file.read_images()? {
        catalogs.images.add(&image.name);
    }
    let mut sounds = Names::default();
    for sound in file.read_sounds()? {
        sounds.add(&sound.name);
    }
    let items = file.read_gameitems()?;
    for item in &items {
        catalogs.items.add(item.name());
        if item.type_name() == "PartGroup" {
            catalogs.groups.add(item.name());
        }
    }
    let collections = file.read_collections()?;
    let mut collection_names = Names::default();
    for collection in &collections {
        collection_names.add(&collection.name);
    }
    let owner = |name: &str| {
        let items = catalogs.items.count(name);
        let collections = collection_names.count(name);
        let table = usize::from(!data.name.is_empty() && data.name.eq_ignore_ascii_case(name));
        let count = items + collections + table;
        let kind = match (count, items, collections) {
            (1, 1, _) => Some("game_item"),
            (1, _, 1) => Some("collection"),
            (1, _, _) => Some("table"),
            _ => None,
        };
        (count, kind)
    };
    let mut c = UnifiedCollector::new(q);
    visit_stored(&data, &items, &collections, |sk, si, sn, r, k, t| {
        if t.is_empty() {
            return;
        }
        let (resolution, count) = catalogs.resolve(k, t);
        c.edge(
            Evidence::Stored,
            sk,
            si,
            sn,
            None,
            r,
            None,
            k.into(),
            t,
            resolution.into(),
            count,
            None,
        );
    });
    use crate::script_analysis::{Link, common_event_suffix, visit_links};
    visit_links(&data.code.string, |line, scope, link| {
        match link {
            Link::EventOwner {
                procedure,
                owner: name,
                event,
            } => {
                let (count, kind) = owner(name);
                if count == 0 && !common_event_suffix(event) {
                    return;
                }
                c.edge(
                    Evidence::Lexical,
                    "script_procedure",
                    None,
                    procedure,
                    Some(line),
                    "event_owner_candidate",
                    Some(event),
                    UnifiedKind::ScriptOwner,
                    name,
                    count_resolution(count),
                    Some(count),
                    kind,
                );
            }
            Link::MemberReceiver { receiver, member } => {
                let (count, kind) = owner(receiver);
                // Do not label ordinary variables or external COM receivers as missing table objects.
                if count == 0 {
                    return;
                }
                c.edge(
                    Evidence::Lexical,
                    "script_scope",
                    None,
                    scope,
                    Some(line),
                    "member_receiver_candidate",
                    Some(member),
                    UnifiedKind::ScriptOwner,
                    receiver,
                    count_resolution(count),
                    Some(count),
                    kind,
                );
            }
            Link::Api {
                api,
                category,
                literal,
                literal_kind,
            } => {
                let (kind, expected) = if api.eq_ignore_ascii_case("PlaySound")
                    || api.eq_ignore_ascii_case("StopSound")
                {
                    (UnifiedKind::Sound, "string")
                } else if api.eq_ignore_ascii_case("DOF") {
                    (UnifiedKind::DofEvent, "decimal_integer")
                } else if api.eq_ignore_ascii_case("CreateObject") {
                    (UnifiedKind::ExternalComponent, "string")
                } else if api.eq_ignore_ascii_case("PlayMusic")
                    || api.eq_ignore_ascii_case("GetTextFile")
                {
                    (UnifiedKind::ExternalFile, "string")
                } else {
                    c.page.omitted_api_candidates += 1;
                    return;
                };
                let Some(target) =
                    literal.filter(|s| !s.is_empty() && literal_kind == Some(expected))
                else {
                    c.page.omitted_api_candidates += 1;
                    return;
                };
                let (resolution, count) = if kind == UnifiedKind::Sound {
                    let n = sounds.count(target);
                    (count_resolution(n), Some(n))
                } else {
                    (UnifiedResolution::ExternalNotChecked, None)
                };
                c.edge(
                    Evidence::Lexical,
                    "script_scope",
                    None,
                    scope,
                    Some(line),
                    api,
                    Some(category),
                    kind,
                    target,
                    resolution,
                    count,
                    None,
                );
            }
        }
    })?;
    Ok(c.page)
}

pub fn script_references(path: &Path, mut q: UnifiedQuery) -> Result<UnifiedPage> {
    if q.target_name.is_none() {
        bail!("target_name is required for script reference lookup");
    }
    if q.evidence.is_some_and(|e| e != Evidence::Lexical) {
        bail!("Script reference lookup only supports lexical evidence");
    }
    q.evidence = Some(Evidence::Lexical);
    unified(path, &q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{
        collection::Collection,
        gameitem::{GameItemEnum, flipper::Flipper},
    };

    #[test]
    fn unified_links_are_filtered_paged_and_read_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("unified.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.add_game_item(GameItemEnum::Flipper(Flipper {
            name: "Left".into(),
            image: Some("Texture".into()),
            ..Default::default()
        }));
        table.set_script("Sub Left_Hit()\r\n Left.RotateToEnd\r\n ' Left.RotateToStart\r\n PlaySound \"Bell\": DOF 101, DOFPulse\r\n PlaySound soundName\r\n x = \"Left.RotateToStart\"\r\nEnd Sub\r\n".into());
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        let q = UnifiedQuery {
            related_name: Some("Left".into()),
            limit: Some(1),
            ..Default::default()
        };
        let first = unified(&path, &q)?;
        assert_eq!(first.total_edges, first.stored_edges + first.lexical_edges);
        assert!(first.matching_edges >= 3);
        assert_eq!(first.omitted_api_candidates, 1);
        assert_eq!(first.edges[0].evidence, Evidence::Stored);
        let q = UnifiedQuery {
            target_name: Some("left".into()),
            ..Default::default()
        };
        let p = script_references(&path, q)?;
        assert_eq!(p.matching_edges, 2);
        assert_eq!(p.edges[0].relation, "event_owner_candidate");
        assert_eq!(p.edges[1].detail.as_deref(), Some("RotateToEnd"));
        assert_eq!(p.edges[1].source_line, Some(2));
        assert_eq!(p.edges[0].candidate_count, Some(1));
        let q = UnifiedQuery {
            target_kind: Some(UnifiedKind::Sound),
            ..Default::default()
        };
        let p = unified(&path, &q)?;
        assert_eq!(p.matching_edges, 1);
        assert_eq!(p.edges[0].resolution, UnifiedResolution::NotFoundInCatalog);
        let q = UnifiedQuery {
            target_kind: Some(UnifiedKind::DofEvent),
            ..Default::default()
        };
        let p = unified(&path, &q)?;
        assert_eq!(p.edges[0].target_name, "101");
        assert_eq!(p.edges[0].resolution, UnifiedResolution::ExternalNotChecked);
        assert_eq!(p.external_not_checked, 1);
        assert!(p.not_found_resolutions > 0);
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }

    #[test]
    fn distinguishes_duplicate_missing_and_unavailable_catalogs() {
        let mut catalogs = Catalogs::default();
        catalogs.images.add("Texture");
        catalogs.images.add("TEXTURE");
        catalogs.materials.add("Rubber");
        assert_eq!(
            catalogs.resolve(Kind::Image, "texture"),
            (Resolution::Ambiguous, Some(2))
        );
        assert_eq!(
            catalogs.resolve(Kind::Material, "rubber"),
            (Resolution::Unique, Some(1))
        );
        assert_eq!(
            catalogs.resolve(Kind::Image, "missing"),
            (Resolution::NotFoundInCatalog, Some(0))
        );
        assert_eq!(
            catalogs.resolve(Kind::PhysicsMaterial, "Rubber"),
            (Resolution::CatalogUnavailable, None)
        );
    }

    #[test]
    fn filters_paginate_and_count_all_matches() {
        let catalogs = Catalogs::default();
        let q = ReferenceQuery {
            target_name: Some("texture".into()),
            limit: Some(1),
            ..Default::default()
        };
        let mut c = Collector::new(&q, &catalogs);
        c.edge(
            "game_item",
            Some(0),
            "Left",
            "image",
            Kind::Image,
            "Texture",
        );
        c.edge(
            "game_item",
            Some(1),
            "Middle",
            "image",
            Kind::Image,
            "Different",
        );
        c.edge(
            "game_item",
            Some(2),
            "Right",
            "image",
            Kind::Image,
            "TEXTURE",
        );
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
            name: "Left".into(),
            image: Some("MissingTexture".into()),
            ..Default::default()
        }));
        table.collections.push(Collection {
            name: "Flippers".into(),
            items: vec!["Left".into(), "Absent".into()],
            fire_events: true,
            stop_single_events: false,
            group_elements: true,
        });
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        let q = ReferenceQuery {
            target_kind: Some(Kind::Image),
            target_name: Some("missingtexture".into()),
            ..Default::default()
        };
        let p = reverse(&path, &q)?;
        assert_eq!(p.matching_edges, 1);
        assert_eq!(p.edges[0].resolution, Resolution::NotFoundInCatalog);
        let q = ReferenceQuery {
            target_kind: Some(Kind::GameItem),
            ..Default::default()
        };
        let p = missing(&path, q)?;
        assert_eq!(p.matching_edges, 1);
        assert_eq!(p.edges[0].target_name, "Absent");
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }
}
