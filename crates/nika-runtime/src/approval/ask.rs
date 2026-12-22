// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ask of an agent's harness in this run's approval state: the paused one, held for the
//! answer this run was given, and the ticket of the next. The ask exists only mid-turn, so its
//! ticket is minted when the run pauses. Its laws are `nika_runtime_laws::approval::ask`.

use std::sync::Arc;

use nika_runtime_laws::approval::ask::{NOT_ASKED, PausedAsk, ask_hash, one_yes_one_call};
use nika_schema::raw::{RawAction, RawWorkflow};
use nika_verb_agent::{AskTicket, GateAnswer};
use serde_json::Value;

use super::{ApprovalBook, ApprovalTicket};

/// The paused ask, as the agent verb spends the answer to it.
struct Held(Arc<PausedAsk>);

impl AskTicket for Held {
    fn spend(&self, question: &str) -> Result<(), String> {
        self.0.spend(question)
    }
}

impl ApprovalBook {
    /// Hold the paused ask of an agent task of `wf` for the answer this run was given.
    pub(super) fn hold_ask(&self, wf: &RawWorkflow) {
        let mut inner = self.lock();
        let held = (inner.paused.as_ref()).filter(|paused| {
            (wf.tasks.iter().map(|task| &task.value)).any(|task| {
                task.id.value == paused.ticket.step && matches!(task.action, RawAction::Agent(_))
            })
        });
        inner.ask = held.cloned().map(|paused| Arc::new(PausedAsk::new(paused)));
    }

    /// Whether the resumed run paused on an ask of the agent task `step`.
    pub(crate) fn holds_ask(&self, step: &str) -> bool {
        self.lock().ask.as_ref().is_some_and(|ask| ask.is_for(step))
    }

    /// `answer`, given to the agent task `step`, with the ticket of the ask it was given to.
    /// `None` = it grants nothing, and the next pause says why: the resumed run paused on no ask
    /// of that task, the task or its items are not what the question was asked over, or the
    /// answer is not a yes or a no.
    pub(crate) fn answer_to_ask(&self, step: &str, answer: &Value) -> Option<GateAnswer> {
        let mut inner = self.lock();
        let held = inner.ask.clone().filter(|ask| ask.is_for(step));
        let unused = match &held {
            None => Some(NOT_ASKED.to_owned()),
            Some(ask) => ask.unusable(answer, inner.released.get(step)),
        };
        if let Some(why) = unused {
            inner.asked_again.insert(step.to_owned(), why);
            return None;
        }
        held.map(|ask| GateAnswer::new(answer.clone(), Arc::new(Held(ask))))
    }

    /// Mint the ticket of the ask `question` the agent task `step` paused this run on, with no
    /// time limit; the pause names what it was asked over. `None` = it has no hash: the pause
    /// then carries no ticket, and no answer to it grants anything.
    pub(crate) fn mint_ask(
        &self,
        step: &str,
        question: &str,
        now_ms: i64,
    ) -> Option<ApprovalTicket> {
        let hash = ask_hash(step, question)?;
        let mut inner = self.lock();
        let ask = inner.ask.clone();
        if let Some(ask) = ask.filter(|ask| ask.is_for(step) && ask.is_spent()) {
            let why = one_yes_one_call(ask.is(&hash));
            inner.asked_again.insert(step.to_owned(), why);
        }
        let (nonce, step) = (inner.nonce.clone(), step.to_owned());
        Some(ApprovalTicket::new(hash, nonce, step, now_ms, 0))
    }
}
