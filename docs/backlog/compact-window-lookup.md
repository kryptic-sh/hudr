# Drop the auto-compact window lookup once Claude Code sends it

2026-12-06

Claude Code (2.1.337) measures `context_window.used_percentage` against the
auto-compact window but does not send the window. So `src/claude.rs` reads it
from `$CLAUDE_CODE_AUTO_COMPACT_WINDOW` and the project and user settings files,
and `gauge_window` in `src/state/usage.rs` checks it against the rounded
percentage. Feedback asking for the window, and an unrounded percentage, in the
statusline payload was sent to the Claude Code team on 2026-12-06.

Decided on 2026-12-06: when a Claude Code release sends it, read that field and
delete `src/claude.rs`, the `compact_window` closure plumbing in `src/state.rs`,
`src/state/usage.rs` and `src/run.rs`, and their tests. This is a breaking
library change.
