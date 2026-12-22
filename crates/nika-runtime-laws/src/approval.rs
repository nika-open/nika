// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The approval ticket (NEP-0013): what a gate mints before it asks, what the resumed run
//! consumes once, and what the decision's frame attests. Nothing here dispatches a task or
//! folds a definition: the runtime computes what a ticket binds and judges the answer.
//! `nika-runtime` re-exports the public items at `nika_runtime::approval`.

pub mod ask;
mod prompt;
mod reach;
mod released;
pub mod standing;

pub use prompt::{
    answer_shape_error, asks_its_own_question, effect_classes_of, is_prompt_task, prompt_default,
    prompt_fields, prompt_task_with_default, prompt_task_without_default,
};
pub use reach::reach;
pub use released::{QUESTION, Released, changed, released};

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use nika_types::resource::Value as FieldValue;
use serde_json::json;

/// Fresh-consent window (NEP-0013 law 2).
pub const APPROVAL_TTL_SECONDS: u32 = 15 * 60;

/// Per-run prompt-storm bound (NEP-0013 law 3).
pub const APPROVAL_MAX_TICKETS_PER_RUN: u32 = 5;

/// Wire code for non-transient approval-capability refusals.
pub const APPROVAL_CODE: &str = "NIKA-SEC-010";

/// What an answer needs between the question and the resume, for the person or the program that
/// was refused one.
pub const SAME_FILE: &str = "The file and the values it renders must stay the same from the \
     question to the answer: a program that renders a path at each launch renders the same one \
     for the resume";

/// The ticket digest's own recipe (its mint fields). It does not move with the
/// content recipe: the digest a pause frame journaled stays the digest its
/// refusal signs. Recipe 3 adds what the answer releases ([`Released`]); a
/// ticket an earlier engine minted names nothing of it and keeps recipe 2.
const TICKET_DIGEST_VERSION: u32 = 3;
const TICKET_DIGEST_VERSION_UNNAMED: u32 = 2;

/// What a ticket resolved to (NEP-0013 law 4 · the wire vocabulary).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApprovalDecision {
    /// Minted, not yet answered (the `workflow_paused` frame carries
    /// this state).
    Pending,
    /// The gate resolved to proceed.
    Allow,
    /// The gate resolved to refuse (a confirm answered false · an
    /// engine refusal — the event's `why` names the law applied).
    Deny,
    /// Legacy wire value retained for historical trace readers.
    Dedup,
}

impl ApprovalDecision {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Dedup => "dedup",
        }
    }
}

/// One bounded-approval capability, minted before the prompt runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApprovalTicket {
    /// blake3 hex over the JCS canonical shown content (law 1).
    pub content_hash: String,
    /// The run's identity — its `workflow_started` event id (law 2).
    pub run_nonce: String,
    /// The prompt task this ticket was minted at.
    pub step: String,
    /// Mint time from the run's injected clock, in Unix milliseconds.
    pub minted_at_ms: i64,
    /// The TTL the mint carries: [`APPROVAL_TTL_SECONDS`] for a gate; 0 for an
    /// ask of an agent's harness, which the call it was given to bounds.
    pub ttl_seconds: u32,
    /// The decision state — a fresh mint is [`ApprovalDecision::Pending`].
    pub decision: ApprovalDecision,
    /// What the answer releases beside the content above, or for an ask of an
    /// agent's harness the task and the items it was put over. `None` = the
    /// ticket names none of it (an earlier engine paused there): its answer
    /// never binds, and the question is asked again.
    pub released: Option<Released>,
}

impl ApprovalTicket {
    /// Mint (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(
        content_hash: String,
        run_nonce: String,
        step: String,
        minted_at_ms: i64,
        ttl_seconds: u32,
    ) -> Self {
        Self {
            content_hash,
            run_nonce,
            step,
            minted_at_ms,
            ttl_seconds,
            decision: ApprovalDecision::Pending,
            released: None,
        }
    }

    /// Name what the answer releases beside the content (consuming builder).
    #[must_use]
    pub fn with_released(mut self, released: Option<Released>) -> Self {
        self.released = released;
        self
    }

    /// JCS + blake3 over the mint fields; the later decision is excluded.
    #[must_use]
    pub fn digest(&self) -> Option<String> {
        let mut ticket = json!({
            "content_hash": self.content_hash,
            "run_nonce": self.run_nonce,
            "step": self.step,
            "minted_at_ms": self.minted_at_ms,
            "ttl_seconds": self.ttl_seconds,
        });
        let mut version = TICKET_DIGEST_VERSION_UNNAMED;
        if let Some(released) = &self.released {
            version = TICKET_DIGEST_VERSION;
            ticket["released"] = released.value();
        }
        crate::canonical::jcs_blake3(&json!({ "v": version, "ticket": ticket }))
    }

    /// Law 2 — the consent is stale at the boundary (`sudo timestamp`
    /// semantics: valid strictly inside the window).
    #[must_use]
    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.ttl_remaining_seconds(now_ms) == 0
    }

    /// Seconds of freshness left at `now_ms` (saturating at 0).
    #[must_use]
    pub fn ttl_remaining_seconds(&self, now_ms: i64) -> i64 {
        let ttl_ms = i64::from(self.ttl_seconds).saturating_mul(1000);
        let left_ms = self.minted_at_ms.saturating_add(ttl_ms) - now_ms;
        (left_ms.max(0)) / 1000
    }
}

/// A journaled ticket folded from a paused trace with that trace's run nonce.
#[derive(Clone)]
#[non_exhaustive]
pub struct PausedApproval {
    /// The ticket the paused run journaled on its `workflow_paused` frame.
    pub ticket: ApprovalTicket,
    /// The run identity of the trace the ticket was folded FROM.
    pub trace_nonce: String,
    /// The digests the paused run recorded of its workflow file: its bytes,
    /// then its text with LF line ends when that differs.
    file: Vec<String>,
    claim: Arc<ApprovalClaim>,
}

impl PausedApproval {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(ticket: ApprovalTicket, trace_nonce: String) -> Self {
        Self {
            ticket,
            trace_nonce,
            file: Vec::new(),
            claim: Arc::new(ApprovalClaim::ephemeral()),
        }
    }

    /// The digests the paused run recorded of its workflow file (its opening
    /// frame's `workflow_sha256` and `workflow_sha256_lf`): the resumed run
    /// says when it holds another file (`Runtime::workflow_changed`).
    #[must_use]
    pub fn with_recorded_file(mut self, digests: Vec<String>) -> Self {
        self.file = digests;
        self
    }

    /// Bind the ticket to one more create-once claim store: consumed in each, refused by any (N5).
    ///
    /// # Errors
    /// Returns an error when the owned claim directory cannot be opened.
    pub fn with_durable_claim_root(self, root: &Path) -> io::Result<Self> {
        let store = nika_fs::OwnedDir::create(root, &[".nika", "approval-claims"])?;
        self.claim.stores()?.push(store);
        Ok(self)
    }
}

impl std::fmt::Debug for PausedApproval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PausedApproval")
            .field("ticket", &self.ticket)
            .field("trace_nonce", &self.trace_nonce)
            .finish_non_exhaustive()
    }
}

impl PartialEq for PausedApproval {
    fn eq(&self, other: &Self) -> bool {
        self.ticket == other.ticket && self.trace_nonce == other.trace_nonce
    }
}

impl Eq for PausedApproval {}

struct ApprovalClaim {
    consumed: AtomicBool,
    dirs: Mutex<Vec<nika_fs::OwnedDir>>,
}

impl ApprovalClaim {
    fn ephemeral() -> Self {
        Self {
            consumed: AtomicBool::new(false),
            dirs: Mutex::new(Vec::new()),
        }
    }

    fn stores(&self) -> io::Result<std::sync::MutexGuard<'_, Vec<nika_fs::OwnedDir>>> {
        self.dirs.lock().map_err(|_| io::ErrorKind::Other.into())
    }
}

/// Why an answer was not consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClaimError {
    /// Another resume consumed it.
    Consumed,
    /// A claim store could not record it.
    Unavailable,
}

/// The digests the paused run recorded of its workflow file ([`PausedApproval::with_recorded_file`]).
#[must_use]
pub fn recorded_file(paused: &PausedApproval) -> &[String] {
    &paused.file
}

/// Consume the one answer `paused` allows, in every claim store it is bound to.
///
/// # Errors
/// [`ClaimError`] when it was consumed already, or when a store could not record it.
pub fn consume(paused: &PausedApproval) -> Result<(), ClaimError> {
    if paused.claim.consumed.swap(true, Ordering::AcqRel) {
        return Err(ClaimError::Consumed);
    }
    let dirs = paused.claim.stores().map_err(|_| ClaimError::Unavailable)?;
    if dirs.is_empty() {
        return Ok(());
    }
    let digest = paused.ticket.digest().ok_or(ClaimError::Unavailable)?;
    // An answer with no time limit can be given again as long as its trace is kept, so its claim
    // carries a name of its own, which no retention removes by age.
    let kind = match paused.ticket.ttl_seconds {
        0 => "ask",
        _ => "approval",
    };
    let name = format!(".nika-{kind}-{digest}.claimed");
    let write = |dir: &nika_fs::OwnedDir| dir.write_once(&name, &format!("{digest}\n"));
    match dirs.iter().map(write).find_map(Result::err) {
        None => Ok(()),
        Some(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(ClaimError::Consumed),
        Some(_) => Err(ClaimError::Unavailable),
    }
}

/// Payload for the settle spine's `approval_decided` frame.
pub struct ApprovalAttestation {
    pub task: String,
    pub mode: String,
    pub decision: &'static str,
    /// Provenance: `resume`, `cli`, `policy`, `builtin`, `engine`, or
    /// `standing` (a standing consent record, [`standing::SOURCE`]).
    pub source: &'static str,
    pub shown_hash: String,
    pub digest: Option<String>,
    pub run_nonce: String,
    pub ttl_seconds: u32,
    pub ttl_remaining_seconds: i64,
    /// The law applied on an engine refusal.
    pub why: Option<&'static str>,
    /// WHO answered (#1284 · additive): `NIKA_OPERATOR` when declared,
    /// else declared `user@host` — informational, never authentication.
    pub operator: String,
    /// WHAT was asked — the gate's resolved `message` (secret-marker
    /// scope · the same text the shown-hash binds). `None` when the
    /// prompt declared none.
    pub question: Option<String>,
    /// WHAT was answered — the decided value, rendered (spec 04 value
    /// rendering). `None` on a refusal (nothing was decided).
    pub answer: Option<String>,
    /// The standing consent record an allow was taken from: its own
    /// `consent_reused` frame rides beside this one.
    pub standing: Option<standing::StandingHit>,
    /// Where the bound answer was typed, when known: `terminal` for the answer the terminal
    /// ask read after showing the question (spec 10, standing consent (a)). Only such an
    /// answer can be kept as a standing consent.
    pub answered: Option<&'static str>,
    /// What the decision released beside its content: the gate's record
    /// carries it on ([`crate::resume_fields::fields::APPROVAL_RELEASED`]).
    pub released: Option<Released>,
}

impl ApprovalAttestation {
    /// The frame fields (additive · older readers ignore them).
    #[must_use]
    pub fn fields(&self) -> Vec<(&'static str, nika_types::resource::Value)> {
        let mut fields = vec![
            ("task", s(&self.task)),
            ("mode", s(&self.mode)),
            ("decision", s(self.decision)),
            ("source", s(self.source)),
            ("shown_hash", s(&self.shown_hash)),
            ("run_nonce", s(&self.run_nonce)),
            ("ttl_seconds", i(i64::from(self.ttl_seconds))),
            ("ttl_remaining_seconds", i(self.ttl_remaining_seconds)),
        ];
        if let Some(digest) = &self.digest {
            fields.push(("digest", s(digest)));
        }
        if let Some(why) = self.why {
            fields.push(("why", s(why)));
        }
        fields.push(("operator", s(&self.operator)));
        if let Some(question) = &self.question {
            fields.push(("question", s(question)));
        }
        if let Some(answer) = &self.answer {
            fields.push(("answer", s(answer)));
        }
        if let Some(answered) = self.answered {
            fields.push(("answered", s(answered)));
        }
        fields
    }
}

/// The operator attribution (#1284) — pure and total: a non-empty
/// `NIKA_OPERATOR` declaration wins whole; else `user@host`; an absent
/// piece reads `unknown`, never a guess.
#[must_use]
pub fn compose_operator(
    declared: Option<String>,
    user: Option<String>,
    host: Option<String>,
) -> String {
    if let Some(operator) = declared.filter(|d| !d.is_empty()) {
        return operator;
    }
    let piece = |v: Option<String>| {
        v.filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".into())
    };
    format!("{}@{}", piece(user), piece(host))
}

fn s(v: &str) -> FieldValue {
    FieldValue::String(v.to_owned())
}

fn i(v: i64) -> FieldValue {
    FieldValue::Int(v)
}
