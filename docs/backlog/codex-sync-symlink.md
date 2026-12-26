# `hudr codex sync` replaces a symlinked `config.toml`

2026-12-23

`atomic_write_file` (`src/codex/atomic_write.rs`) renames its temporary file
over the target path without resolving links. A config kept in a dotfiles
checkout loses its link and becomes a regular file, and the linked file keeps
the old content.

Read from the source, not run. The metadata read already follows the link, so
the new file takes the linked file's permissions. `create_tmp_file` puts the
temporary file in `parent`, which `atomic_write_file` takes from the target path
first, so a fix has to resolve the link before that.
