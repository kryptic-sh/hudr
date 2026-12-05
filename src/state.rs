//! Harness-independent statusline state ingestion and normalization.
//!
//! Accepts JSON payloads from Antigravity CLI (`agy`), Claude Code (`claude`),
//! `hrdr`, Codex CLI (`codex`), and generic harnesses, applies optional
//! settings-file effort fallbacks, resolves Git metadata directly from disk,
//! and sanitizes every untrusted string.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;

use crate::format::{clamp_percent, sanitize_text, strip_effort_suffix};
use crate::git::{self, GitHead, GitInfo, GitOptions};
use crate::paths;

const MAX_SETTINGS_FILE_BYTES: u64 = 256 * 1024;

/// Detected or forced LLM CLI harness.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    Antigravity,
    Claude,
    Hrdr,
    Codex,
    #[default]
    Generic,
}

/// Options controlling state ingestion, fallback lookups, and Git resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestOptions {
    pub harness_override: Option<HarnessKind>,
    pub strip_effort_suffix: bool,
    pub claude_settings_fallback: bool,
    pub codex_config_fallback: bool,
    pub git: GitOptions,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            harness_override: None,
            strip_effort_suffix: true,
            claude_settings_fallback: true,
            codex_config_fallback: true,
            git: GitOptions::default(),
        }
    }
}

/// Auto-compaction threshold published by harnesses such as `hrdr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionThreshold {
    pub enabled: bool,
    pub trigger_tokens: u64,
}

/// Unified quota / rate-limit status for the most constrained active bucket.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaStatus {
    pub bucket: String,
    pub remaining_fraction: f64,
    pub reset_in_seconds: Option<u64>,
}

/// Normalized, sanitized state consumed by the segment and layout engine.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct HudState {
    pub harness: HarnessKind,
    pub cwd: Option<String>,
    pub project_dir: Option<String>,
    pub git_worktree: Option<String>,
    pub branch: Option<GitInfo>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub ctx_used: Option<u64>,
    pub ctx_window: Option<u64>,
    pub used_pct: Option<f64>,
    pub compaction: Option<CompactionThreshold>,
    pub provider: Option<String>,
    pub model_name: Option<String>,
    pub effort: Option<String>,
    pub quota: Option<QuotaStatus>,
    pub subagents_running: usize,
    pub subagents_total: usize,
    pub task_count: usize,
    pub agent_state: Option<String>,
    pub cycle_mode: Option<String>,
    pub sandbox: Option<String>,
    pub vim_mode: Option<String>,
    pub session_name: Option<String>,
    pub cost_usd: Option<f64>,
    pub ttft_secs: Option<f64>,
    pub terminal_width: Option<u16>,
}

/// Ingest a harness JSON payload from `bytes` using default system paths for
/// optional Claude/Codex effort fallbacks.
pub fn ingest_bytes(bytes: &[u8], options: &IngestOptions) -> Result<HudState, serde_json::Error> {
    let claude_path = if options.claude_settings_fallback {
        paths::claude_settings_path()
    } else {
        None
    };
    let codex_path = if options.codex_config_fallback {
        paths::codex_config_path(None)
    } else {
        None
    };
    ingest_bytes_with(
        bytes,
        options,
        claude_path.as_deref(),
        codex_path.as_deref(),
    )
}

/// Pure testable ingestion entry point with explicit fallback file paths.
pub fn ingest_bytes_with(
    bytes: &[u8],
    options: &IngestOptions,
    claude_settings_path: Option<&Path>,
    codex_config_path: Option<&Path>,
) -> Result<HudState, serde_json::Error> {
    let trimmed = trim_ascii_bytes(bytes);
    let raw: RawPayload = if trimmed.is_empty() {
        RawPayload::default()
    } else {
        serde_json::from_slice(trimmed)?
    };

    let harness = options
        .harness_override
        .unwrap_or_else(|| detect_harness(&raw));

    let cwd = first_non_empty([
        raw.workspace
            .as_ref()
            .and_then(|w| w.current_dir.as_deref()),
        raw.cwd.as_deref(),
        raw.dir.as_deref(),
        raw.workspace
            .as_ref()
            .and_then(|w| w.project_dir.as_deref()),
    ]);
    let project_dir = clean_opt(
        raw.workspace
            .as_ref()
            .and_then(|w| w.project_dir.as_deref()),
    );
    let git_worktree = clean_opt(
        raw.workspace
            .as_ref()
            .and_then(|w| w.git_worktree.as_deref()),
    );

    let mut branch = cwd
        .as_deref()
        .and_then(|dir| git::resolve(Path::new(dir), options.git));
    if branch.is_none()
        && let Some(explicit) = clean_opt(raw.branch.as_deref())
    {
        branch = Some(GitInfo {
            head: GitHead::Branch(explicit),
            worktree: git_worktree.clone(),
            state: None,
        });
    } else if let Some(ref mut info) = branch
        && info.worktree.is_none()
    {
        info.worktree = git_worktree.clone();
    }

    let usage = extract_usage(&raw);
    let compaction = extract_compaction(&raw, usage.ctx_window);

    let provider = first_non_empty([
        raw.model_provider.as_deref(),
        raw.provider.as_deref(),
        raw.model.as_ref().and_then(RawModel::provider),
    ]);

    let mut effort = first_non_empty([
        raw.model.as_ref().and_then(RawModel::effort),
        raw.effort.as_ref().and_then(RawEffort::level),
        raw.effort_level.as_deref(),
        raw.model_reasoning_effort.as_deref(),
        raw.reasoning_effort.as_deref(),
    ]);

    if effort.is_none() {
        match harness {
            HarnessKind::Claude if options.claude_settings_fallback => {
                effort = claude_settings_path.and_then(read_claude_effort_level);
            }
            HarnessKind::Codex if options.codex_config_fallback => {
                effort = codex_config_path.and_then(read_codex_reasoning_effort);
            }
            _ => {}
        }
    }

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

    let quota = extract_quota(&raw);
    let (subagents_running, subagents_total) = extract_subagents(&raw);
    let task_count = raw.task_count.unwrap_or(0);

    let agent_state = clean_opt(raw.agent_state.as_deref());
    let cycle_mode = clean_opt(raw.cycle_mode.as_deref());
    let sandbox = extract_sandbox(&raw);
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

    Ok(HudState {
        harness,
        cwd,
        project_dir,
        git_worktree,
        branch,
        tokens_in: usage.tokens_in,
        tokens_out: usage.tokens_out,
        ctx_used: usage.ctx_used,
        ctx_window: usage.ctx_window,
        used_pct: usage.used_pct,
        compaction,
        provider,
        model_name,
        effort,
        quota,
        subagents_running,
        subagents_total,
        task_count,
        agent_state,
        cycle_mode,
        sandbox,
        vim_mode,
        session_name,
        cost_usd,
        ttft_secs,
        terminal_width,
    })
}

fn detect_harness(raw: &RawPayload) -> HarnessKind {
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
        || raw.output_style.is_some()
        || raw.rate_limits.is_some()
        || raw.cost.as_ref().and_then(|c| c.total_cost_usd).is_some()
    {
        return HarnessKind::Claude;
    }

    HarnessKind::Generic
}

struct ExtractedUsage {
    tokens_in: Option<u64>,
    tokens_out: Option<u64>,
    ctx_used: Option<u64>,
    ctx_window: Option<u64>,
    used_pct: Option<f64>,
}

fn extract_usage(raw: &RawPayload) -> ExtractedUsage {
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

    let ctx_window = cw
        .and_then(RawContextWindow::window_size)
        .or_else(|| tu.and_then(|t| t.model_context_window))
        .filter(|&w| w > 0);

    let explicit_pct = cw
        .and_then(RawContextWindow::used_percentage)
        .filter(|p| p.is_finite())
        .map(clamp_percent);

    let current_usage_sum = cw.and_then(RawContextWindow::current_usage_sum);
    let last_codex_sum = tu.and_then(|t| t.last_token_usage.as_ref()).map(|u| {
        u.input_tokens
            .unwrap_or(0)
            .saturating_add(u.cached_input_tokens.unwrap_or(0))
    });

    let ctx_used = current_usage_sum
        .or(raw.ctx_used)
        .or(raw.used_tokens)
        .or(last_codex_sum)
        .or_else(|| match (explicit_pct, ctx_window) {
            (Some(pct), Some(w)) => Some(((pct / 100.0) * w as f64).round() as u64),
            _ => None,
        });

    let used_pct = explicit_pct.or_else(|| match (ctx_used, ctx_window) {
        (Some(used), Some(w)) if w > 0 => Some(clamp_percent((used as f64 / w as f64) * 100.0)),
        _ => None,
    });

    ExtractedUsage {
        tokens_in,
        tokens_out,
        ctx_used,
        ctx_window,
        used_pct,
    }
}

fn extract_compaction(raw: &RawPayload, ctx_window: Option<u64>) -> Option<CompactionThreshold> {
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

    let trigger_tokens = trigger_at.or_else(|| match (ctx_window, reserved) {
        (Some(w), Some(r)) => Some(w.saturating_sub(r)),
        _ => None,
    })?;

    Some(CompactionThreshold {
        enabled: enabled.unwrap_or(true),
        trigger_tokens,
    })
}

fn extract_quota(raw: &RawPayload) -> Option<QuotaStatus> {
    if let Some(ref map) = raw.quota {
        let mut tightest: Option<QuotaStatus> = None;
        for (bucket, entry) in map {
            if entry.disabled.unwrap_or(false) {
                continue;
            }
            let Some(frac) = entry.remaining_fraction.filter(|f| f.is_finite()) else {
                continue;
            };
            let clamped = frac.clamp(0.0, 1.0);
            let replace = match &tightest {
                None => true,
                Some(cur) => clamped < cur.remaining_fraction,
            };
            if replace {
                tightest = Some(QuotaStatus {
                    bucket: sanitize_text(bucket).into_owned(),
                    remaining_fraction: clamped,
                    reset_in_seconds: entry.reset_in_seconds,
                });
            }
        }
        if tightest.is_some() {
            return tightest;
        }
    }

    let limits = raw.rate_limits.as_ref()?;
    let candidates = [
        ("five_hour", limits.five_hour.as_ref()),
        ("seven_day", limits.seven_day.as_ref()),
        ("primary", limits.primary.as_ref()),
        ("secondary", limits.secondary.as_ref()),
    ];
    let mut tightest: Option<QuotaStatus> = None;
    for (name, bucket) in candidates {
        let Some(b) = bucket else {
            continue;
        };
        let remaining_frac = b
            .remaining_fraction
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(0.0, 1.0))
            .or_else(|| {
                b.used_percentage
                    .or(b.used_percent)
                    .filter(|p| p.is_finite())
                    .map(|p| (1.0 - clamp_percent(p) / 100.0).clamp(0.0, 1.0))
            });
        let Some(frac) = remaining_frac else {
            continue;
        };
        let replace = match &tightest {
            None => true,
            Some(cur) => frac < cur.remaining_fraction,
        };
        if replace {
            tightest = Some(QuotaStatus {
                bucket: name.to_string(),
                remaining_fraction: frac,
                reset_in_seconds: b.reset_in_seconds,
            });
        }
    }
    tightest
}

fn extract_subagents(raw: &RawPayload) -> (usize, usize) {
    let Some(ref list) = raw.subagents else {
        return (0, 0);
    };
    let total = list.len();
    let running = list
        .iter()
        .filter(|s| {
            s.status
                .as_deref()
                .is_some_and(|st| st.eq_ignore_ascii_case("running"))
        })
        .count();
    (running, total)
}

fn extract_sandbox(raw: &RawPayload) -> Option<String> {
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

fn read_claude_effort_level(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_SETTINGS_FILE_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    let settings: ClaudeSettings = serde_json::from_slice(&buf).ok()?;
    clean_opt(settings.effort_level.as_deref())
}

fn read_codex_reasoning_effort(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_SETTINGS_FILE_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    let text = std::str::from_utf8(&buf).ok()?;
    // Top-level keys appear before the first `[table]` header in TOML.
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        if k.trim() != "model_reasoning_effort" {
            continue;
        }
        let val = v.split('#').next().unwrap_or("").trim();
        let unquoted = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(val);
        return clean_opt(Some(unquoted));
    }
    None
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
    candidates.into_iter().find_map(clean_opt)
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

// ── Wire deserialization structs ─────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct ClaudeSettings {
    #[serde(rename = "effortLevel")]
    effort_level: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawPayload {
    product: Option<String>,
    cwd: Option<String>,
    dir: Option<String>,
    branch: Option<String>,
    workspace: Option<RawWorkspace>,
    model: Option<RawModel>,
    provider: Option<String>,
    model_provider: Option<String>,
    effort: Option<RawEffort>,
    #[serde(rename = "effortLevel")]
    effort_level: Option<String>,
    model_reasoning_effort: Option<String>,
    reasoning_effort: Option<String>,
    context_window: Option<RawContextWindow>,
    token_usage: Option<RawCodexTokenUsage>,
    tokens_in: Option<u64>,
    tokens_out: Option<u64>,
    ctx_used: Option<u64>,
    used_tokens: Option<u64>,
    auto_compact_enabled: Option<bool>,
    compaction_reserved: Option<u64>,
    auto_compact_at: Option<u64>,
    compaction: Option<RawCompaction>,
    quota: Option<BTreeMap<String, RawQuotaEntry>>,
    rate_limits: Option<RawRateLimits>,
    subagents: Option<Vec<RawSubagent>>,
    task_count: Option<usize>,
    agent_state: Option<String>,
    cycle_mode: Option<String>,
    sandbox: Option<RawSandbox>,
    sandbox_policy: Option<String>,
    vim: Option<RawVim>,
    conversation_title: Option<String>,
    session: Option<String>,
    session_name: Option<String>,
    session_id: Option<String>,
    transcript_path: Option<String>,
    output_style: Option<serde_json::Value>,
    thread_id: Option<String>,
    thread_name: Option<String>,
    thread_title: Option<String>,
    codex_version: Option<String>,
    cost: Option<RawCost>,
    ttft: Option<f64>,
    ttft_secs: Option<f64>,
    terminal_width: Option<u16>,
}

#[derive(Debug, Deserialize)]
struct RawWorkspace {
    current_dir: Option<String>,
    project_dir: Option<String>,
    git_worktree: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawModel {
    Name(String),
    Object {
        id: Option<String>,
        display_name: Option<String>,
        effort: Option<RawEffort>,
        provider: Option<String>,
    },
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

    fn effort(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Object { effort, .. } => effort.as_ref().and_then(RawEffort::level),
        }
    }

    fn provider(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Object { provider, .. } => provider.as_deref(),
        }
    }
}

/// Effort as a bare string (`"high"`) or as the object Claude Code sends
/// (`{"level": "high"}`).
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawEffort {
    Level(String),
    Object { level: Option<String> },
}

impl RawEffort {
    fn level(&self) -> Option<&str> {
        match self {
            Self::Level(level) => Some(level),
            Self::Object { level } => level.as_deref(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawContextWindow {
    SizeOnly(u64),
    Object {
        total_input_tokens: Option<u64>,
        total_output_tokens: Option<u64>,
        context_window_size: Option<u64>,
        used_percentage: Option<f64>,
        current_usage: Option<RawCurrentUsage>,
    },
}

impl RawContextWindow {
    fn total_input_tokens(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object {
                total_input_tokens, ..
            } => *total_input_tokens,
        }
    }

    fn total_output_tokens(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object {
                total_output_tokens,
                ..
            } => *total_output_tokens,
        }
    }

    fn window_size(&self) -> Option<u64> {
        match self {
            Self::SizeOnly(n) => Some(*n),
            Self::Object {
                context_window_size,
                ..
            } => *context_window_size,
        }
    }

    fn used_percentage(&self) -> Option<f64> {
        match self {
            Self::SizeOnly(_) => None,
            Self::Object {
                used_percentage, ..
            } => *used_percentage,
        }
    }

    fn current_usage_sum(&self) -> Option<u64> {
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

#[derive(Debug, Deserialize)]
struct RawCurrentUsage {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawCodexTokenUsage {
    total_token_usage: Option<RawCodexUsageBucket>,
    last_token_usage: Option<RawCodexUsageBucket>,
    model_context_window: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawCodexUsageBucket {
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawCompaction {
    enabled: Option<bool>,
    reserved: Option<u64>,
    trigger_at: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawQuotaEntry {
    remaining_fraction: Option<f64>,
    reset_in_seconds: Option<u64>,
    disabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RawRateLimits {
    five_hour: Option<RawRateLimitBucket>,
    seven_day: Option<RawRateLimitBucket>,
    primary: Option<RawRateLimitBucket>,
    secondary: Option<RawRateLimitBucket>,
}

#[derive(Debug, Deserialize)]
struct RawRateLimitBucket {
    used_percentage: Option<f64>,
    used_percent: Option<f64>,
    remaining_fraction: Option<f64>,
    reset_in_seconds: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawSubagent {
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawSandbox {
    String(String),
    Object {
        enabled: Option<bool>,
        mode: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
struct RawVim {
    mode: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawCost {
    total_usd: Option<f64>,
    total_cost_usd: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingests_antigravity_payload_strips_effort_and_selects_tightest_quota() {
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
                "gemini-weekly": { "remaining_fraction": 0.9378, "reset_in_seconds": 560580 },
                "gemini-burst": { "remaining_fraction": 0.22, "reset_in_seconds": 3600 },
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

        let state = ingest_bytes_with(json, &IngestOptions::default(), None, None).unwrap();
        assert_eq!(state.harness, HarnessKind::Antigravity);
        assert_eq!(state.model_name.as_deref(), Some("Gemini 4 Argon"));
        assert_eq!(state.effort.as_deref(), Some("medium"));
        assert_eq!(state.tokens_in, Some(88_244));
        assert_eq!(state.tokens_out, Some(61_074));
        assert_eq!(state.ctx_used, Some(63_382 + 20_857));
        assert_eq!(state.ctx_window, Some(1_048_576));
        assert_eq!(state.used_pct, Some(14.24));
        assert_eq!(state.subagents_running, 1);
        assert_eq!(state.subagents_total, 2);
        assert_eq!(state.task_count, 2);
        assert_eq!(state.cycle_mode.as_deref(), Some("plan"));
        assert_eq!(state.sandbox.as_deref(), Some("sandbox"));
        assert_eq!(state.terminal_width, Some(111));
        assert_eq!(state.cost_usd, Some(0.4213));

        let quota = state.quota.expect("tightest non-disabled quota");
        assert_eq!(quota.bucket, "gemini-burst");
        assert!((quota.remaining_fraction - 0.22).abs() < 1e-9);
    }

    #[test]
    fn ingests_claude_payload_with_settings_effort_fallback_and_zero_ctx() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");
        std::fs::write(&settings, r#"{"effortLevel": "high"}"#).unwrap();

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

        let state =
            ingest_bytes_with(json, &IngestOptions::default(), Some(&settings), None).unwrap();
        assert_eq!(state.harness, HarnessKind::Claude);
        assert_eq!(state.cwd.as_deref(), Some("/"));
        assert_eq!(state.effort.as_deref(), Some("high"));
        assert_eq!(state.ctx_used, Some(0));
        assert_eq!(state.ctx_window, Some(200_000));
        let q = state.quota.expect("claude rate limit");
        assert_eq!(q.bucket, "five_hour");
        assert!((q.remaining_fraction - 0.85).abs() < 1e-9);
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

        let state = ingest_bytes_with(json, &IngestOptions::default(), None, None).unwrap();
        assert_eq!(state.harness, HarnessKind::Claude);
        assert_eq!(state.effort.as_deref(), Some("high"));
        assert_eq!(state.model_name.as_deref(), Some("Opus 5.5"));
        assert_eq!(state.ctx_window, Some(1_000_000));
    }

    #[test]
    fn object_effort_without_level_falls_back_to_claude_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");
        std::fs::write(&settings, r#"{"effortLevel": "max"}"#).unwrap();

        for effort in ["{}", r#"{"level": null}"#] {
            let json = format!(r#"{{"session_id": "abc-123", "effort": {effort}}}"#);
            let state = ingest_bytes_with(
                json.as_bytes(),
                &IngestOptions::default(),
                Some(&settings),
                None,
            )
            .unwrap();
            assert_eq!(state.effort.as_deref(), Some("max"), "effort = {effort}");
        }
    }

    #[test]
    fn ingests_object_effort_nested_in_model() {
        let json = br#"{
            "product": "antigravity",
            "model": { "display_name": "Gemini 4 Neon", "effort": { "level": "medium" } }
        }"#;

        let state = ingest_bytes_with(json, &IngestOptions::default(), None, None).unwrap();
        assert_eq!(state.effort.as_deref(), Some("medium"));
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

        let state = ingest_bytes_with(json, &IngestOptions::default(), None, None).unwrap();
        assert_eq!(state.harness, HarnessKind::Hrdr);
        assert_eq!(state.provider.as_deref(), Some("zen"));
        assert_eq!(state.model_name.as_deref(), Some("qwen3"));
        assert_eq!(state.tokens_in, Some(1200));
        assert_eq!(state.tokens_out, Some(90));
        assert_eq!(state.ctx_used, Some(900));
        assert_eq!(state.ctx_window, Some(1000));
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
    fn ingests_codex_payload_with_config_toml_effort_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let codex_cfg = tmp.path().join("config.toml");
        std::fs::write(
            &codex_cfg,
            "model = \"gpt-5.6-sol\"\nmodel_reasoning_effort = \"medium\" # comment\n[tui]\nanimations = false\n",
        )
        .unwrap();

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

        let state =
            ingest_bytes_with(json, &IngestOptions::default(), None, Some(&codex_cfg)).unwrap();
        assert_eq!(state.harness, HarnessKind::Codex);
        assert_eq!(state.effort.as_deref(), Some("medium"));
        assert_eq!(state.sandbox.as_deref(), Some("workspace-write"));
        assert_eq!(state.tokens_in, Some(5000));
        assert_eq!(state.tokens_out, Some(800));
        assert_eq!(state.ctx_used, Some(4000));
        assert_eq!(state.ctx_window, Some(272_000));
    }

    #[test]
    fn blank_display_name_falls_back_to_model_id_and_generic_skips_claude_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");
        std::fs::write(&settings, r#"{"effortLevel": "high"}"#).unwrap();

        let json = br#"{
            "model": { "id": "claude-sonnet-4", "display_name": "   \u001b\u0007\u202e  " }
        }"#;
        let state =
            ingest_bytes_with(json, &IngestOptions::default(), Some(&settings), None).unwrap();
        assert_eq!(state.harness, HarnessKind::Generic);
        assert_eq!(state.model_name.as_deref(), Some("claude-sonnet-4"));
        assert_eq!(state.effort, None);
    }

    #[test]
    fn nested_hrdr_zero_window_used_pct_derivation_and_malformed_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let bad_settings = tmp.path().join("bad.json");
        std::fs::write(&bad_settings, "{not valid json").unwrap();

        let nested_hrdr = br#"{
            "product": "hrdr",
            "model": { "id": "qwen3", "provider": "zen" },
            "context_window": {
                "context_window_size": 100000,
                "used_percentage": 50.0
            },
            "compaction": { "enabled": true, "trigger_at": 80000 }
        }"#;
        let state = ingest_bytes_with(nested_hrdr, &IngestOptions::default(), None, None).unwrap();
        assert_eq!(state.harness, HarnessKind::Hrdr);
        assert_eq!(state.provider.as_deref(), Some("zen"));
        assert_eq!(state.ctx_used, Some(50_000));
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
        let z = ingest_bytes_with(
            zero_win,
            &IngestOptions::default(),
            Some(&bad_settings),
            None,
        )
        .unwrap();
        assert_eq!(z.harness, HarnessKind::Claude);
        assert_eq!(z.ctx_window, None);
        assert_eq!(z.effort, None);
    }

    #[test]
    fn empty_json_and_malformed_json_behave_cleanly() {
        let empty = ingest_bytes_with(b"{}", &IngestOptions::default(), None, None).unwrap();
        assert_eq!(empty.harness, HarnessKind::Generic);
        assert_eq!(empty.model_name, None);

        let blank = ingest_bytes_with(b"  \n ", &IngestOptions::default(), None, None).unwrap();
        assert_eq!(blank.harness, HarnessKind::Generic);

        assert!(ingest_bytes_with(b"{not json", &IngestOptions::default(), None, None).is_err());
    }

    #[test]
    fn sanitizes_untrusted_strings_in_payload() {
        let json = br#"{
            "product": "antigravity",
            "cwd": "/tmp/dir\u009b31m",
            "conversation_title": "hi\u001b]52;c;evil\u0007\u202espoof",
            "model": { "display_name": "Gemini\u001b[31m" }
        }"#;

        let state = ingest_bytes_with(json, &IngestOptions::default(), None, None).unwrap();
        assert!(!state.cwd.unwrap().contains('\u{009b}'));
        let title = state.session_name.unwrap();
        assert!(!title.contains('\x1b'));
        assert!(!title.contains('\u{202e}'));
        assert!(!state.model_name.unwrap().contains('\x1b'));
    }
}
