//! OpenAI Codex CLI `[tui].status_line` mapping, printing, and surgical
//! `toml_edit` synchronization.

use std::fmt;
use std::fs::File;
use std::io::{
    self,
    Read,
    Write,
};
use std::path::{
    Path,
    PathBuf,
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
    CONFIG_MAX_BYTES,
    Config,
};

mod atomic_write;
mod status_line;

use atomic_write::atomic_write_file;

pub use status_line::{
    CodexStatusLine,
    build_codex_status_line,
};

/// What [`sync_codex_config`] does with the target file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// Create the file, or update it where it differs.
    Write,
    /// `--dry-run`: print the updated TOML and leave the file alone.
    DryRun,
    /// `--check`: report whether the file drifted and leave it alone.
    Check,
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
    /// For a caller to which [`codex_config_path`] gave no path; nothing in
    /// this module returns it.
    ///
    /// [`codex_config_path`]: crate::paths::codex_config_path
    MissingTargetPath,
    /// `path` is the config, its directory or the temporary file beside it.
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
    /// `tui` is something other than a `[tui]` table; an inline table is refused
    /// too.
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

impl std::error::Error for CodexError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { err, .. } => Some(err),
            Self::Parse { err, .. } => Some(err),
            Self::MissingTargetPath | Self::TooLarge { .. } | Self::InvalidTuiTable { .. } => None,
        }
    }
}

/// Error of [`apply_to_document`]: the document's `tui` is not a `[tui]` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TuiNotTableError;

impl fmt::Display for TuiNotTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("tui is not a table")
    }
}

impl std::error::Error for TuiNotTableError {}

/// Format the standalone `[tui]` TOML snippet emitted by `hudr codex print`.
pub fn format_toml_snippet(spec: &CodexStatusLine) -> String {
    let mut doc = DocumentMut::new();
    apply_to_document(&mut doc, spec).expect("an empty document has no `tui` of another type");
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
/// Returns how it drifted, or `None` if it matches.
pub fn check_document(doc: &DocumentMut, spec: &CodexStatusLine) -> Option<String> {
    let Some(tui_item) = doc.get("tui") else {
        return Some("missing [tui] table".to_string());
    };
    let Some(tui) = tui_item.as_table() else {
        return Some("[tui] is not a table".to_string());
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
        None
    } else {
        Some(diffs.join("; "))
    }
}

/// Surgically update `doc["tui"]["status_line"]` and
/// `doc["tui"]["status_line_use_colors"]`. Returns `Ok(true)` if the document
/// was modified, or `Ok(false)` if it already matched `spec` exactly.
///
/// # Errors
///
/// If `tui` is not a table; the document is then unchanged.
pub fn apply_to_document(
    doc: &mut DocumentMut,
    spec: &CodexStatusLine,
) -> Result<bool, TuiNotTableError> {
    if check_document(doc, spec).is_none() {
        return Ok(false);
    }

    if doc.get("tui").is_none() {
        let mut tui = Table::new();
        tui.set_implicit(false);
        doc["tui"] = Item::Table(tui);
    }

    let Some(tui) = doc["tui"].as_table_mut() else {
        return Err(TuiNotTableError);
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

/// Load, inspect, or atomically update a Codex `config.toml` file on disk. On
/// Unix a file it writes gets mode 600, whatever mode the replaced one had.
///
/// # Errors
///
/// What [`load_codex_document`] returns, [`CodexError::InvalidTuiTable`] unless
/// `mode` is [`SyncMode::Check`], which reports that as drift, and
/// [`CodexError::Io`] if replacing the file or writing to `out` fails. The file
/// is then unchanged.
pub fn sync_codex_config(
    config: &Config,
    target: &Path,
    mode: SyncMode,
    out: &mut impl Write,
) -> Result<SyncOutcome, CodexError> {
    let spec = build_codex_status_line(config);
    let existing = load_codex_document(target)?;
    let existed = existing.is_some();
    let mut doc = existing.unwrap_or_default();

    if mode == SyncMode::Check {
        return Ok(match check_document(&doc, &spec) {
            None => SyncOutcome::UpToDate(target.to_path_buf()),
            Some(reason) => SyncOutcome::Drifted(reason),
        });
    }

    let changed = apply_to_document(&mut doc, &spec).map_err(|TuiNotTableError| {
        CodexError::InvalidTuiTable {
            path: target.to_path_buf(),
        }
    })?;

    if mode == SyncMode::DryRun {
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

    atomic_write_file(target, doc.to_string().as_bytes())?;
    Ok(SyncOutcome::Updated(target.to_path_buf()))
}

/// Load a Codex `config.toml` document, or `None` if the file does not exist.
///
/// # Errors
///
/// [`CodexError::Io`] if the file exists but cannot be read,
/// [`CodexError::TooLarge`] if it is over the size limit and
/// [`CodexError::Parse`] if it is not TOML.
pub fn load_codex_document(path: &Path) -> Result<Option<DocumentMut>, CodexError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(CodexError::Io {
                path: path.to_path_buf(),
                err,
            });
        }
    };

    let mut content = String::new();
    file.take(CONFIG_MAX_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|err| CodexError::Io {
            path: path.to_path_buf(),
            err,
        })?;
    if content.len() as u64 > CONFIG_MAX_BYTES {
        return Err(CodexError::TooLarge {
            path: path.to_path_buf(),
            max_bytes: CONFIG_MAX_BYTES,
        });
    }

    let doc = content
        .parse::<DocumentMut>()
        .map_err(|err| CodexError::Parse {
            path: path.to_path_buf(),
            err,
        })?;
    Ok(Some(doc))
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

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;

    use super::*;
    use crate::config::SegmentId;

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
        let outcome = sync_codex_config(&cfg, &target, SyncMode::Write, &mut out).unwrap();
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
        let check_before = sync_codex_config(&cfg, &target, SyncMode::Check, &mut out).unwrap();
        assert!(matches!(check_before, SyncOutcome::Drifted(_)));

        let sync_res = sync_codex_config(&cfg, &target, SyncMode::Write, &mut out).unwrap();
        assert_eq!(sync_res, SyncOutcome::Updated(target.clone()));

        let check_after = sync_codex_config(&cfg, &target, SyncMode::Check, &mut out).unwrap();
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

    #[cfg(unix)]
    #[test]
    fn sync_makes_a_config_it_changes_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        for mode in [0o600, 0o640, 0o644, 0o400] {
            let target = tmp.path().join(format!("{mode:o}.toml"));
            fs::write(&target, "model = \"gpt\"\n").unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(mode)).unwrap();

            let outcome = sync_codex_config(
                &Config::default(),
                &target,
                SyncMode::Write,
                &mut Vec::new(),
            )
            .unwrap();

            assert_eq!(outcome, SyncOutcome::Updated(target.clone()));
            let synced = fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
            assert_eq!(synced, 0o600, "{mode:o} became {synced:o}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_config_that_is_not_written_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("config.toml");
        let drifted = "model = \"gpt\"\n";
        for (content, sync_mode) in [
            (DOTFILES_CODEX_FIXTURE, SyncMode::Write),
            (drifted, SyncMode::DryRun),
            (drifted, SyncMode::Check),
        ] {
            fs::write(&target, content).unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();

            sync_codex_config(&Config::default(), &target, sync_mode, &mut Vec::new()).unwrap();

            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, 0o644, "{mode:o} with {sync_mode:?}");
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                content,
                "{sync_mode:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn sync_creates_a_missing_config_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("config.toml");
        sync_codex_config(
            &Config::default(),
            &target,
            SyncMode::Write,
            &mut Vec::new(),
        )
        .unwrap();
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o600, "created with {mode:o}");
    }

    #[cfg(unix)]
    #[test]
    fn sync_updates_a_read_only_config_and_makes_it_writable_for_its_owner() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("config.toml");
        fs::write(&target, "model = \"gpt\"\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o400)).unwrap();

        sync_codex_config(
            &Config::default(),
            &target,
            SyncMode::Write,
            &mut Vec::new(),
        )
        .unwrap();

        assert!(fs::read_to_string(&target).unwrap().contains("[tui]"));
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o600, "0400 became {mode:o}");
        let left: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "a temporary file was left behind: {left:?}");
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
        let res = sync_codex_config(&cfg, &missing, SyncMode::DryRun, &mut out).unwrap();
        assert_eq!(res, SyncOutcome::DryRun);
        assert!(!missing.exists(), "dry-run must not create target file");
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("[tui]"));
        assert!(printed.contains("status_line_use_colors = true"));
    }

    #[test]
    fn a_codex_error_has_the_error_it_wraps_as_its_source() {
        let tmp = tempfile::tempdir().unwrap();

        let io = load_codex_document(tmp.path()).unwrap_err();
        assert!(matches!(io, CodexError::Io { .. }), "{io:?}");
        assert!(io.source().unwrap().is::<io::Error>());

        let unparsable = tmp.path().join("config.toml");
        fs::write(&unparsable, "[tui\n").unwrap();
        let parse = load_codex_document(&unparsable).unwrap_err();
        assert!(matches!(parse, CodexError::Parse { .. }), "{parse:?}");
        assert!(parse.source().unwrap().is::<toml_edit::TomlError>());
    }

    #[test]
    fn a_tui_that_is_not_a_table_is_refused_and_kept() {
        let spec = build_codex_status_line(&Config::default());
        for input in ["tui = \"bad\"\n", "tui = {}\n", "[[tui]]\n"] {
            let mut doc = input.parse::<DocumentMut>().unwrap();
            assert_eq!(apply_to_document(&mut doc, &spec), Err(TuiNotTableError));
            assert_eq!(doc.to_string(), input);
        }
    }

    #[test]
    fn check_reports_a_missing_config_as_drifted_and_does_not_create_it() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("config.toml");
        assert!(load_codex_document(&missing).unwrap().is_none());

        let mut out = Vec::new();
        let outcome =
            sync_codex_config(&Config::default(), &missing, SyncMode::Check, &mut out).unwrap();

        assert_eq!(
            outcome,
            SyncOutcome::Drifted("missing [tui] table".to_string())
        );
        assert!(out.is_empty());
        assert!(!missing.exists());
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
        assert_eq!(check_document(&reparsed, &spec), None);

        // 2. Non-table `tui = "bad"` returns InvalidTuiTable error.
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join("bad-tui.toml");
        fs::write(&bad, "tui = \"bad\"\n").unwrap();
        let mut out = Vec::new();
        let err = sync_codex_config(&cfg, &bad, SyncMode::Write, &mut out).unwrap_err();
        assert!(matches!(err, CodexError::InvalidTuiTable { .. }));

        // 3. Empty status_line = [] round-trips cleanly.
        let empty_cfg = Config::parse_str("[layout]\nleft = []\nright = []\n", None).unwrap();
        let empty_spec = build_codex_status_line(&empty_cfg);
        assert!(empty_spec.items.is_empty());
        let snippet = format_toml_snippet(&empty_spec);
        assert!(snippet.contains("status_line = []"));
        let empty_doc = snippet.parse::<DocumentMut>().unwrap();
        assert_eq!(check_document(&empty_doc, &empty_spec), None);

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
}
