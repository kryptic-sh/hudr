//! Claude Code's configured auto-compact window, read from its environment
//! and its project and user settings files.
//!
//! Claude Code measures `used_percentage` against this window but does not
//! send it, so the render path offers it to
//! [`crate::state::ingest_bytes_reporting_with_compact_window`] as a hint
//! that the payload must confirm.

use std::ffi::OsString;
use std::fs::{
    self,
    File,
};
use std::io::Read;
use std::path::Path;

use serde_json::Value;

use crate::config::CONFIG_MAX_BYTES;
use crate::paths;

/// Environment variable that sets the window, ahead of the settings files.
const WINDOW_ENV: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";

/// Smallest window Claude Code accepts, in tokens.
const MIN_WINDOW_TOKENS: u64 = 100_000;

/// A bare number up to this is a count of thousands (`500` is 500k), as in
/// Claude Code's `autoCompactWindow` setting.
const MAX_THOUSANDS: f64 = 1_000.0;

/// The auto-compact window Claude Code is configured with:
/// `$CLAUDE_CODE_AUTO_COMPACT_WINDOW`, else `autoCompactWindow` from the
/// highest-priority settings file that sets it: the project's
/// `.claude/settings.local.json`, then its `.claude/settings.json` (under
/// `project_dir`, when absolute), then the user's `settings.json`
/// ([`paths::claude_settings_path`]). `None` when none is set or readable, or
/// when the highest-priority file that sets `autoCompactEnabled` sets it to
/// `false`. The highest-priority file that sets a key decides it even when its
/// value cannot be read (`"autoCompactWindow": true`), which leaves no window:
/// the gauge then works the window out from the payload, the safe side. An
/// environment value that is not a window falls through to the files. A
/// settings file that is not a regular file, or is over `CONFIG_MAX_BYTES`, is
/// not read: this runs on every Claude Code render.
///
/// This misses managed settings, a window set for one model with
/// `/autocompact`, and one passed with `--autocompact`; the caller only uses
/// the value when the payload's percentage agrees with it. All of it is a
/// stand-in until Claude Code sends the window in its statusline payload.
pub fn auto_compact_window(project_dir: Option<&Path>) -> Option<u64> {
    auto_compact_window_with(
        |k| std::env::var_os(k),
        project_dir,
        paths::claude_settings_path().as_deref(),
    )
}

fn auto_compact_window_with(
    env: impl Fn(&str) -> Option<OsString>,
    project_dir: Option<&Path>,
    user_settings: Option<&Path>,
) -> Option<u64> {
    let project = project_dir
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(".claude"));
    // Highest priority first, as Claude Code merges them.
    let files: Vec<Value> = [
        project.as_ref().map(|dir| dir.join("settings.local.json")),
        project.as_ref().map(|dir| dir.join("settings.json")),
        user_settings.map(Path::to_path_buf),
    ]
    .into_iter()
    .flatten()
    // A file that cannot be read or is not JSON sets nothing, like a missing
    // one: the window is only a hint.
    .filter_map(|path| read_small_file(&path))
    .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
    .collect();
    let setting = |key: &str| files.iter().find_map(|file| file.get(key));

    if setting("autoCompactEnabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    env(WINDOW_ENV)
        .and_then(|v| v.to_str().and_then(parse_window))
        .or_else(|| match setting("autoCompactWindow")? {
            Value::Number(n) => parse_window(&n.to_string()),
            Value::String(s) => parse_window(s),
            _ => None,
        })
}

/// The contents of `path` when it is a regular file of at most
/// `CONFIG_MAX_BYTES`.
fn read_small_file(path: &Path) -> Option<Vec<u8>> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(CONFIG_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= CONFIG_MAX_BYTES).then_some(bytes)
}

/// A window as Claude Code writes one: a token count (`500000`), one with a
/// `k` or `M` suffix (`500k`, `1M`, `1.5M`), or a bare count of thousands
/// (`500`). `None` for anything else (signs, exponents, inner spaces) or below
/// [`MIN_WINDOW_TOKENS`].
fn parse_window(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, scale) = match text.char_indices().last()? {
        (i, 'k' | 'K') => (&text[..i], 1_000.0),
        (i, 'm' | 'M') => (&text[..i], 1_000_000.0),
        _ => (text, 1.0),
    };
    if !number.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let tokens = if scale == 1.0 && value <= MAX_THOUSANDS {
        value * 1_000.0
    } else {
        value * scale
    };
    let tokens = tokens.round();
    (tokens >= MIN_WINDOW_TOKENS as f64 && tokens < u64::MAX as f64).then_some(tokens as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_window_reads_every_form_claude_code_accepts() {
        assert_eq!(parse_window("500000"), Some(500_000));
        assert_eq!(parse_window("500k"), Some(500_000));
        assert_eq!(parse_window(" 500K "), Some(500_000));
        assert_eq!(parse_window("1M"), Some(1_000_000));
        assert_eq!(parse_window("1.5m"), Some(1_500_000));
        assert_eq!(parse_window("500"), Some(500_000));
        assert_eq!(parse_window("1000"), Some(1_000_000));
        // Below Claude Code's minimum, or not a window at all.
        assert_eq!(parse_window("50k"), None);
        assert_eq!(parse_window("99"), None);
        assert_eq!(parse_window("0"), None);
        assert_eq!(parse_window("-500k"), None);
        assert_eq!(parse_window("k"), None);
        assert_eq!(parse_window(""), None);
        assert_eq!(parse_window("500 tokens"), None);
        assert_eq!(parse_window("NaN"), None);
        assert_eq!(parse_window("1e3"), None);
        assert_eq!(parse_window("+500k"), None);
        assert_eq!(parse_window("500 k"), None);
        assert_eq!(parse_window("500é"), None);
        assert_eq!(parse_window("５００k"), None);
        // Too large for a token count.
        assert_eq!(parse_window("99999999999999999999M"), None);
        assert_eq!(parse_window(&"9".repeat(400)), None);
    }

    #[test]
    fn the_environment_wins_and_a_disabled_auto_compact_has_no_window() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");
        let no_env = |_: &str| None;
        let env_300k = |k: &str| (k == WINDOW_ENV).then(|| OsString::from("300k"));

        fs::write(&settings, r#"{"autoCompactWindow": 500000}"#).unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&settings)),
            Some(500_000)
        );
        assert_eq!(
            auto_compact_window_with(env_300k, None, Some(&settings)),
            Some(300_000)
        );
        assert_eq!(
            auto_compact_window_with(env_300k, None, None),
            Some(300_000)
        );

        fs::write(&settings, r#"{"autoCompactWindow": "1M"}"#).unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&settings)),
            Some(1_000_000)
        );

        fs::write(
            &settings,
            r#"{"autoCompactEnabled": false, "autoCompactWindow": 500000}"#,
        )
        .unwrap();
        assert_eq!(
            auto_compact_window_with(env_300k, None, Some(&settings)),
            None
        );

        // Nothing set, an unreadable value, a broken or missing file.
        fs::write(&settings, r#"{"autoCompactEnabled": true}"#).unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&settings)),
            None
        );
        fs::write(&settings, r#"{"autoCompactWindow": true}"#).unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&settings)),
            None
        );
        fs::write(&settings, "{").unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&settings)),
            None
        );
        // An environment value that is not a window falls through.
        fs::write(&settings, r#"{"autoCompactWindow": 500000}"#).unwrap();
        let env_bad = |k: &str| (k == WINDOW_ENV).then(|| OsString::from("lots"));
        assert_eq!(
            auto_compact_window_with(env_bad, None, Some(&settings)),
            Some(500_000)
        );
        // Too large to read on every render.
        let padding = " ".repeat(CONFIG_MAX_BYTES as usize);
        fs::write(
            &settings,
            format!(r#"{{"autoCompactWindow": 500000}}{padding}"#),
        )
        .unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&settings)),
            None
        );
        // A directory or a missing file: no settings, not an error. (A device
        // or FIFO, which `read_small_file` also skips, has no portable test.)
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(tmp.path())),
            None
        );
        assert_eq!(
            auto_compact_window_with(no_env, None, Some(&tmp.path().join("missing.json"))),
            None
        );
    }

    #[test]
    fn project_settings_outrank_the_users_key_by_key() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user-settings.json");
        let project = tmp.path().join("project");
        let dot_claude = project.join(".claude");
        fs::create_dir_all(&dot_claude).unwrap();
        let shared = dot_claude.join("settings.json");
        let local = dot_claude.join("settings.local.json");
        let no_env = |_: &str| None;
        let window = || auto_compact_window_with(no_env, Some(&project), Some(&user));

        fs::write(&user, r#"{"autoCompactWindow": 500000}"#).unwrap();
        assert_eq!(window(), Some(500_000));

        // The project's shared settings, then its local ones, win.
        fs::write(&shared, r#"{"autoCompactWindow": "300k"}"#).unwrap();
        assert_eq!(window(), Some(300_000));
        fs::write(&local, r#"{"autoCompactWindow": "200k"}"#).unwrap();
        assert_eq!(window(), Some(200_000));

        // A project that turns auto-compact off has no window, even though
        // the window itself comes from a lower file.
        fs::write(&local, r#"{"autoCompactEnabled": false}"#).unwrap();
        assert_eq!(window(), None);
        // A higher file turning it back on wins over that.
        fs::write(&shared, r#"{"autoCompactEnabled": false}"#).unwrap();
        fs::write(&local, r#"{"autoCompactEnabled": true}"#).unwrap();
        assert_eq!(window(), Some(500_000));

        // A higher file that sets the window to something unreadable decides
        // it: no window, rather than the user's.
        fs::write(&local, r#"{"autoCompactWindow": true}"#).unwrap();
        assert_eq!(window(), None);
    }

    #[test]
    fn a_relative_project_directory_is_not_read() {
        // Relative to the test's working directory, where it does exist: this
        // writes a temporary directory into the working directory while it runs.
        let project = tempfile::tempdir_in(".").unwrap();
        let relative = Path::new(project.path().file_name().unwrap());
        fs::create_dir(relative.join(".claude")).unwrap();
        fs::write(
            relative.join(".claude").join("settings.json"),
            r#"{"autoCompactWindow": "300k"}"#,
        )
        .unwrap();
        let no_env = |_: &str| None;

        assert_eq!(auto_compact_window_with(no_env, Some(relative), None), None);
        let absolute = std::env::current_dir().unwrap().join(relative);
        assert_eq!(
            auto_compact_window_with(no_env, Some(&absolute), None),
            Some(300_000)
        );
    }
}
