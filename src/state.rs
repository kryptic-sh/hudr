//! Harness-independent statusline state ingestion and normalization.
//!
//! Accepts JSON payloads from Antigravity CLI (`agy`), Claude Code (`claude`),
//! `hrdr`, Codex CLI (`codex`), and generic harnesses, resolves Git metadata
//! directly from disk, and sanitizes every untrusted string.
//!
//! There are two ways in, and both derive the same [`HudState`] from the same
//! values:
//!
//! - [`ingest_bytes`], for a statusline fed harness JSON on stdin: it parses
//!   the payload into a [`HudInput`] and derives from that. Only this path can
//!   report the fields it had to drop ([`ingest_bytes_reporting`]).
//! - [`HudInput`] with [`HudState::from_input`], for a consumer that builds the
//!   input itself: fill the struct's fields — the JSON wire shape, `None` for
//!   an absent one — and pass it in, with no JSON anywhere.

mod parse;
mod quota;
mod usage;
mod wire;

use std::path::Path;
use std::time::{
    SystemTime,
    UNIX_EPOCH,
};

use crate::format::{
    sanitize_text,
    strip_effort_suffix,
};
use crate::git::{
    self,
    GitHead,
    GitInfo,
    GitOptions,
};

use parse::parse_payload;
use quota::extract_quotas;
use usage::{
    extract_compaction,
    extract_usage,
};

pub use wire::{
    HudInput,
    RawCodexTokenUsage,
    RawCodexUsageBucket,
    RawCompaction,
    RawContextWindow,
    RawCost,
    RawCurrentUsage,
    RawEffort,
    RawModel,
    RawQuotaEntry,
    RawRateLimitBucket,
    RawRateLimits,
    RawSandbox,
    RawSubagent,
    RawSubagentCounts,
    RawSubagents,
    RawVim,
    RawWorkspace,
};

/// Detected or forced LLM CLI harness.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    Antigravity,
    Claude,
    Hrdr,
    Codex,
    /// None of the others: the payload neither names one nor holds a field that
    /// tells.
    #[default]
    Generic,
}

/// Options controlling state ingestion and Git resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestOptions {
    /// `None` detects the harness from the payload.
    pub harness_override: Option<HarnessKind>,
    /// Take an effort such as `(high)` off the end of the model's name where
    /// the payload also reports one.
    pub strip_effort_suffix: bool,
    pub git: GitOptions,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            harness_override: None,
            strip_effort_suffix: true,
            git: GitOptions::default(),
        }
    }
}

/// Auto-compaction threshold published by harnesses such as `hrdr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionThreshold {
    /// `true` where the payload does not say.
    pub enabled: bool,
    /// Tokens in the context at which the harness compacts it.
    pub trigger_tokens: u64,
}

/// One quota or rate-limit bucket.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaStatus {
    /// Bucket name as sent by the harness (`five_hour`, `gemini-weekly`).
    pub bucket: String,
    /// Short display label (`5h`, `gem 7d`); `None` for a `quota` map bucket
    /// without a known short name, which is then shown by its `bucket` name.
    pub label: Option<&'static str>,
    /// What is left, from 0 to 1.
    pub remaining_fraction: f64,
    /// `None` where the payload gives no reset, or the window has not started.
    pub reset_in_seconds: Option<u64>,
}

/// How many sub-agents a session has.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SubagentCounts {
    pub running: usize,
    /// Every sub-agent, the running ones included. `None` where the payload
    /// counts only those.
    pub total: Option<usize>,
}

/// Normalized, sanitized state consumed by the segment and layout engine.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct HudState {
    pub harness: HarnessKind,
    /// Display text, like the two fields below: trimmed and sanitized, so not
    /// a path to look anything up with.
    pub cwd: Option<String>,
    pub project_dir: Option<String>,
    pub git_worktree: Option<String>,
    /// Read from disk for the payload's directory, else the branch the payload
    /// names.
    pub git: Option<GitInfo>,
    /// The harness's own total, like `tokens_out`; the context gauge reads
    /// `ctx_used_tokens`.
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// Tokens in the context, worked out from the percentage and the window
    /// where the payload has no count.
    pub ctx_used_tokens: Option<u64>,
    /// The window `used_pct` is measured against: for Claude Code, the
    /// auto-compact window its percentage implies; else the model's full
    /// context window.
    pub ctx_window_tokens: Option<u64>,
    /// The payload's own, else worked out from `ctx_used_tokens` and
    /// `ctx_window_tokens`; clamped to between 0 and 100 either way.
    pub used_pct: Option<f64>,
    pub compaction: Option<CompactionThreshold>,
    pub provider: Option<String>,
    /// The display name, else the id.
    pub model_name: Option<String>,
    pub effort: Option<String>,
    /// Every rate-limit window or `quota` map bucket the harness reports.
    pub quotas: Vec<QuotaStatus>,
    /// `None` when the payload does not say how many sub-agents are running; an
    /// empty list is a known zero.
    pub subagents: Option<SubagentCounts>,
    /// Background commands the harness reports as still running.
    pub background_running: u64,
    /// Zero also where the payload reports none.
    pub task_count: usize,
    /// What the `mode` segment shows where there is no `cycle_mode`.
    pub agent_state: Option<String>,
    pub cycle_mode: Option<String>,
    /// The sandbox's mode, or `sandbox` where the payload only says that it is
    /// on.
    pub sandbox: Option<String>,
    pub vim_mode: Option<String>,
    pub session_name: Option<String>,
    pub cost_usd: Option<f64>,
    /// Time to first token.
    pub ttft_secs: Option<f64>,
    /// In columns; `None` also where the payload reports zero.
    pub terminal_width: Option<u16>,
}

impl HudState {
    /// Derive a [`HudState`] from a typed [`HudInput`], with no JSON involved:
    /// exactly what [`ingest_bytes`] does after parsing a payload's bytes.
    ///
    /// Build a [`HudInput`] by hand and call this when the input is not harness
    /// JSON on stdin (a statusline fed by your own data, say); harness
    /// detection, the context gauge and used percentage, the compaction
    /// threshold, quotas, subagent counts, sandbox, the model and effort, and
    /// the terminal width are all derived here. An absolute rate-limit
    /// `resets_at` is measured against the current time. Claude Code's
    /// configured auto-compact window is not read, so the gauge's window is
    /// worked out from the input alone, as [`ingest_bytes`] does when it has no
    /// window to check it against.
    pub fn from_input(input: &HudInput, options: &IngestOptions) -> Self {
        derive_state(input, options, now_unix(), |_| None)
    }
}

/// Ingest a harness JSON payload from `bytes`.
///
/// A field whose value has the wrong type (a string where a number belongs,
/// say) is dropped with only the segments that read it; see
/// [`ingest_bytes_reporting`] to learn which. Text serde_json refuses to decode
/// (invalid UTF-8, or a lone UTF-16 surrogate escape: half of a pair) reads as
/// U+FFFD. Where another field is dropped, the last value of a repeated one
/// wins. A field that cannot be read and whose value nests past
/// [`serde_json::Value`]'s recursion limit is dropped whole, as is a field
/// whose type reads its whole value (`model`, say) when that value nests past
/// the limit. Blank `bytes` read as a payload with no field set.
///
/// # Errors
///
/// If `bytes` are malformed JSON or not a JSON object, or repeat a field while
/// no other field is dropped.
pub fn ingest_bytes(bytes: &[u8], options: &IngestOptions) -> Result<HudState, serde_json::Error> {
    ingest_bytes_reporting(bytes, options).map(|(state, _)| state)
}

/// [`ingest_bytes`], also returning the path of every payload field it dropped
/// for having the wrong type, its keys joined by `.` and stripped of terminal
/// controls (for example `rate_limits.five_hour.reset_in_seconds`).
///
/// # Errors
///
/// As [`ingest_bytes`].
pub fn ingest_bytes_reporting(
    bytes: &[u8],
    options: &IngestOptions,
) -> Result<(HudState, Vec<String>), serde_json::Error> {
    ingest_bytes_reporting_with_compact_window(bytes, options, |_| None)
}

/// [`ingest_bytes_reporting`] given the auto-compact window Claude Code is
/// configured with (see [`crate::claude::auto_compact_window`]), which is only
/// called for a Claude Code payload. The window is used when the payload's
/// percentage agrees with it within rounding and it fits the model's window;
/// otherwise the window is worked out from the payload as usual.
///
/// `compact_window` is given the project directory, or the current one without
/// it, exactly as the payload sent it: a path to look up, not text to print.
///
/// # Errors
///
/// As [`ingest_bytes`].
pub fn ingest_bytes_reporting_with_compact_window(
    bytes: &[u8],
    options: &IngestOptions,
    compact_window: impl FnOnce(Option<&Path>) -> Option<u64>,
) -> Result<(HudState, Vec<String>), serde_json::Error> {
    ingest_bytes_at(bytes, options, now_unix(), compact_window)
}

/// [`ingest_bytes_reporting_with_compact_window`] with the current Unix time
/// passed in, used to turn absolute rate-limit reset times into seconds
/// remaining.
fn ingest_bytes_at(
    bytes: &[u8],
    options: &IngestOptions,
    now_unix: Option<u64>,
    compact_window: impl FnOnce(Option<&Path>) -> Option<u64>,
) -> Result<(HudState, Vec<String>), serde_json::Error> {
    let (raw, dropped) = parse_payload(trim_ascii_bytes(bytes))?;
    let state = derive_state(&raw, options, now_unix, compact_window);
    Ok((state, dropped))
}

/// The derivation half of [`ingest_bytes`]: everything after the payload
/// parse, from a typed [`HudInput`] — [`HudState::from_input`] is this with the
/// current time and no configured auto-compact window.
///
/// `now_unix` turns absolute rate-limit reset times into seconds remaining, and
/// `compact_window` is the auto-compact window Claude Code is configured with
/// (see [`crate::claude::auto_compact_window`]), asked for only when the
/// payload is Claude Code's.
fn derive_state(
    raw: &HudInput,
    options: &IngestOptions,
    now_unix: Option<u64>,
    compact_window: impl FnOnce(Option<&Path>) -> Option<u64>,
) -> HudState {
    let harness = options
        .harness_override
        .unwrap_or_else(|| detect_harness(raw));

    let Directories {
        raw_cwd,
        cwd,
        raw_project_dir,
        project_dir,
        git_worktree,
    } = extract_directories(raw);
    let git = resolve_git(raw, options, raw_cwd, git_worktree.as_deref());

    // Claude Code reads project settings from the directory it was started
    // in, which it reports as the project directory; without one, the
    // session's current directory is the best guess.
    let settings_dir = raw_project_dir.or(raw_cwd).map(Path::new);
    let usage = extract_usage(raw, harness, || compact_window(settings_dir));
    // A compaction reserve is counted from the model's window.
    let compaction = extract_compaction(raw, usage.full_window);

    let provider = first_non_empty([
        raw.model_provider.as_deref(),
        raw.provider.as_deref(),
        raw.model.as_ref().and_then(RawModel::provider),
    ]);

    let (model_name, effort) = extract_model_and_effort(raw, options);

    let quotas = extract_quotas(raw, now_unix);
    let subagents = extract_subagents(raw);
    let background_running = raw.background_running.unwrap_or(0);
    let task_count = raw.task_count.unwrap_or(0);

    let agent_state = clean_opt(raw.agent_state.as_deref());
    let cycle_mode = clean_opt(raw.cycle_mode.as_deref());
    let sandbox = extract_sandbox(raw);
    let vim_mode = clean_opt(raw.vim.as_ref().and_then(|v| v.mode.as_deref()));
    let session_name = first_non_empty([
        raw.conversation_title.as_deref(),
        raw.session.as_deref(),
        raw.session_name.as_deref(),
        raw.thread_name.as_deref(),
        raw.thread_title.as_deref(),
    ]);
    let cost_usd = raw
        .cost
        .as_ref()
        .and_then(|c| c.total_usd.or(c.total_cost_usd))
        .filter(|v| v.is_finite() && *v >= 0.0);
    let ttft_secs = raw
        .ttft
        .or(raw.ttft_secs)
        .filter(|v| v.is_finite() && *v >= 0.0);
    let terminal_width = raw.terminal_width.filter(|&w| w > 0);

    HudState {
        harness,
        cwd,
        project_dir,
        git_worktree,
        git,
        tokens_in: usage.tokens_in,
        tokens_out: usage.tokens_out,
        ctx_used_tokens: usage.ctx_used_tokens,
        ctx_window_tokens: usage.ctx_window_tokens,
        used_pct: usage.used_pct,
        compaction,
        provider,
        model_name,
        effort,
        quotas,
        subagents,
        background_running,
        task_count,
        agent_state,
        cycle_mode,
        sandbox,
        vim_mode,
        session_name,
        cost_usd,
        ttft_secs,
        terminal_width,
    }
}

/// The payload's directories: `raw_*` as sent, the others cleaned for display.
struct Directories<'a> {
    raw_cwd: Option<&'a str>,
    cwd: Option<String>,
    raw_project_dir: Option<&'a str>,
    project_dir: Option<String>,
    git_worktree: Option<String>,
}

fn extract_directories(raw: &HudInput) -> Directories<'_> {
    let sent_project_dir = raw
        .workspace
        .as_ref()
        .and_then(|w| w.project_dir.as_deref());
    // The Git and settings lookups take the raw values: sanitizing can change
    // a path.
    let (raw_cwd, cwd) = first_non_empty_with_raw([
        raw.workspace
            .as_ref()
            .and_then(|w| w.current_dir.as_deref()),
        raw.cwd.as_deref(),
        raw.dir.as_deref(),
        sent_project_dir,
    ])
    .unzip();
    let (raw_project_dir, project_dir) = first_non_empty_with_raw([sent_project_dir]).unzip();
    let git_worktree = clean_opt(
        raw.workspace
            .as_ref()
            .and_then(|w| w.git_worktree.as_deref()),
    );

    Directories {
        raw_cwd,
        cwd,
        raw_project_dir,
        project_dir,
        git_worktree,
    }
}

/// What Git reports for `raw_cwd`, else the branch the payload names.
fn resolve_git(
    raw: &HudInput,
    options: &IngestOptions,
    raw_cwd: Option<&str>,
    git_worktree: Option<&str>,
) -> Option<GitInfo> {
    let mut git = raw_cwd.and_then(|dir| git::resolve(Path::new(dir), options.git));
    if git.is_none()
        && let Some(explicit) = clean_opt(raw.branch.as_deref())
    {
        git = Some(GitInfo {
            head: GitHead::Branch(explicit),
            worktree: git_worktree.map(str::to_string),
            state: None,
        });
    } else if let Some(ref mut info) = git
        && info.worktree.is_none()
    {
        info.worktree = git_worktree.map(str::to_string);
    }

    git
}

fn extract_model_and_effort(
    raw: &HudInput,
    options: &IngestOptions,
) -> (Option<String>, Option<String>) {
    let effort = first_non_empty([
        raw.model.as_ref().and_then(RawModel::effort),
        raw.effort.as_ref().and_then(RawEffort::level),
        raw.effort_level.as_deref(),
        raw.model_reasoning_effort.as_deref(),
        raw.reasoning_effort.as_deref(),
    ]);

    let model_name = raw
        .model
        .as_ref()
        .and_then(RawModel::clean_display_name)
        .and_then(|m| {
            let maybe_stripped = if options.strip_effort_suffix && effort.is_some() {
                strip_effort_suffix(&m)
            } else {
                m.as_str()
            };
            clean_opt(Some(maybe_stripped))
        });

    (model_name, effort)
}

fn detect_harness(raw: &HudInput) -> HarnessKind {
    if let Some(product) = raw.product.as_deref().map(str::trim) {
        if product.eq_ignore_ascii_case("antigravity") {
            return HarnessKind::Antigravity;
        }
        if product.eq_ignore_ascii_case("claude") {
            return HarnessKind::Claude;
        }
        if product.eq_ignore_ascii_case("hrdr") {
            return HarnessKind::Hrdr;
        }
        if product.eq_ignore_ascii_case("codex") {
            return HarnessKind::Codex;
        }
    }

    if raw.tokens_in.is_some()
        || raw.ctx_used.is_some()
        || raw.auto_compact_at.is_some()
        || raw.compaction_reserved.is_some()
        || raw.ttft.is_some()
        || raw.ttft_secs.is_some()
    {
        return HarnessKind::Hrdr;
    }

    if raw.model_reasoning_effort.is_some()
        || raw.token_usage.is_some()
        || raw.codex_version.is_some()
        || raw.thread_id.is_some()
    {
        return HarnessKind::Codex;
    }

    if raw.workspace.is_some()
        || raw.context_window.is_some()
        || raw.session_id.is_some()
        || raw.transcript_path.is_some()
        || raw.has_output_style()
        || raw.rate_limits.is_some()
        || raw.cost.as_ref().and_then(|c| c.total_cost_usd).is_some()
    {
        return HarnessKind::Claude;
    }

    HarnessKind::Generic
}

fn extract_subagents(raw: &HudInput) -> Option<SubagentCounts> {
    let list = match raw.subagents.as_ref()? {
        RawSubagents::List(list) => list,
        RawSubagents::Counts(counts) => {
            return Some(SubagentCounts {
                running: counts.running?,
                total: counts.total,
            });
        }
    };
    let running = list
        .iter()
        .filter(|s| {
            s.status
                .as_deref()
                .is_some_and(|st| st.eq_ignore_ascii_case("running"))
        })
        .count();
    Some(SubagentCounts {
        running,
        total: Some(list.len()),
    })
}

fn extract_sandbox(raw: &HudInput) -> Option<String> {
    let from_sandbox = raw.sandbox.as_ref().and_then(|sb| match sb {
        RawSandbox::String(s) => clean_opt(Some(s.as_str())),
        RawSandbox::Object { enabled, mode } => {
            if let Some(m) = clean_opt(mode.as_deref()) {
                return Some(m);
            }
            if *enabled == Some(true) {
                Some("sandbox".to_string())
            } else {
                None
            }
        }
    });
    from_sandbox.or_else(|| clean_opt(raw.sandbox_policy.as_deref()))
}

fn clean_opt(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let clean = sanitize_text(s);
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn first_non_empty<const N: usize>(candidates: [Option<&str>; N]) -> Option<String> {
    first_non_empty_with_raw(candidates).map(|(_, clean)| clean)
}

/// The first candidate that is not blank once cleaned: as sent, and cleaned
/// for display.
fn first_non_empty_with_raw<const N: usize>(
    candidates: [Option<&str>; N],
) -> Option<(&str, String)> {
    candidates
        .into_iter()
        .flatten()
        .find_map(|raw| clean_opt(Some(raw)).map(|clean| (raw, clean)))
}

/// The current Unix time in seconds, or `None` for a clock before the epoch.
fn now_unix() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn trim_ascii_bytes(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

impl RawModel {
    fn clean_display_name(&self) -> Option<String> {
        match self {
            Self::Name(s) => clean_opt(Some(s.as_str())),
            Self::Object {
                display_name, id, ..
            } => first_non_empty([display_name.as_deref(), id.as_deref()]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn ingests_antigravity_payload_strips_effort_and_lists_every_quota_bucket() {
        let json = br#"{
            "product": "antigravity",
            "cwd": "/home/user/hudr",
            "conversation_title": "Design hudr",
            "model": {
                "id": "Gemini 4 Argon   (Medium)",
                "display_name": "Gemini 4 Argon   (Medium)",
                "effort": "medium"
            },
            "workspace": {
                "current_dir": "/home/user/hudr",
                "project_dir": "/home/user/hudr"
            },
            "context_window": {
                "total_input_tokens": 88244,
                "total_output_tokens": 61074,
                "context_window_size": 1048576,
                "used_percentage": 14.24,
                "current_usage": {
                    "input_tokens": 63382,
                    "output_tokens": 346,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 20857
                }
            },
            "quota": {
                "3p-5h": { "remaining_fraction": 1, "reset_time": "1970-01-01T00:00:00Z", "reset_in_seconds": 0 },
                "3p-weekly": { "remaining_fraction": 0.5, "reset_in_seconds": 434621 },
                "custom-bucket": { "remaining_fraction": 0.3 },
                "gemini-5h": { "remaining_fraction": 0.8864109, "reset_in_seconds": 3230 },
                "gemini-weekly": { "remaining_fraction": 0.059248995, "reset_in_seconds": 428771 },
                "disabled-bucket": { "remaining_fraction": 0.01, "disabled": true }
            },
            "subagents": [
                { "name": "rev", "role": "Reviewer", "status": "running" },
                { "name": "res", "role": "Researcher", "status": "completed" }
            ],
            "task_count": 2,
            "agent_state": "working",
            "cycle_mode": "plan",
            "sandbox": { "enabled": true },
            "terminal_width": 111,
            "cost": { "total_usd": 0.4213 }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Antigravity);
        assert_eq!(state.model_name.as_deref(), Some("Gemini 4 Argon"));
        assert_eq!(state.effort.as_deref(), Some("medium"));
        assert_eq!(state.tokens_in, Some(88_244));
        assert_eq!(state.tokens_out, Some(61_074));
        assert_eq!(state.ctx_used_tokens, Some(63_382 + 20_857));
        assert_eq!(state.ctx_window_tokens, Some(1_048_576));
        assert_eq!(state.used_pct, Some(14.24));
        assert_eq!(
            state.subagents,
            Some(SubagentCounts {
                running: 1,
                total: Some(2),
            })
        );
        assert_eq!(state.task_count, 2);
        assert_eq!(state.cycle_mode.as_deref(), Some("plan"));
        assert_eq!(state.sandbox.as_deref(), Some("sandbox"));
        assert_eq!(state.terminal_width, Some(111));
        assert_eq!(state.cost_usd, Some(0.4213));

        // Every enabled bucket, known ones labelled in display order, then the
        // rest by name; a window that has not started has no reset.
        let shown: Vec<_> = state
            .quotas
            .iter()
            .map(|q| (q.bucket.as_str(), q.label, q.reset_in_seconds))
            .collect();
        assert_eq!(
            shown,
            [
                ("gemini-5h", Some("gem 5h"), Some(3_230)),
                ("gemini-weekly", Some("gem 7d"), Some(428_771)),
                ("3p-5h", Some("3p 5h"), None),
                ("3p-weekly", Some("3p 7d"), Some(434_621)),
                ("custom-bucket", None, None),
            ]
        );
        assert!((state.quotas[1].remaining_fraction - 0.059_248_995).abs() < 1e-9);
    }

    #[test]
    fn ingests_claude_payload_without_effort_and_zero_ctx() {
        let json = br#"{
            "session_id": "abc-123",
            "workspace": { "current_dir": "/" },
            "model": { "id": "claude-sonnet", "display_name": "Sonnet 4" },
            "context_window": {
                "context_window_size": 200000,
                "current_usage": { "input_tokens": 0, "cache_read_input_tokens": 0 }
            },
            "rate_limits": { "five_hour": { "used_percentage": 15.0 } }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Claude);
        assert_eq!(state.cwd.as_deref(), Some("/"));
        assert_eq!(state.effort, None);
        assert_eq!(state.ctx_used_tokens, Some(0));
        assert_eq!(state.ctx_window_tokens, Some(200_000));
        let [q] = state.quotas.as_slice() else {
            panic!("expected one rate-limit window, got {:?}", state.quotas);
        };
        assert_eq!(q.bucket, "five_hour");
        assert_eq!(q.label, Some("5h"));
        assert!((q.remaining_fraction - 0.85).abs() < 1e-9);
    }

    #[test]
    fn the_configured_window_is_looked_up_for_the_project_directory() {
        let settings_dir = |json: &str| {
            let mut seen = None;
            ingest_bytes_at(json.as_bytes(), &IngestOptions::default(), None, |dir| {
                seen = Some(dir.map(Path::to_path_buf));
                None
            })
            .unwrap();
            seen.expect("asked for Claude Code's window")
        };
        let usage = r#""context_window": {
            "context_window_size": 1000000,
            "used_percentage": 50,
            "current_usage": { "input_tokens": 250000 }
        }"#;
        assert_eq!(
            settings_dir(&format!(
                r#"{{"session_id": "s", "cwd": "/repo/sub",
                    "workspace": {{ "current_dir": "/repo/sub", "project_dir": "/repo" }},
                    {usage}}}"#
            )),
            Some(PathBuf::from("/repo"))
        );
        // Without a project directory, the session's current directory.
        assert_eq!(
            settings_dir(&format!(
                r#"{{"session_id": "s", "cwd": "/repo/sub", {usage}}}"#
            )),
            Some(PathBuf::from("/repo/sub"))
        );
        assert_eq!(
            settings_dir(&format!(r#"{{"session_id": "s", {usage}}}"#)),
            None
        );
    }

    #[test]
    fn ingests_claude_payload_with_object_effort() {
        // Shape sent by Claude Code 2.1.337: `effort` is an object, alongside
        // fields hudr does not read and null usage fields.
        let json = br#"{
            "session_id": "abc-123",
            "transcript_path": "/tmp/hudr/abc-123.jsonl",
            "cwd": "/",
            "scratchpad_dir": "/tmp/hudr/scratchpad",
            "effort": { "level": "high" },
            "model": { "id": "claude-opus-5-5", "display_name": "Opus 5.5" },
            "workspace": {
                "current_dir": "/",
                "project_dir": "/",
                "added_dirs": [],
                "repo": { "host": "github.com", "owner": "o", "name": "r" }
            },
            "version": "2.1.337",
            "output_style": { "name": "default" },
            "cost": { "total_cost_usd": 0, "total_duration_ms": 1636 },
            "context_window": {
                "total_input_tokens": 0,
                "total_output_tokens": 0,
                "context_window_size": 1000000,
                "current_usage": null,
                "used_percentage": null,
                "remaining_percentage": null
            },
            "exceeds_200k_tokens": false,
            "fast_mode": false,
            "thinking": { "enabled": true },
            "rate_limits": { "seven_day": { "used_percentage": 0, "resets_at": 1797030000 } }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Claude);
        assert_eq!(state.effort.as_deref(), Some("high"));
        assert_eq!(state.model_name.as_deref(), Some("Opus 5.5"));
        assert_eq!(state.ctx_window_tokens, Some(1_000_000));
    }

    #[test]
    fn ingests_each_stdin_effort_spelling() {
        for (key, harness) in [
            ("effortLevel", HarnessKind::Claude),
            ("model_reasoning_effort", HarnessKind::Codex),
            ("reasoning_effort", HarnessKind::Claude),
        ] {
            let json = format!(r#"{{"session_id": "s-1", "{key}": "high"}}"#);
            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            assert_eq!(state.harness, harness, "key = {key}");
            assert_eq!(state.effort.as_deref(), Some("high"), "key = {key}");
        }
    }

    #[test]
    fn ingests_hrdr_flat_status_inputs_and_compaction_threshold() {
        let json = br#"{
            "product": "hrdr",
            "dir": "/home/me/proj",
            "branch": "main",
            "tokens_in": 1200,
            "tokens_out": 90,
            "ctx_used": 900,
            "context_window": 1000,
            "auto_compact_enabled": true,
            "compaction_reserved": 150,
            "provider": "zen",
            "model": "qwen3",
            "session": "my-session",
            "sandbox": "Write",
            "effort": "high",
            "ttft": 1.5
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Hrdr);
        assert_eq!(state.provider.as_deref(), Some("zen"));
        assert_eq!(state.model_name.as_deref(), Some("qwen3"));
        assert_eq!(state.tokens_in, Some(1200));
        assert_eq!(state.tokens_out, Some(90));
        assert_eq!(state.ctx_used_tokens, Some(900));
        assert_eq!(state.ctx_window_tokens, Some(1000));
        assert_eq!(
            state.compaction,
            Some(CompactionThreshold {
                enabled: true,
                trigger_tokens: 850,
            })
        );
        assert_eq!(state.session_name.as_deref(), Some("my-session"));
        assert_eq!(state.sandbox.as_deref(), Some("Write"));
        assert_eq!(state.effort.as_deref(), Some("high"));
        assert_eq!(state.ttft_secs, Some(1.5));
    }

    #[test]
    fn ingests_codex_payload_without_effort() {
        let json = br#"{
            "thread_id": "t-1",
            "cwd": "/home/me/repo",
            "model": "gpt-5.6-sol",
            "sandbox_policy": "workspace-write",
            "token_usage": {
                "total_token_usage": { "input_tokens": 5000, "output_tokens": 800 },
                "last_token_usage": { "input_tokens": 3000, "cached_input_tokens": 1000 },
                "model_context_window": 272000
            }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Codex);
        assert_eq!(state.effort, None);
        assert_eq!(state.sandbox.as_deref(), Some("workspace-write"));
        assert_eq!(state.tokens_in, Some(5000));
        assert_eq!(state.tokens_out, Some(800));
        assert_eq!(state.ctx_used_tokens, Some(3000));
        assert_eq!(state.ctx_window_tokens, Some(272_000));
    }

    #[test]
    fn blank_display_name_falls_back_to_model_id() {
        let json = br#"{
            "model": { "id": "claude-sonnet-4", "display_name": "   \u001b\u0007\u202e  " }
        }"#;
        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.harness, HarnessKind::Generic);
        assert_eq!(state.model_name.as_deref(), Some("claude-sonnet-4"));
        assert_eq!(state.effort, None);
    }

    #[test]
    fn a_typed_input_derives_the_same_state_as_the_equivalent_json() {
        let json = br#"{
            "product": "antigravity",
            "branch": "feature/typed",
            "workspace": {
                "current_dir": "/nonexistent/hudr-test",
                "project_dir": "/nonexistent/hudr-test",
                "git_worktree": "/nonexistent/hudr-test"
            },
            "model": {
                "id": "Gemini 4 Argon (Medium)",
                "display_name": "Gemini 4 Argon (Medium)",
                "effort": "medium",
                "provider": "google"
            },
            "conversation_title": "Typed input",
            "context_window": {
                "total_input_tokens": 88244,
                "total_output_tokens": 61074,
                "context_window_size": 1048576,
                "used_percentage": 14.24,
                "current_usage": {
                    "input_tokens": 63382,
                    "cache_creation_input_tokens": 7,
                    "cache_read_input_tokens": 20857
                }
            },
            "compaction": { "enabled": false, "trigger_at": 900000 },
            "quota": {
                "gemini-5h": { "remaining_fraction": 0.75, "reset_in_seconds": 3230 },
                "disabled-one": { "remaining_fraction": 0.5, "disabled": true }
            },
            "subagents": [ { "status": "running" }, { "status": "completed" } ],
            "background_running": 4,
            "task_count": 3,
            "agent_state": "working",
            "cycle_mode": "plan",
            "sandbox": { "enabled": true },
            "vim": { "mode": "normal" },
            "cost": { "total_usd": 0.42 },
            "ttft": 0.8,
            "ttft_secs": 1.5,
            "terminal_width": 100
        }"#;
        let input = HudInput {
            product: Some("antigravity".to_string()),
            branch: Some("feature/typed".to_string()),
            workspace: Some(RawWorkspace {
                current_dir: Some("/nonexistent/hudr-test".to_string()),
                project_dir: Some("/nonexistent/hudr-test".to_string()),
                git_worktree: Some("/nonexistent/hudr-test".to_string()),
            }),
            model: Some(RawModel::Object {
                id: Some("Gemini 4 Argon (Medium)".to_string()),
                display_name: Some("Gemini 4 Argon (Medium)".to_string()),
                effort: Some(RawEffort::Level("medium".to_string())),
                provider: Some("google".to_string()),
            }),
            conversation_title: Some("Typed input".to_string()),
            context_window: Some(RawContextWindow::Object {
                total_input_tokens: Some(88_244),
                total_output_tokens: Some(61_074),
                context_window_size: Some(1_048_576),
                used_percentage: Some(14.24),
                current_usage: Some(RawCurrentUsage {
                    input_tokens: Some(63_382),
                    cache_creation_input_tokens: Some(7),
                    cache_read_input_tokens: Some(20_857),
                }),
            }),
            compaction: Some(RawCompaction {
                enabled: Some(false),
                reserved: None,
                trigger_at: Some(900_000),
            }),
            quota: Some(BTreeMap::from([
                (
                    "gemini-5h".to_string(),
                    RawQuotaEntry {
                        remaining_fraction: Some(0.75),
                        reset_in_seconds: Some(3_230),
                        disabled: None,
                    },
                ),
                (
                    "disabled-one".to_string(),
                    RawQuotaEntry {
                        remaining_fraction: Some(0.5),
                        reset_in_seconds: None,
                        disabled: Some(true),
                    },
                ),
            ])),
            subagents: Some(RawSubagents::List(vec![
                RawSubagent {
                    status: Some("running".to_string()),
                },
                RawSubagent {
                    status: Some("completed".to_string()),
                },
            ])),
            background_running: Some(4),
            task_count: Some(3),
            agent_state: Some("working".to_string()),
            cycle_mode: Some("plan".to_string()),
            sandbox: Some(RawSandbox::Object {
                enabled: Some(true),
                mode: None,
            }),
            vim: Some(RawVim {
                mode: Some("normal".to_string()),
            }),
            cost: Some(RawCost {
                total_usd: Some(0.42),
                total_cost_usd: None,
            }),
            ttft: Some(0.8),
            ttft_secs: Some(1.5),
            terminal_width: Some(100),
            ..HudInput::default()
        };

        let from_json = ingest_bytes(json, &IngestOptions::default()).unwrap();
        let from_struct = HudState::from_input(&input, &IngestOptions::default());
        assert_eq!(from_struct, from_json);

        // Both sides are derived, not two empty states that compare equal.
        assert_eq!(from_struct.harness, HarnessKind::Antigravity);
        assert_eq!(from_struct.model_name.as_deref(), Some("Gemini 4 Argon"));
        assert_eq!(from_struct.effort.as_deref(), Some("medium"));
        assert_eq!(from_struct.provider.as_deref(), Some("google"));
        assert_eq!(from_struct.ctx_used_tokens, Some(63_382 + 7 + 20_857));
        assert_eq!(from_struct.ctx_window_tokens, Some(1_048_576));
        assert_eq!(from_struct.used_pct, Some(14.24));
        assert_eq!(
            from_struct.compaction,
            Some(CompactionThreshold {
                enabled: false,
                trigger_tokens: 900_000,
            })
        );
        assert_eq!(from_struct.quotas.len(), 1);
        assert_eq!(
            from_struct.subagents,
            Some(SubagentCounts {
                running: 1,
                total: Some(2),
            })
        );
        assert_eq!(from_struct.background_running, 4);
        assert_eq!(from_struct.task_count, 3);
        assert_eq!(from_struct.sandbox.as_deref(), Some("sandbox"));
        assert_eq!(from_struct.vim_mode.as_deref(), Some("normal"));
        assert_eq!(from_struct.cost_usd, Some(0.42));
        assert_eq!(from_struct.ttft_secs, Some(0.8));
        assert_eq!(from_struct.terminal_width, Some(100));
        assert_eq!(
            from_struct.git,
            Some(GitInfo {
                head: GitHead::Branch("feature/typed".to_string()),
                worktree: Some("/nonexistent/hudr-test".to_string()),
                state: None,
            })
        );

        // Serializing emits every field, an unset one as `null`, which parses
        // back to the same input.
        let json_shape = serde_json::to_string(&input).unwrap();
        let round_tripped: HudInput = serde_json::from_str(&json_shape).unwrap();
        assert_eq!(round_tripped, input);
        assert_eq!(
            HudState::from_input(&round_tripped, &IngestOptions::default()),
            from_struct
        );
    }

    #[test]
    fn a_reported_empty_subagent_list_is_a_known_zero() {
        let empty = ingest_bytes(br#"{"subagents": []}"#, &IngestOptions::default()).unwrap();
        let zero = Some(SubagentCounts {
            running: 0,
            total: Some(0),
        });
        assert_eq!(empty.subagents, zero);

        let absent = ingest_bytes(b"{}", &IngestOptions::default()).unwrap();
        assert_eq!(absent.subagents, None);
        assert_eq!(absent.background_running, 0);

        // The typed path marks the count the same way.
        let input = HudInput {
            subagents: Some(RawSubagents::List(Vec::new())),
            background_running: Some(3),
            ..HudInput::default()
        };
        let from_input = HudState::from_input(&input, &IngestOptions::default());
        assert_eq!(from_input.subagents, zero);
        assert_eq!(from_input.background_running, 3);
    }

    #[test]
    fn a_default_typed_input_matches_an_empty_json_payload() {
        assert_eq!(
            HudState::from_input(&HudInput::default(), &IngestOptions::default()),
            ingest_bytes(b"{}", &IngestOptions::default()).unwrap()
        );
    }

    /// A repository on `main`, in a directory of `parent` whose name holds a
    /// character that [`sanitize_text`] strips.
    fn repository_with_a_stripped_character(parent: &Path) -> PathBuf {
        let repo = parent.join("re\u{202e}po");
        let gitdir = repo.join(".git");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        repo
    }

    #[test]
    fn a_repository_whose_path_holds_a_stripped_character_shows_its_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = repository_with_a_stripped_character(tmp.path());
        let json = serde_json::json!({ "workspace": { "current_dir": repo } }).to_string();

        let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
        let head = state.git.map(|info| info.head);
        assert_eq!(head, Some(GitHead::Branch("main".to_string())));
    }

    #[test]
    fn a_blank_current_dir_falls_through_to_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = repository_with_a_stripped_character(tmp.path());
        // Blank as sent, and blank once sanitized.
        for blank in ["", "  ", "\u{202e}"] {
            let json = serde_json::json!({
                "cwd": repo,
                "workspace": { "current_dir": blank }
            })
            .to_string();

            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            assert_eq!(dir_name(state.cwd.as_deref()), Some("repo"), "{blank:?}");
            let head = state.git.map(|info| info.head);
            assert_eq!(head, Some(GitHead::Branch("main".to_string())), "{blank:?}");
        }
    }

    fn dir_name(path: Option<&str>) -> Option<&str> {
        Path::new(path?).file_name()?.to_str()
    }

    #[test]
    fn the_directory_fields_are_trimmed_and_sanitized() {
        let json = br#"{
            "workspace": {
                "current_dir": " /nonexistent/\u202ecwd\u0000 ",
                "project_dir": " /nonexistent/\u001bproject ",
                "git_worktree": " /nonexistent/\u009bworktree "
            }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.cwd.as_deref(), Some("/nonexistent/cwd"));
        assert_eq!(state.project_dir.as_deref(), Some("/nonexistent/project"));
        assert_eq!(state.git_worktree.as_deref(), Some("/nonexistent/worktree"));
    }

    #[test]
    fn sanitizes_untrusted_strings_in_payload() {
        let json = br#"{
            "product": "antigravity",
            "cwd": "/tmp/dir\u009b31m",
            "conversation_title": "hi\u001b]52;c;evil\u0007\u202espoof",
            "model": { "display_name": "Gemini\u001b[31m" }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert!(!state.cwd.unwrap().contains('\u{009b}'));
        let title = state.session_name.unwrap();
        assert!(!title.contains('\x1b'));
        assert!(!title.contains('\u{202e}'));
        assert!(!state.model_name.unwrap().contains('\x1b'));
    }
}
