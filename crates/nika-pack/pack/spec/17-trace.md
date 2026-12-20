# 17 · Trace

> Every run leaves a journal · one NDJSON file, one event per line, each
> line chained to the last by hash. The trace is the run's flight
> recorder (`nika trace show|replay|verify`), the resume substrate, and
> the stream the receipt folds FROM ([15](./15-proof.md)). This chapter
> makes the dialect NORMATIVE: `trace_format: 2`, the frame grammar, the
> chain law, the kind vocabulary, and the permit-decision witness
> (NEP-0007) · the trace stops being an engine-private dialect. What is
> written here is the OBSERVED wire, grave-not-invented: the conformance
> golden is a real run's journal, byte-verifiable.

---

## The journal (normative)

One run → at most one journal file · `<trace-dir>/<ISO-compact>-<short
-id>.ndjson` (production: `.nika/traces/`). Three laws shape it:

- **Lazy open** · file creation waits for the FIRST emitted frame (a run
  refused before its prologue · audit refusal · composition failure ·
  leaves no file).
- **Infallible rider** · journal I/O failure never changes the run's
  verdict or its primary output; the error surfaces AFTER the run as a
  note. The journal tees BESIDE the chosen primary lane, byte-identical
  with or without it.
- **Append-only** · frames are written in emission order and never
  rewritten; the chain (below) makes any rewrite evident.

## The frame (normative)

One event per line · one JSON object · the member set:

| Key | Type | Meaning |
|---|---|---|
| `chain` | string | sha256 hex of the PREVIOUS line's exact bytes (the chain law below) |
| `id` | object | `{ "uuid": "<UUIDv7>" }` · unique per frame · time-ordered |
| `timestamp` | integer | unix epoch **nanoseconds** |
| `kind` | string | the closed-per-minor kind vocabulary (below) |
| `fields` | array | ordered `{ "key": string, "value": any }` pairs · the frame's payload |
| `run` | string \| null | the run correlation id when one is set |
| `correlation` | string \| null | causal correlation across runs when one is set |

Field VALUES are JSON values (string · number · object-as-string when a
payload is itself serialized · the observed `permits_json` and `outcome`
carry serialized JSON as a string, so the frame grammar stays flat).
Sensitive payloads are hashed by the emitter, never carried raw.
**Additive law** · a reader MUST ignore an unknown member and an unknown
`fields` key (report « unrecorded », never guess); an unknown `kind` is
tolerated by verifiers (the walk continues · the chain still binds it).

## The chain (normative)

The first line's `chain` is the sha256 of the GENESIS tag; every later
line's `chain` is the sha256 hex of the previous line's EXACT bytes.
After the run, the last line's hash is the journal's HEAD · printed at
run end and carried by the seal. Verification recomputes the walk:
any byte edit, insertion, deletion, or reorder breaks every subsequent
link (`nika trace verify` · FORGED). The chain proves INTEGRITY of the
sequence; it does not prove authorship (the seal and anchor rails of
[15](./15-proof.md) carry authenticity).

## `trace_format: 2` (normative · the version)

The dialect version rides the FIRST frame (the prologue's
`trace_format` field). It versions the JOURNAL WIRE · orthogonal to
the language (v1 · never typed in the file · [01 §nika](./01-envelope.md)),
`receipt_format: 1` (the folded receipt) and
`graph_format: 3` (the projection). Version 2 is THIS chapter. A wire
change that breaks a version-2 reader MUST bump it; additive fields and
additive kinds MUST NOT.

## The prologue (normative · `workflow_started`)

The first frame is `workflow_started`, and it is the run's MANIFEST.
Version-2 fields (the observed set):

| Field | Meaning |
|---|---|
| `workflow` | the workflow id |
| `permits` | the boundary posture, human-readable (`declared boundary · default-deny` \| the zero-authority note) |
| `permits_json` | the DECLARED `permits:` block, serialized verbatim · the boundary the run was judged under |
| `workflow_sha256` / `workflow_sha256_lf` | the source bytes' digest (raw · LF-normalized) |
| `semantic_hash` | the semantic identity ([15](./15-proof.md) · H(domain ‖ version ‖ JCS(IR))) |
| `sandbox` | the OS-confinement backend the run selected (`seatbelt` · `landlock` · `noop`, loudly) |
| `trace_format` | this dialect's version · `2` |
| `engine_version` | the emitting engine |
| `platform` | `os/arch` |

An engine MAY add fields (additive law); it MUST NOT drop these.

**The prologue is the run's BOOT MANIFEST** (normative) · beyond the
identity above it names the CONTRACT the run booted under, so the
journal self-describes what it ran by rather than leaving a reader to
infer it ·

| Field | Meaning |
|---|---|
| `spec_pin` | the spec commit this engine's conformance was proven at |
| `stamper_kind` | the event-identity seam the `run:` declaration resolved to · `deterministic` \| `system` |
| `clock` | the resolved run clock ([01](./01-envelope.md) §`run`) · `virtual` \| `system` |
| `seed` | present exactly under a determinism demand (`seeded: N` → `N` · `none` → the zero stream); an ambient run carries **no** seed claim |
| `scheduled_for` | on every run: the value of `${{ run.scheduled_for }}` ([04](./04-variables.md)), RFC 3339 UTC |
| `scheduled_for_source` | where `scheduled_for` came from · `slot` (the run was fired for a schedule slot) \| `at` (`nika test --at`) \| `start` (the run's own start) |
| `missed` | present exactly under `manqué: rattraper-une-fois`: the silence the run covers, `{ first, last, count }`, the value of `${{ run.missed }}` |

**A manifest claims only what exists.** Where a fact has no recording
surface the field is ABSENT and a reader says « unrecorded » — never a
guessed value, never a fabricated zero. Absence is the honest claim,
and the additive law above already makes it readable by older readers.

## The kind vocabulary (normative · closed per minor)

Version 2 names exactly these kinds · additive per minor, never
re-meant:

`workflow_started` · `workflow_completed` · `workflow_failed` ·
`workflow_cancelled` · `workflow_paused` · `task_scheduled` ·
`task_started` · `task_completed` · `task_failed` · `task_skipped` · `task_items` ·
`task_retrying` · `task_recovered` · `task_cancelled` ·
`task_cache_hit` · `verb_invoked` · `tool_invoked` ·
`checkpoint_written` · `cost_incurred` · `infer_chunk` ·
`permit_checked` · `lift` · `run_sealed` ·
`agent_tools_selected` · `agent_nudge` · `agent_stalled` ·
`agent_compose_checked` · `agent_budget_checkpoint` · `agent_image_observed` ·
`agent_tool_call_observed` · `agent_vision_sent` · `agent_image_folder_read` ·
`agent_image_request_observed` · `agent_session_opened` ·
`approval_decided` · `consent_reused` · `infer_classified`

Per-task terminal frames carry the task's witness fields (the observed
`task_completed`: `task` · `note` · `duration_ms` · `def_hash` ·
`input_hash` · `output` · `outcome` · the outcome record serialized).

A `for_each` task's terminal frame (`task_completed` · `task_failed`)
additionally carries **`items`** inline (additive · reference engine 0.118): ONE
JSON array text · one row per item in input order · `index` · `item` (the
item's identity, bounded) · `status` ∈ `ok` · `recovered` · `failed` ·
`cancelled` · `never_started` · `code` and `message` when an error was recorded ·
`child` when the iteration ran a child workflow that kept a trace (the child
journal's file name, its `trace_id` · [14](./14-composition.md) law 8 ·
additive), whatever the row's status: a `recovered` row whose child failed
carries it beside the child's `code`, and a `cancelled` row carries the trace
its child had opened when the batch stopped · `child_attempts` when the
iteration's child call was retried (the traces of its earlier attempts,
oldest first, each once; `child` names the last · additive) · the
iteration's own `duration_ms`, `model_reported` and `model_reported_source`,
each only when the iteration has it
([§Per-item evidence](#per-item-evidence-additive) · additive). Each
`task_retrying` frame of a task whose failed attempt ran a child workflow
carries that attempt's `child` row, the record a terminal frame carries
([14](./14-composition.md) law 8). Failures
2..N reach the journal with their own codes; the items a stopped batch
never started are named as such. A reader resolves `child` and each
`child_attempts` value in the directory of the journal that carries the row;
a value that is not one plain file name (a directory part, a drive or stream
prefix, `.` or `..`) names no child.

`cancelled` means an iteration began execution but was abandoned without a
recorded terminal outcome. `never_started` is reserved for iterations whose
execution never began. A producer MUST retain an already recorded `ok`,
`recovered` or `failed` outcome when another iteration stops the batch. It MUST
NOT relabel pending started iterations as `never_started` to fill the table.
These are execution-observation states, not evidence that a provider accepted
a request, that no physical request was sent, or that an external effect was
rolled back. Cost evidence remains a separate observation.

The `cancelled` item status and its paged count below extend the reference
engine's 0.121 vocabulary at the next engine MINOR. They do not introduce a
workflow syntax version or a new trace envelope version. An older reader may
preserve an unfamiliar inline row as uninterpreted data, or report a table as
unrecorded; it MUST NOT reinterpret `cancelled` as `never_started`, success or
zero spend. A chain verdict alone does not prove support for the item vocabulary.

The workflow terminal frames (`workflow_completed` · `workflow_failed` ·
`workflow_cancelled`) additionally carry the run's **summary** (additive ·
reference engine 0.118) beside the cost fields (`total_cost_usd` ·
`unpriced_calls` · `cost_by_source` · `pricing_as_of`): `status` ·
`elapsed_ms` (the run clock, read through the engine's clock seam) ·
`tasks_total` · `tasks_ok` · `tasks_failed` · `tasks_recovered` ·
`tasks_skipped` · `tasks_cancelled` · what a human card computes, so a
machine reader never re-derives it from the task frames. `workflow_paused`
carries the cost fields too, for the leg it ends.

### Per-item evidence (additive)

A `for_each` task's terminal frame records the task as a whole. What one
iteration recorded rides that iteration's row. A row MAY carry the fields
below. Each has the meaning and the shape of the task-level field of the
same name, taken over that iteration alone.

| Field | Meaning |
|---|---|
| `duration_ms` | the task-level `duration_ms` ([04 §Task record reference](./04-variables.md#-tasksxoutput---task-record-reference)) taken over that iteration alone |
| `model_reported` · `model_reported_source` | the session model the iteration's harness reported, and how it was learned: the pair a harness task terminal carries, with its vocabulary ([§Harness session model](#harness-session-model-additive)). Each row names the model its own session reported |
| `routes_tried` | the routes of a `fallback:` list the iteration reached, in the shape of the task-level field ([§Routes tried](#routes-tried-additive)). Each iteration starts at the first route not known refused, so each row names its own |

**Absent is never zero.** A row carries a field only when its iteration
has that fact. A producer never writes a placeholder (`0`, an empty string,
`null`) for a fact the iteration does not have. A reader MUST NOT read an
absent field as zero time, as zero spend, or as a seat that reported no
model. A `never_started` row carries none of these fields: its iteration
never began. A `cancelled` row never carries `duration_ms`: its iteration
was abandoned before it recorded an outcome, so it measured no time of its
own, and the task's `duration_ms` still covers the abandonment. It carries
the model pair only when its harness reported it before the abandonment. A failed iteration keeps what it recorded: an
iteration whose seat turn failed after its prompt was sent keeps the model
its harness reported, as a failed harness task terminal may. A row carries
`model_reported` and `model_reported_source` together or not at all. A
`duration_ms` of `0` is a reading of the clock, never a placeholder.

**The terminal is unchanged.** Its `duration_ms` stays the task's own.
Iterations can run in parallel, so a reader never adds the rows' times to
obtain the task's. The terminal does not fold its rows' `model_reported`
into a model of its own. A row's `model_reported` is the harness's report,
never `model_served`. Spend stays on the terminal: none of these fields is
spend, and a row says nothing about what its iteration cost.

These fields extend the reference engine's item rows at its next MINOR.
They add no kind and no trace envelope version. Paged rows carry them
alike: a `task_items` page holds whole rows of the same shape
([§Paged item evidence](#paged-item-evidence)). An older reader may keep
them as uninterpreted row data or ignore them; it MUST NOT read their
absence as zero time, zero spend or a seat that reported no model. A row
an older producer wrote carries none of them and says nothing about what
its iteration used.

### Paged item evidence

A large item table MAY instead be emitted as ordered **`task_items`**
frames before its task terminal. Each page carries `task`, a zero-based
integer `page`, and `items` as JSON array text containing whole rows with
the same shape and global indexes as the inline table. Each page is a
normal event with its own identity and chain link. It is not a task
terminal and does not change task state, spend or execution authority.

The terminal then omits inline `items` and closes the page set with:

| Field | Meaning |
|---|---|
| `items_pages` | Number of pages, indexed contiguously from zero |
| `items_total` | Number of rows, indexed contiguously from zero |
| `items_ok` | Rows whose status is `ok` or `recovered` |
| `items_recovered` | Recovered rows, a subset of `items_ok` |
| `items_failed` | Failed rows |
| `items_cancelled` | Started rows abandoned without a recorded terminal outcome |
| `items_never_started` | Rows that never started |

A reader folds pages by task and observation leg, preserving input order.
It exposes a complete table only after a terminal whose page count, row
count and status counts match the collected rows. Missing, repeated,
reordered or malformed pages must not become a complete table. A new task
start clears pending pages for that task; pages cannot leak into a resumed
observation. The chain walk still judges the original physical frames;
materializing a table never rewrites or rehashes those frames.

New producers include `items_cancelled`, including zero, in every paged
terminal. A reader MAY accept its absence in a historical terminal only when
the collected rows contain no `cancelled` status. A missing count beside a
cancelled row, an unknown status, or a mismatch in any status count MUST leave
the table incomplete. `items_ok + items_failed + items_cancelled +
items_never_started` equals `items_total`; `items_recovered` remains a subset
of `items_ok` and is not added a second time.

The implementation chooses when to page. Every encoded page still obeys
the journal's line bound in [15 §the verifier is a fortress](./15-proof.md),
including JSON escaping and the event envelope. Paging does not relax the
limits for an individual oversized row, a task output or the whole journal;
it never truncates rows to manufacture complete evidence. Inline tables
remain valid. An older verifier can ignore the new kind and still check
the chain; an older item reader may report the paged table as unrecorded.

### Agent vision records (additive)

`agent_vision_sent` is diagnostic Agent-class evidence: one frame per image
an `agent:` task's `vision:` sends
([02 §Reference images](./02-verbs.md#reference-images--vision-normative)),
per attempt. An attempt writes its frames only once every entry is read and
within the limits and the seat has advertised image prompts, before its
first prompt. An attempt refused before that point (a read, a limit, a type,
the route or the seat's `initialize`) writes no `agent_vision_sent` frame:
the `permit_checked` frames of the reads it made remain. A frame is never a
permission decision: the read's decision is its `permit_checked` frame.
Each frame carries `task`, `attempt`, optional `iteration` (the item's
index, inside a `for_each`), and `vision_image`: one compact JSON object,
serialized as JSON text, with these keys.

| Key | Meaning |
|---|---|
| `schema` | `nika/agent-vision-image@1` |
| `index` | the entry's place in `vision:`, counted from 0 |
| `path` | for a file inside the project, its path relative to the project root, as rendered and normalized; for any other file, its file name only. Never an absolute host path. Every run secret in it is masked as `***` |
| `sha256` | the digest of the bytes sent |
| `size_bytes` | their size |
| `mime_type` | the type read from the bytes: `image/png` · `image/jpeg` · `image/gif` · `image/webp` |
| `width` · `height` | from the image header · absent when the header cannot be read (the type is still read from the bytes) |
| `block` | the content block that carried it: `image` |

A frame never holds the image's bytes. A reader that does not know the kind
ignores it and still checks the chain.

### Classification records (additive)

`infer_classified` records the answer of an `infer:` task with `classify:`
([02 §Classification](./02-verbs.md#classification--classify-normative)):
one frame per answer the engine validated, per attempt, written once the
floor is judged, before the task fails on it, so an answer that falls short
of the floor (`NIKA-INFER-007`) keeps its record. An answer that does not fit the options
offered (`NIKA-INFER-002`) and a classification refused before any provider
call (`NIKA-INFER-008`) write none. Each frame carries `task`, `attempt`,
optional `iteration` (the item's index, inside a `for_each`), and
`classification`: one compact JSON object, serialized as JSON text, with
these keys.

| Key | Meaning |
|---|---|
| `schema` | `nika/infer-classification@1` |
| `model` | the model asked, as `<provider>/<name>` |
| `interface` | `decision` (asked through its choice interface) · `generative` (asked through the closed schema) |
| `offered` | the offered keys, the task's own in code-point order, then `none` when offered |
| `criteria_sha256` | the digest of the canonical JSON (sorted keys, no spaces, raw UTF-8) of the options as asked, each key mapped to its rendered criterion, `none` not included; a criterion is never copied into the frame |
| `choice` · `probabilities` · `confidence` | the answer's three fields, as validated |
| `reported_by` | `model` (the model reported the numbers) · `none` (both numbers are `null`) |
| `min_confidence` | the task's floor · absent when the task sets none |
| `cleared` | whether the answer cleared the floor · absent when the task sets none |

A frame never decides anything: the task's outcome is its terminal frame. A
reader that does not know the kind ignores it and still checks the chain.

### Harness image observations (additive)

`agent_image_observed` is diagnostic Agent-class evidence, never a task
terminal, permission decision, invoice or proof of a peer's saved file. Each
frame carries `task`, `attempt`, optional `iteration`, and `harness_image`: one
compact JSON observation with source, received-byte digest/size/MIME, the
local blob locator when stored, and `storage`: `stored`, `failed`, `none`
(path-only) or `unconfirmed` (bytes received, no store answer observed, for
instance a cancelled task; a blob may or may not exist). It carries no inline
image payload. A peer-reported savedPath stays a claim, never file authority.
When the task declares `images: { save: }`
([02 §Harness images](./02-verbs.md#harness-images--images-normative)), the
observation of an image the engine wrote also carries `saved_path`: the path of
that write, the `save:` path as the workflow declares it after rendering (with
its `-n` for image *n*), which need not be relative to the project. Every run
secret in it is masked as `***`. It can hold a host path: a save declared as an
absolute or `~` path is kept as declared, here and in the task's
`.output.images[].path`. The bytes written are the received ones, so the
received digest is the file's. An image the engine did not write has no
`saved_path`.

**An image from a session folder.** An image the engine took from the
session folder of the task's seat
([02 §Harness images](./02-verbs.md#harness-images--images-normative)) has an
observation of its own, written once the folder read ends, one per image of
the task the read found (its frame's `images`), in the order of the task's
`images`. It holds the keys above, with `source: seat_session_folder`;
`tool_call_id: null`, since no call carried its bytes;
`reported_saved_path: null`, since no text of the answer is read for a path;
`file_verified: true`, since the engine read the file; `mime_type`, the type
read from the bytes (`image/png` · `image/jpeg` · `image/webp`); and
`received_bytes` and `received_sha256`, the size (1 byte to 6 MiB) and the
digest of the bytes read, so `storage` is never `none`. Four keys are its own.

| Key | Meaning |
|---|---|
| `seat` | the route whose folder it is: `antigravity` |
| `folder_entry` | the file's name in the folder, under the receive bound of 255 bytes and masked by the id rule of [§Harness tool-call observations](#harness-tool-call-observations-additive) |
| `file_mtime_ms` | the file's modification time, in whole milliseconds since the Unix epoch |
| `request_tool_call_id` | the `tool_call_id` of the attempt's image request ([§Harness image requests](#harness-image-requests-additive)) when the attempt made exactly one, else `null` |

The folder's path, the session's id and the home the folder lies in never
appear in it; the id is in [§Harness sessions](#harness-sessions-additive).
Reading the folder is no permission decision and writes no `permit_checked`
frame: `permission_evidence` keeps its literal for the writes of a save.

**An image the engine drew.** An image the engine drew for the session
through its own tool (`draw:` ·
[02 §Harness images](./02-verbs.md#harness-images--images-normative)) has an
observation of its own, written when the engine answers the call, before
the image is delivered. It holds the keys above, with `source:
engine_draw`; `tool_call_id`, the id of the call's request record
([§Harness image requests](#harness-image-requests-additive));
`reported_saved_path: null`; `file_verified: false`, since no file was
read; `mime_type`, the type read from the bytes (`image/png` ·
`image/jpeg` · `image/gif` · `image/webp`); and `received_bytes` and
`received_sha256`, the size and the digest of the bytes the image model's
provider returned. One key is its own: `model`, the declared
`<provider>/<model>` that drew it. Its observation is
`nika/harness-image-observation@2`, the only version whose `source` may be
`engine_draw` and that holds `model`; every other observation stays
`nika/harness-image-observation@1`, and a `@1` observation that names
`engine_draw` or holds `model` is malformed. A draw's metered spend is not
on its observation: it joins the task's spend on the task's terminal
frame.

A task terminal (completed, failed or skipped) carries `harness_media_count`,
closing the image sequence of that observation leg; it carries no aggregate of
the rows, so a large fan-out keeps every observation in its own bounded frame.
A reader claiming complete image evidence checks the count against the frames
it folded; a missing count after frames, a mismatch or a malformed frame leaves
the evidence incomplete. A UI sample names the exact total and any missing
evidence. Existing 1 MiB journal-line limits are unchanged.

### Harness tool-call observations (additive)

`agent_tool_call_observed` is diagnostic Agent-class evidence: a tool call a
harness seat reported in its turn (ACP: a `tool_call` session update, then the
`tool_call_update`s that share its `toolCallId`), whether or not the harness
asked the client about it. A row is the adapter's own report. It is never a
permission decision, never a judgment of the call, and never proof that the
seat reported every call it made, or that a reported call did what its kind,
title and paths say: a harness may run what it never reports, and `permits:`
stays the only authority. Decisions ride `permit_checked`.

**When a row is written.** A producer writes one frame per reported call, when
the call reaches a final status (`completed` · `failed`), or at the end of the
turn that left it open, at the last status it reported. A turn ends when its
prompt is answered, when it fails, and when it is stopped (for instance at the
task's `timeout:`, which asks the seat to stop); a repair turn on the same
session is a turn of its own. A call still open when the producer stops reading
the session without such an end (a stop's grace ran out, the run was
interrupted) has no row. A producer that follows a bounded number of open calls
(the reference engine: 256) writes the oldest one early, at its last status,
when a new call passes that bound; that row has the same shape as one written at
the turn's end, and a reader cannot tell the two apart.

**Which call a report is.** A call is its id, bounded as below, within one
harness session: one attempt of the task, or of one `for_each` item, its repair
turn included. Two ids with the same bounded text are one call. A report of a
call already written adds nothing while the producer remembers the call; that
memory is bounded too (the reference engine: 65,536 calls), and past it a late
report of a call no longer remembered reads as a new call, with a row of its
own.

**The row.** Each frame carries `task`, `attempt`, optional `iteration` (the
item's index, inside a `for_each`), and `harness_tool_call`: one compact JSON
object, serialized as JSON text (a string field, as the item pages' `items`
are), with exactly these keys, in any order (the reference engine sorts them).

| Key | Meaning |
|---|---|
| `schema` | `nika/harness-tool-call-observation@1` |
| `source` | `harness_reported` |
| `tool_call_id` | the id the harness gave the call, bounded and masked by the id rule (below) |
| `kind` | the last kind reported: `read` · `edit` · `delete` · `move` · `search` · `execute` · `think` · `fetch` · `switch_mode` · `other` (any other word, or none) |
| `title` | the last title reported, folded, masked, then cut (below); empty when it gave none, and always empty for a `think` call |
| `title_bytes` | the size of that title as the harness sent it, in bytes |
| `title_cut` | `true` when the receive bound or the display cut (below) left bytes of the title out; masking alone does not set it, and a `think` call's is `false` |
| `status` | the last status reported: `pending` · `in_progress` · `completed` · `failed`; a call reported without one is `pending`, and any other word changes nothing |
| `locations` | the first 8 paths the harness named in its last report of them, each bounded, folded and masked (below) |
| `locations_more` | how many more paths that report named |
| `raw_input_bytes` | the size in bytes of the last raw input reported that was not JSON `null`, as the producer serializes the parsed value (compact JSON, object keys sorted, strings escaped minimally, so it can differ from the size of the bytes the harness sent), or `null` when none, or only `null`, was reported; the key is always present |
| `raw_output_bytes` | the same for the raw output |
| `updates` | how many `tool_call_update`s the producer read for the call |
| `asked` | whether the harness asked the client's permission for this call |

A row never holds the raw input, the raw output or the call's content (diffs,
terminals, text). A producer reads only `tool_call` and `tool_call_update`
updates and an ask's `toolCall`: no frame of this kind holds the session's
thought chunks (`agent_thought_chunk`), plan updates (`plan`) or mode changes
(`current_mode_update`). A `think` call keeps its row (kind, status, sizes,
updates, `asked`) but not its title, which is the agent's thought: `title` is
empty and its size stays in `title_bytes`. A `switch_mode` call keeps its
title, masked and cut like any other.

**Masking and bounds (normative).** In this order:

1. *The receive bound.* A producer bounds each text as received: an id to 256
   bytes, a title to 16,384, a path to 4,096. A longer text becomes its longest
   head that ends on a UTF-8 scalar boundary and leaves room for `…` (U+2026,
   3 bytes), then `…`.
2. *The fold.* It folds the title and each path onto one line: every run of
   control characters and whitespace becomes one space, invisible format
   characters are dropped, and the line is trimmed. An id is not folded.
3. *The mask.* In each folded title and path it finds every occurrence of a run
   secret, folded the same way, as written or JSON-escaped, and, when the
   folded text ends with `…` (the receive bound's, or the harness's own), the
   longest tail before that `…`, of 4 bytes or more, that is the head of such
   a secret. It merges hits that overlap or touch and replaces each merged
   range with `***` (three U+002A). *The id rule:* an id, bounded by step 1 and
   never folded, has every occurrence of a run secret, as written or
   JSON-escaped, line feeds between its bytes included, replaced the same way.
   This rule is the only one an id goes through: the `tool_call_id` of a
   decision (below) is the same received id under the same receive bound and
   the same id rule, so the same call has the same id on both frames.
4. *The display cut.* Only then, a title of more than 1,024 bytes becomes its
   longest head of at most 512 bytes that ends on a UTF-8 scalar boundary, the
   marker, and its longest tail of at most 512 bytes that starts on a UTF-8
   scalar boundary (so each holds 509 to 512 bytes). The
   marker is, byte by byte: a space, U+2026, a space, `[`, `<n>`, a space,
   `bytes not shown]`, a space, U+2026, a space; `<n>` is the number of bytes
   of the masked title left out, in decimal digits with no sign, no leading
   zero and no thousands or other separator.

The display cut never precedes the masking, so it never halves a secret the
masking found. The receive bound does precede it: it can keep the head of a
secret shorter than 4 bytes before its `…`, and that head stays in view; the
id rule has no head rule, so a secret the id's bound cut keeps its head. Also
outside what the masking finds: a secret the harness rewrote or encoded, a
secret split across two calls, and a credential the run does not hold as a
secret (an `execute` title is usually the command line: a token typed into it
that the workflow never declared stays in the title). No digest of the title is
given: a digest of a text that held a secret would let a guess of the secret
be checked.

**The size of a row.** `***` can lengthen a text where a hit is shorter than 3
bytes, and needs no JSON escaping; JSON escaping makes a byte of a folded title
or path at most 2 bytes, and a byte of an id, which is not folded and can hold
control characters, at most 6. So a byte of a title or path grows to at most
max(3, 2) = 3 bytes in the row's JSON text, and a byte of an id to at most
max(3, 6) = 6: an upper bound, since hits that overlap or touch are merged into
one `***`. Every integer of a row is at most 2^64 − 1 (20 digits), and a reader
refuses a larger one. With every bound reached (8 paths of 4,096 bytes, an id
of 256, a cut title whose head and tail hold 512 bytes each), a row's JSON text
holds at most 102,323 bytes, under 100 KiB. A reader treats a
`harness_tool_call` longer than 131,072 bytes (128 KiB) as malformed.

**A withheld row.** A producer that cannot write a row it understands writes
`harness_tool_call` with the exact value `***` instead (the reference engine's
sink, for a row of another shape). A reader treats that frame as a withheld
row: never a call, never malformed, never joined to a decision. Its frame
carries `task`, `attempt` and optional `iteration` as any row's does; one
without a well-formed `attempt`, or with an ill-formed `iteration`, is a row a
reader cannot read. It is one of the task's rows for the bound below.

**The bound per task.** A task records at most 256 rows, withheld ones
included, in the order its producer writes them across its attempts and items.
Past that, the calls are counted, and one more frame, the task's last
`agent_tool_call_observed` and the 257th, carries
`harness_tool_calls_not_recorded` in place of `harness_tool_call` (never both),
with the `attempt` (and `iteration`) of the first call it counts. Its count is
the number of rows the producer would have written past the bound: a call
reported again after the producer forgot it (above) counts again, so the count
is not a count of distinct calls. A call the harness never reported is in no
count. A task has at most one such frame, and only after 256 rows.

**Where the rows are.** A task's rows and its count frame lie after its
`task_started` and before its terminal frame: `task_completed`,
`task_failed`, `task_skipped` or `task_cancelled`. A paused task has no
terminal frame: its rows lie before the run's `workflow_paused` frame, which
names it in its `task` field or in a row of its `parked` array (§a recovered
task on resume). No row lies after the run's terminal workflow
frame (`workflow_completed` · `workflow_failed` · `workflow_cancelled` ·
`workflow_paused`) until a new `workflow_started`. The reference engine
writes the rows when the task settles, after its `task_retrying` frames, so a
reader takes a row's attempt from its `attempt` field, never from its place
among the retry frames. A reader names as breaking this law, whatever it
expected, a frame of this kind before its task's start, after its terminal
frame or after the run's terminal workflow frame, a 257th row, a count frame
before the 256th row, after another or without its `attempt`, a row after the
count frame, and a frame with both `harness_tool_call` and
`harness_tool_calls_not_recorded` or neither. A later start of the task, or a
later run in the same journal, does not clear what it named.

**The join with a decision.** When the harness asked about a call, the ask's
`permit_checked` frame carries `tool_call_id`, and the row has `asked: true`.
That frame, like every `permit_checked` an agent task's harness decisions write,
also carries the task's `attempt` and, inside a `for_each` item, its
`iteration` ([§The permit witness](#the-permit-witness-normative--required--nep-0007)).
A reader joins a decision to a row by `task`, `attempt`, `iteration` (absent on
both outside an item) and `tool_call_id`: two items whose harnesses name the
same id are two calls, and an id longer than its bound still joins, both frames
holding the same bounded, masked head. A decision no ask named an id for
carries none. The join says only that the same call was asked about and
reported; the decision stays the `permit_checked` frame's. When the engine
answers `allow_once` to an ask about the tool it serves a seat (`draw_image`,
[02 §Harness images](./02-verbs.md#harness-images--images-normative) `draw:`),
it writes that ask's decision as a `permit_checked` frame with `plane: tool`,
`gate: nika:image_generate`, `decision: allow` and a `why` naming
`images.draw`, the rule that serves the tool, never a path or a prompt. Like
every decision of an agent task's harness session, it carries the task's
`attempt`, inside a `for_each` item its `iteration`, and the ask's
`tool_call_id` when the ask named one. The seat's row has `asked: true` and
joins it by this join.

No terminal count closes the rows: nothing in the journal can prove the seat
reported every call, so a reader names the rows it folded and the count the
last frame gives, and never calls the sequence complete. A reader that does not
know the kind ignores it and still checks the chain.

### Harness session model (additive)

A harness task terminal MAY carry `model_reported` and `model_reported_source`
(`session_config` · `confirmed_selection` · `accepted_request` ·
`unspecified`): the session model the harness reported. It is not
`model_served`, which stays a response attestation.

### Routes tried (additive)

An `infer:` or `agent:` task whose route declares a `fallback:` list
([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative),
Declared alternatives) carries `routes_tried` on its terminal frame
(`task_completed` · `task_failed`): one compact JSON array, serialized as
JSON text, with one entry per route of the list the task reached, in the
order it reached them. The array ends with the route that served, or with
the route the task failed on: the route in force when its outcome was
unknown or work had begun, or the last route of the list when every route
served nothing. A route the task never reached has no entry. Each entry is an object with exactly these keys, in any order.

| Key | Meaning |
|---|---|
| `index` | the route's place in the declared list: `0` is the selection, `1` to `4` its alternatives |
| `via` · `protocol` · `model` | the route, its protocol and the model asked of it, as requested: a `via:` read from an input is the route it rendered to, and a protocol the file left out is the one the route resolved to, `null` when the route was left before it resolved one |
| `left` | why the route served nothing, one class of the table below · `null` on the route that served, and on the route the task failed on for a failure that never hands over (01 « When none does », or a seat's typed failure once its prompt was sent) |
| `at` | when the route was left: `launch` (not admitted when the run started) · `session` (refused before the task's first request on it) · `first_request` (an API route's first request refused before any content, or a seat's first turn answered as a turn not run) · `skipped` (never tried: refused earlier in the run for a reason that holds for the whole run, its `left` that reason, or equal to the rendered selection) · `null` exactly when `left` is |

The class of `left` is closed per minor.

| Class | The route served nothing because |
|---|---|
| `unreachable` | it does not exist here or cannot be reached (no adapter, no endpoint) |
| `signed_out` | it is not signed in, or its first request was refused with an answer typed as a sign-in refusal |
| `billing` | its first request was refused with an answer typed as a billing or payment refusal |
| `quota` | its usage quota is spent, or its first request was refused with an answer typed as a spent quota |
| `rate_limited` | its first request was refused with an answer typed as a rate limit |
| `region` | its first request was refused with an answer typed as a region the route does not serve |
| `permission` | its first request was refused with an answer typed as a permission the credential lacks, never a policy gate on the request |
| `not_offered` | the protocol, profile, model, tier or effort asked is not offered, or not held once applied, or the first request was refused with an answer typed as a model the route does not serve |
| `unavailable` | its first request was refused with an answer typed as a service unavailable that says it dispatched nothing |
| `turn_not_run` | on a seat, its first turn was answered, before any update, in a way the route documents as a turn not run ([02 §Harness images](./02-verbs.md#harness-images--images-normative)) |
| `not_infer_grade` | the infer-grade meet failed for an `infer:` task ([02 §Subscription harness access](./02-verbs.md#subscription-harness-access-normative)) |
| `same_route` | it is an alternative equal to the selection once its `via:` was rendered from an input, so it was skipped rather than tried a second time ([01 §run](./01-envelope.md#runaccess--runreasoning--the-route-and-the-native-effort-normative), Declared alternatives) |

A status code is never a class by itself: an untyped refusal, a refusal
about the request's content and a seat's typed failure once its prompt was
sent hand nothing over, so they name no class. An entry holds no text of
the provider: the class is the record, and the
task's own error keeps its message. Each route tried keeps its own record of
the four facts of 01 (requested, transmitted, configured, responding), apart:
that record's shape is the engine's, and a fact of one route is never read
as another's. Inside a `for_each`, each iteration's row carries its own
`routes_tried` ([§Per-item evidence](#per-item-evidence-additive)) and the
terminal carries none. A run refused at launch because no route of a list is
admissible writes no task terminal: its refusal names each route and why. A
task whose route declares no list carries no `routes_tried`. The field
adds no kind and no trace envelope version; a reader that does not know it
ignores it and still checks the chain.

### Harness image folder reads (additive)

`agent_image_folder_read` is diagnostic Agent-class evidence: what the engine
found in the session folder of the task's seat
([02 §Harness images](./02-verbs.md#harness-images--images-normative)). An
attempt of an `agent:` task that declares `images:` on a route with a session
folder writes one, once its session has opened: when its turns end, before any
image of the folder is observed or written, or, for a session id refused, when
the session opens, before the first prompt. It carries `task`, `attempt`,
optional `iteration` (the item's index, inside a `for_each`), and
`harness_image_folder`: one compact JSON object, serialized as JSON text, with
exactly these keys, in any order.

| Key | Meaning |
|---|---|
| `schema` | `nika/harness-image-folder@1` |
| `seat` | the route whose folder it is: `antigravity` |
| `state` | `read`, or why nothing was read: `turn_not_run` (a turn of the attempt did not run, as [02 §Harness images](./02-verbs.md#harness-images--images-normative) defines it; the attempt fails with that turn's own code, never `NIKA-AGENT-007`) · `session_id_refused` (the id is not one plain path component; judged when the session opens) · `absent` (no folder once the turns ended) · `linked` (a symbolic link on the folder's path) · `not_a_directory` · `unreadable` · `too_many_entries` (the folder lists more than 512 entries) |
| `listed` | how many entries the listing after the turns held |
| `new_entries` | how many of them were new to the turn, by name and by time |
| `stale` | how many were new by name only, their modification time earlier than the time noted before the first prompt (a copy that kept its time, a clock step); never opened |
| `images` | how many images of the task the read found; it stops at the fourth without `save:`, and under `save:` at the one that makes the delivery hold five |
| `not_examined` | how many new entries were left when the read stopped, counted and never opened; `0` when it examined them all |
| `skipped` | the first 16 new entries the read examined that are not images of the task, in name order, each `{entry, reason}`: `entry` is the name under the receive bound of 255 bytes, masked by the id rule of [§Harness tool-call observations](#harness-tool-call-observations-additive); `reason` is `directory` · `linked` (a symbolic link, or a file whose link count is not 1) · `not_a_file` · `not_an_image` · `incomplete` · `too_large` · `unreadable` · `delivered` (the bytes of an image the session delivered on this attempt) · `sent` (the bytes of an image the engine sent on this session) |
| `skipped_more` | how many more new entries the read examined that are not images of the task |

`images`, `not_examined`, the entries in `skipped` and `skipped_more` add up
to `new_entries`, and `listed` is at least `new_entries` plus `stale`. An image
of the task is never in `skipped`. A state other than `read` reads nothing: its
counts are `0` and `skipped` is empty. Under `save:`, a read that stops at the
image that makes the delivery hold five leaves the delivery refused with
`NIKA-AGENT-007` ([02 §Harness images](./02-verbs.md#harness-images--images-normative)); the
frame counts what the read found up to it. The frame holds no path of the
folder, no session id and no home. It is no permission decision. A reader that
does not know the kind ignores it and still checks the chain.

### Harness image requests (additive)

`agent_image_request_observed` is diagnostic Agent-class evidence: the text a
seat reported for a call that made an image, and the reference images the
call names when its seat reports them. It is the seat's own report, never
proof of the prompt the image model received, or of the reference images it
used. One recognizer is the exception: a `nika.draw` record is the engine's
own, written for a call of the tool it served the session, and its text is
the prompt the engine sent the image model. The text never enters `.output`
([02 §Harness images](./02-verbs.md#harness-images--images-normative)).

**Which calls.** A recognizer, bound to its route and closed per minor, says
which reported calls are image requests and which text a record keeps. Every
other call keeps its row alone, and a row never holds a raw input
([§Harness tool-call observations](#harness-tool-call-observations-additive)).

| `recognizer` | the call, as its adapter reports it | `prompt_role` | the text kept |
|---|---|---|---|
| `codex.image_generation` | on the `codex` route, the call titled `Image generation` (measured on codex-acp 1.13.1 with codex-cli 0.174.0) | `revised_prompt` | the prompt as the image service rewrote it, which the call's end reports as `revisedPrompt` |
| `antigravity.image_subagent` | on the `antigravity` route, the call whose raw input names `TypeName: "image-generator"` | `subagent_brief` | the brief the seat's agent gave its image subagent, the raw input's `Prompt` |
| `antigravity.generate_image` | on the `antigravity` route, the call titled `Run generate_image` | `tool_prompt` | the prompt the seat's agent gave its image tool, the raw input's `Prompt` |
| `nika.draw` | on the `claude-code` seat route, for a task that declares `images.draw:` ([02 §Harness images](./02-verbs.md#harness-images--images-normative)), a call of the engine's own tool `draw_image` | `tool_prompt` | the call's `prompt`, as the engine sent it to the image model |

The `antigravity.image_subagent` reading was measured on Antigravity's 1.5.22
release. The `antigravity.generate_image` reading was measured on its 1.5.24
release, in a session opened with an agent profile, where the seat's agent
calls its image tool itself. On the `antigravity` route the title is read
first: a call titled `Run generate_image` is read by
`antigravity.generate_image` whatever its raw input holds, and only another
call can be read by `antigravity.image_subagent`. The title alone decides
that match. Of the three, only `antigravity.generate_image` reads reference
images: the paths its raw input lists as `ImagePaths`. The last raw input or
output a call reports decides its text and its references.
`antigravity.generate_image` and `tool_prompt` exist only in `@2` and
later: a `@1` record that names either is malformed. `nika.draw` reads the
call's `references` argument as its references, judged as below; its
record exists only in `@3`, the only schema whose `source` may be
`engine_served` and that holds `request_sent`: a `@1` or `@2` record that
names either is malformed, and so is a `@3` record of another recognizer
or source.

**When a record is written.** Right after its call's row: when the call
reaches a final status, or when the turn that left it open ends. A call with
no row (one past the task's 256 rows, or still open when the producer stopped
reading the session) has no record. A `nika.draw` record is written when the
engine answers its call, drawn or refused, whether or not the seat reports a
row for that call.

**The record.** Each frame carries `task`, `attempt`, optional `iteration`,
and `harness_image_request`: one compact JSON object, serialized as JSON text,
with exactly these keys, in any order. A producer writes a record a harness
reported as `nika/harness-image-request-observation@2` with the fifteen keys
of the table but `request_sent`, and a `nika.draw` record as `@3`, the keys
of `@2` and `request_sent`, sixteen. A reader accepts `@3` and `@2`, and
also `nika/harness-image-request-observation@1`, an earlier producer's,
which holds the first ten keys alone; it reads the five keys `@1` lacks as
unknown, never as `false` or zero. No
key is ever `null` but `prompt_bytes`, `matched_prefix_bytes`, `references`,
`references_more` and `references_outside`, each where its row says.

| Key | Meaning |
|---|---|
| `schema` | `nika/harness-image-request-observation@2` for a record a harness reported (`@1`: an earlier producer's); `@3` for `nika.draw` |
| `source` | `harness_reported`; `engine_served` for `nika.draw` |
| `tool_call_id` | the call's id, under the receive bound and the id rule of [§Harness tool-call observations](#harness-tool-call-observations-additive): its row's. For `nika.draw`, the id the engine gives the call it serves: `nika-draw-<n>`, *n* counting the attempt's calls of its tool from 1 |
| `recognizer` | the recognizer above |
| `prompt_role` | `revised_prompt` · `subagent_brief` · `tool_prompt`, the recognizer's |
| `prompt` | the text, bounded and masked (below); empty when the call reported none |
| `prompt_bytes` | the size of the text as the harness sent it, in bytes; `null` when it reported none |
| `prompt_cut` | `true` when the receive bound left bytes of the text out |
| `in_sent_prompt` | `true` when the whole text, as the harness sent it, appears byte for byte as one contiguous part of a prompt the engine sent on this session; `false` otherwise, and when the call reported none |
| `status` | the call's last status, its row's. For `nika.draw`: `completed` when the image was drawn, `failed` when the call was refused or the provider failed |
| `request_sent` | `nika.draw` only (`@3`): `true` when the call's request was sent to the image model, the call then counting against `max:` (drawn, failed by the provider, or cut by the attempt's stop); `false` when the call was refused before its request |
| `verbatim` | `true` when the text is verbatim in a prompt the engine sent on this session, whole lines of it (below); `false` otherwise, and when the call reported none. It never says that the text was the image prompt a workflow meant |
| `matched_prefix_bytes` | the size in bytes of the longest prefix of the text that a prompt the engine sent on this session holds from the start of one of its lines (below); `0` when none does; `null` when the call reported none |
| `references` | the judged reference images the call names that lie in the session directory, each as its session path (below), at most 16, in the order the call names them; `[]` when it names none there; `null` when its recognizer reads no references, or its raw input holds no `ImagePaths` list (for `nika.draw`: the call names no `references` argument) |
| `references_more` | how many references the call names that `references` leaves out without counting them outside: the session paths past its 16th, those longer than 512 bytes as judged, before the mask, and every reference that is not judged (below); `null` when `references` is |
| `references_outside` | how many judged reference images the call names that are not session paths (below); `null` when `references` is |

Seven keys are judged on the whole text, as the harness sent it, before the
bounds and the masking below: `prompt_bytes`, `in_sent_prompt`, `verbatim` and
`matched_prefix_bytes` on the text; the last three on the references.

**Lines and bytes (normative).** A prompt the engine sent is the text of one
text content block it wrote in a `session/prompt` request on this session.
Every such block counts, for instance the task's prompt or a repair it sent
after, and each block is a prompt of its own,
never joined to another. Bytes are those of the UTF-8 encoding of the text and
of the prompt, as decoded from their JSON strings. A line ends at a line feed
(U+000A) or at the end of the text or the prompt; a line feed that ends the
text or the prompt opens no further line, so `a` followed by a line feed holds
one line, and the empty text none. The trailing whitespace of a line is the
run of spaces, tabs and carriage returns that ends it.

- The text is *verbatim* in a prompt when at least one of its lines is not
  empty once its trailing whitespace is removed, and its lines, each with its
  trailing whitespace removed, equal in order a run of consecutive lines of
  the prompt, each with its trailing whitespace removed. A text whose lines
  are all empty or whitespace is verbatim nowhere.
- A prefix of the text is held from a line's start when the prompt holds its
  bytes from the prompt's first byte or from the byte after one of its line
  feeds. The longest such prefix ends on a UTF-8 scalar boundary of the text:
  `café` against `cafè` holds 3 bytes, not the 4 that their shared lead byte
  would give.

The two judgements do not imply each other. `abc` followed by a line feed,
against the prompt `abc`, is verbatim and holds 3 of its 4 bytes; `A small`,
against the prompt `A small boat`, holds all its bytes and is not verbatim. A
reader holds `matched_prefix_bytes` to at most `prompt_bytes`.

**Session paths (normative).** The session directory is the directory the
engine named as the session's working directory (`cwd`) when it opened the
session, as it named it. It need not be the project root of
[02 §Project files](./02-verbs.md#project-files---file--normative): a
reference is judged against the session directory alone, whose own path is
taken lexically too, and neither it nor anything above it is read.

- *Lexically.* A reference is a JSON string; any other value counts outside.
  Its components are taken in order, from the filesystem root when it is
  absolute and from the session directory when it is relative. An empty
  component (from `//` or a trailing `/`) and a `.` component are dropped. A
  `..` component drops the component before it, and the reference *leaves*
  the session directory when the path so far, after a `..`, is neither the
  session directory nor inside it.
- *Links.* Each time a component is added and the path so far lies strictly
  inside the session directory, the producer reads that path without
  following a link (`lstat`, or `AT_SYMLINK_NOFOLLOW`) on the machine, when
  the record is written, going down from the session directory, components
  a later `..` drops included, since the image tool resolves through them.
  A symbolic link, or a read that fails for any reason but the path's
  absence (a permission refused, a component that is not a directory, a
  loop), makes the reference count outside, and no further component of it
  is read. An absent path is no link, and a file or a directory that is no
  link leaves the reference as it was.
- *The result.* The reference is a session path when it never left the
  session directory, no read made it count outside, and its final path lies
  strictly inside the session directory. A session path is written relative
  to the session directory, its components joined by `/`, with no leading
  `./` and no trailing `/`. Every other reference, the session directory
  itself included, counts outside and is never written.
- *Which are judged.* The producer judges the first 64 references the call
  names, in order, except a string longer than 1,024 bytes as named (its
  UTF-8 encoding, before any lexical step). Any other reference is not
  judged: no path of it is read, it is never written, and it counts in
  `references_more`, never in `references_outside`. The 16 and 512 bounds
  apply to judged session paths alone. So, when `references` is not
  `null`, its length, `references_more` and `references_outside` add up to
  the number of references the call names.

The producer reads nothing else of a reference: it never opens, reads or
follows one. A `nika.draw` call is not this producer's reading: the
engine reads the references of a call it serves under
[02 §Harness images](./02-verbs.md#harness-images--images-normative), each
read judged against `permits.fs.read` and written as its `permit_checked`
frame.

**Bounds and masking (normative).** In this order:

1. *The receive bound.* The text is bounded to 32,768 bytes as received: a
   longer one becomes its longest head that ends on a UTF-8 scalar boundary
   and leaves room for `…` (U+2026, 3 bytes), then `…`.
2. *The mask.* Every occurrence of a run secret, as written or JSON-escaped,
   line feeds between its bytes included, and, when the text ends with the
   bound's `…`, the longest tail before it, of 4 bytes or more, that is the
   head of such a secret. Hits that overlap or touch are merged, and each
   merged range becomes `***` (three U+002A).

Each session path in `references` is masked by the same rule, without the
tail rule of the bound. The 512-byte bound applies to the path as judged,
before the mask: a longer path is left out (`references_more`), and a masked
path, never cut, may be longer.

The text is never folded, so its line breaks stay. It has no display cut and
no digest: a digest of a text that held a secret would let a guess of the
secret be checked. `in_sent_prompt` and `verbatim` say whether the text passed
as is, and `matched_prefix_bytes` how far it did from a line's start, never
what differs. A byte of the text or of a path grows to at most 6 bytes in the
record's JSON text (`***` for a short hit, an escaped control character), so
a record holds under 250,000 bytes; a reader treats a `harness_image_request`
longer than 262,144 bytes (256 KiB) as malformed.

The receive bound precedes the masking: it can keep the head of a secret
shorter than 4 bytes before its `…`, and that head stays in view. Also outside
what the masking finds: a secret the seat rewrote or encoded (in base64 or
URL-encoded, one character changed, a carriage return or an indentation inside
it), a secret split across two calls, and a credential the run does not hold
as a secret (the seat's own sign-in, the environment it inherits, the contents
of a file its own tools read). It is the one kind that keeps text of a call's
raw input or output, up to 32,768 bytes per call, and the session paths of
up to 16 reference images. `prompt_bytes` gives the
size of the text as the harness sent it, so a text masked whole still shows
its length.

**A withheld record.** A producer that cannot write a record it understands
writes `harness_image_request` with the exact value `***`, as for a row: never
a request, never malformed, never joined.

**The join.** A reader joins a record to its row by `task`, `attempt`,
`iteration` and `tool_call_id`. On the `codex` route the observation of the
image the call made carries the same `tool_call_id`. An image from a session
folder carries the record's id in `request_tool_call_id` when its attempt made
exactly one recognized request. An image the engine drew carries its
`nika.draw` record's `tool_call_id`, and its observation follows that
record. Records, a `nika.draw` record included, lie where rows lie (after their task's
start, before its terminal frame, and never after the run's terminal workflow
frame). A reader that does not know the kind ignores it and still checks the
chain.

### Harness sessions (additive)

`agent_session_opened` is diagnostic Agent-class evidence: one frame per
session an attempt of an `agent:` task opens with an agent application,
written when the application answers the opening with the session's id,
before the first prompt. It carries `task`, `attempt`, optional `iteration`,
and `harness_session`: one compact JSON object, serialized as JSON text, with
exactly two keys, `schema` (`nika/harness-session@1`) and `session_id`, the
id under the receive bound and the id rule of
[§Harness tool-call observations](#harness-tool-call-observations-additive).
The id names the session in the application's own records (its transcript,
and on the `antigravity` route its session folder), so a reader can find
them; writing the frame opens none of them. It is no permission decision and
no proof of what the session did. An attempt refused before its session
opened writes none. A reader that does not know the kind ignores it and still
checks the chain.

### Approval attestations (additive)

`approval_decided` attests one decided gate ticket
([10 §The two judges that remain](./10-authority.md#the-two-judges-that-remain)
(4)): `task` · `mode` · `decision` (`allow` · `deny`) · `source` ·
`shown_hash` · `run_nonce` · `ttl_seconds` · `ttl_remaining_seconds` ·
`operator` (attribution, never authentication), and when known `digest`
(the ticket's) · `why` (the law a refusal applied) · `question` · `answer`.
`source` names where the decision came from: `resume` (an answer bound to
the paused ticket) · `cli` (an answer supplied when the run was launched) ·
`policy` (the gate's `default:`) · `builtin` · `engine` (a refusal the engine
settled) · `standing` (a standing consent record). `answered` is present, as
`terminal`, only on a decision a person answered at the interactive run's own
ask: the engine showed the question and read the answer on a terminal no agent
host marks. An answer supplied at launch, or bound by a resume invoked by hand,
never carries it. Only such a decision can be kept as a standing consent (10,
standing consent (a)).

`consent_reused` stands beside the `approval_decided` whose `source` is
`standing`, in the same chain: `task` · `record` (the record's digest) ·
`shown_hash` · `world_hash` · `effect_level` (`reads_only` ·
`writes_inside` · `writes_outside` · `sends_out` · `launches_programs`) ·
`expiry` (`set` · `none`) · `expires_in_seconds` (present exactly when
`expiry` is `set`) · `started_by` (`operator` · `agent` · `beat`: who
started the run, 10 standing consent (k)) · `runs_used` and `runs_limit`
(present exactly when the record admits agents: the runs counted in the
last 24 hours, this one included where it counts, and the record's
number N, 10 standing consent (l)). A reader never reads a `standing`
decision as a fresh one.

### Standing consent world (additive)

A run a standing consent record may later be granted from (10, standing
consent) journals the world it ran in, so that a grant can rebuild it from
the journal alone. The opening frame carries either `standing_world` (the
keyed digest of the world's members other than the inventory),
`standing_inventory` (the sha256 of an inventory sidecar) and
`standing_workflow` (the workflow's path from the project root: its parts
joined by `/`, no `.` part, never climbing), with `standing_env`: the names
of the environment values a record that admits agents would bind, each
once, in byte order, `HOME` always among them, joined by `,`. It is written
only when the run can name them all, so never for a run with a secret or a
connection credential that does not come from the environment, with a task
that runs on a seat, or with a name that holds a `,`; or
`standing_unavailable`: why the world could not be established, one fixed
reason, never an error's text (`child_workflow` · `workflow_outside` ·
`workflow_name` ·
`no_home` · `guard_folder` ·
`standing_key` · `bounds` · `unreadable` · `reach` · `sidecar` · `model`, a
model known only while the run runs). Such a run is
never granted a record. The sidecar is a file named by its own sha256 in
`.nika/standing-inventory/`, beside the traces folder, which holds journals
alone; it lists every file the read reach holds with a keyed checksum
each, and every folder, what 10 standing consent (b) never inventories
aside. Every terminal frame of such a run, a pause's
included, carries `reads_matched` (whether every read of the run agreed with
that inventory) and `written_paths`: one JSON object, serialized as JSON text,
naming each file a write of the run landed on with the keyed checksum of its
bytes at its last landing, or `unjudged` where the path climbs or leaves the
project, where its bytes are not known, or where the run wrote other bytes to
it and later put the inventory's bytes back. A write that lands on the
inventory's own bytes leaves the file judged. Keyed checksums never show a file's plain digest. A reader that does
not know these fields ignores them and still checks the chain.

## The permit witness (normative · REQUIRED · NEP-0007)

Every permit decision taken at the dispatch boundary is a
`permit_checked` frame · granted AND refused alike: the exec program
gate, the tool grant, the taint re-gate ([10](./10-authority.md) ·
NEP-0004), the environment composition (NEP-0005 · the passed names),
and the data-as-code sink (NEP-0006). The per-operation fs/net
enforcement decisions live inside the builtin sinks (their refusals
surface as typed task failures; their allow-side witness is the
declared v1 residual · NEP-0007 law 2). The frame's fields name the `gate` (the
bound consulted), the `decision` (`allow` \| `deny`), the `why` (the
law applied), and the `task`. A builtin that starts an engine-fixed
program as part of its own contract (`nika:tts_generate` with
`provider: system` · [stdlib](../stdlib/builtins-v0.1.md)) is journaled as
the BUILTIN's effect, never as an `exec:` decision: one frame with
`plane: builtin`, the program as `gate`, `decision: allow`, and a `why`
naming the builtin — no `permits.exec` grant is consulted or implied.
The decisions an agent task's harness session takes (its confinement, each
ask judged, each client method refused) are `permit_checked` frames too, with
the `plane`, and they also carry the task's `attempt`, inside a `for_each`
item its `iteration`, and, for an ask that named its call, the call's
`tool_call_id` ([§Harness tool-call observations](#harness-tool-call-observations-additive)).
This is a CONFORMANCE requirement on the
ENGINE, not a wire bump: the frame grammar is unchanged (one more kind
in the stream), so `trace_format` stays 2. A journal from an OLDER
conformant engine simply lacks the frames: `nika trace verify` reports
a run that exercised effects with zero permit-decision frames as a
FINDING (the witness is absent · the journal is old or the engine is
not NEP-0007-conformant) · never FORGED (the chain still holds), never
a crash.

The witness is what makes invariant 4 · judged = executed = attested ·
CHECKABLE: the static judge's verdicts, the runtime's decisions, and
the journal's frames speak the same boundary, and the conformance
differential replays the same inputs through checker and engine and
FAILS on any verdict divergence.

## The end of the run (normative · the teardown seal and `incomplete`)

The chain proves the sequence; the run's END is a separate claim, and
it has three parts.

**1 · The seal binds the teardown.** A `run_sealed` frame's `covers`
object carries the classic four — the chain `head`, the frame `events`
count, the `workflow` hash, the `engine` — and extends **additively**
with the teardown facts: `receipt_digest` (the receipt folded at the
seal instant, over this seal's own pre-seal chain facts), `budgets`
(the consumed ρ, present only when metered — never a fabricated zero),
and `effects` (the exercised ε beside the declared bound). A seal
without teardown facts stays **byte-identical** to the classic
four-field form and verifies exactly as before; a seal that carries
them binds them under the same signature. One signature surface, not a
second artifact.

A failed run owes the same seal an **attested quarantine**: when it
dies after producing partly-written outputs, the teardown names those
artifacts and marks them quarantined, and a quarantined artifact
re-entering as a later run's input is a finding. v1 owes the NAMING and
the CONTAINMENT — not the undoing. Compensating actions across services
are a different problem and stay out; what a half-written file must
never do is pass for a whole one.

**2 · A journal with no terminal frame is `incomplete`.** A chain walk
that reaches no lifecycle-terminal frame (`workflow_completed` ·
`workflow_failed` · `workflow_cancelled` · `workflow_paused` ·
`run_sealed`) classifies the journal **`incomplete`** — and that
classification is the READER's, never a frame the dying process emits.
A process killed mid-flight cannot attest its own death: any protocol
that asks it to is vacuous exactly when it matters, so the verifier —
the only party guaranteed to exist at reading time — carries the name.

`incomplete` is **never** success and **never** silently equal to
failure or to forgery: the chain still binds, so the journal is
honestly what it is — a run whose end is unknown. Before it had a
name, « no verdict » was routinely read as « fine ». The verifier's
exit says it too: `incomplete` exits on its own class (5), never on
the ladder a finished walk climbs (0) and never as forgery (2).

**3 · Judged ≠ booted is a refusal.** A check report stamped with the
semantic hash of the workflow it judged must match the workflow the run
is booting. On mismatch the run REFUSES **before its first frame** —
zero events, no file (the lazy-open law above) — rather than producing
a journal a reader must later distrust. The grain is SEMANTIC: a
cosmetic edit (whitespace · a comment) re-keys nothing and never
refuses; a content edit does, structure-preserving or not. An
UNSTAMPED report skips the clause — the stamp is the producer's opt-in,
and the trust backstops stand either way.

## The fold law (pointer)

Every proof consumer reads THIS stream: the receipt folds from it
([15](./15-proof.md)), `--resume` replans from it, `nika trace
show|replay` renders it, the verify walk re-hashes it. One stream, no
side-channel.

**Resuming across engine versions is judged, never assumed**
(normative) · a journal records the `engine_version` that wrote it. A
resume under a DIFFERENT engine is either an explicit refusal naming
both versions, or a compatibility the operator DECLARES — and the
declaration must name the recorded version exactly (a journal from
before versioning is named `unrecorded`). A blanket force is not
available, because a blanket force is precisely the silent degradation
this law retires: the old implicit fallback quietly replanned an empty
plan and called it a resume. The declared compatibility is journaled on
the new run's boot manifest, so the attestation says under whose
authority the versions were crossed.

## A recovered task on resume (normative)

A resume serves a settled task from the journal only where the task and
its inputs are unchanged. This section judges a task the journal
records as `success`/`recovered` ([13](./13-outcomes.md)) whose
`on_error` holds `recover:`, or as failed by its re-evaluation (rule 2)
or by rule 6, on every resume, the answer to a gate included. A task
recorded `recovered` by `on_error: skip` (a `for_each` row) is served as
any settled task.

**What a recovery journals.** The `task_completed` frame of such a task
carries two additive fields beside `def_hash` and `input_hash`:

- `def_hash_core` · the `def_hash` recipe with the value of `recover:`
  alone left out: everything else `def_hash` covers stays in it,
  `on_error`, `on_codes` and what the recipe adds beyond the written
  text included;
- `recover_identity` · the JCS+blake3 digest of the render of
  `recover:` over the projection below. It is absent where the render
  would carry a secret value. For a `for_each` task it is the
  JCS+blake3 digest of the pairs (`index`, the identity of that row's
  render), one per recovered row in index order, and it is absent where
  any recovered row has none.

The projection reads each `tasks.<id>` the render reads as a resume
rebuilds it, when the recovery first settles and on every resume alike:
a task a resume would serve reads as `success`/`normal` with no `error`; a
task evaluated again by this section reads as `success`/`recovered` with
its `recovered_from` as its `error`; any other task reads with the
`output`, `status`, `cause` and `error` its terminal frame's outcome
gives. Each reads with its `output:` bindings recomputed from that
output, and with the clocks left out: `started_at`, `ended_at` and
`duration_ms`. These are frame fields: the outcome record (13) is
unchanged.

**The rules.**

1. **Its action never runs again while it is unchanged.** Unchanged
   means its `def_hash_core` and its `input_hash` both equal the
   journal's; where the journal has no `def_hash_core`, its `def_hash`
   is compared instead. Any other change (the task edited, `on_error`
   removed, `on_codes` narrowed, a `for_each` list changed, an input
   changed) runs the task again, as any changed task.
2. **Its `recover:` is evaluated again**, against the resumed run's
   records, whatever it holds, a constant included. A `for_each` task
   evaluates it per recovered row, with that row's `item`, `index` and
   `with:`; a row whose evaluation would wait for a task fails at once,
   as a live iteration does. Where the render's identity equals the journal's
   `recover_identity`, the journaled value is served; where it differs,
   or the journal has none, the task settles with the evaluated value.
   A recovered value the journal holds only by its length and digest is
   never served: the task settles with the evaluated value. A row that
   was not recovered and whose bytes the journal withholds is an action
   output the journal does not hold: the task runs again, as any settled
   task whose output the journal withholds. Where the evaluation itself
   fails, the task settles `task_failed` with the render's error, no
   `task_started`, no spend and the recorded `attempts`; `on_error` and `retry:` do not
   apply again, as for a live recovery whose render fails
   ([05](./05-errors.md#recover-reference-resolution-normative)). No
   `task_recovered` precedes that `task_failed`. It journals the mark on
   that frame, as rule 4 names it, with no value, and carries these
   additive frame fields, the outcome record (13) unchanged:
   `reevaluated: true`, the recorded `recovered_from` as one error object,
   `def_hash`, `def_hash_core` and `input_hash`, and a `for_each` task's
   recorded `items` rows as rule 4 carries them; never an `output` or a
   `recover_identity`. A resume of that leg judges the task by this
   section, as a recovery whose journal has no `recover_identity`. A
   `for_each` task's rows that were not recovered have no bytes in that
   frame: on that resume the task runs again, as for a row whose bytes the
   journal withholds.
3. **That evaluation is judged as a live recovery is**: its labels come
   from what it reads, secrets are masked as in a live recovery, and a
   recovered `nika:prompt` gate still holds no approval.
4. **Each leg journals the mark**, in place of the `task_cache_hit` a
   served task journals ([08](./08-out-of-scope.md)): `task_recovered`
   with the recorded `code` and `reevaluated: true` (additive), then
   `task_completed` with outcome `success`/`recovered`,
   the recorded `recovered_from` and `attempts`, `duration_ms: 0`,
   `def_hash`, `def_hash_core`, `input_hash`, and `recover_identity`
   when there is one. No `task_started` precedes it, and it carries no
   cost, usage or tokens: the leg that ran the action counted them. A
   `for_each` task's frame carries its recorded `items` rows without
   each row's evidence of the leg that ran it (`duration_ms`,
   `model_reported`, `model_reported_source`); `child` stays. A run
   view therefore counts the recovery once per leg.
5. **A leg that pauses before a recovery settles** journals that task's
   evidence at the pause, before `workflow_paused`, in the order a live
   settle uses: its `task_started`, its `task_retrying`,
   `permit_checked` and `lift` frames, and its agent observation rows
   (§where the rows are). Its `workflow_paused` frame carries an
   additive `parked` array: one row per such task, with `task`, the
   error's `code`, `message` and `transient`, `attempts`, `def_hash`,
   `def_hash_core`, `input_hash` and `cost_usd`, never its rendered
   `with:`. The task's spend is that row's `cost_usd`, and it is counted
   in `workflow_paused.total_cost_usd`; no other frame carries it, and a
   reader that re-sums a leg's spend reads each `parked[].cost_usd`. The
   task has no terminal frame in that leg. The leg that resumes settles
   the recovery by rule 2 and journals it by rule 4, its
   `recovered_from` built from the `parked` row, and that frame carries
   no spend. A recovery evaluated again that waits again, behind a later
   gate, ran nothing in that leg: it journals only its `parked` row, with
   the recorded `code`, `message`, `transient` and `attempts` and the
   three hashes, no `task_started` and no `cost_usd`.
6. **Under a declared compatibility** (§the fold law) whose hash recipe
   differs from the journal's, the hashes are not compared. Where the
   task's `on_error` still recovers the recorded `code`, `recover:` is
   evaluated again and the task settles by rule 2; otherwise it settles
   `failure` with the recorded error. Its action never runs again. That
   `task_failed` carries the fields of a failed re-evaluation (rule 2)
   without `reevaluated`; its `recovered_from` marks it. A later resume
   evaluates its `recover:` only where its `on_error` recovers the
   recorded `code`, and settles `failure` otherwise.

## Conformance

A v1-conformant engine MUST ·

1. Write one chained NDJSON journal per run that emits at least one frame (lazy open · append-only · infallible rider)
2. Open with the version-2 prologue (the manifest fields above · `trace_format: 2`)
3. Chain every line to the previous line's exact bytes (genesis-tagged · the head reported at run end)
4. Emit a terminal workflow frame (`workflow_completed` \| `workflow_failed` \| `workflow_cancelled` \| `workflow_paused`) and a terminal task frame per settled task
5. Emit a `permit_checked` frame for every permit decision, granted and refused alike (NEP-0007 · the witness)
6. Tolerate unknown members, fields, and kinds when READING a journal (the additive law · report « unrecorded », never guess)
7. Classify a journal reaching no lifecycle-terminal frame as `incomplete` when READING it — never as success, never as forgery (§the end of the run)
8. On resume, for a task the journal records as `success`/`recovered` by `recover:`, or as failed by its re-evaluation, and that is unchanged, unless rule 2 runs it again: settle it with the value of its `recover:` evaluated over the resumed run's records, or `task_failed` where that evaluation fails; journal `task_recovered` with `reevaluated: true` for it in each leg where it settles with a value, and the mark on its `task_failed` otherwise; and journal no `task_started` and no spend for it in that leg (§a recovered task on resume)

---

🦋 *Related · [15 · Proof](./15-proof.md) · [10 · Authority](./10-authority.md) · [07 · Conformance](./07-conformance.md)*
