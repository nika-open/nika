# nika-check — the static judgment crate

**Layer** L0 (pure · sync · zero I/O · zero async) · **split** from
`nika-schema` 2026-07-21 at the 15k crate-size wall (the
nika-graph/nika-dap precedents) · **publish** planned with the workspace
train.

## What it is

The static judgment over a parsed workflow, in ONE crate an embedder can
depend on without pulling the CLI:

- **`analyzer/`** — the Core conformance pass (`analyze(&RawWorkflow) ->
  Result<AnalyzedWorkflow, Vec<SchemaError>>`, collect-never-fail-fast)
  and the ONE edge computation every surface projects (`analyzer::edges`
  · `G_p` = `E_d` ∪ `E_c` + the recovery reads + the topological waves).
- **the `check` ladder** (`check(&RawWorkflow) -> CheckReport`,
  `check_composed` with an injected reader) — the audit-before-it-runs:
  cost ceiling · the IFC secret-leak/egress passes · capability-escape
  fit against the declared `permits:` · hard `policy:` · the NEP-0002
  trifecta · gate reachability · schema typing/lint · unknown/missing
  tool args · hints · the composition lane · the `RunCertificate`
  (ADR-092) · `infer_permits` synthesis. Because the language is
  statically analyzable BY CONSTRUCTION (acyclic DAG · bounded
  `for_each` · non-Turing CEL · declared effects), this answers « what
  will this workflow do, cost, and touch? » with **zero API calls and
  zero tokens spent** (spec `07-conformance.md` §`nika check`).
- **the project files lane** (`check_project`) — the root workflow's
  `{ file }` fields compose under its folder through an injected byte reader
  (spec 02 §Project files), and the composed workflow is the one every lane
  judges. Each child the composition walk loads composes from its own folder;
  its files meet the ordinary check one at a time, and a finding a file
  brings is reported with the child, task, field and path
  (`CheckReport::project_files`). A child's own read boundary stays its own
  check's. A run does not carry project files yet and refuses a workflow
  whose root or any child names one, so `ComposedCall::project_file` names
  the first one a call's closure names, with the path down to it: the RUN
  READY layer of the host blocks on it. A plain `check()` reads no files.
- **composed calls** (spec 14 · NIK-273) — `check_composed` and
  `check_project` resolve every direct `invoke: workflow:` call through the
  composition walk (one parse per file, its file cap) and list it in
  `CheckReport::composed_calls` (`ComposedCall`): whether the closure brings
  untrusted content in (`ingress`, the table's born sources: `exec:` · an
  invoked `nika:fetch` · an `mcp:*` tool · an `agent:` whose whitelist admits
  ingress), and where three kinds of content entering it go (`CallFlow`, by
  the same content-flow pass run over the child): what it brings in (`born`),
  the call's arguments (`args`), and a file a tainted writer left before the
  call (`files`, read by an `exec:` or a builtin read of the closure, whatever
  the path). Each may reach the
  call's output, an egress task of the closure, or a file. The trifecta lane
  judges the call as the tasks it stands for: a source when born content
  reaches its output or a file, a sink when content reaches an egress task.
  A parent refuses `NIKA-SEC-009` exactly as the inline form would, unless a
  blocking gate of its own dominates the path; a gate inside the child is not
  credited to the caller. A refusal names the child task behind the call. A
  closure the walk cannot resolve (unreadable · unparseable · a graph that
  does not analyze · registry or templated target · a cycle · past the cap)
  sets every fact (fail-closed). `grants` lists the caller's entries the
  closure uses or may use: the needs its inference lists, and in a category
  a workflow reaches opaquely (an `exec:` · a dynamic program, host or path ·
  an agent whitelist · a harness-servable agent) the entries its own declared
  block, met with every block above it, keeps; `nika-dap`'s
  `NIKA-DRIFT-001` never names a held grant dead. The runtime trust gate
  re-derives the trifecta over the same calls, and counts a call its report
  does not list as unresolved. `effect` names the first egress-capable task
  a run of the closure reaches, whatever content reaches it, on a route
  that crosses no confirm gate of the closure (that nearest gate owns it ·
  an unresolved closure sets it): the consent lane (`NIKA-SEC-014`) judges
  such a call as that task, so a confirm gate in front of it must close
  every route on a refusal, as in front of the inline task. When every such
  route crosses a closure gate the check cannot decide from the caller (a
  `when:` on an input the caller may bind to its answer),
  `effect_conditional` is set and a refusal reaching the call is the
  advisory hint, never the blocking row. A plain `check()` resolves no call: its
  trifecta and consent lanes, like its composition and cost lanes, judge the
  caller's own tasks only.
- **the order law** (`order::scan_order`, `NIKA-SEC-015`, unconditional) —
  a shell may not sit downstream of a net-effecting task over the derived
  graph (every `with:` and `after:` edge, the unwind attachment included);
  the refusal names the route. Net-effecting: `nika:fetch`, `nika:notify`
  over a webhook (no `channel:`, the literal `webhook`, or a `channel:` that
  is not a literal, a string that holds `${{ }}` anywhere or a value that is
  not a string, which the run may resolve to the webhook: fail-closed),
  an invoked `mcp:` tool (fail-closed), an `agent:` whose
  whitelist admits one of those builtins or may admit an `mcp:` tool
  (`trifecta::agent_reaches_net`). A shell is an `exec:` task; an agent is
  never one here (whether a harness seat that runs commands is a shell is
  owed a ruling). Under `check_composed` and `check_project` a child call
  stands for its closure through three `ComposedCall` fields, each naming
  the child task behind it: `net` (the first net-effecting task below the
  call, which makes the call a source), `shell` (the first `exec:` below it,
  which makes the call a shell) and `shell_after_net` (the closure's own
  first violation, which refuses the call by itself, both ends of the
  route). A child the walk cannot resolve sets all three (fail-closed), the
  list spec 10 writes: a static target defect (templated, registry,
  absolute, not a `*.nika` program), a file that cannot be read or parsed, a
  task graph that does not analyze (a self `after:` included), a call-graph
  cycle, or a file past the walk's cap. Its refusal says the call MAY run a
  shell or may have reached the network, never that it does. Each fact
  prefers what the check knows: a closure's own exec or net task, or its own
  violation, is named before a grandchild the walk could not resolve. A
  plain `check()` judges a call by its own bytes: neither end.
- **the agent whitelist** (`nika_cap::ToolWhitelist`) — every reading of an
  `agent:`'s `tools:` uses the matcher `nika-verb-agent` admits each call
  through at run (spec 02: `*` anywhere in a name, stopping at `/` and `:`;
  `**` across them; the last matching rule deciding; `!` negating): the
  order law's source, the trifecta's agent legs (an `agent:` whose own list
  admits ingress, a private read and egress is its own source and its own
  sink, `trifecta::agent_holds_three_legs`), the content-taint pass's agent
  ingress (`nika_cap::whitelist_admits_ingress`, which `nika-runtime-laws`'
  integrity label reads too), an agent's MCP roles and the paid-media reach
  of the cost lane. The `mcp:` tools no list enumerates are read with
  `ToolWhitelist::may_admit_prefixed`, fail-closed. `permits.tools` grants
  keep their own matcher, `nika_cap::glob_matches`.
- **MCP tool roles** (`mcp_roles`) — an MCP tool's effects are server-side,
  outside `permits.fs` and `permits.net`, so the trifecta lane armed only
  its ingress leg from an `mcp:` call. The composed check reads the role the
  operator declared for each approved tool from `.nika/mcp_pins.json`
  (through the injected reader) into `CheckReport::mcp_tool_roles`, and
  `trifecta::scan_trifecta_declared` arms leg ① from a `private-read` tool
  and leg ③ from an `egress` tool: an `invoke:` target, a tool an `agent:`
  whitelist admits (the runtime's matcher), or, for a workflow call, the tool grants
  its closure holds. A tool with no `roles` key is UNKNOWN: it arms nothing
  more than before, and the `mcp-roles` hint names it, so the verdict says
  what it did not judge. A `roles` value this engine cannot read counts as
  both roles (fail-closed). The runtime trust gate re-derives the lane with
  the roles the report carries. A plain `check()` reads no lockfile and
  carries no role.
- **MCP catalog bindings** (`remote_mcp`, `connections::mcp`, `mcp_catalog`)
  — a registry entry's `catalog` binds its server to the catalog entry whose
  price its calls read (ADR-159). A remote entry whose `url` the URL rules
  admit has its binding judged next, by the rule the run applies
  (`nika_vocab::project::mcp_catalog_refusal`): an entry the engine's catalog
  does not hold, or one whose remote URLs do not include the `url` in normal
  form, is `NIKA-MCP-007` in the connection lane, carried on
  `McpReach::catalog_refusal` and marked in JOURNEY. A stdio entry bound to
  an id the catalog does not hold gets the advisory `mcp-catalog` hint. A
  `catalog` that is neither a string nor `null` makes the run refuse the
  registry whole, so the check reads no entry of it as remote.
- **the file channel** (`file_channel`, inside the content-taint pass) —
  under a declared `fs.read`, a task that reads a file a tainted write
  left carries that content on: an `exec:` whatever the file, once an
  earlier writer ran (the pass's sweep order); a builtin read (nika-cap's
  read slots: `nika:read`, `nika:grep` and its default root, `nika:glob`,
  `nika:edit`, a `decide` bundle, `image_fx`/`image_compose`/`chart`/
  `image_generate` inputs, a `fetch` multipart part) when its path may be one
  the write reached, whatever the order when the write's path is literal (a file
  outlives the run order: a read beside the writer or before it reads it
  in this run or the next; the pass sweeps until the writers settle). A
  write the check cannot locate (a templated path, a subprocess, a server,
  a child closure) meets only later reads, as an `exec:` reader does. A
  call whose closure reads files meets an earlier tainted write of its
  caller, as an `exec:` does. Paths compare lexically (folded,
  ASCII case-blind, a segment past ASCII may be any segment, `/private/tmp`
  `/var` `/etc` are their firmlinks); a template, a subprocess, a server or
  a child closure may reach any path. Only `/` sits at a known place: a
  path from the workspace, the home directory or above the workspace names
  a rooted file the rooted path ends with (holds anywhere, for a
  directory), and a rooted directory may hold any of them.
- **text-answer gates** (`trifecta::scan_trifecta_declared`, judged by
  `nika_cap::trifecta_verdict`) — only a `mode: confirm` gate counts by its
  position alone. A blocking `nika:prompt` in `mode: choice` or `mode:
  input` (or a `mode:` that names no literal mode) answers with text, not a
  yes, so it is credited only before an egress task whose own `when:` tests
  its answer (`TrifectaSubject::answer_tested_by`, read by
  `analyzer::gates::answer_tested_by`): the guard reads an exact `with:`
  binding of `tasks.<gate>.output`, and some listed choice, substituted as
  the answer, does not prove it true (for an input or a templated list, the
  read counts unless the guard is proven true with nothing substituted or
  only compares the binding itself to `null`); or it reads a binding of the
  output (or a field of it) of a `nika:jq` stage, under the same two
  exclusions (`analyzer::gates::answer_derivations`: no `on_error:`, no
  `for_each:`, `args.input` reads a `with:` key bound to the answer or to
  such a stage, and the literal `expression` starts a `.` path, the field
  that carries it when the input is an object, read as text). A literal
  input gate is also credited before a builtin `nika:` tool call that sends
  only the typed answer (`analyzer::gates::answer_sent_by`: every `with:`
  value is the answer, a field of it, or `const.*`/`secrets.*` only, and the
  `args:` and the `when:` read nothing else; never an `exec:`, an `mcp:`
  tool, a child `workflow:`, an `infer:`, an `agent:` or a `for_each:`,
  whose payload can carry content no template shows). None of these
  readings credits a choice or an input gate with an `on_error:` or a
  `for_each:` (`analyzer::gates::answer_stands_alone`, the conditions
  `human_confirm` puts on a confirm): a recovered value or a list of answers
  is not a person's answer, and the refusal names that cause; a confirm
  gate with either is not credited by its position either. An egress
  task that only waits on the gate is refused as for
  no gate, and the refusal names the gate, the task and the two repairs
  (test the answer, or `mode: confirm`). A confirm keeps the dominance
  credit: `NIKA-SEC-014` judges its « no ». It does NOT judge what the jq
  program computes from the answer it reads (a read of the derived binding
  is the test), nor a path read after the program rebinds `.`, nor a test
  made through any other stage (`infer:`, `agent:`, `exec:`, another tool):
  over-approximated, refused.
- **branch steering** (`trifecta/steering.rs`, the advisory side of the
  trifecta lane) — the hint `branch-steering`, never a finding. With the
  three legs armed (`nika_cap::TrifectaVerdict::armed`, read off the verdict
  the trifecta lane already reached), a task whose `when:` reads, through a
  `with:` key, the content of a task the content-taint pass marks, and that
  is an egress task or has one downstream over any derived edge, carries one
  hint: `NIKA-SEC-009` follows content into arguments, and a guard decides
  whether the task runs without entering one. Not steered: the answer of a
  blocking human gate; a guard a confirm gate's refusal proves false
  (`human_confirm` and `affirmed_by`: `with.go == true && …`), where the
  content can only cancel what a person approved; a read of `status` or
  timings, or of what the engine writes in an `error` (its `code`,
  `transient`, `details.status_code`, `details.failure`,
  `details.challenge`, `details.access`, whether there is one), while its
  `message` and the rest of its `details` can quote the server and are
  judged as content. The hint fires whether or not a gate sits upstream,
  and names a confirm gate scheduled before the task the guard reads, with
  the binding that makes its approval provable. A sink `NIKA-SEC-009`
  refuses keeps no twin hint. It does NOT judge: a guard that reads only
  `inputs.*` (a root check does not know its caller, and a call's arguments
  are not followed into the child's guards); a guard inside a child
  workflow; a `for_each:` collection, an `after:` predicate or a status
  read; whether the downstream task's run depends on the steered one
  (reachability only); a refusal that closes the guard through a skipped
  producer (`with.x != null` under a gated `x` is still named, an
  over-approximation). `is_clean` and the paid-run kinds ignore it.
- **a record's status against a display word** (judged by `nika_check_analyzer::jq_status_word_advice`) —
  the hint `jq-status-word`, never a finding. `nika:inspect` with
  `view: records` reports each status in the closed vocabulary (`success`,
  `failure`, `skipped`, `cancelled`) while the storyboard says `failed`, so
  `select(.status == "failed")` over the records matches nothing. The hint
  reads a jq program only where its input is proven to be the records: a
  `nika:jq` whose `input:` is one `${{ … }}` naming the output of such an
  inspect task (or a path under it, directly or through one `with:`
  binding), and an `extract:` binding on that task. There it names each
  known near miss (a display word, a plain inflection, a status word in
  another case) that an `==` or `!=` sets against a path ending in
  `.status`, with the vocabulary's word. The program is read by the token
  reader the `jq-as-map` hint uses (the analyzer's `jq_read.rs`): each byte a bounded
  number of times, a comment is no code, a string is code only inside its
  `\( … )`. It does NOT judge: any other input (a `.status` there is the
  author's data); an inspect task that declares `on_error:`; a program that
  holds a `${{ … }}` template (jq reads what the template made of it); a
  program that may hold a `status` of its own (a `status:` key, an
  assignment or update, `map_values`, `walk`, `with_entries`,
  `from_entries`, `setpath`, `fromstream`, `capture`, a value read by
  `input`, `env`, `fromjson`, `import` or `include`, an `.output` field, a
  key that is computed or interpolated, a `def`, a loop over a filter's
  own output: `until`, `while`, `repeat`, `recurse`); a `.status` read after
  a stage that reshapes the records, where `.` may be no record (an object
  built, `to_entries`, `add`, `INDEX`, `match`, the replacement of a `sub`
  or `gsub`, the body of a `catch`; a filter whose argument reshapes is
  taken to reshape, and so is any alternative of the stage: `a, b`,
  `a // b`, a branch of an `if`; the condition of an `if` counts as one,
  so when it holds such a stage a `.status` read past a `|` inside either
  branch is not judged), while a reshaping stage beside the read
  or after it changes nothing (`{failed: (… select(.status == "failed")
  …), total: (… | add)}` is still named); a comparison through a group, a
  bound name, a piped `.`, `IN(…)` or `test(…)`; a word that is no known
  near miss; a status read as
  `${{ tasks.<id>.status }}` and compared in jq. `is_clean` ignores it, and
  it is not one of the paid-run kinds.
- **the conformance harness** (`tests/common`) — the Core, Deep, lint, runtime
  and stdlib fixture levels from the checkout pinned by `SPEC_PIN`. Core and
  Deep verdicts now include the Agent Skill resolution lane through the same
  injected reader shape as composition: an absent file maps to
  `NIKA-AGENT-003`, invalid skill bytes to `NIKA-AGENT-004`, a path outside a
  declared fs boundary to `NIKA-SEC-004`, and absent permits to
  `NIKA-AUTH-006`. Unknown expected codes fail loudly instead of being silently
  accepted by a generic validation bucket. Project files compose through
  `check_project` from the fixture's own directory, links refused per segment.

`nika-schema` keeps its blueprint shape (THE PARSER: AST + raw + error +
keysets). The dependency points DOWNWARD-ONLY: `nika-check → nika-schema`,
never the reverse — the one shared constant (`ERROR_DOCS_BASE`) lives
beside `SpecCode` in `nika_schema::error` and is re-exported here.

Filesystem permit refusals compare lexical paths. Their diagnostic names
the requested path and declared boundary, explains that the pure checker
does not resolve symlinks, and teaches consistent spelling for aliases
before changing grants. The matcher, refusal and automatic-fix policy do
not infer filesystem identity from an alias example.

The historical `failure_plan` shape `host_passwd_read` projects confirmed
filesystem refusals for `nika:read` and `nika:write`, including relative
paths. It uses the category, task and boundary provenance; wording is
copied only as the message. Missing authority retains `NIKA-AUTH-006`.

Agent whitelist exclusions restrict the offered tools. They contribute no
required authority to permit checks, inference or task capability projections;
positive whitelist rules still require their declared boundary.

Same-path mutations (`NIKA-SEC-012`) key `nika:write`, `nika:edit` and
`nika:remove_file` by their static path under lexical normalization. Two
mutations of one key must be ordered by the precedence graph `G_p`: the
scheduling edges of `analyzer::edges::derive_edges` (`with:` references,
group folds and `after:` predicates, transitively), never an `unwind` edge,
which attaches cleanup and orders nothing. A constant `for_each` mutation
races its own iterations. Quoted text that only looks like a reference is
not an edge. The judgment is lexical and static: it does not resolve
symlinks, and a dynamic path makes no claim.

## Why L0, not L1

The registry's mechanical sort (< 10 s): not the binary, not a
transport, not runtime policy, not a verb orchestrating L1 effects, not
an I/O primitive → **L0**. The code is the same pure/sync/zero-I/O code
that sat inside `nika-schema` at L0 (vector 22 no-async-in-L0 + vector
33 layer-deps bans judge it unchanged). And THREE L0 consumers make any
higher layer a `check-layering.sh` upward-dep violation: **nika-lints**
(`native_first::classify` + `analyzer::edges`), **nika-graph**
(`CheckReport` + `task_permits` + `analyzer::edges`), and
`nika-schema`'s own `skill.rs` (the docs-URL constant). L0→L0 same-layer
edges are the allowed case.

## Why a crate at all (collapse-vs-publish)

Seven consumers across L0→L4 (cli · lsp · mcp · dap · runtime ·
verb-agent · lints · graph · onboard) rode the module boundary; the
embedder/SDK consumer (VISION_2040 §1 lists `sdk` in L4) wants static
judgment without the operator surface. No existing crate is the home:
`nika-cap` is the permits *vocabulary* and never touches an AST (its own
invariant — the AST-side capability judgment is exactly what lives
here); `nika-graph` is one projection, not the judgment. Nothing in the
cluster went elsewhere — the clean cut.

## Cross-crate `#[non_exhaustive]` discipline

The raw enums (`RawAction` · `ForEachValue` · `RawCommand` ·
`VisionInput`) are `#[non_exhaustive]` in `nika-schema`; inside the
defining crate the matches compiled exhaustive, outside they demand a
wildcard. Every match in this crate carries the fail-loud arm (the
nika-graph idiom · `#[allow(clippy::unreachable, reason = …)] other =>
unreachable!`) — a future variant must teach its checker explicitly;
silently-wrong judgment is the one unacceptable outcome.

## Metrics (projected — `scripts/crate-metrics.sh nika-check`)

Counts are deliberately not copied here: derive them from
`scripts/crate-metrics.sh nika-check`, `scripts/ci/check-crate-size.sh` and the
pinned conformance checkout. The hard limits remain the machine contract;
prose cannot become a second clock. Benches: `parser_bench` (parse+check) ·
`refonte_baseline` (parse/analyze/check across topologies · W0 gate 8).

## The split gates (moved-code admission, per the nika-dap precedent)

| Gate | Verdict |
|---|---|
| SPEC (this document) | ✅ |
| Workspace member + layer metadata (`layers.nika-check = "L0"`) | ✅ |
| Layer-registry row | ✅ |
| crate-spec freshness vector 6 | ✅ (live anchor above) |
| public-api baseline + coverage floor row | ✅ |
| cargo-machete clean | ✅ |
| clippy `-D warnings` · fmt · cargo doc 0 warnings | ✅ |
| `cargo test --workspace --lib` + `--tests` green (conformance at the spec pin) | ✅ |
| MUTATION | inherited — the code moved mechanically from `nika-schema`, whose Gate-5 budget was measured at admission (290≤300); a fresh cargo-mutants run is the admission-tier follow-up, same class as the nika-graph/nika-dap moves |
