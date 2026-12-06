//! Built-in sample payload previews (`hudr preview`) using the user's live
//! configuration.

use std::io::{self, Write};

use crate::cli::HarnessArg;
use crate::config::Config;
use crate::render;
use crate::state::{HarnessKind, ingest_bytes};

struct PreviewCase {
    title: &'static str,
    harness: HarnessKind,
    width_override: Option<u16>,
    payload: &'static str,
}

const PREVIEW_CASES: &[PreviewCase] = &[
    PreviewCase {
        title: "Antigravity CLI (normal)",
        harness: HarnessKind::Antigravity,
        width_override: None,
        payload: r#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/home/user/projects/hudr" },
            "branch": "main",
            "model": { "id": "gemini-4-argon", "display_name": "Gemini 4 Argon (Medium)", "effort": "medium" },
            "context_window": {
                "total_input_tokens": 182400,
                "total_output_tokens": 11400,
                "context_window_size": 1000000,
                "used_percentage": 8.42,
                "current_usage": { "input_tokens": 84200 }
            },
            "quota": {
                "gemini-5h": { "remaining_fraction": 0.89, "reset_in_seconds": 3230 },
                "gemini-weekly": { "remaining_fraction": 0.62, "reset_in_seconds": 428771 },
                "3p-5h": { "remaining_fraction": 1, "reset_in_seconds": 0 },
                "3p-weekly": { "remaining_fraction": 0.5, "reset_in_seconds": 434621 }
            },
            "subagents": [{ "status": "running" }],
            "task_count": 2,
            "terminal_width": 170
        }"#,
    },
    PreviewCase {
        title: "Claude Code (warn 76%)",
        harness: HarnessKind::Claude,
        width_override: None,
        payload: r#"{
            "product": "claude",
            "workspace": { "current_dir": "/home/user/projects/hudr" },
            "branch": "feat/statusline",
            "model": { "id": "claude-opus-4-6", "display_name": "Opus 4.6", "effort": "high" },
            "context_window": {
                "total_input_tokens": 240000,
                "total_output_tokens": 18500,
                "context_window_size": 200000,
                "used_percentage": 76.0,
                "current_usage": { "input_tokens": 152000 }
            },
            "rate_limits": {
                "five_hour": { "used_percentage": 15.0, "reset_in_seconds": 7980 },
                "seven_day": { "used_percentage": 3.0, "reset_in_seconds": 356400 }
            },
            "cost": { "total_cost_usd": 1.42 },
            "terminal_width": 140
        }"#,
    },
    PreviewCase {
        title: "hrdr (compaction critical)",
        harness: HarnessKind::Hrdr,
        width_override: None,
        payload: r#"{
            "product": "hrdr",
            "dir": "/home/user/projects/hrdr",
            "branch": "main",
            "provider": "anthropic",
            "model": "claude-opus-4-6",
            "effort": "max",
            "tokens_in": 310000,
            "tokens_out": 24000,
            "ctx_used": 158000,
            "context_window": 200000,
            "auto_compact_enabled": true,
            "auto_compact_at": 150000,
            "sandbox": "workspace-write",
            "ttft": 0.42,
            "terminal_width": 140
        }"#,
    },
    PreviewCase {
        title: "Codex CLI (normal)",
        harness: HarnessKind::Codex,
        width_override: None,
        payload: r#"{
            "product": "codex",
            "cwd": "/home/user/projects/hudr",
            "branch": "main",
            "model": "gpt-5.4",
            "model_reasoning_effort": "xhigh",
            "token_usage": {
                "total_input_tokens": 95000,
                "total_output_tokens": 8200,
                "context_used": 42000,
                "context_window_size": 258000
            },
            "terminal_width": 140
        }"#,
    },
    PreviewCase {
        title: "Antigravity CLI (narrow 60 cols)",
        harness: HarnessKind::Antigravity,
        width_override: Some(60),
        payload: r#"{
            "product": "antigravity",
            "workspace": { "current_dir": "/home/user/projects/hudr" },
            "branch": "feat/narrow-terminal-layout",
            "model": { "id": "gemini-4-argon", "display_name": "Gemini 4 Argon (Medium)", "effort": "medium" },
            "context_window": {
                "total_input_tokens": 182400,
                "total_output_tokens": 11400,
                "context_window_size": 1000000,
                "used_percentage": 42.0,
                "current_usage": { "input_tokens": 420000 }
            },
            "quota": { "gemini-weekly": { "remaining_fraction": 0.18 } },
            "subagents": [{ "status": "running" }],
            "task_count": 3,
            "terminal_width": 60
        }"#,
    },
];

/// Render built-in sample payloads using `config` and write them to `out`.
pub fn run_preview(
    config: &Config,
    harness: Option<HarnessArg>,
    width: Option<u16>,
    out: &mut impl Write,
) -> io::Result<()> {
    let filter = match harness {
        None | Some(HarnessArg::Auto) | Some(HarnessArg::Generic) => None,
        Some(HarnessArg::Agy) => Some(HarnessKind::Antigravity),
        Some(HarnessArg::Claude) => Some(HarnessKind::Claude),
        Some(HarnessArg::Hrdr) => Some(HarnessKind::Hrdr),
        Some(HarnessArg::Codex) => Some(HarnessKind::Codex),
    };

    for case in PREVIEW_CASES {
        if let Some(target) = filter
            && case.harness != target
        {
            continue;
        }
        let opts = config.ingest_options(Some(case.harness));
        let Ok(state) = ingest_bytes(case.payload.as_bytes(), &opts) else {
            continue;
        };
        let effective_width = match (width, case.width_override) {
            (Some(w), Some(narrow)) => Some(w.min(narrow)),
            (Some(w), None) => Some(w),
            (None, narrow) => narrow,
        };
        writeln!(out, "[{}]", case.title)?;
        let line = render::render(&state, config, effective_width);
        out.write_all(line.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorMode, IconMode};

    #[test]
    fn preview_renders_all_scenarios_and_filters_by_harness() {
        let cfg = Config {
            color: ColorMode::Never,
            icons: IconMode::Ascii,
            ..Config::default()
        };

        let mut all = Vec::new();
        run_preview(&cfg, None, Some(120), &mut all).unwrap();
        let all_text = String::from_utf8(all).unwrap();
        assert!(all_text.contains("[Antigravity CLI (normal)]"));
        assert!(all_text.contains("[Claude Code (warn 76%)]"));
        assert!(all_text.contains("[hrdr (compaction critical)]"));
        assert!(all_text.contains("[Codex CLI (normal)]"));
        assert!(all_text.contains("[Antigravity CLI (narrow 60 cols)]"));
        assert!(!all_text.contains("\x1b["));

        let mut claude_only = Vec::new();
        run_preview(&cfg, Some(HarnessArg::Claude), Some(100), &mut claude_only).unwrap();
        let claude_text = String::from_utf8(claude_only).unwrap();
        assert!(claude_text.contains("[Claude Code (warn 76%)]"));
        assert!(!claude_text.contains("[Codex CLI (normal)]"));
    }
}
