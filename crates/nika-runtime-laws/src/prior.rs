// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a resume reads back of a task its trace settled (ADR-099 · spec 17): the journaled
//! success, its recovered mark, and the decided gates a paused run hands to the next one. The
//! composer folds them from the trace; the runtime judges them against the file it runs.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::Value;

use crate::record::TaskErrorRecord;
use crate::resume_fields::fields;

mod carried;
pub use carried::{carried, carried_tasks, read_carried, read_carried_tasks};

/// One journaled success read back from a trace — the skip candidate
/// `--resume` folds per task id (ADR-099 §1: a task skips iff BOTH
/// hashes match what THIS run recomputes).
// REASON: four facts of one finished task, each read on its own; none excludes another.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PriorSuccess {
    /// The journaled task-definition hash.
    pub def_hash: String,
    /// The journaled resolved-input hash.
    pub input_hash: String,
    /// The journaled output (rehydrated on a hit — downstream observes
    /// `status: success` and this value exactly as if it ran live). Shared:
    /// tasks that recorded one large value hold it once in the plan.
    pub output: Arc<Value>,
    /// For a `nika:prompt` gate: the hash of the content its journaled
    /// decision bound (`approval_shown_hash`). `None` when the record
    /// carries none (an earlier engine).
    pub approval_shown_hash: Option<String>,
    /// For a `nika:prompt` gate: what its journaled decision released
    /// (`approval_released`). `None` beside a content hash when an earlier
    /// engine recorded it, or when the text does not read back: the gate
    /// then asks again where the decision still lets a task run.
    pub approval_released: Option<crate::approval::Released>,
    /// The recovered mark, when the record settled `success`/`recovered`
    /// (spec 17 §a recovered task on resume). `None` for any other success.
    pub recovery: Option<PriorRecovery>,
    /// For a `nika:prompt` gate: the decision lets nothing more run. The
    /// gate was asked again since, a standing consent record decided it (spec
    /// 10 (k)), or its trace is not verified. What it already let run stays
    /// done; the gate asks for what is left.
    pub withdrawn: bool,
    /// The task runs again whatever its identity is: `--from` asks for it, or
    /// what it gave did not come back. The record says that it ran to its end
    /// once, for a question that lets it run to say so, and serves nothing.
    pub reruns: bool,
    /// Running the task again can repeat an effect outside the engine. A run that cannot match
    /// it with this record stops before it, and never runs it a second time on its own.
    pub acts: bool,
    /// Whether `output` is what the task returned. `false` for a finished
    /// task whose value the journal did not keep ([`Self::finished`]).
    pub value_kept: bool,
}

impl PriorSuccess {
    /// Construct (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(def_hash: String, input_hash: String, output: Value) -> Self {
        Self {
            def_hash,
            input_hash,
            output: Arc::new(output),
            approval_shown_hash: None,
            approval_released: None,
            recovery: None,
            withdrawn: false,
            reruns: false,
            acts: false,
            value_kept: true,
        }
    }

    /// A finished task whose value the journal did not keep, which no task
    /// left to run reads: it settles as finished and never starts. `shown` is
    /// what the journal shows of that value, a secret masked in it; `def_hash`
    /// is the journaled definition hash, where the record holds one.
    #[must_use]
    pub fn finished(def_hash: Option<String>, shown: Value) -> Self {
        Self {
            value_kept: false,
            ..Self::new(def_hash.unwrap_or_default(), String::new(), shown)
        }
    }

    /// The record of a task that ran to its end once and runs again ([`Self::reruns`]).
    #[must_use]
    pub fn run_again() -> Self {
        let mut prior = Self::new(String::new(), String::new(), Value::Null);
        prior.reruns = true;
        prior
    }

    /// The content hash a journaled gate decision bound (the fold reads it
    /// from the record's `approval_shown_hash`).
    #[must_use]
    pub fn with_approval_shown_hash(mut self, hash: Option<String>) -> Self {
        self.approval_shown_hash = hash;
        self
    }

    /// What a journaled gate decision released (the fold reads it from the
    /// record's `approval_released`).
    #[must_use]
    pub fn with_approval_released(mut self, released: Option<crate::approval::Released>) -> Self {
        self.approval_released = released;
        self
    }

    /// The recovered mark the fold read from the record.
    #[must_use]
    pub fn with_recovery(mut self, recovery: Option<PriorRecovery>) -> Self {
        self.recovery = recovery;
        self
    }

    /// The decision of this gate lets nothing more run ([`Self::withdrawn`]).
    #[must_use]
    pub fn into_withdrawn(mut self) -> Self {
        self.withdrawn = true;
        self
    }
}

/// What a journaled `success`/`recovered` record says of its recovery
/// (spec 17 §a recovered task on resume): the error it repaired, the
/// attempts it counted, the two digests that judge it again and, for a
/// `for_each` task, its recovered rows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PriorRecovery {
    /// The error the recovery repaired, as the record's outcome journaled
    /// it (`recovered_from`). A record with no outcome (an earlier engine)
    /// gives its code alone, from the `task_recovered` frame before it.
    pub recovered_from: TaskErrorRecord,
    /// The attempts the record counted, the settling one included (`1`
    /// where the record states none).
    pub attempts: u32,
    /// The journaled definition hash without the value of `recover:`
    /// ([`fields::DEF_HASH_CORE`]); `None` where the record carries none.
    pub def_hash_core: Option<String>,
    /// The journaled identity of the recovery's value
    /// ([`fields::RECOVER_IDENTITY`]); `None` where the record carries none.
    pub recover_identity: Option<String>,
    /// The indices of the rows a `for_each` task's record names
    /// `recovered`, in order. Empty off a fan-out.
    pub rows: Vec<usize>,
    /// The `items` rows a `for_each` task's record journaled, as one compact
    /// JSON array text. `None` off a fan-out, and where the rows do not read
    /// back whole.
    pub items: Option<String>,
    /// Whether the record holds the recovered value itself. `false` when
    /// its output keeps only the length and digest of bytes
    /// ([`withholds_bytes`]): such a value is never served.
    pub output_held: bool,
    /// The key recipe (`KEY_VERSION`) the hashes of the record were taken
    /// with: the one its leg declares, `1` where it declares none. Under a
    /// declared compatibility, a record of another recipe is judged without
    /// its hashes (spec 17 §a recovered task on resume, rule 6).
    pub recipe: u32,
    /// Whether the record is the `task_failed` of a recovery a resume
    /// settled `failure` without running its action (its evaluation failed,
    /// or rule 6 refused it). Such a mark holds no value, and is judged by
    /// spec 17 §a recovered task on resume whatever the task's `on_error`.
    pub failed: bool,
}

impl PriorRecovery {
    /// Construct (INV-019): a mark with no digest and no row, whose record
    /// holds its value.
    #[must_use]
    pub fn new(recovered_from: TaskErrorRecord, attempts: u32) -> Self {
        Self {
            recovered_from,
            attempts,
            def_hash_core: None,
            recover_identity: None,
            rows: Vec::new(),
            items: None,
            output_held: true,
            recipe: 1,
            failed: false,
        }
    }

    /// The definition hash without the value of `recover:` the record carries.
    #[must_use]
    pub fn with_def_hash_core(mut self, hash: Option<String>) -> Self {
        self.def_hash_core = hash;
        self
    }

    /// The identity of the recovery's value the record carries.
    #[must_use]
    pub fn with_recover_identity(mut self, identity: Option<String>) -> Self {
        self.recover_identity = identity;
        self
    }

    /// A `for_each` task's recovered row indices and its recorded `items` text.
    #[must_use]
    pub fn with_rows(mut self, rows: Vec<usize>, items: Option<String>) -> Self {
        self.rows = rows;
        self.items = items;
        self
    }

    /// Whether the record holds the recovered value itself.
    #[must_use]
    pub fn with_output_held(mut self, held: bool) -> Self {
        self.output_held = held;
        self
    }

    /// The key recipe the record's hashes were taken with.
    #[must_use]
    pub fn with_recipe(mut self, recipe: u32) -> Self {
        self.recipe = recipe;
        self
    }

    /// The mark of a recovery a resume settled `failure`, read back from its
    /// `task_failed`: it holds no value.
    #[must_use]
    pub fn into_failed(mut self) -> Self {
        self.failed = true;
        self.output_held = false;
        self
    }
}

/// The fold of a prior trace — task id → its journaled success identity.
/// Built by the composer (the CLI reads the NDJSON trace); consumed via
/// `nika_runtime::Runtime::with_resume_plan`.
pub type ResumePlan = BTreeMap<String, PriorSuccess>;

/// Withdraw the decision `plan` holds for the gate `id`
/// ([`PriorSuccess::withdrawn`]). A recovered gate holds none: its record
/// leaves the plan. False = the plan held none that counted.
pub fn withdraw(plan: &mut ResumePlan, id: &str) -> bool {
    let Some(prior) = plan.remove(id) else {
        return false;
    };
    let counted = !prior.withdrawn;
    if prior.recovery.is_none() {
        plan.insert(id.to_owned(), prior.into_withdrawn());
    }
    counted
}

/// Whether a journaled `output` withholds opaque bytes: an object carrying
/// [`fields::BYTES_WITHHELD`], at any depth. The journal kept the length and
/// digest of those bytes, never the bytes, so the record cannot stand for
/// the task's value: a resume runs that task again. A journal that holds the
/// bytes inline (an earlier engine) carries no such object and is served as
/// it always was.
#[must_use]
pub fn withholds_bytes(output: &Value) -> bool {
    match output {
        Value::Array(items) => items.iter().any(withholds_bytes),
        Value::Object(map) => {
            map.contains_key(fields::BYTES_WITHHELD) || map.values().any(withholds_bytes)
        }
        _ => false,
    }
}

/// The bytes a journaled `output` withholds, counted: the sum of the `len`
/// every [`fields::BYTES_WITHHELD`] states, at any depth. One that states no
/// length (the text was not one a write decodes) counts for nothing.
#[must_use]
pub fn withheld_len(output: &Value) -> u64 {
    match output {
        Value::Array(items) => (items.iter().map(withheld_len)).fold(0, u64::saturating_add),
        Value::Object(map) => {
            let own = (map.get(fields::BYTES_WITHHELD))
                .and_then(|kept| kept.get("len"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            (map.values().map(withheld_len)).fold(own, u64::saturating_add)
        }
        _ => 0,
    }
}

/// `plan` without the records that withhold bytes ([`withholds_bytes`]) and
/// those of a task that runs again: what the run may serve, whoever folded the
/// plan. A recovered record stays whatever it holds: its `recover:` is
/// evaluated again, and a value the record does not hold is never served.
#[must_use]
pub fn servable(mut plan: ResumePlan) -> ResumePlan {
    plan.retain(|_, prior| {
        !prior.reruns && (prior.recovery.is_some() || !withholds_bytes(&prior.output))
    });
    plan
}

/// The tasks `plan` says ran to their end once: those it records, and those a
/// decision it records let run a second time.
#[must_use]
pub fn ran_once(plan: &ResumePlan) -> BTreeSet<String> {
    let twice = (plan.values()).filter_map(|prior| prior.approval_released.as_ref());
    (plan.keys())
        .chain(twice.flat_map(crate::approval::Released::ran_before))
        .cloned()
        .collect()
}
