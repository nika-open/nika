---
name: nika-migration
description: Convert existing scripts, CI jobs or prompt chains into .nika workflows while preserving behavior. Use when an existing automation is being ported.
---

# Migrating existing automation to Nika

A port re-declares the intent so the checker can see it; a clean check
does not prove that the migrated behavior is right.

**What needs the person, and what never does.** Their yes is needed to run
the port against real data or real destinations, to add an effect the source
did not have, to choose a paid model route, to answer a gate and to retire
the source. Reading the source and its callers, writing the port beside it,
checking it, rehearsing on the mock model a port that sends nothing and
pins no model on a task (a pinned model is called for real even under
`--model mock/echo`: such a port is read with `--dry-run`) and comparing
outputs on fixtures never wait for them.

## When to migrate (and when not to)

Migrate when the automation: calls an LLM anywhere · chains
HTTP/file/JSON steps around AI output · is repeated (cron, CI, "run
this every release") · needs a cost bound or an audit trail · is
handed to someone else to run.

Do NOT migrate: one-shot commands · interactive debugging sessions · a
small deterministic script that already works, state file included: no
model, no send, nobody asking for its record. Measured: 16 lines of bash
became 115 of YAML for the same bytes out, and one 100 MB file took 16 s to
75 s to read, against under a second. Say so and keep the script. Port it
the day it gains a model call, a gate, a cost bound or a reader who needs
its trace.

## The mapping table

| In the script | In the workflow |
|---|---|
| a step / function | one task, exactly one verb |
| `curl` / `wget` / `fetch()` helper | `invoke:` `tool: "nika:fetch"` — **for an API, set `mode: raw` or `mode: jq`** (the default `markdown` mode is for pages and escapes JSON bodies) |
| `curl … \| jq` in one breath | ONE fetch task: `mode: jq` + `jq: '<expression>'` — the shape rides the fetch |
| `jq` / `sed` on JSON | `nika:jq` (arg name is `expression`), or an `extract:` binding |
| `cat` / `cp` / `mkdir` / `tee` | `nika:read` / `nika:write` — a directory is made by writing its FIRST file inside it with `create_dirs: true`, never by an empty write at the directory's path (that creates a FILE there, and nothing deletes it) |
| in-place file edits | `nika:edit` |
| the LLM call (SDK, `curl` to an API) | `infer:` with `prompt`, `schema?`, `max_tokens` |
| an agent loop (retry-until-good) | `agent:` with `tools` allowlist + `max_turns` |
| a retry/backoff loop around a flaky call | `retry:` on the task — `max_attempts` + `backoff_strategy: exponential` + `jitter: true` (transient provider/network errors only; a wrong prompt never heals by retry) |
| `for item in …` | `for_each:` fan-out |
| `if <condition>` | a `when:` gate |
| `$1` positional parameters | an `inputs:` declaration · supplied with `--var key=value` |
| a value baked into the script | a `const:` entry · read as `${{ const.x }}` |
| `$SOME_SETTING` (non-sensitive) | an `inputs:` declaration with `required: false` and a `default:` · read as `${{ inputs.KEY }}` |
| an env var a CHILD process must see | `permits: { env: [NAME] }` — a child inherits nothing |
| `API_KEY=…` literals | `${{ secrets.X }}` + `secrets:` block with its `egress:` sink |
| step B reads step A's output | `with: { a: "${{ tasks.step_a.output }}" }` on `step_b` — the binding IS the edge — then `${{ with.a }}` in the body (task ids are snake_case) |
| step B only waits for step A (no data) | `after: { step_a: success }` (predicates: `success` · `failure` · `skipped` · `terminal`) |
| the irreversible step (deploy, send, publish) | preserve its authorization and any required gate; use `nika:prompt` for a decision still needed at run time, not to re-request authorization already given |
| what no builtin/MCP covers (git, build tools) | `exec:` with `command:` as ARGV (`["git", "log", "-1"]`) + a row in the exec ledger |
| a pipe, redirect or glob inside the command | `shell:` explicitly — `command:` has no implicit shell |
| a crontab line, a CI `schedule:` or a timer that runs the script | an `arm:` beat in the project's `nika.yaml`: `cadence: "TZ=<IANA zone> <cron>"`, `plafond:` and `manqué:`, checked with `nika arm --json` (READY); the workflow holds no time, and activating the beat is its own effect, carried out when the person's instruction covers it (https://docs.nika.sh/reference/arm) |

## Coming from n8n or Zapier

| There | In a `.nika` file |
|---|---|
| IF, Filter, Paths | `when:` on the task; two branches are two tasks with opposite `when:` |
| Merge | one `nika:jq` with a `with:` binding per branch; a closed branch reads `null`, so `.a // .b` |
| Loop Over Items | `for_each: { items: "${{ with.rows }}" }`; the current one is `${{ item }}` |
| Static data, Storage | a JSON file in `.nika/state/<name>/`, read first, written last, in a closed workflow (recipe `monitor-new`) |
| Error workflow | none for the whole file: a task with `after: { step: failure }` handles it, one with `after: { step: terminal }` always runs; the run still fails |
| Continue On Fail | `on_error: { recover: null }`, and `fail_fast: false` in the `for_each` |
| Credentials | an API: `connections:` in `nika.yaml`, then `nika:fetch` with `connection:` · a webhook address or another secret value: `secrets:` with its `egress:` |
| `{{ $json.title }}` | `${{ item.title }}` or `${{ with.title }}`; braces without the `$` in front are sent as plain text; check hints at `{{ item.title }}`, never at a name kept from n8n |
| `$node["A"].json` | `with: { a: "${{ tasks.a.output }}" }`, then `${{ with.a }}` |
| HTTP Request | `nika:fetch`, `mode: jq` or `raw` for an API |

## The port protocol

1. **Read the source completely.** Inventory: inputs · outputs · side
   effects · credentials · the failure the author feared (that guard
   clause is the intent — keep it).
2. **Inspect an exact skeleton**: `nika compile --list` lists the embedded
   set; pick the OUTER shape (chain · fanout · gate-and-act ·
   etl-state · agent-loop · human-gated-ship) and preview with
   `nika compile <template> --json`. Never bend the request to a nearby shape.
3. **Map with the table.** Native-first is the law: `invoke: nika:*`
   → `invoke: mcp:<server>/<tool>` → `exec:` last. Every surviving
   `exec:` gets its ledger row (task · command · why no native path ·
   unlock that removes it).
4. **Check**: `nika check <file> --native-strict` until clean. Keep the
   source's model; `mock/echo` is for a rehearsal only.
5. **Declare the boundary**: `permits:` is mandatory — an effect under
   no block refuses `NIKA-AUTH-006` at check, and one a declared block
   does not grant refuses `NIKA-SEC-004`.
   `nika check <file> --infer-permits` proposes a block; read it against the
   intended effects before applying it (a pure-compute port still declares
   `permits: {}`).
6. **Prove the intended parity** on controlled inputs and authorized
   destinations. Inspect the old script's effects before running it too.
   `nika run <file> --model mock/echo` changes only the envelope model.
   Per-task model pins are unchanged; tools, subprocesses, writes and
   secret sources remain real. Compare expected artifacts in isolated fixtures;
   do not rerun a production publish or send merely to compare behavior.
   `nika test <file> --update` pins a golden only for a workflow with no
   network, subprocess or write; any other port needs its artifacts compared.
7. **Deliver**: the workflow, the parity checks that actually passed, and
   the run line (`nika run <file> --var … --max-cost-usd <n>`), or the run
   itself when already authorized. Retire the old script once parity covers
   its behavior, its callers are migrated and removal is authorized.

## Porting a pre-0.106 workflow file

A `.nika` written before 0.106 can refuse to check today — the
flag day changed what an existing file MEANS. Run `nika check <file>
--fix` first: it migrates three classes mechanically, comment-
preserving and idempotent.

| Dead form | Becomes | Repair |
|---|---|---|
| `vars:` entry, caller-supplied | `inputs:` (typed · `required:` · `default:`) | `--fix` |
| `vars:` entry, fixed value | `const:` | `--fix` |
| `workflow:` envelope key (scalar or object) | `nika: <kebab-case-name>` + `tasks:` map | `--fix` |
| `after: { t: succeeded / failed }` | `success` / `failure` | `--fix` |
| `env:` entry, non-sensitive | `inputs:` (typed · `required: false` · `default:`) | **yours** |
| `env:` entry, a credential | `secrets:` (a store reference) | **yours** |
| `env:` name a child must see | `permits: { env: [NAME] }` | **yours** |
| no `permits:` block, any effect | the inferred block (`--infer-permits`) | **yours** |

`--fix` is atomic-or-nothing per class: on a credential-shaped name, a
typed-only declaration, a flow-style `vars: {…}` header or an empty
block it leaves the file UNTOUCHED and names the reason. `env:` has no
mechanical repair: only you know whether a name is configuration, a
credential, or something a child process needs to see.

## Traps

- Porting a helper script by wrapping it (`exec: node helper.mjs`) is
  not a migration — that is `native-first/005`. Unbundle the helper
  into fetch/jq/read/write tasks.
- A prompt chain in a doc usually hides implicit state ("then take
  the output and…") — make every handoff an explicit `with:` binding
  of `${{ tasks.<id>.output }}`, read as `${{ with.<name> }}`, so the checker can trace it.
- Scripts swallow errors (`|| true`); workflows should not. If the
  source ignored a failure, ask whether that was intent or debt —
  default to letting the task fail loudly.
- Credentials in the script's environment become DECLARED secrets
  with sinks — the engine masks them; the script never did.
