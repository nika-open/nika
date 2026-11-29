- **A task's `timeout:` stops a seat's turn and keeps its text.** The run
  used to drop the session when the timer fired, losing what the application
  had written and leaving its child processes behind. Nika now sends one
  `session/cancel`, answers each open permission request `cancelled`, sends
  no schema repair, and reads on for up to 5 seconds while the application
  ends its turn, then closes the session when the application offers
  `session/close` (up to 2 seconds). The task still fails with
  `NIKA-TIMEOUT-001` and is never retried; its error now keeps the turn's
  text, masked, as `partial_output`, with the application's `stop_reason`,
  and during a schema repair the first answer. A seat task ends at most 8
  seconds after its `timeout:`. Every seat session now runs in its own
  process group, which ends with the session however it ends, so what an
  adapter starts in that group, such as its app server, ends with it.
