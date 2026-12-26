//! Diagnostic subcommand (`hudr doctor`) validating config, local git
//! discovery, and read-only harness integrations.

use std::fs::File;
use std::io::{
    self,
    Read,
    Write,
};
use std::path::{
    Path,
    PathBuf,
};
use std::time::Instant;

use crate::codex;
use crate::config::{
    CONFIG_MAX_BYTES,
    Config,
    ConfigSource,
};
use crate::git::{
    self,
    DetachedMode,
    GitHead,
    GitOptions,
};
use crate::paths;
use crate::theme::ColorMode;

/// Resolved paths inspected by [`run_doctor_with`].
#[derive(Debug, Default)]
pub struct DoctorPaths {
    /// The config file, which need not exist.
    pub hudr_config: Option<PathBuf>,
    /// Where the Git discovery starts.
    pub cwd: Option<PathBuf>,
    pub agy_settings: Option<PathBuf>,
    pub agy_shared_settings: Option<PathBuf>,
    pub claude_settings: Option<PathBuf>,
    /// Settings of a second Claude Code account, reported only where the file
    /// exists.
    pub claude_work_settings: Option<PathBuf>,
    pub codex_config: Option<PathBuf>,
    pub hrdr_config: Option<PathBuf>,
}

impl DoctorPaths {
    /// Resolve all diagnostic paths from the live environment.
    pub fn from_env(config_override: Option<&Path>) -> Self {
        let home = paths::home_dir();
        let (agy_settings, agy_shared_settings) = match paths::agy_settings_paths() {
            Some((a, b)) => (Some(a), Some(b)),
            None => (None, None),
        };
        Self {
            hudr_config: paths::hudr_config_path(config_override),
            cwd: std::env::current_dir().ok(),
            agy_settings,
            agy_shared_settings,
            claude_settings: paths::claude_settings_path(),
            claude_work_settings: home
                .as_deref()
                .map(|h| h.join(".claude-work").join("settings.json")),
            codex_config: paths::codex_config_path(None),
            hrdr_config: paths::hrdr_config_path(),
        }
    }
}

/// Run `hudr doctor` against the live environment. Returns `Ok(true)` if no
/// fatal configuration error was found, or `Ok(false)` if `hudr` config itself
/// is invalid.
///
/// # Errors
///
/// If writing to `out` fails. A file that cannot be read is part of the report.
pub fn run_doctor(config_override: Option<&Path>, out: &mut impl Write) -> io::Result<bool> {
    let resolved = DoctorPaths::from_env(config_override);
    let ok = run_doctor_with(&resolved, out)?;
    writeln!(out)?;
    inspect_log(paths::hudr_log_path().as_deref(), out)?;
    Ok(ok)
}

/// Pure, sandbox-testable implementation of `hudr doctor`. Returns what
/// [`run_doctor`] does.
///
/// # Errors
///
/// If writing to `out` fails.
pub fn run_doctor_with(paths: &DoctorPaths, out: &mut impl Write) -> io::Result<bool> {
    writeln!(out, "hudr doctor")?;
    writeln!(out)?;

    // 1. Config
    let (cfg, config_ok) = report_config(paths, out)?;

    // 2. Git discovery timing
    writeln!(out)?;
    report_git(paths, out)?;

    // 3. Harnesses
    writeln!(out)?;
    report_harnesses(paths, &cfg, out)?;

    Ok(config_ok)
}

/// Returns the config, or the defaults and `false` when it is invalid.
fn report_config(paths: &DoctorPaths, out: &mut impl Write) -> io::Result<(Config, bool)> {
    let (cfg, config_ok) = match Config::load_from(paths.hudr_config.as_deref()) {
        Ok((cfg, ConfigSource::File(p))) => {
            if paths.hudr_config.as_deref() == Some(p.as_path()) {
                writeln!(out, "config: {} (found, valid)", p.display())?;
                if let Some(layout_path) = crate::config::sibling_layout_path(&p)
                    && layout_path.exists()
                {
                    writeln!(out, "layout: {} (found, active)", layout_path.display())?;
                }
            } else {
                let label = paths.hudr_config.as_deref().map_or_else(
                    || "<unresolved>".to_string(),
                    |cfg_path| cfg_path.display().to_string(),
                );
                writeln!(out, "config: {label} (not found, using defaults)")?;
                writeln!(out, "layout: {} (found, active)", p.display())?;
            }
            (cfg, true)
        }
        Ok((cfg, ConfigSource::Defaults)) => {
            let label = paths
                .hudr_config
                .as_deref()
                .map_or_else(|| "<unresolved>".to_string(), |p| p.display().to_string());
            writeln!(out, "config: {label} (not found, using defaults)")?;
            (cfg, true)
        }
        Err(err) => {
            let sibling = paths
                .hudr_config
                .as_deref()
                .and_then(crate::config::sibling_layout_path);
            if sibling.is_some() && err.path() == sibling.as_deref() {
                writeln!(out, "layout: ERROR: {err}")?;
            } else {
                writeln!(out, "config: ERROR: {err}")?;
            }
            (Config::default(), false)
        }
    };
    writeln!(
        out,
        "  theme={:?} color={:?} icons={:?}",
        cfg.theme, cfg.color, cfg.icons
    )?;
    if cfg.color == ColorMode::Auto {
        writeln!(
            out,
            "  under Antigravity CLI, color = \"auto\" lowers truecolor to 256 colors; color = \"always\" keeps truecolor"
        )?;
    }
    Ok((cfg, config_ok))
}

fn report_git(paths: &DoctorPaths, out: &mut impl Write) -> io::Result<()> {
    if let Some(cwd) = paths.cwd.as_deref() {
        let start = Instant::now();
        let info = git::resolve(
            cwd,
            GitOptions {
                detached: DetachedMode::TagOrSha,
                show_state: true,
            },
        );
        let elapsed_us = start.elapsed().as_micros();
        match info {
            Some(g) => {
                let head = match g.head {
                    GitHead::Branch(b) => format!("branch '{b}'"),
                    GitHead::Ref(r) => format!("ref '{r}'"),
                    GitHead::Detached {
                        short_sha,
                        tag: Some(t),
                    } => format!("detached {short_sha} (tag {t})"),
                    GitHead::Detached {
                        short_sha,
                        tag: None,
                    } => format!("detached {short_sha}"),
                };
                let wt = g
                    .worktree
                    .as_deref()
                    .map(|name| format!(" [worktree: {name}]"))
                    .unwrap_or_default();
                let state = g
                    .state
                    .map(|s| format!(" [{}]", s.as_str()))
                    .unwrap_or_default();
                writeln!(out, "git: {head}{wt}{state} ({elapsed_us} us)")?;
            }
            None => {
                writeln!(
                    out,
                    "git: not inside a git repository ({}, {elapsed_us} us)",
                    cwd.display()
                )?;
            }
        }
    } else {
        writeln!(out, "git: unavailable (could not determine cwd)")?;
    }
    Ok(())
}

/// Read-only, never prints secrets or emails.
fn report_harnesses(paths: &DoctorPaths, cfg: &Config, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "harnesses:")?;
    inspect_json_statusline("antigravity (settings)", paths.agy_settings.as_deref(), out)?;
    inspect_json_statusline(
        "antigravity (shared-settings)",
        paths.agy_shared_settings.as_deref(),
        out,
    )?;
    inspect_json_statusline("claude", paths.claude_settings.as_deref(), out)?;
    if let Some(work) = paths.claude_work_settings.as_deref()
        && work.exists()
    {
        inspect_json_statusline("claude-work", Some(work), out)?;
    }
    inspect_codex(cfg, paths.codex_config.as_deref(), out)?;
    inspect_file_presence("hrdr", paths.hrdr_config.as_deref(), out)?;
    Ok(())
}

fn inspect_json_statusline(
    label: &str,
    path: Option<&Path>,
    out: &mut impl Write,
) -> io::Result<()> {
    let Some(p) = path else {
        return writeln!(out, "  {label}: unresolved");
    };
    let file = match File::open(p) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return writeln!(out, "  {label}: {} (not found)", p.display());
        }
        Err(err) => {
            return writeln!(out, "  {label}: {} (unreadable: {err})", p.display());
        }
    };
    let mut raw = String::new();
    if file
        .take(CONFIG_MAX_BYTES + 1)
        .read_to_string(&mut raw)
        .is_err()
    {
        return writeln!(out, "  {label}: {} (unreadable)", p.display());
    }
    if raw.len() as u64 > CONFIG_MAX_BYTES {
        return writeln!(
            out,
            "  {label}: {} (exceeds {} bytes)",
            p.display(),
            CONFIG_MAX_BYTES
        );
    }
    let status = match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(val) => {
            let sl = val.get("statusLine").or_else(|| val.get("status_line"));
            match sl {
                Some(v) if json_mentions_hudr(v) => "found, statusLine references hudr",
                Some(_) => "found, statusLine configured (non-hudr)",
                None => "found, no statusLine configured",
            }
        }
        Err(_) => "found, invalid JSON",
    };
    writeln!(out, "  {label}: {} ({status})", p.display())
}

fn json_mentions_hudr(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::String(s) => s.contains("hudr"),
        serde_json::Value::Object(map) => map.values().any(json_mentions_hudr),
        serde_json::Value::Array(arr) => arr.iter().any(json_mentions_hudr),
        _ => false,
    }
}

fn inspect_codex(cfg: &Config, path: Option<&Path>, out: &mut impl Write) -> io::Result<()> {
    let Some(p) = path else {
        return writeln!(out, "  codex: unresolved");
    };
    let spec = codex::build_codex_status_line(cfg);
    match codex::load_codex_document(p) {
        Ok(None) => {
            writeln!(out, "  codex: {} (not found)", p.display())?;
        }
        Ok(Some(doc)) => match codex::check_document(&doc, &spec) {
            None => writeln!(out, "  codex: {} (in sync)", p.display())?,
            Some(reason) => writeln!(out, "  codex: {} (drifted: {reason})", p.display())?,
        },
        Err(err) => {
            writeln!(out, "  codex: {} (error: {err})", p.display())?;
        }
    }
    writeln!(
        out,
        "    note: shell -c 'tui.status_line=...' flags override config.toml at runtime"
    )?;
    if !spec.omitted.is_empty() {
        let names: Vec<&'static str> = spec.omitted.iter().map(|s| s.as_str()).collect();
        writeln!(
            out,
            "    note: segments with no Codex equivalent omitted: {}",
            names.join(", ")
        )?;
    }
    Ok(())
}

/// Report where render warnings and errors are logged, and whether any were.
fn inspect_log(path: Option<&Path>, out: &mut impl Write) -> io::Result<()> {
    let Some(p) = path else {
        return writeln!(out, "log: unresolved");
    };
    match std::fs::metadata(p) {
        Ok(meta) => writeln!(out, "log: {} ({} bytes)", p.display(), meta.len()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            writeln!(out, "log: {} (nothing logged)", p.display())
        }
        Err(err) => writeln!(out, "log: {} (unreadable: {err})", p.display()),
    }
}

fn inspect_file_presence(label: &str, path: Option<&Path>, out: &mut impl Write) -> io::Result<()> {
    let Some(p) = path else {
        return writeln!(out, "  {label}: unresolved");
    };
    if p.exists() {
        writeln!(out, "  {label}: {} (found)", p.display())
    } else {
        writeln!(out, "  {label}: {} (not found)", p.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn doctor_reports_shared_settings_claude_work_and_codex_sync_state() {
        let tmp = tempfile::tempdir().unwrap();
        let agy_shared = tmp.path().join("shared-settings.json");
        fs::write(
            &agy_shared,
            r#"{"statusLine":{"command":"hudr"},"email":"secret@example.com"}"#,
        )
        .unwrap();

        let claude_work = tmp.path().join("claude-work-settings.json");
        fs::write(
            &claude_work,
            r#"{"statusLine":{"type":"command","command":"hudr"}}"#,
        )
        .unwrap();

        let codex_cfg = tmp.path().join("codex-config.toml");
        fs::write(&codex_cfg, "[tui]\nstatus_line = [\"model\"]\n").unwrap();

        let paths = DoctorPaths {
            hudr_config: Some(tmp.path().join("missing-hudr.toml")),
            cwd: Some(tmp.path().to_path_buf()),
            agy_settings: Some(tmp.path().join("missing-settings.json")),
            agy_shared_settings: Some(agy_shared),
            claude_settings: Some(tmp.path().join("missing-claude.json")),
            claude_work_settings: Some(claude_work),
            codex_config: Some(codex_cfg),
            hrdr_config: Some(tmp.path().join("missing-hrdr.toml")),
        };

        let mut out = Vec::new();
        let ok = run_doctor_with(&paths, &mut out).unwrap();
        assert!(ok);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("using defaults"));
        assert!(text.contains("color = \"auto\" lowers truecolor to 256 colors"));
        assert!(text.contains("antigravity (shared-settings)"));
        assert!(text.contains("statusLine references hudr"));
        assert!(text.contains("claude-work"));
        assert!(text.contains("drifted:"));
        assert!(text.contains("omitted: subagents"));
        assert!(!text.contains("secret@example.com"));
    }

    #[test]
    fn doctor_notes_antigravity_256_colors_only_for_auto_color() {
        let tmp = tempfile::tempdir().unwrap();
        let hudr_cfg = tmp.path().join("hudr.toml");
        fs::write(&hudr_cfg, "color = \"always\"\n").unwrap();

        let paths = DoctorPaths {
            hudr_config: Some(hudr_cfg),
            cwd: Some(tmp.path().to_path_buf()),
            ..DoctorPaths::default()
        };

        let mut out = Vec::new();
        assert!(run_doctor_with(&paths, &mut out).unwrap());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("color=Always"));
        assert!(!text.contains("lowers truecolor"));
    }

    #[test]
    fn doctor_reports_the_log_path_and_whether_anything_was_logged() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("hudr.log");
        let report = |path: Option<&Path>| {
            let mut out = Vec::new();
            inspect_log(path, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };

        assert_eq!(
            report(Some(&log)),
            format!("log: {} (nothing logged)\n", log.display())
        );
        fs::write(&log, "12345").unwrap();
        assert_eq!(
            report(Some(&log)),
            format!("log: {} (5 bytes)\n", log.display())
        );
        assert_eq!(report(None), "log: unresolved\n");
    }

    #[test]
    fn doctor_returns_false_on_invalid_hudr_config_and_reports_malformed_codex() {
        let tmp = tempfile::tempdir().unwrap();
        let bad_hudr = tmp.path().join("hudr.toml");
        fs::write(&bad_hudr, "theme = [invalid\n").unwrap();

        let bad_codex = tmp.path().join("codex.toml");
        fs::write(&bad_codex, "[tui\nstatus_line = broken\n").unwrap();

        let paths = DoctorPaths {
            hudr_config: Some(bad_hudr),
            cwd: Some(tmp.path().to_path_buf()),
            codex_config: Some(bad_codex),
            ..DoctorPaths::default()
        };

        let mut out = Vec::new();
        let ok = run_doctor_with(&paths, &mut out).unwrap();
        assert!(!ok, "invalid hudr config should return Ok(false)");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("config: ERROR:"));
        assert!(text.contains("codex:") && text.contains("error:"));
    }

    #[test]
    fn doctor_reports_config_and_sibling_layout_states() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        let layout_path = tmp.path().join("layout.toml");

        let run = || {
            let paths = DoctorPaths {
                hudr_config: Some(cfg_path.clone()),
                cwd: Some(tmp.path().to_path_buf()),
                ..DoctorPaths::default()
            };
            let mut out = Vec::new();
            let ok = run_doctor_with(&paths, &mut out).unwrap();
            (ok, String::from_utf8(out).unwrap())
        };

        // 1. `config.toml` only: no `layout:` line.
        fs::write(&cfg_path, "theme = \"nord\"\n").unwrap();
        let (ok, text) = run();
        assert!(ok, "{text}");
        assert!(text.contains(&format!("config: {} (found, valid)", cfg_path.display())));
        assert!(!text.contains("layout:"), "{text}");

        // 2. `config.toml` + sibling `layout.toml`: both lines present.
        fs::write(&layout_path, "preset = \"two-line\"\n").unwrap();
        let (ok, text) = run();
        assert!(ok, "{text}");
        assert!(text.contains(&format!("config: {} (found, valid)", cfg_path.display())));
        assert!(text.contains(&format!(
            "layout: {} (found, active)",
            layout_path.display()
        )));

        // 3. Sibling `layout.toml` alone without `config.toml`.
        fs::remove_file(&cfg_path).unwrap();
        let (ok, text) = run();
        assert!(ok, "{text}");
        assert!(text.contains(&format!(
            "config: {} (not found, using defaults)",
            cfg_path.display()
        )));
        assert!(text.contains(&format!(
            "layout: {} (found, active)",
            layout_path.display()
        )));

        // 4. Malformed sibling `layout.toml` alone: `layout: ERROR:` and `ok == false`.
        fs::write(&layout_path, "preset = [broken\n").unwrap();
        let (ok, text) = run();
        assert!(!ok, "{text}");
        assert!(text.contains("layout: ERROR:"), "{text}");
        assert!(!text.contains("config: ERROR:"), "{text}");

        // 5. Valid `config.toml` + malformed sibling `layout.toml`: `layout: ERROR:`.
        fs::write(&cfg_path, "theme = \"nord\"\n").unwrap();
        let (ok, text) = run();
        assert!(!ok, "{text}");
        assert!(text.contains("layout: ERROR:"), "{text}");
        assert!(!text.contains("config: ERROR:"), "{text}");

        // 6. Malformed `config.toml` + valid sibling `layout.toml`: `config: ERROR:`.
        fs::write(&cfg_path, "theme = [broken\n").unwrap();
        fs::write(&layout_path, "preset = \"two-line\"\n").unwrap();
        let (ok, text) = run();
        assert!(!ok, "{text}");
        assert!(text.contains("config: ERROR:"), "{text}");
        assert!(!text.contains("layout: ERROR:"), "{text}");
    }
}
