- **A task that depends on a recovering task now gets the recovered
  value.** When a task's `on_error: { recover: … }` read a task that had
  not finished yet, a task depending on the failing one was judged before
  the recovery settled: it was cancelled as blocked by that task, while
  the run could still succeed. The dependent now waits until the
  recovery settles, then runs with the recovered value, or is cancelled
  after it when the recovery fails. `after:` entries on the recovering
  task and a `group.*` fold that includes it are judged on its final
  state too. Recoveries that read each other resolve as before. A
  recovery that reads one of them, and is not itself on such a loop, now
  reads it as recovered, where it used to read it as failed (an `output`
  of `null`). A recovery whose target cannot start until that same
  recovery settles now fails with `NIKA-VAR-001`; such a run used to
  succeed with `null` as the recovered value.
