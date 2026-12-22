// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The resume projection's payload field names (ADR-127), and which event
//! fields carry a run's content: the secret custody reads them, so they live
//! with the laws; the runtime re-exports them at
//! `nika_runtime::resume::fields`.

/// The additive resume trace field names, on `task_completed` /
/// `task_cache_hit` and the frames a recovery journals (ADR-099 · the
/// compatibility surface: these evolve additively).
pub mod fields {
    use std::collections::BTreeSet;

    use nika_event::settlement::{ERROR_DETAILS_FIELD, OUTPUTS_FIELD};

    /// The task-definition hash (blake3 hex over the JCS definition payload).
    pub const DEF_HASH: &str = "def_hash";
    /// The resolved-input hash (blake3 hex over the JCS input payload).
    pub const INPUT_HASH: &str = "input_hash";
    /// The task's output as ONE compact JSON text (rehydration source).
    pub const OUTPUT: &str = "output";
    /// On the `task_completed` of a task recovered by `on_error.recover`:
    /// the `def_hash` recipe with the value of `recover:` alone left out
    /// (blake3 hex). Everything else the definition hash covers stays in
    /// it, `on_error`'s action kind and `on_codes` included.
    pub const DEF_HASH_CORE: &str = "def_hash_core";
    /// On the `task_completed` of a task recovered by `on_error.recover`:
    /// the JCS+blake3 digest of the value `recover:` rendered to, over the
    /// records as a resume rebuilds them. Absent where that value would
    /// carry a secret.
    pub const RECOVER_IDENTITY: &str = "recover_identity";
    /// On a `task_recovered` frame: `true` when the leg evaluated the
    /// task's `recover:` again over the resumed run's records, without
    /// running its action. On the `task_failed` of a recovery whose
    /// evaluation failed on resume, `true` too.
    pub const REEVALUATED: &str = "reevaluated";
    /// On the `task_failed` of a recovered task that a resume settled
    /// `failure` without running its action (its evaluation failed, or a
    /// declared compatibility refused it): the error the journaled recovery
    /// repaired, as ONE compact JSON object text (`code`, `message`,
    /// `transient`). It marks that frame as a recovery's, with no value.
    pub const RECOVERED_FROM: &str = "recovered_from";
    /// On a `workflow_paused` frame: the recoveries the pause left waiting,
    /// one row per task, as ONE compact JSON text.
    pub const PARKED: &str = "parked";
    /// On the frame that ends a resumed leg: the settled tasks of the trace
    /// it resumed that it neither served nor ran again, as ONE compact JSON
    /// object text, a record per task. A task finished once stays finished in
    /// every later trace, whatever stopped the leg before it.
    pub const CARRIED: &str = "carried_records";
    /// Beside [`CARRIED`]: the ids of those tasks, as ONE compact JSON array
    /// text. It stays on the line when the records are kept beside the
    /// journal, so a journal that lost them still says what is finished. On
    /// the `workflow_started` of a resumed leg, alone: the ids of every task
    /// finished before it, so a leg killed at any later frame still says so.
    pub const CARRIED_TASKS: &str = "carried_tasks";
    /// On a `workflow_started` frame: the key recipe version the leg's
    /// resume hashes are taken with. A leg that carries none took them with
    /// recipe 1.
    pub const RESUME_KEY_VERSION: &str = "resume_key_version";
    /// On a `nika:prompt` gate's terminal record: the hash of the content
    /// its decision bound (the approval content hash, blake3 hex). A resume
    /// serves the journaled decision only while the gate binds that content.
    pub const APPROVAL_SHOWN_HASH: &str = "approval_shown_hash";
    /// On a `nika:prompt` gate's terminal record and on its pause frame: what
    /// the answer releases beside the content above, as ONE compact JSON
    /// object text (`v` · `covers`, a digest for the question, for each task
    /// the answer lets run, the permits it uses and each constant, input,
    /// settled output and declared secret it reads · `not_covered`, the names
    /// whose value was not there to bind · `lets_run` and `already_done`, the
    /// tasks behind the gate, and `ran_before`, those it lets run that ran to
    /// their end once). On the pause of an agent's ask: `covers` names the
    /// agent task in the same way, and the items of its `for_each:`; the
    /// other lists are empty. Digests and names, never a value.
    pub const APPROVAL_RELEASED: &str = "approval_released";
    /// Not a frame field: a key inside a journaled value. An object whose
    /// `bytes_base64` held opaque bytes is journaled with `bytes_base64:
    /// null` and this key, holding the `len` and `sha256` (hex) of the
    /// decoded bytes, or `{}` when the text was not base64. A record whose
    /// `output` carries it is never served by a resume: its task runs.
    pub const BYTES_WITHHELD: &str = "bytes_withheld";

    /// The event fields whose text may carry a resolved value: a secret of
    /// any length is masked in them, one shorter than eight bytes in no other
    /// field. The terminal frame's outcome, output and failure detail. `why`
    /// rides the unwind lane's outcome frames (a failed cleanup's error
    /// message can embed a stderr tail, the same class `detail` carries).
    /// Task notes also carry failed or recovered item identities.
    /// `seat_transcript` is the text a delegated seat's turn produced, the
    /// same class as `output`, and `seat_notices` the words its harness sent
    /// apart from that text. `tool_call_id` is the id a seat's harness gave a
    /// tool call, which an ask's decision names and the call's row holds:
    /// masked the same way on both, so the two still join. `parked` holds the
    /// errors of the recoveries a pause left waiting, and `recovered_from` the
    /// error a recovery repaired, on the failed frame of a recovered task a
    /// resume settled.
    pub const PAYLOAD: [&str; 12] = [
        "outcome",
        OUTPUT,
        "detail",
        "why",
        "items",
        "note",
        "error_message",
        "seat_transcript",
        "seat_notices",
        "tool_call_id",
        PARKED,
        RECOVERED_FROM,
    ];

    /// The event fields that identify, sorted: the names of the workflow and
    /// its tasks, the ids of a run and of its child, and the hashes. A resume,
    /// a consent record or a reader compares each by its exact text, so a
    /// secret is masked there only as written: a name that spells one in
    /// another letter case stays the name the workflow declares.
    pub(crate) const IDENTITY: [&str; 31] = [
        "approval_digest",
        "approval_nonce",
        APPROVAL_RELEASED,
        APPROVAL_SHOWN_HASH,
        "blocked_by",
        CARRIED_TASKS,
        "child",
        "cleanup_attachments",
        "cleanup_parent",
        "commit_digest",
        DEF_HASH,
        DEF_HASH_CORE,
        "digest",
        "error_task",
        INPUT_HASH,
        "preview_digest",
        "project_root_fingerprint",
        RECOVER_IDENTITY,
        "resumed_from",
        "run_nonce",
        "semantic_hash",
        "shown_hash",
        "standing_inventory",
        "standing_workflow",
        "standing_world",
        "task",
        "value_digest",
        "workflow",
        "workflow_sha256",
        "workflow_sha256_lf",
        "world_hash",
    ];

    /// The event fields beside [`PAYLOAD`] that hold content of the run: what
    /// a gate showed (`message`, `choices`, `values`), what was asked and
    /// answered there (`question`, `answer`), what a model streamed or chose
    /// (`delta`, `classification`), the outputs and the error's details a
    /// settlement records, a diagnostic that can quote an answer (`warning`),
    /// a seat's own records, whose titles, texts, file names, session and
    /// refusals are its words (`access_refused`, `route_receipts`, the
    /// `harness_*` ones), the path, program or host a permit was judged on
    /// (`gate`), the files the run read, wrote, left in place or moved aside
    /// (`entry`, `manifest_error`, `vision_image`, `written_paths`,
    /// `child_files`, `changed_since_read`), and the texts the workflow's file
    /// gives a condition and a reason (`when`, `because`).
    const BESIDE_PAYLOAD: [&str; 27] = [
        "access_refused",
        "answer",
        "because",
        "carried_records",
        "changed_since_read",
        "child_files",
        "choices",
        "classification",
        "delta",
        "entry",
        ERROR_DETAILS_FIELD,
        "gate",
        "harness_image",
        "harness_image_folder",
        "harness_image_request",
        "harness_session",
        "harness_tool_call",
        "manifest_error",
        "message",
        OUTPUTS_FIELD,
        "question",
        "route_receipts",
        "values",
        "vision_image",
        "warning",
        "when",
        "written_paths",
    ];

    /// The event fields that hold none of the run's text, sorted: ids, hashes,
    /// counts, times and closed words; the names the workflow's file declares
    /// (tasks, inputs, tools, models, environment variables, its `permits:`);
    /// the names the machine and the providers give themselves, the operator's
    /// included; the engine's own records (prices, routes, admission). The
    /// seal's `covers` is one of them for its hashes: the names of files it can
    /// hold are the evidence pack's to leave out.
    const STRUCTURE: [&str; 195] = [
        "access",
        "access_adapter",
        "access_children",
        "access_id",
        "access_pin",
        "access_plan",
        "access_requirement",
        "access_selection",
        "admission_pricing",
        "alg",
        "answered",
        "approval_digest",
        "approval_minted_at_ms",
        "approval_nonce",
        "approval_released",
        "approval_shown_hash",
        "approval_ttl_seconds",
        "asked_again",
        "attempt",
        "attempts",
        "began_at",
        "billing",
        "blocked_by",
        "budget",
        "builtin",
        "carried_tasks",
        "cause",
        "child",
        "cleanup_attachments",
        "cleanup_gate",
        "cleanup_parent",
        "clock",
        "code",
        "commit_digest",
        "context_size",
        "context_used",
        "cost_as_of",
        "cost_basis",
        "cost_by_source",
        "cost_estimate",
        "cost_qualifier",
        "cost_unknown_calls",
        "cost_unpriced",
        "cost_usd",
        "covers",
        "decision",
        "def_hash",
        "def_hash_core",
        "delay_ms",
        "digest",
        "dir",
        "divergence",
        "duration_ms",
        "earlier_children",
        "effect_level",
        "elapsed_ms",
        "engine_version",
        "error",
        "error_code",
        "error_details_left_out",
        "error_task",
        "expires_in_seconds",
        "expiry",
        "from",
        "harness_media_count",
        "harness_seat",
        "harness_tool_calls_not_recorded",
        "inference_admission",
        "inference_calls",
        "input_hash",
        "inputs",
        "integrity",
        "integrity_source",
        "items_cancelled",
        "items_failed",
        "items_never_started",
        "items_ok",
        "items_pages",
        "items_recovered",
        "items_total",
        "iteration",
        "journaled",
        "kept",
        "key_id",
        "manifest",
        "manifest_sha256",
        "max_attempts",
        "mcp",
        "mcp_catalog",
        "media_pricing",
        "missed",
        "mode",
        "model",
        "model_override",
        "model_reported",
        "model_reported_source",
        "model_served",
        "moved",
        "offered",
        "operator",
        "other",
        "outputs_bytes",
        "outputs_withheld",
        "page",
        "period",
        "permits",
        "permits_json",
        "plane",
        "platform",
        "preview_digest",
        "priced_calls",
        "pricing",
        "pricing_as_of",
        "pricing_route",
        "project_root_fingerprint",
        "provider",
        "reads_matched",
        "reason",
        "record",
        "recover_identity",
        "reevaluated",
        "repeats",
        "response_id",
        "resume_compat",
        "resume_unverified",
        "resume_unverified_finding",
        "resumed_from",
        "resumed_from_engine",
        "retried_on",
        "routes_tried",
        "run_nonce",
        "runs_limit",
        "runs_used",
        "sandbox",
        "sandbox_policy",
        "sandbox_waived",
        "scheduled_for",
        "scheduled_for_source",
        "seal_format",
        "seat_notice_count",
        "seat_stop_reason",
        "seed",
        "semantic_hash",
        "shown_hash",
        "sig",
        "source",
        "spec_pin",
        "stamper_kind",
        "standing_env",
        "standing_inventory",
        "standing_unavailable",
        "standing_workflow",
        "standing_world",
        "started_by",
        "status",
        "stopped_call",
        "store",
        "target_host",
        "task",
        "tasks_cancelled",
        "tasks_failed",
        "tasks_never_started",
        "tasks_ok",
        "tasks_recovered",
        "tasks_skipped",
        "tasks_total",
        "token_ceiling",
        "tokens",
        "tokens_cache_read",
        "tokens_cache_write",
        "tokens_in",
        "tokens_out",
        "tokens_reasoning",
        "tool",
        "total",
        "total_cost_usd",
        "total_tokens",
        "trace_format",
        "ttl_remaining_seconds",
        "ttl_seconds",
        "turn",
        "universe",
        "unpriced_calls",
        "unused_answers",
        "usage_source",
        "valid",
        "value_digest",
        "violations",
        "waited_ms",
        "withheld",
        "workflow",
        "workflow_changed",
        "workflow_sha256",
        "workflow_sha256_lf",
        "world_hash",
    ];

    /// Whether the event field `key` is known to hold none of the run's text.
    /// Every other field is content, one this version does not know included.
    #[must_use]
    pub fn is_structure(key: &str) -> bool {
        STRUCTURE.binary_search(&key).is_ok()
    }

    /// Every event field that holds content of the run, each once, sorted: what
    /// a record of the run without its content leaves out. A field that joins
    /// [`PAYLOAD`] is one of them.
    #[must_use]
    pub fn content() -> BTreeSet<&'static str> {
        PAYLOAD.into_iter().chain(BESIDE_PAYLOAD).collect()
    }
}
