- **A gate's answer covers what it lets run.** The ticket of a `nika:prompt`
  gate now names, with a digest each, the question, every task the answer
  lets run, with all its fields, and the permits that task can use, the
  constants, inputs and outputs those tasks read, and the tasks they still
  wait for. An answer is refused once one of them is no longer what it was
  (`NIKA-SEC-010`, `approval.content_mismatch`); the refusal names it, gives
  the next command, and says that the file and the values it renders stay
  the same from the question to the answer: a program that renders the file
  at each launch renders the same paths for the resume. The order of a
  `permits:` list and a permit no remaining task can use are no change. A
  secret is named, never its value nor a digest of it, and a file is named
  by its path, not by what it holds.
  The card lists what the answer does not cover: the value of a secret, an
  output not known yet, a task that calls a workflow Nika could not
  identify. The pause frame carries this as `approval_released`, the JSON
  result as `approval.released`.
