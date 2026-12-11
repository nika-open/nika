- **`nika serve` names a `--workflows` path it cannot open.** The path is opened as the
  registry opens it, before anything binds: one that does not exist, a file, a symbolic link
  or one that cannot be opened is refused as `serve · --workflows <path as given>: <cause>`.
  A refusal of `nika serve` now goes to stderr, beside its listening line, so a supervisor
  that keeps stderr records why it stopped; what a `--once` or `--dry` rehearsal reports
  stays on stdout.
