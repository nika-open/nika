// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A duration that bounds a condition (« more than 5 days late », « depuis moins de 2 semaines »)
//! is no schedule: the person is never asked when the work runs. A cadence beside it is the
//! only one read, and a counted period (« every 5 days ») keeps its question.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use nika_compile::{CompileOutcome, CompileRequest, TriggerKind, compile, trigger_of};
use nika_compile_reader::lexicon;

fn compiled(intent: &str) -> CompileOutcome {
    compile(&CompileRequest::create(intent)).expect("compile")
}

/// The keys of the schedule questions an outcome asks.
fn schedule_questions(out: &CompileOutcome) -> Vec<&str> {
    (out.questions.iter())
        .map(|q| q.key.as_str())
        .filter(|key| key.starts_with("trigger."))
        .collect()
}

#[test]
fn a_condition_on_a_duration_asks_no_cadence() {
    for intent in [
        "For every invoice in ./in/invoices.csv that is more than 5 days late, write a reminder in ./out/reminders.md",
        "For each ticket of ./in/tickets.csv older than a week, write a reminder in ./out/reminders.md",
        "Pour chaque facture de ./in/factures.csv avec plus de 5 jours de retard, écris une relance dans ./out/relances.md",
        "Pour chaque commande de ./in/commandes.csv passée depuis moins de 2 semaines, écris une relance dans ./out/relances.md",
    ] {
        let out = compiled(intent);
        assert_eq!(schedule_questions(&out), Vec::<&str>::new(), "{intent}");
        let trigger = out.requested_trigger.as_ref().expect(intent);
        assert_ne!(trigger.kind, TriggerKind::Schedule, "{trigger:?}");
        assert_eq!((&trigger.cadence, &trigger.at), (&None, &None), "{intent}");
    }
}

/// The cadence is the clause the request opens with, and a phrase that holds both says one.
#[test]
fn a_cadence_beside_the_duration_is_kept_and_nothing_else() {
    for (intent, said) in [
        (
            "Every Monday, list the invoices of ./in/invoices.csv more than 5 days late in ./out/late.md",
            "every monday",
        ),
        (
            "Chaque lundi, liste les factures de ./in/factures.csv avec plus de 5 jours de retard dans ./out/retard.md",
            "chaque lundi",
        ),
    ] {
        let read = lexicon::read(intent).plan;
        assert_eq!(read.trigger.as_deref(), Some(said), "{intent}");
    }
    for (phrase, at) in [
        ("every monday", None),
        ("chaque lundi", None),
        ("every monday, the invoices more than 5 days late", None),
        (
            "chaque lundi, les factures avec plus de 5 jours de retard",
            None,
        ),
        (
            "every monday at 9:00 for the invoices more than 5 days late",
            Some("09:00"),
        ),
    ] {
        let trigger = trigger_of(phrase).expect(phrase);
        assert_eq!(trigger.kind, TriggerKind::Schedule, "{trigger:?}");
        assert_eq!(trigger.cadence.as_deref(), Some("weekly"), "{trigger:?}");
        assert_eq!(trigger.at.as_deref(), at, "{trigger:?}");
    }
}

#[test]
fn a_counted_period_keeps_its_question() {
    for intent in [
        "Every 5 days, copy ./in/a.md to ./out/a.md",
        "Tous les 5 jours, copie ./in/a.md dans ./out/a.md",
        // The days are counted inside the month the cadence names.
        "Every month on the last 3 days, copy ./in/a.md to ./out/a.md",
    ] {
        let out = compiled(intent);
        assert!(
            schedule_questions(&out).contains(&"trigger.cadence"),
            "{intent}: {out:#?}"
        );
    }
}
