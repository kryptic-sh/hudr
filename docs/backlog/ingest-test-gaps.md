# Payload and sync paths without a test

2026-12-27

Found while reviewing the refactor. Nothing is known to be wrong in them:

- a payload that sends both `quota` and `rate_limits`: which source wins;
- the `primary` and `secondary` windows of `rate_limits` through
  `extract_quotas`;
- `strip_effort_suffix: false` in the ingest options;
- the payload's `git_worktree` filling in where the Git lookup finds a
  repository but no linked worktree;
- in `src/codex/atomic_write.rs`: a temporary name that is taken, all names
  taken, and the temporary file's removal after a failed rename.
