- **A resumed run evaluates a recovered task's `recover:` again.** A task
  the journal records as recovered by `recover:` is unchanged when its
  definition, the `recover:` text left out, and its inputs equal the
  journal's; its action then never runs again, and its `recover:` is
  evaluated over the resumed run's records, with labels and secret
  masking as in a live recovery. The journaled value is served when the
  render's identity is the same and the journal holds it; otherwise the
  task settles with the evaluated value. A `for_each` task evaluates each
  recovered row, a recovery that waits for a task behind a gate is
  journaled at the pause with its spend, and a recovery whose evaluation
  fails keeps its mark, with no value, on its `task_failed`. The trace
  gains the additive fields `def_hash_core`, `recover_identity`,
  `reevaluated`, `parked` and `recovered_from`.
