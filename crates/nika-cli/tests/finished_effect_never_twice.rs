// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): spawning it is
// its job (the resume_e2e.rs carve-out class).
#![allow(clippy::disallowed_types)]

//! A finished effect is served, done without its value, or refused, never done twice.
//!
//! `send` appends one line to a file, then `check` fails until `ok` exists. Whatever became of
//! the journal of that run, a resume serves `send` from it, or takes it as done where nothing left
//! reads what it returned, or stops with exit 3, names `send` and says that `--from send` alone
//! runs it again. One exception is said before anything starts: an `exec:` whose output holds a
//! secret, and whose output a task left to run reads. Every count here is read from the file
//! `send` appends to: what the engine says it did is never the proof. One finished task runs again
//! on its own: a `nika:write` that replaces its file, when what it receives has changed.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

#[path = "support/hostless.rs"]
mod hostless;

/// The text `send` receives. It is a secret once a run is given it as the value of `token`.
const TEXT: &str = "violet-harbour-2291";
/// Another value of `token`, which no task ever sees.
const OTHER: &str = "synthetic-secret-1234";

/// The job, `send` behind a question when `gate` is set.
fn workflow(gate: bool) -> String {
    let (approve, go, when) = if gate {
        (
            "  approve:\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"send?\" } }\n",
            "go: \"${{ tasks.approve.output }}\", ",
            "    when: \"${{ with.go == true }}\"\n",
        )
    } else {
        ("", "", "")
    };
    format!(
        r#"nika: send-once
permits:
  exec: ["sh"]
  tools: ["nika:prompt", "nika:jq"]
  fs: {{ read: ["./send.sh", "./check.sh", "./ok"], write: ["./sent.log"] }}
secrets:
  token: {{ source: env, key: NIKA_SYNTHETIC_TEST_SECRET }}
tasks:
  first:
    invoke: {{ tool: "nika:jq", args: {{ input: "{TEXT}", expression: "." }} }}
{approve}  send:
    with: {{ {go}text: "${{{{ tasks.first.output }}}}" }}
{when}    exec: {{ command: ["sh", "send.sh", "${{{{ with.text }}}}"] }}
  check:
    after: {{ send: success }}
    exec: {{ command: ["sh", "check.sh"] }}
"#
    )
}

struct Room(tempfile::TempDir);

/// What one run or resume did, and what it said.
struct Leg {
    exit: Option<i32>,
    /// The tasks that started, and those served from the journal it resumed.
    started: Vec<String>,
    served: Vec<String>,
    /// The code its last line settled with.
    code: Option<String>,
    words: String,
}

impl Room {
    /// A project whose `send` also runs `more`, what it prints being its result.
    fn new(gate: bool, more: &str) -> Self {
        let room = Self(tempfile::tempdir().expect("a room"));
        std::fs::create_dir_all(room.at(".home")).expect("a home");
        room.write("job.nika", &workflow(gate));
        room.write("send.sh", &format!("echo sent >> sent.log\n{more}\n"));
        room.write("check.sh", "test -f ok\n");
        // The Linux jail binds only what exists.
        room.write("sent.log", "");
        room
    }

    /// A room whose first run sent once, then failed on `check`, which passes from now on.
    fn sent_once(more: &str, secret: &str) -> (Self, PathBuf) {
        let room = Self::new(false, more);
        let first = room.run(secret, None, &[]);
        assert_eq!(first.exit, Some(1), "`check` fails: {}", first.words);
        assert_eq!(room.sent(), 1, "{}", first.words);
        room.write("ok", "");
        let journal = room.last();
        (room, journal)
    }

    /// From now on `check` reads what `send` returned.
    fn check_reads_it(&self) {
        let job = std::fs::read_to_string(self.at("job.nika")).expect("job.nika");
        let waits = "    after: { send: success }\n";
        assert_eq!(job.matches(waits).count(), 1, "{job}");
        let reads = "    with: { result: \"${{ tasks.send.output }}\" }\n";
        self.write("job.nika", &job.replace(waits, reads));
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.at(name), text).expect(name);
    }

    /// How many times the effect was done.
    fn sent(&self) -> usize {
        let log = std::fs::read_to_string(self.at("sent.log")).expect("sent.log");
        log.lines().count()
    }

    /// The journal written last.
    fn last(&self) -> PathBuf {
        let entries = std::fs::read_dir(self.at(".nika/traces")).expect("traces");
        (entries.map(|entry| entry.expect("entry").path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
            .max_by_key(|path| {
                let written = path.metadata().and_then(|meta| meta.modified());
                written.expect("a date")
            })
            .expect("a journal")
    }

    /// Run the job, or resume `journal`, `token` being `secret`.
    fn run(&self, secret: &str, journal: Option<&Path>, more: &[&str]) -> Leg {
        let mut command = hostless::command(env!("CARGO_BIN_EXE_nika"));
        command
            .current_dir(self.0.path())
            .env("HOME", self.at(".home"))
            .env("NIKA_SYNTHETIC_TEST_SECRET", secret)
            .args(["run", "job.nika", "--color", "never"]);
        if !more.contains(&"--output") {
            command.arg("--json");
        }
        if let Some(journal) = journal {
            command.arg("--resume").arg(journal);
        }
        Leg::of(&command.args(more).output().expect("the binary runs"))
    }

    /// Resume `journal`: `send` is served or the resume is refused, and it was sent once.
    fn once(&self, secret: &str, journal: &Path, more: &[&str]) -> Leg {
        let leg = self.run(secret, Some(journal), more);
        assert_eq!(self.sent(), 1, "sent once: {}", leg.words);
        assert!(!leg.ran("send"), "{}", leg.words);
        leg
    }
}

impl Leg {
    fn of(output: &Output) -> Self {
        let out = String::from_utf8_lossy(&output.stdout).into_owned();
        let frames: Vec<Value> = (out.lines())
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let tasks = |kind: &str| -> Vec<String> {
            (frames.iter().filter(|frame| frame["kind"] == kind))
                .filter_map(|frame| {
                    let mut fields = frame["fields"].as_array()?.iter();
                    let task = fields.find(|field| field["key"] == "task")?;
                    task["value"].as_str().map(str::to_owned)
                })
                .collect()
        };
        let settled = (frames.last()).and_then(|last| last["error"]["code"].as_str());
        Self {
            exit: output.status.code(),
            started: tasks("task_started"),
            served: tasks("task_cache_hit"),
            code: settled.map(str::to_owned),
            words: format!("{out}\n{}", String::from_utf8_lossy(&output.stderr)),
        }
    }

    fn ran(&self, task: &str) -> bool {
        self.started.iter().any(|started| started == task)
    }

    fn is_served(&self) {
        assert_eq!(self.exit, Some(0), "{}", self.words);
        assert!(self.served.contains(&"send".to_owned()), "{}", self.words);
        assert!(self.ran("check"), "{}", self.words);
    }

    /// Done, though the journal kept nothing of what it returned; the resume says so.
    fn is_done_without_its_value(&self) {
        self.is_served();
        let says = |line: &str| {
            line.contains("`send`")
                && line.contains("done and do")
                && line.contains("not run again: ")
        };
        assert!(self.words.lines().any(says), "{}", self.words);
    }

    /// Exit 3, the task and the one option that runs it again named, and nothing after it ran.
    fn is_refused(&self) {
        assert_eq!(self.exit, Some(3), "{}", self.words);
        for part in [
            "task `send` finished and its result cannot be served: ",
            "does not do finished work again",
            "--from send (it runs again, with every task after it",
        ] {
            assert!(self.words.contains(part), "{part}: {}", self.words);
        }
        assert!(!self.ran("check"), "{}", self.words);
    }

    /// Refused before any task: no frame at all.
    fn is_refused_at_once(&self) {
        self.is_refused();
        for part in ["nothing ran", "what the finished `send` did is done again"] {
            assert!(self.words.contains(part), "{part}: {}", self.words);
        }
        assert_eq!((&self.started, &self.served), (&Vec::new(), &Vec::new()));
    }

    /// Refused when the run came to `send`, and settled so. `again` only reads or computes: it ran
    /// again, as it always did.
    fn is_refused_at_its_turn(&self, again: &str) {
        self.is_refused();
        let code = self.code.as_deref();
        assert_eq!(code, Some("resume_effect_not_served"), "{}", self.words);
        assert!(self.ran(again), "{}", self.words);
    }
}

/// Resume `journal` killed after each of its lines, from the first one that says `from`, the next
/// line begun or not; a question is answered yes. Returns where the effect was done a second time.
fn killed_after_each_line(room: &Room, journal: &Path, from: &str, secret: &str) -> Vec<String> {
    let whole = std::fs::read_to_string(journal).expect("a journal");
    let lines: Vec<&str> = whole.split_inclusive('\n').collect();
    let first = (lines.iter().position(|line| line.contains(from))).expect("the line is there");
    let mut twice = Vec::new();
    for end in first + 1..=lines.len() {
        let begun = lines.get(end).map_or("", |next| &next[..next.len() / 2]);
        for rest in ["", begun] {
            let killed = room.at(&format!("killed-{end}-{}.ndjson", rest.len()));
            std::fs::write(&killed, lines[..end].concat() + rest).expect("a killed leg");
            let before = room.sent();
            let mut leg = room.run(secret, Some(&killed), &[]);
            if leg.exit == Some(4) {
                leg = room.run(secret, Some(&room.last()), &["--answer", "approve=true"]);
            }
            if room.sent() == before {
                assert!(!leg.ran("send"), "{}", leg.words);
                assert!(matches!(leg.exit, Some(0 | 3)), "{}", leg.words);
            } else {
                let last: Value = serde_json::from_str(lines[end - 1]).expect("a frame");
                twice.push(format!(
                    "line {end}, {}, {} more bytes",
                    last["kind"],
                    rest.len()
                ));
            }
        }
    }
    twice
}

#[test]
fn it_is_served_from_its_record() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    room.once(OTHER, &journal, &[]).is_served();
}

#[test]
fn it_is_served_by_two_resumes_in_a_row() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    std::fs::remove_file(room.at("ok")).expect("`check` fails again");
    let second = room.once(OTHER, &journal, &[]);
    assert_eq!(second.exit, Some(1), "{}", second.words);
    let third = room.once(OTHER, &room.last(), &[]);
    assert_eq!(third.exit, Some(1), "{}", third.words);
    room.write("ok", "");
    room.once(OTHER, &room.last(), &[]).is_served();
}

/// The second resume stops at a question before it comes back to `send`: its trace still says
/// that `send` is done.
#[test]
fn it_is_served_after_a_resume_that_did_not_reach_it() {
    let (room, asked) = asked_again("echo done", OTHER);
    let answered = room.once(OTHER, &asked, &["--answer", "approve=true"]);
    answered.is_served();
}

/// Ask, answer, send, fail on `check`; then `check` is edited, so the question is put again.
fn asked_again(more: &str, secret: &str) -> (Room, PathBuf) {
    let room = Room::new(true, more);
    let asks = room.run(secret, None, &[]);
    assert_eq!(asks.exit, Some(4), "{}", asks.words);
    assert_eq!(room.sent(), 0, "nothing runs before the answer");
    let answered = room.run(secret, Some(&room.last()), &["--answer", "approve=true"]);
    assert_eq!(answered.exit, Some(1), "{}", answered.words);
    let edited = workflow(true).replace("\"check.sh\"]", "\"check.sh\", \"again\"]");
    room.write("job.nika", &edited);
    room.write("ok", "");
    let again = room.once(secret, &room.last(), &[]);
    assert_eq!(again.exit, Some(4), "{}", again.words);
    let journal = room.last();
    (room, journal)
}

/// What `send` prints when its record is to be kept beside the journal: too large for a line.
const PAGE: &str = "yes 'a line of the page' | head -c 1500000";

/// The folder of the values kept beside `journal` is gone.
fn lose_the_values(journal: &Path) {
    let mut beside = journal.to_path_buf().into_os_string();
    beside.push(".values");
    std::fs::remove_dir_all(beside).expect("the values kept beside the journal");
}

#[test]
fn it_is_done_without_its_value_when_the_value_is_lost_and_nothing_left_reads_it() {
    let (room, journal) = Room::sent_once(PAGE, OTHER);
    lose_the_values(&journal);
    room.once(OTHER, &journal, &[]).is_done_without_its_value();

    // The same, of a record a resumed leg carried on.
    let (room, asked) = asked_again(PAGE, OTHER);
    lose_the_values(&asked);
    (room.once(OTHER, &asked, &["--answer", "approve=true"])).is_done_without_its_value();
}

/// `send` returned the secret of its own run: the journal masks it and keeps no result.
#[test]
fn it_is_done_without_its_value_when_a_secret_withheld_it_and_nothing_left_reads_it() {
    let (room, journal) = Room::sent_once(&format!("echo {TEXT}"), TEXT);
    (room.once(TEXT, &journal, &[])).is_done_without_its_value();
}

/// Every resume of a resume says so again, wherever the one before it was killed.
#[test]
fn it_is_done_without_its_value_by_two_resumes_in_a_row() {
    for (more, secret) in [(PAGE, OTHER), (&*format!("echo {TEXT}"), TEXT)] {
        let (room, journal) = Room::sent_once(more, secret);
        if secret == OTHER {
            lose_the_values(&journal);
        }
        std::fs::remove_file(room.at("ok")).expect("`check` fails again");
        let second = room.once(secret, &journal, &[]);
        assert_eq!(second.exit, Some(1), "{}", second.words);
        let second = room.last();
        room.write("ok", "");
        (room.once(secret, &second, &[])).is_done_without_its_value();
        let twice = killed_after_each_line(&room, &second, "\"workflow_started\"", secret);
        assert_eq!(twice, Vec::<String>::new(), "sent again");
    }
}

/// The task before it runs again and gives something else: `send` would be refused at its turn if
/// its record were whole. Its value is lost and nothing left reads it, so it is done.
#[test]
fn it_is_done_without_its_value_when_a_task_before_it_gives_something_else() {
    let (room, journal) = paged_once(PAGED, PAGE);
    lose_the_values(&journal);
    room.write("page", &page("another line"));
    let done = room.once(OTHER, &journal, &[]);
    done.is_done_without_its_value();
    assert!(done.ran("short"), "{}", done.words);
}

#[test]
fn it_is_refused_when_its_lost_value_is_read() {
    let (room, journal) = Room::sent_once(PAGE, OTHER);
    room.check_reads_it();
    lose_the_values(&journal);
    room.once(OTHER, &journal, &[]).is_refused_at_once();

    let (room, asked) = asked_again(PAGE, OTHER);
    room.check_reads_it();
    lose_the_values(&asked);
    (room.once(OTHER, &asked, &["--answer", "approve=true"])).is_refused_at_once();
}

/// The one exception, as in 0.129.0: a program whose output holds a secret runs again when a task
/// left to run reads that output. The resume names it before anything starts.
#[test]
fn it_runs_again_when_a_secret_withheld_the_value_a_task_reads() {
    let (room, journal) = Room::sent_once(&format!("echo {TEXT}"), TEXT);
    room.check_reads_it();
    let again = room.run(TEXT, Some(&journal), &[]);
    assert_eq!((again.exit, room.sent()), (Some(0), 2), "{}", again.words);
    let said = "`send` runs again: its output holds a secret and is not kept";
    assert!(again.words.contains(said), "{}", again.words);
}

/// The first run did not know that the text `send` received is a secret. The resume does: it
/// cannot match the task with its record, so it stops before it. Its own trace keeps nothing of
/// that text, which `send` alone reads: the next resume serves `send`, as nothing else is left.
#[test]
fn it_is_refused_when_a_secret_known_only_now_is_in_what_it_received() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    let refused = room.once(TEXT, &journal, &[]);
    refused.is_refused_at_its_turn("first");
    assert!(!refused.words.contains(TEXT), "{}", refused.words);
    let stopped = room.last();
    assert_ne!(stopped, journal, "a run that started leaves its trace");
    room.once(TEXT, &stopped, &[]).is_served();
    // Its record went on: a run that does not hold the text as a secret serves it as well.
    room.once(OTHER, &stopped, &[]).is_served();
    // Only the person's own word sends again.
    let from = room.run(TEXT, Some(&stopped), &["--from", "send"]);
    assert_eq!(from.exit, Some(0), "{}", from.words);
    assert_eq!(room.sent(), 2, "`--from send` sent it again");
}

/// The same behind a question: a second yes does not send a second time either.
#[test]
fn it_is_served_behind_a_question_answered_twice() {
    let room = Room::new(true, "echo done");
    room.run(OTHER, None, &[]);
    let answered = room.run(OTHER, Some(&room.last()), &["--answer", "approve=true"]);
    assert_eq!((answered.exit, room.sent()), (Some(1), 1));
    room.write("ok", "");
    let again = room.once(TEXT, &room.last(), &[]);
    assert_eq!(again.exit, Some(4), "{}", again.words);
    let yes = room.once(TEXT, &room.last(), &["--answer", "approve=true"]);
    yes.is_served();
}

/// `short` keeps the first line of `page`, and `send` receives it. The other line of `page` is the
/// value of `token`, so no journal keeps what `page` returned. `check` reads both: they run again on
/// every resume.
const PAGED: &str = r#"nika: send-a-line
permits:
  exec: ["sh"]
  tools: ["nika:read", "nika:jq"]
  fs: { read: ["./page", "./send.sh", "./check.sh", "./ok"], write: ["./sent.log"] }
secrets:
  token: { source: env, key: NIKA_SYNTHETIC_TEST_SECRET }
tasks:
  page:
    invoke: { tool: "nika:read", args: { path: "./page" } }
  short:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.page }}", expression: "split(\"\\n\")[0]" } }
  send:
    with: { text: "${{ tasks.short.output }}" }
    exec: { command: ["sh", "send.sh", "${{ with.text }}"] }
  check:
    after: { send: success }
    with: { page: "${{ tasks.page.output }}", short: "${{ tasks.short.output }}" }
    exec: { command: ["sh", "check.sh", "${{ with.page }}", "${{ with.short }}"] }
"#;

/// What `page` reads, `line` first.
fn page(line: &str) -> String {
    format!("{line}\n{OTHER}\n")
}

/// `job`, [`PAGED`] or close to it, sent once, then failed on `check`, which passes from now on.
fn paged_once(job: &str, more: &str) -> (Room, PathBuf) {
    let room = Room::new(false, more);
    room.write("job.nika", job);
    room.write("page", &page("first line"));
    let first = room.run(OTHER, None, &[]);
    assert_eq!((first.exit, room.sent()), (Some(1), 1), "{}", first.words);
    room.write("ok", "");
    let journal = room.last();
    (room, journal)
}

/// `page` and `short` hold the secret in what they return or receive: both run again.
#[test]
fn it_is_served_when_the_tasks_before_it_run_again_and_give_the_same() {
    let (room, journal) = paged_once(PAGED, "echo done");
    let served = room.once(OTHER, &journal, &[]);
    served.is_served();
    for task in ["page", "short"] {
        assert!(served.ran(task), "{task}: {}", served.words);
    }
}

/// `short` runs again only when a task left to run reads it. Here `send` alone does: `short` is done
/// without its value, and `send` is served whatever `page` says now.
#[test]
fn it_is_served_when_nothing_left_reads_the_task_before_it() {
    let job = (PAGED.replace(", short: \"${{ tasks.short.output }}\"", ""))
        .replace(", \"${{ with.short }}\"", "");
    let (room, journal) = paged_once(&job, "echo done");
    room.write("page", &page("another line"));
    let served = room.once(OTHER, &journal, &[]);
    served.is_served();
    assert!(
        served.ran("page") && !served.ran("short"),
        "{}",
        served.words
    );
}

/// `page` changed since, and is read again: `send` would receive another line. It finished, so the
/// run stops before it, however often it is asked, and killed anywhere on the way.
#[test]
fn it_is_refused_when_a_task_before_it_runs_again_and_gives_something_else() {
    let (room, journal) = paged_once(PAGED, "echo done");
    room.write("page", &page("another line"));
    let refused = room.once(OTHER, &journal, &[]);
    refused.is_refused_at_its_turn("page");
    let why =
        "what it receives has changed, since this resume ran task `short` instead of serving it";
    assert!(refused.words.contains(why), "{}", refused.words);
    let stopped = room.last();
    room.once(OTHER, &stopped, &[])
        .is_refused_at_its_turn("page");
    let twice = killed_after_each_line(&room, &stopped, "\"workflow_started\"", OTHER);
    assert_eq!(twice, Vec::<String>::new(), "sent again");
    // The page is what it was: `send` is served.
    room.write("page", &page("first line"));
    room.once(OTHER, &stopped, &[]).is_served();
    // Only the person's own word sends the other line.
    room.write("page", &page("another line"));
    let from = room.run(OTHER, Some(&stopped), &["--from", "send"]);
    assert_eq!((from.exit, room.sent()), (Some(0), 2), "{}", from.words);
}

/// The same, when `send` is a `nika:write`: one that replaces its file writes the new line in the
/// place of the first, and nothing is there twice. One that does not, or a `nika:edit`, stops the
/// run, and its file stays as it was.
#[test]
fn it_is_done_again_when_it_only_replaces_its_file() {
    let line = r#"exec: { command: ["sh", "send.sh", "${{ with.text }}"] }"#;
    let write = r#"tool: "nika:write", args: { path: "./kept", content: "${{ with.text }}""#;
    let edit =
        r#"tool: "nika:edit", args: { path: "./kept", find: "draft", replace: "${{ with.text }}""#;
    assert_eq!(PAGED.matches(line).count(), 1);
    for (tool, replaces) in [
        (write.to_owned(), true),
        (format!("{write}, overwrite: true"), true),
        (format!("{write}, overwrite: false"), false),
        (edit.to_owned(), false),
    ] {
        let room = Room::new(false, "");
        let job = (PAGED.replace(line, &format!("invoke: {{ {tool} }} }}")))
            .replace(r#""nika:jq"]"#, r#""nika:jq", "nika:write", "nika:edit"]"#)
            .replace(r#""./sent.log""#, r#""./sent.log", "./kept""#)
            .replace("read: [", r#"read: ["./kept", "#);
        room.write("job.nika", &job);
        room.write("page", &page("first line"));
        if tool == edit {
            room.write("kept", "draft");
        }
        let first = room.run(OTHER, None, &[]);
        assert_eq!(first.exit, Some(1), "`check` fails: {}", first.words);
        assert!(first.ran("send"), "{tool}: {}", first.words);
        room.write("ok", "");
        let journal = room.last();
        room.write("page", &page("another line"));
        let again = room.run(OTHER, Some(&journal), &[]);
        let kept = || std::fs::read_to_string(room.at("kept")).expect("kept");
        if replaces {
            assert_eq!(again.exit, Some(0), "{tool}: {}", again.words);
            assert!(again.ran("send"), "{tool}: {}", again.words);
            assert_eq!(kept(), "another line", "{tool}");
            continue;
        }
        again.is_refused_at_its_turn("short");
        assert!(!again.ran("send"), "{tool}: {}", again.words);
        // The page is what it was: `send` is served, and its file holds what it wrote.
        room.write("page", &page("first line"));
        let served = room.run(OTHER, Some(&room.last()), &[]);
        served.is_served();
        assert!(!served.ran("send"), "{tool}: {}", served.words);
        assert_eq!(kept(), "first line", "{tool}");
    }
}

/// The person edited `send`, or the task that gives it its text: what it does now is their word,
/// and it runs.
#[test]
fn it_is_done_again_when_the_person_edited_the_file() {
    for (written, edited) in [
        (r#""${{ with.text }}"]"#, r#""${{ with.text }}", "edited"]"#),
        (r#"expression: ".""#, r#"expression: "ascii_upcase""#),
    ] {
        let (room, journal) = Room::sent_once("echo done", OTHER);
        let job = workflow(false);
        assert_eq!(job.matches(written).count(), 1, "{written}");
        room.write("job.nika", &job.replace(written, edited));
        let ran = room.run(OTHER, Some(&journal), &[]);
        assert_eq!((ran.exit, room.sent()), (Some(0), 2), "{}", ran.words);
    }
}

/// The person edited `short`, whose record has no key to compare it with: the run cannot tell the
/// edit from a task that ran again on its own, so it stops before `send` and leaves the choice.
#[test]
fn it_is_refused_when_the_run_cannot_tell_what_changed_the_task_before_it() {
    let (room, journal) = paged_once(PAGED, "echo done");
    let (written, edited) = (r#"[0]" }"#, r#"[0] | ascii_upcase" }"#);
    assert_eq!(PAGED.matches(written).count(), 1);
    room.write("job.nika", &PAGED.replace(written, edited));
    let refused = room.once(OTHER, &journal, &[]);
    refused.is_refused_at_its_turn("short");
}

/// A task before it runs again and fails: `send` is cancelled as any task is, not refused, and its
/// record goes on. Once that task passes again, it is served.
#[test]
fn it_is_cancelled_when_a_task_before_it_fails_again() {
    let (room, journal) = paged_once(PAGED, "echo done");
    std::fs::remove_file(room.at("page")).expect("`page` fails from now on");
    let failed = room.once(OTHER, &journal, &[]);
    assert_eq!(failed.exit, Some(1), "{}", failed.words);
    assert!(failed.ran("page"), "{}", failed.words);
    room.write("page", &page("first line"));
    room.once(OTHER, &room.last(), &[]).is_served();
}

/// `--output json` prints one document: the refusal, with the code of one made before any task.
#[test]
fn its_refusal_has_its_code_on_the_one_json_line() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    let refused = room.once(TEXT, &journal, &["--output", "json"]);
    refused.is_refused();
    assert_eq!(refused.code.as_deref(), Some("resume_effect_not_served"));
}

/// What `send` returned holds a secret only the resume knows: its record still matches.
#[test]
fn it_is_served_when_a_secret_known_only_now_is_in_what_it_returned() {
    let (room, journal) = Room::sent_once("echo a-later-secret", OTHER);
    let served = room.once("a-later-secret", &journal, &[]);
    served.is_served();
    assert!(!served.words.contains("a-later-secret"), "{}", served.words);
}

/// The first run is killed after any line that follows the end of `send`.
#[test]
fn it_is_not_repeated_when_the_first_run_was_killed_after_it() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    let finished = finished_line(&journal);
    let twice = killed_after_each_line(&room, &journal, &finished, OTHER);
    assert_eq!(twice, Vec::<String>::new(), "sent again");
}

/// The line that says `send` ended, whole.
fn finished_line(journal: &Path) -> String {
    let text = std::fs::read_to_string(journal).expect("a journal");
    let ends = |line: &&str| {
        let frame: Value = serde_json::from_str(line).unwrap_or_default();
        let mut fields = frame["fields"].as_array().into_iter().flatten();
        frame["kind"] == "task_completed"
            && fields.any(|field| field["key"] == "task" && field["value"] == "send")
    };
    (text.lines().find(ends).expect("`send` ended")).to_owned()
}

/// The resume that serves it is killed after any of its lines.
#[test]
fn it_is_not_repeated_when_the_leg_that_serves_it_was_killed() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    room.once(OTHER, &journal, &[]).is_served();
    let twice = killed_after_each_line(&room, &room.last(), "\"workflow_started\"", OTHER);
    assert_eq!(twice, Vec::<String>::new(), "sent again");
}

/// The resume that refuses it is killed after any of its lines.
#[test]
fn it_is_not_repeated_when_the_leg_that_refuses_it_was_killed() {
    let (room, journal) = Room::sent_once("echo done", OTHER);
    room.once(TEXT, &journal, &[])
        .is_refused_at_its_turn("first");
    let twice = killed_after_each_line(&room, &room.last(), "\"workflow_started\"", TEXT);
    assert_eq!(twice, Vec::<String>::new(), "sent again");
}

/// The resume that puts its question again is killed after any of its lines.
#[test]
fn it_is_not_repeated_when_the_leg_that_asks_again_was_killed() {
    let (room, asked) = asked_again("echo done", OTHER);
    let twice = killed_after_each_line(&room, &asked, "\"workflow_started\"", OTHER);
    assert_eq!(twice, Vec::<String>::new(), "sent again");
}
