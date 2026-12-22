- **A resume asks a decided gate again for what is left alone.** A gate
  whose tasks are all done is not asked again, and a finished task never
  runs again because of a gate, a permit or an upgrade. When a task is left
  and its definition, its inputs or its permits changed, the gate asks again
  instead of refusing: the card names what is already done, not run again,
  and what the answer lets run, a task that « already ran once » marked as
  such. A gate an earlier version asked or decided is asked again after an
  upgrade, once, and only when something is left to run; the pause says why
  (`asked_again`). An `--answer` to a gate that is already decided says to
  leave that answer out, and no longer to start a new run. `--from <task>`
  now names the finished tasks it runs again. A resumed run names the tasks
  already finished on its first frame, and on its last one those it did not
  come back to (`carried_tasks`).
