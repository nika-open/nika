// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Standing consent at the gate: a confirm gate a person would be asked
//! takes its decision from the record the run was handed, attests the reuse
//! beside the decision, and counts it like any approval. A supplied answer,
//! a `default:`, another mode and a resumed run never ask the record.

use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::approval::standing::{
    StandingAdmission, StandingConsent, StandingHit, StandingQuery, admission_fields,
};

/// A confirm gate after a task the resume replays, and an effect the answer
/// unleashes (tested affirmatively, as the consent law asks).
const CONFIRM_AFTER_PREP_WF: &str = "nika: gated\npermits: { exec: [\"echo\"], tools: [\"nika:prompt\"] }\ntasks:\n  prep:\n    exec: { command: [\"echo\", \"ready\"] }\n  ask:\n    after: { prep: success }\n    with: { state: \"${{ tasks.prep.output }}\" }\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"ship ${{ with.state }}?\" }\n  finish:\n    with: { go: \"${{ tasks.ask.output }}\" }\n    when: \"${{ with.go == true }}\"\n    exec: { command: [\"echo\", \"done\"] }\n";

/// A lookup that counts its calls, remembers the shown hash it was asked
/// with, and answers `hit` for every gate.
struct Recorded {
    calls: Arc<AtomicUsize>,
    shown: Arc<Mutex<Vec<(String, String)>>>,
    consent: StandingConsent,
}

fn recorded(hit: Option<StandingHit>) -> Recorded {
    let calls = Arc::new(AtomicUsize::new(0));
    let shown = Arc::new(Mutex::new(Vec::new()));
    let (counted, asked) = (Arc::clone(&calls), Arc::clone(&shown));
    let consent = StandingConsent::new(Arc::new(move |query: &StandingQuery| {
        counted.fetch_add(1, Ordering::SeqCst);
        asked
            .lock()
            .expect("the lookup's own lock")
            .push((query.step.clone(), query.shown_hash.clone()));
        hit.clone()
    }));
    Recorded {
        calls,
        shown,
        consent,
    }
}

fn record_hit(expires_in_seconds: Option<u64>) -> StandingHit {
    StandingHit::new(
        "rec-0123456789abcdef",
        "world-feedface",
        expires_in_seconds,
        "writes_inside",
    )
}

fn seams(tool: Vec<ToolResult>, answers: BTreeMap<String, Value>) -> Seams {
    Seams {
        shell: vec![],
        tool,
        pause: true,
        plan: None,
        answers,
        paused: None,
    }
}

fn affirmed() -> ToolResult {
    ToolResult::success("tc", "true").with_structured(Value::Bool(true))
}

/// The reads of a run held to a record whose inventory is empty.
fn held_world() -> nika_builtin::StandingWorld {
    nika_builtin::StandingWorld::enforce(
        std::env::temp_dir(),
        &["./never/**".to_owned()],
        nika_builtin::Inventory::new(),
        Vec::<String>::new(),
    )
    .expect("a reach this build judges")
}

fn with_standing(consent: &StandingConsent) -> Composed {
    Composed {
        standing: Some(consent.clone()),
        world: Some(held_world()),
        ..Composed::default()
    }
}

/// The `consent_reused` frames of a sink, in order.
fn reuses(sink: &VecSink) -> Vec<&nika_event::Event> {
    sink.events()
        .iter()
        .filter(|e| e.kind == EventKind::ConsentReused)
        .collect()
}

fn int_field(event: &nika_event::Event, key: &str) -> Option<i64> {
    event
        .fields
        .iter()
        .find(|kv| kv.key == key)
        .and_then(|kv| match &kv.value {
            FieldValue::Int(n) => Some(*n),
            _ => None,
        })
}

#[tokio::test]
async fn a_record_decides_the_gate_and_the_reuse_is_attested_beside_it() {
    let lookup = recorded(Some(record_hit(Some(86_400))));
    let (outcome, sink, calls) = run_composed(
        ASK_WF,
        seams(vec![affirmed()], BTreeMap::new()),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(outcome.ok, "the record lets the gate through");
    assert!(outcome.paused.is_none(), "nobody was asked");
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);

    let ds = decisions(&sink);
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert_eq!(ds[0].task, "ask");
    assert_eq!(ds[0].decision, "allow");
    assert_eq!(ds[0].source, "standing");
    assert!(ds[0].digest.is_some(), "the run minted its own ticket");
    let asked = lookup.shown.lock().expect("lock").clone();
    assert_eq!(
        asked,
        vec![("ask".to_owned(), ds[0].shown_hash.clone())],
        "the record is asked with the hash of what the gate would show"
    );

    // The reuse frame follows the decision in the same chain.
    let events = sink.events();
    let decided = events
        .iter()
        .position(|e| e.kind == EventKind::ApprovalDecided)
        .expect("the decision frame");
    let reused = &events[decided + 1];
    assert_eq!(reused.kind, EventKind::ConsentReused);
    assert_eq!(str_field(reused, "task"), Some("ask"));
    assert_eq!(str_field(reused, "record"), Some("rec-0123456789abcdef"));
    assert_eq!(str_field(reused, "world_hash"), Some("world-feedface"));
    assert_eq!(
        str_field(reused, "shown_hash"),
        Some(ds[0].shown_hash.as_str())
    );
    assert_eq!(str_field(reused, "effect_level"), Some("writes_inside"));
    assert_eq!(str_field(reused, "expiry"), Some("set"));
    assert_eq!(int_field(reused, "expires_in_seconds"), Some(86_400));
    assert_eq!(reuses(&sink).len(), 1);

    // The record decided: the prompt was never dispatched, so no prompter
    // was asked.
    assert!(
        calls.iter().all(|c| c.name != "nika:prompt"),
        "no prompter is asked: {calls:?}"
    );
}

#[tokio::test]
async fn a_record_with_no_expiry_says_so() {
    let lookup = recorded(Some(record_hit(None)));
    let (outcome, sink, _calls) = run_composed(
        ASK_WF,
        seams(vec![affirmed()], BTreeMap::new()),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(outcome.ok);
    let found = reuses(&sink);
    assert_eq!(found.len(), 1);
    assert_eq!(str_field(found[0], "expiry"), Some("none"));
    assert_eq!(int_field(found[0], "expires_in_seconds"), None);
}

#[tokio::test]
async fn the_reuse_names_who_started_the_run_and_the_count_of_an_agents_record() {
    let lookup = recorded(Some(
        record_hit(None).with_started_by("agent").with_runs(3, 20),
    ));
    let (outcome, sink, _calls) = run_composed(
        ASK_WF,
        seams(vec![affirmed()], BTreeMap::new()),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(outcome.ok);
    let found = reuses(&sink);
    assert_eq!(found.len(), 1);
    assert_eq!(str_field(found[0], "started_by"), Some("agent"));
    assert_eq!(int_field(found[0], "runs_used"), Some(3));
    assert_eq!(int_field(found[0], "runs_limit"), Some(20));

    // A record that admits no agents writes who started the run and no count.
    let plain = recorded(Some(record_hit(None)));
    let (_, sink, _) = run_composed(
        ASK_WF,
        seams(vec![affirmed()], BTreeMap::new()),
        with_standing(&plain.consent),
    )
    .await;
    let found = reuses(&sink);
    assert_eq!(str_field(found[0], "started_by"), Some("operator"));
    assert_eq!(int_field(found[0], "runs_used"), None);
    assert_eq!(int_field(found[0], "runs_limit"), None);
}

#[test]
fn an_opening_frame_names_the_environment_an_agents_record_would_bind() {
    let fields = |admission: StandingAdmission| -> Vec<(&'static str, String)> {
        (admission_fields(&admission).into_iter())
            .map(|(key, value)| match value {
                FieldValue::String(text) => (key, text),
                other => (key, format!("{other:?}")),
            })
            .collect()
    };
    let bound = StandingAdmission::bound("w", "i", "flow.nika");
    assert!(
        !fields(bound.clone())
            .iter()
            .any(|(key, _)| *key == "standing_env")
    );
    let named = bound.with_env(vec!["HOME".to_owned(), "NIKA_X".to_owned()]);
    assert!(fields(named).contains(&("standing_env", "HOME,NIKA_X".to_owned())));
}

#[tokio::test]
async fn a_supplied_refusal_wins_over_a_record() {
    let lookup = recorded(Some(record_hit(Some(60))));
    let (outcome, sink, _calls) = run_composed(
        ASK_WF,
        seams(
            vec![ToolResult::success("tc", "false").with_structured(Value::Bool(false))],
            BTreeMap::from([("ask".to_owned(), Value::Bool(false))]),
        ),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(outcome.paused.is_none());
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "never asked");
    let ds = decisions(&sink);
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert_eq!(ds[0].decision, "deny");
    assert_eq!(ds[0].source, "cli");
    assert!(reuses(&sink).is_empty());
}

#[tokio::test]
async fn only_a_confirm_gate_with_no_answer_and_no_default_asks_a_record() {
    let cases = [
        (
            "nika: choice\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"choice\", message: \"which?\", choices: [\"a\", \"b\"] }\n",
            ToolResult::success("tc", "a"),
            "builtin",
        ),
        (
            "nika: input\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"input\", message: \"name?\" }\n",
            ToolResult::success("tc", "amel"),
            "builtin",
        ),
        (
            "nika: policy\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"ship?\", default: true }\n",
            affirmed(),
            "policy",
        ),
    ];
    for (yaml, played, source) in cases {
        let lookup = recorded(Some(record_hit(Some(60))));
        let (_outcome, sink, _calls) = run_composed(
            yaml,
            seams(vec![played], BTreeMap::new()),
            with_standing(&lookup.consent),
        )
        .await;
        assert_eq!(
            lookup.calls.load(Ordering::SeqCst),
            0,
            "{source}: never asked"
        );
        let ds = decisions(&sink);
        assert_eq!(ds.len(), 1, "{source}: {ds:?}");
        assert_eq!(ds[0].source, source);
        assert!(reuses(&sink).is_empty(), "{source}");
    }
}

#[tokio::test]
async fn a_gate_no_record_applies_to_is_asked_as_before() {
    let lookup = recorded(None);
    let (outcome, sink, _calls) = run_composed(
        ASK_WF,
        seams(vec![blocked_prompt()], BTreeMap::new()),
        with_standing(&lookup.consent),
    )
    .await;
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);
    assert!(outcome.paused.is_some(), "the gate asks");
    assert!(decisions(&sink).is_empty(), "nothing was decided");
    assert!(reuses(&sink).is_empty());
}

#[tokio::test]
async fn a_resumed_run_never_asks_a_record() {
    // Run A pauses at the gate, with no record.
    let (paused_outcome, sink_a) = run_gated(
        CONFIRM_AFTER_PREP_WF,
        Seams {
            shell: vec!["ready\n"],
            tool: vec![blocked_prompt()],
            pause: true,
            plan: None,
            answers: BTreeMap::new(),
            paused: None,
        },
    )
    .await;
    assert!(paused_outcome.paused.is_some());

    // Run B resumes that run with no answer: a record would apply, but the
    // tasks the resume replays may hold what an earlier world produced.
    let lookup = recorded(Some(record_hit(Some(60))));
    let (_outcome, sink_b, _calls) = run_composed(
        CONFIRM_AFTER_PREP_WF,
        Seams {
            shell: vec!["ready\n"],
            tool: vec![blocked_prompt()],
            pause: true,
            plan: Some(plan_from(&sink_a)),
            answers: BTreeMap::new(),
            paused: Some(paused_from(&sink_a)),
        },
        with_standing(&lookup.consent),
    )
    .await;
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "never asked");
    assert!(reuses(&sink_b).is_empty());
    assert!(
        decisions(&sink_b).iter().all(|d| d.source != "standing"),
        "no decision is taken from the record"
    );
}

#[tokio::test]
async fn a_run_with_a_resume_plan_alone_never_asks_a_record() {
    let (_paused, sink_a) = run_gated(
        CONFIRM_AFTER_PREP_WF,
        Seams {
            shell: vec!["ready\n"],
            tool: vec![blocked_prompt()],
            pause: true,
            plan: None,
            answers: BTreeMap::new(),
            paused: None,
        },
    )
    .await;
    let lookup = recorded(Some(record_hit(Some(60))));
    let (_outcome, sink_b, _calls) = run_composed(
        CONFIRM_AFTER_PREP_WF,
        Seams {
            shell: vec!["ready\n"],
            tool: vec![blocked_prompt()],
            pause: true,
            plan: Some(plan_from(&sink_a)),
            answers: BTreeMap::new(),
            paused: None,
        },
        with_standing(&lookup.consent),
    )
    .await;
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "never asked");
    assert!(reuses(&sink_b).is_empty());
}

#[tokio::test]
async fn a_gate_passed_on_a_record_counts_toward_the_five() {
    let mut yaml = String::from("nika: storm\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n");
    for i in 1..=6 {
        let after = if i == 1 {
            String::new()
        } else {
            format!("    after: {{ q{}: success }}\n", i - 1)
        };
        write!(
            yaml,
            "  q{i}:\n{after}    invoke:\n      tool: \"nika:prompt\"\n      args: {{ mode: \"confirm\", message: \"question {i}?\" }}\n"
        )
        .expect("writing to a String is infallible");
    }
    let lookup = recorded(Some(record_hit(Some(60))));
    let (outcome, sink, _calls) = run_composed(
        &yaml,
        seams((0..5).map(|_| affirmed()).collect(), BTreeMap::new()),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(!outcome.ok, "the sixth distinct mint halts");
    let error = outcome.records["q6"].error.as_ref().expect("the refusal");
    assert_eq!(error.code, APPROVAL_CODE);
    assert!(error.message.contains("approval.rate_limited"), "{error:?}");
    let ds = decisions(&sink);
    assert_eq!(ds.len(), 6, "{ds:?}");
    assert!(
        ds[..5]
            .iter()
            .all(|d| d.decision == "allow" && d.source == "standing")
    );
    assert_eq!(ds[5].source, "engine");
    assert_eq!(reuses(&sink).len(), 5, "one reuse per gate it let through");
}

/// Two confirm gates, the second after the first.
const TWO_GATES_WF: &str = "nika: two\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  q1:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"first?\" }\n  q2:\n    after: { q1: success }\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"second?\" }\n";

#[tokio::test]
async fn a_leg_whose_paused_ticket_was_consumed_never_asks_a_record() {
    // Run A pauses at the first gate: nothing succeeded, so the resume plan
    // of the next leg is empty.
    let (paused_outcome, sink_a) =
        run_gated(TWO_GATES_WF, seams(vec![blocked_prompt()], BTreeMap::new())).await;
    assert!(paused_outcome.paused.is_some());
    let plan = plan_from(&sink_a);
    assert!(plan.is_empty(), "no task succeeded before the pause");

    // Run B answers the first gate (its paused ticket is consumed there); the
    // second gate is still in a resumed leg.
    let lookup = recorded(Some(record_hit(Some(60))));
    let (_outcome, sink_b, _calls) = run_composed(
        TWO_GATES_WF,
        Seams {
            shell: vec![],
            tool: vec![affirmed(), blocked_prompt()],
            pause: true,
            plan: Some(plan),
            answers: BTreeMap::from([("q1".to_owned(), Value::Bool(true))]),
            paused: Some(paused_from(&sink_a)),
        },
        with_standing(&lookup.consent),
    )
    .await;
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "never asked");
    assert!(reuses(&sink_b).is_empty());
    assert!(decisions(&sink_b).iter().all(|d| d.source != "standing"));
}

#[tokio::test]
async fn a_leg_that_continues_a_recorded_trace_never_asks_a_record() {
    let lookup = recorded(Some(record_hit(Some(60))));
    let (outcome, sink, _calls) = run_composed(
        ASK_WF,
        seams(vec![blocked_prompt()], BTreeMap::new()),
        Composed {
            standing: Some(lookup.consent.clone()),
            resumed_from: Some("trace-of-the-first-leg".to_owned()),
            ..Composed::default()
        },
    )
    .await;
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "never asked");
    assert!(outcome.paused.is_some(), "the gate asks");
    assert!(reuses(&sink).is_empty());
}

#[tokio::test]
async fn a_record_decides_without_asking_the_prompter() {
    // An embedder's interactive prompter would answer no if it were asked:
    // the record decides, and it is never asked.
    let lookup = recorded(Some(record_hit(Some(60))));
    let (outcome, sink, calls) = run_composed(
        ASK_WF,
        seams(
            vec![ToolResult::success("tc", "false").with_structured(Value::Bool(false))],
            BTreeMap::new(),
        ),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(outcome.ok);
    assert!(calls.iter().all(|c| c.name != "nika:prompt"), "{calls:?}");
    let ds = decisions(&sink);
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert_eq!(ds[0].decision, "allow");
    assert_eq!(ds[0].source, "standing");
    assert_eq!(reuses(&sink).len(), 1);
}

#[tokio::test]
async fn a_leg_handed_an_empty_resume_plan_never_asks_a_record() {
    // A resumed leg whose journal named no run and in which nothing had
    // succeeded: an empty plan, no paused ticket, no trace it continues.
    let lookup = recorded(Some(record_hit(Some(60))));
    let (outcome, sink, _calls) = run_composed(
        ASK_WF,
        Seams {
            shell: vec![],
            tool: vec![blocked_prompt()],
            pause: true,
            plan: Some(ResumePlan::new()),
            answers: BTreeMap::new(),
            paused: None,
        },
        with_standing(&lookup.consent),
    )
    .await;
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "never asked");
    assert!(outcome.paused.is_some(), "the gate asks");
    assert!(reuses(&sink).is_empty());
}

#[test]
fn a_refusal_is_never_attested_as_a_records_decision() {
    let book = opened(ASK_WF, "nonce-refused");
    let yes = Value::Bool(true);
    let verdict = book.admit(
        "ask",
        "confirm",
        "shown-refused",
        1_000,
        Some(&yes),
        crate::approval::standing::SOURCE,
        Some("proceed?"),
    );
    assert!(matches!(verdict, Admit::Run { .. }));
    book.take_standing("ask", record_hit(Some(60)));
    let mut settle = resolved(Value::Bool(false));
    let attested = book
        .attest_outcome("ask", &mut settle, 1_000)
        .expect("attested");
    assert_eq!(attested.decision, "deny");
    assert_eq!(attested.source, "builtin");
    assert!(attested.standing.is_none());
}

#[test]
fn a_standing_decision_attests_the_ticket_the_run_minted() {
    let book = opened(ASK_WF, "nonce-standing");
    let yes = Value::Bool(true);
    let verdict = book.admit(
        "ask",
        "confirm",
        "shown-standing",
        1_000,
        Some(&yes),
        crate::approval::standing::SOURCE,
        Some("proceed?"),
    );
    assert!(matches!(verdict, Admit::Run { .. }));
    let hit = record_hit(Some(60));
    book.take_standing("ask", hit.clone());
    let minted = book.ticket_for("ask").expect("the run minted a ticket");
    let mut settle = resolved(Value::Bool(true));
    let attested = book
        .attest_outcome("ask", &mut settle, 1_000)
        .expect("attested");
    assert_eq!(attested.digest, minted.digest(), "the run's own ticket");
    assert_eq!(attested.source, "standing");
    assert_eq!(attested.decision, "allow");
    assert_eq!(attested.standing, Some(hit));
}

/// A record whose one held file reads otherwise than it holds, and one judged read of it
/// before any gate: the record no longer applies to this run.
async fn broken_world(name: &str) -> nika_builtin::StandingWorld {
    use nika_kernel::tool_executor::ToolExecuteDyn as _;
    let root = std::env::temp_dir().join(format!("nika-gate-world-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data")).expect("data");
    let root = root.canonicalize().expect("a canonical root");
    std::fs::write(root.join("data/notes.txt"), b"beta\n").expect("notes");
    let mut inventory = nika_builtin::Inventory::new();
    inventory.insert_bytes("data/notes.txt", b"alpha\n");
    let world = nika_builtin::StandingWorld::enforce(
        root.clone(),
        &["./data/**".to_owned()],
        inventory,
        Vec::<String>::new(),
    )
    .expect("a reach this build judges");
    let plane = nika_builtin::BuiltinDispatcher::new(
        Arc::new(nika_fs::AnchoredFs::new(root.clone())),
        Arc::new(nika_kernel_mock::MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(nika_builtin::NullEmitter::default()),
        Arc::new(nika_builtin::NonInteractive::default()),
        Arc::new(nika_builtin::NoWorkflow::default()),
    )
    .with_fs_boundary(nika_builtin::permits::FsBoundary::declared(
        vec![format!("{}/data/**", root.display())],
        Vec::new(),
    ))
    .with_standing_world(&world);
    let path = root.join("data/notes.txt").to_string_lossy().into_owned();
    let read = plane
        .execute(ToolCall::new(
            "t",
            "nika:read",
            serde_json::json!({ "path": path }),
        ))
        .await
        .expect("dispatches");
    assert!(
        !read.is_error,
        "before any gate a difference refuses nothing"
    );
    let _ = std::fs::remove_dir_all(&root);
    world
}

#[tokio::test]
async fn a_record_whose_reads_differed_before_the_gate_never_decides_it() {
    let lookup = recorded(Some(record_hit(Some(86_400))));
    let world = broken_world("broken").await;
    let composed = Composed {
        world: Some(world.clone()),
        ..with_standing(&lookup.consent)
    };
    let (outcome, sink, _) = run_composed(
        ASK_WF,
        seams(vec![blocked_prompt()], BTreeMap::new()),
        composed,
    )
    .await;
    assert!(
        outcome.paused.is_some(),
        "the gate asks as it would without a record"
    );
    assert!(reuses(&sink).is_empty(), "no reuse is attested");
    assert!(decisions(&sink).iter().all(|d| d.source != "standing"));
    assert!(!world.try_pass(), "the record stays dropped for this run");
}

#[tokio::test]
async fn a_record_whose_reads_agree_decides_the_gate_and_holds_the_rest_of_the_run() {
    let lookup = recorded(Some(record_hit(Some(86_400))));
    let world = held_world();
    let composed = Composed {
        world: Some(world.clone()),
        ..with_standing(&lookup.consent)
    };
    let (outcome, sink, _) =
        run_composed(ASK_WF, seams(vec![affirmed()], BTreeMap::new()), composed).await;
    assert!(
        outcome.ok && outcome.paused.is_none(),
        "the record lets the gate through"
    );
    assert_eq!(reuses(&sink).len(), 1);
    assert!(world.try_pass(), "passed: a later difference stops the run");
    // No record is ever granted from a run held to one: its end says nothing of its world.
    let end = (sink.events().iter())
        .find(|event| event.kind == EventKind::WorkflowCompleted)
        .expect("the run completed");
    assert!(
        (end.fields.iter()).all(|kv| kv.key != "reads_matched" && kv.key != "written_paths"),
        "{:?}",
        end.fields
    );
}

/// A gate with a cleanup attached is always asked: a record would settle it without the
/// cleanup its task owes.
#[tokio::test]
async fn a_record_decides_no_gate_that_has_a_cleanup() {
    let lookup = recorded(Some(record_hit(Some(86_400))));
    let cleaned = "nika: cleaned\npermits: { tools: [\"nika:prompt\", \"nika:uuid\"] }\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"go?\" }\n  tidy:\n    after: { ask: unwind }\n    invoke: { tool: \"nika:uuid\" }\n";
    let (outcome, sink, _) = run_composed(
        cleaned,
        seams(vec![blocked_prompt()], BTreeMap::new()),
        with_standing(&lookup.consent),
    )
    .await;
    assert!(outcome.paused.is_some(), "the gate asks");
    assert!(reuses(&sink).is_empty());
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 0, "no record is asked");
}

/// A record with no reads held to it, or with reads only witnessed, never decides a gate.
#[tokio::test]
async fn a_record_decides_no_gate_of_a_run_whose_reads_are_not_held_to_it() {
    let witness = nika_builtin::StandingWorld::witness(
        std::env::temp_dir(),
        &["./never/**".to_owned()],
        nika_builtin::Inventory::new(),
        |checksum| *checksum,
    )
    .expect("a reach this build judges");
    for world in [None, Some(witness)] {
        let witnessed = world.is_some();
        let lookup = recorded(Some(record_hit(Some(86_400))));
        let composed = Composed {
            world,
            ..with_standing(&lookup.consent)
        };
        let (outcome, sink, _) = run_composed(
            ASK_WF,
            seams(vec![blocked_prompt()], BTreeMap::new()),
            composed,
        )
        .await;
        assert!(outcome.paused.is_some(), "witnessed: {witnessed}");
        assert!(reuses(&sink).is_empty(), "witnessed: {witnessed}");
        assert!(decisions(&sink).iter().all(|d| d.source != "standing"));
    }
}
