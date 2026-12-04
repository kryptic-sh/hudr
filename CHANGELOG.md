# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Initial `hudr` crate scaffold, cross-platform XDG and harness path resolution
  (`src/paths.rs`), CLI surface (`--config`, `--width`, `--harness`, `--color`,
  `--icons`, `--completions`, `--man`, and planned `codex`/`preview`/`doctor`
  subcommands), and multi-OS CI checks.
- Unified harness JSON ingestion (`src/state.rs` for Antigravity CLI, Claude
  Code with `settings.json` `effortLevel` fallback, `hrdr`, Codex CLI, and
  generic payloads), zero-fork disk `.git` resolution (`src/git.rs`: `HEAD`,
  linked worktrees/`commondir`, `packed-refs` peeled tags, `reftable` `.invalid`
  guard), `u128`-backed `k`/`m`/`b` token formatting, and C0/C1/BiDi escape
  sanitization (`src/format.rs`).

[Unreleased]: https://github.com/kryptic-sh/hudr/commits/main
