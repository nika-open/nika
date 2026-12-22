- **A resumed run says when its workflow file changed since the pause.** The
  opening frame and the `run_settled` line carry `workflow_changed: true`,
  and so does the JSON result of a run that pauses again. A refused answer
  says it in its message. The field is absent when the file is the same.
