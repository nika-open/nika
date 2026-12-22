// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Journals the released 0.129.0 engine recorded, resumed by this one, and what a resume says
//! of a file edited while its run waited.
//!
//! `fixtures/recorded-0.129.0` holds a run paused at its gate, a run whose gate decided itself
//! before a later task failed, and two runs whose gate was answered by the engine's own test
//! suite (`left_tasks.rs`). Their paths were made neutral, the price tables of their opening
//! frame dropped, and their chain stamped again: what the engine wrote of its gates is untouched.
//! A question it asked is asked again after an upgrade.

use super::{
    assert_answer_bound, bound_leg, events_for, field_str, has_kind, rechain, write_in, write_trace,
};

/// Every resume here declares the engine that recorded the journal: the released version once
/// this crate moves past it.
pub(super) const COMPAT: [&str; 2] = ["--resume-compat", "0.129.0"];

const ASKED_AGAIN: &str = "an earlier version of Nika paused here and did not record what the \
                           answer would let run, so the answer given to that question was not used";

/// A folder of its own holding `gate.nika`, and the name of the journal beside it, recorded for
/// this folder and minted `minutes` ago.
pub(super) fn staged(
    name: &str,
    recorded: (&str, &str),
    minutes: i64,
) -> (std::path::PathBuf, String) {
    let (source, journal) = recorded;
    let dir = std::env::temp_dir()
        .join("nika-resume-e2e")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the folder");
    let dir = dir.canonicalize().expect("a real folder");
    write_in(&dir, "gate.nika", source);
    let here = nika_runtime::project_root_fingerprint(&dir).expect("a fingerprint");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock past 1970")
        .as_millis();
    let minted = i64::try_from(now).expect("this century") - minutes * 60_000;
    let mut stamped = String::new();
    for line in journal.lines() {
        let mut frame: serde_json::Value = serde_json::from_str(line).expect("a frame");
        for field in frame["fields"].as_array_mut().expect("fields") {
            match field["key"].as_str() {
                Some("project_root_fingerprint") => field["value"] = here.as_str().into(),
                Some("approval_minted_at_ms") => field["value"] = minted.into(),
                _ => {}
            }
        }
        stamped.push_str(&frame.to_string());
        stamped.push('\n');
    }
    write_in(&dir, "recorded.ndjson", &rechain(&stamped));
    (dir, "recorded.ndjson".to_owned())
}

const PAUSED: (&str, &str) = (
    include_str!("../fixtures/recorded-0.129.0/paused.nika"),
    include_str!("../fixtures/recorded-0.129.0/paused.ndjson"),
);

const DECIDED: (&str, &str) = (
    include_str!("../fixtures/recorded-0.129.0/decided.nika"),
    include_str!("../fixtures/recorded-0.129.0/decided.ndjson"),
);

/// The one frame of `kind` in `stdout`.
pub(super) fn frame(stdout: &str, kind: &str) -> serde_json::Value {
    let named = format!("\"kind\":\"{kind}\"");
    let mut lines = stdout.lines().filter(|line| line.contains(&named));
    let line = (lines.next()).unwrap_or_else(|| panic!("no {kind} frame:\n{stdout}"));
    assert!(lines.next().is_none(), "one {kind} frame:\n{stdout}");
    serde_json::from_str(line).expect("one JSON document")
}

/// The value of field `key` of an event frame, when it has one.
pub(super) fn field<'f>(frame: &'f serde_json::Value, key: &str) -> Option<&'f serde_json::Value> {
    let fields = frame["fields"].as_array().expect("fields");
    let found = fields.iter().find(|field| field["key"] == key);
    found.map(|field| &field["value"])
}

/// The pause 0.129.0 opened is asked again, once: its answer lets nothing run, the new pause says
/// why, and the answer to the new pause binds. The same whether the old ticket is live or not.
#[test]
fn a_pause_recorded_by_0_129_0_is_asked_again_exactly_once() {
    for minutes in [1, 60 * 24] {
        let (dir, journal) = staged("recorded-pause", PAUSED, minutes);
        let mut answer = vec!["--resume", journal.as_str(), "--answer", "approve=true"];
        answer.extend(COMPAT);
        let (code, again) = bound_leg(&dir, "gate.nika", &answer);
        assert_eq!(code, Some(4), "the gate asks again:\n{again}");
        assert!(!events_for(&again, "task_cache_hit", "draft").is_empty());
        assert!(!has_kind(&again, "approval_decided"), "{again}");
        assert!(events_for(&again, "task_started", "write_note").is_empty());
        assert!(!dir.join("out/approved.txt").exists(), "nothing is written");
        let pause = frame(&again, "workflow_paused");
        assert_eq!(field(&pause, "asked_again"), Some(&ASKED_AGAIN.into()));
        assert!(field(&pause, "approval_released").is_some(), "{pause}");
        assert_eq!(
            field(&frame(&again, "workflow_started"), "workflow_changed"),
            None
        );

        let asked = write_trace(&format!("recorded-again-{minutes}.ndjson"), &again);
        let asked = asked.to_string_lossy();
        let bound = bound_leg(
            &dir,
            "gate.nika",
            &["--resume", &asked, "--answer", "approve=true"],
        );
        assert_answer_bound(&again, &bound);
        let written = std::fs::read_to_string(dir.join("out/approved.txt")).expect("the note");
        assert_eq!(written, "the approved note");
    }
}

/// Resumed without an answer, that pause asks as it always did: nobody's answer was set aside,
/// so nothing says the question is put again.
#[test]
fn a_pause_recorded_by_0_129_0_resumed_with_no_answer_simply_asks() {
    let (dir, journal) = staged("recorded-unanswered", PAUSED, 1);
    let mut resume = vec!["--resume", journal.as_str()];
    resume.extend(COMPAT);
    let (code, again) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(4), "{again}");
    assert_eq!(
        field(&frame(&again, "workflow_paused"), "asked_again"),
        None
    );
}

/// A decision 0.129.0 journaled is not served while a task it lets run is left: the gate decides
/// again, by its `default:` here, and the record it leaves names what it released, so the next
/// resume serves that one.
#[test]
fn a_decision_recorded_by_0_129_0_is_taken_again_exactly_once() {
    let (dir, journal) = staged("recorded-decision", DECIDED, 1);
    let mut resume = vec!["--resume", journal.as_str()];
    resume.extend(COMPAT);
    let (code, again) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(1), "`stop` still fails:\n{again}");
    assert!(
        events_for(&again, "task_cache_hit", "approve").is_empty(),
        "{again}"
    );
    let decided = events_for(&again, "approval_decided", "approve");
    assert_eq!(decided.len(), 1, "{again}");
    assert_eq!(field_str(decided[0], "source"), "policy");
    let settled = events_for(&again, "task_completed", "approve");
    assert!(!field_str(settled[0], "approval_released").is_empty());

    let taken = write_trace("recorded-taken.ndjson", &again);
    let taken = taken.to_string_lossy();
    let (code, served) = bound_leg(&dir, "gate.nika", &["--resume", &taken]);
    assert_eq!(code, Some(1), "{served}");
    assert_eq!(events_for(&served, "task_cache_hit", "approve").len(), 1);
    assert!(!has_kind(&served, "approval_decided"), "{served}");
}

const WAITING: &str = r#"
nika: edited-while-waiting
const:
  target: "./out/approved.txt"
permits:
  fs: { write: ["./out/**"] }
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "Write the approved note?" }
  write_note:
    with: { go: "${{ tasks.approve.output }}" }
    when: "${{ with.go == true }}"
    invoke:
      tool: "nika:write"
      args: { path: "${{ const.target }}", content: "the approved note" }
"#;

/// The file edited while its run waited is said on the journal's opening frame, on the JSON
/// result and in a refusal, whether the edit reaches what the answer lets run or not.
#[test]
fn a_file_edited_while_the_run_waited_is_said() {
    let dir = std::env::temp_dir()
        .join("nika-resume-e2e")
        .join(format!("edited-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the folder");
    write_in(&dir, "gate.nika", WAITING);
    let (code, first) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{first}");
    let trace = write_trace("edited-while-waiting.ndjson", &first);
    let trace = trace.to_string_lossy();
    let answer = ["--resume", trace.as_ref(), "--answer", "approve=true"];
    let said = |stdout: &str| {
        let opening = field(&frame(stdout, "workflow_started"), "workflow_changed").cloned();
        let result = frame(stdout, "run_settled")
            .get("workflow_changed")
            .cloned();
        assert_eq!(
            opening, result,
            "the journal and the result agree:\n{stdout}"
        );
        opening
    };

    let moved = WAITING.replace("./out/approved.txt", "./out/other.txt");
    write_in(&dir, "gate.nika", &moved);
    let (code, refused) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "{refused}");
    assert_eq!(said(&refused), Some(true.into()));
    let settled = frame(&refused, "run_settled");
    let why = settled["error"]["message"].as_str().expect("the refusal");
    assert!(why.contains("`const.target` has changed"), "{why}");
    assert!(
        why.contains("the workflow file changed since the run paused"),
        "{why}"
    );
    assert!(!dir.join("out").join("other.txt").exists());

    write_in(&dir, "gate.nika", &format!("# reviewed\n{WAITING}"));
    let bound = bound_leg(&dir, "gate.nika", &answer);
    assert_answer_bound(&first, &bound);
    assert_eq!(said(&bound.1), Some(true.into()));

    write_in(&dir, "gate.nika", WAITING);
    let (code, first) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{first}");
    let trace = write_trace("same-while-waiting.ndjson", &first);
    let same = [
        "--resume",
        &trace.to_string_lossy(),
        "--answer",
        "approve=true",
    ];
    let bound = bound_leg(&dir, "gate.nika", &same);
    assert_answer_bound(&first, &bound);
    assert_eq!(said(&bound.1), None, "the same file makes no claim");
}
