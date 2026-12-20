- **A seat task stopped by its `timeout:` names the route it ran on.** When
  the seat hands back the turn the timeout stopped, the task's failure now
  carries that route's stamps (`model`, `provider`, `access`, `access_id`,
  `billing`) beside the turn's spend, as any other failure does.
