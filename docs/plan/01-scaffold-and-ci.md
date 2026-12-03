# 01 — Crate scaffold, CLI surface, and CI checks

Status: **planned**.

## Goal

Stand up the single-crate `hudr` repository matching `kryptic-sh` house
conventions (`gpur`, `hrdr`, `krypt`, `tmxr`, `sqeel`), with an honest minimal
binary and library skeleton, CLI flag and subcommand definitions, dependency
hygiene files, and the cross-platform verification workflow green on Linux,
macOS, and Windows before feature code lands.

## Architecture overview

```
stdin JSON ──► state::ingest (serde_json, harness auto-detect + fallbacks)
                     │
                     ├──► Claude fallback: ${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json (effortLevel)
                     ├──► Codex fallback:  ${CODEX_HOME:-~/.codex}/config.toml (model_reasoning_effort)
                     └──► git::resolve     (.git/HEAD, worktree gitdir:, commondir, packed-refs)
                                │
~/.config/hudr/config.toml ──► render::layout (segments, TokyoNight roles, unicode-width fit)
                                │
                                ▼
                         stdout ANSI line (<2 ms, 0 forks, C0/C1/BiDi sanitized, trailing \x1b[0m\n)
```

| Harness         | Stdin command hook | Config sync / fallback                                                                                    |
| --------------- | ------------------ | --------------------------------------------------------------------------------------------------------- |
| Antigravity CLI | Native (`agy`)     | `.product == "antigravity"`, `model.effort`, `quota`, `subagents`, `task_count`, `terminal_width`         |
| Claude Code     | Native (`claude`)  | Reads `effortLevel` from `${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json` when absent from stdin JSON      |
| `hrdr`          | Native (`hrdr`)    | Accepts `hrdr_app::StatusInputs` JSON and nested harness JSON (`provider://model`, compaction thresholds) |
| Codex CLI       | Adapter (`codex`)  | `hudr codex sync` updates `[tui].status_line` in `${CODEX_HOME:-~/.codex}/config.toml` via `toml_edit`    |
| Generic JSON    | Fallback           | Best-effort extraction over common `workspace` / `cwd` / `model` / `context_window` fields                |

## Package layout

Single Cargo package at the repository root publishing both library
(`src/lib.rs`) and binary (`src/main.rs`) as `hudr`:

```
hudr/
├── .github/
│   ├── CODEOWNERS
│   ├── dependabot.yml
│   └── workflows/
│       ├── ci.yml
│       └── cron.yml
├── docs/
│   ├── backlog.md
│   └── plan/
├── scripts/
│   └── ci-changes.sh
├── src/
│   ├── main.rs
│   ├── lib.rs
│   └── paths.rs
├── Cargo.toml
├── Cargo.lock
├── CHANGELOG.md
├── LICENSE
├── README.md
├── .gitattributes
├── .gitignore
├── clippy.toml
└── deny.toml
```

Why a single root package instead of a multi-crate workspace:

- Crate and binary share the exact name `hudr` (`crates.io/crates/hudr`,
  verified available on 2026-12-04).
- Matches `gpur`'s single-binary package layout (`src/` + `Cargo.toml` at repo
  root) while smaller than multi-daemon or multi-surface workspaces (`hrdr`,
  `tmxr`, `krypt`, `sqeel`).
- Exposing `src/lib.rs` alongside `src/main.rs` gives integration tests,
  benchmarks, and Rust consumers such as `hrdr` an in-process API without
  multi-crate `cargo publish` index-propagation waits.

## House scaffold files (verified across `gpur`, `tmxr`, `hrdr`, `krypt`, `sqeel`)

- **`Cargo.toml`:** `edition = "2024"`, `license = "MIT"`,
  `repository = "https://github.com/kryptic-sh/hudr"`,
  `homepage = "https://www.kryptic.sh/projects/hudr/"`,
  `authors = ["mxaddict <mxaddict@kryptic.sh>"]`.
- **`LICENSE`:** MIT License (`Copyright (c) 2026 mxaddict`), matching `gpur`,
  `hrdr`, `tmxr`, `krypt`, and `sqeel`.
- **`CHANGELOG.md`:** Keep-a-Changelog format starting with an empty
  `## [Unreleased]` heading at the top so entries are added in the same commit
  as each user-visible change.
- **`.gitignore`:** `/target`, `**/*.rs.bk`, `*.pdb`, `!Cargo.lock` (overrides
  any global `*.lock` ignore so the binary lockfile stays tracked), and
  `pkgext/` (matches `hrdr` and `gpur`).
- **`.gitattributes`:** `* text=auto eol=lf` plus explicit `eol=lf` on `*.rs`,
  `*.toml`, `*.md`, and `*.json` so Windows `core.autocrlf=true` never rewrites
  embedded test fixtures or byte-compared outputs to `\r\n` (matches `hrdr` and
  `tmxr`).
- **`clippy.toml`:** enforces the zero-fork and non-UTF-8-env invariants at
  compile time via `disallowed-methods` (inspired by `tmxr/clippy.toml`):
  ```toml
  disallowed-methods = [
      { path = "std::process::Command::new", reason = "hudr is zero-fork; read filesystem state directly" },
      { path = "std::env::vars", reason = "std::env::vars panics on non-Unicode env vars; use std::env::var_os" },
  ]
  ```
  `src/` carries zero exemptions. Integration tests (`tests/*.rs`) and the Phase
  05 cold-process benchmark helper that spawn the compiled `hudr` binary place a
  narrow
  `#[expect(clippy::disallowed_methods, reason = "test/bench helper spawns compiled hudr binary")]`
  on that single helper function (matching `tmxr-term/src/child.rs`) so
  `cargo clippy --all-targets -- -D warnings` stays strict everywhere else.
- **Formatting defaults:** no `.prettierrc` or custom `rustfmt.toml` overrides —
  matches `gpur`, `hrdr`, and `sqeel` (standard `rustfmt` defaults for
  `edition = "2024"` and `prettier --write` defaults on Markdown).

## Compiler and release profile policy

- `#![forbid(unsafe_code)]` in both `src/lib.rs` and `src/main.rs`. Every task
  in `hudr` — JSON parsing, TOML config, `.git` file reads, Unicode width math,
  and ANSI formatting — is 100% safe standard-library I/O with no OS FFI crates
  (`libc` or `windows-sys` not required).
- Release profile tuned for fast startup and small static/MSVC binaries:
  ```toml
  [profile.release]
  lto = "thin"
  codegen-units = 1
  strip = "symbols"
  ```

## Dependencies (pending owner approval; added per phase via `cargo add`)

Per `AGENTS.md`, the full dependency set is approved up front by the owner (see
`docs/backlog.md`), and each crate is added via `cargo add` in the phase that
first uses it so `cargo machete` passes on every push without dummy references:

| Phase | Crate                   | Purpose                                                                                 |
| ----- | ----------------------- | --------------------------------------------------------------------------------------- |
| 01    | `clap` (`derive`)       | CLI flags and subcommands (`codex`, `preview`, `doctor`)                                |
| 01    | `clap_complete`         | Shell completions (`bash`, `zsh`, `fish`, `powershell`, `elvish`) for release packaging |
| 01    | `clap_complete_nushell` | Nushell completion generation (`--completions nushell`), matching `gpur` and `hrdr`     |
| 01    | `clap_mangen`           | Man page generation (`--man` -> `hudr.1`) for `.deb`, `.rpm`, and release archives      |
| 01    | `tempfile` (`--dev`)    | Isolated filesystem, worktree, `packed-refs`, and config tests                          |
| 02    | `serde` (`derive`)      | Typed deserialization for harness stdin JSON, Claude `settings.json`, and TOML config   |
| 02    | `serde_json`            | Single-pass JSON parsing from stdin buffer and Claude settings fallback                 |
| 03    | `toml` (`parse,serde`)  | Deserializing `~/.config/hudr/config.toml`                                              |
| 03    | `unicode-width`         | Terminal display-column width calculation for CJK, emoji, and Nerd Font glyphs          |
| 04    | `toml_edit`             | Comment- and layout-preserving updates to `[tui].status_line` in `~/.codex/config.toml` |

## Cross-platform path resolution (`src/paths.rs`)

Uniform XDG-first path policy across Linux, macOS, and Windows (matching
`hjkl-xdg`'s contract while remaining pure `std::env` so tests never fight Win32
`SHGetKnownFolderPath` ignoring `HOME`/`USERPROFILE`):

1. **Home directory (`resolve_home`):** non-empty absolute `$HOME`, else (on
   Windows) non-empty absolute `$USERPROFILE`, else `std::env::home_dir()`.
2. **`hudr` config path (`hudr_config_path`):**
   - `--config <path>` CLI flag when passed;
   - else `$HUDR_CONFIG` when non-empty;
   - else `$XDG_CONFIG_HOME/hudr/config.toml` when `$XDG_CONFIG_HOME` is
     non-empty and absolute;
   - else `<home>/.config/hudr/config.toml` on every OS (deliberately not
     `%APPDATA%` or `~/Library/Application Support`, matching `hjkl-xdg` and
     `mxaddict/dotfiles` deployed by `krypt`).
3. **Claude Code config dir (`claude_settings_path`):**
   - `$CLAUDE_CONFIG_DIR/settings.json` when `$CLAUDE_CONFIG_DIR` is non-empty
     (covers `~/.claude-work` via the `cw` alias);
   - else `<home>/.claude/settings.json`.
4. **Codex CLI config path (`codex_config_path`):**
   - `--codex-config <path>` CLI flag when passed;
   - else `$CODEX_HOME/config.toml` when `$CODEX_HOME` is non-empty;
   - else `<home>/.codex/config.toml`.

Every resolver takes injected `(env_lookup, home)` in its inner pure function so
unit tests run in parallel without mutating process-global environment
variables.

## CLI surface (`src/main.rs`)

- **Default zero-argument fast path (`hudr`):**
  - When `std::env::args_os().len() == 1`, bypass `clap` command-tree building
    entirely and go straight to `run_render(RenderArgs::default())` — shaving
    argument-parser allocations off the 300 ms statusline hook hot path.
- **Interactive TTY guard (all render invocations):**
  - After handling `--help`, `--version`, `--completions`, `--man`, and
    subcommands, `run_render` checks `std::io::stdin().is_terminal()` for both
    bare `hudr` and flag-bearing render calls (`hudr -w 80`, `hudr -c ...`).
    When `stdin` is a TTY, it prints a concise hint to `stderr`
    (`hudr reads harness JSON from stdin; run 'hudr preview' or 'hudr --help'`)
    and exits `2` instead of hanging on `stdin` EOF.
- **Flags on render mode (`hudr [OPTIONS]`):**
  - `-c, --config <PATH>`: override `~/.config/hudr/config.toml`
  - `-w, --width <COLS>`: override `terminal_width`
  - `--harness <auto|agy|claude|hrdr|codex|generic>`: force harness adapter
  - `--color <auto|always|256|never>`: override color emission (`$NO_COLOR`
    honored in `auto`)
  - `--icons <nerd|unicode|ascii|none>`: override icon set
  - `--completions <SHELL>`: emit completions for `bash`, `zsh`, `fish`,
    `powershell`, `elvish`, or `nushell`
  - `--man`: emit roff man page to `stdout`
- **Subcommands:**
  - `hudr codex sync [--codex-config <PATH>] [--dry-run] [--check]` (Phase 04)
  - `hudr codex print [--flags]` (Phase 04)
  - `hudr preview [--harness <NAME>] [--width <COLS>]` (Phase 04)
  - `hudr doctor` (Phase 04)

## CI check pipeline (`.github/workflows/ci.yml` + `cron.yml`)

Modeled on `hrdr/.github/workflows/ci.yml` (SHA-pinned actions,
`RUSTFLAGS="-D warnings"`, `FORCE_JAVASCRIPT_ACTIONS_TO_NODE24="true"`, PR path
selector + single `ci-result` gate):

| Job          | Runner matrix                                     | Command / check                                                                                                                               |
| ------------ | ------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `changes`    | `ubuntu-latest`                                   | `scripts/ci-changes.sh` scoping PRs (`rust`, `deps`); full run on `main`/tags                                                                 |
| `fmt`        | `ubuntu-latest`                                   | `cargo fmt --all --check`                                                                                                                     |
| `clippy`     | `ubuntu-latest`, `macos-latest`, `windows-latest` | `cargo clippy --all-targets --all-features --locked -- -D warnings`                                                                           |
| `machete`    | `ubuntu-latest`                                   | `cargo machete`                                                                                                                               |
| `deny`       | `ubuntu-latest`                                   | `cargo deny --all-features check` (`deny.toml` matching `gpur`/`hrdr`)                                                                        |
| `audit`      | `ubuntu-latest`                                   | `cargo audit` (fails on vulnerabilities; unmaintained/yanked warn)                                                                            |
| `test`       | `ubuntu-latest`, `macos-latest`, `windows-latest` | `cargo nextest run --all-features --locked --no-fail-fast` + `cargo test --doc`                                                               |
| `leak-guard` | `ubuntu-latest`, `macos-latest`, `windows-latest` | Runs test suite with `$HOME`/`$USERPROFILE`/XDG/Claude/Codex pointed at empty sentinel; fails if any file lands there or under real home dirs |
| `smoke`      | `ubuntu-latest`, `macos-latest`, `windows-latest` | `cargo build --locked`, `--version`, `--help`, `--completions` (every supported shell), `--man`, piped `{}` smoke check                       |
| `ci-result`  | `ubuntu-latest`                                   | Single required status check verifying `changes` + all selected jobs succeeded                                                                |

`.github/workflows/cron.yml` runs `cargo deny` + `cargo audit` every Monday at
`06:00 UTC`.

## Exit checks

1. `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`,
   `cargo machete`, and `cargo test` pass locally under `agent-lock job`.
2. Unit tests for `paths.rs` verify XDG override, relative-XDG rejection,
   `$HUDR_CONFIG`, `$CLAUDE_CONFIG_DIR`, `$CODEX_HOME`, and Windows/Unix
   separators (each proven to fail when its branch is broken).
3. `hudr --version`, `hudr --help`, `hudr --man`, and
   `hudr --completions <shell>` succeed across every supported shell;
   interactive TTY invocation (with or without render flags) exits `2` without
   hanging.
4. `leak-guard` passes locally and on Ubuntu, macOS, and Windows in CI once the
   remote repository is connected.
