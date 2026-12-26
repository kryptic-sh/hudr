# Backlog

Open work only, one line per item: its title, linked to its file in this
directory, and its issue number if it has one. The commit that closes an item
deletes its file and its line.

## Waiting on the owner

- [Codex's gauge disappears when its context window overflows](codex-full-window.md)

## Harnesses, payloads and config

- [`hudr codex sync` replaces a symlinked `config.toml`](codex-sync-symlink.md)
- [Drop the auto-compact window lookup once Claude Code sends it](compact-window-lookup.md)
- [Commands that drop or misname an error](dropped-error-messages.md)
- [Payload and sync paths without a test](ingest-test-gaps.md)
- [Paths with unusual characters are shown or followed wrongly](path-text-edge-cases.md)
- [A relative payload path finds the branch of hudr's own directory](relative-payload-paths.md)
- [An unknown key in six segment tables gets a poor message](segment-key-messages.md)
- [Capture Claude Code's `five_hour` rate-limit window](uncaptured-payloads.md)
- [`hudr codex sync` likely fails on a read-only config on Windows](windows-read-only-codex-config.md)
