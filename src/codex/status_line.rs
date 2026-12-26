//! How hudr's segments map onto Codex's `[tui]` status line settings.

use std::collections::HashSet;

use crate::config::{
    Config,
    DirStyle,
    SegmentId,
};
use crate::theme::ColorMode;

/// Generated Codex `[tui]` status line settings derived from `hudr` config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexStatusLine {
    pub items: Vec<String>,
    pub use_colors: bool,
    pub omitted: Vec<SegmentId>,
}

/// Map `hudr`'s configured segments and `[codex]` options onto Codex's
/// canonical `[tui].status_line` item list and `status_line_use_colors` flag.
pub fn build_codex_status_line(config: &Config) -> CodexStatusLine {
    let ordered: Vec<SegmentId> = config.layout.all_segments().collect();

    let model_enabled =
        config.segments.model.style_cfg.enabled && ordered.contains(&SegmentId::Model);
    let effort_enabled =
        config.segments.effort.style_cfg.enabled && ordered.contains(&SegmentId::Effort);
    let combine_model_reasoning =
        config.codex.combine_model_reasoning && model_enabled && effort_enabled;

    let omitted = omitted_segments(config, &ordered);
    let mut items: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_item = |item: &str| {
        if !item.is_empty() && seen.insert(item.to_string()) {
            items.push(item.to_string());
        }
    };

    for seg in ordered {
        push_segment_items(config, seg, combine_model_reasoning, &mut push_item);
    }

    let use_colors = config
        .codex
        .use_colors
        .unwrap_or(config.color != ColorMode::Never);

    CodexStatusLine {
        items,
        use_colors,
        omitted,
    }
}

/// Pass the Codex items that stand for `seg` to `push_item`, in order.
fn push_segment_items(
    config: &Config,
    seg: SegmentId,
    combine_model_reasoning: bool,
    push_item: &mut impl FnMut(&str),
) {
    match seg {
        SegmentId::Dir if config.segments.dir.style_cfg.enabled => {
            match config.segments.dir.style {
                DirStyle::ProjectRel => push_item("project-name"),
                DirStyle::Basename | DirStyle::Tilde => push_item("current-dir"),
            }
        }
        SegmentId::Git if config.segments.git.style_cfg.enabled => {
            push_item("git-branch");
            if config.codex.show_branch_changes {
                push_item("branch-changes");
            }
        }
        SegmentId::TokensIn if config.segments.tokens_in.style_cfg.enabled => {
            push_item("total-input-tokens");
        }
        SegmentId::TokensOut if config.segments.tokens_out.style_cfg.enabled => {
            push_item("total-output-tokens");
        }
        SegmentId::Context if config.segments.context.enabled => {
            for item in &config.codex.context_items {
                push_item(item);
            }
        }
        SegmentId::Model if config.segments.model.style_cfg.enabled => {
            if combine_model_reasoning {
                push_item("model-with-reasoning");
            } else {
                if config.segments.model.show_provider {
                    push_item("provider");
                }
                push_item("model");
            }
        }
        SegmentId::Effort if config.segments.effort.style_cfg.enabled => {
            if !combine_model_reasoning {
                push_item("reasoning");
            }
        }
        SegmentId::Quota if config.segments.quota.style_cfg.enabled => {
            if config.codex.include_quota {
                for item in &config.codex.quota_items {
                    push_item(item);
                }
            }
        }
        SegmentId::Tasks if config.segments.tasks.style_cfg.enabled => {
            if config.codex.include_tasks {
                push_item("task-progress");
            }
        }
        SegmentId::Cost if config.segments.cost.style_cfg.enabled => {
            push_item("estimated-thread-cost");
        }
        SegmentId::Session if config.segments.session.style_cfg.enabled => {
            push_item("thread-name");
        }
        SegmentId::Sandbox if config.segments.sandbox.style_cfg.enabled => {
            push_item("permissions");
        }
        SegmentId::Mode if config.segments.mode.style_cfg.enabled => {
            push_item("run-state");
        }
        _ => {}
    }
}

/// The enabled segments in `ordered` that have no Codex item, each once.
fn omitted_segments(config: &Config, ordered: &[SegmentId]) -> Vec<SegmentId> {
    let mut omitted: Vec<SegmentId> = Vec::new();
    for &seg in ordered {
        match seg {
            SegmentId::Subagents
                if config.segments.subagents.style_cfg.enabled
                    && !omitted.contains(&SegmentId::Subagents) =>
            {
                omitted.push(SegmentId::Subagents);
            }
            SegmentId::Background
                if config.segments.background.style_cfg.enabled
                    && !omitted.contains(&SegmentId::Background) =>
            {
                omitted.push(SegmentId::Background);
            }
            SegmentId::Vim
                if config.segments.vim.style_cfg.enabled && !omitted.contains(&SegmentId::Vim) =>
            {
                omitted.push(SegmentId::Vim);
            }
            SegmentId::Ttft
                if config.segments.ttft.style_cfg.enabled
                    && !omitted.contains(&SegmentId::Ttft) =>
            {
                omitted.push(SegmentId::Ttft);
            }
            _ => {}
        }
    }
    omitted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_codex_status_line_collects_segments_across_layout_lines() {
        let cfg = Config::parse_str(
            r#"
            [[layout.lines]]
            left = ["dir", "git"]
            right = ["context"]

            [[layout.lines]]
            left = ["model"]
            right = ["effort", "cost"]

            [segments.cost]
            enabled = true
            "#,
            None,
        )
        .unwrap();

        let spec = build_codex_status_line(&cfg);
        assert_eq!(
            spec.items,
            vec![
                "current-dir",
                "git-branch",
                "context-used",
                "context-window-size",
                "model-with-reasoning",
                "estimated-thread-cost",
            ]
        );
    }
}
