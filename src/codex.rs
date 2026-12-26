//! OpenAI Codex CLI `[tui].status_line` mapping, printing, and surgical
//! `toml_edit` synchronization.

use std::collections::HashSet;
use std::fmt;
use std::fs::{
    self,
    File,
    OpenOptions,
};
use std::io::{
    self,
    Read,
    Write,
};
use std::path::{
    Path,
    PathBuf,
};
use std::sync::atomic::{
    AtomicU64,
    Ordering,
};

use toml_edit::{
    Array,
    DocumentMut,
    Formatted,
    Item,
    Table,
    Value,
};

use crate::config::{
    Config,
    DirStyle,
    MAX_CONFIG_BYTES,
    SegmentId,
};
use crate::theme::ColorMode;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Generated Codex `[tui]` status line settings derived from `hudr` config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexStatusLine {
    pub items: Vec<String>,
    pub use_colors: bool,
    pub omitted: Vec<SegmentId>,
}

/// Result of [`sync_codex_config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// File was created or updated on disk.
    Updated(PathBuf),
    /// Target file already matched the generated `[tui]` configuration.
    UpToDate(PathBuf),
    /// `--dry-run`: updated TOML was written to `stdout` without touching disk.
    DryRun,
    /// `--check`: target file drifted from the generated `[tui]` configuration.
    Drifted(String),
}

/// Errors returned by Codex config inspection or synchronization.
#[derive(Debug)]
pub enum CodexError {
    MissingTargetPath,
    Io {
        path: PathBuf,
        err: io::Error,
    },
    TooLarge {
        path: PathBuf,
        max_bytes: u64,
    },
    Parse {
        path: PathBuf,
        err: toml_edit::TomlError,
    },
    InvalidTuiTable {
        path: PathBuf,
    },
}

impl fmt::Display for CodexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingTargetPath => write!(
                f,
                "could not resolve Codex config path (pass --codex-config or set $CODEX_HOME/$HOME)"
            ),
            Self::Io { path, err } => write!(f, "failed to access {}: {err}", path.display()),
            Self::TooLarge { path, max_bytes } => write!(
                f,
                "Codex config {} exceeds maximum size of {max_bytes} bytes",
                path.display()
            ),
            Self::Parse { path, err } => {
                write!(f, "failed to parse Codex config {}: {err}", path.display())
            }
            Self::InvalidTuiTable { path } => write!(
                f,
                "Codex config {} has a non-table 'tui' entry",
                path.display()
            ),
        }
    }
}

impl std::error::Error for CodexError {}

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

    let mut items: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut omitted: Vec<SegmentId> = Vec::new();
    let mut push_item = |item: &str| {
        if !item.is_empty() && seen.insert(item.to_string()) {
            items.push(item.to_string());
        }
    };

    for seg in ordered {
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

/// Format the standalone `[tui]` TOML snippet emitted by `hudr codex print`.
pub fn format_toml_snippet(spec: &CodexStatusLine) -> String {
    let mut doc = DocumentMut::new();
    let _ = apply_to_document(&mut doc, spec);
    doc.to_string()
}

/// Format shell-wrapper `-c` override flags emitted by `hudr codex print --flags`.
pub fn format_cli_flags(spec: &CodexStatusLine) -> String {
    let mut list = String::from("[");
    for (idx, item) in spec.items.iter().enumerate() {
        if idx > 0 {
            list.push(',');
        }
        let escaped = Value::from(item.as_str()).to_string();
        list.push_str(&escaped);
    }
    list.push(']');
    format!(
        "-c 'tui.status_line={list}' -c 'tui.status_line_use_colors={}'\n",
        spec.use_colors
    )
}

/// Compare an existing parsed Codex `config.toml` document against `spec`.
pub fn check_document(doc: &DocumentMut, spec: &CodexStatusLine) -> Result<(), String> {
    let Some(tui_item) = doc.get("tui") else {
        return Err("missing [tui] table".to_string());
    };
    let Some(tui) = tui_item.as_table() else {
        return Err("[tui] is not a table".to_string());
    };

    let actual_items = extract_status_line(tui);
    let actual_colors = tui
        .get("status_line_use_colors")
        .and_then(|item| item.as_bool());

    let mut diffs = Vec::new();
    match actual_items {
        Some(actual) if actual == spec.items => {}
        Some(actual) => diffs.push(format!(
            "tui.status_line differs (found {:?}, expected {:?})",
            actual, spec.items
        )),
        None => diffs.push("tui.status_line is missing or not a string array".to_string()),
    }

    if actual_colors != Some(spec.use_colors) {
        diffs.push(format!(
            "tui.status_line_use_colors differs (found {:?}, expected {})",
            actual_colors, spec.use_colors
        ));
    }

    if diffs.is_empty() {
        Ok(())
    } else {
        Err(diffs.join("; "))
    }
}

/// Surgically update `doc["tui"]["status_line"]` and
/// `doc["tui"]["status_line_use_colors"]`. Returns `Ok(true)` if the document
/// was modified, or `Ok(false)` if it already matched `spec` exactly.
pub fn apply_to_document(
    doc: &mut DocumentMut,
    spec: &CodexStatusLine,
) -> Result<bool, &'static str> {
    if check_document(doc, spec).is_ok() {
        return Ok(false);
    }

    if doc.get("tui").is_none() {
        let mut tui = Table::new();
        tui.set_implicit(false);
        doc["tui"] = Item::Table(tui);
    }

    let Some(tui) = doc["tui"].as_table_mut() else {
        return Err("tui is not a table");
    };
    tui.set_implicit(false);

    if extract_status_line(tui).as_deref() != Some(spec.items.as_slice()) {
        let indent = detect_array_indent(tui).unwrap_or_else(|| "    ".to_string());
        let mut new_val = Value::Array(build_multiline_array(&spec.items, &indent));
        preserve_value_decor(tui.get("status_line"), &mut new_val);
        tui["status_line"] = Item::Value(new_val);
    }

    if tui
        .get("status_line_use_colors")
        .and_then(|item| item.as_bool())
        != Some(spec.use_colors)
    {
        let mut new_val = Value::from(spec.use_colors);
        preserve_value_decor(tui.get("status_line_use_colors"), &mut new_val);
        tui["status_line_use_colors"] = Item::Value(new_val);
    }
    Ok(true)
}

fn preserve_value_decor(existing: Option<&Item>, new_val: &mut Value) {
    if let Some(old) = existing.and_then(|item| item.as_value()) {
        let old_decor = old.decor();
        if let Some(prefix) = old_decor.prefix() {
            new_val.decor_mut().set_prefix(prefix.clone());
        }
        if let Some(suffix) = old_decor.suffix() {
            new_val.decor_mut().set_suffix(suffix.clone());
        }
    }
}

/// Load, inspect, or atomically update a Codex `config.toml` file on disk.
pub fn sync_codex_config(
    config: &Config,
    target: &Path,
    dry_run: bool,
    check: bool,
    out: &mut impl Write,
) -> Result<SyncOutcome, CodexError> {
    let spec = build_codex_status_line(config);
    let (mut doc, existed) = load_codex_document(target)?;

    if check {
        return match check_document(&doc, &spec) {
            Ok(()) => Ok(SyncOutcome::UpToDate(target.to_path_buf())),
            Err(reason) => Ok(SyncOutcome::Drifted(reason)),
        };
    }

    let changed = apply_to_document(&mut doc, &spec).map_err(|_| CodexError::InvalidTuiTable {
        path: target.to_path_buf(),
    })?;

    if dry_run {
        out.write_all(doc.to_string().as_bytes())
            .map_err(|err| CodexError::Io {
                path: target.to_path_buf(),
                err,
            })?;
        return Ok(SyncOutcome::DryRun);
    }

    if !changed && existed {
        return Ok(SyncOutcome::UpToDate(target.to_path_buf()));
    }

    atomic_write_file(target, doc.to_string().as_bytes(), existed)?;
    Ok(SyncOutcome::Updated(target.to_path_buf()))
}

/// Load a Codex `config.toml` document if present, or return an empty document
/// if the file does not exist yet.
pub fn load_codex_document(path: &Path) -> Result<(DocumentMut, bool), CodexError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok((DocumentMut::new(), false));
        }
        Err(err) => {
            return Err(CodexError::Io {
                path: path.to_path_buf(),
                err,
            });
        }
    };

    let mut content = String::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|err| CodexError::Io {
            path: path.to_path_buf(),
            err,
        })?;
    if content.len() as u64 > MAX_CONFIG_BYTES {
        return Err(CodexError::TooLarge {
            path: path.to_path_buf(),
            max_bytes: MAX_CONFIG_BYTES,
        });
    }

    let doc = content
        .parse::<DocumentMut>()
        .map_err(|err| CodexError::Parse {
            path: path.to_path_buf(),
            err,
        })?;
    Ok((doc, true))
}

fn extract_status_line(tui: &Table) -> Option<Vec<String>> {
    let array = tui.get("status_line")?.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for val in array.iter() {
        out.push(val.as_str()?.to_string());
    }
    Some(out)
}

fn detect_array_indent(tui: &Table) -> Option<String> {
    let array = tui.get("status_line")?.as_array()?;
    let first = array.iter().next()?;
    let prefix = first.decor().prefix()?.as_str()?;
    let after_nl = prefix.rsplit('\n').next()?;
    if !after_nl.is_empty() && after_nl.chars().all(|c| c == ' ' || c == '\t') {
        Some(after_nl.to_string())
    } else {
        None
    }
}

fn build_multiline_array(items: &[String], indent: &str) -> Array {
    let mut arr = Array::new();
    if items.is_empty() {
        return arr;
    }
    for item in items {
        let mut val = Formatted::new(item.clone());
        val.decor_mut().set_prefix(format!("\n{indent}"));
        arr.push_formatted(Value::String(val));
    }
    arr.set_trailing_comma(true);
    arr.set_trailing("\n");
    arr
}

fn atomic_write_file(target: &Path, bytes: &[u8], copy_perms: bool) -> Result<(), CodexError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| CodexError::Io {
        path: parent.to_path_buf(),
        err,
    })?;

    let existing_perms = if copy_perms {
        fs::metadata(target).ok().map(|m| m.permissions())
    } else {
        None
    };

    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");

    let mut tmp_path = PathBuf::new();
    let mut tmp_file = None;
    for _ in 0..64 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.hudr-tmp-{pid}-{seq}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(f) => {
                tmp_path = candidate;
                tmp_file = Some(f);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(CodexError::Io {
                    path: candidate,
                    err,
                });
            }
        }
    }

    let mut file = tmp_file.ok_or_else(|| CodexError::Io {
        path: target.to_path_buf(),
        err: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary file for atomic sync",
        ),
    })?;

    let write_res = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Some(perms) = existing_perms {
            let _ = fs::set_permissions(&tmp_path, perms);
        }
        Ok(())
    })();

    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(CodexError::Io {
            path: tmp_path,
            err,
        });
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CodexError::Io {
            path: target.to_path_buf(),
            err,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOTFILES_CODEX_FIXTURE: &str = r#"# Codex user configuration
model = "gpt-5.4"
model_reasoning_effort = "xhigh"

# Ollama profile
[profiles.ollama]
model_provider = "ollama"
model = "qwen3-coder"

[tui]
status_line = [
    "model-with-reasoning",
    "current-dir",
    "git-branch",
    "total-input-tokens",
    "total-output-tokens",
    "context-used",
    "context-window-size",
]
status_line_use_colors = true

[tui.model_availability_nux]
dismissed = true

[projects."/home/user/work"]
trust_level = "trusted"

[mcp_servers.blender]
command = "uvx"
args = ["blender-mcp"]
"#;

    #[test]
    fn default_config_matches_dotfiles_codex_status_line_byte_for_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("config.toml");
        fs::write(&target, DOTFILES_CODEX_FIXTURE).unwrap();

        let cfg = Config::default();
        let spec = build_codex_status_line(&cfg);
        assert_eq!(
            spec.items,
            vec![
                "model-with-reasoning",
                "current-dir",
                "git-branch",
                "total-input-tokens",
                "total-output-tokens",
                "context-used",
                "context-window-size",
            ]
        );
        assert!(spec.use_colors);
        assert_eq!(
            spec.omitted,
            vec![SegmentId::Subagents, SegmentId::Background]
        );

        let mut out = Vec::new();
        let outcome = sync_codex_config(&cfg, &target, false, false, &mut out).unwrap();
        assert_eq!(outcome, SyncOutcome::UpToDate(target.clone()));
        assert_eq!(fs::read_to_string(&target).unwrap(), DOTFILES_CODEX_FIXTURE);
    }

    #[test]
    fn check_fails_on_drift_and_sync_preserves_comments_and_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("config.toml");
        fs::write(&target, DOTFILES_CODEX_FIXTURE).unwrap();

        let cfg = Config::parse_str(
            r#"
            [layout]
            left = ["dir", "git", "model", "effort", "cost"]
            [segments.cost]
            enabled = true
            [codex]
            show_branch_changes = true
            combine_model_reasoning = false
            "#,
            None,
        )
        .unwrap();

        let mut out = Vec::new();
        let check_before = sync_codex_config(&cfg, &target, false, true, &mut out).unwrap();
        assert!(matches!(check_before, SyncOutcome::Drifted(_)));

        let sync_res = sync_codex_config(&cfg, &target, false, false, &mut out).unwrap();
        assert_eq!(sync_res, SyncOutcome::Updated(target.clone()));

        let check_after = sync_codex_config(&cfg, &target, false, true, &mut out).unwrap();
        assert_eq!(check_after, SyncOutcome::UpToDate(target.clone()));

        let updated = fs::read_to_string(&target).unwrap();
        assert!(updated.contains("# Ollama profile"));
        assert!(updated.contains("[projects.\"/home/user/work\"]"));
        assert!(updated.contains("[mcp_servers.blender]"));
        assert!(updated.contains("\"branch-changes\""));
        assert!(updated.contains("\"provider\""));
        assert!(updated.contains("\"model\""));
        assert!(updated.contains("\"reasoning\""));
        assert!(updated.contains("\"estimated-thread-cost\""));
    }

    #[test]
    fn print_flags_and_dry_run_do_not_touch_disk() {
        let cfg = Config::default();
        let spec = build_codex_status_line(&cfg);
        let flags = format_cli_flags(&spec);
        assert!(flags.contains(
            "-c 'tui.status_line=[\"model-with-reasoning\",\"current-dir\",\"git-branch\""
        ));
        assert!(flags.contains("-c 'tui.status_line_use_colors=true'"));

        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("new-codex.toml");
        let mut out = Vec::new();
        let res = sync_codex_config(&cfg, &missing, true, false, &mut out).unwrap();
        assert_eq!(res, SyncOutcome::DryRun);
        assert!(!missing.exists(), "dry-run must not create target file");
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("[tui]"));
        assert!(printed.contains("status_line_use_colors = true"));
    }

    #[test]
    fn handles_implicit_tui_table_invalid_tui_empty_items_and_preserves_decor() {
        // 1. Implicit [tui] table (only subtable present) must emit explicit [tui] header.
        let mut doc = "[tui.model_availability_nux]\ndismissed = true\n"
            .parse::<DocumentMut>()
            .unwrap();
        let cfg = Config::default();
        let spec = build_codex_status_line(&cfg);
        assert!(apply_to_document(&mut doc, &spec).unwrap());
        let rendered = doc.to_string();
        assert!(
            rendered.contains("[tui]\n"),
            "explicit [tui] header must be emitted: {rendered:?}"
        );
        let reparsed = rendered.parse::<DocumentMut>().unwrap();
        assert!(check_document(&reparsed, &spec).is_ok());

        // 2. Non-table `tui = "bad"` returns InvalidTuiTable error.
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join("bad-tui.toml");
        fs::write(&bad, "tui = \"bad\"\n").unwrap();
        let mut out = Vec::new();
        let err = sync_codex_config(&cfg, &bad, false, false, &mut out).unwrap_err();
        assert!(matches!(err, CodexError::InvalidTuiTable { .. }));

        // 3. Empty status_line = [] round-trips cleanly.
        let empty_cfg = Config::parse_str("[layout]\nleft = []\nright = []\n", None).unwrap();
        let empty_spec = build_codex_status_line(&empty_cfg);
        assert!(empty_spec.items.is_empty());
        let snippet = format_toml_snippet(&empty_spec);
        assert!(snippet.contains("status_line = []"));
        let empty_doc = snippet.parse::<DocumentMut>().unwrap();
        assert!(check_document(&empty_doc, &empty_spec).is_ok());

        // 4. Inline comment decor and 2-space indent are preserved on partial update.
        let input = "[tui]\nstatus_line = [\n  \"current-dir\",\n]\nstatus_line_use_colors = false # keep comment\n";
        let mut decor_doc = input.parse::<DocumentMut>().unwrap();
        assert!(apply_to_document(&mut decor_doc, &spec).unwrap());
        let decor_out = decor_doc.to_string();
        assert!(
            decor_out.contains("  \"current-dir\","),
            "2-space indent should be preserved: {decor_out:?}"
        );
        assert!(
            decor_out.contains("status_line_use_colors = true # keep comment"),
            "inline comment should be preserved: {decor_out:?}"
        );
    }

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
