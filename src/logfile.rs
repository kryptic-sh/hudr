//! Append-only log of render warnings and errors, so they can be read however
//! a harness treats a statusline command's stderr. Its path comes from
//! [`crate::paths::hudr_log_path`].

use std::fs::{
    self,
    OpenOptions,
    TryLockError,
};
use std::io::{
    self,
    Write,
};
use std::path::{
    Path,
    PathBuf,
};

use crate::format::sanitize_text;

/// Size at which the log is moved aside to [`rotated_path`] and a new one
/// started, which keeps it bounded as long as the move succeeds (see
/// [`append`]).
pub const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// Append `message` to the log at `path` as one line, prefixed with
/// `now_unix` as an RFC 3339 UTC timestamp. Creates the log's directory when
/// missing, and first moves a log of [`LOG_MAX_BYTES`] or more to
/// [`rotated_path`], replacing the previous one; a lock beside the log stops
/// renders logging at once from moving it twice. A move that fails is
/// ignored: the line is still appended, to whichever log is current, so
/// logging never stops over it.
///
/// # Errors
///
/// If the log's directory cannot be created, or the log cannot be opened or
/// written.
pub fn append(path: &Path, message: &str, now_unix: u64) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    if is_full(path) {
        rotate_if_full(path);
    }
    // One line: sanitizing turns line breaks into spaces, and runs of spaces
    // (a multi-line error's indentation) collapse to one.
    let text = sanitize_text(message);
    let text: Vec<&str> = text.split_whitespace().collect();
    let line = format!("{} {}\n", rfc3339_utc(now_unix), text.join(" "));
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

fn is_full(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.len() >= LOG_MAX_BYTES)
}

/// Move the log at `path` to [`rotated_path`] if it is still full, holding an
/// exclusive lock on [`lock_path`] meanwhile. Two renders that both found the
/// log full would otherwise both move it, and the second move would replace
/// the rotated history with the first one's fresh line. One that finds the
/// lock held skips the move, which the holder is making; one that takes the
/// lock after a move finds the new log no longer full. Where the lock cannot
/// be taken at all (it cannot be created, or the filesystem has no locks),
/// the log is moved unlocked, so it stays bounded.
///
/// The lock does not outlive its holder (it goes when the file is closed or
/// the process exits), so a crash cannot leave it stuck. The lock file stays
/// on disk: removing it would let two renders lock two different files.
fn rotate_if_full(path: &Path) {
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path(path));
    let _held = match lock {
        Ok(file) => match file.try_lock() {
            Ok(()) => Some(file),
            Err(TryLockError::WouldBlock) => return,
            Err(TryLockError::Error(_)) => None,
        },
        Err(_) => None,
    };
    if is_full(path) {
        let _ = fs::rename(path, rotated_path(path));
    }
}

/// The file [`rotate_if_full`] locks: `path` with `.lock` appended.
fn lock_path(path: &Path) -> PathBuf {
    with_suffix(path, ".lock")
}

/// Where [`append`] moves a full log: `path` with `.old` appended.
pub fn rotated_path(path: &Path) -> PathBuf {
    with_suffix(path, ".old")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// `secs` since the Unix epoch as `YYYY-MM-DDTHH:MM:SSZ`.
fn rfc3339_utc(secs: u64) -> String {
    let (year, month, day) = civil_from_days(secs / 86_400);
    let rem = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// Proleptic Gregorian `(year, month, day)` for `days` since 1970-01-01:
/// Howard Hinnant's `civil_from_days`
/// (<https://howardhinnant.github.io/date_algorithms.html>), for non-negative
/// day counts only.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_utc_matches_known_dates() {
        // Expected values from Python's datetime.fromtimestamp(t, timezone.utc).
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_utc(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(rfc3339_utc(1_797_000_000), "2026-12-11T14:40:00Z");
        assert_eq!(rfc3339_utc(4_102_444_799), "2099-12-31T23:59:59Z");
    }

    #[test]
    fn append_creates_the_directory_and_adds_one_sanitized_line_per_call() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state").join("hudr").join("hudr.log");

        append(&path, "first", 0).unwrap();
        append(&path, "second\n   line\x1b[31m\n", 951_782_400).unwrap();

        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "1970-01-01T00:00:00Z first\n2000-02-29T00:00:00Z second line[31m\n"
        );
    }

    #[test]
    fn append_moves_a_full_log_aside_before_writing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.log");
        let full = vec![b'x'; usize::try_from(LOG_MAX_BYTES).unwrap()];
        fs::write(&path, &full).unwrap();
        fs::write(rotated_path(&path), "older").unwrap();

        append(&path, "fresh", 0).unwrap();

        assert_eq!(fs::read(rotated_path(&path)).unwrap(), full);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "1970-01-01T00:00:00Z fresh\n"
        );

        // Just under the limit, the log keeps growing in place.
        let almost = vec![b'x'; usize::try_from(LOG_MAX_BYTES - 1).unwrap()];
        fs::write(&path, &almost).unwrap();
        append(&path, "more", 0).unwrap();
        assert!(fs::read(&path).unwrap().starts_with(&almost));
        assert_eq!(fs::read(rotated_path(&path)).unwrap(), full);
    }

    #[test]
    fn a_render_that_finds_the_rotation_lock_held_leaves_the_move_to_its_holder() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.log");
        let full = vec![b'x'; usize::try_from(LOG_MAX_BYTES).unwrap()];
        fs::write(&path, &full).unwrap();
        fs::write(rotated_path(&path), "older").unwrap();

        // Another render is mid-rotation.
        let holder = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path(&path))
            .unwrap();
        holder.lock().unwrap();
        append(&path, "waited", 0).unwrap();
        assert_eq!(fs::read_to_string(rotated_path(&path)).unwrap(), "older");
        assert!(fs::read(&path).unwrap().starts_with(&full));

        // Once it is released, the next render rotates.
        holder.unlock().unwrap();
        append(&path, "rotated", 0).unwrap();
        assert!(fs::read(rotated_path(&path)).unwrap().starts_with(&full));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "1970-01-01T00:00:00Z rotated\n"
        );
    }

    #[test]
    fn a_render_that_takes_the_lock_after_a_rotation_does_not_rotate_again() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.log");
        let full = vec![b'x'; usize::try_from(LOG_MAX_BYTES).unwrap()];
        fs::write(rotated_path(&path), &full).unwrap();
        // The log another render just started, which this one saw full.
        fs::write(&path, "fresh\n").unwrap();

        rotate_if_full(&path);

        assert_eq!(fs::read(rotated_path(&path)).unwrap(), full);
        assert_eq!(fs::read_to_string(&path).unwrap(), "fresh\n");
    }

    #[test]
    fn a_lock_file_that_cannot_be_opened_still_lets_a_full_log_rotate() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.log");
        let full = vec![b'x'; usize::try_from(LOG_MAX_BYTES).unwrap()];
        fs::write(&path, &full).unwrap();
        // A directory cannot be opened for writing on any OS. (A filesystem
        // without locks, the other unlocked case, has no portable test.)
        fs::create_dir(lock_path(&path)).unwrap();

        append(&path, "unlocked", 0).unwrap();

        assert_eq!(fs::read(rotated_path(&path)).unwrap(), full);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "1970-01-01T00:00:00Z unlocked\n"
        );
    }

    #[test]
    fn append_still_writes_when_the_log_cannot_be_moved_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.log");
        let full = vec![b'x'; usize::try_from(LOG_MAX_BYTES).unwrap()];
        fs::write(&path, &full).unwrap();
        // A non-empty directory in the way makes the move fail on every OS.
        fs::create_dir(rotated_path(&path)).unwrap();
        fs::write(rotated_path(&path).join("keep"), "").unwrap();

        append(&path, "kept", 0).unwrap();

        let log = fs::read(&path).unwrap();
        assert!(log.starts_with(&full));
        assert!(log.ends_with(b"1970-01-01T00:00:00Z kept\n"));
    }
}
