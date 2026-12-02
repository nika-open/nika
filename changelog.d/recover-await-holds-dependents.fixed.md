- **A task that depends on a recovering task now gets the recovered
  value.** When a task's `on_error: { recover: … }` read a task that had
  not finished yet, a task depending on the failing one was judged before
  the recovery settled: it was cancelled as blocked by that task, and the
  run could still succeed with that dependent's output `null`. The
  dependent now waits until the recovery settles, then runs with the
  recovered value, or is cancelled after it when the recovery fails.
  `after:` entries on the recovering task and a `group.*` fold that
  includes it are judged on its final state too. When recoveries and the
  tasks waiting on them form a cycle, the recoveries resolve at the end of
  the run as recovery cycles already did, and one whose target never ran
  fails.
