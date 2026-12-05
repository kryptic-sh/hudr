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

## In progress (parked 2026-12-06)

- **Quota segment shows every rate-limit window, labelled, with reset times**
  (`5h 85% 2h13m · 7d 97% 4d3h`), as the user chose. Parked on branch
  `wip/quota-windows` (commit `a4c6f7b`): implemented with tests
  (`extract_quotas`, `ingest_bytes_at`, `fmt_duration`, `build_quota`,
  `IconSet::quota_separator`); light gate green; reset-time tests red-checked.
  Left: independent review (was stopped mid-review at wrap-up), fix findings,
  full gate, rebase onto `main`, land, CHANGELOG `### Changed` entry is already
  in the branch.
- **Release after that:** the user asked to cut a release once the quota work
  and the Antigravity color fix land, then install it. `[Unreleased]` holds a
  breaking removal (`claude_settings_fallback`), so the cut is a minor bump to
  `0.2.0`. Install: `paru -S hudr-bin` (the AUR RPC can lag the AUR git repo;
  the dotfiles session worked around it by fast-forwarding paru's clone).

## Open minor default

- **Quota badge visibility (`segments.quota.show_below_percent`):** Antigravity
  CLI sends `quota` on every payload (for example `gemini-weekly` with
  `remaining_fraction: 0.9378`). Phase 03 defaults `show_below_percent = 100.0`
  (always shown when present); can be switched to e.g. `25.0` if low-quota-only
  display is preferred.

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
`RawEffort`) makes `ingest_bytes` fail and blanks the entire status line.
Unknown fields are already ignored; the risk is only known fields changing type.
Option: deserialize each optional field leniently (for example a
`deserialize_with` helper that maps a type mismatch to `None`), so a bad field
drops only its segment. Trade-off: silent degradation hides harness changes that
an error would surface, so pair it with a `hudr doctor` or stderr warning.
Raised by the dotfiles session on 2026-12-06; not started.

### 5. 256-color output can still hit base16-repurposed indices `16..=21`

Base16 terminal themes redefine palette slots `16..=21`. Built-in RGB palettes
never quantize there
(`builtin_palettes_never_quantize_into_base16_reserved_indices` in
`src/theme.rs`), but three paths still can:

- A user `#rrggbb` that is near black or deep blue (`#000000` gives 16) goes
  through `rgb_to_ansi256` unchanged.
- The Classic preset sets `context_warn_fg` / `context_critical_fg` to
  `Color::ansi256(16)` explicitly, so on base16 themes that text is drawn in the
  theme's color, not black.
- `hudr doctor` prints the configured `color` (`Auto`) without saying that
  Antigravity renders get 256 colors (`render_in_env` in `src/render.rs`).

Option: make `rgb_to_ansi256` skip `16..=21` (prefer the gray ramp or the next
cube cell) and move Classic's 16 to 232. Raised in review on 2026-12-06; not
started.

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

- **Keeping the effort fallbacks that read harness config files, or making them
  opt-in:** declined 2026-12-06 and removed. Claude's `settings.json`
  `effortLevel` and Codex's `config.toml` `model_reasoning_effort` showed stale
  levels (Codex's ignored profiles, `-c` overrides and `/model` switches), and
  Claude Code (2.1.337+) leaves `effort` out on purpose for models without
  effort support. Cost accepted: Claude Code versions that predate the `stdin`
  `effort` field, and Codex payloads without effort, show no effort segment.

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
