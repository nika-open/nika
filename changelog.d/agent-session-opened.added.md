- **Each seat session an attempt opens is journaled.** On every harness
  seat, an attempt of an `agent:` task now writes one
  `agent_session_opened` frame per session it opens, when the application
  answers the opening with the session's id and before the first prompt.
  Its `harness_session` holds exactly two keys, `schema`
  (`nika/harness-session@1`) and `session_id`: the id under the receive
  bound of a tool call's id (256 bytes, a longer one cut and marked `…`),
  each run secret in it masked by the same id rule. An attempt refused
  before its session opened writes none. The frame names the session in
  the application's own records; Nika opens none of them for it.
