- **`nika check` hints when a jq program compares a record's status with a
  word the record never holds.** `nika:inspect` with `view: records`
  reports a failed task as `failure`, while the storyboard and the error
  lines say `failed`: a report built on the records with `select(.status ==
  "failed")` matches nothing and drops every failure without a word. The
  new hint `[jq-status-word]` names the word and the status it stands for
  (`failed`, `fail`, `error` for `failure`; `succeeded`, `successful`, `ok`,
  `done`, `completed` for `success`; `skip` for `skipped`; `canceled`,
  `cancel` for `cancelled`; a status word written in another case). It
  reads a program only where its input is the records: a `nika:jq` whose
  `input:` is the output of that inspect task, or a path under it, directly
  or through one `with:` binding, and an `extract:` binding on the inspect
  task. It fires on an `==` or `!=` between a path that ends in `.status`
  and one plain string, and stays silent on any other input, on a program
  that holds a `${{ … }}` template, on a program that writes or updates a
  `status` of its own, on a `.status` read after a stage that reshapes the
  records (an object built, `to_entries`, `add`, `INDEX`, a regex match or
  replacement), and on a comparison made through a group, a bound name or
  `IN(…)`. `nika explain jq-status-word` teaches it. The
  `[jq-as-map]` hint reads its program through the same token reader as
  before, now shared by both hints.
