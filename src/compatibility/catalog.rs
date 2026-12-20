//! Only registered Rust observations may be described by the bundled data.
use super::*;
use crate::structured_audit::Severity;
const RULES: &str = include_str!("../../data/compatibility-detectors-v1.json");
pub(super) fn digest() -> String {
    sha(concat!(
        include_str!("../../data/compatibility-rules-v2.json"),
        include_str!("../../data/compatibility-detectors-v1.json")
    )
    .as_bytes())
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub schema_version: u32,
    #[serde(skip_deserializing)]
    pub catalog_sha256: String,
    pub rules: Vec<Rule>,
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub version: String,
    pub domain: String,
    pub kind: String,
    pub prerequisite: String,
    pub previous: Option<String>,
    pub behavior: String,
    pub action: String,
    pub source: String,
    pub severity: Severity,
}
impl Rule {
    pub(super) fn outcomes(&self) -> (&'static str, &'static str) {
        match self.id.as_str() {
            "wav-retrigger" => (
                "Each finite hit keeps its audible tail.",
                "An earlier hit cuts off on the next trigger.",
            ),
            "compressed-overlap" => (
                "Speech and music overlap only by design.",
                "Stacked voices obscure a cue or clip.",
            ),
            "dip-overwrite" | "dip-review" => (
                "Unexposed DIP bits survive a restart.",
                "An unrelated setting resets or changes.",
            ),
            "wall-crossing" => (
                "The wall face remains filled from the reference angle.",
                "A triangle disappears or the surface flickers.",
            ),
            "camera" => (
                "Framing stays consistent with the approved view.",
                "The view jumps, clips or ignores the requested property.",
            ),
            "pinup" | "videocap" => (
                "The intended display receives a correctly scaled image.",
                "Video is blank, cropped or routed to another display.",
            ),
            "saved-values" => (
                "The second launch restores the chosen value.",
                "The preference resets or loads another table's value.",
            ),
            "folder-script" | "community" => (
                "The script origin and hash match the approved deployment.",
                "A different variant or embedded version loads.",
            ),
            "key-conflict" => (
                "One press triggers one intended action.",
                "A second UI command fires or consumes the input.",
            ),
            "gate-clearance" => (
                "The ball clears each support in the intended direction.",
                "A support traps or deflects the ball unexpectedly.",
            ),
            "kicker-surface" => (
                "Slow entries capture the ball at the intended elevation.",
                "The ball clips through or misses the kicker.",
            ),
            "short-timer" | "missing-pulse-timer" | "missing-vpm-timer" => (
                "Callbacks and switches keep the intended cadence.",
                "Events arrive late, double-fire or stall.",
            ),
            "pinmame-roms" | "vpm-init" => (
                "The controller starts and reports the expected ROM state.",
                "Initialization stalls or ROM status is unavailable.",
            ),
            "element-typename" => (
                "Type-dependent branches select the expected elements.",
                "A generic Object value skips initialization.",
            ),
            "windows-com" | "nudge-include" => (
                "The integration or its documented fallback initializes.",
                "A missing class or include interrupts startup.",
            ),
            "vpw-flippers" | "vpw-collision" | "script-tuning" => (
                "Both flippers reproduce intended catches and rebounds.",
                "A catch ejects the ball or correction fires twice.",
            ),
            _ => match self.domain.as_str() {
                "physics" => (
                    "The trajectory matches the intended tuning.",
                    "Rebound, speed or clearance departs from the reference.",
                ),
                "audio" => (
                    "The sound follows the intended cabinet position.",
                    "A cue is silent, reversed or on the wrong speakers.",
                ),
                "rendering" => (
                    "The object matches the approved reference image.",
                    "The object is distorted or incorrectly lit.",
                ),
                _ => (
                    "The affected script path initializes as intended.",
                    "A parse error or ignored operation changes behavior.",
                ),
            },
        }
    }
    pub(super) fn rule_id(&self) -> &str {
        match self.id.as_str() {
            "wall-crossing" => "vpx-4634-wall-self-intersection",
            "wav-retrigger" => "vpx-4687-wav-retrigger",
            _ => &self.id,
        }
    }
}
fn ids() -> impl Iterator<Item = &'static str> {
    script::IDS
        .iter()
        .chain(binary::IDS)
        .copied()
        .chain(["community", "folder-script"])
}
pub(crate) fn registered(id: &str) -> bool {
    ids().any(|name| name == id)
}
pub(crate) fn catalog() -> Result<Catalog> {
    let mut data: Catalog = serde_json::from_str(RULES)?;
    let mut expected: BTreeSet<_> = ids().collect();
    ensure!(
        data.schema_version == 1 && expected.len() == ids().count(),
        "invalid detector registry"
    );
    for r in &data.rules {
        ensure!(
            expected.remove(r.id.as_str())
                && r.version == "1"
                && r.prerequisite
                    == match r.id.as_str() {
                        "community" => "snapshot",
                        "wav-retrigger"
                        | "compressed-overlap"
                        | "missing-pulse-timer"
                        | "missing-vpm-timer"
                        | "script-tuning" => "both",
                        id if binary::IDS.contains(&id) => "binary",
                        _ => "script",
                    }
                && matches!(
                    r.kind.as_str(),
                    "candidate"
                        | "audit"
                        | "setup"
                        | "historical"
                        | "opt_in_physics"
                        | "framework"
                        | "tuning"
                )
                && matches!(
                    r.domain.as_str(),
                    "scripts"
                        | "rendering"
                        | "controller"
                        | "physics"
                        | "audio"
                        | "timing"
                        | "storage"
                        | "input"
                        | "display"
                        | "plugins"
                )
                && !r.action.trim().is_empty()
                && !r.behavior.trim().is_empty()
                && (r
                    .source
                    .starts_with("https://github.com/vpinball/vpinball/")
                    || r.source.starts_with("https://github.com/rrzz/vpxcompat/")),
            "invalid detector rule {}",
            r.id
        );
    }
    ensure!(expected.is_empty(), "missing detector rules");
    data.catalog_sha256 = digest();
    Ok(data)
}

// The operator supplies both a manifest and a separately trusted pin. Rows
// reference only sibling files by digest, never paths supplied by a client.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    schema_version: u32,
    entries: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    original: String,
    replacement: String,
}
pub(super) struct Community {
    pin: String,
    entries: BTreeMap<String, String>,
    root: std::path::PathBuf,
}
impl Community {
    pub(super) fn load() -> Result<Self> {
        let path =
            std::path::PathBuf::from(std::env::var_os("VPX_COMMUNITY_INDEX").context("no index")?);
        script_sources::check_path(&path, false)?;
        let bytes = crate::project::read_regular(&path, 1 << 20)?;
        let pin = sha(&bytes);
        ensure!(
            pin == std::env::var("VPX_COMMUNITY_SHA256")?,
            "stale snapshot"
        );
        let index: Index = serde_json::from_slice(&bytes)?;
        ensure!(index.schema_version == 1, "unknown index version");
        let mut entries = BTreeMap::new();
        for e in index.entries {
            ensure!(
                [&e.original, &e.replacement].iter().all(|s| s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
                    && e.original != e.replacement
                    && entries.insert(e.original, e.replacement).is_none(),
                "invalid community mapping"
            );
        }
        Ok(Self {
            pin,
            entries,
            root: path.parent().context("index directory")?.into(),
        })
    }
    pub(super) fn check(&self, active: &str, out: &mut Output) {
        if let Some(hash) = self.entries.get(active) {
            let path = self.root.join(format!("{hash}.vbs"));
            if script_sources::check_path(&path, false).is_ok()
                && crate::project::read_regular(&path, 8 << 20)
                    .is_ok_and(|bytes| sha(&bytes) == *hash)
            {
                out.hit("community", "script", json!({"replacement_sha256":hash}));
            } else {
                out.incomplete("community", "replacement-unverified");
            }
        }
    }
    pub(super) fn pin(&self) -> &str {
        &self.pin
    }
}
