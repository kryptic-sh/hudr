//! Payloads captured from real harnesses (paths, ids and the account email
//! replaced), so a change in what a harness sends, or in how hudr reads it,
//! shows up here rather than as a blank status line.

use hudr::config::Config;
use hudr::render::render;
use hudr::state::{
    HarnessKind,
    HudState,
    IngestOptions,
    ingest_bytes_reporting,
    ingest_bytes_reporting_with_compact_window,
};

const CLAUDE_CODE: &[u8] = include_bytes!("fixtures/claude-code-2.1.337.json");
const ANTIGRAVITY: &[u8] = include_bytes!("fixtures/antigravity-cli-1.5.25.json");

fn ingest(payload: &[u8], compact_window: Option<u64>) -> HudState {
    let (state, dropped) =
        ingest_bytes_reporting_with_compact_window(payload, &IngestOptions::default(), |_| {
            compact_window
        })
        .unwrap();
    assert!(dropped.is_empty(), "dropped fields: {dropped:?}");
    state
}

#[test]
fn the_captured_claude_code_2_1_337_payload_reads_as_expected_and_drops_no_field() {
    let state = ingest(CLAUDE_CODE, None);
    assert_eq!(state.harness, HarnessKind::Claude);
    assert_eq!(state.model_name.as_deref(), Some("Opus 5.5"));
    assert_eq!(state.effort.as_deref(), Some("medium"));
    assert_eq!(state.session_name.as_deref(), Some("Ok reply"));
    assert_eq!(state.cost_usd, Some(0.3357602));
    assert_eq!(state.tokens_in, Some(69_772));
    assert_eq!(state.tokens_out, Some(4));
    // `current_usage`: 2 input + 41,214 cache writes + 28,556 cache reads.
    assert_eq!(state.ctx_used_tokens, Some(69_772));
    assert_eq!(state.used_pct, Some(14.0));
    // 69,772 at 14% of a 1M model works out to a 498k window...
    assert_eq!(state.ctx_window_tokens, Some(498_371));
    // ...which the configured 500k auto-compact window agrees with.
    assert_eq!(
        ingest(CLAUDE_CODE, Some(500_000)).ctx_window_tokens,
        Some(500_000)
    );

    // Only the weekly window is sent: 29% used.
    let [quota] = state.quotas.as_slice() else {
        panic!("quotas: {:?}", state.quotas);
    };
    assert_eq!(quota.bucket, "seven_day");
    assert_eq!(quota.label, Some("7d"));
    assert!((quota.remaining_fraction - 0.71).abs() < 1e-9);
}

#[test]
fn the_captured_antigravity_cli_1_5_25_payload_reads_as_expected_and_drops_no_field() {
    let state = ingest(ANTIGRAVITY, Some(500_000));
    assert_eq!(state.harness, HarnessKind::Antigravity);
    // The effort suffix in the display name is stripped; effort is its own.
    assert_eq!(state.model_name.as_deref(), Some("Gemini 4 Neon"));
    assert_eq!(state.effort.as_deref(), Some("medium"));
    assert_eq!(state.tokens_in, Some(21_868));
    assert_eq!(state.tokens_out, Some(33));
    assert_eq!(state.ctx_used_tokens, Some(15_891));
    // Antigravity's own percentage, and the model's window: a configured
    // Claude Code window never applies here.
    assert_eq!(state.used_pct, Some(2.0854949951171875));
    assert_eq!(state.ctx_window_tokens, Some(1_048_576));
    assert_eq!(state.agent_state.as_deref(), Some("idle"));
    assert_eq!(state.cycle_mode.as_deref(), Some("auto"));
    assert_eq!(state.terminal_width, Some(80));

    let quotas: Vec<_> = state
        .quotas
        .iter()
        .map(|q| (q.label, q.remaining_fraction, q.reset_in_seconds))
        .collect();
    assert_eq!(
        quotas,
        [
            (Some("gem 5h"), 0.9896662, Some(17_772)),
            (Some("gem 7d"), 0.99223757, Some(604_572)),
            // Not started: Antigravity sends a zero reset.
            (Some("3p 5h"), 1.0, None),
            (Some("3p 7d"), 0.5, Some(372_576)),
        ]
    );
}

#[test]
fn captured_payloads_render_with_the_default_config() {
    // An empty directory in place of the captured one, so Git metadata does
    // not come from whatever checkout the tests run in.
    let empty = tempfile::tempdir().unwrap();
    for (payload, model) in [(CLAUDE_CODE, "Opus 5.5"), (ANTIGRAVITY, "Gemini 4 Neon")] {
        let mut payload: serde_json::Value = serde_json::from_slice(payload).unwrap();
        payload["cwd"] = serde_json::json!(empty.path());
        payload["workspace"]["current_dir"] = serde_json::json!(empty.path());
        payload["workspace"]["project_dir"] = serde_json::json!(empty.path());
        let payload = payload.to_string();
        let (state, _) =
            ingest_bytes_reporting(payload.as_bytes(), &IngestOptions::default()).unwrap();
        let line = render(&state, &Config::default(), Some(200));
        assert!(line.contains(model), "{line:?}");
    }
}
