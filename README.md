# hudr

Fast, zero-fork, cross-platform statusline renderer for LLM tools.

[![license: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Reads harness JSON state from `stdin`, resolves Git branch and worktree metadata
directly from disk with zero subprocess spawns, and writes a width-adaptive ANSI
status bar to `stdout`. Configured via `~/.config/hudr/config.toml` with
TokyoNight defaults. Part of the [kryptic.sh](https://kryptic.sh) suite.

![hudr preview: status lines for Antigravity CLI, Claude Code, hrdr and Codex CLI](docs/images/preview.png)

_`hudr preview` with the default config; regenerate with
`scripts/screenshots.sh`._

## Features

- **Zero-fork, sub-millisecond render path:** pure Rust
  (`#![forbid(unsafe_code)]`), no shell or `git` subprocess spawns. Reads
  `.git/HEAD`, linked worktrees and submodules (`gitdir:`, `commondir`), and
  `packed-refs` directly from disk (~51 µs p50 in-process; ~303 µs on a
  10,000-line `packed-refs`).
- **Multi-harness support:**
  - **Antigravity CLI (`agy`):** `.product == "antigravity"`, `model.effort`
    (with duplicate effort-suffix stripping), `quota` (every bucket: Gemini and
    third-party models, 5-hour and weekly), `subagents`, `task_count`, and live
    `terminal_width`.
  - **Claude Code (`claude`):** `effort.level` (live session effort),
    `context_window`, `rate_limits` (5-hour and 7-day windows with reset times),
    and `cost`.
  - **`hrdr`:** native ingestion of `hrdr_app::StatusInputs` fields
    (`provider://model`, compaction thresholds, sandbox, session, TTFT, and the
    running background-command count).
  - **Codex CLI (`codex`):** `hudr codex sync` surgically updates
    `[tui].status_line` in `${CODEX_HOME:-~/.codex}/config.toml` via `toml_edit`
    without clobbering `[projects.*]` or comments, alongside a `stdin` JSON
    adapter and `hudr codex print --flags`.
- **Configurable TokyoNight / lualine bar:** 17 segments, Nerd Font / Unicode /
  ASCII / none icon sets, built-in palettes (`tokyonight`, `tokyonight-storm`,
  `classic`, `catppuccin-mocha`, `nord`), 24-bit RGB with automatic 256-color
  and `$NO_COLOR` fallback, filled / empty context gauge with threshold
  escalation, and `unicode-width` priority-drop truncation or wrapping.
- **Built-in diagnostics:** `hudr preview` renders sample payloads against your
  live config; `hudr doctor` validates config, benchmarks local `.git`
  discovery, and inspects harness integration read-only.

## Installation

### Cargo (crates.io)

```sh
cargo install hudr
```

### Homebrew (macOS, Apple Silicon)

```sh
brew install kryptic-sh/tap/hudr
```

### Scoop (Windows)

```powershell
scoop bucket add kryptic-sh https://github.com/kryptic-sh/scoop-bucket
scoop install kryptic-sh/hudr
```

### Arch Linux (AUR)

```sh
paru -S hudr-bin
# or
yay -S hudr-bin
```

Pre-built archives (`.tar.gz`, `.zip`, `.deb`, `.rpm`, `.apk`) for Linux
(`x86_64`, `aarch64`, gnu and musl), macOS (Apple Silicon), and Windows
(`x86_64`) are published on
[GitHub Releases](https://github.com/kryptic-sh/hudr/releases).

## Harness setup

### Antigravity CLI (`agy`)

Add to `~/.gemini/antigravity-cli/settings.json` (or `shared-settings.json`):

```json
{
  "statusLine": {
    "command": "hudr"
  }
}
```

### Claude Code

Add to `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`):

```json
{
  "statusLine": {
    "type": "command",
    "command": "hudr"
  }
}
```

If you set `padding` in Claude's `statusLine`, set `padding_cols` to twice that
value under `[layout]` in hudr's config, or, if you have a `layout.toml`, at its
top level instead: Claude Code takes it off both sides of the bar without
telling hudr ([details](docs/design.md#harness-payloads)). `layout.padding_cols`
narrows the bar under every harness that uses that config, not only Claude Code.

### Codex CLI

Sync `[tui].status_line` in `${CODEX_HOME:-~/.codex}/config.toml` directly from
your `hudr` config (preserving all comments and `[projects.*]` entries):

```sh
hudr codex sync
```

Check for drift in CI or dotfiles hooks with `hudr codex sync --check`, or print
`-c` shell-wrapper flags with `hudr codex print --flags`.

### `hrdr`

`hudr` natively ingests `hrdr` JSON status payloads (including `provider`,
`auto_compact_at`, `sandbox`, `session`, `ttft`, and `background_running`).
`subagents` is a list of sub-agents or their counts,
`{"running": 1, "total": 2}`, where `total` is optional. Either is shown with a
robot icon (the Nerd and Unicode sets) and the count of running sub-agents,
including a reported zero; without either there is no segment.

## Configuration

`hudr` works out of the box with embedded TokyoNight defaults and never writes a
config file unless you ask. To customize, create `~/.config/hudr/config.toml`
(or set `$HUDR_CONFIG` / `--config <PATH>`):

```toml
theme = "tokyonight" # tokyonight | tokyonight-storm | classic | catppuccin-mocha | nord
color = "auto"       # auto | always | 256 | never (auto: 256 under Antigravity)
icons = "nerd"       # nerd | unicode | ascii | none
separator = " | "

[layout]
preset = "split"     # split (default) | two-line
mode = "truncate"    # truncate | wrap
left = ["model", "effort", "dir", "git", "subagents", "background", "tasks"]
right = ["tokens_in", "tokens_out", "context", "quota"]

# Optional multi-line layout: when `[[layout.lines]]` is set, each entry renders
# on its own row and takes precedence over `left` and `right`:
# [[layout.lines]]
# left = ["dir", "git", "subagents", "background", "tasks"]
# right = ["tokens_in", "tokens_out", "context"]
# [[layout.lines]]
# left = ["model", "effort"]
# right = ["quota"]

[segments.dir]
style = "basename"   # basename | tilde | project_rel

[segments.quota]
gauge = "remaining"  # remaining | used (used fills the bar as quota is spent)
```

Omitting `left` or `right` under `[layout]` inherits that side from the active
`preset` (set `right = []` for a left-only bar).

To keep your layout separate from `config.toml`, place a sibling
`~/.config/hudr/layout.toml` in the same directory. It is loaded automatically
and replaces the whole `[layout]` table from `config.toml` (omitted keys use
layout defaults), even when `config.toml` does not exist. Top-level keys in
`layout.toml` match `[layout]`:

```toml
# ~/.config/hudr/layout.toml — switch to the built-in two-line preset:
preset = "two-line"
```

Or define custom rows directly in `layout.toml`:

```toml
[[lines]]
left = ["dir", "git", "subagents", "background", "tasks"]
right = ["tokens_in", "tokens_out", "context"]

[[lines]]
left = ["model", "effort"]
right = ["quota"]
```

`[segments.quota] gauge = "used"` fills the quota gauge as quota is spent;
percentages and warn/critical colors still track what remains.

Run `hudr preview` to inspect your theme and layout across sample payloads, and
`hudr doctor` to validate your config and harness integrations.

A render with stdin piped in (a harness running hudr with no subcommand) never
writes to stderr and always exits successfully: it renders what it can and notes
every problem in a log. A payload field of the wrong type is dropped, and so is
a config key it cannot use, which then has its default. In a list only the bad
entry goes, or the whole list if none is left, and of two limits the wrong way
round only as many as it takes. Of a config file that cannot be read at all, or
is not TOML, nothing is used: without `config.toml` the defaults hold, without
`layout.toml` the `[layout]` table of `config.toml`. A render command line it
rejects falls back to the default arguments (so a `--config` on it is ignored
too), and stdin that is not a JSON payload renders a blank status line.
Subcommands still report errors as usual: `hudr doctor` names a bad config key
among its other checks, and `preview` and `codex` refuse the config. The log is
`$HUDR_LOG`, else `$XDG_STATE_HOME/hudr/hudr.log`, else
`~/.local/state/hudr/hudr.log` (on every OS). `hudr doctor` shows the path.

## License

MIT — see [LICENSE](LICENSE).
