//! Width-adaptive statusline layout and minimal-SGR ANSI serialization.

use std::ffi::OsString;
use std::fmt::Write as _;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::config::{Config, LayoutMode};
use crate::segments::{BuiltSegment, StyledRun, build_narrow, build_segments};
use crate::state::{HarnessKind, HudState};
use crate::theme::{
    Color, ColorMode, Palette, ResolvedColorMode, Style, resolve_color_mode_with, rgb_to_ansi256,
};

/// Render `state` into a complete ANSI status bar terminated by `\n`.
pub fn render(state: &HudState, config: &Config, cli_width: Option<u16>) -> String {
    render_in_env(state, config, cli_width, |k| std::env::var_os(k))
}

/// [`render`] with the environment lookup used for color detection passed in.
///
/// Under Antigravity CLI, auto-detected truecolor is lowered to 256 colors.
/// Antigravity re-quantizes truecolor onto the 6x6x6 cube alone, so very dark
/// colors (near black or bluish black) land on indices `16..=21`, which base16
/// terminal themes repurpose. [`rgb_to_ansi256`] never picks those, and
/// Antigravity passes 256-color indices through unchanged. An explicit
/// `color = "always"` keeps truecolor.
fn render_in_env(
    state: &HudState,
    config: &Config,
    cli_width: Option<u16>,
    env: impl Fn(&str) -> Option<OsString>,
) -> String {
    let mut color_mode = resolve_color_mode_with(config.color, env);
    if config.color == ColorMode::Auto
        && state.harness == HarnessKind::Antigravity
        && color_mode == ResolvedColorMode::TrueColor
    {
        color_mode = ResolvedColorMode::Ansi256;
    }
    let avail_width = resolve_width(cli_width, state.terminal_width, config);
    render_with(state, config, color_mode, avail_width)
}

/// Pure testable rendering entry point with explicit color depth and width.
pub fn render_with(
    state: &HudState,
    config: &Config,
    color_mode: ResolvedColorMode,
    avail_width: Option<usize>,
) -> String {
    let palette = config
        .resolve_palette()
        .unwrap_or_else(|_| Palette::for_preset(config.theme));
    let left = build_segments(&config.layout.left, state, config, &palette, color_mode);
    let right = build_segments(&config.layout.right, state, config, &palette, color_mode);

    let sep_run = StyledRun {
        text: config.separator.clone(),
        style: Style::fg(palette.separator),
    };

    let lines = match avail_width {
        Some(0) => vec![Vec::new()],
        Some(width) => match config.layout.mode {
            LayoutMode::Truncate => {
                let narrow = |segs: &[BuiltSegment]| -> Vec<Option<BuiltSegment>> {
                    segs.iter()
                        .map(|seg| build_narrow(seg, state, config, &palette, color_mode))
                        .collect()
                };
                let (left_narrow, right_narrow) = (narrow(&left), narrow(&right));
                vec![layout_truncate_split(
                    Side {
                        segs: &left,
                        narrow: &left_narrow,
                    },
                    Side {
                        segs: &right,
                        narrow: &right_narrow,
                    },
                    width,
                    &sep_run,
                )]
            }
            LayoutMode::Wrap => layout_wrap(&left, &right, width, &sep_run),
        },
        None => vec![join_unbounded(&left, &right, &sep_run)],
    };

    serialize_ansi(&lines, color_mode)
}

/// Resolve the available terminal column budget from CLI flag, harness JSON,
/// `$COLUMNS`, and `config.layout.fallback_width`, minus `config.layout.padding`.
pub fn resolve_width(
    cli_width: Option<u16>,
    json_width: Option<u16>,
    config: &Config,
) -> Option<usize> {
    resolve_width_with(
        cli_width,
        json_width,
        |k| std::env::var_os(k),
        config.layout.fallback_width,
        config.layout.padding,
    )
}

/// Pure testable width resolver.
pub fn resolve_width_with(
    cli_width: Option<u16>,
    json_width: Option<u16>,
    env: impl Fn(&str) -> Option<OsString>,
    fallback_width: Option<u16>,
    padding: u16,
) -> Option<usize> {
    let raw = cli_width
        .or_else(|| json_width.filter(|&w| w > 0))
        .or_else(|| {
            env("COLUMNS")
                .and_then(|v| v.into_string().ok())
                .and_then(|s| s.trim().parse::<u16>().ok())
                .filter(|&w| w > 0)
        })
        .or_else(|| fallback_width.filter(|&w| w > 0))?;
    Some(usize::from(raw.saturating_sub(padding)))
}

/// Truncate `text` to at most `max_cols` display columns, appending `…` when
/// truncation occurs. Wide (2-column) characters are dropped whole at the
/// boundary, and zero-width combining marks stay attached to their base char.
pub fn truncate_text_to_width(text: &str, max_cols: usize) -> String {
    if UnicodeWidthStr::width(text) <= max_cols {
        return text.to_string();
    }
    if max_cols == 0 {
        return String::new();
    }
    if max_cols == 1 {
        return "\u{2026}".to_string();
    }

    let budget = max_cols - 1;
    let mut out = String::with_capacity(text.len().min(max_cols * 4));
    let mut used = 0usize;
    let mut has_base = false;

    for ch in text.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cw == 0 {
            if has_base {
                out.push(ch);
            }
            continue;
        }
        if used + cw > budget {
            break;
        }
        out.push(ch);
        used += cw;
        has_base = true;
    }
    out.push('\u{2026}');
    out
}

fn runs_width(runs: &[StyledRun]) -> usize {
    runs.iter()
        .map(|r| UnicodeWidthStr::width(r.text.as_str()))
        .sum()
}

fn seg_width(seg: &BuiltSegment) -> usize {
    runs_width(&seg.runs)
}

fn join_segments(segs: &[&BuiltSegment], sep: &StyledRun) -> Vec<StyledRun> {
    let mut out = Vec::new();
    for (i, seg) in segs.iter().enumerate() {
        if i > 0 && !sep.text.is_empty() {
            out.push(sep.clone());
        }
        out.extend(seg.runs.iter().cloned());
    }
    out
}

fn join_unbounded(
    left: &[BuiltSegment],
    right: &[BuiltSegment],
    sep: &StyledRun,
) -> Vec<StyledRun> {
    let left_refs: Vec<&BuiltSegment> = left.iter().collect();
    let right_refs: Vec<&BuiltSegment> = right.iter().collect();
    let mut out = join_segments(&left_refs, sep);
    if !right_refs.is_empty() {
        if !out.is_empty() {
            out.push(StyledRun {
                text: "  ".to_string(),
                style: Style::default(),
            });
        }
        out.extend(join_segments(&right_refs, sep));
    }
    out
}

/// One side of a truncated line: its segments and, index for index, the
/// narrower form (from [`build_narrow`]) to try before dropping each one.
#[derive(Clone, Copy)]
struct Side<'a> {
    segs: &'a [BuiltSegment],
    narrow: &'a [Option<BuiltSegment>],
}

/// Removes segments, highest priority number first, until the rest fit
/// `width`; a segment with a narrower form is swapped to it before it is
/// dropped.
fn drop_to_fit<'a>(
    side: Side<'a>,
    width: usize,
    sep_w: usize,
    allow_empty: bool,
) -> Vec<&'a BuiltSegment> {
    let mut chosen: Vec<Option<&'a BuiltSegment>> = side.segs.iter().map(Some).collect();
    let mut narrowed = vec![false; side.segs.len()];
    let min_keep = usize::from(!allow_empty);

    loop {
        let kept: Vec<usize> = (0..chosen.len()).filter(|&i| chosen[i].is_some()).collect();
        let total: usize = kept
            .iter()
            .filter_map(|&i| chosen[i].map(seg_width))
            .sum::<usize>()
            + sep_w * kept.len().saturating_sub(1);
        if total <= width {
            break;
        }
        let Some(&idx) = kept.iter().max_by_key(|&&i| (side.segs[i].priority, i)) else {
            break;
        };
        // Narrowing runs even on the last segment kept; only dropping it is
        // held back by `min_keep`.
        match side.narrow.get(idx).and_then(Option::as_ref) {
            Some(narrow) if !narrowed[idx] => {
                chosen[idx] = Some(narrow);
                narrowed[idx] = true;
            }
            _ if kept.len() > min_keep => chosen[idx] = None,
            _ => break,
        }
    }

    chosen.into_iter().flatten().collect()
}

fn layout_truncate_split(
    left: Side<'_>,
    right: Side<'_>,
    width: usize,
    sep: &StyledRun,
) -> Vec<StyledRun> {
    let sep_w = UnicodeWidthStr::width(sep.text.as_str());

    if right.segs.is_empty() {
        let kept = drop_to_fit(left, width, sep_w, false);
        let joined = join_segments(&kept, sep);
        return truncate_runs_to_width(&joined, width);
    }

    let kept_right = drop_to_fit(right, width, sep_w, false);
    let right_runs = truncate_runs_to_width(&join_segments(&kept_right, sep), width);
    let right_w = runs_width(&right_runs);

    if left.segs.is_empty() || right_w >= width {
        return right_runs;
    }

    let gap = 2usize;
    if width <= right_w + gap {
        return right_runs;
    }

    let left_budget = width - right_w - gap;
    let kept_left = drop_to_fit(left, left_budget, sep_w, false);
    let mut left_runs = truncate_runs_to_width(&join_segments(&kept_left, sep), left_budget);
    let left_w = runs_width(&left_runs);

    let pad = width.saturating_sub(left_w + right_w).max(1);
    left_runs.push(StyledRun {
        text: " ".repeat(pad),
        style: Style::default(),
    });
    left_runs.extend(right_runs);
    left_runs
}

fn layout_wrap(
    left: &[BuiltSegment],
    right: &[BuiltSegment],
    width: usize,
    sep: &StyledRun,
) -> Vec<Vec<StyledRun>> {
    let sep_w = UnicodeWidthStr::width(sep.text.as_str());
    let mut lines: Vec<Vec<StyledRun>> = Vec::new();
    let mut cur: Vec<StyledRun> = Vec::new();
    let mut cur_w = 0usize;

    for seg in left.iter().chain(right.iter()) {
        let w = seg_width(seg);
        let needed = if cur.is_empty() { w } else { sep_w + w };
        if !cur.is_empty() && cur_w + needed > width {
            lines.push(cur);
            cur = Vec::new();
            cur_w = 0;
        }
        if !cur.is_empty() && !sep.text.is_empty() {
            cur.push(sep.clone());
            cur_w += sep_w;
        }
        if w > width {
            let clamped = truncate_runs_to_width(&seg.runs, width);
            cur_w += runs_width(&clamped);
            cur.extend(clamped);
        } else {
            cur.extend(seg.runs.iter().cloned());
            cur_w += w;
        }
    }

    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

pub(crate) fn truncate_runs_to_width(runs: &[StyledRun], max_cols: usize) -> Vec<StyledRun> {
    if runs_width(runs) <= max_cols {
        return runs.to_vec();
    }
    if max_cols == 0 {
        return Vec::new();
    }
    if max_cols == 1 {
        let style = runs.first().map(|r| r.style).unwrap_or_default();
        return vec![StyledRun {
            text: "\u{2026}".to_string(),
            style,
        }];
    }

    let budget = max_cols - 1;
    let mut out: Vec<StyledRun> = Vec::new();
    let mut used = 0usize;
    let mut has_base = false;
    let mut last_style = Style::default();

    'outer: for run in runs {
        let mut piece = String::new();
        for ch in run.text.chars() {
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if cw == 0 {
                if has_base {
                    piece.push(ch);
                }
                continue;
            }
            if used + cw > budget {
                if !piece.is_empty() {
                    out.push(StyledRun {
                        text: piece,
                        style: run.style,
                    });
                }
                last_style = run.style;
                break 'outer;
            }
            piece.push(ch);
            used += cw;
            has_base = true;
            last_style = run.style;
        }
        if !piece.is_empty() {
            out.push(StyledRun {
                text: piece,
                style: run.style,
            });
        }
    }

    if let Some(last) = out.last_mut() {
        last.text.push('\u{2026}');
    } else {
        out.push(StyledRun {
            text: "\u{2026}".to_string(),
            style: last_style,
        });
    }
    out
}

/// Serialize laid-out lines into minimal ANSI SGR escape sequences terminated
/// by `\n`.
pub fn serialize_ansi(lines: &[Vec<StyledRun>], color_mode: ResolvedColorMode) -> String {
    let mut out = String::with_capacity(256);

    for (line_idx, runs) in lines.iter().enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        if color_mode == ResolvedColorMode::None {
            for run in runs {
                out.push_str(&run.text);
            }
            continue;
        }

        let mut active = Style::default();
        for run in runs {
            if run.text.is_empty() {
                continue;
            }
            if run.style != active {
                write_style_transition(&mut out, active, run.style, color_mode);
                active = run.style;
            }
            out.push_str(&run.text);
        }
        out.push_str("\x1b[0m");
    }

    out.push('\n');
    out
}

fn normalize_style(style: Style) -> Style {
    Style {
        fg: style.fg.filter(|c| *c != Color::Reset),
        bg: style.bg.filter(|c| *c != Color::Reset),
        bold: style.bold,
    }
}

fn write_style_transition(out: &mut String, from: Style, to: Style, color_mode: ResolvedColorMode) {
    let from = normalize_style(from);
    let to = normalize_style(to);
    // When clearing bold or background (e.g. leaving the filled context bar),
    // emit a clean reset before applying the new style.
    let need_reset = (from.bold && !to.bold)
        || (from.bg.is_some() && to.bg.is_none())
        || (from.fg.is_some() && to.fg.is_none());

    if need_reset {
        out.push_str("\x1b[0m");
    }

    let effective_from = if need_reset { Style::default() } else { from };
    let mut codes: Vec<String> = Vec::with_capacity(4);

    if to.bold && !effective_from.bold {
        codes.push("1".to_string());
    }
    if to.fg != effective_from.fg
        && let Some(fg) = to.fg
        && let Some(code) = color_sgr(fg, false, color_mode)
    {
        codes.push(code);
    }
    if to.bg != effective_from.bg
        && let Some(bg) = to.bg
        && let Some(code) = color_sgr(bg, true, color_mode)
    {
        codes.push(code);
    }

    if !codes.is_empty() {
        let _ = write!(out, "\x1b[{}m", codes.join(";"));
    }
}

fn color_sgr(color: Color, is_bg: bool, mode: ResolvedColorMode) -> Option<String> {
    let prefix = if is_bg { 48 } else { 38 };
    match (color, mode) {
        (Color::Reset, _) | (_, ResolvedColorMode::None) => None,
        (Color::Ansi256(idx), _) => Some(format!("{prefix};5;{idx}")),
        (Color::Rgb(r, g, b), ResolvedColorMode::TrueColor) => {
            Some(format!("{prefix};2;{r};{g};{b}"))
        }
        (Color::Rgb(r, g, b), ResolvedColorMode::Ansi256) => {
            Some(format!("{prefix};5;{}", rgb_to_ansi256(r, g, b)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{IngestOptions, ingest_bytes};
    use crate::theme::ThemePreset;

    #[test]
    fn truncate_narrows_quota_to_its_tightest_window_before_dropping_it() {
        let json = br#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/home/user/hudr" },
            "branch": "main",
            "model": { "display_name": "Gemini 4 Argon (Medium)", "effort": "medium" },
            "quota": {
                "3p-5h": { "remaining_fraction": 1, "reset_in_seconds": 0 },
                "3p-weekly": { "remaining_fraction": 0.5, "reset_in_seconds": 434621 },
                "gemini-5h": { "remaining_fraction": 0.89, "reset_in_seconds": 3230 },
                "gemini-weekly": { "remaining_fraction": 0.06, "reset_in_seconds": 428771 }
            }
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config {
            icons: crate::theme::IconMode::Ascii,
            ..Config::default()
        };
        let line = |width| render_with(&state, &cfg, ResolvedColorMode::None, Some(width));

        // Wide: every window, compact.
        assert!(line(120).contains("q:gem 5h 89% gem 7d 6% 3p 5h 100% 3p 7d 50%"));
        // Too tight for all four: the window with the least left, in full.
        let tight = line(90);
        assert!(tight.contains("q:gem 7d 6% 4d23h"), "{tight}");
        assert!(!tight.contains("gem 5h"), "{tight}");
        // Too tight even for that: dropped whole, as before.
        assert!(!line(60).contains("q:"));

        // As the last segment on a side it is narrowed, not cut short.
        let quota_only = Config {
            icons: crate::theme::IconMode::Ascii,
            layout: crate::config::LayoutConfig {
                left: Vec::new(),
                right: vec![crate::config::SegmentId::Quota],
                ..Config::default().layout
            },
            ..Config::default()
        };
        let alone = render_with(&state, &quota_only, ResolvedColorMode::None, Some(40));
        assert!(alone.contains("q:gem 7d 6% 4d23h"), "{alone}");
    }

    #[test]
    fn truncate_narrows_quota_to_active_model_family() {
        let cfg = Config {
            icons: crate::theme::IconMode::Ascii,
            ..Config::default()
        };

        // Gemini model in use with 3p-weekly exhausted (0%): narrows to tightest Gemini window.
        let gemini_json = br#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/home/user/hudr" },
            "branch": "main",
            "model": { "display_name": "Gemini 4 Neon (High)", "effort": "high" },
            "quota": {
                "3p-5h": { "remaining_fraction": 0.4, "reset_in_seconds": 3600 },
                "3p-weekly": { "remaining_fraction": 0.0, "reset_in_seconds": 434621 },
                "gemini-5h": { "remaining_fraction": 0.89, "reset_in_seconds": 3230 },
                "gemini-weekly": { "remaining_fraction": 0.42, "reset_in_seconds": 428771 }
            }
        }"#;
        let gemini_state = ingest_bytes(gemini_json, &IngestOptions::default()).unwrap();
        let gemini_tight = render_with(&gemini_state, &cfg, ResolvedColorMode::None, Some(90));
        assert!(
            gemini_tight.contains("q:gem 7d 42% 4d23h"),
            "{gemini_tight}"
        );
        assert!(!gemini_tight.contains("3p 7d"), "{gemini_tight}");

        // Claude / 3p model in use with gemini-weekly exhausted (0%): narrows to tightest 3p window.
        let claude_json = br#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/home/user/hudr" },
            "branch": "main",
            "model": { "display_name": "Claude Opus 4.6 (High)", "effort": "high" },
            "quota": {
                "3p-5h": { "remaining_fraction": 0.72, "reset_in_seconds": 7200 },
                "3p-weekly": { "remaining_fraction": 0.35, "reset_in_seconds": 434621 },
                "gemini-5h": { "remaining_fraction": 0.89, "reset_in_seconds": 3230 },
                "gemini-weekly": { "remaining_fraction": 0.0, "reset_in_seconds": 428771 }
            }
        }"#;
        let claude_state = ingest_bytes(claude_json, &IngestOptions::default()).unwrap();
        let claude_tight = render_with(&claude_state, &cfg, ResolvedColorMode::None, Some(90));
        assert!(claude_tight.contains("q:3p 7d 35% 5d"), "{claude_tight}");
        assert!(!claude_tight.contains("gem 7d"), "{claude_tight}");
    }

    #[test]
    fn auto_color_is_256_under_antigravity_and_truecolor_elsewhere() {
        let gauge = r#""context_window": {
            "context_window_size": 1000000,
            "used_percentage": 20.7,
            "current_usage": { "input_tokens": 207400 }
        }"#;
        let truecolor_env = |k: &str| (k == "COLORTERM").then(|| OsString::from("truecolor"));
        let cases = [
            ("antigravity", "auto", "48;5;236m"),
            ("antigravity", "always", "48;2;41;46;66m"),
            ("claude", "auto", "48;2;41;46;66m"),
        ];
        for (product, color, want) in cases {
            let json = format!(r#"{{"product": "{product}", {gauge}}}"#);
            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            let cfg = Config::parse_str(&format!("color = \"{color}\"\n"), None).unwrap();
            let out = render_in_env(&state, &cfg, Some(200), truecolor_env);
            assert!(out.contains(want), "{product} {color}: got {out:?}");
        }
    }

    fn strip_ansi(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' && chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(ch);
            }
        }
        out
    }

    #[test]
    fn classic_theme_renders_antigravity_fixture_with_256_colors_and_post_rounding() {
        let json = br#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/home/user/hudr" },
            "branch": "main",
            "model": { "display_name": "Gemini 4 Argon (Medium)", "effort": "medium" },
            "context_window": {
                "total_input_tokens": 88244,
                "total_output_tokens": 61074,
                "context_window_size": 1048576,
                "used_percentage": 14.24,
                "current_usage": { "input_tokens": 63382, "cache_read_input_tokens": 20857 }
            },
            "quota": { "gemini-weekly": { "remaining_fraction": 0.94 } },
            "subagents": [{ "status": "running" }],
            "task_count": 2,
            "terminal_width": 160
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config {
            theme: ThemePreset::Classic,
            ..Config::default()
        };

        let out = render_with(&state, &cfg, ResolvedColorMode::Ansi256, Some(160));
        assert!(out.ends_with("\x1b[0m\n"));
        assert!(out.contains("\x1b[38;5;75m"));
        assert!(out.contains("\x1b[38;5;83m"));
        assert!(out.contains("\x1b[38;5;204m"));
        let plain = strip_ansi(&out);
        assert!(plain.contains("hudr"));
        assert!(plain.contains("84.2k of 1m"));
        assert!(plain.contains("Gemini 4 Argon"));
        assert!(!plain.contains("(Medium)"));
        assert!(plain.contains("medium"));
        assert!(plain.contains("94%"));
    }

    #[test]
    fn sweep_terminal_widths_never_exceeds_columns_for_cjk_and_combining_marks() {
        let json = r#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/tmp/日本語プロジェクトe\u0301" },
            "branch": "feat/中文分支名e\u0301",
            "model": { "display_name": "Gemini 4 Carbon", "effort": "high" },
            "context_window": {
                "total_input_tokens": 12000,
                "total_output_tokens": 3400,
                "context_window_size": 200000,
                "used_percentage": 35.0,
                "current_usage": { "input_tokens": 70000 }
            }
        }"#
        .as_bytes();
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config::default();

        for width in 0..=160usize {
            let rendered = render_with(&state, &cfg, ResolvedColorMode::TrueColor, Some(width));
            assert!(
                rendered.ends_with("\x1b[0m\n"),
                "width={width}: missing reset"
            );
            let plain = strip_ansi(rendered.trim_end_matches('\n'));
            let cols = UnicodeWidthStr::width(plain.as_str());
            assert!(
                cols <= width,
                "width={width}: visible width {cols} exceeded limit ({plain:?})"
            );
            if width == 0 {
                assert!(plain.is_empty(), "width=0 must emit 0 visible columns");
            }
        }
    }

    #[test]
    fn no_color_mode_emits_zero_escapes_and_readable_context() {
        let json = br#"{
            "workspace": { "current_dir": "/tmp/hudr" },
            "context_window": {
                "context_window_size": 200000,
                "used_percentage": 42.0,
                "current_usage": { "input_tokens": 84000 }
            }
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config::default();

        let out = render_with(&state, &cfg, ResolvedColorMode::None, Some(100));
        assert!(!out.contains("\x1b["), "NO_COLOR emitted ANSI: {out:?}");
        assert!(out.contains("84k/200k (42%)"));
    }

    #[test]
    fn combining_marks_are_not_orphaned_when_clamped() {
        assert_eq!(truncate_text_to_width("e\u{0301}abc", 2), "e\u{0301}…");
        assert_eq!(truncate_text_to_width("\u{0301}abc", 2), "a…");
        assert_eq!(truncate_text_to_width("日本語", 3), "日…");
        assert_eq!(truncate_text_to_width("日本語", 2), "…");
        assert_eq!(truncate_text_to_width("日本語", 0), "");
    }

    #[test]
    fn color_reset_does_not_bleed_into_separator_or_empty_context() {
        let json = br#"{
            "workspace": { "current_dir": "/tmp/hudr" },
            "branch": "main",
            "context_window": {
                "context_window_size": 200000,
                "used_percentage": 50.0,
                "current_usage": { "input_tokens": 100000 }
            }
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config::parse_str(
            r#"
            icons = "ascii"
            [palette]
            separator_fg = "none"
            [segments.context]
            empty_bg = "none"
            "#,
            None,
        )
        .unwrap();

        let out = render_with(&state, &cfg, ResolvedColorMode::TrueColor, Some(120));
        // Transition into separator (fg=None) must emit reset before " | ".
        assert!(
            out.contains("\x1b[0m | "),
            "separator_fg = none should reset previous fg: {out:?}"
        );
        // Transition from filled context (bg=Some) to empty context (bg=None) must emit reset.
        let ctx_idx = out.find("100k").expect("context label present");
        let after_filled = &out[ctx_idx..];
        assert!(
            after_filled.contains("\x1b[0m"),
            "empty_bg = none should reset filled context bg: {out:?}"
        );
    }

    #[test]
    fn layout_wrap_splits_across_lines_within_width() {
        let json = br#"{
            "workspace": { "current_dir": "/tmp/hudr" },
            "branch": "feat/long-branch-name",
            "model": { "display_name": "Gemini 4 Neon" }
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config::parse_str(
            r#"
            icons = "ascii"
            [layout]
            mode = "wrap"
            "#,
            None,
        )
        .unwrap();

        let out = render_with(&state, &cfg, ResolvedColorMode::None, Some(28));
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines.len() >= 2, "expected wrapped lines, got {lines:?}");
        for line in lines {
            assert!(
                UnicodeWidthStr::width(line) <= 28,
                "wrapped line exceeded width 28: {line:?}"
            );
        }
    }

    #[test]
    fn layout_truncate_with_right_aligned_segments_pads_to_width() {
        let json = br#"{
            "workspace": { "current_dir": "/tmp/hudr" },
            "session_name": "sess-1"
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let cfg = Config::parse_str(
            r#"
            icons = "ascii"
            [layout]
            left = ["dir"]
            right = ["session"]
            [segments.session]
            enabled = true
            "#,
            None,
        )
        .unwrap();

        let out = render_with(&state, &cfg, ResolvedColorMode::None, Some(40));
        let line = out.trim_end_matches('\n');
        assert_eq!(UnicodeWidthStr::width(line), 40, "line={line:?}");
        assert!(line.starts_with("dir:hudr"));
        assert!(line.ends_with("ses:sess-1"));
    }

    #[test]
    fn background_commands_render_the_symbol_and_count_only_while_running() {
        let cfg = Config::default();
        let render = |json: &[u8]| {
            let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
            render_with(&state, &cfg, ResolvedColorMode::None, Some(80))
                .trim_end()
                .to_string()
        };

        // The default Nerd icon set's background glyph, then the count.
        assert_eq!(render(br#"{"background_running": 3}"#), "\u{f085} 3");
        assert_eq!(render(br#"{"background_running": 0}"#), "");
        assert_eq!(render(b"{}"), "");
    }

    #[test]
    fn reported_subagent_counts_render_the_robot_even_at_zero() {
        let cfg = Config::default();
        let render = |json: &[u8]| {
            let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
            render_with(&state, &cfg, ResolvedColorMode::None, Some(80))
                .trim_end()
                .to_string()
        };

        // A reported empty list is a known zero, not an absent segment.
        assert_eq!(render(br#"{"subagents": []}"#), "🤖 0");
        assert_eq!(
            render(br#"{"subagents": [{"status": "running"}, {"status": "running"}]}"#),
            "🤖 2"
        );
        // The whole count stays available when `active_only` is off.
        let all = Config::parse_str("[segments.subagents]\nactive_only = false\n", None).unwrap();
        let state = ingest_bytes(
            br#"{"subagents": [{"status": "running"}, {"status": "idle"}]}"#,
            &IngestOptions::default(),
        )
        .unwrap();
        assert_eq!(
            render_with(&state, &all, ResolvedColorMode::None, Some(80)).trim_end(),
            "🤖 1/2"
        );
        // No list at all means the count is unknown, so no segment.
        assert_eq!(render(b"{}"), "");
    }

    #[test]
    fn a_wide_symbol_is_measured_in_columns_and_never_split_by_truncation() {
        let state = ingest_bytes(
            br#"{"subagents": [{"status": "running"}, {"status": "running"}]}"#,
            &IngestOptions::default(),
        )
        .unwrap();
        let cfg = Config {
            layout: crate::config::LayoutConfig {
                left: vec![crate::config::SegmentId::Subagents],
                right: Vec::new(),
                ..Config::default().layout
            },
            ..Config::default()
        };
        let line = |width| {
            render_with(&state, &cfg, ResolvedColorMode::None, Some(width))
                .trim_end()
                .to_string()
        };

        // 🤖 is one `char` but two columns: "🤖 2" is 3 chars and 4 columns.
        let full = line(4);
        assert_eq!(full, "🤖 2");
        assert_eq!(full.chars().count(), 3);
        assert_eq!(UnicodeWidthStr::width(full.as_str()), 4);

        // One column short cuts the count, never half of the wide glyph.
        let clipped = line(3);
        assert_eq!(clipped, "🤖\u{2026}");
        assert_eq!(UnicodeWidthStr::width(clipped.as_str()), 3);

        // Too narrow for the glyph: it is dropped whole.
        assert_eq!(line(2), "\u{2026}");
        assert_eq!(line(1), "\u{2026}");
        assert_eq!(line(0), "");
    }
}
