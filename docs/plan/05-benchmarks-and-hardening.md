# 05 — Sub-2 ms benchmarks, security, and hardening

Status: **planned**.

## Goal

Prove with repeatable measurements under `agent-lock perf` that `hudr`'s
end-to-end work meets the **< 2 ms** latency budget across realistic
repositories and payloads, and harden every parser and filesystem boundary
against malformed, huge, or adversarial inputs.

## Performance verification (`agent-lock perf`)

Per `AGENTS.md` ("Performance measurements"), all builds run under
`agent-lock job` and all timings run under `agent-lock perf` with machine load
recorded alongside the numbers:

1. **In-process end-to-end benchmark (`examples/bench_inproc.rs`):**
   - Measures full `config::load + state::ingest + git::resolve + render` wall
     time (including real filesystem reads on temp repos/configs) in
     microseconds over 10,000 iterations for:
     - Missing `config.toml` (embedded defaults) + Antigravity JSON + standard
       `.git/HEAD`
     - Custom `config.toml` on disk + Claude Code JSON + `settings.json`
       `effortLevel` fallback + linked git worktree (`commondir` `../..`)
     - Detached `HEAD` scanning a synthetic 10,000-line `packed-refs` file
   - **Hard gate across Linux, macOS, and Windows:** **< 500 µs** p50 (target <
     150 µs) and **< 1,000 µs** p99.

2. **Cold-process benchmark (`examples/bench_spawn.rs`):**
   - Spawns `target/release/hudr` via `Command::new` (with narrow
     `#[expect(clippy::disallowed_methods)]` on the benchmark helper) piping a
     1.5 KiB JSON payload to `stdin` and reading `stdout` to EOF, interleaved
     (`A, B, C, A, B, C, …`) against:
     - `noop` (`fn main() {}` compiled with the same release profile to isolate
       the OS kernel's bare process-creation + pipe floor), and
     - `sh ~/.config/agents/statusline-command.sh` (where `jq` and `sh` exist).
   - **Hard gate on cold-process wall time:**
     - **Linux and macOS:** raw `hudr` cold-process median **< 2.0 ms**.
     - **Windows:** because `CreateProcessW` + Windows Defender minifilter
       (`WdFilter.sys`) imposes a multi-millisecond kernel floor even on an
       empty `noop.exe`, record both raw `hudr.exe` wall time and the
       interleaved delta `median(hudr.exe) - median(noop.exe)`, requiring
       `hudr.exe`'s own execution delta to be **< 1.0 ms** (and reporting raw
       `hudr.exe`, `noop.exe`, and `statusline-command.sh` p50/p95/p99 side by
       side with ambient load).
   - Evaluate `panic = "abort"` and stack-allocated read buffers in the release
     binary via interleaved A/B runs under `agent-lock perf`, keeping only
     changes that measurably improve latency.

## Hardening & adversarial property matrix

1. **Bounded reads everywhere (DoS & stall prevention):**
   - `stdin`: cap at `1 MiB` (`io::Read::take`) so an accidental multi-gigabyte
     pipe cannot OOM the renderer or stall past Antigravity's 5 s timeout.
   - `config.toml` and Claude `settings.json`: cap at `256 KiB`.
   - `.git` file, `HEAD`, `commondir`: cap at `4 KiB`.
   - `packed-refs`: cap scan at `8 MiB` via buffered byte-line reader
     (`read_until(b'\n', ...)`) without loading the entire file into memory;
     tolerate non-UTF-8 ref names on unrelated lines without aborting the scan.
   - Ancestor `.git` walk: cap directory traversal depth (`64` levels) and stop
     cleanly on permission errors (`EACCES`) or filesystem roots (`C:\`,
     `\\server\share`, `/`).
2. **Adversarial input corpus (`tests/adversarial.rs`):**
   - Truncated, non-UTF-8, deeply nested, and `NaN`/out-of-range numeric JSON
     payloads on `stdin`.
   - Circular or self-referential `.git` files (`gitdir: .`), deep `../..`
     chains in `commondir`, and `commondir` pointing to a regular file or
     missing path.
   - Branch names, directory names, model labels, and conversation titles
     containing ESC (`\x1b`), OSC (`\x1b]`), CSI (`\x1b[` and C1 `U+009B`), NUL
     bytes, BiDi override/isolate codepoints (`U+202A..=U+202E`,
     `U+2066..=U+2069` from Phase 02's `sanitize_text`), combining-mark runs,
     zero-width joiners, and 2-column CJK/emoji sequences swept across `--width`
     boundaries (`0`, `1`, `2`, `3`, `15`, `80`, `u16::MAX`).
3. **Failure contract:**
   - Never panic on any `stdin` byte stream, config file, or `.git` directory
     state (verified by sweeping mutated byte/UTF-8 inputs in tests).

## Exit checks

1. Benchmarks run under `agent-lock perf` pass the `< 500 µs` in-process gate
   and the `< 2.0 ms` Unix cold-process / `< 1.0 ms` Windows net-of-`noop.exe`
   gate, with exact p50/p95/p99 figures and machine load recorded.
2. Adversarial test suite (`tests/adversarial.rs`) passes on Linux, macOS, and
   Windows — every ESC/CSI/OSC/BiDi injection and width-boundary assertion
   proven red when its guard is bypassed.
3. Full workspace gate (`cargo fmt --all --check`,
   `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`,
   `cargo test`) and `leak-guard` green.
