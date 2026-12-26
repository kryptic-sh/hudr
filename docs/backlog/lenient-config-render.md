# A render should drop only the bad config key

2026-12-23

The config tables have `deny_unknown_fields`, and `run_render_best_effort` falls
back to the whole default config when loading fails. So one unknown key (a typo,
or a key a later release renamed) makes a harness render the default bar with
exit 0, and only the log says why.

Decided by the owner on 2026-12-26: a render drops and logs only the bad key and
keeps the rest, with no marker in the bar, while `doctor`, `preview` and `codex`
stay strict. It is slice 26 of [the refactor plan](../plan/refactor.md), after
`config.rs` is split and before any config key is renamed.
