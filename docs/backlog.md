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

---

## Post-MVP backlog (ordered — first item runs immediately after MVP lands)

### 1. Add `hudr` webpage to `kryptic.sh` (`kryptic-sh/kryptic-sh.github.io`)

**First task after the `hudr` MVP is complete.** Inspected
`kryptic-sh/kryptic-sh.github.io` (`build.py`, `content/index.html`,
`content/gpur.html`, `content/tmxr.html`, `public/sitemap.xml`,
`assets/js/site.js`, `.gitignore`, `.github/workflows/pages.yml`) on 2026-12-04.
Adding `hudr` at `https://www.kryptic.sh/projects/hudr/` (with automatic
redirect from `/hudr/`) touches these exact files in
`~/Projects/kryptic-sh/kryptic-sh.github.io`:

1. **`content/hudr.html`:** create the landing page modeled on
   `content/tmxr.html` and `content/gpur.html`:
   - `<!--meta ... meta-->` JSON front-matter with `"slug": "hudr"`,
     `"repo": "hudr"`, `"title"`, `"description"`, `"keywords"`, TokyoNight
     `"accent"` hex, `"og_image": "/og-image.png"`, `"nav"` (`#why`,
     `#harnesses`, `#install`, `CHANGELOG.md`, GitHub), and `"jsonld"`
     (`SoftwareApplication`; `build.py` stamps `url` from `canonical`).
   - `<!--head-->` `<style>` setting `--accent`, `--accent-dim`, `--accent-ink`,
     and `--accent-hover`.
   - `<!--body-->` hero with `<span data-version="hudr">…</span>`
     (auto-populated client-side from GitHub Releases/tags by
     `assets/js/site.js`), terminal showcase rendering the TokyoNight status
     bar + `config.toml`, `#why` feature grid (`< 2 ms`, zero-fork `.git`,
     multi-harness, width-adaptive), `#harnesses` cards (`agy`, `claude`,
     `hrdr`, `codex`), and `#install` snippets (`cargo install hudr`,
     `paru -S hudr-bin` / `yay -S hudr-bin`, `brew install kryptic-sh/tap/hudr`,
     `scoop bucket add kryptic-sh https://github.com/kryptic-sh/scoop-bucket && scoop install kryptic-sh/hudr`,
     Alpine `.apk`, source build).
   - Note: `public/projects/hudr/` custom favicons are optional; `build.py`
     `render()` falls back to `/` shared favicons when
     `public/projects/<slug>/favicon.svg` is absent (same as `gpur`, `hrdr`,
     `infr`, and `tmxr`).
2. **`build.py` (`SIBLINGS`):** append `("hudr", "hudr")` to `SIBLINGS` so every
   page's top siblings bar includes `hudr` and `build.py` generates both
   `dist/projects/hudr/index.html` and the `/hudr/` -> `/projects/hudr/`
   redirect stub.
3. **`content/index.html`:**
   - Append `hudr` to front-matter `keywords`.
   - Add `.proj.hudr { --c: var(--cyan); }` (matching chosen accent) in
     `<!--head-->`.
   - Update the hero project count badge (`● N projects` — verify against the
     actual `<article class="proj` count in `content/index.html`).
   - Add the `hudr/` line (`data-version="hudr" data-pad="13"`) to the
     `ls -la ~/kryptic` terminal listing.
   - Add `<article class="proj hudr">…</article>` to `#projects` linking to
     `/projects/hudr/` and `https://github.com/kryptic-sh/hudr`.
4. **`public/sitemap.xml`:** add `<url>` entry for
   `https://www.kryptic.sh/projects/hudr/`.
5. **`.github/workflows/pages.yml` (`Sanity-check output`):** add `hudr` to the
   `for app in ...; do test -f "dist/projects/$app/index.html"` loop so CI
   enforces its build output.
6. **Build & verify:** run `python3 build.py` locally to verify
   `dist/projects/hudr/index.html` and `dist/hudr/index.html` generate cleanly
   with zero unsubstituted `{{` template variables, then clean up the gitignored
   `dist/` output before ending the session (`pages.yml` builds and deploys
   `dist/` in CI on push to `main`).

### 2. Migrate `mxaddict/dotfiles` from `statusline-command.sh` to `hudr`

Once `hudr` `v0.1.0` is released across Scoop (`kryptic-sh/scoop-bucket`),
Homebrew (`kryptic-sh/homebrew-tap`), AUR (`hudr-bin`), and crates.io (`hudr`),
update `~/Projects/mxaddict/dotfiles` (never editing `$HOME` copies directly,
per `AGENTS.md` "Dotfiles"):

- **`.krypt/deps.toml` (`group = "kryptic"`):** add `hudr-bin` (`pacman`),
  `cargo:hudr` (`apt` and `dnf`), `kryptic-sh/tap/hudr` (`brew`), and
  `kryptic-sh/hudr` (`scoop`).
- **`.krypt/links.toml` & `.config/hudr/config.toml`:** add
  `.config/hudr/config.toml` linked to `${XDG_CONFIG}/hudr/config.toml`, remove
  the `[[link]]` entry for `.config/agents/statusline-command.sh`, and delete
  `.config/agents/statusline-command.sh`.
- **`.claude/settings.json` & `.gemini/antigravity-cli/shared-settings.json`:**
  point `statusLine.command` directly at `hudr` (dropping the outer `sh` spawn).
- **Codex integration (`.krypt.toml`, `.config/fish/config.fish`,
  `Documents/PowerShell/Microsoft.PowerShell_profile.ps1`):** add `post-setup`
  and `post-update` `[[hook]]` entries in `.krypt.toml`
  (`if = "command_exists:hudr"`, `run = ["hudr", "codex", "sync"]`) to update
  `[tui].status_line` in `${HOME}/.codex/config.toml` without touching
  machine-local `[projects.*]` entries, and remove the hardcoded
  `-c 'tui.status_line=...'` / `-c 'tui.status_line_use_colors=true'` overrides
  from the `codex` functions in `config.fish` and
  `Microsoft.PowerShell_profile.ps1` (also keeping `.codex/config.toml` in the
  repo synced via `hudr codex sync --codex-config .codex/config.toml`).
- Commit, push, wait for CI green, and run `krypt update`.

### 3. Wire `hrdr` (`kryptic-sh/hrdr`) to `hudr`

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

### 4. Codex MCP `tui.status_line_provider` (`openai/codex`)

Verified in upstream `openai/codex` (`codex-rs/config/src/types.rs`,
`StatusLineSelection::Mcp(StatusLineProviderId)`) on 2026-12-04: in addition to
`[tui].status_line` item arrays, Codex has an MCP-backed status line provider
setting (`tui.status_line_provider`). Deferred: an MCP server is a long-lived
daemon, whereas `hudr codex sync` (`[tui].status_line`) + `hudr`'s stdin JSON
adapter needs no background process. Revisit `hudr mcp` only if Codex's MCP
status surface adds custom styling capabilities worth running an stdio server
for.

### 5. Git working-tree dirty / ahead-behind indicators

`hudr` resolves `.git/HEAD`, worktrees, submodules, `packed-refs`, and
in-progress rebase/merge/bisect state markers directly from `.git` metadata.
Computing working-tree dirty counts (`+N ~M`) or upstream ahead/behind counts
without `git` requires stat'ing every tracked working-tree entry against the
binary `.git/index` v2/v3/v4 format, which exceeds the `< 2 ms` cold budget on
large repositories — especially on Windows NTFS. Deferred unless an opt-in
cached or index-only mode is requested.

### 6. Release infrastructure onboarding (before Phase 06 cut)

Verified on 2026-12-04:

- `https://crates.io/api/v1/crates/hudr` returned HTTP `404` (crate name `hudr`
  is free).
- `https://aur.archlinux.org/rpc/v5/info?arg[]=hudr&arg[]=hudr-bin` returned
  `resultcount: 0` (both `hudr` and `hudr-bin` are free on the AUR).
- Before cutting `v0.1.0`: configure the tag-restricted `release` GitHub
  environment on `kryptic-sh/hudr`, and add `hudr` to the org allowlists for
  `AUR_SSH_KEY`, `BREW_SSH_KEY`, `SCOOP_SSH_KEY`, and `CARGO_REGISTRY_TOKEN`.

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

- **Planning scaffold only (2026-12-04):** no Rust source code, `Cargo.toml`, or
  CI workflow exists yet; nothing has been compiled, tested, or timed on this
  tree.
- **Harness payload verification sources:** Antigravity CLI payload fields and
  execution limits (`300 ms` debounce, `5 s` timeout, `30` consecutive failures)
  were verified against `antigravity.google/docs/cli/statusline.md`; Codex
  `StatusLineItem` variants were verified against upstream `openai/codex`
  (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`); `hrdr` fields were
  verified against local `kryptic-sh/hrdr` (`crates/hrdr-app/src/status.rs`);
  Claude Code payload fields were verified against
  `dotfiles/.config/agents/statusline-command.sh` and public schema docs, not
  captured from a live Claude Code binary invocation in this session.
