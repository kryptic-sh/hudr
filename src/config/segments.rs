//! The `[segments]` tables: each segment's settings and defaults, and the patch
//! forms they are parsed from and serialized to.

use serde::{
    Deserialize,
    Serialize,
};

use crate::git::DetachedMode;
use crate::theme::ColorSpec;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::override_table;
    use crate::config::{
        Config,
        SegmentId,
    };
    use crate::theme::ThemePreset;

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
}
