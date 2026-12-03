# hudr

Fast (<2 ms), zero-fork, cross-platform LLM statusline renderer in Rust.

[![license: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Reads harness JSON state from `stdin`, resolves Git branch and worktree metadata
directly from disk with zero subprocess spawns, and writes a width-adaptive ANSI
status bar to `stdout`. Configured via `~/.config/hudr/config.toml` with
TokyoNight defaults. Part of the [kryptic.sh](https://kryptic.sh) suite.

## Status

**Pre-release (planning scaffold).** Architecture, TOML configuration schema,
and build phases are specified in
[docs/plan/00-index.md](docs/plan/00-index.md); settled decisions and post-MVP
tasks live in [docs/backlog.md](docs/backlog.md). No binary release has been cut
yet.

## Planned design

- **Zero-fork, < 2 ms render path:** pure Rust (`#![forbid(unsafe_code)]`), no
  shell or `git` subprocess spawns. Reads `.git/HEAD`, linked worktrees and
  submodules (`gitdir:`, `commondir`), and `packed-refs` directly from disk.
- **Multi-harness support:**
  - **Antigravity CLI (`agy`):** `.product == "antigravity"`, `model.effort`
    (with duplicate effort-suffix stripping), `quota`, `subagents`,
    `task_count`, and live `terminal_width`.
  - **Claude Code (`claude`):** reads `effortLevel` from
    `${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json` when omitted from `stdin`
    JSON.
  - **`hrdr`:** native ingestion of `hrdr_app::StatusInputs` fields
    (`provider://model`, compaction thresholds, sandbox, session, TTFT).
  - **Codex CLI (`codex`):** `hudr codex sync` surgically updates
    `[tui].status_line` in `${CODEX_HOME:-~/.codex}/config.toml` via `toml_edit`
    without clobbering `[projects.*]` or comments, alongside a `stdin` JSON
    adapter.
- **Configurable TokyoNight / lualine bar:** segment order, Nerd Font / Unicode
  / ASCII icons, TokyoNight 24-bit RGB and classic 256-color presets, filled /
  empty context gauge with threshold escalation, `$NO_COLOR` support, and
  `unicode-width` priority-drop truncation to `terminal_width`.
- **Cross-platform:** Linux (`x86_64`, `aarch64`, gnu and musl), macOS (Apple
  Silicon and Intel), and Windows (`x86_64`).

## License

MIT — see `LICENSE` (added in Phase 01).
