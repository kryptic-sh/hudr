//! Claude Code's configured auto-compact window, read from its environment
//! and `settings.json`.
//!
//! Claude Code measures `used_percentage` against this window but does not
//! send it, so the render path offers it to
//! [`crate::state::ingest_bytes_reporting_with_compact_window`] as a hint
//! that the payload must confirm.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use serde_json::Value;

use crate::config::MAX_CONFIG_BYTES;
use crate::paths;

/// Environment variable that sets the window, ahead of `settings.json`.
const WINDOW_ENV: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";

/// Smallest window Claude Code accepts, in tokens.
const MIN_WINDOW: u64 = 100_000;

/// A bare number up to this is a count of thousands (`500` is 500k), as in
/// Claude Code's `autoCompactWindow` setting.
const MAX_THOUSANDS: f64 = 1_000.0;

/// The auto-compact window Claude Code is configured with:
/// `$CLAUDE_CODE_AUTO_COMPACT_WINDOW`, else `autoCompactWindow` in
/// `settings.json` ([`paths::claude_settings_path`]). `None` when neither is
/// set or readable, or when `autoCompactEnabled` is `false`. An environment
/// value that is not a window falls through to `settings.json`. A settings
/// file that is not a regular file, or is over `MAX_CONFIG_BYTES`, is not
/// read: this runs on every Claude Code render.
///
/// This misses a window set for one model with `/autocompact`, one passed
/// with `--autocompact`, and project settings; the caller only uses the value
/// when the payload's percentage agrees with it.
pub fn auto_compact_window() -> Option<u64> {
    auto_compact_window_with(
        |k| std::env::var_os(k),
        paths::claude_settings_path().as_deref(),
    )
}

fn auto_compact_window_with(
    env: impl Fn(&str) -> Option<OsString>,
    settings_path: Option<&Path>,
) -> Option<u64> {
    let settings: Option<Value> = settings_path
        .and_then(read_small_file)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let setting = |key: &str| settings.as_ref().and_then(|s| s.get(key));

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
/// `MAX_CONFIG_BYTES`.
fn read_small_file(path: &Path) -> Option<Vec<u8>> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_CONFIG_BYTES).then_some(bytes)
}

/// A window as Claude Code writes one: a token count (`500000`), one with a
/// `k` or `M` suffix (`500k`, `1M`, `1.5M`), or a bare count of thousands
/// (`500`). `None` for anything else (signs, exponents, inner spaces) or below
/// [`MIN_WINDOW`].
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
    (tokens >= MIN_WINDOW as f64 && tokens < u64::MAX as f64).then_some(tokens as u64)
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
            auto_compact_window_with(no_env, Some(&settings)),
            Some(500_000)
        );
        assert_eq!(
            auto_compact_window_with(env_300k, Some(&settings)),
            Some(300_000)
        );
        assert_eq!(auto_compact_window_with(env_300k, None), Some(300_000));

        fs::write(&settings, r#"{"autoCompactWindow": "1M"}"#).unwrap();
        assert_eq!(
            auto_compact_window_with(no_env, Some(&settings)),
            Some(1_000_000)
        );

        fs::write(
            &settings,
            r#"{"autoCompactEnabled": false, "autoCompactWindow": 500000}"#,
        )
        .unwrap();
        assert_eq!(auto_compact_window_with(env_300k, Some(&settings)), None);

        // Nothing set, an unreadable value, a broken or missing file.
        fs::write(&settings, r#"{"autoCompactEnabled": true}"#).unwrap();
        assert_eq!(auto_compact_window_with(no_env, Some(&settings)), None);
        fs::write(&settings, r#"{"autoCompactWindow": true}"#).unwrap();
        assert_eq!(auto_compact_window_with(no_env, Some(&settings)), None);
        fs::write(&settings, "{").unwrap();
        assert_eq!(auto_compact_window_with(no_env, Some(&settings)), None);
        // An environment value that is not a window falls through.
        fs::write(&settings, r#"{"autoCompactWindow": 500000}"#).unwrap();
        let env_bad = |k: &str| (k == WINDOW_ENV).then(|| OsString::from("lots"));
        assert_eq!(
            auto_compact_window_with(env_bad, Some(&settings)),
            Some(500_000)
        );
        // Too large to read on every render.
        let padding = " ".repeat(MAX_CONFIG_BYTES as usize);
        fs::write(
            &settings,
            format!(r#"{{"autoCompactWindow": 500000}}{padding}"#),
        )
        .unwrap();
        assert_eq!(auto_compact_window_with(no_env, Some(&settings)), None);
        // A directory or a missing file: no settings, not an error. (A device
        // or FIFO, which `read_small_file` also skips, has no portable test.)
        assert_eq!(auto_compact_window_with(no_env, Some(tmp.path())), None);
        assert_eq!(
            auto_compact_window_with(no_env, Some(&tmp.path().join("missing.json"))),
            None
        );
    }
}
