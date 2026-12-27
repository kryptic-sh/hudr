# Known issues

Faults met here that we cannot fix ourselves, such as a bug in a CI runner, a
toolchain or a dependency; our own are in the [backlog](backlog/README.md).

## A GitHub macOS job never gets a runner

- **Looks like:** the job "macOS (clippy, tests, smoke, leak guard)" waits in
  the queue and is then cancelled without having run a step, and "CI result"
  fails. The macOS trial build runs on the same runners. The check run's
  annotation decides: "The job was not acquired by Runner of type hosted even
  after multiple attempts" is this fault, while "Canceling since a higher
  priority waiting request …" is a newer push replacing the run, which needs no
  rerun.
- **Here:** when the whole run has ended, `gh run rerun <id> --failed`; a tag
  waits until the macOS job has passed.
- **Everything else:**
  [infr's entry](https://github.com/kryptic-sh/infr/blob/main/docs/known-issues.md#a-github-macos-job-never-gets-a-runner).
