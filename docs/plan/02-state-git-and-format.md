# 02 — Harness state, zero-fork git, and formatting

Status: **planned**.

## Goal

Build the pure-Rust data plane: add `serde` (`derive`) and `serde_json` via
`cargo add`, deserialize harness JSON from `stdin`, normalize state across
Antigravity CLI (`agy`), Claude Code (`claude`), `hrdr`, Codex CLI (`codex`),
and generic payloads, resolve git branches/worktrees/refs directly from disk
with zero subprocess spawns, format `k`/`m`/`b` token counts with overflow-safe
integer rounding, and strip terminal control and BiDi override sequences from
untrusted strings.

## Module layout

- `src/state.rs` — raw `serde` wire structs, `IngestOptions`, harness detection,
  fallback config readers (`settings.json`, `config.toml`), and normalized
  `HudState`.
- `src/git.rs` — `GitOptions` and zero-fork `.git`
  directory/worktree/submodule/`packed-refs` resolver.
- `src/format.rs` — `u128`-backed integer `k`/`m`/`b` number formatting, cost
  formatting, percentage clamping, and C0/C1/BiDi sanitization.

`IngestOptions` (`strip_effort_suffix`, `claude_settings_fallback`,
`codex_config_fallback`) and `GitOptions` (`detached: DetachedMode`,
`show_state: bool`) live in Phase 02 with `Default` implementations so Phase 02
compiles and tests independently before `src/config.rs` lands in Phase 03.

## Normalized state (`src/state.rs`)

`HudState` is the harness-independent input to the segment engine:

```rust
pub struct HudState {
    pub harness: HarnessKind,
    pub cwd: Option<String>,
    pub project_dir: Option<String>,
    pub git_worktree: Option<String>,
    pub branch: Option<GitInfo>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub ctx_used: Option<u64>,
    pub ctx_window: Option<u64>,
    pub used_pct: Option<f64>,
    pub compaction: Option<CompactionThreshold>,
    pub provider: Option<String>,
    pub model_name: Option<String>,
    pub effort: Option<String>,
    pub quota: Option<QuotaStatus>,
    pub subagents_running: usize,
    pub subagents_total: usize,
    pub task_count: usize,
    pub agent_state: Option<String>,
    pub cycle_mode: Option<String>,
    pub sandbox: Option<String>,
    pub vim_mode: Option<String>,
    pub session_name: Option<String>,
    pub cost_usd: Option<f64>,
    pub ttft_secs: Option<f64>,
    pub terminal_width: Option<u16>,
}
```

Empty or whitespace-only strings on incoming fields (`cwd`, `project_dir`,
`model.display_name`, `model.id`, `model.effort`, `effortLevel`, `session_name`)
normalize to `None`. Directory basename extraction splits on both `'/'` and
`'\\'` (`dir.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(dir)`),
preserving `"/"` (and drive roots) when `cwd` is a root path, matching both
`statusline-command.sh` and `hrdr`.

### Harness detection and per-harness rules

`HarnessKind` (`Antigravity`, `Claude`, `Hrdr`, `Codex`, `Generic`) resolves
from `--harness` when explicit, else from payload discriminators:

1. **Antigravity CLI (`agy`):**
   - Matched when `.product == "antigravity"`.
   - Reads `workspace.current_dir` (fallback `cwd`, `workspace.project_dir`),
     `model.{id, display_name, effort}`,
     `context_window.{total_input_tokens, total_output_tokens, context_window_size, used_percentage, current_usage}`,
     `quota` (bucket map:
     `{ remaining_fraction, remaining_amount, reset_time, reset_in_seconds, disabled }`),
     `subagents` (`[{ name, role, status }]` — counts `status == "running"` and
     total length), `task_count`, `agent_state`, `cycle_mode`,
     `sandbox.enabled`, `vim.mode`, `conversation_title`, `cost.total_usd`, and
     `terminal_width`.
   - **Effort suffix deduplication:** Antigravity sets `model.display_name` to
     `"Gemini 4 Carbon (Medium)"` while also setting `model.effort` to
     `"medium"`. When `model.effort` is non-empty and
     `options.strip_effort_suffix` is `true`, `hudr` strips a trailing
     case-insensitive `(low|medium|high|xhigh|max)` suffix along with any
     preceding ASCII whitespace
     (`trim_end_matches(|c: char| c.is_ascii_whitespace())`) without pulling in
     `regex`, matching `statusline-command.sh`'s
     `\s*\((?i:low|medium|high|xhigh|max)\)$`.
   - **Quota selection:** across non-disabled entries in `quota`, selects the
     bucket with the lowest `remaining_fraction` (most constrained active quota)
     so multi-bucket payloads always surface the tightest limit.

2. **Claude Code (`claude`):**
   - Matched when `.product == "claude"` or when `.product` is absent and any
     Claude statusline field is present (`workspace`, `context_window`,
     `session_id`, `transcript_path`, `output_style`, `rate_limits`, or
     `cost.total_cost_usd`).
   - Reads `workspace.{current_dir, project_dir, git_worktree}` (fallback
     `cwd`), `model.{display_name, id}`, `context_window`,
     `cost.total_cost_usd`, `rate_limits.{five_hour, seven_day}` (converting
     `used_percentage` into `remaining_fraction = 1.0 - used_percentage / 100.0`
     for unified `quota` support), `vim.mode`, and `terminal_width`.
   - **Effort fallback:** when `effort` is absent in the stdin payload and
     `options.claude_settings_fallback` is `true`, reads
     `${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json` (bounded at 256 KiB) and
     extracts top-level `effortLevel` via a minimal `#[derive(Deserialize)]`
     struct. Missing or malformed `settings.json` silently yields `None` so
     rendering never fails.

3. **`hrdr` (`kryptic-sh/hrdr`):**
   - Matched when `.product == "hrdr"` or when `hrdr`-specific fields
     (`tokens_in`, `ctx_used`, `auto_compact_at`, `compaction_reserved`, `ttft`)
     appear at top level.
   - Supports both a flat `hrdr_app::StatusInputs` JSON serialization (`dir`,
     `branch`, `tokens_in`, `tokens_out`, `ctx_used`, `context_window`,
     `auto_compact_enabled`, `compaction_reserved`, `auto_compact_at`,
     `provider`, `model`, `session`, `sandbox`, `effort`, `ttft`,
     `terminal_width`) and the standard nested schema.
   - Preserves `hrdr`'s `provider` + `model` split (`provider://model` canonical
     `ModelRef` identity) and `hrdr`'s compaction-trigger calculation so the
     context gauge escalates to critical at the exact token count `hrdr`
     compacts at (`auto_compact_at`, else
     `context_window - compaction_reserved`).

4. **Codex CLI (`codex`) stdin adapter:**
   - Matched when `.product == "codex"` or Codex session fields
     (`model_reasoning_effort`, `token_usage`, `codex_version`, `thread_id`) are
     present.
   - Maps `cwd`, `model`, `model_provider`, `model_reasoning_effort` (falling
     back to `${CODEX_HOME:-~/.codex}/config.toml` top-level
     `model_reasoning_effort` when `options.codex_config_fallback` is `true` and
     omitted from JSON; handled via a minimal line/TOML key read in Phase 02 and
     unified with `toml` in Phase 03),
     `token_usage.{total_token_usage, last_token_usage, model_context_window}`,
     `rate_limits.{primary, secondary}`, `sandbox_policy`, `thread_name` /
     `thread_title`, and `terminal_width`.

5. **Context usage unification (all harnesses):**
   - `ctx_used`: `Some(sum)` when `current_usage` is present (including
     `Some(0)` when explicit zero counts are reported, so Phase 03's
     `show_when_empty = true` can distinguish an explicit zero from an absent
     object); else explicit `ctx_used` / `used_tokens`; else derived from
     `(used_percentage * context_window_size / 100.0).round() as u64` when
     `used_percentage` is present and `context_window_size > 0`.
   - `ctx_window`: `Some(w)` only when `w > 0` (`0` means unknown in
     Antigravity's schema and normalizes to `None`).
   - `used_pct`: explicit `context_window.used_percentage` when finite, else
     `ctx_used as f64 / ctx_window as f64 * 100.0` when `ctx_window` is
     `Some(w)` (`w > 0`).

## Zero-fork git reader (`src/git.rs`)

Walks ancestor directories starting from `cwd` (`Path::new`) without
`fs::canonicalize` (avoiding symlink/UNC filesystem round-trips):

1. **Locate `.git` entry and lexically normalize paths:**
   - Pure lexical normalizer (`normalize_lexical(path: &Path) -> PathBuf`)
     collapses `.` and `..` components in memory without touching disk.
   - Directory `<dir>/.git`: `gitdir = normalize_lexical(<dir>/.git)`,
     `commondir = gitdir.clone()`, `worktree_name = None`.
   - Regular file `<dir>/.git` (bounded read, 4 KiB cap): parse `gitdir: <raw>`,
     trim `\r\n` and spaces, resolve `<raw>` relative to `<dir>` (never process
     `cwd`), and apply `normalize_lexical`. Read `<gitdir>/commondir` (bounded 4
     KiB) if it exists, resolve relative to `<gitdir>`, and apply
     `normalize_lexical` (so Git's standard `../..` inside
     `.git/worktrees/<name>/commondir` collapses cleanly to `<repo>/.git`);
     otherwise `commondir = gitdir.clone()`.
   - Linked worktree name is inferred via
     `gitdir.strip_prefix(commondir.join("worktrees"))` over the lexically
     normalized paths.
2. **Parse `<gitdir>/HEAD` (bounded 4 KiB):**
   - `ref: refs/heads/.invalid` (Git 2.45+ `reftable` placeholder `HEAD`):
     return `None` rather than rendering `.invalid`.
   - `ref: refs/heads/<branch>` -> `GitHead::Branch(branch)`. Works on unborn
     branches (`No commits yet on main`) with no loose ref or `packed-refs`
     needed.
   - `ref: <other_ref>` -> strip `refs/tags/` or `refs/` prefix for display.
   - Raw 40-char (SHA-1) or 64-char (SHA-256) hex digest -> detached `HEAD`
     (note `statusline-command.sh`'s `git branch --show-current` hid detached
     `HEAD`; `hudr` defaults `detached = "sha"` and offers `"hide"` and
     `"tag_or_sha"`):
     - When `options.detached == DetachedMode::TagOrSha`, walk lightweight loose
       tags under `<commondir>/refs/tags` (bounded depth supporting `/` tag
       namespaces) and stream `<commondir>/packed-refs` (`BufRead::read_until`,
       bounded at 8 MiB) matching either lightweight tag OIDs or peeled `^<oid>`
       lines immediately following annotated tag entries. Unpacked annotated
       loose tags store the tag object OID rather than the commit OID and are
       intentionally not zlib-inflated from `.git/objects`.
     - Otherwise return the 7-char short SHA
       (`GitHead::Detached { short_sha, tag: None }`).
3. **Optional operation state (`options.show_state == true`):**
   - Cheap `metadata` existence checks on `<gitdir>/rebase-merge`,
     `<gitdir>/rebase-apply`, `<gitdir>/MERGE_HEAD`,
     `<gitdir>/CHERRY_PICK_HEAD`, `<gitdir>/REVERT_HEAD`, and
     `<gitdir>/BISECT_LOG`.
4. **Hard zero-fork guarantee:** enforced by `clippy.toml` banning
   `std::process::Command::new`.

## Token formatting and input sanitization (`src/format.rs`)

### Compact `k` / `m` / `b` counts (`fmt_tokens(n: u64) -> String`)

Widens `n` to `u128` (`let v = u128::from(n);`) before adding half-unit rounding
offsets so no `u64` input — `u64::MAX` included — can ever overflow, and
promotes across unit ceilings so boundary values never render as `"1000.0k"` or
`"1000.0m"`:

- `v < 1_000`: exact decimal digits (`"0"`, `"840"`, `"999"`).
- `v >= 1_000`: round to tenths of thousands (`tenths_k = (v + 50) / 100`). If
  `tenths_k < 10_000`, emit `"{whole}k"` when `tenths_k % 10 == 0`
  (`1_000 -> "1k"`, `1_049 -> "1k"`, `200_000 -> "200k"`) else
  `"{whole}.{frac}k"` (`12_400 -> "12.4k"`, `88_244 -> "88.2k"`).
- When `tenths_k >= 10_000` (starting at `999_950`), compute tenths of millions
  (`tenths_m = (v + 50_000) / 100_000`). If `tenths_m < 10_000`, emit
  `"{whole}m"` when `tenths_m % 10 == 0` (`999_950 -> "1m"`,
  `1_000_000 -> "1m"`, `1_048_576 -> "1m"`) else `"{whole}.{frac}m"`
  (`1_540_000 -> "1.5m"`).
- Otherwise compute tenths of billions
  (`tenths_b = (v + 50_000_000) / 100_000_000`) and emit `"b"` with the same
  whole-vs-tenth rule (`u64::MAX -> "18446744073.7b"`).

Intentional improvement over `statusline-command.sh`: `fmt_num` tested
`v == int(v)` _before_ rounding to one decimal place, which rendered `1_048_576`
as `"1.0m"` and `999_950` as `"1000.0k"`. Checking `tenths % 10 == 0` _after_
rounding produces `"1m"` for both while matching every clean decimal and tenth
elsewhere.

### Terminal escape and BiDi sanitization (`sanitize_text(s: &str) -> Cow<'_, str>`)

Every external string (`cwd` basename, git branch/tag/worktree name, model name,
provider, session title, effort string) passes through `sanitize_text`:

- Zero-allocation `Cow::Borrowed(s)` fast path when no character is an ASCII C0
  control (`0x00..=0x1f`, `0x7f`), a UTF-8 C1 control (`U+0080..=U+009F`), or a
  Unicode BiDi override/isolate scalar (`U+202A..=U+202E`, `U+2066..=U+2069`).
- Otherwise allocates once, replacing `\t`, `\r`, and `\n` with `' '` and
  stripping ESC (`\x1b`), all other C0/C1 controls, and BiDi overrides/isolates
  so untrusted branch or directory names cannot inject ANSI SGR, OSC 52
  clipboard writes, or right-to-left segment spoofing into the host TUI.

## Exit checks

1. Fixture tests covering real payloads for Antigravity (`statusline.md`
   payload, including multi-space effort suffixes), Claude Code (early-turn and
   mid-session payloads, with and without `settings.json` `effortLevel`), `hrdr`
   (both flat `StatusInputs` and nested), Codex CLI, empty `{}` JSON, root `"/"`
   `cwd`, and malformed JSON.
2. Git filesystem tests in `tempfile` directories covering: standard
   `.git/HEAD`, unborn branch, `reftable` `.invalid` stub, nested subdirectory
   discovery, linked worktree with `../..` in `commondir` (asserting
   `worktree_name` resolves), submodule `.git` file, detached `HEAD` short SHA,
   annotated peeled tag (`^sha`) and namespaced lightweight tag in
   `packed-refs`, CRLF line endings in `.git` and `HEAD`, and non-git directory.
3. Boundary unit tests for `fmt_tokens` (`0`, `999`, `1_000`, `1_049`, `1_050`,
   `12_400`, `200_000`, `999_949`, `999_950`, `1_000_000`, `1_048_576`,
   `999_950_000`, `1_000_000_000`, `u64::MAX`).
4. Security unit tests proving branch/dir strings containing
   `\x1b]52;c;evil\x07`, `\x1b[31m`, C1 `U+009B` (CSI), and BiDi `U+202E` emit
   zero control or BiDi codepoints in `HudState`.
