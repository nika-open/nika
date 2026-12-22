// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! What starts a run is recorded beside the workflow, and its judge is not asked for it (#2419):
//! « Every Monday, … » was recorded as the requested trigger, then the same words were judged
//! missing from the bytes, and a recurring request was held with no question left. The judge here
//! is the authoring model, as in the compile that ended there: a scripted double that finds the
//! recorded words missing whenever it is asked for them, and reads a state that keeps them apart.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Mutex;
use std::time::Duration;

use nika_compile::{AuthoringPolicy, CompileOutcome, CompileRequest, CompileStatus, NativeMode};
use nika_compile_cognition::{Cognition, compile_with_cognition};
use nika_kernel::ai::provider::{
    ContentBlock, InferRequest, InferResponse, ProviderError, ProviderInferDyn, ResponseFormat,
    StopReason, TokenUsage,
};
use serde_json::{Value, json};

/// The late invoices, their due dates read in the column `COLUMN` names.
const LATE: &str = r#"nika: late-invoices
const:
  source_path: "./in/invoices.csv"
  output_path: "./out/late.json"
  due_column: "COLUMN"
permits:
  tools: ["nika:read", "nika:convert", "nika:date", "nika:jq", "nika:write"]
  fs:
    read: ["./in/invoices.csv"]
    write: ["./out/late.json"]
tasks:
  source:
    invoke: { tool: "nika:read", args: { path: "${{ const.source_path }}" } }
  invoices:
    with: { text: "${{ tasks.source.output }}" }
    invoke: { tool: "nika:convert", args: { input: "${{ with.text }}", from: csv, to: json } }
  now:
    invoke: { tool: "nika:date", args: { op: now } }
  late:
    with: { rows: "${{ tasks.invoices.output }}", now: "${{ tasks.now.output }}", due: "${{ const.due_column }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { rows: "${{ with.rows }}", now: "${{ with.now }}", due: "${{ with.due }}" }
        expression: "(.now | fromdateiso8601) as $now | .due as $due | [.rows[] | select(($now - (.[$due] + \"T00:00:00Z\" | fromdateiso8601)) > 5 * 86400)] | tojson"
  save:
    with: { late: "${{ tasks.late.output }}" }
    invoke: { tool: "nika:write", args: { path: "${{ const.output_path }}", content: "${{ with.late }}" } }
"#;

const ENGLISH: &str =
    "read ./in/invoices.csv and write the invoices more than 5 days late to ./out/late.json";
const FRENCH: &str = "lis ./in/invoices.csv et écris les factures avec plus de 5 jours de retard dans ./out/late.json";

/// What starts a run, in the words of a request, and the work it then asks: a schedule and an
/// event, in English and in French.
const STARTED: [(&str, &str); 4] = [
    ("Every Monday", ENGLISH),
    ("Chaque lundi", FRENCH),
    ("Every time a payment arrives", ENGLISH),
    ("Dès qu’un paiement arrive", FRENCH),
];

/// The words as the compiler reads them, and shows them to its judge: a typographic apostrophe
/// is a plain one.
fn plain(said: &str) -> String {
    said.replace('\u{2019}', "'")
}

/// The seat that authors [`LATE`] once, then judges it. Asked of the whole request it answers
/// `unfaithful`, unless `convinced` and shown the words kept outside the bytes. Asked of one part
/// it finds missing the parts that hold `missing`, which no task then performs (`omitted`).
struct Seat {
    column: &'static str,
    convinced: bool,
    missing: &'static str,
    /// The clause each part question asked, the options of each question and its instructions.
    parts: Mutex<Vec<String>>,
    options: Mutex<Vec<Vec<String>>>,
    asked: Mutex<Vec<(Value, String)>>,
}

impl Seat {
    fn new(column: &'static str, convinced: bool, missing: &'static str) -> Self {
        Self {
            column,
            convinced,
            missing,
            parts: Mutex::new(Vec::new()),
            options: Mutex::new(Vec::new()),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn written(&self) -> String {
        let questions = if self.column.is_empty() {
            json!([{"key": "const.due_column", "label": "Which column holds the due date?",
                "answer_type": "text", "why": "The request does not say."}])
        } else {
            json!([])
        };
        json!({"candidate": LATE.replace("COLUMN", self.column), "candidate_lines": [],
            "operations": [], "questions": questions, "gaps": [], "notes": "scripted",
            "resolutions": []})
        .to_string()
    }

    fn judged(&self, state: &Value, said: &str, keys: &[String]) -> &'static str {
        let offered = |key: &str| keys.iter().any(|offered| offered == key);
        self.options.lock().unwrap().push(keys.to_vec());
        self.asked
            .lock()
            .unwrap()
            .push((state.clone(), said.to_owned()));
        let clause = state["clause"]["text"].as_str().unwrap_or_default();
        if offered("unfaithful") {
            let told = state["kept_outside"]["words"].is_string();
            if self.convinced && told {
                "faithful"
            } else {
                "unfaithful"
            }
        } else if offered("only_requested") {
            "only_requested"
        } else if offered("unlocated") {
            "unlocated"
        } else if offered("omitted") {
            "omitted"
        } else {
            self.parts.lock().unwrap().push(clause.to_owned());
            if clause.contains(&plain(self.missing)) {
                "missing"
            } else {
                "carried"
            }
        }
    }

    fn parts(&self) -> Vec<String> {
        self.parts.lock().unwrap().clone()
    }
}

impl ProviderInferDyn for Seat {
    async fn infer(&self, request: InferRequest) -> Result<InferResponse, ProviderError> {
        let ResponseFormat::JsonSchema(schema) = &request.response_format else {
            panic!("a structured answer was expected");
        };
        let text = if schema["properties"]["operations"].is_object() {
            self.written()
        } else {
            let said: String = (request.messages.iter())
                .flat_map(|message| message.content.iter())
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            let (before, rest) = said.split_once("STATE:\n").expect("a judged state");
            let shown = rest.split("\n\nOPTIONS:").next().unwrap();
            let state: Value = serde_json::from_str(shown).expect("the state is JSON");
            let keys: Vec<String> =
                serde_json::from_value(schema["properties"]["choice"]["enum"].clone()).unwrap();
            json!({"choice": self.judged(&state, before, &keys)}).to_string()
        };
        Ok(InferResponse::new(
            vec![ContentBlock::Text { text }],
            TokenUsage::new(10, 5),
            StopReason::EndTurn,
        ))
    }
}

/// `request` compiled to its end by `seat`: its first round, or the round that answers which
/// column holds the due date when the seat asked it.
async fn compiled(intent: &str, seat: &Seat) -> CompileOutcome {
    let policy = AuthoringPolicy::new("mock/authoring", 8192, Duration::from_secs(5))
        .with_native(NativeMode::Escalate)
        .with_repairs(0);
    let request = CompileRequest::create(intent).with_authoring_policy(policy);
    let cognition = || Cognition {
        provider: Some(seat),
        seat: None,
    };
    let first = compile_with_cognition(&request, cognition()).await.unwrap();
    if !seat.column.is_empty() {
        return first;
    }
    let keys: Vec<&str> = first.questions.iter().map(|q| q.key.as_str()).collect();
    assert!(
        keys.contains(&"const.due_column"),
        "{:#?}",
        first.diagnostics
    );
    assert!(seat.asked.lock().unwrap().is_empty(), "nothing is judged");
    let answered = request
        .with_plan(first.provenance.plan.expect("the record"))
        .answer("const.due_column", r#""due""#);
    compile_with_cognition(&answered, cognition())
        .await
        .unwrap()
}

/// The findings that say what the judge did not find in the bytes.
fn found(out: &CompileOutcome) -> String {
    (out.diagnostics.iter())
        .filter(|d| d.target == "semantic_verification")
        .map(|d| d.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The judge that finds the words of the trigger missing from the bytes is not asked for them,
/// in the round that authored the workflow nor in the one that answers its question: the state it
/// reads the whole request with names those words and says why they are kept apart.
#[tokio::test]
async fn what_starts_a_run_is_kept_outside_the_judgment_in_both_rounds() {
    for (starts, work) in STARTED {
        for column in ["due", ""] {
            let intent = format!("{starts}, {work}.");
            let seat = Seat::new(column, true, starts);
            let out = compiled(&intent, &seat).await;
            let trigger = out.requested_trigger.as_ref().expect("a recorded trigger");
            let words = trigger.source_hint.clone().unwrap();
            assert_eq!(words, plain(starts).to_lowercase());
            assert_eq!(
                out.status,
                CompileStatus::Ready,
                "{intent}: {}",
                found(&out)
            );
            let asked = seat.asked.lock().unwrap();
            let (state, said) = asked.first().expect("the whole request was judged");
            assert_eq!(state["request"], plain(&intent));
            assert_eq!(state["kept_outside"]["words"], words);
            let why = state["kept_outside"]["why"].as_str().unwrap();
            assert!(why.contains("requested_trigger"), "{why}");
            assert!(said.contains("Only those words are set aside."), "{said}");
        }
    }
}

/// A judge that keeps doubting the whole request is asked for its work and never for its trigger,
/// not even where its doubt is, and nothing is accepted for it: the workflow stays held.
#[tokio::test]
async fn a_doubt_that_names_no_work_still_holds_the_workflow() {
    for (starts, work) in STARTED {
        let intent = format!("{starts}, {work}.");
        let seat = Seat::new("", false, starts);
        let out = compiled(&intent, &seat).await;
        assert_eq!(seat.parts(), [work], "{intent}");
        assert_eq!(out.status, CompileStatus::Incomplete, "{intent}");
        assert!(!found(&out).contains(&plain(starts)), "{}", found(&out));
        let options = seat.options.lock().unwrap();
        let doubt = (options.iter())
            .find(|keys| keys.iter().any(|key| key == "unlocated"))
            .expect("asked where its doubt is");
        assert!(!doubt.contains(&"part-0".to_owned()), "{doubt:?}");
        assert!(doubt.contains(&"part-1".to_owned()), "{doubt:?}");
        let decision = out.provenance.decision.as_ref().unwrap();
        let fact = &decision["semantic_verification"][0]["engine"][0];
        assert_eq!(fact["settled"], "beside_candidate", "{decision:#}");
        assert_eq!(fact["clause"]["text"], plain(starts));
    }
}

/// The dates the work reads are no trigger, even when they fall on its day: a workflow that
/// ignores them is refused, and the refusal names them.
#[tokio::test]
async fn a_workflow_that_ignores_its_date_window_is_still_refused() {
    for (starts, work, window) in [
        (
            "Every Monday",
            ENGLISH,
            "keep only the ones due in the week of this Monday",
        ),
        (
            "Chaque lundi",
            FRENCH,
            "garde seulement celles dues dans la semaine de ce lundi",
        ),
    ] {
        let intent = format!("{starts}, {work}, {window}.");
        let seat = Seat::new("", false, window);
        let out = compiled(&intent, &seat).await;
        assert_eq!(seat.parts(), [work, window], "{intent}");
        assert_eq!(out.status, CompileStatus::Incomplete, "{intent}");
        assert!(found(&out).contains(window), "{}", found(&out));
    }
}

/// Words that start no run stay asked as they were: a condition on what the work computes is
/// recorded as an event, yet the program owes it, and a request that states no trigger is told
/// nothing.
#[tokio::test]
async fn words_that_also_name_work_are_asked_as_before() {
    for (opening, recorded) in [("Dès que le total dépasse le plafond", true), ("", false)] {
        let intent = if opening.is_empty() {
            format!("{FRENCH}.")
        } else {
            format!("{opening}, {FRENCH}.")
        };
        let seat = Seat::new("", false, "le plafond");
        let out = compiled(&intent, &seat).await;
        assert_eq!(out.requested_trigger.is_some(), recorded, "{intent}");
        assert_eq!(out.status, CompileStatus::Incomplete, "{intent}");
        assert_eq!(found(&out).contains("le plafond"), recorded, "{intent}");
        let asked = seat.asked.lock().unwrap();
        assert!(!asked.is_empty(), "{intent}");
        for (state, said) in asked.iter() {
            assert!(state.get("kept_outside").is_none(), "{intent}");
            assert!(!said.contains("kept_outside"), "{intent}");
        }
    }
}
