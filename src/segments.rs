//! Built-in statusline segment builders.

use std::path::Path;

use crate::config::{
    CommonSegmentConfig,
    Config,
    DirStyle,
    QuotaGauge,
    SegmentId,
    resolve_color,
};
use crate::format::{
    clamp_percent,
    dir_basename,
    fmt_cost,
    fmt_duration,
    fmt_tokens,
};
use crate::git::GitHead;
use crate::paths;
use crate::render::{
    truncate_runs_to_width,
    truncate_text_to_width,
};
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

/// One styled text run within a segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledRun {
    pub text: String,
    pub style: Style,
}

/// One rendered segment ready for width-aware layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltSegment {
    pub id: SegmentId,
    pub priority: u8,
    pub runs: Vec<StyledRun>,
}

/// Build all enabled, non-empty segments in the order listed by `ids`.
pub fn build_segments(
    ids: &[SegmentId],
    state: &HudState,
    config: &Config,
    palette: &Palette,
    color_mode: ResolvedColorMode,
) -> Vec<BuiltSegment> {
    let icons = IconSet::for_mode(config.icons);
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if let Some(seg) = build_one(id, state, config, palette, &icons, color_mode) {
            out.push(seg);
        }
    }
    out
}

fn build_one(
    id: SegmentId,
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
    color_mode: ResolvedColorMode,
) -> Option<BuiltSegment> {
    match id {
        SegmentId::Dir => build_dir(state, config, palette, icons),
        SegmentId::Git => build_git(state, config, palette, icons),
        SegmentId::TokensIn => build_tokens_in(state, config, palette, icons),
        SegmentId::TokensOut => build_tokens_out(state, config, palette, icons),
        SegmentId::Context => build_context(state, config, palette, color_mode),
        SegmentId::Model => build_model(state, config, palette, icons),
        SegmentId::Effort => build_effort(state, config, palette, icons),
        SegmentId::Subagents => build_subagents(state, config, palette, icons),
        SegmentId::Background => build_background(state, config, palette, icons),
        SegmentId::Tasks => build_tasks(state, config, palette, icons),
        SegmentId::Quota => build_quota(&state.quotas, config, palette, icons, color_mode),
        SegmentId::Cost => build_cost(state, config, palette, icons),
        SegmentId::Session => build_session(state, config, palette, icons),
        SegmentId::Sandbox => build_sandbox(state, config, palette, icons),
        SegmentId::Vim => build_vim(state, config, palette, icons),
        SegmentId::Mode => build_mode(state, config, palette, icons),
        SegmentId::Ttft => build_ttft(state, config, palette, icons),
    }
}

fn format_with_icon(icon: &str, text: &str) -> String {
    if icon.is_empty() {
        text.to_string()
    } else if icon.ends_with(':') || icon == "$" {
        format!("{icon}{text}")
    } else {
        format!("{icon} {text}")
    }
}

fn resolve_style(cfg: &CommonSegmentConfig, default_fg: Color, palette: &Palette) -> Style {
    let fg = resolve_color(&cfg.fg, default_fg, palette);
    let bg = cfg
        .bg
        .as_ref()
        .and_then(|spec| spec.resolve(palette).ok())
        .filter(|c| *c != Color::Reset);
    Style {
        fg: if fg == Color::Reset { None } else { Some(fg) },
        bg,
        bold: cfg.bold,
    }
}

fn clamp_opt_width(text: String, max_width: Option<usize>) -> String {
    match max_width {
        Some(limit) => truncate_text_to_width(&text, limit),
        None => text,
    }
}

fn simple_segment(
    id: SegmentId,
    cfg: &CommonSegmentConfig,
    default_fg: Color,
    default_icon: &str,
    value: String,
    palette: &Palette,
) -> Option<BuiltSegment> {
    if !cfg.enabled || value.is_empty() {
        return None;
    }
    let icon = cfg.icon.as_deref().unwrap_or(default_icon);
    let text = clamp_opt_width(format_with_icon(icon, &value), cfg.max_width);
    if text.is_empty() {
        return None;
    }
    Some(BuiltSegment {
        id,
        priority: cfg.priority,
        runs: vec![StyledRun {
            text,
            style: resolve_style(cfg, default_fg, palette),
        }],
    })
}

fn build_dir(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.dir;
    if !cfg.style_cfg.enabled {
        return None;
    }
    let cwd = state.cwd.as_deref()?;
    let label = match cfg.style {
        DirStyle::Basename => dir_basename(cwd).to_string(),
        DirStyle::Tilde => collapse_home(cwd),
        DirStyle::ProjectRel => match state.project_dir.as_deref() {
            Some(proj) => match Path::new(cwd).strip_prefix(Path::new(proj)) {
                Ok(rel) if !rel.as_os_str().is_empty() => {
                    format!(
                        "{}/{}",
                        dir_basename(proj),
                        rel.to_string_lossy().replace('\\', "/")
                    )
                }
                _ => dir_basename(cwd).to_string(),
            },
            None => dir_basename(cwd).to_string(),
        },
    };
    simple_segment(
        SegmentId::Dir,
        &cfg.style_cfg,
        palette.dir,
        icons.dir,
        label,
        palette,
    )
}

fn collapse_home(dir: &str) -> String {
    collapse_home_with(dir, paths::home_dir().as_deref())
}

fn collapse_home_with(dir: &str, home: Option<&Path>) -> String {
    let dir_norm = dir.replace('\\', "/");
    let Some(home_path) = home else {
        return dir_norm;
    };
    let home_raw = home_path.to_string_lossy().replace('\\', "/");
    let home_norm = home_raw.trim_end_matches('/');
    if home_norm.is_empty() {
        return dir_norm;
    }

    let matches_prefix = if cfg!(windows) {
        dir_norm
            .get(..home_norm.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(home_norm))
    } else {
        dir_norm.starts_with(home_norm)
    };

    if matches_prefix {
        let rest = &dir_norm[home_norm.len()..];
        if rest.is_empty() || rest == "/" {
            return "~".to_string();
        }
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    dir_norm
}

fn build_git(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.git;
    if !cfg.style_cfg.enabled {
        return None;
    }
    let info = state.branch.as_ref()?;
    let mut label = match &info.head {
        GitHead::Branch(name) => name.clone(),
        GitHead::Ref(name) => name.clone(),
        GitHead::Detached {
            short_sha: _,
            tag: Some(tag),
        } => format!("@{tag}"),
        GitHead::Detached {
            short_sha,
            tag: None,
        } => format!("@{short_sha}"),
    };
    if cfg.show_worktree
        && let Some(ref wt) = info.worktree
    {
        label.push_str(&format!(" ({wt})"));
    }
    if cfg.show_state
        && let Some(repo_state) = info.state
    {
        label.push('|');
        label.push_str(repo_state.as_str());
    }
    simple_segment(
        SegmentId::Git,
        &cfg.style_cfg,
        palette.git,
        icons.git,
        label,
        palette,
    )
}

fn build_tokens_in(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let n = state.tokens_in?;
    simple_segment(
        SegmentId::TokensIn,
        &config.segments.tokens_in.style_cfg,
        palette.tokens_in,
        icons.tokens_in,
        fmt_tokens(n),
        palette,
    )
}

fn build_tokens_out(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let n = state.tokens_out?;
    simple_segment(
        SegmentId::TokensOut,
        &config.segments.tokens_out.style_cfg,
        palette.tokens_out,
        icons.tokens_out,
        fmt_tokens(n),
        palette,
    )
}

/// Splits `label` into a run in `fill` covering `frac` of its characters and a
/// run in `empty` for the rest; either run is left out when it has no text.
fn gauge_runs(label: &str, frac: f64, fill: Style, empty: Style) -> Vec<StyledRun> {
    let char_count = label.chars().count();
    let filled = ((frac.clamp(0.0, 1.0) * char_count as f64).round() as usize).min(char_count);
    let split_byte = label
        .char_indices()
        .nth(filled)
        .map_or(label.len(), |(idx, _)| idx);
    let (filled_part, empty_part) = label.split_at(split_byte);
    [(filled_part, fill), (empty_part, empty)]
        .into_iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, style)| StyledRun {
            text: text.to_string(),
            style,
        })
        .collect()
}

fn build_context(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    color_mode: ResolvedColorMode,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.context;
    if !cfg.enabled {
        return None;
    }

    let pct = state.used_pct.map(clamp_percent).unwrap_or(0.0);
    let used = state.ctx_used.unwrap_or(0);
    if !cfg.show_when_empty && used == 0 && pct == 0.0 {
        return None;
    }

    let Some(max) = state.ctx_window else {
        let plain = if state.ctx_used.is_some_and(|u| u > 0) {
            format!("{} ctx", fmt_tokens(used))
        } else if state.used_pct.is_some() {
            format!("{pct:.0}% ctx")
        } else if state.ctx_used.is_some() {
            format!("{} ctx", fmt_tokens(used))
        } else {
            return None;
        };
        return Some(BuiltSegment {
            id: SegmentId::Context,
            priority: cfg.priority,
            runs: vec![StyledRun {
                text: plain,
                style: Style::fg(palette.context_warn_bg),
            }],
        });
    };

    let used_fmt = fmt_tokens(used);
    let max_fmt = fmt_tokens(max);

    if color_mode == ResolvedColorMode::None {
        return Some(BuiltSegment {
            id: SegmentId::Context,
            priority: cfg.priority,
            runs: vec![StyledRun {
                text: format!(" {used_fmt}/{max_fmt} ({pct:.0}%) "),
                style: Style::default(),
            }],
        });
    }

    let label = cfg
        .format
        .replace("{used}", &used_fmt)
        .replace("{max}", &max_fmt)
        .replace("{pct}", &format!("{pct:.0}"));

    let is_critical = match state.compaction {
        Some(c) if c.enabled && c.trigger_tokens > 0 && used >= c.trigger_tokens => true,
        _ => pct >= cfg.critical_percent,
    };
    let (fill_fg, fill_bg) = if is_critical {
        (
            resolve_color(&cfg.critical_fg, palette.context_critical_fg, palette),
            resolve_color(&cfg.critical_bg, palette.context_critical_bg, palette),
        )
    } else if pct >= cfg.warn_percent {
        (
            resolve_color(&cfg.warn_fg, palette.context_warn_fg, palette),
            resolve_color(&cfg.warn_bg, palette.context_warn_bg, palette),
        )
    } else {
        (
            resolve_color(&cfg.filled_fg, palette.context_filled_fg, palette),
            resolve_color(&cfg.filled_bg, palette.context_filled_bg, palette),
        )
    };
    let empty_fg = resolve_color(&cfg.empty_fg, palette.context_empty_fg, palette);
    let empty_bg = resolve_color(&cfg.empty_bg, palette.context_empty_bg, palette);

    let runs = gauge_runs(
        &label,
        pct / 100.0,
        Style::fg_bg(fill_fg, fill_bg, cfg.bold_filled),
        Style::fg_bg(empty_fg, empty_bg, false),
    );
    if runs.is_empty() {
        return None;
    }

    Some(BuiltSegment {
        id: SegmentId::Context,
        priority: cfg.priority,
        runs,
    })
}

fn build_model(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.model;
    if !cfg.style_cfg.enabled {
        return None;
    }
    let model = state.model_name.as_deref()?;
    let icon = cfg.style_cfg.icon.as_deref().unwrap_or(icons.model);
    let model_style = resolve_style(&cfg.style_cfg, palette.model, palette);

    if cfg.show_provider
        && let Some(provider) = state.provider.as_deref()
    {
        let prefix = format_with_icon(icon, &format!("{provider}://"));
        let mut runs = vec![
            StyledRun {
                text: prefix,
                style: Style {
                    fg: Style::fg(palette.provider).fg,
                    bg: model_style.bg,
                    bold: model_style.bold,
                },
            },
            StyledRun {
                text: model.to_string(),
                style: model_style,
            },
        ];
        if let Some(limit) = cfg.style_cfg.max_width {
            runs = truncate_runs_to_width(&runs, limit);
        }
        if runs.is_empty() {
            return None;
        }
        return Some(BuiltSegment {
            id: SegmentId::Model,
            priority: cfg.style_cfg.priority,
            runs,
        });
    }

    simple_segment(
        SegmentId::Model,
        &cfg.style_cfg,
        palette.model,
        icons.model,
        model.to_string(),
        palette,
    )
}

fn build_effort(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let effort = state.effort.as_deref()?;
    simple_segment(
        SegmentId::Effort,
        &config.segments.effort.style_cfg,
        palette.effort,
        icons.effort,
        effort.to_string(),
        palette,
    )
}

fn build_subagents(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.subagents;
    // A missing list means "not reported"; a reported one is shown even when it
    // is empty, so the orchestrator's pane always carries the count.
    if !cfg.style_cfg.enabled || !state.subagents_reported {
        return None;
    }
    let label = if cfg.active_only {
        state.subagents_running.to_string()
    } else {
        format!("{}/{}", state.subagents_running, state.subagents_total)
    };
    simple_segment(
        SegmentId::Subagents,
        &cfg.style_cfg,
        palette.subagents,
        icons.subagents,
        label,
        palette,
    )
}

fn build_background(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    if state.background_running == 0 {
        return None;
    }
    simple_segment(
        SegmentId::Background,
        &config.segments.background.style_cfg,
        palette.background,
        icons.background,
        state.background_running.to_string(),
        palette,
    )
}

fn build_tasks(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    if state.task_count == 0 {
        return None;
    }
    simple_segment(
        SegmentId::Tasks,
        &config.segments.tasks.style_cfg,
        palette.tasks,
        icons.tasks,
        state.task_count.to_string(),
        palette,
    )
}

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
pub(crate) fn build_narrow(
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

fn build_quota(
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
        // A gauge per window, like the context segment's: with the default
        // `remaining` gauge the filled share is what is left, in the window's
        // color (or `fg`), so the bar drains as it is spent; with `used` the
        // filled share is what has been spent, so the bar grows. The unfilled
        // share sits on the context gauge's empty background (or `bg`, where
        // "none" removes it).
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
        runs.extend(gauge_runs(
            &label,
            fill_frac,
            Style::fg_bg(fill_text, fill_bg, cfg.style_cfg.bold),
            Style::fg_bg(palette.context_empty_fg, empty_bg, false),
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

fn build_cost(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let usd = state.cost_usd?;
    let cfg = &config.segments.cost.style_cfg;
    if !cfg.enabled {
        return None;
    }
    let text = fmt_cost(usd);
    let icon = cfg.icon.as_deref().unwrap_or(icons.cost);
    // Avoid duplicating `$` when the default `$` icon is active.
    let value = if icon == "$" {
        text
    } else {
        format_with_icon(icon, &text)
    };
    let clamped = clamp_opt_width(value, cfg.max_width);
    if clamped.is_empty() {
        return None;
    }
    Some(BuiltSegment {
        id: SegmentId::Cost,
        priority: cfg.priority,
        runs: vec![StyledRun {
            text: clamped,
            style: resolve_style(cfg, palette.cost, palette),
        }],
    })
}

fn build_session(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let session = state.session_name.as_deref()?;
    simple_segment(
        SegmentId::Session,
        &config.segments.session.style_cfg,
        palette.session,
        icons.session,
        session.to_string(),
        palette,
    )
}

fn build_sandbox(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let sb = state.sandbox.as_deref()?;
    simple_segment(
        SegmentId::Sandbox,
        &config.segments.sandbox.style_cfg,
        palette.sandbox,
        icons.sandbox,
        sb.to_string(),
        palette,
    )
}

fn build_vim(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let vim = state.vim_mode.as_deref()?;
    simple_segment(
        SegmentId::Vim,
        &config.segments.vim.style_cfg,
        palette.vim,
        icons.vim,
        vim.to_string(),
        palette,
    )
}

fn build_mode(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let label = state
        .cycle_mode
        .as_deref()
        .or(state.agent_state.as_deref())?;
    simple_segment(
        SegmentId::Mode,
        &config.segments.mode.style_cfg,
        palette.mode,
        icons.mode,
        label.to_string(),
        palette,
    )
}

fn build_ttft(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let secs = state.ttft_secs?;
    let cfg = &config.segments.ttft.style_cfg;
    let icon = cfg.icon.as_deref().unwrap_or(icons.ttft);
    let value = if icon.is_empty() {
        format!("ttft {secs:.2}s")
    } else {
        format!("{secs:.2}s")
    };
    simple_segment(
        SegmentId::Ttft,
        cfg,
        palette.ttft,
        icons.ttft,
        value,
        palette,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CompactionThreshold;
    use crate::theme::IconMode;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn collapse_home_handles_trailing_slash_and_mixed_separators() {
        let home = Path::new("/Users/alex/");
        assert_eq!(collapse_home_with("/Users/alex", Some(home)), "~");
        assert_eq!(collapse_home_with("/Users/alex/", Some(home)), "~");
        assert_eq!(
            collapse_home_with("/Users/alex/projects/hudr", Some(home)),
            "~/projects/hudr"
        );
        assert_eq!(
            collapse_home_with("/Users/alexander", Some(home)),
            "/Users/alexander"
        );

        #[cfg(windows)]
        {
            let win_home = Path::new(r"C:\Users\Alex\");
            assert_eq!(
                collapse_home_with("c:/users/alex/Projects/hudr", Some(win_home)),
                "~/Projects/hudr"
            );
        }
    }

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
    fn build_dir_project_rel_formats_relative_to_project() {
        let state = HudState {
            cwd: Some("/work/hudr/src/bin".to_string()),
            project_dir: Some("/work/hudr".to_string()),
            ..HudState::default()
        };
        let cfg = Config::parse_str(
            r#"
            icons = "none"
            [segments.dir]
            style = "project_rel"
            "#,
            None,
        )
        .unwrap();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(cfg.icons);
        let seg = build_one(
            SegmentId::Dir,
            &state,
            &cfg,
            &palette,
            &icons,
            ResolvedColorMode::None,
        )
        .unwrap();
        assert_eq!(seg.runs[0].text, "hudr/src/bin");
    }

    #[test]
    fn build_model_provider_respects_max_width_and_preserves_provider_style() {
        let state = HudState {
            provider: Some("anthropic".to_string()),
            model_name: Some("claude-sonnet-4".to_string()),
            ..HudState::default()
        };
        // Exact 1-2 char over-limit case (previously tripped byte-length check).
        let cfg = Config::parse_str(
            r#"
            icons = "none"
            [segments.model]
            max_width = 25
            "#,
            None,
        )
        .unwrap();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(cfg.icons);
        let seg = build_one(
            SegmentId::Model,
            &state,
            &cfg,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        let combined: String = seg.runs.iter().map(|r| r.text.as_str()).collect();
        assert!(UnicodeWidthStr::width(combined.as_str()) <= 25);
        assert!(combined.ends_with('…'));
        assert_eq!(seg.runs[0].style.fg, Some(palette.provider));

        // max_width = 0 omits the segment instead of emitting an empty run.
        let cfg_zero = Config::parse_str(
            r#"
            icons = "none"
            [segments.model]
            max_width = 0
            "#,
            None,
        )
        .unwrap();
        assert!(
            build_one(
                SegmentId::Model,
                &state,
                &cfg_zero,
                &palette,
                &icons,
                ResolvedColorMode::TrueColor,
            )
            .is_none()
        );
    }

    #[test]
    fn build_context_compaction_trigger_and_missing_window_fallback() {
        let cfg = Config::default();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(IconMode::Ascii);

        // hrdr compaction trigger flips filled_bg to critical_bg even below 85%.
        let state_compact = HudState {
            ctx_used: Some(150_000),
            ctx_window: Some(200_000),
            used_pct: Some(75.0),
            compaction: Some(CompactionThreshold {
                enabled: true,
                trigger_tokens: 140_000,
            }),
            ..HudState::default()
        };
        let seg = build_one(
            SegmentId::Context,
            &state_compact,
            &cfg,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        assert_eq!(seg.runs[0].style.bg, Some(palette.context_critical_bg));

        // trigger_tokens == 0 does not falsely trigger critical.
        let state_zero_trigger = HudState {
            ctx_used: Some(20_000),
            ctx_window: Some(200_000),
            used_pct: Some(10.0),
            compaction: Some(CompactionThreshold {
                enabled: true,
                trigger_tokens: 0,
            }),
            ..HudState::default()
        };
        let seg_ok = build_one(
            SegmentId::Context,
            &state_zero_trigger,
            &cfg,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        assert_eq!(seg_ok.runs[0].style.bg, Some(palette.context_filled_bg));

        // ctx_window == None with ctx_used == Some(0) and used_pct == Some(25.0) prefers "25% ctx".
        let state_pct_only = HudState {
            ctx_used: Some(0),
            ctx_window: None,
            used_pct: Some(25.0),
            ..HudState::default()
        };
        let seg_pct = build_one(
            SegmentId::Context,
            &state_pct_only,
            &cfg,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        assert_eq!(seg_pct.runs[0].text, "25% ctx");
    }

    #[test]
    fn build_ttft_does_not_duplicate_prefix_in_ascii_mode() {
        let state = HudState {
            ttft_secs: Some(0.42),
            ..HudState::default()
        };
        let cfg_ascii = Config::parse_str(
            r#"
            icons = "ascii"
            [segments.ttft]
            enabled = true
            "#,
            None,
        )
        .unwrap();
        let palette = cfg_ascii.resolve_palette().unwrap();
        let seg_ascii = build_one(
            SegmentId::Ttft,
            &state,
            &cfg_ascii,
            &palette,
            &IconSet::for_mode(cfg_ascii.icons),
            ResolvedColorMode::None,
        )
        .unwrap();
        assert_eq!(seg_ascii.runs[0].text, "ttft:0.42s");

        let cfg_none = Config::parse_str(
            r#"
            icons = "none"
            [segments.ttft]
            enabled = true
            "#,
            None,
        )
        .unwrap();
        let seg_none = build_one(
            SegmentId::Ttft,
            &state,
            &cfg_none,
            &palette,
            &IconSet::for_mode(cfg_none.icons),
            ResolvedColorMode::None,
        )
        .unwrap();
        assert_eq!(seg_none.runs[0].text, "ttft 0.42s");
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
