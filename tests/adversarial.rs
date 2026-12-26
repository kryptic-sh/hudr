//! Adversarial input corpus and hardening tests for `hudr`.
#![cfg(feature = "cli")]

use std::fs;
use std::io::Cursor;

use hudr::cli::{
    ColorArg,
    IconsArg,
    RenderArgs,
};
use hudr::config::Config;
use hudr::git::{
    self,
    DetachedMode,
    GitOptions,
};
use hudr::render;
use hudr::state::{
    IngestOptions,
    ingest_bytes,
    ingest_bytes_reporting,
};
use hudr::theme::ResolvedColorMode;
use unicode_width::UnicodeWidthStr;

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn malformed_non_utf8_deeply_nested_and_oversized_stdin_never_panics() {
    let cases: &[&[u8]] = &[
        b"",
        b"   \n\t  ",
        b"{",
        b"null",
        b"[]",
        b"\"just a string\"",
        b"\xff\xfe\xfd\x00\x01\x02",
        b"{\"model\":{\"display_name\":\"\xff\xfe\"}}",
        b"{\"context_window\":{\"used_percentage\":NaN}}",
        b"{\"context_window\":{\"used_percentage\":1e309}}",
        b"{\"context_window\":{\"used_percentage\":-999999999}}",
        b"{\"cost\":{\"total_usd\":-1.0},\"ttft\":-5.0}",
        b"{\"terminal_width\":0}",
    ];

    let sandbox = tempfile::tempdir().unwrap();
    let args = RenderArgs {
        config: Some(sandbox.path().join("missing.toml")),
        color: Some(ColorArg::Never),
        icons: Some(IconsArg::Ascii),
        ..RenderArgs::default()
    };

    for bytes in cases {
        let mut out = Vec::new();
        let _ = hudr::run_render_from_reader(Cursor::new(*bytes), &mut out, &args);
    }

    // Deeply nested JSON (1,000 levels) must never stack-overflow or panic
    // (serde_json skips unknown fields iteratively or returns a JSON error).
    let mut deep = Vec::with_capacity(2100);
    deep.extend_from_slice(b"{\"a\":");
    deep.extend(std::iter::repeat_n(b'[', 1000));
    deep.push(b'1');
    deep.extend(std::iter::repeat_n(b']', 1000));
    deep.push(b'}');
    let mut out = Vec::new();
    let res = hudr::run_render_from_reader(Cursor::new(&deep), &mut out, &args);
    assert!(
        res.is_ok() || matches!(res, Err(hudr::RenderError::Json(_))),
        "unexpected error for deeply nested JSON: {res:?}"
    );

    // Malformed / non-JSON payloads deterministically return RenderError::Json.
    let mut out = Vec::new();
    let malformed_res = hudr::run_render_from_reader(
        Cursor::new(&b"{\"context_window\":{\"used_percentage\":NaN}}"[..]),
        &mut out,
        &args,
    );
    assert!(
        matches!(malformed_res, Err(hudr::RenderError::Json(_))),
        "expected JSON error for NaN literal, got {malformed_res:?}"
    );

    // Oversized > 1 MiB stdin stream is truncated at MAX_STDIN_BYTES (appending
    // invalid JSON past the 1 MiB boundary proves the take() cap actually fired).
    let mut huge = vec![b' '; hudr::MAX_STDIN_BYTES as usize];
    huge.extend_from_slice(b"{{{INVALID_JSON_PAST_CAP");
    let mut out = Vec::new();
    let res = hudr::run_render_from_reader(Cursor::new(&huge), &mut out, &args);
    assert!(
        res.is_ok(),
        "stdin past MAX_STDIN_BYTES should be ignored by take() cap"
    );
}

#[test]
fn a_deep_wide_value_in_a_field_of_the_wrong_type_is_dropped_quickly() {
    // `cwd` is a string, so the object in it is dropped whole without
    // searching the deep, wide tree inside for fields to keep.
    let mut payload = String::from(r#"{"model":"gem","cwd":"#);
    let depth = 100;
    payload.push_str(&r#"{"a":"#.repeat(depth));
    payload.push('{');
    let keys: Vec<String> = (0..40_000).map(|i| format!(r#""k{i}":0"#)).collect();
    payload.push_str(&keys.join(","));
    payload.push('}');
    payload.push_str(&"}".repeat(depth));
    payload.push('}');
    assert!(payload.len() < hudr::MAX_STDIN_BYTES as usize);

    let start = std::time::Instant::now();
    let (state, dropped) =
        ingest_bytes_reporting(payload.as_bytes(), &IngestOptions::default()).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(dropped, ["cwd"]);
    assert_eq!(state.model_name.as_deref(), Some("gem"));
    // `dropped` above is what shows the tree was not searched; this bound,
    // generous for a debug build on a loaded machine, only backstops a
    // large slowdown.
    assert!(elapsed.as_secs() < 2, "took {elapsed:?}");
}

#[test]
fn adversarial_git_directories_and_commondir_never_panic_or_loop() {
    let opts = GitOptions {
        detached: DetachedMode::TagOrSha,
        show_state: true,
    };

    // 1. Self-referential `.git` file (`gitdir: .`)
    let tmp1 = tempfile::tempdir().unwrap();
    fs::write(tmp1.path().join(".git"), "gitdir: .\n").unwrap();
    assert!(git::resolve(tmp1.path(), opts).is_none());

    // 2. Deep `../..` chain in `commondir` pointing to missing path
    let tmp2 = tempfile::tempdir().unwrap();
    let fake_git = tmp2.path().join("fake-git");
    fs::create_dir_all(&fake_git).unwrap();
    fs::write(fake_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        fake_git.join("commondir"),
        "../../../../../../../../../../nonexistent-commondir\n",
    )
    .unwrap();
    let wt = tmp2.path().join("wt");
    fs::create_dir_all(&wt).unwrap();
    fs::write(wt.join(".git"), format!("gitdir: {}\n", fake_git.display())).unwrap();
    let info = git::resolve(&wt, opts).unwrap();
    assert_eq!(info.head, git::GitHead::Branch("main".to_string()));

    // 3. `commondir` pointing to a regular file
    let tmp3 = tempfile::tempdir().unwrap();
    let reg_file = tmp3.path().join("not-a-dir");
    fs::write(&reg_file, "hello").unwrap();
    let g3 = tmp3.path().join(".git");
    fs::create_dir_all(&g3).unwrap();
    fs::write(
        g3.join("HEAD"),
        "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef\n",
    )
    .unwrap();
    fs::write(g3.join("commondir"), format!("{}\n", reg_file.display())).unwrap();
    let info3 = git::resolve(tmp3.path(), opts).unwrap();
    assert!(matches!(
        info3.head,
        git::GitHead::Detached { tag: None, .. }
    ));

    // 4. Oversized HEAD file (> 4 KiB) is bounded cleanly
    let tmp4 = tempfile::tempdir().unwrap();
    let g4 = tmp4.path().join(".git");
    fs::create_dir_all(&g4).unwrap();
    fs::write(
        g4.join("HEAD"),
        format!("ref: refs/heads/{}\n", "a".repeat(8192)),
    )
    .unwrap();
    let info4 = git::resolve(tmp4.path(), opts).unwrap();
    match info4.head {
        git::GitHead::Branch(name) => {
            assert_eq!(name.len(), 4096 - "ref: refs/heads/".len());
        }
        other => panic!("expected capped branch name, got {other:?}"),
    }
}

#[test]
fn escape_csi_osc_c1_nul_bidi_and_wide_chars_are_stripped_and_clamped_across_widths() {
    let payload = serde_json::json!({
        "product": "antigravity",
        "workspace": { "current_dir": "/tmp/\u{001b}]0;pwned\u{0007}日本語\u{202e}dir\u{0000}" },
        "branch": "feat/\u{001b}[31mred\u{009b}2J\u{2066}bidi\u{2069}e\u{0301}\u{0302}👨‍👩‍👧‍👦",
        "model": {
            "display_name": "\u{001b}[1mGemini\u{202a} 4\u{0000} 中文",
            "effort": "\u{001b}]8;;https://evil\u{0007}high"
        },
        "conversation_title": "\u{009b}31mtitle\u{202e}spoof",
        "context_window": {
            "total_input_tokens": 50000,
            "total_output_tokens": 2000,
            "context_window_size": 200000,
            "used_percentage": 40.0,
            "current_usage": { "input_tokens": 80000 }
        }
    });
    let bytes = serde_json::to_vec(&payload).unwrap();
    let state = ingest_bytes(&bytes, &IngestOptions::default()).unwrap();

    let cfg = Config::parse_str(
        r#"
        [layout]
        left = ["dir", "git", "context", "model", "effort", "session"]
        [segments.session]
        enabled = true
        "#,
        None,
    )
    .unwrap();

    // Plain mode must contain zero ESC, C1 CSI (U+009B), NUL, BEL, or BiDi controls,
    // while retaining the sanitized benign payload text.
    let plain_full = render::render_with(&state, &cfg, ResolvedColorMode::None, Some(200));
    for expected in ["日本語", "feat/", "Gemini", "high", "title"] {
        assert!(
            plain_full.contains(expected),
            "expected sanitized text {expected:?} in {plain_full:?}"
        );
    }
    for forbidden in [
        '\x1b', '\x00', '\x07', '\u{009b}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
        '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        assert!(
            !plain_full.contains(forbidden),
            "forbidden control char {forbidden:?} survived sanitization in {plain_full:?}"
        );
    }

    // Sweep critical width boundaries including 0, 1, 2, 3, 15, 80, u16::MAX.
    for width in [0usize, 1, 2, 3, 15, 80, usize::from(u16::MAX)] {
        let rendered = render::render_with(&state, &cfg, ResolvedColorMode::TrueColor, Some(width));
        assert!(rendered.ends_with("\x1b[0m\n"));
        let stripped = strip_ansi(rendered.trim_end_matches('\n'));
        let cols = UnicodeWidthStr::width(stripped.as_str());
        assert!(
            cols <= width,
            "width={width}: visible width {cols} exceeded limit ({stripped:?})"
        );
    }
}

#[test]
fn deterministic_mutated_byte_sweep_never_panics() {
    let base = br#"{"product":"antigravity","workspace":{"current_dir":"/tmp/hudr"},"model":{"display_name":"Gemini 4 Neon","effort":"high"},"context_window":{"context_window_size":200000,"used_percentage":50.0}}"#;
    let opts = IngestOptions::default();
    let cfg = Config::default();

    let mut state_rng: u64 = 0x5eed_cafe_1234_5678;
    for _ in 0..200 {
        let mut buf = base.to_vec();
        for _ in 0..8 {
            state_rng = state_rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let idx = (state_rng as usize) % buf.len();
            buf[idx] = (state_rng >> 32) as u8;
        }
        if let Ok(st) = ingest_bytes(&buf, &opts) {
            let _ = render::render_with(&st, &cfg, ResolvedColorMode::TrueColor, Some(80));
        }
    }
}
