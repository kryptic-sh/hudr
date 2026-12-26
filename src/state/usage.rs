//! Token usage: the context gauge, the window it is measured against and the
//! auto-compaction threshold.

use super::{
    CompactionThreshold,
    HarnessKind,
    HudInput,
    RawCodexUsageBucket,
    RawContextWindow,
};
use crate::format::clamp_percent;

pub(super) struct ExtractedUsage {
    pub(super) tokens_in: Option<u64>,
    pub(super) tokens_out: Option<u64>,
    pub(super) ctx_used_tokens: Option<u64>,
    pub(super) ctx_window_tokens: Option<u64>,
    /// The model's context window, which `ctx_window_tokens` may be narrower than.
    pub(super) full_window: Option<u64>,
    pub(super) used_pct: Option<f64>,
}

pub(super) fn extract_usage(
    raw: &HudInput,
    harness: HarnessKind,
    compact_window: impl FnOnce() -> Option<u64>,
) -> ExtractedUsage {
    let cw = raw.context_window.as_ref();
    let tu = raw.token_usage.as_ref();

    let tokens_in = cw
        .and_then(RawContextWindow::total_input_tokens)
        .or(raw.tokens_in)
        .or_else(|| {
            tu.and_then(|t| t.total_token_usage.as_ref())
                .and_then(|u| u.input_tokens)
        });
    let tokens_out = cw
        .and_then(RawContextWindow::total_output_tokens)
        .or(raw.tokens_out)
        .or_else(|| {
            tu.and_then(|t| t.total_token_usage.as_ref())
                .and_then(|u| u.output_tokens)
        });

    let full_window = cw
        .and_then(RawContextWindow::window_size)
        .or_else(|| tu.and_then(|t| t.model_context_window))
        .filter(|&w| w > 0);

    // Unclamped for deriving the window: past 100% the tokens are over the
    // auto-compact threshold, and the window is still the threshold.
    let reported_pct = cw
        .and_then(RawContextWindow::used_percentage)
        .filter(|p| p.is_finite());
    let explicit_pct = reported_pct.map(clamp_percent);

    let current_usage_sum = cw.and_then(RawContextWindow::current_usage_sum);
    let last_codex_tokens = tu
        .and_then(|t| t.last_token_usage.as_ref())
        .and_then(RawCodexUsageBucket::context_tokens);

    let token_count = current_usage_sum
        .or(raw.ctx_used)
        .or(raw.used_tokens)
        .or(last_codex_tokens);
    // Only Claude Code documents its percentage as input tokens over the
    // auto-compact window. Antigravity's is its cumulative
    // `total_input_tokens` over the model's window (captured from 1.5.25),
    // not the current context hudr shows, so it cannot be turned back into a
    // window.
    let ctx_window_tokens = if harness == HarnessKind::Claude {
        gauge_window(token_count, reported_pct, full_window, compact_window)
    } else {
        full_window
    };
    let ctx_used_tokens = token_count.or_else(|| match (explicit_pct, ctx_window_tokens) {
        (Some(pct), Some(w)) => Some(((pct / 100.0) * w as f64).round() as u64),
        _ => None,
    });

    let used_pct = explicit_pct.or_else(|| match (ctx_used_tokens, ctx_window_tokens) {
        (Some(used), Some(w)) if w > 0 => Some(clamp_percent((used as f64 / w as f64) * 100.0)),
        _ => None,
    });

    ExtractedUsage {
        tokens_in,
        tokens_out,
        ctx_used_tokens,
        ctx_window_tokens,
        full_window,
        used_pct,
    }
}

/// The window Claude Code's `used_pct` of `used` input tokens is measured
/// against, capped at `full`, the model's context window. Claude Code
/// (2.1.336+) measures it against the auto-compact window, which it reports
/// nowhere else, so a 500k auto-compact window on a 1M model shows as 500k.
///
/// A whole-number percentage may have been rounded, and a fractional one to
/// at least one place, so `full` stands whenever it is consistent with the
/// percentage within that rounding (auto-compact off); otherwise the window is
/// `used * 100 / used_pct`. With a whole-number percentage that is rough while
/// usage is low (2% stands for anything from 1.5% to 2.5%) and settles as
/// usage grows. `configured` (asked for only when there are tokens and a
/// percentage to check it against) is the window Claude Code's settings name;
/// it is taken instead whenever the percentage agrees with it within that
/// rounding, which pins the window exactly. It never widens past `full`.
fn gauge_window(
    used: Option<u64>,
    used_pct: Option<f64>,
    full: Option<u64>,
    configured: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    const WHOLE_ROUNDING: f64 = 0.5;
    const FRACTION_ROUNDING: f64 = 0.05;
    // Slack for a fractional percentage that sits exactly on a rounding
    // boundary: `pct - 0.05` is inexact, so the division may land a hair off.
    const BOUNDARY_SLACK: f64 = 1e-9;
    let (Some(used), Some(pct), Some(full)) = (used, used_pct, full) else {
        return full;
    };
    let rounding = if pct.fract() == 0.0 {
        WHOLE_ROUNDING
    } else {
        FRACTION_ROUNDING
    };
    let window_at = |pct: f64| used as f64 * 100.0 / pct;
    if used > 0
        && pct >= 0.0
        && let Some(configured) = configured().filter(|&w| w <= full)
    {
        let w = configured as f64;
        let agrees = w >= window_at(pct + rounding) * (1.0 - BOUNDARY_SLACK)
            && (pct <= rounding || w <= window_at(pct - rounding) * (1.0 + BOUNDARY_SLACK));
        if agrees {
            return Some(configured);
        }
    }
    if used == 0 || pct <= rounding {
        return Some(full);
    }
    let full_f = full as f64;
    if (window_at(pct + rounding)..=window_at(pct - rounding)).contains(&full_f)
        || window_at(pct) >= full_f
    {
        return Some(full);
    }
    Some(window_at(pct).round() as u64)
}

pub(super) fn extract_compaction(
    raw: &HudInput,
    ctx_window_tokens: Option<u64>,
) -> Option<CompactionThreshold> {
    let enabled = raw
        .compaction
        .as_ref()
        .and_then(|c| c.enabled)
        .or(raw.auto_compact_enabled);
    let trigger_at = raw
        .compaction
        .as_ref()
        .and_then(|c| c.trigger_at)
        .or(raw.auto_compact_at);
    let reserved = raw
        .compaction
        .as_ref()
        .and_then(|c| c.reserved)
        .or(raw.compaction_reserved);

    let trigger_tokens = trigger_at.or_else(|| match (ctx_window_tokens, reserved) {
        (Some(w), Some(r)) => Some(w.saturating_sub(r)),
        _ => None,
    })?;

    Some(CompactionThreshold {
        enabled: enabled.unwrap_or(true),
        trigger_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::render::render_with;
    use crate::state::{
        HudState,
        IngestOptions,
        RawCompaction,
        RawCurrentUsage,
        ingest_bytes,
        ingest_bytes_at,
        ingest_bytes_reporting,
    };
    use crate::theme::ResolvedColorMode;

    #[test]
    fn context_gauge_window_follows_the_window_the_percentage_is_measured_against() {
        let ingest = |used: u64, pct: f64, window: u64| {
            let json = format!(
                r#"{{"session_id": "s", "context_window": {{
                    "context_window_size": {window},
                    "used_percentage": {pct},
                    "current_usage": {{ "input_tokens": {used} }}
                }}}}"#
            );
            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            (
                state.ctx_used_tokens,
                state.ctx_window_tokens,
                state.used_pct,
            )
        };
        // Claude Code with auto-compact at 500k on a 1M model.
        assert_eq!(
            ingest(450_000, 90.0, 1_000_000),
            (Some(450_000), Some(500_000), Some(90.0))
        );
        // A fractional percentage is taken as rounded to at least one place:
        // 8.86% of 84.2k is a 950k window, not the 1M one.
        assert_eq!(ingest(84_200, 8.86, 1_000_000).1, Some(950_339));
        // Past the threshold the window stays the threshold.
        assert_eq!(
            ingest(520_000, 104.0, 1_000_000),
            (Some(520_000), Some(500_000), Some(100.0))
        );
        // A percentage at or below zero says nothing about the window.
        assert_eq!(ingest(1_000, -1.0, 1_000_000).1, Some(1_000_000));
        // A whole-number percentage consistent with the full window: 15.5k of
        // 200k is 7.75%, reported as 8.
        assert_eq!(ingest(15_500, 8.0, 200_000).1, Some(200_000));
        // A percentage lower than the tokens imply never widens past the
        // model's window.
        assert_eq!(ingest(300_000, 10.0, 1_000_000).1, Some(1_000_000));
        // No tokens to measure: the full window.
        assert_eq!(ingest(0, 50.0, 1_000_000).1, Some(1_000_000));

        // Other harnesses mean something else by the percentage (Antigravity
        // measures its cumulative input), so their window is the model's.
        let json = br#"{"product": "antigravity", "context_window": {
            "context_window_size": 1000000,
            "used_percentage": 90,
            "current_usage": { "input_tokens": 450000 }
        }}"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.ctx_window_tokens, Some(1_000_000));
        // Unless the harness is set to Claude Code.
        let claude = IngestOptions {
            harness_override: Some(HarnessKind::Claude),
            ..IngestOptions::default()
        };
        assert_eq!(
            ingest_bytes(json, &claude).unwrap().ctx_window_tokens,
            Some(500_000)
        );

        // A compaction reserve counts from the model's window, not the
        // derived one.
        let json = br#"{"session_id": "s", "compaction": { "reserved": 100000 },
            "context_window": {
                "context_window_size": 1000000,
                "used_percentage": 90,
                "current_usage": { "input_tokens": 450000 }
            }}"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.ctx_window_tokens, Some(500_000));
        assert_eq!(state.compaction.map(|c| c.trigger_tokens), Some(900_000));
    }

    #[test]
    fn a_configured_compact_window_pins_the_gauge_when_the_percentage_agrees() {
        let ingest = |used: u64, pct: f64, configured: Option<u64>| {
            let json = format!(
                r#"{{"session_id": "s", "context_window": {{
                    "context_window_size": 1000000,
                    "used_percentage": {pct},
                    "current_usage": {{ "input_tokens": {used} }}
                }}}}"#
            );
            let (state, _) =
                ingest_bytes_at(json.as_bytes(), &IngestOptions::default(), None, |_| {
                    configured
                })
                .unwrap();
            state.ctx_window_tokens
        };
        // 446k at 89% works out to 501k; the configured 500k is within the
        // rounding, so it is shown exactly.
        assert_eq!(ingest(446_000, 89.0, None), Some(501_124));
        assert_eq!(ingest(446_000, 89.0, Some(500_000)), Some(500_000));
        // Early in a session the percentage barely narrows the window.
        assert_eq!(ingest(12_000, 2.0, None), Some(600_000));
        assert_eq!(ingest(12_000, 2.0, Some(500_000)), Some(500_000));
        assert_eq!(ingest(2_000, 0.0, Some(500_000)), Some(500_000));
        // A percentage that disagrees (a per-model window, say) wins.
        assert_eq!(ingest(450_000, 75.0, Some(500_000)), Some(600_000));
        // On a rounding boundary: 10.25k of 500k is 2.05%, reported as 2.1,
        // and 10.25k * 100 / 2.05 divides to a hair under 500k.
        assert_eq!(ingest(10_250, 2.1, None), Some(488_095));
        assert_eq!(ingest(10_250, 2.1, Some(500_000)), Some(500_000));
        // Never wider than the model's window; no tokens, or a negative
        // percentage, confirm nothing.
        assert_eq!(ingest(450_000, 30.0, Some(1_500_000)), Some(1_000_000));
        assert_eq!(ingest(0, 0.0, Some(500_000)), Some(1_000_000));
        assert_eq!(ingest(1_000, -1.0, Some(500_000)), Some(1_000_000));

        // Nothing to check it against: the settings are not read.
        let json = br#"{"session_id": "s", "context_window": {"context_window_size": 1000000}}"#;
        let (state, _) = ingest_bytes_at(json, &IngestOptions::default(), None, |_| {
            panic!("asked for Claude Code's window")
        })
        .unwrap();
        assert_eq!(state.ctx_window_tokens, Some(1_000_000));

        // Only a Claude Code payload asks for the configured window.
        let json = br#"{"product": "antigravity", "context_window": {
            "context_window_size": 1000000,
            "used_percentage": 90,
            "current_usage": { "input_tokens": 450000 }
        }}"#;
        let (state, _) = ingest_bytes_at(json, &IngestOptions::default(), None, |_| {
            panic!("asked for Claude Code's window")
        })
        .unwrap();
        assert_eq!(state.ctx_window_tokens, Some(1_000_000));
    }

    #[test]
    fn codex_cached_tokens_are_not_counted_twice() {
        let json = br#"{
            "product": "codex",
            "token_usage": {
                "total_token_usage": {
                    "input_tokens": 95000, "cached_input_tokens": 71000, "output_tokens": 8200
                },
                "last_token_usage": {
                    "input_tokens": 41000, "cached_input_tokens": 38000, "output_tokens": 1000
                },
                "model_context_window": 168000
            }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.tokens_in, Some(95_000));
        assert_eq!(state.tokens_out, Some(8200));
        assert_eq!(state.ctx_used_tokens, Some(42_000));
        assert_eq!(state.used_pct, Some(25.0));
    }

    #[test]
    fn codex_context_is_its_own_estimate_right_after_a_compaction() {
        let json = br#"{
            "product": "codex",
            "token_usage": {
                "total_token_usage": {
                    "input_tokens": 950000, "cached_input_tokens": 710000,
                    "output_tokens": 8200, "total_tokens": 958200
                },
                "last_token_usage": {
                    "input_tokens": 0, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
                    "output_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": 64500
                },
                "model_context_window": 258000
            }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.tokens_in, Some(950_000));
        assert_eq!(state.tokens_out, Some(8200));
        assert_eq!(state.ctx_used_tokens, Some(64_500));
        assert_eq!(state.used_pct, Some(25.0));
        assert_eq!(state.ctx_window_tokens, Some(258_000));

        for show_when_empty in [false, true] {
            let mut config = Config::default();
            config.segments.context.show_when_empty = show_when_empty;
            let line = render_with(&state, &config, ResolvedColorMode::None, None);
            assert!(
                line.contains(" 64.5k/258k (25%) "),
                "show_when_empty = {show_when_empty}: {line}"
            );
        }
    }

    #[test]
    fn codex_context_falls_back_to_input_plus_output_without_a_usable_total() {
        let ingest = |last: &str| {
            let json = format!(
                r#"{{"product": "codex", "token_usage": {{
                    "total_token_usage": {{ "input_tokens": 95000, "output_tokens": 8200,
                        "total_tokens": 103200 }},
                    "last_token_usage": {{ {last} }},
                    "model_context_window": 168000
                }}}}"#
            );
            let (state, dropped) =
                ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
            // Nothing in the last bucket touches the session's counts.
            assert_eq!(state.tokens_in, Some(95_000), "{last}");
            assert_eq!(state.tokens_out, Some(8200), "{last}");
            assert_eq!(state.ctx_window_tokens, Some(168_000), "{last}");
            (state.ctx_used_tokens, state.used_pct, dropped)
        };
        let parts = r#""input_tokens": 41000, "cached_input_tokens": 38000, "output_tokens": 1000"#;
        let with_total = |total: &str| ingest(&format!(r#"{parts}, "total_tokens": {total}"#));
        let only_total = |total: &str| ingest(&format!(r#""total_tokens": {total}"#));
        let sum = (Some(42_000), Some(25.0));

        assert_eq!(ingest(parts), (sum.0, sum.1, vec![]));
        for total in ["42000", "null", "0"] {
            assert_eq!(with_total(total), (sum.0, sum.1, vec![]), "{total}");
        }
        // Not a `u64`: dropped alone, and its siblings still count.
        let path = || vec!["token_usage.last_token_usage.total_tokens".to_string()];
        for total in [
            r#""42000""#,
            "true",
            "[]",
            "{}",
            "-1",
            "1.5",
            "1e30",
            "18446744073709551616",
        ] {
            assert_eq!(with_total(total), (sum.0, sum.1, path()), "{total}");
            assert_eq!(only_total(total), (None, None, path()), "{total}");
        }
        for total in ["null", "0"] {
            assert_eq!(only_total(total), (None, None, vec![]), "{total}");
        }

        // Codex's own gauge shows the total whatever its parts are.
        assert_eq!(with_total("21000"), (Some(21_000), Some(12.5), vec![]));
        let max = u64::MAX;
        assert_eq!(
            with_total(&max.to_string()),
            (Some(max), Some(100.0), vec![])
        );
        assert_eq!(
            ingest(&format!(r#""input_tokens": {max}, "output_tokens": {max}"#)),
            (Some(max), Some(100.0), vec![])
        );
    }

    #[test]
    fn a_used_percentage_gives_the_used_tokens_and_a_zero_window_is_unknown() {
        let nested_hrdr = br#"{
            "product": "hrdr",
            "model": { "id": "qwen3", "provider": "zen" },
            "context_window": {
                "context_window_size": 100000,
                "used_percentage": 50.0
            },
            "compaction": { "enabled": true, "trigger_at": 80000 }
        }"#;
        let state = ingest_bytes(nested_hrdr, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Hrdr);
        assert_eq!(state.provider.as_deref(), Some("zen"));
        assert_eq!(state.ctx_used_tokens, Some(50_000));
        assert_eq!(
            state.compaction,
            Some(CompactionThreshold {
                enabled: true,
                trigger_tokens: 80_000,
            })
        );

        let zero_win = br#"{
            "session_id": "s-1",
            "context_window": { "context_window_size": 0 }
        }"#;
        let z = ingest_bytes(zero_win, &IngestOptions::default()).unwrap();
        assert_eq!(z.harness, HarnessKind::Claude);
        assert_eq!(z.ctx_window_tokens, None);
        assert_eq!(z.effort, None);
    }

    #[test]
    fn the_typed_path_derives_the_gauge_and_compaction_threshold() {
        // Claude Code with auto-compact at 500k on a 1M model: the percentage
        // is measured against the 500k window, and the reserve is counted from
        // the model's window.
        let input = HudInput {
            session_id: Some("s".to_string()),
            compaction: Some(RawCompaction {
                enabled: Some(true),
                reserved: Some(100_000),
                trigger_at: None,
            }),
            context_window: Some(RawContextWindow::Object {
                total_input_tokens: None,
                total_output_tokens: None,
                context_window_size: Some(1_000_000),
                used_percentage: Some(90.0),
                current_usage: Some(RawCurrentUsage {
                    input_tokens: Some(450_000),
                    cache_creation_input_tokens: None,
                    cache_read_input_tokens: None,
                }),
            }),
            ..HudInput::default()
        };
        let state = HudState::from_input(&input, &IngestOptions::default());
        assert_eq!(state.harness, HarnessKind::Claude);
        assert_eq!(state.ctx_used_tokens, Some(450_000));
        assert_eq!(state.ctx_window_tokens, Some(500_000));
        assert_eq!(state.used_pct, Some(90.0));
        assert_eq!(
            state.compaction,
            Some(CompactionThreshold {
                enabled: true,
                trigger_tokens: 900_000,
            })
        );

        let json = br#"{
            "session_id": "s",
            "compaction": { "enabled": true, "reserved": 100000 },
            "context_window": {
                "context_window_size": 1000000,
                "used_percentage": 90.0,
                "current_usage": { "input_tokens": 450000 }
            }
        }"#;
        assert_eq!(
            ingest_bytes(json, &IngestOptions::default()).unwrap(),
            state
        );
    }
}
