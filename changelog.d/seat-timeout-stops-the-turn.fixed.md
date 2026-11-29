- **A task's `timeout:` stops a seat's turn and keeps its text.** The run
  used to drop the session when the timer fired, losing what the application
  had written. Nika now sends one `session/cancel`, answers each open
  permission request `cancelled`, sends no schema repair, and reads on for
  up to 5 seconds while the application ends its turn, then closes the
  session when the application offers `session/close` (up to 2 seconds).
  The task still fails with `NIKA-TIMEOUT-001` and is never retried; its
  error now keeps the turn's text, masked, as `partial_output`, with the
  application's `stop_reason`; during a schema repair it keeps the first
  answer alone, with no `stop_reason`.
  The stopped turn counts as one unpriced call, with the counts the
  application reported for it, and a first answer whose repair the timer
  kept from the application counts once. A timer that fires before the
  first prompt is written sends none. A permission asked while the session
  closes is never granted. A seat task ends at most 8 seconds after its
  `timeout:`, and a retry does not open a new session after it. Every seat
  session now runs in its own process group, which ends with the session
  however it ends; with claude-agent-acp 0.81.1 and codex-acp 1.13.1,
  nothing a stopped session had started was left running.
