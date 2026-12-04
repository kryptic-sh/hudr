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
    let hud_state = state::ingest_bytes(&buf, &ingest_opts)?;
    let rendered = render::render(&hud_state, &cfg, args.width);
    stdout.write_all(rendered.as_bytes())?;
    Ok(())
}
