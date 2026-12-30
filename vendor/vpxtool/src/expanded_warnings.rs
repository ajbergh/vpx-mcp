// Modified by VPX MCP. See ../UPSTREAM.md.
//! Enriched diagnostics for expanded-tree JSON that `assemble` ignores.
//!
//! VPin's expanded reader warns through `log` when a JSON file holds a key the
//! typed reader does not use: `<path>: unknown key <key> is ignored`. That line
//! names neither the value nor how to fix it. The helpers here parse that
//! warning, look the offending value up in the source JSON, add a short fix
//! hint with allowed keys or a close suggestion, and are used by the CLI logger
//! wrapper so every expanded-read warning keeps a bounded one-line form.
use log::{Log, Metadata, Record};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// stderr warning prefix for an unknown key in an extracted-tree JSON file.
pub const WARNING_PREFIX: &str = "VPX_EXPANDED_JSON_WARNING";

/// The longest value preview kept in a warning line.
const MAX_VALUE_CHARS: usize = 160;
/// How many allowed keys are listed on one warning line.
const MAX_ALLOWED_KEYS_SHOWN: usize = 24;
/// Largest extracted-tree JSON file read for warning details. Larger files are
/// skipped instead of being loaded into memory just to add a value preview.
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;
/// Number of parsed JSON files kept in the process-wide cache.
const MAX_CACHED_JSON_FILES: usize = 16;

#[derive(Default)]
struct JsonCache {
    entries: HashMap<PathBuf, Arc<Value>>,
    order: VecDeque<PathBuf>,
}

static JSON_CACHE: OnceLock<Mutex<JsonCache>> = OnceLock::new();

fn json_cache() -> &'static Mutex<JsonCache> {
    JSON_CACHE.get_or_init(|| Mutex::new(JsonCache::default()))
}

fn cached_json(path: &Path) -> Option<Arc<Value>> {
    cached_json_with(json_cache(), path)
}

fn cached_json_with(cache: &Mutex<JsonCache>, path: &Path) -> Option<Arc<Value>> {
    let key = path.to_path_buf();
    {
        let cache = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(value) = cache.entries.get(&key) {
            return Some(value.clone());
        }
    }
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_JSON_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .ok()?
        .take(MAX_JSON_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_JSON_BYTES {
        return None;
    }
    let parsed = Arc::new(serde_json::from_slice::<Value>(&bytes).ok()?);
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !cache.entries.contains_key(&key) {
        while cache.entries.len() >= MAX_CACHED_JSON_FILES {
            let Some(oldest) = cache.order.pop_front() else {
                break;
            };
            cache.entries.remove(&oldest);
        }
        cache.order.push_back(key.clone());
    }
    cache.entries.insert(key, parsed.clone());
    Some(parsed)
}

/// Wraps the env_logger logger so vpin expanded-reader unknown-key warnings are
/// emitted with their value and a fix hint; every other record is unchanged.
pub struct WarningLogger {
    inner: env_logger::Logger,
}

impl WarningLogger {
    pub fn new(inner: env_logger::Logger) -> Self {
        Self { inner }
    }
}

impl Log for WarningLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.inner.enabled(metadata)
    }

    fn log(&self, record: &Record<'_>) {
        if record.level() == log::Level::Warn
            && record.target().starts_with("vpin::vpx::expanded")
            && let Some(line) = enrich_unknown_key_warning(&record.args().to_string())
        {
            // The CLI's logging already targets stderr; write directly so the
            // enriched line is not duplicated by the inner logger.
            let _ = io::Write::write_all(&mut io::stderr(), line.as_bytes());
            let _ = io::Write::write_all(&mut io::stderr(), b"\n");
            return;
        }
        self.inner.log(record);
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

/// Parses `"<path>: unknown key <key> is ignored"` into `(path, key)`.
pub fn parse_unknown_key_warning(message: &str) -> Option<(&str, &str)> {
    let rest = message.strip_suffix(" is ignored")?;
    let (path, key) = rest.rsplit_once(": unknown key ")?;
    if path.is_empty() || key.is_empty() {
        return None;
    }
    Some((path, key))
}

/// Turns a vpin unknown-key log line into a self-contained warning line, or
/// `None` when the message is not an unknown-key warning.
pub fn enrich_unknown_key_warning(message: &str) -> Option<String> {
    let (path, key) = parse_unknown_key_warning(message)?;
    Some(describe_unknown_key(Path::new(path), key))
}

/// Builds one bounded warning line for an unknown key in `path`.
pub fn describe_unknown_key(path: &Path, key: &str) -> String {
    let root = cached_json(path);
    let (value, parent, leaf) = match root.as_deref() {
        Some(root) => lookup_with_parent(root, key),
        None => (
            None,
            None,
            key.rsplit('.').next().unwrap_or(key).to_string(),
        ),
    };
    let (allowed, from_schema) = allowed_keys(path, &leaf, parent);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let mut line = format!(
        "{WARNING_PREFIX}: {}: unknown key `{}`",
        path.display(),
        key
    );
    if let Some(value) = value {
        line.push_str(&format!(" (value {})", preview_value(value)));
    }
    line.push_str(" is ignored by assemble");
    line.push_str("; fix: remove the key or rename it to an allowed field");
    if let Some(suggestion) = suggest_key(&leaf, &allowed) {
        line.push_str(&format!(" (did you mean `{suggestion}`?)"));
    }
    if !allowed.is_empty() {
        let total = allowed.len();
        let shown: Vec<&str> = allowed
            .iter()
            .take(MAX_ALLOWED_KEYS_SHOWN)
            .map(String::as_str)
            .collect();
        if from_schema {
            line.push_str(&format!(
                "; allowed keys for {file_name}: {}",
                shown.join(", ")
            ));
            if total > shown.len() {
                line.push_str(&format!(", ... ({total} allowed keys total)"));
            }
        } else {
            line.push_str(&format!(
                "; present sibling keys in {file_name} (schema unavailable, not a complete allowed-key list): {}",
                shown.join(", ")
            ));
            if total > shown.len() {
                line.push_str(&format!(", ... ({total} sibling keys total)"));
            }
        }
    } else {
        line.push_str(&format!(
            "; see the extracted JSON schema for {file_name} for the accepted keys"
        ));
    }
    line
}

fn preview_value(value: &Value) -> String {
    let rendered = match value {
        Value::String(text) => serde_json::to_string(text).unwrap_or_else(|_| text.clone()),
        other => serde_json::to_string(other).unwrap_or_else(|_| other.to_string()),
    };
    if rendered.chars().count() <= MAX_VALUE_CHARS {
        rendered
    } else {
        let mut shortened: String = rendered.chars().take(MAX_VALUE_CHARS).collect();
        shortened.push_str("...");
        shortened
    }
}

/// Finds a `Value` by vpin's dotted/indexed unknown-key path, returning the
/// value, its parent container and the leaf key or index text.
fn lookup_with_parent<'a>(
    root: &'a Value,
    path: &str,
) -> (Option<&'a Value>, Option<&'a Value>, String) {
    fn walk<'a>(
        value: &'a Value,
        path: &str,
    ) -> Option<(Option<&'a Value>, Option<&'a Value>, String)> {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    if path == key {
                        return Some((Some(child), Some(value), key.clone()));
                    }
                    if let Some(rest) = path.strip_prefix(key).and_then(|r| r.strip_prefix('.')) {
                        if let Some(found) = walk(child, rest) {
                            return Some(found);
                        }
                    }
                }
                None
            }
            Value::Array(items) => {
                let rest = path.strip_prefix('[')?;
                let end = rest.find(']')?;
                let index: usize = rest[..end].parse().ok()?;
                let after = &rest[end + 1..];
                let rest = after.strip_prefix('.').unwrap_or(after);
                let child = items.get(index)?;
                if rest.is_empty() {
                    return Some((Some(child), Some(value), format!("[{index}]")));
                }
                walk(child, rest)
            }
            _ => None,
        }
    }
    match walk(root, path) {
        Some((value, parent, leaf)) => (value, parent, leaf),
        None => (
            None,
            None,
            path.rsplit('.').next().unwrap_or(path).to_string(),
        ),
    }
}

fn allowed_keys(path: &Path, leaf: &str, parent: Option<&Value>) -> (Vec<String>, bool) {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let schema = schema_keys(&file_name);
    if !schema.is_empty() {
        return (schema, true);
    }
    let mut keys = BTreeSet::new();
    if let Some(parent) = parent
        && let Value::Object(map) = parent
    {
        for sibling in map.keys() {
            if sibling != leaf {
                keys.insert(sibling.clone());
            }
        }
    }
    (keys.into_iter().collect(), false)
}

fn schema_keys(file_name: &str) -> Vec<String> {
    match file_name {
        "gamedata.json" => {
            let mut keys = BTreeSet::new();
            let default_gamedata = vpin::vpx::gamedata::GameData::default();
            if let Value::Object(map) = vpin::vpx::gamedata::game_data_to_json(&default_gamedata) {
                keys.extend(map.keys().cloned());
            }
            // Fields the serializer omits when their optional value is `None`.
            for key in [
                "camera_layout_mode",
                "physic_profile",
                "plunger_normalize",
                "plunger_filter",
                "stereo_max_separation",
                "stereo_zero_parallax_displacement",
                "stereo_offset",
                "overwrite_global_stereo3d",
                "table_height",
                "table_adaptive_vsync",
                "use_reflection_for_balls",
                "brst",
                "use_trail_for_balls",
                "ball_trail_strength",
                "overwrite_global_day_night",
                "reflect_elements_on_playfield",
                "use_aal",
                "use_fxaa",
                "protection_data",
                "exposure",
                "is_10_8_0_beta1_to_beta4",
            ] {
                keys.insert(key.to_string());
            }
            keys.into_iter().collect()
        }
        "images.json" => [
            "name",
            "internal_name",
            "path",
            "width",
            "height",
            "link",
            "alpha_test_value",
            "is_opaque",
            "is_signed",
            "jpeg_name",
            "jpeg_internal_name",
            "jpeg_path",
            "name_dedup",
            "md5_hash",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        "sounds.json" => [
            "name",
            "path",
            "internal_name",
            "fade",
            "volume",
            "balance",
            "output_target",
            "name_dedup",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        "info.json" => {
            let value = vpin::vpx::tableinfo::info_to_json(
                &vpin::vpx::tableinfo::TableInfo::default(),
                &Vec::new(),
            );
            value
                .as_object()
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default()
        }
        "collections.json" => [
            "name",
            "items",
            "fire_events",
            "stop_single_events",
            "group_elements",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        "gameitems.json" => [
            "file_name",
            "is_locked",
            "editor_layer",
            "editor_layer_name",
            "editor_layer_visibility",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        _ => Vec::new(),
    }
}

fn suggest_key<'a>(leaf: &str, allowed: &'a [String]) -> Option<&'a str> {
    if leaf.is_empty() || allowed.is_empty() {
        return None;
    }
    let budget = (leaf.chars().count() / 3).max(3).min(12);
    allowed
        .iter()
        .filter(|candidate| candidate.as_str() != leaf)
        .map(|candidate| (edit_distance(leaf, candidate), candidate))
        .filter(|(distance, _)| *distance <= budget)
        .min_by_key(|(distance, candidate)| (*distance, candidate.as_str()))
        .map(|(_, candidate)| candidate.as_str())
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right_chars: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right_chars.len()).collect();
    let mut current = vec![0usize; right_chars.len() + 1];
    for (i, left_char) in left.chars().enumerate() {
        current[0] = i + 1;
        for (j, right_char) in right_chars.iter().enumerate() {
            let cost = usize::from(left_char != *right_char);
            current[j + 1] = (previous[j] + cost)
                .min(previous[j + 1] + 1)
                .min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right_chars.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch() -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "vpxtool-expanded-warnings-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_the_vpin_unknown_key_warning() {
        let parsed = parse_unknown_key_warning(
            "C:\\tables\\out\\gamedata.json: unknown key mystery_key is ignored",
        )
        .expect("parsed warning");
        assert_eq!(parsed.0, "C:\\tables\\out\\gamedata.json");
        assert_eq!(parsed.1, "mystery_key");
        assert!(parse_unknown_key_warning("some other warning").is_none());
    }

    #[test]
    fn unknown_keys_report_file_key_value_hint_and_allowed_keys() {
        let dir = scratch();
        let path = dir.join("gamedata.json");
        let mut file = fs::File::create(&path).unwrap();
        write!(
            file,
            r#"{{"left":0.0,"backglass_image_full_full_single_screen":"old.png"}}"#
        )
        .unwrap();
        let line = describe_unknown_key(&path, "backglass_image_full_full_single_screen");
        assert!(line.starts_with(WARNING_PREFIX), "{line}");
        assert!(line.contains("gamedata.json"), "{line}");
        assert!(
            line.contains("backglass_image_full_full_single_screen"),
            "{line}"
        );
        assert!(line.contains("old.png"), "{line}");
        assert!(line.contains("fix:"), "{line}");
        assert!(
            line.contains("did you mean `backglass_image_full_single_screen`"),
            "{line}"
        );
        assert!(line.contains("allowed keys for gamedata.json"), "{line}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn array_entry_unknown_key_uses_schema_keys_not_only_present_siblings() {
        let dir = scratch();
        let images = dir.join("images.json");
        fs::write(
            &images,
            r#"[{"name":"Playfield","path":"pf.png","legacy_path":"c:\\old\\pf.png"}]"#,
        )
        .unwrap();
        let line = describe_unknown_key(&images, "[0].legacy_path");
        assert!(line.contains("images.json"), "{line}");
        assert!(line.contains("[0].legacy_path"), "{line}");
        assert!(
            line.contains("c:\\\\old\\\\pf.png") || line.contains("c:\\old\\pf.png"),
            "{line}"
        );
        assert!(line.contains("fix:"), "{line}");
        assert!(line.contains("allowed keys for images.json"), "{line}");
        // Keys the entry did not contain are still offered from the schema.
        assert!(line.contains("md5_hash"), "{line}");
        assert!(line.contains("width"), "{line}");
        assert!(!line.contains("not a complete allowed-key list"), "{line}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unknown_file_fallback_labels_present_sibling_keys_clearly() {
        let dir = scratch();
        let item = dir.join("Light.json");
        fs::write(
            &item,
            r#"{"name":"Lamp","center":{"x":1.0,"y":2.0},"legacy_flag":true}"#,
        )
        .unwrap();
        let line = describe_unknown_key(&item, "legacy_flag");
        assert!(line.contains("Light.json"), "{line}");
        assert!(line.contains("legacy_flag"), "{line}");
        assert!(
            line.contains("present sibling keys in Light.json"),
            "{line}"
        );
        assert!(line.contains("not a complete allowed-key list"), "{line}");
        assert!(!line.contains("; allowed keys for Light.json"), "{line}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn repeated_warnings_reuse_cached_json_and_the_cache_is_bounded() {
        let dir = scratch();
        let cache = Mutex::new(JsonCache::default());
        let path = dir.join("repeated.json");
        fs::write(&path, r#"{"name":"Lamp","legacy_flag":true}"#).unwrap();
        let first = cached_json_with(&cache, &path).expect("first parse");
        fs::remove_file(&path).unwrap();
        let second = cached_json_with(&cache, &path).expect("cached parse");
        assert!(Arc::ptr_eq(&first, &second), "second lookup must use cache");

        for index in 0..MAX_CACHED_JSON_FILES + 4 {
            let file = dir.join(format!("entry-{index}.json"));
            fs::write(&file, b"{}").unwrap();
            assert!(cached_json_with(&cache, &file).is_some());
        }
        let cache = cache.lock().unwrap();
        assert!(
            cache.entries.len() <= MAX_CACHED_JSON_FILES,
            "cache grew to {} entries",
            cache.entries.len()
        );
        assert_eq!(cache.entries.len(), cache.order.len());
        drop(cache);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn large_json_file_is_skipped_without_losing_the_warning_hint() {
        let dir = scratch();
        let path = dir.join("gamedata.json");
        File::create(&path)
            .unwrap()
            .set_len(MAX_JSON_BYTES + 1)
            .unwrap();
        let cache = Mutex::new(JsonCache::default());
        assert!(cached_json_with(&cache, &path).is_none());
        assert!(cache.lock().unwrap().entries.is_empty());
        let first = describe_unknown_key(&path, "backglass_image_full_full_single_screen");
        let second = describe_unknown_key(&path, "backglass_image_full_full_single_screen");
        assert_eq!(first, second);
        assert!(first.contains("VPX_EXPANDED_JSON_WARNING"), "{first}");
        assert!(
            first.contains("backglass_image_full_full_single_screen"),
            "{first}"
        );
        assert!(first.contains("fix:"), "{first}");
        assert!(first.contains("allowed keys for gamedata.json"), "{first}");
        assert!(!first.contains("(value "), "{first}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_value_preview_is_bounded() {
        let long = "x".repeat(MAX_VALUE_CHARS * 2);
        let preview = preview_value(&Value::String(long));
        assert!(preview.ends_with("..."), "{preview}");
        assert!(preview.chars().count() <= MAX_VALUE_CHARS + 3, "{preview}");
    }
}
