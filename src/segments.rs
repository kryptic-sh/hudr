//! Built-in statusline segment builders.

mod quota;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::Path;

use crate::config::{
    CommonSegmentConfig,
    Config,
    ContextSegmentConfig,
    DirStyle,
    SegmentId,
    resolve_color,
};
use crate::format::{
    clamp_percent,
    dir_basename,
    fmt_cost,
    fmt_tokens,
};
use crate::git::GitHead;
use crate::paths;
use crate::render::{
    truncate_runs_to_width,
    truncate_text_to_width,
};
use crate::state::HudState;
use crate::theme::{
    Color,
    IconSet,
    Palette,
    ResolvedColorMode,
    Style,
};

pub(crate) use quota::build_narrow;
use quota::build_quota;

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
    /// The segment with the highest number is shortened or left out first.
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
    // A background that does not resolve counts as unset, as in `resolve_color`.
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

fn clamp_opt_width(text: String, max_width_cols: Option<usize>) -> String {
    match max_width_cols {
        Some(limit) => truncate_text_to_width(&text, limit),
        None => text,
    }
}

fn simple_segment(
    id: SegmentId,
    cfg: &CommonSegmentConfig,
    default_fg: Color,
    default_icon: &str,
    value: &str,
    palette: &Palette,
) -> Option<BuiltSegment> {
    if !cfg.enabled || value.is_empty() {
        return None;
    }
    let icon = cfg.icon.as_deref().unwrap_or(default_icon);
    let text = clamp_opt_width(format_with_icon(icon, value), cfg.max_width_cols);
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
    if !cfg.common.enabled {
        return None;
    }
    let cwd = state.cwd.as_deref()?;
    let label = match cfg.style {
        DirStyle::Basename => Cow::Borrowed(dir_basename(cwd)),
        DirStyle::Tilde => Cow::Owned(collapse_home(cwd)),
        DirStyle::ProjectRel => match state.project_dir.as_deref() {
            Some(proj) => match Path::new(cwd).strip_prefix(Path::new(proj)) {
                Ok(rel) if !rel.as_os_str().is_empty() => Cow::Owned(format!(
                    "{}/{}",
                    dir_basename(proj),
                    rel.to_string_lossy().replace('\\', "/")
                )),
                _ => Cow::Borrowed(dir_basename(cwd)),
            },
            None => Cow::Borrowed(dir_basename(cwd)),
        },
    };
    simple_segment(
        SegmentId::Dir,
        &cfg.common,
        palette.dir,
        icons.dir,
        &label,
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
    if !cfg.common.enabled {
        return None;
    }
    let info = state.git.as_ref()?;
    let mut label = match &info.head {
        GitHead::Branch(name) => Cow::Borrowed(name.as_str()),
        GitHead::Ref(name) => Cow::Borrowed(name.as_str()),
        GitHead::Detached {
            short_sha: _,
            tag: Some(tag),
        } => Cow::Owned(format!("@{tag}")),
        GitHead::Detached {
            short_sha,
            tag: None,
        } => Cow::Owned(format!("@{short_sha}")),
    };
    if cfg.show_worktree
        && let Some(ref wt) = info.worktree
    {
        let _ = write!(label.to_mut(), " ({wt})");
    }
    if cfg.show_state
        && let Some(repo_state) = info.state
    {
        let label = label.to_mut();
        label.push('|');
        label.push_str(repo_state.as_str());
    }
    simple_segment(
        SegmentId::Git,
        &cfg.common,
        palette.git,
        icons.git,
        &label,
        palette,
    )
}

fn build_tokens_in(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.tokens_in.common;
    if !cfg.enabled {
        return None;
    }
    let n = state.tokens_in?;
    simple_segment(
        SegmentId::TokensIn,
        cfg,
        palette.tokens_in,
        icons.tokens_in,
        &fmt_tokens(n),
        palette,
    )
}

fn build_tokens_out(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.tokens_out.common;
    if !cfg.enabled {
        return None;
    }
    let n = state.tokens_out?;
    simple_segment(
        SegmentId::TokensOut,
        cfg,
        palette.tokens_out,
        icons.tokens_out,
        &fmt_tokens(n),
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

    let pct = state.used_pct.map_or(0.0, clamp_percent);
    let used = state.ctx_used_tokens.unwrap_or(0);
    if !cfg.show_when_empty && used == 0 && pct == 0.0 {
        return None;
    }

    let Some(max) = state.ctx_window_tokens else {
        let plain = windowless_label(state, used, pct)?;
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

    let (fill, empty) = context_gauge_styles(state, cfg, palette, used, pct);
    let runs = gauge_runs(&label, pct / 100.0, fill, empty);
    if runs.is_empty() {
        return None;
    }

    Some(BuiltSegment {
        id: SegmentId::Context,
        priority: cfg.priority,
        runs,
    })
}

/// The context text when the window size is unknown, or `None` when nothing was
/// reported.
fn windowless_label(state: &HudState, used: u64, pct: f64) -> Option<String> {
    if state.ctx_used_tokens.is_some_and(|u| u > 0) {
        Some(format!("{} ctx", fmt_tokens(used)))
    } else if state.used_pct.is_some() {
        Some(format!("{pct:.0}% ctx"))
    } else if state.ctx_used_tokens.is_some() {
        Some(format!("{} ctx", fmt_tokens(used)))
    } else {
        None
    }
}

/// The styles of the gauge's filled and empty shares.
fn context_gauge_styles(
    state: &HudState,
    cfg: &ContextSegmentConfig,
    palette: &Palette,
    used: u64,
    pct: f64,
) -> (Style, Style) {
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

    (
        Style::fg_bg(fill_fg, fill_bg, cfg.bold_filled),
        Style::fg_bg(empty_fg, empty_bg, false),
    )
}

fn build_model(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.model;
    if !cfg.common.enabled {
        return None;
    }
    let model = state.model_name.as_deref()?;
    let icon = cfg.common.icon.as_deref().unwrap_or(icons.model);
    let model_style = resolve_style(&cfg.common, palette.model, palette);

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
        if let Some(limit) = cfg.common.max_width_cols {
            runs = truncate_runs_to_width(&runs, limit);
        }
        if runs.is_empty() {
            return None;
        }
        return Some(BuiltSegment {
            id: SegmentId::Model,
            priority: cfg.common.priority,
            runs,
        });
    }

    simple_segment(
        SegmentId::Model,
        &cfg.common,
        palette.model,
        icons.model,
        model,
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
        &config.segments.effort.common,
        palette.effort,
        icons.effort,
        effort,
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
    if !cfg.common.enabled {
        return None;
    }
    // `None` means "not reported"; a reported count is shown even when it is
    // zero, so the orchestrator's pane always carries the count.
    let counts = state.subagents?;
    let label = match counts.total {
        Some(total) if !cfg.active_only => format!("{}/{total}", counts.running),
        _ => counts.running.to_string(),
    };
    simple_segment(
        SegmentId::Subagents,
        &cfg.common,
        palette.subagents,
        icons.subagents,
        &label,
        palette,
    )
}

fn build_background(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.background.common;
    if !cfg.enabled || state.background_running == 0 {
        return None;
    }
    simple_segment(
        SegmentId::Background,
        cfg,
        palette.background,
        icons.background,
        &state.background_running.to_string(),
        palette,
    )
}

fn build_tasks(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.tasks.common;
    if !cfg.enabled || state.task_count == 0 {
        return None;
    }
    simple_segment(
        SegmentId::Tasks,
        cfg,
        palette.tasks,
        icons.tasks,
        &state.task_count.to_string(),
        palette,
    )
}

fn build_cost(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let usd = state.cost_usd?;
    let cfg = &config.segments.cost.common;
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
    let clamped = clamp_opt_width(value, cfg.max_width_cols);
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
        &config.segments.session.common,
        palette.session,
        icons.session,
        session,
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
        &config.segments.sandbox.common,
        palette.sandbox,
        icons.sandbox,
        sb,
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
        &config.segments.vim.common,
        palette.vim,
        icons.vim,
        vim,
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
        &config.segments.mode.common,
        palette.mode,
        icons.mode,
        label,
        palette,
    )
}

fn build_ttft(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.ttft.common;
    if !cfg.enabled {
        return None;
    }
    let secs = state.ttft_secs?;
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
        &value,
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
            max_width_cols = 25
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

        // max_width_cols = 0 omits the segment instead of emitting an empty run.
        let cfg_zero = Config::parse_str(
            r#"
            icons = "none"
            [segments.model]
            max_width_cols = 0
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
    fn the_gauge_is_critical_past_a_nonzero_trigger_and_a_percentage_without_a_window_or_tokens() {
        let cfg = Config::default();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(IconMode::Ascii);

        // hrdr compaction trigger flips filled_bg to critical_bg even below 85%.
        let state_compact = HudState {
            ctx_used_tokens: Some(150_000),
            ctx_window_tokens: Some(200_000),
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
            ctx_used_tokens: Some(20_000),
            ctx_window_tokens: Some(200_000),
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

        // ctx_window_tokens == None with ctx_used_tokens == Some(0) and used_pct == Some(25.0) prefers "25% ctx".
        let state_pct_only = HudState {
            ctx_used_tokens: Some(0),
            ctx_window_tokens: None,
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
}
