- **The card of a paused run prints the whole question.** It was cut at 160
  characters. The card now wraps it whole, still escaped, up to 4,000
  characters; past that it says how many are missing and the command that
  prints them, before the answer line. That command, `nika trace peek
  <trace> <task>`, now shows the question of a paused task. The card also
  says until when the answer to a gate counts, as a UTC time, and teaches
  one command, the resume of the paused run: the form it taught started a
  new run.
