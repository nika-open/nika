// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The resume projection's payload field names (ADR-127): the secret
//! custody reads them, so they live with the laws; the runtime re-exports
//! them at `nika_runtime::resume::fields`.

/// The additive resume trace field names, on `task_completed` /
/// `task_cache_hit` and the frames a recovery journals (ADR-099 · the
/// compatibility surface: these evolve additively).
pub mod fields {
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
    /// On a `workflow_started` frame: the key recipe version the leg's
    /// resume hashes are taken with. A leg that carries none took them with
    /// recipe 1.
    pub const RESUME_KEY_VERSION: &str = "resume_key_version";
    /// On a `nika:prompt` gate's terminal record: the hash of the content
    /// its decision bound (the approval content hash, blake3 hex). A resume
    /// serves the journaled decision only while the gate binds that content.
    pub const APPROVAL_SHOWN_HASH: &str = "approval_shown_hash";
    /// Not a frame field: a key inside a journaled value. An object whose
    /// `bytes_base64` held opaque bytes is journaled with `bytes_base64:
    /// null` and this key, holding the `len` and `sha256` (hex) of the
    /// decoded bytes, or `{}` when the text was not base64. A record whose
    /// `output` carries it is never served by a resume: its task runs.
    pub const BYTES_WITHHELD: &str = "bytes_withheld";
}
