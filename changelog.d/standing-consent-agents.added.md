- **A person can keep a yes for the runs an agent starts too, at most a
  number of runs a day.**
  - **Asked at the end of the run.** After a yes typed at the terminal, a
    completed run now asks whether to keep it, with the record's card,
    instead of printing the `nika consent grant` command; it asks only where
    that command would accept: the run took its world and had a cost cap, a
    person is at the terminal, no agent host declared itself, and the run is
    neither quiet nor JSON. The person types `w` to keep it for the runs they
    start, `k` to keep it for the runs an agent starts too, and anything
    else, Enter included, keeps nothing; a key typed before the card showed
    is discarded. The card resets the terminal's attributes before it
    shows, escapes the workflow's text, says that only a person answers it,
    and where the workflow launches programs or may call an MCP server, that
    what they do may change between runs. `nika consent grant` asks the same
    question and takes `--runs-per-day N`, from 1 to 100, 20 by default.
  - **What `k` lets through.** At most N runs in any 24 hours, each capped
    at the record's ceiling, whoever starts them; past N every run, the
    operator's included, asks again and says so, and Nika cannot check who
    answers. A run is counted once, at the first gate that would pass on the
    record, in the operator's copy and before the gate passes; a beat fired
    by its schedule is never counted. The record binds a keyed digest of the
    environment values the run can read or pass on (secrets and connection
    credentials read from the environment, model provider keys, the names
    `permits.env` grants, `HOME`), taken in the person's own process, and a
    run where one differs asks; `PATH`, and the `TMPDIR`, `LANG`, `LC_ALL`,
    `TZ`, `USER` and `LOGNAME` Nika passes to programs, are not bound. `k` is
    offered only where every secret and connection credential the run uses
    comes from the environment, and never for a workflow with a task that
    runs on a seat, a seat its access pins included; a record that admits
    agents does not apply to a run that fails either, judged on that run.
    Nor is `k` offered where a file the run wrote lies inside what it reads,
    where a workflow that launches programs wrote any file, or where this
    machine does not confine the programs it launches, which each run
    checks again.
  - **Who started a run.** Nika reads the declarations agent hosts make:
    `CLAUDECODE`, `CLAUDE_CODE_CHILD_SESSION`, `CODEX_THREAD_ID`, `CODEX_CI`,
    `CODEX_SANDBOX`, `GEMINI_CLI`, `OPENCODE`, `AI_AGENT`, `COPILOT_CLI`,
    `CLINE_ACTIVE` and `CURSOR_AGENT` name an agent; `NIKA_SEAT` names a seat
    a run drives and `CI` a continuous-integration run unless `CURSOR_AGENT`
    is set beside it, and no record lets those through. A declaration is not
    checked. `nika arm fire --env-file` refuses a file that sets or clears
    one of these names before anything fires, and a beat fired with `--now`
    takes no record.
  - **Shown.** `consent_reused` names who started the run (`operator`,
    `agent`, `beat`) and, for a record that admits agents, `runs_used` and
    `runs_limit`; the receipt says when an agent started the run, and gives
    the count. A run's opening frame names the bound environment values as
    `standing_env`. `nika consent list` says whether each record admits
    agents and how many runs it counted in the last 24 hours.
  - **Downgrade.** Once a record admits agents, an engine that does not
    know its fields reads none of the project's records: after a downgrade
    every record stops applying, and `nika consent list` and `nika consent
    revoke` fail until the newer engine is back. A record kept with `w` keeps
    the bytes and the digest it had before.
  - **Upgrade.** A record now binds the seat a run's access plan pins, so a
    record kept for such a run, one kept with an earlier engine included,
    stops applying: its gate asks once, and the person can keep the yes
    again.
