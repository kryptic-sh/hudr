# An unknown key in six segment tables gets a poor message

2026-12-27

For `[segments.dir]`, `git`, `model`, `effort`, `subagents` and `quota`, the
error for an unknown key is only "unknown field `max_width`": it does not list
the valid keys, and `doctor` shows the table's header instead of the key's line.
A wrong value for a shared key, such as `max_width_cols = -1`, points at the
header too. `[layout]` and the other segments report both correctly. It matters
most in 0.8.0, where an old `max_width` in these tables is such a key.

Cause: their `*SegmentPatch` structs in `src/config/segments.rs` use
`#[serde(flatten)]` on `common`. serde then buffers the keys that are not the
struct's own, which loses their position, and reports a leftover without a list.

Fix: one macro that gives each of the six patches a flat twin, listing the
shared keys and its own, joined by `#[serde(from, into)]`. The patch structs
keep their shape. A prototype listed the keys and pointed at the right line for
all six, and the tests passed; clippy and the startup time were not checked. It
may change the text "expected struct DirSegmentPatch" that the changelog quotes.
