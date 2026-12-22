- **An answer to an agent's ask lets one such call through.** The pause of
  an `agent:` task now carries a ticket: the question as it was shown, the
  run that asked it and a single use, with no time limit. `--answer
  <task>=yes` or `=no` (`true` and `false` too) answers that question alone,
  for the task as it was and, in a `for_each:`, once in each item of the list
  it was asked over: the question says how many. Another ask, a second one,
  an edited task, another image sent to the agent, another list or a longer
  one, or an answer on a run that asked nothing of that task lets nothing
  through: the task pauses on its own question and says why. The question
  says that Nika does not know the arguments of the call when the agent's
  application sends none; the answer is then one call to that tool.
