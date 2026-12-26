//! Overrides layered on a loaded [`Config`]: render-time options and a caller's
//! TOML table.

use super::{
    Config,
    ConfigError,
};
use crate::state::HarnessKind;
use crate::theme::{
    ColorMode,
    IconMode,
};

/// Render-time overrides applied on top of a loaded [`Config`], as the command
/// line supplies them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ConfigOverrides {
    pub color: Option<ColorMode>,
    pub icons: Option<IconMode>,
    /// Not a config setting, so [`Config::apply_overrides`] leaves it alone:
    /// pass it to [`Config::ingest_options`]. `None` detects the harness.
    pub harness: Option<HarnessKind>,
}

impl Config {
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
    ///
    /// # Errors
    ///
    /// [`ConfigError::Override`] if the merged config does not parse,
    /// [`ConfigError::Serialize`] if this configuration holds a value TOML
    /// cannot, and otherwise what [`Config::validate`] returns, or
    /// [`ConfigError::Invalid`] where `value`, or a key in it, is a table and
    /// should not be, or the other way round. The configuration is then
    /// unchanged.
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

        let mut merged =
            toml::Value::try_from(&*self).map_err(|err| ConfigError::Serialize { err })?;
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

        let merged: Self = merged
            .try_into()
            .map_err(|err| ConfigError::Override { err })?;
        merged.validate(None)?;
        *self = merged;
        Ok(())
    }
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

#[cfg(test)]
pub(super) mod tests {
    use std::error::Error;

    use super::*;
    use crate::config::tests::override_table;
    use crate::config::{
        CommonSegmentConfig,
        ContextSegmentConfig,
        DirStyle,
        LayoutConfig,
        LayoutLine,
        LayoutMode,
        LayoutPreset,
        QuotaGauge,
        SegmentId,
    };
    use crate::git::DetachedMode;
    use crate::theme::{
        ColorSpec,
        ThemePreset,
    };

    /// A segment style whose every leaf differs from the built-in styles.
    /// `enabled` is passed in, since each segment's default is its own.
    fn non_default_style(enabled: bool, priority: u8) -> CommonSegmentConfig {
        CommonSegmentConfig {
            enabled,
            priority,
            icon: Some(format!("#{priority}")),
            fg: Some(ColorSpec::Index(priority)),
            bg: Some(ColorSpec::Text(format!("#0b{priority:02x}0c"))),
            bold: true,
            max_width_cols: Some(usize::from(priority) + 8),
        }
    }

    /// A configuration whose every leaf differs from the built-in defaults, so
    /// a value the merge or the TOML round trip drops cannot pass for a default.
    pub(in crate::config) fn non_default_config() -> Config {
        let mut cfg = Config {
            theme: ThemePreset::Nord,
            icons: IconMode::Ascii,
            color: ColorMode::Never,
            separator: " · ".to_string(),
            ..Config::default()
        };

        cfg.layout.preset = LayoutPreset::TwoLine;
        cfg.layout.mode = LayoutMode::Wrap;
        cfg.layout.padding_cols = 2;
        cfg.layout.fallback_width_cols = Some(60);
        cfg.layout.left = vec![SegmentId::Dir];
        cfg.layout.right = vec![SegmentId::Cost];
        cfg.layout.lines = vec![LayoutLine {
            left: vec![SegmentId::Model],
            right: vec![SegmentId::Quota],
        }];

        // Both colour forms, a hex string and an ANSI-256 index.
        cfg.palette.separator_fg = Some(ColorSpec::Index(200));
        cfg.palette.provider_fg = Some(ColorSpec::Text("#c0ffee".to_string()));
        cfg.palette.dir_fg = Some(ColorSpec::Text("#010203".to_string()));
        cfg.palette.git_fg = Some(ColorSpec::Index(201));
        cfg.palette.tokens_in_fg = Some(ColorSpec::Text("#0a0b0c".to_string()));
        cfg.palette.tokens_out_fg = Some(ColorSpec::Index(202));
        cfg.palette.model_fg = Some(ColorSpec::Text("#0d0e0f".to_string()));
        cfg.palette.effort_fg = Some(ColorSpec::Index(203));
        cfg.palette.subagents_fg = Some(ColorSpec::Text("#101112".to_string()));
        cfg.palette.background_fg = Some(ColorSpec::Index(208));
        cfg.palette.tasks_fg = Some(ColorSpec::Index(204));
        cfg.palette.quota_fg = Some(ColorSpec::Text("#131415".to_string()));
        cfg.palette.cost_fg = Some(ColorSpec::Index(205));
        cfg.palette.session_fg = Some(ColorSpec::Text("#161718".to_string()));
        cfg.palette.sandbox_fg = Some(ColorSpec::Index(206));
        cfg.palette.vim_fg = Some(ColorSpec::Text("#191a1b".to_string()));
        cfg.palette.mode_fg = Some(ColorSpec::Index(207));
        cfg.palette.ttft_fg = Some(ColorSpec::Text("#1c1d1e".to_string()));

        cfg.codex.use_colors = Some(false);
        cfg.codex.combine_model_reasoning = false;
        cfg.codex.show_branch_changes = true;
        cfg.codex.include_quota = true;
        cfg.codex.include_tasks = true;
        cfg.codex.context_items = vec!["ctx".to_string()];
        cfg.codex.quota_items = vec!["bucket".to_string()];

        cfg.segments.dir.common = non_default_style(false, 42);
        cfg.segments.dir.style = DirStyle::Tilde;
        cfg.segments.git.common = non_default_style(false, 100);
        cfg.segments.git.detached = DetachedMode::Hide;
        cfg.segments.git.show_worktree = true;
        cfg.segments.git.show_state = true;
        cfg.segments.tokens_in.common = non_default_style(false, 101);
        cfg.segments.tokens_out.common = non_default_style(false, 102);
        cfg.segments.context = ContextSegmentConfig {
            enabled: false,
            priority: 90,
            format: " {used}/{max} ".to_string(),
            show_when_empty: true,
            warn_percent: 60.0,
            critical_percent: 80.0,
            filled_bg: Some(ColorSpec::Index(220)),
            filled_fg: Some(ColorSpec::Text("#0a0b0c".to_string())),
            warn_bg: Some(ColorSpec::Index(221)),
            warn_fg: Some(ColorSpec::Text("#0d0e0f".to_string())),
            critical_bg: Some(ColorSpec::Index(222)),
            critical_fg: Some(ColorSpec::Text("#101112".to_string())),
            empty_bg: Some(ColorSpec::Index(223)),
            empty_fg: Some(ColorSpec::Text("#131415".to_string())),
            bold_filled: true,
        };
        cfg.segments.model.common = non_default_style(false, 103);
        cfg.segments.model.show_provider = false;
        cfg.segments.model.strip_effort_suffix = false;
        cfg.segments.effort.common = non_default_style(false, 104);
        cfg.segments.subagents.common = non_default_style(false, 105);
        cfg.segments.subagents.active_only = false;
        cfg.segments.background.common = non_default_style(false, 114);
        cfg.segments.tasks.common = non_default_style(false, 106);
        cfg.segments.quota.common = non_default_style(false, 107);
        cfg.segments.quota.show_below_percent = 90.0;
        cfg.segments.quota.warn_remaining_percent = 40.0;
        cfg.segments.quota.critical_remaining_percent = 20.0;
        cfg.segments.quota.gauge = QuotaGauge::Used;
        cfg.segments.cost.common = non_default_style(true, 108);
        cfg.segments.session.common = non_default_style(true, 109);
        cfg.segments.sandbox.common = non_default_style(true, 110);
        cfg.segments.vim.common = non_default_style(true, 111);
        cfg.segments.mode.common = non_default_style(true, 112);
        cfg.segments.ttft.common = non_default_style(true, 113);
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
        assert_eq!(cfg.layout.padding_cols, 2);
        assert_eq!(cfg.layout.fallback_width_cols, Some(60));
        assert_eq!(cfg.layout.right, vec![SegmentId::Cost]);
        assert_eq!(
            cfg.palette.dir_fg,
            Some(ColorSpec::Text("#010203".to_string()))
        );
        assert_eq!(cfg.segments.dir.common.priority, 42);
        assert_eq!(cfg.segments.dir.common.max_width_cols, Some(50));
        assert_eq!(cfg.segments.git.detached, DetachedMode::Hide);
        assert_eq!(cfg.segments.context.warn_percent, 60.0);
        assert_eq!(cfg.segments.quota.warn_remaining_percent, 40.0);
        assert_eq!(cfg.segments.quota.gauge, QuotaGauge::Used);
        assert!(cfg.segments.session.common.enabled);
        assert!(!cfg.codex.combine_model_reasoning);
        assert_eq!(cfg.codex.context_items, vec!["ctx".to_string()]);

        let mut expected = non_default_config();
        expected.layout.mode = LayoutMode::Truncate;
        assert_eq!(cfg, expected);
    }

    #[test]
    fn apply_value_merges_nested_tables_leaf_by_leaf() {
        let mut cfg = non_default_config();
        cfg.apply_value(&override_table("[layout]\nfallback_width_cols = 40"))
            .unwrap();

        assert_eq!(cfg.layout.fallback_width_cols, Some(40));
        assert_eq!(cfg.layout.mode, LayoutMode::Wrap);
        assert_eq!(cfg.layout.padding_cols, 2);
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
        assert_eq!(cfg.segments.dir.common.fg, Some(ColorSpec::Index(75)));
        assert_eq!(cfg.segments.dir.common.priority, 42);
        assert_eq!(cfg.segments.dir.common.max_width_cols, Some(50));

        let mut expected = non_default_config();
        expected.segments.dir.style = DirStyle::Tilde;
        expected.segments.dir.common.fg = Some(ColorSpec::Index(75));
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
    fn apply_value_keeps_the_parse_error_as_the_source() {
        let mut cfg = Config::default();
        let parse = cfg.apply_value(&override_table("bogus = 1")).unwrap_err();
        assert!(matches!(parse, ConfigError::Override { .. }), "{parse:?}");
        let source = parse.source().unwrap();
        assert!(source.is::<toml::de::Error>());
        assert_eq!(
            parse.to_string(),
            format!("invalid configuration: {source}")
        );
    }

    // Only a `usize` of 64 bits holds a number past TOML's `i64` integers.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn apply_value_keeps_the_serialize_error_as_the_source() {
        let mut cfg = Config::default();
        cfg.segments.dir.common.max_width_cols = Some(usize::MAX);
        let serialize = cfg.apply_value(&override_table("")).unwrap_err();
        assert!(
            matches!(serialize, ConfigError::Serialize { .. }),
            "{serialize:?}"
        );
        let source = serialize.source().unwrap();
        assert!(source.is::<toml::ser::Error>());
        assert_eq!(
            serialize.to_string(),
            format!(
                "invalid configuration: cannot serialize the config being overridden: {source}"
            )
        );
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
            "[layout]\nfallback_width_cols = 40\nleft = [\"dir\", \"git\"]\n[segments.dir]\npriority = 3\n",
        );

        let mut once = non_default_config();
        once.apply_value(&over).unwrap();
        assert_eq!(once.layout.fallback_width_cols, Some(40));
        assert_eq!(once.layout.left, vec![SegmentId::Dir, SegmentId::Git]);
        assert_eq!(once.segments.dir.common.priority, 3);

        let mut twice = non_default_config();
        twice.apply_value(&over).unwrap();
        twice.apply_value(&over).unwrap();
        assert_eq!(twice.layout.fallback_width_cols, Some(40));
        // An array replaces what the config had, so a second application does
        // not append to it.
        assert_eq!(twice.layout.left, vec![SegmentId::Dir, SegmentId::Git]);
        assert_eq!(twice.segments.dir.common.priority, 3);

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
            Some(ColorSpec::Text("#ff0000".to_string()))
        );
        assert_eq!(cfg.segments.dir.common.icon.as_deref(), Some("x"));
        assert_eq!(
            cfg.segments.dir.common.fg,
            Some(ColorSpec::Text("#00ff00".to_string()))
        );
        // The keys the table did not name keep their defaults.
        assert_eq!(cfg.palette.git_fg, None);
        assert_eq!(cfg.segments.dir.common.priority, 0);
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
}
