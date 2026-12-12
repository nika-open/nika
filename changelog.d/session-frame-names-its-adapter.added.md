- **An agent session's frame names the adapter it runs on.** The
  `agent_session_opened` frame of an `agent:` task on a seat now carries
  `access_adapter` beside `harness_session`: the same record, byte for
  byte, that a completed task's frame carries (`nika/access-adapter@1`,
  the name and release the application gave when it answered
  `initialize`, `null` for a member it did not give). A task that fails
  once its session opened therefore still names its adapter in its trace.
  `harness_session` keeps exactly its two keys.
  `nika_kernel_ai::harness::HarnessSession` gains `agent_info` and
  `with_agent_info`.
