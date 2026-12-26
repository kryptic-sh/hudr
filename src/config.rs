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
    Color,
    ColorMode,
    ColorSpec,
    IconMode,
    Palette,
    ThemePreset,
};

mod overrides;
mod segments;

pub use overrides::ConfigOverrides;
pub use segments::{
    CommonSegmentConfig,
    ContextSegmentConfig,
    DetachedStyle,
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

pub(crate) const MAX_CONFIG_BYTES: u64 = 256 * 1024;

/// Where a loaded [`Config`] originated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    Defaults,
    File(PathBuf),
}

/// Errors produced while loading or validating `config.toml` or a sibling
/// `layout.toml`.
#[derive(Debug)]
pub enum ConfigError {
    Io {
        path: PathBuf,
        err: std::io::Error,
    },
    Parse {
        path: PathBuf,
        err: toml::de::Error,
    },
    Invalid {
        path: Option<PathBuf>,
        message: String,
    },
}

impl ConfigError {
    /// Path of the file that caused this error, if any.
    #[cfg(feature = "cli")]
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Io { path, .. } | Self::Parse { path, .. } => Some(path.as_path()),
            Self::Invalid { path, .. } => path.as_deref(),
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
        }
    }
}

impl std::error::Error for ConfigError {}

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
    Background,
    Tasks,
    Quota,
    Cost,
    Session,
    Sandbox,
    Vim,
    Mode,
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

/// Width-handling mode when the rendered bar exceeds `terminal_width`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutMode {
    #[default]
    Truncate,
    Wrap,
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
    pub separator: String,
    pub layout: LayoutConfig,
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
            let layout: LayoutConfig =
                toml::from_str(&layout_content).map_err(|err| ConfigError::Parse {
                    path: layout_path.clone(),
                    err,
                })?;
            cfg.layout = layout;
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

    /// Parse and validate a TOML config string.
    pub fn parse_str(input: &str, path: Option<&Path>) -> Result<Self, ConfigError> {
        let cfg: Self = toml::from_str(input).map_err(|err| ConfigError::Parse {
            path: path
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("<memory>")),
            err,
        })?;
        cfg.validate(path)?;
        Ok(cfg)
    }

    /// Validate semantic constraints and every configured color value.
    pub fn validate(&self, path: Option<&Path>) -> Result<(), ConfigError> {
        let invalid = |message: String| ConfigError::Invalid {
            path: path.map(Path::to_path_buf),
            message,
        };

        let ctx = &self.segments.context;
        check_pct("segments.context.warn_percent", ctx.warn_percent, &invalid)?;
        check_pct(
            "segments.context.critical_percent",
            ctx.critical_percent,
            &invalid,
        )?;
        if ctx.warn_percent > ctx.critical_percent {
            return Err(invalid(format!(
                "segments.context.warn_percent ({}) cannot exceed critical_percent ({})",
                ctx.warn_percent, ctx.critical_percent
            )));
        }

        let q = &self.segments.quota;
        check_pct(
            "segments.quota.show_below_percent",
            q.show_below_percent,
            &invalid,
        )?;
        check_pct(
            "segments.quota.warn_remaining_percent",
            q.warn_remaining_percent,
            &invalid,
        )?;
        check_pct(
            "segments.quota.critical_remaining_percent",
            q.critical_remaining_percent,
            &invalid,
        )?;
        if q.critical_remaining_percent > q.warn_remaining_percent {
            return Err(invalid(format!(
                "segments.quota.critical_remaining_percent ({}) cannot exceed warn_remaining_percent ({})",
                q.critical_remaining_percent, q.warn_remaining_percent
            )));
        }

        self.resolve_palette().map_err(invalid)?;
        self.validate_segment_colors().map_err(invalid)?;
        Ok(())
    }

    /// Build the concrete [`Palette`] by layering `[palette]` overrides on top
    /// of `self.theme`.
    pub fn resolve_palette(&self) -> Result<Palette, String> {
        let base = Palette::for_preset(self.theme);
        let mut p = base;
        let apply = |slot: &mut Color, spec: &Option<ColorSpec>, key: &str| -> Result<(), String> {
            if let Some(c) = spec {
                *slot = c.resolve(&base).map_err(|err| format!("{key}: {err}"))?;
            }
            Ok(())
        };

        apply(
            &mut p.separator,
            &self.palette.separator_fg,
            "palette.separator_fg",
        )?;
        apply(
            &mut p.provider,
            &self.palette.provider_fg,
            "palette.provider_fg",
        )?;
        apply(&mut p.dir, &self.palette.dir_fg, "palette.dir_fg")?;
        apply(&mut p.git, &self.palette.git_fg, "palette.git_fg")?;
        apply(
            &mut p.tokens_in,
            &self.palette.tokens_in_fg,
            "palette.tokens_in_fg",
        )?;
        apply(
            &mut p.tokens_out,
            &self.palette.tokens_out_fg,
            "palette.tokens_out_fg",
        )?;
        apply(&mut p.model, &self.palette.model_fg, "palette.model_fg")?;
        apply(&mut p.effort, &self.palette.effort_fg, "palette.effort_fg")?;
        apply(
            &mut p.subagents,
            &self.palette.subagents_fg,
            "palette.subagents_fg",
        )?;
        apply(
            &mut p.background,
            &self.palette.background_fg,
            "palette.background_fg",
        )?;
        apply(&mut p.tasks, &self.palette.tasks_fg, "palette.tasks_fg")?;
        apply(&mut p.quota_ok, &self.palette.quota_fg, "palette.quota_fg")?;
        apply(&mut p.cost, &self.palette.cost_fg, "palette.cost_fg")?;
        apply(
            &mut p.session,
            &self.palette.session_fg,
            "palette.session_fg",
        )?;
        apply(
            &mut p.sandbox,
            &self.palette.sandbox_fg,
            "palette.sandbox_fg",
        )?;
        apply(&mut p.vim, &self.palette.vim_fg, "palette.vim_fg")?;
        apply(&mut p.mode, &self.palette.mode_fg, "palette.mode_fg")?;
        apply(&mut p.ttft, &self.palette.ttft_fg, "palette.ttft_fg")?;
        Ok(p)
    }

    fn validate_segment_colors(&self) -> Result<(), String> {
        let base = Palette::for_preset(self.theme);
        let check = |key: &str, c: &Option<ColorSpec>| -> Result<(), String> {
            if let Some(spec) = c {
                spec.resolve(&base).map_err(|err| format!("{key}: {err}"))?;
            }
            Ok(())
        };

        for (name, common) in [
            ("dir", &self.segments.dir.style_cfg),
            ("git", &self.segments.git.style_cfg),
            ("tokens_in", &self.segments.tokens_in.style_cfg),
            ("tokens_out", &self.segments.tokens_out.style_cfg),
            ("model", &self.segments.model.style_cfg),
            ("effort", &self.segments.effort.style_cfg),
            ("subagents", &self.segments.subagents.style_cfg),
            ("background", &self.segments.background.style_cfg),
            ("tasks", &self.segments.tasks.style_cfg),
            ("quota", &self.segments.quota.style_cfg),
            ("cost", &self.segments.cost.style_cfg),
            ("session", &self.segments.session.style_cfg),
            ("sandbox", &self.segments.sandbox.style_cfg),
            ("vim", &self.segments.vim.style_cfg),
            ("mode", &self.segments.mode.style_cfg),
            ("ttft", &self.segments.ttft.style_cfg),
        ] {
            check(&format!("segments.{name}.fg"), &common.fg)?;
            check(&format!("segments.{name}.bg"), &common.bg)?;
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
            check(&format!("segments.context.{field}"), c)?;
        }
        Ok(())
    }

    /// Build [`IngestOptions`] derived from this configuration and an optional
    /// explicit CLI harness override.
    pub fn ingest_options(&self, harness_override: Option<HarnessKind>) -> IngestOptions {
        let effort_active = self.segments.effort.style_cfg.enabled
            && self.layout.all_segments().any(|s| s == SegmentId::Effort);
        IngestOptions {
            harness_override,
            strip_effort_suffix: self.segments.model.strip_effort_suffix && effort_active,
            git: GitOptions {
                detached: self.segments.git.detached.into(),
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
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|err| ConfigError::Io {
            path: path.to_path_buf(),
            err,
        })?;
    if content.len() as u64 > MAX_CONFIG_BYTES {
        return Err(ConfigError::Invalid {
            path: Some(path.to_path_buf()),
            message: format!("file exceeds maximum size of {MAX_CONFIG_BYTES} bytes"),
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

fn check_pct(
    name: &str,
    val: f64,
    err: &impl Fn(String) -> ConfigError,
) -> Result<(), ConfigError> {
    if !val.is_finite() || !(0.0..=100.0).contains(&val) {
        return Err(err(format!("{name} ({val}) must be between 0.0 and 100.0")));
    }
    Ok(())
}

/// Resolve an optional color override against `default` and `palette`.
pub fn resolve_color(spec: &Option<ColorSpec>, default: Color, palette: &Palette) -> Color {
    spec.as_ref()
        .and_then(|s| s.resolve(palette).ok())
        .unwrap_or(default)
}

/// Built-in statusline layout presets (`[layout] preset = "..."`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    /// Single-line left/right split: model and workspace on the left,
    /// telemetry and quota on the right.
    #[default]
    Split,
    /// Two-line split: workspace, telemetry, and context on line 1,
    /// model/effort and quota on line 2.
    TwoLine,
}

impl LayoutPreset {
    fn defaults(self) -> (Vec<SegmentId>, Vec<SegmentId>, Vec<LayoutLine>) {
        match self {
            Self::Split => (
                vec![
                    SegmentId::Model,
                    SegmentId::Effort,
                    SegmentId::Dir,
                    SegmentId::Git,
                    SegmentId::Subagents,
                    SegmentId::Background,
                    SegmentId::Tasks,
                ],
                vec![
                    SegmentId::TokensIn,
                    SegmentId::TokensOut,
                    SegmentId::Context,
                    SegmentId::Quota,
                ],
                Vec::new(),
            ),
            Self::TwoLine => (
                Vec::new(),
                Vec::new(),
                vec![
                    LayoutLine {
                        left: vec![
                            SegmentId::Dir,
                            SegmentId::Git,
                            SegmentId::Subagents,
                            SegmentId::Background,
                            SegmentId::Tasks,
                        ],
                        right: vec![
                            SegmentId::TokensIn,
                            SegmentId::TokensOut,
                            SegmentId::Context,
                        ],
                    },
                    LayoutLine {
                        left: vec![SegmentId::Model, SegmentId::Effort],
                        right: vec![SegmentId::Quota],
                    },
                ],
            ),
        }
    }
}

/// One row of a multi-line status bar (`[[layout.lines]]`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutLine {
    /// Segments placed on the left side of this row.
    pub left: Vec<SegmentId>,
    /// Segments placed on the right side of this row.
    pub right: Vec<SegmentId>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawLayoutConfig {
    preset: Option<LayoutPreset>,
    mode: Option<LayoutMode>,
    padding: Option<u16>,
    fallback_width: Option<u16>,
    left: Option<Vec<SegmentId>>,
    right: Option<Vec<SegmentId>>,
    lines: Option<Vec<LayoutLine>>,
}

/// Statusline width, alignment, and row layout (`[layout]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(from = "RawLayoutConfig", into = "RawLayoutConfig")]
pub struct LayoutConfig {
    /// Built-in layout preset (`"split"` or `"two-line"`). During
    /// deserialization, this seeds the default `left`, `right`, and `lines`
    /// before any explicit overrides in the table are applied; see
    /// [`LayoutConfig::from_preset`] when constructing in Rust.
    pub preset: LayoutPreset,
    pub mode: LayoutMode,
    pub padding: u16,
    pub fallback_width: Option<u16>,
    pub left: Vec<SegmentId>,
    pub right: Vec<SegmentId>,
    /// Optional multi-line rows (`[[layout.lines]]`). When non-empty, each
    /// entry renders on its own line and takes precedence over `left` and
    /// `right`.
    pub lines: Vec<LayoutLine>,
}

impl From<RawLayoutConfig> for LayoutConfig {
    fn from(raw: RawLayoutConfig) -> Self {
        let preset = raw.preset.unwrap_or_default();
        let (mut left, mut right, mut lines) = preset.defaults();
        let has_explicit_sides = raw.left.is_some() || raw.right.is_some();

        if let Some(v) = raw.left {
            left = v;
        }
        if let Some(v) = raw.right {
            right = v;
        }
        if let Some(v) = raw.lines {
            lines = v;
        } else if has_explicit_sides {
            lines.clear();
        }

        Self {
            preset,
            mode: raw.mode.unwrap_or_default(),
            padding: raw.padding.unwrap_or(0),
            fallback_width: raw.fallback_width,
            left,
            right,
            lines,
        }
    }
}

impl From<LayoutConfig> for RawLayoutConfig {
    fn from(cfg: LayoutConfig) -> Self {
        let (def_left, def_right, def_lines) = cfg.preset.defaults();
        let left = (cfg.left != def_left).then_some(cfg.left);
        let right = (cfg.right != def_right).then_some(cfg.right);
        let has_explicit_sides = left.is_some() || right.is_some();
        let lines = (cfg.lines != def_lines || (has_explicit_sides && !cfg.lines.is_empty()))
            .then_some(cfg.lines);
        Self {
            preset: Some(cfg.preset),
            mode: Some(cfg.mode),
            padding: Some(cfg.padding),
            fallback_width: cfg.fallback_width,
            left,
            right,
            lines,
        }
    }
}

impl LayoutConfig {
    /// Build a [`LayoutConfig`] populated with `preset`'s default `left`,
    /// `right`, and `lines`.
    pub fn from_preset(preset: LayoutPreset) -> Self {
        let (left, right, lines) = preset.defaults();
        Self {
            preset,
            mode: LayoutMode::Truncate,
            padding: 0,
            fallback_width: None,
            left,
            right,
            lines,
        }
    }

    /// Active `(left, right)` rows in display order: [`Self::lines`] when
    /// non-empty, otherwise the single `(&self.left, &self.right)` row.
    pub(crate) fn rows(&self) -> impl Iterator<Item = (&[SegmentId], &[SegmentId])> + '_ {
        let single = self
            .lines
            .is_empty()
            .then_some((self.left.as_slice(), self.right.as_slice()));
        let multi = self
            .lines
            .iter()
            .map(|line| (line.left.as_slice(), line.right.as_slice()));
        single.into_iter().chain(multi)
    }

    /// Iterate every configured segment across all active rows (`left` then
    /// `right` for each row).
    ///
    /// When [`Self::lines`] is non-empty, iterates each row in `lines` in
    /// order; otherwise iterates [`Self::left`] followed by [`Self::right`].
    pub fn all_segments(&self) -> impl Iterator<Item = SegmentId> + '_ {
        self.rows()
            .flat_map(|(left, right)| left.iter().chain(right.iter()).copied())
    }
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self::from_preset(LayoutPreset::default())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PaletteOverrides {
    pub separator_fg: Option<ColorSpec>,
    pub provider_fg: Option<ColorSpec>,
    pub dir_fg: Option<ColorSpec>,
    pub git_fg: Option<ColorSpec>,
    pub tokens_in_fg: Option<ColorSpec>,
    pub tokens_out_fg: Option<ColorSpec>,
    pub model_fg: Option<ColorSpec>,
    pub effort_fg: Option<ColorSpec>,
    pub subagents_fg: Option<ColorSpec>,
    pub background_fg: Option<ColorSpec>,
    pub tasks_fg: Option<ColorSpec>,
    pub quota_fg: Option<ColorSpec>,
    pub cost_fg: Option<ColorSpec>,
    pub session_fg: Option<ColorSpec>,
    pub sandbox_fg: Option<ColorSpec>,
    pub vim_fg: Option<ColorSpec>,
    pub mode_fg: Option<ColorSpec>,
    pub ttft_fg: Option<ColorSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodexConfig {
    pub use_colors: Option<bool>,
    pub combine_model_reasoning: bool,
    pub show_branch_changes: bool,
    pub include_quota: bool,
    pub include_tasks: bool,
    pub context_items: Vec<String>,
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
        let oversize = "#".repeat((MAX_CONFIG_BYTES as usize) + 16);
        std::fs::write(&huge_toml, oversize).unwrap();
        let err = Config::load_from(Some(&huge_toml)).unwrap_err();
        assert!(
            matches!(err, ConfigError::Invalid { .. }),
            "expected Invalid for oversized config, got {err:?}"
        );
    }

    /// The table a consumer's own `[hudr]` section would carry.
    pub(super) fn override_table(toml_src: &str) -> toml::Value {
        toml::from_str(toml_src).unwrap()
    }

    #[test]
    fn default_layout_splits_model_left_and_telemetry_right() {
        let layout = LayoutConfig::default();
        assert_eq!(
            layout.left,
            vec![
                SegmentId::Model,
                SegmentId::Effort,
                SegmentId::Dir,
                SegmentId::Git,
                SegmentId::Subagents,
                SegmentId::Background,
                SegmentId::Tasks,
            ]
        );
        assert_eq!(
            layout.right,
            vec![
                SegmentId::TokensIn,
                SegmentId::TokensOut,
                SegmentId::Context,
                SegmentId::Quota,
            ]
        );
        assert!(layout.lines.is_empty());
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
    fn layout_presets_populate_split_and_two_line_and_allow_explicit_overrides() {
        let split = Config::parse_str("[layout]\npreset = \"split\"\n", None).unwrap();
        assert_eq!(split.layout, LayoutConfig::default());
        assert_eq!(split.layout.preset, LayoutPreset::Split);

        let two_line = Config::parse_str("[layout]\npreset = \"two-line\"\n", None).unwrap();
        assert_eq!(two_line.layout.preset, LayoutPreset::TwoLine);
        assert!(two_line.layout.left.is_empty());
        assert!(two_line.layout.right.is_empty());
        assert_eq!(
            two_line.layout.lines,
            vec![
                LayoutLine {
                    left: vec![
                        SegmentId::Dir,
                        SegmentId::Git,
                        SegmentId::Subagents,
                        SegmentId::Background,
                        SegmentId::Tasks,
                    ],
                    right: vec![
                        SegmentId::TokensIn,
                        SegmentId::TokensOut,
                        SegmentId::Context,
                    ],
                },
                LayoutLine {
                    left: vec![SegmentId::Model, SegmentId::Effort],
                    right: vec![SegmentId::Quota],
                },
            ]
        );
        assert!(two_line.ingest_options(None).strip_effort_suffix);

        // Explicit `left`/`right` on top of `preset = "two-line"` clears `lines`.
        let overridden = Config::parse_str(
            "[layout]\npreset = \"two-line\"\nleft = [\"dir\", \"git\"]\n",
            None,
        )
        .unwrap();
        assert_eq!(overridden.layout.preset, LayoutPreset::TwoLine);
        assert_eq!(overridden.layout.left, vec![SegmentId::Dir, SegmentId::Git]);
        assert!(overridden.layout.right.is_empty());
        assert!(overridden.layout.lines.is_empty());

        // Unknown preset name is rejected.
        let bad = Config::parse_str("[layout]\npreset = \"three-line\"\n", None).unwrap_err();
        assert!(bad.to_string().contains("three-line"), "{bad}");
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
        let oversize = "#".repeat((MAX_CONFIG_BYTES as usize) + 16);
        std::fs::write(&layout_path, oversize).unwrap();
        let err = Config::load_from(Some(&cfg_path)).unwrap_err();
        assert!(
            matches!(err, ConfigError::Invalid { path: Some(ref p), .. } if p == &layout_path),
            "expected Invalid naming layout.toml, got {err:?}"
        );
    }

    #[test]
    fn layout_config_serde_round_trip_is_lossless_with_explicit_sides_and_default_lines() {
        let mut cfg = LayoutConfig::from_preset(LayoutPreset::TwoLine);
        cfg.left = vec![SegmentId::Dir];
        let val = toml::Value::try_from(&cfg).unwrap();
        let round_tripped: LayoutConfig = val.try_into().unwrap();
        assert_eq!(round_tripped, cfg);
    }

    #[test]
    fn partial_layout_inherits_omitted_side_and_allows_empty_right() {
        let partial = Config::parse_str("[layout]\nleft = [\"dir\"]\n", None).unwrap();
        assert_eq!(partial.layout.left, vec![SegmentId::Dir]);
        assert_eq!(partial.layout.right, LayoutConfig::default().right);

        let left_only =
            Config::parse_str("[layout]\nleft = [\"dir\"]\nright = []\n", None).unwrap();
        assert_eq!(left_only.layout.left, vec![SegmentId::Dir]);
        assert!(left_only.layout.right.is_empty());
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
