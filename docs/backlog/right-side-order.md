# The split default puts the quota bars right of the context gauge

2027-01-02

Owner request (relayed from the hrdr session): the right side's static-width
items belong rightmost, so the context gauge does not move when a variable-width
segment changes. Right side, left → right: token counts, a harness's mode badge,
the quota (usage) bars, then the context gauge — context rightmost. The split
preset default's right side today is `[TokensIn, TokensOut, Context, Quota]`
(`src/config/layout.rs`), so the context gauge sits left of the quota bars and
moves when the badge changes width.

**What it would take:** swap the split preset default's right side to
`[TokensIn, TokensOut, Quota, Context]` in `src/config/layout.rs`, update
`default_layout_splits_model_left_and_telemetry_right` and any `two-line` preset
default that mirrors it, plus the docs and changelog. hrdr reorders the same
layout under its own `segments_at_hudrs_default` guard until it bumps the hudr
version, so this makes that reorder redundant at the next bump.
