//! Writing a file atomically: a temporary file beside it, renamed into place.

use std::fs::{
    self,
    File,
    OpenOptions,
};
use std::io::{
    self,
    Write,
};
use std::path::{
    Path,
    PathBuf,
};
use std::sync::atomic::{
    AtomicU64,
    Ordering,
};

use super::CodexError;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Replace `target` with a file holding `bytes`. It is as [`create_private`]
/// makes it, whatever permissions the file it replaces had.
pub(super) fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), CodexError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| CodexError::Io {
        path: parent.to_path_buf(),
        err,
    })?;

    let (tmp_path, file) = create_tmp_file(parent, target)?;
    fill_temporary(file, &tmp_path, bytes)?;

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CodexError::Io {
            path: target.to_path_buf(),
            err,
        });
    }

    Ok(())
}

/// Create a new file in `parent`, named after `target`, and return its path
/// with it.
fn create_tmp_file(parent: &Path, target: &Path) -> Result<(PathBuf, File), CodexError> {
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");

    let mut tmp_path = PathBuf::new();
    let mut tmp_file = None;
    for _ in 0..64 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.hudr-tmp-{pid}-{seq}"));
        match create_private(&candidate) {
            Ok(f) => {
                tmp_path = candidate;
                tmp_file = Some(f);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(CodexError::Io {
                    path: candidate,
                    err,
                });
            }
        }
    }

    let file = tmp_file.ok_or_else(|| CodexError::Io {
        path: target.to_path_buf(),
        err: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary file for atomic sync",
        ),
    })?;

    Ok((tmp_path, file))
}

/// Create the file at `path`, which must not exist yet, for its owner alone: a
/// Codex config can hold credentials. Codex creates its own with this mode too:
/// `write_atomically` in `codex-rs/utils/path-utils/src/lib.rs` of
/// `openai/codex` writes it through a `NamedTempFile`.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Write `bytes` to `file`, the temporary file at `tmp_path`, and remove it if
/// that fails.
fn fill_temporary(mut file: File, tmp_path: &Path, bytes: &[u8]) -> Result<(), CodexError> {
    let write_res = file.write_all(bytes).and_then(|()| file.sync_all());

    drop(file);
    write_res.map_err(|err| {
        let _ = fs::remove_file(tmp_path);
        CodexError::Io {
            path: tmp_path.to_path_buf(),
            err,
        }
    })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Take the next `count` temporary names for `target`, and return the paths.
    fn take_names(target: &Path, count: u64) -> Vec<PathBuf> {
        let pid = std::process::id();
        let name = target.file_name().unwrap().to_str().unwrap();
        let next = TMP_COUNTER.load(Ordering::Relaxed);
        (next..next + count)
            .map(|seq| {
                let path = target.with_file_name(format!(".{name}.hudr-tmp-{pid}-{seq}"));
                fs::write(&path, "taken").unwrap();
                path
            })
            .collect()
    }

    fn file_count(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_file_is_created_for_its_owner_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, file) = create_tmp_file(tmp.path(), &tmp.path().join("target")).unwrap();
        let mode = file.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "open to others: {mode:o}");
    }

    #[test]
    fn a_taken_temporary_name_is_left_alone_and_the_next_one_used() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        let taken = take_names(&target, 3);

        atomic_write_file(&target, b"new").unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new");
        for path in &taken {
            assert_eq!(fs::read(path).unwrap(), b"taken");
        }
        assert_eq!(file_count(tmp.path()), taken.len() + 1);
    }

    #[test]
    fn a_write_that_finds_no_free_name_leaves_the_target_as_it_was() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::write(&target, "old").unwrap();
        // More than are tried, as tests beside this one can use some up.
        let taken = take_names(&target, 256);

        let err = atomic_write_file(&target, b"new").unwrap_err();

        assert!(
            matches!(&err, CodexError::Io { path, .. } if *path == target),
            "{err}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(file_count(tmp.path()), taken.len() + 1);
    }

    #[test]
    fn a_failed_write_names_the_temporary_file_and_removes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("temporary");
        fs::write(&path, "").unwrap();
        let unwritable = File::open(&path).unwrap();

        let err = fill_temporary(unwritable, &path, b"content").unwrap_err();

        assert!(
            matches!(&err, CodexError::Io { path: named, .. } if *named == path),
            "{err}"
        );
        assert!(!path.exists(), "the temporary file was left behind");
    }

    /// No file can be renamed over a directory that holds something.
    #[test]
    fn a_failed_rename_leaves_the_target_and_no_temporary_file() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("inside"), "old").unwrap();

        let err = atomic_write_file(&target, b"new").unwrap_err();

        assert!(
            matches!(&err, CodexError::Io { path, .. } if *path == target),
            "{err}"
        );
        assert_eq!(fs::read(target.join("inside")).unwrap(), b"old");
        assert_eq!(
            file_count(tmp.path()),
            1,
            "a temporary file was left behind"
        );
    }
}
