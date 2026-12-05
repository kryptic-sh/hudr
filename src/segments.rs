//! Built-in statusline segment builders.

use std::path::Path;

use crate::config::{CommonSegmentConfig, Config, DirStyle, SegmentId, resolve_color};
use crate::format::{clamp_percent, dir_basename, fmt_cost, fmt_duration, fmt_tokens};
use crate::git::GitHead;
use crate::paths;
use crate::render::{truncate_runs_to_width, truncate_text_to_width};
use crate::state::HudState;
use crate::theme::{Color, IconSet, Palette, ResolvedColorMode, Style};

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
        SegmentId::Tasks => build_tasks(state, config, palette, icons),
        SegmentId::Quota => build_quota(state, config, palette, icons),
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

    let frac = pct / 100.0;
    let char_count = label.chars().count();
    let filled = ((frac * char_count as f64).round() as usize).min(char_count);
    let split_byte = label
        .char_indices()
        .nth(filled)
        .map_or(label.len(), |(idx, _)| idx);
    let (used_part, empty_part) = label.split_at(split_byte);

    let mut runs = Vec::with_capacity(2);
    if !used_part.is_empty() {
        runs.push(StyledRun {
            text: used_part.to_string(),
            style: Style::fg_bg(fill_fg, fill_bg, cfg.bold_filled),
        });
    }
    if !empty_part.is_empty() {
        runs.push(StyledRun {
            text: empty_part.to_string(),
            style: Style::fg_bg(empty_fg, empty_bg, false),
        });
    }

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
    if !cfg.style_cfg.enabled {
        return None;
    }
    let label = if cfg.active_only {
        if state.subagents_running == 0 {
            return None;
        }
        state.subagents_running.to_string()
    } else {
        if state.subagents_total == 0 {
            return None;
        }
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

fn build_quota(
    state: &HudState,
    config: &Config,
    palette: &Palette,
    icons: &IconSet,
) -> Option<BuiltSegment> {
    let cfg = &config.segments.quota;
    if !cfg.style_cfg.enabled {
        return None;
    }
    let mut runs: Vec<StyledRun> = Vec::new();
    for quota in &state.quotas {
        let remaining_pct = clamp_percent(quota.remaining_fraction * 100.0);
        if remaining_pct > cfg.show_below_percent {
            continue;
        }
        let default_fg = if remaining_pct <= cfg.critical_remaining_percent {
            palette.quota_critical
        } else if remaining_pct <= cfg.warn_remaining_percent {
            palette.quota_warn
        } else {
            palette.quota_ok
        };
        let mut text = match quota.label {
            Some(label) => format!("{label} {remaining_pct:.0}%"),
            None => format!("{remaining_pct:.0}%"),
        };
        if let Some(secs) = quota.reset_in_seconds {
            text.push(' ');
            text.push_str(&fmt_duration(secs));
        }
        let window_style = resolve_style(&cfg.style_cfg, default_fg, palette);
        if !runs.is_empty() {
            runs.push(StyledRun {
                text: icons.quota_separator.to_string(),
                style: Style {
                    fg: Style::fg(palette.separator).fg,
                    bg: window_style.bg,
                    bold: window_style.bold,
                },
            });
        }
        runs.push(StyledRun {
            text,
            style: window_style,
        });
    }
    let first = runs.first_mut()?;
    let icon = cfg.style_cfg.icon.as_deref().unwrap_or(icons.quota);
    first.text = format_with_icon(icon, &first.text);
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

    #[test]
    fn build_quota_shows_each_window_with_label_reset_and_own_color() {
        use crate::state::QuotaStatus;
        let window = |label, remaining_fraction, reset_in_seconds| QuotaStatus {
            bucket: String::new(),
            label: Some(label),
            remaining_fraction,
            reset_in_seconds,
        };
        let state = HudState {
            quotas: vec![
                window("5h", 0.05, Some(2 * 3_600 + 13 * 60)),
                window("7d", 0.97, Some(4 * 86_400)),
            ],
            ..HudState::default()
        };
        let cfg = Config::parse_str("icons = \"ascii\"\n", None).unwrap();
        let palette = cfg.resolve_palette().unwrap();
        let icons = IconSet::for_mode(cfg.icons);
        let seg = build_one(
            SegmentId::Quota,
            &state,
            &cfg,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        let texts: Vec<&str> = seg.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["q:5h 5% 2h13m", " / ", "7d 97% 4d"]);
        assert_eq!(seg.runs[0].style.fg, Some(palette.quota_critical));
        assert_eq!(seg.runs[1].style.fg, Some(palette.separator));
        assert_eq!(seg.runs[2].style.fg, Some(palette.quota_ok));

        // show_below_percent hides the roomy window, and the icon moves to
        // the first window still shown.
        let cfg_low = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\nshow_below_percent = 50.0\n",
            None,
        )
        .unwrap();
        let seg_low = build_one(
            SegmentId::Quota,
            &HudState {
                quotas: vec![window("5h", 0.97, None), window("7d", 0.40, None)],
                ..HudState::default()
            },
            &cfg_low,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        let texts: Vec<&str> = seg_low.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["q:7d 40%"]);

        // A segment background carries across the separator between windows.
        let cfg_bg = Config::parse_str(
            "icons = \"ascii\"\n[segments.quota]\nbg = \"#202020\"\nbold = true\n",
            None,
        )
        .unwrap();
        let seg_bg = build_one(
            SegmentId::Quota,
            &state,
            &cfg_bg,
            &palette,
            &icons,
            ResolvedColorMode::TrueColor,
        )
        .unwrap();
        assert_eq!(seg_bg.runs[1].text, " / ");
        assert_eq!(seg_bg.runs[1].style.fg, Some(palette.separator));
        assert_eq!(seg_bg.runs[1].style.bg, seg_bg.runs[0].style.bg);
        assert!(seg_bg.runs[1].style.bg.is_some());
        assert!(seg_bg.runs[1].style.bold);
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
}
