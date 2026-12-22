// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_types,
    clippy::disallowed_methods
)]

//! The words of a provider's refusal never hold the key: the binary against a loopback server.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;

const KEY: &str = "test-Zq7Rt9LmXw2Vb4Nc6Kd8Pf1Gh3Js5";

const LISTING: &str = r#"{"object":"list","data":[{"id":"some-model","object":"model"}]}"#;

/// A server that lists its model and refuses every call (HTTP 401) with `said` as its message;
/// the heads of the calls it refused.
fn refusing(said: &str) -> (u16, mpsc::Receiver<String>) {
    let body = serde_json::json!({ "error": { "message": said } }).to_string();
    answering("401 Unauthorized", body)
}

/// A server that lists its model and answers every call with `refused`, a status and its headers, and
/// `body`; the heads of those calls.
fn answering(refused: &str, body: String) -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let (heads, seen) = mpsc::channel();
    let refused = refused.to_owned();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let head = read_request(&mut stream);
            let (status, body) = if head.starts_with("GET ") {
                ("200 OK", LISTING)
            } else {
                let _ = heads.send(head);
                (refused.as_str(), body.as_str())
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (port, seen)
}

/// Reads one whole request, head and `content-length` body, and returns its head.
fn read_request(stream: &mut TcpStream) -> String {
    let (mut seen, mut chunk) = (Vec::new(), [0_u8; 8192]);
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return String::from_utf8_lossy(&seen).into_owned(),
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
        let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&seen[..end]).into_owned();
        let length: usize = (head.to_lowercase().lines())
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0);
        if seen.len() >= end + 4 + length {
            return head;
        }
    }
}

/// Every file under `dir`, as text.
fn files(dir: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("a folder of the room") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            let bytes = std::fs::read(&path).expect("a file of the room");
            let text = String::from_utf8_lossy(&bytes).into_owned();
            found.push((path.display().to_string(), text));
        }
    }
    found
}

/// Whether `text` holds 6 characters of the key in a row.
fn holds_the_key(text: &str) -> bool {
    (0..=KEY.len() - 6).any(|at| text.contains(&KEY[at..at + 6]))
}

fn media(tool: &str, says: &str) -> String {
    format!(
        "nika: words\npermits:\n  tools: [\"{tool}\"]\n  fs: {{ write: [\"out/**\"] }}\ntasks:\n  \
         step:\n    invoke:\n      tool: {tool}\n      args: {{ provider: local, {says}: \"a star\", \
         output_dir: out }}\n"
    )
}

/// The built binary with `args` in `room`, its provider at `address` and its `key`, each a variable
/// and its value: what it prints.
fn nika(room: &Path, args: &[&str], address: (&str, &str), key: (&str, &str)) -> String {
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", room.join("home"))
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NIKA_KEYCHAIN", "off")
        .env("NO_COLOR", "1")
        .env(address.0, address.1)
        .env(key.0, key.1)
        .stdin(std::process::Stdio::null())
        .current_dir(room)
        .output()
        .expect("the built binary runs");
    [&run.stdout[..], &run.stderr[..]]
        .map(String::from_utf8_lossy)
        .join("\n")
}

const RUN: &[&str] = &["run", "words.nika"];

const COMPILE: &[&str] = &[
    "compile",
    "Review this customer request and harmonise the tone of the support reply",
    "--authoring-model",
    "deepseek/deepseek-v4-pro",
    "--authoring-timeout",
    "5",
    "--authoring-repairs",
    "0",
];

/// `nika compile` stands for the chat providers: the cost admission refuses a chat step over
/// `http`, which is tested in `nika-runtime` (`transport_receipt`).
#[test]
fn the_words_of_a_refusal_never_hold_the_key() {
    let mut wrong = std::collections::BTreeSet::new();
    for (args, workflow, address, path, key) in [
        (
            COMPILE,
            String::new(),
            "NIKA_DEEPSEEK_BASE_URL",
            "/v1/chat/completions",
            "NIKA_DEEPSEEK_API_KEY",
        ),
        (
            RUN,
            media("nika:image_generate", "prompt"),
            "NIKA_IMAGE_LOCAL_URL",
            "",
            "NIKA_IMAGE_LOCAL_API_KEY",
        ),
        (
            RUN,
            media("nika:tts_generate", "text"),
            "NIKA_TTS_LOCAL_URL",
            "",
            "NIKA_TTS_LOCAL_API_KEY",
        ),
    ] {
        for said in [
            format!("{KEY} is refused"),
            format!("the key {KEY} is refused"),
            format!("{}{KEY} refused", "-".repeat(185)),
            format!("{}{KEY} refused", "-".repeat(270)),
            format!("{}{KEY} refused", "-".repeat(380)),
            format!("refused, ends with {}", &KEY[KEY.len() - 9..]),
        ] {
            let (port, seen) = refusing(&said);
            let room = tempfile::tempdir().expect("room");
            std::fs::create_dir(room.path().join("home")).expect("home");
            std::fs::write(room.path().join("words.nika"), &workflow).expect("workflow");
            let url = format!("http://127.0.0.1:{port}{path}");
            let shown = nika(room.path(), args, (address, &url), (key, KEY));
            let head = (seen.try_recv()).unwrap_or_else(|_| panic!("{address}: {shown}"));
            assert!(head.contains(KEY), "{address}: the call carried the key");
            assert!(shown.contains("401"), "{address}: {shown}");
            if holds_the_key(&shown) || !shown.contains("[withheld]") {
                wrong.insert(format!("{address}: printed"));
            }

            let left = files(room.path());
            if left.iter().any(|(_, text)| holds_the_key(text)) {
                wrong.insert(format!("{address}: kept in a file"));
            }
            let kept = |(path, text): &(String, String)| {
                path.ends_with(".ndjson") && text.contains("HTTP 401")
            };
            assert!(
                args != RUN || left.iter().any(kept),
                "{address}: the journal has the refusal"
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same of a key of digits that the server repeats as a number, and of the address a redirect
/// names, whose host reads in lower case.
#[test]
fn a_number_or_the_address_of_a_redirect_never_holds_the_key() {
    const DIGITS: &str = "9081726354102938";
    let found = |leads_to: String| format!("302 Found\r\nlocation: {leads_to}");
    let number = format!(r#"{{"detail":[{{"input":{DIGITS}}}]}}"#);
    let mut wrong = std::collections::BTreeSet::new();
    for (tool, says, address, variable) in [
        (
            "nika:image_generate",
            "prompt",
            "NIKA_IMAGE_LOCAL_URL",
            "NIKA_IMAGE_LOCAL_API_KEY",
        ),
        (
            "nika:tts_generate",
            "text",
            "NIKA_TTS_LOCAL_URL",
            "NIKA_TTS_LOCAL_API_KEY",
        ),
    ] {
        for (key, answer, body) in [
            (DIGITS, "401 Unauthorized".to_owned(), number.clone()),
            (KEY, found(format!("ftp://{KEY}/x")), String::new()),
            (KEY, found(format!("http://{KEY}.invalid/x")), String::new()),
        ] {
            let (port, seen) = answering(&answer, body);
            let room = tempfile::tempdir().expect("room");
            std::fs::create_dir(room.path().join("home")).expect("home");
            std::fs::write(room.path().join("words.nika"), media(tool, says)).expect("workflow");
            let url = format!("http://127.0.0.1:{port}");
            let shown = nika(room.path(), RUN, (address, &url), (variable, key));
            let head = (seen.try_recv()).unwrap_or_else(|_| panic!("{address}: {shown}"));
            assert!(head.contains(key), "{address}: the call carried the key");

            let key = key.to_lowercase();
            let holds = |text: &str| text.to_lowercase().contains(&key[..key.len() - 4]);
            if holds(&shown) || !shown.contains("[withheld]") {
                wrong.insert(format!("{address}: {answer}: printed {shown}"));
            }
            let left = files(room.path());
            if left.iter().any(|(_, text)| holds(text)) {
                wrong.insert(format!("{address}: {answer}: kept in a file"));
            }
            let journal = |(path, text): &(String, String)| {
                path.ends_with(".ndjson") && text.contains("[withheld]")
            };
            if !left.iter().any(journal) {
                wrong.insert(format!("{address}: {answer}: not in the journal"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
