// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run a standing consent record may later be granted from (spec 10, standing consent):
//! its opening frame names its world at admission; every terminal frame, a pause's included,
//! says whether every judged read agreed and which writes landed, with their keyed checksums;
//! an answer typed at the terminal ask is attested as such. A run with no standing world
//! journals none of it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use nika_kernel::tool_executor::ToolExecuteDyn as _;
use sha2::Digest as _;

use super::*;
use crate::approval::standing::{StandingAdmission, has_standing_gate};

fn affirmed() -> ToolResult {
    ToolResult::success("tc", "true").with_structured(Value::Bool(true))
}

fn seams(tool: Vec<ToolResult>) -> Seams {
    Seams {
        shell: vec![],
        tool,
        pause: true,
        plan: None,
        answers: BTreeMap::new(),
        paused: None,
    }
}

fn field<'a>(sink: &'a VecSink, kind: EventKind, key: &str) -> Option<&'a FieldValue> {
    let event = sink.events().iter().find(|e| e.kind == kind)?;
    event
        .fields
        .iter()
        .find(|kv| kv.key == key)
        .map(|kv| &kv.value)
}

fn terminal_field<'a>(sink: &'a VecSink, key: &str) -> Option<&'a FieldValue> {
    let last = sink.events().last().expect("a terminal frame");
    last.fields
        .iter()
        .find(|kv| kv.key == key)
        .map(|kv| &kv.value)
}

fn key(sum: &[u8; 32]) -> [u8; 32] {
    let mut keyed = *sum;
    for byte in &mut keyed {
        *byte ^= 0x3c;
    }
    keyed
}

/// A project root holding `data/notes.txt`, a witness over `data/**` that held it as
/// `admitted`, and a builtin plane over the same root that writes `data/**`.
fn project(name: &str, admitted: &[u8]) -> (PathBuf, nika_builtin::StandingWorld) {
    let root = std::env::temp_dir().join(format!("nika-witness-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data")).expect("data");
    let root = root.canonicalize().expect("a canonical root");
    std::fs::write(root.join("data/notes.txt"), b"beta\n").expect("notes");
    let mut inventory = nika_builtin::Inventory::new();
    inventory.insert_bytes("data/notes.txt", admitted);
    let world = nika_builtin::StandingWorld::witness(
        root.clone(),
        &["./data/**".to_owned()],
        inventory,
        key,
    )
    .expect("a reach this build judges");
    (root, world)
}

async fn builtin(
    root: &Path,
    world: &nika_builtin::StandingWorld,
    tool: &str,
    args: Value,
) -> bool {
    let data = format!("{}/data/**", root.display());
    let plane = nika_builtin::BuiltinDispatcher::new(
        Arc::new(nika_fs::AnchoredFs::new(root.to_path_buf())),
        Arc::new(nika_kernel_mock::MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(nika_builtin::NullEmitter::default()),
        Arc::new(nika_builtin::NonInteractive::default()),
        Arc::new(nika_builtin::NoWorkflow::default()),
    )
    .with_fs_boundary(nika_builtin::permits::FsBoundary::declared(
        vec![data.clone()],
        vec![data],
    ))
    .with_standing_world(world);
    !plane
        .execute(ToolCall::new("t", tool, args))
        .await
        .expect("dispatches")
        .is_error
}

#[tokio::test]
async fn a_witnessed_run_says_its_world_its_reads_and_its_landed_writes() {
    let (root, world) = project("writes", b"beta\n");
    let state = root.join("data/state.json").to_string_lossy().into_owned();
    let write = serde_json::json!({ "path": state, "content": "{}" });
    assert!(builtin(&root, &world, "nika:write", write).await);
    let composed = Composed {
        world: Some(world),
        admission: Some(StandingAdmission::bound(
            "static-digest",
            "sidecar-sha",
            "flows/g.nika",
        )),
        ..Composed::default()
    };
    let (outcome, sink, _) = run_composed(ASK_WF, seams(vec![affirmed()]), composed).await;
    assert!(outcome.ok, "the gate was answered yes");
    let started = EventKind::WorkflowStarted;
    assert_eq!(
        field(&sink, started, "standing_world"),
        Some(&FieldValue::String("static-digest".to_owned()))
    );
    assert_eq!(
        field(&sink, started, "standing_inventory"),
        Some(&FieldValue::String("sidecar-sha".to_owned()))
    );
    assert_eq!(
        field(&sink, started, "standing_workflow"),
        Some(&FieldValue::String("flows/g.nika".to_owned()))
    );
    assert_eq!(field(&sink, started, "standing_unavailable"), None);
    assert_eq!(
        field(&sink, EventKind::ApprovalDecided, "reads_matched"),
        None
    );
    assert_eq!(
        terminal_field(&sink, "reads_matched"),
        Some(&FieldValue::Bool(true))
    );
    let Some(FieldValue::String(written)) = terminal_field(&sink, "written_paths") else {
        panic!("the landed writes are named");
    };
    let written: serde_json::Map<String, Value> =
        serde_json::from_str(written).expect("a JSON object");
    let sha: [u8; 32] = sha2::Sha256::digest(b"{}").into();
    let hex = key(&sha).iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    assert_eq!(written.len(), 1);
    assert_eq!(written.get("data/state.json"), Some(&Value::String(hex)));
    let _ = std::fs::remove_dir_all(&root);
}

/// A read that differed refuses nothing and is said at the end of every leg, a pause's too.
#[tokio::test]
async fn a_leg_whose_reads_differed_says_so_at_its_end_even_when_it_pauses() {
    let (root, world) = project("differs", b"alpha\n");
    let notes = root.join("data/notes.txt").to_string_lossy().into_owned();
    let read = serde_json::json!({ "path": notes });
    assert!(
        builtin(&root, &world, "nika:read", read).await,
        "a witness refuses no read"
    );
    let composed = Composed {
        world: Some(world),
        admission: Some(StandingAdmission::bound(
            "static-digest",
            "sidecar-sha",
            "flows/g.nika",
        )),
        ..Composed::default()
    };
    let (outcome, sink, _) = run_composed(ASK_WF, seams(vec![blocked_prompt()]), composed).await;
    assert!(outcome.paused.is_some(), "the gate pauses as it would");
    assert_eq!(
        sink.events().last().map(|e| e.kind),
        Some(EventKind::WorkflowPaused)
    );
    assert_eq!(
        terminal_field(&sink, "reads_matched"),
        Some(&FieldValue::Bool(false))
    );
    assert_eq!(
        terminal_field(&sink, "written_paths"),
        Some(&FieldValue::String("{}".to_owned()))
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A failed leg and a cancelled one say it at their end too.
#[tokio::test]
async fn a_failed_or_cancelled_leg_says_its_reads_and_writes_at_its_end() {
    let failing = "nika: t\npermits: { exec: [\"echo\"], tools: [\"nika:prompt\"] }\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"proceed?\" }\n  boom:\n    exec: { command: [\"echo\", \"x\"] }\n";
    let (failed_root, failed_world) = project("failed", b"beta\n");
    let composed = Composed {
        world: Some(failed_world),
        admission: Some(StandingAdmission::bound(
            "static-digest",
            "sidecar-sha",
            "flows/g.nika",
        )),
        ..Composed::default()
    };
    let (_, sink, _) = run_composed(failing, seams(vec![affirmed()]), composed).await;
    assert_eq!(
        sink.events().last().map(|e| e.kind),
        Some(EventKind::WorkflowFailed)
    );
    assert_eq!(
        terminal_field(&sink, "reads_matched"),
        Some(&FieldValue::Bool(true))
    );
    assert_eq!(
        terminal_field(&sink, "written_paths"),
        Some(&FieldValue::String("{}".to_owned()))
    );
    let (cancelled_root, cancelled_world) = project("cancelled", b"beta\n");
    let cancel = nika_types::cancel::CancelCtx::new();
    cancel.cancel();
    let stopped = Composed {
        world: Some(cancelled_world),
        admission: Some(StandingAdmission::bound(
            "static-digest",
            "sidecar-sha",
            "flows/g.nika",
        )),
        cancel: Some(cancel),
        ..Composed::default()
    };
    let (_, sink, _) = run_composed(ASK_WF, seams(vec![affirmed()]), stopped).await;
    assert_eq!(
        sink.events().last().map(|e| e.kind),
        Some(EventKind::WorkflowCancelled)
    );
    assert_eq!(
        terminal_field(&sink, "reads_matched"),
        Some(&FieldValue::Bool(true))
    );
    assert_eq!(
        terminal_field(&sink, "written_paths"),
        Some(&FieldValue::String("{}".to_owned()))
    );
    let _ = std::fs::remove_dir_all(&failed_root);
    let _ = std::fs::remove_dir_all(&cancelled_root);
}

#[tokio::test]
async fn a_world_that_could_not_be_established_is_said_alone() {
    let composed = Composed {
        admission: Some(StandingAdmission::unavailable("bounds")),
        ..Composed::default()
    };
    let (outcome, sink, _) = run_composed(ASK_WF, seams(vec![affirmed()]), composed).await;
    assert!(outcome.ok);
    let started = EventKind::WorkflowStarted;
    assert_eq!(
        field(&sink, started, "standing_unavailable"),
        Some(&FieldValue::String("bounds".to_owned()))
    );
    assert_eq!(field(&sink, started, "standing_world"), None);
    assert_eq!(terminal_field(&sink, "reads_matched"), None);
    assert_eq!(terminal_field(&sink, "written_paths"), None);
}

#[tokio::test]
async fn a_run_with_no_standing_world_journals_none_of_it() {
    let (outcome, sink, _) =
        run_composed(ASK_WF, seams(vec![affirmed()]), Composed::default()).await;
    assert!(outcome.ok);
    for key in [
        "standing_world",
        "standing_inventory",
        "standing_unavailable",
    ] {
        assert_eq!(field(&sink, EventKind::WorkflowStarted, key), None, "{key}");
    }
    assert_eq!(terminal_field(&sink, "reads_matched"), None);
    assert_eq!(terminal_field(&sink, "written_paths"), None);
}

/// `answered: terminal` rides only an answer bound to the paused ticket on a leg the terminal
/// ask started; an answer supplied at launch, or a resume without the terminal, never has it.
#[tokio::test]
async fn only_an_answer_typed_at_the_terminal_ask_is_attested_as_such() {
    let (paused, first, _) =
        run_composed(ASK_WF, seams(vec![blocked_prompt()]), Composed::default()).await;
    assert!(paused.paused.is_some());
    let resumed = |terminal: bool| {
        let first = &first;
        async move {
            let seams = Seams {
                shell: vec![],
                tool: vec![affirmed()],
                pause: true,
                plan: Some(plan_from(first)),
                answers: BTreeMap::from([("ask".to_owned(), Value::Bool(true))]),
                paused: Some(paused_from(first)),
            };
            let composed = Composed {
                terminal,
                ..Composed::default()
            };
            run_composed(ASK_WF, seams, composed).await.1
        }
    };
    let answered = |sink: &VecSink| field(sink, EventKind::ApprovalDecided, "answered").cloned();
    let typed = resumed(true).await;
    assert_eq!(
        answered(&typed),
        Some(FieldValue::String("terminal".to_owned()))
    );
    assert_eq!(decisions(&typed)[0].source, "resume");
    assert_eq!(answered(&resumed(false).await), None, "a manual resume");
    let supplied = Seams {
        answers: BTreeMap::from([("ask".to_owned(), Value::Bool(true))]),
        ..seams(vec![affirmed()])
    };
    let composed = Composed {
        terminal: true,
        ..Composed::default()
    };
    let (_, launched, _) = run_composed(ASK_WF, supplied, composed).await;
    assert_eq!(decisions(&launched)[0].source, "cli");
    assert_eq!(answered(&launched), None, "an answer supplied at launch");
}

/// Only a direct confirm prompt outside a `for_each`, with no `default:`, is a gate a record
/// could stand for; a templated mode might be one.
#[test]
fn only_a_gate_a_record_could_stand_for_makes_a_workflow_grantable() {
    let gate = |args: &str| {
        format!(
            "nika: g\npermits: {{ tools: [\"nika:prompt\"] }}\ntasks:\n  ask:\n    invoke:\n      \
             tool: \"nika:prompt\"\n      args: {args}\n"
        )
    };
    assert!(has_standing_gate(&parsed(ASK_WF)));
    assert!(
        has_standing_gate(&parsed(&gate("{ message: \"go?\" }"))),
        "confirm by default"
    );
    assert!(!has_standing_gate(&parsed(&gate(
        "{ mode: \"confirm\", message: \"go?\", default: false }"
    ))));
    assert!(!has_standing_gate(&parsed(&gate(
        "{ mode: \"input\", message: \"name?\" }"
    ))));
    let none = "nika: n\npermits: { exec: [\"echo\"] }\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";
    assert!(!has_standing_gate(&parsed(none)), "no gate at all");
}
