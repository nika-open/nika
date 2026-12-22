- **A task that folds a `group` depends on every member of it, everywhere.**
  `nika run --task` keeps the members of a group its target folds, `--from`
  on a member re-runs the task that folds the group, and the check's
  certificate names the members in that task's `deps`, with the critical
  path they give. Before, these three read only the tasks named one by one.
