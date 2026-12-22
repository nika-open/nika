// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one resume judgment, over journals written the way a run's sink
//! writes them: what proceeds, what it says on the way, and in what order.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nika_event::{Event, EventKind};
use nika_runtime::EventSink as _;
use nika_types::id::{EventId, ExecutionId, TraceId};
use nika_types::resource::{KeyValue, Value as FieldValue};
use nika_types::timestamp::Timestamp;

use super::*;

mod inputs;
mod unserved;

const ENGINE: &str = "9.9.9";
const HELLO: &str =
    "nika: hello\nmodel: mock/echo\ntasks:\n  greet:\n    infer:\n      prompt: hi\n";
const BRIEF: &str =
    "nika: compose-brief\nmodel: mock/echo\ntasks:\n  draft:\n    infer:\n      prompt: hi\n";

fn parsed(source: &str) -> RawWorkflow {
    nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("a valid fixture")
}

fn text(value: &str) -> FieldValue {
    FieldValue::String(value.to_owned())
}

/// A boot manifest naming `workflow`, the hash of `source` and `engine`.
fn boot(workflow: &str, source: &str, engine: &str) -> Event {
    Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(0),
        EventKind::WorkflowStarted,
    )
    .with_field(KeyValue::new("workflow", text(workflow)))
    .with_field(KeyValue::new(
        "workflow_sha256",
        text(&nika_event::source_id::sha256_hex(source.as_bytes())),
    ))
    .with_field(KeyValue::new("engine_version", text(engine)))
}

fn scheduled(task: &str) -> Event {
    Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(1),
        EventKind::TaskScheduled,
    )
    .with_field(KeyValue::new("task", text(task)))
}

/// A chained journal holding `events`, written as a run's sink writes it.
fn journal(dir: &Path, events: &[Event]) -> PathBuf {
    let execution = ExecutionId::generate();
    let trace = TraceId::from(execution);
    let mut sink = crate::journal::TraceFileSink::new(dir).for_execution(execution, trace);
    for event in events {
        sink.emit(event.clone());
    }
    assert!(sink.error().is_none(), "the journal was written");
    crate::store::locate_trace(dir, &execution.to_string(), &trace.to_string())
        .expect("the journal is where a run leaves it")
}

/// Judge `ask` over the journal at `path`, keeping what it said.
fn judged(
    ask: &ResumeAsk<'_>,
    path: &Path,
) -> (Result<Continuation, ResumeRefusal>, Vec<ResumeNotice>) {
    let raw = std::fs::read_to_string(path).expect("the journal reads");
    let mut said = Vec::new();
    let result = continue_from(ask, &raw, &mut |notice| said.push(notice));
    (result, said)
}

#[test]
fn a_journal_of_this_workflow_and_engine_continues() {
    let dir = tempfile::tempdir().expect("dir");
    let path = journal(dir.path(), &[boot("hello", HELLO, ENGINE)]);
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    let (result, said) = judged(&ask, &path);
    let continuation = result.expect("it proceeds");
    assert!(continuation.plan.is_empty());
    assert!(continuation.unverified.is_none());
    assert_eq!(continuation.compat, None);
    assert_eq!(said, [ResumeNotice::NoKeys]);
}

/// A journal whose terminal frame settled a run refused because a guarded file changed
/// (`NIKA-1713`) does not continue; one of another workflow is refused as that first; a run
/// refused before any task ran, or failed otherwise, still folds.
#[test]
fn a_run_refused_for_a_changed_guarded_file_does_not_continue() {
    let terminal = |cause: &str, code: &str| {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(2),
            EventKind::WorkflowFailed,
        )
        .with_field(KeyValue::new("workflow", text("hello")))
        .with_field(KeyValue::new("status", text("failed")))
        .with_field(KeyValue::new("cause", text(cause)))
        .with_field(KeyValue::new("error_code", text(code)))
        .with_field(KeyValue::new("error_message", text(&format!("{code} · x"))))
    };
    let dir = tempfile::tempdir().expect("dir");
    let wf = parsed(HELLO);
    let refused = journal(
        dir.path(),
        &[
            boot("hello", HELLO, ENGINE),
            terminal("refused", "NIKA-1713"),
        ],
    );
    let label = refused.display().to_string();
    let ask = ResumeAsk::new(&refused, &label, &wf, HELLO, ENGINE);
    match judged(&ask, &refused).0 {
        Err(ResumeRefusal::Refused(_, message)) => assert_eq!(
            message,
            "this run was refused because a guarded file changed · review the change, then \
             start a new run"
        ),
        other => panic!("a refused run does not continue: {other:?}"),
    }
    let foreign = journal(
        dir.path(),
        &[
            boot("compose-brief", BRIEF, ENGINE),
            terminal("refused", "NIKA-1713"),
        ],
    );
    let label = foreign.display().to_string();
    let ask = ResumeAsk::new(&foreign, &label, &wf, HELLO, ENGINE);
    match judged(&ask, &foreign).0 {
        Err(ResumeRefusal::Refused(_, message)) => {
            assert!(message.contains("compose-brief"), "{message}");
        }
        other => panic!("another workflow refuses as that: {other:?}"),
    }
    for (cause, code) in [("refused", "NIKA-1708"), ("task_failed", "NIKA-EXEC-001")] {
        let other = tempfile::tempdir().expect("dir");
        let path = journal(
            other.path(),
            &[boot("hello", HELLO, ENGINE), terminal(cause, code)],
        );
        let label = path.display().to_string();
        let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
        assert!(judged(&ask, &path).0.is_ok(), "{cause} · {code} folds");
    }
}

/// A journal whose terminal frame settled a run a changed world stopped (`NIKA-SEC-010`
/// `approval.world_changed`) does not continue; another `NIKA-SEC-010` refusal still folds.
#[test]
fn a_run_stopped_for_a_changed_world_does_not_continue() {
    let terminal = |message: &str| {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(2),
            EventKind::WorkflowFailed,
        )
        .with_field(KeyValue::new("workflow", text("hello")))
        .with_field(KeyValue::new("status", text("failed")))
        .with_field(KeyValue::new("cause", text("refused")))
        .with_field(KeyValue::new("error_code", text("NIKA-SEC-010")))
        .with_field(KeyValue::new("error_message", text(message)))
    };
    let wf = parsed(HELLO);
    let dir = tempfile::tempdir().expect("dir");
    let stopped = journal(
        dir.path(),
        &[
            boot("hello", HELLO, ENGINE),
            terminal(
                "NIKA-SEC-010 · approval.world_changed · `data/notes.txt`: its bytes differ from \
                 the record's",
            ),
        ],
    );
    let label = stopped.display().to_string();
    let ask = ResumeAsk::new(&stopped, &label, &wf, HELLO, ENGINE);
    match judged(&ask, &stopped).0 {
        Err(ResumeRefusal::Refused(_, message)) => assert_eq!(
            message,
            "this run stopped because the world a standing consent record bound changed · \
             review the change, then start a new run"
        ),
        other => panic!("a run a changed world stopped does not continue: {other:?}"),
    }
    let other = tempfile::tempdir().expect("dir");
    let path = journal(
        other.path(),
        &[
            boot("hello", HELLO, ENGINE),
            terminal("NIKA-SEC-010 · approval.consumed · x"),
        ],
    );
    let label = path.display().to_string();
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    assert!(
        judged(&ask, &path).0.is_ok(),
        "another refusal of the code folds"
    );
}

#[test]
fn another_workflow_refuses_before_anything_is_said_of_it() {
    let dir = tempfile::tempdir().expect("dir");
    let path = journal(dir.path(), &[boot("compose-brief", BRIEF, ENGINE)]);
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let (result, said) = judged(&ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE), &path);
    match result {
        Err(ResumeRefusal::Refused(_, message)) => assert!(message.contains("compose-brief")),
        other => panic!("another workflow refuses: {other:?}"),
    }
    assert!(said.is_empty(), "{said:?}");
    // The same workflow whose file changed proceeds, and says so first.
    let path = journal(dir.path(), &[boot("hello", BRIEF, ENGINE)]);
    let label = path.display().to_string();
    let (result, said) = judged(&ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE), &path);
    assert!(result.is_ok());
    assert_eq!(said, [ResumeNotice::SourceChanged, ResumeNotice::NoKeys]);
}

#[test]
fn another_engine_refuses_unless_its_exact_version_is_declared() {
    let dir = tempfile::tempdir().expect("dir");
    let path = journal(dir.path(), &[boot("hello", HELLO, "0.1.0")]);
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    match judged(&ask, &path).0 {
        Err(ResumeRefusal::Refused(_, message)) => {
            assert!(
                message.contains("0.1.0") && message.contains(ENGINE),
                "{message}"
            );
        }
        other => panic!("another engine refuses: {other:?}"),
    }
    let (result, said) = judged(&ask.with_compat(Some("0.1.0")), &path);
    assert_eq!(result.expect("declared").compat.as_deref(), Some("0.1.0"));
    assert_eq!(
        said,
        [
            ResumeNotice::CrossVersion {
                recorded: "0.1.0".to_owned()
            },
            ResumeNotice::NoKeys
        ]
    );
}

#[test]
fn a_broken_chain_refuses_unless_waived_and_the_waiver_is_attested() {
    let dir = tempfile::tempdir().expect("dir");
    let path = journal(
        dir.path(),
        &[boot("hello", HELLO, ENGINE), scheduled("greet")],
    );
    // The same two lines in the other order: the chain no longer holds.
    let raw = std::fs::read_to_string(&path).expect("journal");
    let lines: Vec<&str> = raw.lines().collect();
    assert_eq!(lines.len(), 2, "{raw}");
    std::fs::write(&path, format!("{}\n{}\n", lines[1], lines[0])).expect("rewrite");
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    let (result, said) = judged(&ask, &path);
    assert!(
        matches!(result, Err(ResumeRefusal::BrokenChain { .. })),
        "{result:?}"
    );
    assert!(said.is_empty(), "{said:?}");
    let (result, said) = judged(&ask.waiving_a_broken_chain(true), &path);
    let continuation = result.expect("waived");
    assert!(matches!(
        continuation.unverified,
        Some(ResumeUnverified::Declared(_))
    ));
    assert!(
        matches!(said.first(), Some(ResumeNotice::BrokenChainWaived { .. })),
        "{said:?}"
    );
    assert_eq!(said.get(1), Some(&ResumeNotice::UnprotectedProject));
}

#[test]
fn a_journal_without_a_chain_is_trusted_unverified_or_refused_when_one_is_required() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("capture.ndjson");
    let line = serde_json::to_string(&boot("hello", HELLO, ENGINE)).expect("event json");
    std::fs::write(&path, format!("{line}\n")).expect("capture");
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    let (result, said) = judged(&ask, &path);
    assert!(matches!(
        result.expect("trusted unverified").unverified,
        Some(ResumeUnverified::Unchained(_))
    ));
    assert_eq!(
        said,
        [
            ResumeNotice::Unchained,
            ResumeNotice::UnprotectedProject,
            ResumeNotice::NoKeys
        ]
    );
    let (result, said) = judged(&ask.requiring_a_chain(), &path);
    assert!(
        matches!(result, Err(ResumeRefusal::Refused(..))),
        "{result:?}"
    );
    assert!(said.is_empty(), "{said:?}");
}

/// A frame of a kind this build does not read is said, and the frames after it still fold.
#[test]
fn a_resume_says_the_frames_it_skipped() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("capture.ndjson");
    let line = serde_json::to_string(&boot("hello", HELLO, ENGINE)).expect("event json");
    let mut later: serde_json::Value = serde_json::from_str(&line).expect("json");
    later["kind"] = serde_json::Value::String("a_later_kind".to_owned());
    std::fs::write(&path, format!("{line}\n{later}\n")).expect("capture");
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    let (result, said) = judged(&ask, &path);
    result.expect("trusted unverified");
    assert!(
        said.contains(&ResumeNotice::Skipped {
            note: format!(
                "{label}: 1 frame(s) of a kind this build does not read were skipped (a_later_kind ×1)"
            )
        }),
        "{said:?}"
    );
}

#[test]
fn a_moved_access_lane_refuses_unless_the_resume_judges_none() {
    let dir = tempfile::tempdir().expect("dir");
    let manifest = boot("hello", HELLO, ENGINE).with_field(KeyValue::new(
        "access_plan",
        text(r#"[{"model":"mock/echo","access":"mock","chosen":"mock"}]"#),
    ));
    let path = journal(dir.path(), &[manifest]);
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let moved: BTreeMap<String, LaneCarry> = BTreeMap::from([(
        "mock/echo".to_owned(),
        ("openai".to_owned(), "api".to_owned()),
    )]);
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE);
    let (result, _) = judged(&ask.with_access(&moved, None), &path);
    assert!(
        matches!(result, Err(ResumeRefusal::AccessMoved(_))),
        "{result:?}"
    );
    assert!(
        judged(&ask, &path).0.is_ok(),
        "no access judged, none refused"
    );
}

#[test]
fn from_a_task_the_workflow_does_not_have_refuses() {
    let dir = tempfile::tempdir().expect("dir");
    let path = journal(dir.path(), &[boot("hello", HELLO, ENGINE)]);
    let (wf, label) = (parsed(HELLO), path.display().to_string());
    let ask = ResumeAsk::new(&path, &label, &wf, HELLO, ENGINE).from_task(Some("nowhere"));
    assert!(matches!(
        judged(&ask, &path).0,
        Err(ResumeRefusal::Refused(..))
    ));
}

/// A native binary copy: the read's record withholds the bytes it returned.
const COPY: &str = r#"nika: copy-bytes
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
  w:
    with: { b: "${{ tasks.r.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/page.bin", content: "${{ with.b }}" } }
"#;

/// The sha256 of the four bytes `00 ff 68 69`.
const FOUR_SHA: &str = "c2e3bc8f9da2ee3ce16154800840a917a9effdcbf1020f6346412903055afa51";

/// A journaled success of `task` with its resume identity and `output`.
fn completed(task: &str, output: &serde_json::Value) -> Event {
    use nika_runtime::resume::fields;
    Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(2),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new("task", text(task)))
    .with_field(KeyValue::new(fields::DEF_HASH, text(&"d".repeat(64))))
    .with_field(KeyValue::new(fields::INPUT_HASH, text(&"f".repeat(64))))
    .with_field(KeyValue::new(fields::OUTPUT, text(&output.to_string())))
}

/// A journaled success of `task` with no resume identity and no output, as a
/// run records one that a secret reached.
fn without_a_key(task: &str) -> Event {
    Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(2),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new("task", text(task)))
}

/// A record that withholds bytes is said for what it is, with its count,
/// whatever the plan keeps: beside the records a resume serves, beside a
/// record with no key, and when it leaves nothing to serve. A journal that
/// only holds such records is not said to carry no resume keys.
#[test]
fn a_record_that_withholds_bytes_is_said_with_its_count_whatever_the_plan_keeps() {
    let withheld = serde_json::json!({
        "bytes_base64": null,
        "bytes_withheld": {"len": 4, "sha256": FOUR_SHA},
        "len": 4,
    });
    let wf = parsed(COPY);
    let said_of = |events: &[Event]| {
        let dir = tempfile::tempdir().expect("dir");
        let path = journal(dir.path(), events);
        let label = path.display().to_string();
        let (result, said) = judged(&ResumeAsk::new(&path, &label, &wf, COPY, ENGINE), &path);
        let kept: Vec<String> = result.expect("it proceeds").plan.into_keys().collect();
        (kept, said)
    };
    let (read, write) = (
        completed("r", &withheld),
        completed("w", &serde_json::json!("./out/page.bin")),
    );
    // A record of the read with no key: a task that only reads runs again.
    let keyless = without_a_key("r");
    let boot = boot("copy-bytes", COPY, ENGINE);

    let (kept, said) = said_of(&[boot.clone(), read.clone(), write]);
    assert_eq!(kept, ["w"]);
    assert_eq!(said, [ResumeNotice::BytesWithheld { count: 1 }]);

    // The read alone (the write failed, or never ran): nothing to serve.
    let (kept, said) = said_of(&[boot.clone(), read.clone()]);
    assert!(kept.is_empty());
    assert_eq!(said, [ResumeNotice::BytesWithheld { count: 1 }]);

    // Beside a write with no key: nothing reads what it returned, so it is done.
    let (kept, said) = said_of(&[boot.clone(), without_a_key("w"), read]);
    assert_eq!(kept, ["w"]);
    assert!(
        matches!(&said[..], [
            ResumeNotice::BytesWithheld { count: 1 },
            ResumeNotice::DoneWithoutItsValue { note },
        ] if note.starts_with("`w` is done")),
        "{said:?}"
    );

    // No record withholds bytes: the notices are the ones they were.
    let (kept, said) = said_of(&[boot, keyless]);
    assert!(kept.is_empty());
    assert_eq!(said, [ResumeNotice::NoKeys]);
}

/// `--from` names every finished task it runs again, one the journal has no result to serve for
/// included: what it did is done again all the same.
#[test]
fn from_names_the_finished_tasks_the_journal_cannot_serve() {
    let wf = parsed(COPY);
    let dir = tempfile::tempdir().expect("dir");
    let keyless = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(2),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new("task", text("w")));
    let read = completed("r", &serde_json::json!("the bytes"));
    let path = journal(
        dir.path(),
        &[boot("copy-bytes", COPY, ENGINE), read, keyless],
    );
    let label = path.display().to_string();
    let named = |from: &str| {
        let ask = ResumeAsk::new(&path, &label, &wf, COPY, ENGINE).from_task(Some(from));
        let (result, said) = judged(&ask, &path);
        let served = result.expect("it proceeds").plan.into_iter();
        let served: Vec<String> = served.filter(|(_, p)| !p.reruns).map(|(t, _)| t).collect();
        let named = said.into_iter().find_map(|notice| match notice {
            ResumeNotice::FinishedRunAgain { tasks, .. } => Some(tasks),
            _ => None,
        });
        (served, named.unwrap_or_default())
    };
    assert_eq!(named("w"), (vec!["r".to_owned()], vec!["w".to_owned()]));
    assert_eq!(named("r"), (vec![], vec!["r".to_owned(), "w".to_owned()]));
}

/// Each task that succeeded and that the journal has no result to serve for is named, once, in
/// the journal's order, whatever leaves it out of the plan: what it does happens again. A task
/// the workflow no longer declares never runs, so it is not.
#[test]
fn the_completed_tasks_a_journal_cannot_serve_are_named_in_its_order() {
    let withheld = serde_json::json!({"bytes_base64": null, "bytes_withheld": {}});
    let read = completed("r", &withheld);
    let write = completed("w", &serde_json::json!("./out/page.bin"));
    let keyless = |task: &str| {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(2),
            EventKind::TaskCompleted,
        )
        .with_field(KeyValue::new("task", text(task)))
    };
    let wf = parsed(COPY);
    let again_of = |finished: &[Event]| {
        let dir = tempfile::tempdir().expect("dir");
        let boot = [boot("copy-bytes", COPY, ENGINE)];
        let path = journal(dir.path(), &[&boot[..], finished].concat());
        let label = path.display().to_string();
        let ask = ResumeAsk::new(&path, &label, &wf, COPY, ENGINE);
        judged(&ask, &path).0.expect("it proceeds").again
    };
    assert!(again_of(&[]).is_empty());
    assert!(again_of(std::slice::from_ref(&write)).is_empty());
    assert_eq!(again_of(&[read.clone(), write]), ["r"]);
    let twice = [keyless("removed"), read, keyless("w"), keyless("w")];
    // Nothing reads what `w` returned: it is done (`unserved.rs`).
    assert_eq!(again_of(&twice), ["r"]);
}

/// #2287 · [`RefusedWhy::ALL`] holds every reason once: a reason added
/// without joining it would leave its code untaught.
#[test]
fn every_refusal_reason_is_listed_once_with_its_own_code() {
    let listed = |why: RefusedWhy| match why {
        RefusedWhy::Unreadable
        | RefusedWhy::NotAJournal
        | RefusedWhy::Unchained
        | RefusedWhy::ForeignProject
        | RefusedWhy::ForeignWorkflow
        | RefusedWhy::EngineChanged
        | RefusedWhy::ModelChanged
        | RefusedWhy::RefusedRun
        | RefusedWhy::WorldChanged
        | RefusedWhy::FromUnknown
        | RefusedWhy::RecordUnreadable
        | RefusedWhy::ValueTooLarge
        | RefusedWhy::EffectNotServed => RefusedWhy::ALL.contains(&why),
    };
    assert!(RefusedWhy::ALL.into_iter().all(listed));
    let codes: std::collections::BTreeSet<&str> =
        RefusedWhy::ALL.iter().map(|why| why.code()).collect();
    assert_eq!(codes.len(), RefusedWhy::ALL.len(), "one code per reason");
    assert!(codes.iter().all(|code| code.starts_with("resume_")));
}
