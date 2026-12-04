//! TOML configuration loading, defaults, and validation for `hudr`.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::cli::{ColorArg, IconsArg, RenderArgs};
use crate::git::{DetachedMode, GitOptions};
use crate::state::{HarnessKind, IngestOptions};
use crate::theme::{Color, ColorMode, ColorSpec, IconMode, Palette, ThemePreset};

pub(crate) const MAX_CONFIG_BYTES: u64 = 256 * 1024;

/// Where a loaded [`Config`] originated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    Defaults,
    File(PathBuf),
}

/// Errors produced while loading or validating `config.toml`.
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

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, err } => write!(f, "failed to read {}: {err}", path.display()),
            Self::Parse { path, err } => write!(f, "invalid TOML in {}: {err}", path.display()),
            Self::Invalid {
                path: Some(p),
                message,
            } => write!(f, "invalid config in {}: {message}", p.display()),
            Self::Invalid {
                path: None,
                message,
            } => write!(f, "invalid config: {message}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Built-in statusline segment identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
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
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutMode {
    #[default]
    Truncate,
    Wrap,
}

/// How the `dir` segment formats the working directory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirStyle {
    #[default]
    Basename,
    Tilde,
    ProjectRel,
}

/// How detached Git `HEAD` is displayed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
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
#[derive(Debug, Clone, Deserialize)]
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
    /// when `path` is `None` or does not exist (without writing anything).
    pub fn load_from(path: Option<&Path>) -> Result<(Self, ConfigSource), ConfigError> {
        let Some(p) = path else {
            return Ok((Self::default(), ConfigSource::Defaults));
        };
        let file = match File::open(p) {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self::default(), ConfigSource::Defaults));
            }
            Err(err) => {
                return Err(ConfigError::Io {
                    path: p.to_path_buf(),
                    err,
                });
            }
        };
        let mut content = String::new();
        file.take(MAX_CONFIG_BYTES + 1)
            .read_to_string(&mut content)
            .map_err(|err| ConfigError::Io {
                path: p.to_path_buf(),
                err,
            })?;
        if content.len() as u64 > MAX_CONFIG_BYTES {
            return Err(ConfigError::Invalid {
                path: Some(p.to_path_buf()),
                message: format!("config file exceeds maximum size of {MAX_CONFIG_BYTES} bytes"),
            });
        }
        let cfg = Self::parse_str(&content, Some(p))?;
        Ok((cfg, ConfigSource::File(p.to_path_buf())))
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

    /// Apply CLI render overrides (`--color`, `--icons`) on top of file config.
    pub fn apply_cli_overrides(&mut self, args: &RenderArgs) {
        if let Some(color) = args.color {
            self.color = match color {
                ColorArg::Auto => ColorMode::Auto,
                ColorArg::Always => ColorMode::Always,
                ColorArg::Ansi256 => ColorMode::Ansi256,
                ColorArg::Never => ColorMode::Never,
            };
        }
        if let Some(icons) = args.icons {
            self.icons = match icons {
                IconsArg::Nerd => IconMode::Nerd,
                IconsArg::Unicode => IconMode::Unicode,
                IconsArg::Ascii => IconMode::Ascii,
                IconsArg::None => IconMode::None,
            };
        }
    }

    /// Build [`IngestOptions`] derived from this configuration and an optional
    /// explicit CLI harness override.
    pub fn ingest_options(&self, harness_override: Option<HarnessKind>) -> IngestOptions {
        let effort_active = self.segments.effort.style_cfg.enabled
            && (self.layout.left.contains(&SegmentId::Effort)
                || self.layout.right.contains(&SegmentId::Effort));
        IngestOptions {
            harness_override,
            strip_effort_suffix: self.segments.model.strip_effort_suffix && effort_active,
            claude_settings_fallback: self.segments.effort.claude_settings_fallback
                && effort_active,
            codex_config_fallback: effort_active,
            git: GitOptions {
                detached: self.segments.git.detached.into(),
                show_state: self.segments.git.show_state,
            },
        }
    }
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

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutConfig {
    pub mode: LayoutMode,
    pub padding: u16,
    pub fallback_width: Option<u16>,
    pub left: Vec<SegmentId>,
    pub right: Vec<SegmentId>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Truncate,
            padding: 0,
            fallback_width: None,
            left: vec![
                SegmentId::Dir,
                SegmentId::Git,
                SegmentId::TokensIn,
                SegmentId::TokensOut,
                SegmentId::Context,
                SegmentId::Model,
                SegmentId::Effort,
                SegmentId::Subagents,
                SegmentId::Tasks,
                SegmentId::Quota,
            ],
            right: Vec::new(),
        }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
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
    pub tasks_fg: Option<ColorSpec>,
    pub quota_fg: Option<ColorSpec>,
    pub cost_fg: Option<ColorSpec>,
    pub session_fg: Option<ColorSpec>,
    pub sandbox_fg: Option<ColorSpec>,
    pub vim_fg: Option<ColorSpec>,
    pub mode_fg: Option<ColorSpec>,
    pub ttft_fg: Option<ColorSpec>,
}

#[derive(Debug, Clone)]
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
}

/// Partial TOML patch for [`CommonSegmentConfig`] so unspecified fields
/// preserve each segment's own defaults instead of falling back to a single
/// generic `CommonSegmentConfig::default()`.
#[derive(Debug, Default, Deserialize)]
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

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawDirSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    style: Option<DirStyle>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawGitSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    detached: Option<DetachedStyle>,
    show_worktree: Option<bool>,
    show_state: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawModelSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    show_provider: Option<bool>,
    strip_effort_suffix: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawEffortSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    claude_settings_fallback: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawSubagentsSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    active_only: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawQuotaSegmentConfig {
    #[serde(flatten)]
    common: CommonSegmentPatch,
    show_below_percent: Option<f64>,
    warn_remaining_percent: Option<f64>,
    critical_remaining_percent: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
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
    tasks: Option<CommonSegmentPatch>,
    quota: Option<RawQuotaSegmentConfig>,
    cost: Option<CommonSegmentPatch>,
    session: Option<CommonSegmentPatch>,
    sandbox: Option<CommonSegmentPatch>,
    vim: Option<CommonSegmentPatch>,
    mode: Option<CommonSegmentPatch>,
    ttft: Option<CommonSegmentPatch>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(from = "RawSegmentsConfig")]
pub struct SegmentsConfig {
    pub dir: DirSegmentConfig,
    pub git: GitSegmentConfig,
    pub tokens_in: SimpleSegmentConfig,
    pub tokens_out: SimpleSegmentConfig,
    pub context: ContextSegmentConfig,
    pub model: ModelSegmentConfig,
    pub effort: EffortSegmentConfig,
    pub subagents: SubagentsSegmentConfig,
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
            if let Some(v) = patch.claude_settings_fallback {
                cfg.effort.claude_settings_fallback = v;
            }
        }
        if let Some(patch) = raw.subagents {
            cfg.subagents.style_cfg = patch.common.apply(cfg.subagents.style_cfg);
            if let Some(v) = patch.active_only {
                cfg.subagents.active_only = v;
            }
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

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone, Deserialize)]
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

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
pub struct EffortSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub claude_settings_fallback: bool,
}

impl Default for EffortSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 4, None),
            claude_settings_fallback: true,
        }
    }
}

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
pub struct QuotaSegmentConfig {
    pub style_cfg: CommonSegmentConfig,
    pub show_below_percent: f64,
    pub warn_remaining_percent: f64,
    pub critical_remaining_percent: f64,
}

impl Default for QuotaSegmentConfig {
    fn default() -> Self {
        Self {
            style_cfg: CommonSegmentConfig::new(true, 9, None),
            show_below_percent: 100.0,
            warn_remaining_percent: 25.0,
            critical_remaining_percent: 10.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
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
}
