# refine-loop

**Intent.** Improve a text until it reaches a bar: draft, critique, revise while under the bar, at most two rounds, keep the best-scored version.

**Shape.** `draft → critique_1 → revise_1 (when < bar) → critique_2 → revise_2 (when < bar) → critique_3 → best (group folds) → admit_best → save`: 9 tasks in 9 waves, 6 of them slow (a model call, a fetch or a child run). A DAG has no loop, so the rounds are written out: each is a typed critique at temperature 0 and a revision behind `when: score < bar`. A skipped task reads `null` and every later step tests it in its own `when:`, so a good first draft costs one critique. `best` folds the `versions` and `scores` groups and keeps the highest-scored version.

**Change.** `brief`; `bar`; the critique's `criteria`; the number of rounds; a stronger critic with `infer.model`.

**Limits.** open-ended work with an unknown number of steps is an `agent:` loop (`max_turns`, `max_tokens_total`, `nika:done`) instead.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: passes: with bar 8 the mock scores 0 and both rounds run (6 calls); with a bar the first draft reaches, revise_1 onward is skipped (2 calls). Measured: no live run yet.
