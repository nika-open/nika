# ensemble-judge

**Intent.** Get the best of several candidates: N drafts under distinct directions in one wave, a judge with stated criteria, a winner computed from the scores.

**Shape.** `admit + plan → draft ×N (one wave) → candidates → enough → judge → verdict → admit_verdict → save`: 9 tasks in 8 waves, 2 of them slow (a model call, a fetch or a child run). Diversity comes from the directions, not from luck: each draft gets its own angle and a loose sampling; the judge sees anonymous labels, scores every candidate on every criterion at temperature 0, and the winner is summed in `nika:jq`, never taken from the judge's prose.

**Change.** `brief`; `directions` (2 to 4, really different); `criteria`; the draft's `returns:`; a stronger judge with `infer.model` (a pinned model is called for real even under the mock).

**Limits.** a judge shares the drafts' blind spots when it is the same model; the criteria decide what "best" means.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: stops at admit_verdict by design: the mock judge scores one candidate, and the law refuses a scoring that skips one. Measured: no live run yet.
