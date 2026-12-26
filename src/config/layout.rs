//! The `[layout]` table: width handling, the presets and the rows of segments.

use serde::{
    Deserialize,
    Serialize,
};

use super::SegmentId;

/// Width-handling mode when the rendered bar exceeds `terminal_width`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutMode {
    /// Shorten or leave out segments until the line fits, the highest
    /// [`priority`] number first.
    ///
    /// [`priority`]: super::CommonSegmentConfig::priority
    #[default]
    Truncate,
    /// Continue on further lines, the right side's segments after the left's.
    Wrap,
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
struct LayoutPatch {
    preset: Option<LayoutPreset>,
    mode: Option<LayoutMode>,
    padding_cols: Option<u16>,
    fallback_width_cols: Option<u16>,
    left: Option<Vec<SegmentId>>,
    right: Option<Vec<SegmentId>>,
    lines: Option<Vec<LayoutLine>>,
}

/// Statusline width, alignment, and row layout (`[layout]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(from = "LayoutPatch", into = "LayoutPatch")]
pub struct LayoutConfig {
    /// Built-in layout preset (`"split"` or `"two-line"`). During
    /// deserialization, this seeds the default `left`, `right`, and `lines`
    /// before any explicit overrides in the table are applied; see
    /// [`LayoutConfig::from_preset`] when constructing in Rust.
    pub preset: LayoutPreset,
    pub mode: LayoutMode,
    /// Columns taken off the available width, wherever that comes from.
    pub padding_cols: u16,
    /// Width in columns when neither the caller, the payload nor `$COLUMNS`
    /// gives one. With `None` or zero such a line is not fitted at all.
    pub fallback_width_cols: Option<u16>,
    pub left: Vec<SegmentId>,
    pub right: Vec<SegmentId>,
    /// Optional multi-line rows (`[[layout.lines]]`). When non-empty, each
    /// entry renders on its own line and takes precedence over `left` and
    /// `right`.
    pub lines: Vec<LayoutLine>,
}

impl From<LayoutPatch> for LayoutConfig {
    fn from(raw: LayoutPatch) -> Self {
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
            padding_cols: raw.padding_cols.unwrap_or(0),
            fallback_width_cols: raw.fallback_width_cols,
            left,
            right,
            lines,
        }
    }
}

impl From<LayoutConfig> for LayoutPatch {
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
            padding_cols: Some(cfg.padding_cols),
            fallback_width_cols: cfg.fallback_width_cols,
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
            padding_cols: 0,
            fallback_width_cols: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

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
}
