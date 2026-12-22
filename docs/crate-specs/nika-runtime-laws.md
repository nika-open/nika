# nika-runtime-laws — crate spec

| Field | Value |
|---|---|
| Status | **ADMITTED member** of the `nika-runtime` unit (ADR-127 · the size-cap member split · D-2026-07-09-N1: one architectural unit in two workspace members). Never a new unit. |
| Layer | **L3 — runtime** (the same row as `nika-runtime`) · `publish = false` · one public surface re-exported by the operator crate at every historical path. |
| Sub-tier | L3-laws — what a run obeys before and after it executes; nothing here dispatches a task or folds a definition. |
| Design | Existing law modules: `errors` (the one-voice `RuntimeError`) · `contract` (the typed `outputs:` contract) · `compat_record` (the public record mirror) · `origins` (input origins) · `known_values` (the envelope's values and what a `when:` decides from them before the first task) · `run_facts` (the instant a run serves and the silence it covers) · `identity` (the engine identity + the build-support pins) · `integrity` (the record integrity law · `ValueTaint`) · `secret` (the secret resolver seam · the redacting sink) · `sandbox_select` (the sandbox verdict for a command) · `witness` · `stamp` (the event stamp seams) · `resume_fields` (the resume projection's payload field names, and the one list of the event fields that hold a run's content: the redacting sink reads `PAYLOAD`, a redacted evidence pack `content()` and, for a field on no list, `is_structure()`) · `retry` (pure backoff arithmetic) · `image_room` (received-image custody: the admitted project held by descriptor, one finite rooted room per store operation, dropped operations joined on demand) · `stack` (a nested run's same-thread stack mechanics, imported privately by the child call) · `approval` (the approval ticket, its single-use claim, what it names as released and what changed in words, the grants of `permits:` one task can use, the `nika:prompt` task form, the attestation of a decision, the standing consent types) · `canonical` (the one RFC 8785 + blake3 digest the resume identity and the ticket share) · `definition` (the canonical value of a task as written, and the parts of its identity beside it) · `prior` (a prior success folded from a trace, and the records a leg carries on for the next one). |
| LOC budget | ≤15k crate · ≤1500/file · ≤100/fn (Diamond caps) — the descent leaves `nika-runtime` at 13 234 lines (1 766 below the wall) and this member ≈ 1.8k. |
| IMPL | live · `scripts/crate-metrics.sh nika-runtime-laws` |
| Crate version | tracks workspace · License `Apache-2.0` · Edition 2024 · Publish `false` |
| ADRs | **ADR-127 (this member)** · ADR-110 (the member-split precedent) · ADR-022 / ADR-024 (the size-cap law) |
| Error range | the runtime's (`RuntimeError` lives here and is re-exported by `nika-runtime` unchanged) |
| Reference | the one-door program's wave 7 (the runtime at 14 999 of 15 000 lines) |

---

## What it must NOT own

The wave engine · dispatch · settle · recover · the pause plane and the approval book (what a gate binds, the admission of an answer, every refusal) · the resume projection (the stamp of a task over its rendered inputs · the skip verdict · the held secrets) · the boot trust judgement (`trust`) · the semantic IR (`proof::ir`) · the composition root — everything that executes or folds stays in `nika-runtime`.

## The tests that admit it

- every historical path holds: `nika_runtime::{RuntimeError, TaskRecord, TaskStatus, TerminalCause, InputOrigin, input_origins, WorkflowSecretResolver, RunFacts, ScheduledForSource, identity, sandbox_select, resume::fields, EventSink, Stamper, DeterministicStamper, SystemStamper, VecSink}` compile and behave as before (the consumers' batteries: `nika-cli` · `nika-cli-host` · `nika-service-execution` · `nika-serve` · `nika-session` · `nika-dap`);
- the moved modules' own tests run in the member (`cargo test -p nika-runtime-laws --lib`);
- `nika-runtime`'s battery and its integration gates (`budget_gate` · `cancel_gate`) are unchanged;
- the crate-size vector is GREEN for both members; the layering check refuses no edge (L3 → L0..L2 only).

## Boundaries (the seams the operator crate reaches)

`TaskContract{of, lowered, check_fit}` · `known_values::{EnvelopeValues, envelope_values, …}` · `run_facts::{RunFacts, ScheduledForSource}` · `decode_bytes` · `ValueTaint{of_task, bare, label}` · `task_integrity` · `scrub_outputs` · `RedactingSink` · `REDACTED` · `resolve_secrets` · `SandboxDecision` · `SandboxVerdict` · `select_command_sandbox` · `PermitWitness` · `PermitDecision` · `approval::{consume, recorded_file, changed, released, reach, ClaimError, ApprovalAttestation, compose_operator}` · the prompt task helpers of `approval` · `approval::standing::{admission_fields, standing_hit}` · `canonical::{MARK, fold_numbers, jcs_blake3}` · `definition::{definition_value, authored_beside, action_beside, action_value, …}` · `prior::{withholds_bytes, withheld_len, withdraw, carried, carried_tasks, read_carried}` — `pub` here, `pub(crate) use` in `nika-runtime`.

### A case file's samples and the answers a run did not use

Descended verbatim from `nika-runtime` at its 25k wall (ADR-154 · 2026-12-22); every
`nika_runtime::…` path holds. None of it dispatches a task:

- `samples` · a case file's sample answers, judged against their tasks before any runs
  (`SampleBook::admit`), and the tally of what answered each model step. The runtime asks the
  book where a step would send its request. The judgment is `nika_verb_infer::conforms`, the one
  L3 → L2 edge of this member
- `unused_answers` · the `--answer` bindings a finished run did not use, and why
- `contract::task_schema` · the schema a model step answers, one reading for the dispatch and the
  samples

### Received-image custody

`image_room::ImageRoom` is the `BlobStoreDyn` the runtime attaches to a seated
harness. `open` holds the admitted root through `nika_fs::OwnedDir` (refusing a
symlinked component) and writes nothing. Every operation clones that descriptor
into a fresh `RootedFs` with its own finite `EffectLedger` (one image of at most
`IMAGE_MAX_BYTES`, its sidecar and created directories), runs `FsBlobStore`
below `.nika/blobs`, then seals and drains before answering: no sealed ledger
outlives an operation, so a runtime runs any number of times. A dropped
operation is sealed synchronously in its lease's `Drop`, and its join (a pinned
future) is listed. A join always has exactly one owner: `drain_dropped` takes
the listed joins, polls them without holding the lock across a wait, and hands
the unfinished ones back if it is abandoned, so the next call resumes them
(`pending_drains` counts what is listed). The runtime drains at the end of each
wave and before `run` returns. It takes received bytes only, never a
peer-reported path. It dispatches nothing and composes nothing: seating stays in
`nika-runtime`. The edges are L3 → L1 (`nika-fs`, `nika-blob`).

### Session-folder entries in the sink

An `agent_image_folder_read` frame's `harness_image_folder` and an
`agent_image_observed` frame's `harness_image` can hold names a seat's session
folder gave: each skipped entry's `entry`, and the `folder_entry` of an image
read from the folder (`secret/folder_entries.rs`). On a run with secrets, each
such name is masked by the id rule first (as the `tool_call_id` field: every
hit of every run secret, whatever its length, as written and JSON-escaped),
then the whole record is scrubbed as its field is. A folder record the sink
cannot read as a JSON object is withheld whole as `***`; an image observation
it cannot read is scrubbed as before. An image observation's `tool_call_id` and
`request_tool_call_id` are masked by the same id rule, so an image still joins
its call's row and the image request it names.

### Seat image requests in the sink

An `agent_image_request_observed` frame's `harness_image_request`
(`secret/image_requests.rs`) is skipped by the generic scrub and rewritten by a
pass that runs on every run, secrets or not. The record must be the kernel's
(`HarnessImageRequest::record`, `nika/harness-image-request-observation@2`):
exactly its fifteen keys, each of its shape, the role its recognizer's, a text
within 32,768 bytes and an id within 256, a text the bound cut ending with `…`,
`matched_prefix_bytes` and `prompt_bytes` both present or both `null`, the
three reference keys all `null` or all present on a recognizer that reads
references (at most 16 paths of at most 512 bytes), and the whole record
within 262,144 bytes; anything else is withheld whole as `***`. Its text is
never folded, cut or digested: every hit of every run secret, whatever its
length, as written, JSON-escaped and across line feeds (`hits::find`), and,
when the kernel's bound cut the text, the longest tail before its `…` that is
the head of a secret from 4 bytes (line feeds between its bytes included), are
merged and masked once.
Nothing cuts the masked text after. Each session path in `references` is
masked by the same rule, its hits merged, and never cut: a masked path may be
longer than 512 bytes. The id is masked as the `tool_call_id` field is, so the
request joins its row.

An `agent_session_opened` frame's `harness_session` holds the id a seat's
application answered the opening of a session with (spec 17 §Harness sessions).
On a run with secrets, its `session_id` is masked by the same id rule, then the
record is scrubbed as its field is; a record the sink cannot read as a JSON
object is withheld whole as `***`.

### Seat tool-call rows in the sink

`RedactingSink` treats an `agent_tool_call_observed` frame's
`harness_tool_call` as the seat notices are treated (`secret/tool_calls.rs`):
the generic scrub skips it and a pass that runs on every run, secrets or not,
rewrites it. The row must be the kernel's shape, key by key, or it is withheld
whole as `***`. The id is masked as a field is (`tool_call_id` is a payload
field, so an ask's decision and the row name the same masked id). The title
and each path are folded onto one line, every hit of every run secret, as
written and JSON-escaped, and the head of a secret before the kernel's cut
marker (from 4 bytes) are merged and masked once, and only then is the title
cut to its shown line (`HarnessToolCall::shown_title`), setting `title_cut`.
A `think` row's title (the agent's thought) is emptied first, whoever wrote the
row, `title_cut` false and `title_bytes` kept.

The rule is one rule, not an order of steps, and `secret/tool_calls/tests/sweep.rs`
holds it the way the notices' sweep does: five canaries, each written as given,
JSON-escaped and with its blanks broken over lines, at every offset across the
shown title's head end and tail start and the title's and a path's receive
bounds (1,037 cases, pinned), with one oracle: no 4 bytes in a row of any
form of the canary in any text of the row, the row still read, its filler in
view and a cut text still marked, and a near miss kept whole. Three mutants die
by it: no head rule at a receive bound, the display cut before the mask, and a
path folded but not masked. The id is outside the sweep: it has no head rule,
so an id the kernel's 256-byte bound cut may keep the head of a secret, and a
short secret can mask two ids into one (spec 17 states the first, the usage
page both).

### Native input capability

The shared engine identity advertises `inputsLiteral` for the CLI's bounded
`run --inputs-json -` producer. This additive token does not rename Serve's
`jobInputs` envelope capability or grant authority beyond declared inputs.

### Service tier capability

Both doors advertise `accessServiceTier`: the engine reads
`run.access.service_tier` and judges it on every route (honored where a measured
speed control exists, refused before any model call elsewhere). An engine
without the token refuses the key at parse, in both parse modes, so a client
that wants to admit a workflow declaring a tier requires the token first.

### Native compile capability

`supportedCapabilities` here is the NATIVE door's list; `nika-serve` projects
its own, so neither door can advertise a route only the other serves. The
additive `compile` token means exactly "`nika compile --json` speaks the
`compile_version` 1 foundation wire" (exact-skeleton CREATE, constant EDIT,
literal answers). It promises no authoring cognition beyond what that
document's provenance states, and it grants no authority.

### Terminal output projection and retry arithmetic

`secret::output_fields` serializes the resolved map through a capped writer:
whole compact JSON within `OUTPUTS_KEPT`, otherwise its exact byte count, or
a whole-map withheld marker if it cannot be encoded or represented. The
redacting sink examines terminal output JSON structurally: a key or a value
that holds a run secret withholds the whole map instead of publishing
rewritten JSON. Absence, an empty object, truncation and withholding stay
distinct.

One rule masks the run's secrets in every text the sink scrubs (an event's
fields, the notices aside) and in every returned value (`scrub_outputs`,
which also masks a failed task's record): every hit is found before any is
masked, and the union of the hits is masked once, each merged run of them
becoming `***`, so a secret that holds or overlaps another leaves no part of
either. A hit is an occurrence of a secret, as written or JSON-escaped
(serde_json's escaping), also where line feeds stand between its bytes: the
byte `\n`, and for the escaped form the escape `\n` too (never the second
half of an escaped backslash). A secret JSON-escaped twice, in a JSON text that
another one quotes, is a hit as it stands. The secret without its own line feeds is
sought in the text without its line feeds, and the hit covers the text from
the secret's first byte to its last. So a secret a seat said across two
messages of a turn, which the turn's text sets on lines of their own, is
masked whole in that text. A secret of line feeds only adds no such hit, a
secret shorter than 8 bytes is still sought only in the payload fields, and a
secret whose text without line feeds is shorter than 8 bytes is sought across
line feeds only there (and in a returned value).

A secret of 8 bytes or more is also a hit in three other spellings, line feeds
between its characters or not (`secret/encoded.rs`): in any ASCII letter case,
percent-encoded in part or whole (`%XX` in either case, once or twice, `+` for
a space), and in base64, standard or URL alphabet, padded or not, at each of
the three alignments a longer encoded text can give it. In base64 the hit also
covers the character on each side that holds some of its bits. The rule sees no
other encoding, no shorter secret so spelled, and no secret written with any
other character between its bytes. A field that identifies (the names of the
workflow and its tasks, the ids of a run and its child, the hashes:
`fields::IDENTITY`) is masked only where the secret stands as written: a resume
compares it by its exact text.

The runtime asks the same search whether a value may be recorded for a resume
(`HeldSecrets::found_in`): a text the sink would mask in a payload field is
never one a resume serves.

The runtime masks every error a task settles with before anything reads it:
its message with `HeldSecrets::mask_message`, its details with
`HeldSecrets::scrub` (all but `stopped_call`, which holds the engine's own
words). Both also mask the part of a secret beside an ellipsis where a writer
cut the text (`secret/cut.rs`), as the sink does in the label of a seat's ask
(`gate`). So the record, the run's settlement, the frame and a later task hold
one text. The name of a `for_each` item is masked before it is cut.

A task without `schema:` takes the turn's last message as its value, so the end
of a secret begun in an earlier message can stand there alone. The sink finds it
on the turn's whole text, which the frame carries as `seat_transcript`: the
hit's end is masked in the recorded value, in the terminal `outputs` (withheld)
and in the map the run returns (`RedactingSink::mask_tails`). The value the next
task of the same workflow receives is unmasked, as any value is; a workflow that
calls this one receives the returned map, masked. In a returned text that holds
more than the value, a value shorter than 8 bytes is not sought. A value derived from
it (a later task's answer, an `output:` binding) and the rows of a `for_each`,
whose frame carries no whole text of a turn, stay as written.

A seat's notices ride a frame as `seat_notices`, a payload field (a JSON array
of `{attempt, iteration, severity, title, description}` objects whose texts
arrive as the wire reader read them: as received but for a host's label,
bounded in bytes by the kernel). The sink writes back only rows it understands
(`title` and `description` strings, `severity` one of the kernel's words,
`attempt` and `iteration` unsigned numbers): a row with another key or shape,
like a field that is not that JSON, reads `***`. Before the sink, the wire
reader takes a host's label off the description's lines when every line that is
not blank starts with the title's label, `<name> says: `, the name 1 to 80
UTF-16 units without a colon (or with the description's first line's when the
title has none, that line keeping it), also a line that is only the label
without its blank (an empty last line the adapter trimmed). Claude Code puts
such a label before every line of a hook's message; the reader takes it off any
seat's notice of that shape, so a secret on several lines of a hook's message
is seen as written. The sink masks every run secret, whatever its length, as
written or JSON-escaped (serde_json's escaping), wherever it appears in a
notice's words once they are put on one line, whole, also when one secret holds
or overlaps another; from 8 bytes, in the three other spellings above; a secret
split between the title and the description at one of its blanks or line
breaks; and the head, from 4 bytes, of a secret the byte bound cut. A text the
byte bound cut is a folded text that ends with the marker `…`, so a text the
seat ended with its own `…` counts as cut. It does not see a head shorter than
4 bytes at that cut, a secret an adapter rewrote (in another encoding, its
markdown markers removed as claude-agent-acp's plain-text pass does, wrapped
inside a word), a secret another writer escaped (`\u00e9` for `é`, an escaped
`<`, `>`, `&` or `/`), a secret escaped twice, a secret whose own lines each
start with such a label (from any seat), or a secret spread over two notices.
One rule makes a row's lines: fold, mask, cut. Each text is folded with
`one_line`, whole; every hit is then found on the folded texts before any is
masked, with the forms of each secret (folded as written and JSON-escaped, once
when the sink is built): each occurrence of each form, overlapping ones
included; before the byte bound's marker, the longest tail that is a head of a
form; and the two parts of a form split at one of its blanks, the title
(without its marker when the byte bound cut it) ending with the first, or cut
by the byte bound, and the description starting with the second, or cut inside
it with 4 bytes or more of the form in view. The union of the hits is masked
once, each merged run of them becoming `***`, and `HarnessNotice::shown` cuts
the line (256 characters for a title, 1,000 for a description). Nothing is
masked after the cut, and no line runs past its bound.

`retry::{delay_ms, rand_unit}` owns the existing pure ramp, clamp and seeded
jitter arithmetic. Runtime keeps retry admission, attempts and injected-clock
sleep; moving the arithmetic grants no new execution authority.

### Nested-run stack mechanics

`stack::grown` is same-thread stack mechanics for the runtime's child call
(spec 14 · `NIKA-SEC-003` stays the only nesting limit). It creates, polls and
destroys the one borrowed, non-`Send` child future with at least a 4 MiB red
zone of native stack: in place when the thread has it, otherwise on an 8 MiB
`stacker` segment of the same thread, unmapped when the call returns. It
dispatches nothing, folds no definition, spawns nothing and offers no product
option; `nika-runtime` imports it privately (no re-export, no historical path).
The constants come from a measured unoptimized level (934 KiB on aarch64) and
the 8 MiB a CLI root run already has. The edge is L3 → `stacker` (MIT OR
Apache-2.0 · a safe API over `psm`).
