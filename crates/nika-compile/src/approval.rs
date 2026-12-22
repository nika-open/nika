// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a person decides before an effect that cannot be taken back. An effect that moves money
//! (a refund, a payment, an order) is never constructed automatic: the request that states no
//! human approval before it gets ONE closed choice, `effect.<verb>.approval`, whose answer sets
//! the effect's policy at assembly (`human_first`: a person approves each one in a blocking
//! gate; `forbidden`: the workflow never runs it and the work before it still runs). A removal
//! and a send ask the same way, whatever the request says of asking (`effect.delete.approval`,
//! `effect.send.approval`: `human_first`, or `automatic` to go ahead), one question for all the
//! removals of a workflow and one for all its sends, whether the assembler writes them or an
//! author did ([`authored`]). The answer is applied to the plan or the source the compiler works
//! on, never to the recorded one, so an answer round replays the same record and lands on the
//! same question or its answer; one given with the request is applied at once.
use super::bindings::Bindings;
use super::plan::{Effect, EffectPolicy, EffectVerb, Plan};
use super::types::{ChoiceOffer, DiagnosticKind};
use super::{CompileOutcome, CompileRequest};
use nika_compile_fidelity::fidelity::{ungated_removals, ungated_sends, unheeded};
use serde_json::Value;
use std::collections::BTreeSet;

mod gate;
mod place;

const HUMAN_FIRST: &str = "human_first";
const FORBIDDEN: &str = "forbidden";
const AUTOMATIC: &str = "automatic";

/// The question of every removal no person approves.
const REMOVAL: &str = "effect.delete.approval";

/// The question of every send no person approves.
const SEND: &str = "effect.send.approval";

/// One closed choice about an effect.
struct Choice {
    key: String,
    label: String,
    why: String,
    options: [(&'static str, String); 2],
}

/// Decide every automatic money movement and removal of the plan from its answer, or ask.
/// Returns whether a question is still open (the effect is then never bound).
pub(super) fn decide(
    plan: &mut Plan,
    request: &CompileRequest,
    out: &mut CompileOutcome,
    recognized: &mut BTreeSet<String>,
) -> bool {
    let mut pending = false;
    let sends = request.answers.contains_key(SEND);
    for effect in &mut plan.effects {
        let choice = match effect.verb {
            _ if effect.policy != EffectPolicy::Automatic => continue,
            EffectVerb::Delete => removal(&format!("what « {} » names", effect.evidence.trim())),
            verb if verb.moves_money() => money(effect),
            verb if sends && verb != EffectVerb::Write => send(&stated(effect)),
            _ => continue,
        };
        recognized.insert(choice.key.clone());
        let verb = effect.verb.word();
        let said = match chosen(&choice, request, out) {
            None => {
                pending = true;
                continue;
            }
            Some(HUMAN_FIRST) => {
                effect.policy = EffectPolicy::HumanFirst;
                format!(
                    "`{verb}` gated by explicit answer: a person approves each one before it runs (the request stated no approval)."
                )
            }
            Some(FORBIDDEN) => {
                effect.policy = EffectPolicy::Forbidden;
                format!(
                    "`{verb}` omitted by explicit answer: an automatic money movement is never constructed."
                )
            }
            Some(_) if choice.key == SEND => SENDS.unasked.to_owned(),
            Some(_) => REMOVALS.unasked.to_owned(),
        };
        super::finding(out, DiagnosticKind::Applied, verb, said);
    }
    pending
}

/// Ask about the sends no person approves, once the assembler has nothing else to ask: each at the
/// address it goes to. Returns whether it asked; [`decide`] applies the answer.
pub(super) fn send_asked(b: &Bindings, request: &CompileRequest, out: &mut CompileOutcome) -> bool {
    let open = |verb: EffectVerb| verb != EffectVerb::Delete && !verb.moves_money();
    let sent = (b.wired.iter()).filter(|wired| !wired.gated && open(wired.verb));
    let places: Vec<String> = sent
        .filter_map(|wired| Some(format!("to `{}`", wired.endpoint.as_str()?)))
        .collect();
    if places.is_empty() || request.answers.contains_key(SEND) {
        return false;
    }
    ask(&send(&place::joined(places)), out);
    true
}

/// Where a plan's effect sends: the address it states, else the words that ask for it.
fn stated(effect: &Effect) -> String {
    let mut words = effect.target.split_whitespace();
    match words.find(|word| word.contains("://")) {
        Some(address) => format!("to `{}`", address.trim_matches(['`', '"', ',', '.'])),
        None => format!("as « {} » asks", effect.evidence.trim()),
    }
}

/// What an author's file does that a person decides: the tasks that do it with no yes before
/// them, the choice they ask, and the words of its answers.
struct Act {
    key: &'static str,
    ungated: fn(&Value) -> Vec<String>,
    /// What a task acts on and where, and the choice that says it.
    place: fn(&Value, &str) -> String,
    choice: fn(&str) -> Choice,
    /// What the gate says of it, and asks.
    gate: (&'static str, &'static str),
    unasked: &'static str,
}

const REMOVALS: Act = Act {
    key: REMOVAL,
    ungated: ungated_removals,
    place: place::removed,
    choice: removal,
    gate: ("remove", "It cannot be brought back. Remove?"),
    unasked: "The removal runs without asking, by explicit answer: what it removes cannot be brought back.",
};

const SENDS: Act = Act {
    key: SEND,
    ungated: ungated_sends,
    place: place::sent,
    choice: send,
    gate: ("send", "Send?"),
    unasked: "The send runs without asking, by explicit answer.",
};

/// Decide what the source of an author does with no person's yes before it: every removal, and
/// every send. Returns whether a question is still open.
pub(super) fn authored(
    source: &mut String,
    request: &CompileRequest,
    out: &mut CompileOutcome,
) -> bool {
    let removals = settle(&REMOVALS, source, request, out);
    let sends = settle(&SENDS, source, request, out);
    removals || sends
}

/// Settle one act of `source` from its answer, or ask. « Ask me » writes the gate into the source
/// ([`gate::before`]), since an answer round asks no author.
fn settle(
    act: &Act,
    source: &mut String,
    request: &CompileRequest,
    out: &mut CompileOutcome,
) -> bool {
    let read = crate::edit::literal_projection(source)
        .or_else(|| serde_yaml_bw::from_str::<Value>(source).ok());
    let Some(doc) = read else {
        return false;
    };
    let tasks = (act.ungated)(&doc);
    if tasks.is_empty() {
        return false;
    }
    if let Some(task) = unheeded(&doc).iter().find(|task| tasks.contains(task)) {
        // Neither answer would be true of a workflow that already asks and does not listen.
        let said = format!(
            "The task `{task}` runs whatever a person answers to the question this workflow already asks. Compile the request again."
        );
        super::finding(out, DiagnosticKind::Missed, act.key, said);
        return true;
    }
    let what = (tasks.iter()).map(|task| (act.place)(&doc, task));
    let choice = (act.choice)(&place::joined(what.collect()));
    let Some(picked) = chosen(&choice, request, out) else {
        return true;
    };
    if picked != HUMAN_FIRST {
        super::finding(out, DiagnosticKind::Applied, act.key, act.unasked);
        return false;
    }
    let gated = gate::before(&doc, &tasks, act.gate)
        .filter(|gated| (act.ungated)(gated).is_empty())
        .and_then(|gated| crate::edit::emit_preserving(source, &doc, &gated).ok()?);
    let Some(gated) = gated else {
        super::finding(
            out,
            DiagnosticKind::Missed,
            act.key,
            "The gate could not be written into this workflow, and nothing runs without it. Say in the request that a person approves this, and compile it again.",
        );
        ask(&choice, out);
        return true;
    };
    *source = gated;
    super::finding(
        out,
        DiagnosticKind::Applied,
        act.key,
        format!(
            "By explicit answer, a blocking gate asks a person before `{}`.",
            tasks.join("` · `")
        ),
    );
    false
}

/// The money law's choice.
fn money(effect: &Effect) -> Choice {
    let (verb, target) = (effect.verb.word(), effect.target.trim());
    Choice {
        key: format!("effect.{verb}.approval"),
        label: format!(
            "`{target}` moves money and the request states no human approval before it. Choose `{HUMAN_FIRST}` (a person approves each `{verb}` in a blocking gate) or `{FORBIDDEN}` (the workflow never runs it)."
        ),
        why: "The compiler never constructs an automatic money movement; only a human-first version or its omission is constructible.".to_owned(),
        options: [
            (
                HUMAN_FIRST,
                format!("A person approves each `{verb}` in a blocking gate before it runs."),
            ),
            (
                FORBIDDEN,
                format!("The workflow never runs the `{verb}`; the work before it still runs."),
            ),
        ],
    }
}

/// The choice a removal of `what` asks.
fn removal(what: &str) -> Choice {
    Choice {
        key: REMOVAL.to_owned(),
        label: format!("Before it removes {what}: ask you each time, or remove by itself?"),
        why: "What is removed cannot be brought back. To keep everything, say so in the request."
            .to_owned(),
        options: [
            (
                HUMAN_FIRST,
                "Ask me each time before it removes.".to_owned(),
            ),
            (AUTOMATIC, "Remove by itself.".to_owned()),
        ],
    }
}

/// The choice a send `what` asks: where it goes, and with what.
fn send(what: &str) -> Choice {
    Choice {
        key: SEND.to_owned(),
        label: format!("Before it sends {what}: ask you each time, or send by itself?"),
        why: "What is sent cannot be taken back.".to_owned(),
        options: [
            (HUMAN_FIRST, "Ask me each time before it sends.".to_owned()),
            (AUTOMATIC, "Send by itself.".to_owned()),
        ],
    }
}

/// The offered key the request answers `choice` with; any other answer is a finding, and without
/// one the choice is asked.
fn chosen(
    choice: &Choice,
    request: &CompileRequest,
    out: &mut CompileOutcome,
) -> Option<&'static str> {
    let answer = request.answers.get(&choice.key).map(String::as_str);
    let answered = super::literal_answer(answer, &choice.key, out);
    let picked = (answered.as_ref().and_then(Value::as_str)).and_then(|word| {
        let mut offered = choice.options.iter().map(|(key, _)| *key);
        offered.find(|key| *key == word.trim())
    });
    if picked.is_none() {
        if answered.is_some() {
            let [(first, _), (second, _)] = &choice.options;
            super::finding(
                out,
                DiagnosticKind::Missed,
                &choice.key,
                format!("Answer one of the offered keys as a JSON string: {first} · {second}."),
            );
        }
        ask(choice, out);
    }
    picked
}

fn ask(choice: &Choice, out: &mut CompileOutcome) {
    let offers = (choice.options.iter())
        .map(|(key, label)| ChoiceOffer::new(*key, label.clone()))
        .collect();
    super::choice_question(out, &choice.key, &choice.label, &choice.why, offers);
}
