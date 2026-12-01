- **A seat turn paused at the permission gate counts its call.** The prompt
  had gone out on your subscription when the application asked for something
  the workflow's `permits:` do not cover, yet the paused run counted no call
  and read `unmetered`. The pause now counts that turn as one call of
  unknown cost: the `workflow_paused` frame carries `unpriced_calls: 1`, and
  the run's report reads `unpriced (1 call)`. The attempt that runs after
  your answer counts its own call on the resumed run. A gate that fails its
  task instead of pausing the run names the call on the failure
  (`cost_unpriced: subscription_quota`, `usage_source: unreported`).
