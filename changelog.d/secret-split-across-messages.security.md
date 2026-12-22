- **The end of a secret a seat split across two messages is masked in the
  recorded value.** A task whose value is the last message of a seat's turn
  is now read against the turn's whole text: the part of a run secret that
  ends there is masked in the task's record, in the terminal `outputs` and
  in the outputs the run returns. Inside one workflow, the next task still
  receives the value the seat gave; a workflow that calls another receives
  the outputs that one returns, masked.
