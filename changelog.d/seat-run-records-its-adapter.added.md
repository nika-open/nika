- **A seat run's record names the adapter it ran on.** A task a seat
  completed now carries `access_adapter` on its terminal frame, beside
  `access` and `access_id`: `{"schema": "nika/access-adapter@1", "name":
  …, "version": …}`, the name and release the application gave when it
  answered `initialize`, each bounded to 256 bytes, and `null` for a
  member its answer did not carry. It is absent when no answer to
  `initialize` was read, on a lane no seat served, and on a failed task.
  Like the rest of the access fields, the key is an engine addition that
  older readers ignore. `nika_kernel_ai::harness::HarnessOutcome` gains
  `agent_info`, a new `nika_kernel_ai::harness::AgentInfo`, and
  `nika_types::access::AccessPlan` gains `adapter`, a new
  `nika_types::access::AdapterIdentity`.
