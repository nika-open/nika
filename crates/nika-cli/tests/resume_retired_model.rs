// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE), whose contract it tests.
#![allow(clippy::disallowed_types)]

//! A resumed run whose finished task asked a model its provider retired since (#1737 · #2511).
//! No run here asks a model: the finished answer is the mock's, journaled as the provider's.

use nika_runtime::resume::ResumeKey;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

#[path = "support/hostless.rs"]
mod hostless;

/// A model its provider answers no more.
const RETIRED: &str = "openai/gpt-5-mini";

/// `say` finishes on `model`; `open` fails until the file `ready` exists.
fn source(model: &str) -> String {
    format!(
        "nika: retired\nmodel: {model}\npermits: {{ tools: [\"nika:read\"], fs: {{ read: [\"./ready\"] }} }}\ntasks:\n  say:\n    infer: {{ prompt: say ok, max_tokens: 1024 }}\n  open:\n    after: {{ say: success }}\n    invoke: {{ tool: \"nika:read\", args: {{ path: ready }} }}\n"
    )
}

/// The definition hash of `say` when `access` serves `model`.
fn say_on(model: &str, access: &str) -> String {
    let infer = json!({
        "prompt": "say ok", "system": null, "model": null, "temperature": null,
        "max_tokens": 1024, "schema": null, "thinking": null, "vision": [],
    });
    let definition = json!({
        "after": [], "when": null, "for_each": null, "max_parallel": null, "fail_fast": null,
        "retry": null, "on_error": null, "timeout_ms": null, "with": {}, "output": {},
        "action": { "infer": infer }, "default_model": model, "access": access,
    });
    ResumeKey::new(
        "say".to_owned(),
        "infer".to_owned(),
        definition,
        Value::Null,
    )
    .definition_hash()
    .expect("a canonical definition")
}

/// The mock's journal as the retired model left it before its retirement: `say` finished under
/// the provider's definition, and the chain is stamped again over the frames.
fn journaled_by_the_provider(journal: &str) -> String {
    let mocked = say_on("mock/echo", "mock");
    assert_eq!(journal.matches(&mocked).count(), 1, "{journal}");
    let journal = journal.replace(&mocked, &say_on(RETIRED, "openai"));
    let mut prev = format!("{:x}", Sha256::digest(b"nika-trace-v1"));
    let mut out = String::new();
    for line in journal.lines().filter(|line| !line.trim().is_empty()) {
        let mut frame: Value = serde_json::from_str(line).expect("a JSON line");
        frame["chain"] = Value::String(prev);
        let stamped = serde_json::to_string(&frame).expect("re-serializes");
        prev = format!("{:x}", Sha256::digest(stamped.as_bytes()));
        out.push_str(&stamped);
        out.push('\n');
    }
    out
}

/// The `--json` lines of `kind` that name `task`.
fn events_for<'a>(stdout: &'a str, kind: &str, task: &str) -> Vec<&'a str> {
    (stdout.lines())
        .filter(|line| line.contains(&format!("\"kind\":\"{kind}\"")))
        .filter(|line| line.contains("\"task\"") && line.contains(&format!("\"{task}\"")))
        .collect()
}

/// #1737 · #2511 · the provider retired a model since the run that finished on it. The resume
/// serves that answer from the journal and asks no model, so it runs what is left; the task still
/// to run on that model is refused before anything starts, with the name to write.
#[test]
fn a_finished_answer_outlives_the_retirement_of_its_model() {
    let room = tempfile::tempdir().expect("isolated room");
    let dir = room.path();
    std::fs::create_dir(dir.join("home")).expect("home");
    let wf = dir.join("retired.nika");
    let write = |text: String| std::fs::write(&wf, text).expect("workflow");
    let run = |resume: &[&str]| {
        let done = hostless::command(env!("CARGO_BIN_EXE_nika"))
            .current_dir(dir)
            .env("HOME", dir.join("home"))
            .env("OPENAI_API_KEY", "synthetic-retired-model-key")
            .args(["run", "retired.nika", "--json", "--color", "never"])
            .args(resume)
            .output()
            .expect("binary runs");
        let read = |bytes| String::from_utf8(bytes).expect("utf8");
        (done.status.code(), read(done.stdout), read(done.stderr))
    };

    write(source("mock/echo"));
    let (code, first, stderr) = run(&[]);
    assert_eq!(code, Some(1), "{first}\n{stderr}");
    assert_eq!(events_for(&first, "task_completed", "say").len(), 1);
    std::fs::write(dir.join("first.ndjson"), journaled_by_the_provider(&first)).expect("trace");

    // The finished answer is served, only `open` runs.
    write(source(RETIRED));
    std::fs::write(dir.join("ready"), "go\n").expect("the file `open` reads");
    let resume = ["--resume", "first.ndjson"];
    let (code, resumed, stderr) = run(&resume);
    assert_eq!(code, Some(0), "{resumed}\n{stderr}");
    assert_eq!(events_for(&resumed, "task_cache_hit", "say").len(), 1);
    assert!(events_for(&resumed, "task_started", "say").is_empty());
    assert_eq!(events_for(&resumed, "task_completed", "open").len(), 1);

    // A task that still asks the retired model refuses before anything starts: `say` once its
    // definition changed, or a task the first run never reached.
    let edited = source(RETIRED).replace("say ok", "say it again");
    let unreached = format!(
        "{}  again:\n    after: {{ open: success }}\n    infer: {{ prompt: again, max_tokens: 1024 }}\n",
        source(RETIRED)
    );
    for file in [edited, unreached] {
        write(file);
        let (code, refused, stderr) = run(&resume);
        assert_eq!(code, Some(2), "{refused}\n{stderr}");
        assert!(!refused.contains("\"kind\":\"task_started\""), "{refused}");
        assert!(
            format!("{refused}{stderr}").contains("write `openai/gpt-6.1-terra`"),
            "{refused}\n{stderr}"
        );
    }
}

/// A resume refused for a retired model touches nothing: the file the failed run left stays where
/// its teardown set it aside, and the resume of the file once its model answers puts it back.
#[test]
fn a_resume_refused_for_its_model_leaves_the_files_set_aside() {
    let room = tempfile::tempdir().expect("isolated room");
    let dir = room.path();
    std::fs::create_dir(dir.join("home")).expect("home");
    let file = |last: &str| {
        let text = format!(
            "nika: aside\nmodel: mock/echo\npermits: {{ tools: [\"nika:read\", \"nika:write\"], fs: {{ read: [\"./ready\"], write: [\"note.txt\"] }} }}\ntasks:\n  note:\n    invoke: {{ tool: \"nika:write\", args: {{ path: note.txt, content: kept }} }}\n  open:\n    after: {{ note: success }}\n    invoke: {{ tool: \"nika:read\", args: {{ path: ready }} }}\n{last}"
        );
        std::fs::write(dir.join("aside.nika"), text).expect("workflow");
    };
    let run = |resume: &[&str]| {
        let done = hostless::command(env!("CARGO_BIN_EXE_nika"))
            .current_dir(dir)
            .env("HOME", dir.join("home"))
            .env("OPENAI_API_KEY", "synthetic-retired-model-key")
            .args(["run", "aside.nika", "--json", "--color", "never"])
            .args(resume)
            .output()
            .expect("binary runs");
        let read = |bytes| String::from_utf8(bytes).expect("utf8");
        (done.status.code(), read(done.stdout), read(done.stderr))
    };
    file("");
    let (code, first, stderr) = run(&[]);
    assert_eq!(code, Some(1), "{first}\n{stderr}");
    let note = dir.join("note.txt");
    assert!(!note.exists(), "the failed run's file is set aside");
    let trace = std::fs::read_dir(dir.join(".nika/traces"))
        .expect("the traces")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("one journal");
    std::fs::write(dir.join("ready"), "go\n").expect("the file `open` reads");
    let resume = ["--resume", trace.to_str().expect("utf8 path")];
    let again = |model: &str| {
        format!(
            "  again:\n    after: {{ open: success }}\n    infer: {{ model: {model}, prompt: again, max_tokens: 1024 }}\n"
        )
    };

    file(&again(RETIRED));
    let (code, refused, stderr) = run(&resume);
    assert_eq!(code, Some(2), "{refused}\n{stderr}");
    assert!(
        format!("{refused}{stderr}").contains("write `openai/gpt-6.1-terra`"),
        "{refused}\n{stderr}"
    );
    assert!(!note.exists(), "a refused resume puts nothing back");

    file(&again("mock/echo"));
    let (code, resumed, stderr) = run(&resume);
    assert_eq!(code, Some(0), "{resumed}\n{stderr}");
    assert_eq!(std::fs::read_to_string(&note).expect("put back"), "kept");
}
