#![cfg(feature = "cli")]

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{
    self,
    Write,
};
use std::path::Path;
use std::process::{
    Command,
    Output,
    Stdio,
};

use clap::CommandFactory;
use hudr::cli::Cli;
use tempfile::TempDir;

/// A command line of the compiled hudr, which cannot reach the developer's own
/// files. It has no `spawn`: its home is removed with it, so it has to wait for
/// the process to end.
struct HudrCommand {
    command: Command,
    home: TempDir,
}

/// hudr with an empty home directory of its own and none of the developer's
/// variables: those that name a config or a log, and those that change the
/// output, such as `NO_COLOR` and `COLUMNS`. The exception is `SystemRoot`,
/// which Windows needs to run a program.
#[expect(
    clippy::disallowed_methods,
    reason = "integration test spawns the compiled hudr binary"
)]
fn hudr_cmd() -> HudrCommand {
    let home = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_hudr"));
    command
        .env_clear()
        .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
        // Set, not only cleared: without them hudr asks the OS for the
        // account's home directory.
        .env("HOME", home.path())
        .env("USERPROFILE", home.path());
    HudrCommand { command, home }
}

impl HudrCommand {
    fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.command.arg(arg);
        self
    }

    fn args(mut self, args: impl IntoIterator<Item: AsRef<OsStr>>) -> Self {
        self.command.args(args);
        self
    }

    fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
        self.command.env(key, value);
        self
    }

    /// Run it to its end with nothing on stdin.
    fn output(mut self) -> io::Result<Output> {
        self.command.output()
    }

    /// Run it to its end with `stdin` piped in, as a harness does.
    fn output_with_stdin(mut self, stdin: &[u8]) -> io::Result<Output> {
        let mut child = self
            .command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.as_mut().unwrap().write_all(stdin)?;
        child.wait_with_output()
    }
}

#[test]
fn hudr_cmd_looks_for_every_file_in_a_home_of_its_own_that_is_then_removed() {
    let hudr = hudr_cmd();
    let home = hudr.home.path().to_path_buf();
    let out = hudr.arg("doctor").output().unwrap();
    assert!(out.status.success());
    let report = String::from_utf8(out.stdout).unwrap();
    for file in [
        "config",
        "antigravity (settings)",
        "antigravity (shared-settings)",
        "claude",
        "codex",
        "hrdr",
        "log",
    ] {
        let path = report
            .lines()
            .find_map(|line| line.trim_start().strip_prefix(file)?.strip_prefix(": "))
            .unwrap_or_else(|| panic!("no {file:?} in {report}"));
        assert!(Path::new(path).starts_with(&home), "{file}: {path}");
    }
    assert!(!home.exists());
}

#[test]
fn version_flag_prints_package_version() {
    let out = hudr_cmd().arg("--version").output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected version {} in {stdout:?}",
        env!("CARGO_PKG_VERSION")
    );
}

#[test]
fn help_flag_lists_flags_and_subcommands() {
    let out = hudr_cmd().arg("--help").output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    for expected in [
        "--config",
        "--width",
        "--harness",
        "--completions",
        "--man ",
        "--man-dir",
        "codex",
        "preview",
        "doctor",
    ] {
        assert!(stdout.contains(expected), "missing {expected:?} in --help");
    }
}

#[test]
fn completions_generate_for_every_supported_shell() {
    for shell in ["bash", "zsh", "fish", "powershell", "elvish", "nushell"] {
        let out = hudr_cmd().args(["--completions", shell]).output().unwrap();
        assert!(
            out.status.success(),
            "{shell} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!out.stdout.is_empty(), "{shell} produced empty completions");
    }
}

#[test]
fn man_flag_generates_roff_page() {
    let out = hudr_cmd().arg("--man").output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.contains(".TH hudr 1"),
        "unexpected man output: {stdout:?}"
    );
}

/// The pages `--man-dir` owes: one for `cmd` and one for each visible
/// subcommand under it, each named after the path to its command.
fn man_page_names(cmd: &clap::Command, name: &str, names: &mut BTreeSet<String>) {
    names.insert(format!("{name}.1"));
    for sub in cmd.get_subcommands().filter(|sub| !sub.is_hide_set()) {
        man_page_names(sub, &format!("{name}-{}", sub.get_name()), names);
    }
}

#[test]
fn man_dir_writes_a_page_for_every_command_and_nothing_else() {
    let sandbox = tempfile::tempdir().unwrap();
    let out = hudr_cmd()
        .arg("--man-dir")
        .arg(sandbox.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert_eq!(stderr, "");
    assert!(out.stdout.is_empty(), "--man-dir wrote to stdout");

    let mut expected = BTreeSet::new();
    man_page_names(&Cli::command(), "hudr", &mut expected);
    assert!(expected.contains("hudr-codex-sync.1"), "got {expected:?}");
    let written: BTreeSet<String> = std::fs::read_dir(sandbox.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(written, expected);

    for name in &written {
        let page = std::fs::read_to_string(sandbox.path().join(name)).unwrap();
        let title = name.strip_suffix(".1").unwrap();
        assert!(page.contains(&format!(".TH {title} 1")), "{name}: {page:?}");
    }
}

#[test]
fn man_flag_prints_the_root_page_man_dir_writes() {
    let sandbox = tempfile::tempdir().unwrap();
    let man = hudr_cmd().arg("--man").output().unwrap();
    let man_dir = hudr_cmd()
        .arg("--man-dir")
        .arg(sandbox.path())
        .output()
        .unwrap();
    assert!(man.status.success() && man_dir.status.success());
    let written = std::fs::read_to_string(sandbox.path().join("hudr.1")).unwrap();
    assert_eq!(String::from_utf8(man.stdout).unwrap(), written);
}

#[test]
fn man_dir_fails_when_the_directory_is_missing() {
    let sandbox = tempfile::tempdir().unwrap();
    let missing = sandbox.path().join("missing");
    let out = hudr_cmd().arg("--man-dir").arg(&missing).output().unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("failed to write man pages to"),
        "got {stderr:?}"
    );
    assert!(!missing.exists());
}

#[test]
fn piped_json_exits_zero_for_zero_arg_and_flag_paths() {
    let empty_cfg = tempfile::tempdir().unwrap();
    let cfg_path = empty_cfg.path().join("nonexistent.toml");
    let cfg_str = cfg_path.to_str().unwrap();

    for args in [
        &["--config", cfg_str, "--color", "never"][..],
        &["--config", cfg_str, "--width", "80", "--color", "never"][..],
    ] {
        let out = hudr_cmd().args(args).output_with_stdin(b"{}").unwrap();
        assert!(
            out.status.success(),
            "args {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"\n", "expected blank line for empty JSON");
    }

    let payload = br#"{"product":"antigravity","workspace":{"current_dir":"/tmp/hudr"},"model":{"display_name":"Gemini 4 Neon (High)","effort":"high"},"context_window":{"total_input_tokens":12400,"total_output_tokens":900,"context_window_size":1048576,"used_percentage":10.0,"current_usage":{"input_tokens":104858}}}"#;
    let out = hudr_cmd()
        .args(["--config", cfg_str, "--color", "never", "--icons", "ascii"])
        .output_with_stdin(payload)
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rendered = String::from_utf8(out.stdout).unwrap();
    assert!(!rendered.contains("\x1b["), "expected plain output");
    assert!(rendered.contains("dir:hudr"), "got {rendered:?}");
    assert!(rendered.contains("in:12.4k"), "got {rendered:?}");
    assert!(rendered.contains("104.9k/1m (10%)"), "got {rendered:?}");
    assert!(rendered.contains("mdl:Gemini 4 Neon"), "got {rendered:?}");
    assert!(rendered.contains("eff:high"), "got {rendered:?}");
}

/// Render `payload` with the config `hudr.toml` beside `log` (none unless a
/// test writes one), plain output, `extra_args`, and the log at `log`.
fn render_logging_to(log: &Path, payload: &[u8], extra_args: &[&str]) -> Output {
    let cfg_path = log.with_file_name("hudr.toml");
    hudr_cmd()
        .args(["--config", cfg_path.to_str().unwrap()])
        .args(["--color", "never", "--icons", "ascii"])
        .args(extra_args)
        // Also the config when a rejected command line falls back to defaults.
        .env("HUDR_CONFIG", &cfg_path)
        .env("HUDR_LOG", log)
        .output_with_stdin(payload)
        .unwrap()
}

#[test]
fn a_field_of_the_wrong_type_drops_only_itself_and_is_logged_not_printed() {
    let sandbox = tempfile::tempdir().unwrap();
    let log = sandbox.path().join("logs").join("hudr.log");
    let payload =
        br#"{"product":"antigravity","model":{"display_name":"Gemini"},"terminal_width":"wide"}"#;

    let out = render_logging_to(&log, payload, &[]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    let rendered = String::from_utf8(out.stdout).unwrap();
    assert!(rendered.contains("mdl:Gemini"), "got {rendered:?}");
    assert_eq!(stderr, "");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(
        logged.ends_with("Z ignored payload fields of the wrong type: terminal_width\n"),
        "got {logged:?}"
    );

    // A clean payload logs nothing more.
    render_logging_to(&log, br#"{"model":"gem"}"#, &[]);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), logged);
}

#[test]
fn a_broken_payload_or_config_renders_anyway_and_is_only_logged() {
    let sandbox = tempfile::tempdir().unwrap();
    let log = sandbox.path().join("hudr.log");

    let out = render_logging_to(&log, b"{not json", &[]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(out.stdout, b"\n");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.contains("Z invalid stdin JSON:"), "got {logged:?}");
    assert!(logged.ends_with("; rendered without the payload\n"));
    assert_eq!(logged.lines().count(), 1);

    // A config that cannot be read falls back to the defaults.
    std::fs::write(log.with_file_name("hudr.toml"), "theme = [broken\n").unwrap();
    let out = render_logging_to(&log, br#"{"model":"gem"}"#, &[]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert!(String::from_utf8(out.stdout).unwrap().contains("mdl:gem"));
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(logged.lines().count(), 2);
    assert!(logged.ends_with("; rendered with the default config\n"));
}

#[test]
fn a_bad_config_key_costs_a_render_only_that_key_and_is_only_logged() {
    let sandbox = tempfile::tempdir().unwrap();
    let log = sandbox.path().join("hudr.log");
    std::fs::write(
        log.with_file_name("hudr.toml"),
        "bogus = 1\nseparator = \" ~ \"\n[layout]\nleft = [\"effort\", \"gti\", \"model\"]\n",
    )
    .unwrap();

    let payload = br#"{"model":"gem","effort":{"level":"high"}}"#;
    let out = render_logging_to(&log, payload, &[]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    let rendered = String::from_utf8(out.stdout).unwrap();
    assert_eq!(rendered.trim_end(), "eff:high ~ mdl:gem");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(logged.lines().count(), 1, "got {logged:?}");
    assert!(
        logged.contains("Z ignored config keys in "),
        "got {logged:?}"
    );
    assert!(logged.contains("hudr.toml: bogus: unknown field `bogus`"));
    assert!(logged.contains("; layout.left[1]: unknown variant `gti`"));
}

/// Each config key that was renamed to say its unit: its table, the old name,
/// and other settings, which start in that table.
const KEYS_RENAMED_FOR_THEIR_UNIT: [(&str, &str, &str); 4] = [
    ("layout", "padding", "left = [\"model\", \"dir\"]"),
    ("layout", "fallback_width", "left = [\"model\", \"dir\"]"),
    (
        "segments.session",
        "max_width",
        "enabled = true\n[layout]\nleft = [\"session\", \"dir\"]",
    ),
    // A segment with keys of its own is parsed in another way.
    ("segments.dir", "max_width", "style = \"tilde\""),
];

#[test]
fn an_old_key_without_its_unit_costs_a_render_only_that_key_and_is_logged() {
    // Long enough that each of the keys, where it is accepted, shortens the bar.
    let payload = br#"{"cwd":"/srv/alpha/bravo","model":"charlie-delta-echo","session_name":"foxtrot-golf-hotel"}"#;
    for (table, old, other) in KEYS_RENAMED_FOR_THEIR_UNIT {
        let render_with_line = |line: &str| {
            let sandbox = tempfile::tempdir().unwrap();
            let log = sandbox.path().join("hudr.log");
            let config = format!("separator = \" ~ \"\n[{table}]\n{line}\n{other}\n");
            std::fs::write(log.with_file_name("hudr.toml"), config).unwrap();
            // Padding needs a width to come off, and a fallback width needs that
            // there is no other.
            let args: &[&str] = match old {
                "padding" => &["--width", "40"],
                _ => &[],
            };
            let out = render_logging_to(&log, payload, args);
            assert!(out.status.success(), "{table}.{line}");
            assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{table}.{line}");
            let logged = std::fs::read_to_string(&log).unwrap_or_default();
            (String::from_utf8(out.stdout).unwrap(), logged)
        };

        let (without, logged) = render_with_line("");
        assert_eq!(logged, "", "{table}");
        assert!(without.contains(" ~ "), "{table}: {without:?}");
        let (with_new, logged) = render_with_line(&format!("{old}_cols = 12"));
        assert_eq!(logged, "", "{table}.{old}");
        assert_ne!(with_new, without, "{table}.{old}");

        let (with_old, logged) = render_with_line(&format!("{old} = 12"));
        assert_eq!(with_old, without, "{table}.{old}");
        assert_eq!(logged.lines().count(), 1, "got {logged:?}");
        let named = format!("hudr.toml: {table}.{old}: unknown field `{old}`");
        assert!(logged.contains(&named), "no {named:?} in {logged:?}");
        let new = format!("`{old}_cols`");
        assert!(logged.contains(&new), "no {new} in {logged:?}");
    }
}

#[test]
fn doctor_fails_on_an_old_key_without_its_unit_and_names_it() {
    let sandbox = tempfile::tempdir().unwrap();
    let cfg = sandbox.path().join("hudr.toml");
    for (table, old, other) in KEYS_RENAMED_FOR_THEIR_UNIT {
        let doctor_with_key = |key: &str| {
            std::fs::write(&cfg, format!("[{table}]\n{key} = 12\n{other}\n")).unwrap();
            let out = hudr_cmd()
                .arg("--config")
                .arg(&cfg)
                .arg("doctor")
                .output()
                .unwrap();
            (out.status.success(), String::from_utf8(out.stdout).unwrap())
        };

        let (ok, report) = doctor_with_key(&format!("{old}_cols"));
        assert!(ok, "{table}.{old}: {report}");
        let (ok, report) = doctor_with_key(old);
        assert!(!ok, "{table}.{old}: {report}");
        assert!(report.contains("config: ERROR: "), "{table}: {report}");
        let named = format!("unknown field `{old}`");
        assert!(report.contains(&named), "{table}: {report}");
        // With the line of the key, not of its table, and the new name.
        assert!(
            report.contains("at line 2, column 1\n"),
            "{table}: {report}"
        );
        let new = format!("`{old}_cols`");
        assert!(report.contains(&new), "no {new}: {report}");
    }
}

#[test]
fn commands_other_than_a_render_refuse_a_bad_config_key_and_name_it() {
    let sandbox = tempfile::tempdir().unwrap();
    let cfg = sandbox.path().join("hudr.toml");
    std::fs::write(&cfg, "bogus = 1\ntheme = \"nord\"\n").unwrap();

    for command in [&["doctor"][..], &["preview"], &["codex", "print"]] {
        let out = hudr_cmd()
            .arg("--config")
            .arg(&cfg)
            .args(command)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{command:?}");
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        assert!(
            text.contains("unknown field `bogus`"),
            "{command:?}: {text}"
        );
    }
}

#[test]
fn a_bad_flag_from_a_harness_is_logged_and_renders_with_defaults() {
    let sandbox = tempfile::tempdir().unwrap();
    let log = sandbox.path().join("hudr.log");

    let out = render_logging_to(&log, br#"{"model":"gem"}"#, &["--harness", "antigravity"]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    // Rendered with the default arguments, icons and color included.
    assert!(String::from_utf8(out.stdout).unwrap().contains("gem"));
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(logged.lines().count(), 1, "got {logged:?}");
    assert!(logged.contains("Z invalid command line: error: invalid value 'antigravity'"));
    assert!(logged.ends_with("; rendered with the default arguments\n"));

    // A stray word (a width without `-w`) is not a subcommand typo.
    let out = render_logging_to(&log, br#"{"model":"gem"}"#, &["80"]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(logged.lines().count(), 2, "got {logged:?}");
}

#[test]
fn a_bad_command_line_that_is_not_a_render_still_fails_loudly() {
    let sandbox = tempfile::tempdir().unwrap();
    let log = sandbox.path().join("hudr.log");
    for args in [
        &["codex", "sync", "--chek"][..],
        &["doctr"][..],
        &["--completions", "bashh"][..],
        &["--man-dir", "unused", "--width", "80"][..],
    ] {
        let out = hudr_cmd()
            .args(args)
            .env("HUDR_LOG", &log)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} succeeded");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("error:"),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "{args:?} rendered");
    }
    assert!(!log.exists());
}

#[test]
fn effort_is_not_read_from_harness_config_files() {
    let sandbox = tempfile::tempdir().unwrap();
    let home = sandbox.path().join("home");
    let claude_dir = home.join(".claude");
    let codex_dir = home.join(".codex");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::write(
        claude_dir.join("settings.json"),
        r#"{"effortLevel":"high"}"#,
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("config.toml"),
        "model_reasoning_effort = \"high\"\n",
    )
    .unwrap();
    let cfg_path = sandbox.path().join("nonexistent.toml");

    for payload in [
        &br#"{"session_id":"s-1","model":{"display_name":"Opus 5.5"}}"#[..],
        &br#"{"thread_id":"t-1","model":"gpt-5.6-sol"}"#[..],
    ] {
        let out = hudr_cmd()
            .args(["--config", cfg_path.to_str().unwrap()])
            .args(["--color", "never", "--icons", "ascii"])
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("CLAUDE_CONFIG_DIR", &claude_dir)
            .env("CODEX_HOME", &codex_dir)
            .output_with_stdin(payload)
            .unwrap();
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let rendered = String::from_utf8(out.stdout).unwrap();
        assert!(rendered.contains("mdl:"), "got {rendered:?}");
        assert!(!rendered.contains("eff:"), "got {rendered:?}");
    }
}

/// A home whose Codex config has a comment and a status line hudr did not write.
fn sandbox_with_codex_config() -> TempDir {
    let sandbox = tempfile::tempdir().unwrap();
    let codex_dir = sandbox.path().join("home").join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(sandbox.path().join("xdg")).unwrap();
    std::fs::write(
        codex_dir.join("config.toml"),
        "# keep me\n[tui]\nstatus_line = [\"model\"]\n",
    )
    .unwrap();
    sandbox
}

/// hudr with every directory it reads or writes inside `sandbox`, which
/// outlives the command.
fn sandbox_cmd(sandbox: &Path) -> HudrCommand {
    let home = sandbox.join("home");
    hudr_cmd()
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", sandbox.join("xdg"))
        .env("XDG_STATE_HOME", sandbox.join("state"))
        .env("CODEX_HOME", home.join(".codex"))
}

/// The log file of a `sandbox_cmd` in `sandbox`.
fn sandbox_log(sandbox: &Path) -> std::path::PathBuf {
    sandbox.join("state").join("hudr").join("hudr.log")
}

#[test]
fn codex_prints_its_flags_and_sync_ends_the_drift_and_keeps_the_comments() {
    let sandbox = sandbox_with_codex_config();

    // codex print --flags
    let print_out = sandbox_cmd(sandbox.path())
        .args(["codex", "print", "--flags"])
        .output()
        .unwrap();
    assert!(print_out.status.success());
    let flags = String::from_utf8(print_out.stdout).unwrap();
    assert!(flags.contains("tui.status_line="));
    assert!(flags.contains("model-with-reasoning"));

    // codex sync --check fails before sync, succeeds after sync
    let check_before = sandbox_cmd(sandbox.path())
        .args(["codex", "sync", "--check"])
        .output()
        .unwrap();
    assert!(!check_before.status.success(), "expected drift before sync");

    let sync_out = sandbox_cmd(sandbox.path())
        .args(["codex", "sync"])
        .output()
        .unwrap();
    assert!(
        sync_out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&sync_out.stderr)
    );

    let check_after = sandbox_cmd(sandbox.path())
        .args(["codex", "sync", "--check"])
        .output()
        .unwrap();
    assert!(
        check_after.status.success(),
        "expected clean check after sync: {}",
        String::from_utf8_lossy(&check_after.stderr)
    );
    let codex_cfg = sandbox
        .path()
        .join("home")
        .join(".codex")
        .join("config.toml");
    let synced = std::fs::read_to_string(&codex_cfg).unwrap();
    assert!(synced.contains("# keep me"));
    assert!(!sandbox_log(sandbox.path()).exists());
}

#[test]
fn preview_draws_the_antigravity_sample_and_no_escapes_without_color() {
    let sandbox = sandbox_with_codex_config();

    let preview_out = sandbox_cmd(sandbox.path())
        .args(["preview", "--color", "never", "--icons", "ascii"])
        .output()
        .unwrap();
    assert!(preview_out.status.success());
    let preview_text = String::from_utf8(preview_out.stdout).unwrap();
    assert!(preview_text.contains("[Antigravity CLI (normal)]"));
    assert!(!preview_text.contains("\x1b["));
    assert!(!sandbox_log(sandbox.path()).exists());
}

#[test]
fn doctor_reports_a_synced_codex_config_and_that_nothing_was_logged() {
    let sandbox = sandbox_with_codex_config();
    let sync_out = sandbox_cmd(sandbox.path())
        .args(["codex", "sync"])
        .output()
        .unwrap();
    assert!(
        sync_out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&sync_out.stderr)
    );

    let doctor_out = sandbox_cmd(sandbox.path()).arg("doctor").output().unwrap();
    assert!(
        doctor_out.status.success(),
        "doctor failed: {}",
        String::from_utf8_lossy(&doctor_out.stderr)
    );
    let doctor_text = String::from_utf8(doctor_out.stdout).unwrap();
    assert!(doctor_text.contains("hudr doctor"));
    assert!(doctor_text.contains("in sync"));
    let log = sandbox_log(sandbox.path());
    assert!(
        doctor_text.contains(&format!("log: {} (nothing logged)", log.display())),
        "got {doctor_text}"
    );
}

/// A Claude Code payload of 12k tokens at 2%, which works out to a 600k window,
/// with the fields of `dirs`.
fn claude_payload(mut dirs: serde_json::Value) -> String {
    dirs["session_id"] = serde_json::json!("s");
    dirs["context_window"] = serde_json::json!({
        "context_window_size": 1_000_000,
        "used_percentage": 2,
        "current_usage": { "input_tokens": 12_000 }
    });
    dirs.to_string()
}

/// Render `payload` in plain text with hudr's files in `sandbox` and Claude
/// Code's user settings in `claude_dir`, checking that stderr stays empty.
fn render_with_claude_settings(sandbox: &Path, claude_dir: &Path, payload: &str) -> String {
    let out = hudr_cmd()
        .args(["--color", "never", "--icons", "ascii", "--width", "200"])
        .env("HUDR_CONFIG", sandbox.join("hudr.toml"))
        .env("HUDR_LOG", sandbox.join("hudr.log"))
        .env("CLAUDE_CONFIG_DIR", claude_dir)
        .output_with_stdin(payload.as_bytes())
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_claude_render_pins_the_context_window_claude_code_is_configured_with() {
    let sandbox = tempfile::tempdir().unwrap();
    let claude_dir = sandbox.path().join("claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let project = sandbox.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let payload = claude_payload(serde_json::json!({
        "workspace": { "project_dir": project }
    }));
    let render = || render_with_claude_settings(sandbox.path(), &claude_dir, &payload);

    let derived = render();
    assert!(derived.contains("12k/600k"), "{derived:?}");

    std::fs::write(
        claude_dir.join("settings.json"),
        r#"{"autoCompactWindow": 500000}"#,
    )
    .unwrap();
    let pinned = render();
    assert!(pinned.contains("12k/500k"), "{pinned:?}");

    // The project's own setting outranks the user's.
    std::fs::write(
        project.join(".claude").join("settings.json"),
        r#"{"autoCompactWindow": "750k"}"#,
    )
    .unwrap();
    let project_pinned = render();
    assert!(project_pinned.contains("12k/750k"), "{project_pinned:?}");
}

#[test]
fn claude_settings_are_found_in_a_project_whose_path_holds_a_stripped_character() {
    let sandbox = tempfile::tempdir().unwrap();
    let project = sandbox.path().join("pro\u{202e}ject");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(
        project.join(".claude").join("settings.json"),
        r#"{"autoCompactWindow": 500000}"#,
    )
    .unwrap();

    // The project directory, and the current one that stands in for it.
    for dirs in [
        serde_json::json!({ "workspace": { "project_dir": project } }),
        serde_json::json!({ "cwd": project }),
        serde_json::json!({ "cwd": project, "workspace": { "project_dir": " " } }),
    ] {
        let rendered = render_with_claude_settings(
            sandbox.path(),
            &sandbox.path().join("claude"),
            &claude_payload(dirs),
        );
        assert!(rendered.contains("dir:project"), "{rendered:?}");
        assert!(rendered.contains("12k/500k"), "{rendered:?}");
    }
}

#[test]
fn control_characters_in_the_directories_never_reach_the_output() {
    let sandbox = tempfile::tempdir().unwrap();
    // Draws all three directories: `project_dir` and the rest of
    // `current_dir`, then `git_worktree` beside the payload's branch.
    std::fs::write(
        sandbox.path().join("hudr.toml"),
        "[segments.dir]\nstyle = \"project_rel\"\n[segments.git]\nshow_worktree = true\n",
    )
    .unwrap();
    // A NUL is refused by every file system call.
    let project = format!("{}/a\0b\x1b[31mc\u{9b}d\u{202e}e", sandbox.path().display());
    let rendered = render_with_claude_settings(
        sandbox.path(),
        &sandbox.path().join("claude"),
        &claude_payload(serde_json::json!({
            "branch": "main",
            "workspace": {
                "current_dir": format!("{project}/s\x1bub\n"),
                "project_dir": project,
                "git_worktree": "w\0o\x1brk\u{202e}tree"
            }
        })),
    );
    let line = rendered.strip_suffix('\n').unwrap();
    assert!(line.contains("dir:ab[31mcde/sub"), "{line:?}");
    assert!(line.contains("main (worktree)"), "{line:?}");
    assert!(
        !line.contains(|c: char| c.is_control() || c == '\u{202e}'),
        "{line:?}"
    );
}
