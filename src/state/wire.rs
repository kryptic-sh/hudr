//! The harness payload's wire shape: [`HudInput`] and its nested `Raw*` types,
//! with the accessors that read a field across its shapes.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::value::{
    MapAccessDeserializer,
    SeqAccessDeserializer,
};
use serde::de::{
    MapAccess,
    SeqAccess,
    Visitor,
};
use serde::{
    Deserialize,
    Deserializer,
    Serialize,
};

// ── Wire deserialization structs ─────────────────────────────────────────────

/// A harness payload as typed structs.
///
/// [`ingest_bytes`] parses harness JSON into this; a consumer that builds the
/// input itself fills the same fields and calls [`HudState::from_input`]
/// instead. The field names and `serde` renames are the JSON wire shape, so
/// both paths derive the same [`HudState`] from the same values, and a field
/// left `None` reads as absent — `output_style` included, where a hand-built
/// `Some(Value::Null)` means what JSON's `null` does. Serializing emits every
/// field, an unset one as `null`, which parses back to the same `HudInput`.
///
/// The struct is `#[non_exhaustive]`, so a field added later is not a breaking
/// change. Outside this crate a struct literal is closed, so start from
/// [`HudInput::default`] and set the fields you have.
///
/// [`ingest_bytes`]: super::ingest_bytes
/// [`HudState`]: super::HudState
/// [`HudState::from_input`]: super::HudState::from_input
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct HudInput {
    /// `antigravity`, `claude`, `hrdr` or `codex`, in any case. With anything
    /// else the harness is guessed from the fields that are set.
    pub product: Option<String>,
    /// Read after `workspace.current_dir` and before `dir`.
    pub cwd: Option<String>,
    pub dir: Option<String>,
    /// Used only where Git itself gives nothing for the directory.
    pub branch: Option<String>,
    pub workspace: Option<RawWorkspace>,
    pub model: Option<RawModel>,
    /// Read after `model_provider` and before the model's own.
    pub provider: Option<String>,
    pub model_provider: Option<String>,
    /// Read after the model's own, then `effort_level`,
    /// `model_reasoning_effort` and `reasoning_effort`.
    pub effort: Option<RawEffort>,
    #[serde(rename = "effortLevel")]
    pub effort_level: Option<String>,
    pub model_reasoning_effort: Option<String>,
    pub reasoning_effort: Option<String>,
    pub context_window: Option<RawContextWindow>,
    pub token_usage: Option<RawCodexTokenUsage>,
    /// Read, like `tokens_out`, where `context_window` has no total, and before
    /// `token_usage`.
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// Tokens in the context. Read after `context_window.current_usage` and
    /// before `used_tokens`, which means the same.
    pub ctx_used: Option<u64>,
    pub used_tokens: Option<u64>,
    /// As [`RawCompaction::enabled`].
    pub auto_compact_enabled: Option<bool>,
    /// As [`RawCompaction::reserved`].
    pub compaction_reserved: Option<u64>,
    /// As [`RawCompaction::trigger_at`].
    pub auto_compact_at: Option<u64>,
    /// Each of its fields is read before the flat one that means the same:
    /// `auto_compact_enabled`, `compaction_reserved` and `auto_compact_at`.
    pub compaction: Option<RawCompaction>,
    /// By bucket name. `rate_limits` is read only where no bucket here can be
    /// shown.
    pub quota: Option<BTreeMap<String, RawQuotaEntry>>,
    pub rate_limits: Option<RawRateLimits>,
    /// An empty list is a known zero, which is shown; `None` is not.
    pub subagents: Option<RawSubagents>,
    /// Background commands still running; the flat `background_running` name is
    /// the one the `hrdr` payload already sends.
    pub background_running: Option<u64>,
    pub task_count: Option<usize>,
    pub agent_state: Option<String>,
    pub cycle_mode: Option<String>,
    pub sandbox: Option<RawSandbox>,
    /// Read where `sandbox` gives nothing to show.
    pub sandbox_policy: Option<String>,
    pub vim: Option<RawVim>,
    /// The session's name is the first of this, `session`, `session_name`,
    /// `thread_name` and `thread_title` that is not blank.
    pub conversation_title: Option<String>,
    pub session: Option<String>,
    pub session_name: Option<String>,
    /// Only tells the harness, like `transcript_path`, `output_style`,
    /// `thread_id` and `codex_version`: none of them is shown.
    pub session_id: Option<String>,
    pub transcript_path: Option<String>,
    pub output_style: Option<serde_json::Value>,
    pub thread_id: Option<String>,
    pub thread_name: Option<String>,
    pub thread_title: Option<String>,
    pub codex_version: Option<String>,
    pub cost: Option<RawCost>,
    /// Time to first token in seconds. Read before `ttft_secs`, which means the
    /// same.
    pub ttft: Option<f64>,
    pub ttft_secs: Option<f64>,
    /// In columns; zero is unknown.
    pub terminal_width: Option<u16>,
}

impl HudInput {
    /// Whether the payload carries an `output_style` a harness actually sent.
    ///
    /// A [`HudInput`] built by hand can hold `Some(Value::Null)` where JSON can
    /// only produce an absent field; both have to read as absent, or the
    /// harness detection counts a null style as Claude Code's.
    pub(super) fn has_output_style(&self) -> bool {
        self.output_style.as_ref().is_some_and(|v| !v.is_null())
    }
}

/// Directories a harness reports in `workspace`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawWorkspace {
    pub current_dir: Option<String>,
    /// Where the session was started. Also read as the current directory where
    /// the payload has no other.
    pub project_dir: Option<String>,
    /// Name of the linked worktree, used where Git itself names none.
    pub git_worktree: Option<String>,
}

/// Model as a bare name (`"gem"`) or as the object Antigravity and Claude Code
/// send.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawModel {
    Name(String),
    Object {
        /// Shown where there is no `display_name`.
        id: Option<String>,
        display_name: Option<String>,
        effort: Option<RawEffort>,
        provider: Option<String>,
    },
}

impl RawModel {
    pub(super) fn effort(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Object { effort, .. } => effort.as_ref().and_then(RawEffort::level),
        }
    }

    pub(super) fn provider(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Object { provider, .. } => provider.as_deref(),
        }
    }
}

/// Effort as a bare string (`"high"`) or as the object Claude Code sends
/// (`{"level": "high"}`).
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawEffort {
    Level(String),
    Object { level: Option<String> },
}

impl RawEffort {
    pub(super) fn level(&self) -> Option<&str> {
        match self {
            Self::Level(level) => Some(level),
            Self::Object { level } => level.as_deref(),
        }
    }
}

/// The context window: a size alone (`1000000`), or as the object Claude Code
/// and Antigravity send.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawContextWindow {
    /// In tokens.
    SizeOnly(u64),
    Object {
        total_input_tokens: Option<u64>,
        total_output_tokens: Option<u64>,
        /// The model's whole window, in tokens.
        context_window_size: Option<u64>,
        /// Percentage used, as sent: over 100 where the context is past the
        /// auto-compact threshold, which the gauge's window is worked out from.
        used_percentage: Option<f64>,
        current_usage: Option<RawCurrentUsage>,
    },
}

impl RawContextWindow {
    pub(super) fn total_input_tokens(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object {
                total_input_tokens, ..
            } => *total_input_tokens,
        }
    }

    pub(super) fn total_output_tokens(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object {
                total_output_tokens,
                ..
            } => *total_output_tokens,
        }
    }

    pub(super) fn window_size(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(n) => Some(*n),
            Self::Object {
                context_window_size,
                ..
            } => *context_window_size,
        }
    }

    pub(super) fn used_percentage(&self) -> Option<f64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object {
                used_percentage, ..
            } => *used_percentage,
        }
    }

    pub(super) fn current_usage_sum(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object { current_usage, .. } => current_usage.as_ref().map(|u| {
                u.input_tokens
                    .unwrap_or(0)
                    .saturating_add(u.cache_read_input_tokens.unwrap_or(0))
                    .saturating_add(u.cache_creation_input_tokens.unwrap_or(0))
            }),
        }
    }
}

/// The current context usage Claude Code reports inside `context_window`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawCurrentUsage {
    pub input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
}

/// Codex CLI's `TokenUsageInfo`, which hudr reads under its own name,
/// `token_usage`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawCodexTokenUsage {
    /// Of the whole session.
    pub total_token_usage: Option<RawCodexUsageBucket>,
    /// Of the last response, which is the context in use: `total_tokens`, or
    /// input plus output where that is absent or zero. Zero in all of them reads
    /// as unknown.
    pub last_token_usage: Option<RawCodexUsageBucket>,
    pub model_context_window: Option<u64>,
}

/// One set of token counts in [`RawCodexTokenUsage`]: the session's total or
/// the last response's.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawCodexUsageBucket {
    /// Includes `cached_input_tokens`.
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// Input plus output after a response. After a compaction Codex sets only
    /// this in the last bucket, to its estimate of the new context. Not read
    /// from the session's total.
    pub total_tokens: Option<u64>,
}

impl RawCodexUsageBucket {
    /// The context in use, where this is the last response's bucket.
    ///
    /// Codex's `input_tokens` already includes the cached ones.
    pub(super) fn context_tokens(&self) -> Option<u64> {
        self.total_tokens.filter(|&total| total > 0).or_else(|| {
            let sum = self
                .input_tokens
                .unwrap_or(0)
                .saturating_add(self.output_tokens.unwrap_or(0));
            (sum > 0).then_some(sum)
        })
    }
}

/// The auto-compaction threshold a harness publishes in `compaction`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawCompaction {
    /// `None` counts as on where there is a threshold.
    pub enabled: Option<bool>,
    /// Tokens kept free at the end of the model's window. Read where there is
    /// no `trigger_at`.
    pub reserved: Option<u64>,
    /// Tokens in the context at which the harness compacts it.
    pub trigger_at: Option<u64>,
}

/// One bucket of Antigravity's `quota` map.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawQuotaEntry {
    /// Clamped to between 0 and 1; a bucket without it is not shown.
    pub remaining_fraction: Option<f64>,
    /// Zero is a window that has not started, so it has no reset to show.
    pub reset_in_seconds: Option<u64>,
    /// `true` hides the bucket.
    pub disabled: Option<bool>,
}

/// Claude Code's `rate_limits`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawRateLimits {
    pub five_hour: Option<RawRateLimitBucket>,
    pub seven_day: Option<RawRateLimitBucket>,
    pub primary: Option<RawRateLimitBucket>,
    pub secondary: Option<RawRateLimitBucket>,
}

/// One `rate_limits` window.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawRateLimitBucket {
    /// Clamped to between 0 and 100. Read after `remaining_fraction` and before
    /// `used_percent`, which means the same.
    pub used_percentage: Option<f64>,
    pub used_percent: Option<f64>,
    /// Clamped to between 0 and 1.
    pub remaining_fraction: Option<f64>,
    /// Read before `resets_at`.
    pub reset_in_seconds: Option<u64>,
    /// Absolute reset time in Unix seconds (Claude Code). Kept as raw JSON so
    /// a value of another shape drops only the reset time, not the payload.
    pub resets_at: Option<serde_json::Value>,
}

/// `subagents`: a list with an entry for each one, or their counts
/// (`{"running": 1, "total": 2}`).
#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum RawSubagents {
    List(Vec<RawSubagent>),
    Counts(RawSubagentCounts),
}

/// Written by hand because a derived untagged enum decodes every value in the
/// payload before it picks a variant, those of unknown fields included. An
/// entry whose unknown fields nest too deep or hold undecodable text, which the
/// list skips over, would then fail.
impl<'de> Deserialize<'de> for RawSubagents {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListOrCounts;

        impl<'de> Visitor<'de> for ListOrCounts {
            type Value = RawSubagents;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of sub-agents or an object with their counts")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                Vec::deserialize(SeqAccessDeserializer::new(seq)).map(RawSubagents::List)
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                RawSubagentCounts::deserialize(MapAccessDeserializer::new(map))
                    .map(RawSubagents::Counts)
            }
        }

        deserializer.deserialize_any(ListOrCounts)
    }
}

/// `subagents` as counts, for a harness that keeps no list. They are shown as
/// sent, also where `running` is above `total`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawSubagentCounts {
    /// Without it nothing is shown, whatever `total` says.
    pub running: Option<usize>,
    /// Every sub-agent, the running ones included. Without it only `running` is
    /// shown.
    pub total: Option<usize>,
}

/// One entry of the `subagents` list.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawSubagent {
    /// `running`, in any case, counts as running.
    pub status: Option<String>,
}

/// `sandbox`: a name alone (`"Write"`), or the object with `enabled` and
/// `mode`.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawSandbox {
    String(String),
    Object {
        /// Shown as `sandbox` where it is `true` and there is no `mode`.
        enabled: Option<bool>,
        mode: Option<String>,
    },
}

/// The editor mode a harness reports in `vim`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawVim {
    pub mode: Option<String>,
}

/// The session's spend in `cost`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawCost {
    /// Read before `total_cost_usd`, which means the same.
    pub total_usd: Option<f64>,
    pub total_cost_usd: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::render::render_with;
    use crate::state::{
        HarnessKind,
        HudState,
        IngestOptions,
        ingest_bytes,
        ingest_bytes_reporting,
    };
    use crate::theme::ResolvedColorMode;
    use serde_json::Value;

    #[test]
    fn object_effort_without_level_yields_no_effort() {
        for effort in ["{}", r#"{"level": null}"#] {
            let json = format!(r#"{{"session_id": "abc-123", "effort": {effort}}}"#);
            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            assert_eq!(state.effort, None, "effort = {effort}");
        }
    }

    #[test]
    fn ingests_object_effort_nested_in_model() {
        let json = br#"{
            "product": "antigravity",
            "model": { "display_name": "Gemini 4 Neon", "effort": { "level": "medium" } }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn a_null_output_style_reads_as_absent() {
        // A struct built by hand can hold `Some(Value::Null)` where JSON can
        // only produce an absent field, and Claude Code is detected by an
        // output style being present at all.
        let absent = HudInput {
            output_style: Some(Value::Null),
            ..HudInput::default()
        };
        assert_eq!(
            HudState::from_input(&absent, &IngestOptions::default()).harness,
            HarnessKind::Generic
        );
        assert_eq!(
            HudState::from_input(&absent, &IngestOptions::default()),
            ingest_bytes(b"{}", &IngestOptions::default()).unwrap()
        );

        // A style the harness really sent still says Claude Code.
        let present = HudInput {
            output_style: Some(Value::String("default".to_string())),
            ..HudInput::default()
        };
        assert_eq!(
            HudState::from_input(&present, &IngestOptions::default()).harness,
            HarnessKind::Claude
        );
    }

    /// The doc's claim: serializing a [`HudInput`] and parsing it back gives the
    /// same input, every field included. Set every field, since a field left
    /// `None` round-trips as `null` whether or not its wire name is right.
    #[test]
    fn every_typed_input_field_survives_the_json_round_trip() {
        let input = HudInput {
            product: Some("claude".to_string()),
            cwd: Some("/tmp/hudr".to_string()),
            dir: Some("/tmp".to_string()),
            branch: Some("main".to_string()),
            workspace: Some(RawWorkspace {
                current_dir: Some("/tmp/hudr".to_string()),
                project_dir: Some("/tmp".to_string()),
                git_worktree: Some("/tmp/worktree".to_string()),
            }),
            model: Some(RawModel::Name("model-name".to_string())),
            provider: Some("anthropic".to_string()),
            model_provider: Some("anthropic".to_string()),
            effort: Some(RawEffort::Level("high".to_string())),
            effort_level: Some("medium".to_string()),
            model_reasoning_effort: Some("low".to_string()),
            reasoning_effort: Some("xhigh".to_string()),
            context_window: Some(RawContextWindow::SizeOnly(1_000_000)),
            token_usage: Some(RawCodexTokenUsage {
                total_token_usage: Some(RawCodexUsageBucket {
                    input_tokens: Some(1),
                    cached_input_tokens: Some(2),
                    output_tokens: Some(3),
                    total_tokens: Some(23),
                }),
                last_token_usage: Some(RawCodexUsageBucket {
                    input_tokens: Some(4),
                    cached_input_tokens: Some(5),
                    output_tokens: Some(6),
                    total_tokens: Some(24),
                }),
                model_context_window: Some(200_000),
            }),
            tokens_in: Some(7),
            tokens_out: Some(8),
            ctx_used: Some(9),
            used_tokens: Some(10),
            auto_compact_enabled: Some(true),
            compaction_reserved: Some(11),
            auto_compact_at: Some(12),
            compaction: Some(RawCompaction {
                enabled: Some(true),
                reserved: Some(13),
                trigger_at: Some(14),
            }),
            quota: Some(BTreeMap::from([(
                "five-hour".to_string(),
                RawQuotaEntry {
                    remaining_fraction: Some(0.5),
                    reset_in_seconds: Some(15),
                    disabled: Some(false),
                },
            )])),
            rate_limits: Some(RawRateLimits {
                five_hour: Some(RawRateLimitBucket {
                    used_percentage: Some(16.5),
                    used_percent: Some(17.5),
                    remaining_fraction: Some(0.25),
                    reset_in_seconds: Some(18),
                    resets_at: Some(serde_json::json!(19)),
                }),
                seven_day: None,
                primary: Some(RawRateLimitBucket {
                    used_percentage: None,
                    used_percent: None,
                    remaining_fraction: None,
                    reset_in_seconds: None,
                    resets_at: Some(serde_json::json!(20)),
                }),
                secondary: None,
            }),
            subagents: Some(RawSubagents::List(vec![RawSubagent {
                status: Some("running".to_string()),
            }])),
            background_running: Some(22),
            task_count: Some(21),
            agent_state: Some("working".to_string()),
            cycle_mode: Some("plan".to_string()),
            sandbox: Some(RawSandbox::String("Write".to_string())),
            sandbox_policy: Some("strict".to_string()),
            vim: Some(RawVim {
                mode: Some("normal".to_string()),
            }),
            conversation_title: Some("title".to_string()),
            session: Some("session".to_string()),
            session_name: Some("name".to_string()),
            session_id: Some("id".to_string()),
            transcript_path: Some("/tmp/t.jsonl".to_string()),
            output_style: Some(serde_json::json!({ "name": "default" })),
            thread_id: Some("thread".to_string()),
            thread_name: Some("thread-name".to_string()),
            thread_title: Some("thread-title".to_string()),
            codex_version: Some("1.2.3".to_string()),
            cost: Some(RawCost {
                total_usd: Some(0.42),
                total_cost_usd: Some(0.43),
            }),
            ttft: Some(0.5),
            ttft_secs: Some(0.25),
            terminal_width: Some(120),
        };

        let json = serde_json::to_string(&input).unwrap();
        let back: HudInput = serde_json::from_str(&json).unwrap();

        assert_eq!(back, input);
    }

    #[test]
    fn every_shape_of_subagents_survives_the_json_round_trip() {
        let counts = |running, total| RawSubagents::Counts(RawSubagentCounts { running, total });
        for (subagents, json) in [
            (RawSubagents::List(Vec::new()), "[]"),
            (
                RawSubagents::List(vec![RawSubagent { status: None }]),
                r#"[{"status":null}]"#,
            ),
            (counts(Some(1), Some(2)), r#"{"running":1,"total":2}"#),
            (counts(Some(1), None), r#"{"running":1,"total":null}"#),
            (counts(None, None), r#"{"running":null,"total":null}"#),
        ] {
            let input = HudInput {
                subagents: Some(subagents),
                ..HudInput::default()
            };
            let sent = serde_json::to_string(&input).unwrap();
            assert!(sent.contains(&format!(r#""subagents":{json},"#)), "{sent}");
            assert_eq!(serde_json::from_str::<HudInput>(&sent).unwrap(), input);
        }
    }

    #[test]
    fn subagent_counts_draw_the_same_bytes_as_the_list_they_count() {
        let running_only = Config::default();
        let with_total =
            Config::parse_str("[segments.subagents]\nactive_only = false\n", None).unwrap();
        let draw = |subagents: &str, config: &Config| {
            let json = format!(r#"{{"model": "gem", "subagents": {subagents}}}"#);
            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            render_with(&state, config, ResolvedColorMode::TrueColor, Some(80))
        };
        for (list, counts, shown, shown_with_total) in [
            ("[]", r#"{"running": 0, "total": 0}"#, "🤖 0", "🤖 0/0"),
            (
                r#"[{"status": "running"}, {"status": "Running"}, {"status": "idle"}, {}]"#,
                r#"{"running": 2, "total": 4}"#,
                "🤖 2",
                "🤖 2/4",
            ),
        ] {
            for (config, shown) in [(&running_only, shown), (&with_total, shown_with_total)] {
                let bar = draw(counts, config);
                assert!(bar.contains(shown), "{bar}");
                assert_eq!(bar, draw(list, config));
            }
        }

        // An unknown total is left out, not made up, and contradicting counts
        // are drawn as sent.
        let bar = draw(r#"{"running": 3}"#, &with_total);
        assert!(bar.contains("🤖 3") && !bar.contains('/'), "{bar}");
        let bar = draw(r#"{"running": 3, "total": 2}"#, &with_total);
        assert!(bar.contains("🤖 3/2"), "{bar}");
        // Without `running` there is no segment, as without `subagents`.
        for config in [&running_only, &with_total] {
            assert_eq!(draw(r#"{"total": 2}"#, config), draw("null", config));
        }
    }

    #[test]
    fn a_json_only_alias_still_parses_and_means_the_typed_field() {
        // `effortLevel` is the only spelling serde accepts for `effort_level`.
        let (state, dropped) =
            ingest_bytes_reporting(br#"{"effortLevel": "high"}"#, &IngestOptions::default())
                .unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.effort.as_deref(), Some("high"));

        let input = HudInput {
            effort_level: Some("high".to_string()),
            ..HudInput::default()
        };
        assert_eq!(
            HudState::from_input(&input, &IngestOptions::default()),
            state
        );
    }
}
