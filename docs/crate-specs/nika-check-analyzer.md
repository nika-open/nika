# Crate spec — `nika-check-analyzer`

| | |
|---|---|
| Status | **MEMBER** (size-cap split of the admitted `nika-check` unit · ADR-115 · D-2026-07-09-N1 · 2026-08-18) |
| Layer | L0 — pure, sync, zero I/O, zero async (the ladder and every verdict of policy stay in `nika-check`) |
| Design | the analysis substrate: Core conformance over a parsed `RawWorkflow` · the derived DAG edges · topological waves · the jq compile-check · the JSON Schema meta-check |
| IMPL | 5688 LOC src · max file 1169 · 142 unit tests (2026-08-18 live · `scripts/crate-metrics.sh nika-check-analyzer`) |
| LOC budget | ≤15k crate · ≤1500/file · ≤100/fn (Diamond caps) |
| Crate version | tracks workspace |
| License | `Apache-2.0` |
| Edition | 2024 |
| Publish | `false` — internal member of the `nika-check` unit |
| NIKA codes | none minted here — the analyzer speaks `SchemaError` in the spec's own voice (`NIKA-DAG-*` · `NIKA-VAR-*` · `NIKA-TYPE-*`); four descended judgments stamp the code their law already had (`NIKA-PARSE-028` · `NIKA-INFER-006` · `NIKA-SEC-001` · `NIKA-SEC-008` · `NIKA-SEC-016`) |

## 1. Purpose

`nika-check` grew to **14,995 prod LOC against the 15,000 cap** — five
lines from a push that blocks. This member carries the plane every other
module reads and which reads none of them back:

- `analyze` → `AnalyzedWorkflow` · the Core conformance pass, collecting
  (never fail-fast) so an author sees the whole diagnosis in one go
- `edges` · the derived DAG edges every surface projects · `dag` · the
  topological waves
- `scan` · `builtin_shape` · `types_contract` · `schema_paths`
- `jq_lint` · the jaq compile-check (the SAME jaq the runtime builtin
  compiles with — no check↔runtime drift)
- `schema_lint` · the jsonschema meta-check (`validator_for`, the SAME
  one the runtime compiles a `schema:` with)
- `run_decl` · `exec_floor` · `retry_safety` · `data_sink` · four judgments of one
  task or one declaration that read nothing of the ladder. They descended verbatim
  on 2026-12-22, when `nika-check` passed its 25k wall; `nika-check` re-exports each
  finding type at its historical path and keeps the tests that read a report
- `model_scope` · explicit infer/agent model pins and child invocation sites
  that an envelope override does not replace; declaration facts only, with
  no model resolution, billing judgment or child loading
- `rendered` · the pre-effect model resolver (`resolve_model_expr`,
  `resolved_infer_models`): a `model:` value as known before any effect,
  from the operator's bindings, a declared default, a const or a `with:`
  alias. It descended verbatim from `nika-runtime`'s `admit.rs` (B9 ·
  2026-09-28) to sit beside `static_literal_of` and `bare_static_ref`, which
  it builds on, and to give the runtime's 15k wall room for the launch gates
  that share it. `nika-runtime` re-exports `resolve_model_expr` at its
  historical path. `rendered_models` applies the same resolver to the whole
  workflow: every envelope or task `model:` expression a binding, a default,
  a const or an alias decides becomes that literal, so the launch gates judge
  the seats the run will use with the checker's own laws; a `model:` only
  the run decides stays an expression. `rendered_collections` (B11) seats
  the invocation's bindings the same way for fan-out: a `for_each` over a
  bare `${{ inputs.<name> }}` the invocation binds iterates the bound value,
  as the run's own binding does, so the cost floor counts the operator's
  items (an array's length; anything else an unknown count, never the
  declared default's). Pure, like the rest of this plane: it resolves
  values, and it never rules on spend or authority
- `builtin_floor` · the catalog's static reads the runtime's budget gates
  price with (`priced_builtin_floor`, `unpriced_cloud_seat`): what a
  workflow's priced `invoke:` tasks must spend on their cheapest path, and
  whether a seat is a third-party cloud route the catalog does not price.
  `floor_calls` is that floor's per-task multiplier (none behind a `when:`
  gate or over an expression `for_each`, a literal fan-out's length, else
  one), read by the renderers that name the media floor beside an estimate.
- `media_quote` · one judgment of a paid media call on its arguments
  (`media_quote`, and `media_call_provider`, `media_call_template`,
  `media_cap_refusal`, `media_spend_unpriced` over it, C-D3): which provider
  and model it bills (explicit, or inferred from `model:` and the provider's
  default as the builtin resolves them; a templated provider, or a templated
  model whose price depends on it, stays the run's to judge and is named as
  such), whether the catalog prices it, and the least it costs (xAI's
  per-image price × `n:`, or the dated media table's per-image price at its
  size class and quality × `n:`, or per-character rate × its text; METERED
  when only its usage or a run-rendered text sets the bill; a templated
  `quality:`, `size:` or `n:` floors at the least it can render to). The
  verdict a cap owes a rendered call (`media_cap_hold`: the floor an
  admitted call holds while it runs, or a `MediaCapRefusal`: unpriced, a
  floor above what is left, a metered call when nothing is left, or a
  metered call once an earlier paid call billed without a figure) and why a
  returned call's absent spend is unpriced read the same judgment, on the
  arguments as rendered (a `${{` in them is text, never a template), so the
  launch floor, the check rows, the runtime's dispatch guard and the
  `agent:` loop never disagree. `media_cap_remedy` names, from the dated
  table itself, every model a capped run can call instead.
  Descended verbatim from `nika-runtime`'s `admit.rs` (B9 phase C ·
  2026-09-28) so the runtime's 15k wall has room for the dispatch guard that
  shares them; the runtime keeps every refusal and its wording
- `task_scope` · the `--task` ancestor-cone cut (`scope_to_task`): a pure
  graph walk over `edges::producer_ids` that keeps the target and its
  ancestors in document order, drops `outputs:`, ends on a cycle with each
  task once, and refuses an unknown id with the declared set. Descended
  verbatim from `nika-runtime`'s `admit.rs` (B11 · 2026-09-28) so the
  runtime's 15k wall has room for the cleanup lane's money law;
  `nika-runtime` re-exports it at its historical path, and the run verb and
  the Service keep the gate and the re-check around it
- `hint_catalog` · the teaching text of every hint identity `nika check`
  prints in `[brackets]` (`hint_help`), which `nika explain` answers with.
  Descended verbatim from `nika-check`'s `hints/catalog.rs` at its 25k wall
  (ADR-154 · 2026-12-05) to give room to the remote MCP judgments;
  `nika-check` re-exports `hint_help` at its historical path and keeps the
  test that reads its hint modules' sources, which live there
- `authored_schema` · the authored `schema:` verification (a `required` key
  missing from `properties`, a `type` name the runtime cannot compile, an
  empty `enum`), and `schema_typing` · the dataflow typing of each deep
  `tasks.<id>.output.<path>` reference against the producer's declared
  shape. Descended verbatim from `nika-check`'s `schema_lint.rs` (renamed
  `authored_schema`, beside this crate's own `schema_lint`) and
  `schema_typing.rs` at its 25k wall (ADR-154 · 2026-12-05) to give room to
  the check of a connection-bound remote MCP server; `nika-check` re-exports
  their findings at their historical paths
- `sink_url` · the URL a sink law classifies at check (`resolve_static`:
  the literal, and every island over `const.*` or an input's declared
  string default; `url_path`: the path the WHATWG parser reads in it).
  A classification read, never a boundary verdict (`static_args` resolves
  `const.*` alone for that). Carved out of `nika-check`'s `data_sink.rs`
  at its 25k wall (ADR-154 · 2026-12-07); the data-as-code law, its
  classes, its door and its refusal (`NIKA-SEC-008`) stay in `nika-check`
- `journey_types` · the data journey's endpoint records (`EndpointLocus`,
  `ModelEndpoint`), moved verbatim out of `nika-check`'s `data_journey.rs` at
  its 25k wall (ADR-154 · 2026-12-12), a pure move with their docs and serde
  attributes, to give room to the seat a journey names; and `journey_seat` ·
  the seat a file declares and the tasks it serves (`Seated`, `JourneySeat`,
  `SeatTerms`), with the seat's own terms read from its row. `nika-check`
  re-exports both at their historical paths and keeps the journey's
  projection and its classification. A local provider's model whose name marks
  that provider's own cloud (`ollama/<name>:cloud`, `ollama/<name>-cloud`) has
  the locus `unknown`, never `local`: the call goes to this machine's server,
  which sends it on
- `matching` · maximum bipartite matching and its König witness
  (`hopcroft_karp`, `koenig_witness`): index arithmetic over adjacency
  lists, with nothing of a workflow in it. Moved out of `nika-check`'s
  `analysis.rs` at its 25k wall (ADR-154 · 2026-12-13) with the same bodies,
  their docs and their two unit tests, the two entry points made `pub`;
  `nika-check` keeps the
  closure, the task cap that bounds both functions, and the width,
  pinch-point and blast-radius read over them
- `jq_as_map_advice` and `jq_status_word_advice` · what the hints `jq-as-map` and
  `jq-status-word` say of one action and of one task, over the token reader they share
  (`jq_read`: a jq program read once, left to right, as jaq's lexer delimits it). Descended
  verbatim from `nika-check`'s `hints/{jq_as_map,jq_status_word,jq_read}.rs` at its 25k wall
  (ADR-154 · 2026-12-22) to give room to the fixes that follow; `nika-check` keeps the two hint
  identities and the order it prints them in. `status_gate::STATUS_VOCAB`, the four statuses a
  `when:` and a record speak, came with them: `nika-check` re-exports it at its historical path

The boundary was measured, not themed · **33** edges pointed into this
plane from the rest of `nika-check` when it was carved, and **0** point back
out; the matching move adds the call from `analysis.rs`.

## 2. Surface law

`nika-check` re-exports this member at its historical path —
`pub use nika_check_analyzer as analyzer;`. Every call site inside and
outside keeps writing `nika_check::analyzer::…` and `crate::analyzer::…`
unchanged: the boundary moved, the surface did not. Downstream callers
never name this crate; its `public-api.txt` is the split's receipt.

## 3. Discipline

- **No verdict of policy here.** Permits fit, capability escape,
  secret-leak IFC, consent, the authored `lift:` doors, the trifecta and the
  `RunCertificate` stay in `nika-check`. This member derives the SHAPE a
  workflow has; it never rules on the authority it takes.
- The one authority-adjacent read is `jq_lint`'s
  `nika_cap::is_withheld_jq_native` — the withheld-native list (`env`,
  refused since 2026-08-15). That is a compile-check over the jq
  program, not a permits decision.
- L0 forever · pure and sync. Any I/O, async or clock here is an
  upward-dep violation (`check-layering.sh`); `jsonschema` is pinned
  `default-features = false` precisely so its retrievers compile out.
- Tests that exercise the ladder end-to-end (`crate::check` ·
  `check_composed`) belong in `nika-check` and reach this plane through
  the re-exported path.

## Numeric conversion cardinality

The static checker loads the runtime's std shadows, `nika_cap::JQ_STD_SHADOWS` (nika-cap spec
§3.4), checking syntax without executing data. Its tests compile every program of the shared
probe set `nika_cap::JQ_STD_SHADOW_PROBES` and load every shadow it names.

`tonumber` preserves a finite numeric input or parses one finite numeric value from a text
input. Empty or whitespace-only text, several JSON values in one text, non-numeric values, NaN
and the infinities (an overflowing text such as `1e400` included) fail with a named error; an
enclosing aggregate cannot silently omit or double-count that operand, and no predicate,
comparison or sort reads a non-finite one. An explicitly authored `try` or `?` still controls
error handling. `fromjson` retains its stream semantics and still reads non-finite values.
This correction does not promise arbitrary decimal arithmetic or a field name in the generic
error; typed numeric laws remain responsible for those contracts.
