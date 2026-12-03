- **The `nika` binary evaluates a run's jq programs in separate helper
  processes.** Output bindings (`extract:`), the `nika:jq` builtin and the
  `mode: jq` extraction of `nika:fetch` send each evaluation to a helper,
  which is the same binary and evaluates it with the same evaluator: values,
  errors and their words are unchanged. An evaluation that gets no answer
  fails with `NIKA-VAR-004` for a binding and `NIKA-BUILTIN-JQ-001` for the
  builtin, saying "jq helper: no answer came back". When a task's timeout or
  a cancellation abandons a `nika:jq` or `mode: jq` evaluation, its helper is
  closed. Helpers start on the first evaluation, up to four wait between
  evaluations, and one that waits a minute is closed. At most 16 helpers of
  `nika:jq` and `mode: jq` evaluations live at once: past that, such an
  evaluation waits for a free helper, and its task's timeout or cancellation
  releases that wait too. An `extract:` binding never waits: past that cap it
  starts a helper of its own. A helper names the engine's version and build
  when it starts; one that names another, or that is not ready within 10
  seconds, is closed and the evaluation fails as not started. A helper exits
  within about 200 ms of its parent changing. On Linux the helpers are
  started from `/proc/self/exe` when it reads, so a binary upgraded in place
  while `nika serve` runs keeps starting its own helpers, and they show as
  `exe` in `ps`; on macOS such a server's evaluations fail as not started
  until it restarts. A library use of the SDK, which registers no pool,
  evaluates in process as before. New public items: `nika_cap::JqNoAnswer`,
  the isolation seam in `nika_dataflow::jq` (`JqIsolation`, `isolate`,
  `eval_run_binding`, `JqCancel`, `JQ_HELPER_PROTOCOL`, `jq_helper_ready`,
  the frame helpers), `nika_exec_runner::{JqPool, MAX_LIVE_HELPERS,
  exit_when_parent_changes}` and `nika_builtin::data::{JQ_POOL_WORD,
  jq_serve_pool}`.
