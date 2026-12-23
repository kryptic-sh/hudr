# Plans

`hudr` (`kryptic-sh/hudr`, crate and binary `hudr`) — fast, zero-fork,
cross-platform statusline renderer for LLM tools, configured via
`~/.config/hudr/config.toml`.

One line per phase in build order, linking to its phase file, with its status.
Open decisions, post-MVP tasks, and declined alternatives live in the
[backlog](../backlog.md).

- 01 — Crate scaffold, CLI surface, and CI checks — done
- 02 — Harness state, zero-fork git, and formatting — done
- 03 — TOML config, TokyoNight theme, and ANSI renderer — done
- 04 — Codex status_line sync and diagnostic subcommands — done
- 05 — Sub-2 ms benchmarks, security, and hardening — done
- 06 — Cross-platform packaging and release pipeline — done
- 07 — [Refactor to the organisation rules](07-refactor.md) — planned
