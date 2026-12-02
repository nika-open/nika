- **A task that depends on a recovering task now gets the recovered
  value.** When a task's `on_error: { recover: … }` read a task that had
  not finished yet, a task depending on the failing one was judged before
  the recovery settled: it was cancelled as blocked by that task, while
  the run could still succeed. The dependent now waits until the
  recovery settles, then runs with the recovered value, or is cancelled
  after it when the recovery fails. `after:` entries on the recovering
  task and a `group.*` fold that includes it are judged on its final
  state too. Recoveries that read each other, with no task in between,
  still read each other as failed, as before. When such a loop is
  involved, a recovery that reads a recovering task outside its own loop
  now sees that task as it ended, where it used to see it as failed (an
  `output` of `null`), unless the run is stopped or runs out of budget
  first. When a loop goes through a task that waits on one of its
  recoveries, the loop's recoveries that read only other recoveries now
  settle first and read them as failed, so that the waiting task can run
  and the recovery that reads it gets its result. That task used to be
  cancelled, the recovery that read it got `null`, and the others read
  that recovery as it ended. When every recovery of such a loop reads a
  task that waits on the loop, they now fail with `NIKA-VAR-001`; such a
  run used to succeed with `null` as the recovered value.
