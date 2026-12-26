//! Cross-platform configuration and harness path resolution.
//!
//! Uses pure `std::env` lookups (env-first `$HOME`, then `$USERPROFILE` on
//! Windows, falling back to `std::env::home_dir()`) and enforces uniform
//! XDG-first `~/.config/hudr` layout across Linux, macOS, and Windows.

use std::ffi::OsString;
use std::path::{
    Path,
    PathBuf,
};

fn non_empty_path(raw: Option<OsString>) -> Option<PathBuf> {
    raw.filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn absolute_env_path(raw: Option<OsString>) -> Option<PathBuf> {
    non_empty_path(raw).filter(|p| p.is_absolute())
}

fn resolve_home_with(
    env: impl Fn(&str) -> Option<OsString>,
    is_windows: bool,
    fallback_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(p) = absolute_env_path(env("HOME")) {
        return Some(p);
    }
    if is_windows && let Some(p) = absolute_env_path(env("USERPROFILE")) {
        return Some(p);
    }
    fallback_home()
}

fn resolve_hudr_config_with(
    cli_override: Option<&Path>,
    env: impl Fn(&str) -> Option<OsString>,
    is_windows: bool,
    fallback_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(p) = cli_override.filter(|p| !p.as_os_str().is_empty()) {
        return Some(p.to_path_buf());
    }
    if let Some(p) = non_empty_path(env("HUDR_CONFIG")) {
        return Some(p);
    }
    if let Some(xdg) = absolute_env_path(env("XDG_CONFIG_HOME")) {
        return Some(xdg.join("hudr").join("config.toml"));
    }
    let home = resolve_home_with(env, is_windows, fallback_home)?;
    Some(home.join(".config").join("hudr").join("config.toml"))
}

fn resolve_hudr_log_with(
    env: impl Fn(&str) -> Option<OsString>,
    is_windows: bool,
    fallback_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(p) = non_empty_path(env("HUDR_LOG")) {
        return Some(p);
    }
    if let Some(xdg) = absolute_env_path(env("XDG_STATE_HOME")) {
        return Some(xdg.join("hudr").join("hudr.log"));
    }
    let home = resolve_home_with(env, is_windows, fallback_home)?;
    Some(
        home.join(".local")
            .join("state")
            .join("hudr")
            .join("hudr.log"),
    )
}

fn resolve_claude_settings_with(
    env: impl Fn(&str) -> Option<OsString>,
    is_windows: bool,
    fallback_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(dir) = non_empty_path(env("CLAUDE_CONFIG_DIR")) {
        return Some(dir.join("settings.json"));
    }
    let home = resolve_home_with(env, is_windows, fallback_home)?;
    Some(home.join(".claude").join("settings.json"))
}

fn resolve_codex_config_with(
    cli_override: Option<&Path>,
    env: impl Fn(&str) -> Option<OsString>,
    is_windows: bool,
    fallback_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(p) = cli_override.filter(|p| !p.as_os_str().is_empty()) {
        return Some(p.to_path_buf());
    }
    if let Some(dir) = non_empty_path(env("CODEX_HOME")) {
        return Some(dir.join("config.toml"));
    }
    let home = resolve_home_with(env, is_windows, fallback_home)?;
    Some(home.join(".codex").join("config.toml"))
}

fn resolve_agy_settings_with(
    env: impl Fn(&str) -> Option<OsString>,
    is_windows: bool,
    fallback_home: impl FnOnce() -> Option<PathBuf>,
) -> Option<(PathBuf, PathBuf)> {
    let home = resolve_home_with(env, is_windows, fallback_home)?;
    let dir = home.join(".gemini").join("antigravity-cli");
    Some((dir.join("settings.json"), dir.join("shared-settings.json")))
}

/// Resolve the user's home directory, preferring explicit `$HOME` (and
/// `$USERPROFILE` on Windows) before falling back to `std::env::home_dir()`.
pub fn home_dir() -> Option<PathBuf> {
    resolve_home_with(|k| std::env::var_os(k), cfg!(windows), std::env::home_dir)
}

/// Resolve the `hudr` TOML configuration file path.
///
/// Precedence: `--config` CLI flag -> `$HUDR_CONFIG` ->
/// `$XDG_CONFIG_HOME/hudr/config.toml` (when absolute) ->
/// `<home>/.config/hudr/config.toml`.
pub fn hudr_config_path(cli_override: Option<&Path>) -> Option<PathBuf> {
    resolve_hudr_config_with(
        cli_override,
        |k| std::env::var_os(k),
        cfg!(windows),
        std::env::home_dir,
    )
}

/// Resolve the log file render warnings and errors are appended to.
///
/// Precedence: `$HUDR_LOG` -> `$XDG_STATE_HOME/hudr/hudr.log` (when absolute)
/// -> `<home>/.local/state/hudr/hudr.log`.
pub fn hudr_log_path() -> Option<PathBuf> {
    resolve_hudr_log_with(|k| std::env::var_os(k), cfg!(windows), std::env::home_dir)
}

/// Resolve Claude Code's `settings.json` path (`$CLAUDE_CONFIG_DIR/settings.json`
/// or `<home>/.claude/settings.json`).
pub fn claude_settings_path() -> Option<PathBuf> {
    resolve_claude_settings_with(|k| std::env::var_os(k), cfg!(windows), std::env::home_dir)
}

/// Resolve Codex CLI's `config.toml` path (`--codex-config` ->
/// `$CODEX_HOME/config.toml` -> `<home>/.codex/config.toml`).
pub fn codex_config_path(cli_override: Option<&Path>) -> Option<PathBuf> {
    resolve_codex_config_with(
        cli_override,
        |k| std::env::var_os(k),
        cfg!(windows),
        std::env::home_dir,
    )
}

/// Resolve Antigravity CLI's `(settings.json, shared-settings.json)` paths
/// under `<home>/.gemini/antigravity-cli/`.
pub fn agy_settings_paths() -> Option<(PathBuf, PathBuf)> {
    resolve_agy_settings_with(|k| std::env::var_os(k), cfg!(windows), std::env::home_dir)
}

/// Resolve `hrdr`'s `config.toml` path (`$XDG_CONFIG_HOME/hrdr/config.toml`
/// when absolute, else `<home>/.config/hrdr/config.toml`).
pub fn hrdr_config_path() -> Option<PathBuf> {
    if let Some(xdg) = absolute_env_path(std::env::var_os("XDG_CONFIG_HOME")) {
        return Some(xdg.join("hrdr").join("config.toml"));
    }
    let home = home_dir()?;
    Some(home.join(".config").join("hrdr").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_fallback() -> Option<PathBuf> {
        None
    }

    fn panic_fallback() -> Option<PathBuf> {
        panic!("fallback_home must not be evaluated when override or env resolves the path");
    }

    fn map_env<'a>(pairs: &'a [(&'a str, &'a Path)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.as_os_str().to_os_string())
        }
    }

    fn str_env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn hudr_config_prefers_cli_override_then_env_then_xdg_then_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let xdg = tmp.path().join("xdg");
        let env_cfg = tmp.path().join("custom.toml");
        let cli_cfg = tmp.path().join("cli.toml");

        let env_all = [
            ("HOME", home.as_path()),
            ("XDG_CONFIG_HOME", xdg.as_path()),
            ("HUDR_CONFIG", env_cfg.as_path()),
        ];

        assert_eq!(
            resolve_hudr_config_with(Some(&cli_cfg), map_env(&env_all), false, panic_fallback),
            Some(cli_cfg)
        );
        assert_eq!(
            resolve_hudr_config_with(None, map_env(&env_all), false, panic_fallback),
            Some(env_cfg)
        );

        let env_xdg = [("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())];
        assert_eq!(
            resolve_hudr_config_with(None, map_env(&env_xdg), false, panic_fallback),
            Some(xdg.join("hudr").join("config.toml"))
        );

        let env_home = [("HOME", home.as_path())];
        assert_eq!(
            resolve_hudr_config_with(None, map_env(&env_home), false, panic_fallback),
            Some(home.join(".config").join("hudr").join("config.toml"))
        );
    }

    #[test]
    fn the_environment_picks_the_config_whichever_files_exist() {
        use crate::config::Config;
        use crate::theme::ThemePreset;

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let xdg = tmp.path().join("xdg");
        let explicit = tmp.path().join("env").join("mine.toml");
        let cli = tmp.path().join("cli").join("mine.toml");
        let env = [
            ("HUDR_CONFIG", explicit.as_path()),
            ("XDG_CONFIG_HOME", xdg.as_path()),
            ("HOME", home.as_path()),
        ];
        // Each source, highest first, with the environment that is left for it.
        let sources = [
            (cli.clone(), Some(cli.as_path()), &env[..]),
            (explicit.clone(), None, &env[..]),
            (xdg.join("hudr").join("config.toml"), None, &env[1..]),
            (
                home.join(".config").join("hudr").join("config.toml"),
                None,
                &env[2..],
            ),
        ];

        for (path, ..) in &sources {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "theme = \"classic\"\n").unwrap();
        }

        for (path, cli_override, env) in &sources {
            // Every other source's file exists, this one's does not.
            std::fs::remove_file(path).unwrap();
            let resolve =
                || resolve_hudr_config_with(*cli_override, map_env(env), false, panic_fallback);
            let resolved = resolve();
            assert_eq!(resolved.as_deref(), Some(path.as_path()));
            assert_eq!(
                Config::source_paths(resolved.as_deref()),
                [path.clone(), path.with_file_name("layout.toml")]
            );
            assert_eq!(
                Config::load_from(resolved.as_deref()).unwrap(),
                Config::default()
            );

            // It appears, and the path stays the same.
            std::fs::write(path, "theme = \"nord\"\n").unwrap();
            assert_eq!(resolve(), resolved);
            let cfg = Config::load_from(resolved.as_deref()).unwrap();
            assert_eq!(cfg.theme, ThemePreset::Nord);
        }
    }

    #[test]
    fn relative_xdg_config_home_is_ignored_per_xdg_spec() {
        let tmp = tempfile::tempdir().unwrap();
        let home_str = tmp.path().to_str().unwrap();
        let pairs = [("HOME", home_str), ("XDG_CONFIG_HOME", "relative/config")];
        assert_eq!(
            resolve_hudr_config_with(None, str_env(&pairs), false, no_fallback),
            Some(tmp.path().join(".config").join("hudr").join("config.toml"))
        );
    }

    #[test]
    fn empty_cli_override_and_empty_env_fall_through() {
        let tmp = tempfile::tempdir().unwrap();
        let home_str = tmp.path().to_str().unwrap();
        let pairs = [
            ("HOME", home_str),
            ("HUDR_CONFIG", ""),
            ("XDG_CONFIG_HOME", ""),
            ("CLAUDE_CONFIG_DIR", ""),
            ("CODEX_HOME", ""),
        ];
        assert_eq!(
            resolve_hudr_config_with(Some(Path::new("")), str_env(&pairs), false, no_fallback),
            Some(tmp.path().join(".config").join("hudr").join("config.toml"))
        );
        assert_eq!(
            resolve_claude_settings_with(str_env(&pairs), false, no_fallback),
            Some(tmp.path().join(".claude").join("settings.json"))
        );
        assert_eq!(
            resolve_codex_config_with(Some(Path::new("")), str_env(&pairs), false, no_fallback),
            Some(tmp.path().join(".codex").join("config.toml"))
        );
    }

    #[test]
    fn windows_home_precedence_and_relative_home_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let profile = tmp.path().join("profile");
        let fallback = tmp.path().join("fallback");

        let both = [("HOME", home.as_path()), ("USERPROFILE", profile.as_path())];
        assert_eq!(
            resolve_home_with(map_env(&both), true, panic_fallback),
            Some(home)
        );

        let profile_only = [("USERPROFILE", profile.as_path())];
        assert_eq!(
            resolve_home_with(map_env(&profile_only), true, panic_fallback),
            Some(profile.clone())
        );
        assert_eq!(
            resolve_home_with(map_env(&profile_only), false, no_fallback),
            None
        );
        assert_eq!(
            resolve_hudr_config_with(None, map_env(&profile_only), true, panic_fallback),
            Some(profile.join(".config").join("hudr").join("config.toml"))
        );

        let rel_home = [("HOME", "relative/home")];
        assert_eq!(
            resolve_home_with(str_env(&rel_home), true, || Some(fallback.clone())),
            Some(fallback)
        );
    }

    #[test]
    fn claude_and_codex_respect_env_and_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let claude_work = tmp.path().join("claude-work");
        let codex_home = tmp.path().join("codex-home");
        let codex_cli = tmp.path().join("explicit-codex.toml");

        let pairs = [
            ("HOME", home.as_path()),
            ("CLAUDE_CONFIG_DIR", claude_work.as_path()),
            ("CODEX_HOME", codex_home.as_path()),
        ];

        assert_eq!(
            resolve_claude_settings_with(map_env(&pairs), false, panic_fallback),
            Some(claude_work.join("settings.json"))
        );
        assert_eq!(
            resolve_codex_config_with(Some(&codex_cli), map_env(&pairs), false, panic_fallback),
            Some(codex_cli)
        );
        assert_eq!(
            resolve_codex_config_with(None, map_env(&pairs), false, panic_fallback),
            Some(codex_home.join("config.toml"))
        );

        let home_only = [("HOME", home.as_path())];
        assert_eq!(
            resolve_claude_settings_with(map_env(&home_only), false, panic_fallback),
            Some(home.join(".claude").join("settings.json"))
        );
        assert_eq!(
            resolve_codex_config_with(None, map_env(&home_only), false, panic_fallback),
            Some(home.join(".codex").join("config.toml"))
        );
        assert_eq!(
            resolve_agy_settings_with(map_env(&home_only), false, panic_fallback),
            Some((
                home.join(".gemini")
                    .join("antigravity-cli")
                    .join("settings.json"),
                home.join(".gemini")
                    .join("antigravity-cli")
                    .join("shared-settings.json"),
            ))
        );
    }

    #[test]
    fn hudr_log_prefers_env_then_xdg_state_then_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let state = tmp.path().join("state");
        let explicit = tmp.path().join("explicit.log");

        let all = [
            ("HOME", home.as_path()),
            ("XDG_STATE_HOME", state.as_path()),
            ("HUDR_LOG", explicit.as_path()),
        ];
        assert_eq!(
            resolve_hudr_log_with(map_env(&all), false, panic_fallback),
            Some(explicit.clone())
        );
        assert_eq!(
            resolve_hudr_log_with(map_env(&all[..2]), false, panic_fallback),
            Some(state.join("hudr").join("hudr.log"))
        );
        // A relative XDG_STATE_HOME is ignored, as the XDG spec says.
        let rel_state = [
            ("HOME", home.as_path()),
            ("XDG_STATE_HOME", Path::new("rel/state")),
        ];
        assert_eq!(
            resolve_hudr_log_with(map_env(&rel_state), false, panic_fallback),
            Some(
                home.join(".local")
                    .join("state")
                    .join("hudr")
                    .join("hudr.log")
            )
        );
    }

    #[test]
    fn returns_none_when_no_home_or_env_is_available() {
        let empty: [(&str, &str); 0] = [];
        assert_eq!(resolve_home_with(str_env(&empty), true, no_fallback), None);
        assert_eq!(
            resolve_hudr_config_with(None, str_env(&empty), true, no_fallback),
            None
        );
        assert_eq!(
            resolve_claude_settings_with(str_env(&empty), true, no_fallback),
            None
        );
        assert_eq!(
            resolve_codex_config_with(None, str_env(&empty), true, no_fallback),
            None
        );
        assert_eq!(
            resolve_agy_settings_with(str_env(&empty), true, no_fallback),
            None
        );
        assert_eq!(
            resolve_hudr_log_with(str_env(&empty), true, no_fallback),
            None
        );
    }
}
