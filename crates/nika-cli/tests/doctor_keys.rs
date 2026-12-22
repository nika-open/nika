// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_types,
    clippy::disallowed_methods
)]

//! #2568 · `nika doctor --ping` asks each provider whether it accepts the key a run would send,
//! once, and names the variable the key came from. Before, a dead key read `configured (key
//! present · not validated)` with `--ping` as without it, and the 401 came with the first run.
//!
//! The provider here is a loopback listener behind an operator's base URL, in an environment that
//! holds nothing else: no provider is reached and no key of the machine is read. A key is sent to
//! its provider's own address alone, so what a run of the binary can show is that a server that
//! accepts anything is asked nothing and proves nothing. `key accepted` and `key refused` are
//! judged on a scripted transport (`nika-cli-host`, `doctor::keys`).

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Output;
use std::sync::{Arc, Mutex};

const KEY: &str = "sk-ant-api03-doctor-keys-fixture-not-a-real-key";
const POINTER: &str = "nika doctor --ping   # ask each provider whether it accepts its key";

/// A loopback Anthropic: every request gets `status` and `body`, and its head is kept.
struct Provider {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Provider {
    fn answering(status: &'static str, body: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let heads = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    return;
                };
                heads.lock().expect("heads").push(read_request(&mut stream));
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        Self { port, seen }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("heads").clone()
    }
}

/// Reads one whole request, head and `content-length` body, and returns its lower-cased head.
fn read_request(stream: &mut TcpStream) -> String {
    let (mut seen, mut chunk) = (Vec::new(), [0_u8; 8192]);
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return String::from_utf8_lossy(&seen).to_lowercase(),
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
        let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&seen[..end]).to_lowercase();
        let length: usize = (head.lines())
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0);
        if seen.len() >= end + 4 + length {
            return head;
        }
    }
}

/// `nika args` in an empty room whose environment holds only `extra` and the loopback route.
fn nika(room: &Path, provider: &Provider, args: &[&str], extra: &[(&str, &str)]) -> Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_nika"));
    let base = format!("http://127.0.0.1:{}/v1/messages", provider.port);
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", room)
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NIKA_KEYCHAIN", "off")
        .env("NO_COLOR", "1")
        .env("NIKA_ANTHROPIC_BASE_URL", base)
        .envs(extra.iter().copied())
        .current_dir(room)
        .output()
        .expect("the built binary runs")
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).expect("one JSON document")
}

/// The row of `label` that opens with `id`, on one line.
fn row<'t>(shown: &'t str, id: &str) -> &'t str {
    shown
        .lines()
        .find(|line| line.contains("provider") && line.contains(&format!("{id} — ")))
        .unwrap_or_else(|| panic!("no `{id}` row in:\n{shown}"))
}

/// A server that accepts anything behind an operator's base URL never earns « key accepted »: the
/// row says the key was not checked and names the address, for Anthropic as for every other
/// provider, and nothing is sent.
#[test]
fn a_server_that_accepts_anything_is_asked_nothing_and_named() {
    let provider = Provider::answering("200 OK", r#"{"data":[],"has_more":false}"#);
    let room = tempfile::tempdir().expect("room");
    let origin = format!("http://127.0.0.1:{}", provider.port);
    let operator = format!("{origin}/v1/chat/completions");
    let out = nika(
        room.path(),
        &provider,
        &["doctor", "--ping"],
        &[
            ("ANTHROPIC_API_KEY", KEY),
            ("OPENAI_API_KEY", "sk-proj-doctor-keys-fixture-0000000000"),
            ("NIKA_OPENAI_BASE_URL", operator.as_str()),
        ],
    );
    let shown = text(&out);
    assert!(!shown.contains("key accepted"), "{shown}");
    for (id, upper) in [("anthropic", "ANTHROPIC"), ("openai", "OPENAI")] {
        let row = row(&shown, id);
        assert!(
            row.contains(&format!(
                "configured (key present · not checked: `NIKA_{upper}_BASE_URL` points to \
                 {origin}, not to the provider"
            )) && row.contains(&format!("key from {upper}_API_KEY")),
            "{row}"
        );
    }
    assert!(!shown.contains(POINTER), "the check ran: {shown}");
    assert!(!shown.contains(KEY), "the key never shows");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(provider.seen(), Vec::<String>::new(), "nothing was sent");
}

/// A key pasted with a line break is said to hold one, in the row and in the machine field, and
/// goes nowhere.
#[test]
fn a_key_that_ends_with_a_line_break_says_so() {
    let provider = Provider::answering("200 OK", "{}");
    let room = tempfile::tempdir().expect("room");
    let broken = format!("{KEY}\n");
    let keys = [("ANTHROPIC_API_KEY", broken.as_str())];
    let why = "the key ends with a line break: set it again without it; nothing was sent";
    let shown = text(&nika(room.path(), &provider, &["doctor", "--ping"], &keys));
    let anthropic = row(&shown, "anthropic");
    assert!(
        anthropic.contains(&format!("not checked: {why}) · key from ANTHROPIC_API_KEY")),
        "{anthropic}"
    );
    assert!(!shown.contains(KEY), "the key never shows");
    let machine = nika(
        room.path(),
        &provider,
        &["doctor", "--ping", "--json"],
        &keys,
    );
    assert_eq!(json(&machine)["key_checks"][0]["reason"], why);
    assert!(!text(&machine).contains(KEY), "the key never shows");
    assert_eq!(provider.seen(), Vec::<String>::new(), "nothing was sent");
}

#[test]
fn the_machine_projection_adds_the_checks_and_keeps_every_other_count() {
    let provider = Provider::answering("401 Unauthorized", "{}");
    let room = tempfile::tempdir().expect("room");
    // The engine's own variable comes first on the ladder: it is the one a run sends.
    let keys = [("NIKA_ANTHROPIC_API_KEY", KEY), ("ANTHROPIC_API_KEY", KEY)];
    let offline = nika(room.path(), &provider, &["doctor", "--json"], &keys);
    let pinged = nika(
        room.path(),
        &provider,
        &["doctor", "--ping", "--json"],
        &keys,
    );
    assert_eq!(provider.seen(), Vec::<String>::new(), "nothing was sent");
    let (offline, pinged, raw) = (json(&offline), json(&pinged), text(&pinged));
    let origin = format!("http://127.0.0.1:{}", provider.port);
    assert!(offline.get("key_checks").is_none(), "{offline}");
    assert_eq!(
        pinged["key_checks"],
        serde_json::json!([{
            "provider": "anthropic",
            "key_from": "NIKA_ANTHROPIC_API_KEY",
            "endpoint": origin,
            "result": "not_checked",
            "http_status": null,
            "reason": format!(
                "`NIKA_ANTHROPIC_BASE_URL` points to {origin}, not to the provider, so no answer \
                 would judge the key; nothing was sent"
            ),
        }])
    );
    assert_eq!(pinged["summary"]["fail"], offline["summary"]["fail"]);
    for field in ["access", "cascade", "adoption_state"] {
        assert_eq!(pinged.get(field), offline.get(field), "{field}");
    }
    assert!(!raw.contains(KEY), "the key never shows");
}

#[test]
fn an_offline_doctor_names_the_check_once_and_sends_nothing() {
    let provider = Provider::answering("200 OK", "{}");
    let room = tempfile::tempdir().expect("room");
    let one = [("ANTHROPIC_API_KEY", KEY)];
    let two = [
        ("ANTHROPIC_API_KEY", KEY),
        ("OPENAI_API_KEY", "sk-proj-doctor-keys-fixture-0000000000"),
    ];
    for keys in [&one[..], &two[..]] {
        let shown = text(&nika(room.path(), &provider, &["doctor"], keys));
        assert_eq!(shown.matches(POINTER).count(), 1, "{shown}");
        let anthropic = row(&shown, "anthropic");
        assert!(
            anthropic.contains("configured (key present · not validated)"),
            "{anthropic}"
        );
    }
    let none = text(&nika(room.path(), &provider, &["doctor"], &[]));
    assert_eq!(
        none.matches(POINTER).count(),
        0,
        "no key, no pointer: {none}"
    );
    assert!(provider.seen().is_empty(), "offline");
}

/// `nika explain` teaches the refused key and its check before pins and aliases.
#[test]
fn the_lesson_of_a_failed_call_opens_with_the_refused_key() {
    let provider = Provider::answering("200 OK", "{}");
    let room = tempfile::tempdir().expect("room");
    let out = nika(room.path(), &provider, &["explain", "NIKA-INFER-001"], &[]);
    let shown = text(&out);
    let folded = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    let key = folded
        .find("it refused the key: the message names the variable the key came from, and `nika doctor --ping`")
        .unwrap_or_else(|| panic!("no refused key in:\n{shown}"));
    let pins = folded.find("envelope-only").expect("the pins are taught");
    assert!(key < pins, "{shown}");
}
