#![forbid(unsafe_code)]

//! Interleaved cold-process latency benchmark for `hudr`.
//!
//! Spawns `target/release/hudr` interleaved against `target/release/examples/noop`
//! (and optionally `sh ~/.config/agents/statusline-command.sh`) piping a ~1.5 KiB
//! JSON payload to `stdin` and reading `stdout` to EOF.

use std::fs;
use std::io::Write;
use std::path::{
    Path,
    PathBuf,
};
use std::process::{
    Command,
    Stdio,
};
use std::time::Instant;

const ROUNDS: usize = 50;
const WARMUP: usize = 5;

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn percentile_ms(sorted_ns: &[u64], pct: f64) -> f64 {
    let idx = ((sorted_ns.len().saturating_sub(1)) as f64 * pct).round() as usize;
    sorted_ns[idx] as f64 / 1_000_000.0
}

#[expect(
    clippy::disallowed_methods,
    reason = "benchmark harness intentionally spawns release binaries to measure cold-process latency"
)]
fn run_once(
    program: &Path,
    args: &[&str],
    payload: &[u8],
    env_home: &Path,
) -> Result<(u64, Vec<u8>), String> {
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        .env("HOME", env_home)
        .env("USERPROFILE", env_home)
        .env("XDG_CONFIG_HOME", env_home.join(".config"))
        .env_remove("HUDR_CONFIG")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("spawn {}: {err}", program.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload);
    }
    let out = child
        .wait_with_output()
        .map_err(|err| format!("wait {}: {err}", program.display()))?;
    let elapsed = start.elapsed().as_nanos() as u64;
    if !out.status.success() {
        return Err(format!("{} exited with {}", program.display(), out.status));
    }
    Ok((elapsed, out.stdout))
}

fn build_payload(repo_dir: &Path) -> Vec<u8> {
    let padding = "x".repeat(1130);
    format!(
        r#"{{"product":"antigravity","workspace":{{"current_dir":{}}},"model":{{"id":"gemini-4-argon","display_name":"Gemini 4 Argon (Medium)","effort":"medium"}},"context_window":{{"total_input_tokens":182400,"total_output_tokens":11400,"context_window_size":1000000,"used_percentage":8.42,"current_usage":{{"input_tokens":84200}}}},"quota":{{"gemini-weekly":{{"remaining_fraction":0.94}}}},"subagents":[{{"status":"running"}}],"task_count":2,"terminal_width":140,"extra_padding":"{padding}"}}"#,
        serde_json::to_string(&repo_dir.to_string_lossy()).unwrap()
    )
    .into_bytes()
}

fn find_legacy_script() -> Option<PathBuf> {
    let home = hudr::paths::home_dir()?;
    let script = home
        .join(".config")
        .join("agents")
        .join("statusline-command.sh");
    script.exists().then_some(script)
}

#[expect(
    clippy::disallowed_methods,
    reason = "check if sh and jq exist for optional legacy baseline comparison"
)]
fn has_sh_and_jq() -> bool {
    Command::new("sh")
        .args(["-c", "command -v jq >/dev/null 2>&1"])
        .status()
        .is_ok_and(|s| s.success())
}

fn main() {
    let target_dir = PathBuf::from("target").join("release");
    let hudr_bin = target_dir.join(exe_name("hudr"));
    let noop_bin = target_dir.join("examples").join(exe_name("noop"));
    assert!(
        hudr_bin.exists(),
        "build release binary first: cargo build --release --bin hudr --example noop"
    );
    assert!(
        noop_bin.exists(),
        "build noop example first: cargo build --release --bin hudr --example noop"
    );

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("repo");
    fs::create_dir_all(repo_dir.join(".git")).unwrap();
    fs::write(repo_dir.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let payload = build_payload(&repo_dir);

    let mut legacy_script = if has_sh_and_jq() {
        find_legacy_script()
    } else {
        None
    };

    let (_, sample_out) = run_once(&hudr_bin, &[], &payload, tmp.path()).expect("hudr sanity run");
    assert!(!sample_out.is_empty(), "hudr rendered empty output");

    for _ in 0..WARMUP {
        let _ = run_once(&noop_bin, &[], b"", tmp.path()).expect("noop warmup");
        let _ = run_once(&hudr_bin, &[], &payload, tmp.path()).expect("hudr warmup");
        if let Some(ref script) = legacy_script {
            let s = script.to_string_lossy();
            if let Err(err) = run_once(Path::new("sh"), &[s.as_ref()], &payload, tmp.path()) {
                eprintln!("note: skipping optional legacy baseline ({err})");
                legacy_script = None;
            }
        }
    }

    let mut noop_ns = Vec::with_capacity(ROUNDS);
    let mut hudr_ns = Vec::with_capacity(ROUNDS);
    let mut legacy_ns = Vec::with_capacity(ROUNDS);

    for _ in 0..ROUNDS {
        noop_ns.push(
            run_once(&noop_bin, &[], b"", tmp.path())
                .expect("noop run")
                .0,
        );
        hudr_ns.push(
            run_once(&hudr_bin, &[], &payload, tmp.path())
                .expect("hudr run")
                .0,
        );
        if let Some(ref script) = legacy_script {
            let s = script.to_string_lossy();
            match run_once(Path::new("sh"), &[s.as_ref()], &payload, tmp.path()) {
                Ok((ns, _)) => legacy_ns.push(ns),
                Err(err) => {
                    eprintln!("note: dropping optional legacy baseline ({err})");
                    legacy_ns.clear();
                    legacy_script = None;
                }
            }
        }
    }

    noop_ns.sort_unstable();
    hudr_ns.sort_unstable();
    legacy_ns.sort_unstable();

    let noop_p50 = percentile_ms(&noop_ns, 0.50);
    let hudr_p50 = percentile_ms(&hudr_ns, 0.50);
    let delta_p50 = hudr_p50 - noop_p50;

    println!(
        "hudr cold-process benchmark ({ROUNDS} interleaved rounds, payload={} B):",
        payload.len()
    );
    println!(
        "  noop   p50={:6.2} ms  p95={:6.2} ms  p99={:6.2} ms",
        noop_p50,
        percentile_ms(&noop_ns, 0.95),
        percentile_ms(&noop_ns, 0.99)
    );
    println!(
        "  hudr   p50={:6.2} ms  p95={:6.2} ms  p99={:6.2} ms",
        hudr_p50,
        percentile_ms(&hudr_ns, 0.95),
        percentile_ms(&hudr_ns, 0.99)
    );
    println!("  delta (hudr - noop) p50 = {delta_p50:+.2} ms");
    if !legacy_ns.is_empty() {
        println!(
            "  legacy p50={:6.2} ms  p95={:6.2} ms  p99={:6.2} ms",
            percentile_ms(&legacy_ns, 0.50),
            percentile_ms(&legacy_ns, 0.95),
            percentile_ms(&legacy_ns, 0.99)
        );
    }

    if cfg!(windows) {
        assert!(
            delta_p50 < 1.0,
            "Windows net-of-noop delta ({delta_p50:.2} ms) exceeded 1.0 ms gate"
        );
    } else {
        assert!(
            hudr_p50 < 2.0,
            "Unix cold-process p50 ({hudr_p50:.2} ms) exceeded 2.0 ms gate"
        );
    }
    println!("PASS: cold-process latency within gate.");
}
