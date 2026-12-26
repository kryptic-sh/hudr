//! Writing a file atomically: a temporary file beside it, renamed into place.

use std::fs::{
    self,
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

pub(super) fn atomic_write_file(
    target: &Path,
    bytes: &[u8],
    copy_perms: bool,
) -> Result<(), CodexError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| CodexError::Io {
        path: parent.to_path_buf(),
        err,
    })?;

    let existing_perms = if copy_perms {
        fs::metadata(target).ok().map(|m| m.permissions())
    } else {
        None
    };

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
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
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

    let mut file = tmp_file.ok_or_else(|| CodexError::Io {
        path: target.to_path_buf(),
        err: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary file for atomic sync",
        ),
    })?;

    let write_res = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Some(perms) = existing_perms {
            let _ = fs::set_permissions(&tmp_path, perms);
        }
        Ok(())
    })();

    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(CodexError::Io {
            path: tmp_path,
            err,
        });
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CodexError::Io {
            path: target.to_path_buf(),
            err,
        });
    }

    Ok(())
}
