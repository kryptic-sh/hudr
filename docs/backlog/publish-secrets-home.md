# Settle where the publish secrets live

2026-12-14

Two recorded decisions disagree. `publish-crates`, `aur-bin`, `brew-tap` and
`scoop-bucket` read `CARGO_REGISTRY_TOKEN`, `AUR_SSH_KEY`, `BREW_SSH_KEY` and
`SCOOP_SSH_KEY` from the organisation: the `release` environment has a `v*` tag
policy and no secrets, and the repository has none (`gh api`, 2026-12-23).

- **Keep them on the organisation** (decided in this repository on 2026-12-18,
  `a71864d`): keys are rotated in one place for all kryptic-sh repositories, and
  the tag policy still gates those jobs.
- **Move them into the `release` environment** (the actions repository's
  backlog, "Publish secrets move into each repo's `release` environment", which
  still lists hudr): org secrets reach every job, and only an environment secret
  is limited to the jobs that name it. The owner sets each with
  `gh secret set <NAME> --env release -R kryptic-sh/hudr`.
