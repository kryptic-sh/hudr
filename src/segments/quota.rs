//! The quota segment: which windows it shows, a gauge for each, and the
//! narrower form that keeps only one.

use super::{
    BuiltSegment,
    StyledRun,
    format_with_icon,
    gauge_runs,
    resolve_style,
};
use crate::config::{
    Config,
    QuotaGauge,
    QuotaSegmentConfig,
    SegmentId,
    resolve_color,
};
use crate::format::{
    clamp_percent,
    fmt_duration,
};
use crate::render::truncate_runs_to_width;
use crate::state::{
    HudState,
    QuotaStatus,
};
use crate::theme::{
    Color,
    IconSet,
    Palette,
    ResolvedColorMode,
    Style,
};

/// Windows the quota segment shows in full; with more (Antigravity sends four),
/// it drops reset times, so the segment is far less likely to be dropped whole
/// from a narrow line.
const QUOTA_FULL_WINDOWS: usize = 2;

/// Between quota windows within the quota segment, in every icon and color
/// mode. With color each window is its own padded gauge; without, the windows
/// are plain text and only their labels set them apart.
const QUOTA_SEPARATOR: &str = " ";

/// The quota windows `show_below_percent` lets through, in harness order.
fn shown_quotas<'a>(quotas: &'a [QuotaStatus], config: &Config) -> Vec<&'a QuotaStatus> {
    let limit = config.segments.quota.show_below_percent;
    quotas
        .iter()
        .filter(|q| clamp_percent(q.remaining_fraction * 100.0) <= limit)
        .collect()
}

/// Quota bucket family used to prefer the active model's quota when narrowing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuotaFamily {
    Gemini,
    ThirdParty,
}

fn quota_family(quota: &QuotaStatus) -> Option<QuotaFamily> {
    let bucket = quota.bucket.trim();
    if !bucket.is_empty() {
        let lower = bucket.to_ascii_lowercase();
        if lower == "gemini" || lower.starts_with("gemini-") {
            return Some(QuotaFamily::Gemini);
        }
        if lower == "3p" || lower.starts_with("3p-") {
            return Some(QuotaFamily::ThirdParty);
        }
        return None;
    }
    let label = quota.label?;
    if label.starts_with("gem ") {
        Some(QuotaFamily::Gemini)
    } else if label.starts_with("3p ") {
        Some(QuotaFamily::ThirdParty)
    } else {
        None
    }
}

fn active_quota_family(state: &HudState) -> Option<QuotaFamily> {
    if let Some(name) = state
        .model_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(if name.to_ascii_lowercase().contains("gemini") {
            QuotaFamily::Gemini
        } else {
            QuotaFamily::ThirdParty
        });
    }
    if let Some(provider) = state
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lower = provider.to_ascii_lowercase();
        return Some(if lower.contains("gemini") || lower == "google" {
            QuotaFamily::Gemini
        } else {
            QuotaFamily::ThirdParty
        });
    }
    None
}

/// The narrower form the layout swaps in before dropping `seg` whole, or `None`
/// when it has none: a quota segment showing several windows narrows to the one
/// with the least left, preferring windows from the active model's quota family
/// when any are shown and falling back to all shown windows otherwise.
pub fn build_narrow(
    seg: &BuiltSegment,
    state: &HudState,
    config: &Config,
    palette: &Palette,
    color_mode: ResolvedColorMode,
) -> Option<BuiltSegment> {
    if seg.id != SegmentId::Quota {
        return None;
    }
    let shown = shown_quotas(&state.quotas, config);
    if shown.len() < 2 {
        return None;
    }
    let cmp =
        |a: &&QuotaStatus, b: &&QuotaStatus| a.remaining_fraction.total_cmp(&b.remaining_fraction);
    let tightest = active_quota_family(state)
        .and_then(|family| {
            shown
                .iter()
                .copied()
                .filter(|q| quota_family(q) == Some(family))
                .min_by(cmp)
        })
        .or_else(|| shown.iter().copied().min_by(cmp))?;
    build_quota(
        std::slice::from_ref(tightest),
        config,
        palette,
        &IconSet::for_mode(config.icons),
        color_mode,
    )
}

pub(super) fn build_quota(
    quotas: &[QuotaStatus],
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
    color_mode: ResolvedColorMode,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.quota;
    if !cfg.style_cfg.enabled {
        return None;
    }
    let shown = shown_quotas(quotas, config);
    let compact = shown.len() > QUOTA_FULL_WINDOWS;
    let mut windows: Vec<(String, Color, Color, f64)> = Vec::new();
    for quota in shown {
        let remaining_pct = clamp_percent(quota.remaining_fraction * 100.0);
        // Gauge text per state: the quota warn/critical colors are the context
        // gauge's warn/critical backgrounds, so they take its text colors too.
        let (state_color, fill_text) = if remaining_pct <= cfg.critical_remaining_percent {
            (palette.quota_critical, palette.context_critical_fg)
        } else if remaining_pct <= cfg.warn_remaining_percent {
            (palette.quota_warn, palette.context_warn_fg)
        } else {
            (palette.quota_ok, palette.context_empty_bg)
        };
        let text = window_text(quota, remaining_pct, compact);
        windows.push((text, state_color, fill_text, remaining_pct / 100.0));
    }
    let first = windows.first_mut()?;
    let icon = cfg.style_cfg.icon.as_deref().unwrap_or(icons.quota);
    first.0 = format_with_icon(icon, &first.0);

    let mut runs: Vec<StyledRun> = Vec::new();
    for (text, state_color, fill_text, remaining) in windows {
        if !runs.is_empty() {
            runs.push(StyledRun {
                text: QUOTA_SEPARATOR.to_string(),
                style: Style::fg(palette.separator),
            });
        }
        if color_mode == ResolvedColorMode::None {
            runs.push(StyledRun {
                text,
                style: resolve_style(&cfg.style_cfg, state_color, palette),
            });
            continue;
        }
        runs.extend(window_gauge(
            &text,
            state_color,
            fill_text,
            remaining,
            cfg,
            palette,
        ));
    }
    if let Some(limit) = cfg.style_cfg.max_width {
        runs = truncate_runs_to_width(&runs, limit);
    }
    if runs.is_empty() {
        return None;
    }
    Some(BuiltSegment {
        id: SegmentId::Quota,
        priority: cfg.style_cfg.priority,
        runs,
    })
}

/// A window's label, percentage left and, unless `compact`, the time to its reset.
fn window_text(quota: &QuotaStatus, remaining_pct: f64, compact: bool) -> String {
    let label = quota
        .label
        .or_else(|| Some(quota.bucket.as_str()).filter(|b| !b.is_empty()));
    let mut text = match label {
        Some(label) => format!("{label} {remaining_pct:.0}%"),
        None => format!("{remaining_pct:.0}%"),
    };
    if let Some(secs) = quota.reset_in_seconds.filter(|_| !compact) {
        text.push(' ');
        text.push_str(&fmt_duration(secs));
    }
    text
}

/// One window's gauge, like the context segment's: with the default `remaining`
/// gauge the filled share is what is left, in the window's color (or `fg`), so
/// the bar drains as it is spent; with `used` the filled share is what has been
/// spent, so the bar grows. The unfilled share sits on the context gauge's empty
/// background (or `bg`, where "none" removes it).
fn window_gauge(
    text: &str,
    state_color: Color,
    fill_text: Color,
    remaining: f64,
    cfg: &QuotaSegmentConfig,
    palette: &Palette,
) -> Vec<StyledRun> {
    let fill_bg = match resolve_color(&cfg.style_cfg.fg, state_color, palette) {
        Color::Reset => state_color,
        color => color,
    };
    let empty_bg = resolve_color(&cfg.style_cfg.bg, palette.context_empty_bg, palette);
    let label = format!(" {text} ");
    // Keep one filled cell while the filled share is above zero, so a
    // nearly spent window still shows its warn/critical color and a tiny
    // amount used still shows at least one cell.
    let cells = label.chars().count().max(1) as f64;
    let fill_share = match cfg.gauge {
        QuotaGauge::Remaining => remaining,
        QuotaGauge::Used => 1.0 - remaining,
    };
    let fill_frac = if fill_share > 0.0 {
        fill_share.max(1.0 / cells)
    } else {
        0.0
    };
    gauge_runs(
        &label,
        fill_frac,
        Style::fg_bg(fill_text, fill_bg, cfg.style_cfg.bold),
        Style::fg_bg(palette.context_empty_fg, empty_bg, false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segments::build_one;

    fn quota_window(
        label: &'static str,
        remaining_fraction: f64,
        reset_in_seconds: Option<u64>,
    ) -> QuotaStatus {
        QuotaStatus {
            bucket: String::new(),
            label: Some(label),
            remaining_fraction,
            reset_in_seconds,
        }
    }

    fn run_texts(seg: &BuiltSegment) -> Vec<String> {
        seg.runs.iter().map(|r| r.text.clone()).collect()
    }

    fn fill_style(fg: Color, bg: Color) -> Style {
        Style {
            fg: Some(fg),
            bg: Some(bg),
            bold: false,
        }
    }

    fn empty_style(palette: &Palette) -> Style {
        Style {
            fg: Some(palette.context_empty_fg),
            bg: Some(palette.context_empty_bg),
            bold: false,
        }
    }

    #[test]
    fn build_quota_draws_a_remaining_gauge_per_window() {
        let state = HudState {
            quotas: vec![
                quota_window("5h", 0.05, Some(2 * 3_600 + 13 * 60)),
                quota_window("7d", 0.50, Some(4 * 86_400)),
            ],
            ..HudState::default()
        };
        let cfg = Config::parse_str("icons = \"ascii\"\n", None).unwrap();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(cfg.icons);
        let build = |cfg: &Config, state: &HudState, mode| {
            build_one(SegmentId::Quota, state, cfg, &palette, &icons, mode).unwrap()
        };
        let empty = empty_style(&palette);

        // Without color each window is plain text.
        let plain = build(&cfg, &state, ResolvedColorMode::None);
        assert_eq!(run_texts(&plain), ["q:5h 5% 2h13m", " ", "7d 50% 4d"]);

        // With color each padded window is a gauge filled by what is left:
        // 5% of 15 columns rounds to 1 and 50% of 11 to 6.
        let seg = build(&cfg, &state, ResolvedColorMode::TrueColor);
        assert_eq!(
            run_texts(&seg),
            [" ", "q:5h 5% 2h13m ", " ", " 7d 50", "% 4d "]
        );
        assert_eq!(
            seg.runs[0].style,
            fill_style(palette.context_critical_fg, palette.quota_critical)
        );
        assert_eq!(seg.runs[1].style, empty);
        assert_eq!(seg.runs[2].style, Style::fg(palette.separator));
        assert_eq!(
            seg.runs[3].style,
            fill_style(palette.context_empty_bg, palette.quota_ok)
        );
        assert_eq!(seg.runs[4].style, empty);

        // show_below_percent hides the roomy window, and the icon moves to
        // the first window still shown.
        let cfg_low = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\nshow_below_percent = 50.0\n",
            None,
        )
        .unwrap();
        let low = HudState {
            quotas: vec![
                quota_window("5h", 0.97, None),
                quota_window("7d", 0.40, None),
            ],
            ..HudState::default()
        };
        let seg_low = build(&cfg_low, &low, ResolvedColorMode::None);
        assert_eq!(run_texts(&seg_low), ["q:7d 40%"]);

        // A bucket with no short label is shown by its name.
        let unlabelled = HudState {
            quotas: vec![QuotaStatus {
                bucket: "custom-bucket".to_string(),
                label: None,
                remaining_fraction: 0.3,
                reset_in_seconds: None,
            }],
            ..HudState::default()
        };
        let seg_unlabelled = build(&cfg, &unlabelled, ResolvedColorMode::None);
        assert_eq!(run_texts(&seg_unlabelled), ["q:custom-bucket 30%"]);
        let nameless = HudState {
            quotas: vec![QuotaStatus {
                bucket: String::new(),
                ..unlabelled.quotas[0].clone()
            }],
            ..HudState::default()
        };
        let seg_nameless = build(&cfg, &nameless, ResolvedColorMode::None);
        assert_eq!(run_texts(&seg_nameless), ["q:30%"]);

        // More than QUOTA_FULL_WINDOWS windows: no reset times, but each
        // gauge keeps its padding. 89% of 14 columns rounds to 12, a nearly
        // spent window keeps one filled cell (4% of 11 would round to 0), and
        // 20% of 11 rounds to 2.
        let four = HudState {
            quotas: vec![
                quota_window("gem 5h", 0.89, Some(3_230)),
                quota_window("gem 7d", 0.04, Some(428_771)),
                quota_window("3p 5h", 1.0, None),
                quota_window("3p 7d", 0.20, Some(434_621)),
            ],
            ..HudState::default()
        };
        let seg_four = build(&cfg, &four, ResolvedColorMode::TrueColor);
        assert_eq!(
            run_texts(&seg_four),
            [
                " q:gem 5h 89",
                "% ",
                " ",
                " ",
                "gem 7d 4% ",
                " ",
                " 3p 5h 100% ",
                " ",
                " 3",
                "p 7d 20% ",
            ]
        );
        assert_eq!(seg_four.runs[2].style, Style::fg(palette.separator));
        assert_eq!(
            seg_four.runs[3].style,
            fill_style(palette.context_critical_fg, palette.quota_critical)
        );
        assert_eq!(
            seg_four.runs[8].style,
            fill_style(palette.context_warn_fg, palette.quota_warn)
        );
        assert_eq!(seg_four.runs[9].style, empty);

        // A segment bg replaces the gauge's empty background, and bold applies
        // to the filled share.
        let cfg_bg = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\nbg = \"#202020\"\nbold = true\n",
            None,
        )
        .unwrap();
        let seg_bg = build(&cfg_bg, &state, ResolvedColorMode::TrueColor);
        assert!(seg_bg.runs[0].style.bold);
        assert_eq!(seg_bg.runs[1].style.bg, Some(Color::rgb(0x20, 0x20, 0x20)));
        assert!(!seg_bg.runs[1].style.bold);

        // fg = "default" keeps the window's color as the fill, and bg = "none"
        // removes the empty background.
        let cfg_reset = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\nfg = \"default\"\nbg = \"none\"\n",
            None,
        )
        .unwrap();
        let seg_reset = build(&cfg_reset, &state, ResolvedColorMode::TrueColor);
        assert_eq!(seg_reset.runs[0].style.bg, Some(palette.quota_critical));
        assert_eq!(seg_reset.runs[1].style.bg, None);
    }

    #[test]
    fn build_quota_used_gauge_fills_as_quota_is_spent() {
        let cfg = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\ngauge = \"used\"\n",
            None,
        )
        .unwrap();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(cfg.icons);
        let build = |state: &HudState, mode| {
            build_one(SegmentId::Quota, state, &cfg, &palette, &icons, mode).unwrap()
        };
        let empty = empty_style(&palette);

        // 5% left fills 14 of the 15 padded columns (95% of 15 rounded); 50%
        // left fills 6 of 11. Text and state colors stay keyed to what is left.
        let state = HudState {
            quotas: vec![
                quota_window("5h", 0.05, Some(2 * 3_600 + 13 * 60)),
                quota_window("7d", 0.50, Some(4 * 86_400)),
            ],
            ..HudState::default()
        };
        let seg = build(&state, ResolvedColorMode::TrueColor);
        assert_eq!(
            run_texts(&seg),
            [" q:5h 5% 2h13m", " ", " ", " 7d 50", "% 4d "]
        );
        assert_eq!(
            seg.runs[0].style,
            fill_style(palette.context_critical_fg, palette.quota_critical)
        );
        assert_eq!(seg.runs[1].style, empty);
        assert_eq!(seg.runs[2].style, Style::fg(palette.separator));
        assert_eq!(
            seg.runs[3].style,
            fill_style(palette.context_empty_bg, palette.quota_ok)
        );
        assert_eq!(seg.runs[4].style, empty);

        // The no-color path still shows the remaining percentage as plain text.
        let plain = build(&state, ResolvedColorMode::None);
        assert_eq!(run_texts(&plain), ["q:5h 5% 2h13m", " ", "7d 50% 4d"]);

        // No quota used (100% left) leaves the gauge empty; fully used (0% left)
        // fills it whole with the critical color.
        let untouched = HudState {
            quotas: vec![quota_window("7d", 1.0, None)],
            ..HudState::default()
        };
        let seg_untouched = build(&untouched, ResolvedColorMode::TrueColor);
        assert_eq!(run_texts(&seg_untouched), [" q:7d 100% "]);
        assert_eq!(seg_untouched.runs[0].style, empty);

        let spent = HudState {
            quotas: vec![quota_window("5h", 0.0, None)],
            ..HudState::default()
        };
        let seg_spent = build(&spent, ResolvedColorMode::TrueColor);
        assert_eq!(run_texts(&seg_spent), [" q:5h 0% "]);
        assert_eq!(
            seg_spent.runs[0].style,
            fill_style(palette.context_critical_fg, palette.quota_critical)
        );

        // A tiny amount used still fills at least one cell.
        let just_used = HudState {
            quotas: vec![quota_window("5h", 0.99, None)],
            ..HudState::default()
        };
        let seg_just_used = build(&just_used, ResolvedColorMode::TrueColor);
        assert_eq!(run_texts(&seg_just_used), [" ", "q:5h 99% "]);
        assert_eq!(
            seg_just_used.runs[0].style,
            fill_style(palette.context_empty_bg, palette.quota_ok)
        );
        assert_eq!(seg_just_used.runs[1].style, empty);

        // Out-of-range and non-finite fractions clamp like the ingest path:
        // -0.5 and NaN are 0% left (full critical bar); 1.5 is 100% left.
        let clamped_low = HudState {
            quotas: vec![quota_window("5h", -0.5, None)],
            ..HudState::default()
        };
        let seg_clamped_low = build(&clamped_low, ResolvedColorMode::TrueColor);
        assert_eq!(run_texts(&seg_clamped_low), [" q:5h 0% "]);
        assert_eq!(
            seg_clamped_low.runs[0].style,
            fill_style(palette.context_critical_fg, palette.quota_critical)
        );

        let clamped_high = HudState {
            quotas: vec![quota_window("7d", 1.5, None)],
            ..HudState::default()
        };
        let seg_clamped_high = build(&clamped_high, ResolvedColorMode::TrueColor);
        assert_eq!(run_texts(&seg_clamped_high), [" q:7d 100% "]);
        assert_eq!(seg_clamped_high.runs[0].style, empty);

        let nan_remaining = HudState {
            quotas: vec![quota_window("5h", f64::NAN, None)],
            ..HudState::default()
        };
        let seg_nan = build(&nan_remaining, ResolvedColorMode::TrueColor);
        assert_eq!(run_texts(&seg_nan), [" q:5h 0% "]);
        assert_eq!(
            seg_nan.runs[0].style,
            fill_style(palette.context_critical_fg, palette.quota_critical)
        );
    }

    #[test]
    fn build_narrow_prefers_active_model_quota_family() {
        let cfg = Config::parse_str("icons = \"ascii\"\n", None).unwrap();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(cfg.icons);
        let narrow_text = |state: &HudState, cfg: &Config| -> String {
            let full = build_one(
                SegmentId::Quota,
                state,
                cfg,
                &palette,
                &icons,
                ResolvedColorMode::None,
            )
            .unwrap();
            build_narrow(&full, state, cfg, &palette, ResolvedColorMode::None)
                .unwrap()
                .runs
                .into_iter()
                .map(|r| r.text)
                .collect()
        };
        let bucket = |name: &str, label: Option<&'static str>, frac, reset| QuotaStatus {
            bucket: name.to_string(),
            label,
            remaining_fraction: frac,
            reset_in_seconds: reset,
        };

        // 1. Gemini model with 3p-weekly at 0%: picks tightest Gemini window.
        let gemini_state = HudState {
            model_name: Some("Gemini 4 Neon".to_string()),
            quotas: vec![
                bucket("gemini-5h", Some("gem 5h"), 0.80, Some(3_600)),
                bucket("gemini-weekly", Some("gem 7d"), 0.45, Some(172_800)),
                bucket("3p-5h", Some("3p 5h"), 1.0, None),
                bucket("3p-weekly", Some("3p 7d"), 0.0, Some(86_400)),
            ],
            ..HudState::default()
        };
        assert_eq!(narrow_text(&gemini_state, &cfg), "q:gem 7d 45% 2d");

        // 2. Claude and other 3p models with gemini-weekly at 0%: picks tightest 3p window.
        for model in ["Claude Opus 4.6", "GPT-OSS 120B"] {
            let third_party_state = HudState {
                model_name: Some(model.to_string()),
                quotas: vec![
                    bucket("gemini-5h", Some("gem 5h"), 0.50, Some(3_600)),
                    bucket("gemini-weekly", Some("gem 7d"), 0.0, Some(172_800)),
                    bucket("3p-5h", Some("3p 5h"), 0.35, Some(7_200)),
                    bucket("3p-weekly", Some("3p 7d"), 0.70, Some(259_200)),
                ],
                ..HudState::default()
            };
            assert_eq!(
                narrow_text(&third_party_state, &cfg),
                "q:3p 5h 35% 2h",
                "model={model}"
            );
        }

        // 3. No model/provider: falls back to overall tightest window.
        let no_model_state = HudState {
            quotas: vec![
                bucket("gemini-5h", Some("gem 5h"), 0.80, Some(3_600)),
                bucket("gemini-weekly", Some("gem 7d"), 0.45, Some(172_800)),
                bucket("3p-weekly", Some("3p 7d"), 0.0, Some(86_400)),
            ],
            ..HudState::default()
        };
        assert_eq!(narrow_text(&no_model_state, &cfg), "q:3p 7d 0% 1d");

        // 4. Matching family has no shown buckets: falls back to tightest remaining shown window.
        let gemini_only_3p_shown = HudState {
            model_name: Some("Gemini 4 Carbon".to_string()),
            quotas: vec![
                bucket("3p-5h", Some("3p 5h"), 0.60, Some(3_600)),
                bucket("3p-weekly", Some("3p 7d"), 0.25, Some(86_400)),
            ],
            ..HudState::default()
        };
        assert_eq!(narrow_text(&gemini_only_3p_shown, &cfg), "q:3p 7d 25% 1d");

        let third_party_only_gemini_shown = HudState {
            model_name: Some("Claude Sonnet 4.6".to_string()),
            quotas: vec![
                bucket("gemini-5h", Some("gem 5h"), 0.75, Some(3_600)),
                bucket("gemini-weekly", Some("gem 7d"), 0.20, Some(172_800)),
            ],
            ..HudState::default()
        };
        assert_eq!(
            narrow_text(&third_party_only_gemini_shown, &cfg),
            "q:gem 7d 20% 2d"
        );

        // Also when show_below_percent filters out the matching family.
        let cfg_below_30 = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\nshow_below_percent = 30.0\n",
            None,
        )
        .unwrap();
        let filtered_out_family = HudState {
            model_name: Some("Gemini 4 Neon".to_string()),
            quotas: vec![
                bucket("gemini-5h", Some("gem 5h"), 0.80, Some(3_600)),
                bucket("3p-5h", Some("3p 5h"), 0.25, Some(3_600)),
                bucket("3p-weekly", Some("3p 7d"), 0.10, Some(86_400)),
            ],
            ..HudState::default()
        };
        assert_eq!(
            narrow_text(&filtered_out_family, &cfg_below_30),
            "q:3p 7d 10% 1d"
        );

        // 5. Non-Antigravity buckets (e.g. Claude Code five_hour / seven_day): falls back.
        let claude_code_state = HudState {
            model_name: Some("Claude Opus 4.6".to_string()),
            quotas: vec![
                bucket("five_hour", Some("5h"), 0.40, Some(7_200)),
                bucket("seven_day", Some("7d"), 0.15, Some(172_800)),
            ],
            ..HudState::default()
        };
        assert_eq!(narrow_text(&claude_code_state, &cfg), "q:7d 15% 2d");

        // Provider-only fallback and label-only (empty bucket) classification.
        let provider_google_label_only = HudState {
            provider: Some("google".to_string()),
            quotas: vec![
                bucket("", Some("gem 5h"), 0.55, Some(3_600)),
                bucket("", Some("3p 7d"), 0.0, Some(86_400)),
            ],
            ..HudState::default()
        };
        assert_eq!(
            narrow_text(&provider_google_label_only, &cfg),
            "q:gem 5h 55% 1h"
        );
    }
}
