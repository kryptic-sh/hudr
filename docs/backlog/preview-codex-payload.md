# `hudr preview`'s Codex sample shows no tokens or context gauge

2026-12-23

The Codex payload in `PREVIEW_CASES` (`src/preview.rs`) puts
`total_input_tokens`, `total_output_tokens`, `context_used` and
`context_window_size` under `token_usage`. `RawCodexTokenUsage` reads none of
them (it has `total_token_usage`, `last_token_usage` and
`model_context_window`), and unknown fields are ignored.
`docs/images/preview.png` shows the result, and
`preview_renders_all_scenarios_and_filters_by_harness` checks only titles.

No Codex payload [has been captured live](uncaptured-payloads.md), so confirm
which shape is right, then rerun `scripts/screenshots.sh`.
