# 04 — Codex `status_line` sync and diagnostic subcommands

Status: **planned**.

## Goal

Add `toml_edit` via `cargo add` to bridge `hudr`'s single
`~/.config/hudr/config.toml` to OpenAI Codex CLI — which configures its TUI
footer via `[tui].status_line` item arrays in `~/.codex/config.toml` (or `-c`
CLI overrides) rather than a shell command hook — while preserving every comment
and machine-local `[projects.*]` entry in the user's Codex config, and add
`hudr preview` and `hudr doctor` for zero-friction setup across all harnesses.

## Verified Codex upstream contract

Verified against `mxaddict/dotfiles/.codex/config.toml`, the `codex` shell
wrappers in `mxaddict/dotfiles`, and upstream `openai/codex`
(`codex-rs/tui/src/bottom_pane/status_line_setup.rs` and
`codex-rs/config/src/types.rs` on 2026-12-04):

- Codex reads `[tui].status_line` (ordered array of kebab-case `StatusLineItem`
  strings) and `[tui].status_line_use_colors` (`bool`, default `true`) from
  `${CODEX_HOME:-~/.codex}/config.toml` (overridable on the CLI via `-c`).
- Canonical `StatusLineItem` strings accepted by Codex: `model`,
  `model-with-reasoning`, `reasoning`, `provider`, `profile`, `current-dir`,
  `project-name`, `hostname`, `git-branch`, `pull-request-number`,
  `branch-changes`, `run-state`, `permissions`, `approval-mode`,
  `context-remaining`, `context-used`, `five-hour-limit`, `weekly-limit`,
  `codex-version`, `context-window-size`, `used-tokens`, `total-input-tokens`,
  `total-output-tokens`, `thread-credits`, `estimated-thread-cost`, `thread-id`,
  `fast-mode`, `daybreak`, `raw-output`, `thread-name`, `thread-title`,
  `workspace-headline`, `task-progress`.

## Segment-to-Codex mapping (`src/codex.rs`)

`hudr` walks the enabled segments in `config.layout.left` followed by
`config.layout.right` in order and maps each onto Codex's canonical item IDs
(customizable under `[codex]` in `~/.config/hudr/config.toml`):

| `hudr` segment | Enabled condition / `[codex]` option                     | Emitted Codex `tui.status_line` item(s)              |
| -------------- | -------------------------------------------------------- | ---------------------------------------------------- |
| `dir`          | `segments.dir.style == "basename"` / `"tilde"` (default) | `["current-dir"]`                                    |
| `dir`          | `segments.dir.style == "project_rel"`                    | `["project-name"]`                                   |
| `git`          | default (`codex.show_branch_changes == false`)           | `["git-branch"]`                                     |
| `git`          | `codex.show_branch_changes == true`                      | `["git-branch", "branch-changes"]`                   |
| `tokens_in`    | enabled                                                  | `["total-input-tokens"]`                             |
| `tokens_out`   | enabled                                                  | `["total-output-tokens"]`                            |
| `context`      | default (`codex.context_items`)                          | `["context-used", "context-window-size"]`            |
| `model`        | `effort` also enabled & `codex.combine_model_reasoning`  | `["model-with-reasoning"]` (`effort` deduplicated)   |
| `model`        | `effort` disabled or `combine_model_reasoning == false`  | `["model"]` (preceded by `"provider"` if configured) |
| `effort`       | standalone or `combine_model_reasoning == false`         | `["reasoning"]`                                      |
| `quota`        | enabled (`codex.include_quota == true`, default `false`) | `["five-hour-limit", "weekly-limit"]`                |
| `tasks`        | enabled (`codex.include_tasks == true`, default `false`) | `["task-progress"]`                                  |
| `cost`         | enabled                                                  | `["estimated-thread-cost"]`                          |
| `session`      | enabled                                                  | `["thread-name"]`                                    |
| `sandbox`      | enabled                                                  | `["permissions"]`                                    |
| `mode`         | enabled                                                  | `["run-state"]`                                      |
| `subagents`    | no Codex `StatusLineItem` equivalent                     | omitted (noted in `--verbose` / `doctor` output)     |
| `vim` / `ttft` | no Codex `StatusLineItem` equivalent                     | omitted (noted in `--verbose` / `doctor` output)     |

With `hudr`'s default segment order (`dir`, `git`, `tokens_in`, `tokens_out`,
`context`, `model`, `effort`) and `codex.include_quota = false`,
`codex.include_tasks = false`, `hudr codex sync` produces the exact array used
in `mxaddict/dotfiles`:

```toml
status_line = [
    "current-dir",
    "git-branch",
    "total-input-tokens",
    "total-output-tokens",
    "context-used",
    "context-window-size",
    "model-with-reasoning",
]
status_line_use_colors = true
```

`status_line_use_colors` is derived from `config.color != ColorMode::Never`
(overridable via `codex.use_colors`).

## Surgical `toml_edit` update & `krypt` workflow

1. **`hudr codex print [--flags]`:**
   - Default: prints the generated `[tui]` TOML block to `stdout` without
     reading or touching any Codex file.
   - `--flags`: prints
     `-c 'tui.status_line=[...]' -c 'tui.status_line_use_colors=...'` for users
     who prefer shell-wrapper CLI overrides.
2. **`hudr codex sync [--codex-config <PATH>] [--dry-run] [--check]`:**
   - Resolves target file via `--codex-config`, else `$CODEX_HOME/config.toml`,
     else `~/.codex/config.toml`.
   - Parses existing file with `toml_edit::DocumentMut` (or starts an empty
     document if the file does not exist yet).
   - Mutates **only** `doc["tui"]["status_line"]` (multiline formatted array
     matching existing indentation) and `doc["tui"]["status_line_use_colors"]`.
     Every comment, blank line, `[profiles.*]`, `[model_providers.*]`,
     `[tui.model_availability_nux]`, machine-local `[projects.*]`, `[notice]`,
     and `[mcp_servers.*]` entry stays byte-identical.
   - `--dry-run`: writes updated document to `stdout` without touching disk.
   - `--check`: exits `0` if target file already matches the generated
     `status_line` and `status_line_use_colors`, or exits `1` naming the drift.
   - Normal write: creates a unique sibling file in the target's parent
     directory via `OpenOptions::new().write(true).create_new(true)` (keyed by
     PID and monotonic counter, copying existing permissions when the target
     exists), flushes, and atomically replaces the target via `std::fs::rename`
     without needing `tempfile` as a runtime dependency.
   - **How this fits `krypt` dotfiles:** `.krypt/links.toml` in
     `mxaddict/dotfiles` intentionally does **not** link `.codex/config.toml` to
     `~/.codex/config.toml` because doing so would overwrite machine-local
     `[projects.*]` trust entries (which is why the `codex` shell functions in
     `config.fish` and `Microsoft.PowerShell_profile.ps1` had to pass
     `-c 'tui.status_line=...'` on every invocation). Running `hudr codex sync`
     in a `krypt` `post-setup` / `post-update` `[[hook]]` updates
     `[tui].status_line` in place inside `${HOME}/.codex/config.toml` while
     leaving `[projects.*]` untouched, allowing the hardcoded
     `-c 'tui.status_line=...'` wrapper flags to be retired cleanly.

## Diagnostic subcommands (`hudr preview` & `hudr doctor`)

- **`hudr preview [--harness agy|claude|hrdr|codex] [--width <COLS>]`:** renders
  realistic built-in sample payloads (normal, high-context warn,
  compaction-critical, active subagents + tasks, narrow 60-col terminal) using
  the user's live `~/.config/hudr/config.toml` so theme and segment tweaks can
  be inspected instantly without waiting on an LLM turn.
- **`hudr doctor`:**
  - Resolves and prints `hudr` config path (`found` vs `using defaults`) and
    validates it.
  - Checks git resolution in current working directory and prints detected
    branch/worktree and elapsed microseconds.
  - Checks harness integrations read-only (never printing secrets or emails):
    - Antigravity CLI: both `~/.gemini/antigravity-cli/settings.json` and
      `~/.gemini/antigravity-cli/shared-settings.json` (used via
      `agy --settings` in `mxaddict/dotfiles`).
    - Claude Code: `${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json` plus
      `~/.claude-work/settings.json` when present.
    - Codex CLI: `${CODEX_HOME:-~/.codex}/config.toml` `[tui].status_line` sync
      status (noting that `-c tui.status_line=...` shell flags take precedence
      at runtime if present).
    - `hrdr`: `~/.config/hrdr/config.toml`.

## Exit checks

1. Round-trip test over a fixture matching `dotfiles/.codex/config.toml`:
   running `hudr codex sync` with default `hudr` config produces zero diff
   against `[tui]` and preserves every `# Ollama profile` comment,
   `[projects.*]` table, and `[mcp_servers.blender]` section byte-for-byte.
2. Reordering or toggling segments in `hudr`'s `config.toml` updates
   `[tui].status_line` in lockstep; `--check` exits `1` before `sync` and `0`
   after `sync` (proven red first), and `hudr codex print --flags` emits valid
   `-c` overrides.
3. `hudr preview` and `hudr doctor` (covering `shared-settings.json` and
   `~/.claude-work`) run cleanly under sandboxed `$HOME`/`$XDG_CONFIG_HOME`, and
   `cargo machete` stays green.
