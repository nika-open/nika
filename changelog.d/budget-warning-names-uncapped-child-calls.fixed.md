- **The budget warning names the calls whose child workflow has no ceiling.**
  When the only uncapped spend of a run sits in the child workflows it
  calls, `--max-cost-usd` used to warn « 0 task(s) have no static ceiling
  () ». It now counts those calls and names each one by its calling task.
