- **Check hints now clear when their advice is followed.** The
  `assert-quarantine` hint fires only for a `nika:write`/`nika:edit` the
  assert does not gate, names those writers, and says what the run really
  quarantines: any failed run moves the files such writers created, a file
  that existed before stays in place, and a writer on the failure path keeps
  its file. A writer the assert waits for, through `with:`, `after:` or a
  `group.<name>` read, is not listed, and a writer that reads the assert's
  `.error`, or reads a task that does, is told `after: failure`, the gate
  that keeps the record of the failure, never `after: success`, which would
  leave it nothing to run on, since a passing assert cancels it. A workflow
  whose assert gates every write reaches zero hints. `unproven-law` no
  longer counts a jq over an infer task's `.status` as a law, and its advice
  says the proof reads known facts, never the model's answer.
  `redundant-gate` now says when `after: terminal` beside a `.error` read
  leaves the task cancelled on success.
