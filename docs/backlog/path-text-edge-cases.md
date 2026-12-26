# Paths with unusual characters are shown or followed wrongly

2026-12-27

Both were seen in a run:

- `collapse_home_with` (`src/segments.rs`) compares the directory's display
  text, which is sanitised, with the unsanitised home directory. If the home
  path holds a character that hudr strips, the `tilde` style never shortens it.
  Sanitise the home path the same way before comparing.
- `read_git_file` and `read_commondir` (`src/git.rs`) trim the path they find,
  so a Git directory whose name ends in a space is not found: the first then
  shows no branch, the second no worktree name. Strip only trailing `\r` and
  `\n`: Git accepts several at the end of either file.
