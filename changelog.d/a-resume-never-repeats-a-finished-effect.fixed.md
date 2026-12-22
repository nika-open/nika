- **A resume repeats no finished effect for a value it cannot serve.**
  A journal may not hold what a finished task returned: a value kept beside
  it is missing, altered or too large, bytes were withheld, or a secret is
  masked. When no task left to run reads that value, the task is done and
  one line on stderr names it (a read that returned bytes runs again, as
  before). When one does, a task that only reads or computes runs again, and
  so does an `exec:` whose output holds a secret, named before any task
  starts. Any other finished effect (an `exec:` counts as one, whatever its
  program does) refuses the resume before any task runs, with exit 3 and
  `resume_effect_not_served`, or `resume_value_too_large` for a value past
  what a resume holds. The refusal names the task, the reason, the ways out
  and the finished effects each of them repeats. `nika serve` applies the
  same rule to a job's retry. A finished effect still runs again when a
  person changed it or what it reads. When what it reads changed only because
  an earlier task ran again in this resume, or holds a secret the recorded run
  did not know, the run stops at it and names it, with the same code and the
  same exit; a `nika:write` that replaces its file runs again on what it now
  receives. `--from <task>` still runs any task again.
