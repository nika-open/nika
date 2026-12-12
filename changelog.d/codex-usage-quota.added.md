- **A workflow can read that the Codex seat's usage quota is spent, and
  when it comes back.** On codex-acp 1.13.1, the release the seat is
  measured on, a `limit` the adapter reports as an `error` that offers no
  action is its spent usage quota. A failed `infer` or `agent` task's record
  now reads `quota` at `error.details.access.limit` instead of
  `unattributed`, with `resets_at` (RFC 3339, UTC) and `reset_zone` beside
  it when Codex's message dates the reset. Codex writes that time to the
  minute and in the machine's own time zone, so Nika reads it in the zone
  `/etc/localtime` names, never in a `TZ` it runs with. A time with no date
  falls on the day the failure is read, and a time a daylight-saving change
  repeats reads as the earlier of the two. A message that dates no reset
  leaves `limit: quota` without `resets_at`. The task's code stays
  `NIKA-INFER-001` and the failure stays permanent: no retry is offered.
  Every other limit, and every other adapter or release, keeps
  `limit: unattributed`.
  `nika_kernel_ai::harness::HarnessError::TurnFailed` gains `quota`, a
  `nika_kernel_ai::harness::SeatQuota`.
