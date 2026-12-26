//! `hudr` — fast, zero-fork, cross-platform statusline renderer for LLM tools.

#![forbid(unsafe_code)]

use std::fmt::Write as _;

pub mod claude;
/// Command-line parsing, completions and man pages; needs the `cli` feature.
#[cfg(feature = "cli")]
pub mod cli;
/// Codex `config.toml` synchronisation; needs the `cli` feature (`toml_edit`).
#[cfg(feature = "cli")]
pub mod codex;
pub mod config;
/// The `hudr doctor` diagnostic subcommand; needs the `cli` feature.
#[cfg(feature = "cli")]
pub mod doctor;
pub mod format;
pub mod git;
pub mod logfile;
pub mod paths;
/// The `hudr preview` sample payloads; needs the `cli` feature.
#[cfg(feature = "cli")]
pub mod preview;
pub mod render;
#[cfg(feature = "cli")]
mod run;
pub mod segments;
pub mod state;
pub mod theme;

#[cfg(feature = "cli")]
pub use run::{
    RenderError,
    run_render_best_effort,
    run_render_from_reader,
    run_render_reporting,
};

/// Maximum bytes read from `stdin` on a render invocation (1 MiB).
pub const STDIN_MAX_BYTES: u64 = 1024 * 1024;

/// Dropped payload fields named in [`dropped_fields_warning`]; the rest are
/// counted.
const MAX_REPORTED_FIELDS: usize = 5;

/// Characters of each dropped field's path shown in [`dropped_fields_warning`];
/// a longer path is cut and ends in `…`.
const MAX_REPORTED_FIELD_CHARS: usize = 80;

/// A one-line warning naming `dropped` payload fields. Only the first few are
/// named, the rest counted, and a very long path is cut short, so a payload
/// full of bad fields or long keys cannot flood the log.
pub fn dropped_fields_warning(dropped: &[String]) -> String {
    let shown = &dropped[..dropped.len().min(MAX_REPORTED_FIELDS)];
    let names: Vec<String> = shown
        .iter()
        .map(
            |path| match path.char_indices().nth(MAX_REPORTED_FIELD_CHARS) {
                Some((cut, _)) => format!("{}…", &path[..cut]),
                None => path.clone(),
            },
        )
        .collect();
    let mut warning = format!(
        "ignored payload fields of the wrong type: {}",
        names.join(", ")
    );
    let hidden = dropped.len() - shown.len();
    if hidden > 0 {
        let _ = write!(warning, " and {hidden} more");
    }
    warning
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_fields_warning_names_a_bounded_number_of_fields() {
        let fields = |n: usize| (0..n).map(|i| format!("f{i}")).collect::<Vec<_>>();
        assert_eq!(
            dropped_fields_warning(&fields(2)),
            "ignored payload fields of the wrong type: f0, f1"
        );
        let many = dropped_fields_warning(&fields(MAX_REPORTED_FIELDS + 3));
        assert!(many.ends_with(&format!("f{} and 3 more", MAX_REPORTED_FIELDS - 1)));
        assert!(!many.contains(&format!("f{MAX_REPORTED_FIELDS}")));

        let long = "é".repeat(MAX_REPORTED_FIELD_CHARS + 1);
        let cut = dropped_fields_warning(&[long]);
        assert!(cut.ends_with(&format!("{}…", "é".repeat(MAX_REPORTED_FIELD_CHARS))));
        let exact = "é".repeat(MAX_REPORTED_FIELD_CHARS);
        assert!(
            dropped_fields_warning(std::slice::from_ref(&exact)).ends_with(&format!(": {exact}"))
        );
    }
}

/// The clap-free library path: what a consumer with `default-features = false`
/// does — load a config file, ingest a payload, render it. Deliberately uses
/// only `config`, `state` and `render`, so it compiles and passes with the `cli`
/// feature off.
#[cfg(test)]
mod library_api_tests {
    use crate::config::Config;
    use crate::theme::{
        ColorMode,
        IconMode,
    };
    use crate::{
        render,
        state,
    };

    #[test]
    fn load_ingest_and_render_a_payload_without_the_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hudr.toml");
        std::fs::write(&path, "color = \"never\"\nicons = \"ascii\"\n").unwrap();

        let (cfg, _) = Config::load_from(Some(&path)).unwrap();
        assert_eq!(cfg.color, ColorMode::Never);
        assert_eq!(cfg.icons, IconMode::Ascii);

        let hud_state = state::ingest_bytes(
            br#"{"model":"gem","terminal_width":100}"#,
            &cfg.ingest_options(None),
        )
        .unwrap();
        let line = render::render(&hud_state, &cfg, Some(80));
        assert!(line.contains("mdl:gem"), "{line:?}");
        assert!(
            !line.contains('\x1b'),
            "plain text config emitted ANSI: {line:?}"
        );
    }

    #[test]
    fn quota_gauge_flows_through_the_public_config_api() {
        use crate::config::QuotaGauge;
        use crate::theme::ResolvedColorMode;

        let mut cfg = Config::parse_str(
            "icons = \"none\"\n[layout]\nleft = [\"quota\"]\nright = []\n",
            None,
        )
        .unwrap();
        let reference_cfg = Config::parse_str(
            "icons = \"none\"\n[layout]\nleft = [\"quota\"]\nright = []\n[segments.quota]\ngauge = \"used\"\n",
            None,
        )
        .unwrap();
        let payload = br#"{"model":"gem","quota":{"gemini-5h":{"remaining_fraction":0.25}}}"#;
        let hud_state = state::ingest_bytes(payload, &cfg.ingest_options(None)).unwrap();

        let plain_before = render::render_with(&hud_state, &cfg, ResolvedColorMode::None, Some(80));
        let colored_before =
            render::render_with(&hud_state, &cfg, ResolvedColorMode::TrueColor, Some(80));

        let table: toml::Value = toml::from_str("[segments.quota]\ngauge = \"used\"").unwrap();
        cfg.apply_value(&table).unwrap();
        assert_eq!(cfg.segments.quota.gauge, QuotaGauge::Used);

        let plain_after = render::render_with(&hud_state, &cfg, ResolvedColorMode::None, Some(80));
        let colored_after =
            render::render_with(&hud_state, &cfg, ResolvedColorMode::TrueColor, Some(80));

        assert_eq!(plain_before, plain_after);
        assert!(plain_before.contains("gem 5h 25%"), "{plain_before:?}");
        assert_ne!(colored_before, colored_after);
        assert_eq!(
            colored_after,
            render::render_with(
                &hud_state,
                &reference_cfg,
                ResolvedColorMode::TrueColor,
                Some(80)
            )
        );
    }
}
