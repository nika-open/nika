- **A seat turn paused at the permission gate counts its call.** The prompt
  had gone out on your subscription when the application asked for something
  the workflow's `permits:` do not cover, yet the paused run counted no call
  and read `unmetered`. The pause now counts that turn as one call of
  unknown cost: the `workflow_paused` frame carries `unpriced_calls: 1`, the
  report `nika run` prints reads `unpriced (1 call)`, and
  `nika trace outputs` ends its totals with `≥ $0.00 (1 unpriced)`. The
  attempt that runs after your answer counts its own call on the resumed
  run, and a conversational session's cost line adds the legs. A leg that
  stopped at its gate, read afterwards, now counts what its pause settled
  instead of `no model usage recorded`, under the general reason unless
  another task of that leg names one: the seat's own appears once a later
  leg's task names it. A gate that fails its task
  instead of pausing the run names the call on the failure
  (`cost_unpriced: subscription_quota`, `usage_source: unreported`).
