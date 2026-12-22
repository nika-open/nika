- **A child workflow refused by the parent's `returns:` keeps its cost in the
  record.** When a child had run and its outputs did not fit the `returns:`
  of the task that called it, the parent's total left out what the child had
  spent. The task now fails with `NIKA-TYPE-101` and keeps the child's cost,
  its calls without a price and the row that names its trace. The refusal of
  any task by its `returns:` also names the field that does not fit and what
  was declared there, never what the field holds.
