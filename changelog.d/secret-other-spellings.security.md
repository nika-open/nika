- **A run's secret is masked in three more spellings.** From 8 bytes up, the
  journal and a returned value also mask a secret written in another letter
  case, percent-encoded or in base64, standard or URL alphabet, wherever it
  starts in the encoded text. The terminal `outputs` and a question shown at
  a paused gate are withheld under the same rule. A recorded task that holds
  such a spelling is not served on `--resume`: it counts as done when nothing
  left to run reads its value; otherwise a task that only reads or computes,
  or an `exec:`, runs again and is named first, and any other task that acts
  stops the resume before it starts. Inside one workflow the next task
  still receives the value as it is; a workflow that calls another receives
  that one's outputs masked. An ordinary word of 8 letters or more used as a
  secret is masked in any letter case too, inside a longer word included: a
  user name or a common word is a poor secret. Only the names of the workflow
  and its tasks, the ids of a run and the hashes keep another spelling, so a
  resume finds them.
