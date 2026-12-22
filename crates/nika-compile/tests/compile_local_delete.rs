// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A stated delete of files on this machine has no endpoint: the deterministic door hands the
//! request to an author, who writes it with `nika:remove_file`, instead of asking which HTTPS
//! endpoint accepts « them ». A delete of something held elsewhere keeps its question.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use nika_compile::{CompileOutcome, CompileRequest, DiagnosticKind, Strategy, compile};

fn compiled(intent: &str) -> (CompileOutcome, Vec<String>) {
    let out = compile(&CompileRequest::create(intent)).expect("compile");
    let keys = out.questions.iter().map(|q| q.key.clone()).collect();
    (out, keys)
}

#[test]
fn a_local_delete_is_never_asked_for_an_endpoint() {
    for (intent, clause) in [
        (
            "Find the empty files in ./in/scratch and delete them after I say yes.",
            "`delete them`",
        ),
        (
            "Find the empty files in ./in/scratch and delete them.",
            "`delete them`",
        ),
    ] {
        let (out, keys) = compiled(intent);
        assert!(!keys.iter().any(|k| k.contains("endpoint")), "{keys:?}");
        assert_ne!(out.provenance.strategy, Some(Strategy::Hot), "{out:#?}");
        let said = (out.diagnostics.iter())
            .find(|d| d.kind == DiagnosticKind::Unknown && d.target == "intent")
            .expect(intent);
        for named in [clause, "files of this machine", "--authoring-model"] {
            assert!(said.message.contains(named), "{}", said.message);
        }
    }
}

#[test]
fn a_delete_held_elsewhere_still_asks_its_endpoint() {
    for intent in [
        "Read ./in/ids.csv and delete each customer from the CRM after I say yes.",
        "Read ./in/ids.csv and delete them from the CRM after I say yes.",
    ] {
        let (out, keys) = compiled(intent);
        assert_eq!(out.provenance.strategy, Some(Strategy::Hot), "{out:#?}");
        assert!(
            keys.contains(&"const.delete_endpoint".to_owned()),
            "{keys:?}"
        );
    }
}

/// A delete the assembler writes itself runs only as the person decides: asked once, held on a
/// gate or run without asking by explicit answer, and any other answer keeps the question.
#[test]
fn a_delete_no_one_approves_asks_before_it_is_written() {
    const KEY: &str = "effect.delete.approval";
    let intent = "Read ./in/ids.csv and delete them from the CRM.";
    let (out, keys) = compiled(intent);
    assert!(keys.contains(&KEY.to_owned()), "{keys:?}");
    assert!(out.candidate.is_none());
    let asked = out.questions.iter().find(|q| q.key == KEY).expect(KEY);
    assert_eq!(
        asked.label,
        "Before it removes what « delete them from the CRM » names: ask you each time, or remove by itself?"
    );
    let answered = |word: &str| {
        let mut request = CompileRequest::create(intent);
        let answers = [
            (KEY, format!("\"{word}\"")),
            (
                "const.delete_endpoint",
                "\"https://crm.acme.test/customers\"".to_owned(),
            ),
        ];
        request
            .answers
            .extend(answers.map(|(key, answer)| (key.to_owned(), answer)));
        compile(&request).expect("compile")
    };
    for (word, gated) in [("human_first", true), ("automatic", false)] {
        let candidate = answered(word).candidate.expect(word);
        assert_eq!(candidate.contains("nika:prompt"), gated, "{candidate}");
    }
    let refused = answered("later");
    assert!(
        refused.questions.iter().any(|q| q.key == KEY),
        "{refused:#?}"
    );
    assert!(refused.candidate.is_none());
}

/// A send the assembler writes itself asks one question, whatever the request says of asking and in
/// any language: where it goes, and the two answers it takes. An answer given with the request
/// leaves nothing to ask.
#[test]
fn a_send_no_one_approves_asks_before_it_is_written() {
    const KEY: &str = "effect.send.approval";
    for intent in [
        "Read ./in/report.md and send it to https://hooks.acme.test/x.",
        "Read ./in/report.md and send it to https://hooks.acme.test/x with my approval.",
        "Read ./in/report.md and post it to https://hooks.acme.test/x on my signal.",
        "Lis ./in/report.md et envoie-le à https://hooks.acme.test/x à mon signal.",
        "Lee ./in/report.md y envíalo a https://hooks.acme.test/x con el visto bueno de Marta.",
    ] {
        let (out, keys) = compiled(intent);
        assert_eq!(keys, [KEY], "{out:#?}");
        assert!(out.candidate.is_none());
        let asked = &out.questions[0];
        assert_eq!(
            asked.label,
            "Before it sends to `https://hooks.acme.test/x`: ask you each time, or send by itself?"
        );
        assert_eq!(asked.why, "What is sent cannot be taken back.");
        for (word, gated) in [("human_first", true), ("automatic", false)] {
            assert!(asked.options.iter().any(|offer| offer.key == word));
            let request = CompileRequest::create(intent).answer(KEY, format!("\"{word}\""));
            let out = compile(&request).expect("compile");
            assert!(out.questions.is_empty(), "{out:#?}");
            let candidate = out.candidate.expect(word);
            assert_eq!(candidate.contains("nika:prompt"), gated, "{candidate}");
        }
    }
}

/// A request that states its approval is gated as it says, with nothing to ask.
#[test]
fn a_send_a_person_approves_asks_nothing() {
    let (out, keys) = compiled(
        "Read ./in/report.md and send it to https://hooks.acme.test/x, but ask me before sending.",
    );
    assert!(keys.is_empty(), "{keys:?}");
    assert!(
        out.candidate
            .is_some_and(|candidate| candidate.contains("nika:prompt")),
        "gated"
    );
}

/// Several sends to one place ask one question that says it once; two places are both said.
#[test]
fn several_sends_ask_one_question() {
    let intent = "Read ./in/report.md and post it to https://hooks.acme.test/x and send it to https://hooks.acme.test/y.";
    let (out, keys) = compiled(intent);
    assert_eq!(keys, ["effect.send.approval"], "{out:#?}");
    assert_eq!(
        out.questions[0].label,
        "Before it sends to `https://hooks.acme.test/x` and to `https://hooks.acme.test/y`: ask you each time, or send by itself?"
    );
}
