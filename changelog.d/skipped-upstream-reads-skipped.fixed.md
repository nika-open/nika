- **A task that waits on a task its own gate skipped reads as skipped, not
  blocked.** When `b` waits `after: { a: success }` and a closed `when:`
  skips `a`, `nika run` printed `⊘ b blocked · a settled skipped · no
  binding here admits that` and the meter counted `1 blocked`, on a run
  that exits 0. That row now reads `↷ b skipped · a was skipped`, down a
  chain of such tasks too, and the meter no longer counts it as blocked.
  An empty `for_each` on `a` reads the same. The terminal UI agrees: the
  run's graph, its task list, the task's detail, the run card and the
  run's count say skipped for that task. A task that waits on an error
  `on_error: { skip: true }` passed over still reads as blocked and is
  counted. The row reads skipped only when nothing in the run had failed,
  been skipped over an error or been blocked by the time its gate closed:
  the run names one producer per closed gate, so a task that waits on a
  skipped task and on a failed one reads blocked whichever it declares
  first, and so does a task whose gate closed after a failure elsewhere
  in the run. The run record is unchanged: the task's status stays
  `cancelled`.
