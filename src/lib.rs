//! `hudr` — fast (<2 ms), zero-fork, cross-platform LLM statusline renderer.

#![forbid(unsafe_code)]

use std::io::{self, Read, Write};

pub mod cli;
pub mod format;
pub mod git;
pub mod paths;
pub mod state;

/// Maximum bytes read from `stdin` on a render invocation (1 MiB).
pub const MAX_STDIN_BYTES: u64 = 1024 * 1024;

/// Phase 01 scaffold placeholder for the render pipeline.
///
/// Drains up to [`MAX_STDIN_BYTES`] from `stdin` without spawning subprocesses
/// and writes a blank status line (`\n`) to `stdout`. Replaced by harness JSON
/// ingestion, direct `.git` resolution, and ANSI rendering in Phases 02–03.
pub fn run_render_scaffold(
    stdin: impl Read,
    stdout: &mut impl Write,
    _args: &cli::RenderArgs,
) -> io::Result<()> {
    let mut buf = Vec::new();
    stdin.take(MAX_STDIN_BYTES).read_to_end(&mut buf)?;
    stdout.write_all(b"\n")
}
