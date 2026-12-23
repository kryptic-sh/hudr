# A render should drop only the bad config key

2026-12-23

The config tables have `deny_unknown_fields`, and `run_render_best_effort` falls
back to the whole default config when loading fails. So one unknown key (a typo,
or a key a later release renamed) makes a harness render the default bar with
exit 0, and only the log says why.

The idea: a render drops and logs only the bad key, while `doctor`, `preview`
and `codex` stay strict. Any config key rename waits for this.
