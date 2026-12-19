# fallback-route

**Intent.** Answer through a first model route, fall back to a second only when the first fails, and say which answered and why.

**Shape.** `primary (retried) → why_primary (only on failure) → fallback → picked (group fold) → admit_answer → save`: 6 tasks in 6 waves, 2 of them slow (a model call, a fetch or a child run). `on_error: skip` keeps a failed task's error at `tasks.<id>.error`; a task that binds that error runs only when the task failed (otherwise it is cancelled, with every task that binds its output); a `group:` fold runs whatever each member's state, so `picked` sees whichever answer exists.

**Change.** the two routes (two providers, so one outage does not take both); the prompt and `returns:`; which codes fall back (`on_error.on_codes`).

**Limits.** no race construct: both routes in one wave plus a preference fold pays for both. Seats need one child per seat (see image-series).

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: passes: route A becomes the mock and answers, the fallback is cancelled; route B's pin is called for real only when route A fails. Measured: no live run yet.
