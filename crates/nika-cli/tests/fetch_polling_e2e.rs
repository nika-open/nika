// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// The suite runs the real binary against a loopback server.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

//! Polling a server through `retry.on_codes` (spec 08 · H19): a `mode: jq` program says « not
//! ready » inside the task, and the retry names the code that failure carries. The code is a
//! contract: the shipped example `comfyui-image-chain` waits for its renders on it, and a code
//! that moved would end the wait at the first answer with nothing to say so.

use std::io::{Read as _, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "support/hostless.rs"]
mod hostless;

/// A loopback server that is not ready twice (`{}`), then ready, and how many times it was asked.
fn server_ready_at_the_third_ask() -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let at = listener.local_addr().expect("addr");
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            let mut head = [0_u8; 8192];
            let _ = socket.read(&mut head);
            let body = if count.fetch_add(1, Ordering::SeqCst) < 2 {
                "{}"
            } else {
                r#"{"p1": {"images": ["render.png"]}}"#
            };
            let _ = write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (at, asked)
}

/// The envelope of `nika run --json` for one `poll` task: this `jq:` program, retried on this
/// code, against a server ready at the third ask; and how many times the server was asked.
fn poll(name: &str, program: &str, code: &str) -> (serde_json::Value, usize) {
    let root = std::env::temp_dir().join(format!("nika-poll-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home")).expect("rig dir");
    let (at, asked) = server_ready_at_the_third_ask();
    let file = format!(
        "nika: polls\n\
         permits: {{ tools: [\"nika:fetch\"], net: {{ http: [\"127.0.0.1\"] }} }}\n\
         tasks:\n\
         \x20 poll:\n\
         \x20   retry:\n\
         \x20     max_attempts: 5\n\
         \x20     backoff_strategy: fixed\n\
         \x20     backoff_ms: 5\n\
         \x20     jitter: false\n\
         \x20     on_codes: [{code}]\n\
         \x20   invoke:\n\
         \x20     tool: \"nika:fetch\"\n\
         \x20     args:\n\
         \x20       url: \"http://{at}/history/p1\"\n\
         \x20       mode: jq\n\
         \x20       jq: '{program}'\n\
         outputs:\n\
         \x20 images: \"${{{{ tasks.poll.output }}}}\"\n"
    );
    std::fs::write(root.join("poll.nika"), file).expect("workflow");
    let out = hostless::command(env!("CARGO_BIN_EXE_nika"))
        .args(["run", "poll.nika", "--json"])
        .env("HOME", root.join("home"))
        .current_dir(&root)
        .output()
        .expect("the binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let settled = (stdout.lines())
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["kind"] == "run_settled")
        .unwrap_or_else(|| {
            panic!(
                "no settlement: {stdout}{}",
                String::from_utf8_lossy(&out.stderr)
            )
        });
    let _ = std::fs::remove_dir_all(&root);
    (settled, asked.load(Ordering::SeqCst))
}

/// A program that raises an error while the answer is pending is retried on the jq engine's code,
/// and one that gives no value on the fetch's, until the server is ready.
#[test]
fn a_fetch_waits_for_a_server_through_the_code_its_retry_names() {
    for (name, program, code) in [
        (
            "error",
            "if length == 0 then error(\"still rendering\") else [.[].images[]] end",
            "NIKA-BUILTIN-JQ-001",
        ),
        (
            "none",
            "select(length > 0) | [.[].images[]]",
            "NIKA-BUILTIN-FETCH-001",
        ),
    ] {
        let (settled, asked) = poll(name, program, code);
        assert_eq!(settled["status"], "succeeded", "{name}: {settled}");
        assert_eq!(
            settled["outputs"]["images"],
            serde_json::json!(["render.png"]),
            "{name}: {settled}"
        );
        assert_eq!(asked, 3, "{name}: two answers not ready, then one that is");
    }
}
