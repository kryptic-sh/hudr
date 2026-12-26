# `hudr codex sync` likely fails on a read-only config on Windows

2026-12-27

`atomic_write_file` (`src/codex/atomic_write.rs`) replaces the config with
`fs::rename`. On Windows std does not pass the flag that lets a rename replace a
read-only file, so sync should fail there and leave the config as it was. On
Unix it works, and `sync_updates_a_read_only_config_and_keeps_it_read_only`
covers it.

Read from std's source and Microsoft's documentation, not run on Windows. First
confirm it with a Windows test. Then decide: refuse with a message that names
the read-only attribute, or clear the attribute before the rename and set it on
the new file.
