//! TOML configuration loading, defaults, and validation for `hudr`.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{
    Path,
    PathBuf,
};

use serde::{
    Deserialize,
    Serialize,
};

use crate::git::GitOptions;
use crate::state::{
    HarnessKind,
    IngestOptions,
};
use crate::theme::{
    ColorError,
    ColorMode,
    ColorSpec,
    IconMode,
    Palette,
    ThemePreset,
};

mod layout;
mod lenient;
mod overrides;
mod palette;
mod segments;

pub use layout::{
    LayoutConfig,
    LayoutLine,
    LayoutMode,
    LayoutPreset,
};
pub use overrides::ConfigOverrides;
pub use palette::{
    PaletteOverrides,
    resolve_color,
};
pub use segments::{
    CommonSegmentConfig,
    ContextSegmentConfig,
    DirSegmentConfig,
    DirStyle,
    EffortSegmentConfig,
    GitSegmentConfig,
    ModelSegmentConfig,
    QuotaGauge,
    QuotaSegmentConfig,
    SegmentsConfig,
    SimpleSegmentConfig,
    SubagentsSegmentConfig,
};

pub(crate) const CONFIG_MAX_BYTES: u64 = 256 * 1024;

/// Where a loaded [`Config`] originated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// No file was found, or no path was given.
    Defaults,
    /// `config.toml`, or `layout.toml` where only that one exists.
    File(PathBuf),
}

/// Errors produced while loading or validating `config.toml` or a sibling
/// `layout.toml`, or while merging a caller's table with
/// [`Config::apply_value`].
#[derive(Debug)]
pub enum ConfigError {
    /// A file that exists cannot be read, or is not UTF-8.
    Io { path: PathBuf, err: std::io::Error },
    /// Not TOML, an unknown key, or a value its key cannot hold.
    Parse { path: PathBuf, err: toml::de::Error },
    /// A percentage out of range or in conflict with another, a file that is too
    /// large, or a caller's table that does not fit the config's shape. `path`
    /// is `None` where the config did not come from a file.
    Invalid {
        path: Option<PathBuf>,
        message: String,
    },
    /// A color that does not resolve.
    Color {
        path: Option<PathBuf>,
        err: ConfigColorError,
    },
    /// The config with a caller's table merged in does not parse.
    Override { err: toml::de::Error },
    /// The config a caller's table is merged into has no TOML form.
    Serialize { err: toml::ser::Error },
}

impl ConfigError {
    /// Path of the file that caused this error, if any.
    #[cfg(feature = "cli")]
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Io { path, .. } | Self::Parse { path, .. } => Some(path.as_path()),
            Self::Invalid { path, .. } | Self::Color { path, .. } => path.as_deref(),
            Self::Override { .. } | Self::Serialize { .. } => None,
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, err } => write!(f, "failed to read {}: {err}", path.display()),
            Self::Parse { path, err } => write!(f, "invalid TOML in {}: {err}", path.display()),
            Self::Invalid {
                path: Some(p),
                message,
            } => write!(f, "invalid configuration in {}: {message}", p.display()),
            Self::Invalid {
                path: None,
                message,
            } => write!(f, "invalid configuration: {message}"),
            Self::Color { path: Some(p), err } => {
                write!(f, "invalid configuration in {}: {err}", p.display())
            }
            Self::Color { path: None, err } => write!(f, "invalid configuration: {err}"),
            Self::Override { err } => write!(f, "invalid configuration: {err}"),
            Self::Serialize { err } => write!(
                f,
                "invalid configuration: cannot serialize the config being overridden: {err}"
            ),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { err, .. } => Some(err),
            Self::Parse { err, .. } | Self::Override { err } => Some(err),
            Self::Color { err, .. } => Some(err),
            Self::Serialize { err } => Some(err),
            Self::Invalid { .. } => None,
        }
    }
}

/// A color in the config that does not resolve, with the key that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigColorError {
    /// The key's full path, such as `palette.dir_fg` or `segments.git.bg`.
    pub key: String,
    pub err: ColorError,
}

impl fmt::Display for ConfigColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.err)
    }
}

impl std::error::Error for ConfigColorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.err)
    }
}

/// Built-in statusline segment identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentId {
    Dir,
    Git,
    TokensIn,
    TokensOut,
    Context,
    Model,
    Effort,
    Subagents,
    /// Background commands still running; hidden at zero.
    Background,
    /// The payload's `task_count`; hidden at zero.
    Tasks,
    /// What is left of each rate limit.
    Quota,
    Cost,
    /// The session's name or title.
    Session,
    Sandbox,
    Vim,
    /// The payload's `cycle_mode`, else its `agent_state`.
    Mode,
    /// Time to first token.
    Ttft,
}

impl SegmentId {
    /// Canonical TOML snake_case name for this segment.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dir => "dir",
            Self::Git => "git",
            Self::TokensIn => "tokens_in",
            Self::TokensOut => "tokens_out",
            Self::Context => "context",
            Self::Model => "model",
            Self::Effort => "effort",
            Self::Subagents => "subagents",
            Self::Background => "background",
            Self::Tasks => "tasks",
            Self::Quota => "quota",
            Self::Cost => "cost",
            Self::Session => "session",
            Self::Sandbox => "sandbox",
            Self::Vim => "vim",
            Self::Mode => "mode",
            Self::Ttft => "ttft",
        }
    }
}

/// Root `~/.config/hudr/config.toml` configuration.
///
/// Every field has a built-in default, so a table names only what it changes.
/// Values are layered: a caller's table (see [`Config::apply_value`]) wins over
/// the loaded config file, which wins over the built-in defaults.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub theme: ThemePreset,
    pub icons: IconMode,
    pub color: ColorMode,
    /// Text between two segments on the same side of a line.
    pub separator: String,
    pub layout: LayoutConfig,
    /// Colors that replace the theme's.
    pub palette: PaletteOverrides,
    pub segments: SegmentsConfig,
    pub codex: CodexConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: ThemePreset::Tokyonight,
            icons: IconMode::Nerd,
            color: ColorMode::Auto,
            separator: " | ".to_string(),
            layout: LayoutConfig::default(),
            palette: PaletteOverrides::default(),
            segments: SegmentsConfig::default(),
            codex: CodexConfig::default(),
        }
    }
}

impl Config {
    /// Load configuration from `path` if present, or return embedded defaults
    /// when `path` is `None` or neither `path` nor a sibling `layout.toml`
    /// exists (without writing anything).
    ///
    /// When `path` is `Some(p)` and `p` is not itself named `layout.toml`
    /// (case-insensitively), a sibling `layout.toml` in the same directory is
    /// loaded if present and replaces [`Config::layout`] — even when `p` does
    /// not exist, in which case defaults are layered with `layout.toml` and
    /// [`ConfigSource::File`] names `layout.toml`.
    ///
    /// # Errors
    ///
    /// For either file: [`ConfigError::Io`] if it exists but cannot be read,
    /// [`ConfigError::Parse`] if it is not a valid config and
    /// [`ConfigError::Invalid`] if it is too large. Otherwise what
    /// [`Config::validate`] returns.
    pub fn load_from(path: Option<&Path>) -> Result<(Self, ConfigSource), ConfigError> {
        let Some(p) = path else {
            return Ok((Self::default(), ConfigSource::Defaults));
        };

        let (mut cfg, mut source, validate_path) = match read_bounded_file(p)? {
            Some(content) => {
                let parsed: Self = toml::from_str(&content).map_err(|err| ConfigError::Parse {
                    path: p.to_path_buf(),
                    err,
                })?;
                (parsed, ConfigSource::File(p.to_path_buf()), Some(p))
            }
            None => (Self::default(), ConfigSource::Defaults, None),
        };

        let mut layout_override_path = None;
        if let Some(layout_path) = sibling_layout_path(p)
            && let Some(layout_content) = read_bounded_file(&layout_path)?
        {
            cfg.layout = parse_layout(&layout_content, &layout_path)?;
            if matches!(source, ConfigSource::Defaults) {
                source = ConfigSource::File(layout_path.clone());
            }
            layout_override_path = Some(layout_path);
        }

        if validate_path.is_some() || layout_override_path.is_some() {
            cfg.validate(validate_path.or(layout_override_path.as_deref()))?;
        }
        Ok((cfg, source))
    }

    /// Parse and validate a TOML config string. `path` is only named in errors.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Parse`] if `input` is not a valid config, with `<memory>`
    /// for a `path` of `None`. Otherwise what [`Config::validate`] returns.
    pub fn parse_str(input: &str, path: Option<&Path>) -> Result<Self, ConfigError> {
        let cfg: Self = toml::from_str(input).map_err(|err| ConfigError::Parse {
            path: path.map_or_else(|| PathBuf::from("<memory>"), Path::to_path_buf),
            err,
        })?;
        cfg.validate(path)?;
        Ok(cfg)
    }

    /// Validate semantic constraints and every configured color value.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Color`] for a color that does not resolve and
    /// [`ConfigError::Invalid`] for any other value, each with `path`.
    pub fn validate(&self, path: Option<&Path>) -> Result<(), ConfigError> {
        self.check_context_percents()
            .and_then(|()| self.check_context_order().map_err(InvalidValue::Order))
            .and_then(|()| self.check_quota_percents())
            .and_then(|()| self.check_quota_order().map_err(InvalidValue::Order))
            .and_then(|()| self.check_colors())
            .map_err(|err| {
                let path = path.map(Path::to_path_buf);
                match err {
                    InvalidValue::Color(err) => ConfigError::Color { path, err },
                    err => ConfigError::Invalid {
                        path,
                        message: err.to_string(),
                    },
                }
            })
    }

    fn check_context_percents(&self) -> Result<(), InvalidValue> {
        let ctx = &self.segments.context;
        check_percent("segments.context.warn_percent", ctx.warn_percent)?;
        check_percent("segments.context.critical_percent", ctx.critical_percent)
    }

    fn check_context_order(&self) -> Result<(), OutOfOrder> {
        let ctx = &self.segments.context;
        check_order(
            "segments.context",
            ("warn_percent", ctx.warn_percent),
            ("critical_percent", ctx.critical_percent),
        )
    }

    fn check_quota_percents(&self) -> Result<(), InvalidValue> {
        let q = &self.segments.quota;
        check_percent("segments.quota.show_below_percent", q.show_below_percent)?;
        check_percent(
            "segments.quota.warn_remaining_percent",
            q.warn_remaining_percent,
        )?;
        check_percent(
            "segments.quota.critical_remaining_percent",
            q.critical_remaining_percent,
        )
    }

    fn check_quota_order(&self) -> Result<(), OutOfOrder> {
        let q = &self.segments.quota;
        check_order(
            "segments.quota",
            ("critical_remaining_percent", q.critical_remaining_percent),
            ("warn_remaining_percent", q.warn_remaining_percent),
        )
    }

    fn check_colors(&self) -> Result<(), InvalidValue> {
        self.resolve_palette()
            .and_then(|_| self.validate_segment_colors())
            .map_err(InvalidValue::Color)
    }

    fn validate_segment_colors(&self) -> Result<(), ConfigColorError> {
        let base = Palette::for_preset(self.theme);
        let check = |segment: &str, field: &str, c: &Option<ColorSpec>| {
            if let Some(spec) = c {
                spec.resolve(&base).map_err(|err| ConfigColorError {
                    key: format!("segments.{segment}.{field}"),
                    err,
                })?;
            }
            Ok(())
        };

        for (name, common) in [
            ("dir", &self.segments.dir.common),
            ("git", &self.segments.git.common),
            ("tokens_in", &self.segments.tokens_in.common),
            ("tokens_out", &self.segments.tokens_out.common),
            ("model", &self.segments.model.common),
            ("effort", &self.segments.effort.common),
            ("subagents", &self.segments.subagents.common),
            ("background", &self.segments.background.common),
            ("tasks", &self.segments.tasks.common),
            ("quota", &self.segments.quota.common),
            ("cost", &self.segments.cost.common),
            ("session", &self.segments.session.common),
            ("sandbox", &self.segments.sandbox.common),
            ("vim", &self.segments.vim.common),
            ("mode", &self.segments.mode.common),
            ("ttft", &self.segments.ttft.common),
        ] {
            check(name, "fg", &common.fg)?;
            check(name, "bg", &common.bg)?;
        }

        let ctx = &self.segments.context;
        for (field, c) in [
            ("filled_bg", &ctx.filled_bg),
            ("filled_fg", &ctx.filled_fg),
            ("warn_bg", &ctx.warn_bg),
            ("warn_fg", &ctx.warn_fg),
            ("critical_bg", &ctx.critical_bg),
            ("critical_fg", &ctx.critical_fg),
            ("empty_bg", &ctx.empty_bg),
            ("empty_fg", &ctx.empty_fg),
        ] {
            check("context", field, c)?;
        }
        Ok(())
    }

    /// Build [`IngestOptions`] derived from this configuration and an optional
    /// explicit CLI harness override.
    pub fn ingest_options(&self, harness_override: Option<HarnessKind>) -> IngestOptions {
        let effort_active = self.segments.effort.common.enabled
            && self.layout.all_segments().any(|s| s == SegmentId::Effort);
        IngestOptions {
            harness_override,
            strip_effort_suffix: self.segments.model.strip_effort_suffix && effort_active,
            git: GitOptions {
                detached: self.segments.git.detached,
                show_state: self.segments.git.show_state,
            },
        }
    }
}

fn read_bounded_file(path: &Path) -> Result<Option<String>, ConfigError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                err,
            });
        }
    };
    let mut content = String::new();
    file.take(CONFIG_MAX_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|err| ConfigError::Io {
            path: path.to_path_buf(),
            err,
        })?;
    if content.len() as u64 > CONFIG_MAX_BYTES {
        return Err(ConfigError::Invalid {
            path: Some(path.to_path_buf()),
            message: format!("file exceeds maximum size of {CONFIG_MAX_BYTES} bytes"),
        });
    }
    Ok(Some(content))
}

/// Sibling `layout.toml` beside `config_path`, or `None` when `config_path`
/// itself is named `layout.toml` (case-insensitively, for case-insensitive
/// filesystems) or has no file name.
pub(crate) fn sibling_layout_path(config_path: &Path) -> Option<PathBuf> {
    let name = config_path.file_name()?;
    if name
        .to_str()
        .is_some_and(|n| n.eq_ignore_ascii_case("layout.toml"))
    {
        return None;
    }
    Some(config_path.with_file_name("layout.toml"))
}

/// The `[layout]` table a sibling `layout.toml` holds at its root.
fn parse_layout(input: &str, path: &Path) -> Result<LayoutConfig, ConfigError> {
    toml::from_str(input).map_err(|err| ConfigError::Parse {
        path: path.to_path_buf(),
        err,
    })
}

/// A value of the right type that a config cannot hold. Its text starts with
/// the key.
#[derive(Debug)]
enum InvalidValue {
    Percent { key: &'static str, val: f64 },
    Order(OutOfOrder),
    Color(ConfigColorError),
}

impl fmt::Display for InvalidValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Percent { key, val } => {
                write!(f, "{key} ({val}) must be between 0.0 and 100.0")
            }
            Self::Order(err) => write!(f, "{err}"),
            Self::Color(err) => write!(f, "{err}"),
        }
    }
}

/// Two percentages in `table` that do not fit together: `key` is above
/// `max_key`. Each may be fine alone.
#[derive(Debug)]
struct OutOfOrder {
    table: &'static str,
    key: &'static str,
    val: f64,
    max_key: &'static str,
    max_val: f64,
}

impl fmt::Display for OutOfOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            table,
            key,
            val,
            max_key,
            max_val,
        } = self;
        write!(
            f,
            "{table}.{key} ({val}) cannot exceed {max_key} ({max_val})"
        )
    }
}

fn check_percent(key: &'static str, val: f64) -> Result<(), InvalidValue> {
    if !val.is_finite() || !(0.0..=100.0).contains(&val) {
        return Err(InvalidValue::Percent { key, val });
    }
    Ok(())
}

fn check_order(
    table: &'static str,
    (key, val): (&'static str, f64),
    (max_key, max_val): (&'static str, f64),
) -> Result<(), OutOfOrder> {
    if val > max_val {
        return Err(OutOfOrder {
            table,
            key,
            val,
            max_key,
            max_val,
        });
    }
    Ok(())
}

/// What `hudr codex` puts in Codex's own status line (`[codex]`). Codex draws
/// that line itself, from a list of its built-in items.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodexConfig {
    /// `None` follows [`Config::color`]: colors unless it is
    /// [`ColorMode::Never`].
    pub use_colors: Option<bool>,
    /// One item for the model with its effort, where both segments are shown,
    /// in place of one each. The provider's item is then left out too.
    pub combine_model_reasoning: bool,
    /// Add Codex's `branch-changes` item after the branch.
    pub show_branch_changes: bool,
    /// Write [`Self::quota_items`] for the `quota` segment, which is otherwise
    /// left out.
    pub include_quota: bool,
    /// Write Codex's `task-progress` item for the `tasks` segment, which is
    /// otherwise left out.
    pub include_tasks: bool,
    /// The Codex items that stand for the `context` segment, in order. The
    /// names are not checked.
    pub context_items: Vec<String>,
    /// The Codex items that stand for the `quota` segment, in order. The names
    /// are not checked.
    pub quota_items: Vec<String>,
}

impl Default for CodexConfig {
    fn default() -> Self {
        Self {
            use_colors: None,
            combine_model_reasoning: true,
            show_branch_changes: false,
            include_quota: false,
            include_tasks: false,
            context_items: vec![
                "context-used".to_string(),
                "context-window-size".to_string(),
            ],
            quota_items: vec!["five-hour-limit".to_string(), "weekly-limit".to_string()],
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    #[test]
    fn missing_config_file_returns_tokyonight_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("nope.toml");
        let (cfg, src) = Config::load_from(Some(&missing)).unwrap();
        assert_eq!(src, ConfigSource::Defaults);
        assert_eq!(cfg.theme, ThemePreset::Tokyonight);
        assert_eq!(cfg.icons, IconMode::Nerd);
    }

    #[test]
    fn unknown_key_and_invalid_ranges_are_rejected() {
        let bad_key = Config::parse_str("not_a_real_key = 1\n", None);
        assert!(bad_key.is_err());

        let bad_seg_key = Config::parse_str("[segments.dir]\nbogus = 1\n", None);
        assert!(bad_seg_key.is_err());

        let bad_simple_key = Config::parse_str("[segments.cost]\nbogus = 1\n", None);
        assert!(bad_simple_key.is_err());

        let removed_key =
            Config::parse_str("[segments.effort]\nclaude_settings_fallback = true\n", None)
                .unwrap_err();
        assert!(
            removed_key
                .to_string()
                .contains("unknown field `claude_settings_fallback`"),
            "error should name the removed key: {removed_key}"
        );

        let bad_hex = Config::parse_str("[segments.dir]\nfg = \"#nothex\"\n", None).unwrap_err();
        assert!(
            bad_hex.to_string().contains("segments.dir.fg"),
            "error should name offending key: {bad_hex}"
        );

        let bad_palette =
            Config::parse_str("[palette]\nseparator_fg = \"#xyz\"\n", None).unwrap_err();
        assert!(
            bad_palette.to_string().contains("palette.separator_fg"),
            "error should name offending palette key: {bad_palette}"
        );

        let inverted_ctx = Config::parse_str(
            "[segments.context]\nwarn_percent = 90.0\ncritical_percent = 70.0\n",
            None,
        );
        assert!(inverted_ctx.is_err());

        let inverted_quota = Config::parse_str(
            "[segments.quota]\nwarn_remaining_percent = 10.0\ncritical_remaining_percent = 30.0\n",
            None,
        );
        assert!(inverted_quota.is_err());
    }

    #[test]
    fn load_from_reports_parse_and_size_errors() {
        let tmp = tempfile::tempdir().unwrap();

        let bad_toml = tmp.path().join("bad.toml");
        std::fs::write(&bad_toml, "theme = [not valid\n").unwrap();
        assert!(matches!(
            Config::load_from(Some(&bad_toml)),
            Err(ConfigError::Parse { .. })
        ));

        let huge_toml = tmp.path().join("huge.toml");
        let oversize = "#".repeat((CONFIG_MAX_BYTES as usize) + 16);
        std::fs::write(&huge_toml, oversize).unwrap();
        let err = Config::load_from(Some(&huge_toml)).unwrap_err();
        assert!(
            matches!(err, ConfigError::Invalid { .. }),
            "expected Invalid for oversized config, got {err:?}"
        );
    }

    #[test]
    fn a_config_error_has_the_error_it_wraps_as_its_source() {
        let tmp = tempfile::tempdir().unwrap();

        let io = Config::load_from(Some(tmp.path())).unwrap_err();
        assert!(matches!(io, ConfigError::Io { .. }), "{io:?}");
        assert!(io.source().unwrap().is::<std::io::Error>());

        let parse = Config::parse_str("theme = [\n", None).unwrap_err();
        assert!(matches!(parse, ConfigError::Parse { .. }), "{parse:?}");
        assert!(parse.source().unwrap().is::<toml::de::Error>());

        let color = Config::parse_str("[palette]\ndir_fg = \"#abc\"\n", None).unwrap_err();
        assert!(matches!(color, ConfigError::Color { .. }), "{color:?}");
        let source = color.source().unwrap();
        let expected = ConfigColorError {
            key: "palette.dir_fg".into(),
            err: ColorError::Hex { raw: "#abc".into() },
        };
        assert_eq!(source.downcast_ref(), Some(&expected));
        assert_eq!(source.source().unwrap().downcast_ref(), Some(&expected.err));

        let invalid =
            Config::parse_str("[segments.context]\nwarn_percent = 101.0\n", None).unwrap_err();
        assert!(invalid.source().is_none(), "{invalid:?}");
    }

    #[test]
    fn a_bad_color_is_reported_with_the_key_that_holds_it() {
        const SEGMENTS: &str = "dir git tokens_in tokens_out model effort subagents background \
            tasks quota cost session sandbox vim mode ttft";
        const CONTEXT: &str = "filled_bg filled_fg warn_bg warn_fg critical_bg critical_fg \
            empty_bg empty_fg";
        const PALETTE: &str = "separator provider dir git tokens_in tokens_out model effort \
            subagents background tasks quota cost session sandbox vim mode ttft";

        let mut keys = Vec::new();
        for segment in SEGMENTS.split_whitespace() {
            keys.push((format!("segments.{segment}"), "fg".to_string()));
            keys.push((format!("segments.{segment}"), "bg".to_string()));
        }
        for field in CONTEXT.split_whitespace() {
            keys.push(("segments.context".to_string(), field.to_string()));
        }
        for role in PALETTE.split_whitespace() {
            keys.push(("palette".to_string(), format!("{role}_fg")));
        }

        let path = Path::new("hudr.toml");
        for (table, field) in keys {
            let input = format!("[{table}]\n{field} = \"teal\"\n");
            let what = format!(
                "{table}.{field}: unrecognized color 'teal' \
                 (expected #rrggbb, ansi256:N, 0..=255, or named color)"
            );
            assert_eq!(
                Config::parse_str(&input, Some(path))
                    .unwrap_err()
                    .to_string(),
                format!("invalid configuration in hudr.toml: {what}")
            );
            assert_eq!(
                Config::parse_str(&input, None).unwrap_err().to_string(),
                format!("invalid configuration: {what}")
            );
        }
    }

    /// The table a consumer's own `[hudr]` section would carry.
    pub(super) fn override_table(toml_src: &str) -> toml::Value {
        toml::from_str(toml_src).unwrap()
    }

    #[test]
    fn layout_lines_parse_iterate_and_drive_ingest_options() {
        let cfg = Config::parse_str(
            r#"
            [[layout.lines]]
            left = ["dir", "git"]
            right = ["context"]

            [[layout.lines]]
            left = ["model", "effort"]
            right = ["quota"]
            "#,
            None,
        )
        .unwrap();

        assert_eq!(cfg.layout.lines.len(), 2);
        assert_eq!(
            cfg.layout.all_segments().collect::<Vec<_>>(),
            vec![
                SegmentId::Dir,
                SegmentId::Git,
                SegmentId::Context,
                SegmentId::Model,
                SegmentId::Effort,
                SegmentId::Quota,
            ]
        );
        assert!(cfg.ingest_options(None).strip_effort_suffix);

        // When `lines` is non-empty and omits `effort`, `effort_active` is false
        // even though the unused default `left` still contains `Effort`.
        let no_effort = Config::parse_str(
            r#"
            [[layout.lines]]
            left = ["model", "dir"]
            right = ["context"]
            "#,
            None,
        )
        .unwrap();
        assert!(!no_effort.ingest_options(None).strip_effort_suffix);

        // Unknown fields inside `[[layout.lines]]` are rejected.
        let bad = Config::parse_str("[[layout.lines]]\nbogus = []\n", None).unwrap_err();
        assert!(bad.to_string().contains("bogus"), "{bad}");
    }

    #[test]
    fn sibling_layout_toml_overrides_config_works_alone_and_reports_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        let layout_path = tmp.path().join("layout.toml");

        // 1. Sibling `layout.toml` alone (when `config.toml` does not exist).
        std::fs::write(&layout_path, "preset = \"two-line\"\n").unwrap();
        let (cfg, src) = Config::load_from(Some(&cfg_path)).unwrap();
        assert_eq!(src, ConfigSource::File(layout_path.clone()));
        assert_eq!(cfg.layout.preset, LayoutPreset::TwoLine);
        assert_eq!(cfg.layout.lines.len(), 2);

        // 2. Sibling `layout.toml` overrides `[layout]` in `config.toml`, while
        //    preserving other settings in `config.toml`.
        std::fs::write(
            &cfg_path,
            "theme = \"nord\"\n[layout]\nleft = [\"dir\"]\nright = []\n",
        )
        .unwrap();
        std::fs::write(
            &layout_path,
            "[[lines]]\nleft = [\"model\"]\nright = [\"quota\"]\n",
        )
        .unwrap();
        let (mut cfg, src) = Config::load_from(Some(&cfg_path)).unwrap();
        assert_eq!(src, ConfigSource::File(cfg_path.clone()));
        assert_eq!(cfg.theme, ThemePreset::Nord);
        assert_eq!(
            cfg.layout,
            LayoutConfig {
                lines: vec![LayoutLine {
                    left: vec![SegmentId::Model],
                    right: vec![SegmentId::Quota],
                }],
                ..LayoutConfig::default()
            }
        );

        // 3. `apply_value` applied afterwards still wins over `layout.toml`.
        cfg.apply_value(&override_table(
            "[layout]\nlines = []\nleft = [\"git\"]\nright = [\"context\"]\n",
        ))
        .unwrap();
        assert!(cfg.layout.lines.is_empty());
        assert_eq!(cfg.layout.left, vec![SegmentId::Git]);
        assert_eq!(cfg.layout.right, vec![SegmentId::Context]);

        // 4. Malformed `layout.toml` reports `layout.toml`'s path.
        std::fs::write(&layout_path, "preset = [broken\n").unwrap();
        let err = Config::load_from(Some(&cfg_path)).unwrap_err();
        assert!(
            matches!(err, ConfigError::Parse { ref path, .. } if path == &layout_path),
            "expected Parse naming layout.toml, got {err:?}"
        );

        // 5. Oversized `layout.toml` reports `layout.toml`'s path.
        let oversize = "#".repeat((CONFIG_MAX_BYTES as usize) + 16);
        std::fs::write(&layout_path, oversize).unwrap();
        let err = Config::load_from(Some(&cfg_path)).unwrap_err();
        assert!(
            matches!(err, ConfigError::Invalid { path: Some(ref p), .. } if p == &layout_path),
            "expected Invalid naming layout.toml, got {err:?}"
        );
    }

    #[test]
    fn sibling_layout_path_is_case_insensitive_and_avoids_self_reload() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(sibling_layout_path(&tmp.path().join("layout.toml")), None);
        assert_eq!(sibling_layout_path(&tmp.path().join("Layout.toml")), None);
        assert_eq!(
            sibling_layout_path(&tmp.path().join("config.toml")),
            Some(tmp.path().join("layout.toml"))
        );

        // Loading a file explicitly named `layout.toml` as a full Config must
        // not re-read it as a `LayoutConfig`.
        let layout_as_cfg = tmp.path().join("layout.toml");
        std::fs::write(&layout_as_cfg, "theme = \"nord\"\n").unwrap();
        let (cfg, src) = Config::load_from(Some(&layout_as_cfg)).unwrap();
        assert_eq!(src, ConfigSource::File(layout_as_cfg));
        assert_eq!(cfg.theme, ThemePreset::Nord);
        assert_eq!(cfg.layout, LayoutConfig::default());
    }
}
