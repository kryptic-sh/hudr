# hudr backlog

Open decisions, ordered post-MVP work, declined alternatives, and coverage notes
from the initial architecture and planning pass (2026-12-04). When an item
ships, delete it here rather than marking it done (`CHANGELOG.md` and `git log`
hold shipped history).

---

## Settled decisions (2026-12-04)

- **Cargo dependency set approved:** staged `cargo add` per phase so
  `cargo machete` stays green on every push — Phase 01: `clap` (`derive`),
  `clap_complete`, `clap_complete_nushell`, `clap_mangen`, dev `tempfile`; Phase
  02: `serde` (`derive`), `serde_json`; Phase 03: `toml` (`parse`, `serde`),
  `unicode-width`; Phase 04: `toml_edit`.
- **Path resolution (`src/paths.rs`):** use pure `std::env` (`$HOME` ->
  `$USERPROFILE` -> `std::env::home_dir()` with XDG-first `$XDG_CONFIG_HOME` /
  `~/.config/hudr`) and skip `hjkl-xdg` for now. Adding env-first `home_dir()`
  to `hjkl-xdg` and extracting it out of `hjkl` into a standalone crate is
  tracked in `kryptic-sh/hjkl` (`docs/backlog.md`) for later reuse.
- **Default theme:** `"tokyonight"` (24-bit RGB with automatic 256-color
  fallback on non-truecolor terminals); `"classic"` remains available as an
  opt-in preset using `statusline-command.sh`'s 256-color indices, except that
  its warn and critical gauge text uses 232 instead of 16 (base16 terminal
  themes repurpose `16..=21`; changed in 0.2.4).
- **`hrdr` statusbar wiring:** decided 2026-12-06 to link the `hudr` crate in
  `hrdr-app` (post-MVP item 1 below).

## Decided defaults

- **Quota visibility (`segments.quota.show_below_percent`) stays `100.0`:**
  every window the harness sends is shown, even barely used ones (Antigravity
  sends all four buckets on every payload). Considered and declined on
  2026-12-06: a `90.0` default (hide a window until a tenth of it is used) and
  `25.0` (only show it once low). Showing everything keeps the gauge draining in
  view; anyone wanting a quieter line sets the key in their own config.

---

## Post-MVP backlog

### 1. Wire `hrdr` (`kryptic-sh/hrdr`) to `hudr`

**Decided 2026-12-06: option 2, link the `hudr` crate in `hrdr-app`.** Not
started; the work is in `kryptic-sh/hrdr`, and needs `hudr` output mapped onto
ratatui spans (or a span-level `hudr` API). Background: inspected
`kryptic-sh/hrdr` (`crates/hrdr-app/src/status.rs` and
`crates/hrdr-tui/src/ui.rs`) on 2026-12-04: `hrdr` renders its status bar
in-process via `hrdr_app::status_sections` and `hrdr_tui::ui::draw_statusbar`,
while `hudr` already plans native `hrdr` `StatusInputs` JSON ingestion and a
crates.io library (`src/lib.rs`). Post-MVP options in `kryptic-sh/hrdr`:

1. Add an optional `statusline_command` setting to `hrdr-app`/`hrdr-tui` that
   pipes `StatusInputs` JSON to `hudr` and parses ANSI SGR spans onto the
   ratatui status row when set.
2. Depend on the `hudr` crate directly in `hrdr-app` so `hrdr` and external
   harnesses share `~/.config/hudr/config.toml` in-process with zero spawn
   overhead.
3. Keep `hrdr`'s internal renderer independent and use `hudr`'s `hrdr` adapter
   only for external wrappers/scripts.

### 2. Codex MCP `tui.status_line_provider` (`openai/codex`)

Verified in upstream `openai/codex` (`codex-rs/config/src/types.rs`,
`StatusLineSelection::Mcp(StatusLineProviderId)`) on 2026-12-04: in addition to
`[tui].status_line` item arrays, Codex has an MCP-backed status line provider
setting (`tui.status_line_provider`). Deferred: an MCP server is a long-lived
daemon, whereas `hudr codex sync` (`[tui].status_line`) + `hudr`'s stdin JSON
adapter needs no background process. Revisit `hudr mcp` only if Codex's MCP
status surface adds custom styling capabilities worth running an stdio server
for.

### 3. Fold `IconSet::quota_separator` into a constant at the next breaking release

Every icon mode sets it to `" "` since quota windows became separate padded
gauges, so the field no longer varies. It is a public field of a public struct
(`hudr::theme::IconSet`), so removing it breaks library callers; do it with the
next minor (breaking) release and keep the separator as a constant in
`src/segments.rs`.

---

## Considered and declined

- **Git working-tree dirty / ahead-behind counts:** declined 2026-12-06. Without
  spawning `git`, dirty counts mean stat'ing every tracked entry against the
  binary `.git/index`, which exceeds the `< 2 ms` budget on large repositories
  (worst on Windows NTFS); ahead/behind needs a commit walk, and a cached mode
  shows stale numbers. The segment shows the branch and in-progress state only.
- **Arbitrary shell-command segments (`command = "..."` per segment, Starship
  style):** declined. Spawning even one subprocess per render breaks the
  zero-fork design and the `< 2 ms` latency target (particularly MSYS2/Git Bash
  and PowerShell startup on Windows), and a slow command risks hitting
  Antigravity CLI's 5-second timeout and 30-consecutive-failure statusline
  circuit breaker.
- **`git2` (`libgit2`) or `gix` for branch resolution:** declined. Reading
  `.git/HEAD`, `gitdir:`, `commondir`, and `packed-refs` requires only compact,
  self-contained `std::fs` logic; pulling a C library or multi-crate Git stack
  slows builds, inflates binary size, and complicates `zigbuild` musl/gnu cross
  targets for capabilities `hudr` does not use.
- **`tokio` async runtime:** declined. `hudr` performs one synchronous
  `stdin -> disk -> stdout` pass and exits; an async runtime adds binary weight
  and thread-pool initialization overhead on the `< 2 ms` hot path.
- **`regex` crate for model-effort suffix stripping:** declined. Stripping a
  trailing case-insensitive `(low|medium|high|xhigh|max)` suffix from
  Antigravity's `model.display_name` is a fixed string suffix check; compiling
  DFA tables or linking `regex-automata` is pure startup and binary overhead for
  one fixed pattern.

- **Keeping the effort fallbacks that read harness config files, or making them
  opt-in:** declined 2026-12-06 and removed. Claude's `settings.json`
  `effortLevel` and Codex's `config.toml` `model_reasoning_effort` showed stale
  levels (Codex's ignored profiles, `-c` overrides and `/model` switches), and
  Claude Code (2.1.337+) leaves `effort` out on purpose for models without
  effort support. Cost accepted: Claude Code versions that predate the `stdin`
  `effort` field, and Codex payloads without effort, show no effort segment.

---

## Coverage and verification gaps

- **Log rotation race (`logfile::append` in `src/logfile.rs`):** two renders
  that both find the log full can both rotate it, so the second move replaces
  the just-rotated history with a one-line log. It needs two warnings or errors
  logged at the moment of rotation; a failed move is ignored and the line is
  still written. Not fixed: a lock file or rotate-after-write bookkeeping costs
  more than the history it would save.
- **Configured compact window vs. auto-compact turned off elsewhere
  (`claude::auto_compact_window`, `gauge_window` in `src/state.rs`):** hudr only
  sees `autoCompactEnabled` in the user `settings.json`. If auto-compact is off
  somewhere it does not read (project settings, a flag), early in a session the
  percentage agrees with both windows and the configured one wins, until usage
  grows enough to disagree. Accepted: the payload corrects it within a few
  percent. Claude Code exposing the window in the statusline JSON (feedback sent
  2026-12-06) would remove the guess.
- **Harness payload verification sources:** Antigravity CLI payload fields and
  execution limits (`300 ms` debounce, `5 s` timeout, `30` consecutive failures)
  were verified against `antigravity.google/docs/cli/statusline.md`; Codex
  `StatusLineItem` variants were verified against upstream `openai/codex`
  (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`); `hrdr` fields were
  verified against local `kryptic-sh/hrdr` (`crates/hrdr-app/src/status.rs`);
  Claude Code payload fields were verified against
  `dotfiles/.config/agents/statusline-command.sh` and public schema docs, not
  captured from a live Claude Code binary invocation in this session.
