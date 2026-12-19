# monitor-new

**Intent.** Watch a feed on a schedule and report only what is new since the last run, with no question asked.

**Shape.** `feed + seen + stamp (one wave) → fresh → admit_feed + summary (when new) → report → save_state`: 8 tasks in 5 waves, 2 of them slow (a model call, a fetch or a child run). A closed workflow keeps its memory in its own state folder, `.nika/state/<name>/`, and a closed workflow's read of that folder is not the private read of the lethal trifecta: no confirmation gate. On the first run the memory file is missing, the read fails `NIKA-BUILTIN-READ-001` and recovers to `[]`. A quiet run calls no model; the memory is written after the report, so a failed report is retried at the next run.

**Change.** `feed` and `permits.net.http` (its exact host); the `nika:` name and the state paths together; `keep`; the summary prompt; `model:`; a beat in nika.yaml to schedule it.

**Limits.** closed means no `inputs:`, every `fs.read` in the state folder, the builtins spec 10 lists or `infer:` on an API, no child, agent, exec, MCP tool, group fold or error read beyond `.error.code`, and no loopback host in `net.http`; any of these is `NIKA-AUTH-013`.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: the fetch is real (github.com, 0.7 to 1.2 s). First run: seen recovered to [], 10 new, state and report written. Second run: 0 new, no model call, no report, memory unchanged. Measured: no live run yet.
