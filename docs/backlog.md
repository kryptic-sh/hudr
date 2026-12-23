# hudr backlog

Open decisions, ordered post-MVP work, declined alternatives, and coverage notes
from the initial architecture and planning pass (2026-12-04). When an item
ships, delete it here rather than marking it done (`CHANGELOG.md` and `git log`
hold shipped history).

---

## Bugs

Found while reading the code for plan 07 (2026-12-23). Read from the source, not
run.

- **`hudr preview`'s Codex sample shows no tokens and no context gauge.** Its
  payload in `PREVIEW_CASES` (`src/preview.rs`) puts `total_input_tokens`,
  `total_output_tokens`, `context_used` and `context_window_size` under
  `token_usage`. `RawCodexTokenUsage` reads none of them (it has
  `total_token_usage`, `last_token_usage` and `model_context_window`), and
  unknown fields are ignored. `docs/images/preview.png` shows the result.
  `preview_renders_all_scenarios_and_filters_by_harness` checks only titles. No
  Codex payload has been captured live, so confirm which shape is right, then
  rerun `scripts/screenshots.sh`.
- **`hudr codex sync` replaces a symlinked `config.toml` with a regular file.**
  `atomic_write_file` renames its temporary file over the target path without
  resolving links. A config kept in a dotfiles checkout loses its link, and the
  linked file keeps the old content.
- **Git metadata and Claude settings are looked up at the display text, not the
  path sent.** `derive_state` passes `cwd` and `project_dir` through
  `clean_opt`, which trims them and strips control characters, then gives the
  result to `git::resolve` and, as `settings_dir`, to the auto-compact window
  lookup. A path that ends in a space, or holds a control or bidi character,
  shows no branch, or another directory's, and can read another project's
  `.claude` settings. Planned as slice 8 of plan 07, after its decision 1.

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

## Decided defaults

- **Quota visibility (`segments.quota.show_below_percent`) stays `100.0`:**
  every window the harness sends is shown, even barely used ones (Antigravity
  sends all four buckets on every payload). Considered and declined on
  2026-12-06: a `90.0` default (hide a window until a tenth of it is used) and
  `25.0` (only show it once low). Showing everything keeps the gauge draining in
  view; anyone wanting a quieter line sets the key in their own config.

---

## Post-MVP backlog

### 1. Drop the auto-compact window lookup once Claude Code sends it

Claude Code (2.1.337) measures `context_window.used_percentage` against the
auto-compact window but does not send the window, so `src/claude.rs` reads it
from `$CLAUDE_CODE_AUTO_COMPACT_WINDOW` and the project and user settings files,
and `gauge_window` in `src/state.rs` checks it against the rounded percentage.
Feedback asking for the window (and an unrounded percentage) in the statusline
payload was sent to the Claude Code team on 2026-12-06. Decided 2026-12-06: when
a Claude Code release sends it, read that field and delete `src/claude.rs`, the
`compact_window` closure plumbing in `src/state.rs` and `src/lib.rs`, and their
tests (a breaking library change).

### 2. A render drops only the bad config key

Today every config table has `deny_unknown_fields`, and `run_render_best_effort`
falls back to the whole default config when loading fails. So one unknown key (a
typo, or a key a later release renamed) makes a harness render the default bar
with exit 0, and only the log says why. Idea: a render drops and logs only the
bad key, while `doctor`, `preview` and `codex` stay strict. Any config key
rename waits for this.

---

## CI and release pipeline

- **The `.deb` declares the wrong glibc** (read from the published 0.5.0
  packages, 2026-12-23). `[package.metadata.deb]` sets no `depends`, so
  cargo-deb takes the list from the build host: the amd64 package asks for
  `libc6 (>= 2.34)`, which apt refuses on Debian 10 and 11 and Ubuntu 20.04, and
  the arm64 one declares nothing. The binaries need 2.28. Set
  `depends = "libc6 (>= 2.28)"` in `Cargo.toml`, as tmxr 0.21.0 does, with a
  `Fixed` changelog entry, and read `Depends` in both packages from the CI
  artifacts.
- **Org-level release secrets kept (decided 2026-12-18):** `publish-crates`,
  `aur-bin`, `brew-tap` and `scoop-bucket` keep reading `CARGO_REGISTRY_TOKEN`,
  `AUR_SSH_KEY`, `BREW_SSH_KEY` and `SCOOP_SSH_KEY` from the organisation rather
  than copying them into the `release` environment, so key rotation happens in
  one place across `kryptic-sh` repos. The `release` environment's `v*` tag
  policy still gates those jobs.
- **The bump commit's `rehearse-release` run skips the `aur-bin`, `brew-tap` and
  `scoop-bucket` dry runs** (2026-12-14): they read the `.sha256` files of the
  release of the current version, which does not exist until the tag, so the
  step that finds no release skips them with a notice. The first run of those
  channels against a new version is the real one. Between cuts they do run: main
  run 51036771143 (at `3091f1d`) dry-ran all three against the current release,
  and `brew style` found no offenses in the arm-only `pkg/homebrew/hudr.rb.in`.
  The Homebrew formula stays a template because the generated one has no room
  for hudr's extra `test do` assertion (`pipe_output` on `{}`).
- **`publish-crates` against hudr's old publish script.** The old job skipped
  any version already on crates.io and retried a `429` up to six times (the
  timestamp crates.io gives, else eleven minutes). `crates-publish` keeps the
  same `429` handling, but skips a published version only when it is the same
  code and fails otherwise, which is stricter: a re-run of a tag whose crate was
  published from a different tree now fails instead of skipping.

---

## Considered and declined

- **Declaring a lower minimum Rust version than 1.95:** declined 2026-12-06.
  hudr's real floor is 1.89 (`File::try_lock` in `logfile::rotate_if_full`;
  edition 2024 alone needs 1.85; 1.88 fails to build, 1.89 builds and passes).
  `rust-version = "1.95"` is declared on purpose, to match most kryptic-sh
  projects and leave room to use features up to 1.95. The `msrv` CI job reads
  that value from `Cargo.toml` and tests on it.
- **Codex MCP status line provider (`tui.status_line_provider`, a `hudr mcp`
  server):** declined 2026-12-06. Upstream `openai/codex` has an MCP-backed
  status line setting (`StatusLineSelection::Mcp` in
  `codex-rs/config/src/types.rs`), but an MCP server is a long-lived daemon,
  while `hudr codex sync` (`[tui].status_line`) plus the stdin JSON adapter
  needs no background process. Not planned even if Codex adds styling there.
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

- **The minimum Rust version is only checked on Linux:** the `msrv` CI job runs
  on ubuntu, so Windows- and macOS-only code (hudr's own `#[cfg(windows)]` and
  platform-specific dependency code) is never built on 1.95; only stable builds
  it, in the `windows` and `macos` jobs. Low risk; add those OSes to `msrv` if a
  platform-only build ever breaks on 1.95.
- **Configured compact window, what is still not read
  (`claude::auto_compact_window`):** managed settings, a per-model window saved
  with `/autocompact` (under `modelSettings`, format undocumented) and the
  `--autocompact` flag. If one of these turns auto-compact off while the user or
  project settings name a window, the gauge shows that window for the first few
  percent of a session, until the percentage disagrees. Accepted, since the
  whole module goes once Claude Code sends the window (post-MVP item 1).
- **Harness payload verification sources:** Antigravity CLI payload fields and
  execution limits (`300 ms` debounce, `5 s` timeout, `30` consecutive failures)
  were verified against `antigravity.google/docs/cli/statusline.md`; Codex
  `StatusLineItem` variants were verified against upstream `openai/codex`
  (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`); `hrdr` fields were
  verified against local `kryptic-sh/hrdr` (`crates/hrdr-app/src/status.rs`);
  Claude Code 2.1.337 and Antigravity CLI 1.5.25 payloads were captured live on
  2026-12-06 and are pinned by `tests/captured_payloads.rs` (`tests/fixtures/`).
  Not captured live: Codex and `hrdr` payloads, and Claude Code's `five_hour`
  rate-limit window (the capture only had `seven_day`). Recapture after a
  harness release by pointing a session's statusline (`--settings` on both CLIs)
  at a script that saves stdin, then scrubbing paths, ids and the account email.
