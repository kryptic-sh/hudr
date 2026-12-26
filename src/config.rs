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
mod limits;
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
    /// exists (without writing anything). [`Config::source_paths`] names both.
    ///
    /// When `path` is `Some(p)` and `p` is not itself named `layout.toml`
    /// (case-insensitively), a sibling `layout.toml` in the same directory is
    /// loaded if present and replaces [`Config::layout`] — even when `p` does
    /// not exist, in which case defaults are layered with `layout.toml`.
    ///
    /// # Errors
    ///
    /// For either file: [`ConfigError::Io`] if it exists but cannot be read,
    /// [`ConfigError::Parse`] if it is not a valid config and
    /// [`ConfigError::Invalid`] if it is too large. Otherwise what
    /// [`Config::validate`] returns.
    pub fn load_from(path: Option<&Path>) -> Result<Self, ConfigError> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let ConfigFiles { config, layout } = ConfigFiles::of(path);

        // The first file found is the one a value that is not valid is blamed on.
        let (mut cfg, mut found) = match read_bounded_file(config)? {
            Some(content) => {
                let parsed: Self = toml::from_str(&content).map_err(|err| ConfigError::Parse {
                    path: config.to_path_buf(),
                    err,
                })?;
                (parsed, Some(config))
            }
            None => (Self::default(), None),
        };
        if let Some(layout) = layout.as_deref()
            && let Some(content) = read_bounded_file(layout)?
        {
            cfg.layout = parse_layout(&content, layout)?;
            found = found.or(Some(layout));
        }

        if found.is_some() {
            cfg.validate(found)?;
        }
        Ok(cfg)
    }

    /// Every file that [`Config::load_from`] and [`Config::load_best_effort`]
    /// look for when given `path`, whether it exists or not: `path` itself and
    /// the sibling `layout.toml`, if one would be loaded. Empty for `None`. This
    /// reads nothing, so it also serves where the load fails.
    ///
    /// Until one of these files changes, appears or disappears, loading `path`
    /// again gives the same config, or the same error. To know when to reload,
    /// compare what reading each file gives, its bytes or the
    /// [kind of error](std::io::Error::kind), with what it gave just before the
    /// load. The files are small, as a load refuses a large one. Their metadata
    /// is not enough: a link can move to another file of the same length and
    /// time, and a file that cannot be reached is not a missing one to a load. A
    /// relative path stays relative to the current directory.
    ///
    /// The path from [`hudr_config_path`] depends on its argument and the
    /// environment, never on which files exist, so no other file can take its
    /// place by appearing.
    ///
    /// [`hudr_config_path`]: crate::paths::hudr_config_path
    pub fn source_paths(path: Option<&Path>) -> Vec<PathBuf> {
        let Some(path) = path else {
            return Vec::new();
        };
        let ConfigFiles { config, layout } = ConfigFiles::of(path);
        std::iter::once(config.to_path_buf())
            .chain(layout)
            .collect()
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

/// The files that make up one config. Both loads and [`Config::source_paths`]
/// take this apart without `..`, so that none can miss a file added here.
pub(crate) struct ConfigFiles<'a> {
    pub(crate) config: &'a Path,
    /// Its table replaces [`Config::layout`].
    pub(crate) layout: Option<PathBuf>,
}

impl<'a> ConfigFiles<'a> {
    /// The files of the config at `config`, which need not exist.
    pub(crate) fn of(config: &'a Path) -> Self {
        Self {
            config,
            layout: sibling_layout_path(config),
        }
    }
}

/// Sibling `layout.toml` beside `config_path`, or `None` when `config_path`
/// itself is named `layout.toml` (case-insensitively, for case-insensitive
/// filesystems) or has no file name.
fn sibling_layout_path(config_path: &Path) -> Option<PathBuf> {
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
        let cfg = Config::load_from(Some(&missing)).unwrap();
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
        let cfg = Config::load_from(Some(&cfg_path)).unwrap();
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
        let mut cfg = Config::load_from(Some(&cfg_path)).unwrap();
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
    fn a_config_named_layout_toml_is_not_read_again_as_its_own_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let layout_as_cfg = tmp.path().join("layout.toml");
        std::fs::write(&layout_as_cfg, "theme = \"nord\"\n").unwrap();
        let cfg = Config::load_from(Some(&layout_as_cfg)).unwrap();
        assert_eq!(cfg.theme, ThemePreset::Nord);
        assert_eq!(cfg.layout, LayoutConfig::default());
    }

    /// What both loads make of the config at `path`, errors included.
    fn load_both(path: &Path) -> (Result<Config, String>, (Config, Vec<String>)) {
        (
            Config::load_from(Some(path)).map_err(|err| err.to_string()),
            Config::load_best_effort(Some(path)),
        )
    }

    /// What reading each of `paths` gives, which [`Config::source_paths`] says to
    /// compare.
    fn read_all(paths: &[PathBuf]) -> Vec<Result<Vec<u8>, std::io::ErrorKind>> {
        paths
            .iter()
            .map(|path| std::fs::read(path).map_err(|err| err.kind()))
            .collect()
    }

    #[test]
    fn the_source_paths_are_the_config_and_its_sibling_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = tmp.path().join("layout.toml");
        // Any file name, and none of the files exists.
        for name in ["config.toml", "mine.toml"] {
            let path = tmp.path().join(name);
            assert_eq!(
                Config::source_paths(Some(&path)),
                [path.clone(), layout.clone()]
            );
        }
        // One that is itself named `layout.toml` has no sibling.
        for name in ["layout.toml", "Layout.TOML"] {
            let path = tmp.path().join(name);
            assert_eq!(Config::source_paths(Some(&path)), [path]);
        }
        assert!(Config::source_paths(None).is_empty());
    }

    #[test]
    fn a_load_changes_with_each_source_path_and_with_no_other_file() {
        // Absent, two valid contents and two that a load refuses.
        const CONFIGS: [Option<&str>; 5] = [
            None,
            Some("theme = \"nord\"\n"),
            Some("theme = \"classic\"\n"),
            Some("theme = [broken\n"),
            Some("bogus = 1\n"),
        ];
        const LAYOUTS: [Option<&str>; 5] = [
            None,
            Some("preset = \"two-line\"\n"),
            Some("left = [\"git\"]\n"),
            Some("left = [broken\n"),
            Some("bogus = 1\n"),
        ];
        fn put(path: &Path, content: Option<&str>) {
            match content {
                Some(content) => std::fs::write(path, content).unwrap(),
                None if path.exists() => std::fs::remove_file(path).unwrap(),
                None => {}
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hudr");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("mine.toml");
        let sources = Config::source_paths(Some(&path));
        let [config, layout] = sources.as_slice() else {
            panic!("{sources:?}");
        };

        for (file, contents, other, other_content) in [
            (config, CONFIGS, layout, None),
            (config, CONFIGS, layout, LAYOUTS[1]),
            (layout, LAYOUTS, config, None),
            (layout, LAYOUTS, config, CONFIGS[1]),
        ] {
            put(other, other_content);
            let mut seen = Vec::new();
            for content in contents {
                put(file, content);
                let loaded = load_both(&path);
                assert_eq!(load_both(&path), loaded);
                // Both loads see every change: from and to a missing file, a
                // valid one and one with a fault.
                let read = read_all(&sources);
                for (seen_read, (strict, best_effort)) in &seen {
                    assert_ne!(&read, seen_read, "{file:?}: {content:?}");
                    assert_ne!(&loaded.0, strict, "{file:?}: {content:?}");
                    assert_ne!(&loaded.1, best_effort, "{file:?}: {content:?}");
                }
                seen.push((read, loaded));
            }
        }

        // Files that a load could take by mistake, beside the sources and in the
        // directory above, with the sources there and gone.
        let strays = [
            dir.join("config.toml"),
            dir.join("hudr.toml"),
            dir.join("mine.layout.toml"),
            tmp.path().join("mine.toml"),
            tmp.path().join("config.toml"),
            tmp.path().join("layout.toml"),
        ];
        for (config_content, layout_content) in [(CONFIGS[1], LAYOUTS[1]), (None, None)] {
            put(config, config_content);
            put(layout, layout_content);
            let loaded = load_both(&path);
            for stray in &strays {
                for content in [Some("left = []\n"), CONFIGS[2], CONFIGS[3], None] {
                    put(stray, content);
                    assert_eq!(load_both(&path), loaded, "{stray:?}: {content:?}");
                }
            }
        }

        // A link moved between two files that only their content tells apart, to
        // itself, which is an error, and to nothing, which is not.
        #[cfg(unix)]
        {
            let targets = ["a", "b"].map(|name| dir.join(name));
            for (target, separator) in targets.iter().zip(["<", ">"]) {
                std::fs::write(target, format!("separator = \"{separator}\"\n")).unwrap();
                let file = File::options().write(true).open(target).unwrap();
                file.set_modified(std::time::UNIX_EPOCH).unwrap();
            }
            let mut seen = Vec::new();
            for target in [&targets[0], &targets[1], config, &dir.join("gone")] {
                std::os::unix::fs::symlink(target, config).unwrap();
                let now = (read_all(&sources), load_both(&path));
                for (read, loaded) in &seen {
                    assert_ne!(&now.0, read, "{target:?}");
                    assert_ne!(&now.1, loaded, "{target:?}");
                }
                seen.push(now);
                std::fs::remove_file(config).unwrap();
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_is_read_through_the_link_with_the_layout_beside_the_link() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let link_dir = tmp.path().join("link");
        let target_dir = tmp.path().join("target");
        std::fs::create_dir(&link_dir).unwrap();
        std::fs::create_dir(&target_dir).unwrap();
        let link = link_dir.join("config.toml");
        let target = target_dir.join("config.toml");
        symlink(&target, &link).unwrap();
        let layout = link_dir.join("layout.toml");
        assert_eq!(
            Config::source_paths(Some(&link)),
            [link.clone(), layout.clone()]
        );
        let load = || Config::load_from(Some(&link)).unwrap();

        // A link to nothing counts as a missing file.
        assert_eq!(load(), Config::default());

        std::fs::write(&target, "theme = \"nord\"\n").unwrap();
        let nord = load();
        assert_eq!(nord.theme, ThemePreset::Nord);

        std::fs::write(target_dir.join("layout.toml"), "preset = \"two-line\"\n").unwrap();
        assert_eq!(load(), nord);
        std::fs::write(&layout, "preset = \"two-line\"\n").unwrap();
        assert_eq!(load().layout.preset, LayoutPreset::TwoLine);
    }
}
