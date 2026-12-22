// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): spawning it is
// its job (the resume_e2e.rs carve-out class).
#![allow(clippy::disallowed_types)]

//! A finished effect is never repeated for a value the journal does not hold.
//!
//! Seven tasks print one page too large for a journal line, then `publish` appends a line to a
//! file and prints the page again: every one of those tasks cites the same two values kept
//! beside the journal. The run then waits at a gate, or fails. Resumed, `publish` is served
//! from the journal and the file holds one line. Where a value kept there is larger than a
//! resume holds and a task left to run reads it, nothing runs at all: the refusal names the
//! task, the size, the bound and the way out, and only the operator's own `--from` runs the
//! task again. Where none does, the task is done and the run goes on.
//!
//! `login` prints its secret, which no journal keeps, before `publish`: the run goes on too, and
//! `login` runs again only for a task that reads what it printed.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// One page: its `task_completed` frame is over twice the journal's 1 MiB line bound, so its
/// `output` and its `outcome` both sit beside the journal.
const PAGE_BYTES: usize = 1_500_000;

/// More than a resume holds, as the length of a sparse file: no byte of it is ever read.
const TOO_LARGE: u64 = 5 * 1024 * 1024 * 1024;

/// How the run ends after `publish`.
#[derive(Clone, Copy)]
enum End {
    /// At a gate, answered by the resume.
    Gate,
    /// On a task that fails until `ok` exists.
    Failure,
}

/// Whether a task after the end of the run reads what `page` printed.
#[derive(Clone, Copy, PartialEq)]
enum Reader {
    Left,
    None,
}

fn workflow(end: End, reader: Reader) -> String {
    let mut lines = vec![
        "nika: big-page".to_owned(),
        "permits:".to_owned(),
        "  exec: [\"cat\", \"sh\"]".to_owned(),
        "  tools: [\"nika:prompt\", \"nika:jq\"]".to_owned(),
        "  fs:".to_owned(),
        "    read: [\"./page.txt\", \"./publish.sh\", \"./finish.sh\", \"./ok\"]".to_owned(),
        "    write: [\"./sent.log\", \"./done.log\"]".to_owned(),
        "tasks:".to_owned(),
    ];
    let mut before: Option<String> = None;
    for task in ["page", "s1", "s2", "s3", "s4", "s5", "s6"] {
        lines.push(format!("  {task}:"));
        if let Some(before) = &before {
            lines.push(format!("    after: {{ {before}: success }}"));
        }
        lines.push("    exec: { command: [\"cat\", \"page.txt\"] }".to_owned());
        before = Some(task.to_owned());
    }
    lines.push("  publish:".to_owned());
    lines.push("    after: { s6: success }".to_owned());
    lines.push("    exec: { command: [\"sh\", \"publish.sh\"] }".to_owned());
    match end {
        End::Gate => lines.extend(
            [
                "  gate:",
                "    after: { publish: success }",
                "    invoke:",
                "      tool: \"nika:prompt\"",
                "      args: { mode: confirm, message: \"go on?\" }",
                "  finish:",
                "    with: { go: \"${{ tasks.gate.output }}\" }",
                "    when: ${{ with.go == true }}",
                "    exec: { command: [\"sh\", \"finish.sh\"] }",
            ]
            .map(str::to_owned),
        ),
        End::Failure => lines.extend(
            [
                "  finish:",
                "    after: { publish: success }",
                "    exec: { command: [\"sh\", \"finish.sh\"] }",
            ]
            .map(str::to_owned),
        ),
    }
    if reader == Reader::Left {
        lines.extend(
            [
                "  count:",
                "    after: { finish: success }",
                "    with: { page: \"${{ tasks.page.output }}\" }",
                "    invoke:",
                "      tool: \"nika:jq\"",
                "      args: { input: \"${{ with.page }}\", expression: \"length\" }",
            ]
            .map(str::to_owned),
        );
    }
    lines.join("\n") + "\n"
}

/// A project whose workflow ran once, up to its gate or its failure.
struct Room {
    dir: tempfile::TempDir,
    end: End,
}

impl Room {
    fn ran_once(end: End, reader: Reader) -> Self {
        let room = Self::with(end, &workflow(end, reader));
        let line = "0123456789abcde\n";
        room.write("page.txt", &line.repeat(PAGE_BYTES / line.len()));
        room.write("publish.sh", "echo sent >> sent.log\ncat page.txt\n");
        room.stopped()
    }

    /// `login` prints its secret, then `publish` sends, and the run stops at its `end`.
    fn logged_in(end: End, reader: Reader) -> Self {
        let room = Self::with(end, &login_workflow(end, reader));
        room.stopped()
    }

    fn with(end: End, workflow: &str) -> Self {
        let room = Self {
            dir: tempfile::tempdir().expect("isolated room"),
            end,
        };
        room.write(
            "login.sh",
            "echo in >> login.log\necho \"session for $TOKEN\"\n",
        );
        room.write("publish.sh", "echo sent >> sent.log\necho published\n");
        room.write("finish.sh", "test -f ok || exit 7\necho done >> done.log\n");
        room.write("big.nika", workflow);
        for log in ["login.log", "sent.log", "done.log"] {
            room.write(log, "");
        }
        room
    }

    /// The first run, up to its gate or its failure.
    fn stopped(self) -> Self {
        if matches!(self.end, End::Gate) {
            self.write("ok", "");
        }
        let first = self.nika(&["run", "big.nika", "--color", "never"]);
        let stopped = match self.end {
            End::Gate => Some(4),
            End::Failure => Some(1),
        };
        assert_eq!(first.status.code(), stopped, "{}", said(&first));
        assert_eq!(self.lines("sent.log"), 1, "published once");
        self.write("ok", "");
        self
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.path().join(name), text).expect(name);
    }

    fn lines(&self, name: &str) -> usize {
        std::fs::read_to_string(self.path().join(name))
            .expect(name)
            .lines()
            .count()
    }

    fn nika(&self, args: &[&str]) -> Output {
        let home = self.path().join(".home");
        std::fs::create_dir_all(&home).expect("isolated home");
        Command::new(env!("CARGO_BIN_EXE_nika"))
            .args(args)
            .current_dir(self.path())
            .stdin(Stdio::null())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("NIKA_KEYCHAIN", "off")
            .env("NIKA_HARNESS_HOSTS", "off")
            .env("SIGN_TOKEN", "s3cr3t-value-0123456789")
            .env("NIKA_RUN_KEY_FILE", self.path().join("absent-key"))
            .env("NIKA_RUN_PUB_FILE", self.path().join("absent-pub"))
            .output()
            .expect("the binary runs")
    }

    /// The journals under `.nika/traces`, oldest first.
    fn journals(&self) -> Vec<PathBuf> {
        let traces = self.path().join(".nika/traces");
        let mut found: Vec<PathBuf> = (std::fs::read_dir(traces).expect("traces"))
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
            .collect();
        found.sort();
        found
    }

    /// Resume the first journal, with `more` arguments and the answer its gate waits for.
    fn resume(&self, more: &[&str]) -> Output {
        self.resume_of(&self.journals().remove(0), more)
    }

    fn resume_of(&self, journal: &Path, more: &[&str]) -> Output {
        let journal = journal.to_string_lossy().into_owned();
        let mut args = vec!["run", "big.nika", "--resume", &journal, "--color", "never"];
        if matches!(self.end, End::Gate) {
            args.extend(["--answer", "gate=true"]);
        }
        args.extend(more);
        self.nika(&args)
    }

    /// The values the first journal keeps beside it.
    fn kept(&self) -> Vec<PathBuf> {
        let mut values = self.journals().remove(0).into_os_string();
        values.push(".values");
        (std::fs::read_dir(PathBuf::from(values)).expect("values beside"))
            .map(|entry| entry.expect("entry").path())
            .collect()
    }

    /// Make every value beside the first journal longer than a resume holds.
    fn outgrow(&self) {
        let kept = self.kept();
        assert_eq!(kept.len(), 2, "one `output` and one `outcome`: {kept:?}");
        for value in kept {
            (std::fs::OpenOptions::new().write(true).open(&value))
                .and_then(|file| file.set_len(TOO_LARGE))
                .expect("a longer value");
        }
    }
}

fn said(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout)
            .chars()
            .take(4000)
            .collect::<String>(),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The frames of a `--json` stream naming `task`, by kind.
fn kinds_for(output: &Output, task: &str) -> Vec<String> {
    (String::from_utf8_lossy(&output.stdout).lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|frame| {
            (frame["fields"].as_array().into_iter().flatten())
                .any(|kv| kv["key"] == "task" && kv["value"] == task)
        })
        .filter_map(|frame| frame["kind"].as_str().map(str::to_owned))
        .collect()
}

fn served_once(end: End) {
    let room = Room::ran_once(end, Reader::Left);
    let resumed = room.resume(&["--json"]);
    assert_eq!(resumed.status.code(), Some(0), "{}", said(&resumed));
    for task in ["page", "s6", "publish"] {
        let kinds = kinds_for(&resumed, task);
        assert!(
            kinds.contains(&"task_cache_hit".to_owned())
                && !kinds.contains(&"task_started".to_owned()),
            "{task} is served, never run again: {kinds:?}"
        );
    }
    assert_eq!(room.lines("done.log"), 1, "the rest of the run ran");
    assert_eq!(room.lines("sent.log"), 1, "published exactly once");
}

fn refused_whole(end: End) {
    let room = Room::ran_once(end, Reader::Left);
    room.outgrow();
    let refused = room.resume(&[]);
    let text = said(&refused);
    assert_eq!(refused.status.code(), Some(3), "{text}");
    for part in [
        "task `page`",
        "`output`",
        "5120.0 MiB",
        "4096.0 MiB",
        "nothing ran",
        "--from page",
        "what the finished `page`, `s1`, `s2`, `s3`, `s4`, `s5`, `s6`, `publish` did is done again",
    ] {
        assert!(text.contains(part), "the refusal says {part}: {text}");
    }
    assert!(!text.contains("run live"), "{text}");
    let envelope = room.resume(&["--output", "json"]);
    let envelope: Value = serde_json::from_slice(&envelope.stdout).expect("one JSON document");
    assert_eq!(
        envelope["error"]["code"], "resume_value_too_large",
        "{envelope}"
    );
    assert_eq!(room.journals().len(), 1, "a refused resume leaves no trace");
    assert_eq!(room.lines("done.log"), 0, "nothing ran");
    assert_eq!(room.lines("sent.log"), 1, "published exactly once");
    // The operator's own word, and only that, runs the finished tasks again.
    let from = room.resume(&["--from", "page"]);
    assert_eq!(from.status.code(), Some(0), "{}", said(&from));
    assert_eq!(room.lines("sent.log"), 2, "`--from` ran it again");
}

/// A run that printed a secret, then sent, as the released 0.129.0 recorded it on macOS: its
/// paths, its permit checks and its price tables are left out, and its chain is stamped again.
const RECORDED: (&str, &str) = (
    include_str!("fixtures/recorded-0.129.0/login-then-fail.nika"),
    include_str!("fixtures/recorded-0.129.0/login-then-fail.ndjson"),
);

/// The workflow of [`RECORDED`], its `finish` behind a gate for [`End::Gate`], with a task that
/// reads what `login` printed for [`Reader::Left`].
fn login_workflow(end: End, reader: Reader) -> String {
    let (head, _) = (RECORDED.0.split_once("  finish:\n")).expect("its last task");
    let mut text = match end {
        End::Failure => RECORDED.0.to_owned(),
        End::Gate => format!(
            "{head}  gate:\n    after: {{ publish: success }}\n    invoke:\n      tool: \
             \"nika:prompt\"\n      args: {{ mode: confirm, message: \"go on?\" }}\n  finish:\n    \
             with: {{ go: \"${{{{ tasks.gate.output }}}}\" }}\n    when: ${{{{ with.go == true }}}}\n    \
             exec: {{ command: [\"sh\", \"finish.sh\"] }}\n"
        ),
    };
    if reader == Reader::Left {
        text.push_str(
            "  use:\n    after: { finish: success }\n    with: { session: \
             \"${{ tasks.login.output }}\" }\n    when: ${{ with.session != \"\" }}\n    invoke: { \
             tool: \"nika:jq\", args: { input: [1], expression: \"length\" } }\n",
        );
    }
    text
}

/// How many times `login`, `publish` and `finish` ran.
fn ran(room: &Room) -> [usize; 3] {
    ["login.log", "sent.log", "done.log"].map(|log| room.lines(log))
}

const DONE: &str = "`login` is done and does not run again: its value was not kept, and nothing \
                    left to run reads it";
const AGAIN: &str = "`login` runs again: its output holds a secret and is not kept";

/// `login` → `publish` → the end: the run goes on, and neither runs a second time.
#[test]
fn a_program_that_printed_its_secret_is_done_when_nothing_reads_it() {
    for end in [End::Gate, End::Failure] {
        let room = Room::logged_in(end, Reader::None);
        let resumed = room.resume(&[]);
        let text = said(&resumed);
        assert_eq!(resumed.status.code(), Some(0), "{text}");
        assert_eq!(ran(&room), [1, 1, 1], "{text}");
        assert_eq!(text.matches(DONE).count(), 1, "{text}");
        assert!(!text.contains("s3cr3t"), "{text}");
    }
}

/// The task that is done stays done when the resume itself stops and is resumed in its turn.
#[test]
fn a_task_done_without_its_value_stays_done_for_the_next_resume() {
    let room = Room::logged_in(End::Failure, Reader::None);
    std::fs::remove_file(room.path().join("ok")).expect("ok");
    let stopped = room.resume(&[]);
    assert_eq!(stopped.status.code(), Some(1), "{}", said(&stopped));
    room.write("ok", "");
    let first = room.journals();
    let second = (first.iter())
        .find(|journal| {
            let text = std::fs::read_to_string(journal).expect("a journal");
            text.contains("\"kind\":\"task_cache_hit\"")
        })
        .expect("the journal of the resume");
    let resumed = room.resume_of(second, &[]);
    let text = said(&resumed);
    assert_eq!(resumed.status.code(), Some(0), "{text}");
    assert_eq!(ran(&room), [1, 1, 1], "{text}");
    assert_eq!(text.matches(DONE).count(), 1, "{text}");
}

/// A task left to run reads what `login` printed: `login` runs again, named, and `publish`,
/// which finished after it, is served.
#[test]
fn a_program_that_printed_its_secret_runs_again_for_its_reader() {
    for end in [End::Gate, End::Failure] {
        let room = Room::logged_in(end, Reader::Left);
        let resumed = room.resume(&[]);
        let text = said(&resumed);
        assert_eq!(resumed.status.code(), Some(0), "{text}");
        assert_eq!(ran(&room), [2, 1, 1], "{text}");
        assert_eq!(text.matches(AGAIN).count(), 1, "{text}");
    }
}

/// The operator's own `--from` runs `login` again and every task after it, `publish` included.
#[test]
fn asking_for_a_done_task_runs_it_and_what_follows() {
    let room = Room::logged_in(End::Gate, Reader::None);
    let resumed = room.resume(&["--from", "login"]);
    let text = said(&resumed);
    assert_eq!(resumed.status.code(), Some(0), "{text}");
    assert_eq!(ran(&room), [2, 2, 1], "{text}");
}

/// Seven pages and a `publish` whose value no resume holds, nothing left to read them: done.
#[test]
fn a_value_no_resume_holds_stops_nothing_when_no_task_reads_it() {
    let room = Room::ran_once(End::Gate, Reader::None);
    room.outgrow();
    let resumed = room.resume(&[]);
    let text = said(&resumed);
    assert_eq!(resumed.status.code(), Some(0), "{text}");
    assert_eq!(ran(&room), [0, 1, 1], "{text}");
    assert!(
        text.contains("`s6`, `publish` are done and do not run again: their values were not kept"),
        "{text}"
    );
}

/// The journal 0.129.0 left of the same run, resumed by this engine.
#[test]
fn a_journal_of_0_129_0_that_masked_a_secret_repeats_no_send() {
    use sha2::{Digest as _, Sha256};
    for (reader, counts, line) in [
        (Reader::None, [0, 0, 1], DONE),
        (Reader::Left, [1, 0, 1], AGAIN),
    ] {
        let room = Room::with(End::Failure, &login_workflow(End::Failure, reader));
        room.write("ok", "");
        let here = (room.path().canonicalize())
            .map(|path| nika_runtime::project_root_fingerprint(&path).expect("a fingerprint"))
            .expect("a real folder");
        let mut chain = format!("{:x}", Sha256::digest(b"nika-trace-v1"));
        let mut journal = String::new();
        for frame in RECORDED.1.lines() {
            let mut frame: Value = serde_json::from_str(frame).expect("a frame");
            for field in frame["fields"].as_array_mut().expect("fields") {
                if field["key"] == "project_root_fingerprint" {
                    field["value"] = here.as_str().into();
                }
            }
            frame["chain"] = chain.into();
            let frame = frame.to_string();
            chain = format!("{:x}", Sha256::digest(frame.as_bytes()));
            journal.push_str(&frame);
            journal.push('\n');
        }
        room.write("recorded.ndjson", &journal);
        let recorded = room.path().join("recorded.ndjson");
        let resumed = room.resume_of(&recorded, &["--resume-compat", "0.129.0"]);
        let text = said(&resumed);
        assert_eq!(resumed.status.code(), Some(0), "{text}");
        assert_eq!(ran(&room), counts, "`publish` had already sent: {text}");
        assert_eq!(text.matches(line).count(), 1, "{text}");
    }
}

#[test]
fn an_answered_gate_does_not_publish_again() {
    served_once(End::Gate);
}

#[test]
fn a_resume_after_a_failure_does_not_publish_again() {
    served_once(End::Failure);
}

#[test]
fn an_answer_over_a_value_no_resume_holds_runs_nothing() {
    refused_whole(End::Gate);
}

#[test]
fn a_resume_after_a_failure_over_a_value_no_resume_holds_runs_nothing() {
    refused_whole(End::Failure);
}
