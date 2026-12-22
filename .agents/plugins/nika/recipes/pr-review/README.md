# pr-review

**Intent.** Review one pull request for real defects, each with a line of the diff as evidence.

**Shape.** `diff + about → review ×4 (one wave) → grounded → referee → ranked → save_json`: 7 tasks in 6 waves, 2 slow. Four lenses (logic, contracts between files, data and security, runtime) read the whole diff at once on the strong model; jq keeps each finding's quote and marks whether it is in the diff; one strong referee refutes or merges. A lens that gave no answer is named first in the summary and in `not_reviewed`; when none answers, the run fails.

**Change.** `in/pr/pr.diff` and `in/pr/pr.md` (`gh pr diff`), `const.lenses`, the model.

**Limits.** About twice the time of one agent (around 350 s on a 30 to 47 KB diff). A fast model in the lenses loses.

**Evidence.** On 3 public benchmark PRs: 16/21 golden defects against 14/21 for the same model alone, 35 real defects against 22, precision 0.97 against 1.00 (see recipe.yaml).
