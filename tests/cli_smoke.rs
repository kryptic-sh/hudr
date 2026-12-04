use std::io::Write;
use std::process::{Command, Stdio};

#[expect(
    clippy::disallowed_methods,
    reason = "integration test spawns the compiled hudr binary"
)]
fn hudr_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hudr"))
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
        "--man",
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

#[test]
fn piped_json_exits_zero_for_zero_arg_and_flag_paths() {
    let empty_cfg = tempfile::tempdir().unwrap();
    let cfg_path = empty_cfg.path().join("nonexistent.toml");
    let cfg_str = cfg_path.to_str().unwrap();

    for args in [
        &["--config", cfg_str, "--color", "never"][..],
        &["--config", cfg_str, "--width", "80", "--color", "never"][..],
    ] {
        let mut child = hudr_cmd()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"{}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "args {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"\n", "expected blank line for empty JSON");
    }

    let payload = br#"{"product":"antigravity","workspace":{"current_dir":"/tmp/hudr"},"model":{"display_name":"Gemini 4 Neon (High)","effort":"high"},"context_window":{"total_input_tokens":12400,"total_output_tokens":900,"context_window_size":1048576,"used_percentage":10.0,"current_usage":{"input_tokens":104858}}}"#;
    let mut child = hudr_cmd()
        .args(["--config", cfg_str, "--color", "never", "--icons", "ascii"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(payload).unwrap();
    let out = child.wait_with_output().unwrap();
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

#[test]
fn planned_subcommands_fail_honestly_until_phase_04() {
    for args in [
        &["codex", "sync"][..],
        &["codex", "print"][..],
        &["preview"][..],
        &["doctor"][..],
    ] {
        let out = hudr_cmd().args(args).output().unwrap();
        assert!(
            !out.status.success(),
            "{args:?} should fail before Phase 04"
        );
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.contains("not implemented yet"),
            "expected honest stub message for {args:?}, got {stderr:?}"
        );
    }
}
