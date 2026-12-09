- **A person can keep the yes they typed at a gate, and later runs of the
  unchanged workflow pass that gate on it.**
  - **Keep it.** After a yes typed at the terminal, `nika run` says the
    command that keeps it: `nika consent grant --from <trace> --gate <task>`.
    It refuses when no terminal is attached or when an agent host is detected,
    shows the record's card and asks for the word `keep`. The run must be
    sealed, of this project, completed in an unchanged world, with a
    `permits:` block and a finite cost ceiling, and the gate's last decision
    must be a yes typed at the terminal ask, never an `--answer` or a manual
    resume. A workflow that calls a child workflow, or whose model is an
    expression, keeps no record. To keep the yes of two gates, answer both in
    one run, then keep each from that run.
  - **What a record binds.** The workflow, the gate, what the gate showed, the
    files the workflow can read and the operator who granted it. It expires
    within 31 days. It is kept twice, with the project and by the operator,
    and applies only where both copies agree. A new grant for the same gate
    revokes the one before it. `nika consent list` shows the project's records
    and their state, and `nika consent revoke <id>` takes one back.
  - **Use it.** A fresh `nika run` or an armed beat passes a confirm gate on
    the record. The files it can read are compared again at the gate, and the
    lowest ceiling of the records in use caps the run. A refusal always wins.
    A supplied answer, a `default:`, a `choice` or `input` gate, a gate under
    `for_each:` or with a cleanup attached, a resumed run, a `--task` run, a
    run with no journal and a run where an agent host is detected never use a
    record. A reuse counts toward the five approvals a run may hold.
  - **If something changes after the gate, the run stops.** Once a read finds
    a file changed, missing, unreadable or not held by the record, no new
    task, attempt, item or cleanup starts and every builtin call is refused.
    An `mcp:` call under way is stopped; other work under way completes and is
    counted. A started task the change or the stop refused fails
    `NIKA-SEC-010`, the tasks that had not started settle `cancelled` with the
    cause `world_changed`, and the run settles failed. Such a run is not
    resumed: review the change, then start a new run.
  - **What the journal says.** A gate passed on a record is journaled with the
    source `standing` and a `consent_reused` frame that names the record, and
    the run receipt says nobody was asked. A run a record could be kept from
    writes a keyed inventory of its read reach under
    `.nika/standing-inventory/`; any other run journals nothing new.
  - **For an embedder:** `Runtime::with_standing`,
    `RuntimeConfig::with_standing_world`,
    `BuiltinDispatcher::with_standing_world`, `nika_builtin::{Inventory,
    StandingWorld}` and `nika_dap::consent`.
