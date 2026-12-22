// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! ADR-099 resume keys — the trace IS the checkpoint.
//!
//! Every task that settles as a SUCCESS gets a content-addressed identity
//! stamped onto its `task_completed` trace record (additive NDJSON
//! fields): a **task-definition hash** over the behavior-bearing fields
//! as written, and a **resolved-input hash** over the values its
//! `${{ }}` references resolved to. `nika run --resume <trace>` skips a
//! task iff BOTH match a journaled success (ADR-099 §1) — an edited task
//! or a changed input NEVER silently skips (trap 6).
//!
//! ## The key recipe (ADR-099 + the production-lore brief)
//!
//! - **IN** · task id · verb kind · the raw behavior-bearing fields
//!   (definition) · the rendered input values (action fields + `with:` +
//!   the resolved `for_each` collection) · secrets **by declared
//!   reference identity** (name · source · key — NEVER the value, a hash
//!   of a low-entropy secret is an oracle). Upstream invalidation rides
//!   the rendered values themselves: a changed upstream output changes
//!   exactly the downstream renders it actually flows into.
//! - **OUT** · file mtimes · absolute host paths not referenced by the
//!   task · ambient env (`$HOME`/`$PATH`) · clocks/RNG/PID · run-id /
//!   attempt metadata · map iteration order + serializer whitespace
//!   (RFC 8785 JCS canonicalizes first) · the hash fields themselves.
//!
//! ## Determinism choices
//!
//! - **JCS (RFC 8785)** canonical bytes via `serde_json_canonicalizer`,
//!   then **blake3** — never `BTreeMap` ordering alone, never `Debug`.
//! - **No floats in the key structure**: `temperature:` rides as its
//!   display string; every JSON **number** in a payload is pre-folded to
//!   a tagged string of its `serde_json` literal (full i64/u64 fidelity —
//!   JCS alone serializes numbers as ES6 doubles, which collapses
//!   distinct int64s beyond 2^53 · the CEL `numeric_cmp` bug class).
//! - **Fail-closed eligibility**: any form this recipe cannot serialize
//!   (`#[non_exhaustive]` future variants) or render (a missing upstream
//!   · a secret leak), yields NO stamp — the task simply never skips.
//!   Honest degradation, never a wrong skip, never an error. A `for_each`
//!   body that navigates `item.field` IS eligible: the resolved collection
//!   carries every per-item value, and the stand-in is shaped from that
//!   collection so field navigation renders to a marker (never a miss).

use std::borrow::Cow;
use std::collections::BTreeMap;

use nika_schema::raw::{ForEachValue, RawTask, RawWorkflow};
use serde_json::{Value, json};

use crate::expr::{self, Scope};
use crate::record::TaskRecord;
use crate::secret::HeldSecrets;

/// The key-recipe version — bumped when the payload shape changes, so a
/// trace stamped by an older recipe simply never matches (re-runs ·
/// honest) instead of matching wrongly.
pub const KEY_VERSION: u32 = 1;

pub use crate::emit_task::journaled;
pub(crate) use nika_runtime_laws::canonical::{MARK, fold_numbers, jcs_blake3};
pub use nika_runtime_laws::definition::referenced_upstreams;
pub(crate) use nika_runtime_laws::definition::{
    action_beside, action_value, authored_beside, definition_value, folds_a_group, item_stand_in,
    reads_default_model, skill_paths, task_model, touches_intelligence, without_clocks,
    workflow_targets,
};
pub use nika_runtime_laws::prior::{
    PriorRecovery, PriorSuccess, ResumePlan, withheld_len, withholds_bytes,
};
pub(crate) use nika_runtime_laws::prior::{carried, carried_tasks, ran_once, servable};
pub use nika_runtime_laws::prior::{read_carried, read_carried_tasks, withdraw};
pub use nika_runtime_laws::resume_fields::fields;

mod recovery;
pub(crate) use recovery::{
    fan_out_identity, recover_identity, same_definition, unchanged as recovery_unchanged,
};

/// The resume's chain-trust posture when the run proceeded WITHOUT a
/// verified chain (ADR-099 trust amendment · 2026-08-08) — attested on
/// the boot manifest as `resume_unverified: <posture>` +
/// `resume_unverified_finding`, so no unverified ancestor launders
/// silently into a journal claiming a clean one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResumeUnverified {
    /// The operator named `--resume-unverified` past a BROKEN chain —
    /// the finding carries the walk's one-line evidence (sanitized).
    Declared(String),
    /// The trace carries NO chain (a `--json` stream capture · a
    /// pre-0.96 journal): the chainless-capture compat — and the
    /// strip-the-chain forgery (delete every `chain` field) lands
    /// exactly here; attested, never silent.
    Unchained(String),
}

impl ResumeUnverified {
    /// The boot-manifest posture token (`declared` · `unchained`).
    #[must_use]
    pub fn posture(&self) -> &'static str {
        match self {
            Self::Declared(_) => "declared",
            Self::Unchained(_) => "unchained",
        }
    }

    /// The one-line finding the manifest journals.
    #[must_use]
    pub fn finding(&self) -> &str {
        match self {
            Self::Declared(finding) | Self::Unchained(finding) => finding,
        }
    }
}

/// The `secrets.<name>` stand-in bound during key rendering — the secret
/// participates by declared reference identity (name · source · key),
/// never by value (ADR-099 §1).
fn secret_marker(name: &str, source: &str, key: &str) -> Value {
    Value::String(format!("{MARK}nika:secret:{name}:{source}:{key}{MARK}"))
}

/// One task's resume identity — the typed key payload (ADR-099 · brief
/// §4: a dedicated struct, JCS + blake3, no float fields).
///
/// Fields are private on purpose: the shape IS the compatibility surface
/// (`KEY_VERSION` guards it) — construct via [`ResumeKey::new`], read via
/// the two hash accessors.
#[derive(Debug, Clone)]
pub struct ResumeKey {
    /// Key-recipe version (participates in both hashes).
    v: u32,
    /// The task id (a renamed task is a new identity).
    task: String,
    /// The verb kind (`infer` · `exec` · `invoke` · `agent`).
    verb: String,
    /// The behavior-bearing fields as WRITTEN (raw template strings).
    definition: Value,
    /// The values the task's references RESOLVED to (secrets as markers).
    inputs: Value,
}

impl ResumeKey {
    /// Assemble a key from its typed parts (the builders below produce
    /// `definition` / `inputs`; tests may hand-build payloads).
    #[must_use]
    pub fn new(task: String, verb: String, definition: Value, inputs: Value) -> Self {
        Self {
            v: KEY_VERSION,
            task,
            verb,
            definition,
            inputs,
        }
    }

    /// The task-definition hash — blake3 hex over the JCS bytes of
    /// `{v, task, verb, definition}`. `None` = the payload cannot
    /// canonicalize (the task is then not resume-eligible).
    #[must_use]
    pub fn definition_hash(&self) -> Option<String> {
        jcs_blake3(&json!({
            "v": self.v,
            "task": self.task,
            "verb": self.verb,
            "definition": self.definition,
        }))
    }

    /// The resolved-input hash — blake3 hex over the JCS bytes of
    /// `{v, inputs}`.
    #[must_use]
    pub fn input_hash(&self) -> Option<String> {
        jcs_blake3(&json!({ "v": self.v, "inputs": self.inputs }))
    }

    /// The canonical input bytes as text — the secret-material scan
    /// surface (a resolved secret value that leaked into a rendered
    /// input must disqualify the stamp, not ride into a hash oracle).
    fn input_jcs_text(&self) -> Option<String> {
        jcs_text(&json!({ "v": self.v, "inputs": self.inputs }))
    }
}

/// The canonical bytes [`jcs_blake3`] hashes, as text: what a secret scan
/// reads before a digest is journaled.
fn jcs_text(payload: &Value) -> Option<String> {
    let folded = fold_numbers(payload);
    serde_json_canonicalizer::to_vec(&folded)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
}

/// The shared digest door (F-O1 PR-3 · the `declassify` receipt's value
/// digest reads the SAME canonical fold as the resume identity hashes —
/// one digest law per receipt).
pub(crate) fn jcs_blake3_hex(payload: &Value) -> Option<String> {
    jcs_blake3(payload)
}

/// The two hex hashes a settled success stamps onto its trace record, and
/// for a decided gate the hash of the content its decision bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResumeStamp {
    pub def_hash: String,
    pub input_hash: String,
    /// What a gate's decision bound, boxed like `recovery`: only a decided
    /// gate's record carries it.
    pub approval: Option<Box<BoundDecision>>,
    /// What only a recovery's frame journals, boxed so that the stamp every
    /// settled task carries through its future keeps its three hashes'
    /// width. `None` stands for no core hash, no identity and a journaled
    /// value.
    recovery: Option<Box<RecoveryStamp>>,
}

/// What the decision of a gate bound, as its record journals it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoundDecision {
    /// The hash of the content shown ([`fields::APPROVAL_SHOWN_HASH`]).
    pub shown_hash: String,
    /// What the decision released ([`fields::APPROVAL_RELEASED`]).
    pub released: Option<crate::approval::Released>,
}

/// The part of a [`ResumeStamp`] only a recovery's frame journals.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecoveryStamp {
    /// The definition hash without the value of `recover:`
    /// ([`fields::DEF_HASH_CORE`]): `Some` only when the task's `on_error`
    /// holds `recover:`. Only a recovered task's frame carries it.
    def_hash_core: Option<String>,
    /// The identity of the value `recover:` gave ([`recover_identity`]),
    /// once the task settled recovered. Only a recovered task's frame
    /// carries it.
    recover_identity: Option<String>,
    /// Whether the frame journals the task's value ([`fields::OUTPUT`]).
    /// `false` for a recovered value that carries a secret: the frame keeps
    /// the hashes and the recovered mark, never that value or its identity.
    output_kept: bool,
}

impl RecoveryStamp {
    /// The part a stamp holds when it holds none.
    const PLAIN: Self = Self {
        def_hash_core: None,
        recover_identity: None,
        output_kept: true,
    };
}

impl ResumeStamp {
    /// The stamp of a task keyed by `def_hash` and `input_hash`, with the
    /// definition hash without the value of `recover:` where its `on_error`
    /// holds `recover:`.
    pub(crate) fn new(def_hash: String, input_hash: String, def_hash_core: Option<String>) -> Self {
        let recovery = def_hash_core.map(|core| {
            Box::new(RecoveryStamp {
                def_hash_core: Some(core),
                ..RecoveryStamp::PLAIN
            })
        });
        Self {
            def_hash,
            input_hash,
            approval: None,
            recovery,
        }
    }

    /// The definition hash without the value of `recover:`
    /// ([`fields::DEF_HASH_CORE`]), where the task's `on_error` holds it.
    pub(crate) fn def_hash_core(&self) -> Option<&str> {
        self.recovery.as_ref()?.def_hash_core.as_deref()
    }

    /// The identity of the value `recover:` gave, once the task settled
    /// recovered and its frame journals that value.
    pub(crate) fn recover_identity(&self) -> Option<&str> {
        self.recovery.as_ref()?.recover_identity.as_deref()
    }

    /// Whether the frame journals the task's value ([`fields::OUTPUT`]).
    pub(crate) fn output_kept(&self) -> bool {
        self.recovery
            .as_ref()
            .is_none_or(|recovery| recovery.output_kept)
    }

    /// This stamp with `identity` as its recovery's identity; none where the
    /// frame does not journal the value.
    pub(crate) fn with_recover_identity(&self, identity: Option<String>) -> Self {
        let mut stamp = self.clone();
        let identity = identity.filter(|_| self.output_kept());
        stamp.recovery_mut().recover_identity = identity;
        stamp.tidy()
    }

    /// This stamp for a recovered value that carries a secret: the hashes
    /// and the mark stay, the value and its identity are not journaled.
    pub(crate) fn without_output(mut self) -> Self {
        let recovery = self.recovery_mut();
        recovery.output_kept = false;
        recovery.recover_identity = None;
        self
    }

    fn recovery_mut(&mut self) -> &mut RecoveryStamp {
        self.recovery
            .get_or_insert_with(|| Box::new(RecoveryStamp::PLAIN))
    }

    /// The stamp with no boxed part where that part holds nothing, so two
    /// stamps that journal the same fields compare equal.
    fn tidy(mut self) -> Self {
        if self.recovery.as_deref() == Some(&RecoveryStamp::PLAIN) {
            self.recovery = None;
        }
        self
    }
}

/// Per-run resume context — derived ONCE at run start from the envelope.
pub(crate) struct ResumeContext {
    /// `secrets.<name>` → its by-reference marker (every DECLARED secret,
    /// resolved or not — the key render must never see a value).
    markers: BTreeMap<String, Value>,
    /// The RESOLVED secret values — the leak-guard scan set (a value that
    /// reached a rendered input or an output disqualifies the stamp), sought
    /// as written and in the other forms the sink masks.
    secret_values: HeldSecrets,
    /// The EFFECTIVE default model this run resolves model-less
    /// infer/agent tasks against (`--model` override, else the envelope
    /// `model:` line). Part of those tasks' definition identity (#409 ·
    /// ADR-099 §1: the model an inference runs on IS behavior-bearing —
    /// swapping the envelope model and resuming used to serve the OLD
    /// model's cached output as a hit).
    default_model: Option<String>,
    /// The composer-resolved Agent Skills (`skills:` path → SKILL.md raw
    /// text). A referencing task's DEFINITION identity covers the TEXT,
    /// not just the path (spec 02 §agent skills · the same ADR-099 law
    /// as an edited prompt: a changed skill re-runs the task).
    skills: BTreeMap<String, String>,
    /// The composer-resolved child-workflow closure digests (`workflow:`
    /// target as written → the transitive source-closure digest). A
    /// calling task's DEFINITION identity covers the child's CONTENT,
    /// not just its path (spec 14 law 10 at the `def_hash` tier · the
    /// same ADR-099 trap-6 law as an edited task: an edited child —
    /// or grandchild — re-runs the call instead of serving the old
    /// child's cached output). A target the composer did not resolve
    /// makes the task non-eligible (records no key · never skips).
    child_closures: BTreeMap<String, String>,
    /// The operator's `--access` pin (R-1 · P3) — behavior-bearing like
    /// the model: a run pinned `codex-acp` resumed under `api` must
    /// RE-RUN, never serve the other path's cached output (envelope
    /// fidelity differs by access class). The CHOSEN-access half lands
    /// with the B6 registry — the rider's own trigger (« the moment >1
    /// access can serve one provider ») is unreachable while every
    /// provider carries exactly one row.
    access_pin: Option<String>,
    /// The admitted LANE per static model when the run carries a frozen
    /// plan (One Door · wave 1b · the chosen-access half the pin field
    /// above waited for): `model → access id` (`codex` · `api` · `mock`…).
    /// A task that rides a lane whose path moved re-runs — never serves
    /// the other path's cached output.
    lane_access: BTreeMap<String, String>,
    /// The pin and the lane of each model task, as the frozen plan routes THAT
    /// task ([`Self::with_plan`]): two tasks on one model may ride two routes,
    /// so neither is a fact of the run once a plan is attached.
    routes: BTreeMap<String, RouteIdentity>,
    /// The facts of the run (spec 04 §`run`), fixed at its opening: a task
    /// that reads them renders them into its input identity, and a gate
    /// renders its question over them.
    run: Option<crate::run_facts::ResolvedRunFacts>,
    /// Every declared group (spec 03 §group) → its member ids in declaration
    /// order: a `with:` fold `${{ group.<name> }}` renders into the input
    /// identity over the same membership the runtime binds, never a miss.
    groups: BTreeMap<String, Vec<String>>,
    /// The tasks a secret reaches through a `model:` or a `cwd:`, refused
    /// before they start (`NIKA-SEC-006` · the check's own secret flow).
    secret_routes: crate::task::SecretRoutes,
}

/// What the route of one model task puts in its identity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RouteIdentity {
    /// The operator's pin, joined with the identity of the selection that serves the task.
    pin: Option<String>,
    /// The access its static model was admitted on.
    lane: Option<String>,
}

impl ResumeContext {
    /// Build the context from the workflow's declared `secrets:` block +
    /// the run's resolved values + the composer's `--model` override
    /// (the effective default model falls back to the envelope's) + the
    /// composer-resolved skill texts + the composer-resolved child
    /// closure digests (spec 14 · the composition resume identity).
    pub(crate) fn of(
        wf: &RawWorkflow,
        resolved: &BTreeMap<String, Value>,
        model_override: Option<&str>,
        skills: &BTreeMap<String, String>,
        child_closures: &BTreeMap<String, String>,
        access_pin: Option<&str>,
        lane_access: &BTreeMap<String, String>,
    ) -> Self {
        let markers = wf
            .secrets
            .iter()
            .map(|(name, reference)| {
                let source = reference.value.source.to_string();
                (
                    name.value.clone(),
                    secret_marker(&name.value, &source, &reference.value.key),
                )
            })
            .collect();
        let secret_values = HeldSecrets::new(resolved);
        let default_model = model_override
            .filter(|m| !m.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| wf.model.as_ref().map(|m| m.value.clone()));
        Self {
            markers,
            secret_values,
            default_model,
            skills: skills.clone(),
            child_closures: child_closures.clone(),
            access_pin: access_pin.filter(|p| !p.is_empty()).map(ToOwned::to_owned),
            lane_access: lane_access.clone(),
            routes: BTreeMap::new(),
            run: None,
            groups: declared_groups(wf),
            secret_routes: crate::task::SecretRoutes::of(wf),
        }
    }

    /// Read the pin and the lane of every model task of `wf` from the route `plan` gives it. A
    /// task's own selection enters its identity exactly as the run's does: rendered, so the word
    /// an input picked is what a resume compares. A route with no authored selection keeps the
    /// pin this context was built with.
    pub(crate) fn with_plan(
        mut self,
        wf: &RawWorkflow,
        plan: Option<&nika_providers::ExecutionAccessPlan>,
    ) -> Self {
        let Some(plan) = plan else {
            return self;
        };
        let routed = (wf.tasks.iter().map(|task| &task.value))
            .filter(|task| touches_intelligence(task))
            .map(|task| {
                let route = plan.task(&task.id.value);
                let pin = match route.requirement() {
                    Some(_) => route.resume_pin(),
                    None => self.access_pin.clone(),
                };
                let lane = (task_model(task).or(self.default_model.as_deref()))
                    .and_then(|model| route.lane(model))
                    .map(|lane| lane.plan.access.clone());
                (task.id.value.clone(), RouteIdentity { pin, lane })
            })
            .collect();
        self.routes = routed;
        self
    }

    /// The pin and the lane `task` rides: its route's, or the run-wide facts when no plan is
    /// attached.
    fn route_of(&self, task: &RawTask) -> (Option<&str>, Option<&str>) {
        if let Some(route) = self.routes.get(&task.id.value) {
            return (route.pin.as_deref(), route.lane.as_deref());
        }
        let lane = (task_model(task).or(self.default_model.as_deref()))
            .and_then(|model| self.lane_access.get(model));
        (self.access_pin.as_deref(), lane.map(String::as_str))
    }

    /// The facts the run opened with.
    pub(crate) fn with_run(mut self, facts: crate::run_facts::ResolvedRunFacts) -> Self {
        self.run = Some(facts);
        self
    }

    /// The facts the run opened with, if it opened.
    pub(crate) const fn run_facts(&self) -> Option<&crate::run_facts::ResolvedRunFacts> {
        self.run.as_ref()
    }

    /// The object `${{ run }}` reads, if the run opened.
    pub(crate) fn run_value(&self) -> Option<&Value> {
        self.run
            .as_ref()
            .map(crate::run_facts::ResolvedRunFacts::value)
    }

    /// Does `text` carry any resolved secret value? (The trace MUST NOT
    /// carry secret-derived material — ADR-099 §1.)
    pub(crate) fn leaks_secret(&self, text: &str) -> bool {
        self.secret_values.found_in(text)
    }

    /// Whether `said`, the last message of the turn whose text is `whole`,
    /// begins with the end of a secret the turn began in an earlier one.
    pub(crate) fn splits_secret(&self, whole: &str, said: &str) -> bool {
        self.secret_values.split_before(whole, said)
    }

    /// Does `value` carry any resolved secret value, in a text, a key or a
    /// scalar at any depth? No digest is taken over such a value: over a
    /// guessable secret it would be an oracle.
    pub(crate) fn carries_secret(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.leaks_secret(text),
            Value::Array(items) => items.iter().any(|item| self.carries_secret(item)),
            Value::Object(map) => {
                (map.iter()).any(|(key, item)| self.leaks_secret(key) || self.carries_secret(item))
            }
            scalar => self.leaks_secret(&scalar.to_string()),
        }
    }

    /// The by-reference secret markers — the pause rider renders its
    /// journal payload over these (never a resolved value).
    pub(crate) fn markers(&self) -> &BTreeMap<String, Value> {
        &self.markers
    }

    /// Every declared group → its member ids, in declaration order.
    pub(crate) fn groups(&self) -> &BTreeMap<String, Vec<String>> {
        &self.groups
    }

    /// The tasks refused for a secret in their route.
    pub(crate) const fn secret_routes(&self) -> &crate::task::SecretRoutes {
        &self.secret_routes
    }
}

/// Every group the workflow declares → its member ids in declaration order,
/// the membership the runtime binds for a `${{ group.<name> }}` fold.
fn declared_groups(wf: &RawWorkflow) -> BTreeMap<String, Vec<String>> {
    nika_check::analyzer::edges::group_members(&wf.tasks)
        .into_iter()
        .map(|(name, members)| {
            let ids = members
                .iter()
                .filter_map(|&i| wf.tasks.get(i).map(|t| t.value.id.value.clone()))
                .collect();
            (name.to_owned(), ids)
        })
        .collect()
}

/// Compute one task's [`ResumeStamp`] — `None` means the task is not
/// resume-eligible this run (future form · render miss · secret leak):
/// it records no key and never skips. Never an error (ADR-099).
pub(crate) fn stamp(
    task: &RawTask,
    records: &BTreeMap<String, TaskRecord>,
    inputs: &BTreeMap<String, Value>,
    consts: &BTreeMap<String, Value>,
    ctx: &ResumeContext,
) -> Option<ResumeStamp> {
    let definition = definition_identity(task, ctx)?;
    let inputs = input_value(task, records, inputs, consts, ctx)?;
    let key = ResumeKey::new(
        task.id.value.clone(),
        task.action.verb().to_owned(),
        definition,
        inputs,
    );
    // A secret value that flowed into a rendered input (through an
    // upstream record) would make the input hash an oracle — refuse.
    if ctx.leaks_secret(&key.input_jcs_text()?) {
        return None;
    }
    Some(ResumeStamp::new(
        key.definition_hash()?,
        key.input_hash()?,
        core_digest(&key),
    ))
}

/// The stand-in the value of `recover:` takes in [`core_digest`]: every
/// value of `recover:` gives the same core.
fn recover_marker() -> Value {
    Value::String(format!("{MARK}nika:recover{MARK}"))
}

/// The `def_hash` recipe over `key`'s definition with the value of
/// `recover:` alone replaced by [`recover_marker`] (spec 17
/// `def_hash_core`). Everything else the definition hash covers stays in
/// it: `on_error`'s action kind and `on_codes`, the default model, the
/// access, the skills' texts and the children's closures. `None` unless
/// the task's `on_error` holds `recover:`.
fn core_digest(key: &ResumeKey) -> Option<String> {
    let mut definition = key.definition.clone();
    let action = definition.get_mut("on_error")?.get_mut("action")?;
    *action.get_mut("recover")? = recover_marker();
    ResumeKey::new(key.task.clone(), key.verb.clone(), definition, Value::Null).definition_hash()
}

/// The tasks of `wf` a resume serves from its journal (NIK-245): each
/// journaled success whose definition is the one this run executes, a
/// recovered one judged by its definition without `recover:` (spec 17). An
/// edited task runs again, so its cost stays in the launch floor; an input
/// that changed is known only at its render, where the run's ledger bounds it.
pub(crate) fn settled(
    plan: &ResumePlan,
    wf: &RawWorkflow,
    ctx: &ResumeContext,
) -> std::collections::BTreeSet<String> {
    (wf.tasks.iter().map(|task| &task.value))
        .filter(|task| {
            let Some(prior) = plan.get(&task.id.value) else {
                return false;
            };
            same_definition(task, prior, ctx)
        })
        .map(|task| task.id.value.clone())
        .collect()
}

/// A task's definition hash this run, without its inputs: the `def_hash` its settled success
/// journals. It covers what [`definition_identity`] covers and no value the run produces, so
/// it is known before the task runs — the approval ticket binds it (NEP-0013 law 1). `None` =
/// the task has no definition identity this run.
pub(crate) fn definition_digest(task: &RawTask, ctx: &ResumeContext) -> Option<String> {
    let definition = definition_identity(task, ctx)?;
    let (id, verb) = (task.id.value.clone(), task.action.verb().to_owned());
    ResumeKey::new(id, verb, definition, Value::Null).definition_hash()
}

/// [`definition_identity`] for a ticket to name part by part: the task as
/// written, then what its text does not hold, in words an author knows.
pub(crate) fn definition_parts(
    task: &RawTask,
    ctx: &ResumeContext,
) -> Option<(Value, Vec<(&'static str, Value)>)> {
    let mut written = definition_identity(task, ctx)?;
    let fields = written.as_object_mut()?;
    let parts = [
        ("model", ["default_model", ""]),
        ("access", ["access_pin", "access"]),
        ("skills", ["skills_content", ""]),
        ("workflow", ["child_closure", ""]),
    ];
    let parts = (parts.into_iter())
        .filter_map(|(part, keys)| {
            let held: Vec<Value> = keys.iter().filter_map(|key| fields.remove(*key)).collect();
            (!held.is_empty()).then_some((part, Value::Array(held)))
        })
        .collect();
    let beside = [authored_beside(task)?, action_beside(&task.action)?];
    Some((json!({ "definition": written, "beside": beside }), parts))
}

/// A task's definition identity this run: its behavior-bearing fields as
/// written, with what else decides its behavior (the effective default
/// model, the access pin and lane, its skills' texts, its children's
/// closures). `None` = not resume-eligible.
fn definition_identity(task: &RawTask, ctx: &ResumeContext) -> Option<Value> {
    let mut definition = definition_value(task)?;
    // #409 · a model-less infer/agent task RUNS on the effective default
    // model, so that model joins its DEFINITION identity — swapping the
    // envelope `model:` (or `--model`) re-runs it instead of cache-hitting
    // the old model's output. Tasks that pin their own `model:` already
    // carry it in the definition; the envelope cannot affect them.
    if reads_default_model(task)
        && let Some(model) = ctx.default_model.as_deref()
        && let Some(obj) = definition.as_object_mut()
    {
        obj.insert("default_model".to_owned(), json!(model));
    }
    // R-1 (P3 · the #409 precedent's ACCESS twin — pin half): the pin an
    // infer/agent task runs under is behavior-bearing — a run pinned
    // `codex-acp` resumed under `api` RE-RUNS, never serves the other
    // path's cached output. The chosen-access half lands with B6.
    // Both halves are the TASK's: its own route, never another task's.
    let (pin, lane) = ctx.route_of(task);
    if touches_intelligence(task)
        && let Some(pin) = pin
        && let Some(obj) = definition.as_object_mut()
    {
        obj.insert("access_pin".to_owned(), json!(pin));
    }
    // One Door · wave 1b (the chosen-access half): the LANE an infer/agent
    // task rides is behavior-bearing exactly like the pin — a task served
    // by `codex` and resumed on a machine that resolves `api` RE-RUNS.
    if touches_intelligence(task)
        && let Some(access) = lane
        && let Some(obj) = definition.as_object_mut()
    {
        obj.insert("access".to_owned(), json!(access));
    }
    // #473 · an agent task's `skills:` TEXTS join its definition identity
    // (spec 02 §agent skills · the same law as an edited prompt): editing
    // a SKILL.md re-runs every task that carries it — the paths alone
    // (already in the definition) would cache-hit a stale injection. A
    // referenced path the composer did not resolve makes the task
    // non-eligible (records no key · never skips) — the honest degrade.
    let paths = skill_paths(task);
    if !paths.is_empty() {
        let mut contents = serde_json::Map::new();
        for path in paths {
            let text = ctx.skills.get(path)?;
            contents.insert(path.to_owned(), json!(text));
        }
        definition
            .as_object_mut()?
            .insert("skills_content".to_owned(), Value::Object(contents));
    }
    // Spec 14 law 10 (the def_hash tier) · ADR-099 trap 6 across the
    // file boundary: a child-workflow call's DEFINITION identity covers
    // the child's transitive source closure — the composer resolves one
    // digest per static target (the #473 skills seam: the composer owns
    // the file reads, the runtime keys identity on what it hands over).
    // A target with no digest → non-eligible (never skips · the honest
    // degrade — a wrong skip is the one unforgivable failure mode).
    let targets = workflow_targets(task);
    if !targets.is_empty() {
        let mut closures = serde_json::Map::new();
        for target in targets {
            let digest = ctx.child_closures.get(target)?;
            closures.insert(target.to_owned(), json!(digest));
        }
        definition
            .as_object_mut()?
            .insert("child_closure".to_owned(), Value::Object(closures));
    }
    Some(definition)
}

// ─── the definition payload (raw · behavior-bearing fields as written) ──

/// Every text of `task` the run renders: its definition as written, the
/// fields of its verb that definition leaves out, and the default model a
/// model task that names none runs on. `None` = the engine holds no
/// definition for the task.
pub(crate) fn rendered_texts(task: &RawTask, ctx: &ResumeContext) -> Option<Value> {
    let model = (ctx.default_model.as_deref()).filter(|_| reads_default_model(task));
    let written = [definition_value(task)?, action_beside(&task.action)?];
    Some(json!({ "definition": written, "default_model": model }))
}

// ─── the input payload (rendered · what the references resolved to) ─────

/// The values the task's `${{ }}` references resolve to RIGHT NOW —
/// the action fields + the `with:` namespace rendered over the run
/// scope (secrets bound as markers, group folds over their declared
/// membership), plus the resolved `for_each` collection. `None` = a
/// reference does not render here (the task then runs live and surfaces
/// its real error). A fan-out body's `item.field` navigation is eligible:
/// the stand-in is shaped from the collection so the render cannot miss
/// on a real key.
fn input_value(
    task: &RawTask,
    records: &BTreeMap<String, TaskRecord>,
    inputs: &BTreeMap<String, Value>,
    consts: &BTreeMap<String, Value>,
    ctx: &ResumeContext,
) -> Option<Value> {
    let records = &*keyed_records(task, records);
    let workflow_scope = marked_scope(records, inputs, consts, ctx);
    let items = rendered_items(task, &workflow_scope)?;
    // Fan-out renders bind `item`/`index` to a *shaped* stand-in: real
    // values already ride in `items`; field navigation resolves to the
    // marker so `${{ item.stem }}` stays stamp-eligible.
    let stand_in = item_stand_in(&items);
    let (item, index) = if task.for_each.is_some() {
        (Some(&stand_in), Some(0))
    } else {
        (None, None)
    };
    let base = workflow_scope.with_task_context(None, item, index, None);
    let mut with_ns: BTreeMap<String, Value> = BTreeMap::new();
    for (key, value) in &task.with {
        with_ns.insert(
            key.value.clone(),
            expr::render_json(&value.value, &base).ok()?,
        );
    }
    let action_scope = base.with_task_context(Some(&with_ns), item, index, None);
    Some(json!({
        "action": action_value(&task.action, Some(&action_scope))?,
        "with": with_ns,
        "items": items,
    }))
}

/// `records` as the identity of `task` reads them. A fold's member records
/// carry their `duration_ms` (spec 03 §the member record), a clock reading and
/// so OUT of the key (ADR-099): the members measured one when they ran, and
/// none when the journal serves them back, so a fold keyed on it would never
/// be reused on a resume.
fn keyed_records<'r>(
    task: &RawTask,
    records: &'r BTreeMap<String, TaskRecord>,
) -> Cow<'r, BTreeMap<String, TaskRecord>> {
    if folds_a_group(task) {
        Cow::Owned(without_clocks(records))
    } else {
        Cow::Borrowed(records)
    }
}

/// The scope a task's references resolve over for its identity, secrets as markers.
fn marked_scope<'s>(
    records: &'s BTreeMap<String, TaskRecord>,
    inputs: &'s BTreeMap<String, Value>,
    consts: &'s BTreeMap<String, Value>,
    ctx: &'s ResumeContext,
) -> Scope<'s> {
    Scope::workflow_with_value_authorities(records, inputs, consts, &ctx.markers)
        .with_run(ctx.run_value())
        .with_groups(&ctx.groups)
}

/// The items the fan-out `task` runs over, as its identity holds them. `None` = the list does
/// not render here.
pub(crate) fn items_of(
    task: &RawTask,
    records: &BTreeMap<String, TaskRecord>,
    inputs: &BTreeMap<String, Value>,
    consts: &BTreeMap<String, Value>,
    ctx: &ResumeContext,
) -> Option<Value> {
    let records = &*keyed_records(task, records);
    rendered_items(task, &marked_scope(records, inputs, consts, ctx))
}

/// The collection of `task` over `scope`, `null` off a fan-out: the ONE
/// once-evaluated body expression (spec 03), which carries every per-item
/// value into the hash. It resolves over the task's item-free `with:`
/// bindings, as the runtime resolves it (`for_each: "${{ with.ids }}"`):
/// rendered without them, such a fan-out would never be stamped and a resume
/// would run it live again.
fn rendered_items(task: &RawTask, scope: &Scope<'_>) -> Option<Value> {
    let Some(list) = &task.for_each else {
        return Some(Value::Null);
    };
    let boundary: BTreeMap<String, Value> = (task.with.iter())
        .filter(|(_key, value)| !crate::task::references_loop_locals(&value.value))
        .map(|(key, value)| {
            let rendered = expr::render_json(&value.value, scope).ok()?;
            Some((key.value.clone(), rendered))
        })
        .collect::<Option<_>>()?;
    let scope = scope.with_task_context(Some(&boundary), None, None, None);
    match &list.value {
        ForEachValue::List(items) => expr::render_json(items, &scope).ok(),
        // Trimmed as the fan-out renders it (`task::fan_out::resolve_collection`).
        ForEachValue::Expression(text) => {
            expr::render_json(&Value::String(text.trim().to_owned()), &scope).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod bytes_tests;
#[cfg(test)]
mod core_tests;
#[cfg(test)]
mod tests;
