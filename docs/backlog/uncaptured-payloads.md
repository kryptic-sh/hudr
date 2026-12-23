# Capture the payloads not yet seen live

2026-12-06

No Codex or `hrdr` payload has been captured live, nor Claude Code's `five_hour`
rate-limit window: `tests/fixtures/claude-code-2.1.337.json` has only
`seven_day`. [Harness payloads](../design.md#harness-payloads) says how to
capture one from Claude Code (the `five_hour` window) and from `hrdr`, and what
each harness was checked against instead. No way to capture a Codex payload is
recorded, and [the preview fix](preview-codex-payload.md) waits on one.
