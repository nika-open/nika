- **A task whose draw calls drew nothing now says why.** When a task
  declares `images: { draw:, save: }` and the engine's image tool drew
  nothing, the task used to fail `NIKA-AGENT-007` naming only the missing
  bytes. The cause (the provider failed the request, a call past `max:`, a
  refused reference) was visible only in the trace's request records. The
  failure now ends with each rule that answered a call, how many calls it
  answered, and the builtin's code for a call its provider failed. For
  example: « the engine's image tool drew nothing for 1 call(s): the image
  model's provider failed; nothing was drawn
  (NIKA-BUILTIN-IMAGE_GENERATE-003) ». It never carries the provider's own
  text.
