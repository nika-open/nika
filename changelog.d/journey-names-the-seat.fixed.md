- **`nika check` names the seat a task's data leaves through.** When the
  file declares a seat (`run.access.via`, with no `protocol: api`), or holds
  the run to `acp` (`protocol: acp`, or a `profile:`) with no `via:`, and a
  task goes through it, the JOURNEY line counts it (`1 seat`) and a row
  names it, or says a launch chooses it. A seated task with a model no
  longer prints that model's API retention and training terms, which do not
  govern a seat: the seat's terms read unknown, except on a free model whose
  terms the seat's own page states. On OpenCode, `opencode/big-pickle` and
  the other free models its model page lists as possibly used to improve the
  model (read 2026-12-12) print that sentence with its source, in the
  JOURNEY rung and before a run's first prompt. A secret in a seated prompt
  flows to the seat, whatever its model, and a seat whose every task names a
  local model says that model runs on this machine. A `mock` model the file
  names literally, or through a bare `${{ const.* }}` reference, is never
  seated, since the run refuses a seat for it: its task is not the seat's,
  and its endpoint reads as it does with no seat. A model an input names
  stays seated whatever its default, its terms unknown and never a local
  model, and so does a model the check cannot resolve. `check --json` gains
  `data_journey.seats` and a `seat` (`{"id": …}`, its id null for a seat
  chosen at launch) on each seated model endpoint, both absent when no seat
  is declared. `nika_types::access::HarnessRuntime` gains
  `free_model_terms`, a new `SeatModelTerms`.
