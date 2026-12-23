# Backlog

Open work only, one line per item: its title, linked to its file in this
directory, and its issue number if it has one. The commit that closes an item
deletes its file and its line.

## Waiting on the owner

- [Settle where the publish secrets live](publish-secrets-home.md)
- [Answer the refactor plan's questions](refactor-plan-decisions.md)

## Harnesses, payloads and config

- [`hudr codex sync` replaces a symlinked `config.toml`](codex-sync-symlink.md)
- [Drop the auto-compact window lookup once Claude Code sends it](compact-window-lookup.md)
- [A render should drop only the bad config key](lenient-config-render.md)
- [`hudr preview`'s Codex sample shows no tokens or context gauge](preview-codex-payload.md)
- [Capture the payloads not yet seen live](uncaptured-payloads.md)

## Packaging

- [The `.deb` declares the wrong glibc](deb-glibc-depends.md)
