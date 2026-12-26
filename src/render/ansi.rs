//! SGR serialization: lines of styled runs to ANSI escape sequences.

use std::fmt::Write as _;

use crate::segments::StyledRun;
use crate::theme::{
    Color,
    ResolvedColorMode,
    Style,
    rgb_to_ansi256,
};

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
