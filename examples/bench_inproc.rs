#![forbid(unsafe_code)]

//! In-process end-to-end latency benchmark for `hudr`.
//!
//! Measures `config::load + state::ingest + git::resolve + render` over real
//! filesystem fixtures for 10,000 iterations per scenario and reports
//! p50 / p95 / p99 in microseconds.

use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::path::{
    Path,
    PathBuf,
};
use std::time::Instant;

use hudr::config::Config;
use hudr::render;
use hudr::state::{
    HarnessKind,
    ingest_bytes,
};
use hudr::theme::ResolvedColorMode;

const ITERS: usize = 10_000;
const WARMUP: usize = 500;

fn percentile(sorted_ns: &[u64], pct: f64) -> f64 {
    let idx = ((sorted_ns.len().saturating_sub(1)) as f64 * pct).round() as usize;
    sorted_ns[idx] as f64 / 1_000.0
}

fn bench_scenario(name: &str, mut f: impl FnMut() -> usize) -> (f64, f64, f64) {
    for _ in 0..WARMUP {
        black_box(f());
    }
    let mut samples = Vec::with_capacity(ITERS);
    for _ in 0..ITERS {
        let start = Instant::now();
        black_box(f());
        samples.push(start.elapsed().as_nanos() as u64);
    }
    samples.sort_unstable();
    let p50 = percentile(&samples, 0.50);
    let p95 = percentile(&samples, 0.95);
    let p99 = percentile(&samples, 0.99);
    println!("{name:<52} p50={p50:7.1} us  p95={p95:7.1} us  p99={p99:7.1} us");
    (p50, p95, p99)
}

fn setup_standard_repo(root: &Path) {
    let git_dir = root.join(".git");
    fs::create_dir_all(&git_dir).unwrap();
    fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
}

fn setup_linked_worktree(root: &Path) -> std::path::PathBuf {
    let common = root.join("main-repo").join(".git");
    let wt_git = common.join("worktrees").join("feat-wt");
    fs::create_dir_all(&wt_git).unwrap();
    fs::write(wt_git.join("HEAD"), "ref: refs/heads/feat/worktree-bench\n").unwrap();
    fs::write(wt_git.join("commondir"), "../..\n").unwrap();

    let wt_dir = root.join("wt-checkout");
    fs::create_dir_all(&wt_dir).unwrap();
    fs::write(
        wt_dir.join(".git"),
        format!("gitdir: {}\n", wt_git.display()),
    )
    .unwrap();
    wt_dir
}

fn setup_packed_refs_repo(root: &Path) {
    let git_dir = root.join(".git");
    fs::create_dir_all(&git_dir).unwrap();
    let target_sha = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
    fs::write(git_dir.join("HEAD"), format!("{target_sha}\n")).unwrap();

    let mut packed = String::with_capacity(10_000 * 64);
    packed.push_str("# pack-refs with: peeled fully-peeled sorted\n");
    for i in 0..9_999u32 {
        let _ = writeln!(packed, "{i:040x} refs/tags/v0.0.{i}");
    }
    let _ = writeln!(
        packed,
        "0000000000000000000000000000000000000001 refs/tags/v0.1.0"
    );
    let _ = writeln!(packed, "^{target_sha}");
    fs::write(git_dir.join("packed-refs"), packed).unwrap();
}

/// Each scenario's config path and stdin payload.
struct Fixtures {
    missing_cfg: PathBuf,
    agy_payload: String,
    custom_cfg: PathBuf,
    claude_payload: String,
    tag_cfg: PathBuf,
    detached_payload: String,
}

fn setup_fixtures(root: &Path) -> Fixtures {
    // 1. Missing config + Antigravity JSON + standard .git/HEAD
    let repo1 = root.join("repo1");
    setup_standard_repo(&repo1);
    let missing_cfg = root.join("missing.toml");
    let agy_payload = format!(
        r#"{{"product":"antigravity","workspace":{{"current_dir":{}}},"model":{{"id":"gemini-4-argon","display_name":"Gemini 4 Argon (Medium)","effort":"medium"}},"context_window":{{"total_input_tokens":182400,"total_output_tokens":11400,"context_window_size":1000000,"used_percentage":8.42,"current_usage":{{"input_tokens":84200}}}},"quota":{{"gemini-weekly":{{"remaining_fraction":0.94}}}},"subagents":[{{"status":"running"}}],"task_count":2,"terminal_width":140}}"#,
        serde_json::to_string(&repo1.to_string_lossy()).unwrap()
    );

    // 2. Custom config + Claude Code JSON (object `effort`) + linked worktree
    let wt_dir = setup_linked_worktree(&root.join("wt"));
    let custom_cfg = root.join("hudr.toml");
    fs::write(
        &custom_cfg,
        "theme = \"tokyonight\"\nicons = \"nerd\"\n[segments.git]\nshow_worktree = true\n",
    )
    .unwrap();
    let claude_payload = format!(
        r#"{{"product":"claude","workspace":{{"current_dir":{}}},"model":{{"id":"claude-opus-4-6","display_name":"Opus 4.6"}},"effort":{{"level":"high"}},"context_window":{{"total_input_tokens":240000,"total_output_tokens":18500,"context_window_size":200000,"used_percentage":76.0,"current_usage":{{"input_tokens":152000}}}},"terminal_width":140}}"#,
        serde_json::to_string(&wt_dir.to_string_lossy()).unwrap()
    );

    // 3. Detached HEAD + 10,000-line packed-refs scan
    let repo3 = root.join("repo3");
    setup_packed_refs_repo(&repo3);
    let tag_cfg = root.join("tag.toml");
    fs::write(&tag_cfg, "[segments.git]\ndetached = \"tag_or_sha\"\n").unwrap();
    let detached_payload = format!(
        r#"{{"product":"antigravity","workspace":{{"current_dir":{}}},"model":{{"display_name":"Gemini 4 Neon","effort":"high"}},"terminal_width":120}}"#,
        serde_json::to_string(&repo3.to_string_lossy()).unwrap()
    );

    Fixtures {
        missing_cfg,
        agy_payload,
        custom_cfg,
        claude_payload,
        tag_cfg,
        detached_payload,
    }
}

/// Pre-benchmark sanity checks ensuring each scenario exercises its full code path.
fn check_scenarios(fixtures: &Fixtures) {
    let Fixtures {
        missing_cfg,
        agy_payload,
        custom_cfg,
        claude_payload,
        tag_cfg,
        detached_payload,
    } = fixtures;

    let (cfg1, _) = Config::load_from(Some(missing_cfg)).unwrap();
    let st1 = ingest_bytes(
        agy_payload.as_bytes(),
        &cfg1.ingest_options(Some(HarnessKind::Antigravity)),
    )
    .unwrap();
    assert_eq!(
        st1.branch.as_ref().map(|b| &b.head),
        Some(&hudr::git::GitHead::Branch("main".to_string()))
    );
    assert!(!render::render_with(&st1, &cfg1, ResolvedColorMode::TrueColor, Some(140)).is_empty());

    let (cfg2, _) = Config::load_from(Some(custom_cfg)).unwrap();
    let st2 = ingest_bytes(
        claude_payload.as_bytes(),
        &cfg2.ingest_options(Some(HarnessKind::Claude)),
    )
    .unwrap();
    assert_eq!(st2.effort.as_deref(), Some("high"));
    let b2 = st2.branch.as_ref().expect("worktree branch resolved");
    assert_eq!(
        b2.head,
        hudr::git::GitHead::Branch("feat/worktree-bench".to_string())
    );
    assert_eq!(b2.worktree.as_deref(), Some("feat-wt"));

    let (cfg3, _) = Config::load_from(Some(tag_cfg)).unwrap();
    let st3 = ingest_bytes(
        detached_payload.as_bytes(),
        &cfg3.ingest_options(Some(HarnessKind::Antigravity)),
    )
    .unwrap();
    assert!(matches!(
        st3.branch.as_ref().map(|b| &b.head),
        Some(hudr::git::GitHead::Detached {
            tag: Some(t),
            ..
        }) if t == "v0.1.0"
    ));
}

/// Runs every scenario and returns its label, p50 and p99.
fn measure(fixtures: &Fixtures) -> [(&'static str, f64, f64); 3] {
    let Fixtures {
        missing_cfg,
        agy_payload,
        custom_cfg,
        claude_payload,
        tag_cfg,
        detached_payload,
    } = fixtures;

    println!("hudr in-process benchmark ({ITERS} iterations, {WARMUP} warmup):");
    let (p50_1, _, p99_1) = bench_scenario("1. defaults + agy + standard .git/HEAD", || {
        let (cfg, _) = Config::load_from(Some(missing_cfg)).unwrap();
        let opts = cfg.ingest_options(Some(HarnessKind::Antigravity));
        let st = ingest_bytes(agy_payload.as_bytes(), &opts).unwrap();
        render::render_with(&st, &cfg, ResolvedColorMode::TrueColor, Some(140)).len()
    });
    let (p50_2, _, p99_2) = bench_scenario("2. custom toml + claude + worktree", || {
        let (cfg, _) = Config::load_from(Some(custom_cfg)).unwrap();
        let opts = cfg.ingest_options(Some(HarnessKind::Claude));
        let st = ingest_bytes(claude_payload.as_bytes(), &opts).unwrap();
        render::render_with(&st, &cfg, ResolvedColorMode::TrueColor, Some(140)).len()
    });
    let (p50_3, _, p99_3) = bench_scenario("3. detached HEAD + 10k-line packed-refs", || {
        let (cfg, _) = Config::load_from(Some(tag_cfg)).unwrap();
        let opts = cfg.ingest_options(Some(HarnessKind::Antigravity));
        let st = ingest_bytes(detached_payload.as_bytes(), &opts).unwrap();
        render::render_with(&st, &cfg, ResolvedColorMode::TrueColor, Some(120)).len()
    });

    [
        ("scenario 1", p50_1, p99_1),
        ("scenario 2", p50_2, p99_2),
        ("scenario 3", p50_3, p99_3),
    ]
}

fn check_gate(results: [(&str, f64, f64); 3]) {
    for (label, p50, p99) in results {
        assert!(
            p50 < 500.0,
            "{label} p50 ({p50:.1} us) exceeded 500 us gate"
        );
        assert!(
            p99 < 1_000.0,
            "{label} p99 ({p99:.1} us) exceeded 1000 us gate"
        );
    }
    println!("PASS: all scenarios under 500 us p50 / 1000 us p99.");
}

fn main() {
    let tmp = tempfile::tempdir().unwrap();
    let fixtures = setup_fixtures(tmp.path());
    check_scenarios(&fixtures);
    check_gate(measure(&fixtures));
}
