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

### 3. Degrade per field instead of failing the whole payload

`RawPayload` in `src/state.rs` is strictly typed, so one optional field whose
shape a harness changes (as Claude Code 2.1.337 did with `effort`, fixed by
`RawEffort`) makes `ingest_bytes` fail and blanks the entire status line.
Unknown fields are already ignored; the risk is only known fields changing type.
Option: deserialize each optional field leniently (for example a
`deserialize_with` helper that maps a type mismatch to `None`), so a bad field
drops only its segment. Trade-off: silent degradation hides harness changes that
an error would surface, so pair it with a `hudr doctor` or stderr warning.
**Decided 2026-12-06: lenient parsing plus a warning** naming the fields that
failed to parse; where the warning surfaces (`hudr doctor` on a saved payload,
stderr) is still to design. Known strict fields of this kind: `reset_in_seconds`
(`u64`, so a negative or fractional value fails the payload); `resets_at`
already reads leniently via `serde_json::Value`. Raised by the dotfiles session
on 2026-12-06; not started.

### 4. 256-color output can still hit base16-repurposed indices `16..=21`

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
cube cell) and move Classic's 16 to 232. Raised in review on 2026-12-06.
**Decided 2026-12-06: the full fix** (quantizer, Classic, and a `doctor` note);
not started.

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

- **Harness payload verification sources:** Antigravity CLI payload fields and
  execution limits (`300 ms` debounce, `5 s` timeout, `30` consecutive failures)
  were verified against `antigravity.google/docs/cli/statusline.md`; Codex
  `StatusLineItem` variants were verified against upstream `openai/codex`
  (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`); `hrdr` fields were
  verified against local `kryptic-sh/hrdr` (`crates/hrdr-app/src/status.rs`);
  Claude Code payload fields were verified against
  `dotfiles/.config/agents/statusline-command.sh` and public schema docs, not
  captured from a live Claude Code binary invocation in this session.
