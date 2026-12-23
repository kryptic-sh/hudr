# 07 — Refactor to the organisation rules

## Status

Planned 2026-12-23, asked by the owner. Nothing is done, and nothing starts
until the owner says so. The rules are the organisation block and "This project"
in [AGENTS.md](../../AGENTS.md).

## Survey

Production / inline-test lines, read at `4442693`. No file is past a limit
(1,500 production or 3,000 test lines). The splits below are for second
responsibilities. New module sizes are estimates.

| File                       | Prod / tests  | Verdict                                                                                                                               |
| -------------------------- | ------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `src/state.rs`             | 1,194 / 1,143 | `state/{wire,parse,usage,quota}.rs`: payload structs, lossy parsing, context gauge and compaction, rate limits. About 450 lines stay. |
| `src/config.rs`            | 1,137 / 463   | `config/{segments,overrides,palette}.rs`: per-segment tables and patch forms, caller overrides, colour overrides. About 380 stay.     |
| `src/segments.rs`          | 881 / 663     | `segments/quota.rs`: which windows show, families, narrowing, gauges. About 665 stay.                                                 |
| `src/codex.rs`             | 529 / 177     | `codex/{status_line,atomic_write}.rs`: segment to item mapping, atomic file write. Document edit and sync stay.                       |
| `src/render.rs`            | 495 / 420     | `render/{layout,ansi}.rs`: fitting to width, SGR serialisation. Entry points and width resolution stay.                               |
| `src/lib.rs`               | 240 / 182     | `run.rs`: the `cli`-only render from stdin, its error type and config loading. The crate root and `dropped_fields_warning` stay.      |
| `src/theme.rs`             | 590 / 159     | Leave: one responsibility, how the bar looks, and much of it is palette and icon tables.                                              |
| `src/format.rs`            | 135 / 107     | Leave: small, and all display formatting, `sanitize_text` included.                                                                   |
| `.github/workflows/ci.yml` | 891 / none    | Leave: under the limit, and every release job is gated on the checks in the same run. See decision 3.                                 |

Read in full: every production Rust file, the examples, the workflows, the
scripts, the package template and the manifests. Skimmed: the files under
`tests/` and the inline test modules (names and sizes), except those of
`state.rs` and `lib.rs`, which were read. The files not in the table need no
split.

## Long functions

| Function                                     | File              | Cut at                                                            | Slice |
| -------------------------------------------- | ----------------- | ----------------------------------------------------------------- | ----- |
| `derive_state`                               | `state.rs`        | directories, branch, model with effort, then the struct           | 9     |
| `parse_payload`                              | `state/parse.rs`  | the pass that drops unreadable fields                             | 10    |
| `extract_quotas`                             | `state/quota.rs`  | the `quota` map, the `rate_limits` windows                        | 10    |
| `build_codex_status_line`                    | codex mapping     | one segment's items, the omitted list                             | 11    |
| `atomic_write_file`                          | codex write       | creating the temporary file                                       | 11    |
| `build_context`                              | `segments.rs`     | the label without a window, the gauge colours                     | 12    |
| `build_quota`                                | `segments/quota`  | the window texts, one window's runs                               | 12    |
| `run_doctor_with`                            | `doctor.rs`       | config, git and harness reports                                   | 13    |
| `run_subcommand`                             | `main.rs`         | one function per subcommand                                       | 13    |
| `locate_git_dirs`                            | `git.rs`          | reading a `.git` file and its `commondir`                         | 13    |
| `main`                                       | both benchmarks   | fixtures, sanity checks, measurement, gate                        | 14    |
| `codex_preview_and_doctor_subcommands_run_…` | `tests/cli_smoke` | one test each for codex, preview and doctor, with a shared set-up | 14    |

Left whole: `Palette::for_preset` and `IconSet::for_mode` (lookup tables),
`From<RawSegmentsConfig>` and `resolve_palette` (declarative lists),
`extract_usage`, `truncate_runs_to_width` and `main` in `main.rs` (one job
each), and the other long tests.

## Names

No config key, flag or environment variable is renamed.

| Old                                                            | New                                                                                        | Kind     | Users see it             |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------ | -------- | ------------------------ |
| `style_cfg` on each `*SegmentConfig`                           | `common`                                                                                   | field    | library                  |
| `HudState::branch` (holds a `GitInfo`)                         | `HudState::git`                                                                            | field    | library                  |
| `ColorSpec::Hex` (also holds names and `ansi256:N`)            | `ColorSpec::Text`                                                                          | variant  | library                  |
| `MAX_STDIN_BYTES`                                              | `STDIN_MAX_BYTES`                                                                          | constant | library                  |
| `logfile::MAX_LOG_BYTES`                                       | `LOG_MAX_BYTES`                                                                            | constant | library                  |
| `MAX_CONFIG_BYTES`                                             | `CONFIG_MAX_BYTES`                                                                         | constant | no                       |
| `MAX_META_FILE_BYTES`, `MAX_PACKED_REFS_BYTES`                 | `META_FILE_MAX_BYTES`, `PACKED_REFS_MAX_BYTES`                                             | constant | no                       |
| `MIN_WINDOW`                                                   | `MIN_WINDOW_TOKENS`                                                                        | constant | no                       |
| `ESCAPE_LEN`                                                   | `ESCAPE_BYTES`                                                                             | constant | no                       |
| `Raw*SegmentConfig`, `RawSegmentsConfig` (config, not wire)    | `*SegmentPatch`, `SegmentsPatch`, as `CommonSegmentPatch`                                  | type     | only in parse error text |
| `nested_hrdr_zero_window_used_pct_derivation`                  | `a_used_percentage_gives_the_used_tokens_and_a_zero_window_is_unknown`                     | test     | no                       |
| `build_context_compaction_trigger_and_missing_window_fallback` | `the_context_gauge_turns_critical_at_the_compaction_trigger_and_is_plain_without_a_window` | test     | no                       |
| `claude_code_2_1_337`                                          | `the_captured_claude_code_2_1_337_payload_is_read_in_full`                                 | test     | no                       |
| `antigravity_cli_1_5_25`                                       | `the_captured_antigravity_cli_1_5_25_payload_is_read_in_full`                              | test     | no                       |

What a user has to change: an embedder fails to compile until it uses the new
library name. TOML and JSON spellings do not change. hrdr (`crates/hrdr-tui`)
embeds hudr and pins 0.5. Its tests read `HudState::branch` (slice 15) and the
three subagent count fields (slice 21).

Checked and fine: the other config keys, `HUDR_CONFIG` and `HUDR_LOG`, the CLI
flags, module names. `HUDR` in `scripts/screenshots.*` is the project's stated
exception. `HudInput`, the `Raw*` wire types and their fields, the harness
settings keys and the Codex item names are fixed from outside and stay.

## Rust idiom

No new dependency is needed for any item here. Errors are written by hand, as
today.

1. **Lints not adopted.** `Cargo.toml` has no `[lints.clippy]`. Sites found by
   reading, not by clippy:
   - `format_push_string`, 2: `dropped_fields_warning`, `build_git`
     (`git grep -n 'push_str(&format!' -- src`). `write!` drops a temporary
     `String`.
   - `assigning_clones`, 2: `derive_state`, `merge_value`
     (`git grep -nE '^ *\*?[a-z_.]+ = [a-z_]+\.clone\(\);' -- src`).
   - `map_unwrap_or`, 3: `Config::parse_str`, `run_doctor_with`,
     `build_context`.
   - `use_self`, 1: `HudState::from_input`.
   - `or_fun_call`, `unused_peekable`, `manual_let_else`, `redundant_pub_crate`:
     none seen.
2. **Errors drop their source.** `RenderError`, `ConfigError` and `CodexError`
   have an empty `impl Error`
   (`git grep -n 'std::error::Error for .* {}' -- src`, 3). Each gets `source`.
   `Config::apply_value` turns a `toml` error into a `String`: it gets a variant
   that keeps the error.
3. **`String` as an error type** in a library
   (`git grep -nE "Result<[^>]*, (String|&'static str)>" -- src`):
   `ColorSpec::resolve` with `parse_color_str` become a `ColorError` enum;
   `Config::resolve_palette` and `validate_segment_colors` an error holding the
   key and that source; `apply_to_document` a named type implementing `Error`,
   for a `tui` that is not a table. `check_document`'s text is a drift report,
   not an error: it becomes `Option<String>`. `validate_segment_colors` also
   formats 40 key strings on every load of a config file: build the key only on
   error.
4. **A `_` arm on our own enum.** `build_codex_status_line` ends its `SegmentId`
   match with `_ => {}`, so a new segment is silently neither mapped nor listed
   as omitted. Name the arms.
5. **Types that should carry the rule:**
   - `sync_codex_config` takes `dry_run` and `check`, and `check` wins: a
     `SyncMode` enum.
   - `load_codex_document` returns `(DocumentMut, bool)`: an
     `Option<DocumentMut>`.
   - `DetachedStyle` and `DetachedMode` are one enum twice: keep `DetachedMode`
     with serde.
   - `drop_to_fit` takes `allow_empty`, false at every call: delete it.
   - `HudState`'s `subagents_running`, `subagents_total` and
     `subagents_reported`: `subagents: Option<SubagentCounts>`.
6. **Owned value where a borrow does.** `simple_segment` takes `value: String`
   and only formats it. Take `&str`, which removes 6 copies
   (`git grep -nE '^ {8}(model|effort|session|sb|vim|label)\.to_string\(\),$' -- src/segments.rs`).
   This helps the startup budget: some are made before `enabled` is checked.
7. **Discarded failures:**
   - `atomic_write_file` drops a failed `set_permissions`, which leaves the file
     with other permissions: return it.
   - `run_preview` skips a built-in payload that does not parse: `expect` it.
   - `format_toml_snippet` drops `apply_to_document`'s result without saying why
     it cannot fail.
   - `render_with`, `resolve_color` and `resolve_style` drop a colour or palette
     error and fall back. The fallback stays, since a render has nowhere to
     report it; say so. Only a `Config` changed after loading can reach it.
8. **Public API docs.** 21 public types and functions have no `///` (fields and
   variants not counted), in `config.rs`, `theme.rs` and `git.rs`. 23 public
   functions returning `Result` have no `# Errors`. Counts come from a script
   over the source; `cargo rustdoc --all-features --lib -- -W missing_docs` and
   `cargo clippy --all-features -- -W clippy::missing_errors_doc` list them.

Nothing found: `unwrap`, `expect` or `panic!` in production code, `unsafe`,
`#[allow]` (the 3 `#[expect]`s carry reasons), `static mut`, mixed module
styles. `HudState`'s `String` paths are decision 1.

## Slices, in build order

The CI step comes first, so every move is checked without `cli`. Then the moves,
the one fix in a function about to be cut, the cuts, the renames and the idiom.
One commit per new module, cut or rename.

### CI

1. Add a step to the `linux` job:
   `cargo clippy --no-default-features --lib --locked -- -D warnings` and
   `cargo test --no-default-features --lib --locked`. Add both to AGENTS.md
   "This project" in place of "CI never builds without `cli`". Neither was run
   for this plan: fix what they find here. Proof: both fail on a planted ungated
   use of `clap`.

### Moves

Each is one source file. Old public paths are kept with `pub use`. Proof for
each: the old and new lines differ only in what "Splitting is a move" allows,
and `cargo nextest list` shows the same test function names before and after,
module paths left out and duplicates counted. Must not break: the public paths,
the build without `cli`. No runtime cost: release builds use LTO and one codegen
unit.

2. **`state.rs`** into `wire`, `parse`, `usage`, `quota`.
   - The parent keeps `HarnessKind`, `IngestOptions`, `CompactionThreshold`,
     `QuotaStatus`, `HudState`, the entry points, `derive_state`,
     `detect_harness`, `extract_subagents`, `extract_sandbox`, `clean_opt`,
     `first_non_empty`, `now_unix` and `trim_ascii_bytes`. The children use what
     they need through `super::`.
   - `RawModel::clean_display_name`, which calls those two helpers, stays in the
     parent in its own `impl` block, so `wire` needs no code from its parent.
   - `replace_lone_surrogates`' test moves with it. `HudInput` and every `Raw*`
     stay reachable as `hudr::state::…`, with serde names untouched.
   - Update `src/state.rs` in AGENTS.md "This project" and in the backlog.
3. **`config.rs`** into `segments`, `overrides`, `palette`.
   - `segments`: the segment tables and patch forms, `DirStyle`, `QuotaGauge`,
     `DetachedStyle` and its `From`. No `impl Config`.
   - `overrides`: `ConfigOverrides`, and an `impl Config` block with
     `apply_overrides` and `apply_value`; `merge_value` and `merge_mismatch`.
   - `palette`: `PaletteOverrides`, `resolve_color`, and an `impl Config` block
     with `resolve_palette`.
   - The parent keeps `Config`, loading, `validate`, `validate_segment_colors`,
     `check_pct`, `ConfigError`, `SegmentId`, the layout types and
     `CodexConfig`.
4. **`lib.rs`**: `RenderError`, the three `run_render_*` functions,
   `load_render_config` and `read_stdin` to `run.rs`, with the `best_effort_*`
   tests. The `cli` gate goes on the `mod` line and on the `pub use` that keeps
   the old paths. Update the module list in AGENTS.md.
5. **`render.rs`** into `layout`, `ansi`.
6. **`segments.rs`**: the quota code to `segments/quota.rs`, with its three
   tests.
7. **`codex.rs`** into `status_line`, `atomic_write`. Update the file name for
   the item names in AGENTS.md "This project".

### Fix before the cuts

8. **The raw path for both lookups** (decision 1, which must be settled first).
   `derive_state` gives `git::resolve` and, as `settings_dir`, the Claude
   settings lookup the trimmed and stripped text. Give both the unchanged value
   of the field `first_non_empty` picks, so a blank `current_dir` still falls
   through to `cwd`. A `fix` commit of its own, with a `Fixed` entry. Test: a
   repository in a directory whose name holds `U+202E`, which `sanitize_text`
   strips and every OS allows; it must be seen to fail without the fix. A
   leading space would prove nothing, as trimming leaves one inside a path, and
   Windows drops a trailing one. Add to AGENTS.md "This project" that
   `HudState`'s three directory fields are display text, not paths. The bug was
   read from the source, not run. Must not break: the sanitised `HudState`
   fields.

### Cuts

Proof for each: the reviewer puts the pieces back and compares them with the old
function; the named function's tests pass unchanged. Must not break: output
bytes, and for slice 10 which fields are dropped and reported.

9. `derive_state`.
10. `parse_payload`, `extract_quotas`.
11. `build_codex_status_line`, `atomic_write_file`. The byte-for-byte Codex
    fixture test must pass.
12. `build_context`, `build_quota`.
13. `run_doctor_with`, `run_subcommand`, `locate_git_dirs`.
14. The two benchmark `main`s and the long smoke test. Gates and assertions stay
    the same.

### Renames

Proof: the build and tests, plus `git grep -w` for each old qualified or unique
name (`HudState::branch`, `ColorSpec::Hex`, `MAX_LOG_BYTES`) finds only this
plan and the changelog. A bare field name proves nothing: `branch` is also a
wire field. Each user-visible one gets a `Breaking` entry with both names.

15. The library names: `common`, `HudState::git`, `ColorSpec::Text`, the two
    public byte limits. Must not break: the JSON and TOML spellings.
16. The private constants, the patch types and the four tests.

### Idiom

Each comes with a test where behaviour can change. None adds a dependency.

17. Add `[lints.clippy]` with the shared lints and fix what it finds. The real
    list comes from clippy's first run.
18. **Errors outside Codex** (items 2 and 3): `source` on `RenderError` and
    `ConfigError`, `ColorError`, the palette error, the `apply_value` variant,
    the key built only on error. `Breaking`. Test: `source()` is `Some` for each
    wrapped error. Messages stay as they are.
19. **All Codex API changes:** `CodexError`'s `source`, the `apply_to_document`
    error, `check_document`, `SyncMode`, `load_codex_document` and the `_` arm
    (items 2 to 5). `Breaking`.
20. **`DetachedMode` with `drop_to_fit`.** `Breaking` for `DetachedStyle`. The
    TOML spellings `sha`, `tag_or_sha` and `hide` must not change.
21. `SubagentCounts`. `Breaking`. The reported-zero tests must still pass.
22. Item 6 alone: `&str` in `simple_segment`, with its benchmark. Output does
    not change.
23. Item 7, which changes behaviour: a `Fixed` entry, and a test for the
    permissions error if one can be provoked.
24. Item 8: the missing docs.
25. Set `exclude` in `Cargo.toml` to `/AGENTS.md`, `/docs/`, `/.github/`,
    `/scripts/` and `/pkg/`. Today only `docs/images/` is excluded. No code
    includes a file from these, and the release jobs read `pkg/` from the
    checkout. Proof: `cargo package --list`, and `cargo package --locked` in CI.

## What breaks silently here

- **The build without `cli`.** hrdr uses it, and CI does not make it until
  slice 1.
- **Intra-doc links.** CI runs no `cargo doc`. After a move, run it with
  `RUSTDOCFLAGS=-D warnings`, with and without default features.
- **Lost tests.** A forgotten `mod` line drops them and CI stays green. CI
  selects no test by name, so there are no filters to update.
- **Docs that name files or items:**
  - AGENTS.md "This project": `src/state.rs`, `src/codex.rs`, the module list,
    the line about `cli` in CI.
  - [The compact window item](../backlog/compact-window-lookup.md):
    `gauge_window`, the `compact_window` plumbing.
  - hrdr's `docs/plan/05-statusline-usage.md` names
    `HudState::subagents_reported` (slice 21).
  - The README names no source file.
- **Config keys.** No slice renames one. An unknown key rejects the whole file,
  and a render then draws the default bar with exit 0.
- **Wire names.** Renaming a `HudState` field is safe. Renaming a `HudInput`
  field is not: its Rust name is the JSON name unless `serde` renames it.
- Nothing uses `module_path!`, `file!`, `#[path]` or a log target.
  `include_bytes!` in `tests/captured_payloads.rs` does not move.
  `scripts/ci-changes.sh` sends new `src/` paths to the Rust jobs. No slice
  changes the default look, so the screenshot stays.

## Checks

- **Every slice:** the commands in AGENTS.md "This project", the two no-`cli`
  commands of slice 1, and `CHANGELOG.md` where a user would notice.
- **Slices on the render path** (8, 9, 10, 12, 13, 17, 18, 20, 21, 22):
  `bench_inproc` and `bench_spawn` against one baseline, built before slice 2
  and kept in a checkout of its own. Every slice is compared with it, never with
  the slice before, so small losses cannot add up.
  - Run at least 10 interleaved pairs, baseline then slice, under `gatr perf` on
    a quiet machine.
  - First time the baseline against itself the same way. If that spread exceeds
    the limit, the run does not count.
  - Limit on the median p50 over the baseline: 5% for each in-process scenario,
    0.1 ms for the cold start. Cold starts compare `hudr - noop`, which
    `bench_spawn` prints. More blocks the slice.
  - The benchmarks' own gates still apply. CI keeps checking no timing.
- **Only CI proves:** Windows and macOS, the tests on `rust-version` (Linux),
  the packaging and the release rehearsal.

## Order against other work

- Plans 01 to 06 are done. The one open pull request (a Dependabot bump of
  `actions/download-artifact`) edits other steps of `ci.yml` than slice 1.
- [Dropping the compact window lookup](../backlog/compact-window-lookup.md)
  (deletes `src/claude.rs`) edits `state.rs` and `lib.rs`. Whichever lands
  second follows the code.
- The [Codex sync bug](../backlog/codex-sync-symlink.md) is fixed after slice
  11, so `atomic_write_file` is moved (7) and cut (11) first. The Git lookup bug
  is slice 8. The [preview payload](../backlog/preview-codex-payload.md) and the
  [`.deb` fix](../backlog/deb-glibc-depends.md) can land at any time.

## Left alone

- The files without a new module in the survey, for the reasons there or because
  they have one responsibility.
- `segments.context.bold_filled`. It reads like part of the `filled_*` family,
  but it applies to the warn and critical states too, so `filled_bold` would
  mislead. Any later config key rename waits for
  [the lenient-render idea](../backlog/lenient-config-render.md).
- `HarnessArg::kind`, `RenderArgs::overrides` and
  `CommonSegmentConfig::into_patch`: `kind` returns an `Option`, `overrides`
  borrows, and `into_patch` is private and named as the rules ask.
- Inline tests: all are far under the limit, and they move only with their code.
- The preview payloads: a lookup table.
- `HudInput`'s flat shape and every name fixed from outside.

## Decisions for the owner

1. **`HudState`'s `cwd`, `project_dir` and `git_worktree` are `String`**, and
   the rule says paths are `Path`. What a user sees today: in a directory whose
   name ends with a space, or holds a control or bidi character, the bar shows
   no branch or another directory's, and Claude Code's gauge may read another
   project's settings. Options: (a) hold the raw `PathBuf` and sanitise where
   drawn, which moves the safety boundary and hands embedders unsafe text; (b)
   keep them as display text, give the Git lookup and the Claude settings lookup
   (`settings_dir`) the raw path, and say so in "This project"; (c) only change
   the type, which fixes nothing. Recommend (b). Settle it before slice 8.
2. **Unit suffixes** on `ctx_used`, `ctx_window`, `padding`, `fallback_width`,
   `max_width`. `MIN_WINDOW` gains `_TOKENS` because `claude.rs` reads windows
   written in tokens, thousands and millions, and `MAX_THOUSANDS` beside it is
   not in tokens. `ctx_window` sits among token fields and follows the payload's
   `context_window`. Options: leave these five, or add `_tokens` and `_cols`.
   Recommend leave: three are config keys users have set.
3. **`ci.yml`** could be split into checks and a reusable release workflow.
   Options: leave, or split. Recommend leave: a split changes the job gates and
   secret passing, which only a real tag fully proves.
4. **Release.** Ship all the `Breaking` slices in one 0.7.0 (recommended), or
   let them go out with whatever cut comes next.
