// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's image tool server over real loopback sockets: the bearer is required and
//! compared whole, the host and origin are this port's, the one tool is listed with its strict
//! schema, a call reaches the engine with its references judged as session paths and goes back
//! as MCP image content or a tool error stating the rule, and the server stops once its session
//! is dropped.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;
use std::time::Duration;

use futures_core::Stream;
use nika_kernel::ai::harness::{DrawAnswer, DrawCall, EngineToolServer, EngineToolSession};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use super::{Arguments, BAD_ARGUMENTS, DrawServer, NOT_SERVED};

/// The server's port, read from its mount's endpoint.
fn port(session: &EngineToolSession) -> u16 {
    let url = &session.mount.url;
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .expect("a loopback endpoint");
    rest.trim_end_matches("/mcp").parse().expect("a port")
}

/// One raw request to the server: its status and its JSON body, when it has one.
async fn send(port: u16, key: Option<&str>, origin: Option<&str>, body: &Value) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the port listens");
    let body = body.to_string();
    let mut head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(key) = key {
        head.push_str("Authorization: Bearer ");
        head.push_str(key);
        head.push_str("\r\n");
    }
    if let Some(origin) = origin {
        head.push_str("Origin: ");
        head.push_str(origin);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer));
    read.await.expect("the server answers in time").unwrap();
    let answer = String::from_utf8(answer).expect("an HTTP text answer");
    let status = answer[9..12].parse().expect("a status");
    let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

/// The next call the engine receives, within the deadline.
async fn next_call(session: &mut EngineToolSession) -> DrawCall {
    let next = std::future::poll_fn(|cx| Pin::new(&mut session.calls).poll_next(cx));
    tokio::time::timeout(Duration::from_secs(10), next)
        .await
        .expect("a call arrives in time")
        .expect("the server still serves")
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    let mut call = json!({"jsonrpc": "2.0", "id": id, "method": method});
    call["params"] = params;
    call
}

fn draw(arguments: Value) -> Value {
    let mut params = json!({"name": "draw_image"});
    params["arguments"] = arguments;
    rpc(3, "tools/call", params)
}

/// A request without the bearer, with another one, or with the right one cut is refused `401`,
/// as is a foreign origin `403`; none reaches the engine. The mount renders no bearer.
#[tokio::test]
async fn the_bearer_is_required_whole_and_the_origin_is_this_port() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let port = port(&session);
    let key = session.mount.bearer().to_owned();
    assert_eq!(key.len(), 64, "64 hexadecimal digits");
    assert!(
        key.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert!(!format!("{session:?}").contains(&key));
    let list = rpc(1, "tools/list", json!({}));
    for sent in [None, Some("0".repeat(64)), Some(key[..63].to_owned())] {
        let (status, _) = send(port, sent.as_deref(), None, &list).await;
        assert_eq!(status, 401);
    }
    let foreign = Some("http://example.test");
    assert_eq!(send(port, Some(key.as_str()), foreign, &list).await.0, 403);
    let local = format!("http://localhost:{port}");
    let (status, body) = send(port, Some(key.as_str()), Some(local.as_str()), &list).await;
    assert_eq!(status, 200);
    assert_eq!(body["result"]["tools"][0]["name"], "draw_image");
    let other = DrawServer::new().open(root.path()).unwrap();
    assert_ne!(
        other.mount.bearer(),
        key,
        "each attempt draws its own bearer"
    );
}

/// Each attempt's server is named `nika_draw_` and 16 lowercase hexadecimal digits drawn for it
/// alone, never taken from its bearer, so no server the seat already has bears its name.
#[tokio::test]
async fn each_attempt_s_server_has_a_name_of_its_own() {
    let root = tempfile::tempdir().unwrap();
    let one = DrawServer::new().open(root.path()).unwrap();
    let two = DrawServer::new().open(root.path()).unwrap();
    for session in [&one, &two] {
        let digits = (session.mount.server.strip_prefix("nika_draw_")).expect("the prefix");
        assert_eq!(digits.len(), 16);
        assert!(
            digits
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert!(
            !session.mount.bearer().contains(digits),
            "the name is drawn apart from the bearer"
        );
    }
    assert_ne!(one.mount.server, two.mount.server);
}

/// A request refused from its head is answered at once: a body its head announces and never
/// sends does not hold the answer, since no byte of it is read before the bearer is.
#[tokio::test]
async fn a_request_without_the_bearer_is_refused_before_its_body_is_read() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let port = port(&session);
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the port listens");
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
         Content-Length: 200000\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut answer));
    read.await.expect("answered without the body").unwrap();
    let answer = String::from_utf8(answer).expect("an HTTP text answer");
    assert!(answer.starts_with("HTTP/1.1 401 "), "{answer}");
}

/// A connection that sends no head within its deadline is answered `408` and closed, so an
/// idle client cannot hold its place for the whole request deadline.
#[tokio::test]
async fn a_connection_that_sends_no_head_is_answered_408_in_time() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port(&session)))
        .await
        .expect("the port listens");
    let started = std::time::Instant::now();
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(15), stream.read_to_end(&mut answer));
    read.await
        .expect("answered before the request deadline")
        .unwrap();
    let answer = String::from_utf8(answer).expect("an HTTP text answer");
    assert!(answer.starts_with("HTTP/1.1 408 "), "{answer}");
    assert!(
        started.elapsed() < super::IO_DEADLINE,
        "the head's deadline, not the request's"
    );
}

/// The server serves at most its cap of connections at once: one more waits in the backlog
/// until one of them ends, and is answered then.
#[tokio::test]
async fn a_connection_past_the_cap_waits_for_one_to_end() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let (port, key) = (port(&session), session.mount.bearer().to_owned());
    let mut idle = Vec::new();
    for _ in 0..super::MAX_CONNECTIONS {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("the port listens");
        idle.push(stream);
    }
    let list = rpc(1, "tools/list", json!({}));
    let waiting = tokio::spawn(async move { send(port, Some(key.as_str()), None, &list).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "the connection past the cap waits");
    drop(idle.pop());
    let answered = tokio::time::timeout(Duration::from_secs(10), waiting).await;
    let (status, _) = answered.expect("answered once one ended").unwrap();
    assert_eq!(status, 200);
}

/// A connection refused from its head keeps its place while the server drains what its client
/// may still send, and gives it back at the drain's deadline: the drain counts within the cap.
#[tokio::test]
async fn a_draining_connection_holds_its_place_until_its_deadline() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let (port, key) = (port(&session), session.mount.bearer().to_owned());
    let head =
        format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 10\r\n\r\n");
    let mut draining = Vec::new();
    let mut first_refused = None;
    for _ in 0..super::MAX_CONNECTIONS {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("the port listens");
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut answer));
        read.await.expect("answered from the head").unwrap();
        assert!(
            answer.starts_with(b"HTTP/1.1 401 "),
            "refused from the head"
        );
        first_refused.get_or_insert_with(std::time::Instant::now);
        // Left open and silent: the server drains it until its deadline.
        draining.push(stream);
    }
    let list = rpc(1, "tools/list", json!({}));
    let bound = super::DRAIN_DEADLINE + Duration::from_secs(10);
    let answered = tokio::time::timeout(bound, send(port, Some(key.as_str()), None, &list)).await;
    let (status, _) = answered.expect("answered once a drain ended");
    assert_eq!(status, 200);
    let waited = first_refused.expect("eight refusals").elapsed();
    assert!(
        waited >= super::DRAIN_DEADLINE.saturating_sub(Duration::from_millis(100)),
        "the ninth waited for a drain to end: {waited:?}"
    );
    drop(draining);
}

/// The drain reads what its client sends until a body's bound in all, then returns while the
/// client still holds the connection open: one byte short of the bound it is still reading.
#[tokio::test]
async fn the_drain_returns_at_a_body_s_bound() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let mut client = TcpStream::connect(address).await.unwrap();
    let (server, _) = listener.accept().await.unwrap();
    let draining = tokio::spawn(async move {
        let mut server = server;
        super::drain(&mut server).await;
        server
    });
    client
        .write_all(&b"x".repeat(super::MAX_BODY_BYTES - 1))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!draining.is_finished(), "one byte short of the bound");
    client.write_all(b"x").await.unwrap();
    let returned = tokio::time::timeout(Duration::from_secs(5), draining).await;
    drop(
        returned
            .expect("returned at the bound, the client still open")
            .unwrap(),
    );
    drop(client);
}

/// `initialize` answers the version asked, and `tools/list` the one tool: `prompt` required,
/// `size` and `references` (1 to 8) optional, nothing else.
#[tokio::test]
async fn the_one_tool_is_listed_with_its_strict_schema() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let (port, key) = (port(&session), session.mount.bearer().to_owned());
    let hello = rpc(0, "initialize", json!({"protocolVersion": "2025-06-18"}));
    let (_, body) = send(port, Some(key.as_str()), None, &hello).await;
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(body["result"]["serverInfo"]["name"], "nika");
    let (_, body) = send(
        port,
        Some(key.as_str()),
        None,
        &rpc(1, "tools/list", json!({})),
    )
    .await;
    let tools = body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    let schema = &tools[0]["inputSchema"];
    assert_eq!(schema["required"], json!(["prompt"]));
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["references"]["maxItems"], 8);
    assert_eq!(schema["properties"]["references"]["minItems"], 1);
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert_eq!(send(port, Some(key.as_str()), None, &note).await.0, 202);
}

/// A call reaches the engine with its prompt, its size and its references judged as session
/// paths (one inside, one outside); the image answer goes back as MCP image content and one
/// line of text.
#[tokio::test]
async fn a_call_reaches_the_engine_judged_and_its_image_goes_back() {
    let root = tempfile::tempdir().unwrap();
    let mut session = DrawServer::new().open(root.path()).unwrap();
    let (port, key) = (port(&session), session.mount.bearer().to_owned());
    let arguments = json!({"prompt": "a red boat", "size": "64x64",
        "references": ["refs/a.png", "/elsewhere/b.png"]});
    let asked =
        tokio::spawn(async move { send(port, Some(key.as_str()), None, &draw(arguments)).await });
    let call = next_call(&mut session).await;
    assert_eq!(call.request.prompt, "a red boat");
    assert_eq!(call.request.size.as_deref(), Some("64x64"));
    let judged = call
        .request
        .references
        .clone()
        .expect("a references argument");
    assert_eq!(
        (judged.listed(), judged.more(), judged.outside()),
        (&["refs/a.png".to_owned()][..], 0, 1)
    );
    call.reply.answer(DrawAnswer::Image {
        bytes: b"\x89PNG\r\n\x1a\n".to_vec().into(),
        mime_type: "image/png".to_owned(),
        text: "image 0 of the task's images".to_owned(),
    });
    let (status, body) = asked.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(
        body["result"],
        json!({"content": [
            {"type": "image", "data": "iVBORw0KGgo=", "mimeType": "image/png"},
            {"type": "text", "text": "image 0 of the task's images"}], "isError": false})
    );
}

/// Arguments the strict schema refuses get a tool error stating the rule, and reach no one; a
/// refusal goes back as a tool error; a call whose lane is dropped unanswered is not served.
#[tokio::test]
async fn refused_arguments_and_refused_calls_are_tool_errors() {
    let root = tempfile::tempdir().unwrap();
    let mut session = DrawServer::new().open(root.path()).unwrap();
    let (port, key) = (port(&session), session.mount.bearer().to_owned());
    let nine: Vec<String> = (0..9).map(|n| format!("r{n}.png")).collect();
    for arguments in [
        json!({"prompt": ""}),
        json!({"prompt": "a boat", "style": "ink"}),
        json!({"prompt": "a boat", "size": "8x8"}),
        json!({"prompt": "a boat", "references": []}),
        json!({"prompt": "a boat", "references": nine}),
        json!({"size": "64x64"}),
    ] {
        let (_, body) = send(port, Some(key.as_str()), None, &draw(arguments)).await;
        assert_eq!(body["result"]["isError"], true);
        assert_eq!(body["result"]["content"][0]["text"], BAD_ARGUMENTS);
    }
    let key_a = key.clone();
    let refused = tokio::spawn(async move {
        send(
            port,
            Some(key_a.as_str()),
            None,
            &draw(json!({"prompt": "a boat"})),
        )
        .await
    });
    let call = next_call(&mut session).await;
    call.reply.answer(DrawAnswer::Refused {
        text: "a call past max: on the attempt".to_owned(),
    });
    let (_, body) = refused.await.unwrap();
    assert_eq!(body["result"]["isError"], true);
    assert_eq!(
        body["result"]["content"][0]["text"],
        "a call past max: on the attempt"
    );
    let dropped = tokio::spawn(async move {
        send(
            port,
            Some(key.as_str()),
            None,
            &draw(json!({"prompt": "a boat"})),
        )
        .await
    });
    drop(next_call(&mut session).await);
    let (_, body) = dropped.await.unwrap();
    assert_eq!(body["result"]["content"][0]["text"], NOT_SERVED);
}

/// Once its session is dropped, the server takes no connection.
#[tokio::test]
async fn the_server_stops_when_its_session_is_dropped() {
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let port = port(&session);
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
    drop(session);
    let mut refused = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            refused = true;
            break;
        }
    }
    assert!(refused, "the port still listens after the attempt");
}

/// The server runs on a runtime of its own: opened on a thread with no runtime at all, it
/// answers, and once its session is dropped it takes no connection.
#[test]
fn the_server_needs_no_runtime_of_its_caller() {
    use std::io::{Read as _, Write as _};
    let root = tempfile::tempdir().unwrap();
    let session = DrawServer::new().open(root.path()).unwrap();
    let (port, key) = (port(&session), session.mount.bearer().to_owned());
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let body = rpc(1, "tools/list", json!({})).to_string();
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nAuthorization: Bearer {key}\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert_eq!(answer.get(9..12), Some("200"));
    drop(session);
    let refused = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
    });
    assert!(refused, "the port still listens after the attempt");
}

/// The schema's reading: `auto` is no size, an edge outside 16 to 8192 or another form refuses.
#[test]
fn sizes_read_as_the_builtin_takes_them() {
    let read = |size: &str| Arguments::read(&json!({"prompt": "p", "size": size}));
    assert_eq!(read("auto").map(|a| a.size), Some(None));
    assert_eq!(
        read("1024x768").map(|a| a.size),
        Some(Some("1024x768".to_owned()))
    );
    for refused in ["15x64", "64x9000", "64*64", "x64", "+64x64", "64x64x2"] {
        assert_eq!(read(refused), None, "{refused}");
    }
}
