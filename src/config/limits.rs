//! The limit a host sets on a loaded [`Config`] for a screen that shows only
//! ASCII.

use super::{
    CommonSegmentConfig,
    Config,
    ContextSegmentConfig,
    DirSegmentConfig,
    EffortSegmentConfig,
    GitSegmentConfig,
    LayoutConfig,
    LayoutLine,
    ModelSegmentConfig,
    QuotaSegmentConfig,
    SegmentsConfig,
    SimpleSegmentConfig,
    SubagentsSegmentConfig,
};
use crate::theme::IconMode;

// Each struct is taken apart without `..`, so that a new key does not compile
// until it is decided here whether it holds text that is drawn. Not so the
// palette, which holds only colors, and `[codex]`, which hudr does not draw.

impl Config {
    /// Limit what this configuration draws to ASCII, for a screen that cannot
    /// show anything else.
    ///
    /// [`IconMode::Nerd`] and [`IconMode::Unicode`] become [`IconMode::Ascii`],
    /// and [`IconMode::None`] stays. A segment's own [`icon`] that is not all ASCII
    /// is dropped, for the one of the resulting mode. A [`separator`] or context
    /// [`format`] that is not all ASCII becomes the default one. Everything else
    /// stays: for a bar without color, set [`Config::color`] to
    /// [`ColorMode::Never`]. Control characters and escape sequences are ASCII, so
    /// those that the config holds stay too.
    ///
    /// Call it last, after [`Config::apply_value`] and
    /// [`Config::apply_overrides`]: either can bring other characters back.
    ///
    /// The bar can still hold characters that are not ASCII: those in text from
    /// the payload, Git and paths, and the `…` where a text is cut to fit. That
    /// one is a single column wide, so a host can draw another character for it.
    ///
    /// [`ColorMode::Never`]: crate::theme::ColorMode::Never
    /// [`icon`]: CommonSegmentConfig::icon
    /// [`separator`]: Self::separator
    /// [`format`]: ContextSegmentConfig::format
    ///
    /// ```
    /// use hudr::config::Config;
    /// use hudr::theme::IconMode;
    ///
    /// let mut config = Config::parse_str("separator = \" · \"", None)?;
    /// config.limit_to_ascii();
    ///
    /// assert_eq!(config.icons, IconMode::Ascii);
    /// assert_eq!(config.separator, " | ");
    /// # Ok::<(), hudr::config::ConfigError>(())
    /// ```
    pub fn limit_to_ascii(&mut self) {
        let Self {
            icons,
            separator,
            segments,
            layout:
                LayoutConfig {
                    lines,
                    preset: _,
                    mode: _,
                    padding_cols: _,
                    fallback_width_cols: _,
                    left: _,
                    right: _,
                },
            theme: _,
            color: _,
            palette: _,
            codex: _,
        } = self;
        *icons = match *icons {
            IconMode::Nerd | IconMode::Unicode | IconMode::Ascii => IconMode::Ascii,
            IconMode::None => IconMode::None,
        };
        if !separator.is_ascii() {
            *separator = Self::default().separator;
        }
        segments.limit_to_ascii();
        // A row holds no text to limit.
        for LayoutLine { left: _, right: _ } in lines {}
    }
}

impl SegmentsConfig {
    fn limit_to_ascii(&mut self) {
        let Self {
            context,
            dir:
                DirSegmentConfig {
                    common: dir,
                    style: _,
                },
            git:
                GitSegmentConfig {
                    common: git,
                    detached: _,
                    show_worktree: _,
                    show_state: _,
                },
            tokens_in: SimpleSegmentConfig { common: tokens_in },
            tokens_out: SimpleSegmentConfig { common: tokens_out },
            model:
                ModelSegmentConfig {
                    common: model,
                    show_provider: _,
                    strip_effort_suffix: _,
                },
            effort: EffortSegmentConfig { common: effort },
            subagents:
                SubagentsSegmentConfig {
                    common: subagents,
                    active_only: _,
                },
            background: SimpleSegmentConfig { common: background },
            tasks: SimpleSegmentConfig { common: tasks },
            quota:
                QuotaSegmentConfig {
                    common: quota,
                    show_below_percent: _,
                    warn_remaining_percent: _,
                    critical_remaining_percent: _,
                    gauge: _,
                },
            cost: SimpleSegmentConfig { common: cost },
            session: SimpleSegmentConfig { common: session },
            sandbox: SimpleSegmentConfig { common: sandbox },
            vim: SimpleSegmentConfig { common: vim },
            mode: SimpleSegmentConfig { common: mode },
            ttft: SimpleSegmentConfig { common: ttft },
        } = self;
        context.limit_to_ascii();
        for common in [
            dir, git, tokens_in, tokens_out, model, effort, subagents, background, tasks, quota,
            cost, session, sandbox, vim, mode, ttft,
        ] {
            common.limit_to_ascii();
        }
    }
}

impl CommonSegmentConfig {
    fn limit_to_ascii(&mut self) {
        let Self {
            icon,
            enabled: _,
            priority: _,
            fg: _,
            bg: _,
            bold: _,
            max_width_cols: _,
        } = self;
        icon.take_if(|icon| !icon.is_ascii());
    }
}

impl ContextSegmentConfig {
    fn limit_to_ascii(&mut self) {
        let Self {
            format,
            enabled: _,
            priority: _,
            show_when_empty: _,
            warn_percent: _,
            critical_percent: _,
            filled_bg: _,
            filled_fg: _,
            warn_bg: _,
            warn_fg: _,
            critical_bg: _,
            critical_fg: _,
            empty_bg: _,
            empty_fg: _,
            bold_filled: _,
        } = self;
        if !format.is_ascii() {
            *format = Self::default().format;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        LayoutMode,
        LayoutPreset,
        SegmentId,
    };
    use crate::render::render;
    use crate::state::{
        HudState,
        ingest_bytes,
    };
    use crate::theme::ColorMode;

    /// Wide enough for every segment on one line.
    const WIDE_COLS: u16 = 1_000;

    const ICON_MODES: [IconMode; 4] = [
        IconMode::Nerd,
        IconMode::Unicode,
        IconMode::Ascii,
        IconMode::None,
    ];

    fn parse(toml: &str) -> Config {
        Config::parse_str(toml, None).unwrap()
    }

    fn limited(mut config: Config) -> Config {
        config.limit_to_ascii();
        config
    }

    /// The TOML name of every segment that has an icon: all but `context`.
    fn segments_with_an_icon() -> Vec<String> {
        let written = toml::Value::try_from(Config::default()).unwrap();
        let names: Vec<String> = written["segments"]
            .as_table()
            .unwrap()
            .keys()
            .filter(|name| *name != "context")
            .cloned()
            .collect();
        assert!(names.iter().any(|name| name == "quota"), "{names:?}");
        names
    }

    /// Every segment enabled, each with `icon` as its own where there is one.
    fn all_enabled(icon: Option<&str>) -> Config {
        let icon = icon.map_or_else(String::new, |icon| format!("icon = \"{icon}\"\n"));
        let tables: String = segments_with_an_icon()
            .iter()
            .map(|name| format!("[segments.{name}]\nenabled = true\n{icon}"))
            .collect();
        parse(&tables)
    }

    /// An ASCII payload with something to show for every segment.
    fn full_state(config: &Config) -> HudState {
        let json = br#"{
            "product": "hrdr",
            "cwd": "/nonexistent/proj",
            "branch": "main",
            "provider": "anthropic",
            "model": "claude-sonnet-4-6",
            "effort": "high",
            "tokens_in": 1200,
            "tokens_out": 90,
            "ctx_used": 900,
            "context_window": 1000,
            "subagents": [{"status": "running"}, {"status": "idle"}],
            "background_running": 2,
            "task_count": 3,
            "quota": {
                "five_hour": { "remaining_fraction": 0.05, "reset_in_seconds": 3230 },
                "weekly": { "remaining_fraction": 0.5, "reset_in_seconds": 30 },
                "requests": { "remaining_fraction": 0.9 }
            },
            "cost": { "total_cost_usd": 0.42 },
            "session_name": "sess",
            "sandbox": "Write",
            "vim": { "mode": "NORMAL" },
            "cycle_mode": "plan",
            "ttft": 0.42
        }"#;
        ingest_bytes(json, &config.ingest_options(None)).unwrap()
    }

    /// Both presets, and every segment on one line and over two.
    fn layouts() -> Vec<LayoutConfig> {
        use SegmentId::*;
        let left = vec![
            Dir, Git, TokensIn, TokensOut, Context, Model, Effort, Subagents, Background,
        ];
        let right = vec![Tasks, Quota, Cost, Session, Sandbox, Vim, Mode, Ttft];
        let mut layouts = vec![
            LayoutConfig::from_preset(LayoutPreset::Split),
            LayoutConfig::from_preset(LayoutPreset::TwoLine),
            LayoutConfig {
                left: left.clone(),
                right: right.clone(),
                ..LayoutConfig::default()
            },
            LayoutConfig {
                lines: vec![
                    LayoutLine {
                        left: left.clone(),
                        right: Vec::new(),
                    },
                    LayoutLine {
                        left: right,
                        right: left,
                    },
                ],
                ..LayoutConfig::default()
            },
        ];
        let wrapped = layouts.clone().into_iter().map(|layout| LayoutConfig {
            mode: LayoutMode::Wrap,
            ..layout
        });
        layouts.extend(wrapped);
        layouts
    }

    #[test]
    fn icons_become_ascii_and_none_stays_none() {
        for icons in ICON_MODES {
            let limited = limited(Config {
                icons,
                ..Config::default()
            });
            let expected = match icons {
                IconMode::None => IconMode::None,
                _ => IconMode::Ascii,
            };
            assert_eq!(limited.icons, expected, "{icons:?}");
        }
    }

    #[test]
    fn a_segments_own_icon_is_dropped_only_where_it_is_not_ascii() {
        for name in segments_with_an_icon() {
            let config = |icon: &str| {
                parse(&format!(
                    "icons = \"ascii\"\n[segments.{name}]\nbold = true\n{icon}"
                ))
            };
            for icon in ["★", "a★:"] {
                assert_eq!(
                    limited(config(&format!("icon = \"{icon}\""))),
                    config(""),
                    "{name} {icon}"
                );
            }
            for icon in ["", "#", "own:"] {
                let ascii = config(&format!("icon = \"{icon}\""));
                assert_ne!(ascii, config(""), "{name} {icon}");
                assert_eq!(limited(ascii.clone()), ascii, "{name} {icon}");
            }
        }
    }

    #[test]
    fn a_separator_or_context_format_is_reset_only_where_it_is_not_ascii() {
        let config = |separator: &str, format: &str| {
            parse(&format!(
                "icons = \"ascii\"\ncolor = \"always\"\nseparator = \"{separator}\"\n[segments.context]\nformat = \"{format}\""
            ))
        };
        let default_format = ContextSegmentConfig::default().format;
        assert_eq!(limited(config(" · ", "{pct}%")), config(" | ", "{pct}%"));
        assert_eq!(limited(config("", "▓ {pct}%")), config("", &default_format));
        assert_eq!(limited(config(" / ", "{pct}%")), config(" / ", "{pct}%"));
    }

    #[test]
    fn a_bar_from_an_ascii_payload_is_ascii_under_the_limit() {
        for icons in ICON_MODES {
            for icon in [None, Some("★"), Some("own:")] {
                let mut config = Config {
                    icons,
                    separator: " · ".to_string(),
                    ..all_enabled(icon)
                };
                config.segments.context.format = "▓ {pct}%".to_string();
                let state = full_state(&config);
                assert!(!render(&state, &config, Some(WIDE_COLS)).is_ascii());
                config.limit_to_ascii();

                for layout in layouts() {
                    for color in [ColorMode::Always, ColorMode::Never] {
                        let config = Config {
                            color,
                            layout: layout.clone(),
                            ..config.clone()
                        };
                        let bar = render(&state, &config, Some(WIDE_COLS));
                        assert!(bar.is_ascii(), "{config:?}: {bar}");

                        // Where texts are cut, only the ellipsis is not ASCII.
                        for cols in (0..=200).step_by(5) {
                            let bar = render(&state, &config, Some(cols));
                            assert!(
                                bar.replace('…', "").is_ascii(),
                                "{cols} columns, {config:?}: {bar}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_segment_falls_back_to_its_ascii_icon_or_to_none() {
        let everything = &layouts()[2];
        let bar = |icons, icon| {
            let mut config = Config {
                icons,
                color: ColorMode::Never,
                layout: everything.clone(),
                ..all_enabled(icon)
            };
            config.limit_to_ascii();
            render(&full_state(&config), &config, Some(WIDE_COLS))
        };

        let ascii = bar(IconMode::Nerd, Some("★"));
        for shown in [
            "dir:proj",
            "git:main",
            "in:1.2k",
            "out:90",
            "900/1k (90%)",
            "mdl:anthropic://claude-sonnet-4-6",
            "eff:high",
            "ag:1",
            "bg:2",
            "tsk:3",
            "q:five_hour 5%",
            "| $0.42",
            "ses:sess",
            "sbx:Write",
            "vim:NORMAL",
            "mode:plan",
            "ttft:0.42s",
        ] {
            assert!(ascii.contains(shown), "{shown}: {ascii}");
        }

        let none = bar(IconMode::None, Some("★"));
        assert!(!none.contains("dir:") && !none.contains("q:"), "{none}");
        assert_eq!(none, bar(IconMode::None, None));
    }

    /// What [`Config::limit_to_ascii`] says it does not cover.
    #[test]
    fn a_text_cut_to_fit_still_ends_in_an_ellipsis() {
        let mut config = parse(
            "color = \"never\"\n[segments.dir]\nmax_width_cols = 6\n[segments.model]\nmax_width_cols = 12",
        );
        config.limit_to_ascii();
        let bar = render(&full_state(&config), &config, Some(WIDE_COLS));
        let other: String = bar.chars().filter(|c| !c.is_ascii()).collect();
        assert_eq!(other, "……", "{bar}");
    }
}
