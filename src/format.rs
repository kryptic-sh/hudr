//! Compact token/cost formatters, path basename extraction, effort-suffix
//! deduplication, and terminal escape / BiDi sanitization.

use std::borrow::Cow;

/// Format a token count using compact `k` / `m` / `b` suffixes with exact
/// `u128`-backed rounding and unit-boundary promotion (`999_950 -> "1m"`,
/// `1_048_576 -> "1m"`, `u64::MAX -> "18446744073.7b"`).
pub fn fmt_tokens(n: u64) -> String {
    let v = u128::from(n);
    if v < 1_000 {
        return v.to_string();
    }

    let tenths_k = (v + 50) / 100;
    if tenths_k < 10_000 {
        return format_tenths(tenths_k, 'k');
    }

    let tenths_m = (v + 50_000) / 100_000;
    if tenths_m < 10_000 {
        return format_tenths(tenths_m, 'm');
    }

    let tenths_b = (v + 50_000_000) / 100_000_000;
    format_tenths(tenths_b, 'b')
}

fn format_tenths(tenths: u128, suffix: char) -> String {
    let whole = tenths / 10;
    let frac = tenths % 10;
    if frac == 0 {
        format!("{whole}{suffix}")
    } else {
        format!("{whole}.{frac}{suffix}")
    }
}

/// Format an estimated USD cost, preserving four decimals for sub-cent totals
/// so small spends do not round to `$0.00`.
pub fn fmt_cost(usd: f64) -> String {
    if !usd.is_finite() || usd <= 0.0 {
        "$0.00".to_string()
    } else if usd < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

/// Format a remaining duration compactly: `4d3h`, `4d`, `2h13m`, `2h`, `45m`,
/// or `<1m`.
pub fn fmt_duration(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = secs % 86_400 / 3_600;
    let minutes = secs % 3_600 / 60;
    match (days, hours, minutes) {
        (0, 0, 0) => "<1m".to_string(),
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h{m}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d{h}h"),
    }
}

/// Clamp a percentage to `0.0..=100.0`, mapping non-finite values to `0.0`.
pub fn clamp_percent(pct: f64) -> f64 {
    if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Extract the display basename from a directory path across both `/` and `\`
/// separators, preserving `"/"` and returning `"C:"` for `"C:\\"`.
pub fn dir_basename(dir: &str) -> &str {
    dir.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(dir)
}

/// Strip a trailing parenthesized effort level (`(low)`, `(medium)`, `(high)`,
/// `(xhigh)`, `(max)`, case-insensitive) plus any preceding ASCII whitespace
/// from a model display name.
pub fn strip_effort_suffix(model_name: &str) -> &str {
    let trimmed = model_name.trim_end();
    let Some(without_close) = trimmed.strip_suffix(')') else {
        return model_name;
    };
    let Some(open_idx) = without_close.rfind('(') else {
        return model_name;
    };
    let inside = &without_close[open_idx + 1..];
    let is_effort = inside.eq_ignore_ascii_case("low")
        || inside.eq_ignore_ascii_case("medium")
        || inside.eq_ignore_ascii_case("high")
        || inside.eq_ignore_ascii_case("xhigh")
        || inside.eq_ignore_ascii_case("max");
    if !is_effort {
        return model_name;
    }
    without_close[..open_idx].trim_end_matches(|c: char| c.is_ascii_whitespace())
}

fn is_disallowed_control(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        code,
        0x00..=0x1f | 0x7f | 0x80..=0x9f | 0x202a..=0x202e | 0x2066..=0x2069
    )
}

/// Strip ASCII C0 controls, UTF-8 C1 controls, and Unicode BiDi
/// override/isolate codepoints from untrusted strings before terminal output.
///
/// Tabs and line breaks become single ASCII spaces; ESC and all other
/// disallowed controls are dropped. Returns `Cow::Borrowed` without allocating
/// when the input is already clean.
pub fn sanitize_text(s: &str) -> Cow<'_, str> {
    if !s.chars().any(is_disallowed_control) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\t' | '\n' | '\r' => out.push(' '),
            c if is_disallowed_control(c) => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// `s`, or its first `max` characters and an `…` where it is longer.
pub(crate) fn cut_text(s: &str, max: usize) -> Cow<'_, str> {
    match s.char_indices().nth(max) {
        Some((cut, _)) => Cow::Owned(format!("{}…", &s[..cut])),
        None => Cow::Borrowed(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_tokens_handles_boundaries_promotion_and_u64_max() {
        let cases = [
            (0, "0"),
            (840, "840"),
            (999, "999"),
            (1_000, "1k"),
            (1_049, "1k"),
            (1_050, "1.1k"),
            (12_400, "12.4k"),
            (88_244, "88.2k"),
            (200_000, "200k"),
            (999_949, "999.9k"),
            (999_950, "1m"),
            (1_000_000, "1m"),
            (1_048_576, "1m"),
            (1_540_000, "1.5m"),
            (999_950_000, "1b"),
            (1_000_000_000, "1b"),
            (u64::MAX, "18446744073.7b"),
        ];
        for (input, expected) in cases {
            assert_eq!(fmt_tokens(input), expected, "input={input}");
        }
    }

    #[test]
    fn fmt_cost_preserves_subcent_and_guards_non_finite() {
        assert_eq!(fmt_cost(0.0), "$0.00");
        assert_eq!(fmt_cost(-1.5), "$0.00");
        assert_eq!(fmt_cost(f64::NAN), "$0.00");
        assert_eq!(fmt_cost(f64::INFINITY), "$0.00");
        assert_eq!(fmt_cost(0.0042), "$0.0042");
        assert_eq!(fmt_cost(0.4213), "$0.42");
        assert_eq!(fmt_cost(1.237), "$1.24");
    }

    #[test]
    fn fmt_duration_picks_two_largest_units() {
        let cases = [
            (0, "<1m"),
            (59, "<1m"),
            (60, "1m"),
            (45 * 60 + 59, "45m"),
            (2 * 3_600, "2h"),
            (2 * 3_600 + 13 * 60 + 7, "2h13m"),
            (86_400 - 1, "23h59m"),
            (4 * 86_400, "4d"),
            (4 * 86_400 + 59 * 60, "4d"),
            (4 * 86_400 + 3 * 3_600 + 12 * 60, "4d3h"),
        ];
        for (secs, want) in cases {
            assert_eq!(fmt_duration(secs), want, "secs = {secs}");
        }
    }

    #[test]
    fn clamp_percent_clamps_range_and_non_finite() {
        assert_eq!(clamp_percent(-5.0), 0.0);
        assert_eq!(clamp_percent(42.5), 42.5);
        assert_eq!(clamp_percent(150.0), 100.0);
        assert_eq!(clamp_percent(f64::NAN), 0.0);
        assert_eq!(clamp_percent(f64::INFINITY), 0.0);
    }

    #[test]
    fn dir_basename_handles_unix_windows_and_roots() {
        assert_eq!(dir_basename("/home/me/hudr"), "hudr");
        assert_eq!(dir_basename("/home/me/hudr/"), "hudr");
        assert_eq!(dir_basename(r"C:\Users\me\hudr"), "hudr");
        assert_eq!(dir_basename(r"C:\Users\me\hudr\"), "hudr");
        assert_eq!(dir_basename(r"C:\"), "C:");
        assert_eq!(dir_basename("/"), "/");
    }

    #[test]
    fn strip_effort_suffix_handles_case_whitespace_and_non_effort_parens() {
        assert_eq!(
            strip_effort_suffix("Gemini 4 Carbon (Medium)"),
            "Gemini 4 Carbon"
        );
        assert_eq!(
            strip_effort_suffix("Gemini 4 Neon   (XHIGH)"),
            "Gemini 4 Neon"
        );
        assert_eq!(strip_effort_suffix("Claude Opus(max)"), "Claude Opus");
        assert_eq!(strip_effort_suffix("GPT-5 (preview)"), "GPT-5 (preview)");
        assert_eq!(strip_effort_suffix("Sonnet 4"), "Sonnet 4");
    }

    #[test]
    fn sanitize_text_borrows_clean_and_strips_escapes_and_bidi() {
        let clean = sanitize_text("feat/hudr-core");
        assert!(matches!(clean, Cow::Borrowed("feat/hudr-core")));

        let osc52 = sanitize_text("main\x1b]52;c;ZXZpbA==\x07\x1b[31m");
        assert!(!osc52.contains('\x1b'));
        assert!(!osc52.contains('\x07'));

        let c1_and_bidi = sanitize_text("ok\u{009b}31m\u{202e}spoof\u{2066}end\t\n");
        assert_eq!(c1_and_bidi, "ok31mspoofend  ");
    }
}
