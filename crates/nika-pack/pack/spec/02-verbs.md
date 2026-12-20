# 02 · The 4 verbs

> Every task in a Nika workflow binds to **exactly one** of 4 verbs.
> A verb is a **distinct native execution model** the engine itself
> implements: call a model, run a process, dispatch a tool, drive an
> agentic loop. That is the whole operation space.
>
> Everything *callable* (fetching a URL, a database query, a file
> write, cognitive recall) is a **tool** reached through `invoke:`.
> Everything about *ordering* (iteration, branching) is a **DAG**
> construct (`for_each` · `when`). The 4 verbs never change; tools and
> the stdlib grow freely.

---

## The <!-- canon:verbs -->4<!-- /canon --> verbs · summary

| Verb | What it does | Stdlib it consumes |
|---|---|---|
| `infer:` | Single LLM call · text · structured · vision · thinking | providers |
| `exec:` | Shell command with sandboxing | (none · pure effect) |
| `invoke:` | Call a builtin tool OR an MCP tool | builtins · MCP servers |
| `agent:` | Multi-turn agentic loop with tool calls | providers · builtins · MCP |

A task **must** specify exactly one of these. Multiple verbs on a single task is a validation error.

> **Where did `fetch` go?** Fetching a URL is *calling a tool*, not a
> distinct execution model, so it is the `nika:fetch` builtin, reached
> through `invoke:` (the extract modes become its `mode` argument). Same
> reason a DB query (`invoke: { tool: "mcp:postgres/query" }`) or a file
> write (`invoke: { tool: "nika:write" }`) is not its own verb. See
> [stdlib/builtins-v0.1.md](../stdlib/builtins-v0.1.md).

### What `${{ tasks.<id>.output }}` holds · per verb

Every task also exposes the full result record (`.status` · `.error` ·
`.started_at` · `.ended_at` · `.duration_ms` · [04 §task output reference](./04-variables.md#-taskxoutput--task-output-reference)).
The `.output` shape depends on the verb (know this before you bind downstream) ·

| Verb | `.output` is | Structured when |
|---|---|---|
| `infer:` | the model's reply · **string** | `schema:` set → **object** matching it · `classify:` set → **`{ choice, probabilities, confidence }`** ([§Classification](#classification--classify-normative)) |
| `exec:` | **stdout string** (default) | `capture: structured` → `{ stdout, stderr, exit_code }` |
| `invoke:` | the **tool's response** (tool-defined · string · object · or bytes) | per builtin / MCP tool schema · bytes are tool-determined (MCP image content · binary read) · flow opaquely · see 04 §value rendering |
| `agent:` | the loop's **final message** · string | `schema:` set → **object** matching it · `images:` set → `{ message, images }` ([§Harness images](#harness-images--images-normative)) |

---

## `infer:` · LLM call

A single LLM call. The result is the model's response.

### Minimal

```yaml
greet:
    infer:
      prompt: "Say hello in French"
```

### Full

```yaml
research:
    infer:
      prompt: "Research Rust async runtimes 2026 in 5 paragraphs"
      system: "You are a senior software architect."
      model: mistral/mistral-large-latest  # override default · <provider>/<name>
      temperature: 0.3
      max_tokens: 16384                  # room for the thinking budget and the answer
      schema:                            # optional · structured output
        type: object
        required: [summary, paragraphs]
        properties:
          summary: { type: string }
          paragraphs: { type: array, items: { type: string } }
      thinking:                          # optional · extended thinking
        enabled: true
        budget_tokens: 4000
      vision:                            # optional · vision input
        - source: file                   # a read · permits.fs.read admits the path
          path: "./diagram.png"
```

### Fields

| Field | Required | Type | Notes |
|---|---|---|---|
| `prompt` | yes | string, or `{ file: <path> }` | User prompt · may use `${{ ... }}` substitution · or the text of a project file ([§Project files](#project-files---file--normative)) |
| `system` | no | string, or `{ file: <path> }` | System prompt · or the text of a project file ([§Project files](#project-files---file--normative)) |
| `model` | no | string | Override workflow default · `<provider>/<name>` · see stdlib/providers-v0.1.md |
| `access` | no | object | The task's own route, in the closed shape of `run.access` · it replaces the run's whole, never merged with it · absent, the run's ([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative)) |
| `reasoning` | no | object | `{ effort }` · the native effort asked of the task's route, in the shape of `run.reasoning` · a task with its own `access:` and no `reasoning:` asks for none ([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative)) |
| `temperature` | no | number 0-2 | Sampling temperature |
| `max_tokens` | no | integer | Max output tokens · provider-dependent default · an answer the provider cuts at this cap fails (`NIKA-INFER-005`) · a model that reasons before it answers draws its reasoning from this budget: give it room (16,384), or a low `reasoning.effort` its route documents (the task's own, or the run's when the task declares no `access:`); too little returns an empty answer (`NIKA-INFER-004`) |
| `schema` | no | object, or `{ file: <path> }` | raw JSON Schema, inline or kept in a project file ([§Project files](#project-files---file--normative)) · structured output validation — the **out-of-core hatch**; the typed door is task-level `returns:` ([09](./09-types.md) · both on one task = `NIKA-TYPE-003`). Numeric facts (`0\|1\|3`, counts, coded levels) are `type: integer` with a numeric `enum` — never `enum: ["0","1","3"]`. Models emit JSON numbers; a string-digit enum can reject the call before coerce (reference engine hint `digit-string-enum`). The model extracts facts; `nika:jq` or `nika:decide` is the law ([11](./11-decision.md) · `examples/13-extract-then-law.nika`) |
| `thinking` | no | object | Extended thinking · `{ enabled, budget_tokens }` |
| `classify` | no | object | A bounded classification · `{ options, none?, min_confidence? }` · the answer is `{ choice, probabilities, confidence }` over the offered options, answered by any model, a decision model natively ([§Classification](#classification--classify-normative)) · exclusive with `schema:` |
| `vision` | no | array | Image inputs · each `{ source: file, path: <path> }`, a read inside `permits.fs.read`, or `{ source: url, url: <url> }`, fetched by the provider and never by Nika ([§Vision inputs](#vision-inputs--vision-normative)) |

### Project files · `{ file: }` (normative)

A prompt or a schema kept beside the workflow is part of the program when the
field names it. `prompt:` and `system:` (of `infer:` and of `agent:`) take
either a string or the closed mapping `{ file: "<path>" }`, whose text is the
field's value. `schema:` (of `infer:` and of `agent:`) takes either a JSON
Schema written inline or the same mapping, whose file holds the schema.

```yaml
tasks:
  brief:
    infer:
      system: { file: "./prompts/editor.md" }
      prompt: { file: "./prompts/brief.md" }   # may use ${{ inputs.topic }} like inline text
      schema: { file: "./schemas/brief.json" } # one JSON Schema, judged as if written inline
```

```yaml
permits:
  fs: { read: ["./prompts/**", "./schemas/**"] } # the files reach the model · reads inside the boundary
```

- **The shape is closed.** The mapping carries exactly one key, `file`, a
  non-empty string. Another key is `NIKA-PARSE-005`; any other shape is the
  field's type error. Under `schema:`, a mapping that holds `file` is the file
  form, never an inline schema, so `file` beside any other key is refused
  there too. Written inline, `{ file }` alone would constrain nothing (an
  unknown keyword), so no meaningful schema is lost.
- **The path law.** The path is static (no `${{ }}`, no glob) and relative
  (no leading `/`, no `\`, no drive letter, no URI scheme). It resolves from
  the directory of the workflow file that names it, like a `skills:` path and
  a composed child's target ([14](./14-composition.md)), never from the
  working directory. A leading `./` is allowed; an empty segment, any other
  `.` segment and a hidden name (a segment beginning with `.` other than
  `..`, such as `.env` or `.ssh`) are not.
- **Containment by the project root.** Joined to the naming file's folder
  and normalized lexically, the path stays inside the **project root**: the
  folder holding the project file (`nika.yaml`) that governs the run, or the
  root the run admitted, or, when no project file governs it, the root
  workflow's own folder; a registry package's root is its package. A `..`
  segment is allowed while the path stays inside, so a child in
  `workflows/` names `../prompts/brief.md` at the project root, and a `..`
  that climbs past the root is refused. Resolved, inside the boundary, no
  component between the project root and the file is a symbolic link. A
  broken path law is `NIKA-FILE-001`.
- **The authority law.** The file's content reaches the model provider (a
  text is sent, a schema shapes the reply it asks for), so the read is the
  class of `nika:read` and of a `skills:` file: the path as the naming
  workflow writes it must be admitted by that workflow's declared
  `permits.fs.read` boundary (a child that names `../prompts/brief.md`
  grants that path), judged
  **before** the read (`NIKA-AUTH-006` under an absent block · `NIKA-SEC-004`
  outside a declared one), exactly as [§Agent Skills](#agent-skills--skills)
  states.
- **The read law.** The file is read at **compose time**, before the run and
  never mid-run. A missing, unreadable or non-regular file is
  `NIKA-FILE-002`. Its bytes MUST be valid UTF-8 and at most **65,536**;
  otherwise `NIKA-FILE-003`.
- **One templating law.** A prompt or system file's text is interpolated
  exactly as the same text written inline in the field: the same `${{ … }}`
  scopes and the same VAR laws ([04](./04-variables.md)), judged statically at
  check. A `${{` inside such a file is never literal, and a secret reaching the
  provider through a file meets the same secret-flow laws as one written
  inline ([10](./10-authority.md)).
- **The schema content law.** A schema file holds exactly one JSON Schema:
  JSON text, or YAML under the profile of
  [01](./01-envelope.md#yaml-profile-normative), whose value is a mapping. Every
  `$ref` it holds is a fragment of the file itself (`#…`): a reference to
  another file or to a URL would reach content the read boundary never judged.
  A schema file that parses as neither, holds no mapping, or holds a `$ref`
  that leaves it is `NIKA-TYPE-007`. The schema it holds is then judged by
  every law the same schema written inline meets, and like an inline schema it
  is never interpolated: a `${{` in it is text.
- **Program bytes, bound by their digest.** The content is the field's value
  for every purpose: the Semantic IR carries it resolved (a text as text, a
  schema as the schema), so the semantic identity and the task's resume
  identity commit to it ([15](./15-proof.md)) and editing the file re-runs the
  task; the trace records the path and the digest of the bytes read; a consent
  preview shows the content as it shows the inline field; a run bound to an
  admitted world refuses a project file whose digest moved, as it refuses a
  moved child.
- **A door that reads no files says so.** A checker that judges a source
  without its files (an editor buffer, a source string) still judges the
  field's shape and path law, names each project file it did not read, and
  never reports their read, authority, templating or content laws as held.
- **Registry packages carry their project files.** A registry child's
  project file resolves inside its own package, pinned by the package digest,
  never in the caller's tree.

Order of judgment: the shape, the path as written and its containment,
then the authority law, then the resolution (no symbolic link) and the read
law, then the templating law over a text or the content law over a schema.
An ungranted path is never opened.

**A private key in a prompt is flagged (normative for linters ·
advisory).** A conformant linter warns `egress/001 private-key-in-prompt`
when a `prompt:` or `system:` text, inline or the text of a prompt file,
holds a PEM private-key block (a line `-----BEGIN … PRIVATE KEY-----`): a
credential bound for the model provider. The rule judges inline text and
file text alike, never one more strictly than the other, and refuses
nothing; a secret the provider needs belongs in `secrets:`, whose egress
laws apply ([10](./10-authority.md)).

### Vision inputs · `vision:` (normative)

`vision:` lists the images sent with the prompt. Each entry is
`{ source: file, path: <path> }`, an image file the engine reads, or
`{ source: url, url: <url> }`, an image the provider fetches.

```yaml
tasks:
  describe:
    infer:
      prompt: "Describe the flow this diagram shows"
      vision:
        - source: file
          path: "./diagrams/flow.png"            # read by the engine · its bytes reach the provider
        - source: url
          url: "https://example.com/legend.png"  # fetched by the provider · never by Nika
```

```yaml
permits:
  fs: { read: ["./diagrams/**"] }   # the image reaches the provider · a read inside the boundary
```

**A vision file is a read inside `permits.fs.read`.** The engine reads the
file and sends its bytes to the model provider with the request: a read
whose bytes reach a destination, the class of `nika:read`, of a `skills:`
file ([§Agent Skills](#agent-skills--skills)) and of a project file
([§Project files](#project-files---file--normative)). Its path must be
admitted by the workflow's declared `permits.fs.read` boundary, matched as
the `path:` of a `nika:read` is, and the boundary is judged **before** the
read: an ungranted path is never opened.

| the workflow declares | a `source: file` entry is | code |
|---|---|---|
| no `permits:` block at all | an effect under an absent block · zero authority | `NIKA-AUTH-006` |
| a `permits:` block whose `fs.read` does not admit the path | outside the declared boundary | `NIKA-SEC-004` |
| a boundary that admits the path | read when the task runs · its bytes ride the request | — |
| a boundary that admits the path, and no file there can be read | the read's own failure, before any provider call | `NIKA-BUILTIN-READ-001` (no file at the path) · `NIKA-BUILTIN-READ-002` (any other read failure) |

**When the path is judged.** A path check can judge is judged at check,
before any token, and any other form at run, before the file is opened, as
[10 §The values check can judge](./10-authority.md#the-values-check-can-judge-normative)
states. Whatever the form, whether the boundary admits any read at
all is known before the run: an entry under no `permits:` block
(`NIKA-AUTH-006`), or under a block whose `fs.read` admits no path
(`NIKA-SEC-004`), is refused at check, since no rendered value can fit an
empty grant. The inferred boundary (`nika check --infer-permits`) lists
every workspace path judged at check in `fs.read`, so the block it prints
re-checks clean; a path that escapes the workspace (absolute, `~`, or a
leading `..` after lexical normalization) is named for review and never
printed as a grant, and its task stays refused until the author points it
inside the workspace or grants the host path deliberately.

**A URL is not an fs effect.** A `source: url` entry hands its URL to the
provider, which fetches the image. Nika never fetches it, so the entry needs
no `fs` grant and no `net.http` grant, and `permits: {}` admits it.

**The entries are part of the request.** The URL is part of what the request
sends the provider, and a file path chooses the bytes it sends: both are
provider egress, governed by the secret-flow rules ([01
§egress](./01-envelope.md#egress--optional--sanctioned-destinations-declassification)
· [10](./10-authority.md)), not by a capability category. A secret in a
`vision:` entry is the `infer` sink's leak (`NIKA-SEC-006`) unless its
`egress:` sanctions `{ to: "infer" }`, exactly as a secret in the prompt is.
For the content-taint rules the entries are part of the task's effect
surface: untrusted content that picks a path or a URL picks what the model
sees, so the task's answer carries it (`NIKA-SEC-009`), as a `nika:read`
whose path it picks does.

### Classification · `classify:` (normative)

`classify:` makes the answer a bounded classification: the model picks one of
the options the task offers, and the answer says how sure it is. The answer
is a fact that carries its uncertainty, never a decision
([11](./11-decision.md#one-obvious-way-normative-for-linters)): what the
workflow does with it stays a `when:`, a `nika:jq` or a `nika:decide` that
reads it.

```yaml
inputs:
  text: { type: string, required: true }
permits:
  tools: ["nika:log"]
tasks:
  kind:
    infer:
      model: typesafe/jev-1.14.0      # a decision model · it reports its confidence
      prompt: "${{ inputs.text }}"
      classify:
        options:                      # 1 to 32 entries with none · key → criterion
          invoice: "the document asks for payment for goods or services"
          receipt: "the document confirms a payment already made"
          contract: "the document sets terms that two parties agree to"
        none: true                    # the default · also offers none, « none of these fits »
        min_confidence: 0.7           # optional · a lower or unreported confidence fails the task
  pay:
    with:
      kind: ${{ tasks.kind.output.choice }}
    when: ${{ with.kind == "invoice" }}   # the decision over the fact is the kernel's
    invoke:
      tool: "nika:log"
      args: { level: info, message: "an invoice to pay" }
```

**The shape is closed**, and judged at parse (`NIKA-PARSE`):

| Key | Required | Type | Meaning |
|---|---|---|---|
| `options` | yes | mapping, or one whole `${{ }}` expression | 1 to 32 entries when `none` is offered, 2 to 32 under `none: false` · each key names an option, each value is its criterion: what the input must be for the option to fit |
| `none` | no | boolean · default `true` | `true` also offers the option `none`, « none of the options fits »; `false` offers the task's own keys alone |
| `min_confidence` | no | number, `0 < x ≤ 1` | the least `confidence` the task accepts (the confidence floor, below) |

- An option key matches `^[a-z][a-z0-9_]*$`, the task-id pattern: the key is
  the value `choice` carries and a member of `probabilities`, so it reads the
  same in CEL (`with.kind == "invoice"`), in jq and in a path
  (`probabilities.invoice`). `none` is the key of the option `none:` adds, so
  the task's own options never use it, whatever `none:` says. A YAML mapping
  holds no key twice (`NIKA-PARSE-017`).
- One option is a question when `none` is offered: « is this about X? » is
  `options: { about_x: "…" }`, answered `about_x` or `none`. Under
  `none: false` a single option leaves the model nothing to choose, so the
  options hold 2 to 32 entries there.
- A criterion is a non-empty string. It reaches the model with the prompt and
  may interpolate `${{ }}` as the prompt does
  ([04](./04-variables.md)); it is provider egress like the prompt
  ([10](./10-authority.md)).
- A string `options` is one whole `${{ }}` expression: it begins with `${{`,
  ends with `}}`, and holds no `}}` before its end, inside a CEL string
  included, so a schema pattern and a checker draw the same line.
- `none` and `min_confidence` are literals: a `${{ }}` in either is refused,
  as in `max_tokens`. Any other key is refused (`NIKA-PARSE-005`), and so is a
  key present with `null`: an absent key is how a field says nothing.
- `classify:` is the answer's shape. `schema:` beside it is refused at parse
  (`NIKA-PARSE`), and a task-level `returns:` beside it is `NIKA-TYPE-003`:
  one contract, one spelling ([09](./09-types.md)). The other `infer:` fields
  keep their meaning beside it: `prompt` (the input to classify, and any
  instruction about it), `system`, `model`, `vision`, `temperature`,
  `max_tokens` and `thinking` on a generative model, fewer on a decision
  model (below).

**A templated `options` is judged again at run.** Check judges what it can
read: a literal mapping, its literal criteria, and a whole bare
`${{ const.<name> }}` on the constant's value, as
[10 §The values check can judge](./10-authority.md#the-values-check-can-judge-normative)
reads a constant. Any other expression, and a criterion that interpolates, is
judged at run on its rendered value by the same law, before any provider
call: a value that is not a mapping of as many entries as `none:` admits, a
key off the pattern or `none`, or a criterion that is not a non-empty string fails the task
`NIKA-INFER-008`. A constant whose value breaks the law is refused at check
with that code. Under `for_each:` the options render, and are judged, per
item.

**The answer.** The task's `.output` is the object
`{ choice, probabilities, confidence }`:

| Field | Type | Holds |
|---|---|---|
| `choice` | string | the key of the option the model chose · one of the offered keys |
| `probabilities` | object, or `null` | every offered key mapped to the probability the model reported for it, a number in `[0, 1]` · `null` when the model reports none |
| `confidence` | number in `[0, 1]`, or `null` | the confidence the model reported for its answer · `null` when it reports none |

The **offered keys** are the task's own keys in code-point order, then `none`
when it is offered; every list of them (the closed schema below, the trace
record) follows that order. The engine never makes up a number: a probability
or a confidence is one the model reported, never a default, an estimate, an
even split, a `1` for the choice, or one field derived from the other. The
probabilities are kept as reported, never rescaled to sum to 1. The output's
shape is declared, so the static walk of
[04 §Static binding validation](./04-variables.md#static-binding-validation-against-a-declared-schema-normative)
judges a path into it: a member other than the three is `NIKA-VAR-003`, and
so is a member of `probabilities` that is not an offered key, when the options
are literal.

The answer is model output: untrusted whenever an untrusted value reaches the
prompt or a criterion
([10 §The permit-parameterization taint](./10-authority.md#the-permit-parameterization-taint-normative)).
The input can steer `choice` among the offered keys. A `when:` reads it as
data; the floor bounds the model's uncertainty, never an adversary.

The engine validates the answer before it is the output. A `choice` that is
not an offered key (`none` under `none: false` included), a `probabilities`
that does not map exactly the offered keys to numbers in `[0, 1]`, or a
`confidence` that is neither a number in `[0, 1]` nor `null`, fails the task
`NIKA-INFER-002`, the rule of a structured answer that does not validate
([§Conformance](#conformance)): never coerced, never mapped to the nearest
key, never the task output.

**Any model answers it.**

- A **decision model** is asked through its choice interface: the engine sends
  the prompt (after `system:` when set), the task's keys with their criteria,
  and `none` when offered, as the interface's own « none of these » answer
  where it has one, or else as an option whose criterion is « none of the
  other options fits ». Its answer fills the three fields as it reports them,
  its « none » mapped to the key `none`, its probability included, or
  `probabilities` `null` when the interface reports no probability for it.
- A **generative model** is asked with the prompt and exactly the schema
  below, its `enum` in offered-key order, through the structured-output lane
  `schema:` uses; the criteria reach the model with the request, in a form
  the engine documents. It answers `choice` alone: `probabilities` and
  `confidence` are `null`.

```json
{ "type": "object", "additionalProperties": false, "required": ["choice"],
  "properties": { "choice": { "type": "string",
    "enum": ["contract", "invoice", "receipt", "none"] } } }
```

**Decision models.** A model's **interface** is a fact of the implementation's
model catalog, the data that already carries its rate: `generative`, a model
that answers with text (the contract every provider of
[stdlib/providers](../stdlib/providers-v0.1.md) implements), or `decision`, a
model that answers a bounded choice natively and reports its probabilities. A
model the catalog does not list takes its provider's interface when every
model the catalog lists for that provider shares one interface (`typesafe`:
decision); otherwise it is generative.
The feature belongs to the language, never to a vendor: a provider whose
models answer bounded choices joins the provider prefixes under their
registration policy
([stdlib/providers §Registration policy](../stdlib/providers-v0.1.md#registration-policy--how-the-registry-grows-the-post-freeze-door)),
its catalog rows saying `decision`, and is one seat among the models that
answer `classify:`. `typesafe` is the first registered
([stdlib/providers §`typesafe`](../stdlib/providers-v0.1.md#typesafe));
`mock/decision` is the decision model every engine knows
([stdlib/providers §`mock`](../stdlib/providers-v0.1.md#mock)).

- A decision model answers only a bounded question. Named on an `infer:`
  without `classify:`, or on an `agent:`, it is refused `NIKA-INFER-008`; the
  fix is `classify:` with the options it chooses among.
- It takes the prompt, `system:` and the options. `temperature:`, `thinking:`
  and `vision:` ask for what its interface cannot do (sampling, a reasoning
  budget, images), and beside a decision model each is refused
  `NIKA-INFER-008`, never dropped in silence. `max_tokens:` is admitted and
  bounds nothing: the answer holds no text to cut. A
  native effort, the task's own or the run's, that the task's route does not
  offer for the model is refused before inference, as for any model
  ([01 §run.access](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative)).
- Check judges the model it can read: the task's literal `model:`, or the
  workflow's `model:` that a task naming none inherits, and the `model:` of
  each alternative of its route's `fallback:` list
  ([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative),
  Declared alternatives). A model that renders at run is judged before any
  provider call.

**The confidence floor.** With `min_confidence` set, the validated answer is
judged once more: a `confidence` below the floor, or `null`, fails the task
`NIKA-INFER-007` (`validation_error`, not transient: asking the same model
the same question is no cure). The answer rides `error.details.classification`,
its three fields as validated, beside `error.details.min_confidence`, and is
never the task output. The floor reads `confidence` alone, never
`probabilities`; a confidence equal to the floor clears it; `none` is an
answer like any other and clears the floor on its own confidence. A task that
falls short is taken over through the doors every failure has: `on_error:`
whose `on_codes:` names `NIKA-INFER-007`, or a task on its `failure` edge,
which may ask a generative model or a person:

```yaml
  ask:
    after: { kind: failure }          # the answer fell short of the floor
    invoke:
      tool: "nika:prompt"
      args: { mode: choice, message: "Which kind of document is this?", choices: ["invoice", "receipt", "contract"] }
```

A generative model reports no confidence, so beside one a floor fails every
answer; check SHOULD say so when the model is a literal. A floor is for a
decision model, or for `mock/echo` rehearsing the fallback.

**Cost.** A classification is priced like any call, from the rate the
catalog sources for its model: by its tokens; on a model whose output is
free, the ceiling is the request limit in force (the catalog's, or the
larger one an engine option sets) times the input rate, never `max_tokens`
times a rate; at a price per call where the catalog
sources one, that price being the task's ceiling and its spend. A model with
no sourced rate reads `unpriced`, never zero
([07 §The spend-honesty law](./07-conformance.md#the-spend-honesty-law--normative--cost-and-energy-alike)),
and no price is ever derived from another model's rate. A price per call
needs no token report: `NIKA-INFER-003` judges a call priced by the token
only.

**Evidence.** Each answer the engine validates writes one `infer_classified`
frame ([17 §Classification records](./17-trace.md#classification-records-additive)):
the offered keys, the answer's three fields, where its numbers came from, and
the floor with its verdict when one is set.

### Conformance

A v0.1-compliant engine MUST ·

- Call the configured provider with the given prompt + system + parameters
- Return the model's response as the task output
- Validate the response against `schema` if present · MAY auto-retry validation failures internally before surfacing `NIKA-INFER-002` (engine-configurable · the same rule as [05 §structured output](./05-errors.md#structured-output-validation))
- **Fail an answer cut at the output cap** · when the provider reports that it stopped at `max_tokens` (Anthropic `max_tokens` · OpenAI-compatible `length` · Gemini `MAX_TOKENS`), the task fails with `NIKA-INFER-005` (`budget_error` · not transient): the visible text received is preserved at `error.details.partial_output` and the stop reason at `error.details.stop_reason`. A cut answer is never the task output and is never validated against `schema:` (it would fail `NIKA-INFER-002` and hide its cause); an empty visible answer stays `NIKA-INFER-004`. On a route that reasons by default the cap also pays for the reasoning. A partial answer that is acceptable is recovered explicitly through `on_error:`
- **Reject** any unknown field with a clear error (`NIKA-PARSE-005`) — the choice this line used to leave open is closed by [07 §unknown key](./07-conformance.md#an-unknown-key-is-an-error-at-every-level-normative--d-2026-08-11-n20): a key can REMOVE authority, so accept-and-warn fails open
- Resolve a `{ file: }` prompt, system or schema at compose time under [§Project files](#project-files---file--normative) · the path law (`NIKA-FILE-001`), the read boundary before the read (`NIKA-AUTH-006` · `NIKA-SEC-004`), the read law (`NIKA-FILE-002` · `NIKA-FILE-003`), then the inline templating law over a text or the schema content law over a schema (`NIKA-TYPE-007`) · never start a run with an unread or unjudged project file
- Judge every `vision:` file against the declared `permits.fs.read` boundary BEFORE opening it ([§Vision inputs](#vision-inputs--vision-normative)) · at check for a path check can judge ([10 §The values check can judge](./10-authority.md#the-values-check-can-judge-normative) · `NIKA-AUTH-006` under an absent block · `NIKA-SEC-004` outside a declared one), and for any form under a boundary that admits no read · at run for any other form (`NIKA-SEC-004`) · fail a granted file that cannot be read with the read's own code (`NIKA-BUILTIN-READ-001` · `-002`) before any provider call · treat every `vision:` entry as a provider-egress sink of the task (`NIKA-SEC-006` · `NIKA-SEC-009`) · never fetch a `source: url` image
- Under `classify:` ([§Classification](#classification--classify-normative)) · refuse at parse a shape that breaks the law, and `schema:` beside it (`NIKA-PARSE`) · refuse `returns:` beside it (`NIKA-TYPE-003`) · judge the options check cannot read at run on their rendered value, before any provider call (`NIKA-INFER-008`) · ask a decision model through its choice interface and a generative one through the closed schema over the offered keys · validate the answer against the options offered (`NIKA-INFER-002`) and never make up a probability or a confidence · fail an answer whose confidence is below `min_confidence`, or `null` under it (`NIKA-INFER-007`), the answer at `error.details.classification` · refuse a decision model on an `infer:` without `classify:`, on an `agent:`, or beside `temperature:`, `thinking:` or `vision:` (`NIKA-INFER-008`), at check when the model is a literal, before any provider call otherwise · price the call from its model's sourced rate, `unpriced` without one · write one `infer_classified` frame per answer validated

### Subscription harness access (normative)

An engine MAY execute `infer:` through a user's authenticated CLI seat
instead of a provider API key, but only after an **infer-grade meet** proves
all four properties for that adapter and this task:

1. `single_turn` — one request produces one terminal answer;
2. `no_implicit_tools` — an accepted answer contains no tool, command, file,
   network, or permission event;
3. `structured_output` — the task's need (plain text, JSON, or JSON Schema)
   is met, by the adapter's own level or, for JSON and JSON Schema, by the
   engine validating the terminal answer under the `schema` law of
   [§Conformance](#conformance): the answer that does not validate is never
   the task output (`NIKA-INFER-002`), and each repair the engine spends is a
   new request that meets all four properties again;
4. `model_identity` — the requested model identity is observable at command
   construction and is recorded without being relabelled as the model that
   answered.

The meet is evidence, not a product-name allowlist. A seat with no attestation,
or one failing any conjunct, MUST be refused before inference with a witness
that names the failed property. It MUST NOT fall back to a native provider or
to the seat's agentic loop that the file does not declare: only an
alternative of the task's `fallback:` list takes over, judged as a route of
its own, since a seat refused before its first request served nothing
([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative),
Declared alternatives). In particular, an ACP-capable agent seat is not
thereby infer-grade.

For an accepted seat run, the receipt MUST record the seat id and the
**requested** model. It MUST leave the responding model absent unless the
adapter reports that fact explicitly; request identity is never promoted into
response identity. Subscription inference has no numeric token count and no
numeric price in the Nika receipt or budget. Its budget lane is
`subscription quota`, never `0 USD`. An adapter may read a terminal usage
object as protocol-completeness evidence, but MUST NOT project its numeric
meters into the Nika receipt.

A non-executing preview that accepts an access pin MUST apply the same access
admission meet as a live run and record the requested pin plus each requested
model. The same invalid or unattested pin MUST refuse with the same access
code. For an admitted subscription seat, the preview MUST name
`subscription quota` and MUST NOT display a numeric USD or token meter.

---

## `exec:` · shell command

Run a shell command. The result is the command's stdout (default) or a structured output.

### Minimal

```yaml
build:
    exec:
      command: ["cargo", "build", "--release"]
```

### Full

```yaml
test:
    timeout: "60s"                   # task-level (applies to any verb · Go duration · see 03-dag)
    exec:
      command: ["cargo", "test", "--workspace", "--lib"]
      cwd: "./engine"
      env:
        RUST_LOG: "debug"
      stdin: "${{ inputs.input_data }}"
      capture: structured            # stdout | stderr | structured | combined
```

### Fields

| Field | Required | Type | Notes |
|---|---|---|---|
| `command` | one of | array | **argv** — `["prog", "arg", …]` → direct `execve`, **NO shell** · each element substituted independently — an interpolated `${{ }}` value can never break out of its argument (see Security). Exactly one of `command` \| `shell`. |
| `shell` | one of | string | **The explicit shell door** — one line run via `/bin/sh -c` · pipes · redirects · globs. The blocklist applies HERE; interpolating untrusted values here is the author's own risk, visibly. Exactly one of `command` \| `shell`. *(D1 · #75: semantics never fork on a YAML type — the field name carries the meaning. The old string `command:` is rejected at parse.)* |
| `cwd` | no | string | Working directory · default = engine's cwd |
| `env` | no | object | OS environment variables for **this subprocess** · key→value map · applied over the COMPOSED environment ([01 §permits](./01-envelope.md#permits--optional--the-declared-capability-boundary) env · never inherited) |
| `stdin` | no | string | Stdin data · may use `${{ ... }}` |
| `capture` | no | enum | `stdout` (default) · `stderr` · `combined` · `structured` (= `{ stdout, stderr, exit_code }`) — the **source** |
| `ok_exit` | no | array | The exit codes that settle as **success**, `1..=16` distinct integers in `0..=255` (`[0, 1]` for `grep` or `git diff --quiet`) · any other exit fails the task `NIKA-EXEC-001`, **in every capture mode, `structured` included** · absent: `[0]` in `stdout` · `stderr` · `combined`, and every exit in `structured` (the rule below) |
| `decode` | no | enum | `text` (default) · `json` · `jsonl` · `bytes` — how the captured **string** becomes a value ([09 §decode](./09-types.md#decode--how-exec-bytes-become-a-value-normative)) · illegal with `capture: structured` (`NIKA-PARSE-025` — that capture already IS an object) · a non-parsing stream settles the task `failure` inside `on_error:` scope |

> **`exec.env` is a subprocess field, never an envelope block**: no top-level
> key of that family survives — the pre-flip envelope `env:` block is dead
> (`NIKA-VALUES-002`) and the top-level `config:` block died with the envelope
> nuke, so `exec.env` is the *OS environment of this subprocess* and nothing
> else. Nothing is auto-connected. To pass a workflow value into the process,
> do it explicitly: `env: { API_BASE: "${{ inputs.api_base }}" }`. The subprocess
> environment itself is COMPOSED, never inherited (NEP-0005 ·
> [01 §permits](./01-envelope.md#permits--optional--the-declared-capability-boundary)):
> the runner env floor ∪ the `permits.env:` passthrough ∪ this map, minus
> the dangerous-name floor · an ambient engine variable reaches the child
> only through a declared `permits.env:` name.

> `timeout` and `retry` are **task-level** fields (see [03-dag.md](./03-dag.md)): they apply uniformly to every verb, so they are not repeated inside `exec:`.

### Security

A v0.1-compliant engine MUST ·

- **Honor the two exec bodies** · `command:` (array) runs through `execve` with NO shell: `command[0]` is the program, the rest are argv passed verbatim, each element substituted independently. `shell:` (string) runs through `/bin/sh -c` — the shell-feature path (pipes · redirects · globs). **Exactly one** of the two; a string `command:` (the pre-0.103 implicit-shell form) is rejected at parse (`NIKA-PARSE` · `validation_error`).
- Implement a shell **blocklist** for dangerous commands on `shell:` (see reference impl `nika-policy` for canonical list · 100+ patterns including `rm -rf /` · `chmod 777` · `curl … | sh` · etc.)
- Judge the **argv floor** on `command:` by structure, never by joined text: a dangerous program identity (privilege escalation · system control · re-exec such as `env` and `xargs`), an interpreter's inline-eval form (`sh -c` · `python -c` · `node -e`), and a **recursive delete** whose target leaves the working directory. A recursive delete is `rm` with a recursive flag (`-r` · `-R` · `--recursive`, wherever it sits before `--`) or `find` with `-delete`; its target leaves the working directory when it is absolute (a Windows drive prefix such as `C:\x` included, on every host) or climbs above it with `..`, read lexically (argv form expands no `~`, glob or variable). A literal argv the floor refuses is a `NIKA-SEC-001` finding at check and the same refusal at run; a `${{ }}` element is judged on the resolved argv at run. Every simple command of a `shell:` line is judged by the same recursive-delete rule, whatever separates it (`;` · `&` · `|` · a newline) and whatever precedes it (an assignment · a reserved word), so `rm -fr /x` and `true & rm -fr /x` meet the refusal `rm -rf /x` does. A delete inside the working directory (`["rm", "-rf", "build"]`) is admitted.
- Reject blocklist and floor matches with a clear error
- Honor `timeout` with a hard kill (Go-duration string · see 03-dag)
- Sandbox `cwd` if configured (engine-specific)

> **The argv form is the STRUCTURAL fix for command injection: prefer it.**
> A `${{ }}`-interpolated value in the STRING form is shell-parsed:
> `shell: "process ${{ item }}"` with `item == "; rm -rf /"` is a classic
> injection, and the blocklist is a *detector* (best-effort), not a guarantee.
> The ARRAY form removes the shell entirely: `command: ["process", "${{ item }}"]`
> passes `item` as ONE argv element no matter what it contains; there is no
> shell to parse it. **Rule of thumb · any command carrying a task output, a
> `var`, or any value not authored inline → use the array form.** `nika check`
> warns (`one-obvious-way`) when an interpolated value lands in a string
> `command`. The string form stays first-class for genuine shell pipelines
> (`"cat x | grep y > z"`). That is what `/bin/sh -c` is for.

### Conformance

The engine MUST ·

- Run the STRING command via the OS shell (`/bin/sh -c` on Unix · `cmd /c` on Windows, OR a sandboxed equivalent) · run the ARRAY command via `execve` with no shell
- Capture stdout/stderr as configured
- Return exit code in `structured` capture mode
- **Fail the task on non-zero exit** (`NIKA-EXEC-001` · `process_error`) in
  `stdout` / `stderr` / `combined` capture modes (unless `on_error:` recovers ·
  [05](./05-errors.md)), **EXCEPT `capture: structured`**, where a non-zero
  exit is **data, not failure** · the task succeeds and `exit_code` is the
  workflow's to branch on (bind `with: { code: "${{ tasks.test.output.exit_code }}" }`,
  then `when: "${{ with.code != 0 }}"`) ·
  the one-obvious-way split · default modes for « must succeed » · structured
  for « inspect the outcome »
- **`ok_exit` names the exits that succeed, in every mode** · an exit it does
  not list fails the task `NIKA-EXEC-001`, the structured capture included, so
  « keep stdout, stderr and the code, and stop on a failure » is one field, not
  a `nika:jq` and a `nika:assert` after every call · an exit it lists settles
  as success with its output (`exit_code` tells them apart under
  `structured`)

---

## `invoke:` · builtin or MCP tool call

Call a builtin (`nika:` namespace) or an MCP tool (`mcp:` namespace). The result is the tool's response.

### Tool reference grammar (canonical)

```
<namespace>:<path>          one colon introduces the namespace · `/` separates the path

nika:fetch                  builtin · HTTP + extraction (used to be a verb)
nika:write                  builtin · flat name
nika:connectome/recall      builtin · grouped path
mcp:browser/navigate        MCP · server `browser` · tool `navigate`
mcp:postgres/query          MCP · server `postgres` · tool `query`
mcp:my-server/do_thing      MCP · server names admit kebab-case · tools admit snake_case
mcp:files/files.read        MCP · server `files` · tool `files.read` · a `.` is part of the tool name
```

The `mcp:` form **requires the slash**: `mcp:postgres` alone (no tool) is a
parse error (`NIKA-PARSE` · `validation_error`) · server segment
`[a-z0-9][a-z0-9-]*` (a digit-initial name such as `21st` is legal) · tool
segment `[A-Za-z0-9_.-]+`, the characters MCP recommends for a tool name
(tool names are the MCP server's to define). A tool segment holds no `/`,
and nothing escapes one: the first `/` ends the server name, and a tool
whose name holds a `/` cannot be named. A tool segment outside that set
(`mcp:files/café`, `mcp:files/search~v2`) is a parse error
(`NIKA-PARSE` · `validation_error`), though its server may list, and its
operator approve, such a tool
([§MCP approval and pins](#mcp-approval-and-pins-normative)). A workflow
names an MCP tool by its MCP name, never by the name a model sees: mapping
a tool's name to a route's function-name rule is the engine's business.

One rule everywhere · the **colon** marks the namespace boundary (exactly once),
the **slash** separates the path within it. No `::`, and no `.` in place of
either: `nika.fetch` names no namespace. A `.` appears only inside an MCP tool
name, as a character of that name (`mcp:files/files.read` names the tool
`files.read`). Globs are clean · `nika:*` · `nika:connectome/*` ·
`mcp:browser/*`.

**The namespace set is CLOSED at v1** · `nika:` and `mcp:` are the only two ·
any other namespace (`custom:thing` · `x:tool`) is rejected at parse time
(`NIKA-PARSE` · `validation_error`). A third namespace would be an additive
spec minor. It never appears silently.

### Builtin call

```yaml
read_config:
    invoke:
      tool: "nika:read"
      args:
        path: "./config.yaml"
```

See [stdlib/builtins-v0.1.md](../stdlib/builtins-v0.1.md) for the canonical builtin list (<!-- canon:builtins -->30<!-- /canon --> builtins in v0.1).

> **Grouped paths are grammar-legal · v0.1 ships none.** The reference
> grammar admits `nika:<group>/<tool>` (the `nika:connectome/recall`
> illustration above is the reserved FUTURE shape), but the v0.1 builtin
> set contains only flat names · a grouped `nika:` path is rejected against
> the closed 23 set today (`NIKA-INVOKE-001`). The seam exists so the
> Connectome tools land additively · zero workflow-shape change.

### MCP call

```yaml
query_db:
    invoke:
      tool: "mcp:postgres/query"
      args:
        sql: "SELECT * FROM users WHERE id = $1"
        params: ["${{ inputs.user_id }}"]
```

The MCP server `postgres` must be configured in the engine's MCP server registry.

### MCP approval and pins (normative)

A server the registry names is called only once its operator has
approved it. Approval reads the server's tool list and writes its
**pins**, committed with the project:

- per server, its identity: the command and arguments of a server the
  engine starts, or the URL of a remote server in its normal form
  ([§Remote MCP servers](#remote-mcp-servers-normative));
- per tool, its definition as the server lists it, in exactly these
  fields: `name`, `title`, `description`, `inputSchema`,
  `outputSchema` and `annotations`. A tool's `_meta` and `icons` are
  not pinned: `_meta` may vary from one listing to the next and would
  read as drift, and icons are for display only.

Nothing is pinned on first contact. A call to a tool of a server that
was never approved, or to a tool outside its pins, is refused before
the server is started or reached (`NIKA-MCP-006`). Every connect
compares the server's identity and its live tool list with the pins:
a changed identity, a changed definition, or a tool added or removed
is drift, and the server is refused until its operator approves it
again (`NIKA-MCP-003`).

Approval is also kept on record outside the project. `nika mcp
approve <server>` records the server's entries in
`.nika/mcp_servers.json` and `.nika/mcp_pins.json`, the rest of both
files, and each file as it left it, and it records them only while
`.nika/mcp_servers.json` still holds the text it read before asking
or contacting anything. It contacts nothing when the operator's home
is not known or the record cannot be written. The record lives in the
engine's own folder in the operator's home
([10 §The engine's own folder](./10-authority.md#the-engines-own-folder-normative)),
one per project root, and only its owner can read or write it. A run
calls a server's tool only while all of these still match. A change
to the server's entry refuses that server. Any other change to either
file, or to the file itself (replaced, linked elsewhere, given another
hard link), refuses every server, and so does a record folder that
cannot be read. A run for which the operator's home is not known
refuses every server. The refusal (`NIKA-MCP-006`) comes before any
process starts or any request leaves, and the server's tools are not
offered. A project approved before the record existed approves each
server once more.

A server's tool list is read whole, page by page as the server
offers it (`nextCursor`), before anything is pinned or compared. A
list the engine cannot read whole is refused (`NIKA-MCP-002`), for a
server the engine starts as for a remote one, and nothing is pinned
from it and no call is made on that connect: a cursor the server
repeats, more pages, more bytes or more tools than the engine reads,
an entry that is not an object with a string `name`, or a name
listed twice, on one page or across pages. The bounds are the
engine's.

A tool's name is shown to the operator and kept in the pins. A name
is a string of Unicode scalar values; anything else is not a string
`name`. An empty name, a name holding a control character (general
category Cc), a `White_Space` character, a format character (general
category Cf) or a `Default_Ignorable_Code_Point`, each property taken
at Unicode 16.0, or a name longer than the engine's bound, is refused
the same way (`NIKA-MCP-002`), for every server, and nothing is
pinned. An engine refuses a name for its characters or its length on
exactly this set, no more; a name listed twice and a name that echoes
a credential are other refusals. The bound counts code points
(Unicode scalar values) and is at least 128, so a name MCP allows is
never refused for its length.
A server already approved that lists such a name fails to connect
until it renames the tool.

A name the listing admits may still fall outside the tool segment of a
reference ([§Tool reference grammar](#tool-reference-grammar-canonical)),
such as `café` or `search~v2`. The listing does not refuse it, so a
server that lists one such tool keeps its other tools: the tool is
approved and pinned like any other. A workflow cannot name such a tool,
and the engine offers it to no agent; approval says so, naming the
tool. A dotted name such as `files.read` is inside the tool segment,
and a workflow calls it as `mcp:files/files.read`.

When approving a tool, the operator may declare its **role**: that it
reads private data, that it sends data out of the machine, both, or
neither. A declared role sets the tool's legs for the lethal trifecta
(`NIKA-SEC-009`, [05](./05-errors.md)): a role that reads private data
arms the private-data leg, and a role that sends data out arms the
external-egress leg. A declared role the engine cannot read counts as
both legs, failing closed. With no role declared, a tool arms neither
leg of its own, except on a remote server. On a remote server a
declared role decides only the private-data leg, since a remote call
is always external egress and untrusted ingress
([10 §connections](./10-authority.md#connections-carry-private-data-normative)).
Every `mcp:` tool stays untrusted ingress, whatever its role.

*(Residual, 2026-12-04 · `nika 0.126.1` — the reference engine pins a
stdio tool's `name`, `description` and `inputSchema` only, so a change
in any other pinned field is not drift there.)*

### Remote MCP servers (normative)

The engine's MCP server registry may name a server by a URL instead of a
command the engine starts. The engine reaches such a **remote server**
over the network. The rules below bind every `mcp:` call to one: an
`invoke:` of one of its tools, and each call an `agent:` loop makes to
one through its whitelist. The tool reference grammar, `permits.tools`
and [§the cost of an MCP call](#the-cost-of-an-mcp-call-normative) do
not change.

- **The transport.** A remote server is reached over the MCP Streamable
  HTTP transport only, at protocol revision `2025-11-25` only. A server
  that answers `initialize` with any other revision is refused with
  `NIKA-MCP-001`, which names the revision asked and the revision
  answered. The deprecated HTTP+SSE transport is never spoken and never
  probed for: a server that offers only it fails `initialize` with
  `NIKA-MCP-001`.
- **The URL.** The URL is `https`. Plain `http` is admitted only on an
  exact loopback host (`localhost`, a `127.x.y.z` literal or `::1`),
  reached under the exact-loopback declassification a `nika:fetch`
  follows
  ([01 §permits](./01-envelope.md#permits--optional--the-declared-capability-boundary)).
  The host is a domain name or an exact loopback host, never any other
  IP literal and never a name under `.localhost` (it resolves to
  loopback without being the exact loopback host). The URL never
  carries userinfo, a query or a fragment: a
  credential reaches a server only through a connection.
- **A connection, or none.** A registry entry may name a project
  [connection](./01-envelope.md#the-projects-connections--connections-normative)
  that authenticates the server. With none, the server is reached with
  no credential. With one, the project file of the workflow that makes
  the call declares that connection, the connection declares an `mcp`
  presentation, its `headers:` set none of the headers the MCP
  transport owns (`Mcp-Session-Id`, `MCP-Protocol-Version`, `Accept`,
  `Content-Type`, names compared case-insensitively with `_` read as
  `-`), and the URL's origin (scheme, host and port, the host read by
  the WHATWG host parser) equals the origin of the connection's base
  URL. The URL's path need not keep the base path.
- **A refused entry.** An entry is refused before any request, with
  `NIKA-MCP-007`, when its URL breaks the rules above, when it names a
  connection the project does not declare or one that declares no
  `mcp` presentation, when that connection's `headers:` set a header
  the MCP transport owns, when its URL's origin is not its
  connection's, or when it binds a catalog entry for its price
  ([§the cost of an MCP call](#the-cost-of-an-mcp-call-normative)) whose
  remote URLs do not include its URL: a paid server never reads as a
  free one.
- **Authority.** A call to a remote server needs the tool grant in
  `permits.tools`, as every `mcp:` call does, and a `net` effect on the
  server's host. That effect is judged against `permits.net.http` by
  `nika check` and again at every request, by the law a `nika:fetch` to
  that host follows: a host outside the boundary is `NIKA-SEC-004`, the
  bare `*` admits a server with no connection, and the SSRF floor
  applies beneath, as for a fetch. A server bound to a connection
  needs an entry equal to the connection's base host, and the bare `*`
  does not count (`NIKA-AUTH-012`,
  [10 §connections](./10-authority.md#connections-carry-private-data-normative)).
  `nika check --infer-permits` prints the effect ([10](./10-authority.md)).
- **The credential.** A server authenticates only through the connection
  its registry entry names. The connection's `mcp` presentation and its
  literal `headers:` ride every request the engine sends to the server,
  and only to the connection's origin. A workflow value never
  authenticates a server. A credential that does not resolve fails the
  call before any request, with `NIKA-VAR-001`, and the engine masks
  the credential wherever it would appear, as for a connection fetch
  ([stdlib §`nika:fetch`](../stdlib/builtins-v0.1.md#nikafetch)). The
  engine performs no authorization flow: a `401` or `403` answer, at
  `initialize` or on a call, is `NIKA-MCP-001` and is never transient.
  The error names the authorization the server asked for and the engine
  does not perform, and the engine follows no URL that answer names.
- **The echo scan.** What a server bound to a connection sends is
  scanned for the credential with the echo scan of a connection fetch.
  - When the operator approves the server, and on every connect, the
    scan covers every string the engine pins or hands to a model: every
    string of each tool's pinned fields (`name`, `title`,
    `description`, `inputSchema`, `outputSchema` and `annotations`),
    object keys included, and the `instructions` and `serverInfo` of
    the `initialize` result. A hit is refused with `NIKA-SEC-019`
    whatever `on_echo` says, nothing is pinned from it, and no call is
    made on that session: the pins are committed with the project, and
    a model would read the credential.
  - On a call, the scan covers the tool result, its structured content
    with its keys, and the text of a tool error or of a protocol error.
    A hit follows `on_echo`: it is masked, or it fails the call under
    `on_echo: fail` (`NIKA-SEC-019`), as for a connection fetch.
- **No redirect.** The engine follows no redirect: a `3xx` answer is
  `NIKA-MCP-001` at `initialize` and `NIKA-MCP-002` on a call.
- **What a server asks.** The engine declares no client capability. It
  answers a `ping` a server sends, and answers every other server
  request with the JSON-RPC error `-32601` (method not found): sampling,
  elicitation and roots are never served. A call admits at most 8
  server requests; past that it fails with `NIKA-MCP-002`. A
  notification a server sends (progress, logging) is ignored: it never
  reaches a workflow, a model or a pin. The engine opens no GET stream
  and never resumes a broken stream.
- **A request that has left is never sent again.** Once a call's
  request has left, the engine never retries the call on its own: the
  call may have had its effect. A transport failure after the request
  was sent (the stream closed before the response, a response past its
  bound, malformed SSE, too many server requests, a `404` to a call
  that carried the session id, a redirect on the call) is
  `NIKA-MCP-002` and is not transient, and the record of a
  stopped call says the request was sent and its result is unknown.
  Only a failure before any byte of the request was sent may be
  transient, under the [retry policy](./05-errors.md#retry-policy).
  This rule binds a remote server; the failure class of a server the
  engine starts stays the engine's to assess.
- **Sessions.** Every new session with a remote server is a connect:
  the first `initialize`, and a new `initialize` after the session
  expires, after a `404` to a request that carried the session id, or
  after a reconnect. A call whose request got a `404` that way fails
  with `NIKA-MCP-002`, not transient, and is not sent again: the next
  call opens a new session, which is a connect. On every connect the
  engine verifies the pins and scans the definitions, as above, before
  any call on that session. An `Mcp-Session-Id` is sent only to the
  URL that issued it, never to another registry entry on the same
  origin, and is never kept from one run to the next. When a session
  expires is the engine's choice.
- **One request at a time per server.** A server's session has one
  request in flight at a time, in a deterministic order. Calls to
  different servers may run in parallel.
- **Pins.** A remote server is approved and pinned under
  [§MCP approval and pins](#mcp-approval-and-pins-normative). Its
  identity is its URL only, compared in its normal form, the WHATWG
  URL serialization: a host's letter case, a default port written out,
  or an empty path written as `/` is not drift, and any other change of
  URL needs a new approval. The connection an entry names is the
  operator's local grant, not identity, as a stdio server's network
  setting is not. Every connect verifies the live tool list against the
  pins: a credential that changes the tools a server serves is drift
  (`NIKA-MCP-003`), and a call to a tool outside the pins is refused
  (`NIKA-MCP-006`).

*(Residual, 2026-12-04 · `nika 0.126.1` — the reference engine refuses
every registry entry that names a URL, when approving it and when
calling it, so it reaches no remote server. The law is the target.)*

### The cost of an MCP call (normative)

This section reads `mcp:` calls only: the call an `invoke:` task makes,
and each call an `agent:` loop makes through its tool whitelist. What an
`exec:` or a builtin's own network call costs is not read here.

What an MCP call costs is read from a sourced price, never from the call
itself. A price binds to the identity of the server the call resolves to,
the catalog entry the engine's MCP registry binds that server to, never
to the alias a workflow writes in `mcp:<server>/<tool>`: that segment is
the operator's registry name. Each `mcp:` call takes exactly one of four
readings. An engine judges them in this order, and the first that applies
is the call's reading:

| Reading | When | What a spend surface says |
|---|---|---|
| **local** | the engine runs the server in a jail it enforces with no network grant | `unpriced`: the operator's compute, never « free », even with a sourced price of zero · the task's journal frame names `cost_unpriced: local_tool`, as the keyless voice of `nika:tts_generate` names `local_model` |
| **priced** | the engine's price data holds a non-zero price per call for the tool, with its source and the date it was read | the price for each request sent, a retried one included · before the run, a floor (`≥`) |
| **declared free** | the engine's price data holds, with its source and date, a price of zero for the tool | zero, with its source and date: a proven zero |
| **unpriced** | any other call, a call to a remote server included | `unpriced`, never zero |

A server that can reach the network is never local.

The figure an MCP tool reports about itself (a `cost_usd` in its
`structuredContent`, or any other part of its result) is the server's
word, not a price. An engine MUST NOT count it as spend, in a run's cost
total, in an `agent:` loop's spend or against a cost cap. It stays data:
an `invoke:` task's output carries it unchanged, and in an `agent:` loop
the tool result reaches the model unchanged.

An engine that enforces a cost cap MUST refuse, with the engine's budget
refusal, a call that reads **unpriced**, as for an unpriced `infer:`, and
a call that reads **priced** whose price the cap cannot admit, as for a
draw ([§Harness images](#harness-images--images-normative)):

- a literal `invoke:` of a tool that reads unpriced refuses the run
  before any task runs. A literal `invoke:` whose price the cap cannot
  admit when its turn comes is not sent: the task fails with the
  engine's budget refusal, a `budget_error` (`failure` · `verb_error`),
  and the run stops as when its spend reaches the cap: a task not yet
  started settles `cancelled` (`budget`), and work in flight completes
  and is counted ([13](./13-outcomes.md));
- a call an `agent:` loop makes that reads unpriced, or whose price the
  cap cannot admit, is refused before its request is sent, and nothing
  is sent. The refusal fails the task with `NIKA-AGENT-008`, a
  `budget_error` (`failure` · `verb_error`), as an `agent:` loop whose
  budget runs out does, the last assistant message preserved at
  `error.details.partial_output`: a cost cap is never fed back to the
  model as a tool error.

Each request, a retried one included, is judged before it is sent. A
**local** call and a **declared free** call are admitted under a cap,
and a local call counts unpriced, as a local model does. How a cap counts
what it leaves while calls are in flight is engine data. The price data
is engine data, not language surface, as every rate is
([07 §the spend-honesty law](./07-conformance.md#the-spend-honesty-law--normative--cost-and-energy-alike)).

**What the record of a call says** (additive). The terminal frame of an
`invoke:` task that calls an `mcp:` tool carries the call's spend under
its reading, as fields of the frame beside its `output`, never read from
the output. A **priced** call carries `cost_usd`, its price per call
times the requests sent, a retried one included, and a **declared free**
call carries `cost_usd: 0`, a proven zero. Either carries three markers:
`cost_basis: catalog_price_x_calls`, the origin of the figure;
`cost_as_of`, the date the price was read from its source (`YYYY-MM-DD`);
and `mcp_catalog`, the id of the catalog entry the server is bound to. A
**local** call carries `cost_unpriced: local_tool` and an **unpriced**
call `cost_unpriced: missing_catalog_price`, with no `cost_usd` and none
of the three markers: absent, never zero. A call none of whose
requests was sent carries no spend field. A run's cost total keys the
spend by the call's tool, `mcp:<server>/<tool>` as the workflow writes
it, in `cost_by_source` ([17](./17-trace.md)). The priced and declared
free calls an `agent:` loop makes join the task's spend on its terminal
frame, as a draw's do. A local or unpriced call an `agent:` loop makes
leaves the task's spend unpriced, its frame naming `cost_unpriced`
(`missing_catalog_price` before `local_tool`); an `agent:` frame carries
none of the three markers.
*(Residual, 2026-12-09 · `nika 0.127.0` — the reference engine ships no
MCP price, so no call reads priced or declared free. It admits an
`unpriced` MCP call under a cost cap, counts it outside the total, and
names it before the run starts when its server is granted a network. The
law is the target.)*

### Fields

| Field | Required | Type | Notes |
|---|---|---|---|
| `tool` | yes | string | Tool identifier · `nika:<path>` OR `mcp:<server>/<tool>` |
| `args` | no | object | Tool arguments · schema is tool-specific |

### Conformance

The engine MUST ·

- Resolve the tool identifier to its implementation (builtin or MCP server)
- Reject unknown tools with a clear error
- Pass `args` to the tool · validate against tool's schema if known
- Return the tool's response as task output

---

## `agent:` · multi-turn agentic loop

Run an agentic loop · the model + a set of tools · iterating until completion or budget exhausted.

### Minimal

```yaml
research:
    agent:
      system: "You are a research assistant."
      prompt: "Research the topic · ${{ inputs.topic }}"
      tools: ["nika:fetch"]             # default-deny · grant explicitly
```

### Full

```yaml
research:
    agent:
      system: "You are a research assistant. Use tools to gather info."
      prompt: "Research the topic · ${{ inputs.topic }} · and produce a markdown brief"
      model: mistral/mistral-large-latest
      tools:                            # whitelist · default-deny (no tools if omitted)
        - "nika:fetch"
        - "nika:write"
        - "mcp:browser/*"               # all tools from browser MCP server
      skills:                           # Agent Skills · SKILL.md paths (agentskills.io shape)
        - ".agents/skills/nika-authoring/SKILL.md"
      max_turns: 20
      max_tokens_total: 100000
      temperature: 0.3
      schema:                           # optional · validate the final message as structured output
        type: object
        required: [findings]
        properties:
          findings: { type: array, items: { type: string } }
      # vision:                         # only when the task's route is a seat (protocol: acp) · §Reference images
      #   - source: file                # a read · permits.fs.read admits the path
      #     path: "./refs/diagram.png"
```

### Fields

| Field | Required | Type | Notes |
|---|---|---|---|
| `system` | no | string, or `{ file: <path> }` | System prompt · or the text of a project file ([§Project files](#project-files---file--normative)) |
| `prompt` | yes | string, or `{ file: <path> }` | Initial user message (same field name and forms as `infer:` · consistent) |
| `model` | no | string | Override workflow default · `<provider>/<name>` |
| `access` | no | object | The task's own route, in the closed shape of `run.access` · it replaces the run's whole, never merged with it · absent, the run's ([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative)) |
| `reasoning` | no | object | `{ effort }` · the native effort asked of the task's route, in the shape of `run.reasoning` · a task with its own `access:` and no `reasoning:` asks for none ([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative)) |
| `tools` | no | array | Tool whitelist · glob patterns · **default-deny** · if absent the agent gets NO tools (pure conversation · least-privilege). Grant explicitly. |
| `skills` | no | array | [Agent Skill](https://agentskills.io) file paths (each an agentskills.io-shape `SKILL.md`) · **explicit static paths only** — no globs, no `${{ }}` templates (the `permits:` explicitness law) · loaded at **compose time**, **inside `permits.fs.read`** (the text reaches the model), and injected into the system context (§Agent Skills below) |
| `max_turns` | no | integer | Loop limit · default 10 |
| `max_tokens_total` | no | integer | Cumulative token budget · default engine-configurable |
| `temperature` | no | number 0-2 | Sampling temperature |
| `schema` | no | object, or `{ file: <path> }` | raw JSON Schema, inline or kept in a project file ([§Project files](#project-files---file--normative)) · validates the agent's **final message** as structured output (same contract as `infer.schema:` · the out-of-core hatch — the typed door is `returns:` · [09](./09-types.md)) · `.output` becomes the matching object |
| `images` | no | object | `{ save?: <path> }` · makes the images an agent application delivered during its turn (on the session, or in its session folder) a value of the task, and with `save:` writes them in the project ([§Harness images](#harness-images--images-normative)) · a task whose route is a seat (`protocol: acp`) only · `.output` becomes `{ message, images }` |
| `vision` | no | array | Reference images sent with the first prompt · each `{ source: file, path: <path> }`, a read inside `permits.fs.read` whose path names one file · 1 to 8 entries, each of that closed shape · a task whose route is a seat (`protocol: acp`) only · `source: url` is admitted by the shape and refused on every route (`NIKA-INFER-006`) ([§Reference images](#reference-images--vision-normative)) |

### Loop semantics

The agent loops · model response → if tool calls present, execute tools → feed results back to model → repeat. The loop terminates when ·

1. Model returns a final response with no tool calls **and the effective
   whitelist does not grant `nika:done`**, OR
2. `max_turns` reached, OR
3. `max_tokens_total` exhausted, OR
4. A tool returns the canonical completion sentinel `nika:done` (the builtin tool · see [stdlib/builtins-v0.1.md](../stdlib/builtins-v0.1.md))

When the effective whitelist grants `nika:done` (including through a glob,
after applying exclusions), a text-only response MUST NOT complete the task.
The engine MUST preserve that assistant turn and ask the model to continue
using tools or call `nika:done` to finish. The next request MUST fit the
existing turn and cumulative-token budgets; exhausted budgets retain their
`NIKA-AGENT-001` / `NIKA-AGENT-002` failures and partial output. This
continuation is not a schema-repair attempt. A task without the sentinel
grant retains natural text completion, including at a budget boundary.

Runtime fixtures: `agent/004-text-with-done-exhausts-turns`,
`agent/005-text-without-done-completes`, and
`agent/006-text-with-done-exhausts-tokens`.

`nika:done` is **valid only inside an `agent:` loop's tool whitelist**: it is
the loop-completion sentinel. Calling `nika:done` from a standalone `invoke:`
task (outside any agent loop) is an error (`NIKA-BUILTIN-DONE-001`). The
sentinel has no meaning without a loop to terminate. `nika:done` accepts an
optional **`result:`** arg (any JSON value) · when present the task's
`.output` is that value (and `schema:` validates IT) · when absent `.output`
is the final assistant message (string).

The agent may also grant itself **`nika:compose`**, a second loop-only
builtin (also valid ONLY inside an `agent:` whitelist · standalone is
`NIKA-BUILTIN-COMPOSE-001`). It lets the model **self-check a workflow it is
drafting**: pass a `workflow_yaml` string and receive the in-memory static
report (Core conformance, secret-flow and capability-escape counts, and a
termination/cost certificate summary). `valid` reports parsing and Core
conformance only: child files are not read, composition is not resolved, and
execution is not admitted. Check the saved file and its children through the
file-aware `nika check` before claiming it is ready to run. The intrinsic
**never executes** the draft; running it remains a separate, gated decision.
The teaching shape is
[`examples/15-compose-self-check.nika`](../examples/15-compose-self-check.nika)
(`nika:done` first so `mock/echo` closes at turn one). See
[stdlib/builtins-v0.1.md](../stdlib/builtins-v0.1.md) §`nika:compose`.
Do not confuse this loop intrinsic with parent→child composition
(`invoke: { workflow: "./child.nika" }` · [14](./14-composition.md) · lesson 10).

**Termination outcomes (normative)** ·

- Case 1 or 4 (natural completion · `nika:done`) → `status: success`.
- Case 2 (`max_turns` reached) → **`status: failure`** · `NIKA-AGENT-001` ·
  `budget_error` · the last assistant message is preserved at
  `error.details.partial_output` (a budget that runs out did NOT produce the
  asked-for result: failing loudly beats returning an unfinished answer ·
  recover the partial explicitly via `on_error:` if it is acceptable).
- Case 3 (`max_tokens_total` exhausted) → same shape · `NIKA-AGENT-002`.
- A final response (case 1) that the provider cut at the turn's output cap (`max_tokens`) is not a completion → same shape · `NIKA-AGENT-006` · the cut message at `error.details.partial_output` (the rule of `NIKA-INFER-005`).
- A cost cap that refuses an `mcp:` call the loop makes, one that reads unpriced or whose price the cap cannot admit → same shape · `NIKA-AGENT-008` · nothing is sent ([§the cost of an MCP call](#the-cost-of-an-mcp-call-normative)).

**Tool-call errors inside the loop are fed back, not fatal** · a failing tool
call returns its typed error to the MODEL as the tool result (the standard
agentic convention: the model sees the failure and adapts) · the loop
continues against its budgets. Two exceptions **fail the task
immediately** · a `security_error` (whitelist violation `NIKA-SEC-002` ·
blocklist · a `draw:` reference outside `permits.fs.read`, `NIKA-SEC-004`):
security boundaries are not negotiation material for a model; and a cost
cap's refusal of an `mcp:` call that reads unpriced or whose price the
cap cannot admit, or of a `draw:` call that reads
unpriced or that the cap cannot admit (`NIKA-AGENT-008` · `budget_error` ·
[§the cost of an MCP call](#the-cost-of-an-mcp-call-normative) ·
[§Harness images](#harness-images--images-normative)).

### Tool whitelist · glob semantics

The `tools:` whitelist uses **gitignore-style globs** for matching ·

```yaml
tools:
  - "nika:read"                  # exact match
  - "nika:*"                     # any nika builtin
  - "mcp:browser/*"              # any tool from the `browser` MCP server
  - "mcp:postgres/query"         # exact match · postgres query only
```

Match rules (canonical) ·

- `*` matches any sequence of characters EXCEPT the path separator `/` (so `mcp:*` matches no MCP tool, since every `mcp:` id holds a `/`, and `nika:*` does not match `nika:connectome/recall`)
- `.` is an ordinary character, never a separator (so `mcp:files/*` matches `mcp:files/files.read`, and `mcp:files/files.*` matches `mcp:files/files.read` but not `mcp:files/read`)
- `**` matches any sequence, `/` and the namespace colon included (rare · use sparingly · a bare `**` matches every tool of every namespace)
- The namespace colon is never crossed by `*` (so `nika:*` never matches an `mcp:` tool)
- Order matters · later rules override earlier rules
- Negation via `!` prefix · `tools: ["mcp:browser/*", "!mcp:browser/navigate"]`

A v0.1-compliant engine MUST implement these glob semantics canonically · NOT engine-specific. This is a portability invariant.

The task output is the final model response.

### Agent Skills · `skills:`

The `skills:` field makes the agent a **consumer** of the
[Agent Skills](https://agentskills.io) format — the same `SKILL.md` shape
`nika init` already produces. Each entry is an **explicit file path** to a
skill file: a markdown document opening with a YAML frontmatter block
(`---` fences) that carries a non-empty `name` and `description`; the
markdown body after the closing fence is the skill's instructions. Other
frontmatter keys (`license` · `metadata` · client-specific fields) are the
skill author's surface — a consumer MUST tolerate them.

```yaml
review:
    with:
      diff: ${{ tasks.diff.output }}    # the binding is the edge · the body reads the local name
    agent:
      system: "You are a code reviewer."
      prompt: "Review the diff · ${{ with.diff }}"
      skills:
        - ".agents/skills/code-review/SKILL.md"
        - "docs/skills/security-pass/SKILL.md"
      tools: ["nika:read"]
```

**Resolution (normative)** · paths are **static** — no globs, no
`${{ }}` templates (the same explicitness law as `permits:`; a template
or a glob in a skill path is a parse-time `NIKA-AGENT-003` — it can
never resolve). Relative paths resolve from the **directory of the
workflow file that names them**, exactly like a composed `workflow:`
child target ([14](./14-composition.md)) — never from the working
directory (`nika check sub/wf.nika` run from the repo root reads
`sub/skills/…`, whatever the operator's cwd). The files are read at
**compose time** — before the run starts, by the composition layer,
never mid-loop by the runtime.

**Skill reads are INSIDE `permits.fs.read`.** A skill file is not
program text the way a composed child is: a child's *effects* are
re-judged under the parent's boundary and its text goes nowhere, while
a skill's *text* is carried into the model's context — a file read whose
bytes reach a destination, the same class as `nika:read`. So the path
as written must be admitted by the workflow's declared read boundary
(the lexical `permits.fs.read` match every fs effect uses):

| the workflow declares | a `skills:` entry is | code |
|---|---|---|
| no `permits:` block at all | an effect under an absent block · zero authority | `NIKA-AUTH-006` |
| a `permits:` block whose `fs.read` does not admit the path | outside the declared boundary | `NIKA-SEC-004` |
| a boundary that admits the path · the file is missing or unreadable | unresolvable at compose time | `NIKA-AGENT-003` |
| a boundary that admits the path · the file is not a valid Agent Skill | resolvable, malformed | `NIKA-AGENT-004` |
| a boundary that admits the path · a well-shaped `SKILL.md` | admitted · injected | — |

The boundary is judged **before** the read: an ungranted path is never
opened, so the refusal cannot leak whether the file exists or how its
first line is shaped. (Measured on the shipped 0.108.0, 2026-08-12:
under `permits: {}` — the declared zero — a skill path of `/etc/hosts`
was read and the engine reported on its content while the permits and
trifecta rungs stayed green. The earlier text of this paragraph, «
skill reads are outside `permits.fs` », was the sentence that
authorized it; it is retired here.)

**Injection (normative)** · the resolved skills join the agent's system
context as ONE deterministic section, appended after the authored
`system:` (or standing alone when `system:` is absent) ·

```text
<authored system>

## Skills

### <frontmatter name>

<frontmatter description>

<markdown body · trimmed>
```

— one `###` block per skill, in `skills:` source order. Same inputs,
same bytes (provider-cache-friendly · reproducible transcripts).

**check≡run** · `skills:` is fully validated statically. `nika check`
fails a workflow whose skill paths lie outside the declared read
boundary (`NIKA-AUTH-006` under an absent block · `NIKA-SEC-004` under
one that does not admit the path), do not resolve (`NIKA-AGENT-003` ·
the file is missing/unreadable · a template or glob) or whose files are
not valid Agent Skills (`NIKA-AGENT-004` · no/unterminated/non-mapping
frontmatter · missing/empty `name` or `description`) — see
[05-errors.md](./05-errors.md). A run refuses on the same findings
before any token is spent. The skill TEXT also joins the referencing
task's resume identity: editing a `SKILL.md` re-runs the task (the same
law as an edited prompt — a resume never serves output produced under a
different skill).

### Reference images · `vision:` (normative)

An `agent:` task that runs on an agent application's seat
(`protocol: acp`, in the task's own `access:` or else in `run.access` ·
[01 §run](./01-envelope.md)) can send the application images to look at.
`vision:` takes the entries of
`infer.vision` ([§Vision inputs](#vision-inputs--vision-normative)) in a
closed shape: a list of `{ source: file, path: <path> }` entries. The images
go with the first prompt ·

```yaml
draw:
    agent:
      prompt: "Draw a red paper boat in the style of the attached image."
      vision:
        - source: file
          path: "./refs/style.png"      # read by the engine · its bytes reach the application
      images:
        save: "./out/boat.jpg"          # optional · the drawing, written by the engine
```

```yaml
permits:
  fs: { read: ["./refs/**"], write: ["./out/**"] }   # the reference is a read · the drawing a write
```

- **A read inside `permits.fs.read`.** Each `source: file` entry is a read
  whose bytes reach the agent application, the class of `nika:read` and of an
  `infer:` `vision:` file. The table and the timing of
  [§Vision inputs](#vision-inputs--vision-normative) apply unchanged: under an
  absent `permits:` block the entry is `NIKA-AUTH-006`, and outside a declared
  `fs.read` it is `NIKA-SEC-004`. A path check can judge
  ([10 §The values check can judge](./10-authority.md#the-values-check-can-judge-normative))
  is judged at check, and so is any form under an `fs.read` that admits no
  path. Any other form is judged at run, before the file is opened. A
  granted file that cannot be read fails
  `NIKA-BUILTIN-READ-001` (no file at the path) or `NIKA-BUILTIN-READ-002`
  (any other read failure). Every file is judged and read before the session
  opens. At run, each read's decision, allowed or refused, writes one
  `permit_checked` frame (plane `fs` ·
  [10](./10-authority.md#the-effect-vocabulary-normative--closed)).
- **One entry, one file.** A path names one file: it is never expanded as a
  glob, and a `*` in it is a character of the file's name. Resolved, no
  component between the project root and the file is a symbolic link (for a
  granted file outside the project, no component of its path is): a link
  there fails the task `NIKA-FILE-001` before the file is read, as it fails
  a project file ([§Project files](#project-files---file--normative)). An
  entry listed twice is read twice, sent twice, and counts twice toward the
  limits. Each attempt of a `retry:` reads and judges every file again.
- **Reads, not writes.** `vision:` reads under `fs.read`; `images: { save: }`
  writes under `fs.write` ([§Harness images](#harness-images--images-normative)).
  A task may declare either or both. An `fs.write` grant never admits a
  reference image, and the same-path law (`NIKA-SEC-012`) judges writes only.
- **The shape.** Each entry names its `source:`. A `source: file` entry holds
  `path:` and no `url:`; a `source: url` entry holds `url:` and no `path:`;
  neither is empty, and no entry holds another key. The list holds 1 to 8
  entries. An empty list, a longer one, or an entry outside this shape is
  refused at parse (`NIKA-PARSE`), before any path is judged. The schema
  admits `source: url`, and every route refuses it today (see "A seat's
  field").
- **The limits.** Each file holds at most 6 MiB, and the files of one task
  at most 8 MiB together. Under `for_each`, the limits apply to each item's
  task on its own. The type is read from the bytes, never from the
  extension, and must be PNG, JPEG, GIF or WebP. A file past a limit, or of
  another type, is a request the route cannot carry as written: the task
  fails `NIKA-INFER-006` before the session opens, and nothing is sent.
  `NIKA-INFER-006` is not transient, so a `retry:` that does not name it in
  `on_codes:` does not retry it.
- **What is sent.** The engine sends the bytes it read, unchanged, as image
  content after the prompt's text, in list order. Each attempt opens its own
  session and sends them with its first prompt. A repair prompt on the same
  session does not send them again.
- **A seat's field.** Two refusals are requests the chosen route cannot
  carry as written: each names `NIKA-INFER-006`, the code of these vision
  refusals, and comes before any prompt. On a route without a seat (the
  engine's own loop over an API or local model), `vision:` is refused before
  the first request, because that loop has no session to send the images
  to. On a seat, a `source: url` entry is refused before the session opens,
  because Nika never fetches the image and the application would. `check`
  refuses both when the file declares the task's route, in the task's own
  `access:` or else in `run.access`, and on each alternative of that
  selection's `fallback:` list, judged as if it were the selection:
  `protocol: api` is the engine's own loop, and `protocol: acp` a seat.
  With no protocol declared, the
  route resolves at launch: `check` judges the route it resolves, and the
  run refuses before the first request. A seat whose application does not
  advertise image prompts when the session starts (ACP `initialize`) refuses
  the task there, before the first prompt, with `NIKA-INFER-001`: a session
  that does not advertise what the file asks keeps that code, as in
  [01 §run.access](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative).
- **Provider egress.** The entries are part of what the task sends. A secret
  in a `vision:` entry is the `agent` sink's leak (`NIKA-SEC-006`) unless its
  `egress:` sanctions `{ to: "agent" }`, exactly as a secret in the prompt is
  ([01 §egress](./01-envelope.md#egress--optional--sanctioned-destinations-declassification)).
  Untrusted content that picks a path picks what the application sees, so the
  task's output carries it (`NIKA-SEC-009`), as a `nika:read` whose path it
  picks does. A `source: file` entry, whatever its path form, is also a
  private read of the agent's own: an agent whose `tools:` admit ingress and
  egress and that holds one holds the three legs of `NIKA-SEC-009` by itself
  ([10 §The credited gate](./10-authority.md#the-credited-gate-normative)).
  The tools an application on a seat brings of its own (a shell, a web
  search) are outside this reading of `tools:`: the ruling on them is still
  owed, as it is for the order law.
- **Evidence.** Each image sent writes one `agent_vision_sent` frame
  ([17 §Agent vision records](./17-trace.md#agent-vision-records-additive)):
  its digest, size, type and dimensions, never its bytes. An attempt writes
  its frames only once every entry is read and within the limits and the
  seat has advertised image prompts; an attempt refused before that writes
  none. The width and height come from the image header and are absent when
  the header cannot be read; the type check applies all the same.
- **Not measured.** Whether a given application uses the images it receives,
  and the largest image its adapter takes, are not measured here. A seat may
  take less than these limits.

### Harness images · `images:` (normative)

An `agent:` task that runs on an agent application's seat
(`protocol: acp`, in the task's own `access:` or else in `run.access` ·
[01 §run](./01-envelope.md)) can receive the images the application generates
during its turn. `images:` makes those images
a value of the task, and `save:` writes them in the project, so a later task
reads the file the engine wrote instead of asking the application to copy one ·

```yaml
banner:
    agent:
      prompt: "Draw a 16:9 release banner for ${{ inputs.product }}, no text"
      images:
        save: "./out/release/banner.png"     # optional · the engine writes the received bytes
halftone:
    with:
      banner: ${{ tasks.banner.output.images[0].path }}
    invoke:
      tool: "nika:image_fx"
      args: { input: "${{ with.banner }}", out: "./out/release/banner-halftone.png", ops: [{ halftone: {} }] }
```

- **The value.** With `images:` set, `.output` is the object
  `{ message, images }`. `message` holds what `.output` holds without
  `images:` (the final message, or the object matching `schema:`). `images`
  lists the images in the order the session delivered them (an image the
  engine drew for the session is delivered when the engine answers its call ·
  `draw:` below), then those of its session folder (below), each
  `{ index, path, sha256, size_bytes, mime_type, width, height }`: `index`
  counts from 0, `path` is the path the engine wrote, the `save:` path as the
  workflow declares it after rendering, with its `-n` for image *n* (`null`
  without `save:`), and `sha256` digests the bytes received. A host path can
  appear in `path`, and in the trace's `saved_path`: a save declared as an
  absolute or `~` path is kept as declared. The trace masks every run secret
  in `saved_path`. `mime_type` is the type read from those bytes
  (`image/png` · `image/jpeg` · `image/gif` · `image/webp`), never the type
  the application declared with them or the extension of a file's name, and
  `null` for bytes of none of these types. `width` and `height` come from
  the image header, and are `null` when it cannot be read.
- **This session's bytes only.** An entry is an image whose bytes the engine
  received on this task's own session, during this attempt, an image it
  took from that session's own folder under the rule below, or an image it
  drew for that session (`draw:` below). An update
  addressed to another session is never this task's. A path the application
  reports (where it says it saved a copy, a folder of generated images that
  other sessions share) is a claim: the engine never opens it, never lists it
  as a value and never saves from it.
- **A session folder.** Some applications send no image bytes on the
  session: they write the images a session makes in a folder of their own,
  named by the session's id. The engine's route registry names such a folder
  for a route only when it holds the files of one session. Today one route
  has one: `antigravity`, whose folder is
  `.gemini/antigravity-cli/brain/<session id>/` under the application's
  home, the home directory its process runs with (its `HOME`). On the
  reference engine that is the user's own home, so the folder lies beside
  the user's own sessions with the application, and the confinement below
  is the only boundary between them. For a task that declares `images:` on
  that route, the engine takes the images of each attempt from that folder,
  under this rule and no other ·
  - *When.* After the attempt's last turn has ended (a repair turn
    included) and before the session is closed, and only when its turns
    ran. A turn ran when its prompt was answered with the stop reason
    `end_turn` and the route does not read that answer as a turn the
    application could not run: on the `antigravity` route, an `end_turn`
    that reports no `usage` counts is such a turn (its server answers that
    way when it could not run the turn, for a missing licence or a
    provider's quota, say). A turn answered with another stop reason
    (`max_tokens`, `max_turn_requests`, `refusal`, `cancelled`, or a word
    the engine does not know), a turn that failed, and a turn the task's
    `timeout:` stopped did not run either. Such a turn fails the task with
    its own code (the reference engine: `NIKA-AGENT-006` for `max_tokens`,
    `NIKA-INFER-001` for the other stop reasons and for a turn the route
    reads as not run), and that code wins: `NIKA-AGENT-007` is never the
    code of a turn that did not run. Under `save:` it is the code of turns
    that ran and left no image to save, of a delivery of more images than
    the save admits, and of a session id refused when the session opens
    (below).
  - *Which folder.* The id the application gives when the session opens is
    judged then, before the first prompt, as one path component: 1 to 128
    bytes of ASCII letters, digits, `.`, `_` and `-`, and neither `.` nor
    `..`. Under `save:`, an id of any other form fails the task
    `NIKA-AGENT-007` before any prompt, so no turn is spent; without
    `save:`, the turn runs and the folder is not read. No component of the
    folder's path below that home is a symbolic link, and the folder is a
    directory; otherwise the read is refused. A `.gemini` folder kept as a
    symbolic link (as a dotfiles manager may keep it) refuses every read
    this way: it fails closed. A folder that lists more than 512 entries
    refuses the read.
  - *Which files.* Just before the first prompt the engine lists the folder
    and notes the time; an absent folder lists as empty. Once the last turn
    has ended it lists the folder again. An entry is new when its name was
    not in the first listing and its modification time is not earlier than
    the noted time, both truncated to whole seconds. Both tests hold, since
    a file renamed into the folder keeps its time: an entry new by name only
    is stale, counted and never opened. Only the folder's own entries are
    read: a subfolder is never entered, a symbolic link is never followed,
    and an entry that is not a regular file, or a file whose link count is
    not 1, is skipped.
  - *How it reads.* For each listing, the one before the first prompt and
    the one after the turns, the engine opens the folder as a handle,
    following no symbolic link on any component of its path below the home,
    and lists it through that handle. It opens each entry it examines
    relative to the second handle, without following a link and without
    blocking, and judges on the opened file that it is a regular file, its
    link count and its size. It reads the first 12 bytes, and a file whose
    bytes start with no PNG, JPEG or WebP signature is skipped, unread past
    them. Otherwise it reads at most 6 MiB and one byte of it, and keeps
    exactly the bytes it judged.
  - *Which bytes.* A file is an image when its bytes are a complete PNG
    (from `IHDR` to `IEND`), JPEG (from its start marker to its end marker,
    with a frame header) or WebP (whose RIFF size field plus 8 is the file's
    length), of at most 6 MiB. Any other file is skipped and is no image of
    the task. The bytes are taken as read, never converted.
  - *Images the session already has.* A file whose SHA-256 equals that of an
    image the session delivered on this attempt is skipped as delivered, so
    a release that also sends the same bytes on the session gives each
    image once. A file whose SHA-256 equals that of an image the engine sent on
    this session (a `vision:` reference) is skipped as sent: a reference the
    application keeps in its folder is never returned as its output. Neither
    is an image of the task.
  - *How many, in which order.* The new entries are examined in the order of
    their modification times, then of their names, and the folder's images
    come in that order, after any image whose bytes the session delivered.
    Under `save:`, the read stops at the image that makes the delivery hold
    five, and the fifth-image law below refuses the delivery with
    `NIKA-AGENT-007` before any file is written. Without `save:`, the read
    stops once it has kept four images: the new entries left are counted as
    not examined and never opened, so a turn's work is never lost for an
    extra image.
  - *Fail closed.* A refused read, or a folder absent after the turn (an
    application version that moved it, say), gives no image, and the trace
    says why ([17 §Harness image folder reads](./17-trace.md#harness-image-folder-reads-additive)).
    Under `save:`, a task whose turns ran and was left with no image fails
    `NIKA-AGENT-007`, its message naming why; without `save:`, `images` is
    empty.
  - *The session's output, not a read of the task.* No `permits.fs.read`
    grant admits or refuses the folder, and reading it writes no
    `permit_checked` frame: the confinement above is its boundary. A `save:`
    writes these images under `permits.fs.write`, as it writes any other.

  No other folder of an application is ever opened. A folder that sessions
  share never is: where the `codex` application saves its images, for one.
- **An image tool the engine serves · `draw:`.** The `claude-code` seat,
  which brings no image tool of its own, can draw through the engine.
  `draw:` names a model
  of `nika:image_generate` and the most images the agent may draw on one
  attempt ·

  ```yaml
  banner:
    agent:
      prompt: "Draw a 16:9 release banner, no text"
      images:
        draw: { model: "openai/gpt-image-2", max: 2 }   # max · 1 to 4 · default 1
        save: "./out/release/banner.png"
  ```

  - *The shape.* `draw:` holds `model:`, required, a literal
    `<provider>/<model>` (never `${{ }}`) with a provider of
    `nika:image_generate` (`openai` · `gemini` · `xai` · `local` · `mock` ·
    [stdlib §image_generate](../stdlib/builtins-v0.1.md#nikaimage_generate--provider-backed-image-asset-generation)),
    and `max:`, an integer from 1 to 4, 1 when absent. Another key, another
    provider, a model that is not a literal, or a `max:` outside that range
    is refused at parse (`NIKA-PARSE`). `draw:` rides `images:`: on a route
    without a seat it is refused with it. The provider list is the one the
    builtin's registry row names (`canon/builtins.yaml`), and the workflow
    schema's pattern is projected from it.
  - *The seat it serves.* `draw:` is served on the `claude-code` seat
    alone. On any other route it is refused with `NIKA-INFER-006`, a
    request the route cannot carry as written: at check when the file
    declares the task's route (the `via:` of its own `access:` or else of
    `run.access`, whatever it names and whatever its `protocol:`, each route
    an input can pick and each alternative of its `fallback:` list judged as
    if written there), and before the first prompt otherwise. Among those routes, the engine's route registry names the
    ones whose application brings an image channel of its own: today
    `codex` (image bytes on the session) and `antigravity` (its session
    folder, above). A seat keeps one image path, so what a task can spend
    on images is read before it runs. A later minor may serve more seats,
    which adds to what a file may say.
  - *The tool.* On each attempt the engine serves the session one MCP
    server, named `nika_draw_` followed by 16 lowercase hexadecimal digits
    drawn for that attempt, so that no server the seat already has bears
    its name, with one tool, `draw_image`, whose arguments are
    `prompt` (a string, required), `size` (`WIDTHxHEIGHT` or `auto`) and
    `references` (a list of 1 to 8 paths). The engine names the server in
    `session/new` (`mcpServers`) as one HTTP server on the loopback
    interface, reached with a bearer that is fresh on each attempt and
    that no frame, event or diagnostic carries. A seat that did not
    advertise `mcpCapabilities.http` at `initialize`, or that answers the
    `session/new` naming the server with an error, fails the task with
    `NIKA-INFER-001` before the first prompt, as any session that does not advertise what
    the file asks. A later minor may add another way to give a seat the
    server, which adds to what a seat may take.
  - *The permission.* A `session/request_permission` is about the engine's
    own tool exactly when its `toolCall` carries
    `_meta.claudeCode.mcpServer.name` equal to the attempt's server name and
    `_meta.claudeCode.toolName` equal to `mcp__<that name>__draw_image`,
    the two keys the `claude-code` seat's adapter (`claude-agent-acp`, read
    at 0.81.1) sets on an ask about an MCP tool; an ask without both, or
    with another value, is any other ask.
    The engine answers an ask about its own tool with `allow_once`, and
    writes that ask's decision as
    a `permit_checked` frame with `plane: tool`,
    `gate: nika:image_generate`, `decision: allow` and a `why` naming
    `images.draw`, the rule that serves the tool, never a path or a prompt.
    Like every decision of the task's harness session, the frame carries
    the task's `attempt`, inside a `for_each` item its `iteration`, and the
    ask's `tool_call_id` when the ask named one, so the seat's row, with
    `asked: true`, joins it
    ([17 §Harness tool-call observations](./17-trace.md#harness-tool-call-observations-additive)).
    It changes no other answer: every other call the seat asks about is
    answered as it would be without `draw:`. Once the attempt is being
    stopped (its timeout, a cancelled run), an ask about the tool is
    refused as every ask is then, and its decision is written the same way
    with `decision: deny`.
  - *A call.* Each call runs `nika:image_generate` once with `n: 1` on the
    declared model, as the engine's own call of the builtin
    ([stdlib §image_generate](../stdlib/builtins-v0.1.md#nikaimage_generate--provider-backed-image-asset-generation)):
    its `generate` mode with the call's `prompt` and
    `size` (absent: the builtin's default), or, when the call names
    `references`, its `edit` mode with them as `images`. The engine keeps
    the bytes it receives and writes no file of its own and no manifest: a
    drawn image is written only by a `save:`. Bytes the provider returns
    that are none of PNG, JPEG, GIF or WebP, read from the bytes, fail the
    call and are never delivered. The call's result to the
    agent holds the image as MCP image content and one line of text naming
    its index in the task's `images`, never a path. The base64 bytes of the
    builtin's value never reach a trace frame: the drawn image is kept as a
    received image, its observation holding its digest and size. The
    call's `prompt` is
    sent as the agent wrote it: it is never read as an expression, and a
    `${{ }}` in it is text.
  - *References.* The references of a call are judged in the order the
    call names them, each first as a session path
    ([17 §Session paths](./17-trace.md#harness-image-requests-additive)),
    then against `permits.fs.read`, then read under the limits of
    [§Reference images](#reference-images--vision-normative) (6 MiB each,
    8 MiB for the call's references together), and must be PNG, JPEG or
    WebP, the type read from the bytes: the `edit` mode of
    `nika:image_generate` takes no GIF. Each read judged against
    `permits.fs.read` writes its `permit_checked` frame. A reference
    outside `permits.fs.read` is a security boundary: it fails the task at
    once with `NIKA-SEC-004`, its decision written as a `deny` frame and
    the call's record written, as every security boundary of a loop does
    ([§Loop semantics](#loop-semantics)). A reference that
    is no session path, is past a limit, or is of another type refuses the
    call before any request. No file is read past the judgment that stops,
    and nothing is drawn.
  - *The bound.* `max:` bounds the calls of the attempt whose request is
    sent, a repair turn included: a call the provider fails counts, a call
    refused before its request does not, the builtin's own refusal of
    its arguments or of a missing key included. Each call's record says
    which it was (`request_sent`,
    [17 §Harness image requests](./17-trace.md#harness-image-requests-additive)).
    A call past `max:` is refused, and nothing is drawn. Once the attempt
    is being stopped, a new call is refused and its record written; a call
    in flight is cut, its record written with status `failed` and
    `request_sent: true`, and it counts. A refused call, and a call the provider fails, return a tool
    error, and the turn goes on: the agent may answer without that image.
    The text of a tool error states the rule alone (a reference that is no
    session path, one past a limit, one of a type the edit mode does not
    take, a call the image model cannot take as written, a call past
    `max:`, a call after the attempt's stop, a provider that failed): it
    never holds a path the agent named or the engine resolved.
  - *Order and count.* A drawn image is delivered when the engine answers
    its call, so `images` holds it in delivery order with any image the
    seat sends on the session. The bound of a `save:` counts them all: a
    fifth image fails the delivery `NIKA-AGENT-007`, as below.
  - *Authority.* `draw:` carries the `tools` effect of
    `nika:image_generate`
    ([10](./10-authority.md#the-effect-vocabulary-normative--closed)):
    `permits.tools` admits that id, or the task is refused at check
    (`NIKA-AUTH-006` under an absent block · `NIKA-SEC-004` outside a
    declared one).
  - *Spend.* `check` prices a draw as it prices an `invoke:` of
    `nika:image_generate`: `max:` images at the model's per-image quote
    from the engine's catalog, each at the dearest size and quality the
    catalog bills the model at, since the agent picks the size at run, in
    the run's estimate. `max:` bounds one attempt: each attempt of a
    `retry:`, and each `for_each` item, counts its own. Under a cost cap, a
    draw call is admitted under the cap's admission rule
    ([07 §The spend-honesty law](./07-conformance.md#the-spend-honesty-law--normative--cost-and-energy-alike)): a call that reads unpriced, or
    whose quote the cap cannot admit, is refused before its request is
    sent, and the refusal fails the task with `NIKA-AGENT-008`, a
    `budget_error`, as an `agent:` loop's refusal of an unpriced call does
    ([§The cost of an MCP call](#the-cost-of-an-mcp-call-normative)): a
    cost cap is never fed back to the agent as a tool error. How the
    engine counts what the cap leaves while calls are in flight is engine
    data. A call's metered spend joins the task's spend on its terminal
    frame. Under a ceiling, a draw whose model the catalog does not price
    reads unpriced and refuses the run before any task runs, as a literal
    `invoke:` of a tool that reads unpriced does; a `local` model is
    admitted and counts unpriced, as a local model does.
  - *Provider egress.* The text of a call leaves the run for the image
    model's provider, as a call of a tool the seat brings would: the
    ruling on what a seat's agent sends stays owed, as for those tools
    ([§Reference images](#reference-images--vision-normative)). A
    reference a call names is a private read the agent picks: an agent
    whose `tools:` admit ingress and egress and that declares `draw:`
    holds the three legs of `NIKA-SEC-009` by itself, as one holding a
    `source: file` entry of `vision:` does
    ([10 §The credited gate](./10-authority.md#the-credited-gate-normative)).
  - *Evidence.* Each call the engine answers writes one image request
    record, recognizer `nika.draw`
    ([17 §Harness image requests](./17-trace.md#harness-image-requests-additive)),
    and each drawn image one observation with the source `engine_draw`
    ([17 §Harness image observations](./17-trace.md#harness-image-observations-additive)).
- **`save:`** · a path, `${{ }}` allowed. The engine writes the first image's
  received bytes at that path, and image *n* (2 ≤ *n* ≤ 4) at the path with
  `-n` inserted before its extension (`banner.png`, then `banner-2.png`): a
  save names at most four files, and a turn that delivers a fifth image (an
  image whose bytes arrived · a reported path is not one) fails the task
  `NIKA-AGENT-007` before any file is written. A fifth image is a mismatch
  with the save, not a failure of the provider: a `retry:` whose `on_codes`
  names a provider code does not replay a turn that would deliver five
  again. Every path is judged against
  `permits.fs.write` before any byte is written to it (`NIKA-AUTH-006` under
  an absent block, `NIKA-SEC-004` outside a declared one). At check: all four
  for a path check can judge
  ([10 §The values check can judge](./10-authority.md#the-values-check-can-judge-normative)),
  since how many images arrive is known only at run, and a save of any form
  under a boundary whose `fs.write` admits no path. At run, before the first
  write, every path the run will write, a rendered one included, is fitted
  against the declared boundary in the lexical form the check uses: a grant
  that holds the first path and not a sibling refuses the delivery with
  nothing written. Each path is then judged on its resolved form before its
  own write, so a save spelled in a form the lexical fit cannot judge (an
  absolute or `~` path) meets that judgment write by write, and a refused
  sibling can follow an image already written. For the
  same-path law ([10](./10-authority.md#the-effect-vocabulary-normative--closed))
  the save mutates all four paths. A write replaces an existing file
  atomically. A task whose turns ran and left no image (no bytes on its
  session, none drawn, and none from its session folder) fails
  `NIKA-AGENT-007`: the
  declared file is never left unwritten behind a success.
- **The type a save names.** The extension of the `save:` path names a type:
  `.png` PNG, `.jpg` and `.jpeg` JPEG, `.gif` GIF and `.webp` WebP, whatever
  the letter case. Before the first write, the type read from each image's
  bytes is judged against it: an image of another type, or of none of these,
  refuses the delivery with `NIKA-INFER-006`, and nothing is written. The
  fifth-image law is judged first: a delivery that holds a fifth image fails
  `NIKA-AGENT-007` whatever the types of its images. A JPEG
  under a `.png` path is refused, for one: name the file `.jpg`. A path with
  another extension, or none, names no type. The bytes are never converted.
- **A seat's field.** On a route without a seat (the engine's own loop over an
  API or local model) `images:` is refused before the first request, and
  `check` says so for the route it resolves: that loop's images are its tools'
  outputs (`nika:image_generate`).
- **Evidence.** Every received image keeps its trace observation
  ([17 §Harness image observations](./17-trace.md#harness-image-observations-additive)),
  and an image from a session folder has one with a source of its own; a
  saved one also records there its `saved_path`, the path it was written at,
  its run secrets masked, so a run's artifact list carries the file with the
  digest of the bytes received. On a route with a session folder, each
  attempt writes one `agent_image_folder_read` frame that says what the
  read found ([17 §Harness image folder reads](./17-trace.md#harness-image-folder-reads-additive)).
  Each session an attempt opens writes its id in one `agent_session_opened`
  frame ([17 §Harness sessions](./17-trace.md#harness-sessions-additive)).
- **The prompt an image tool received.** An application's image tool may
  rewrite the prompt it is given, and no seat reports today the exact
  prompt its image model received, or the reference images it used. When a
  seat reports a call that made an image, with a text the engine recognizes,
  the trace keeps that text, masked and bounded, and says whether it appears
  as is in a prompt the engine sent, and whether as whole lines of it. When
  the seat reports the reference images the call names, the trace keeps
  those in the session's working directory, relative to it, and counts the
  others
  ([17 §Harness image requests](./17-trace.md#harness-image-requests-additive)).
  An image the engine draws (`draw:`) is the one exception: its record keeps
  the prompt the engine sent the image model, and the references the call
  named.
  The text stays in the trace. It never enters `.output`, where a later
  task's prompt would receive it.

### Conformance

The engine MUST ·

- Honor the `tools` whitelist · reject tool calls not in the whitelist · **default-deny when `tools:` is absent** (the agent gets no tools · least-privilege)
- Enforce `max_turns` and `max_tokens_total` budgets · terminate on exhaustion
- Detect the `nika:done` completion sentinel and exit gracefully
- Return the final model response as task output
- Resolve `skills:` at compose time · judge every path against the declared `permits.fs.read` boundary BEFORE opening it (`NIKA-AUTH-006` under an absent block · `NIKA-SEC-004` outside a declared one) · inject the `## Skills` section in source order exactly as specified above · fail statically (`NIKA-AGENT-003`/`NIKA-AGENT-004`) on a missing or invalid skill file — never start a run with a half-composed context
- Under `vision:` · refuse at parse an empty list, more than 8 entries, an entry without `source:`, a `source: file` entry without `path:` or with `url:`, a `source: url` entry without `url:` or with `path:`, an empty `path:` or `url:`, and any other key (`NIKA-PARSE`) · judge every file against the declared `permits.fs.read` boundary BEFORE opening it, at check or at run exactly as [§Vision inputs](#vision-inputs--vision-normative) states (`NIKA-AUTH-006` · `NIKA-SEC-004`), reading a path as one file with no glob expansion · fail a symbolic link between the project root and the file (`NIKA-FILE-001`), as for a project file, before the read · fail a granted file that cannot be read (`NIKA-BUILTIN-READ-001` · `-002`), and a file past the limits or of another type (`NIKA-INFER-006`), before the session opens, the limits counted per task and, under `for_each`, per item · read and judge the files again on each attempt · send the bytes read with the first prompt of the session only · write one `permit_checked` frame per read, and one `agent_vision_sent` frame per image sent once every entry is read and within the limits and the seat has advertised image prompts (none for a refused attempt) · treat every entry as a provider-egress sink of the task (`NIKA-SEC-006` · `NIKA-SEC-009`) · count a `source: file` entry, whatever its path form, as the agent's own private read, so that an agent whose `tools:` admit ingress and egress and that holds one is refused `NIKA-SEC-009` unless a credited gate clears it ([10 §The credited gate](./10-authority.md#the-credited-gate-normative)) · refuse `vision:` on a route without a seat, and a `source: url` entry on a seat, with `NIKA-INFER-006` before the first request, at check when the file declares the protocol of the task's route (its own `access:`, else `run.access`, and each alternative of its `fallback:` list) · refuse a seat that does not advertise image prompts at `initialize` with `NIKA-INFER-001` before the first prompt, as any session that does not advertise what the file asks ([01 §run.access](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative))
- Under `images:` · make the images received on the task's own session, those drawn for it (`draw:`) and those taken from its session folder, and only those, the `images` list of `.output` · never open a path the application reports · take images from a route's session folder only under §Harness images' rule (the route's own per-session folder under the application's home, after turns that ran (each answered `end_turn`, and none the route reads as not run) and before the session closes, a session id of one plain component judged when the session opens, the folder opened once as a handle and each entry relative to it, no symbolic link followed, no subfolder entered and no file whose link count is not 1, files new to the turn by name and by time to the whole second, complete PNG, JPEG or WebP of at most 6 MiB judged on the opened file and read to at most 6 MiB and one byte, bytes unconverted, skipping a file whose digest is that of an image the session delivered on the attempt or the engine sent on the session) and open no other folder · keep the code of a turn that did not run, never `NIKA-AGENT-007` · under `save:`, fail an id of another form `NIKA-AGENT-007` before any prompt, and stop the read at the image that makes the delivery hold five, the fifth-image law refusing it; without `save:`, stop the read once four images of the folder are kept and count the entries left as not examined, never opening them · write one `agent_image_folder_read` frame per attempt on such a route, and give no image from a read that is refused or finds no folder · read each image's type from its bytes · write each received image at its `save:` path inside `permits.fs.write` before the task succeeds, fitting every path it writes before the first write and judging each before its own write, or fail `NIKA-AGENT-007` when turns that ran left none · mask every run secret in a `saved_path` · fail a turn that delivers a fifth image to a save `NIKA-AGENT-007` before any write · refuse, with `NIKA-INFER-006` and before any write, a delivery whose bytes are not the type its `save:` extension names · keep the text of a recognized image request in the trace only, never in `.output` · write one `agent_session_opened` frame per session an attempt opens · refuse `images:` on a route without a seat before the first request
- Under `images.draw:` · refuse at parse a `draw:` without `model:`, a model that is not a literal or whose provider `nika:image_generate` does not take, a `max:` outside 1 to 4, and any other key (`NIKA-PARSE`) · refuse at check a `draw:` that `permits.tools` does not admit as `nika:image_generate` (`NIKA-AUTH-006` · `NIKA-SEC-004`), and judge it again at run before any call · refuse with `NIKA-INFER-006` a `draw:` on any route but `claude-code` (`codex` and `antigravity` bring an image channel of their own), at check when the file declares the `via:` of the task's route (its own `access:`, else `run.access` · whatever it names, each route an input can pick and each alternative of its `fallback:` list included) and before the first prompt otherwise · count a `draw:` as a private read of its agent, so an agent whose `tools:` admit ingress and egress and that declares `draw:` holds the three legs of `NIKA-SEC-009` by itself · price a draw at check as `max:` images per attempt at the model's per-image quote at its dearest size and quality, in the run's estimate, and under a ceiling refuse the run before any task runs when the model reads unpriced and is not `local` · under a cost cap, refuse before its request a call that reads unpriced or whose quote the cap cannot admit, failing the task `NIKA-AGENT-008` (`budget_error`), never with a tool error · serve the session one MCP server named `nika_draw_` and 16 lowercase hexadecimal digits drawn for the attempt, with the one tool `draw_image`, over loopback HTTP with a bearer fresh on each attempt and carried by no frame, event or diagnostic, and fail the task `NIKA-INFER-001` before the first prompt when the seat did not advertise `mcpCapabilities.http` or answers the `session/new` naming the server with an error · treat a permission request as about that tool exactly when its `toolCall` carries `_meta.claudeCode.mcpServer.name` equal to the server's name and `_meta.claudeCode.toolName` equal to `mcp__<name>__draw_image`, answer it `allow_once` and write its decision as one `permit_checked` frame (`plane: tool` · `gate: nika:image_generate` · `decision: allow` · a `why` naming `images.draw`, no path or prompt) carrying the task's `attempt`, its `iteration` inside a `for_each` item and the ask's `tool_call_id` when the ask named one, and, once the attempt is being stopped, refuse such an ask as every ask then with a `decision: deny` frame, and change no other answer · run each call as the engine's own `nika:image_generate` call on the declared model, its `prompt` sent as written and never read as an expression, keeping its bytes and writing no file but a `save:` · judge each reference in the call's order as a session path, then against `permits.fs.read`, then under the limits of §Reference images and its type, writing one `permit_checked` frame per read judged against `permits.fs.read` · fail the task `NIKA-SEC-004` at once on a reference outside `permits.fs.read`, its decision a `deny` frame and the call's record written · refuse, with a tool error and nothing drawn, a call whose reference is otherwise refused, a call past `max:` on the attempt (which bounds the calls whose request is sent) and a call after the attempt's stop, and cut a call in flight at that stop, its record `failed` with `request_sent: true`, counting it · give every tool error a text that states the rule alone, never a path the agent named or the engine resolved · deliver a drawn image when the call is answered, counted by the bound of a `save:` · write one `nika.draw` image request record per call answered, with `request_sent`, and one `engine_draw` observation per image drawn

---

## Forward-compat

The 4 verb names are **ratified by the [v1 constitution](../design/v1-constitution.md)**, and the count is **4, absolute** — under the constitutional hierarchy of **three atomic calls and one bounded controller**: call a model once (`infer`), apply a typed callable once (`invoke`), run a host process once (`exec`), and orchestrate a bounded sequence of the atomic calls (`agent`). Every other capability is either an **invoke-able callable** (an HTTP fetch → `invoke: { tool: "nika:fetch" }` · a database query → `invoke: { tool: "mcp:postgres/query" }` · a file write → `invoke: { tool: "nika:write" }` · cognitive recall → `invoke: { tool: "nika:connectome/recall" }`, the reserved future shape) or a **DAG control-flow construct** (iteration → `for_each` · branching → `when`). There is no `nika: v2` — ever: while the reference engine is pre-1.0 a verb change would be a break INSIDE `v1` (per the [pre-1.0 stability contract](./00-overview.md#pre-10-stability-contract)), and after engine 1.0.0 the verb set is frozen with the rest of the grammar, so a fifth verb is effectively never.

### The closure argument · why no case forces a 5th verb

Every candidate operation decomposes along **two orthogonal axes** ·

- **WHO executes**: the execution model. There are exactly four · model
  inference (`infer`) · OS process (`exec`) · dispatch-a-call-and-await-its-
  result (`invoke`) · model-driven loop over tools (`agent`). Anything with a
  request/response shape (however exotic the backend) is by construction
  the `invoke` model.
- **WHEN it runs**: ordering. Edges (`with:` data · `after:` control) ·
  conditions (`when`) · iteration (`for_each`) · time-bounds (`timeout`) ·
  recovery (`retry` · `on_error` · an `unwind` task). Ordering never executes
  anything: it is DAG-side, or host-side when it concerns *starting* a run
  at all.

The recurring « doesn't X need a verb? » cases, stress-tested ·

| Candidate | Axis | Resolution |
|---|---|---|
| **wait-for-human** (approval gate) | WHO · a call that resolves when a human answers | a **tool** · request/response with a long latency · `invoke:` model · **already shipped** as `nika:prompt` (blocking confirm · [stdlib/builtins-v0.1.md](../stdlib/builtins-v0.1.md)) |
| **sleep / delay** inside a run | WHO · a call that resolves after a duration | a **tool** · **already shipped** as `nika:wait` (relative `duration:` XOR absolute `until:`) · NOT a verb · nothing is executed, a result (elapsed) is awaited |
| **cron / schedule** (start a run at time T) | neither · it precedes the run | **host concern** · a workflow describes a run, not its triggering · explicitly out-of-scope ([08](./08-out-of-scope.md)) |
| **streaming between tasks** | WHEN · changes what an *edge* delivers | a **DAG-edge semantic**, not an execution model · out-of-scope v0.1 · an additive edge attribute later · never a verb |
| **sub-workflow call** | WHO · dispatch-and-await a run | a **tool** (workflow-as-tool · see [08](./08-out-of-scope.md) §composition) · the `invoke` model again |

A 5th verb would have to name an execution model that is none of
call-with-result, process, inference, or loop, and every concrete candidate
inspected since the 4-verb lock (D-2026-05-22-N18) has resolved to a tool
(WHO · request/response) or an ordering construct (WHEN). That is the
closure: **the verb set is closed under decomposition into WHO × WHEN.**

Field additions to each verb are **additive** within `v1` (feature-detected · no version marker in the file at all). Field removal NEVER happens at v1.

A v0.1-compliant engine that encounters an unknown field on a verb may ·

- **Reject** with a clear error (strict mode · default for tests)
- **Warn + ignore** the field (lenient mode · default for production)

Engine config picks which mode.

---

🦋 *Next · [03 · DAG shape](./03-dag.md)*
