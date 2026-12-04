- **A Codex image's ids are masked, and a late-titled request blocks
  replay.** On the `codex` seat, an image observation's `tool_call_id` is
  now masked by the tool-call id rule, as its row's is, so the two still
  join under a short secret. A call that gets its `Image generation` title
  only on a later update now journals an image request, and no `retry:`
  replays its task after it, `on_codes:` included, as already held for a
  call titled at its start.
