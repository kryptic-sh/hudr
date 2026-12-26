# Codex's gauge disappears when its context window overflows

2026-12-27

When a request does not fit, Codex (`fill_to_context_window`, read at its commit
2cbbf0c9) sends zero for every count except two totals: the session's is the
window size, and the last one is the window less the session's previous total,
at least 0. The session's total adds up every response, so in a long session the
last total is 0, and hudr hides the gauge, or draws 0 with `show_when_empty`,
until the next response or compaction. In a short one it shows the last total,
as Codex's own gauge does, which is too low: 60k of 258k, say, when the context
is full.

A remote compaction, a rollback or a new context window right after it leaves
the same marks with a last total that is right. That total is an estimate
(`recompute_token_usage`) which includes the base instructions, so it is not 0
in practice: with these marks, 0 means a full window.

Not seen in a real session yet: of 80,524 `token_count` events in local rollout
files, 668 had zero input and output, all of them beside a compaction. To
capture one, look in a rollout file for a `token_count` event with zero input
and output in both buckets and a session total equal to `model_context_window`.
It comes shortly before a turn completion whose `error` is a context-window
error (read those files only with the owner's consent).

To decide:

- **Show 100% where the last total is 0** and the session's total equals the
  window. Recommended, once one has been captured. The low figure of a short
  session stays.
- **Show 100% for all these marks.** A freshly compacted context then reads as
  full until the next response.
- **Leave it.**
