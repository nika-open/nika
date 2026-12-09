- **An agent on a seat can declare the image tool Nika serves it.**
  `images.draw: { model: "<provider>/<model>", max: 1..4 }` on an `agent:`
  task names the model the tool draws with, a literal whose provider is one
  `nika:image_generate` takes (`local`, `openai`, `gemini`, `xai`, `mock`),
  and the most images it draws on one attempt, 1 when absent. Another key, a
  missing model, a templated one, another provider or a `max` outside 1 to 4
  is refused at parse (`NIKA-PARSE-005`, `NIKA-PARSE-018`, `NIKA-PARSE-019`).
  Each call of the tool runs `nika:image_generate`, so `permits.tools` must
  admit that id, a glob included (`NIKA-AUTH-006` with no `permits:` block,
  `NIKA-SEC-004` outside a declared one); `nika check --infer-permits` writes
  the grant and the drift advice counts it as used. A seat whose application
  brings an image channel of its own (`codex`, its image bytes on the session;
  `antigravity`, its session folder) keeps that one path: a draw on a declared
  `run.access.via` naming one is refused at check (`NIKA-INFER-006`), and on a
  seat the launch resolves the check is not RUN READY. The cost envelope
  prices a draw as an `invoke:` of the builtin asking `max` images of its
  model, in a `cost.media` row marked `draw_max`: a local or mock model brings
  no row, and a paid model the catalog does not price reads unpriced, which a
  cost cap refuses at launch (`NIKA-1709`). A draw is never a launch floor:
  the agent may draw none. The engine serves the tool itself: each attempt of
  an `agent:` task declaring `images.draw` on the `claude-code` seat opens one
  MCP server on the loopback interface, behind a key drawn for that attempt
  alone, serving one tool, `draw_image` (`prompt`; an optional `size`, `WxH`
  or `auto`; 1 to 8 `references`), and stops it when the attempt ends. An ask
  about that tool is allowed, and the trace records the decision as one
  `permit_checked` frame (`images.draw serves the tool`) before the call's
  row. Each call runs `nika:image_generate` once (`n: 1`, `edit` with
  references) on the declared model, under the run's cost ceiling, within ten
  minutes, and writes no file but the task's `save:`. A call past `max`, a
  reference that is no session path, one outside `permits.fs.read`, one past 6
  MiB (8 MiB together) or not PNG, JPEG or WebP (the edit mode takes no GIF),
  and a call the ceiling cannot admit are each a tool error that states the
  rule, and nothing is drawn. Each answered call writes one `nika.draw`
  request record (`engine_served`, schema
  `nika/harness-image-request-observation@3`), and each image drawn joins the
  task's `images` in delivery order as an `engine_draw` image naming its
  model, counted by `save:`. When nothing was drawn, the task's
  `NIKA-AGENT-007` names each rule that answered a call, how many calls it
  answered, and the builtin's code for a call its provider failed, never the
  provider's own text. On a seat whose application brings an image channel of
  its own, the attempt is refused `NIKA-INFER-006` before any prompt.
