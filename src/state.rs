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

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{
    SystemTime,
    UNIX_EPOCH,
};

use serde::{
    Deserialize,
    Serialize,
};
use serde_json::value::RawValue;
use serde_json::{
    Map,
    Value,
};

use crate::format::{
    clamp_percent,
    sanitize_text,
    strip_effort_suffix,
};
use crate::git::{
    self,
    GitHead,
    GitInfo,
    GitOptions,
};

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

/// Options controlling state ingestion and Git resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestOptions {
    pub harness_override: Option<HarnessKind>,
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
    pub enabled: bool,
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
    /// The window `used_pct` is measured against: for Claude Code, the
    /// auto-compact window its percentage implies; else the model's full
    /// context window.
    pub ctx_window: Option<u64>,
    pub used_pct: Option<f64>,
    pub compaction: Option<CompactionThreshold>,
    pub provider: Option<String>,
    pub model_name: Option<String>,
    pub effort: Option<String>,
    /// Every rate-limit window or `quota` map bucket the harness reports.
    pub quotas: Vec<QuotaStatus>,
    pub subagents_running: usize,
    pub subagents_total: usize,
    /// Whether the payload carried a `subagents` list at all, so a reported
    /// count of zero is known rather than absent.
    pub subagents_reported: bool,
    /// Background commands the harness reports as still running.
    pub background_running: u64,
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
    pub fn from_input(input: &HudInput, options: &IngestOptions) -> HudState {
        derive_state(input, options, now_unix(), |_| None)
    }
}

/// Ingest a harness JSON payload from `bytes`.
///
/// A field whose value has the wrong type (a string where a number belongs,
/// say) is dropped with only the segments that read it; see
/// [`ingest_bytes_reporting`] to learn which. Text serde_json refuses to decode
/// (invalid UTF-8, or a lone UTF-16 surrogate escape: half of a pair) reads as
/// U+FFFD. Malformed JSON and a payload that is not a JSON object are still
/// errors. A repeated field is an error too, unless another field is dropped,
/// in which case its last value wins. A field that cannot be read and whose
/// value nests past [`serde_json::Value`]'s recursion limit is dropped whole,
/// as is a field whose type reads its whole value (`model`, say) when that
/// value nests past the limit.
pub fn ingest_bytes(bytes: &[u8], options: &IngestOptions) -> Result<HudState, serde_json::Error> {
    ingest_bytes_reporting(bytes, options).map(|(state, _)| state)
}

/// [`ingest_bytes`], also returning the path of every payload field it dropped
/// for having the wrong type, its keys joined by `.` and stripped of terminal
/// controls (for example `rate_limits.five_hour.reset_in_seconds`).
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

    // Claude Code reads project settings from the directory it was started
    // in, which it reports as the project directory; without one, the
    // session's current directory is the best guess.
    let settings_dir = project_dir.as_deref().or(cwd.as_deref()).map(Path::new);
    let usage = extract_usage(raw, harness, || compact_window(settings_dir));
    // A compaction reserve is counted from the model's window.
    let compaction = extract_compaction(raw, usage.full_window);

    let provider = first_non_empty([
        raw.model_provider.as_deref(),
        raw.provider.as_deref(),
        raw.model.as_ref().and_then(RawModel::provider),
    ]);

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

    let quotas = extract_quotas(raw, now_unix);
    let (subagents_running, subagents_total) = extract_subagents(raw);
    let subagents_reported = raw.subagents.is_some();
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
        quotas,
        subagents_running,
        subagents_total,
        subagents_reported,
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

/// Parse `bytes` (already trimmed) into a [`HudInput`], dropping every field
/// it cannot read instead of failing the whole payload. Returns the dotted
/// paths of the dropped fields.
///
/// A well-formed payload parses in one strict pass. Only a failed one is
/// repaired: undecodable text becomes U+FFFD first ([`repair_text`]), then each
/// top-level field is checked alone as raw JSON text, and only a field that
/// cannot be read is parsed into a [`serde_json::Value`] to find and drop the
/// bad fields inside it. Fields that read fine, unknown ones included, are
/// never built into a `Value`, so their nesting depth cannot fail the repair.
fn parse_payload(bytes: &[u8]) -> Result<(HudInput, Vec<String>), serde_json::Error> {
    if bytes.is_empty() {
        return Ok((HudInput::default(), Vec::new()));
    }
    let strict_err = match serde_json::from_slice(bytes) {
        Ok(raw) => return Ok((raw, Vec::new())),
        Err(err) => err,
    };
    let repaired = repair_text(bytes);
    let bytes = match &repaired {
        Some(repaired) => match serde_json::from_slice(repaired) {
            Ok(raw) => return Ok((raw, Vec::new())),
            Err(_) => repaired.as_slice(),
        },
        None => bytes,
    };
    // Malformed JSON, or a root that is not an object, has no field to drop.
    let Ok(root) = serde_json::from_slice::<BTreeMap<String, Box<RawValue>>>(bytes) else {
        return Err(strict_err);
    };
    let mut dropped = Vec::new();
    let mut kept = String::from("{");
    for (key, raw) in &root {
        let key_json = serde_json::to_string(key)?;
        let alone = |text: &str| format!("{{{key_json}:{text}}}");
        let readable = |text: &str| serde_json::from_str::<HudInput>(&alone(text)).is_ok();
        let text = if readable(raw.get()) {
            raw.get().to_owned()
        } else {
            // As in `drop_unreadable_fields`: search inside only where the
            // field's type is an object.
            let key_text = sanitize_text(key);
            match serde_json::from_str::<Value>(raw.get()) {
                Ok(Value::Object(mut obj)) if readable("{}") => {
                    let wrap = |v: Value| Value::Object(Map::from_iter([(key.clone(), v)]));
                    drop_unreadable_fields(&mut obj, &key_text, &wrap, &mut dropped);
                    Value::Object(obj).to_string()
                }
                _ => {
                    dropped.push(key_text.into_owned());
                    continue;
                }
            }
        };
        if kept.len() > 1 {
            kept.push(',');
        }
        kept.push_str(&key_json);
        kept.push(':');
        kept.push_str(&text);
    }
    kept.push('}');
    // Nothing to drop means the strict pass failed on something the repair
    // cannot see, such as a repeated field (the map keeps only the last).
    if dropped.is_empty() {
        return Err(strict_err);
    }
    let raw = serde_json::from_str(&kept).map_err(|_| strict_err)?;
    Ok((raw, dropped))
}

/// `bytes` with text serde_json refuses to decode replaced by U+FFFD, or
/// `None` when there is none: invalid UTF-8 (a title cut inside a multi-byte
/// character, say), then lone surrogate escapes ([`replace_lone_surrogates`]).
/// Invalid UTF-8 never forms a quote or backslash, so replacing it cannot
/// change where strings start or end.
fn repair_text(bytes: &[u8]) -> Option<Vec<u8>> {
    let valid = match String::from_utf8_lossy(bytes) {
        Cow::Borrowed(_) => None,
        Cow::Owned(fixed) => Some(fixed.into_bytes()),
    };
    match &valid {
        Some(fixed) => replace_lone_surrogates(fixed).or(valid),
        None => replace_lone_surrogates(bytes),
    }
}

/// `bytes` with every lone UTF-16 surrogate escape inside a JSON string (a
/// `\ud800` with no `\udc00`-range escape right after it, or the reverse)
/// replaced by `\ufffd`, the same length; `None` when there is none.
/// [`serde_json`] rejects lone surrogates in strings it decodes, which a
/// harness can send by cutting a title between the two halves of a pair.
/// Malformed escapes are left for the parser to report.
fn replace_lone_surrogates(bytes: &[u8]) -> Option<Vec<u8>> {
    const ESCAPE_LEN: usize = 6;
    let mut out: Option<Vec<u8>> = None;
    let mut replace = |at: usize| {
        out.get_or_insert_with(|| bytes.to_vec())[at..at + ESCAPE_LEN].copy_from_slice(b"\\ufffd");
    };
    let mut in_string = false;
    // Start of a leading-surrogate escape still waiting for its trailing one.
    let mut pending: Option<usize> = None;
    let mut i = 0;
    while i < bytes.len() {
        let unit = (in_string && bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'u'))
            .then(|| bytes.get(i + 2..i + ESCAPE_LEN))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        let paired = pending.is_some() && unit.is_some_and(|u| (0xDC00..=0xDFFF).contains(&u));
        if let Some(at) = pending.take()
            && !paired
        {
            replace(at);
        }
        if let Some(unit) = unit {
            match unit {
                0xD800..=0xDBFF => pending = Some(i),
                0xDC00..=0xDFFF if !paired => replace(i),
                _ => {}
            }
            i += ESCAPE_LEN;
            continue;
        }
        match bytes[i] {
            b'"' => in_string = !in_string,
            // Any other escape: skip its escaped byte, which may be a quote.
            b'\\' if in_string => i += 1,
            _ => {}
        }
        i += 1;
    }
    if let Some(at) = pending {
        replace(at);
    }
    out
}

/// Remove from `obj` each field that [`HudInput`] cannot read, recording its
/// path (prefixed by `path`) in `dropped`. A bad field whose type is an object
/// loses only the bad fields inside it; any other bad field, an array
/// included, is dropped whole.
///
/// `wrap` rebuilds a whole payload around a value at `obj`'s depth, so each
/// field is checked alone: field types do not depend on their siblings.
fn drop_unreadable_fields(
    obj: &mut Map<String, Value>,
    path: &str,
    wrap: &dyn Fn(Value) -> Value,
    dropped: &mut Vec<String>,
) {
    let keys: Vec<String> = obj.keys().cloned().collect();
    for key in keys {
        let alone = |v: Value| wrap(Value::Object(Map::from_iter([(key.clone(), v)])));
        let readable = |v: &Value| HudInput::deserialize(alone(v.clone())).is_ok();
        if readable(&obj[&key]) {
            continue;
        }
        let key_text = sanitize_text(&key);
        let field_path = if path.is_empty() {
            key_text.into_owned()
        } else {
            format!("{path}.{key_text}")
        };
        // Search inside only where the field's type is an object, which an
        // empty one satisfies; anything else (`{}` where a string or array
        // belongs) cannot be repaired, so the search stops at the schema's
        // depth however deep the payload nests.
        match obj.get_mut(&key) {
            Some(Value::Object(child)) if readable(&Value::Object(Map::new())) => {
                drop_unreadable_fields(child, &field_path, &alone, dropped);
            }
            _ => {
                obj.remove(&key);
                dropped.push(field_path);
            }
        }
    }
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

struct ExtractedUsage {
    tokens_in: Option<u64>,
    tokens_out: Option<u64>,
    ctx_used: Option<u64>,
    ctx_window: Option<u64>,
    /// The model's context window, which `ctx_window` may be narrower than.
    full_window: Option<u64>,
    used_pct: Option<f64>,
}

fn extract_usage(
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
    // Codex's `input_tokens` already includes the cached ones. After a
    // compaction it zeroes both counts until the next response, which means
    // unknown, not an empty context.
    let last_codex_sum = tu
        .and_then(|t| t.last_token_usage.as_ref())
        .map(|u| {
            u.input_tokens
                .unwrap_or(0)
                .saturating_add(u.output_tokens.unwrap_or(0))
        })
        .filter(|&sum| sum > 0);

    let token_count = current_usage_sum
        .or(raw.ctx_used)
        .or(raw.used_tokens)
        .or(last_codex_sum);
    // Only Claude Code documents its percentage as input tokens over the
    // auto-compact window. Antigravity's is its cumulative
    // `total_input_tokens` over the model's window (captured from 1.5.25),
    // not the current context hudr shows, so it cannot be turned back into a
    // window.
    let ctx_window = if harness == HarnessKind::Claude {
        gauge_window(token_count, reported_pct, full_window, compact_window)
    } else {
        full_window
    };
    let ctx_used = token_count.or_else(|| match (explicit_pct, ctx_window) {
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

fn extract_compaction(raw: &HudInput, ctx_window: Option<u64>) -> Option<CompactionThreshold> {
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

/// Short labels for Antigravity's `quota` buckets, in display order: `gemini-*`
/// limit Gemini models, `3p-*` third-party (Claude, GPT) ones.
const QUOTA_BUCKET_LABELS: [(&str, &str); 4] = [
    ("gemini-5h", "gem 5h"),
    ("gemini-weekly", "gem 7d"),
    ("3p-5h", "3p 5h"),
    ("3p-weekly", "3p 7d"),
];

fn extract_quotas(raw: &HudInput, now_unix: Option<u64>) -> Vec<QuotaStatus> {
    if let Some(ref map) = raw.quota {
        let mut out: Vec<(usize, QuotaStatus)> = map
            .iter()
            .filter(|(_, entry)| !entry.disabled.unwrap_or(false))
            .filter_map(|(bucket, entry)| {
                let frac = entry.remaining_fraction.filter(|f| f.is_finite())?;
                let known = QUOTA_BUCKET_LABELS
                    .iter()
                    .position(|(name, _)| name == bucket);
                let status = QuotaStatus {
                    bucket: sanitize_text(bucket).into_owned(),
                    label: known.map(|i| QUOTA_BUCKET_LABELS[i].1),
                    remaining_fraction: frac.clamp(0.0, 1.0),
                    // Antigravity sends 0 (with a 1970 `reset_time`) for a
                    // window that has not started, so there is no reset to show.
                    reset_in_seconds: entry.reset_in_seconds.filter(|&secs| secs > 0),
                };
                Some((known.unwrap_or(QUOTA_BUCKET_LABELS.len()), status))
            })
            .collect();
        if !out.is_empty() {
            // Known buckets in table order; the rest keep the map's name order.
            out.sort_by_key(|(rank, _)| *rank);
            return out.into_iter().map(|(_, status)| status).collect();
        }
    }

    let Some(limits) = raw.rate_limits.as_ref() else {
        return Vec::new();
    };
    let candidates = [
        ("five_hour", "5h", limits.five_hour.as_ref()),
        ("seven_day", "7d", limits.seven_day.as_ref()),
        ("primary", "primary", limits.primary.as_ref()),
        ("secondary", "secondary", limits.secondary.as_ref()),
    ];
    let mut out = Vec::new();
    for (name, label, bucket) in candidates {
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
        let reset_in_seconds = b.reset_in_seconds.or_else(|| {
            let resets_at = b
                .resets_at
                .as_ref()
                .and_then(serde_json::Value::as_f64)
                .filter(|t| t.is_finite() && *t >= 0.0)?;
            Some((resets_at as u64).saturating_sub(now_unix?))
        });
        out.push(QuotaStatus {
            bucket: name.to_string(),
            label: Some(label),
            remaining_fraction: frac,
            reset_in_seconds,
        });
    }
    out
}

fn extract_subagents(raw: &HudInput) -> (usize, usize) {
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
    candidates.into_iter().find_map(clean_opt)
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
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct HudInput {
    pub product: Option<String>,
    pub cwd: Option<String>,
    pub dir: Option<String>,
    pub branch: Option<String>,
    pub workspace: Option<RawWorkspace>,
    pub model: Option<RawModel>,
    pub provider: Option<String>,
    pub model_provider: Option<String>,
    pub effort: Option<RawEffort>,
    #[serde(rename = "effortLevel")]
    pub effort_level: Option<String>,
    pub model_reasoning_effort: Option<String>,
    pub reasoning_effort: Option<String>,
    pub context_window: Option<RawContextWindow>,
    pub token_usage: Option<RawCodexTokenUsage>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub ctx_used: Option<u64>,
    pub used_tokens: Option<u64>,
    pub auto_compact_enabled: Option<bool>,
    pub compaction_reserved: Option<u64>,
    pub auto_compact_at: Option<u64>,
    pub compaction: Option<RawCompaction>,
    pub quota: Option<BTreeMap<String, RawQuotaEntry>>,
    pub rate_limits: Option<RawRateLimits>,
    pub subagents: Option<Vec<RawSubagent>>,
    /// Background commands still running; the flat `background_running` name is
    /// the one the `hrdr` payload already sends.
    pub background_running: Option<u64>,
    pub task_count: Option<usize>,
    pub agent_state: Option<String>,
    pub cycle_mode: Option<String>,
    pub sandbox: Option<RawSandbox>,
    pub sandbox_policy: Option<String>,
    pub vim: Option<RawVim>,
    pub conversation_title: Option<String>,
    pub session: Option<String>,
    pub session_name: Option<String>,
    pub session_id: Option<String>,
    pub transcript_path: Option<String>,
    pub output_style: Option<serde_json::Value>,
    pub thread_id: Option<String>,
    pub thread_name: Option<String>,
    pub thread_title: Option<String>,
    pub codex_version: Option<String>,
    pub cost: Option<RawCost>,
    pub ttft: Option<f64>,
    pub ttft_secs: Option<f64>,
    pub terminal_width: Option<u16>,
}

impl HudInput {
    /// Whether the payload carries an `output_style` a harness actually sent.
    ///
    /// A [`HudInput`] built by hand can hold `Some(Value::Null)` where JSON can
    /// only produce an absent field; both have to read as absent, or the
    /// harness detection counts a null style as Claude Code's.
    fn has_output_style(&self) -> bool {
        self.output_style.as_ref().is_some_and(|v| !v.is_null())
    }
}

/// Directories a harness reports in `workspace`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawWorkspace {
    pub current_dir: Option<String>,
    pub project_dir: Option<String>,
    pub git_worktree: Option<String>,
}

/// Model as a bare name (`"gem"`) or as the object Antigravity and Claude Code
/// send.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawModel {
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
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawEffort {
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

/// The context window: a size alone (`1000000`), or as the object Claude Code
/// and Antigravity send.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawContextWindow {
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
    pub total_token_usage: Option<RawCodexUsageBucket>,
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
}

/// The auto-compaction threshold a harness publishes in `compaction`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawCompaction {
    pub enabled: Option<bool>,
    pub reserved: Option<u64>,
    pub trigger_at: Option<u64>,
}

/// One bucket of Antigravity's `quota` map.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawQuotaEntry {
    pub remaining_fraction: Option<f64>,
    pub reset_in_seconds: Option<u64>,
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
    pub used_percentage: Option<f64>,
    pub used_percent: Option<f64>,
    pub remaining_fraction: Option<f64>,
    pub reset_in_seconds: Option<u64>,
    /// Absolute reset time in Unix seconds (Claude Code). Kept as raw JSON so
    /// a value of another shape drops only the reset time, not the payload.
    pub resets_at: Option<serde_json::Value>,
}

/// One entry of `subagents`.
#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct RawSubagent {
    pub status: Option<String>,
}

/// `sandbox`: a name alone (`"Write"`), or the object with `enabled` and
/// `mode`.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RawSandbox {
    String(String),
    Object {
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
    pub total_usd: Option<f64>,
    pub total_cost_usd: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(state.ctx_used, Some(0));
        assert_eq!(state.ctx_window, Some(200_000));
        let [q] = state.quotas.as_slice() else {
            panic!("expected one rate-limit window, got {:?}", state.quotas);
        };
        assert_eq!(q.bucket, "five_hour");
        assert_eq!(q.label, Some("5h"));
        assert!((q.remaining_fraction - 0.85).abs() < 1e-9);
    }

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
            (state.ctx_used, state.ctx_window, state.used_pct)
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
        assert_eq!(state.ctx_window, Some(1_000_000));
        // Unless the harness is set to Claude Code.
        let claude = IngestOptions {
            harness_override: Some(HarnessKind::Claude),
            ..IngestOptions::default()
        };
        assert_eq!(
            ingest_bytes(json, &claude).unwrap().ctx_window,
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
        assert_eq!(state.ctx_window, Some(500_000));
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
            state.ctx_window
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
        assert_eq!(state.ctx_window, Some(1_000_000));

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
        assert_eq!(state.ctx_window, Some(1_000_000));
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
        assert_eq!(state.ctx_window, Some(1_000_000));
    }

    #[test]
    fn object_effort_without_level_yields_no_effort() {
        for effort in ["{}", r#"{"level": null}"#] {
            let json = format!(r#"{{"session_id": "abc-123", "effort": {effort}}}"#);
            let state = ingest_bytes(json.as_bytes(), &IngestOptions::default()).unwrap();
            assert_eq!(state.effort, None, "effort = {effort}");
        }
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
    fn ingests_object_effort_nested_in_model() {
        let json = br#"{
            "product": "antigravity",
            "model": { "display_name": "Gemini 4 Neon", "effort": { "level": "medium" } }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn ingests_every_claude_rate_limit_window_with_reset_times() {
        let now = 1_797_000_000;
        let json = br#"{
            "session_id": "s-1",
            "rate_limits": {
                "five_hour": { "used_percentage": 15.0, "resets_at": 1797007980 },
                "seven_day": { "used_percentage": 3, "resets_at": 1797345600.5 }
            }
        }"#;

        let (state, _) =
            ingest_bytes_at(json, &IngestOptions::default(), Some(now), |_| None).unwrap();
        let labels: Vec<_> = state.quotas.iter().map(|q| q.label).collect();
        assert_eq!(labels, [Some("5h"), Some("7d")]);
        assert!((state.quotas[0].remaining_fraction - 0.85).abs() < 1e-9);
        assert!((state.quotas[1].remaining_fraction - 0.97).abs() < 1e-9);
        assert_eq!(state.quotas[0].reset_in_seconds, Some(7_980));
        assert_eq!(state.quotas[1].reset_in_seconds, Some(345_600));

        // Without a clock the absolute reset time cannot be converted.
        let (no_clock, _) =
            ingest_bytes_at(json, &IngestOptions::default(), None, |_| None).unwrap();
        assert_eq!(no_clock.quotas[0].reset_in_seconds, None);
    }

    #[test]
    fn rate_limit_reset_prefers_relative_and_floors_past_times_at_zero() {
        let json = br#"{
            "session_id": "s-1",
            "rate_limits": {
                "five_hour": { "used_percentage": 1, "reset_in_seconds": 60, "resets_at": 5000 },
                "seven_day": { "used_percentage": 1, "resets_at": 10 }
            }
        }"#;
        let (state, _) =
            ingest_bytes_at(json, &IngestOptions::default(), Some(1_000), |_| None).unwrap();
        assert_eq!(state.quotas[0].reset_in_seconds, Some(60));
        assert_eq!(state.quotas[1].reset_in_seconds, Some(0));
    }

    #[test]
    fn non_numeric_resets_at_drops_only_the_reset_time() {
        let json = br#"{
            "session_id": "s-1",
            "rate_limits": {
                "five_hour": { "used_percentage": 15, "resets_at": "2026-12-06T12:00:00Z" }
            }
        }"#;
        let (state, _) =
            ingest_bytes_at(json, &IngestOptions::default(), Some(1_000), |_| None).unwrap();
        assert_eq!(state.quotas.len(), 1);
        assert!((state.quotas[0].remaining_fraction - 0.85).abs() < 1e-9);
        assert_eq!(state.quotas[0].reset_in_seconds, None);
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
        assert_eq!(state.ctx_used, Some(3000));
        assert_eq!(state.ctx_window, Some(272_000));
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
        assert_eq!(state.ctx_used, Some(42_000));
        assert_eq!(state.used_pct, Some(25.0));
    }

    #[test]
    fn codex_context_is_unknown_right_after_a_compaction() {
        let json = br#"{
            "product": "codex",
            "token_usage": {
                "total_token_usage": {
                    "input_tokens": 950000, "cached_input_tokens": 710000,
                    "output_tokens": 8200, "total_tokens": 958200
                },
                "last_token_usage": {
                    "input_tokens": 0, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
                    "output_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": 21000
                },
                "model_context_window": 258000
            }
        }"#;

        let state = ingest_bytes(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.tokens_in, Some(950_000));
        assert_eq!(state.ctx_used, None);
        assert_eq!(state.used_pct, None);
        assert_eq!(state.ctx_window, Some(258_000));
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
    fn nested_hrdr_zero_window_used_pct_derivation() {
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
        let z = ingest_bytes(zero_win, &IngestOptions::default()).unwrap();
        assert_eq!(z.harness, HarnessKind::Claude);
        assert_eq!(z.ctx_window, None);
        assert_eq!(z.effort, None);
    }

    #[test]
    fn empty_json_and_malformed_json_behave_cleanly() {
        let empty = ingest_bytes(b"{}", &IngestOptions::default()).unwrap();
        assert_eq!(empty.harness, HarnessKind::Generic);
        assert_eq!(empty.model_name, None);

        let blank = ingest_bytes(b"  \n ", &IngestOptions::default()).unwrap();
        assert_eq!(blank.harness, HarnessKind::Generic);

        assert!(ingest_bytes(b"{not json", &IngestOptions::default()).is_err());
    }

    #[test]
    fn fields_of_the_wrong_type_drop_alone_and_are_reported() {
        let ingest = |json: &[u8]| ingest_bytes_reporting(json, &IngestOptions::default()).unwrap();

        // A well-formed payload drops nothing.
        let (_, dropped) = ingest(br#"{"model": {"display_name": "Gem"}}"#);
        assert!(dropped.is_empty());

        // A bad top-level field goes; the rest of the payload stays.
        let (state, dropped) =
            ingest(br#"{"model": {"display_name": "Gem"}, "terminal_width": "wide"}"#);
        assert_eq!(state.model_name.as_deref(), Some("Gem"));
        assert_eq!(state.terminal_width, None);
        assert_eq!(dropped, ["terminal_width"]);

        // Inside an object only the bad field goes: the 5h window keeps its
        // usage and loses its reset time, and the 7d window is untouched.
        let (state, dropped) = ingest(
            br#"{
                "session_id": "s-1",
                "rate_limits": {
                    "five_hour": { "used_percentage": 15.0, "reset_in_seconds": -5 },
                    "seven_day": { "used_percentage": 3, "reset_in_seconds": 60 }
                }
            }"#,
        );
        assert_eq!(dropped, ["rate_limits.five_hour.reset_in_seconds"]);
        let labels: Vec<_> = state.quotas.iter().map(|q| q.label).collect();
        assert_eq!(labels, [Some("5h"), Some("7d")]);
        assert!((state.quotas[0].remaining_fraction - 0.85).abs() < 1e-9);
        assert_eq!(state.quotas[0].reset_in_seconds, None);
        assert_eq!(state.quotas[1].reset_in_seconds, Some(60));

        // An object where a list belongs is dropped whole, and reported once
        // rather than with the fields inside it.
        let (state, dropped) =
            ingest(br#"{"subagents": {"a": {"status": 5}}, "model": {"display_name": "Gem"}}"#);
        assert_eq!(dropped, ["subagents"]);
        assert_eq!(state.subagents_total, 0);
        assert_eq!(state.model_name.as_deref(), Some("Gem"));

        // An array is all or nothing: one bad entry drops every subagent.
        let (state, dropped) = ingest(br#"{"subagents": [{"status": "running"}, {"status": 5}]}"#);
        assert_eq!(dropped, ["subagents"]);
        assert_eq!(state.subagents_total, 0);

        // A bad entry in Antigravity's quota map loses only its reset time.
        let (state, dropped) = ingest(
            br#"{"product": "antigravity", "quota": {
                "gemini-5h": { "remaining_fraction": 0.5, "reset_in_seconds": -1 },
                "gemini-weekly": { "remaining_fraction": 0.9, "reset_in_seconds": 60 }
            }}"#,
        );
        assert_eq!(dropped, ["quota.gemini-5h.reset_in_seconds"]);
        assert_eq!(state.quotas.len(), 2);
        assert_eq!(state.quotas[0].reset_in_seconds, None);
        assert_eq!(state.quotas[1].reset_in_seconds, Some(60));

        // Inside an untagged object only the bad field goes, so the model
        // name falls back to the id.
        let (state, dropped) = ingest(br#"{"model": {"display_name": 5, "id": "gem-x"}}"#);
        assert_eq!(dropped, ["model.display_name"]);
        assert_eq!(state.model_name.as_deref(), Some("gem-x"));

        // Payload keys reach the warning with terminal controls stripped.
        let (_, dropped) =
            ingest(br#"{"quota": {"g\u001b]52;c;x\u0007": {"reset_in_seconds": -1}}}"#);
        assert_eq!(dropped, ["quota.g]52;c;x.reset_in_seconds"]);
    }

    #[test]
    fn a_repeated_field_fails_the_payload_unless_another_field_is_dropped() {
        let json = br#"{"cwd": "/a", "cwd": "/b"}"#;
        assert!(ingest_bytes(json, &IngestOptions::default()).is_err());

        let json = br#"{"cwd": "/a", "cwd": "/b", "terminal_width": "wide"}"#;
        let (state, dropped) = ingest_bytes_reporting(json, &IngestOptions::default()).unwrap();
        assert_eq!(state.cwd.as_deref(), Some("/b"));
        assert_eq!(dropped, ["terminal_width"]);
    }

    #[test]
    fn replace_lone_surrogates_rewrites_only_unpaired_escapes_in_strings() {
        let fix = |json: &str| {
            replace_lone_surrogates(json.as_bytes()).map(|b| String::from_utf8(b).unwrap())
        };
        // A lone leading or trailing half becomes U+FFFD, in either case.
        assert_eq!(
            fix(r#"{"t":"a\ud800b"}"#).as_deref(),
            Some(r#"{"t":"a\ufffdb"}"#)
        );
        assert_eq!(
            fix(r#"{"t":"\uDE00"}"#).as_deref(),
            Some(r#"{"t":"\ufffd"}"#)
        );
        assert_eq!(
            fix(r#"{"t":"x\ud83d"}"#).as_deref(),
            Some(r#"{"t":"x\ufffd"}"#)
        );
        // A leading half followed by a whole pair loses only itself.
        assert_eq!(
            fix(r#"{"t":"\ud800\ud83d\ude00"}"#).as_deref(),
            Some(r#"{"t":"\ufffd\ud83d\ude00"}"#)
        );
        // After an escaped quote the string goes on.
        assert_eq!(
            fix(r#"{"t":"a\"\ud800"}"#).as_deref(),
            Some(r#"{"t":"a\"\ufffd"}"#)
        );
        // Whole pairs, an escaped backslash before `u` (literal text), and
        // payloads without escapes are left alone.
        assert_eq!(fix(r#"{"t":"\ud83d\ude00"}"#), None);
        assert_eq!(fix(r#"{"t":"\\ud800"}"#), None);
        assert_eq!(fix(r#"{"t":"plain"}"#), None);
    }

    #[test]
    fn a_title_cut_inside_a_surrogate_pair_reads_as_a_replacement_character() {
        let json = br#"{"conversation_title": "Fix the bug \ud83d", "model": "gem"}"#;
        let (state, dropped) = ingest_bytes_reporting(json, &IngestOptions::default()).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.session_name.as_deref(), Some("Fix the bug \u{FFFD}"));
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }

    #[test]
    fn repaired_text_and_dropped_fields_combine() {
        let ingest = |json: &[u8]| ingest_bytes_reporting(json, &IngestOptions::default());

        // The drop pass reads the repaired text, so the title survives.
        let (state, dropped) =
            ingest(br#"{"conversation_title": "x\ud83d", "terminal_width": "wide"}"#).unwrap();
        assert_eq!(dropped, ["terminal_width"]);
        assert_eq!(state.session_name.as_deref(), Some("x\u{FFFD}"));

        // Field names are decoded strictly too, unknown ones included.
        let (state, dropped) = ingest(br#"{"k\udc00": 1, "model": "gem"}"#).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }

    #[test]
    fn a_title_cut_inside_a_utf8_character_reads_as_a_replacement_character() {
        // "é" is 0xC3 0xA9; the title ends after its first byte.
        let mut json = br#"{"model": "gem", "conversation_title": "caf"#.to_vec();
        json.extend_from_slice(b"\xC3\"}");
        let (state, dropped) = ingest_bytes_reporting(&json, &IngestOptions::default()).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(state.session_name.as_deref(), Some("caf\u{FFFD}"));

        // Next to a wrong-typed field, in an unknown field.
        let mut json = br#"{"terminal_width": "wide", "extra": "caf"#.to_vec();
        json.extend_from_slice(b"\xC3\", \"model\": \"gem\"}");
        let (state, dropped) = ingest_bytes_reporting(&json, &IngestOptions::default()).unwrap();
        assert_eq!(dropped, ["terminal_width"]);
        assert_eq!(state.model_name.as_deref(), Some("gem"));
    }

    #[test]
    fn deep_unknown_fields_do_not_stop_a_wrong_typed_field_being_dropped() {
        // Past serde_json::Value's recursion limit, which the repair never
        // builds for fields that read fine.
        let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
        let json = format!(r#"{{"terminal_width": "wide", "extra": {deep}, "model": "gem"}}"#);
        let (state, dropped) =
            ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
        assert_eq!(dropped, ["terminal_width"]);
        assert_eq!(state.model_name.as_deref(), Some("gem"));

        // A bad field whose own value nests that deep is dropped whole.
        let json = format!(
            r#"{{"workspace": {{"current_dir": 5, "x": {deep}}}, "cwd": "/a", "model": "gem"}}"#
        );
        let (state, dropped) =
            ingest_bytes_reporting(json.as_bytes(), &IngestOptions::default()).unwrap();
        assert_eq!(dropped, ["workspace"]);
        assert_eq!(state.cwd.as_deref(), Some("/a"));
        assert_eq!(state.model_name.as_deref(), Some("gem"));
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
            subagents: Some(vec![
                RawSubagent {
                    status: Some("running".to_string()),
                },
                RawSubagent {
                    status: Some("completed".to_string()),
                },
            ]),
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
        assert_eq!(from_struct.ctx_used, Some(63_382 + 7 + 20_857));
        assert_eq!(from_struct.ctx_window, Some(1_048_576));
        assert_eq!(from_struct.used_pct, Some(14.24));
        assert_eq!(
            from_struct.compaction,
            Some(CompactionThreshold {
                enabled: false,
                trigger_tokens: 900_000,
            })
        );
        assert_eq!(from_struct.quotas.len(), 1);
        assert_eq!(from_struct.subagents_running, 1);
        assert_eq!(from_struct.subagents_total, 2);
        assert!(from_struct.subagents_reported);
        assert_eq!(from_struct.background_running, 4);
        assert_eq!(from_struct.task_count, 3);
        assert_eq!(from_struct.sandbox.as_deref(), Some("sandbox"));
        assert_eq!(from_struct.vim_mode.as_deref(), Some("normal"));
        assert_eq!(from_struct.cost_usd, Some(0.42));
        assert_eq!(from_struct.ttft_secs, Some(0.8));
        assert_eq!(from_struct.terminal_width, Some(100));
        assert_eq!(
            from_struct.branch,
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
                }),
                last_token_usage: Some(RawCodexUsageBucket {
                    input_tokens: Some(4),
                    cached_input_tokens: Some(5),
                    output_tokens: Some(6),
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
            subagents: Some(vec![RawSubagent {
                status: Some("running".to_string()),
            }]),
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
    fn a_reported_empty_subagent_list_is_a_known_zero() {
        let empty = ingest_bytes(br#"{"subagents": []}"#, &IngestOptions::default()).unwrap();
        assert!(empty.subagents_reported);
        assert_eq!((empty.subagents_running, empty.subagents_total), (0, 0));

        let absent = ingest_bytes(b"{}", &IngestOptions::default()).unwrap();
        assert!(!absent.subagents_reported);
        assert_eq!(absent.background_running, 0);

        // The typed path marks the count the same way.
        let input = HudInput {
            subagents: Some(Vec::new()),
            background_running: Some(3),
            ..HudInput::default()
        };
        let from_input = HudState::from_input(&input, &IngestOptions::default());
        assert!(from_input.subagents_reported);
        assert_eq!(from_input.background_running, 3);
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
        assert_eq!(state.ctx_used, Some(450_000));
        assert_eq!(state.ctx_window, Some(500_000));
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

    #[test]
    fn a_default_typed_input_matches_an_empty_json_payload() {
        assert_eq!(
            HudState::from_input(&HudInput::default(), &IngestOptions::default()),
            ingest_bytes(b"{}", &IngestOptions::default()).unwrap()
        );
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
