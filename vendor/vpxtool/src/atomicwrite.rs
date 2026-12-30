use std::fs::{self, File};
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Write `path` atomically: writes through a sibling `.tmp` file, fsyncs the
/// content, renames on success, then best-effort fsyncs the parent directory.
/// The `.tmp` is removed on any error path. An interrupted run (Ctrl-C,
/// crash) leaves the previous file intact instead of a half-written one.
///
/// The parent-directory fsync makes the rename durable against power loss
/// (without it, a crash in the brief window after rename returns could leave
/// the old file under the target name). Once the rename has succeeded the
/// output is already in place, so post-rename directory fsync failures are
/// reported as best-effort warnings instead of surfacing as write failures.
/// On filesystems that don't support directory fsync - notably macOS SMB/NFS
/// mounts which return ENOTSUP - we treat it as a soft success. This is the
/// same trade-off the popular atomic-write crates make implicitly:
///   - atomicwrites: https://github.com/untitaker/rust-atomicwrites
///     (issue #45 about making the dir fsync optional)
///   - atomic-write-file: https://github.com/andreacorbellini/rust-atomic-write-file
pub(crate) fn atomic_write<F>(path: &Path, write: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    let mut tmp_os = path.as_os_str().to_owned();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);
    let result = (|| -> io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        write(&mut file)?;
        file.sync_all()?;
        fs::rename(&tmp_path, path)?;
        if let Err(error) = fsync_parent_best_effort(path) {
            warn_post_rename_fsync(path, &error);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Like [`atomic_write`] for a writer that wants a path rather than an open
/// file: `write` gets the sibling `.tmp` path to create, and the same
/// rename and fsync steps follow.
pub(crate) fn atomic_write_path<F>(path: &Path, write: F) -> io::Result<()>
where
    F: FnOnce(&Path) -> io::Result<()>,
{
    let mut tmp_os = path.as_os_str().to_owned();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);
    let result = (|| -> io::Result<()> {
        write(&tmp_path)?;
        finalize_temp(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Durably moves a fully written `tmp` file onto `final_path`: reopens and
/// fsyncs the temp, renames it into place, then best-effort fsyncs the parent
/// directory so the rename survives power loss. The caller need not fsync the
/// temp first. The temp is left in place on error so the caller can clean it
/// up. Post-rename parent fsync failures are warnings because the final file
/// is already in place.
pub(crate) fn finalize_temp(tmp: &Path, final_path: &Path) -> io::Result<()> {
    finalize_temp_with_parent_fsync(tmp, final_path, fsync_parent_best_effort)
}

fn finalize_temp_with_parent_fsync<F>(
    tmp: &Path,
    final_path: &Path,
    fsync_parent: F,
) -> io::Result<()>
where
    F: FnOnce(&Path) -> io::Result<()>,
{
    // flushing needs a handle with write access on Windows, where
    // FlushFileBuffers on a read-only one fails with access denied
    fs::OpenOptions::new().write(true).open(tmp)?.sync_all()?;
    fs::rename(tmp, final_path)?;
    if let Err(error) = fsync_parent(final_path) {
        warn_post_rename_fsync(final_path, &error);
    }
    Ok(())
}

fn warn_post_rename_fsync(path: &Path, error: &io::Error) {
    let _ = crate::eprintln!(
        "Warning: {} was written, but syncing its parent directory failed: {error}; the file is already in place",
        path.display()
    );
}

#[cfg(unix)]
fn fsync_parent_best_effort(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match File::open(parent).and_then(|f| f.sync_all()) {
        Ok(()) => Ok(()),
        Err(e) if is_dir_fsync_unsupported(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(not(unix))]
fn fsync_parent_best_effort(_path: &Path) -> io::Result<()> {
    // Windows opens directories with a different API and NTFS journals
    // metadata aggressively; skip parent fsync there.
    Ok(())
}

#[cfg(unix)]
fn is_dir_fsync_unsupported(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    // macOS SMB/NFS returns ENOTSUP (errno 45), which Rust's ErrorKind
    // doesn't classify as Unsupported.
    cfg!(target_os = "macos") && e.raw_os_error() == Some(45)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_finalize_temp_ignores_post_rename_fsync_failure() -> io::Result<()> {
        let dir = testdir::testdir!();
        let tmp = dir.join("output.tmp");
        let final_path = dir.join("output.bin");
        fs::write(&tmp, b"new contents")?;
        fs::write(&final_path, b"old contents")?;

        finalize_temp_with_parent_fsync(&tmp, &final_path, |_path| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected post-rename fsync failure",
            ))
        })?;

        assert!(!tmp.exists());
        assert_eq!(fs::read(&final_path)?, b"new contents");
        Ok(())
    }
}
