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

### 2. Drop the auto-compact window lookup once Claude Code sends it

Claude Code (2.1.337) measures `context_window.used_percentage` against the
auto-compact window but does not send the window, so `src/claude.rs` reads it
from `$CLAUDE_CODE_AUTO_COMPACT_WINDOW` and the project and user settings files,
and `gauge_window` in `src/state.rs` checks it against the rounded percentage.
Feedback asking for the window (and an unrounded percentage) in the statusline
payload was sent to the Claude Code team on 2026-12-06. Decided 2026-12-06: when
a Claude Code release sends it, read that field and delete `src/claude.rs`, the
`compact_window` closure plumbing in `src/state.rs` and `src/lib.rs`, and their
tests (a breaking library change).

---

## CI and release pipeline

- **A release moved onto the shared `kryptic-sh/actions` and has not run yet.**
  `.github/workflows/ci.yml` now releases through `github-release`,
  `crates-publish` and `alpine-apk` (pinned `v0.5.0`), with `preflight`,
  `rehearse-release` and `ci-verdict`. Nothing but its static checks has run:
  the next tag is the proof, so read that run's jobs and the release's assets
  against v0.4.2's (the archives, packages and `.sha256` files, and
  `hudr-<tag>-completions-man.tar.gz`, now packaged by the
  `x86_64-unknown-linux-gnu` build leg). Not verified until then: the generated
  APKBUILD in place of `pkg/alpine/APKBUILD.in` (compared by reading
  `alpine-apk`'s `render_generated` at `v0.5.0` against the template: the same
  files at the same paths; the `.apk` itself was not built), and the
  `rehearse-release` job. The old template began with a `# Maintainer:` line,
  which abuild reads into the `.apk`'s maintainer field (from memory,
  unverified); the generated package has none, so that field is dropped, and
  `alpine-apk` v0.5.0 has no `maintainer` input. A `maintainer` input is
  requested of kryptic-sh/actions (not yet filed). The `msrv`, `clippy`, `test`,
  `leak-guard`, `smoke` and `build` jobs keep their own `setup-rust-toolchain`
  steps: `msrv` needs the manifest's `rust-version`, the rest are macOS and
  Windows matrices, which `rust-setup` does not run on. `changes` still picks
  two job groups (`rust`, `deps`) in `scripts/ci-changes.sh`, so there is no
  per-job list for `ci-result` to be checked against; a job added with the wrong
  group name would read as skipped. Left as it is until the groups need
  splitting.
- **The release environment and its secrets.** The `release` environment exists,
  with a `v*` tag policy and no secrets. Until the owner moves them, the jobs
  that use it (`publish-crates`, `aur-bin`, `brew-tap`, `scoop-bucket`) read the
  repository's or organisation's. The owner runs, for each of
  `CARGO_REGISTRY_TOKEN`, `AUR_SSH_KEY`, `BREW_SSH_KEY` and `SCOOP_SSH_KEY`:
  `gh secret set <NAME> --env release -R kryptic-sh/hudr`, then deletes any
  repository-level copies.
- **The AUR, Homebrew and Scoop jobs are still hand-written in `ci.yml`.** They
  wait for `kryptic-sh/actions` phase 03: `aur-bin` and `brew-tap` exist on that
  repository's main, unreleased, and `scoop-bucket` is in progress. Moving to
  `brew-tap` also needs `pkg/homebrew/hudr.rb.in` rewritten in the action's
  style: no `url` or `sha256` inside `on_arm` / `on_intel` (use
  `if Hardware::CPU.arm?`) and no default `shells: [:bash, :zsh, :fish]`
  argument. It stays a template rather than generated, because its `test` block
  has an extra assertion (`pipe_output` on `{}`). Their steps are unchanged.
  They already had `environment: release` and ran on tags only; what changed is
  `needs` (`publish-crates` and `alpine` instead of `publish-github-release`),
  an explicit `!cancelled()` in their `if:` so a skipped `alpine` does not skip
  them, and a prerelease skip (a hyphenated tag: makepkg rejects a hyphenated
  pkgver, and the stable tap and bucket should not get prereleases), which
  `tag-release-status` allows.
- **`publish-crates` against hudr's old publish script.** The old job skipped
  any version already on crates.io and retried a `429` up to six times (the
  timestamp crates.io gives, else eleven minutes). `crates-publish` at `v0.5.0`
  keeps the same `429` handling, but skips a published version only when it is
  the same code and fails otherwise, which is stricter: a re-run of a tag whose
  crate was published from a different tree now fails instead of skipping.
  `v0.5.0` already waits for the sparse index to list a version, but for a fixed
  600 s, and the old script never waited at all, so `v0.5.0` can fail where the
  old one passed if the index takes longer. `kryptic-sh/actions` main adds a
  configurable longer wait (`index-wait`) and retries on a 5xx and on a
  dependency not indexed yet; it comes with the next tag, so bump the pin then.
- **A dispatched run on a tag ref still publishes unwatched.** The publish jobs
  gate on `startsWith(github.ref, 'refs/tags/v')`, not on the event, so a
  `workflow_dispatch` on a tag ref publishes (a dispatch from a branch publishes
  nothing). `github-release` refuses to overwrite assets, so a dispatch on an
  already released tag fails there before anything else publishes.
  `tag-release-status` still requires `github.event_name == 'push'`, so nothing
  checks that dispatched run's release jobs. Fix: gate the publish jobs on the
  event too, or let `tag-release-status` run for `workflow_dispatch` as well.
- **`ci.yml` does not pass `prettier --check`** (it was not clean before the
  migration either). These existing lines would be rewritten: the `run:` of
  "Build binary (zigbuild)" and of "Build binary (native)" and the `if:` of
  "Smoke artifact", all in `build`; the `if:` of `package`; and the `if:` of
  `tag-release-status`. Formatting only; run
  `prettier --write .github/workflows/ci.yml` in a change of its own. The
  migration's own lines are clean.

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
  it, in the `clippy` and `test` matrices. Low risk; add those OSes to `msrv` if
  a platform-only build ever breaks on 1.95.
- **Configured compact window, what is still not read
  (`claude::auto_compact_window`):** managed settings, a per-model window saved
  with `/autocompact` (under `modelSettings`, format undocumented) and the
  `--autocompact` flag. If one of these turns auto-compact off while the user or
  project settings name a window, the gauge shows that window for the first few
  percent of a session, until the percentage disagrees. Accepted, since the
  whole module goes once Claude Code sends the window (post-MVP item 2).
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
