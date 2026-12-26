//! The `[segments]` tables: each segment's settings and defaults, and the patch
//! forms they are parsed from and serialized to.

use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{
    MapAccess,
    Visitor,
};
use serde::{
    Deserialize,
    Deserializer,
    Serialize,
};

use crate::git::DetachedMode;
use crate::theme::ColorSpec;

/// How the `dir` segment formats the working directory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirStyle {
    /// The last component of the path.
    #[default]
    Basename,
    /// The whole path, with the home directory as `~`.
    Tilde,
    /// The path from the project directory on, starting with that directory's
    /// name. Outside it, or without one, as [`Self::Basename`].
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

/// The settings every segment but `context` has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommonSegmentConfig {
    /// A segment also has to be named in the layout to show.
    pub enabled: bool,
    /// Under [`LayoutMode::Truncate`] the segment with the highest number is
    /// shortened or left out first.
    ///
    /// [`LayoutMode::Truncate`]: super::LayoutMode::Truncate
    pub priority: u8,
    /// `None` uses the icon set's; an empty string shows none.
    pub icon: Option<String>,
    /// `None` uses the palette's color for the segment.
    pub fg: Option<ColorSpec>,
    /// `None` leaves the terminal's background.
    pub bg: Option<ColorSpec>,
    pub bold: bool,
    /// Columns the segment may take, its icon included, before it is cut with a
    /// `…`. `None` sets no limit.
    pub max_width_cols: Option<usize>,
}

impl Default for CommonSegmentConfig {
    fn default() -> Self {
        Self::new(true, 5, None)
    }
}

impl CommonSegmentConfig {
    /// Settings with the default icon and colors, not bold.
    pub fn new(enabled: bool, priority: u8, max_width_cols: Option<usize>) -> Self {
        Self {
            enabled,
            priority,
            icon: None,
            fg: None,
            bg: None,
            bold: false,
            max_width_cols,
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
            max_width_cols: self.max_width_cols,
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
    max_width_cols: Option<usize>,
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
        if let Some(v) = self.max_width_cols {
            base.max_width_cols = Some(v);
        }
        base
    }
}

/// Defines the patch of a segment from the keys it has beside the shared ones.
/// Every key is optional.
///
/// It is parsed from a flat struct with every key. A `#[serde(flatten)]` there
/// would buffer every key that is not the segment's own, so an unknown key or a
/// wrong shared value would lose its line, and an unknown key the list of valid
/// ones. A key added to [`CommonSegmentPatch`] does not compile until it is here
/// too.
macro_rules! segment_patch {
    ($name:ident { $($key:ident: $value:ty),* $(,)? }) => {
        #[derive(Debug, Serialize)]
        struct $name {
            #[serde(flatten)]
            common: CommonSegmentPatch,
            $($key: Option<$value>,)*
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                // The shared keys come first, as the log cuts a long list.
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Flat {
                    enabled: Option<bool>,
                    priority: Option<u8>,
                    icon: Option<String>,
                    fg: Option<ColorSpec>,
                    bg: Option<ColorSpec>,
                    bold: Option<bool>,
                    max_width_cols: Option<usize>,
                    $($key: Option<$value>,)*
                }

                // Takes a table only: a derived struct also reads a list, by
                // position.
                struct TableVisitor;

                impl<'de> Visitor<'de> for TableVisitor {
                    type Value = Flat;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str(concat!("struct ", stringify!($name)))
                    }

                    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Flat, A::Error> {
                        Flat::deserialize(MapAccessDeserializer::new(map))
                    }
                }

                let flat = deserializer.deserialize_map(TableVisitor)?;
                Ok(Self {
                    common: CommonSegmentPatch {
                        enabled: flat.enabled,
                        priority: flat.priority,
                        icon: flat.icon,
                        fg: flat.fg,
                        bg: flat.bg,
                        bold: flat.bold,
                        max_width_cols: flat.max_width_cols,
                    },
                    $($key: flat.$key,)*
                })
            }
        }
    };
}

segment_patch!(DirSegmentPatch { style: DirStyle });

segment_patch!(GitSegmentPatch {
    detached: DetachedMode,
    show_worktree: bool,
    show_state: bool,
});

segment_patch!(ModelSegmentPatch {
    show_provider: bool,
    strip_effort_suffix: bool,
});

segment_patch!(EffortSegmentPatch {});

segment_patch!(SubagentsSegmentPatch { active_only: bool });

segment_patch!(QuotaSegmentPatch {
    show_below_percent: f64,
    warn_remaining_percent: f64,
    critical_remaining_percent: f64,
    gauge: QuotaGauge,
});

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct SegmentsPatch {
    dir: Option<DirSegmentPatch>,
    git: Option<GitSegmentPatch>,
    tokens_in: Option<CommonSegmentPatch>,
    tokens_out: Option<CommonSegmentPatch>,
    context: Option<ContextSegmentConfig>,
    model: Option<ModelSegmentPatch>,
    effort: Option<EffortSegmentPatch>,
    subagents: Option<SubagentsSegmentPatch>,
    background: Option<CommonSegmentPatch>,
    tasks: Option<CommonSegmentPatch>,
    quota: Option<QuotaSegmentPatch>,
    cost: Option<CommonSegmentPatch>,
    session: Option<CommonSegmentPatch>,
    sandbox: Option<CommonSegmentPatch>,
    vim: Option<CommonSegmentPatch>,
    mode: Option<CommonSegmentPatch>,
    ttft: Option<CommonSegmentPatch>,
}

/// The settings of each segment (`[segments]`).
///
/// Each segment has defaults of its own, those of this type's [`Default`]; a
/// key left out of a segment's table keeps that segment's.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(from = "SegmentsPatch", into = "SegmentsPatch")]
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

impl From<SegmentsPatch> for SegmentsConfig {
    fn from(raw: SegmentsPatch) -> Self {
        let mut cfg = Self::default();
        if let Some(patch) = raw.dir {
            cfg.dir.common = patch.common.apply(cfg.dir.common);
            if let Some(v) = patch.style {
                cfg.dir.style = v;
            }
        }
        if let Some(patch) = raw.git {
            cfg.git.common = patch.common.apply(cfg.git.common);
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
            cfg.tokens_in.common = patch.apply(cfg.tokens_in.common);
        }
        if let Some(patch) = raw.tokens_out {
            cfg.tokens_out.common = patch.apply(cfg.tokens_out.common);
        }
        if let Some(ctx) = raw.context {
            cfg.context = ctx;
        }
        if let Some(patch) = raw.model {
            cfg.model.common = patch.common.apply(cfg.model.common);
            if let Some(v) = patch.show_provider {
                cfg.model.show_provider = v;
            }
            if let Some(v) = patch.strip_effort_suffix {
                cfg.model.strip_effort_suffix = v;
            }
        }
        if let Some(patch) = raw.effort {
            cfg.effort.common = patch.common.apply(cfg.effort.common);
        }
        if let Some(patch) = raw.subagents {
            cfg.subagents.common = patch.common.apply(cfg.subagents.common);
            if let Some(v) = patch.active_only {
                cfg.subagents.active_only = v;
            }
        }
        if let Some(patch) = raw.background {
            cfg.background.common = patch.apply(cfg.background.common);
        }
        if let Some(patch) = raw.tasks {
            cfg.tasks.common = patch.apply(cfg.tasks.common);
        }
        if let Some(patch) = raw.quota {
            cfg.quota.common = patch.common.apply(cfg.quota.common);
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
            cfg.cost.common = patch.apply(cfg.cost.common);
        }
        if let Some(patch) = raw.session {
            cfg.session.common = patch.apply(cfg.session.common);
        }
        if let Some(patch) = raw.sandbox {
            cfg.sandbox.common = patch.apply(cfg.sandbox.common);
        }
        if let Some(patch) = raw.vim {
            cfg.vim.common = patch.apply(cfg.vim.common);
        }
        if let Some(patch) = raw.mode {
            cfg.mode.common = patch.apply(cfg.mode.common);
        }
        if let Some(patch) = raw.ttft {
            cfg.ttft.common = patch.apply(cfg.ttft.common);
        }
        cfg
    }
}

/// The patch form of the configuration, so it serializes into the same TOML
/// shape it was parsed from and merges with an override table.
impl From<SegmentsConfig> for SegmentsPatch {
    fn from(cfg: SegmentsConfig) -> Self {
        Self {
            dir: Some(DirSegmentPatch {
                common: cfg.dir.common.into_patch(),
                style: Some(cfg.dir.style),
            }),
            git: Some(GitSegmentPatch {
                common: cfg.git.common.into_patch(),
                detached: Some(cfg.git.detached),
                show_worktree: Some(cfg.git.show_worktree),
                show_state: Some(cfg.git.show_state),
            }),
            tokens_in: Some(cfg.tokens_in.common.into_patch()),
            tokens_out: Some(cfg.tokens_out.common.into_patch()),
            context: Some(cfg.context),
            model: Some(ModelSegmentPatch {
                common: cfg.model.common.into_patch(),
                show_provider: Some(cfg.model.show_provider),
                strip_effort_suffix: Some(cfg.model.strip_effort_suffix),
            }),
            effort: Some(EffortSegmentPatch {
                common: cfg.effort.common.into_patch(),
            }),
            subagents: Some(SubagentsSegmentPatch {
                common: cfg.subagents.common.into_patch(),
                active_only: Some(cfg.subagents.active_only),
            }),
            background: Some(cfg.background.common.into_patch()),
            tasks: Some(cfg.tasks.common.into_patch()),
            quota: Some(QuotaSegmentPatch {
                common: cfg.quota.common.into_patch(),
                show_below_percent: Some(cfg.quota.show_below_percent),
                warn_remaining_percent: Some(cfg.quota.warn_remaining_percent),
                critical_remaining_percent: Some(cfg.quota.critical_remaining_percent),
                gauge: Some(cfg.quota.gauge),
            }),
            cost: Some(cfg.cost.common.into_patch()),
            session: Some(cfg.session.common.into_patch()),
            sandbox: Some(cfg.sandbox.common.into_patch()),
            vim: Some(cfg.vim.common.into_patch()),
            mode: Some(cfg.mode.common.into_patch()),
            ttft: Some(cfg.ttft.common.into_patch()),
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

/// A segment with no settings of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleSegmentConfig {
    pub common: CommonSegmentConfig,
}

impl Default for SimpleSegmentConfig {
    fn default() -> Self {
        Self::new(true, 5, None)
    }
}

impl SimpleSegmentConfig {
    fn new(enabled: bool, priority: u8, max_width_cols: Option<usize>) -> Self {
        Self {
            common: CommonSegmentConfig::new(enabled, priority, max_width_cols),
        }
    }
}

/// The working directory (`[segments.dir]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirSegmentConfig {
    pub common: CommonSegmentConfig,
    pub style: DirStyle,
}

impl Default for DirSegmentConfig {
    fn default() -> Self {
        Self {
            common: CommonSegmentConfig::new(true, 0, Some(32)),
            style: DirStyle::Basename,
        }
    }
}

/// The branch or detached commit (`[segments.git]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSegmentConfig {
    pub common: CommonSegmentConfig,
    pub detached: DetachedMode,
    /// Add the linked worktree's name in parentheses.
    pub show_worktree: bool,
    /// Add the operation in progress, such as `REBASE`.
    pub show_state: bool,
}

impl Default for GitSegmentConfig {
    fn default() -> Self {
        Self {
            common: CommonSegmentConfig::new(true, 2, Some(36)),
            detached: DetachedMode::Sha,
            show_worktree: false,
            show_state: false,
        }
    }
}

/// The context window gauge (`[segments.context]`).
///
/// The `filled_*`, `warn_*` and `critical_*` colors are for the used share of
/// the gauge, by how full it is, and the `empty_*` ones for the rest. `None`
/// uses the [`Palette`] color of the same name, such as
/// [`Palette::context_filled_bg`].
///
/// [`Palette`]: crate::theme::Palette
/// [`Palette::context_filled_bg`]: crate::theme::Palette::context_filled_bg
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextSegmentConfig {
    /// As [`CommonSegmentConfig::enabled`].
    pub enabled: bool,
    /// As [`CommonSegmentConfig::priority`].
    pub priority: u8,
    /// The gauge's text, where `{used}` and `{max}` stand for the token counts
    /// and `{pct}` for the percentage used, without its sign. Not used without
    /// color or where the window's size is unknown: the text is then fixed.
    pub format: String,
    /// Show the segment while no context is used. It still needs a window or a
    /// usage from the payload.
    pub show_when_empty: bool,
    /// Percentage used from which the `warn_*` colors apply.
    pub warn_percent: f64,
    /// Percentage used from which the `critical_*` colors apply. They also do
    /// once the harness is due to compact the context.
    pub critical_percent: f64,
    pub filled_bg: Option<ColorSpec>,
    pub filled_fg: Option<ColorSpec>,
    pub warn_bg: Option<ColorSpec>,
    pub warn_fg: Option<ColorSpec>,
    pub critical_bg: Option<ColorSpec>,
    pub critical_fg: Option<ColorSpec>,
    pub empty_bg: Option<ColorSpec>,
    pub empty_fg: Option<ColorSpec>,
    /// Bold text on the used share, whichever colors it has.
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

/// The model's name (`[segments.model]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSegmentConfig {
    pub common: CommonSegmentConfig,
    /// Put the provider in front, as `provider://model`, where the payload
    /// names one.
    pub show_provider: bool,
    /// Take an effort such as `(high)` off the end of the name while the
    /// `effort` segment is enabled and in the layout, and the payload reports
    /// one.
    pub strip_effort_suffix: bool,
}

impl Default for ModelSegmentConfig {
    fn default() -> Self {
        Self {
            common: CommonSegmentConfig::new(true, 3, Some(40)),
            show_provider: true,
            strip_effort_suffix: true,
        }
    }
}

/// The reasoning effort (`[segments.effort]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortSegmentConfig {
    pub common: CommonSegmentConfig,
}

impl Default for EffortSegmentConfig {
    fn default() -> Self {
        Self {
            common: CommonSegmentConfig::new(true, 4, None),
        }
    }
}

/// The sub-agent counts (`[segments.subagents]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentsSegmentConfig {
    pub common: CommonSegmentConfig,
    /// Show how many are running, rather than `running/total`. `false` also
    /// shows only `running` where the total is unknown.
    pub active_only: bool,
}

impl Default for SubagentsSegmentConfig {
    fn default() -> Self {
        Self {
            common: CommonSegmentConfig::new(true, 7, None),
            active_only: true,
        }
    }
}

/// The rate-limit gauges (`[segments.quota]`), one for each window.
///
/// In `common`, `fg` colors the filled share of every gauge, in place of the
/// ok, warn and critical colors, and `bg` the rest of it.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaSegmentConfig {
    pub common: CommonSegmentConfig,
    /// Hide a window with more than this percentage left.
    pub show_below_percent: f64,
    /// Percentage left at or below which a window takes the warn color.
    pub warn_remaining_percent: f64,
    /// Percentage left at or below which a window takes the critical color.
    pub critical_remaining_percent: f64,
    pub gauge: QuotaGauge,
}

impl Default for QuotaSegmentConfig {
    fn default() -> Self {
        Self {
            common: CommonSegmentConfig::new(true, 9, None),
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
    use crate::config::overrides::tests::non_default_config;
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
        assert_eq!(cfg.segments.dir.common.fg, Some(ColorSpec::Index(75)));
        // Partial override must preserve per-segment defaults!
        assert!(cfg.segments.dir.common.enabled);
        assert_eq!(cfg.segments.dir.common.priority, 0);
        assert_eq!(cfg.segments.dir.common.max_width_cols, Some(32));
        assert!(!cfg.segments.cost.common.enabled);
        assert_eq!(cfg.segments.cost.common.priority, 10);
        assert!(!cfg.segments.session.common.enabled);
        assert_eq!(cfg.segments.session.common.priority, 11);
        assert_eq!(cfg.segments.session.common.max_width_cols, Some(28));
        assert_eq!(cfg.segments.model.common.priority, 3);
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
    fn each_detached_spelling_parses_and_is_written_back() {
        assert_eq!(Config::default().segments.git.detached, DetachedMode::Sha);

        for (spelling, mode) in [
            ("sha", DetachedMode::Sha),
            ("tag_or_sha", DetachedMode::TagOrSha),
            ("hide", DetachedMode::Hide),
        ] {
            let toml = format!("[segments.git]\ndetached = \"{spelling}\"\n");
            let cfg = Config::parse_str(&toml, None).unwrap();
            assert_eq!(cfg.segments.git.detached, mode);
            assert_eq!(cfg.ingest_options(None).git.detached, mode);

            let written = toml::Value::try_from(&cfg).unwrap();
            assert_eq!(
                written["segments"]["git"]["detached"].as_str(),
                Some(spelling)
            );
        }
    }

    #[test]
    fn an_unknown_detached_spelling_is_refused_with_the_known_ones() {
        const MESSAGE: &str =
            "unknown variant `bogus`, expected one of `sha`, `tag_or_sha`, `hide`";
        let toml = "[segments.git]\ndetached = \"bogus\"\n";

        let err = Config::parse_str(toml, None).unwrap_err();
        assert!(err.to_string().contains(MESSAGE), "{err}");

        let mut cfg = Config::default();
        let err = cfg.apply_value(&override_table(toml)).unwrap_err();
        assert!(err.to_string().contains(MESSAGE), "{err}");
    }

    /// The table of each segment, with every key it has.
    fn segment_tables() -> Vec<(String, toml::Table)> {
        let written = toml::Value::try_from(non_default_config().segments).unwrap();
        let toml::Value::Table(segments) = written else {
            panic!("{written:?}");
        };
        assert!(segments.contains_key("dir") && segments.contains_key("context"));
        segments
            .into_iter()
            .map(|(name, keys)| (name, keys.try_into().unwrap()))
            .collect()
    }

    #[test]
    fn an_unknown_key_in_any_segment_is_placed_and_the_valid_ones_are_listed() {
        for (name, table) in segment_tables() {
            let toml = format!("[segments.{name}]\npriority = 3\n\n  bogus = 1\n");
            let placed = Config::parse_str(&toml, None).unwrap_err().to_string();
            assert!(placed.contains("at line 4, column 3\n"), "{name}: {placed}");

            let merged = Config::default()
                .apply_value(&override_table(&toml))
                .unwrap_err()
                .to_string();
            for message in [placed, merged] {
                let (_, listed) = message
                    .split_once("unknown field `bogus`, expected one of ")
                    .unwrap_or_else(|| panic!("{name}: {message}"));
                let mut listed: Vec<&str> = listed
                    .lines()
                    .next()
                    .unwrap()
                    .split(", ")
                    .map(|key| key.trim_matches('`'))
                    .collect();
                listed.sort_unstable();
                let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
                keys.sort_unstable();
                assert_eq!(listed, keys, "{name}");
            }
        }
    }

    #[test]
    fn a_wrong_value_for_any_key_of_any_segment_is_placed() {
        for (name, table) in segment_tables() {
            for key in table.keys() {
                // No key takes a date.
                let start = format!("  {key} = ");
                let toml = format!("[segments.{name}]\n\n{start}2026-12-27\n");
                let err = Config::parse_str(&toml, None).unwrap_err().to_string();
                let place = format!("at line 3, column {}\n", start.len() + 1);
                assert!(err.contains(&place), "no {place:?} in {name}: {err}");
            }
        }
    }

    #[test]
    fn a_list_in_place_of_a_segment_table_is_refused_as_a_list() {
        for (name, patch) in [
            ("dir", "DirSegmentPatch"),
            ("git", "GitSegmentPatch"),
            ("model", "ModelSegmentPatch"),
            ("effort", "EffortSegmentPatch"),
            ("subagents", "SubagentsSegmentPatch"),
            ("quota", "QuotaSegmentPatch"),
        ] {
            let message = format!("invalid type: sequence, expected struct {patch}");
            for toml in [
                format!("[[segments.{name}]]\nbold = true\n"),
                format!("[segments]\n{name} = []\n"),
            ] {
                let err = Config::parse_str(&toml, None).unwrap_err().to_string();
                assert!(err.contains(&message), "{toml}: {err}");
            }
        }
    }
}
