- **Google Antigravity is a harness seat.** `run: { access: { via:
  antigravity, protocol: acp } }` or `--access antigravity` runs an
  `agent:` task on Antigravity through its own ACP server (`agy acp`), on
  the application's own sign-in; `nika doctor` lists it as a ninth runtime.
  Antigravity has no local command that states its sign-in, so Nika looks
  only for the file its ACP server keeps once a sign-in method was used,
  never opens it, and calls no service; a sign-in that expired is reported
  by Antigravity when the session opens. Nika accepts Antigravity 1.5
  through every 1.x release (measured on 1.5.22); an older
  `agy` has no `acp` subcommand and is refused before any session. The seat
  is reached by the pin alone: the model keeps its provider's name
  (`gemini/<id>`), and a `gemini/…` model is never routed to it without
  the pin, so the Gemini CLI seat and the API keep the routes they had.
  Measured on 1.5.22: the model and the reasoning effort a file asks for
  are selected on the session and confirmed by it. No mode is measured: Nika
  selects none, judges only what Antigravity asks, and refuses a session
  whose current mode approves on its own (`accept-edits`, `auto`). It is an
  `agent:` seat only, and `images:` receives nothing on it today.
  Antigravity does not report a turn it could not run: without a licence,
  on an exhausted quota (429) and on an overloaded model (503) it ended the
  turn as finished, with no error, after one message that is its own
  notice. Nika reads that turn from its result, never from its text: on
  this seat a turn that ends `end_turn` and counts no token did not run
  (every measured turn that ran reported its counts), and the task fails
  `NIKA-INFER-001` with the turn's text quoted, instead of returning the
  notice as its output. Under a declared access its record holds `class:
  turn_failed`, `category: unknown` and `retry_offered: false`, so a plain
  `retry:` does not replay it and `retry.on_codes: [NIKA-INFER-001]` does.
  Not measured: a turn that fails after it produced text or called a tool.
  The `NIKA-1802` and `NIKA-1803` explanations name the seat.
