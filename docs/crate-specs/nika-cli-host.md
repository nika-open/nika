# Crate spec — `nika-cli-host`

| | |
|---|---|
| Status | **MEMBER** (size-cap split of the admitted `nika-cli` unit · ADR-110 · D-2026-07-09-N1 · 2026-07-31) |
| Layer | L4 — interface member (one unit, two members; the bin + dispatch stay in `nika-cli`) |
| Design | the host-integration plane: probes · wire writers · doctor receipts · vendored client matrix · context envelope · retention · metrics · the output contract |
| IMPL | Project with `scripts/crate-metrics.sh nika-cli-host` from the qualified tree. |
| LOC budget | ≤15k crate · ≤1500/file · ≤100/fn (Diamond caps) |
| Crate version | tracks workspace |
| License | `Apache-2.0` |
| Edition | 2024 |
| Publish | `false` — internal member of the `nika-cli` unit |
| NIKA codes | none minted here — findings ride the surfaces they serve |

---

## 1. Purpose

`nika-cli-host` carries the **integration control plane** of the operator
surface — everything that answers "where are we, what host is present,
what is wired, what is honestly active":

- `probe` — client/kit probes, capability levels, `HostCapabilityReceipt`
- `wire` — the writers (JSON · JSONC · TOML families), preview/detected,
  the clap `WireTarget` seam
- `doctor` — the per-component receipt surface
- `welcome` — the front-door glance + the checkable `SAMPLE`
- `clients_registry` + `data/clients.registry.yaml` — the vendored
  byte-copy of the agents-repo matrix (H6: one truth, machine-checked)
- `context_envelope` — the single workspace resolution (chat_only law)
- `context_redaction` — the pure text filter for secrets in model context;
  Session retains its historical `broker::redact` path through a re-export.
- `retention` · `metrics` · `text` · `output` (spec §4 exit codes ·
  `VerbOutput` · the OSC-8 link seam)

This is the third 15k-wall descent (display 2026-07-10 · run composer
2026-07-22): compute descends, the operator crate keeps the bin, the
dispatch, and the run authority path; the guard is the unit's own member,
`nika-cli-guard` (ADR-162).

## 2. Surface law

`nika-cli` re-exports every public item at its historical path
(`verbs::{doctor, probe, welcome, wire}` · `verbs::{VerbOutput, exit}` ·
`metrics` · `verbs::trace::retention` · …). Existing callers keep those historical paths; `public-api.txt` is the split's
receipt. The native TUI consumes the narrow typed child lane directly, with
default features off and no reverse host dependency on Session or TUI.

## 3. Discipline

- No workflow execution here: `guard`, admitted Run execution, permits,
  secrets and traces stay with their existing owners. Host monetary review
  reads configuration, obtains a fresh decision and consumes provider admission;
  it cannot grant workflow effects or reconstruct authority from a receipt.
- The vendored matrix is engine-mirror material: corrections happen in
  the agents repo (`clients.yaml`), then re-vendor byte-exact.
- `local-infer` forwards from `nika-cli` (feature parity across the
  unit's members).
- Tests coupled to cli-side fixtures (retention×trace-store ·
  SAMPLE×check) live cli-side and exercise the re-exported paths.

## Compile transport and materialization

The Compile CLI adapter lives in this existing interface member and is
re-exported as `nika_cli::verbs::compile`. It owns clap arguments, explicit
source/destination I/O, atomic publication of Ready candidates, and human/JSON
rendering. The acyclic lateral dependency on `nika-onboard` consumes the one
typed Compile core; this adapter does not own compiler semantics or runtime
admission. Shell-word quoting is shared through `output::sh_word` so the
Compile next step and Run resume teaching use the same escaping law.

Only a Ready compile writes. When a compile that is not Ready was given a
destination that already holds a file or link (R4 A6), the JSON document adds
`existing_destination` (that caller-named path, beside `written: null`) and
the human text ends « existing destination remains at <path>; this compile did
not write or remove it ». Presence is read with no-follow metadata: the file is
never read, followed, removed or rewritten (`--force` included), never shown
as this round's output or judged a workflow, and status, exit code and the
absent `nika run` next step are unchanged.

A Ready write also protects the run traces beside the workflow: it creates or
completes the `.gitignore` of the destination's folder through
`nika_onboard::project_file::protect_traces` (#2286). What that did is said in
both forms: the JSON document's `also_written` is always present, a list empty
when no other file was written, else one `{path, change, entries}` object
(`change` is `created` or `appended`, `entries` the five lines it holds); the
human text adds one line between `wrote` and `next`.

The operator's words carry its money (R4 B15). `build_request` marks the
request `with_stated_money`: the compile core reads every monetary directive of
the request (of a creation's replacement request, with or without a seat; of a revision's
`--change` and of the positional request its `--base` answered) with the law of
`nika_compile::money`, blanks it from the business reading and records it in
`decision.money`; a malformed or conflicting one refuses. This door meters no
authoring seat, so any stated ceiling, zero or positive, keeps
`--authoring-model` and `--decision-model` closed: nothing is prepared or sent,
a HOT-settled request stays READY, and other work stays incomplete with an
`authoring_money` finding. Naming a model grants no budget. The ceiling never
enters the workflow bytes and grants no Run authority; `nika run` keeps its own
`--max-cost-usd`.

The binary and all dispatch remain in `nika-cli`. Existing CLI integration
tests exercise the re-exported surface and actual process boundary; the
quoting law itself is unit-tested here, beside `output::sh_word`. No new
crate, authority boundary, or exception to the size budget is introduced.

`serve_args` owns the resident command's clap vocabulary, including its optional
native authoring seat. `nika_cli::verbs::serve::ServeArgs` and
`nika_serve::NativeAuthoringArgs` retain their public paths through re-exports;
the defining Rust type names now originate in this member. The existing closed
native-seat flag structure retains its fields and literal-construction API.
The resident arguments provide `Default`; dispatch and seating remain in their
existing owners. `compile::authoring_http` shares the single-attempt authoring
transport with the resident door.

`nika compile <intent> --observe-only` (an `ObserveFlags` field beside
`CaptureFlags` on `CompileCommand`; the `CompileArgs` literal is unchanged)
prints `nika_onboard::remote_door::document`: `{observation_version: 1,
intent_sha256, observed_world, trial_inputs}` — `compile::observe::world` under
the working directory, unchanged, and the text of the files it read — then
stops: no compile, no seat, nothing written, refused beside a destination, a
base, answers or a seat. A remote door admits it by
`nika_onboard::compile::remote` (the seats crate's law).
`serve_args::NativeAuthoringArgs` carries `--decision-model` (requires
`--authoring-model`); `compile::decision_seat_note` is the receipt wording both
doors share; `typesafe::seat` opens a System One seat for a door that keeps it
for many rounds, with its key to withhold, never to print.

Trials. `CompileCommand.trials` (an `ObservedRoom`, `#[arg(skip)]`; the `nika`
binary names the working directory's room with itself as the jq helper, as the
Session does) makes a seated free-intent compile pass the core
`compile_with_cognition_rehearsed` that room: each final candidate is tried on
a scratch copy of its stated inputs (no provider, network, process or gate; the
originals untouched), the report reaches the judge and the repairs, and a
failed or missing trial is never READY. The library entries `run` and
`run_with` name no room and try nothing.

`compile::config` preserves the authoring configuration API as a re-export of
`nika_onboard::compile_config`. The shared parser, constants, typed errors and
their tests have one owner beside the authoring facade; existing import paths
and resolution behavior remain available without a reverse dependency.

## Private authoring capture

`nika compile --private-authoring-capture --authoring-model ...` opts into
bounded diagnostic capture of application Text returned by the authoring
seat. The default is off. The CLI selects `.nika/compile/capture` below its
process working directory; this is not a project-root resolution contract.
The model and HTTP callers cannot select a capture directory. The existing
`CompileArgs` literal remains unchanged; `CompileCommand` carries the new
`CaptureFlags` field. Its existing `new(args, authority)` constructor keeps
capture off; the command remains `non_exhaustive`.

The host checks its held container's ownership and private mode, then creates
or verifies an exact `*\n` ignore marker before reserving a round. It uses
`nika-fs::ReservedLog`: 1 MiB per round, with 16 KiB reserved for closing
metadata, a container allowance below 16 MiB and a 256-entry inventory bound.
Finished and failed reservations remain charged until operator removal.
Concurrent cooperating reservations share the filesystem mechanism's lock.
Storage refusal does not refuse compilation or discard its normal outcome.

A `CapturePolicy` combines explicit context admission with withheld values.
It refuses oversized policy input: at most 128 initial values, 32 KiB per
value, 256 retained raw/escaped needles and 512 KiB aggregate under the
constructor's documented counting law. Known resolved authoring and TypeSafe
credentials are withheld in raw and JSON-escaped forms. The CLI does not
admit a harness seat's Text merely because capture was requested. This is an
explicit host policy, not a claim to recognize every possible secret.

`CaptureContext` carries a trusted held directory, policy and local report;
`fresh` gives another round its own status. The observer runs around the
actual compile future. The capture holds response framing, counts, digests
and bounded selected metadata; withheld payloads retain their disposition.
An `outcome_returned` flag distinguishes a returned compile result from a
best-effort close on interruption. Capture observes returned authoring work,
not all physical provider sends. It is never a workflow, permit, semantic
record or replay input. Public status contains bounded facts, not raw Text
or paths. Separate cognition diagnostics remain subject to their own
contracts; capture does not sanitize those pre-existing public paths.

The CLI process tests in `tests/compile_cli/capture.rs` cover explicit opt-in,
public-output parity, marker refusals and resolved-key withholding with local
synthetic seats. Host and filesystem unit tests cover the shared mechanisms.
These results do not establish paid-provider, native TUI or Serve consumption
of the context seam, or program-wide private-capture qualification.

## Knowledge door

`compile::knowledge` composes, per intent, the bounded authoring pack a seat reads
from a Foundry release the strict door admitted against a trusted identity
(builder `nika-compile/knowledge-door-v4`; `--no-knowledge` turns it off; a
release `--knowledge` names carries no identity and is refused until one is
wired; `nika serve --no-knowledge` is the seat's explicit off). Its
selection is its own, Rust BM25 over the snapshot's graph, and is not the Foundry
producer's selection. Patterns and blocks are taken in relevance order, each
recalled family and then the direct text match in turn, never by row id; each
source's best-covering block is taken before any second. The receipt records,
per kind, `available`, `candidates`, `selected`, `presented` and `excluded` (with a
reason: the byte cap, a missing row or file), and `no_match` when nothing is
recalled. A block is presented with its row's holes, effects, authority,
capabilities, callables, known failure modes and version, within 1 KiB beside
its code. The caps stay finite: 3 · 8 · 4 · 3 · 1 rows, 6 KiB per file and
40 KiB per pack.

## Literal input binding

`literal_inputs::{read, validate}` owns bounded native API value decoding and
declared-input validation beside the `var_inputs` operator binder (owned by
`nika_service_execution::inputs` since C5 · 2026-09-28 and re-exported here at
the same paths).
The reader consumes at most 1 MiB + 1 bytes; JSON grammar/depth/numbers belong
to serde_json, with duplicate map keys rejected at every nesting level. Types
use canonical `parse_type` / `fits`, required values use the runtime refusal,
and provided/default origins are `api-caller` / `file`. No environment lookup,
expression interpolation, source mutation or execution lives in this seam.
The CLI owns stdin selection, conflicts and structured refusal rendering.

`run_protocol` carries the existing pure output/error/pause-envelope, carry and
resume-hint formatters. The carry quotes through the one shared `output::sh_word`;
no second quoting law exists. CLI rendering retains its tests and reuses those
formatters; literal payloads are never copied into the resume command.

## Run monetary review and observations

`run_cost` owns the interactive local unknown-price question and its
descriptor-rooted observation journal together. `nika-providers::admission`
owns the shared route/evidence/review contract; `nika-runtime::RuntimeConfig`
carries the confirmed live account to the existing execution composer. The
host uses the existing event source SHA-256 interface for an ephemeral candidate
witness over exactly the same source, inputs and project-default observation.
No dependency on Session or restoration of a persisted decision is permitted.

`run_budget` carries the normal operator budget preflight beside that review,
and `run_protocol::emit_diagnostic` preserves its existing stream projection.
CLI retains thin compatibility exports and still owns dispatch. Since B11
(2026-09-28) the preflight is priced over the workflow as the run binds it:
`preflight_bound` hands `--model` and the invocation's validated input values
to the runtime's one floor law (`nika_runtime::budget_floor_refusal_bound`), so
a fan over a bound input is priced at the items given, never at its declared
default, and the unbounded warning describes that same effective workflow.
`plan_gate` is the CLI's former cost gate over the frozen plan (the harness
predicate, then the preflight over the work still to run), descended here as
the same monetary adapter. The harness predicate is the runtime's
`seated_on_harness`, the function the run's launch gate asks with the same
plan. `preflight` keeps its signature and prices no bindings.
The project default is read through `nika-vocab`; the journal uses `nika-fs`
`OwnedDir`. Neither move changes default/cap precedence, request/token/time
bounds, route binding, uncertain-charge stop, or subscription separation.
Since 2026-09-28 the journal's writer lease, strict fold (a killed Run's
UNKNOWN, recorded once) and torn-tail append live in `nika_dap::cost_journal`
(descended at the 15k wall); `run_cost` keeps the question, the live account
and its rows (`prepared` · `settled` · settle-on-drop). Since C3 the review
takes the lease and folds (`fold_as`, deriving and appending a killed Run's
UNKNOWN) before any refusal of its channel or the workflow's shape, so a
host that cannot ask still leaves the disposition on record and is refused
with it.

A Run with no unknown-cost route but an exact catalog-declared-free API route
(C2 · 2026-09-28) gets no question, lease or journal row. `review_with_model`
also takes the Run's `--model` (the lane its model-less tasks ride; `review`
keeps its signature and forwards none), refuses
any task the route's observation cannot admit through the shared
`nika_service_execution::run_cost::declared_free_shape` (Check's readiness
mirror consumes the same judgment), then binds a per-Run
`InferenceAdmission::observe_declared_free()` with the run's own jitter seed.
That observer never replaces the Run's `--max-cost-usd` preflight or runtime
budget; the trace's terminal frame carries its receipt, and `finish` only
closes it. A plan that mixes such a route with an unknown-cost one stays on the
unknown-cost review, which refuses it before any question.

Since C4 (2026-09-28), a `model:` rendered at run time is admitted as the route
it renders to. `readiness::unknown_routes` (descended to
`nika_service_execution::run_cost` in C5 and re-exported `pub(super)`) reads the provider predicate
`admission::unknown_cost_route`, which the registry applies to rendered routes.
With no unknown-cost route in the plan, the Run binds `InferenceAdmission::observe_run()`
whenever a static declared-free lane exists, any infer/agent task's own
`model:` is an expression, or it invokes a nested workflow, whose routes no
root plan sees; its children share that one account. Before that, `run_time_models` judges every value its
inputs, defaults or const already decide, exactly as the literal would be judged.
An unsupported free shape or an unknown-cost route is refused before any effect
(exit 3).
- Values decided later: undecidable values are refused at dispatch by the
  observer, before provider bytes and after earlier effects.
- Unknown-cost routes: a dynamic unknown-cost route has no review door; that
  gap is recorded as open, not supported.
- Answered legs: an inline answered leg binds `leg_observer`, the same fresh
  observer a manual `--resume` gets, never unknown-cost authority.
- Bookkeeping: the observer still has no lease or journal, and the budget
  preflight and cap are unchanged.

Since C6 (2026-09-28) the review is one shared path every host drives:
`prepare` runs the evaluator (`RunCostPlan::Unneeded` · `Observer` ·
`Review`), clearing the project (DAP `cost_journal::clear`) before the host's
own `ask` gate speaks, then frames one `ReviewedRun` under the host's
`CostHostEvidence` and its `launch` root. `ReviewedRun::confirm(answer,
source)` re-observes everything it bound before any authority: the source as
the host reads it now, the held project root and `.nika/` (a directory
replaced at the same path refuses), the journal's exact bytes after the
review's own clear, the project configuration, the bound files (read through
the held root: DAP `Cleared::observe_file` over Service `bound_files`) and the
route. Only then is the account confirmed, the Run's `RunJournal` (DAP) bound
to the held `.nika/` descriptor, and the `prepared` row written.
The host's `RunAccount` adapter gives DAP the provider-owned durable
`nika/inference-cost-observation@2` projection for each new prepared or settled
row. The outer journal schema and custody remain unchanged. If the observation
cannot be projected, it refuses before append; no exact-endpoint fallback is
written. The live account keeps its exact route and authority. This changes
new Run observations only: existing rows, their derivation and reconciliation,
and Session history retain their current contracts.
`review_with_model` is that path with the terminal as `ask` and the process's
current directory as `launch`; its refusals and their order are unchanged.
Serve's cost-review door (`--cost-review`) drives the same path with its own
startup-composed evidence. `serve_args` gains `--cost-review` and
`--run-cost-ceiling <USD|none>` (both require `--bind`). The observer decision
and account now come from Service (`observes` · `observer`).
Since 2026-11-11 a host's evidence may carry the operator's standing cost
policy (`CostHostEvidence::with_standing_policy`, nika-providers). `prepare`
then judges a review whose route a rule names under that rule: it leaves a
present ceiling to the review when the rule declares a price, refuses a Run
outside its rule (`PendingCostReview::standing_admission` over the largest
literal `max_tokens` of the Run's infers) before it returns, and makes room
in the cost journal for the Run it frames (`Cleared::make_room`, nika-dap:
4 KiB for each of the Run's two rows and for each request it may send; a
cleared journal that does not leave that room under its read bound is
archived whole first). The framed `ReviewedRun` names its rule (`standing`)
and is admitted with no fresh decision by `confirm_standing(source, now)`:
the Run is counted in the project's standing ledger (nika-dap, refused when
the window is full), then confirmed exactly as `confirm` confirms an approved
review. A host that only asks (Serve's review door) calls
`standing_rule(root, invocation, wf, plan, inputs, evidence, now)`: the same
judgment of the route, the Run's bounds, every ceiling and the rule's window,
made without the project's cost lease, so it never waits on a Run in flight
and prepares, counts and holds nothing. Evidence without a policy, or a route
no rule names, takes none of these paths. `serve_args` gains the repeatable
`--cost-policy <RULE>` (requires `--bind`).
Zero vetoes unknown spend before any question and no review can override
it: `--max-cost-usd 0` refuses in `prepare`, and a project `ceiling:` must
be a positive real (nika-vocab refuses 0, negative and NaN at the project
read, so no review is framed). A positive project ceiling stays an
overridable default; a model-free plan never reads it (pinned in
`run_cost::tests`).

Since B12 (2026-09-28) `prepare` frames the review from Service's typed
`dispatch_bound` over the Run's validated bindings (the operator's value before
the default) instead of `request_bound`. The review confirms its total
(`for_run`), its in-flight bound (`with_concurrency`), its per-task breakdown
(`with_breakdown`) and, only when a task authored `retry.max_attempts` above
one, the retry law (`with_authored_retry`). `ReviewedRun::dispatch_bound()`
exposes the same typed value, the single positive-work value. The review's question
(which the CLI challenge binds) and the Serve witness therefore cover exactly the
reviewed limits. The order is unchanged: clear, then the host's `ask`, then a
shape refusal in its own words (`Cardinality` for a count only the run decides).
One addition comes before `ask`: a zero total returns its own plan,
`RunCostPlan::Zero(observer)`. That is the no-paid-dispatch observer
(`observe_run`: no allowance, no lease kept), which grants no unknown-cost
authority, so an empty fan runs and sends nothing, as B11 left it. The variant,
never a field on the account, tells it from a declared-free `Observer`. It is
decided before any cap judgment, because sending nothing needs none.
`review_with_model` and Serve's unreviewed jobs bind it as they bind an observer.
Serve's version-2 door answers it as no review; version 1 refuses it. Right before the review is
framed, host evidence whose own `unknown_cost_refusal()` refuses every
unknown-cost choice returns `RunCostPlan::HardCapped(words)`. The words are
unchanged; that variant is the one refusal a host may teach its cap's remedy
for. `review_with_model` returns it as its refusal, as before.

`lines::fresh_terminal` is the fresh-input boundary of both local spending doors:
the plain session before its `continue once? ›` prompt, and `ReviewChannel::Terminal`
before each answer (again after `details`). It flushes the question, then switches
stdin to non-canonical `VMIN=0`/`VTIME=0` and discards, without blocking, everything
typed so far: this process's Rust stdin buffer, the terminal queue and an
unterminated line. It restores the saved mode and flushes the queue again (nix
`term`). It is not atomic with typing: queued input is discarded before the prompt,
but keys arriving between the final drain and prompt display may survive. A non-terminal
stdin, a failed mode change or typeahead over 1 MiB fails closed: no answer,
nothing sent. The negotiated Stdio channel keeps its one-response nonce document.

## Native TUI Run review transport

`lane::drive_reviewed_child` keeps one live CLI child, its PID cancellation slot,
normal event story and reply pipe across a fresh Run question. The visible
`--cost-review-stdio` option negotiates `nika/run-cost-challenge@1` /
`nika/run-cost-response@1`; it is never approval. A real controlling terminal and
local invocation scope are observed before this child may ask. Normal JSON,
Serve and ARM retain default refusal. One bounded response followed by EOF must
match the unpredictable challenge exactly; decline, malformed/duplicate input,
expiry or changed source/configuration/route refuses before composition.
`PendingRun::question` is the challenge's first screen; `PendingRun::details`
shows the complete evidence of the same challenge and writes nothing to the
child. The terminal channel prints those details once on `details`.

Providers admission owns the pending review, exact challenge and consuming
confirmation. The host owns configuration reads and the existing observation
journal; neither message nor receipt carries callable authority. The TUI owns
only rendering and the fresh human reply. `RunStory` is a compatibility export
of the pure `nika-display::run_story` projection; no rendering IO moves there.

## Bounded compound unknown-cost Run

For unknown-price API inference, `run_cost::shape` proves an upper bound over
one clean Check DAG: direct text `infer` calls on one literal admitted model,
at most one infer per Check wave, each with explicit `max_tokens: 1..8192`.
The fresh S85 question shows the derived request maximum and the existing
8192-output-token / 120-second per-request bounds. Conditional skips reduce
observed calls; they never increase the reviewed maximum. Provider admission
independently enforces that maximum and one request in flight.

Surrounding steps are exactly `nika:read`, `nika:write`, and `nika:jq`.
File paths are literal relative files confined to the launch project;
output parent directories must already exist and are opened without following
symlinks. Pre-existing read inputs are limited to 1 MiB each and fingerprinted through
descriptor-rooted no-follow opens. Their fingerprint joins source, bound input
values and the reachable project configuration in the pending review and is
re-observed after yes, before composition. Check, tool permits and the existing
runtime filesystem boundary still independently authorize effects.

Unsupported shapes refuse before inference: multiple/overridden/dynamic routes,
same-wave parallel infers, nested workflows, agents, exec, other tools, fan-out,
retry, recovery, schema re-asks, thinking, vision, and external secret bindings.
Read files must already exist; this initial shape does not support workflows
that first generate their read inputs. No-inference, catalog-priced and
subscription lanes retain their existing paths. Observation persistence records
actual partial/uncertain attempts; a bound is never reported as observed usage,
and monetary choice never creates execution permission or a reusable grant.

The shared knowledge implementation lives in `nika-onboard::knowledge`, beside
the authoring facade. `compile::knowledge` remains a compatibility re-export;
CLI flags, host observation, admission and decision-seat adapters stay here.

`compile::observe` keeps the observation's I/O: resolving a stated path under
the project root and refusing a link out of it, the bounded peek, the whole
read of a small JSON file. Its pure half (a CSV header's columns and delimiter,
the records' keys, the short categorical values, the raw kind of every sampled
value) is the compile unit's law, `nika_onboard::compile::observation` (R4 A5),
so the CLI and the Session, which share this observer, share one law. The world
carries the kinds beside the rows (`kinds`, keyed by path: counts only, never a
value). A small JSON file parsed whole within the bound states its keys as
complete evidence, keyless records included, so a request that asserts a field
no record carries is not READY; the kinds still come from the first 200 sampled
values, and nothing here validates every value. An empty array or no records, a
failed whole read, a head over the bound and JSONL remain partial evidence.
That completeness is the one change a row of a whole-parsed JSON file carries;
otherwise a row keeps the bytes it had, so a plan or a verified transform bound
to a recorded row stays bound to it.

`--authoring-reasoning low|high|max` (else `NIKA_AUTHORING_REASONING`, read only
when a seat is named) is the reasoning effort every authoring and decision call
asks; the flag needs `--authoring-model`, `--decision-model` or both (one clap
group). The shared Onboard producer (`compile_config`) judges the word for every
door: the flag outranks the environment and never falls back to it, and any
other word refuses the configuration (exit 3) before any request. It also owns
the per-call caps (`call_bounds`: the operator's, else 8192 tokens and 120 s,
300 s for a harness) and the policy (`AuthoringConfig::policy`), which Serve's
native seat builds from too; the effort never moves a cap. With a level, the
decision seat asks it under the declared authoring cap; without one it keeps its
256-token request. `nika serve --authoring-reasoning` (`NativeAuthoringArgs`,
requires `--authoring-model`) reads the flag, else the environment, once when
the seat is named; an unknown word refuses the seat before the listener binds.
The provider adapter sends a level only on a catalog-qualified route and refuses
a gateway or base-URL override before a byte leaves; the receipt separates the
configured level from the keys read back from the dispatched body.

`compile::sidecar` records the plan an answer round replays. A replay whose outcome
re-anchors the plan to a changed source (its observation or the keys asked again moved, R4 A6)
replaces the record atomically once the compile succeeded, so the next `--answer` binds against
the observation the question showed; a write failure keeps the old record and names the error,
and a verified or pending transform is never re-recorded over another source. A round whose
candidate its judge could not judge (the core's Applied `verify_resume` finding) is recorded
with `resume: true`, and a plain re-run replays it, so the judge is asked again on the same
bytes with no authoring call; once such a round is judged and leaves nothing to record, its
record is removed. An outcome carrying the core's Applied `verify_held` finding (its judge
answered the candidate and did not accept it) is never recorded, and this intent's record is
removed whether this invocation replayed it, resumed it or left it unread, so no later
`--answer` round replays those bytes to that judge. The human text says « plan record removed ·
`<path>` · its judge did not accept the candidate: no later round replays it, the next compile
authors again »; a removal that fails is named (« plan record not removed · `<path>` ·
`<error>` · a later --answer round would replay the candidate its judge did not accept: remove
the file, or compile with --fresh ») and carried in the machine document's
`plan_record_error`. A held outcome is INCOMPLETE: as for any outcome that is not READY,
nothing is written to the destination and the compile exits 2. An answer round with neither
`--authoring-model` nor `--decision-model` replays the record through the core alone: every
record but the reader's own HOT plan keeps its whole request pending, so such a round is
INCOMPLETE with the core's pending-clause finding, never READY on bytes no judge of that round
carried.

Beside the plan record, `.nika/compile/<intent sha256>.declined.json` keeps the verdicts that
rejected candidate bytes of the intent in earlier rounds: each `semantic_verification` attempt
`nika_onboard::compile::round::rejections` lists (declined, rejected and not settled, never a
repeat; an abstention is never kept), the latest per candidate digest, judge, request and
context (`keep_rejections`), with the
same `compile_version`, `engine` and `intent_sha256` guard as the plan record (an absent,
unreadable, foreign-engine or foreign-intent file is not read, and the next rejection rewrites
it). Every compile of the intent carries them, `--fresh` or not
(`CompileRequest::with_declined`), so a round that authors those bytes again for the same
request never asks the same judge on them: its rejection stands with no call, and the human
text says « declined verdicts · `<path>` · its judge rejected these bytes in an earlier round:
it was not asked again (--fresh keeps them) ». A compile that adds a rejection rewrites the
file atomically in the same self-ignoring directory; a write that fails is named (« declined
verdicts not kept · `<path>` · `<error>` · a later round could ask a judge again on bytes it
rejected ») and carried in the machine document's `declined_record_error`.

`compile::next` owns the last lines a person reads, over the outcome the core already decided; it
changes no status, question, candidate or byte written. When an INCOMPLETE creation carries a
clause nobody read (an `unknown · intent` finding) and no `--authoring-model` was given, the next
action is that flag: the command typed, quoted for a shell, with the first model ready here
(`compile::next::reach`). The order is a signed-in agent seat (every default's order), a model
server that lists its models at an address of this machine, a provider whose key is set at its own
endpoint, with its strongest catalogued model, then a model a local server passes on to its own
cloud; the others are named on one line. To know it, the door asks this machine only, everything at
once: each present seat's own sign-in command (3 s at most) and `GET /v1/models` on the loopback
model servers (1 s at most), so the wait is the slowest answer's. The door itself sends nothing off
the machine and reads no key value. A sign-in that did not answer in time, or whose file cannot say
whether the service still serves the account (Gemini CLI), is said not checked, and proposed only
when nothing surer is here; an application whose ACP speaker is missing is said with its install
line; a local provider the operator put at an address that is not loopback is said not asked, and a
server whose models only embed, rank or decide (told by their names) is said to write no text. The
lines also say who pays and what the model is sent, read in the request itself
(`CompileRequest::knowledge`, from `compile::observe`): the sentence and, of each file observed for
it, named one by one (those of a named folder too), the column names (a CSV's first line, whatever
it holds) or the key names, a few short values, the size, the kinds of the values and a digest of
its first 64 KiB. The same line says what can follow: the verdict on the workflow comes after a
trial run on copies of the files, whose texts (64 KiB of each at most) its judge is sent. A single
ASCII word no longer than a skeleton name keeps the `nika compile --list` line; a contradiction or
a change of a workflow in words keeps its own findings; two triggers for one workflow, which a
model's reading leaves open, end on keeping one of them. The machine document carries that next
action, and only then, as an additive field:

| `next_action` | value |
|---|---|
| `kind` | `authoring_model`, the one kind |
| `message` | the sentences the screen shows |
| `authoring_model` | the model named (`<provider>/<model>` or `<seat>/default`), null when none is ready here |
| `command` | the complete command to paste, null when none is ready here |

The human text of a question shows the answer it takes by example. The `model` question proposes
the `--authoring-model` of the command (a seat's own `<seat>/default` as the default model of the
provider it serves), or with none the default model of the first provider ready here that a run can
use; it says where the task data goes (`nika_display::journey_words`, the words `nika check`
prints), then its list price. « Stays on this machine » is said only of a local provider at its own
address with a model its name does not place in that provider's cloud: an endpoint the operator put
in a provider's place is named with its address, and a server on this machine may send the data on,
so where it goes is said unknown. With no key set, a run goes through the signed-in seat that
serves the provider, so that seat is named, its terms unknown, never the terms of the API: before
the answer and after `wrote` alike.

An authoring that made a call ends with the calls that left (`backend.authority.invocations.sent`;
a seat whose program did not start was sent nothing), their tokens and list price from
`provenance.authoring`: unpriced on a seat, on an endpoint the operator put in the provider's
place, and when a call reported no usage. When the last call got no answer, the last line is one
thing to do: the missing ACP speaker's install line, the sign-in, the key variable to set, a model
the provider serves (HTTP 404), the payment its account asks for (HTTP 402, a spent quota), or the
same command again. After `wrote`, the same data words, unless this machine keeps the data, then
`nika check` before `nika run` when the preview's journey says data can leave
(`nika_display::journey_leaves`). The rounds of an authoring conversation stay in
`provenance.decision.native`; the screen shows only the last refusal of one that failed, each
message whole.

A compile that would call a model refuses a destination that exists, without `--force`, before the
first request (`destination exists; pass --force to overwrite`, exit 3): the write would refuse it
after the calls were paid for. A command the screen teaches then writes a free name
(`out-2.nika`). A compile that calls no model still answers and leaves that destination in place.

`compile::typesafe` is a re-export of the size-cap member `nika-cli-host-typesafe` since
2026-10-11 (see its crate spec and the ADR-110 amendment): every path below stays.
`compile::typesafe::session` owns the operator-selected typed decision adapter
and its observation journal beside the one TypeSafe transport. Session supplies
an explicit admission verdict and persists the observations; conversation text
is never such a verdict. Each finite compiler need makes one attempt, with no
implicit call-count cap or transport retry. The observation's `role` states what
the seat decides: clause reading, feasible-plan ranking and semantic verification
(the whole request, then each part alone, the task a missing part points to, extra
operations and the questions over a trial run), NONE allowed, never Foundry or knowledge
selection, never authority. Each attempt records the question id and its offered keys
(`task-<id>`, `part-<k>`), never the question's state, so a trial run's texts sent to the
seat are not journaled here. Each attempt that left also records `elapsed_ms`, the time
its transport took as measured here (the System One partition reads no clock). The one
`TypesafeSeat` a Session keeps also keeps what its batches learned of the service's capacity
(`system_one::Capacity`): a later batch starts under it, its requests split before they leave
and naming that bound (`split_below`), so a qualification refused for capacity in one compile
is not refused again at that size in the next. Nothing of it persists beyond the process.
`SessionSeat::finish` consumes the scope; Drop performs the same conservative closure on
errors or cancellation.
The @2 observation records `scope_ended`; only fully answered or unsent attempts
close as Closed. A send with no observed result stays Uncertain. Cost remains
unknown after either state, never assigned to the author's account or priced0.
An unavailable journal refuses before transport. Old @1 observations are retained
unchanged. Pure status wording is projected by `nika-display::model_scope`.
The Session public selection path remains a compatibility re-export; the former
implicit-cap constant `MAX_DECISION_CALLS` no longer describes this behavior and
is removed. Explicit CLI Compile and workflow limits are unchanged.

## Doctor local protocol evidence

`doctor --ping` keeps TCP reachability separate from a compatible model list. The
opt-in probe makes one GET to each effective local-protocol base plus `/models`,
with a one-second request timeout, 256-KiB response bound, no redirects or retries,
no credentials, inference or download. URL userinfo, query
and fragment are removed. Responses use the provider-owned strict listing decoder.
An empty compatible list, incompatible protocol and failed observation are distinct
from advertised models. JSON exposes `local_model_probes` and `inference_tested:false`;
human rows state that inference was not tested. No opt-in leaves observations absent.
The existing `Probe` and render function signatures remain compatible.

A harness seat row reads its login check from the harness probe (`AdapterProbeRow::login`):
a check that did not answer within its deadline, or that failed from an environment naming no
account (`USER is not set and the system names no account for this process`), is
`sign-in unknown` in the harness's words, an `unknown` row (glyph `?`, counted in
`summary.unknown`, the exit code unchanged) that teaches no sign-in, never `not signed in`. A
check that answers stays as it was: signed in is `ok`, signed out a warning that teaches the
sign-in.

## Doctor key checks

`doctor --ping` also asks each provider whether it accepts its key (#2568). Every
present cloud key gets one `nika_providers::check_key`: one free GET of a listing that
authenticates the key, at the provider's own address, with no model, redirect or retry.
Where an operator's `NIKA_<ID>_BASE_URL` sets another address, nothing is sent: a server
that accepts anything would prove nothing. The checks run together, each within five
seconds. The provider's answer outranks what the key looks like, and the row names the
variable that supplied it:

| Row | Level | When |
|---|---|---|
| `configured (key accepted)` | ok | HTTP 200 |
| `key refused (<status>)` | warn | 401, 403, or Gemini's 400 `API_KEY_INVALID`; the fix exports the same variable |
| `configured (key present · not checked: <why>)` | unknown | an operator's address (named in the row), a key whose value ends with or holds a line break or a space, a 401 or 403 that says the key lacks a scope or a permission for the listing, no answer in time, another status, or a provider without a free request that judges a key |

So `--ping` moves a refused key from `summary.ok` to `summary.warn`, and a key nothing
judged from `summary.ok` to `summary.unknown`. `summary.fail` does not count either: the
exit code is the one of the offline doctor. The key, its length and the provider's words
about it are printed nowhere. JSON adds `key_checks` (`provider`, `key_from`, `endpoint`
as the scheme, host and port a call uses, `result` as `accepted`, `refused` or
`not_checked`, `http_status` of a refusal, `reason` of a key not checked), only with
`--ping`; the census, the cascade and the adoption state keep reading presence. Without
`--ping` no request is sent, and the first present key's row names the command. Every
sentence that offers `--ping` says both of its jobs, the local servers and the keys.

## Doctor seat offers

`doctor --seats [SEAT]` (#2018) reads what each detected, signed-in harness seat offers
now. Detected means in its pin; signed in means `AdapterProbeRow::authenticated` is
`Some(true)`, so a sign-in check that did not answer is not read. The read goes through
`nika_harness::session_offer` with `OfferProfile::Agent`, no model and the bound of
`reading_deadline()` (30 seconds unless `NIKA_HARNESS_PROBE_SECS` sets another), which is
the same door `nika serve` answers `/v1/access-offers` with. Seats are read
concurrently on one current-thread runtime and their rows keep the registry's order. Each
session ends before any prompt: no turn is spent, but the application may keep the empty
session in its own history. Plain `doctor` opens no session, and clap refuses `--seats`
beside `--ping` or `--verbose`.

The rows list the adapter, the models with the current one marked (`current <id>` when the
bounded list does not hold it), and the efforts and service tiers of that model. Both
readings hold adapter text to the bounds `nika serve` uses. A model, effort or option id
and the adapter's name are tokens (`nika_harness::offer::token`: printable ASCII, at most
160 bytes); a listed value that is not one is dropped and counted in `+N more`, any other
is left out. The adapter's release passes `nika_types::access::shown_release` (printable
ASCII, at most 40 characters), and a reason passes `nika_harness::offer::public_reason`
(no path, one line, at most 240 bytes), then each control character (C0, DEL, C1) and
each format character `nika_display::render::is_format_char` names becomes U+FFFD, in
the rows and in the JSON alike. A seat whose session gives no offer is a row with its
engine code and reason, never an invented list.

`--json` emits `nika/seat-offers@1`: `{"schema":…,"seats":[…]}`, one object per seat
holding either the lists or `error: {code, reason}` (`NIKA-1803` unavailable, `NIKA-1804`
session failed, `NIKA-1805` refused). Exit rule: a refusal exits 3, and so does a named
seat whose session fails; without a name, failed seats are warning rows and the command
exits 0. A refusal is an unknown seat (`NIKA-1802`), a named seat that is not ready, a
registry that does not load, or a build without the `access-harness` feature
(`NIKA-1803`, `doctor::seats_unavailable`). It opens no session and prints its reason in
words on stderr, or with `--json` one object on stdout:
`{"schema":"nika/seat-offers@1","error":{"code":…,"reason":…}}`. An offer authorizes
nothing: a run still selects, reads back and refuses on its own session.

The direct-API authoring backend records `cost_basis: unpriced; billing_unverified`. Its usage completeness and requested/observed model evidence are separate observations; this door does not calculate a catalog valuation or certify billing. Harness-provided descriptors retain their own basis.

`redact_authoring_error` re-exports the provider-owned authoring error projection. It preserves local AdmissionDenied with an engine-authored remedy and removes provider text from all other failures. Serve consumes this shared host boundary; the compiler keeps its typed refusal distinction.

Direct API authoring endpoint metadata comes from the exact seated registry: `host` strips user info, path, query and fragment; `base_url_overridden` compares the effective URL with its profile seed when available. `endpoint_basis: operator_configuration` distinguishes this configuration from an authenticated remote identity or an observed model. Session host diagnostics use the same redaction.

`probe::operator_account()` reads the process account from the OS: its uid,
and its login name when the account database names one. It never reads a
flag or the environment. This is the principal `nika trace cost reconcile`
records: attributable, not authenticated, through the existing `nix` user
feature.

## Passive views and the repair prepass

The welcome and choice views render through `nika_display::front_door`; the host
still collects facts, resolves the context envelope, redacts endpoints and selects
next actions. Doctor keeps diagnosis, row visibility, link preparation, receipt
projection and exit codes here; `Finding` and `Level` remain compatibility
re-exports of the passive human/JSON view types.

`fix_ladder` calls the four pure prepass helpers in `nika_migrate` and re-exports
the repair records and renderers from `nika_display::repair_render`. Applying,
judging and rolling back repair rounds remain host responsibilities.
