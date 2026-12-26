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

use crate::git::{
    DetachedMode,
    GitOptions,
};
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

/// How the `dir` segment formats the working directory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirStyle {
    #[default]
    Basename,
    Tilde,
    ProjectRel,
}

/// Which direction the `quota` segment's gauge fills.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaGauge {
    /// Fill as quota is left, so the bar drains as quota is spent.
    #[default]
    Remaining,
    /// Fill as quota is spent, so the bar grows as quota is used.
    Used,
}

/// How detached Git `HEAD` is displayed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachedStyle {
    #[default]
    Sha,
    TagOrSha,
    Hide,
}

impl From<DetachedStyle> for DetachedMode {
    fn from(s: DetachedStyle) -> Self {
        match s {
            DetachedStyle::Sha => Self::Sha,
            DetachedStyle::TagOrSha => Self::TagOrSha,
            DetachedStyle::Hide => Self::Hide,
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

/// Render-time overrides applied on top of a loaded [`Config`], as the command
/// line supplies them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ConfigOverrides {
    pub color: Option<ColorMode>,
    pub icons: Option<IconMode>,
    pub harness: Option<HarnessKind>,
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

    /// Apply render-time overrides ([`ConfigOverrides`]) on top of file config.
    pub fn apply_overrides(&mut self, overrides: &ConfigOverrides) {
        if let Some(color) = overrides.color {
            self.color = color;
        }
        if let Some(icons) = overrides.icons {
            self.icons = icons;
        }
    }

    /// Merge a caller's table — a consumer's own `[hudr]` section, say — over
    /// this configuration.
    ///
    /// The precedence is the caller's table, then the config file this was
    /// loaded from, then the built-in defaults: only the keys `value` names are
    /// changed, and every other value keeps what it already holds. Nested
    /// tables merge key by key, while scalars and arrays replace what the
    /// configuration has.
    ///
    /// `value` must be a table. The merged result goes through the same parse
    /// and validation a config file does, so an unknown, mistyped or
    /// out-of-range key is an error rather than a silently ignored setting.
    ///
    /// An override can set a value but not clear one: TOML has no null, and an
    /// empty table names nothing, so neither resets a key to its absent state.
    /// The one exception is `[layout]`: setting `layout.preset` clears existing
    /// `left`, `right`, and `lines` so the new preset takes effect cleanly, and
    /// setting `layout.left` or `layout.right` without `layout.lines` clears
    /// existing `lines` to switch back to single-line mode.
    ///
    /// The table is a [`toml::Value`], so the `toml` release hudr depends on is
    /// part of this function's signature: a caller passing its own table must
    /// be on a semver-compatible `toml` version, or its `Value` is a different
    /// type here.
    pub fn apply_value(&mut self, value: &toml::Value) -> Result<(), ConfigError> {
        if value.as_table().is_none() {
            return Err(ConfigError::Invalid {
                path: None,
                message: format!(
                    "the override table must be a table, found a {}",
                    value.type_str()
                ),
            });
        }

        let mut merged = toml::Value::try_from(&*self).map_err(|err| ConfigError::Invalid {
            path: None,
            message: format!("cannot serialize the config being overridden: {err}"),
        })?;
        if let Some(over_layout) = value.get("layout").and_then(toml::Value::as_table)
            && let Some(base_layout) = merged.get_mut("layout").and_then(toml::Value::as_table_mut)
        {
            if over_layout.contains_key("preset") {
                base_layout.remove("left");
                base_layout.remove("right");
                base_layout.remove("lines");
            }
            if (over_layout.contains_key("left") || over_layout.contains_key("right"))
                && !over_layout.contains_key("lines")
            {
                base_layout.remove("lines");
            }
        }
        merge_value(&mut merged, value, "")?;

        let merged: Self =
            merged
                .try_into()
                .map_err(|err: toml::de::Error| ConfigError::Invalid {
                    path: None,
                    message: err.to_string(),
                })?;
        merged.validate(None)?;
        *self = merged;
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

/// Merge `over` into `base`: tables merge key by key, everything else — scalars
/// and arrays alike — replaces what `base` holds. `path` names `base` in error
/// messages, so a mismatch says which key it was about.
fn merge_value(base: &mut toml::Value, over: &toml::Value, path: &str) -> Result<(), ConfigError> {
    let key = |name: &str| {
        if path.is_empty() {
            name.to_string()
        } else {
            format!("{path}.{name}")
        }
    };

    if let toml::Value::Table(over_table) = over {
        let toml::Value::Table(base_table) = base else {
            return Err(merge_mismatch(path, base.type_str(), "table"));
        };
        for (name, value) in over_table {
            match base_table.get_mut(name) {
                Some(slot) => merge_value(slot, value, &key(name))?,
                None => {
                    base_table.insert(name.clone(), value.clone());
                }
            }
        }
        return Ok(());
    }

    if matches!(base, toml::Value::Table(_)) {
        return Err(merge_mismatch(path, base.type_str(), over.type_str()));
    }
    *base = over.clone();
    Ok(())
}

fn merge_mismatch(key: &str, base: &str, over: &str) -> ConfigError {
    ConfigError::Invalid {
        path: None,
        message: format!("`{key}` is a {base} in the config but a {over} in the override table"),
    }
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommonSegmentConfig {
    pub enabled: bool,
    pub priority: u8,
    pub icon: Option<String>,
    pub fg: Option<ColorSpec>,
    pub bg: Option<ColorSpec>,
    pub bold: bool,
    pub max_width: Option<usize>,
}

impl Default for CommonSegmentConfig {
    fn default() -> Self {
        Self::new(true, 5, None)
    }
}

impl CommonSegmentConfig {
    pub fn new(enabled: bool, priority: u8, max_width: Option<usize>) -> Self {
        Self {
            enabled,
            priority,
            icon: None,
            fg: None,
            bg: None,
            bold: false,
            max_width,
        }
    }

    /// Every field as a patch, so serializing the config names the values it
    /// already holds instead of dropping back to each segment's defaults.
    fn into_patch(self) -> CommonSegmentPatch {
        CommonSegmentPatch {
            enabled: Some(self.enabled),
            priority: Some(self.priority),
            icon: self.icon,
            fg: self.fg,
            bg: self.bg,
            bold: Some(self.bold),
            max_width: self.max_width,
        }
    }
}

/// Partial TOML patch for [`CommonSegmentConfig`] so unspecified fields
/// preserve each segment's own defaults instead of falling back to a single
/// generic `CommonSegmentConfig::default()`.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct CommonSegmentPatch {
    enabled: Option<bool>,
    priority: Option<u8>,
    icon: Option<String>,
    fg: Option<ColorSpec>,
    bg: Option<ColorSpec>,
    bold: Option<bool>,
    max_width: Option<usize>,
}

impl CommonSegmentPatch {
    fn apply(self, mut base: CommonSegmentConfig) -> CommonSegmentConfig {
        if let Some(v) = self.enabled {
            base.enabled = v;
        }
        if let Some(v) = self.priority {
            base.priority = v;
        }
        if let Some(v) = self.icon {
            base.icon = Some(v);
        }
        if let Some(v) = self.fg {
            base.fg = Some(v);
        }
        if let Some(v) = self.bg {
            base.bg = Some(v);
        }
        if let Some(v) = self.bold {
            base.bold = v;
        }
        if let Some(v) = self.max_width {
            base.max_width = Some(v);
        }
        base
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawDirSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    style: Option<DirStyle>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawGitSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    detached: Option<DetachedStyle>,
    show_worktree: Option<bool>,
    show_state: Option<bool>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawModelSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    show_provider: Option<bool>,
    strip_effort_suffix: Option<bool>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawEffortSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawSubagentsSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    active_only: Option<bool>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawQuotaSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    show_below_percent: Option<f64>,
    warn_remaining_percent: Option<f64>,
    critical_remaining_percent: Option<f64>,
    gauge: Option<QuotaGauge>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct RawSegmentsConfig {
    dir: Option<RawDirSegmentConfig>,
    git: Option<RawGitSegmentConfig>,
    tokens_in: Option<CommonSegmentPatch>,
    tokens_out: Option<CommonSegmentPatch>,
    context: Option<ContextSegmentConfig>,
    model: Option<RawModelSegmentConfig>,
    effort: Option<RawEffortSegmentConfig>,
    subagents: Option<RawSubagentsSegmentConfig>,
    background: Option<CommonSegmentPatch>,
    tasks: Option<CommonSegmentPatch>,
    quota: Option<RawQuotaSegmentConfig>,
    cost: Option<CommonSegmentPatch>,
    session: Option<CommonSegmentPatch>,
    sandbox: Option<CommonSegmentPatch>,
    vim: Option<CommonSegmentPatch>,
    mode: Option<CommonSegmentPatch>,
    ttft: Option<CommonSegmentPatch>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(from = "RawSegmentsConfig", into = "RawSegmentsConfig")]
pub struct SegmentsConfig {
    pub dir: DirSegmentConfig,
    pub git: GitSegmentConfig,
    pub tokens_in: SimpleSegmentConfig,
    pub tokens_out: SimpleSegmentConfig,
    pub context: ContextSegmentConfig,
    pub model: ModelSegmentConfig,
    pub effort: EffortSegmentConfig,
    pub subagents: SubagentsSegmentConfig,
    pub background: SimpleSegmentConfig,
    pub tasks: SimpleSegmentConfig,
    pub quota: QuotaSegmentConfig,
    pub cost: SimpleSegmentConfig,
    pub session: SimpleSegmentConfig,
    pub sandbox: SimpleSegmentConfig,
    pub vim: SimpleSegmentConfig,
    pub mode: SimpleSegmentConfig,
    pub ttft: SimpleSegmentConfig,
}

impl From<RawSegmentsConfig> for SegmentsConfig {
    fn from(raw: RawSegmentsConfig) -> Self {
        let mut cfg = Self::default();
        if let Some(patch) = raw.dir {
            cfg.dir.style_cfg = patch.common.apply(cfg.dir.style_cfg);
            if let Some(v) = patch.style {
                cfg.dir.style = v;
            }
        }
        if let Some(patch) = raw.git {
            cfg.git.style_cfg = patch.common.apply(cfg.git.style_cfg);
            if let Some(v) = patch.detached {
                cfg.git.detached = v;
            }
            if let Some(v) = patch.show_worktree {
                cfg.git.show_worktree = v;
            }
            if let Some(v) = patch.show_state {
                cfg.git.show_state = v;
            }
        }
        if let Some(patch) = raw.tokens_in {
            cfg.tokens_in.style_cfg = patch.apply(cfg.tokens_in.style_cfg);
        }
        if let Some(patch) = raw.tokens_out {
            cfg.tokens_out.style_cfg = patch.apply(cfg.tokens_out.style_cfg);
        }
        if let Some(ctx) = raw.context {
            cfg.context = ctx;
        }
        if let Some(patch) = raw.model {
            cfg.model.style_cfg = patch.common.apply(cfg.model.style_cfg);
            if let Some(v) = patch.show_provider {
                cfg.model.show_provider = v;
            }
            if let Some(v) = patch.strip_effort_suffix {
                cfg.model.strip_effort_suffix = v;
            }
        }
        if let Some(patch) = raw.effort {
            cfg.effort.style_cfg = patch.common.apply(cfg.effort.style_cfg);
        }
        if let Some(patch) = raw.subagents {
            cfg.subagents.style_cfg = patch.common.apply(cfg.subagents.style_cfg);
            if let Some(v) = patch.active_only {
                cfg.subagents.active_only = v;
            }
        }
        if let Some(patch) = raw.background {
            cfg.background.style_cfg = patch.apply(cfg.background.style_cfg);
        }
        if let Some(patch) = raw.tasks {
            cfg.tasks.style_cfg = patch.apply(cfg.tasks.style_cfg);
        }
        if let Some(patch) = raw.quota {
            cfg.quota.style_cfg = patch.common.apply(cfg.quota.style_cfg);
            if let Some(v) = patch.show_below_percent {
                cfg.quota.show_below_percent = v;
            }
            if let Some(v) = patch.warn_remaining_percent {
                cfg.quota.warn_remaining_percent = v;
            }
            if let Some(v) = patch.critical_remaining_percent {
                cfg.quota.critical_remaining_percent = v;
            }
            if let Some(v) = patch.gauge {
                cfg.quota.gauge = v;
            }
        }
        if let Some(patch) = raw.cost {
            cfg.cost.style_cfg = patch.apply(cfg.cost.style_cfg);
        }
        if let Some(patch) = raw.session {
            cfg.session.style_cfg = patch.apply(cfg.session.style_cfg);
        }
        if let Some(patch) = raw.sandbox {
            cfg.sandbox.style_cfg = patch.apply(cfg.sandbox.style_cfg);
        }
        if let Some(patch) = raw.vim {
            cfg.vim.style_cfg = patch.apply(cfg.vim.style_cfg);
        }
        if let Some(patch) = raw.mode {
            cfg.mode.style_cfg = patch.apply(cfg.mode.style_cfg);
        }
        if let Some(patch) = raw.ttft {
            cfg.ttft.style_cfg = patch.apply(cfg.ttft.style_cfg);
        }
        cfg
    }
}

/// The patch form of the configuration, so it serializes into the same TOML
/// shape it was parsed from and merges with an override table.
impl From<SegmentsConfig> for RawSegmentsConfig {
    fn from(cfg: SegmentsConfig) -> Self {
        Self {
            dir: Some(RawDirSegmentConfig {
                common: cfg.dir.style_cfg.into_patch(),
                style: Some(cfg.dir.style),
            }),
            git: Some(RawGitSegmentConfig {
                common: cfg.git.style_cfg.into_patch(),
                detached: Some(cfg.git.detached),
                show_worktree: Some(cfg.git.show_worktree),
                show_state: Some(cfg.git.show_state),
            }),
            tokens_in: Some(cfg.tokens_in.style_cfg.into_patch()),
            tokens_out: Some(cfg.tokens_out.style_cfg.into_patch()),
            context: Some(cfg.context),
            model: Some(RawModelSegmentConfig {
                common: cfg.model.style_cfg.into_patch(),
                show_provider: Some(cfg.model.show_provider),
                strip_effort_suffix: Some(cfg.model.strip_effort_suffix),
            }),
            effort: Some(RawEffortSegmentConfig {
                common: cfg.effort.style_cfg.into_patch(),
            }),
            subagents: Some(RawSubagentsSegmentConfig {
                common: cfg.subagents.style_cfg.into_patch(),
                active_only: Some(cfg.subagents.active_only),
            }),
            background: Some(cfg.background.style_cfg.into_patch()),
            tasks: Some(cfg.tasks.style_cfg.into_patch()),
            quota: Some(RawQuotaSegmentConfig {
                common: cfg.quota.style_cfg.into_patch(),
                show_below_percent: Some(cfg.quota.show_below_percent),
                warn_remaining_percent: Some(cfg.quota.warn_remaining_percent),
                critical_remaining_percent: Some(cfg.quota.critical_remaining_percent),
                gauge: Some(cfg.quota.gauge),
            }),
            cost: Some(cfg.cost.style_cfg.into_patch()),
            session: Some(cfg.session.style_cfg.into_patch()),
            sandbox: Some(cfg.sandbox.style_cfg.into_patch()),
            vim: Some(cfg.vim.style_cfg.into_patch()),
            mode: Some(cfg.mode.style_cfg.into_patch()),
            ttft: Some(cfg.ttft.style_cfg.into_patch()),
        }
    }
}

impl Default for SegmentsConfig {
    fn default() -> Self {
        Self {
            dir: DirSegmentConfig::default(),
            git: GitSegmentConfig::default(),
            tokens_in: SimpleSegmentConfig::new(true, 5, None),
            tokens_out: SimpleSegmentConfig::new(true, 6, None),
            context: ContextSegmentConfig::default(),
            model: ModelSegmentConfig::default(),
            effort: EffortSegmentConfig::default(),
            subagents: SubagentsSegmentConfig::default(),
            background: SimpleSegmentConfig::new(true, 7, None),
            tasks: SimpleSegmentConfig::new(true, 8, None),
            quota: QuotaSegmentConfig::default(),
            cost: SimpleSegmentConfig::new(false, 10, None),
            session: SimpleSegmentConfig::new(false, 11, Some(28)),
            sandbox: SimpleSegmentConfig::new(false, 7, None),
            vim: SimpleSegmentConfig::new(false, 8, None),
            mode: SimpleSegmentConfig::new(false, 8, None),
            ttft: SimpleSegmentConfig::new(false, 12, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
}

impl Default for SimpleSegmentConfig {
    fn default() -> Self {
        Self::new(true, 5, None)
    }
}

impl SimpleSegmentConfig {
    fn new(enabled: bool, priority: u8, max_width: Option<usize>) -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(enabled, priority, max_width),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub style: DirStyle,
}

impl Default for DirSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 0, Some(32)),
            style: DirStyle::Basename,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub detached: DetachedStyle,
    pub show_worktree: bool,
    pub show_state: bool,
}

impl Default for GitSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 2, Some(36)),
            detached: DetachedStyle::Sha,
            show_worktree: false,
            show_state: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextSegmentConfig {
    pub enabled: bool,
    pub priority: u8,
    pub format: String,
    pub show_when_empty: bool,
    pub warn_percent: f64,
    pub critical_percent: f64,
    pub filled_bg: Option<ColorSpec>,
    pub filled_fg: Option<ColorSpec>,
    pub warn_bg: Option<ColorSpec>,
    pub warn_fg: Option<ColorSpec>,
    pub critical_bg: Option<ColorSpec>,
    pub critical_fg: Option<ColorSpec>,
    pub empty_bg: Option<ColorSpec>,
    pub empty_fg: Option<ColorSpec>,
    pub bold_filled: bool,
}

impl Default for ContextSegmentConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 1,
            format: " {used} of {max} ".to_string(),
            show_when_empty: false,
            warn_percent: 70.0,
            critical_percent: 85.0,
            filled_bg: None,
            filled_fg: None,
            warn_bg: None,
            warn_fg: None,
            critical_bg: None,
            critical_fg: None,
            empty_bg: None,
            empty_fg: None,
            bold_filled: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub show_provider: bool,
    pub strip_effort_suffix: bool,
}

impl Default for ModelSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 3, Some(40)),
            show_provider: true,
            strip_effort_suffix: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
}

impl Default for EffortSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 4, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentsSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub active_only: bool,
}

impl Default for SubagentsSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 7, None),
            active_only: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuotaSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub show_below_percent: f64,
    pub warn_remaining_percent: f64,
    pub critical_remaining_percent: f64,
    pub gauge: QuotaGauge,
}

impl Default for QuotaSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 9, None),
            show_below_percent: 100.0,
            warn_remaining_percent: 25.0,
            critical_remaining_percent: 10.0,
            gauge: QuotaGauge::Remaining,
        }
    }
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
    fn parses_partial_override_preserving_defaults() {
        let toml = r##"
theme = "classic"
[layout]
right = ["session"]
[segments.dir]
fg = 75
[segments.cost]
fg = 114
[segments.session]
fg = 244
"##;
        let cfg = Config::parse_str(toml, None).unwrap();
        assert_eq!(cfg.theme, ThemePreset::Classic);
        assert_eq!(cfg.layout.right, vec![SegmentId::Session]);
        assert_eq!(cfg.segments.dir.style_cfg.fg, Some(ColorSpec::Index(75)));
        // Partial override must preserve per-segment defaults!
        assert!(cfg.segments.dir.style_cfg.enabled);
        assert_eq!(cfg.segments.dir.style_cfg.priority, 0);
        assert_eq!(cfg.segments.dir.style_cfg.max_width, Some(32));
        assert!(!cfg.segments.cost.style_cfg.enabled);
        assert_eq!(cfg.segments.cost.style_cfg.priority, 10);
        assert!(!cfg.segments.session.style_cfg.enabled);
        assert_eq!(cfg.segments.session.style_cfg.priority, 11);
        assert_eq!(cfg.segments.session.style_cfg.max_width, Some(28));
        assert_eq!(cfg.segments.model.style_cfg.priority, 3);
    }

    #[test]
    fn quota_gauge_defaults_parses_overrides_and_rejects_unknown() {
        assert_eq!(
            Config::default().segments.quota.gauge,
            QuotaGauge::Remaining
        );

        let used = Config::parse_str("[segments.quota]\ngauge = \"used\"\n", None).unwrap();
        assert_eq!(used.segments.quota.gauge, QuotaGauge::Used);

        let remaining =
            Config::parse_str("[segments.quota]\ngauge = \"remaining\"\n", None).unwrap();
        assert_eq!(remaining.segments.quota.gauge, QuotaGauge::Remaining);

        let bogus = Config::parse_str("[segments.quota]\ngauge = \"bogus\"\n", None).unwrap_err();
        assert!(bogus.to_string().contains("bogus"), "{bogus}");

        let bad_key = Config::parse_str("[segments.quota]\nbogus = 1\n", None).unwrap_err();
        assert!(bad_key.to_string().contains("bogus"), "{bad_key}");

        let mut cfg = Config::default();
        cfg.apply_value(&override_table("[segments.quota]\ngauge = \"used\""))
            .unwrap();
        assert_eq!(cfg.segments.quota.gauge, QuotaGauge::Used);

        let before = cfg.clone();
        let err = cfg
            .apply_value(&override_table("[segments.quota]\ngauge = \"bogus\""))
            .unwrap_err();
        assert!(err.to_string().contains("bogus"), "{err}");
        assert_eq!(cfg, before);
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
    fn override_table(toml_src: &str) -> toml::Value {
        toml::from_str(toml_src).unwrap()
    }

    /// A segment style whose every leaf differs from the built-in styles.
    /// `enabled` is passed in, since each segment's default is its own.
    fn non_default_style(enabled: bool, priority: u8) -> CommonSegmentConfig {
        CommonSegmentConfig {
            enabled,
            priority,
            icon: Some(format!("#{priority}")),
            fg: Some(ColorSpec::Index(priority)),
            bg: Some(ColorSpec::Hex(format!("#0b{priority:02x}0c"))),
            bold: true,
            max_width: Some(usize::from(priority) + 8),
        }
    }

    /// A configuration whose every leaf differs from the built-in defaults, so
    /// a value the merge or the TOML round trip drops cannot pass for a default.
    fn non_default_config() -> Config {
        let mut cfg = Config {
            theme: ThemePreset::Nord,
            icons: IconMode::Ascii,
            color: ColorMode::Never,
            separator: " · ".to_string(),
            ..Config::default()
        };

        cfg.layout.preset = LayoutPreset::TwoLine;
        cfg.layout.mode = LayoutMode::Wrap;
        cfg.layout.padding = 2;
        cfg.layout.fallback_width = Some(60);
        cfg.layout.left = vec![SegmentId::Dir];
        cfg.layout.right = vec![SegmentId::Cost];
        cfg.layout.lines = vec![LayoutLine {
            left: vec![SegmentId::Model],
            right: vec![SegmentId::Quota],
        }];

        // Both colour forms, a hex string and an ANSI-256 index.
        cfg.palette.separator_fg = Some(ColorSpec::Index(200));
        cfg.palette.provider_fg = Some(ColorSpec::Hex("#c0ffee".to_string()));
        cfg.palette.dir_fg = Some(ColorSpec::Hex("#010203".to_string()));
        cfg.palette.git_fg = Some(ColorSpec::Index(201));
        cfg.palette.tokens_in_fg = Some(ColorSpec::Hex("#0a0b0c".to_string()));
        cfg.palette.tokens_out_fg = Some(ColorSpec::Index(202));
        cfg.palette.model_fg = Some(ColorSpec::Hex("#0d0e0f".to_string()));
        cfg.palette.effort_fg = Some(ColorSpec::Index(203));
        cfg.palette.subagents_fg = Some(ColorSpec::Hex("#101112".to_string()));
        cfg.palette.background_fg = Some(ColorSpec::Index(208));
        cfg.palette.tasks_fg = Some(ColorSpec::Index(204));
        cfg.palette.quota_fg = Some(ColorSpec::Hex("#131415".to_string()));
        cfg.palette.cost_fg = Some(ColorSpec::Index(205));
        cfg.palette.session_fg = Some(ColorSpec::Hex("#161718".to_string()));
        cfg.palette.sandbox_fg = Some(ColorSpec::Index(206));
        cfg.palette.vim_fg = Some(ColorSpec::Hex("#191a1b".to_string()));
        cfg.palette.mode_fg = Some(ColorSpec::Index(207));
        cfg.palette.ttft_fg = Some(ColorSpec::Hex("#1c1d1e".to_string()));

        cfg.codex.use_colors = Some(false);
        cfg.codex.combine_model_reasoning = false;
        cfg.codex.show_branch_changes = true;
        cfg.codex.include_quota = true;
        cfg.codex.include_tasks = true;
        cfg.codex.context_items = vec!["ctx".to_string()];
        cfg.codex.quota_items = vec!["bucket".to_string()];

        cfg.segments.dir.style_cfg = non_default_style(false, 42);
        cfg.segments.dir.style = DirStyle::Tilde;
        cfg.segments.git.style_cfg = non_default_style(false, 100);
        cfg.segments.git.detached = DetachedStyle::Hide;
        cfg.segments.git.show_worktree = true;
        cfg.segments.git.show_state = true;
        cfg.segments.tokens_in.style_cfg = non_default_style(false, 101);
        cfg.segments.tokens_out.style_cfg = non_default_style(false, 102);
        cfg.segments.context = ContextSegmentConfig {
            enabled: false,
            priority: 90,
            format: " {used}/{max} ".to_string(),
            show_when_empty: true,
            warn_percent: 60.0,
            critical_percent: 80.0,
            filled_bg: Some(ColorSpec::Index(220)),
            filled_fg: Some(ColorSpec::Hex("#0a0b0c".to_string())),
            warn_bg: Some(ColorSpec::Index(221)),
            warn_fg: Some(ColorSpec::Hex("#0d0e0f".to_string())),
            critical_bg: Some(ColorSpec::Index(222)),
            critical_fg: Some(ColorSpec::Hex("#101112".to_string())),
            empty_bg: Some(ColorSpec::Index(223)),
            empty_fg: Some(ColorSpec::Hex("#131415".to_string())),
            bold_filled: true,
        };
        cfg.segments.model.style_cfg = non_default_style(false, 103);
        cfg.segments.model.show_provider = false;
        cfg.segments.model.strip_effort_suffix = false;
        cfg.segments.effort.style_cfg = non_default_style(false, 104);
        cfg.segments.subagents.style_cfg = non_default_style(false, 105);
        cfg.segments.subagents.active_only = false;
        cfg.segments.background.style_cfg = non_default_style(false, 114);
        cfg.segments.tasks.style_cfg = non_default_style(false, 106);
        cfg.segments.quota.style_cfg = non_default_style(false, 107);
        cfg.segments.quota.show_below_percent = 90.0;
        cfg.segments.quota.warn_remaining_percent = 40.0;
        cfg.segments.quota.critical_remaining_percent = 20.0;
        cfg.segments.quota.gauge = QuotaGauge::Used;
        cfg.segments.cost.style_cfg = non_default_style(true, 108);
        cfg.segments.session.style_cfg = non_default_style(true, 109);
        cfg.segments.sandbox.style_cfg = non_default_style(true, 110);
        cfg.segments.vim.style_cfg = non_default_style(true, 111);
        cfg.segments.mode.style_cfg = non_default_style(true, 112);
        cfg.segments.ttft.style_cfg = non_default_style(true, 113);
        cfg
    }

    #[test]
    fn apply_value_changes_only_the_named_keys() {
        let mut cfg = Config::default();
        cfg.apply_value(&override_table("theme = \"nord\""))
            .unwrap();

        let expected = Config {
            theme: ThemePreset::Nord,
            ..Config::default()
        };
        assert_eq!(cfg.theme, ThemePreset::Nord);
        // Every other setting still holds its default.
        assert_eq!(cfg, expected);
    }

    #[test]
    fn apply_value_keeps_the_values_it_does_not_name() {
        let mut cfg = non_default_config();
        cfg.apply_value(&override_table("[layout]\nmode = \"truncate\""))
            .unwrap();

        assert_eq!(cfg.layout.mode, LayoutMode::Truncate);
        // Read off the merged configuration itself, field by field.
        assert_eq!(cfg.theme, ThemePreset::Nord);
        assert_eq!(cfg.icons, IconMode::Ascii);
        assert_eq!(cfg.color, ColorMode::Never);
        assert_eq!(cfg.separator, " · ");
        assert_eq!(cfg.layout.padding, 2);
        assert_eq!(cfg.layout.fallback_width, Some(60));
        assert_eq!(cfg.layout.right, vec![SegmentId::Cost]);
        assert_eq!(
            cfg.palette.dir_fg,
            Some(ColorSpec::Hex("#010203".to_string()))
        );
        assert_eq!(cfg.segments.dir.style_cfg.priority, 42);
        assert_eq!(cfg.segments.dir.style_cfg.max_width, Some(50));
        assert_eq!(cfg.segments.git.detached, DetachedStyle::Hide);
        assert_eq!(cfg.segments.context.warn_percent, 60.0);
        assert_eq!(cfg.segments.quota.warn_remaining_percent, 40.0);
        assert_eq!(cfg.segments.quota.gauge, QuotaGauge::Used);
        assert!(cfg.segments.session.style_cfg.enabled);
        assert!(!cfg.codex.combine_model_reasoning);
        assert_eq!(cfg.codex.context_items, vec!["ctx".to_string()]);

        let mut expected = non_default_config();
        expected.layout.mode = LayoutMode::Truncate;
        assert_eq!(cfg, expected);
    }

    #[test]
    fn apply_value_merges_nested_tables_leaf_by_leaf() {
        let mut cfg = non_default_config();
        cfg.apply_value(&override_table("[layout]\nfallback_width = 40"))
            .unwrap();

        assert_eq!(cfg.layout.fallback_width, Some(40));
        assert_eq!(cfg.layout.mode, LayoutMode::Wrap);
        assert_eq!(cfg.layout.padding, 2);
        assert_eq!(cfg.layout.left, vec![SegmentId::Dir]);
        assert_eq!(cfg.layout.right, vec![SegmentId::Cost]);
    }

    #[test]
    fn apply_value_keeps_the_other_segment_settings() {
        let mut cfg = non_default_config();
        cfg.apply_value(&override_table(
            "[segments.dir]\nstyle = \"tilde\"\nfg = 75\n",
        ))
        .unwrap();

        assert_eq!(cfg.segments.dir.style, DirStyle::Tilde);
        assert_eq!(cfg.segments.dir.style_cfg.fg, Some(ColorSpec::Index(75)));
        assert_eq!(cfg.segments.dir.style_cfg.priority, 42);
        assert_eq!(cfg.segments.dir.style_cfg.max_width, Some(50));

        let mut expected = non_default_config();
        expected.segments.dir.style = DirStyle::Tilde;
        expected.segments.dir.style_cfg.fg = Some(ColorSpec::Index(75));
        assert_eq!(cfg, expected);
    }

    #[test]
    fn apply_value_rejects_an_unknown_key() {
        let mut cfg = Config::default();

        let err = cfg.apply_value(&override_table("bogus = 1")).unwrap_err();
        assert!(err.to_string().contains("bogus"), "{err}");

        let err = cfg
            .apply_value(&override_table("[segments.dir]\nbogus = 1"))
            .unwrap_err();
        assert!(err.to_string().contains("bogus"), "{err}");

        // A rejected override leaves the configuration alone.
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn apply_value_rejects_a_non_table() {
        let mut cfg = Config::default();
        let err = cfg
            .apply_value(&toml::Value::String("nord".to_string()))
            .unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }), "{err:?}");
        assert!(err.to_string().contains("override table"), "{err}");
        assert!(err.to_string().contains("string"), "{err}");
    }

    #[test]
    fn apply_value_rejects_a_table_scalar_mismatch() {
        let mut cfg = Config::default();

        let err = cfg
            .apply_value(&override_table("layout = \"wrap\""))
            .unwrap_err();
        assert!(err.to_string().contains("`layout`"), "{err}");

        let err = cfg.apply_value(&override_table("theme = {}")).unwrap_err();
        assert!(err.to_string().contains("`theme`"), "{err}");
    }

    #[test]
    fn apply_value_is_idempotent() {
        let over = override_table(
            "[layout]\nfallback_width = 40\nleft = [\"dir\", \"git\"]\n[segments.dir]\npriority = 3\n",
        );

        let mut once = non_default_config();
        once.apply_value(&over).unwrap();
        assert_eq!(once.layout.fallback_width, Some(40));
        assert_eq!(once.layout.left, vec![SegmentId::Dir, SegmentId::Git]);
        assert_eq!(once.segments.dir.style_cfg.priority, 3);

        let mut twice = non_default_config();
        twice.apply_value(&over).unwrap();
        twice.apply_value(&over).unwrap();
        assert_eq!(twice.layout.fallback_width, Some(40));
        // An array replaces what the config had, so a second application does
        // not append to it.
        assert_eq!(twice.layout.left, vec![SegmentId::Dir, SegmentId::Git]);
        assert_eq!(twice.segments.dir.style_cfg.priority, 3);

        assert_eq!(once, twice);
    }

    /// The fidelity oracle: a table that names nothing must leave every leaf
    /// exactly as it was, so anything the merge or the TOML round trip drops
    /// fails here rather than passing as a default.
    #[test]
    fn apply_value_with_an_empty_table_changes_nothing() {
        let mut cfg = non_default_config();
        let before = cfg.clone();

        cfg.apply_value(&override_table("")).unwrap();

        assert_eq!(cfg, before);
    }

    #[test]
    fn apply_value_inserts_keys_the_config_left_unset() {
        let mut cfg = Config::default();
        cfg.apply_value(&override_table(
            "[palette]\ndir_fg = \"#ff0000\"\n[segments.dir]\nicon = \"x\"\nfg = \"#00ff00\"\n",
        ))
        .unwrap();

        // Neither key is in the serialized config (`None` drops out of it), so
        // the merge has to insert them rather than overwrite them.
        assert_eq!(
            cfg.palette.dir_fg,
            Some(ColorSpec::Hex("#ff0000".to_string()))
        );
        assert_eq!(cfg.segments.dir.style_cfg.icon.as_deref(), Some("x"));
        assert_eq!(
            cfg.segments.dir.style_cfg.fg,
            Some(ColorSpec::Hex("#00ff00".to_string()))
        );
        // The keys the table did not name keep their defaults.
        assert_eq!(cfg.palette.git_fg, None);
        assert_eq!(cfg.segments.dir.style_cfg.priority, 0);
    }

    #[test]
    fn apply_value_replaces_a_scalar_override() {
        let mut cfg = non_default_config();
        cfg.apply_value(&override_table("separator = \" » \""))
            .unwrap();

        assert_eq!(cfg.separator, " » ");
    }

    #[test]
    fn apply_value_validates_the_merged_config_and_keeps_it_on_failure() {
        let mut cfg = non_default_config();
        let before = cfg.clone();

        // Either value is valid alone; the merged tree has warn above critical.
        let err = cfg
            .apply_value(&override_table(
                "[segments.context]\ncritical_percent = 50.0",
            ))
            .unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }), "{err:?}");
        assert!(err.to_string().contains("critical_percent"), "{err}");
        // A merge that fails validation is not applied at all.
        assert_eq!(cfg, before);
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
    fn apply_value_merges_and_clears_layout_lines() {
        let mut cfg = Config::default();
        cfg.apply_value(&override_table(
            r#"
            [[layout.lines]]
            left = ["model", "dir"]
            right = ["context"]

            [[layout.lines]]
            left = ["git"]
            right = ["quota"]
            "#,
        ))
        .unwrap();
        assert_eq!(
            cfg.layout.lines,
            vec![
                LayoutLine {
                    left: vec![SegmentId::Model, SegmentId::Dir],
                    right: vec![SegmentId::Context],
                },
                LayoutLine {
                    left: vec![SegmentId::Git],
                    right: vec![SegmentId::Quota],
                },
            ]
        );

        // Overriding back to `lines = []` with explicit `left`/`right` restores
        // single-line mode cleanly.
        cfg.apply_value(&override_table(
            r#"
            [layout]
            lines = []
            left = ["dir", "git"]
            right = ["context"]
            "#,
        ))
        .unwrap();
        assert!(cfg.layout.lines.is_empty());
        assert_eq!(cfg.layout.left, vec![SegmentId::Dir, SegmentId::Git]);
        assert_eq!(cfg.layout.right, vec![SegmentId::Context]);
        assert_eq!(
            cfg.layout.all_segments().collect::<Vec<_>>(),
            vec![SegmentId::Dir, SegmentId::Git, SegmentId::Context]
        );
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
    fn apply_value_switches_between_layout_presets_cleanly() {
        let mut cfg = Config::default();
        assert_eq!(cfg.layout.preset, LayoutPreset::Split);
        assert!(cfg.layout.lines.is_empty());

        cfg.apply_value(&override_table("[layout]\npreset = \"two-line\""))
            .unwrap();
        assert_eq!(cfg.layout.preset, LayoutPreset::TwoLine);
        assert!(cfg.layout.left.is_empty());
        assert!(cfg.layout.right.is_empty());
        assert_eq!(cfg.layout.lines.len(), 2);

        cfg.apply_value(&override_table("[layout]\npreset = \"split\""))
            .unwrap();
        assert_eq!(cfg.layout, LayoutConfig::default());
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
    fn apply_value_preset_and_side_overrides_clear_stale_layout_fields() {
        // 1. Custom `[layout] left = ["dir"]` + `apply_value(preset = "two-line")`
        //    -> clean `TwoLine` preset.
        let mut cfg = Config::parse_str("[layout]\nleft = [\"dir\"]\n", None).unwrap();
        cfg.apply_value(&override_table("[layout]\npreset = \"two-line\""))
            .unwrap();
        assert_eq!(cfg.layout, LayoutConfig::from_preset(LayoutPreset::TwoLine));

        // 2. Custom `[[layout.lines]]` + `apply_value(preset = "split")`
        //    -> clean `Split` preset.
        let mut cfg = Config::parse_str(
            "[[layout.lines]]\nleft = [\"model\"]\nright = [\"quota\"]\n",
            None,
        )
        .unwrap();
        cfg.apply_value(&override_table("[layout]\npreset = \"split\""))
            .unwrap();
        assert_eq!(cfg.layout, LayoutConfig::from_preset(LayoutPreset::Split));

        // 3. Custom `[[layout.lines]]` + `apply_value(left = ["dir"])`
        //    -> switches to single-line mode (`lines` empty, `left = [Dir]`).
        let mut cfg = Config::parse_str(
            "[[layout.lines]]\nleft = [\"model\"]\nright = [\"quota\"]\n",
            None,
        )
        .unwrap();
        cfg.apply_value(&override_table("[layout]\nleft = [\"dir\"]"))
            .unwrap();
        assert!(cfg.layout.lines.is_empty());
        assert_eq!(cfg.layout.left, vec![SegmentId::Dir]);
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
