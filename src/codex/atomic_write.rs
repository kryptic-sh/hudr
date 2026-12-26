//! Writing a file atomically: a temporary file beside it, renamed into place.

use std::fs::{
    self,
    File,
    Metadata,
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

/// Replace `target` with a file holding `bytes`. With `copy_perms` it gets the
/// permissions of the file it replaces, as [`copy_permissions`] sets them;
/// otherwise it is as [`create_private`] makes it.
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

    let replaced = if copy_perms {
        fs::metadata(target).ok()
    } else {
        None
    };

    let (tmp_path, file) = create_tmp_file(parent, target)?;
    fill_temporary(file, &tmp_path, replaced.as_ref(), bytes)?;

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
/// that fails. The group and mode it takes from the file it replaces are set
/// before any content is written.
fn fill_temporary(
    mut file: File,
    tmp_path: &Path,
    replaced: Option<&Metadata>,
    bytes: &[u8],
) -> Result<(), CodexError> {
    let write_res = (|| -> io::Result<()> {
        if let Some(replaced) = replaced {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                copy_permissions(&file, replaced.mode(), replaced.gid())?;
            }
            #[cfg(not(unix))]
            copy_permissions(&file, replaced.permissions())?;
        }
        file.write_all(bytes)?;
        file.sync_all()
    })();

    drop(file);
    write_res.map_err(|err| {
        let _ = fs::remove_file(tmp_path);
        CodexError::Io {
            path: tmp_path.to_path_buf(),
            err,
        }
    })
}

/// Give `file` the group `gid` and `mode`, those of the file it replaces, or
/// [`mode_for_another_group`] where it cannot have the group. The group goes
/// first: the mode's group bits are meant for that one, not for the group
/// `file` was created with.
#[cfg(unix)]
fn copy_permissions(file: &File, mode: u32, gid: u32) -> io::Result<()> {
    use std::fs::Permissions;
    use std::os::unix::fs::{
        MetadataExt,
        PermissionsExt,
    };

    let mode = if give_group(file, gid)? {
        mode & 0o7777
    } else {
        mode_for_another_group(mode)
    };
    let set = file.set_permissions(Permissions::from_mode(mode));
    check_mode(set, mode, file.metadata()?.mode() & 0o7777)
}

/// Whether a file may be filled whose mode is `actual` after `set`, the attempt
/// to make it `wanted`. Some filesystems refuse every change of mode and show
/// the same one for each file, so a refusal is no error where the mode is the
/// wanted one. Others accept a change without effect, so success is an error
/// where the file is still open to more than `wanted` allows. It may lack bits:
/// the kernel can drop setgid.
#[cfg(unix)]
fn check_mode(set: io::Result<()>, wanted: u32, actual: u32) -> io::Result<()> {
    match set {
        Err(err) if actual != wanted => Err(err),
        Ok(()) if actual & !wanted & 0o777 != 0 => Err(io::Error::other(format!(
            "setting mode {wanted:o} left it at {actual:o}"
        ))),
        _ => Ok(()),
    }
}

/// Give `file` the permissions `perms` of the file it replaces. A refusal is an
/// error only where the read-only flag is not the wanted one.
#[cfg(not(unix))]
fn copy_permissions(file: &File, perms: fs::Permissions) -> io::Result<()> {
    let readonly = perms.readonly();
    match file.set_permissions(perms) {
        Err(err) if file.metadata()?.permissions().readonly() != readonly => Err(err),
        _ => Ok(()),
    }
}

/// Move `file` to the group `gid`, and return whether it is in it now.
#[cfg(unix)]
fn give_group(file: &File, gid: u32) -> io::Result<bool> {
    use std::os::unix::fs::{
        MetadataExt,
        fchown,
    };

    if file.metadata()?.gid() == gid {
        return Ok(true);
    }
    // Refused to a user outside the group, and some filesystems accept it
    // without effect: the group read back tells, not the result.
    let _ = fchown(file, None, Some(gid));
    Ok(file.metadata()?.gid() == gid)
}

/// `mode` for a copy that is in another group than its original. The original's
/// group falls under the "other" bits of the copy, and the copy's group fell
/// under those of the original. So both get only the bits that group and others
/// already shared, which lets nobody new in. The special bits go: setgid would
/// name the wrong group.
#[cfg(unix)]
fn mode_for_another_group(mode: u32) -> u32 {
    let shared = (mode >> 3) & mode & 0o7;
    mode & 0o700 | (shared << 3) | shared
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{
        MetadataExt,
        PermissionsExt,
        chown,
    };

    use super::*;

    /// The groups a file of this user can be given, its default one included.
    /// Where that is the only one, the tests over these pass without showing
    /// that a group is carried over. The line that says so is seen only with
    /// `--no-capture`.
    fn own_groups(dir: &Path) -> Vec<u32> {
        #[expect(
            clippy::disallowed_methods,
            reason = "std cannot list the user's groups"
        )]
        let output = std::process::Command::new("id").arg("-G").output().unwrap();
        let probe = dir.join("probe");
        fs::write(&probe, "").unwrap();
        // A container can list groups that it does not map, which no file can
        // be given.
        let groups: Vec<u32> = String::from_utf8(output.stdout)
            .unwrap()
            .split_whitespace()
            .map(|gid| gid.parse().unwrap())
            .filter(|gid| chown(&probe, None, Some(*gid)).is_ok())
            .collect();
        fs::remove_file(&probe).unwrap();
        assert!(!groups.is_empty(), "no group at all from `id -G`");
        if groups.len() == 1 {
            eprintln!("NOT COVERED: a second group, which this user does not have");
        }
        groups
    }

    #[test]
    fn a_temporary_file_is_created_for_its_owner_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let file = create_private(&tmp.path().join("new")).unwrap();
        let mode = file.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "open to others: {mode:o}");
    }

    /// The name of this process, as a file whose mode the kernel lets nobody
    /// change, not even root. What is written to it shows when it is read back.
    #[cfg(target_os = "linux")]
    const FIXED_MODE_FILE: &str = "/proc/self/comm";

    #[cfg(target_os = "linux")]
    fn open_fixed_mode_file() -> File {
        OpenOptions::new()
            .write(true)
            .open(FIXED_MODE_FILE)
            .unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_refused_mode_is_an_error_only_where_the_mode_is_another() {
        let file = open_fixed_mode_file();
        let current = file.metadata().unwrap();
        let refused = file.set_permissions(current.permissions()).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);

        copy_permissions(&file, current.mode(), current.gid()).unwrap();
        let err = copy_permissions(&file, 0o600, current.gid()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_mode_that_stays_too_open_is_an_error_even_if_setting_it_succeeds() {
        for (wanted, actual, accepted) in [
            (0o600, 0o600, true),
            (0o600, 0o644, false),
            (0o600, 0o601, false),
            (0o640, 0o604, false),
            (0o400, 0o600, false),
            (0o644, 0o600, true),
            (0o2640, 0o640, true),
        ] {
            let checked = check_mode(Ok(()), wanted, actual);
            assert_eq!(checked.is_ok(), accepted, "{actual:o} for {wanted:o}");

            let refusal = Err(io::ErrorKind::PermissionDenied.into());
            let checked = check_mode(refusal, wanted, actual);
            assert_eq!(
                checked.is_ok(),
                actual == wanted,
                "refused, {actual:o} for {wanted:o}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_mode_that_cannot_be_set_fails_before_any_content_and_leaves_no_file() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::write(&target, "").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        let path = tmp.path().join("temporary");
        fs::write(&path, "").unwrap();
        let before = fs::read(FIXED_MODE_FILE).unwrap();

        let replaced = fs::metadata(&target).unwrap();
        let err =
            fill_temporary(open_fixed_mode_file(), &path, Some(&replaced), b"content").unwrap_err();

        assert!(
            matches!(&err, CodexError::Io { path: named, .. } if *named == path),
            "{err}"
        );
        assert_eq!(fs::read(FIXED_MODE_FILE).unwrap(), before);
        assert!(!path.exists(), "the temporary file was left behind");
    }

    /// Changing a file's group clears its setuid bit, so the bit is still there
    /// only if the mode was set last. A sandbox can forbid that bit, and then
    /// this shows nothing.
    #[test]
    fn the_group_is_given_before_the_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let probe = create_private(&tmp.path().join("setuid-probe")).unwrap();
        if let Err(err) = probe.set_permissions(fs::Permissions::from_mode(0o4640)) {
            eprintln!("NOT COVERED: the order, since setuid is refused here: {err}");
            return;
        }
        for gid in own_groups(tmp.path()) {
            let file = create_private(&tmp.path().join(gid.to_string())).unwrap();
            copy_permissions(&file, 0o4640, gid).unwrap();
            let written = file.metadata().unwrap();
            assert_eq!(written.gid(), gid);
            assert_eq!(written.mode() & 0o7777, 0o4640);
        }
    }

    #[test]
    fn a_replaced_file_keeps_its_group_and_mode() {
        let tmp = tempfile::tempdir().unwrap();
        for gid in own_groups(tmp.path()) {
            let target = tmp.path().join(gid.to_string());
            fs::write(&target, "old").unwrap();
            chown(&target, None, Some(gid)).unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();

            atomic_write_file(&target, b"new", true).unwrap();

            let written = fs::metadata(&target).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(written.gid(), gid);
            assert_eq!(written.permissions().mode() & 0o777, 0o640);
        }
    }

    /// `chown` takes `u32::MAX` for "leave the group as it is", root's included.
    /// The group before it is refused to all but root, who can give any.
    #[test]
    fn a_group_that_cannot_be_given_takes_its_bits_with_it() {
        let tmp = tempfile::tempdir().unwrap();
        for gid in [u32::MAX, u32::MAX - 1] {
            let file = create_private(&tmp.path().join(gid.to_string())).unwrap();
            copy_permissions(&file, 0o640, gid).unwrap();
            let written = file.metadata().unwrap();
            assert_ne!(written.gid(), u32::MAX);
            let expected = if written.gid() == gid { 0o640 } else { 0o600 };
            assert_eq!(written.mode() & 0o7777, expected);
        }
    }

    #[test]
    fn a_copy_in_another_group_lets_nobody_new_in() {
        for (mode, expected) in [
            (0o600, 0o600),
            (0o400, 0o400),
            (0o640, 0o600),
            (0o660, 0o600),
            (0o644, 0o644),
            (0o664, 0o644),
            (0o666, 0o666),
            // The group was shut out of these on purpose, wholly or in part.
            (0o604, 0o600),
            (0o646, 0o644),
            (0o7755, 0o755),
        ] {
            let got = mode_for_another_group(mode);
            assert_eq!(got, expected, "{mode:o} became {got:o}");
        }
    }
}
