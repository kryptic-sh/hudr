# Design

How hudr's handling of harness payloads was checked, why some defaults are what
they are, and what was declined.

## Harness payloads

- Antigravity CLI: the payload fields and the statusline limits (300 ms
  debounce, 5 s timeout, 30 consecutive failures) were checked against
  `antigravity.google/docs/cli/statusline.md`.
- Codex: the item names `hudr codex sync` writes were checked against
  `StatusLineItem` in `openai/codex`
  (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`). 0.154.0 has no
  `provider` item, 0.180.0 does; hudr writes it only with
  `codex.combine_model_reasoning` off and `segments.model.show_provider` on.
- Codex usage piped in as JSON: `token_usage` is hudr's own name for Codex's
  `TokenUsageInfo` (`codex-rs/protocol/src/protocol.rs`), checked at 0.154.0
  against the source and the `token_count` events of local rollout files.
  `input_tokens` includes the cached ones and `output_tokens` the reasoning
  ones. The context in use is `last_token_usage.total_tokens`, which Codex's own
  gauge reads too: after a response it is the sum of the two, and after a
  compaction, a rollback or a new context window it is Codex's estimate, with
  every other count zero (`recompute_token_usage`). hudr takes the sum where the
  total is absent or zero, and reads zero in all of them as unknown.
- Codex's full window reads as unknown in a long session, whose total is past
  the window after a few responses, and too low in a short one, until the next
  response or compaction. Only a session that had used nothing before reads
  100%. When a request does not fit, `fill_to_context_window` sets the last
  total to the window less the session's previous total, at least 0, and every
  other count to zero, the session's included, so `tokens_in` and `tokens_out`
  restart from 0 as Codex's own counts do. hudr does not turn that into 100%:
  the same marks, with a total that is right, are left by a remote compaction, a
  rollback or a new context window after it (source read at `2cbbf0c9b5`,
  2026-09-08). Showing 100% only where the last total is 0, which those do not
  leave in practice, was declined on 2026-12-27: none of 80,529 `token_count`
  events in 405 local session files had these marks, since Codex compacts before
  the window is full.
- `hrdr`: the fields were checked against `kryptic-sh/hrdr`
  (`crates/hrdr-app/src/status.rs`). The JSON hudr receives is now
  `StatusLinePayload` in `crates/hrdr-app/src/statusline.rs`. No capture is
  needed, since hrdr embeds hudr (decided 2026-12-18).
- `subagents` is a list, or its counts for a harness or embedder that keeps no
  list (decided 2026-12-27). `running` is the one that is needed, since it is
  what the segment shows. A missing or dropped `total` stays unknown and is not
  drawn: taking it as `running` would claim that no sub-agent has finished.
  `running` above `total` is drawn as sent (`3/2`), so that the producer's
  mistake shows. Unknown fields are skipped as everywhere, but an object with
  fields and neither count is dropped and reported: it is one entry without its
  list, a map of entries or a misspelling.
- Claude Code 2.1.337 and Antigravity CLI 1.5.25 payloads were captured live on
  2026-12-06 and are pinned by `tests/captured_payloads.rs` (`tests/fixtures/`).
  [Claude Code's `five_hour` window](backlog/uncaptured-payloads.md) has not
  been.

Claude Code passes the full terminal width in `$COLUMNS` and none in the
payload, but indents the status line on both sides and clips what does not fit.
[Its docs](https://code.claude.com/docs/en/statusline.md) say to keep a line at
least four columns narrower than `COLUMNS`, and to also subtract twice the
`padding` of the `statusLine` setting. A ruler script as the status line
confirmed both on 2026-12-26 with Claude Code 2.1.358, at 60, 80, 120 and 228
columns: the visible area was `$COLUMNS - 4`, and `$COLUMNS - 8` with
`"padding": 2`. hudr takes the built-in indent off `$COLUMNS`
(`CLAUDE_INSET_COLS` in `src/render.rs`). It does not read the setting, so
`layout.padding_cols` has to make up for that.

To capture a payload, for instance after a harness release, hand the status line
to a script that saves stdin, then scrub paths, ids and the account email:

- Claude Code and Antigravity CLI: point a session's statusline at it
  (`--settings` on both).
- `hrdr`: set `statusline_command` (its README, "Custom status line").
- Codex: there is none to capture. In 0.154.0 `tui.status_line` is a list of
  built-in items, and no setting runs a command for the status line. 0.180.0
  adds only the MCP provider under [Declined](#declined).

## The configured auto-compact window

`claude::auto_compact_window` says what it does not read. The per-model window
that `/autocompact` saves is under `modelSettings`, in an undocumented format.
If one of the unread sources turns auto-compact off while the user or project
settings name a window, the gauge shows that window for the first few percent of
a session, until the percentage disagrees. This is accepted, since the whole
module
[goes once Claude Code sends the window](backlog/compact-window-lookup.md).

## A config with faults

A render drops only the config keys it cannot use and logs them, with no marker
in the bar; `doctor` reports the file as invalid, and `preview` and `codex`
refuse it (decided 2026-12-26). `Config::load_best_effort` does it, in
`src/config/lenient.rs`:

- What is valid has one definition, the strict load. Only a file that it refuses
  is searched: each value is put alone in an otherwise empty file and loaded.
- In a list only the bad entries go, so that one misspelled segment does not
  bring back every segment the user took out. A list with nothing left is
  dropped, since an empty one means "no segments". In a `[[layout.lines]]` row
  the bad key goes and the row stays.
- `warn_percent` above `critical_percent`, and the same for the quota, is a
  fault of the pair. The lower limit is dropped if its default settles the pair,
  else the upper one, else both.
- The number of checks is limited (`MAX_CHECKS`), to bound the time a render
  spends on a file full of junk. Past it nothing is kept of the file, and the
  log says that it has too many faults.
- `config.toml` and `layout.toml` are searched apart. If nothing of
  `layout.toml` can be used, the `[layout]` table of `config.toml` holds.

The log does not skip repeats: every render with the fault adds its line, as for
a payload field, and the log's rotation bounds the size.

## Reloading a config

A config comes from one path and the `layout.toml` beside it, and
`Config::source_paths` names both, for a program that embeds hudr and reloads
its config. `ConfigFiles` in `src/config.rs` is the one description of them, for
both loads, `source_paths` and `doctor`.

- Its argument (`--config`) and the environment pick the path in
  `paths::hudr_config_path`, never which files exist. So a missing
  `$HUDR_CONFIG` file means the defaults, not the next location, and no file
  outside the two can change the result.
- `source_paths` is a function of its own, not part of what a load returns
  (decided 2026-12-27). It then needs no second way for a load that fails, an
  embedder can read the files before it loads them, and a render does not pay
  for a list it ignores.
- An embedder is told to compare what reading each file gives, not its metadata.
  With Nix every file has the same modification time, so a link moved to a file
  of the same length looks unchanged. And a load takes only "not found" for a
  missing file: a directory without permission or a link loop is an error.
- A symbolic link is named as it is, not its target: the load follows it, and
  the `layout.toml` that counts is the one beside the link.

## Limits for a host

`Config::limit_to_ascii` limits a config to ASCII, for a screen that can draw
nothing else. It changes the config, not the render: `build_segments`, which is
public, and `build_narrow` read `config.icons` themselves.

- A setting that is not all ASCII is replaced whole by the default. Taking out
  single characters would leave text that nobody wrote.
- The `…` of a text that is cut to fit is left to the host (decided 2026-12-27):
  no config key holds it, and it is the same in every icon mode.

## The text of an error

The text of `RenderError`, `ConfigError`, `ConfigColorError` and `CodexError`
holds the text of the error they wrap, which `source` returns too. The commands
and the log print only the text and never follow the chain, so taking the cause
out of the text would hide it from the user.

## Defaults

- **`classic` theme:** an opt-in preset that keeps the 256-color indices of the
  `mxaddict/dotfiles` statusline script that hudr replaced. The script had no
  warn or critical gauge: those colors are hudr's own, and their text moved from
  16, a slot base16 terminal themes repurpose, to 232 in 0.2.4.
- **Quota visibility:** `segments.quota.show_below_percent` defaults to showing
  every window the harness sends, even barely used ones (the captured
  Antigravity payload has four). Declined on 2026-12-06: `90.0` (hide a window
  until a tenth of it is used) and `25.0` (only show it once low). Showing
  everything keeps the gauge draining in view, and anyone wanting a quieter line
  sets the key.
- **Paths:** `src/paths.rs` resolves them with `std` alone and does not use
  `hjkl-xdg` for now. Adding an env-first `home_dir()` to it and extracting it
  from `hjkl` into a crate of its own is tracked in `kryptic-sh/hjkl`'s backlog,
  for later reuse.

## Comparing speed

Passing the benchmarks' own limits does not show that a change made no render
slower. So a change to the code that a render runs is compared with a baseline,
with `bench_inproc` and `bench_spawn`:

- Build the baseline in a checkout of its own and run each build from its own
  root, since `bench_spawn` takes the binaries from `target/release` there. Work
  in several steps keeps one baseline, from before the first step, so that small
  losses cannot add up. The benchmark itself must be the same on both sides.
- On a quiet machine, run at least 10 pairs, the baseline and the change in
  turn. First run the baseline against itself the same way: if that alone
  differs by more than a limit below, the machine is too noisy to tell.
- The median p50 may be at most 5% over the baseline's in each `bench_inproc`
  scenario, and at most 0.1 ms over it for a cold start, where the figure is the
  `hudr - noop` that `bench_spawn` prints.

## Publish secrets

`publish-crates`, `aur-bin`, `brew-tap` and `scoop-bucket` read their secrets
from the organisation, so a key is rotated in one place for every kryptic-sh
repository (decided 2026-12-18, confirmed 2026-12-26). The `v*` tag policy of
the `release` environment gates those jobs. Moving the secrets into that
environment was declined: it would limit them to the jobs that name it, but each
repository would need its own copies.

## Minimum Rust version

`rust-version` in `Cargo.toml` is above hudr's real floor on purpose, to match
most kryptic-sh projects and leave room to use newer features. A lower one was
declined on 2026-12-06, when the floor was 1.89 (`File::try_lock` in
`logfile::rotate_if_full`; edition 2024 alone needs 1.85): 1.88 failed to build,
1.89 built and passed.

The `msrv` CI job runs on Linux only, so code gated on Windows or macOS, mostly
the dependencies', is built by stable alone. The risk is low: add Windows and
macOS to the job if such a build ever breaks on `rust-version`.

## Declined

- **A Codex MCP status line provider** (`tui.status_line_provider`, a `hudr mcp`
  server), 2026-12-06. `openai/codex` has an MCP-backed setting
  (`StatusLineSelection::Mcp` in `codex-rs/config/src/types.rs`; in 0.180.0, not
  in 0.154.0), but an MCP server is a long-lived daemon, while `hudr codex sync`
  plus the stdin JSON adapter needs no background process. Not planned even if
  Codex adds styling there.
- **Effort fallbacks that read harness config files, kept or made opt-in,**
  2026-12-06; they were removed. Claude's `settings.json` `effortLevel` and
  Codex's `config.toml` `model_reasoning_effort` showed stale levels (Codex's
  ignored profiles, `-c` overrides and `/model` switches), and Claude Code
  2.1.337 and later leaves `effort` out on purpose for models without it. The
  accepted cost: older Claude Code versions, and Codex payloads without effort,
  show no effort segment.
- **Dirty and ahead/behind counts in the git segment,** 2026-12-06. Without
  spawning `git`, a dirty count means a `stat` of every entry in the binary
  `.git/index`, which breaks the [startup budget](../AGENTS.md#this-project) on
  large repositories (worst on NTFS); ahead/behind needs a commit walk, and a
  cache shows stale numbers.
- **Shell-command segments** (`command = "..."`, Starship style). One subprocess
  per render breaks the zero-fork design and the
  [startup budget](../AGENTS.md#this-project) (above all with MSYS2/Git Bash and
  PowerShell on Windows), and a slow command risks Antigravity CLI's timeout and
  failure limit (above).
- **`git2` or `gix` for the branch.** Reading `.git/HEAD`, `gitdir:`,
  `commondir` and `packed-refs` takes a little `std::fs` code; a C library or a
  multi-crate Git stack slows builds, grows the binary and complicates the
  `zigbuild` musl and gnu targets, for nothing hudr uses.
- **`tokio`.** A render is one synchronous pass from stdin through the disk to
  stdout; a runtime adds binary weight and start-up cost.
- **`regex`** for the effort suffix in a model's name. It is one fixed pattern
  (`format::strip_effort_suffix`), and a regex engine is start-up and binary
  cost for it.
- **Flat input keys for hrdr** (`cost_usd`, `vim_mode`, `subagents_running`,
  `subagents_total`), 2026-12-26. `HudInput` reads the nested `cost`, `vim` and
  `subagents`; a second spelling of each has to be kept working, to save hrdr a
  few lines.
- **A `PathBuf` as sent in `HudState`** for `cwd`, `project_dir` and
  `git_worktree`, 2026-12-26. It would hand embedders text that is not
  sanitised.
- **`#[non_exhaustive]` on the public enums,** errors included, 2026-12-27.
  Before 1.0 a new variant is a `Breaking` entry in the changelog, and an
  embedder's exhaustive `match` then fails to compile, which shows it.
- **Splitting `ci.yml`,** 2026-12-26. It would change how the release jobs wait
  for the checks and get their secrets, and only a real tag proves that in full.
- **Renaming `segments.context.bold_filled` to `filled_bold`,** to match the
  `filled_*` keys, 2026-12-23. Those hold the colors of the normal state, while
  this one also applies to the warn and critical states.
