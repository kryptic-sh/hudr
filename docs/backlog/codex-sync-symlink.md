# `hudr codex sync` replaces a symlinked `config.toml`

2026-12-23

`atomic_write_file` (`src/codex/atomic_write.rs`) renames its temporary file
over the target path without resolving links. A config kept in a dotfiles
checkout loses its link and becomes a regular file, and the linked file keeps
the old content.

Read from the source, not run. [The refactor plan](../plan/refactor.md) cuts
that function, and orders this fix after its slice 11.
