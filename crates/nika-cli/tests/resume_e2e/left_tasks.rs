// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A resume and the tasks a gate released: what the trace settled stays settled whatever changed
//! since, and a gate asks again for what is left alone.
//!
//! Each effect here writes a file. A leg that must not run it again starts with that file gone,
//! and the file must stay gone.

use super::recorded_0129::{COMPAT, field, frame, staged};
use super::{bin, bound_leg, events_for, has_kind, write_in};

/// Two journals the released 0.129.0 engine wrote after its gate `approve` was answered, through
/// its own test suite: one waits at a second gate, one failed after the effect `approve` let run.
const TWO_GATES: (&str, &str) = (
    include_str!("../fixtures/recorded-0.129.0/two-gates.nika"),
    include_str!("../fixtures/recorded-0.129.0/two-gates.ndjson"),
);

const GATE_THEN_FAIL: (&str, &str) = (
    include_str!("../fixtures/recorded-0.129.0/gate-then-fail.nika"),
    include_str!("../fixtures/recorded-0.129.0/gate-then-fail.ndjson"),
);

/// A folder of its own, empty.
fn room(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir()
        .join("nika-resume-e2e")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the folder");
    dir
}

/// The names an answer to the pause of `stdout` lists under `key`.
fn listed(stdout: &str, key: &str) -> Vec<String> {
    let pause = frame(stdout, "workflow_paused");
    let text = field(&pause, "approval_released").expect("the pause says what its answer releases");
    let released: serde_json::Value =
        serde_json::from_str(text.as_str().expect("a text")).expect("one JSON document");
    let names = released[key].as_array().cloned().unwrap_or_default();
    (names.iter())
        .map(|name| name.as_str().expect("a name").to_owned())
        .collect()
}

/// Why the pause of `stdout` puts its question again.
fn asked_again(stdout: &str) -> String {
    let pause = frame(stdout, "workflow_paused");
    let why = field(&pause, "asked_again").and_then(serde_json::Value::as_str);
    why.unwrap_or_else(|| panic!("no reason: {pause}"))
        .to_owned()
}

/// `task` did not run on this leg: served from the trace, or not come back to.
fn assert_not_run(stdout: &str, task: &str) {
    assert!(
        events_for(stdout, "task_started", task).is_empty(),
        "{stdout}"
    );
}

/// `task` was served from the trace and did not run.
fn assert_kept(stdout: &str, task: &str) {
    assert_eq!(
        events_for(stdout, "task_cache_hit", task).len(),
        1,
        "{stdout}"
    );
    assert!(
        events_for(stdout, "task_started", task).is_empty(),
        "{stdout}"
    );
}

/// A run 0.129.0 left waiting at its second gate. The first gate let one note be written and it
/// was: that gate is not asked again and its note is not written again. The second gate, whose
/// question 0.129.0 asked, is asked again after the upgrade, once.
#[test]
fn a_gate_whose_tasks_are_all_done_is_not_asked_again_after_an_upgrade() {
    let (dir, journal) = staged("left-two-gates", TWO_GATES, 1);
    let mut resume = vec!["--resume", journal.as_str(), "--answer", "confirm_b=true"];
    resume.extend(COMPAT);
    let (code, again) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(4), "{again}");
    let pause = frame(&again, "workflow_paused");
    assert_eq!(field(&pause, "task"), Some(&"confirm_b".into()), "{again}");
    for done in ["approve", "write_a"] {
        assert_kept(&again, done);
    }

    write_in(&dir, "again.ndjson", &again);
    let answer = ["--resume", "again.ndjson", "--answer", "confirm_b=true"];
    let (code, done) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(0), "{done}");
    for kept in ["approve", "write_a"] {
        assert_kept(&done, kept);
    }
    assert!(
        !dir.join("out/a.txt").exists(),
        "the first note is written once"
    );
    let second = std::fs::read_to_string(dir.join("out/b.txt")).expect("the second note");
    assert_eq!(second, "the second note");
}

/// A run 0.129.0 left failed after the effect its gate let run. What is left of what the gate
/// releases is one check: the gate asks for that check alone and names the note as already
/// written. A yes runs the check, a no runs nothing, and neither writes the note again.
#[test]
fn a_gate_asks_again_for_what_is_left_alone_after_an_upgrade() {
    for (answer, checks) in [("approve=yes", 1), ("approve=no", 0)] {
        let (dir, journal) = staged("left-check", GATE_THEN_FAIL, 1);
        write_in(&dir, "ready", "");
        let mut resume = vec!["--resume", journal.as_str()];
        resume.extend(COMPAT);
        let (code, again) = bound_leg(&dir, "gate.nika", &resume);
        assert_eq!(code, Some(4), "{again}");
        assert!(asked_again(&again).contains("an earlier version of Nika"));
        assert_eq!(listed(&again, "already_done"), ["write_a"]);
        assert_eq!(listed(&again, "lets_run"), ["check"]);
        assert_not_run(&again, "write_a");

        // Resumed without an answer, the question stays the same one.
        write_in(&dir, "again.ndjson", &again);
        let (code, still) = bound_leg(&dir, "gate.nika", &["--resume", "again.ndjson"]);
        assert_eq!(code, Some(4), "{still}");
        assert_eq!(listed(&still, "already_done"), ["write_a"]);
        assert_eq!(listed(&still, "lets_run"), ["check"]);

        write_in(&dir, "again.ndjson", &still);
        let resume = ["--resume", "again.ndjson", "--answer", answer];
        let (code, done) = bound_leg(&dir, "gate.nika", &resume);
        assert_eq!(code, Some(0), "{answer}:\n{done}");
        assert_not_run(&done, "write_a");
        let ran = events_for(&done, "task_started", "check").len();
        assert_eq!(ran, checks, "{answer}: {done}");
        assert!(!dir.join("out/a.txt").exists(), "{answer}: written again");
    }
}

/// A gate, a note, then a report whose path only the run knows, under `writes`.
fn repair(writes: &str) -> String {
    format!(
        r#"
nika: repaired
permits:
  exec: ["echo"]
  fs: {{ write: [{writes}] }}
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: {{ mode: "confirm", message: "Write the note and its report?" }}
  write_a:
    with: {{ go: "${{{{ tasks.approve.output }}}}" }}
    when: "${{{{ with.go == true }}}}"
    invoke:
      tool: "nika:write"
      args: {{ path: "./out/a.txt", content: "the note" }}
  name:
    after: {{ write_a: success }}
    exec: {{ command: ["echo", "-n", "./out/b.txt"] }}
  report:
    with: {{ path: "${{{{ tasks.name.output }}}}" }}
    invoke:
      tool: "nika:write"
      args: {{ path: "${{{{ with.path }}}}", content: "the report" }}
"#
    )
}

/// The journal the run of `stdout` kept.
fn kept_journal(stdout: &str) -> String {
    let settled = frame(stdout, "run_settled");
    let path = settled["receipt"]["trace_path"].as_str();
    path.expect("the run kept its journal").to_owned()
}

/// The usual repair: the answered gate let a note be written, then the report failed for a permit
/// the file did not declare. With the permit added, the gate asks for the report alone, as a
/// question, and the note is not written again: the failed run set it aside, the resume puts it
/// back.
#[test]
fn a_permit_added_after_a_decided_gate_asks_for_the_task_that_uses_it() {
    let dir = room("left-repair");
    write_in(&dir, "gate.nika", &repair(r#""./out/a.txt""#));
    let (code, one) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{one}");
    let asked = kept_journal(&one);
    let answer = ["--resume", asked.as_str(), "--answer", "approve=true"];
    let (code, two) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "{two}");
    assert!(two.contains("NIKA-SEC-004"), "{two}");
    assert_eq!(events_for(&two, "task_started", "write_a").len(), 1);
    assert!(!dir.join("out/a.txt").exists(), "set aside");

    write_in(
        &dir,
        "gate.nika",
        &repair(r#""./out/a.txt", "./out/b.txt""#),
    );
    let failed = kept_journal(&two);
    let (code, again) = bound_leg(&dir, "gate.nika", &["--resume", failed.as_str()]);
    assert_eq!(code, Some(4), "a question, not a refusal:\n{again}");
    let why = asked_again(&again);
    assert!(why.contains("`report`") && why.contains("permits"), "{why}");
    assert!(!again.contains("--from"), "{again}");
    assert_eq!(listed(&again, "already_done"), ["name", "write_a"]);
    assert_eq!(listed(&again, "lets_run"), ["report"]);

    let asked = kept_journal(&again);
    let answer = ["--resume", asked.as_str(), "--answer", "approve=true"];
    let (code, done) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(0), "{done}");
    for kept in ["name", "write_a"] {
        assert_kept(&done, kept);
    }
    for (file, holds) in [("out/a.txt", "the note"), ("out/b.txt", "the report")] {
        let text = std::fs::read_to_string(dir.join(file)).expect("both files are there");
        assert_eq!(text, holds, "{file}");
    }
}

/// Neither the order of a `permits:` list nor a permit the gated tasks cannot use is a change:
/// the answer binds, and a decided gate with a task left is served. The report's path is known to
/// the run alone and a command is confined to the declared paths, so a path permit would count.
#[test]
fn an_unrelated_permit_or_another_order_reopens_nothing() {
    let first = repair(r#""./out/a.txt", "./out/b.txt""#);
    let other = repair(r#""./out/b.txt", "./out/a.txt""#).replace(
        r#"["nika:prompt", "nika:write"]"#,
        r#"["nika:write", "nika:prompt", "nika:jq"]"#,
    );
    let dir = room("left-order");
    write_in(&dir, "gate.nika", &first);
    let (code, one) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{one}");
    write_in(&dir, "one.ndjson", &one);
    write_in(&dir, "gate.nika", &other);
    let answer = ["--resume", "one.ndjson", "--answer", "approve=true"];
    let (code, done) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(0), "{done}");

    // The same trace, cut before its last task: the gate is decided and the report is left.
    let cut: String = (done.split_inclusive('\n'))
        .take_while(|line| !(line.contains("\"task_started\"") && line.contains("\"report\"")))
        .collect();
    write_in(&dir, "cut.ndjson", &cut);
    write_in(&dir, "gate.nika", &first);
    let (code, served) = bound_leg(&dir, "gate.nika", &["--resume", "cut.ndjson"]);
    assert_eq!(code, Some(0), "{served}");
    assert_kept(&served, "approve");
    assert!(!has_kind(&served, "approval_decided"), "{served}");
}

/// A gate beside a chain: `second` has not run when the gate asks, and the gated note reads it.
fn beside(word: &str) -> String {
    format!(
        r#"
nika: beside
permits:
  exec: ["echo"]
  fs: {{ write: ["./out/**"] }}
  tools: ["nika:prompt", "nika:write"]
tasks:
  first:
    exec: {{ command: ["echo", "one"] }}
  second:
    after: {{ first: success }}
    exec: {{ command: ["echo", "-n", "{word}"] }}
  approve:
    invoke:
      tool: "nika:prompt"
      args: {{ mode: "confirm", message: "Write the text?" }}
  write_note:
    with: {{ go: "${{{{ tasks.approve.output }}}}", text: "${{{{ tasks.second.output }}}}" }}
    when: "${{{{ with.go == true }}}}"
    invoke:
      tool: "nika:write"
      args: {{ path: "./out/note.txt", content: "${{{{ with.text }}}}" }}
"#
    )
}

/// A list computed beside the gate, not known when it asks: the gated task runs once an item.
fn listing(people: &str) -> String {
    format!(
        r#"
nika: listing
permits:
  exec: ["echo"]
  fs: {{ write: ["./out/**"] }}
  tools: ["nika:jq", "nika:prompt", "nika:write"]
tasks:
  first:
    exec: {{ command: ["echo", "one"] }}
  second:
    after: {{ first: success }}
    invoke:
      tool: "nika:jq"
      args: {{ input: "{people}", expression: "split(\" \")" }}
  approve:
    invoke:
      tool: "nika:prompt"
      args: {{ mode: "confirm", message: "Write to each?" }}
  write_note:
    with: {{ go: "${{{{ tasks.approve.output }}}}", people: "${{{{ tasks.second.output }}}}" }}
    when: "${{{{ with.go == true }}}}"
    for_each: {{ items: "${{{{ with.people }}}}" }}
    invoke:
      tool: "nika:write"
      args: {{ path: "./out/${{{{ item }}}}.txt", content: "hello" }}
"#
    )
}

/// The gated task depends on a task that has not run when the gate asks: the answer binds that
/// task as it was then. Edited while the run waits, it refuses the answer, which names it and
/// says what to do next; asked again over the edited file, the answer binds.
#[test]
fn an_answer_never_binds_an_edited_task_the_gated_task_waits_for() {
    for (name, asked, edited, file) in [
        ("beside", beside("agreed"), beside("other"), "note.txt"),
        ("listing", listing("ana"), listing("ana eve"), "eve.txt"),
    ] {
        let dir = room(&format!("left-{name}"));
        write_in(&dir, "gate.nika", &asked);
        let (code, one) = bound_leg(&dir, "gate.nika", &[]);
        assert_eq!(code, Some(4), "{one}");
        write_in(&dir, "one.ndjson", &one);
        write_in(&dir, "gate.nika", &edited);
        let answer = ["--resume", "one.ndjson", "--answer", "approve=true"];
        let (code, refused) = bound_leg(&dir, "gate.nika", &answer);
        assert_eq!(code, Some(1), "{name}:\n{refused}");
        let settled = frame(&refused, "run_settled");
        let why = settled["error"]["message"].as_str().expect("the refusal");
        assert!(why.contains("approval.content_mismatch"), "{why}");
        assert!(why.contains("task `second` was edited"), "{why}");
        assert!(
            why.contains("without `--answer`"),
            "the next command: {why}"
        );
        assert!(events_for(&refused, "task_started", "write_note").is_empty());
        assert!(!dir.join("out").join(file).exists(), "{name}");

        let (code, again) = bound_leg(&dir, "gate.nika", &["--resume", "one.ndjson"]);
        assert_eq!(code, Some(4), "{again}");
        write_in(&dir, "again.ndjson", &again);
        let answer = ["--resume", "again.ndjson", "--answer", "approve=true"];
        let (code, done) = bound_leg(&dir, "gate.nika", &answer);
        assert_eq!(code, Some(0), "{name}:\n{done}");
        assert!(dir.join("out").join(file).exists(), "{name}");
    }
}

/// A person who runs a finished task again with `--from` is told which finished tasks run again.
#[test]
fn from_a_task_says_which_finished_tasks_run_again() {
    let dir = room("left-from");
    write_in(&dir, "gate.nika", &repair(r#""./out/a.txt""#));
    let (_, one) = bound_leg(&dir, "gate.nika", &[]);
    write_in(&dir, "one.ndjson", &one);
    let answer = ["--resume", "one.ndjson", "--answer", "approve=true"];
    let (code, two) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "{two}");
    write_in(&dir, "two.ndjson", &two);
    let ran = bin()
        .args([
            "run",
            "gate.nika",
            "--color",
            "never",
            "--resume",
            "two.ndjson",
        ])
        .args(["--from", "approve"])
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(&dir)
        .output()
        .expect("binary runs");
    let said = String::from_utf8(ran.stderr).expect("utf8");
    assert!(
        said.contains("--from approve: finished tasks run again: approve · name · write_a. "),
        "{said}"
    );
}

/// Both answers given at once over a run 0.129.0 recorded: the one given to a gate it had decided
/// is not used and refuses nothing. A gate whose tasks are all done keeps its decision, one with a
/// task left asks again for that task, and no finished effect runs again.
#[test]
fn an_answer_to_a_gate_an_earlier_engine_decided_starts_nothing_over() {
    let (dir, journal) = staged("left-both-answers", TWO_GATES, 1);
    let mut resume = vec!["--resume", journal.as_str(), "--answer", "approve=true"];
    resume.extend(["--answer", "confirm_b=true"]);
    resume.extend(COMPAT);
    let (code, again) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(4), "{again}");
    let pause = frame(&again, "workflow_paused");
    assert_eq!(field(&pause, "task"), Some(&"confirm_b".into()), "{again}");
    for done in ["approve", "write_a"] {
        assert_kept(&again, done);
    }

    let (dir, journal) = staged("left-answered-again", GATE_THEN_FAIL, 1);
    write_in(&dir, "ready", "");
    let mut resume = vec!["--resume", journal.as_str(), "--answer", "approve=true"];
    resume.extend(COMPAT);
    let (code, again) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(4), "{again}");
    assert!(asked_again(&again).contains("an earlier version of Nika"));
    assert_eq!(listed(&again, "already_done"), ["write_a"]);
    assert_eq!(listed(&again, "lets_run"), ["check"]);
    assert_not_run(&again, "write_a");
}

/// The first two legs of [`repair`] in `dir`: asked, then answered, the note written and the
/// report failed for want of its permit. The journal of the second.
fn repaired_to_the_report(dir: &std::path::Path) -> String {
    write_in(dir, "gate.nika", &repair(r#""./out/a.txt""#));
    let (code, one) = bound_leg(dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{one}");
    let asked = kept_journal(&one);
    let answer = ["--resume", asked.as_str(), "--answer", "approve=true"];
    let (code, two) = bound_leg(dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "{two}");
    kept_journal(&two)
}

/// An answer given again to a gate the run decided is refused before anything runs, and the
/// refusal never says to start over: the note is written. Its advice, the same command without
/// that answer, asks nothing again and runs what is left.
#[test]
fn an_answer_to_a_decided_gate_is_refused_without_advising_a_new_run() {
    let dir = room("left-decided");
    let failed = repaired_to_the_report(&dir);
    let answer = ["--resume", failed.as_str(), "--answer", "approve=true"];
    let (code, refused) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(3), "{refused}");
    assert!(
        refused.contains("without `--answer approve`") && !refused.contains("new run"),
        "{refused}"
    );
    assert!(!has_kind(&refused, "task_started"), "{refused}");
    let (code, again) = bound_leg(&dir, "gate.nika", &["--resume", failed.as_str()]);
    assert_eq!(code, Some(1), "the report still lacks its permit:\n{again}");
    assert_not_run(&again, "write_a");
    assert!(!has_kind(&again, "workflow_paused"), "{again}");
}

/// What a person reads of the leg `extra` asks for, its question included.
fn card(dir: &std::path::Path, extra: &[&str]) -> String {
    let ran = bin()
        .args(["run", "gate.nika", "--color", "never"])
        .args(extra)
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(dir)
        .output()
        .expect("binary runs");
    String::from_utf8(ran.stdout).expect("utf8")
}

/// A task that ran once and may run again after the yes is said on the card: the finished note
/// edited since with the task that follows it, and the finished tasks `--from` runs again. Asked
/// once more before an answer came, the question still says it.
#[test]
fn a_finished_task_the_answer_runs_again_is_said_to_have_run_once() {
    let dir = room("left-ran-once");
    let failed = repaired_to_the_report(&dir);
    let edited = repair(r#""./out/a.txt""#).replace("the note\"", "the new note\"");
    write_in(&dir, "gate.nika", &edited);
    let resume = ["--resume", failed.as_str()];
    let said = card(&dir, &resume);
    let twice =
        "the answer lets run: name (already ran once) · report · write_a (already ran once)";
    assert!(said.contains(twice), "{said}");
    let (code, again) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(4), "{again}");
    assert_eq!(listed(&again, "ran_before"), ["name", "write_a"]);

    write_in(&dir, "gate.nika", &repair(r#""./out/a.txt""#));
    let from = ["--resume", failed.as_str(), "--from", "approve"];
    let said = card(&dir, &from);
    assert!(said.contains(twice), "{said}");
    let (code, again) = bound_leg(&dir, "gate.nika", &from);
    assert_eq!(code, Some(4), "{again}");
    let still = kept_journal(&again);
    let said = card(&dir, &["--resume", still.as_str()]);
    assert!(said.contains(twice), "{said}");
}

/// A gate, a note, two outputs of about 650 kB, a check that fails until `ready` is there, then a
/// second note holding `text`.
pub(super) fn large(text: &str) -> String {
    format!(
        r#"
nika: large
permits:
  exec: ["seq", "test"]
  fs: {{ read: ["./ready"], write: ["./out/**"] }}
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: {{ mode: "confirm", message: "Write both notes?" }}
  write_a:
    with: {{ go: "${{{{ tasks.approve.output }}}}" }}
    when: "${{{{ with.go == true }}}}"
    invoke:
      tool: "nika:write"
      args: {{ path: "./out/a.txt", content: "the note" }}
  big_one:
    after: {{ write_a: success }}
    exec: {{ command: ["seq", "1", "110000"] }}
  big_two:
    after: {{ write_a: success }}
    exec: {{ command: ["seq", "2", "110001"] }}
  check:
    after: {{ big_one: success, big_two: success }}
    exec: {{ command: ["test", "-f", "./ready"] }}
  write_b:
    after: {{ check: success }}
    invoke:
      tool: "nika:write"
      args: {{ path: "./out/b.txt", content: "{text}" }}
"#
    )
}

/// The leg that asks again hands the finished tasks on. Their outputs are too large for its last
/// line and stay beside the journal; the names of the tasks stay on the line, so a journal copied
/// without those values still says which tasks are finished.
#[test]
fn a_journal_names_the_finished_tasks_whose_values_it_keeps_beside_it() {
    let dir = room("left-large");
    write_in(&dir, "gate.nika", &large("the second note"));
    let (code, one) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{one}");
    let asked = kept_journal(&one);
    let answer = ["--resume", asked.as_str(), "--answer", "approve=true"];
    let (code, two) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "the check fails");
    let failed = kept_journal(&two);
    write_in(&dir, "gate.nika", &large("another second note"));
    let (code, three) = bound_leg(&dir, "gate.nika", &["--resume", failed.as_str()]);
    assert_eq!(code, Some(4), "asked again");
    let journal = std::fs::read_to_string(dir.join(kept_journal(&three))).expect("the journal");
    let pause = frame(&journal, "workflow_paused");
    let records = field(&pause, "carried_records").and_then(serde_json::Value::as_str);
    let records = records.expect("the finished tasks are handed on");
    assert!(records.starts_with("sha256:"), "kept beside the journal");
    assert_eq!(
        field(&pause, "carried_tasks"),
        Some(&r#"["approve","big_one","big_two","write_a"]"#.into())
    );
}

/// [`large`] asks, is answered, fails on its check and, once `edited`, asks again. That leg's
/// journal is copied without the values kept beside it, the first note is gone, and the check
/// passes from now on.
fn asks_again_without_its_values(name: &str, edited: &str) -> (std::path::PathBuf, String) {
    let dir = room(name);
    write_in(&dir, "gate.nika", &large("the second note"));
    let (code, one) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{one}");
    let asked = kept_journal(&one);
    let answer = ["--resume", asked.as_str(), "--answer", "approve=true"];
    let (code, two) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "the check fails");
    let failed = kept_journal(&two);
    write_in(&dir, "gate.nika", edited);
    let (code, three) = bound_leg(&dir, "gate.nika", &["--resume", failed.as_str()]);
    assert_eq!(code, Some(4), "asked again");
    let waiting = kept_journal(&three);

    let journal = dir.join(&waiting);
    std::fs::remove_dir_all(nika_dap::spill::values_dir(&journal)).expect("the values go");
    std::fs::remove_file(dir.join("out/a.txt")).expect("the first note goes");
    write_in(&dir, "ready", "yes");
    (dir, waiting)
}

/// Nothing left to run reads what the finished tasks returned: they are done. The question is put
/// again for the others alone, and the answer given to it before the values were lost holds.
#[test]
fn a_journal_that_lost_its_values_asks_again_for_what_is_left_alone() {
    let edited = large("another second note");
    let (dir, waiting) = asks_again_without_its_values("left-done", &edited);
    let resume = ["--resume", waiting.as_str()];
    let (code, said) = bound_leg(&dir, "gate.nika", &resume);
    assert_eq!(code, Some(4), "{said}");
    assert_eq!(
        listed(&said, "already_done"),
        ["big_one", "big_two", "write_a"]
    );
    let answer = [&resume[..], &["--answer", "approve=true"][..]].concat();
    let (code, said) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(0), "{said}");
    assert!(!dir.join("out/a.txt").exists(), "written once");
    assert!(dir.join("out/b.txt").exists(), "{said}");
}

/// A journal copied without the values kept beside it still says which tasks are finished. A task
/// left to run reads what `write_a` returned: the resume stops before anything runs and names it,
/// and no gate offers to run it again.
#[test]
fn a_journal_that_lost_its_values_offers_no_finished_effect_to_a_gate() {
    let reads = "  check:\n    with: { noted: \"${{ tasks.write_a.output }}\" }\n";
    let edited = large("another second note").replace("  check:\n", reads);
    let (dir, waiting) = asks_again_without_its_values("left-lost", &edited);
    for extra in [&[][..], &["--answer", "approve=true"][..]] {
        let mut args = vec!["--resume", waiting.as_str()];
        args.extend(extra);
        let (code, said) = bound_leg(&dir, "gate.nika", &args);
        assert_eq!(code, Some(3), "{said}");
        assert!(said.contains("task `write_a` finished"), "{said}");
        // The reason is the values that are gone, in the text and in the JSON: no name changed.
        assert!(said.contains("finished without its result"), "{said}");
        assert!(
            !said.contains("has changed") && !said.contains("have changed"),
            "{said}"
        );
        assert!(!has_kind(&said, "workflow_paused"), "{said}");
        assert!(!dir.join("out/a.txt").exists(), "nothing ran");
    }
}
