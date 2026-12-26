# `hudr codex sync` replaces a symlinked `config.toml`

2026-12-23

`atomic_write_file` (`src/codex/atomic_write.rs`) renames its temporary file
over the target path without resolving links. A config kept in a dotfiles
checkout loses its link and becomes a regular file, and the linked file keeps
the old content.

Read from the source, not run. On Unix the new file has mode 600, whatever the
linked file's mode is, and a fix that writes through the link gives the linked
file that mode too. `create_tmp_file` puts the temporary file in `parent`, which
`atomic_write_file` takes from the target path first, so a fix has to resolve
the link before that.
