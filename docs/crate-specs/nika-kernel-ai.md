# Crate spec — `nika-kernel-ai`

| | |
|---|---|
| Status | Admitted (kernel 4-way split · census 2026-06-10) |
| Layer | L0.5 (TRAITS ONLY · zero I/O · zero impl) |
| Design | AI sibling — provider · memory · vision · context · genai |
| LOC budget | ≤5,000 src |
| License | `AGPL-3.0-or-later` |

## 1. Purpose

The AI sibling of the 4-way kernel split
(`docs/architecture/kernel-split-census-2026-06-10.md`) · 14 traits ·
`provider` (Provider supertrait + 5 ISP sub-traits) · `memory` (6 ·
the Connectome contract surface) · `vision` (VisionModel) · `context`
(ContextCompressor) · `genai` (OTel GenAI attribute types).

Modules flattened from `nika-kernel/src/ai/` (`crate::ai::genai` →
`crate::genai`). Depends on `nika-kernel-core` (vision traits use
`io::screen`/`io::ocr` types · sealed bounds use `core::sealed`).

## 2. Gate exemptions (documented per Rule 2)

Same as `nika-kernel-core` — mechanical move of 12-gate-admitted code ·
MUTATION inherited · BENCHMARKS/CANARY/PARITY N/A.

## 3. Invariants

- Depends ONLY on `nika-kernel-core` (+ external workspace deps).
- New AI traits (L2 verb admission cohort) land HERE.

## Admission and usage completeness

`InferResponse.usage_completeness` defaults to `UsageCompleteness::Unknown`.
`Complete` means all tariff-relevant token counts and subset relations were
validated; `usage_reported` alone does not establish completeness or billing.
The additive nontransient `ProviderError::AdmissionDenied` maps to NIKA-339 and
means a subsequent paid request was locally refused. Transport cancellation
cannot establish a no-charge outcome; provider billing can remain unknown.

## Explicit reasoning evidence

`InferRequest.reasoning_effort` optionally names a closed `ReasoningEffort`
(`low`, `high`, `max`). Absence preserves the route default; an output-token
cap does not imply a level. `InferResponse.reasoning_wire` optionally records
the thinking and effort words read back from the serialized request body by
the adapter. It is transmitted-configuration evidence, not a server attestation
of internal reasoning effort. An absent read-back stays unobserved.

## Harness image observations

`HarnessImage` carries a key, optional received decoded bytes,
MIME, received size and SHA-256, and an optional **reported** saved path. The bytes
are transient `Bytes`; after the verb persists them, `stored_blob` contains the
local CAS metadata and the observer carries no raw data. `observation()` emits a
small `nika/harness-image-observation@1` receipt, never inline image bytes. This
is received-content evidence, not a receipt for the peer's filesystem, an image-
generation model identity, invoice or permission. `HarnessEvent::ImageActivityObserved`
precedes `ImageObserved`; `HarnessOutcome.images` retains the received facts.
Paths must not be opened, copied or fetched merely because the peer named them.

The key is the peer's tool-call id for an image a call carried. An image the
client read from a seat's session folder has a local key instead, which starts
with NUL and is never written out; the client ignores a peer tool-call id that
holds a control character, so no call can claim that key. Such an image has
`HarnessImage.folder` (`HarnessFolderImage`): the route, the entry's name under
its bound, its modification time, and `request_tool_call_id`, the id of the
session's image request when it made exactly one
(`HarnessEvent::ImageRequestObserved`), else `None`. Its observation has
`source: seat_session_folder`, `tool_call_id: null` and no reported path.

`HarnessRequest.declared_images` (`DeclaredImages::{Value, Save}`) says what a
task that declares `images:` does with the images its session delivers. A route
with a session folder reads it only for such a task, and under `Save` refuses a
session id that is not one plain path component before any prompt.
`HarnessRequest.announce_session` asks for `HarnessEvent::SessionOpened {
session }`, sent once when the application answers the session's opening with
its id, before anything else of the session; a one-shot completion never sends
it.

`HarnessEvent::ImageFolderRead { read }` carries a `HarnessFolderRead`: its
`FolderReadState` (`read`, `turn_not_run`, `session_id_refused`, `absent`,
`linked`, `not_a_directory`, `unreadable`, `too_many_entries`), the listed, new,
stale, image and not-examined counts, and at most 16 `FolderSkip`s with their
`FolderSkipReason`, `skipped_more` counting the others. It is sent once per
session of such a task, before any image of the folder. Neither event is a
permission decision.

`HarnessEvent::ImageRequestObserved { request }` carries a `HarnessImageRequest`
(`nika/harness-image-request-observation@2`): a reported call that made an
image, as a recognizer of the session's route reads it, sent right after that
call's `ToolCallObserved`. It holds the call's id, its status, the text the seat
reported for it under a 32 KiB receive bound (its `…` included), the text's size
as sent, whether that text, not empty, appears as is in a prompt the client
sent (`in_sent_prompt`), whether it appears there line-aligned (`verbatim`),
and how much of it a sent prompt holds from a line's start
(`matched_prefix_bytes`). For `antigravity.generate_image`, the one recognizer
that reads references (`reads_references`), it also holds the
`ImageReferences` the client judged against the session directory (the working
directory it opened the session in): at most 16 session paths
(`ImageReference::Inside`) of at most 512 bytes each, the count of those left
out, and the count of those outside. Only the first 64 references
(`MAX_JUDGED`) are judged, except one longer than 1,024 bytes as named
(`MAX_NAMED_BYTES`); `with_unjudged` counts the others with those left out,
never outside, so the listed paths and the two counts add up to the references
the call names. `set_recognizer` sets the recognizer when the call is sent, once
its last title and raw value are known; a recognizer that reads no references
drops any set. Past an attempt's 256 KiB of request text
(`MAX_ATTEMPT_PROMPT_BYTES`),
`withhold_prompt` keeps its size and judgement and records `…` alone, cut. It is
the seat's own report, never the prompt its image model received, and its text
is received text, unmasked: a consumer masks the run's secrets before it records
it and never puts it in a task's value.

`HarnessImage::storage()` (and the observation's `storage` key) names what
happened to received bytes: `none` (path-only), `stored` (`stored_blob`),
`failed` (`storage_failure`, the store's refusal) or `unconfirmed` (received,
no store answer observed — pending or cancelled; a blob may or may not exist).

`HarnessOutcome.observed_model_source` says how `observed_model` was learned:
`ModelProvenance::{SessionConfig, ConfirmedSelection, AcceptedRequest}`
(`session_config` · `confirmed_selection` · `accepted_request`). None of these
is a response attestation: ACP prompt results name no model. `None` means the
source is unspecified and is never treated as attested.

`HarnessEvent::TurnFailed { outcome }` is a turn whose prompt went out and
failed, sent once just before the error the stream ends with: the seat was
asked and its cost is unknown (its adapter may have failed before its model
answered), so the outcome is the asked turn's record (the text so far, the
counts the prompt result carried or `None`, the latest context and cost
estimate, the reported model, the notices), with no stop reason. A session
that fails before its prompt sends none. For a lost sign-in the rule is: a lost
sign-in counts no call unless the seat reported output with it; then it keeps
its counts and counts one call, so it sends this beat, and otherwise none.
`HarnessError::Unavailable` carries the lost sign-in as well as an absent or
unpinned binary. Only the turn path of an agent session sends it; a one-shot
completion profile never does, and its readers refuse a beat they do not know.

`HarnessRequest.requested_service_tier` carries a declared
`run.access.service_tier` as the file's own word (`standard` · `fast`). The
session binds it to its adapter's native speed option; this crate names no
adapter. `HarnessSelection` keeps what the session then did, apart from the
model and the effort: `service_tier_option` (the option id),
`offered_service_tier` (the native values listed when the tier was judged, in
the session's order), `transmitted_service_tier` (the native value sent) and
`configured_service_tier` with its `configured_service_tier_source` (the value
read back). All five stay `None` when no tier was asked. A tier the agent moves
during the turn joins `changed_mid_turn` as `service_tier=<value>` (or
`service_tier=unoffered`), and `moved_refusal()` then owes a refusal like a
moved model or effort. No field states the tier a turn carried or the tier that
served it: an ACP prompt result names neither.

`HarnessRequest.requested_profile` carries a declared `run.access.profile`, a
kebab-case name verbatim. The spawner applies it the way the seat's measured
binding offers it (`nika_types::access::ProfileBinding`: Antigravity's `agy
acp --agent <name>`) before the session opens, or refuses before any process
starts. `HarnessSelection` keeps `profile_option` (the seat's control),
`transmitted_profile` (the name sent) and `configured_profile` with its
`configured_profile_source` (the name the session reported). All four stay
`None` when no profile was asked, and `configured_profile` stays `None` on a
session that reports none: the profile is then requested, never confirmed.

## Harness notices

`HarnessEvent::Notice { notice }` carries what a harness told the person apart
from its answer (ACP `notice`): never message text, never a verdict, whatever
its `NoticeSeverity` (`info` · `warning` · `error` · `other`, the last for any
other word, which is not kept). `HarnessNotice::new` refuses a title that would
show nothing (`text::blank`) and keeps the texts it is given as they are (the
ACP reader has taken a host's repeated label off the description first, see
`nika-acp`), line breaks and control characters included, bounded in bytes: the
title to `MAX_TITLE_BYTES` (4 KiB) and the description to
`MAX_DESCRIPTION_BYTES` (16 KiB), cut on a character boundary and ending with
`MARKER` (`…`). The fields are read through accessors only. A backend surfaces
at most `MAX_SURFACED_PER_TURN` (16) notices a turn and counts every one in
`HarnessOutcome.notices`. The texts are unmasked. The order is fold, mask, cut:
a consumer folds each text onto one line (`text::one_line`), masks the run's
secrets in the folded text, then cuts it with `HarnessNotice::shown(text, max)`
to `SHOWN_TITLE_CHARS` (256) or `SHOWN_DESCRIPTION_CHARS` (1,000) characters,
the last being the marker (on a folded text its own fold only drops a blank the
cut left before the marker). A cut of a masked text shows nothing the text did
not. The byte bound's cut comes earlier and can end inside a secret: the run's
sink masks the head it leaves from 4 bytes, and a shorter head may stay in view.

## Received text

`text::one_line` is the one fold of received words onto a line a terminal cannot
be steered by: a run of control and whitespace characters becomes one space,
invisible characters (`text::invisible`: soft hyphen, zero-width and direction
characters, variation selectors, tags and the other format characters the run's
display refuses to print) are removed, and the ends are trimmed. `text::invisible` is exactly
the union of general category `Cf` and `Default_Ignorable_Code_Point` at Unicode 16.0.0, from
the engine's own tables (25 ranges, 4,206 code points). `text::refused_in_a_name` is the set an
MCP tool name may not hold: `Cc`, `White_Space`, `Cf` and `Default_Ignorable_Code_Point`, each
at Unicode 16.0.0 (29 ranges, 4,290 code points), never the Rust toolchain's own tables.
`text::blank` says a text would show nothing. Provider error messages, the ACP
wire and harness notices use it.

## The engine's own image tool (spec 02 §Harness images, `draw:`)

`harness::engine_tool` is the executor-free seam between a seat session and the
tool server the engine opens for one attempt of an agent task that declares
`images.draw:`. `EngineToolServer::open(session_dir)` starts one server and
returns an `EngineToolSession`: the `HarnessToolMount` the session's request
carries (`HarnessRequest::with_tool_mount`) and a `DrawCallStream` of the calls
of its one tool (`DRAW_SERVER` `nika`, `DRAW_TOOL` `draw_image`, at most
`DRAW_MAX_REFERENCES` references a call). Each `DrawCall` holds the call's
`DrawRequest` (its prompt, its size, its references judged as session paths)
and a `DrawReply`, a boxed once-callback answered with one `DrawAnswer`: the
image's bytes, type and one line of text, or `Refused` with the rule. Dropping
the session stops the server. No `Debug` here renders the bearer, a prompt or
a path: a request renders its sizes and counts, an image its size.

`HarnessEvent::EngineToolAllowed` is the client's decision on an ask about the
engine's own tool, with the ask's call id: the verb journals it as one
`permit_checked` decision, and it never reaches the ask bridge.
`HarnessEvent::EngineToolRefused` is its refusal of such an ask after the run's
stop was asked (answered `cancelled`), journaled as a `deny` decision.

`HarnessImageRequest::served(id)` is the engine's own record of a call of its
tool: recognizer `nika.draw`, `prompt_role` `tool_prompt`, `source`
`engine_served` (every recognizer of a seat's own tool keeps
`harness_reported`: `ImageRequestRecognizer::source`). Its record is
`HarnessImageRequest::SERVED_SCHEMA`
(`nika/harness-image-request-observation@3`): the fifteen keys of `@2` and
`request_sent` (`set_request_sent`); every other record stays
`HarnessImageRequest::SCHEMA` (`@2`). `HarnessImage::drawn_by` names the model
of an image the engine drew; its observation is then
`nika/harness-image-observation@2`, with `source: engine_draw`,
`reported_saved_path: null`, `file_verified: false` and `model`. The engine's
server is named `DRAW_SERVER_PREFIX` (`nika_draw_`) and 16 hexadecimal digits
drawn per attempt.
