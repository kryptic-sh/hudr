# Write less debug info in dev builds

2026-12-26

Every kryptic-sh Rust repository gets a dev profile that writes less to disk,
asked for through the dotfiles session; crcbl has it since `5cb705f7`. In the
root `Cargo.toml`, set `debug = "line-tables-only"` under `[profile.dev]` and
`debug = false` under `[profile.dev.package."*"]`. Backtraces keep file names
and lines, and `CARGO_PROFILE_DEV_DEBUG=full` brings variables back for a
debugger. Sync the organisation rules in `AGENTS.md` from `kryptic-sh/template`
once they carry the rule.
