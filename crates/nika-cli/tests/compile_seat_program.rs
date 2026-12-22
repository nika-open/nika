// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite's whole job is the real binary: `Command` is the instrument.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

//! `nika compile` verifies the jq program a seat writes on the seat's own example. The program
//! is the model's text: one that never ends, or that ends the process that runs it, is refused
//! with that reason and the compile returns. The seat is a loopback double on the wire a local
//! engine's base URL override reaches: it scripts a plan and a program, and approves every
//! judge question. No key, no network beyond 127.0.0.1.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[path = "support/hostless.rs"]
mod hostless;

const SOURCE: &str = "./data/tickets.json";
const CLAUSE: &str = "give each ticket a root id equal to the smallest ticket_id among the tickets sharing its email";
const WRITE: &str =
    "save ./out/roots.json as a list of {ticket_id, root_id} objects sorted by ticket_id";

/// The options a judge's closed choice offers when it approves.
const APPROVALS: [&str; 5] = [
    "faithful",
    "carried",
    "consistent",
    "only_requested",
    "no_task",
];

/// The words that open the request for one jq program.
const TRANSFORM: &str = "You write ONE jq program";

/// The seat's plan of the request: one computation the typed stages cannot state.
fn plan() -> Value {
    json!({
        "steps": [
            {"op": "read", "detail": SOURCE, "evidence": format!("read {SOURCE}")},
            {"op": "compute", "evidence": CLAUSE,
                "detail": "Each ticket keeps the smallest ticket of those sharing its email as its root.",
                "computation": {"present": true, "polarity": "keep", "join": "and",
                    "clauses": [], "group_by": "", "aggregations": [], "sort_by": "ticket_id",
                    "order": "asc", "ties": "", "columns": ["ticket_id", "root_id"],
                    "numbers": [], "derived": [], "limit": "", "renames": [], "distinct_by": []}}
        ],
        "effects": [{"verb": "write", "target": "./out/roots.json", "policy": "automatic",
            "evidence": WRITE}],
        "obligations": [], "constraints": [], "unknowns": [],
        "regions": [
            {"text": format!("read {SOURCE},"), "role": "operation"},
            {"text": format!("{CLAUSE},"), "role": "operation"},
            {"text": WRITE, "role": "effect"}
        ],
        "approval_bypass": {"present": false, "evidence": ""}
    })
}

/// The seat's program for the computation, verified on the example it gives.
fn program(jq: &str) -> Value {
    json!({
        "jq": jq, "columns_read": ["ticket_id", "email"],
        "example_input": [
            {"ticket_id": "T-3", "email": "a"},
            {"ticket_id": "T-1", "email": "a"},
            {"ticket_id": "T-2", "email": "b"}
        ],
        "expected_output": [
            {"ticket_id": "T-1", "root_id": "T-1"},
            {"ticket_id": "T-2", "root_id": "T-2"},
            {"ticket_id": "T-3", "root_id": "T-1"}
        ]
    })
}

/// Answer one completion request on `stream` as the double does.
fn answer(stream: &mut TcpStream, jq: &str) -> Option<()> {
    let body = body_of(stream)?;
    let keys = &body["response_format"]["json_schema"]["schema"]["properties"]["choice"]["enum"];
    let offered = |key: &&str| keys.as_array().is_some_and(|k| k.iter().any(|k| k == *key));
    let said = if let Some(approval) = APPROVALS.into_iter().find(offered) {
        json!({"choice": approval})
    } else if body["messages"].to_string().contains(TRANSFORM) {
        program(jq)
    } else {
        plan()
    };
    let body = json!({
        "id": "chatcmpl-seat", "object": "chat.completion", "model": "seat",
        "choices": [{"index": 0, "finish_reason": "stop",
            "message": {"role": "assistant", "content": said.to_string()}}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    })
    .to_string();
    let length = body.len();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\
         Connection: close\r\n\r\n{body}"
    )
    .ok()
}

/// One request's JSON body: the head up to its blank line, then `content-length` bytes.
fn body_of(stream: &mut TcpStream) -> Option<Value> {
    (stream.set_read_timeout(Some(Duration::from_secs(30)))).ok()?;
    let (mut buffer, mut chunk) = (Vec::new(), [0_u8; 8192]);
    loop {
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        buffer.extend_from_slice(&chunk[..read]);
        let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&buffer[..end]).to_lowercase();
        let length: usize = (head.lines())
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse().ok())?;
        if let Some(body) = buffer.get(end + 4..end + 4 + length) {
            return serde_json::from_slice(body).ok();
        }
    }
}

/// `nika compile` of the request, its computation answered by the seat with `jq`; killed, and
/// the test failed, when it does not return within a minute.
fn compiled_with(jq: &str) -> Output {
    let dir = tempfile::tempdir().expect("a directory");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).expect("a home");
    std::fs::create_dir_all(dir.path().join("data")).expect("a folder");
    let rows = json!([
        {"ticket_id": "T-3", "email": "a@x.test", "title": "c"},
        {"ticket_id": "T-1", "email": "a@x.test", "title": "a"}
    ]);
    std::fs::write(dir.path().join("data/tickets.json"), rows.to_string()).expect("the source");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback seat");
    let port = listener.local_addr().expect("its address").port();
    let program = jq.to_owned();
    // Ends with the test process: it holds nothing but its socket.
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = answer(&mut stream, &program);
        }
    });
    let mut compile = hostless::command(env!("CARGO_BIN_EXE_nika"))
        .env("HOME", home)
        .env("NIKA_VLLM_BASE_URL", format!("http://127.0.0.1:{port}/v1"))
        .current_dir(dir.path())
        .args(["compile", "--authoring-model", "vllm/seat"])
        .args(["--authoring-strategy", "off", "--authoring-repairs", "0"])
        .args(["--hot-policy", "off", "--no-knowledge"])
        .arg(format!("read {SOURCE}, {CLAUSE}, {WRITE}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the compile starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    while (compile.try_wait().expect("the compile is looked at")).is_none() {
        if Instant::now() > deadline {
            let _ = compile.kill();
            let _ = compile.wait();
            panic!("the compile did not return within a minute on `{jq}`");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    compile.wait_with_output().expect("the compile ends")
}

/// A program that answers its example is the workflow's compute task. One that never ends and
/// one whose value nests without limit are refused in their own words, and the compile returns
/// with no file rather than hanging or dying.
#[test]
fn a_seats_program_that_does_not_return_is_refused_and_the_compile_returns() {
    let answers = ".records | (group_by(.email) | map((map(.ticket_id) | sort | .[0]) as $root \
                   | map({ticket_id: .ticket_id, root_id: $root})) | add // []) \
                   | sort_by(.ticket_id)";
    let ready = compiled_with(answers);
    let said = String::from_utf8_lossy(&ready.stdout).into_owned();
    assert_eq!(ready.status.code(), Some(0), "{ready:?}");
    assert!(said.contains("tool: nika:jq"), "{said}");

    for (program, reason) in [
        (
            "last(repeat(1))",
            "the program does not end on the example within 10 s",
        ),
        (
            "reduce range(1e6) as $_ (null; [.]) | 1",
            "the program ends the process that runs it on the example: it must build no value \
             nested without limit",
        ),
    ] {
        let refused = compiled_with(program);
        let said = [&refused.stdout[..], &refused.stderr[..]].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        assert_eq!(refused.status.code(), Some(2), "{program}: {refused:?}");
        assert!(said.contains(reason), "{program}: {said}");
        assert!(!said.contains(program), "no candidate carries it: {said}");
    }
}
