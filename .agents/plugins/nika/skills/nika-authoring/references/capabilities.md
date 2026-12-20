# Capabilities

Return to [the skill](../SKILL.md) for scope and completion.

One row per capability: the field or builtin, when to reach for it, and the
example that shows it. Read an example's source with `nika try <slug>
--source`, or the oracle's `nika_examples`; one builtin in full with `nika
explain nika:<name>`. « spec 02 §exec » is a section of the specification.

Write the smallest graph that does the job asked. Validation, state in its
state folder, retries, a marked degraded result, a chart or a run report go in
when the job needs them, and are named in the hand-over. A new send, host, paid
route, seat, program or MCP server, or a write outside the project, is offered
in one line.

## Sources

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `nika:fetch` with the `mode:` that returns the value you need (the skill's table) | a page, a feed, a sitemap, an API answer, the links or the metadata of a page | `release-radar` (feed), `competitor-radar` (article, sitemap), `price-watch` (jq), `bookmark-triage` (metadata), `config-drift-sentinel` (raw) |
| `nika:fetch` `traverse: { max_pages, respect_robots }` | a bounded same-origin crawl (1 to 25 pages, robots honored) returning page digests | stdlib §`nika:fetch` |
| `exec:` with `ok_exit: [0, 1]` | an exit other than 0 is an answer too, and any other one fails | spec 02 §exec |
| `nika:fetch` `response: { accept: [200, 404] }` | a status is an answer, not a failure (a health probe) | stdlib §`nika:fetch` |
| `tasks.<id>.error.details.failure` after a failed fetch | why it failed, one word: `status`, `timeout`, `dns`, `connect`, `tls`, `too_large`, `loop`, `limit`, `extract`, `challenge` (a bot challenge, not the page: `details.challenge` names the header), `other`; read it in a task on the `failure` edge | stdlib §`nika:fetch` |
| `nika:fetch` `redirects: { follow?, max? }` | where a link leads, hop by hop: `hops` holds each answer's URL, status, `location`, type and time; `follow: false` stops at the first answer | stdlib §`nika:fetch` |
| `nika:fetch` `response: { accept: [200], headers: true }` | what an answer says in its headers: `headers` as `[{name, value}]`, credentials `[redacted]`, and `links`, the `Link` headers parsed (`href`, `rel`), on the answer and on each hop; `rel="next"` is a field read | stdlib §`nika:fetch` |
| `nika:fetch` `connection: <name>`, `path: /…` | an API the project's `nika.yaml` declares under `connections:` (base URL, credential store, header): the engine adds the key, the workflow never holds it | spec 01 §connections |
| `nika:fetch` `method:`, `headers:`, `body:`, `form:`, `multipart:` | an API call, a form post, a file upload (a send: propose it) | stdlib §`nika:fetch` |
| `nika:read`, `nika:glob`, `nika:grep` | local files, a folder of them, a search across them | `image-fx-batch` |
| `exec:` with `permits.exec: [<program>]` | a program has no builtin twin (git, a test runner); `stdin:` feeds it, `decode: json \| jsonl` reads its output as a value | `standup-digest` |
| `invoke: { tool: "mcp:<server>/<tool>" }` | an MCP server already wraps the service (a database, a browser) | « MCP servers » below |
| a beat with `cadence: on-webhook`, or `nika serve --bind` (`POST /v1/jobs`) | something outside the machine starts the run | [project](project.md) |

## Data

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `nika:jq` | reshape, filter, join, group, sort, zip: the one data language | `25-aggregate-by-key` |
| `extract:` | name jq bindings on a verb's raw response (`tasks.<id>.<name>`) | `05-fetch-chain` |
| `nika:convert` | CSV, YAML or TOML must become JSON, or the reverse | `csv-chart-report` |
| `nika:validate` | an external or model value must fit a JSON Schema before it is used | `19-validate-records` |
| `nika:assert` | the run must stop when a CEL condition is false: a bound, an invariant, a budget | `18-bounded-batch` |
| `nika:json_diff` | what changed since last time, as RFC 6902 operations | `config-drift-sentinel` |
| `nika:json_merge_patch` | sanctioned overrides apply to a baseline (RFC 7396) | `config-drift-sentinel` |
| `nika:hash` | a fingerprint for dedupe, change detection or an idempotency key | `config-drift-sentinel` |
| `nika:date` | now, a window (« the last 7 days »), formatting, a difference | `competitor-radar` |
| `nika:uuid` | a new record needs an identifier | `support-triage` |
| `nika:edit` | a literal find and replace inside one file | `release-notes` |
| `nika:emit`, `nika:log` | a machine event in the journal, a line for the person | `config-drift-sentinel` |

## Decisions

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `when:` | a task runs only if the data says so (a quiet run spends nothing) | `price-watch` |
| `after: { <task>: success \| failure \| skipped \| terminal \| unwind }` | order without data: a failure route, an always-run step, cleanup | `12-failure-routing` |
| `on_error: { recover \| skip, on_codes }` | a known failure becomes a value and the run goes on | `24-recover-optional-file` |
| `retry: { max_attempts, backoff_strategy, jitter, on_codes }` | a source or a model fails transiently | `competitor-radar` |
| `timeout:` | a slow host must not stall the run (per attempt) | `competitor-radar` |
| `for_each: { items, max_parallel, max_items, min_interval, deadline }` | the same step for every item, with a bounded pool, a polite pace and an end. One failed item fails the fan, `fail_fast: false` included: `on_error: { recover: … }` marks it and keeps the others | `07-for-each-locales` |
| `group:` with `${{ group.<name> }}` | fold several parallel legs with one binding | spec 03 §group |
| `infer:` with `classify: { options, none?, min_confidence? }` | the answer is one of up to 32 named options: `{ choice, probabilities, confidence }` (« Classify, then decide » below) | spec 02 §Classification |
| `nika:decide` | a rule with several criteria that must show its reasons, from evidence and a Decision Bundle | `14-decide-publish` |
| `nika:prompt` `mode: confirm \| input \| choice` | the one human decision of the run | `release-train` |

### Classify, then decide

Use `classify:` when the answer is one of a known list, `schema:` to extract
fields, a plain prompt only for text a person reads. Any model answers it. A
generative model gives `choice` alone, with `probabilities` and `confidence`
at `null`. A decision model (`typesafe/jev-1.14.0`, key `TYPESAFE_API_KEY`)
fills them, and only there does `min_confidence:` make sense: an answer below
it fails `NIKA-INFER-007`. `nika run <file> --model mock/decision` rehearses it
with numbers; `nika test` plays a mock that gives none.

**A model's answer is a fact, not an authorisation.** The text it read can
steer the choice, so a rule reads it, and a person's yes stands before an effect
nobody can undo ([job anatomy](job-anatomy.md), « Approve once, then let it run »):

```yaml
nika: triage
model: mock/decision
inputs: { mail: { type: string, default: "Invoice 42 is due today, please pay." } }
permits: { tools: ["nika:jq", "nika:prompt", "nika:log"] }
tasks:
  kind:                                # wave 1: the model classifies
    infer:
      prompt: "${{ inputs.mail }}"
      max_tokens: 200
      classify: { options: { invoice: "asks for a payment", receipt: "confirms a payment already made" } }
  amount:                              # wave 1 too: the facts need no model
    with: { mail: "${{ inputs.mail }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.mail }}", expression: "[scan(\"[0-9]+\")] | first // \"0\" | tonumber" } }
  route:                               # wave 2: the rule decides, over both
    with: { kind: "${{ tasks.kind.output }}", amount: "${{ tasks.amount.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { choice: "${{ with.kind.choice }}", sure: "${{ with.kind.confidence }}", amount: "${{ with.amount }}" }
        expression: "if .choice == \"invoice\" and (.sure // 0) >= 0.8 and .amount < 1000 then \"pay\" else \"review\" end"
  ask:                                 # the person, only on the route that pays
    with: { route: "${{ tasks.route.output }}" }
    when: ${{ with.route == "pay" }}
    invoke: { tool: "nika:prompt", args: { message: "Pay this invoice?" } }
  pay:                                 # the effect tests the answer
    with: { go: "${{ tasks.ask.output }}" }
    when: ${{ with.go == true }}
    invoke: { tool: "nika:log", args: { message: "paid" } }
```

## Models and seats

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `model: <provider>/<name>` on the envelope, or inside one task's `infer:` or `agent:` | choose who answers; a `model:` set directly on a task is refused (`NIKA-PARSE-005`); `nika catalog` lists the providers | `01-hello` |
| `ollama/…`, `lmstudio/…`, `llamacpp/…`, `localai/…`, `vllm/…` | the data must stay on the machine (`nika model` manages local models) | `contract-guard` |
| `infer:` with `schema:` and `max_tokens:` | a model answer is data, with a ceiling the checker can price | `04-schema-retry` |
| `returns:` | a task's typed output contract | `09-returns-typed-door` |
| `infer.vision:` | images are an input to the model | spec 02 §Vision inputs |
| `infer.thinking: { enabled, budget_tokens }` | a model that reasons first: its budget sits inside `max_tokens`, so leave room for the answer | spec 02 §infer |
| `agent:` with `tools:`, `max_turns:`, `max_tokens_total:`, `nika:done` | open-ended work in a bounded loop | `06-code-review` |
| `agent.skills:` | the loop should follow a `SKILL.md` | spec 02 §Agent Skills |
| `for_each` over `agent:` | one read-only reviewer per item | `pr-review-fanout` |
| `run.access: { via, protocol: acp \| api, fallback: none \| [alternatives] }` | the run must go through an agent application's seat (`codex`, `claude-code`) or a named API route | [seats and images](seats-and-images.md) |
| `run.reasoning: { effort }` | the route offers a native effort the job needs | spec 01 §run |
| `agent.images: { save }` | keep the images a seat draws during its turn | [seats and images](seats-and-images.md) |

## Media

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `nika:image_generate` `mode: generate` | images from a brief (local, openai, gemini, xai, mock providers) | `og-images` |
| `nika:image_generate` `mode: edit` with `image:` or `images:` | an existing picture must change | stdlib §`nika:image_generate` |
| `nika:image_fx` | deterministic effects: halftone, duotone, dither, pixelate, grain… | `image-fx-batch` |
| `nika:image_compose` | a contact sheet, a grid, a row or a column of images | `image-compose-sheet` |
| `nika:chart` | rows become an SVG chart: bar, line, area_band, scatter, heatmap | `csv-chart-report` |
| `nika:tts_generate` | text becomes an audio file | `17-tts-self` |
| `agent.images` on a seat | the agent application's own image tool draws it | [seats and images](seats-and-images.md) |

## State and memory

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| the state folder: `nika:read` with an `on_codes` recover, `nika:write` `overwrite: true` | a repeated job reports only what is new | the skill's first example |
| `nika:hash` of the content | remember what was already seen or sent | `config-drift-sentinel` |
| `outputs:` with `value`, `type`, `description` | the run hands back typed results | `09-returns-typed-door` |
| `.nika/traces/` and `nika trace outputs`, `nika trace peek` | read what a past run produced | [validation](validation-and-execution.md) |

Memory is a file. A closed workflow keeps it in its own state folder,
`./.nika/state/<its nika: name>/`, without a human gate: check marks its STATE
row ✔ (spec 10 §The state folder; `nika explain NIKA-AUTH-013` says what closed
means).

## Composition

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `invoke: { workflow: "./child.nika" }` | a job is too big for one file, or a step is reused | `10-compose-pipeline` |
| a child's `outputs:` | the parent reads what the child returns | `10-compose-child` |
| `invoke: { workflow: "registry:<owner>/<name>@<version>" }` | a pinned published workflow | [composition](composition.md) |
| `nika:compose` (agent loops only) | an agent drafts a workflow and checks it before finishing | `15-compose-self-check` |

## Time

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `nika:wait` `duration:` or `until:` | let a system settle, or hold until a window | `incident-war-room` |
| `nika:date` `op: diff` | how long until, how long since | `release-train` |
| `${{ run.scheduled_for }}`, `${{ run.missed }}` | the slot this run serves, and the silence it covers when slots were missed; `nika test --at <instant>` plays one | spec 04 §run |
| `arm:` beats in `nika.yaml` (`cadence`, `plafond`, `manqué`) | the job runs on a schedule; `nika arm` reads, `nika serve` fires | [project](project.md) |

## MCP servers

The builtins cover files, the web, data, media and models. An MCP server
reaches what they do not: a database, a mailbox, a ticket tracker, a
service's own API.

- **The shelf.** `nika catalog --mcp` lists the servers this binary knows, tool
  hubs first (one server and one key in front of many providers), with their
  package or remote, key variable and pricing class. No builtin runs a web
  search and `traverse` stops at 25 pages: a hub such as `firecrawl` goes
  further, on its own account. A listed package is not yet a way to start it:
  « The sandbox and the key » says what can.
- **The call.** A task calls a tool as `invoke: { tool: "mcp:<server>/<tool>",
  args: { ... } }`, granted in `permits.tools` by its exact name or by
  `"mcp:<server>/*"`. The tool's structured answer is the task's typed output.
  An `agent:` whose `tools:` names an `mcp:` glob is offered those tools.
- **Declaration.** The server is declared in the project's
  `.nika/mcp_servers.json`, under the `servers` key:
  `{"mcp_servers_format": 1, "servers": {"<name>": {"command": "…", "args": […]}}}`.
  An entry has a stdio `command` with `args` and a `network` arm (absent
  denies, `"allow"`, or `{ "allowlist": [hosts] }`), or a `url` for a remote
  server over Streamable HTTP, whose host `permits.net.http` must then grant.
  An undeclared server fails check `NIKA-INVOKE-001`; a declared one draws the
  `[mcp-pins]` hint until it is approved.
- **Pinning.** `nika mcp approve <server>` starts the server once, prints its
  tools and pins their definitions in `.nika/mcp_pins.json`. A run refuses an
  unapproved tool (`NIKA-MCP-006`) and one whose definition drifted
  (`NIKA-MCP-003`). Approving is the person's review: show the command, they
  run it.
- **Roles.** `permits:` cannot see what a tool reads or sends on its server, so
  the person declares it at approval (`--reads-private <tool>`, `--sends-out
  <tool>`, `--no-role <tool>`) and the trifecta row of check counts it. A tool
  with no role is unknown, not safe (`[mcp-roles]`).
- **The sandbox and the key.** A `command` server starts inside a sandbox: it
  reads and writes in the project folder only, its network is denied unless
  granted, and it sees `HOME`, `PATH` and `PWD`. A launcher that installs the
  server when it starts fails there: install it in the project first. Its key
  can only pass through the launch arguments (written in the declaration and
  the pin file, shown in the process list) or a file in the project: both
  expose it, so the person chooses, and you never write the value. A `url`
  server with `"connection": "<name>"` gets its key from the project's
  `connections:` instead, and no file holds it.
- **Cost.** The engine does not price an MCP call, so `--max-cost-usd` does not
  bound what the service bills: bound the fan yourself (`max_items`,
  `max_parallel`) and say so. Adding a server is a new effect: offer it.
  `nika test` keeps every `mcp:` tool refused.

## Serving and evidence

| Field or builtin | Reach for it when | Shown in |
|---|---|---|
| `nika:inspect` `view: cost \| records \| dag_info \| threads` | the run reports on itself (spend, task states) | `16-inspect-self` |
| `nika serve` (`--once`, `--dry`, `--bind`) | a resident fires the beats, or accepts jobs over authenticated HTTP | [project](project.md) |
| `nika run --resume <trace> --answer <task>=<value>` | a paused gate continues with the person's answer | [decisions](decisions-and-effects.md) |
| `nika trace verify`, `nika trace evidence` | prove what a run did, or export its dossier | [validation](validation-and-execution.md) |
| `nika sign`, `nika key`, `nika run --require-signature` | bind a file to its author, seal runs | [validation](validation-and-execution.md) |
| `nika test` with `<file>.golden.json` | pin the typed outputs of a hermetic workflow | `18-bounded-batch` |
| `nika test --case <name>` with `<file>.<name>.case.json` (`inputs` · `expect` · `samples`) | a rule table: each case keeps its inputs and the facts that must hold; `nika test <file>` runs every case | `nika test --help` |
| `run: { entropy: { seeded: <n> }, clock: virtual }` | two runs must produce the same journal | spec 01 §run |
