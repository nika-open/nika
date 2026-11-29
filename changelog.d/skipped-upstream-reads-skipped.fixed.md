- **A task that waits on a skipped task reads as skipped, not blocked.**
  When `b` waits `after: { a: success }` and a closed `when:` skips `a`,
  the storyboard printed `⊘ b blocked · a settled skipped · no binding
  here admits that` and the meter counted `1 blocked`, on a green run
  where nothing went wrong. That row now reads `↷ b skipped · a was
  skipped`, down a chain of such tasks too, and the meter no longer counts
  it as blocked. A gate that a failure or another outcome closed still
  reads as blocked. The run record is unchanged: the task's status stays
  `cancelled`.
