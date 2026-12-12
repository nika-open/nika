- **`nika check` names the seat a task's data leaves through.** When the
  file declares a seat (`run.access.via`, with no `protocol: api`), the
  JOURNEY line counts it (`1 seat`) and a row names it: the task data
  leaves the machine through the seat, under its own terms. A seated task
  with a model no longer prints that model's API retention and training
  terms, which do not govern a seat: the seat's terms read unknown, except
  on a free model whose terms the seat's own page states. On OpenCode,
  `opencode/big-pickle` and the other free models its model page lists as
  possibly used to improve the model (read 2026-12-12) print that sentence
  with its source, in the JOURNEY rung and before a run's first prompt.
  `check --json` gains `data_journey.seats` and a `seat` on each seated
  model endpoint, both absent when no seat is declared. A seat only
  `--access` names is not covered yet. `nika_types::access::HarnessRuntime`
  gains `free_model_terms`, a new `SeatModelTerms`.
