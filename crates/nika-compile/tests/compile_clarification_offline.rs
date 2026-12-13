// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! With no seat, a creation's complete replacement request (`intent.clarification`) is its
//! request: the deterministic reader reads the replacement in place of the words it replaces,
//! so the outcome is the replacement's own, whether the reader admits it or asks again. An
//! answer that replaces nothing is asked again as the seats' door asks it, and a revision's
//! change is never replaced. With a seat, the door is chosen on the replacement too, and both
//! doors record the money and the identity of the words they compiled.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use nika_compile::{
    CompileOutcome, CompileRequest, CompileStatus, DiagnosticKind, QuestionType, Strategy, compile,
    intent_sha256, outcome_document,
};
use nika_compile_cognition::{
    Cognition, NoProvider, compile_with_cognition, compile_with_provider,
};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

mod common;
use common::{Provider, keys, plan, policy};

/// A free intent the deterministic reader cannot admit: it asks for a complete replacement.
const FREE: &str = "Read ./a.md and do something clever with it, then write ./b.md";

/// Every clause explicit: the deterministic reader admits it and asks only for the model.
const REPLACEMENT: &str = "Read ./notes/brief.md, summarize it in three bullets, and write the summary to ./out/summary.md";

/// A replacement the deterministic reader still cannot admit.
const STILL_FREE: &str = "Read ./c.md and do something odd with it, then write ./d.md";

/// The key of the replacement question.
const CLARIFICATION: &str = "intent.clarification";

/// The question asked again when an answer replaces nothing, in the seats' door's words.
const ASKED_AGAIN: &str = "Supply a complete replacement request as a nonempty JSON string, including every operation still requested. This explicitly replaces the earlier intent.";

/// `FREE` with `text` as its complete replacement request.
fn replaced(text: &str) -> CompileRequest {
    CompileRequest::create(FREE).answer(CLARIFICATION, json!(text).to_string())
}

/// The model answer that makes the admitted replacement READY.
fn with_model(request: CompileRequest) -> CompileRequest {
    request.answer("model", r#""mock/echo""#)
}

/// The digest of the words an outcome read, as its decision records it.
fn read_sha(out: &CompileOutcome) -> &Value {
    &out.provenance.decision.as_ref().expect("a decision record")["intent_sha256"]
}

#[test]
fn the_free_intent_alone_asks_for_a_complete_replacement() {
    let out = compile(&CompileRequest::create(FREE)).unwrap();
    assert_eq!(out.status, CompileStatus::Incomplete, "{out:#?}");
    assert!(out.candidate.is_none(), "{out:#?}");
    assert_eq!(keys(&out), [CLARIFICATION], "{out:#?}");
    assert_eq!(read_sha(&out), &intent_sha256(FREE));
}

#[test]
fn a_replacement_is_read_in_place_of_the_words_it_replaces() {
    let alone = compile(&CompileRequest::create(REPLACEMENT)).unwrap();
    let out = compile(&replaced(REPLACEMENT)).unwrap();
    assert_eq!(outcome_document(&out), outcome_document(&alone));
    assert_eq!(out.status, CompileStatus::Incomplete, "{out:#?}");
    assert_eq!(keys(&out).first(), Some(&"model"), "{out:#?}");
    assert!(!keys(&out).contains(&CLARIFICATION), "{out:#?}");
    assert_eq!(out.provenance.strategy, Some(Strategy::Hot), "{out:#?}");
    assert_eq!(read_sha(&out), &intent_sha256(REPLACEMENT));
    // The answer was consumed: never reported as an answer no question owns.
    assert!(
        !out.diagnostics.iter().any(|d| d.target == CLARIFICATION),
        "{:?}",
        out.diagnostics
    );
    // The next answer round reaches READY with the bytes of the replacement compiled alone.
    let ready = compile(&with_model(replaced(REPLACEMENT))).unwrap();
    let direct = compile(&with_model(CompileRequest::create(REPLACEMENT))).unwrap();
    assert_eq!(ready.status, CompileStatus::Ready, "{ready:#?}");
    assert_eq!(outcome_document(&ready), outcome_document(&direct));
    let candidate = ready.candidate.as_deref().expect("a READY candidate");
    assert_eq!(Some(candidate), direct.candidate.as_deref());
    assert!(
        candidate.contains("./notes/brief.md") && candidate.contains("./out/summary.md"),
        "{candidate}"
    );
    assert!(
        !candidate.contains("./a.md") && !candidate.contains("./b.md"),
        "nothing of the words replaced: {candidate}"
    );
    let preview = ready.check_preview.as_ref().expect("a preview");
    assert!(preview.report.is_clean(), "{:?}", preview.report);
}

#[test]
fn a_replacement_still_not_admitted_answers_with_its_own_outcome() {
    let alone = compile(&CompileRequest::create(STILL_FREE)).unwrap();
    let out = compile(&replaced(STILL_FREE)).unwrap();
    assert_eq!(outcome_document(&out), outcome_document(&alone));
    assert_eq!(out.status, CompileStatus::Incomplete, "{out:#?}");
    assert!(
        out.candidate.is_none(),
        "never a substitute workflow: {out:#?}"
    );
    assert_eq!(keys(&out), [CLARIFICATION], "{out:#?}");
    assert_eq!(read_sha(&out), &intent_sha256(STILL_FREE));
    let says = |word: &str| out.diagnostics.iter().any(|d| d.message.contains(word));
    assert!(
        says("odd"),
        "the replacement's own clause: {:?}",
        out.diagnostics
    );
    assert!(
        !says("clever"),
        "never the replaced clause: {:?}",
        out.diagnostics
    );
    // The free intent restated as its own replacement asks the same honest question.
    let restated = compile(&replaced(FREE)).unwrap();
    let free = compile(&CompileRequest::create(FREE)).unwrap();
    assert_eq!(outcome_document(&restated), outcome_document(&free));
}

/// A replacement states its own money on a door that meters no seat: its directive is read and
/// recorded, the words it replaced grant nothing, and the outcome is the replacement's alone.
#[test]
fn a_replacement_states_its_own_money() {
    let priced = format!("{REPLACEMENT}, budget 0 USD");
    let request = CompileRequest::create(format!("{FREE}, budget 5 USD"))
        .with_stated_money()
        .answer(CLARIFICATION, json!(priced).to_string());
    let out = compile(&request).unwrap();
    let alone = compile(&CompileRequest::create(priced.as_str()).with_stated_money()).unwrap();
    assert_eq!(outcome_document(&out), outcome_document(&alone));
    let decision = out.provenance.decision.as_ref().expect("a decision record");
    assert_eq!(decision["money"]["directives"][0]["text"], "budget 0 USD");
    assert_eq!(
        decision["money"]["directives"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(read_sha(&out), &intent_sha256(&priced));
    // A replacement that states no money carries none of the words it replaced.
    let unpriced = CompileRequest::create(format!("{FREE}, budget 5 USD"))
        .with_stated_money()
        .answer(CLARIFICATION, json!(REPLACEMENT).to_string());
    let out = compile(&unpriced).unwrap();
    let alone = compile(&CompileRequest::create(REPLACEMENT).with_stated_money()).unwrap();
    assert_eq!(outcome_document(&out), outcome_document(&alone));
    let decision = out.provenance.decision.as_ref().expect("a decision record");
    assert!(decision.get("money").is_none(), "{decision:#}");
    assert_eq!(read_sha(&out), &intent_sha256(REPLACEMENT));
}

/// An answer that is no nonempty JSON string replaces nothing: asked again with no candidate
/// and nothing read, exactly as the seats' door asks it, with no request sent.
#[tokio::test]
async fn an_answer_that_replaces_nothing_is_asked_again_as_the_seats_door_asks_it() {
    for (bad, unparsed) in [("42", false), (r#""  ""#, false), ("not json", true)] {
        let request = CompileRequest::create(FREE).answer(CLARIFICATION, bad);
        let out = compile(&request).unwrap();
        assert_eq!(out.status, CompileStatus::Incomplete, "{bad}: {out:#?}");
        assert!(out.candidate.is_none(), "{bad}: {out:#?}");
        assert_eq!(keys(&out), [CLARIFICATION], "{bad}: {out:#?}");
        let question = &out.questions[0];
        assert_eq!(question.label, ASKED_AGAIN, "{bad}");
        assert_eq!(question.answer_type, QuestionType::Text, "{bad}");
        assert!(question.mandatory, "{bad}");
        assert!(out.provenance.decision.is_none(), "nothing was read: {bad}");
        assert!(out.provenance.plan.is_none(), "nothing was read: {bad}");
        let findings: Vec<_> = (out.diagnostics.iter())
            .map(|d| (d.kind, d.target.as_str()))
            .collect();
        let expected: &[(DiagnosticKind, &str)] = if unparsed {
            &[(DiagnosticKind::Missed, CLARIFICATION)]
        } else {
            &[]
        };
        assert_eq!(findings, expected, "{bad}");
        assert!(
            (out.diagnostics.iter())
                .all(|d| d.message.starts_with("Answer must be a JSON literal: ")),
            "{:?}",
            out.diagnostics
        );
        let provider = Provider::new(plan());
        let seated = compile_with_provider(&request.with_authoring_policy(policy()), &provider)
            .await
            .unwrap();
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0, "{bad}");
        assert_eq!(seated.status, out.status, "{bad}");
        assert_eq!(seated.questions, out.questions, "{bad}");
        assert_eq!(seated.diagnostics, out.diagnostics, "{bad}");
    }
}

/// A revision's change is never replaced: the edit keeps its own bytes, and the answer is one no
/// question owns.
#[test]
fn a_revision_is_never_replaced() {
    let base = compile(
        &CompileRequest::create("classify-and-route")
            .answer("const.request", r#""An outage affects our customers.""#),
    )
    .unwrap()
    .candidate
    .expect("a base");
    let change = r#"Set const.request to "One customer cannot log in.""#;
    let plain = compile(&CompileRequest::edit(base.as_str(), change)).unwrap();
    assert_eq!(plain.status, CompileStatus::Ready, "{plain:#?}");
    let answered = compile(
        &CompileRequest::edit(base.as_str(), change)
            .answer(CLARIFICATION, json!(REPLACEMENT).to_string()),
    )
    .unwrap();
    assert_eq!(
        answered.candidate, plain.candidate,
        "the revision's own bytes"
    );
    assert_eq!(answered.status, CompileStatus::Incomplete, "{answered:#?}");
    assert!(!keys(&answered).contains(&CLARIFICATION), "{answered:#?}");
    let unowned: Vec<_> = (answered.diagnostics.iter())
        .filter(|d| d.target == CLARIFICATION)
        .map(|d| (d.kind, d.message.as_str()))
        .collect();
    assert_eq!(
        unowned,
        [(
            DiagnosticKind::Missed,
            "No current question owns this answer; it was not applied."
        )]
    );
    let rest: Vec<_> = (answered.diagnostics.iter())
        .filter(|d| d.target != CLARIFICATION)
        .cloned()
        .collect();
    assert_eq!(rest, plain.diagnostics);
}

/// Pending transform field choices belong to the request a replacement replaces: both doors
/// invalidate them in the same words, nothing read and no request sent.
#[tokio::test]
async fn a_replacement_invalidates_pending_transform_choices() {
    let request = replaced(REPLACEMENT).with_plan(json!({"pending_transform": {}}));
    let out = compile(&request).unwrap();
    assert_eq!(out.status, CompileStatus::Incomplete, "{out:#?}");
    assert!(out.candidate.is_none(), "{out:#?}");
    assert!(out.questions.is_empty(), "{out:#?}");
    assert!(out.provenance.plan.is_none(), "{out:#?}");
    let findings: Vec<_> = (out.diagnostics.iter())
        .map(|d| (d.kind, d.target.as_str(), d.message.as_str()))
        .collect();
    assert_eq!(
        findings,
        [(
            DiagnosticKind::Unknown,
            "pending_transform",
            "A replacement request invalidates pending transform field choices; compile afresh."
        )]
    );
    let provider = Provider::new(plan());
    let seated = compile_with_provider(&request.with_authoring_policy(policy()), &provider)
        .await
        .unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(seated.diagnostics, out.diagnostics);
}

/// An answer that replaces nothing withholds even the candidate its request would have had:
/// beside a skeleton or a request the reader admits, it is asked again and nothing is read. (The
/// candidate used to come back beside « No current question owns this answer ».)
#[test]
fn a_stray_malformed_answer_is_asked_again_beside_a_skeleton_or_an_admitted_request() {
    for original in [
        CompileRequest::create("hello"),
        with_model(CompileRequest::create(REPLACEMENT)),
    ] {
        let out = compile(&original.answer(CLARIFICATION, "42")).unwrap();
        assert_eq!(out.status, CompileStatus::Incomplete, "{out:#?}");
        assert!(out.candidate.is_none(), "{out:#?}");
        assert_eq!(keys(&out), [CLARIFICATION], "{out:#?}");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert!(out.provenance.skeleton.is_none(), "{out:#?}");
        assert!(
            out.provenance.decision.is_none(),
            "nothing was read: {out:#?}"
        );
    }
}

/// The seats' door chooses its door on the words it reads: a skeleton a replacement names keeps
/// its zero-call path, and a free replacement of a skeleton's name reaches the seat.
#[tokio::test]
async fn the_seats_door_is_chosen_on_the_replacement() {
    let provider = Provider::new(plan());
    let named = CompileRequest::create(FREE)
        .answer(CLARIFICATION, r#""hello""#)
        .with_authoring_policy(policy());
    let out = compile_with_provider(&named, &provider).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0, "{out:#?}");
    assert_eq!(
        out.provenance.skeleton.as_deref(),
        Some("hello"),
        "{out:#?}"
    );
    let hello = compile(&CompileRequest::create("hello")).unwrap();
    assert_eq!(out.status, hello.status, "{out:#?}");
    assert_eq!(out.candidate, hello.candidate);
    let provider = Provider::new(plan());
    let free = CompileRequest::create("hello")
        .answer(CLARIFICATION, json!(common::INTENT).to_string())
        .with_authoring_policy(policy());
    let out = compile_with_provider(&free, &provider).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1, "{out:#?}");
    assert_eq!(out.provenance.strategy, Some(Strategy::Cold), "{out:#?}");
    assert!(out.provenance.skeleton.is_none(), "{out:#?}");
    assert!(keys(&out).contains(&"const.refund_policy"), "{out:#?}");
}

/// A replacement that names a skeleton only once its directive is blanked is no skeleton
/// request, as the same words given directly are none: both doors read it as written and record
/// its ceiling, no skeleton is compiled, and with a seat named no request is sent.
#[tokio::test]
async fn a_replacement_naming_a_skeleton_beside_its_ceiling_is_read_as_written() {
    for text in ["hello budget 2 USD", "01-hello budget 0 USD"] {
        let answer = json!(text).to_string();
        let directive = &text[text.find("budget").unwrap()..];
        let stated = || {
            CompileRequest::create(FREE)
                .with_stated_money()
                .answer(CLARIFICATION, answer.as_str())
        };
        let core = compile(&stated()).unwrap();
        let unseated = compile_with_cognition(&stated(), Cognition::<NoProvider>::default())
            .await
            .unwrap();
        assert_eq!(
            outcome_document(&unseated),
            outcome_document(&core),
            "{text}: {core:#?}"
        );
        let provider = Provider::new(plan());
        let named = stated().with_authoring_policy(policy());
        let with_seat = compile_with_provider(&named, &provider).await.unwrap();
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0, "{text}");
        for (door, out) in [
            ("core", &core),
            ("no seat", &unseated),
            ("seat", &with_seat),
        ] {
            let case = format!("{door} `{text}`");
            assert_eq!(out.provenance.skeleton, None, "{case}: {out:#?}");
            let decision = out.provenance.decision.as_ref().expect("a decision record");
            let money = &decision["money"];
            assert_eq!(money["read_as_written"], json!(true), "{case}: {money:#}");
            assert_eq!(money["directives"][0]["text"], directive, "{case}");
            assert_eq!(read_sha(out), &intent_sha256(text), "{case}");
        }
    }
}

/// A replacement that states nothing but its ceiling names no work: the work is asked for
/// again on both doors, its ceiling recorded, nothing compiled and no request sent.
#[tokio::test]
async fn a_replacement_that_states_only_its_ceiling_asks_for_the_work() {
    let stated = || {
        CompileRequest::create(FREE)
            .with_stated_money()
            .answer(CLARIFICATION, r#""budget 2 USD""#)
    };
    let core = compile(&stated()).unwrap();
    let unseated = compile_with_cognition(&stated(), Cognition::<NoProvider>::default())
        .await
        .unwrap();
    assert_eq!(outcome_document(&unseated), outcome_document(&core));
    assert_eq!(core.status, CompileStatus::Incomplete, "{core:#?}");
    assert!(core.candidate.is_none(), "{core:#?}");
    assert_eq!(keys(&core), [CLARIFICATION], "{core:#?}");
    assert_eq!(core.questions[0].label, ASKED_AGAIN);
    let decision = core
        .provenance
        .decision
        .as_ref()
        .expect("a decision record");
    assert_eq!(decision["money"]["directives"][0]["text"], "budget 2 USD");
    assert_eq!(read_sha(&core), &intent_sha256("budget 2 USD"));
    let provider = Provider::new(plan());
    let named = stated().with_authoring_policy(policy());
    let with_seat = compile_with_provider(&named, &provider).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0, "{with_seat:#?}");
    assert!(with_seat.candidate.is_none(), "{with_seat:#?}");
}

/// Words that state nothing but a ceiling, punctuation and brackets aside, ask for the work on
/// every door, given directly (stated or admitted) or as a replacement, with a seat named too:
/// the seats' door hands words with no letter and no digit to the core, so no seat is sent a
/// request with no words.
#[tokio::test]
async fn words_that_state_only_a_ceiling_ask_for_the_work_on_every_door() {
    for ceiling in ["budget 2 USD", "Budget: 2 USD.", "(budget 2 USD)"] {
        let spans: Vec<_> = nika_compile::money::directives(ceiling)
            .unwrap()
            .found
            .into_iter()
            .map(|d| d.span)
            .collect();
        let answered = CompileRequest::create(FREE)
            .with_stated_money()
            .answer(CLARIFICATION, json!(ceiling).to_string());
        for (door, request) in [
            (
                "stated",
                CompileRequest::create(ceiling).with_stated_money(),
            ),
            (
                "admitted",
                CompileRequest::create(ceiling).with_admitted_money(spans),
            ),
            ("replacement", answered),
        ] {
            let door = format!("{door} `{ceiling}`");
            let core = compile(&request).unwrap();
            assert!(core.candidate.is_none(), "{door}: {core:#?}");
            assert_eq!(keys(&core), [CLARIFICATION], "{door}: {core:#?}");
            assert_eq!(core.questions[0].label, ASKED_AGAIN, "{door}");
            let unseated = compile_with_cognition(&request, Cognition::<NoProvider>::default())
                .await
                .unwrap();
            assert_eq!(
                outcome_document(&unseated),
                outcome_document(&core),
                "{door}"
            );
            let provider = Provider::new(plan());
            let named = request.clone().with_authoring_policy(policy());
            let with_seat = compile_with_provider(&named, &provider).await.unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 0, "{door}");
            assert_eq!(keys(&with_seat), [CLARIFICATION], "{door}: {with_seat:#?}");
            assert_eq!(with_seat.questions[0].label, ASKED_AGAIN, "{door}");
            assert!(with_seat.candidate.is_none(), "{door}");
        }
    }
}

/// An expression island in the answer is refused by the answer law of every literal: the
/// replacement is asked for again, nothing is read and no candidate is produced.
#[test]
fn an_expression_island_in_the_answer_is_refused_and_asked_again() {
    let island = json!("Read ./a.md and write ${{ inputs.x }} to ./b.md").to_string();
    let out = compile(&CompileRequest::create(FREE).answer(CLARIFICATION, island)).unwrap();
    assert_eq!(out.status, CompileStatus::Refused, "{out:#?}");
    assert!(out.candidate.is_none(), "{out:#?}");
    assert_eq!(keys(&out), [CLARIFICATION], "{out:#?}");
    assert_eq!(out.questions[0].label, ASKED_AGAIN);
    assert!(out.provenance.decision.is_none(), "nothing was read");
    let findings: Vec<_> = (out.diagnostics.iter())
        .map(|d| (d.kind, d.target.as_str()))
        .collect();
    assert_eq!(findings, [(DiagnosticKind::Refused, CLARIFICATION)]);
}

/// The library door with no seat is the core: the same document for every replacement round,
/// stated money included (the replacement's own directive, or the request's when the answer
/// replaces nothing), and the same identity, the words compiled.
#[tokio::test]
async fn the_no_seat_library_door_reads_the_replacement_as_compile_does() {
    let stated = |answer: &str| {
        CompileRequest::create(format!("{FREE}, budget 5 USD"))
            .with_stated_money()
            .answer(CLARIFICATION, answer)
    };
    let priced = format!("{REPLACEMENT}, budget 0 USD");
    let priced_answer = json!(priced).to_string();
    for request in [
        replaced(REPLACEMENT),
        with_model(replaced(REPLACEMENT)),
        replaced(STILL_FREE),
        CompileRequest::create(FREE).answer(CLARIFICATION, "42"),
        stated(&priced_answer),
        stated(r#""budget 2 USD""#),
        stated("42"),
        stated(r#""  ""#),
    ] {
        let core = compile(&request).unwrap();
        let door = compile_with_cognition(&request, Cognition::<NoProvider>::default())
            .await
            .unwrap();
        assert_eq!(
            outcome_document(&door),
            outcome_document(&core),
            "{core:#?}"
        );
    }
    let ready = compile_with_cognition(
        &with_model(replaced(REPLACEMENT)),
        Cognition::<NoProvider>::default(),
    )
    .await
    .unwrap();
    assert_eq!(ready.status, CompileStatus::Ready, "{ready:#?}");
    assert_eq!(read_sha(&ready), &intent_sha256(REPLACEMENT));
    // The money each door records, beside the identity of the words it compiled.
    let original = format!("{FREE}, budget 5 USD");
    for (answer, directive, words) in [
        (priced_answer.as_str(), "budget 0 USD", priced.as_str()),
        ("42", "budget 5 USD", original.as_str()),
        (r#""  ""#, "budget 5 USD", original.as_str()),
    ] {
        let door = compile_with_cognition(&stated(answer), Cognition::<NoProvider>::default())
            .await
            .unwrap();
        let decision = door
            .provenance
            .decision
            .as_ref()
            .expect("a decision record");
        assert_eq!(
            decision["money"]["directives"][0]["text"], directive,
            "{answer}: {decision:#}"
        );
        assert_eq!(read_sha(&door), &intent_sha256(words), "{answer}");
    }
}
