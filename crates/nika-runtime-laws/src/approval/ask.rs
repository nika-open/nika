// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ticket of an ask an agent's harness put to a person (P3 B5 · NEP-0013): the same
//! capability a `nika:prompt` gate mints, over the ask as judged. The resumed run spends it on
//! that ask alone, over the task and the items it was asked over: another ask, another item, an
//! edited task, another run or a second resume grants nothing, and the run pauses again. It has
//! no time limit: the call it is held to is what protects it.

use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

use super::{ClaimError, PausedApproval, Released, SAME_FILE, changed, consume};

/// The recipe of the hash of an ask.
const ASK_RECIPE: u32 = 1;

const OTHER_ASK: &str = "this is not the call the answer was given to, so that answer was not used";
const OTHER_RUN: &str = "the answer was given in another run, so it was not used";
const USED: &str = "the answer to this call was already used by another resume, so it was not \
                    used again";
const UNRECORDED: &str = "the engine could not record that the answer was used, so it was not used";
const UNREADABLE: &str = "the answer given to this call is not a yes or a no (`true`, `false`, \
                          `yes` or `no`), so it was not used";
const UNNAMED: &str = "the run did not record what the question was asked over, so the answer \
                       given to it was not used";

/// Why an answer given to a task that asked nothing in the resumed run is not used.
pub const NOT_ASKED: &str = "the answer given to this task matches no recorded question (the run \
                             is new, or an earlier version of Nika paused it), so it was not used";

/// Why a session a yes let through one call pauses again: what it asked twice, and what ends
/// it, since each resume starts the session over and its first call takes the yes.
#[must_use]
pub fn one_yes_one_call(same: bool) -> String {
    let asked = if same {
        "this agent asked for this call a second time"
    } else {
        "this agent asked for another call after the one the answer let through"
    };
    format!(
        "{asked}. One yes lets one call through, and the session starts over on each resume, so \
         its first call takes the next yes too. To go on, split the work into two tasks that make \
         one such call each, or make the call a task of its own with a tool of the workflow \
         (`invoke:` a tool `mcp:<server>/<tool>` that `permits:` grants)"
    )
}

/// The hash of the ask `question` put by the agent task `step`: the words the person reads.
#[must_use]
pub fn ask_hash(step: &str, question: &str) -> Option<String> {
    crate::canonical::jcs_blake3(&json!({
        "v": ASK_RECIPE,
        "ask": { "question": question, "step": step, "verb": "agent" },
    }))
}

/// What a yes to one ask covers when its task runs once for each of `items`: one such call in
/// each, and no call in an item of another list.
#[must_use]
pub fn covers_items(items: usize) -> String {
    let each = match items {
        0 => "each item".to_owned(),
        1 => "the one item".to_owned(),
        many => format!("each of the {many} items"),
    };
    format!(" · a yes lets one such call through in {each} of this list")
}

/// The ask a paused run left waiting, held for the answer the resumed run was given.
pub struct PausedAsk {
    paused: PausedApproval,
    spent: Mutex<Option<Result<(), &'static str>>>,
    /// Why the answer was last refused for an ask, for the next pause to say.
    refused: Mutex<Option<String>>,
}

impl PausedAsk {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(paused: PausedApproval) -> Self {
        Self {
            paused,
            spent: Mutex::new(None),
            refused: Mutex::new(None),
        }
    }

    /// Whether the agent task `step` put this ask.
    #[must_use]
    pub fn is_for(&self, step: &str) -> bool {
        self.paused.ticket.step == step
    }

    /// Whether this is the ask whose hash is `hash`.
    #[must_use]
    pub fn is(&self, hash: &str) -> bool {
        self.paused.ticket.content_hash == hash
    }

    /// Why this ask's answer was refused, if it was.
    #[must_use]
    pub fn refused(&self) -> Option<String> {
        let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        refused.clone()
    }

    /// Whether the answer let one call through on this leg.
    #[must_use]
    pub fn is_spent(&self) -> bool {
        let spent = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        matches!(*spent, Some(Ok(())))
    }

    /// Why `answer` cannot count on a leg whose task and items are `now`; `None` = it can. An
    /// answer binds the task and the items its question was asked over (NEP-0013 law 1).
    #[must_use]
    pub fn unusable(&self, answer: &Value, now: Option<&Released>) -> Option<String> {
        if !answer.is_boolean() {
            return Some(UNREADABLE.to_owned());
        }
        let Some((asked, now)) = self.paused.ticket.released.as_ref().zip(now) else {
            return Some(UNNAMED.to_owned());
        };
        let what = changed(asked, now)?;
        Some(format!(
            "{what} since the question was asked, so the answer given to it was not used. \
             {SAME_FILE}"
        ))
    }

    /// Spend the answer on the ask `question`, once for the whole leg: the items of a fan-out
    /// that put the same ask share it, each session taking it once.
    ///
    /// # Errors
    /// Why the answer does not count for this ask.
    pub fn spend(&self, question: &str) -> Result<(), String> {
        let Some(why) = self.unheld(question) else {
            return Ok(());
        };
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        *refused = Some(why.to_owned());
        Err(why.to_owned())
    }

    /// Why the ticket does not hold for `question`; `None` = it holds.
    fn unheld(&self, question: &str) -> Option<&'static str> {
        let ticket = &self.paused.ticket;
        if ticket.run_nonce != self.paused.trace_nonce {
            return Some(OTHER_RUN);
        }
        if ask_hash(&ticket.step, question).as_deref() != Some(ticket.content_hash.as_str()) {
            return Some(OTHER_ASK);
        }
        let mut spent = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        let claimed = *spent.get_or_insert_with(|| {
            consume(&self.paused).map_err(|error| match error {
                ClaimError::Consumed => USED,
                ClaimError::Unavailable => UNRECORDED,
            })
        });
        claimed.err()
    }
}
