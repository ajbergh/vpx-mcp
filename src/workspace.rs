use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;

const MAX_ENTRIES: usize = 100_000;

#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TableEntry {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TableList {
    pub tables: Vec<TableEntry>,
    pub truncated: bool,
    pub skipped_entries: usize,
}

impl Workspace {
    pub fn new(root: &Path) -> Result<Self> {
        let root = dunce::canonicalize(root).context("Cannot resolve VPX_TABLES_ROOT")?;
        if !root.is_dir() {
            bail!("VPX_TABLES_ROOT must be a directory");
        }
        Ok(Self { root })
    }

    pub fn resolve(&self, input: &str) -> Result<PathBuf> {
        let relative = Path::new(input);
        if relative.as_os_str().is_empty()
            || relative.components().any(|part| !matches!(part, Component::Normal(_)))
        {
            bail!("Use a relative table path with no parent traversal");
        }
        // Reject Windows alternate data streams, wildcard arguments and device paths.
        // wild (used by vpxtool on Windows) may expand unquoted patterns.
        #[cfg(windows)]
        if input.contains([':', '*', '?', '[', ']']) {
            bail!("Windows wildcard or alternate-stream paths are not supported");
        }
        let path = dunce::canonicalize(self.root.join(relative)).context("Table not found")?;
        if !path.starts_with(&self.root) || !path.is_file() || !is_vpx(&path) {
            bail!("Expected an existing .vpx file within the configured table root");
        }
        #[cfg(windows)]
        if path.to_string_lossy().contains(['*', '?', '[', ']']) {
            bail!("Windows wildcard or extended-length paths are not supported in this prototype");
        }
        Ok(path)
    }

    pub fn list(&self, max_depth: usize, limit: usize) -> Result<TableList> {
        if !(1..=20).contains(&max_depth) || !(1..=1000).contains(&limit) {
            bail!("max_depth must be 1–20 and limit must be 1–1000");
        }
        let mut tables = Vec::new();
        let mut truncated = false;
        let mut skipped_entries = 0;
        for (index, entry) in WalkDir::new(&self.root)
            .follow_links(false)
            .max_depth(max_depth)
            .sort_by_file_name()
            .into_iter()
            .enumerate()
        {
            if index >= MAX_ENTRIES {
                truncated = true;
                break;
            }
            let Ok(entry) = entry else {
                skipped_entries += 1;
                continue;
            };
            if !entry.file_type().is_file() || !is_vpx(entry.path()) {
                continue;
            }
            let relative = entry.path().strip_prefix(&self.root)?;
            let Some(path) = relative.to_str() else {
                skipped_entries += 1;
                continue;
            };
            let Ok(resolved) = self.resolve(path) else {
                skipped_entries += 1;
                continue;
            };
            let Ok(metadata) = resolved.metadata() else {
                skipped_entries += 1;
                continue;
            };
            if tables.len() == limit {
                truncated = true;
                break;
            }
            tables.push(TableEntry { path: path.replace('\\', "/"), bytes: metadata.len() });
        }
        Ok(TableList { tables, truncated, skipped_entries })
    }
}

fn is_vpx(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("vpx"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn validates_paths_and_limits() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("Test Table.VPX"), b"fixture")?;
        fs::write(root.path().join("ignore.txt"), b"fixture")?;
        let ws = Workspace::new(root.path())?;
        assert!(ws.resolve("Test Table.VPX").is_ok());
        assert!(ws.resolve("ignore.txt").is_err());
        assert!(ws.resolve("../Test Table.VPX").is_err());
        assert!(ws.resolve(root.path().join("Test Table.VPX").to_str().unwrap()).is_err());
        assert_eq!(ws.list(2, 10)?.tables.len(), 1);
        assert!(ws.list(0, 10).is_err());
        assert!(ws.list(2, 1001).is_err());
        Ok(())
    }

    #[test]
    fn reports_truncation() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("a.vpx"), b"")?;
        fs::write(root.path().join("b.vpx"), b"")?;
        let ws = Workspace::new(root.path())?;
        let list = ws.list(1, 1)?;
        assert!(list.truncated);
        assert_eq!(list.tables[0].path, "a.vpx");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_external_symlink() -> Result<()> {
        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let table = outside.path().join("outside.vpx");
        fs::write(&table, b"")?;
        std::os::unix::fs::symlink(&table, root.path().join("link.vpx"))?;
        let ws = Workspace::new(root.path())?;
        assert!(ws.resolve("link.vpx").is_err());
        assert!(ws.list(2, 10)?.tables.is_empty());
        Ok(())
    }
}
