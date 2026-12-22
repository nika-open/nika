# Crate spec · `nika-cli` (the `nika` binary surface)

| Field | Value |
|---|---|
| Status | **ADMITTED** (all 12 gates · spec authored 2026-06-11 ahead of the S6 build, the experience contract locked before the first line of Rust · admitted 2026-06-21) |
| Layer | L4 interface (composition root `nika` stays L5 · <500 LOC) |
| Decision | D-2026-06-10-N6 (first-15-min suite · self-contained binary) · ADR-092 (check ladder) · experience contract below |
| LOC budget | ≤15k crate · ≤1500/file · ≤100/fn (Diamond caps) |
| err_prefix | reuses engine registries; CLI-only failures = exit codes, not NIKA codes |
| Guard | `nika guard` lives in the member `nika-cli-guard` (ADR-162), re-exported as `verbs::guard` |

## 1. Purpose

The human surface of the engine. One binary, self-contained (spec + examples
+ JSON Schema embedded at build), that makes the engine's core property —
**auditable before it runs** — *visible* at every interaction. The design law
for everything below: **the animation IS the data** (semantic rendering,
chrome ≤30%, zero decorative noise). And the human always keeps the hand.

`nika run <file>` is an adapter over `nika-execution`: it builds a private CLI
request from flags, acquires the project through `OwnedDir`, admits one
transitive `ExecutionSnapshot`, then captures that request in the service's
one-shot runner. Runtime composition consumes the admitted workflow, check,
skills, child bytes, and child-closure digests; rendering and exit-code mapping
remain here. File runs, stdin, and the ARM in-process adapter all converge on
this service. Stdin supplies its already acquired root bytes through
`admit_root_bytes`; dependencies still resolve from the held current project,
without a temporary file or a world-less compatibility path.

Human runs with `--model` project the admitted `envelope-model` hints after
task selection and before composition/dispatch. The notice names retained
task pins and child invocation sites; it does not choose models or access.
Machine modes and Quiet retain their existing announcement policy.

`nika serve --cost-review` seats the cost-review door and `--run-cost-ceiling <USD|none>`
replaces the per-run ceiling (an explicit `none` disarms it); both require `--bind` and are
applied through `nika_serve::server::seat_cost_review` (C6). The repeatable
`nika serve --cost-policy <RULE>` holds the operator's standing cost policy for
Runs on an unpriced route (`nika_serve::server::seat_cost_policy`): it also
requires `--bind`, changes no ceiling and seats no door.

`nika serve --authoring-model` permits one authoring model request per round
unless the operator explicitly grants more with `--authoring-max-calls`.
Repair preferences consume that grant; they cannot enlarge it. The server's
generation-2 request can only narrow the grant. No transport retry or redirect
buys an additional request.

### Literal native inputs (#1683)

The run's `--max-cost-usd` preflight prices these bound values, not the declared
defaults (B11): the adapter forwards the validated values to the host's
`run_budget::plan_gate`, the cost gate over the frozen plan, which hands them to
the runtime's one floor law. A fan over a given list is priced at its items.

`nika run <file> --inputs-json -` reads one UTF-8 JSON object from stdin,
limited to 1 MiB of serialized bytes (including whitespace). The reader takes
at most the ceiling plus one byte before refusing oversize input; duplicate
keys at any depth, malformed JSON/UTF-8 and non-object roots refuse. This
channel conflicts with `--var` and workflow-source stdin (`nika run -`), before
reading either source. Only `-` is accepted; values never ride a bulk argv flag.

Values bind the admitted workflow's declared `inputs:` using the canonical
`parse_type` / `fits` and `required_inputs_refusal` laws. There is no coercion,
`@env:` lookup, expression interpretation, source rewrite or authority overlay.
Provided keys carry `api-caller`; defaults carry `file`; unsupplied optional
keys have no origin. Existing `--var` operator syntax and origins are unchanged.
The same selected values bind resumed legs; a separate resume invocation must
resend the JSON object on stdin (the resume hint carries `--inputs-json -`,
never the payload). Check remains source-only.

Refusals precede `workflow_started` and trace creation. Both machine modes
emit the existing single-line `{"error":{"code":...,"message":...}}` envelope,
with typed codes, not codes extracted from prose. Input/channel failures use
ENV exit 3, consistent with existing operator-input admission; missing required
values retain runtime code `NIKA-1708`. Other codes are `invalid_inputs_channel`,
`input_channel_conflict`, `input_read_failed`, `inputs_too_large`,
`invalid_inputs_utf8`, `invalid_inputs_json` (including duplicate keys),
`invalid_inputs_root`, `unknown_input`, `invalid_input_type` and
`input_type_mismatch`. No new NIKA error range is allocated. A `--var`
refusal uses the same envelope and names the pair the shared per-pair law
faults: `unknown_input`, `input_type_mismatch`, or that fault's own slug
(`malformed`, `env_unset`, `env_undeclared_in_ci`, `env_name_missing`).
A `--resume` that leaves out an input the recorded run was given by its
caller is refused with `resume_input_missing`, exit 3, before
`workflow_started` and trace creation.

Every other refusal before the first task carries a typed code too, never
`null`, and `nika explain <code>` teaches each one from the table
`nika_error::codes::run_refusal_help` reads:
`workflow_unreadable` (exit 3); `signature_missing`, `signature_key_unknown`
and `signature_invalid` under `--require-signature` (exit 2);
`answer_refused` and `answer_settled_gate` for `--answer`;
`approval_store_unavailable`; and for `--resume` `resume_unreadable`,
`resume_in_flight`, `resume_chain_broken` (exit 2), `resume_not_a_journal`,
`resume_unchained`, `resume_foreign_project`, `resume_foreign_workflow`,
`resume_engine_changed`, `resume_model_changed`, `resume_refused_run`,
`resume_world_changed`, `resume_from_unknown`, `resume_record_unreadable`,
`resume_value_too_large`, `resume_effect_not_served` and
`resume_refused` (exit 3 unless named). A moved access lane keeps
`NIKA-1807`. The reason of a refused resume is typed where it is judged
(`nika_dap::continuation::RefusedWhy`), never read back from its sentence. A `required` input left out never
reaches that judgment: the required-input admission refuses it first
(`NIKA-1708`, exit 3).

`--sdk-identity` advertises `inputsLiteral`; HTTP retains `jobInputs`.
The SDK must test capability presence before admission and handle early pipe
closure/cancellation; there is no fallback to `--var`. Native/HTTP packed SDK
parity remains the consumer's qualification, outside this engine slice.

`--sdk-identity` also advertises `compile`: `nika compile --json` speaks the
`compile_version` 1 foundation wire. The machine document is projected once,
by `nika_onboard::compile::outcome_document`; this adapter adds only `written`,
the one fact it owns. Serve prints the same document without it (#1670).

## 2. Verb surface

### 1.0 launch floor (locked · D-2026-06-10-N6 · amended D-2026-06-20-N1 — was "v0.81")

| Verb | Does | Exit codes |
|---|---|---|
| `nika run <file>` | execute a workflow · live render (§3) | 0 ok · 1 workflow failed · 2 file findings · 3 env · 4 paused (ADR-099) |
| `nika check <file>` | the ADR-092 static ladder (schema→DAG→CEL→effects→permits→cost) | 0 clean · 2 file findings · 3 invalid ambient project |
| `nika init` | scaffold a repo (.vscode schema wiring · AGENTS.md templates) · bare on a terminal asks project-bootstrap questions and teaches Compile (`--yes`/pipe/CI = the classic non-interactive shape byte-for-byte · prompts never appear off-terminal) | 0 · 3 env |
| `nika inspect <file>` | static anatomy: tasks · verbs · DAG (ASCII §6) · permits · cost interval | 0 · 2 |
| `nika inspect <file> --format json\|mermaid\|dot\|ascii` | the ONE graph projector (§6) | 0 · 2 |
| `nika doctor` | environment diagnosis (PATH · providers reachable · keys present-not-printed · config) | 0 · 3 |
| `nika explain NIKA-XXXX` | teach one error code (cause · fix-form · doc link), or one builtin (`nika explain nika:fetch`: ways to call it, what each returns, arguments, a workflow that checks clean; `--json` for the same page) | 0 · 2 unknown code or builtin |
| `nika completions <shell>` | shell completions (clap-generated) | 0 |
| `nika compile <skeleton> [dest]` | one stateless authoring core; exact skeleton or hello; no destination previews source and stable questions; repeatable `--answer KEY=JSON_LITERAL`; explicit `--base` + `--change` for conservative constant edits, `--output` for an edit destination; `--json` version 1; `--list` read-only names; only Ready writes an explicit destination, `--force` required on conflict; no wizard on pipe or ambient model stamping | 0 ready/list · 2 authoring validation/incomplete/refused · 3 I/O or machinery |
| `nika spec` (`--schema` prints the JSON Schema) / `nika try [slug]` | the embedded self-contained surface — bare = the showroom list · a slug runs it on the mock model by default (zero keys · no model call through the default seat; a step that fetches still reaches its host, named before the run · `--model` opts into a real seat · V5) · an `infer:` or `agent:` task whose own `model:` names a seat the mock cannot stand in for (a `--var` the run binds counts) refuses the rehearsal before any call, each such task named, and `--model self` runs it on those seats · a child workflow's models and a media tool's provider are neither replaced nor judged (the shipped examples keep both on mock) | 0 · 3 a rehearsal refused before any call |
| `nika lsp` | the in-binary language server (stdio) | — |
| `nika mcp` | the in-binary MCP server | — |

A workflow check resolves its ambient project once. An invalid nearest
project is an ENV refusal, including JSON, scaffold and snapshot-export
routes; it cannot become a clean verdict or inherit an ancestor ceiling.
A direct check of an invalid project document remains a FILE refusal.
Valid project budgets retain their existing provenance, and a valid project
without a ceiling stops the ancestor walk without adding a budget.

A manual resume validates its trace, workflow, version and access lane before
monetary review. An undeclared lane change reports `NIKA-1807`; an explicit pin
names the change but grants no spending authority. Durable approval-claim
attachment and retention remain after cost admission and the budget floor, so
a refused unknown-price continuation does not open or prune that store. The
in-process answered continuation retains its existing durable replay protection.

### v0.82 wave-2 (proposed 2026-06-11 · additive)

| Verb | Does |
|---|---|
| `nika fmt <file>` | canonical formatting (gofmt law: zero config · parser round-trips) |
| `nika trace list\|show <run>\|replay <run>` | the flight-recorder reader (§7) |
| `nika run --resume <run-id>` | resume from the last `checkpoint_written` event |
| `nika upgrade [--check]` | sovereign self-update (manifest + minisign · atomic swap · zero phone-home) |

Refused (Rams 10): `logs` · `ps` (daemon-shaped — arrives with `serve`, not
before) · a full-screen TUI app (the live render + webview cover it).

### W7 arm state adapter

The pure firing/ledger judge lives below in `nika-cadence`; this crate owns only
the filesystem effects. Beat and ledger exclusion use a kernel advisory
`flock` held by RAII on a stable, never-unlinked regular file. Its PID/epoch JSON
is diagnostic only; kernel ownership auto-releases on drop or process death.
Every event is appended and fsynced before an atomic `head.json` (`seq` + hash)
advance. A missing head on a non-empty versioned chain, a clean suffix rollback,
or an anchored tamper refuses without rewriting `last.json` or `watermark`.
Migration binds every canonical W2 archive name and exact bytes into the
hash-chained `rotated` genesis. Replay, reports, heal, and append validate that
ordered bundle before consuming it; changed archive history fails closed.
Every sidecar component and child file is opened no-follow relative to a held
directory descriptor. Live-history, archive, beat-directory, and lock symlinks
refuse; a visible path replacement after the claim cannot redirect its receipt.
Before claiming, the firer admits the complete workflow, child, and skill world
once and hashes the immutable root source. Check and execution consume that same
snapshot while the declared workflow path remains the logical base for relative
children and skills. An unreadable or symlink source refuses before any claim;
later edits cannot make execution and the attested generation disagree. Receipt construction
is typed and claim-bound, and a corrupt replay is an ENV refusal in reports and
`serve`, never `DÉCLARÉ`/never-fired fallback.

The bare report and `arm --json` render one
`nika_arm::ScheduleReadinessReceipt` per beat (C5 · 2026-09-28). The thin join
in `verbs/arm/readiness.rs` captures the world a fire admits through
`ExecutionService`, lets `nika_service_execution::run_cost::scheduled_program`
judge the program (bindings, required inputs, model and cost under the
`plafond`) and lets `nika-arm` judge the schedule, the firing evidence and the
status. Each beat reads `[READY]`, `[UNREADY]` or `[DORMANT]` for its current
configuration only; the footer states that scope. No word certifies host
setup, provider availability, cost consent, authority or OS activation.
Reading never creates a claim, schedules work, repairs projections, or writes
sidecar state: `ArmState::inspect` verifies one journal snapshot. The proof
line says `✓ PROUVÉ (génération + créneau · ni projet ni hôte)` only for this
beat's slot at the current generation and names history, legacy and foreign
records as such.

`nika arm --json` is `schedule_readiness_version` 2: every version 1 key
keeps its meaning (`program_ready`, `required_inputs_ready`, `arm_ready`,
`authority`, `binding_status`, the digests, `generation`, `required_inputs`,
`firing_evidence.status`) and the receipt adds the R4 89 fields (`status`,
`status_scope`, the trigger axes, `project_identity`, `timezone`, `next_fire`,
`unbound_inputs`, `model_summary`, `authority_summary`, `host_assumptions`,
`blockers[].kind`). Input values are never included. `arm_ready` is false for a
demonstrated blocker or dormancy and null otherwise; a report grants no
activation or monetary authority. Fire re-admits the world and inputs. Both
views render every beat and exit 3 when any beat's firing evidence is refused
(corrupt, torn, redirected) or unattributed (a record whose slot does not
derive from the beat's current workflow and cadence: another beat's or
project's, or its own from before a cadence change, which records cannot
tell apart); `evidence_refused` and the human footer name those beats
and say the exit certifies none of the others. On exit 3 the human report is
printed on stderr under the `nika:` prefix (the binary's `emit` law for every
ENV outcome), while `--json` stays on stdout. The journal is retained byte
for byte. Other blockers keep exit 0. Registry parse errors keep the normal
exit code in a structured envelope. JSON is accepted only for the bare report,
so combining it with fire, migration, disarm or unit-emission flags refuses
without effects. The binary-only flag adapter preserves the existing public
closed `ArmArgs`/`ArmSub` constructors.

## 3. The `display` module — the render architecture

**One law: render = a pure fold over the event stream.** The runtime emits
`nika-event` events; every surface is a consumer of the same stream:

```
EventLog stream ──┬── TTY live renderer (this module · the wow)
                  ├── --json (NDJSON events verbatim · CI/agents)
                  ├── SSE (nika serve · v0.82+)
                  └── DAG webview overlay (nika-vscode · same glyph grammar)
```

No renderer owns private state derivation; a new surface costs a consumer,
never a fork in truth.

### 3.1 State glyphs (the state machine, drawn)

| State | Unicode | ASCII | Colour (semantic only) |
|---|---|---|---|
| pending | `○` | `.` | dim |
| running | `◐` (spinner) | `>` (dot pulse) | cyan (the ONE accent) |
| ok | `✔` | `ok` | green |
| failed | `✖` | `X` | red |
| retrying | `↻` | `r` | yellow |
| skipped (when: false · empty for_each · on_error skip) | `↷` | `~>` | dim |
| cache hit (resume rehydration · Ok in the fold, skip family on screen) | `↷` | `~>` | dim |
| cancelled (blocked · upstream failed) | `⊘` | `x` | dim |
| cancelled at its gate by a producer its own gate skipped (when: false · empty for_each), down a chain too, with nothing failed, error-skipped or blocked in the run by then · Cancelled in the fold and the record, skip family on screen | `↷` | `~>` | dim |

Skip reasons speak (the comprehension pass): `↷ cache hit (resume)` ·
`↷ when: false` · `⊘ blocked · <task> failed` (the failed upstream is
named when the run has exactly ONE failed task — with several, the
stream alone cannot prove ancestry, so the generic `blocked · upstream
failed` stays honest) · `↷ skipped · <task> was skipped` (a gate
cancellation whose named producer was skipped by its own gate: the skip
frame's typed outcome says `skipped` / `gate`. The meter does not count
that row as blocked).

A producer that `on_error: { skip: true }` settled skipped errored first
(outcome `skipped` / `error_skip`): what waits on it stays `⊘ blocked ·
<task> settled skipped · no binding here admits that` and is counted. So
does a skip whose frame carries no typed outcome. The runtime names ONE
producer per gate cancellation (the first edge, in declaration order,
that did not admit), and no frame lists a task's producers: a task that
waits on a skipped producer AND on a failed one is named either, by the
order it declares them in. Every producer settled before the gate
closed (one whose `on_error.recover` waits on a later task holds its
dependents until that recovery settles), so the row reads `↷ skipped`
only when, as its cancellation folds, no task of the run has settled
failed, skipped over an error or blocked. Otherwise it stays
`⊘ blocked` and is counted, in both orders, with the sentence about the
producer the frame names (`<task> settled skipped · no binding here
admits that`, or `settled failed` when the failed one is declared
first). The stream alone cannot prove ancestry, so a failure elsewhere
in the run that settled earlier keeps the row blocked too. The reading
is decided once, as the frame folds: what settles later changes nothing
for that row.

The ASCII column is a **first-class theme** (CI logs, legacy conhost, screen
readers via `--no-progress`), not a degraded mode — snapshot tests pin BOTH.

### 3.2 The spinner

Braille 10-frame cycle `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏` · 80ms cadence · ticks ONLY on the
running line(s) · collapses to a static `◐` under `NIKA_REDUCED_MOTION=1`,
non-TTY, or `--no-progress`. Never more than one animated region per task
line (cognitive budget).

### 3.3 The run card anatomy (frame-by-frame)

```
frame 0 (T+0ms · the audit-as-greeting · BEFORE any effect)
┌──────────────────────────────────────────────────────────────────┐
  🦋 nika 1.0.0 · veille-news · 6 tasks · ceiling ≤ $0.04
     permits ✓ network:read(hn.algolia.com) · fs:write(./out)
└──────────────────────────────────────────────────────────────────┘
   ↑ 2 lines · the static proof (ADR-092) shown EVERY run · the trust moment

frame N (during · one line per task · topological order · stable rows)
  ✔ fetch_top        http 200 · 1.2s · 34 KB
  ✔ extract_ai       jq · 0.1s · 12 items
  ◐ summarize        claude-sonnet · 3.1s · ~$0.011 ▁▃▅
  ○ write_md         waiting on summarize
  ↷ notify_slack     when: false
  ── 2/6 done · $0.011 of ≤$0.04 · elapsed 4.4s ──────────────────
   ↑ footer meter: count · LIVE cost vs static ceiling · wall clock

frame final (success)
  ✔ veille-news · 6 tasks · 11.2s · $0.018 of ≤$0.04
    trace: .nika/traces/2026-06-11T14-02-33Z-a3f2.ndjson

frame final (failure · miette card)
  ✖ summarize failed · NIKA-431 provider refused (429 rate-limit)
    ┌─ veille-news.nika:23:9
    │   model: anthropic/claude-sonnet-4-6
    ╰─ retried 2× · budget exhausted
    fix: add retry.backoff_ms or switch provider — nika explain NIKA-431
```

Sparkline `▁▃▅` = token arrival rate (last 3 ticks · running infer tasks
only). The live `~$` re-folds on every `cost_incurred`/`infer_chunk` event —
honest because the ceiling is *statically proven* before the run; the meter
can only land at-or-under it.

### 3.4 Colour seam

One module (`display::term`), one rule: **semantic, never decorative**.
cyan = the single accent (running) · green/red/yellow = verdicts · dim =
metadata. Resolution order: `--color=never|always` → `NO_COLOR` → TTY
detect → `TERM=dumb`. Glyphs survive colour loss; meaning never lives in
colour alone (a11y).

### 3.4b Pictures (#2164)

On a terminal that draws images, the rich TTY card of a green run is followed, once the run is
sealed, by a strip of thumbnails of the images the run and the runs it called saved, read after
the seal. A `choice` question whose choices name such images draws them, numbered as it lists
them, before the typed-ahead input is drained and the question asked; a question among plain
words reads nothing.

What is read: the fruit fold (`nika:write`, the image builtins' outputs, an `agent:` task's saved
images) of the run itself (from its fold in hand, so a journal past the cap still shows its
files), then of each child journal it cites (`nika_dap::store::cited_children`: a call's
`child` row, a fan-out item's `child`) whose run succeeded, from the same folder, breadth first,
at most 32 journals and 3 levels deep. An earlier failed attempt's journal is cited too and is
skipped by its verdict, with the runs it called. Each journal is read as the
file itself, a regular file (`O_NOFOLLOW | O_NONBLOCK`, the handle checked), at most 8 MiB, the
whole tree at most 32 MiB, its spilled values never loaded; no journal the run does not cite is
read. Each image is a name ending in `.png`, `.jpg`, `.jpeg` or `.webp`, read the same way, at most
6 MiB, at most 4 pictures and 16 MiB a strip counted on every read, and drawn only when its header
reads as an image the protocol takes, of at most 40 million pixels. A seat's reported path is
never read; what is drawn is what is at the named path when it is read.

The CLI door picks the protocol from the terminal's own variables, `TERM` before `TERM_PROGRAM`:
the kitty graphics protocol for kitty and Ghostty (PNG only), the `iTerm2` inline images for
`iTerm2` and `WezTerm` (PNG, JPEG, WebP). `NIKA_IMAGES=off` turns it off, and
`NIKA_IMAGES=kitty|iterm2` names the protocol of a terminal those variables do not tell, ssh
included. Nothing is drawn off the rich surface (`--quiet`, `--no-progress`, `--plain`, a pipe),
under `TERM=dumb` or `--ascii`, behind tmux, screen or zellij, over ssh, under an agent host, or
in a `nika try` rehearsal. Each picture is drawn between `ESC 7` and `ESC 8` and its label placed
at its own column. A write that fails is closed with `ESC \`, retried for at most a second while
the terminal is not ready, and never panics. The terminal is not queried: the door reads its
variables.

### 3.5 Reduced surfaces

| Mode | Trigger | Renders |
|---|---|---|
| rich TTY | default | frames above · spinner · live meter |
| plain | `--no-progress` / non-TTY | one line per state TRANSITION (append-only · CI-stable) |
| json | `--json` | the event stream verbatim (NDJSON · the machine contract) |
| quiet | `--quiet` | the verdict line only · the failure, pause and caution always |

## 4. Exit-code contract (LOCKED by this spec)

```
0    success (run completed · check clean · verb done)
1    workflow failed        — a task reached failed; engine itself healthy
2    validation findings    — check/inspect found errors in the FILE
3    environment error      — config · missing provider key · doctor findings
4    run paused             — durable nika:prompt gate (ADR-099); resume with
                             --resume <trace> --answer <task>=<value>
101  engine panic           — never deliberate; the trace is the crash report
```

Per-verb mapping lives in §2 tables. Rules: scripts may rely on these
forever (additive-only — new codes get new numbers); `--json` mode never
changes codes; `1 vs 2` is the *run-vs-file* distinction (CI gates on 2,
alerting gates on 1).

## 5. Crash posture

No crash reporter, no phone-home, ever (alignment Rule 1). A panic prints:
the trace path (the flight recorder IS the crash report, owned by the user)
+ `nika doctor` hint + the issue URL. Trace appends are line-atomic
(write+flush per event) so a killed run leaves a readable prefix.

## 6. The graph projector (one projector · N renderers)

`nika inspect <file> --format json` is the canonical projection;
mermaid/dot/ASCII/webview all derive from it. Versioned envelope (`graph_format: 3` · typed edges):

```json
{
  "graph_format": 3,
  "workflow": "veille-news",
  "nodes": [
    {"id": "fetch_top", "kind": "task", "verb": "invoke", "tool": "nika:fetch",
     "when": null, "fan_out": null,
     "permits": ["net.http: hn.algolia.com", "tool: nika:fetch"],
     "cost_interval": null}
  ],
  "edges": [
    {"from": "fetch_top", "to": "extract_ai", "kind": "value", "binding": "top"}
  ]
}
```

Rules: topologically sorted `nodes` (stable order = stable layouts · no
jitter · `kind: task | finally` since format 3, cleanup units are nodes) ·
`edges.kind` closed enum (`value` · `terminal-observation` ·
`failure-observation` · `control` (with its `after:` `predicate`) ·
`recovery` · `finally` reserved · spec 03 §graph-projection) · the edges are
the declared `with:`/`after:` bindings, never a restated dependency list ·
run overlays (states/durations/
costs) come from the EVENT stream joined on `id` — the static graph never
carries run state (the two truths stay separate, joined at render).

`nika inspect` terminal DAG (box-drawing · derived from the same JSON):

```
veille-news · 6 tasks · ≤ $0.04
├─ fetch_top         invoke · nika:fetch
│  └─ extract_ai     exec · jq
│     └─ summarize   infer · anthropic/claude-sonnet-4-6 · ~$0.011-0.04
│        ├─ write_md invoke · nika:write → ./out
│        └─ notify   invoke · x-corp:slack · when: env.CI != 'true'
└─ (no orphans · DAG check NIKA-DAG-001 clean)
```

## 7. `nika trace` (the flight-recorder verbs · v0.82)

- `list` — table of runs (id · workflow · verdict · tasks · cost · when).
- `show <run>` — the final card + per-task table re-folded from the NDJSON.
- `replay <run>` — re-renders the live view by replaying events with
  compressed timing (`--speed 10x` default · `--step` = one event per
  keypress). **Replay = re-render, not re-execute** (zero effects · honest
  by construction). Pairs with the DAG webview's replay scrubber.

## 8. `nika doctor` posture

Diagnose-only + **print the exact fix command** (never auto-mutate):

```
✔ binary        1.0.0 (self-contained · spec v1 embedded)
✔ config        ~/.nika/config.toml
✖ provider      anthropic — ANTHROPIC_API_KEY unset
  fix: export ANTHROPIC_API_KEY=…   (or: nika doctor --explain providers)
⚠ completions   not installed for zsh
  fix: nika completions zsh > ~/.zfunc/_nika
```

The rows after `binary` name the executable itself (#1614). `running` gives
its resolved path, `nika <version> (<commit>)` and the installer read from
that path alone (`install.sh` · `homebrew` · `npm-global` · `npm-payload` ·
`cargo` · `nix` · `release-dir` · `source-build`, else `unknown`). The
first `path` row says what typing `nika` runs: this binary, the same build
through another file (a launcher or a copy), or another build, which warns
with its repair. Every other `nika` on PATH follows with the version it
reports: each is asked `--version` concurrently under a two-second
deadline, a copy that hangs is `unknown`, one that fails warns. A relative
PATH entry, or one written with a literal `~` (bash expands it, zsh does
not), is listed but never executed. A copy that is asked runs contained:
an allow-listed environment (identity, locale, XDG and `NIKA*` settings,
never a name carrying `KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL` or
`AUTH`), a PATH of the absolute entries only, `/` as its working directory,
and its own process group, killed once its first line is read or at the
deadline. Its answer is that first line, `nika <version> [(<commit>)]` in
plain characters; anything else is no answer. A removal is suggested only
for a known layout (`install.sh`, `release-dir`, Homebrew, npm, cargo),
never for an `unknown` file or on a source build's account. At most 16
other copies are listed (the running binary is still found beyond them).
`--json` adds
`running.{path,path_error,version,commit,installer,on_path,first_on_path}`,
`others_truncated` and `others[]` (`path` · `resolved` · `installer` ·
`executable` · `first_on_path` · `shadows_running` · `running_shadows_this`
· `probe` · `version` · `commit` · `same_build` · `order` · `detail`).
`shadows_running` is true for a copy before this binary on PATH or, when a
launcher started this binary from outside PATH, for the copy that runs if
it reports another build. Consumers select `findings[]` rows by `label`;
their positions are not a contract. `nika welcome` prints the same facts
in one line under `this binary`, with an advisory that names this binary's
own `doctor` when another build answers to `nika`, and carries the same keys.

`--fix` stays REFUSED v1 (auto-mutating PATH/shell config from a CLI is the
class of magic we refuse; the printed command is the contract). Revisit only
on repeated operator demand.

## 9. Man pages + completions

Both generated from the clap model at build (`xtask dist`): `man/nika.1` +
per-verb pages ship in the brew/deb artifacts; `completions` covers
bash/zsh/fish/powershell. One source of truth (the clap tree), zero
hand-maintained docs.

## 10. Keep-control flags (the human override surface)

`--dry-run` (plan only · zero effects) · `prompt: confirm` gates render as
a blocking card (TTY) or refuse with exit 3 (`--yes` required in CI) ·
`Ctrl-C` = graceful cancel (running tasks get cancel-safe teardown · trace
records `cancelled`) · budgets always visible in the footer meter. No
surface auto-escalates permits, ever.

## 11. The 12 gates (admission · 2026-06-21)

| Gate | Status |
|---|---|
| 1 SPEC | ✅ this file (2026-06-11 · ahead of build) |
| 2 TDD | ✅ RED→GREEN · render frames + verbs + the e2e pipeline |
| 3 IMPL | ✅ compiles · the full first-15-min verb tree (check · run · trace · inspect · explain · spec · try · compile · doctor · completions · lsp · mcp) |
| 4 CLIPPY | ✅ 0 warnings (`--all-targets -D warnings`) |
| 5 MUTATION | ✅ 91.0% killed (264/290 viable) · residual are equivalent (the sparkline `.min()` clamp + unreachable `unwrap_or`) or low-value (infallible-writer `into_error`, best-effort stderr, a few composition-root paths) |
| 6 PROPERTY | ✅ `tests/fold_property.rs` — the fold's monoid invariants (cost conservation · one-row-per-task · permutation-invariance · sequential≡interleaved-wave) |
| 7 BENCHMARKS | N/A — the CLI is not a hot path; the benched surfaces (parser · CEL · runtime) live in their own crates |
| 8 DOCS | ✅ `cargo doc --no-deps --document-private-items` 0 warnings |
| 9 CANARY E2E | ✅ `tests/e2e_pipeline.rs` — the L3-rehearsal suite (static audit · happy path · structured output · failure cascade · trace round-trip · agent loop/repair/whitelist) |
| 10 PARITY LEGACY | N/A — a Diamond-only operator surface; the v0.79 brouillon had no equivalent `nika-cli` to golden against |
| 11 REVIEW SWARM | ✅ 3-agent swarm · P1 (`--dry-run --output json` stdout corruption) fixed via clap `conflicts_with_all` · `#[non_exhaustive]` on `RenderMode` |
| 12 ATOMIC | ✅ this admission commit |

Prototype: `scripts/dev/render-trace.py` rendered this exact grammar from a
trace NDJSON before the Rust existed (`--demo` included) — the design was
runnable ahead of the build.

🦋 Nika — workflow engine for AI, Apache-2.0, SuperNovae Studio.

Compile incompleteness is structured authoring data, mapped by the CLI to the
existing FILE/validation class (2). ENV (3) remains I/O/configuration failure.
ADR-129's INCOMPLETE (5) is specific to unfinished trace evidence and is not
repurposed. The preview is the pure source-only Check report; Run re-admits.
No general NL, Graph gate-add, Jev or remote Compile transport is claimed.

Compile destinations must use the canonical `.nika` suffix; the adapter
refuses other suffixes without writing. Materialization prepares and syncs a
temporary file in the destination directory, protects local traces, then
atomically publishes with no-clobber semantics (or replaces under explicit
`--force`). A trace-protection failure occurs before destination publication.
The `.gitignore` protection can remain if later publication fails; a refused
publication does not claim a workflow was written. Preview and incomplete
results create neither workflow files nor trace-protection files.

The Compile transport/materializer is owned by `nika-cli-host::compile` and
re-exported at `verbs::compile`; `nika-onboard` owns its typed core. The CLI
binary only dispatches. This follows the existing ADR-110 interface split.

MCP server discovery (`nika catalog --mcp`) lists the embedded MCP shelf: tool hubs first (one server fronting many providers' tools behind the user's own account, tag `tool-hub`), then every other server, each row naming how it is reached (a package or a hosted remote with its auth), the env var names it reads, and its verification date when the last `scripts/refresh-mcp-servers.sh` run could not verify it. `--mcp --json` emits the `catalog_version: 1` projection built by `nika-catalog::mcp_export`; the MCP oracle's `nika_catalog` tool returns the same payload with `mcp: true`.

Builtin discovery (`nika catalog --tools`) keeps agent-only context visible in its short human listing. The JSON projection exposes `legal_contexts` and `standalone_invoke` from the shared static-checking law, so a consumer can distinguish an agent tool from a legal standalone invoke.
