// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A trial captures each public GET source once for its conversation and says, in words a
//! person reads, what it ran on and what it did not run.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use nika_service_execution::replay::Capture;

use super::{Observed, Observer, prepare};

const FEED: &str = "https://feed.example/items";

/// A digest: the feed, a model step, and a post to a hook.
fn digest() -> String {
    format!(
        "nika: digest\nmodel: vllm/trial\npermits:\n  tools: [\"nika:fetch\"]\n  net: {{ http: [\"feed.example\", \"hooks.example\"] }}\ntasks:\n  feed:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"{FEED}\", mode: text }} }}\n  summarize:\n    with: {{ text: \"${{{{ tasks.feed.output }}}}\" }}\n    infer: {{ prompt: \"${{{{ with.text }}}}\" }}\n  post:\n    with: {{ text: \"${{{{ tasks.summarize.output }}}}\" }}\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"https://hooks.example/x\", method: POST, body: \"${{{{ with.text }}}}\" }} }}\n"
    )
}

/// An observer serving `FEED` (at 10:42 UTC on day 1), counting what it was asked.
fn serving(asked: &Arc<Mutex<Vec<String>>>) -> Observer {
    let asked = Arc::clone(asked);
    Arc::new(move |url: &str| {
        asked.lock().unwrap().push(url.to_owned());
        if url == FEED {
            let at = (24 * 3600 + 10 * 3600 + 42 * 60) * 1000;
            Ok(Capture::new(url, 200, None, b"hello".to_vec(), at))
        } else {
            Err("not served".to_owned())
        }
    })
}

#[test]
fn a_trial_says_what_it_ran_on_and_what_it_did_not_run() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (root, mut held) = (std::env::temp_dir(), Observed::new());
    let trial = prepare(
        &digest(),
        "fais un résumé",
        (root, None),
        &mut held,
        &serving(&asked),
    );
    let lines: Vec<&str> = trial.words.lines().collect();
    assert_eq!(
        lines[0],
        format!("tried on the pages observed at 10:42 UTC: {FEED} (5 bytes)")
    );
    assert_eq!(
        lines[1],
        "not run: the model step (summarize) · a request other than GET (post) · any effect outside the room"
    );
    assert_eq!(lines.len(), 2, "{lines:?}");
}

/// The steps that read one the trial does not run are named after it, in the workflow's order:
/// they are not tried either (live gauntlet r04 B1, 2026-10-17).
#[test]
fn a_trial_names_the_steps_behind_one_it_does_not_run() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let shaped = digest().replace(
        "  post:\n",
        "  shape:\n    with: { text: \"${{ tasks.summarize.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.text }}\", expression: \".\" } }\n  post:\n",
    );
    let shaped = shaped.replace(
        "tools: [\"nika:fetch\"]",
        "tools: [\"nika:fetch\", \"nika:jq\"]",
    );
    let (root, mut held) = (std::env::temp_dir(), Observed::new());
    let trial = prepare(&shaped, "x", (root, None), &mut held, &serving(&asked));
    let lines: Vec<&str> = trial.words.lines().collect();
    assert_eq!(
        lines.get(2),
        Some(&"nor what reads them: shape"),
        "{lines:?}"
    );
}

/// A file a step behind one the trial does not run writes is named: what the trial reads back of
/// it is never what a run writes (live gauntlet wave 6 r07 B2, 2026-10-18: « _Aucun article…_ »
/// read back as the result, the model steps not run).
#[test]
fn a_trial_says_a_read_back_behind_an_unrun_step_is_no_result() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let saved = digest().replace(
        "  post:\n",
        "  save:\n    with: { text: \"${{ tasks.summarize.output }}\" }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/digest.md\", content: \"${{ with.text }}\" } }\n  post:\n",
    );
    let saved = saved.replace(
        "tools: [\"nika:fetch\"]",
        "tools: [\"nika:fetch\", \"nika:write\"]",
    );
    let (root, mut held) = (std::env::temp_dir(), Observed::new());
    let trial = prepare(&saved, "x", (root, None), &mut held, &serving(&asked));
    let said = "what it read back of `./out/digest.md` comes from steps it did not run: never what a run writes";
    assert!(
        trial.words.lines().any(|line| line == said),
        "{}",
        trial.words
    );
    // A trial with no write behind an unrun step says nothing of the kind.
    let plain = prepare(
        &digest(),
        "x",
        (std::env::temp_dir(), None),
        &mut held,
        &serving(&asked),
    );
    assert!(!plain.words.contains("read back of"), "{}", plain.words);
}

#[test]
fn a_trial_names_an_unrun_file_whose_path_is_a_constant() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let saved = digest().replace(
        "  post:\n",
        "  save:\n    with: { text: \"${{ tasks.summarize.output }}\" }\n    invoke: { tool: \"nika:write\", args: { path: \"${{ const.out_path }}\", content: \"${{ with.text }}\" } }\n  post:\n",
    );
    let saved = saved.replace(
        "tools: [\"nika:fetch\"]",
        "tools: [\"nika:fetch\", \"nika:write\"]",
    );
    let saved = saved.replace(
        "nika: digest\n",
        "nika: digest\nconst: { out_path: ./out/digest.md }\n",
    );
    let trial = prepare(
        &saved,
        "x",
        (std::env::temp_dir(), None),
        &mut Observed::new(),
        &serving(&asked),
    );
    let said = "what it read back of `./out/digest.md` comes from steps it did not run: never what a run writes";
    assert_eq!(
        trial.words.lines().filter(|line| *line == said).count(),
        1,
        "{}",
        trial.words
    );
}

#[test]
fn a_source_is_observed_once_per_conversation() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let observe = serving(&asked);
    let mut held = Observed::new();
    for _ in 0..2 {
        let _ = prepare(
            &digest(),
            "x",
            (std::env::temp_dir(), None),
            &mut held,
            &observe,
        );
    }
    assert_eq!(*asked.lock().unwrap(), [FEED]);
    assert!(held.contains_key(FEED));
}

#[test]
fn a_source_that_cannot_be_observed_is_said_and_never_replayed() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let other = digest().replace(FEED, "https://feed.example/elsewhere");
    let mut held = Observed::new();
    let trial = prepare(
        &other,
        "x",
        (std::env::temp_dir(), None),
        &mut held,
        &serving(&asked),
    );
    assert!(
        trial
            .words
            .starts_with("tried on no page observed from the network\n")
    );
    assert!(
        trial.words.contains("the network (feed)"),
        "{}",
        trial.words
    );
    assert!(
        trial
            .words
            .contains("not observed: https://feed.example/elsewhere (not served)")
    );
    assert!(held.is_empty());
}

/// The line that names a source the trial could not observe repeats no key: the address it
/// refused for one, a parameter whose name says nothing of it, and the address a transport's
/// error repeats are all named without their values.
#[test]
fn an_address_not_observed_is_named_without_its_key() {
    let candidate = "nika: keyed\npermits: { tools: [\"nika:fetch\", \"nika:log\"], net: { http: [\"*.example\"] } }\ntasks:\n  hook:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://hooks.example/services/aB3dE5fG7hJ9kL2mN4pQ6rS8\", mode: text } }\n  sky:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://sky.example/v1?q=Lyon&appid=0123456789abcdef\", mode: text } }\n  say:\n    with: { hook: \"${{ tasks.hook.output }}\", sky: \"${{ tasks.sky.output }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.hook }} ${{ with.sky }}\" } }\n";
    let observe: Observer = Arc::new(|url: &str| {
        if url.contains("hooks") {
            return crate::observe::capture(url);
        }
        Err(format!("connection failed: error for url ({url})"))
    });
    let trial = prepare(
        candidate,
        "x",
        (std::env::temp_dir(), None),
        &mut Observed::new(),
        &observe,
    );
    let named = (trial.words.lines())
        .find_map(|line| line.strip_prefix("not observed: "))
        .unwrap_or_default();
    for key in ["aB3dE5fG7hJ9kL2mN4pQ6rS8", "0123456789abcdef"] {
        assert!(!trial.words.contains(key), "{}", trial.words);
    }
    for words in [
        "https://hooks.example/… (this address carries what looks like a key",
        "https://sky.example/v1?q=…&appid=… (connection failed",
    ] {
        assert!(named.contains(words), "{words}: {named}");
    }
}

#[test]
fn a_conversation_holds_its_pages_within_a_bound() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut held = Observed::new();
    for k in 0..64 {
        let at = format!("https://feed.example/{k}");
        held.insert(at.clone(), Capture::new(at, 200, None, Vec::new(), 0));
    }
    let trial = prepare(
        &digest(),
        "x",
        (std::env::temp_dir(), None),
        &mut held,
        &serving(&asked),
    );
    assert!(asked.lock().unwrap().is_empty(), "nothing more is fetched");
    assert!(
        trial.words.contains("holds 64 pages already"),
        "{}",
        trial.words
    );
    assert_eq!(held.len(), 64);
}

/// What a loopback listener received: the request line of each connection.
fn received(listener: &TcpListener) -> Vec<String> {
    listener.set_nonblocking(true).unwrap();
    let mut lines = Vec::new();
    while let Ok((mut from, _)) = listener.accept() {
        let mut asked = String::new();
        from.set_nonblocking(false).unwrap();
        from.read_to_string(&mut asked).unwrap();
        lines.push(asked.lines().next().unwrap_or_default().to_owned());
    }
    lines
}

/// A trial runs before the person agreed to anything. On a real socket: of a page to read, a
/// page behind the person's answer and a hook nothing reads, the listener receives the first
/// alone, and the words name the two that were not run.
#[test]
fn a_trial_sends_nothing_that_stands_after_a_persons_answer_and_no_final_action() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let observe: Observer = Arc::new(move |url: &str| {
        let path = url.trim_start_matches(&format!("http://{at}")).to_owned();
        let mut to = TcpStream::connect(at).map_err(|e| e.to_string())?;
        write!(to, "GET {path} HTTP/1.1\r\n\r\n").map_err(|e| e.to_string())?;
        Ok(Capture::new(url, 200, None, b"hello".to_vec(), 0))
    });
    let fetch = |path: &str| {
        format!(
            "    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"http://{at}{path}\", mode: text }} }}\n"
        )
    };
    let candidate = format!(
        "nika: release\npermits: {{ tools: [\"nika:fetch\", \"nika:prompt\", \"nika:log\"], net: {{ http: [\"127.0.0.1\"] }} }}\ntasks:\n  notes:\n{}  approve:\n    with: {{ notes: \"${{{{ tasks.notes.output }}}}\" }}\n    invoke: {{ tool: \"nika:prompt\", args: {{ message: \"${{{{ with.notes }}}}\" }} }}\n  promote:\n    after: {{ approve: success }}\n{}  say:\n    with: {{ answer: \"${{{{ tasks.promote.output }}}}\" }}\n    invoke: {{ tool: \"nika:log\", args: {{ message: \"${{{{ with.answer }}}}\" }} }}\n  ping:\n{}",
        fetch("/notes"),
        fetch("/promote"),
        fetch("/ping")
    );
    let trial = prepare(
        &candidate,
        "x",
        (std::env::temp_dir(), None),
        &mut Observed::new(),
        &observe,
    );
    assert_eq!(received(&listener), ["GET /notes HTTP/1.1"]);
    let lines: Vec<&str> = trial.words.lines().collect();
    assert_eq!(
        lines[1],
        "not run: a person (approve) · a web read after a person's answer (promote) · a web read nothing uses (ping) · any effect outside the room"
    );
    assert_eq!(lines[2], "nor what reads them: say");
    assert_eq!(lines.len(), 3, "{lines:?}");
}
