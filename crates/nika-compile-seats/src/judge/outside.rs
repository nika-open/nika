// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The words of a request that say only what starts a run (#2419). The compiler records them as
//! `requested_trigger` and tells the person the bytes carry none of them, so a judge of the bytes
//! is never asked for them: the state names them and says why ([`show`]), every question reads
//! them set aside ([`OUTSIDE`], through [`told`](super::told)), and a part of the request made of
//! nothing else is settled by the record ([`kept_outside`]). Everything else is asked as before.

use nika_compile::{CompileOutcome, starting_words};
use nika_compile_reader::hot::fold;
use serde_json::{Value, json};

/// The state entry that holds those words.
const KEPT: &str = "kept_outside";

/// Why the state holds them apart.
const WHY: &str = "recorded as requested_trigger: whoever arms this workflow binds what starts a run (a schedule or an event), and a workflow file never holds it";

/// What a question over a state that holds them adds to its instructions.
pub(super) const OUTSIDE: &str = "`kept_outside.words` are the words of the request that say only what starts a run. They are recorded beside this candidate, for the reason `kept_outside.why` gives: their absence from the bytes is neither missing nor different. Only those words are set aside. Every other word of the request is still asked, and so is every date, period or window of the data the work reads, even one that falls on the same day.";

/// Show the words of `intent` that `out` records as what starts a run. A conversation's reading is
/// audited obligation by obligation, and its own proposal says what rides beside the candidate
/// (`presentation.schedule`, #1720): nothing is added to it.
pub(super) fn show(base: &mut Value, intent: &str, out: &CompileOutcome) {
    let audited = (out.provenance.decision.as_ref())
        .is_some_and(|decision| decision.get("request_interpretation").is_some());
    if let Some(words) = starting_words(out).filter(|words| !audited && says(intent, words)) {
        base[KEPT] = json!({"words": words, "why": WHY});
    }
}

/// Whether `state` holds words kept outside the bytes.
pub(super) fn shown(state: &Value) -> bool {
    state.get(KEPT).is_some()
}

/// The words `state` keeps outside the bytes, when `part` of the request is made of them alone: a
/// part that also asks for work is none of them.
#[must_use]
pub fn kept_outside<'a>(state: &'a Value, part: &str) -> Option<&'a Value> {
    let kept = state.get(KEPT)?;
    says(kept["words"].as_str()?, part).then_some(kept)
}

/// Whether `text` says every word of `words`, in their order and one after the other: case,
/// accents, spacing and punctuation aside.
fn says(text: &str, words: &str) -> bool {
    let spoken = |text: &str| {
        let folded = fold(text);
        let words: Vec<&str> = (folded.split(|c: char| !c.is_alphanumeric()))
            .filter(|word| !word.is_empty())
            .collect();
        format!(" {} ", words.join(" "))
    };
    let words = spoken(words);
    !words.trim().is_empty() && spoken(text).contains(&words)
}
