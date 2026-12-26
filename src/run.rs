//! The render behind the binary: harness JSON from stdin in, the status bar
//! out, and [`RenderError`] for what can fail on the way.

use std::fmt;
use std::io::{
    self,
    Read,
    Write,
};
use std::path::Path;

use crate::{
    STDIN_MAX_BYTES,
    claude,
    cli,
    config,
    dropped_fields_warning,
    paths,
    render,
    state,
};

/// Top-level error returned by [`run_render_from_reader`] and
/// [`run_render_reporting`].
#[derive(Debug)]
pub enum RenderError {
    /// Reading stdin or writing the status bar failed.
    Io(io::Error),
    Config(config::ConfigError),
    Json(serde_json::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Config(err) => write!(f, "{err}"),
            Self::Json(err) => write!(f, "invalid stdin JSON: {err}"),
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Config(err) => Some(err),
            Self::Json(err) => Some(err),
        }
    }
}

impl From<io::Error> for RenderError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<config::ConfigError> for RenderError {
    fn from(err: config::ConfigError) -> Self {
        Self::Config(err)
    }
}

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
///
/// # Errors
///
/// [`RenderError::Config`] if the config cannot be loaded, [`RenderError::Io`]
/// if reading `stdin` or writing to `stdout` fails and [`RenderError::Json`] if
/// [`state::ingest_bytes`] refuses the payload, which is cut at
/// [`STDIN_MAX_BYTES`].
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
///
/// # Errors
///
/// As [`run_render_from_reader`].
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
    // The default is never used: an empty payload always parses.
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
fn load_render_config(
    config: Option<&Path>,
    overrides: &config::ConfigOverrides,
) -> Result<config::Config, config::ConfigError> {
    let cfg_path = paths::hudr_config_path(config);
    let (mut cfg, _) = config::Config::load_from(cfg_path.as_deref())?;
    cfg.apply_overrides(overrides);
    Ok(cfg)
}

/// Harness JSON from `stdin`, at most [`STDIN_MAX_BYTES`] of it.
fn read_stdin(stdin: impl Read) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(2048);
    stdin.take(STDIN_MAX_BYTES).read_to_end(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    /// Render args with plain output, the config at `config` and a width of
    /// their own, so that `$COLUMNS` is not read.
    fn plain_args(config: std::path::PathBuf) -> cli::RenderArgs {
        cli::RenderArgs {
            config: Some(config),
            color: Some(cli::ColorArg::Never),
            icons: Some(cli::IconsArg::Ascii),
            width: Some(80),
            ..cli::RenderArgs::default()
        }
    }

    #[test]
    fn a_render_error_has_the_error_it_wraps_as_its_source() {
        let tmp = tempfile::tempdir().unwrap();
        let render = |stdin: &[u8], config: &Path| {
            run_render_from_reader(stdin, &mut Vec::new(), &plain_args(config.to_path_buf()))
                .unwrap_err()
        };

        let json = render(b"{not json", &tmp.path().join("missing.toml"));
        assert!(matches!(json, RenderError::Json(_)), "{json:?}");
        assert!(json.source().unwrap().is::<serde_json::Error>());

        // A directory cannot be read as a config file.
        let config = render(b"{}", tmp.path());
        assert!(matches!(config, RenderError::Config(_)), "{config:?}");
        assert!(config.source().unwrap().is::<config::ConfigError>());

        let io = RenderError::from(io::Error::other("gone"));
        assert!(io.source().unwrap().is::<io::Error>());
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
}
