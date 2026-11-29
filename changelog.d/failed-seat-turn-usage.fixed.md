- **A seat task that fails after its prompt went out counts its call.** The
  seat was asked on your subscription and its cost is unknown, so the run's
  report reads `unpriced (1 call)` instead of `unmetered`, the settlement
  counts one unpriced call (`cost_unpriced: subscription_quota` on the
  failure), and the failure keeps what the seat reported, as a completed
  turn does: the token counts, `usage_source`, the context, the estimate and
  the model it reported. Claude Code's counts sent with its turn-limit
  failure are kept; a turn that reported none says
  `usage_source: unreported`, its tokens unknown, never 0. A failed schema
  repair counts both prompts it reported. A task refused before any prompt
  still counts no call. A lost sign-in counts no call unless the seat
  reported output with it; then it keeps its counts and counts one call.
