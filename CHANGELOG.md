# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.8.0] - 2026-12-27

### Changed

- **Breaking:** three config keys now say that they count columns, and the old
  names are not read any more. Until you rename them in `config.toml` and
  `layout.toml`, a render uses the default for that one setting and keeps the
  rest of your config. Nothing in the bar tells you: the log names the old keys
  (the first 20 dropped keys in a file), and `hudr doctor` fails and names one
  at a time, both with the new name among the valid keys. `preview` and `codex`
  refuse the config. `padding` in Claude's own `statusLine` setting keeps its
  name.
  - In `[layout]`, or at the top level of `layout.toml`, `padding` is now
    `padding_cols` and `fallback_width` is now `fallback_width_cols`.
  - `max_width` in a segment's table, such as `[segments.dir]`, is now
    `max_width_cols`.
- **Breaking:** on Linux and macOS, a `config.toml` that `hudr codex sync`
  changes always gets mode `600`, as when Codex saves it, and belongs to the
  account that ran sync and the group that new files get there. If other
  accounts read it, or you ran sync as root for another user, they can no longer
  read it after such a sync, even if it was `644`: set its owner, group and mode
  again. Sync used to keep the mode and, where it could, the group. A read-only
  config becomes writable for its owner. On Windows, the file no longer keeps
  attributes such as hidden. A sync that finds nothing to change leaves the file
  alone.
- One bad key in the config no longer costs a status bar the whole config. A
  render drops only what it cannot use (an unknown key, a value of the wrong
  type or out of range, an unknown name, a color that does not resolve), uses
  the default for it and keeps the rest; it used to draw the default bar. In a
  list such as `layout.left` only the bad entry goes, or the whole list if none
  is left. A file that cannot be read or is not TOML is still ignored as a
  whole. The log names each dropped key and the reason, the first 20 of them in
  a file. The bar itself shows no sign of it, so look there, or run
  `hudr doctor`, when a setting has no effect. `doctor` still reports such a
  config as invalid, and `preview` and `codex` refuse it. A fault in
  `layout.toml` no longer affects `config.toml`, or the reverse. In the library,
  `run_render_best_effort` does the same, while `run_render_reporting` and
  `run_render_from_reader` still fail on such a config.
- The error for a config where `layout`, `segments`, or the `dir`, `git`,
  `model`, `effort`, `subagents` or `quota` table in `segments`, is not a table
  names a different type, in every command that reports it, the log and the
  library's `config::ConfigError`: `layout = 5` now gives
  `expected struct LayoutPatch` in place of `expected struct RawLayoutConfig`,
  and `segments.dir = 5` gives `expected struct DirSegmentPatch` in place of
  `expected struct RawDirSegmentConfig`.
- **Breaking (library API):** the fields that hold the three renamed config keys
  are renamed with them, and two fields of `state::HudState` now say that they
  count tokens.
  - `config::LayoutConfig::padding` is now `padding_cols`, and `fallback_width`
    is now `fallback_width_cols`.
  - `config::CommonSegmentConfig::max_width` is now `max_width_cols`.
  - `HudState::ctx_used` is now `ctx_used_tokens`, and `ctx_window` is now
    `ctx_window_tokens`. The payload field `ctx_used` keeps its name.
  - The old config keys fail at run time, not when you compile.
    `Config::load_from` returns an error for a file with one, and
    `Config::apply_value` refuses the whole table, so use the new names in the
    tables you pass to it. `Config::load_best_effort` drops only the old key.
- **Breaking (library API):** the closure passed to
  `state::ingest_bytes_reporting_with_compact_window` receives the directory
  exactly as the payload sent it, no longer trimmed or sanitized. The signature
  is the same. Use the path for lookups only: a closure that prints it must
  sanitize it first.
- **Breaking (library API):** these public names changed, with no alias for the
  old ones. These renames change no config key and no payload field.
  - `state::HudState::branch` is now `git`: it holds a `GitInfo`, not only the
    branch.
  - The `style_cfg` field of `config::SimpleSegmentConfig`, `DirSegmentConfig`,
    `GitSegmentConfig`, `ModelSegmentConfig`, `EffortSegmentConfig`,
    `SubagentsSegmentConfig` and `QuotaSegmentConfig` is now `common`.
  - `theme::ColorSpec::Hex` is now `ColorSpec::Text`: it also holds color names
    and `ansi256:N`.
  - `MAX_STDIN_BYTES` is now `STDIN_MAX_BYTES`, and `logfile::MAX_LOG_BYTES` is
    now `logfile::LOG_MAX_BYTES`.
- **Breaking (library API):** `state::HudState::subagents`, an
  `Option<SubagentCounts>`, replaces `subagents_running`, `subagents_total` and
  `subagents_reported`. It is `None` where `subagents_reported` was `false`;
  otherwise read the counts from the `running` and `total` fields of the new
  `state::SubagentCounts`. `total` is an `Option`: always `Some` for a list (an
  empty one is zero of zero), and `None` where the payload counts only the
  running ones.
- **Breaking (library API):** `state::HudInput::subagents` is an
  `Option<RawSubagents>`, to take counts as well as a list. Wrap a list in
  `RawSubagents::List`. If you made up entries to get your counts across, pass
  `RawSubagents::Counts(RawSubagentCounts { running, total })` instead, with
  `None` for a total you do not know.
- **Breaking (library API):** the errors for config colors and for
  `Config::apply_value` are typed. Their text is the same.
  - `theme::ColorSpec::resolve` fails with the new `theme::ColorError` in place
    of a `String`.
  - `config::Config::resolve_palette` fails with the new
    `config::ConfigColorError` in place of a `String`. It holds the key and the
    `ColorError`.
  - `config::ConfigError` has three new variants, for errors that were
    `Invalid`: `Color` for a color that does not resolve, and, from
    `apply_value`, `Override` for an unknown key or a value of a type or name
    its key does not take, and `Serialize` for a config that TOML cannot hold.
    Add them to an exhaustive `match`, and to code that looks for `Invalid`. A
    percentage that is out of range or conflicts with another is still
    `Invalid`, and so is a table in `apply_value` where the config has a plain
    value, or the reverse.
- **Breaking (library API):** the functions in `codex` changed:
  - `sync_codex_config` takes a `SyncMode` (`Write`, `DryRun` or `Check`) in
    place of `dry_run` and `check`. Where you passed `check`, use `Check`,
    whatever `dry_run` was.
  - `load_codex_document` returns `Option<DocumentMut>` in place of
    `(DocumentMut, bool)`: `None` where the file does not exist, which gave an
    empty document before; `unwrap_or_default()` gives that back.
  - `check_document` returns `Option<String>` in place of `Result<(), String>`:
    how the document drifted, or `None` if it matches.
  - `apply_to_document` fails with the new `TuiNotTableError` in place of a
    `&'static str`. It implements `Error` and has the same text.
- **Breaking (library API):** `config::ConfigSource` is gone, and
  `config::Config::load_from` returns the `Config` alone, so drop the tuple:
  `let cfg = Config::load_from(path)?`. The new `Config::source_paths(path)`
  names every file that the load looks for, whether it exists or not: `path` and
  the `layout.toml` beside it, which `ConfigSource` left out where both exist.
  - It reads nothing, and also serves where the load fails and for
    `load_best_effort`. Until one of the files changes, appears or disappears, a
    reload gives the same result.
  - Where you matched `ConfigSource::Defaults`, check that none of these files
    exists. `ConfigSource::File` held the first one that does.
- **Breaking (library API):** `config::DetachedStyle` is gone, with its
  conversion. `config::GitSegmentConfig::detached` holds a `git::DetachedMode`,
  which has the same variants and now implements `Deserialize` and `Serialize`.
  Import that one, and drop the `.into()` where you converted. The config key
  keeps its values.
- **Breaking (library API):** `state::RawCodexUsageBucket` has a new field,
  `total_tokens`. Add it where you build the struct from a literal: with `None`
  the context in use is input plus output, where 0.7.2 added input and cached
  tokens (see the context gauge under Fixed below).
- Library: `RenderError`, `config::ConfigError` and `codex::CodexError` return
  the error they hold from `source()`. Their own text still includes that
  error's text, so code that prints the whole chain now shows it more than once.
- The crates.io package leaves out `docs/`, `scripts/`, `pkg/`, `.github/` and
  `AGENTS.md`. Building, testing and the examples need none of them.

### Added

- Library: `config::Config::load_best_effort` loads a config as a render does
  (see above). It never fails, and returns the config with a one-line message
  for each file that has a problem. `Config::load_from` still refuses such a
  file.
- `subagents` in the payload can hold counts, for a harness that keeps no list:
  `{"running": 1, "total": 2}` is shown like a list with those numbers. `total`
  is optional: without it `segments.subagents.active_only = false` shows only
  the running ones. Without `running` there is no segment. A count that is not a
  whole number from zero up is dropped alone and named in the log, and an object
  that has other fields but neither count is dropped whole, as before.
- Library: `render::render_lines` returns the status bar as data, for a program
  that draws it itself and would otherwise parse the escape sequences that
  `render` writes. It takes the arguments of `render` and returns the lines,
  each a list of `segments::StyledRun`, with their colors already reduced to
  what the terminal can show. The number of lines is the height of the bar, at
  least 1, unless a `separator`, `icon` or context `format` in the config holds
  a line break: that stays inside its run.
- Library: `config::Config::limit_to_ascii` limits a loaded config to ASCII, for
  a host whose screen cannot draw anything else. Call it last, after
  `Config::apply_value` and `Config::apply_overrides`; for a bar without color,
  set `Config::color` to `ColorMode::Never`.
  - It lowers `icons` to `ascii`, where `none` stays `none`. A segment's own
    `icon` that is not all ASCII gives way to the icon set's, and such a
    `separator` or context `format` to the default.
  - Text from the payload, Git and paths can still hold other characters, and a
    text that is cut to fit still ends in `…`.

### Fixed

- The error for an unknown key in `[segments.dir]`, `git`, `model`, `effort`,
  `subagents` or `quota` now lists the valid keys, in `hudr doctor` and the
  other commands that report it, and in the log, which cuts a long list. The
  error also points at the key, where it pointed at the table's header, and at
  the value where one of the keys that segments share has a wrong one, such as
  `max_width_cols = -1`. The other tables did all this already.
- The `.deb` packages now declare the glibc that hudr needs, `libc6 (>= 2.28)`.
  The amd64 package asked for 2.34, so apt refused to install it on Debian 10
  and 11 and Ubuntu 20.04, whose glibc is new enough, and the arm64 package
  declared no dependency at all.
- If you pipe Codex's token usage into hudr yourself (Codex has no way to send
  it), the context gauge no longer counts cached tokens twice, which could
  nearly double it. It now shows the `total_tokens` of `last_token_usage`, as
  Codex's own gauge does, or input plus output where that is missing or zero.
- The context gauge for piped Codex usage no longer disappears after a
  compaction, or drops to 0 with `segments.context.show_when_empty` on, until
  the next response. It shows Codex's estimate of the compacted context. When a
  request does not fit the window, the gauge is still hidden (or 0) in a long
  session, and in a short one now shows Codex's figure, which is too low, until
  the next response or compaction.
- `hudr preview` shows the token counts and the context gauge for Codex. Its
  sample payload used field names that hudr does not read.
- In a directory whose path holds a character that hudr strips from its output
  (a control character or a bidirectional override such as U+202E), or ends in a
  space, the bar now shows the Git branch, and under Claude Code it uses the
  project's `autoCompactWindow` and `autoCompactEnabled` settings. Both were
  looked up at the path without those characters, which does not exist.

## [0.7.2] - 2026-12-27

### Fixed

- `hudr codex sync` no longer makes a private Codex `config.toml` readable by
  other local users, on Linux and macOS, while it rewrites the file. It wrote
  the new content to a temporary file with default permissions and restricted it
  only afterwards. The temporary file is now private from the start and gets
  your config's permissions before any content. If those cannot be set, sync
  fails and leaves your config as it was; it used to ignore that. On Linux and
  macOS, a `config.toml` that sync creates now gets mode `600`.
- `hudr codex sync` keeps the group of `config.toml` on Linux and macOS. The
  file moved to the group that new files get there, which then got the access
  meant for the other one. If you are not in the file's group, sync cannot keep
  it, and the new group gets only the access that both the old group and
  everyone else had (`640` becomes `600`, `644` stays).

## [0.7.1] - 2026-12-26

### Fixed

- Under Claude Code the right end of the bar (the quota segment by default) is
  no longer cut off with an ellipsis. Claude Code indents the status line on
  both sides but passes the full terminal width in `$COLUMNS`, so hudr now takes
  4 columns off it there. `--width`, a payload's `terminal_width` and
  `layout.fallback_width` are still used as given. If you set `padding` in
  Claude's `statusLine`, set `layout.padding` to twice that value.

## [0.7.0] - 2026-12-26

### Added

- Built-in `[layout]` presets (`preset = "split"` and `preset = "two-line"`):
  `"split"` (the default) is a single-line left/right split, and `"two-line"`
  puts workspace, telemetry, and context on line 1 and model, effort, and quota
  on line 2. Library: `config::LayoutPreset` and `LayoutConfig::from_preset`.
- Multi-line status bars via `[[layout.lines]]` (`left` and `right` per row).
  When non-empty, each row renders on its own line in order (or wraps per row in
  `mode = "wrap"`), empty rows are skipped, and `hudr codex sync` / `print`
  collects segments across every configured row. Library: `config::LayoutLine`
  and `LayoutConfig::all_segments`.
- Sibling `layout.toml` auto-loading: `Config::load_from` automatically loads a
  `layout.toml` beside `config.toml` (replacing the whole `[layout]` table from
  `config.toml`, or layering over defaults when `config.toml` does not exist).
  `hudr doctor` notes when an active sibling `layout.toml` is found.

### Changed

- The default `[layout]` now splits segments across `left` (`model`, `effort`,
  `dir`, `git`, `subagents`, `background`, `tasks`) and `right` (`tokens_in`,
  `tokens_out`, `context`, `quota`), anchoring `model` at column 0 and aligning
  telemetry and quota to the right edge. Omitting `left` or `right` under
  `[layout]` inherits that side from the active `preset` (set `right = []` for a
  left-only bar).
- `layout.mode = "truncate"` now narrows and drops segments jointly across
  `left` and `right` by priority (highest priority number first, tie-breaking
  rightmost first) instead of fitting `right` first, so low-priority segments on
  `right` no longer starve high-priority segments on `left`.
- **Breaking (library API):** `config::LayoutConfig` gains the `preset` and
  `lines` fields, so code that builds a `LayoutConfig` or destructures every
  field of one must be updated.

## [0.6.0] - 2026-12-23

### Added

- `hudr --man-dir <DIR>` writes `hudr.1` and a man page for each subcommand
  (`hudr-codex.1`, `hudr-codex-sync.1` and the rest) into an existing directory.
  Library: `cli::write_man_dir`.

### Changed

- The `.deb`, `.rpm`, AUR, Alpine and Homebrew packages install a man page for
  each subcommand beside `hudr.1`, and the completions and man page tarball
  carries them all.
- The description in `hudr --help`, `hudr.1` and the package metadata is now
  "Fast, zero-fork, cross-platform statusline renderer for LLM tools", read from
  `Cargo.toml`: on crates.io, Homebrew, Scoop, Alpine and the `.deb` and `.rpm`
  packages as it stands, and on the AUR followed by " (binary release)".
- The AUR, Homebrew, Scoop and Alpine packages name
  <https://www.kryptic.sh/projects/hudr/> as their homepage, in place of the
  GitHub repository.
- The AUR package's maintainer changed from
  `kryptic.sh <hello at kryptic dot sh>` to `mxaddict <mxaddict@kryptic.sh>`,
  and the AUR repository's `LICENSE` is now the 0BSD license that Arch puts AUR
  package sources under, in place of a copy of hudr's MIT license; hudr itself
  is still MIT.
- **Breaking (library API):** `cli::Cli` gains the `man_dir` field, so code that
  builds a `Cli` or destructures every field of one must be updated.

### Removed

- Intel macOS (`x86_64-apple-darwin`): from this release there is no release
  archive for it, and the Homebrew formula installs on Apple Silicon only
  (`depends_on arch: :arm64`). Intel Macs can still `cargo install hudr`, but CI
  no longer builds or tests that target.

### Fixed

- `hudr --man` no longer lists a `hudr-help(1)` page, which does not exist.

## [0.5.0] - 2026-12-18

### Added

- `segments.quota.gauge` selects the quota gauge's fill direction: `remaining`
  (the default) drains the bar as quota is spent, while `used` fills it as quota
  is spent like Claude Code usage bars. Percentages and warn/critical colors
  still track the remaining quota, and the no-color output is unchanged.

## [0.4.3] - 2026-12-16

### Changed

- Narrowing the `quota` segment on tight terminal widths now prefers the
  tightest window from the active model's quota family (Gemini `gemini-*` for
  Gemini models, third-party `3p-*` for Claude and other third-party models),
  falling back to the overall tightest shown window when no model/provider is
  reported or no bucket from that family is shown.
- A prerelease tag no longer publishes to the AUR, the Homebrew tap or the Scoop
  bucket, and its release has no Alpine `.apk`. makepkg and abuild reject a
  hyphenated version, and the stable tap and bucket should not hold a
  prerelease. A prerelease still gets its GitHub Release, without the `.apk`,
  and its crates.io publish.
- A release's notes are the changelog's section for the tag, not GitHub's
  generated list of commits. The release carries the same files as before: the
  archives, packages and `.sha256` files, the completions and man page tarball,
  and the Alpine `.apk`.

## [0.4.2] - 2026-12-12

### Added

- A `background` segment for background commands still running, rendered only
  while there are any. It reads the flat `background_running` payload field
  `hrdr` already sends, has its own icon (`cogs` in the Nerd set, `⟳` in the
  Unicode set, `bg:` in the ASCII set), color and `[segments.background]`
  configuration, and sits after `subagents` in the default layout. Library:
  `HudInput::background_running` and `HudState::background_running`.

### Changed

- The `subagents` segment prefixes `🤖` before its count (the Nerd and Unicode
  icon sets) and renders a reported count of zero instead of disappearing, so a
  payload that carries a `subagents` list always shows how many sub-agents the
  session has. A payload without the list still renders no segment. Library:
  `HudState::subagents_reported` says whether the list was there.

## [0.4.1] - 2026-12-12

### Added

- A `cli` Cargo feature (on by default) holding the command-line dependencies —
  `clap`, `clap_complete`, `clap_complete_nushell`, `clap_mangen` and
  `toml_edit` — together with the `cli`, `codex`, `preview` and `doctor` modules
  and the `run_render_*` entry points. A consumer depending on `hudr` with
  `default-features = false` gets `state::ingest_bytes`, `render::render` and
  `Config::load_from` without a single CLI dependency in its build graph.
- Library: `state::HudInput`, the harness payload as typed structs (with every
  nested type and field public, and `#[non_exhaustive]` so construction starts
  from `HudInput::default()` and a field added later is not a breaking change),
  and `state::HudState::from_input`, which derives a state from it. A consumer
  can now build the renderer's input directly instead of producing harness JSON:
  `ingest_bytes` is the same derivation behind a serde parse of the payload, so
  both paths render the same state from the same values, and the JSON-only
  aliases (`effortLevel`, say) still parse.
- `Config::apply_value` merges a caller's table over the loaded config.

### Changed

- **Breaking (library API):** `Config::apply_cli_overrides` is replaced by
  `Config::apply_overrides`, which takes a `config::ConfigOverrides` — a plain
  struct of `Option<ColorMode>`, `Option<IconMode>` and `Option<HarnessKind>` —
  instead of the clap-derived `cli::RenderArgs`. Command-line arguments
  translate into it through `cli::RenderArgs::overrides`.
- hudr declares its minimum Rust version, 1.95 (`rust-version` in `Cargo.toml`),
  so `cargo install hudr` on an older toolchain stops with cargo's own message
  naming the version instead of a compile error.

## [0.4.0] - 2026-12-06

### Removed

- **Breaking (library API):** `IconSet::quota_separator`. It was `" "` in every
  icon mode since 0.3.0; the quota segment now uses a fixed single space, so
  code that reads the field or builds an `IconSet` by hand must be updated.

### Changed

- Under Claude Code the configured auto-compact window is also read from the
  project's `.claude/settings.local.json` and `.claude/settings.json` (in the
  payload's project directory, else its working directory), which outrank the
  user's `settings.json` key by key, as in Claude Code. A project that sets its
  own window, or turns auto-compact off, no longer shows the user's window early
  in a session.
- **Breaking (library API):** `claude::auto_compact_window` takes the project
  directory, and the closure passed to
  `state::ingest_bytes_reporting_with_compact_window` receives it.

### Fixed

- Two renders logging at the moment the log fills no longer both rotate it,
  which could replace the rotated history in `hudr.log.old` with a one-line log.
  Rotation now holds an exclusive lock on `hudr.log.lock`, a file kept beside
  the log, and moves the log only if it is still full.

## [0.3.1] - 2026-12-06

### Added

- Library: `claude::auto_compact_window`, which reads the auto-compact window
  Claude Code is configured with, and
  `state::ingest_bytes_reporting_with_compact_window`, which ingests a payload
  given that window.

### Fixed

- Under Claude Code the context gauge's window no longer jitters between turns
  or starts far off early in a session. hudr reads the configured auto-compact
  window (`$CLAUDE_CODE_AUTO_COMPACT_WINDOW`, else `autoCompactWindow` in
  `settings.json` under `$CLAUDE_CONFIG_DIR` or `~/.claude`; none when
  `autoCompactEnabled` is `false`) and shows it exactly whenever Claude Code's
  rounded percentage agrees with it and it fits the model's window. Otherwise (a
  per-model `/autocompact` window, `--autocompact`, project settings) the window
  is still worked out from the payload as in 0.3.0.

## [0.3.0] - 2026-12-06

### Added

- Library: `run_render_best_effort`, a render that never fails and returns its
  problems as log lines.

### Changed

- Under Claude Code the context gauge measures usage against the auto-compact
  window instead of the model's full window, matching the percentage Claude Code
  reports (measured against that window since Claude Code 2.1.336): with
  auto-compact at 500k on a 1M model, 450k of context reads `450k of 500k` at
  90% instead of `450k of 1m`. Claude Code does not report the window itself, so
  hudr works it out from the tokens and the percentage. That is approximate
  while usage is low: with a whole-number percentage the window can be off by
  tens of percent in the first few percent of usage, and moves between turns
  until the percentage reaches the tens. With auto-compact off, and for payloads
  identified as another harness (Antigravity's percentage counts output tokens
  too), the gauge uses the full window. Library: `HudState::ctx_window` is now
  the window `used_pct` is measured against, so under Claude Code it can be
  narrower than the model's window.
- Quota windows are separated by a single space instead of `·` (`/` with ASCII
  icons), and with color every window keeps the padding at the ends of its
  gauge, also in the compact form used for more than two windows, so each window
  reads as its own block.
- A render with stdin piped in (a harness running hudr with no subcommand) never
  writes to stderr and always exits 0, since a harness may mishandle stderr and
  Antigravity CLI turns the statusline off after repeated failures. A config
  that cannot be read falls back to the defaults, a render command line clap
  rejects falls back to the default arguments (ignoring any `--config` on it),
  and stdin that cannot be read or is not a JSON payload renders a blank status
  line; each is noted in the log (`hudr doctor` shows where). Scripts that
  relied on exit status 1 for a bad payload or config no longer get it.

## [0.2.6] - 2026-12-06

### Fixed

- Text serde_json refuses to decode no longer fails the whole payload; it reads
  as U+FFFD (`�`). That covers half of a UTF-16 surrogate pair (`\ud83d` with
  nothing after it, as when a harness cuts a title between the two halves of an
  emoji) and invalid UTF-8 (a title cut inside a multi-byte character).
- A field of the wrong type is now dropped even when the payload also has an
  unknown field nested deeper than serde_json's recursion limit; that used to
  fail the whole payload. A field that cannot be read and whose value nests that
  deep is dropped whole, as is one whose type reads its whole value (`model`,
  say) when that value nests that deep; either used to fail the payload.

## [0.2.5] - 2026-12-06

### Added

- A log of render warnings and errors, readable whatever a harness does with a
  statusline command's stderr: `$HUDR_LOG`, else
  `$XDG_STATE_HOME/hudr/hudr.log`, else `~/.local/state/hudr/hudr.log`, on every
  OS. Each line has an RFC 3339 UTC timestamp; at 1 MiB the log moves to
  `hudr.log.old`. `hudr doctor` shows the path and whether anything was logged.
- Library: `run_render_reporting`, `dropped_fields_warning`, the `logfile`
  module and `paths::hudr_log_path`.

### Changed

- Payload fields dropped for having the wrong type are noted in the log only, no
  longer on stderr, and `run_render_from_reader` no longer writes to stderr. A
  failed render still prints its error on stderr, and logs it as well.

## [0.2.4] - 2026-12-06

### Added

- `state::ingest_bytes_reporting`: `ingest_bytes` that also returns the paths of
  the payload fields it dropped for having the wrong type.

### Changed

- A payload field whose value has the wrong type (a string where a number
  belongs, say) is dropped on its own, with the segments that read it, instead
  of failing the whole payload and blanking the status line. Inside an object
  only the bad field goes: a negative `reset_in_seconds` drops just that value,
  not the window's usage. An array with one bad entry is dropped whole. hudr
  names the dropped fields in one
  `hudr: ignored payload fields of the wrong type: …` line on stderr. Malformed
  JSON is still an error.
- `hudr doctor` notes that under Antigravity CLI `color = "auto"` lowers
  truecolor to 256 colors, and that `color = "always"` keeps truecolor.
- The crates.io package leaves out the README screenshot (`docs/images/`), which
  the crate never reads.

### Fixed

- 256-color output never uses indices `16..=21`, which base16 terminal themes
  repurpose for their own colors. A `#rrggbb` that used to quantize there (near
  black, deep blue) now takes the nearest gray or cube color outside them, so it
  no longer changes with the terminal theme. This affects all 256-color output,
  including Antigravity CLI under `color = "auto"`. The `classic` preset's
  context and quota gauge text moves from index 16 to 232 for the same reason.

## [0.2.3] - 2026-12-06

### Fixed

- When the line is too narrow for every quota window, the quota segment now
  falls back to the single window with the least left instead of disappearing.
  With Antigravity's four limits, 0.2.2 dropped the whole segment at common
  terminal widths; it is only dropped now when even that one window does not
  fit.

## [0.2.2] - 2026-12-06

### Fixed

- Antigravity CLI: the quota segment showed only the `quota` bucket with the
  least left, so with four limits (Gemini and third-party Claude/GPT models,
  each 5-hour and weekly) three were hidden. Every enabled bucket is now shown,
  labelled `gem 5h`, `gem 7d`, `3p 5h` and `3p 7d` in that order; a bucket
  without a known label is shown by its name. A window that has not started
  (Antigravity sends `reset_in_seconds: 0`) shows no reset time. With more than
  two windows the segment drops reset times and gauge padding, so it is far less
  likely to be dropped whole on a narrow line.
- A quota gauge with any quota left now keeps at least one filled cell, so a
  nearly spent window still shows its warn/critical color instead of rounding to
  an empty bar.

## [0.2.1] - 2026-12-06

### Changed

- With color on, each quota window is drawn as a gauge like the context
  segment's: the filled share is the quota left, in the window's
  ok/warn/critical color with the context gauge's text color for that state, so
  the bar shrinks as the window is used; the used share sits on the context
  gauge's empty background. In this mode `segments.quota.fg` sets the fill color
  (`"default"` keeps the window's color) and `segments.quota.bg` the empty
  background (`"none"` removes it). Without color the windows stay plain text,
  colored by `fg` as before.

## [0.2.0] - 2026-12-06

### Changed

- The quota segment shows every rate-limit window the harness sends, each with a
  label, its own warn/critical color and the time until it resets (for example
  `5h 85% 2h13m · 7d 97% 4d3h`), instead of only the tightest window,
  unlabelled. Reset times come from `reset_in_seconds` or Claude Code's absolute
  `resets_at`. `show_below_percent` applies per window. A harness `quota` map
  (Antigravity) still shows its tightest bucket, now with its reset time.
- **Breaking (library API):** `HudState::quota` is replaced by
  `HudState::quotas`, `QuotaStatus` gains `label`, and `IconSet` gains
  `quota_separator`, so code that reads `quota` or builds either struct by hand
  must be updated.

### Removed

- **Breaking:** the effort segment no longer reads a level from harness config
  files when the `stdin` JSON has none: `effortLevel` from Claude Code's
  `settings.json` and `model_reasoning_effort` from Codex's `config.toml` are
  gone. Both could show a stale level, or one for a model without effort
  support; the segment now shows only what the harness sends. The
  `segments.effort.claude_settings_fallback` config key is removed, and a config
  that still sets it fails to load, which blanks the status line until the key
  is deleted (`hudr doctor` names it).

### Fixed

- Under Antigravity CLI, `color = "auto"` now emits 256 colors instead of
  truecolor. Antigravity converted truecolor to the 256-color cube alone, so the
  context gauge's dark gray background became index 17, which base16 terminal
  themes repurpose (often red or brown). hudr's own conversion also uses the
  grayscale ramp (index 236 for the default theme), and Antigravity passes
  256-color indices through unchanged. Set `color = "always"` to keep truecolor.

## [0.1.1] - 2026-12-06

### Fixed

- Claude Code 2.1.337 sends `effort` as an object (`{"level": "high"}`) instead
  of a string, which made `hudr` reject the whole payload with
  `invalid stdin JSON` and print nothing. Top-level `effort` and `model.effort`
  now accept either shape, so the status line renders again and the effort
  segment shows the level.

## [0.1.0] - 2026-12-05

### Added

- Initial `hudr` crate and binary, cross-platform XDG and harness path
  resolution (`src/paths.rs`), CLI surface (`--config`, `--width`, `--harness`,
  `--color`, `--icons`, `--completions`, `--man`), and multi-OS CI checks.
- Unified harness JSON ingestion (`src/state.rs` for Antigravity CLI, Claude
  Code with `settings.json` `effortLevel` fallback, `hrdr`, Codex CLI, and
  generic payloads), zero-fork disk `.git` resolution (`src/git.rs`: `HEAD`,
  linked worktrees/`commondir`, `packed-refs` peeled tags, `reftable` `.invalid`
  guard), `u128`-backed `k`/`m`/`b` token formatting, and C0/C1/BiDi escape
  sanitization (`src/format.rs`).
- TOML configuration with partial-override default preservation
  (`src/config.rs`), TokyoNight/Classic/Catppuccin/Nord palettes with
  24-bit/256/`$NO_COLOR` color resolution and Nerd/Unicode/ASCII/none icon sets
  (`src/theme.rs`), all 16 built-in segments including two-run context usage
  gauge with `hrdr` compaction threshold support (`src/segments.rs`), and
  width-aware ANSI renderer with priority dropping, truncation, and wrapping
  (`src/render.rs`).
- Codex CLI `[tui].status_line` surgical `toml_edit` sync (`hudr codex sync`
  with `--dry-run`, `--check`, and atomic sibling rename, plus
  `hudr codex print [--flags]`), built-in sample renderer (`hudr preview`), and
  read-only diagnostic checker (`hudr doctor`) inspecting Antigravity
  `shared-settings.json`, Claude / `~/.claude-work`, Codex, and `hrdr`.
- In-process (`examples/bench_inproc.rs`) and interleaved cold-process
  (`examples/bench_spawn.rs` vs `examples/noop.rs`) latency benchmarks,
  zero-allocation per-line `packed-refs` scanning in `src/git.rs` (2.4x faster
  on 10k-line files), and adversarial input hardening tests
  (`tests/adversarial.rs`).
- Cross-platform packaging templates (`pkg/aur`, `pkg/homebrew`, `pkg/scoop`,
  `pkg/alpine`), `[package.metadata.deb]` / `[package.metadata.generate-rpm]` in
  `Cargo.toml`, full 7-target release build / `smoke-cross` / `package` /
  tag-gated publish pipeline in `.github/workflows/ci.yml`, and installation and
  harness setup docs in `README.md`.

[Unreleased]: https://github.com/kryptic-sh/hudr/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/kryptic-sh/hudr/compare/v0.7.2...v0.8.0
[0.7.2]: https://github.com/kryptic-sh/hudr/compare/v0.7.1...v0.7.2
[0.7.1]: https://github.com/kryptic-sh/hudr/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/kryptic-sh/hudr/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/kryptic-sh/hudr/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/kryptic-sh/hudr/compare/v0.4.3...v0.5.0
[0.4.3]: https://github.com/kryptic-sh/hudr/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/kryptic-sh/hudr/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/kryptic-sh/hudr/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/kryptic-sh/hudr/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/kryptic-sh/hudr/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/kryptic-sh/hudr/compare/v0.2.6...v0.3.0
[0.2.6]: https://github.com/kryptic-sh/hudr/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/kryptic-sh/hudr/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/kryptic-sh/hudr/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/kryptic-sh/hudr/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/kryptic-sh/hudr/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/kryptic-sh/hudr/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/kryptic-sh/hudr/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/kryptic-sh/hudr/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/kryptic-sh/hudr/releases/tag/v0.1.0
