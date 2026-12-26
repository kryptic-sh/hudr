# A relative payload path finds the branch of hudr's own directory

2026-12-27

`resolve_git` (`src/state.rs`) hands the payload's own directory to
`git::resolve`. If that path is relative, or starts with a space, it resolves
against the directory hudr itself runs in, so the bar can show the branch of an
unrelated repository. Seen with `"cwd":"nope"` and with an absolute path after a
space.

No payload in `tests/fixtures/` sends such a path. A fix would skip the Git
lookup unless `Path::is_absolute` holds, as `auto_compact_window_with` does for
the project's settings. That also turns off a relative path that works today
because the harness starts hudr in the project, so check what each harness sends
first.
