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
    /// Codex's names for the items, in order and each once.
    pub items: Vec<String>,
    pub use_colors: bool,
    /// Enabled segments in the layout that Codex has no item for.
    pub omitted: Vec<SegmentId>,
}

/// Map `hudr`'s configured segments and `[codex]` options onto Codex's
/// canonical `[tui].status_line` item list and `status_line_use_colors` flag.
pub fn build_codex_status_line(config: &Config) -> CodexStatusLine {
    let ordered: Vec<SegmentId> = config.layout.all_segments().collect();

    let model_enabled = config.segments.model.common.enabled && ordered.contains(&SegmentId::Model);
    let effort_enabled =
        config.segments.effort.common.enabled && ordered.contains(&SegmentId::Effort);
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
        SegmentId::Dir if config.segments.dir.common.enabled => match config.segments.dir.style {
            DirStyle::ProjectRel => push_item("project-name"),
            DirStyle::Basename | DirStyle::Tilde => push_item("current-dir"),
        },
        SegmentId::Git if config.segments.git.common.enabled => {
            push_item("git-branch");
            if config.codex.show_branch_changes {
                push_item("branch-changes");
            }
        }
        SegmentId::TokensIn if config.segments.tokens_in.common.enabled => {
            push_item("total-input-tokens");
        }
        SegmentId::TokensOut if config.segments.tokens_out.common.enabled => {
            push_item("total-output-tokens");
        }
        SegmentId::Context if config.segments.context.enabled => {
            for item in &config.codex.context_items {
                push_item(item);
            }
        }
        SegmentId::Model if config.segments.model.common.enabled => {
            if combine_model_reasoning {
                push_item("model-with-reasoning");
            } else {
                if config.segments.model.show_provider {
                    push_item("provider");
                }
                push_item("model");
            }
        }
        SegmentId::Effort if config.segments.effort.common.enabled => {
            if !combine_model_reasoning {
                push_item("reasoning");
            }
        }
        SegmentId::Quota if config.segments.quota.common.enabled => {
            if config.codex.include_quota {
                for item in &config.codex.quota_items {
                    push_item(item);
                }
            }
        }
        SegmentId::Tasks if config.segments.tasks.common.enabled => {
            if config.codex.include_tasks {
                push_item("task-progress");
            }
        }
        SegmentId::Cost if config.segments.cost.common.enabled => {
            push_item("estimated-thread-cost");
        }
        SegmentId::Session if config.segments.session.common.enabled => {
            push_item("thread-name");
        }
        SegmentId::Sandbox if config.segments.sandbox.common.enabled => {
            push_item("permissions");
        }
        SegmentId::Mode if config.segments.mode.common.enabled => {
            push_item("run-state");
        }
        // No Codex item: `omitted_segments` lists these.
        SegmentId::Subagents | SegmentId::Background | SegmentId::Vim | SegmentId::Ttft => {}
        // Turned off.
        SegmentId::Dir
        | SegmentId::Git
        | SegmentId::TokensIn
        | SegmentId::TokensOut
        | SegmentId::Context
        | SegmentId::Model
        | SegmentId::Effort
        | SegmentId::Quota
        | SegmentId::Tasks
        | SegmentId::Cost
        | SegmentId::Session
        | SegmentId::Sandbox
        | SegmentId::Mode => {}
    }
}

/// The enabled segments in `ordered` that have no Codex item, each once.
fn omitted_segments(config: &Config, ordered: &[SegmentId]) -> Vec<SegmentId> {
    let mut omitted: Vec<SegmentId> = Vec::new();
    for &seg in ordered {
        let is_omitted = match seg {
            SegmentId::Subagents => config.segments.subagents.common.enabled,
            SegmentId::Background => config.segments.background.common.enabled,
            SegmentId::Vim => config.segments.vim.common.enabled,
            SegmentId::Ttft => config.segments.ttft.common.enabled,
            // `push_segment_items` maps these.
            SegmentId::Dir
            | SegmentId::Git
            | SegmentId::TokensIn
            | SegmentId::TokensOut
            | SegmentId::Context
            | SegmentId::Model
            | SegmentId::Effort
            | SegmentId::Quota
            | SegmentId::Tasks
            | SegmentId::Cost
            | SegmentId::Session
            | SegmentId::Sandbox
            | SegmentId::Mode => false,
        };
        if is_omitted && !omitted.contains(&seg) {
            omitted.push(seg);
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

    #[test]
    fn enabled_segments_without_a_codex_item_are_omitted_once_each() {
        let cfg = Config::parse_str(
            r#"
            [[layout.lines]]
            left = ["ttft", "vim", "dir", "cost", "subagents"]
            right = ["background", "ttft"]

            [segments.ttft]
            enabled = true
            [segments.vim]
            enabled = true
            [segments.subagents]
            enabled = false
            "#,
            None,
        )
        .unwrap();

        assert_eq!(
            build_codex_status_line(&cfg).omitted,
            vec![SegmentId::Ttft, SegmentId::Vim, SegmentId::Background]
        );
    }
}
