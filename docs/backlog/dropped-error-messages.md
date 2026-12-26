# Commands that drop or misname an error

2026-12-27

Each was seen in a run, found while reviewing which errors hudr drops:

- `hudr codex sync` exits 0 with nothing on stderr when it cannot print its
  "synced" or "up to date" line (stdout on `/dev/full`), `--check` on a config
  in sync included. `codex print`, `preview` and `doctor` exit 1. Decide whether
  the exit status is about the config alone, or make them agree.
- `hudr codex sync --dry-run` does exit 1 there, but blames the config:
  `failed to access …/config.toml: No space left on device`. `sync_codex_config`
  wraps the error of its output in `CodexError::Io` with the target's path.
- `inspect_json_statusline` (`src/doctor.rs`) prints a bare `(unreadable)` when
  reading fails, and `(found, invalid JSON)` without the position. Opening the
  file does print its error.
- `exists()` in `src/doctor.rs` hides a refused permission: the hrdr config is
  then `(not found)`, and the `claude-work` line in `report_harnesses` is
  missing.
- `hudr --completions <shell>` panics (exit 101) when it cannot write, since
  `clap_complete::generate` does, so `write_completions` never returns the error
  that `main.rs` handles. `Generator::try_generate`, or a buffer written with
  `write_all`, returns it. The docs of `write_completions` change with it.
- A config over the size limit is reported as not UTF-8 instead of too large if
  the limit falls inside a character: `read_bounded_file` and
  `load_codex_document` cut the file before decoding it. Compare the size first.
  `inspect_json_statusline` cuts the same way and then prints `(unreadable)`
  (read from the source, not run).
