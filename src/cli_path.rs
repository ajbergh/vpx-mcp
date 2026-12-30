//! One table-path resolution rule for every CLI surface.
//!
//! Absolute paths are used as given (canonicalized). A relative table path is
//! resolved against `VPX_TABLES_ROOT` when that variable is set, and against
//! the current working directory otherwise. The same rule is used by the
//! embedded VPXTool commands (`verify`, `romname`, `extractvbs`, ...) so one
//! relative path behaves the same everywhere.
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Human-readable statement of the rule used in error messages and docs.
pub const RULE: &str = "relative table paths resolve against VPX_TABLES_ROOT when set, otherwise the current directory";

/// Resolves an existing table path by the shared rule.
pub fn resolve_table(path: &Path) -> Result<PathBuf> {
    resolve_existing(path, "table")
}

/// Resolves an existing file or directory input path by the shared rule.
pub fn resolve_existing(path: &Path, label: &str) -> Result<PathBuf> {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(root) = std::env::var_os("VPX_TABLES_ROOT").filter(|value| !value.is_empty())
    {
        PathBuf::from(root).join(path)
    } else {
        path.to_path_buf()
    };
    let resolved = dunce::canonicalize(&candidate).with_context(|| {
        format!(
            "Cannot resolve {label} {} (resolved to {}; {RULE})",
            path.display(),
            candidate.display()
        )
    })?;
    if !resolved.exists() {
        bail!("{label} {} does not exist", resolved.display());
    }
    Ok(resolved)
}

/// Resolves the table path and checks that it is a regular `.vpx` file.
pub fn resolve_table_file(path: &Path) -> Result<PathBuf> {
    let resolved = resolve_table(path)?;
    if !resolved.is_file() {
        bail!("{} is not a file", resolved.display());
    }
    if resolved
        .extension()
        .and_then(|extension| extension.to_str())
        .is_none_or(|extension| !extension.eq_ignore_ascii_case("vpx"))
    {
        bail!("{} is not a .vpx table", resolved.display());
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Environment mutation is process-wide; serialise these tests.
    static ENV: Mutex<()> = Mutex::new(());

    #[test]
    fn relative_paths_use_the_tables_root_when_set() -> Result<()> {
        let _guard = ENV.lock().unwrap();
        let root = tempfile::tempdir()?;
        let sub = root.path().join("sub");
        std::fs::create_dir(&sub)?;
        let table = sub.join("Table.vpx");
        std::fs::write(&table, b"fixture")?;
        unsafe { std::env::set_var("VPX_TABLES_ROOT", root.path()) };
        let resolved = resolve_table(Path::new("sub/Table.vpx"))?;
        assert_eq!(resolved, dunce::canonicalize(&table)?);
        // Absolute paths stay absolute and do not need the root.
        assert_eq!(resolve_table(&table)?, dunce::canonicalize(&table)?);
        unsafe { std::env::remove_var("VPX_TABLES_ROOT") };
        assert!(resolve_table(Path::new("sub/Table.vpx")).is_err());
        Ok(())
    }
}
