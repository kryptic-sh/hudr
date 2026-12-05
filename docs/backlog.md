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
  opt-in preset matching `statusline-command.sh`'s 256-color indices.
- **`hrdr` statusbar wiring:** deferred to post-MVP (tracked below).

## Open minor default

- **Quota badge visibility (`segments.quota.show_below_percent`):** Antigravity
  CLI sends `quota` on every payload (for example `gemini-weekly` with
  `remaining_fraction: 0.9378`). Phase 03 defaults `show_below_percent = 100.0`
  (always shown when present); can be switched to e.g. `25.0` if low-quota-only
  display is preferred.

- **Claude `effortLevel` settings fallback
  (`segments.effort.claude_settings_fallback`, default `true`):** when the
  Claude Code payload has no effort, `ingest_bytes_with` reads `effortLevel`
  from Claude's `settings.json`. Claude Code (2.1.337+) sends `effort.level` as
  the live session level and omits it when the model has no effort support, so
  the fallback can show a stale value, or a level for a model that has none.
  Options: (a) default it to `false` and keep it opt-in for older Claude Code
  that never sent effort, (b) remove it, (c) keep as is. Trade-off: (a)/(b) lose
  the segment on Claude Code versions that predate the stdin field; (c) keeps
  showing a possibly wrong level. Raised by the dotfiles session on 2026-12-06;
  needs the user's call.

---

## Post-MVP backlog

### 1. Wire `hrdr` (`kryptic-sh/hrdr`) to `hudr`

Deferred to post-MVP (to be decided once `hudr` ships). Inspected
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

### 3. Git working-tree dirty / ahead-behind indicators

`hudr` resolves `.git/HEAD`, worktrees, submodules, `packed-refs`, and
in-progress rebase/merge/bisect state markers directly from `.git` metadata.
Computing working-tree dirty counts (`+N ~M`) or upstream ahead/behind counts
without `git` requires stat'ing every tracked working-tree entry against the
binary `.git/index` v2/v3/v4 format, which exceeds the `< 2 ms` cold budget on
large repositories — especially on Windows NTFS. Deferred unless an opt-in
cached or index-only mode is requested.

### 4. Degrade per field instead of failing the whole payload

`RawPayload` in `src/state.rs` is strictly typed, so one optional field whose
shape a harness changes (as Claude Code 2.1.337 did with `effort`, fixed by
`RawEffort`) makes `ingest_bytes_with` fail and blanks the entire status line.
Unknown fields are already ignored; the risk is only known fields changing type.
Option: deserialize each optional field leniently (for example a
`deserialize_with` helper that maps a type mismatch to `None`), so a bad field
drops only its segment. Trade-off: silent degradation hides harness changes that
an error would surface, so pair it with a `hudr doctor` or stderr warning.
Raised by the dotfiles session on 2026-12-06; not started.

---

## Considered and declined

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

---

## Coverage and verification gaps

- **Harness payload verification sources:** Antigravity CLI payload fields and
  execution limits (`300 ms` debounce, `5 s` timeout, `30` consecutive failures)
  were verified against `antigravity.google/docs/cli/statusline.md`; Codex
  `StatusLineItem` variants were verified against upstream `openai/codex`
  (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`); `hrdr` fields were
  verified against local `kryptic-sh/hrdr` (`crates/hrdr-app/src/status.rs`);
  Claude Code payload fields were verified against
  `dotfiles/.config/agents/statusline-command.sh` and public schema docs, not
  captured from a live Claude Code binary invocation in this session.
