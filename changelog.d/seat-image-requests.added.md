- **The trace keeps what a seat said it asked its image tool.** A seat's
  image tool does not receive the task's prompt: Codex's image service
  rewrites it, and Antigravity's agent writes a brief for its image
  subagent. For each call that made an image, as one closed recognizer per
  seat reads it (on `codex`, the call titled `Image generation` and its
  `revisedPrompt`, read from codex-acp's source and not yet measured; on
  `antigravity`, the call whose raw input names `TypeName:
  "image-generator"` and its `Prompt`, measured on 1.5.22), Nika journals
  one `agent_image_request_observed` frame right after the call's row. Its
  `harness_image_request` holds the text up to 32 KiB as received, never
  folded or digested, each run secret in it masked whatever its length and
  the head of one the bound cut from 4 bytes, its size, whether it was cut,
  and `in_sent_prompt`, whether the whole text appears unchanged in a prompt
  Nika sent on the session. It is the seat's own report, never proof of what
  the image model received, and it never enters `.output`. Every other call
  keeps its row alone, its raw input never kept. A call with no row has no
  request, and a record the run's sink cannot read is written as `***`. An
  image read from Antigravity's session folder now names the request in
  `request_tool_call_id` when the attempt made exactly one, and an image
  observation's ids are masked by the tool-call id rule, so the request, its
  row and its image still join under a short secret. A recorded request is
  an effect, as an image is: no `retry:` replays the task after one,
  `on_codes:` included, and the failure keeps its own code.
