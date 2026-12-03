# 03 — TOML config, TokyoNight theme, and ANSI renderer

Status: **planned**.

## Goal

Add `toml` and `unicode-width` via `cargo add`, load and validate
`~/.config/hudr/config.toml` (falling back to embedded TokyoNight/lualine
defaults when absent), build configurable status segments with Nerd Font icons
and colors, fit them to `terminal_width` via priority dropping and
Unicode-column-safe truncation, and emit minimal ANSI escape sequences on a
single buffered write.

## Module layout

- `src/config.rs` — TOML schema, theme/icon/color modes, per-segment overrides,
  conversion into `IngestOptions` / `GitOptions`, and semantic validation.
- `src/theme.rs` — TokyoNight and classic-256 palettes, `ColorSpec` parsing
  (`#rrggbb`, ANSI-256 index, named theme slots), truecolor/256/`$NO_COLOR`
  resolution, and Nerd/Unicode/ASCII icon tables.
- `src/segments.rs` — segment builders producing styled `Run`s and context gauge
  cell splits.
- `src/render.rs` — width resolution, `left`/`right` layout, priority-drop loop,
  display-column ellipsis truncation, and minimal-SGR ANSI serializer.

## TOML configuration schema (`src/config.rs`)

Missing `~/.config/hudr/config.toml` returns `Config::default()` with zero
writes to disk. Present files are parsed with `#[serde(deny_unknown_fields)]` so
typos in key names fail loudly with file path and TOML span context rather than
silently doing nothing.

```toml
# ~/.config/hudr/config.toml — all keys optional; defaults shown
theme = "tokyonight"          # "tokyonight" | "tokyonight-storm" | "classic" | "catppuccin-mocha" | "nord"
icons = "nerd"                # "nerd" | "unicode" | "ascii" | "none"
color = "auto"                # "auto" | "always" | "256" | "never"
separator = " | "

[layout]
mode = "truncate"             # "truncate" | "wrap"
padding = 0                   # columns subtracted from available terminal_width
# fallback_width = 120        # optional cap when stdin terminal_width and $COLUMNS are both unset
left = [
  "dir",
  "git",
  "tokens_in",
  "tokens_out",
  "context",
  "model",
  "effort",
  "subagents",
  "tasks",
  "quota",
]
right = []                    # optional flush-right segments, e.g. ["session", "cost", "ttft"]

[palette]                     # optional per-slot overrides on top of `theme`
# separator_fg = "#565f89"

[segments.dir]
enabled = true
priority = 0                  # lower priority number = kept longest when narrow
icon = "\uf15b"               #  buffer/file icon
style = "basename"            # "basename" | "tilde" | "project_rel"
max_width = 32

[segments.git]
enabled = true
priority = 2
icon = "\ue0a0"               #  git branch
detached = "sha"              # "sha" | "tag_or_sha" | "hide"
show_worktree = false
show_state = false
max_width = 36

[segments.tokens_in]
enabled = true
priority = 5
icon = "\uf062"               #  arrow-up

[segments.tokens_out]
enabled = true
priority = 6
icon = "\uf063"               #  arrow-down

[segments.context]
enabled = true
priority = 1
format = " {used} of {max} "
show_when_empty = false
warn_percent = 70.0
critical_percent = 85.0

[segments.model]
enabled = true
priority = 3
icon = "\uf525"               #  model icon
show_provider = true
strip_effort_suffix = true
max_width = 40

[segments.effort]
enabled = true
priority = 4
icon = "\uf0e7"               #  bolt
claude_settings_fallback = true

[segments.subagents]
enabled = true
priority = 7
icon = "\U000f06a9"           # 󰚩 robot/subagents (hidden when 0)
active_only = true

[segments.tasks]
enabled = true
priority = 8
icon = "\uf013"               #  gear/tasks (hidden when 0)

[segments.quota]
enabled = true
priority = 9
icon = "\U000f04c5"           # 󰓅 gauge/quota (hidden when absent)
show_below_percent = 100.0    # set e.g. 25.0 to show only when remaining quota <= 25%
warn_remaining_percent = 25.0
critical_remaining_percent = 10.0

[segments.cost]
enabled = false
priority = 10
icon = "$"

[segments.session]
enabled = false
priority = 11
icon = "\uf075"               #  comment/session
max_width = 28

[segments.sandbox]
enabled = false
priority = 7

[segments.vim]
enabled = false
priority = 8

[segments.mode]               # Antigravity cycle_mode (plan/auto/accept-edits) or agent_state
enabled = false
priority = 8

[segments.ttft]               # hrdr time-to-first-token
enabled = false
priority = 12
```

Every `[segments.<name>]` table accepts common styling overrides (`enabled`,
`priority`, `icon`, `fg`, `bg`, `bold`, `max_width`) in addition to its
segment-specific keys.

## Theme and color system (`src/theme.rs`)

### Built-in palettes

1. **`tokyonight` (default):** folke TokyoNight "Night" 24-bit RGB palette
   (matching `hjkl` and `tmxr`) mapped onto the lualine segment roles from
   `dotfiles/.config/agents/statusline-command.sh`:
   - `dir` fg: `#7aa2f7` (blue)
   - `git` fg: `#bb9af7` (magenta/purple)
   - `tokens_in` fg: `#7dcfff` (cyan)
   - `tokens_out` fg: `#f5aae2` (pink)
   - `context` filled ok: bg `#1d596b`, fg `#e6edf3`; warn (`>= warn_percent`):
     bg `#e0af68`, fg `#16161e`; critical (`>= critical_percent` or `hrdr`
     compaction trigger): bg `#f7768e`, fg `#16161e`; empty rest: bg `#292e42`,
     fg `#a9b1d6`
   - `model` fg: `#9ece6a` (green), `provider://` prefix `#737aa2`
   - `effort` fg: `#f7768e` (coral red)
   - `subagents` fg: `#7dcfff`, `tasks` fg: `#e0af68`, `quota` fg: `#9ece6a`
     (warn `#e0af68`, critical `#f7768e`), `cost` fg: `#e0af68`, `session` fg:
     `#a9b1d6`, `sandbox` fg: `#bb9af7`, `vim` fg: `#9ece6a`, `mode` fg:
     `#bb9af7`, `ttft` fg: `#737aa2`
   - `separator` fg: `#565f89` (TokyoNight comment grey)
2. **`classic`:** exact ANSI-256 color indices from `statusline-command.sh`
   (`dir = 75`, `git = 141`, `tokens_in = 117`, `tokens_out = 213`,
   `context_filled_ok = fg 255 on bg 30`, `context_empty = fg 250 on bg 236`,
   `model = 83`, `effort = 204`, `separator = 244`), extended consistently onto
   new segments (`provider = 244`, `subagents = 117`, `tasks = 214`,
   `quota = 83` with warn `214` / critical `204`, `cost = 214`, `session = 250`,
   `sandbox = 141`, `vim = 83`, `mode = 141`, `ttft = 244`,
   `context_warn = fg 16 on bg 214`, `context_critical = fg 16 on bg 204`;
   setting `warn_percent = 100.0` and `critical_percent = 100.0` keeps flat
   `bg 30` across `0..=100%` as in `statusline-command.sh`).
3. **`tokyonight-storm`, `catppuccin-mocha`, `nord`:** companion presets using
   the same semantic slots.

### Color mode resolution

- `color = "never"`, or `color = "auto"` when `$NO_COLOR` is non-empty or
  `$TERM == "dumb"`: emit zero ANSI SGR escapes; context bar marks filled vs
  total via plain text (`" 88.2k/1m (14%) "`) so fill state is not lost without
  background color.
- `color = "256"`, or `color = "auto"` when neither `$COLORTERM` (`truecolor` /
  `24bit`) nor `$WT_SESSION` nor truecolor `$TERM` hints are present: quantize
  RGB colors onto the 256-color cube/grayscale ramp (preserving explicit
  `ansi256` indices verbatim).
- `color = "always"` or truecolor `auto`: emit 24-bit `\x1b[38;2;R;G;Bm` /
  `\x1b[48;2;R;G;Bm` (and `\x1b[38;5;Nm` when an explicit 256-color index was
  configured).

### Icon fallback modes

- `icons = "nerd"` (default): Nerd Font v3 glyphs matching
  `statusline-command.sh` (``, ``, ``, ``, ``, ``, `󰚩`, ``, `󰓅`).
- `icons = "unicode"`: standard non-PUA Unicode (`↑`, `↓`, `⚡`, `●`, `⚙`) —
  matches `hrdr`'s non-Nerd mode.
- `icons = "ascii"`: 7-bit ASCII prefixes (`in:`, `out:`, `git:`, `mdl:`,
  `eff:`).
- `icons = "none"`: values only, no icons.

## Context usage bar (`src/segments.rs`)

Computes a sanitized fill fraction `frac` from `state.used_pct`:

```rust
let pct = state
    .used_pct
    .filter(|p| p.is_finite())
    .unwrap_or(0.0)
    .clamp(0.0, 100.0);
let frac = pct / 100.0;
let char_count = label.chars().count();
let filled = ((frac * char_count as f64).round() as usize).min(char_count);
let split_byte = label
    .char_indices()
    .nth(filled)
    .map_or(label.len(), |(idx, _)| idx);
let (used_part, empty_part) = label.split_at(split_byte);
```

- When `show_when_empty == false` and both `ctx_used.unwrap_or(0) == 0` and
  `pct == 0.0`, omits the segment (matching `statusline-command.sh` before the
  first turn). When `show_when_empty == true` and `ctx_window` is known, renders
  `" 0 of {max} "`.
- Threshold level compares `pct` against `warn_percent` and `critical_percent`
  (or `hrdr`'s `CompactionThreshold` token count when supplied).
- Splits strictly on UTF-8 character boundaries (`char_indices`) and emits at
  most two SGR transitions (`filled_style` + `empty_style` + reset) rather than
  one escape sequence per character. (Note: `(frac * len).round()` can differ by
  1 cell from `statusline-command.sh`'s integer
  `((used_int * (len + 1) + 50) / 100) - 1` formula on non-midpoint fractions.)
- Degrades cleanly when `ctx_window` is `None`: renders `" {used} ctx "` if
  `ctx_used` is positive, or `" {pct:.0}% ctx "` if only `used_pct` is known.

## Width-adaptive layout and ANSI serializer (`src/render.rs`)

### Width resolution

1. `--width <cols>` CLI override (`Some(0)` yields `avail_width = 0`)
2. `state.terminal_width.filter(|&w| w > 0)` from harness stdin JSON (`0`
   treated as unset)
3. `$COLUMNS` environment variable (parsed as positive `u16 > 0`)
4. `config.layout.fallback_width.filter(|&w| w > 0)`
5. Subtract `config.layout.padding` via `saturating_sub`; if no width source was
   set, render without dropping or truncating. If `avail_width == 0`, emit
   `\x1b[0m` (or `""` under `color = "never"`) with `0` visible columns.

### Fitting algorithm (`mode = "truncate"`, default)

Measured exclusively in terminal display columns via
`unicode_width::UnicodeWidthStr::width` / `UnicodeWidthChar::width` over plain
text runs (ANSI escapes have zero display width):

1. **Per-segment `max_width` cap:** segments with long dynamic strings (`dir`,
   `git`, `model`, `session`) pre-clamp their text value to `max_width` columns
   with `…` (`\u{2026}`, 1 column).
2. **Right-side reservation:** mirrors `hrdr_tui::status_truncate_line_split` —
   if `right` has non-empty segments, reserve `right_width + 2` minimum gap; if
   `right` alone exceeds `avail_width`, drop lowest-importance `right` segments
   first, then clamp.
3. **Priority-drop loop on `left`:** while `left_width > avail_for_left` and
   `kept_left.len() > 1`, drop the kept segment maximizing
   `(segment.priority, position_index)` — dropping higher-number
   (lower-importance) segments first, breaking ties from right to left
   (`tokens_out` drops before `tokens_in`).
4. **Final column clamp (`truncate_runs_to_width`):** if the surviving content
   still exceeds `avail_width` (`avail_width >= 1`), reserve 1 column for `…`
   (`budget = avail_width - 1`) and walk chars tracking
   `UnicodeWidthChar::width`:
   - Wide (2-column CJK/emoji) characters that would exceed `budget` stop the
     walk whole.
   - Zero-width combining marks (`cw == 0`) stay attached to the last accepted
     base character (and none are accepted when `0` base characters fit in
     `budget`), preventing orphaned combining marks before `…`.
5. **Wrap mode (`mode = "wrap"`):** packs `left` followed by `right` across
   multiple `\n`-joined lines, never splitting an individual segment across a
   line break unless a single segment exceeds `avail_width`.

### Minimal SGR emission

`serialize_ansi` tracks the currently active `Style` across adjacent runs, emits
`\x1b[...m` only when the style changes, resets background before dim separators
(`|`) after the context gauge, and terminates every line with `\x1b[0m` so
styles never bleed into the host TUI.

## Exit checks

1. `classic` theme test against the `statusline.md` Antigravity fixture verifies
   segment order, Nerd Font icons, effort-suffix stripping, ANSI-256 color
   indices, active `subagents` / `tasks` / `quota` badges, and the documented
   post-rounding `fmt_tokens` (`"1m"` on `1_048_576`) and `(frac * len).round()`
   gauge behavior.
2. Sweep `--width` from `200` down to `0` columns over ASCII, Nerd Font PUA,
   combining marks (`e\u{0301}`), and 2-column CJK branch/directory names: every
   output line's visible display width (with ANSI stripped) is `<= width`, valid
   UTF-8, free of orphaned combining marks or split escape sequences, and ends
   with `\x1b[0m` when color is enabled.
3. `$NO_COLOR=1` and `--color=never` tests assert zero `\x1b[` sequences in
   output while preserving readable context progress.
4. Invalid `config.toml` (unknown key, invalid hex color,
   `warn_percent > critical_percent`) returns a descriptive span-aware error
   naming the key, and `cargo machete` stays green.
