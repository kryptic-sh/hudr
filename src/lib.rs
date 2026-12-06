//! `hudr` — fast (<2 ms), zero-fork, cross-platform LLM statusline renderer.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::{self, Read, Write};

pub mod cli;
pub mod codex;
pub mod config;
pub mod doctor;
pub mod format;
pub mod git;
pub mod paths;
pub mod preview;
pub mod render;
pub mod segments;
pub mod state;
pub mod theme;

/// Maximum bytes read from `stdin` on a render invocation (1 MiB).
pub const MAX_STDIN_BYTES: u64 = 1024 * 1024;

/// Dropped payload fields named in the stderr warning; the rest are counted.
const MAX_REPORTED_FIELDS: usize = 5;

/// Characters of each dropped field's path shown in the stderr warning; a
/// longer path is cut and ends in `…`.
const MAX_REPORTED_FIELD_CHARS: usize = 80;

/// Top-level error returned by [`run_render_from_reader`].
#[derive(Debug)]
pub enum RenderError {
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

impl std::error::Error for RenderError {}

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
/// ANSI status bar to `stdout`.
///
/// Payload fields dropped for having the wrong type are named in one warning
/// line on the process's stderr; the status bar still renders.
pub fn run_render_from_reader(
    stdin: impl Read,
    stdout: &mut impl Write,
    args: &cli::RenderArgs,
) -> Result<(), RenderError> {
    let cfg_path = paths::hudr_config_path(args.config.as_deref());
    let (mut cfg, _) = config::Config::load_from(cfg_path.as_deref())?;
    cfg.apply_cli_overrides(args);

    let harness_override = match args.harness {
        cli::HarnessArg::Auto => None,
        cli::HarnessArg::Agy => Some(state::HarnessKind::Antigravity),
        cli::HarnessArg::Claude => Some(state::HarnessKind::Claude),
        cli::HarnessArg::Hrdr => Some(state::HarnessKind::Hrdr),
        cli::HarnessArg::Codex => Some(state::HarnessKind::Codex),
        cli::HarnessArg::Generic => Some(state::HarnessKind::Generic),
    };

    let mut buf = Vec::with_capacity(2048);
    stdin.take(MAX_STDIN_BYTES).read_to_end(&mut buf)?;

    let ingest_opts = cfg.ingest_options(harness_override);
    let (hud_state, dropped) = state::ingest_bytes_reporting(&buf, &ingest_opts)?;
    if !dropped.is_empty() {
        // Best effort: a closed stderr must not cost the status bar.
        let _ = writeln!(io::stderr(), "{}", dropped_fields_warning(&dropped));
    }
    let rendered = render::render(&hud_state, &cfg, args.width);
    stdout.write_all(rendered.as_bytes())?;
    Ok(())
}

/// The stderr warning naming `dropped` payload fields, at most
/// [`MAX_REPORTED_FIELDS`] of them, each cut to [`MAX_REPORTED_FIELD_CHARS`],
/// so a payload full of bad fields or long keys cannot flood stderr.
fn dropped_fields_warning(dropped: &[String]) -> String {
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
        "hudr: ignored payload fields of the wrong type: {}",
        names.join(", ")
    );
    let hidden = dropped.len() - shown.len();
    if hidden > 0 {
        warning.push_str(&format!(" and {hidden} more"));
    }
    warning
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_fields_warning_names_a_bounded_number_of_fields() {
        let fields = |n: usize| (0..n).map(|i| format!("f{i}")).collect::<Vec<_>>();
        assert_eq!(
            dropped_fields_warning(&fields(2)),
            "hudr: ignored payload fields of the wrong type: f0, f1"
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
