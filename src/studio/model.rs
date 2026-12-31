//! Serializable data contracts for studio workspaces and proposals.
//!
//! Filesystem loading, version checks, typed device validation, and digest
//! calculation belong to the workspace loader rather than these data types.

use std::collections::BTreeMap;

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, MapAccess, Visitor},
};
use serde_json::Value;

/// Versioned paths and local run root for one studio workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudioManifest {
    pub schema_version: u32,
    /// Root-relative path to a machine design JSON document.
    pub layout: String,
    /// Component ID to root-relative component JSON path.
    #[serde(deserialize_with = "unique_paths")]
    pub components: BTreeMap<String, String>,
    /// Asset ID to root-relative asset path.
    #[serde(deserialize_with = "unique_paths")]
    pub assets: BTreeMap<String, String>,
    /// Scenario ID to root-relative scenario JSON path.
    #[serde(deserialize_with = "unique_paths")]
    pub scenarios: BTreeMap<String, String>,
    /// Root-relative directory for local staging and published revisions.
    pub run_root: String,
}

fn unique_paths<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Paths;

    impl<'de> Visitor<'de> for Paths {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object with unique IDs and relative paths")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut paths = BTreeMap::new();
            while let Some((id, path)) = map.next_entry::<String, String>()? {
                if paths.insert(id.clone(), path).is_some() {
                    return Err(A::Error::custom(format!("duplicate Studio input ID {id}")));
                }
            }
            Ok(paths)
        }
    }

    deserializer.deserialize_map(Paths)
}

/// One component's ownership, read dependencies, and device declarations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub schema_version: u32,
    pub owns: Vec<String>,
    pub reads: Vec<String>,
    /// Loader validates each value against the supported typed device schema.
    pub devices: Vec<Value>,
}

/// A fully resolved, immutable workspace view at one revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub manifest: StudioManifest,
    pub layout: Value,
    pub components: BTreeMap<String, Component>,
    /// Keys are `layout`, `component:<id>`, `asset:<id>`, or `scenario:<id>`.
    pub input_digests: BTreeMap<String, String>,
    pub revision: String,
}

/// A bounded specialist change request against a specific snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub schema_version: u32,
    pub task_id: String,
    pub attempt: u32,
    pub owner: String,
    pub base_revision: String,
    /// Dependency keys match [`Snapshot::input_digests`].
    pub read_dependencies: BTreeMap<String, String>,
    pub owned_ids: Vec<String>,
    pub changes: Vec<Value>,
    pub asset_digests: BTreeMap<String, String>,
    pub checks: Vec<String>,
    pub assumptions: Vec<String>,
}
