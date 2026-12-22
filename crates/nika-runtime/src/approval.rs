// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Human approval as a bounded capability (NEP-0013): shown content is
//! hash-bound to one run and step, tickets expire and are single-use, each
//! run has a mint limit, and every decision is journaled. A resumed answer is
//! validated before binding; refusing or abandoning it grants no authority.
//!
//! The bound content is the question as shown, the gate as written, and the
//! definition of every task the answer unleashes: a paused answer never
//! carries over to one of those tasks edited after the question, and a
//! decision the trace journaled never carries over to one edited after it.
//! The ticket also names, a digest each, what those tasks read from elsewhere
//! and the permits each can use ([`Released`]): neither an answer nor a
//! journaled decision carries over to another value.
//!
//! A resume never runs a finished task again because of a gate. A decision the
//! trace journaled is served while nothing it still lets run changed, and
//! wherever nothing is left to run; otherwise the gate asks again, for what is
//! left alone, and what is done is served to it.
//!
//! An ask of an agent's harness is held to the same laws: the answer binds the
//! one call it was given to, over the task and the items it was asked over, once.
//!
//! A gate may also take its decision from a standing consent record the run
//! was handed ([`standing`]): that decision is attested as such, never as a
//! fresh one.

mod ask;
mod released;
pub mod standing;

pub use nika_runtime_laws::approval::{
    APPROVAL_CODE, APPROVAL_MAX_TICKETS_PER_RUN, APPROVAL_TTL_SECONDS, ApprovalDecision,
    ApprovalTicket, PausedApproval, Released,
};
pub(crate) use nika_runtime_laws::approval::{
    ApprovalAttestation, compose_operator, is_prompt_task, prompt_fields,
};
pub(crate) use released::Leg;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use nika_runtime_laws::approval::{
    ClaimError, SAME_FILE, answer_shape_error, ask::PausedAsk, asks_its_own_question, changed,
    consume, effect_classes_of, prompt_default, prompt_task_with_default,
    prompt_task_without_default, recorded_file,
};
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use serde_json::{Value, json};

use crate::expr::{self, Scope};
use crate::resume::{PriorSuccess, ResumeContext, ResumePlan};

/// Bump when the canonical shown-content shape changes. A ticket minted under
/// another recipe carries another content hash, so its answer meets
/// `approval.content_mismatch`: recipe 2 named each effectful descendant by id
/// and class only, recipe 3 binds every descendant's definition.
const CONTENT_RECIPE_VERSION: u32 = 3;

/// The gate's verdict (pipeline-facing).
pub(crate) enum Gate {
    /// Not a direct `invoke: nika:prompt` — the pipeline runs unchanged.
    NotPrompt,
    /// Run the possibly answer-bound task.
    Run(Box<RawTask>),
    /// Settle the gate `true` from a standing consent record, without
    /// dispatching the prompt: no prompter is asked.
    Standing,
    /// Refuse before the task starts and retain the attestation.
    Refused(Box<Refusal>),
}

/// A typed approval refusal — the failure detail plus the attestation.
pub(crate) struct Refusal {
    pub detail: String,
    pub attestation: ApprovalAttestation,
}

/// What a resume does with a gate its trace already decided.
pub(crate) enum Decided {
    /// The decision stands: the journal serves it.
    Stands,
    /// What it still lets run is unknown or changed: the gate asks again.
    AskAgain,
    /// A task it still lets run has no identity, so no answer could name it.
    Refused(Box<Refusal>),
}

/// One task a prompt's answer unleashes.
#[derive(Debug, Clone)]
struct GatedAction {
    task: String,
    classes: Vec<&'static str>,
    /// The task as written ([`bound_definition`]); `None` = no identity.
    definition: Option<Value>,
}

/// What one prompt's answer is bound to beside its question: the gate as
/// written, and every task downstream of it up to and including the next gate.
#[derive(Debug, Clone, Default)]
struct Closure {
    /// The gate's own definition ([`bound_definition`]); `None` = no identity.
    gate: Option<Value>,
    gated: Vec<GatedAction>,
}

impl Closure {
    /// The first task, the gate `step` included, that no definition names.
    fn unbound<'a>(&'a self, step: &'a str) -> Option<&'a str> {
        if self.gate.is_none() {
            return Some(step);
        }
        (self.gated.iter())
            .find(|gated| gated.definition.is_none())
            .map(|gated| gated.task.as_str())
    }

    /// The gated tasks, by id.
    fn tasks(&self) -> impl Iterator<Item = &str> {
        self.gated.iter().map(|gated| gated.task.as_str())
    }
}

/// Per-content mint state.
struct MintedApproval {
    ticket: ApprovalTicket,
    decided: Option<(ApprovalDecision, Value)>,
}

/// Per-step state read by pause and attestation paths.
struct StepEntry {
    ticket: ApprovalTicket,
    mode: String,
    source: &'static str,
    /// The gate's resolved `message` (#1284 · rides the attestation).
    question: Option<String>,
    /// The standing consent record the step's decision was taken from.
    standing: Option<standing::StandingHit>,
}

#[derive(Default)]
struct BookInner {
    operator: String,
    /// This run's `workflow_started` event id.
    nonce: String,
    /// Prompt step → its unleashed closure (computed once per run).
    gated: BTreeMap<String, Closure>,
    /// Content hash → mint state.
    minted: BTreeMap<String, MintedApproval>,
    /// Prompt step → its entry.
    steps: BTreeMap<String, StepEntry>,
    /// The anti-fatigue counter (law 3) — DISTINCT mints this run.
    mints: u32,
    /// The folded resume authority (set by the composer).
    paused: Option<PausedApproval>,
    /// Whether resume authority was ever folded into this run: it stays set
    /// once the paused ticket is consumed or expires, so a resumed run is
    /// never taken for a fresh one.
    resumed: bool,
    /// Whether the answer bound to the paused ticket was typed at the terminal ask.
    terminal_answer: bool,
    /// Gate → what its answer releases on this leg, computed before it is
    /// admitted ([`released::Leg::released`]).
    released: BTreeMap<String, Released>,
    /// Gate → why a question a person was already asked is put again.
    asked_again: BTreeMap<String, String>,
    /// The tasks finished behind a gate this leg decides again: the journal
    /// serves them whatever its answer is, and none runs again.
    done: BTreeSet<String>,
    /// The tasks an earlier leg ran to their end: one a question lets run is said to run again.
    ran: BTreeSet<String>,
    /// The paused ask of an agent's harness, held for its answer.
    ask: Option<Arc<PausedAsk>>,
    /// The digests the paused run recorded of its workflow file.
    paused_file: Vec<String>,
    /// Whether this run holds another workflow file than the paused one did.
    file_changed: bool,
}

/// Per-run approval state shared across concurrent task pipelines.
pub(crate) struct ApprovalBook {
    inner: Mutex<BookInner>,
}

/// The book's answer to the gate.
enum Admit {
    /// Run — binding this answer (a validated CLI/resume answer) when set.
    Run { bind: Option<Value> },
    /// Refuse — the typed detail + the attestation.
    Refused(Box<Refusal>),
}

impl Admit {
    fn refused(refusal: Refusal) -> Self {
        Self::Refused(Box::new(refusal))
    }
}

impl ApprovalBook {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(BookInner {
                operator: "unknown@unknown".to_owned(),
                ..BookInner::default()
            }),
        }
    }

    pub(crate) fn with_operator(self, operator: Option<String>) -> Self {
        if let Some(operator) = operator.filter(|s| !s.is_empty()) {
            self.lock().operator = operator;
        }
        self
    }

    /// Judge bound answers after ticket admission; expired answers stay discarded.
    fn bind_answer(
        &self,
        task: &RawTask,
        mode: &str,
        content: &Value,
        hash: &str,
        value: &Value,
    ) -> Gate {
        if let Some(teach) = answer_shape_error(mode, &content["approval"]["choices"], value) {
            let inner = self.lock();
            let step = task.id.value.as_str();
            let mut refused = refusal(
                &inner,
                step,
                mode,
                hash,
                None,
                0,
                "approval.answer_malformed",
                format!(
                    "task '{step}' · approval.answer_malformed — the answer does not fit this gate: {teach} ({APPROVAL_CODE})"
                ),
            );
            refused.attestation.question =
                content["approval"]["message"].as_str().map(str::to_owned);
            return Gate::Refused(Box::new(refused));
        }
        Gate::Run(Box::new(prompt_task_with_default(task, value)))
    }

    /// Recover the plain accumulator maps after a test-harness panic.
    fn lock(&self) -> std::sync::MutexGuard<'_, BookInner> {
        match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Stamp the nonce and bind each prompt's closure over the definitions
    /// this run executes (a resumed run recomputes them from its own files);
    /// hold the ask of an agent the resumed trace paused on.
    pub(crate) fn begin_run(&self, wf: &RawWorkflow, nonce: String, ctx: &ResumeContext) {
        let gated = gated_closures(wf, ctx);
        {
            let mut inner = self.lock();
            inner.nonce = nonce;
            inner.gated = gated;
        }
        self.hold_ask(wf);
    }

    /// Say that the answer bound to the paused ticket was typed at the terminal ask.
    pub(crate) fn set_terminal_answer(&self, terminal: bool) {
        self.lock().terminal_answer = terminal;
    }

    /// Inject folded resume authority (`None` for a fresh run).
    pub(crate) fn set_paused(&self, paused: Option<PausedApproval>) {
        let mut inner = self.lock();
        inner.resumed |= paused.is_some();
        inner.paused_file =
            (paused.as_ref()).map_or_else(Vec::new, |paused| recorded_file(paused).to_vec());
        let asked = (paused.as_ref()).and_then(|paused| paused.ticket.released.clone());
        inner
            .ran
            .extend(asked.iter().flat_map(Released::ran_before).cloned());
        inner.paused = paused;
    }

    /// Say which tasks an earlier leg `ran` to their end.
    pub(crate) fn set_ran(&self, ran: BTreeSet<String>) {
        self.lock().ran.extend(ran);
    }

    /// Judge the workflow file this run holds, by its digests, against the one
    /// the paused run recorded. A digest neither side has is no claim.
    pub(crate) fn judge_file(&self, digests: [Option<&str>; 2]) {
        let mut inner = self.lock();
        let held: Vec<&str> = digests.into_iter().flatten().collect();
        inner.file_changed = !held.is_empty()
            && !inner.paused_file.is_empty()
            && !(inner.paused_file.iter()).any(|recorded| held.contains(&recorded.as_str()));
    }

    /// Whether the workflow file changed since the run this one resumes paused.
    pub(crate) fn file_changed(&self) -> bool {
        self.lock().file_changed
    }

    /// Say what the answer to `step` releases on this leg, before it is
    /// admitted, and which tasks behind it are `finished`.
    fn set_released(&self, step: &str, released: Released, finished: BTreeSet<String>) {
        let mut inner = self.lock();
        let released = released.having_run(&inner.ran);
        inner.released.insert(step.to_owned(), released);
        inner.done.extend(finished);
    }

    /// Say why the question of `step`, which was decided, is put again.
    fn ask_again(&self, step: &str, why: String) {
        self.lock().asked_again.insert(step.to_owned(), why);
    }

    /// Why the question of `step`, which a person was already asked, is put
    /// again. `None` = it is asked for the first time.
    pub(crate) fn asked_again(&self, step: &str) -> Option<String> {
        let inner = self.lock();
        let ask = (inner.ask.as_ref()).filter(|ask| ask.is_for(step));
        (inner.asked_again.get(step).cloned()).or_else(|| ask.and_then(|ask| ask.refused()))
    }

    /// Whether resume authority was ever folded into this run (a resumed run,
    /// where a standing consent record never applies), consumed or not.
    pub(crate) fn is_resumed(&self) -> bool {
        self.lock().resumed
    }

    /// Record that `step`'s decision is taken from a standing consent record.
    fn take_standing(&self, step: &str, hit: standing::StandingHit) {
        if let Some(entry) = self.lock().steps.get_mut(step) {
            entry.standing = Some(hit);
        }
    }

    /// The ticket a step minted this run (the pause payload attaches it).
    pub(crate) fn ticket_for(&self, step: &str) -> Option<ApprovalTicket> {
        self.lock().steps.get(step).map(|e| e.ticket.clone())
    }

    /// One prompt's unleashed closure (empty, unnamed, for a step with none).
    fn closure_for(&self, step: &str) -> Closure {
        self.lock().gated.get(step).cloned().unwrap_or_default()
    }

    /// The refusal of a gate whose shown content does not canonicalize.
    fn uncanonical(&self, step: &str, mode: &str) -> Refusal {
        refusal(
            &self.lock(),
            step,
            mode,
            "",
            None,
            0,
            "approval.content_unhashable",
            format!(
                "task '{step}' · approval.content_unhashable — the shown content cannot \
                 canonicalize, so it cannot be signed ({APPROVAL_CODE})"
            ),
        )
    }

    /// `plan` as a leg that ends hands it on, asking `asked`: that question is
    /// open, so the decision the plan holds for the gate is withdrawn, and
    /// what it already let run stays known. An agent's ask holds no record.
    pub(crate) fn handed_on<'p>(
        &self,
        plan: &'p ResumePlan,
        asked: Option<&str>,
    ) -> Cow<'p, ResumePlan> {
        let mut plan = Cow::Borrowed(plan);
        let Some(asked) = asked.filter(|asked| plan.contains_key(*asked)) else {
            return plan;
        };
        if self.lock().gated.contains_key(asked) {
            crate::resume::withdraw(plan.to_mut(), asked);
        } else {
            plan.to_mut().remove(asked);
        }
        plan
    }

    /// Whether `task` is finished behind a gate this leg decides again.
    pub(crate) fn is_done(&self, task: &str) -> bool {
        self.lock().done.contains(task)
    }

    /// The refusal of a decision that would still let a task with no identity
    /// run: nothing ties it to what that task is now, and no answer could be.
    fn unnamed_decision(&self, step: &str, unnamed: &str) -> Refusal {
        refusal(
            &self.lock(),
            step,
            "",
            "",
            None,
            0,
            "approval.content_unhashable",
            format!(
                "task '{step}' · approval.content_unhashable — the engine holds no definition \
                 identity for task `{unnamed}`, which the decision recorded for this gate would \
                 still let run, and a decision never carries over to a task it cannot name: \
                 nothing that waits on the gate starts; start a new run ({APPROVAL_CODE})"
            ),
        )
    }

    /// The refusal of a gate the trace records as recovered by its
    /// `on_error:`: no one decided it, and nothing waiting on it starts.
    pub(crate) fn recovered(&self, step: &str) -> Refusal {
        refusal(
            &self.lock(),
            step,
            "",
            "",
            None,
            0,
            "approval.content_mismatch",
            format!(
                "task '{step}' · approval.content_mismatch — the resumed run recovered this gate \
                 with its `on_error:`, so no one decided it and it holds no approval: nothing \
                 that waits on the gate starts; start a new run ({APPROVAL_CODE})"
            ),
        )
    }

    /// Admit or refuse this step under the ticket state machine.
    fn admit(
        &self,
        step: &str,
        mode: &str,
        shown_hash: &str,
        now_ms: i64,
        answer: Option<&Value>,
        source: &'static str,
        question: Option<&str>,
    ) -> Admit {
        let mut inner = self.lock();
        if let Some(verdict) = admit_resumed(
            &mut inner, step, mode, shown_hash, now_ms, answer, source, question,
        ) {
            return verdict;
        }
        admit_live(
            &mut inner, step, mode, shown_hash, now_ms, answer, source, question,
        )
    }

    /// Attest a resolved prompt; blocked and failed prompts attest elsewhere.
    pub(crate) fn attest_outcome(
        &self,
        task: &str,
        settle: &mut crate::task::SettleAs,
        now_ms: i64,
    ) -> Option<ApprovalAttestation> {
        let value = match settle {
            crate::task::SettleAs::Ran(ran) => match &ran.result {
                crate::task::RunResult::Success { value, .. } => value.clone(),
                _ => return None,
            },
            _ => return None,
        };
        let mut inner = self.lock();
        let entry = inner.steps.get(task)?;
        let (ticket, mode, source) = (entry.ticket.clone(), entry.mode.clone(), entry.source);
        let question = entry.question.clone();
        let standing = entry.standing.clone();
        let mut answer_text = crate::record::render_value(&value);
        let proposed = if mode == "confirm" && matches!(value, Value::Bool(false)) {
            ApprovalDecision::Deny
        } else {
            ApprovalDecision::Allow
        };
        // First terminal wins; a racing terminal cannot rewrite it.
        let decision = if let Some(minted) = inner.minted.get_mut(&ticket.content_hash) {
            if let Some((settled, prior)) = &minted.decided {
                answer_text = crate::record::render_value(prior);
                *settled
            } else {
                minted.decided = Some((proposed, value));
                minted.ticket.decision = proposed;
                proposed
            }
        } else {
            proposed
        };
        // A decision that is not the record's yes (an embedder's prompter
        // that asked anyway and heard no) is never attested as a record's.
        let source = if source == standing::SOURCE && decision != ApprovalDecision::Allow {
            "builtin"
        } else {
            source
        };
        // Only an answer bound to the paused ticket can have been typed at the terminal ask.
        let answered = (source == "resume" && inner.terminal_answer).then_some("terminal");
        Some(ApprovalAttestation {
            task: task.to_owned(),
            mode,
            decision: decision.as_str(),
            source,
            shown_hash: ticket.content_hash.clone(),
            digest: ticket.digest(),
            run_nonce: ticket.run_nonce.clone(),
            ttl_seconds: ticket.ttl_seconds,
            ttl_remaining_seconds: ticket.ttl_remaining_seconds(now_ms),
            why: None,
            operator: inner.operator.clone(),
            question,
            answer: Some(answer_text),
            standing: standing.filter(|_| decision == ApprovalDecision::Allow),
            answered,
            released: ticket.released,
        })
    }
}

/// Validate a matching paused ticket before binding its answer.
// REASON: the ticket laws + the attribution facts — each param is one
// distinct axis of the same admission (the admit() shape).
#[allow(clippy::too_many_arguments)]
fn admit_resumed(
    inner: &mut BookInner,
    step: &str,
    mode: &str,
    shown_hash: &str,
    now_ms: i64,
    answer: Option<&Value>,
    source: &'static str,
    question: Option<&str>,
) -> Option<Admit> {
    // Clone because the expiry path consumes the paused slot.
    let paused = inner
        .paused
        .as_ref()
        .filter(|p| p.ticket.step == step)
        .cloned();
    let paused = paused?;
    let ticket = paused.ticket.clone();
    let trace_nonce = paused.trace_nonce.clone();
    let answer = answer?;
    if ticket.run_nonce != trace_nonce {
        return Some(Admit::refused(refusal(
            inner,
            step,
            mode,
            shown_hash,
            ticket.digest(),
            0,
            "approval.scope_mismatch",
            format!(
                "task '{step}' · approval.scope_mismatch — the paused ticket names run \
                 `{}` but the resumed trace is `{trace_nonce}`: a cross-run replay is never an \
                 approval ({APPROVAL_CODE})",
                ticket.run_nonce
            ),
        )));
    }
    if ticket.content_hash != shown_hash {
        return Some(Admit::refused(refusal(
            inner,
            step,
            mode,
            shown_hash,
            ticket.digest(),
            ticket.ttl_remaining_seconds(now_ms),
            "approval.content_mismatch",
            mismatch_sentence(inner, step, ticket.released.as_ref()),
        )));
    }
    if let Some(refused) = released_refusal(inner, step, mode, shown_hash, &ticket, now_ms) {
        return Some(refused);
    }
    let again = if ticket.released.is_none() {
        Some(UNNAMED_TICKET.to_owned())
    } else {
        ticket.is_expired(now_ms).then(|| expired_sentence(&ticket))
    };
    if let Some(again) = again {
        // Authority that expired, or that never named what it releases,
        // re-mints without binding the answer: the gate asks once more.
        inner.paused = None;
        inner.asked_again.insert(step.to_owned(), again);
        return Some(mint(
            inner, step, mode, shown_hash, now_ms, None, source, question,
        ));
    }
    if let Some(refused) = unnamed_refusal(inner, step, mode, shown_hash, &ticket, now_ms) {
        return Some(refused);
    }
    if let Err(error) = consume(&paused) {
        let (why, detail) = unclaimed(step, error);
        return Some(Admit::refused(refusal(
            inner,
            step,
            mode,
            shown_hash,
            ticket.digest(),
            ticket.ttl_remaining_seconds(now_ms),
            why,
            detail,
        )));
    }
    // This capability was issued by the paused run, so no new mint counts.
    inner.paused = None;
    remember_step(inner, step, ticket, mode, "resume", question);
    Some(Admit::Run {
        bind: Some(answer.clone()),
    })
}

/// Why a paused ticket cannot be spent: the reason's code and its sentence.
fn unclaimed(step: &str, error: ClaimError) -> (&'static str, String) {
    match error {
        ClaimError::Consumed => (
            "approval.replayed",
            format!(
                "task '{step}' · approval.replayed — this paused approval was already consumed; a resume answer is single-use ({APPROVAL_CODE})"
            ),
        ),
        // `Unavailable`, or a reason this engine does not know: refused alike.
        _ => (
            "approval.claim_unavailable",
            format!(
                "task '{step}' · approval.claim_unavailable — the engine could not durably consume this paused approval and refused to run ({APPROVAL_CODE})"
            ),
        ),
    }
}

/// Why a gate whose pause an earlier engine journaled is asked again.
const UNNAMED_TICKET: &str = "an earlier version of Nika paused here and did not record what \
     the answer would let run, so the answer given to that question was not used";

/// Why a gate whose decision an earlier engine journaled is asked again.
const UNNAMED_DECISION: &str = "an earlier version of Nika recorded this decision without \
     recording what it let run, so it was not used again";

/// Why a gate whose decision counts for no resumed run is asked again.
const WITHDRAWN: &str = "the decision recorded for this gate does not count in this resume (the \
     gate was asked again since, a standing consent took it, or the trace is not verified), so it \
     was not used again";

/// Why an answer given after its ticket expired is asked for again.
fn expired_sentence(ticket: &ApprovalTicket) -> String {
    let minutes = ticket.ttl_seconds / 60;
    format!(
        "the question was asked more than {minutes} minutes ago, so the answer given to it was \
         not used"
    )
}

/// What a refusal adds when the workflow file itself changed while the run waited.
fn file_note(inner: &BookInner) -> &'static str {
    if inner.file_changed {
        " (the workflow file changed since the run paused)"
    } else {
        ""
    }
}

/// Why an answer does not bind: what is not as it was when the question was
/// asked, over the names `asked` holds, and the command that asks again.
fn mismatch_sentence(inner: &BookInner, step: &str, asked: Option<&Released>) -> String {
    let what = asked
        .zip(inner.released.get(step))
        .and_then(|(asked, now)| changed(asked, now))
        .unwrap_or_else(|| "the question, or a task the answer lets run, has changed".to_owned());
    format!(
        "task '{step}' · approval.content_mismatch — {what} since the question was asked{}: the \
         answer does not carry over, nothing that waits on the gate starts; run the same command \
         without `--answer` to be asked again. {SAME_FILE} ({APPROVAL_CODE})",
        file_note(inner)
    )
}

/// Refuse to bind a paused answer once something it releases changed: the
/// question was asked over other values. A leg that computed nothing to
/// compare refuses too.
fn released_refusal(
    inner: &BookInner,
    step: &str,
    mode: &str,
    shown_hash: &str,
    ticket: &ApprovalTicket,
    now_ms: i64,
) -> Option<Admit> {
    let asked = ticket.released.as_ref()?;
    if (inner.released.get(step)).is_some_and(|now| changed(asked, now).is_none()) {
        return None;
    }
    Some(Admit::refused(refusal(
        inner,
        step,
        mode,
        shown_hash,
        ticket.digest(),
        ticket.ttl_remaining_seconds(now_ms),
        "approval.content_mismatch",
        mismatch_sentence(inner, step, Some(asked)),
    )))
}

/// Refuse to bind a paused answer over a closure the ticket could not name
/// whole: a task (the gate included) the engine holds no definition for, or a
/// step with no closure on record. The hashes agree, yet nothing ties the
/// answer to what that task is now.
fn unnamed_refusal(
    inner: &BookInner,
    step: &str,
    mode: &str,
    shown_hash: &str,
    ticket: &ApprovalTicket,
    now_ms: i64,
) -> Option<Admit> {
    let unnamed = match inner.gated.get(step) {
        Some(closure) => closure.unbound(step)?,
        None => step,
    };
    Some(Admit::refused(refusal(
        inner,
        step,
        mode,
        shown_hash,
        ticket.digest(),
        ticket.ttl_remaining_seconds(now_ms),
        "approval.content_unhashable",
        format!(
            "task '{step}' · approval.content_unhashable — the engine holds no definition \
             identity for task `{unnamed}`, which this answer would unleash: a paused answer \
             never binds to a task its ticket could not name ({APPROVAL_CODE})"
        ),
    )))
}

/// Admit a live ticket; decided tickets re-mint, in-flight twins may share.
// REASON: the admit() shape — see admit_resumed.
#[allow(clippy::too_many_arguments)]
fn admit_live(
    inner: &mut BookInner,
    step: &str,
    mode: &str,
    shown_hash: &str,
    now_ms: i64,
    answer: Option<&Value>,
    source: &'static str,
    question: Option<&str>,
) -> Admit {
    let prior = inner
        .minted
        .get(shown_hash)
        .map(|m| (m.ticket.clone(), m.decided.clone()));
    if let Some((ticket, decided)) = prior {
        if decided.is_some() {
            inner.minted.remove(shown_hash);
            return mint(
                inner, step, mode, shown_hash, now_ms, answer, source, question,
            );
        }
        remember_step(inner, step, ticket, mode, source, question);
        return Admit::Run {
            bind: answer.cloned(),
        };
    }
    mint(
        inner, step, mode, shown_hash, now_ms, answer, source, question,
    )
}

/// Mint a ticket or refuse the first mint above the per-run bound.
// REASON: the admit() shape — see admit_resumed.
#[allow(clippy::too_many_arguments)]
fn mint(
    inner: &mut BookInner,
    step: &str,
    mode: &str,
    shown_hash: &str,
    now_ms: i64,
    answer: Option<&Value>,
    source: &'static str,
    question: Option<&str>,
) -> Admit {
    if inner.mints >= APPROVAL_MAX_TICKETS_PER_RUN {
        return Admit::refused(refusal(
            inner,
            step,
            mode,
            shown_hash,
            None,
            0,
            "approval.rate_limited",
            format!(
                "task '{step}' · approval.rate_limited — the run already minted \
                 {APPROVAL_MAX_TICKETS_PER_RUN} distinct approval tickets: the storm dies \
                 here, typed, never queued ({APPROVAL_CODE} · NEP-0013 law 3 · a workflow \
                 that legitimately asks more declares batched gates at the contract)"
            ),
        ));
    }
    inner.mints += 1;
    let ticket = ApprovalTicket::new(
        shown_hash.to_owned(),
        inner.nonce.clone(),
        step.to_owned(),
        now_ms,
        APPROVAL_TTL_SECONDS,
    )
    .with_released(inner.released.get(step).cloned());
    inner.minted.insert(
        shown_hash.to_owned(),
        MintedApproval {
            ticket: ticket.clone(),
            decided: None,
        },
    );
    remember_step(inner, step, ticket, mode, source, question);
    Admit::Run {
        bind: answer.cloned(),
    }
}

fn remember_step(
    inner: &mut BookInner,
    step: &str,
    ticket: ApprovalTicket,
    mode: &str,
    source: &'static str,
    question: Option<&str>,
) {
    inner.steps.insert(
        step.to_owned(),
        StepEntry {
            ticket,
            mode: mode.to_owned(),
            source,
            question: question.map(str::to_owned),
            standing: None,
        },
    );
}

/// Build the deny attestation journaled before task failure.
// REASON: the deny's whole fact surface — the admit() shape.
#[allow(clippy::too_many_arguments)]
fn refusal(
    inner: &BookInner,
    step: &str,
    mode: &str,
    shown_hash: &str,
    digest: Option<String>,
    ttl_remaining_seconds: i64,
    why: &'static str,
    detail: String,
) -> Refusal {
    Refusal {
        detail,
        attestation: ApprovalAttestation {
            task: step.to_owned(),
            mode: mode.to_owned(),
            decision: ApprovalDecision::Deny.as_str(),
            source: "engine",
            shown_hash: shown_hash.to_owned(),
            digest,
            run_nonce: inner.nonce.clone(),
            ttl_seconds: APPROVAL_TTL_SECONDS,
            ttl_remaining_seconds,
            why: Some(why),
            operator: inner.operator.clone(),
            question: None,
            answer: None,
            standing: None,
            answered: None,
            released: None,
        },
    }
}

/// A task's definition as a ticket binds it: the definition hash its settled
/// success journals (`def_hash` — the behavior-bearing fields as written, an
/// inference's effective model and access, its skills' texts, the closure
/// digest of the child workflow it calls), with the authored fields that hash
/// leaves out. It reads no value the run produces and no span, so a comment or
/// a layout edit keeps it. `None` = the engine holds no identity for the task.
fn bound_definition(task: &RawTask, ctx: &ResumeContext) -> Option<Value> {
    let mut bound = crate::resume::authored_beside(task)?;
    bound["def_hash"] = json!(crate::resume::definition_digest(task, ctx)?);
    Some(bound)
}

/// The tasks `task` waits for or reads: what a `with:` reference, an `after:`
/// edge or a `tasks.<id>` read names, and the members of a group it folds.
pub(crate) fn upstreams_of(task: &RawTask, ctx: &ResumeContext) -> BTreeSet<String> {
    let mut folds = Vec::new();
    for (_key, value) in &task.with {
        nika_check::analyzer::edges::group_refs_in_value(&value.value, &mut folds);
    }
    let folded = folds.iter().filter_map(|name| ctx.groups().get(name));
    (crate::resume::referenced_upstreams(task).into_iter())
        .chain(folded.flatten().cloned())
        .collect()
}

/// Each task's direct readers ([`upstreams_of`]).
fn readers_of(wf: &RawWorkflow, ctx: &ResumeContext) -> BTreeMap<String, Vec<String>> {
    let mut readers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for task in &wf.tasks {
        for read in upstreams_of(&task.value, ctx) {
            let reader = task.value.id.value.clone();
            readers.entry(read).or_default().push(reader);
        }
    }
    readers
}

/// Every prompt's closure: the gate, and each task downstream of it up to and
/// including the next gate, which owns what follows it. A task enters whether
/// or not it carries an effect class: an inference that feeds an effect decides
/// what the effect sends.
fn gated_closures(wf: &RawWorkflow, ctx: &ResumeContext) -> BTreeMap<String, Closure> {
    let tasks: BTreeMap<&str, &RawTask> = (wf.tasks.iter())
        .map(|task| (task.value.id.value.as_str(), &task.value))
        .collect();
    let readers = readers_of(wf, ctx);
    let mut named: BTreeMap<&str, Option<Value>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (&step, &prompt) in tasks.iter().filter(|(_, task)| is_prompt_task(task)) {
        let mut seen = BTreeSet::from([step]);
        let mut queue = vec![step];
        let mut gated = Vec::new();
        while let Some(id) = queue.pop() {
            for reader in readers.get(id).into_iter().flatten() {
                let Some((&next, &task)) = tasks.get_key_value(reader.as_str()) else {
                    continue;
                };
                if !seen.insert(next) {
                    continue;
                }
                let definition = named
                    .entry(next)
                    .or_insert_with(|| bound_definition(task, ctx));
                gated.push(GatedAction {
                    task: next.to_owned(),
                    classes: effect_classes_of(task),
                    definition: definition.clone(),
                });
                if !is_prompt_task(task) {
                    queue.push(next);
                }
            }
        }
        gated.sort_by(|a, b| a.task.cmp(&b.task));
        let gate = named
            .entry(step)
            .or_insert_with(|| bound_definition(prompt, ctx))
            .clone();
        out.insert(step.to_owned(), Closure { gate, gated });
    }
    out
}

/// Render both the pending payload and the signed prompt over the SAME
/// secret-marker scope, including task-local `with:` bindings. Callers must
/// supply markers, never resolved secret values. Rendering failures retain
/// the existing raw-argument fallback; this does not change dispatch errors.
pub(crate) fn render_prompt_args(task: &RawTask, args: Option<&Value>, base: &Scope<'_>) -> Value {
    over_prompt_scope(task, base, |scope| {
        let raw = args.cloned().unwrap_or(Value::Null);
        expr::render_json(&raw, scope).unwrap_or(raw)
    })
}

/// The values the prompt's `message` shows, structured, over the scope its args render on: a
/// value `secret` recognizes is withheld and named, never carried (ADR-148 point 12).
pub(crate) fn prompt_shown(
    task: &RawTask,
    args: Option<&Value>,
    base: &Scope<'_>,
    secret: &dyn Fn(&str) -> bool,
) -> expr::Shown {
    let message = args.and_then(|a| a.get("message")).and_then(Value::as_str);
    over_prompt_scope(task, base, |scope| {
        expr::shown(message.unwrap_or_default(), scope, SHOWN_BOUNDS, secret)
    })
}

/// The bounds of the values a gate shows: each, then all, in bytes of compact JSON.
const SHOWN_BOUNDS: (usize, usize) = (1024, 4096);

/// A prompt's scope: `base` with the task's `with:` bindings rendered over it, or with none of
/// them when one does not render (its args then render without them).
fn over_prompt_scope<R>(task: &RawTask, base: &Scope<'_>, then: impl FnOnce(&Scope<'_>) -> R) -> R {
    let with_ns = (task.with.iter())
        .map(|(key, value)| Ok((key.value.clone(), expr::render_json(&value.value, base)?)))
        .collect::<Result<BTreeMap<_, _>, nika_dataflow::DataflowError>>()
        .ok();
    then(&base.with_task_context(with_ns.as_ref(), None, None, None))
}

/// Canonical bound content (NEP-0013 law 1): the question as shown, over the
/// secret-marker scope, then the gate as written and each task its answer
/// unleashes — by id, effect classes and definition. A value those tasks read
/// from elsewhere (a constant, an input, the output of a task outside the
/// closure) enters it only where the question shows it; the ticket names it
/// beside this content ([`released`]), so that a standing consent, whose
/// record holds this content's hash alone, keeps its own rules.
fn canonical_content(task: &RawTask, closure: &Closure, scope: &Scope<'_>) -> Shown {
    let RawAction::Invoke(invoke) = &task.action else {
        // The gate guarantees invoke; keep this helper total regardless.
        return Shown::default();
    };
    let rendered = render_prompt_args(task, invoke.args.as_ref().map(|a| &a.value), scope);
    let (mode, message, choices) = prompt_fields(&rendered);
    let gated_json: Vec<Value> = (closure.gated.iter())
        .map(|g| json!({ "classes": g.classes, "definition": g.definition, "task": g.task }))
        .collect();
    let content = json!({
        "v": CONTENT_RECIPE_VERSION,
        "approval": {
            "action": { "tool": "nika:prompt", "verb": task.action.verb() },
            "choices": choices,
            "definition": closure.gate,
            "effects": effect_classes_of(task),
            "gated": gated_json,
            "message": message,
            "mode": mode,
            "step": task.id.value,
        },
    });
    let question = json!({ "args": rendered, "definition": closure.gate });
    Shown {
        mode,
        content,
        question,
    }
}

/// A gate as this run asks it, its secrets as markers.
#[derive(Default)]
struct Shown {
    mode: String,
    /// The content the ticket hashes ([`canonical_content`]).
    content: Value,
    /// The gate alone: as written, and its rendered `args:` whole.
    question: Value,
}

/// The gate `task` as `leg` asks it: the question resolved over the
/// secret-marker scope, the closure as this run's files define it.
fn shown(task: &RawTask, closure: &Closure, leg: Leg<'_>) -> Shown {
    let markers = leg.ctx.markers();
    let base = Scope::workflow_with_value_authorities(leg.frozen, leg.inputs, leg.consts, markers)
        .with_run(leg.ctx.run_value());
    canonical_content(task, closure, &base)
}

impl<S, T, H, P, D, C> crate::Runtime<S, T, H, P, D, C>
where
    C: nika_kernel::clock::ClockDyn + Sync,
{
    /// Unix milliseconds from the injected clock seam.
    pub(crate) fn now_unix_ms(&self) -> i64 {
        self.clock
            .system_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }

    /// `pause` with its ticket naming what the answer releases on `leg`, whose
    /// wave settled: an output that settled beside the gate is covered too. An
    /// agent's ask names its task and items here first.
    pub(crate) fn released_at_pause(
        &self,
        mut pause: crate::WorkflowPause,
        leg: Leg<'_>,
    ) -> crate::WorkflowPause {
        let asked = pause.approval.as_mut();
        let asked = asked.and_then(|ticket| Some((leg.task(&ticket.step)?, ticket)));
        if let Some((task, ticket)) = asked {
            if !is_prompt_task(task) {
                ticket.released = leg.ask(task);
            } else if ticket.released.is_some() {
                let closure = self.approvals.closure_for(&ticket.step);
                let question = shown(task, &closure, leg).question;
                if let Some(released) = leg.released(&ticket.step, &closure, &question) {
                    ticket.released = Some(released.having_run(&self.approvals.lock().ran));
                }
            }
        }
        pause
    }

    /// Judge the decision `prior` the resumed trace journaled for the gate
    /// `task` (NEP-0013 law 1). Where every task it let run is settled in the
    /// trace, it stands, whatever changed since: nothing is left to ask for.
    /// Otherwise it stands only while the question, and what the tasks it
    /// still lets run are and read, is what the decision bound.
    pub(crate) fn judge_decided(
        &self,
        task: &RawTask,
        prior: &PriorSuccess,
        leg: Leg<'_>,
    ) -> Decided {
        let step = task.id.value.as_str();
        let closure = self.approvals.closure_for(step);
        if !leg.leaves_any(&closure) {
            return Decided::Stands;
        }
        if let Some(unnamed) = closure.unbound(step) {
            let refused = self.approvals.unnamed_decision(step, unnamed);
            return Decided::Refused(Box::new(refused));
        }
        let question = shown(task, &closure, leg).question;
        let now = leg.released(step, &closure, &question);
        let bound = prior.approval_released.as_ref().zip(now.as_ref());
        let why = match bound {
            _ if prior.withdrawn => WITHDRAWN.to_owned(),
            None => UNNAMED_DECISION.to_owned(),
            Some((then, now)) => match changed(then, now) {
                None => return Decided::Stands,
                Some(what) => format!("{what} since this gate was decided"),
            },
        };
        self.approvals.ask_again(step, why);
        Decided::AskAgain
    }

    /// A resumed run: a leg that continues a recorded trace, a resume plan,
    /// or resume authority folded in at any point. A standing consent record
    /// never applies there: the tasks a resume replays from the journal may
    /// hold what an earlier world produced.
    fn is_resumed_run(&self) -> bool {
        self.resumed_from.is_some()
            || self.resumed_by_plan
            || !self.resume_plan.is_empty()
            || self.approvals.is_resumed()
    }

    /// Apply the bounded approval gate before a prompt runs, `prior` being the
    /// decision the resumed trace holds for it, if any.
    pub(crate) fn approval_gate(
        &self,
        task: &RawTask,
        prior: Option<&PriorSuccess>,
        leg: Leg<'_>,
    ) -> Gate {
        let step = task.id.value.as_str();
        if !is_prompt_task(task) {
            // An agent whose ask a person was put: the answer holds for that task and its items.
            if let Some(asked) = leg.ask(task) {
                self.approvals.set_released(step, asked, BTreeSet::new());
            }
            return Gate::NotPrompt;
        }
        let closure = self.approvals.closure_for(step);
        let shown = shown(task, &closure, leg);
        let (mode, content) = (shown.mode, shown.content);
        let message = content["approval"]["message"].as_str().map(str::to_owned);
        let released = leg.released(step, &closure, &shown.question);
        let (Some(shown_hash), Some(released)) =
            (crate::resume::jcs_blake3_hex(&content), released)
        else {
            // The content shape is canonicalizable; still fail closed.
            return Gate::Refused(Box::new(self.approvals.uncanonical(step, &mode)));
        };
        (self.approvals).set_released(step, released, leg.finished(&closure));
        let supplied = self.prompt_answers.get(step);
        // A `default:` that is not what was decided would undo a person's
        // decision: that person is asked.
        let policy = &shown.question["args"]["default"];
        let asks = prior.is_some_and(|prior| !policy.is_null() && *policy != *prior.output);
        let asking = (asks && supplied.is_none()).then(|| prompt_task_without_default(task));
        let task = asking.as_ref().unwrap_or(task);
        let defaulted = prompt_default(task).is_some();
        // A standing consent record is asked only where a person would be:
        // a confirm gate with no supplied answer, no `default:` and no cleanup
        // of its own, in a run that is not resumed. A supplied answer, a
        // refusal included, wins.
        let held = match (&self.standing, supplied, defaulted) {
            (Some(standing), None, false)
                if mode == "confirm"
                    && task.for_each.is_none()
                    && crate::task::unwind_tasks_of(leg.wf, step).is_empty()
                    && !self.is_resumed_run() =>
            {
                // A record applies only to a run whose reads are held to it, and only while every
                // read so far agreed with its inventory: a difference before this gate drops it,
                // and the gate asks. Offering the record to the gate passes it, so a difference
                // found later stops the run.
                standing::standing_hit(standing, step, &shown_hash).filter(|_| {
                    (self.config.standing_world.as_ref())
                        .is_some_and(|world| world.holds_a_record() && world.try_pass())
                })
            }
            _ => None,
        };
        let affirmative = Value::Bool(true);
        let (answer, source) = match (supplied, &held) {
            (Some(answer), _) => (Some(answer), "cli"),
            (None, _) if defaulted => (None, "policy"),
            (None, Some(_)) => (Some(&affirmative), standing::SOURCE),
            // The generic tool seam cannot prove a human answered.
            (None, None) => (None, "builtin"),
        };
        let verdict = self.approvals.admit(
            step,
            &mode,
            &shown_hash,
            self.now_unix_ms(),
            answer,
            source,
            message.as_deref(),
        );
        if let (Admit::Run { .. }, Some(hit)) = (&verdict, held) {
            self.approvals.take_standing(step, hit);
            return Gate::Standing;
        }
        match verdict {
            Admit::Run { bind } => match bind {
                Some(value) => {
                    self.approvals
                        .bind_answer(task, &mode, &content, &shown_hash, &value)
                }
                None => Gate::Run(Box::new(task.clone())),
            },
            Admit::Refused(r) => Gate::Refused(r),
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
