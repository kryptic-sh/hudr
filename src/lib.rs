//! `hudr` — fast, zero-fork, cross-platform statusline renderer for LLM tools.

#![forbid(unsafe_code)]

#[cfg(feature = "cli")]
use std::fmt;
#[cfg(feature = "cli")]
use std::io;
#[cfg(feature = "cli")]
use std::io::{
    Read,
    Write,
};
#[cfg(feature = "cli")]
use std::path::Path;

pub mod claude;
/// Command-line parsing, completions and man pages; needs the `cli` feature.
#[cfg(feature = "cli")]
pub mod cli;
/// Codex `config.toml` synchronisation; needs the `cli` feature (`toml_edit`).
#[cfg(feature = "cli")]
pub mod codex;
pub mod config;
/// The `hudr doctor` diagnostic subcommand; needs the `cli` feature.
#[cfg(feature = "cli")]
pub mod doctor;
pub mod format;
pub mod git;
pub mod logfile;
pub mod paths;
/// The `hudr preview` sample payloads; needs the `cli` feature.
#[cfg(feature = "cli")]
pub mod preview;
pub mod render;
pub mod segments;
pub mod state;
pub mod theme;

/// Maximum bytes read from `stdin` on a render invocation (1 MiB).
pub const MAX_STDIN_BYTES: u64 = 1024 * 1024;

/// Dropped payload fields named in [`dropped_fields_warning`]; the rest are
/// counted.
const MAX_REPORTED_FIELDS: usize = 5;

/// Characters of each dropped field's path shown in [`dropped_fields_warning`];
/// a longer path is cut and ends in `…`.
const MAX_REPORTED_FIELD_CHARS: usize = 80;

/// Top-level error returned by [`run_render_from_reader`] and
/// [`run_render_reporting`].
#[cfg(feature = "cli")]
#[derive(Debug)]
pub enum RenderError {
    Io(io::Error),
    Config(config::ConfigError),
    Json(serde_json::Error),
}

#[cfg(feature = "cli")]
impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Config(err) => write!(f, "{err}"),
            Self::Json(err) => write!(f, "invalid stdin JSON: {err}"),
        }
    }
}

#[cfg(feature = "cli")]
impl std::error::Error for RenderError {}

#[cfg(feature = "cli")]
impl From<io::Error> for RenderError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

#[cfg(feature = "cli")]
impl From<config::ConfigError> for RenderError {
    fn from(err: config::ConfigError) -> Self {
        Self::Config(err)
    }
}

#[cfg(feature = "cli")]
impl From<serde_json::Error> for RenderError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

/// Read harness JSON from `stdin`, load `~/.config/hudr/config.toml` (or
/// defaults), resolve Git metadata directly from disk, and write the rendered
/// ANSI status bar to `stdout`. For a Claude Code payload it also reads the
/// configured auto-compact window ([`claude::auto_compact_window`]).
///
/// Payload fields of the wrong type are dropped without a word; use
/// [`run_render_reporting`] to learn which.
#[cfg(feature = "cli")]
pub fn run_render_from_reader(
    stdin: impl Read,
    stdout: &mut impl Write,
    args: &cli::RenderArgs,
) -> Result<(), RenderError> {
    run_render_reporting(stdin, stdout, args).map(|_| ())
}

/// [`run_render_from_reader`], also returning the paths of the payload fields
/// dropped for having the wrong type (see
/// [`state::ingest_bytes_reporting`]); the status bar still renders without
/// them.
#[cfg(feature = "cli")]
pub fn run_render_reporting(
    stdin: impl Read,
    stdout: &mut impl Write,
    args: &cli::RenderArgs,
) -> Result<Vec<String>, RenderError> {
    let overrides = args.overrides();
    let cfg = load_render_config(args.config.as_deref(), &overrides)?;
    let buf = read_stdin(stdin)?;
    let ingest_opts = cfg.ingest_options(overrides.harness);
    let (hud_state, dropped) = state::ingest_bytes_reporting_with_compact_window(
        &buf,
        &ingest_opts,
        claude::auto_compact_window,
    )?;
    let rendered = render::render(&hud_state, &cfg, args.width);
    stdout.write_all(rendered.as_bytes())?;
    Ok(dropped)
}

/// [`run_render_reporting`] that never fails, for harnesses that mishandle
/// stderr or a failing statusline command: it renders what it can and returns
/// every problem as a one-line message for a log, empty when there was none.
///
/// A config that cannot be loaded falls back to the defaults (with the CLI
/// overrides still applied); stdin that cannot be read or is not a JSON
/// payload renders as an empty payload, which is a blank status line; dropped
/// payload fields are reported with [`dropped_fields_warning`].
#[cfg(feature = "cli")]
pub fn run_render_best_effort(
    stdin: impl Read,
    stdout: &mut impl Write,
    args: &cli::RenderArgs,
) -> Vec<String> {
    let mut problems = Vec::new();
    let overrides = args.overrides();
    let cfg = load_render_config(args.config.as_deref(), &overrides).unwrap_or_else(|err| {
        let err = err.to_string();
        problems.push(format!(
            "{}; rendered with the default config",
            err.trim_end()
        ));
        let mut cfg = config::Config::default();
        cfg.apply_overrides(&overrides);
        cfg
    });
    let buf = read_stdin(stdin).unwrap_or_else(|err| {
        problems.push(format!(
            "{}; rendered without the payload",
            RenderError::Io(err)
        ));
        Vec::new()
    });
    let ingest_opts = cfg.ingest_options(overrides.harness);
    let (hud_state, dropped) = state::ingest_bytes_reporting_with_compact_window(
        &buf,
        &ingest_opts,
        claude::auto_compact_window,
    )
    .or_else(|err| {
        problems.push(format!(
            "{}; rendered without the payload",
            RenderError::Json(err)
        ));
        state::ingest_bytes_reporting(b"", &ingest_opts)
    })
    .unwrap_or_default();
    if !dropped.is_empty() {
        problems.push(dropped_fields_warning(&dropped));
    }
    let rendered = render::render(&hud_state, &cfg, args.width);
    if let Err(err) = stdout.write_all(rendered.as_bytes()) {
        problems.push(format!("writing the status bar: {}", RenderError::Io(err)));
    }
    problems
}

/// The config a render uses: the file `config` or the environment points at
/// (or the defaults when there is none), with `overrides` applied.
#[cfg(feature = "cli")]
fn load_render_config(
    config: Option<&Path>,
    overrides: &config::ConfigOverrides,
) -> Result<config::Config, config::ConfigError> {
    let cfg_path = paths::hudr_config_path(config);
    let (mut cfg, _) = config::Config::load_from(cfg_path.as_deref())?;
    cfg.apply_overrides(overrides);
    Ok(cfg)
}

/// Harness JSON from `stdin`, at most [`MAX_STDIN_BYTES`] of it.
#[cfg(feature = "cli")]
fn read_stdin(stdin: impl Read) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(2048);
    stdin.take(MAX_STDIN_BYTES).read_to_end(&mut buf)?;
    Ok(buf)
}

/// A one-line warning naming `dropped` payload fields. Only the first few are
/// named, the rest counted, and a very long path is cut short, so a payload
/// full of bad fields or long keys cannot flood the log.
pub fn dropped_fields_warning(dropped: &[String]) -> String {
    let shown = &dropped[..dropped.len().min(MAX_REPORTED_FIELDS)];
    let names: Vec<String> = shown
        .iter()
        .map(
            |path| match path.char_indices().nth(MAX_REPORTED_FIELD_CHARS) {
                Some((cut, _)) => format!("{}…", &path[..cut]),
                None => path.clone(),
            },
        )
        .collect();
    let mut warning = format!(
        "ignored payload fields of the wrong type: {}",
        names.join(", ")
    );
    let hidden = dropped.len() - shown.len();
    if hidden > 0 {
        warning.push_str(&format!(" and {hidden} more"));
    }
    warning
}

#[cfg(all(test, feature = "cli"))]
mod tests {
    use super::*;

    /// Render args with plain output and the config at `config`.
    fn plain_args(config: std::path::PathBuf) -> cli::RenderArgs {
        cli::RenderArgs {
            config: Some(config),
            color: Some(cli::ColorArg::Never),
            icons: Some(cli::IconsArg::Ascii),
            ..cli::RenderArgs::default()
        }
    }

    #[test]
    fn best_effort_render_reports_nothing_for_a_good_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let args = plain_args(tmp.path().join("missing.toml"));
        let mut out = Vec::new();
        let problems = run_render_best_effort(&br#"{"model":"gem"}"#[..], &mut out, &args);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(String::from_utf8(out).unwrap().contains("mdl:gem"));
    }

    #[test]
    fn best_effort_render_falls_back_to_defaults_for_a_broken_config() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("hudr.toml");
        std::fs::write(&cfg, "theme = [broken\n").unwrap();
        let mut out = Vec::new();
        let problems =
            run_render_best_effort(&br#"{"model":"gem"}"#[..], &mut out, &plain_args(cfg));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("invalid TOML in "), "{problems:?}");
        assert!(problems[0].ends_with("`]`; rendered with the default config"));
        // The CLI overrides still apply: plain text, ASCII icons.
        assert!(String::from_utf8(out).unwrap().contains("mdl:gem"));
    }

    #[test]
    fn best_effort_render_renders_an_empty_payload_for_bad_stdin() {
        let tmp = tempfile::tempdir().unwrap();
        let args = plain_args(tmp.path().join("missing.toml"));
        let mut out = Vec::new();
        let problems = run_render_best_effort(&b"{not json"[..], &mut out, &args);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("invalid stdin JSON: "));
        assert!(problems[0].ends_with("; rendered without the payload"));
        assert_eq!(out, b"\n");

        struct Unreadable;
        impl Read for Unreadable {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("gone"))
            }
        }
        let mut out = Vec::new();
        let problems = run_render_best_effort(Unreadable, &mut out, &args);
        assert_eq!(problems, ["I/O error: gone; rendered without the payload"]);
        assert_eq!(out, b"\n");
    }

    #[test]
    fn best_effort_render_reports_dropped_fields_and_a_failed_write() {
        let tmp = tempfile::tempdir().unwrap();
        let args = plain_args(tmp.path().join("missing.toml"));
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("closed"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let problems = run_render_best_effort(
            &br#"{"model":"gem","terminal_width":"wide"}"#[..],
            &mut Closed,
            &args,
        );
        assert_eq!(
            problems,
            [
                "ignored payload fields of the wrong type: terminal_width",
                "writing the status bar: I/O error: closed",
            ]
        );
    }

    #[test]
    fn dropped_fields_warning_names_a_bounded_number_of_fields() {
        let fields = |n: usize| (0..n).map(|i| format!("f{i}")).collect::<Vec<_>>();
        assert_eq!(
            dropped_fields_warning(&fields(2)),
            "ignored payload fields of the wrong type: f0, f1"
        );
        let many = dropped_fields_warning(&fields(MAX_REPORTED_FIELDS + 3));
        assert!(many.ends_with(&format!("f{} and 3 more", MAX_REPORTED_FIELDS - 1)));
        assert!(!many.contains(&format!("f{MAX_REPORTED_FIELDS}")));

        let long = "é".repeat(MAX_REPORTED_FIELD_CHARS + 1);
        let cut = dropped_fields_warning(&[long]);
        assert!(cut.ends_with(&format!("{}…", "é".repeat(MAX_REPORTED_FIELD_CHARS))));
        let exact = "é".repeat(MAX_REPORTED_FIELD_CHARS);
        assert!(
            dropped_fields_warning(std::slice::from_ref(&exact)).ends_with(&format!(": {exact}"))
        );
    }
}

/// The clap-free library path: what a consumer with `default-features = false`
/// does — load a config file, ingest a payload, render it. Deliberately uses
/// only `config`, `state` and `render`, so it compiles and passes with the `cli`
/// feature off.
#[cfg(test)]
mod library_api_tests {
    use crate::config::Config;
    use crate::theme::{
        ColorMode,
        IconMode,
    };
    use crate::{
        render,
        state,
    };

    #[test]
    fn load_ingest_and_render_a_payload_without_the_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.toml");
        std::fs::write(&path, "color = \"never\"\nicons = \"ascii\"\n").unwrap();

        let (cfg, _) = Config::load_from(Some(&path)).unwrap();
        assert_eq!(cfg.color, ColorMode::Never);
        assert_eq!(cfg.icons, IconMode::Ascii);

        let hud_state = state::ingest_bytes(
            br#"{"model":"gem","terminal_width":100}"#,
            &cfg.ingest_options(None),
        )
        .unwrap();
        let line = render::render(&hud_state, &cfg, Some(80));
        assert!(line.contains("mdl:gem"), "{line:?}");
        assert!(
            !line.contains('\x1b'),
            "plain text config emitted ANSI: {line:?}"
        );
    }

    #[test]
    fn quota_gauge_flows_through_the_public_config_api() {
        use crate::config::QuotaGauge;
        use crate::theme::ResolvedColorMode;

        let mut cfg = Config::parse_str(
            "icons = \"none\"\n[layout]\nleft = [\"quota\"]\nright = []\n",
            None,
        )
        .unwrap();
        let reference_cfg = Config::parse_str(
            "icons = \"none\"\n[layout]\nleft = [\"quota\"]\nright = []\n[segments.quota]\ngauge = \"used\"\n",
            None,
        )
        .unwrap();
        let payload = br#"{"model":"gem","quota":{"gemini-5h":{"remaining_fraction":0.25}}}"#;
        let hud_state = state::ingest_bytes(payload, &cfg.ingest_options(None)).unwrap();

        let plain_before = render::render_with(&hud_state, &cfg, ResolvedColorMode::None, Some(80));
        let colored_before =
            render::render_with(&hud_state, &cfg, ResolvedColorMode::TrueColor, Some(80));

        let table: toml::Value = toml::from_str("[segments.quota]\ngauge = \"used\"").unwrap();
        cfg.apply_value(&table).unwrap();
        assert_eq!(cfg.segments.quota.gauge, QuotaGauge::Used);

        let plain_after = render::render_with(&hud_state, &cfg, ResolvedColorMode::None, Some(80));
        let colored_after =
            render::render_with(&hud_state, &cfg, ResolvedColorMode::TrueColor, Some(80));

        assert_eq!(plain_before, plain_after);
        assert!(plain_before.contains("gem 5h 25%"), "{plain_before:?}");
        assert_ne!(colored_before, colored_after);
        assert_eq!(
            colored_after,
            render::render_with(
                &hud_state,
                &reference_cfg,
                ResolvedColorMode::TrueColor,
                Some(80)
            )
        );
    }
}
