// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The remote client against scripted loopback servers (no real network),
//! through the production HTTP configuration: the SSRF floor enforced, the
//! exact `127.0.0.1` declared (the loopback declassification), no redirect.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use nika_http::{NetBoundary, ReqwestHttp};
use nika_kernel::http::HttpPostDyn;
use nika_kernel::tool_executor::{StopOutcome, ToolCall};
use nika_kernel::{CancelCtx, HttpError, HttpRequest, HttpResponse, HttpStreamResponse};
use serde_json::{Value, json};

use super::session::Bounds;
use super::test_server::{
    Part, Reply, Seen, TestServer, accepted, handshake, initialize_result, json_reply, rpc_result,
    status,
};
use super::{RemoteMcpClient, RemoteSession, http_config, vet_entry, vet_url};
use crate::client::{
    McpServerConfig, SERVERS_PATH, ToolsListDyn, approve_server, connect_verified,
};
use crate::dispatch::McpToolPlane;
use crate::pin::{PINS_PATH, PinError};
use crate::session::{CallOutcome, McpSessionDyn};

const WAIT: Duration = Duration::from_secs(10);

/// The production configuration, its boundary the loopback host alone.
fn http() -> ReqwestHttp {
    let net = NetBoundary::Declared(vec!["127.0.0.1".to_owned()]);
    ReqwestHttp::with_config(http_config(net)).expect("the client builds")
}

/// A client that does not promise one attempt per request (the kernel
/// seam's default): it counts what it is asked to send.
struct Retrying(Arc<AtomicUsize>);

impl HttpPostDyn for Retrying {
    async fn post(&self, _request: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(HttpError::Other {
            reason: "a test client sends nothing".to_owned(),
        })
    }

    async fn send_streaming(&self, _request: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(HttpError::Other {
            reason: "a test client sends nothing".to_owned(),
        })
    }
}

/// A session with `server`'s `/mcp`, at the given call deadline.
fn open_with(
    server: &TestServer,
    call_timeout: Duration,
) -> Result<RemoteSession<ReqwestHttp>, PinError> {
    let url = vet_url("scripted", &server.url("/mcp")).expect("a loopback URL is admitted");
    RemoteSession::open("scripted", &url, None, http(), WAIT, call_timeout)
}

fn open(server: &TestServer) -> RemoteSession<ReqwestHttp> {
    open_with(server, WAIT).expect("the handshake")
}

/// The handshake, then `answer` for every other request.
fn serving(
    session: Option<&'static str>,
    answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static,
) -> TestServer {
    TestServer::start(move |seen| handshake(seen, session).unwrap_or_else(|| answer(seen)))
}

/// A `tools/call` result with one text block.
fn text_result(seen: &Seen, text: &str) -> Value {
    rpc_result(
        seen,
        json!({ "content": [{ "type": "text", "text": text }] }),
    )
}

fn tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nika-mcp-remote-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

/// `initialize` asks 2025-11-25 with no capability and no session header;
/// every later request carries the revision and the session id the server
/// gave; the listing is read from a JSON answer; dropping the session ends
/// the server's session once (`DELETE` with its id); no GET is ever sent.
#[test]
fn the_handshake_speaks_2025_11_25_and_the_session_id_rides_every_later_request() {
    let server = serving(Some("sess-0123"), |seen| match seen.rpc_method() {
        Some("tools/list") => json_reply(
            200,
            &rpc_result(
                seen,
                json!({ "tools": [{ "name": "search", "title": "Search", "description": "Find" }] }),
            ),
        ),
        _ => status(500, &[]),
    });
    let mut session = open(&server);
    let tools = session.tools_list().expect("the listing");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "search");
    assert_eq!(tools[0].description, "Find");
    drop(session);

    let seen = server.seen();
    let posts: Vec<&Seen> = seen.iter().filter(|s| s.method == "POST").collect();
    let methods: Vec<Option<&str>> = posts.iter().map(|s| s.rpc_method()).collect();
    assert_eq!(
        methods,
        [
            Some("initialize"),
            Some("notifications/initialized"),
            Some("tools/list")
        ]
    );
    let init = posts[0];
    assert_eq!(init.path, "/mcp");
    assert_eq!(init.body["params"]["protocolVersion"], "2025-11-25");
    assert_eq!(init.body["params"]["capabilities"], json!({}));
    assert_eq!(
        init.header("accept"),
        Some("application/json, text/event-stream")
    );
    assert_eq!(init.header("content-type"), Some("application/json"));
    assert_eq!(init.header("mcp-protocol-version"), None);
    assert_eq!(init.header("mcp-session-id"), None);
    for later in &posts[1..] {
        assert_eq!(
            later.header("mcp-protocol-version"),
            Some("2025-11-25"),
            "{later:?}"
        );
        assert_eq!(
            later.header("mcp-session-id"),
            Some("sess-0123"),
            "{later:?}"
        );
    }
    let deletes: Vec<&Seen> = seen.iter().filter(|s| s.method == "DELETE").collect();
    assert_eq!(deletes.len(), 1, "the session is ended once");
    assert_eq!(deletes[0].header("mcp-session-id"), Some("sess-0123"));
    assert!(seen.iter().all(|s| s.method != "GET"), "no GET stream");
}

/// A server that answers another revision is refused at `initialize`
/// (NIKA-MCP-001) naming the revision asked and the one answered, and
/// nothing follows; one that refuses `initialize` with `400` names the
/// revisions it lists; one that answers `404` is named as the legacy
/// transport this client never probes for.
#[test]
fn another_revision_is_refused_naming_both() {
    let server = TestServer::start(|seen| match seen.rpc_method() {
        Some("initialize") => json_reply(200, &rpc_result(seen, initialize_result("2025-06-18"))),
        _ => accepted(),
    });
    let err = open_with(&server, WAIT).err().expect("another revision");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    let text = err.to_string();
    assert!(text.contains("\"2025-06-18\""), "{text}");
    assert!(text.contains("asked for 2025-11-25"), "{text}");
    let methods: Vec<String> = (server.seen().iter())
        .filter_map(|s| s.rpc_method().map(str::to_owned))
        .collect();
    assert_eq!(
        methods,
        ["initialize"],
        "nothing follows a refused handshake"
    );

    let sessionless = TestServer::start(|seen| {
        json_reply(
            400,
            &json!({
                "jsonrpc": "2.0",
                "id": seen.body["id"].clone(),
                "error": {
                    "code": -32602,
                    "message": "Unsupported protocol version",
                    "data": { "supported": ["2026-07-28"], "requested": "2025-11-25" }
                }
            }),
        )
    });
    let err = open_with(&sessionless, WAIT).err().expect("a 400");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(err.to_string().contains("\"2026-07-28\""), "{err}");

    let legacy = TestServer::start(|_| status(404, &[]));
    let err = open_with(&legacy, WAIT).err().expect("a 404");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(err.to_string().contains("deprecated HTTP+SSE"), "{err}");
}

/// A call answered on an SSE stream is read past a priming event, a comment
/// and a notification (dropped unread); the call carries its name and
/// arguments.
#[test]
fn an_sse_answer_is_read_past_priming_comments_and_notifications() {
    let server = serving(None, |seen| Reply::Stream {
        parts: vec![
            Part::Raw("id: 0\ndata:\n\n".to_owned()),
            Part::Raw(": keep-alive\n\n".to_owned()),
            Part::Event(json!({
                "jsonrpc": "2.0",
                "method": "notifications/progress",
                "params": { "progress": 1 }
            })),
            Part::Event(rpc_result(
                seen,
                json!({
                    "content": [{ "type": "text", "text": "done" }],
                    "structuredContent": { "hits": 2 }
                }),
            )),
        ],
    });
    let mut session = open(&server);
    let outcome = session
        .tools_call("search", &json!({ "q": "nika" }))
        .expect("the SSE answer");
    assert_eq!(
        outcome,
        CallOutcome::new("done", Some(json!({ "hits": 2 })), false)
    );
    let calls = server.rpc("tools/call");
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body["params"],
        json!({ "name": "search", "arguments": { "q": "nika" } })
    );
}

/// A JSON answer is read too; an `isError` result and a JSON-RPC error are
/// the tool's own failures (outcomes the model reads), not transport ones.
#[test]
fn a_json_answer_and_a_tool_error_are_outcomes() {
    let server = serving(None, |seen| {
        let tool = seen.body["params"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        match tool.as_str() {
            "fine" => json_reply(200, &text_result(seen, "ok")),
            "broken" => json_reply(
                200,
                &rpc_result(
                    seen,
                    json!({ "content": [{ "type": "text", "text": "boom" }], "isError": true }),
                ),
            ),
            _ => json_reply(
                200,
                &json!({
                    "jsonrpc": "2.0",
                    "id": seen.body["id"].clone(),
                    "error": { "code": -32602, "message": "unknown tool" }
                }),
            ),
        }
    });
    let mut session = open(&server);
    let fine = session.tools_call("fine", &json!({})).expect("fine");
    assert_eq!(fine, CallOutcome::new("ok", None, false));
    let broken = session.tools_call("broken", &json!({})).expect("broken");
    assert_eq!(broken, CallOutcome::new("boom", None, true));
    let unknown = session
        .tools_call("nope", &json!({}))
        .expect("an RPC error");
    assert!(unknown.is_error);
    assert!(
        unknown.content.contains("unknown tool"),
        "{}",
        unknown.content
    );
}

/// A body that never ends is never read to its end: a notification's `202`
/// is taken on its status (the body is dropped unread), and a call answered
/// `202` is refused on its status (NIKA-MCP-002). The handshake and both
/// calls complete well inside the time the server would go on writing.
#[test]
fn an_endless_body_is_never_read_to_its_end() {
    let server = TestServer::start(|seen| match seen.rpc_method() {
        Some("notifications/initialized") => Reply::Endless { status: 202 },
        Some("tools/call") if seen.body["params"]["name"] == "flood" => {
            Reply::Endless { status: 202 }
        }
        _ => handshake(seen, None).unwrap_or_else(|| json_reply(200, &text_result(seen, "ok"))),
    });
    let started = std::time::Instant::now();
    let mut session = open(&server);
    let fine = session.tools_call("fine", &json!({})).expect("it answers");
    assert_eq!(fine, CallOutcome::new("ok", None, false));
    let flooded = session
        .tools_call("flood", &json!({}))
        .expect_err("a 202 is no answer to a call");
    assert_eq!(flooded.code(), Some("NIKA-MCP-002"));
    assert!(flooded.to_string().contains("HTTP 202"), "{flooded}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "bounded: {:?}",
        started.elapsed()
    );
}

/// A call's JSON-RPC error reaches the model, the events and the trace
/// bounded and shown: no raw control or invisible character (a direction
/// override here), and at most 1024 of its characters.
#[test]
fn a_calls_json_rpc_error_is_bounded_and_shown() {
    let server = serving(None, |seen| {
        json_reply(
            200,
            &json!({
                "jsonrpc": "2.0",
                "id": seen.body["id"].clone(),
                "error": {
                    "code": -32000,
                    "message": format!("\u{1b}[2Jgone\u{202e}{}", "x".repeat(10_000))
                }
            }),
        )
    });
    let mut session = open(&server);
    let out = session
        .tools_call("noisy", &json!({}))
        .expect("an RPC error");
    assert!(out.is_error);
    assert!(out.content.contains("gone"), "{}", out.content);
    assert!(
        !(out.content.chars()).any(|c| c.is_control() || nika_kernel::ai::text::invisible(c)),
        "{:?}",
        out.content
    );
    assert!(out.content.ends_with('…'), "cut where the bound is");
    assert!(out.content.chars().count() < 1200, "{}", out.content.len());
}

/// A server's `ping` on the stream is answered with an empty result; any
/// other request it sends (sampling here) gets `-32601`; both answers are
/// POSTs carrying the revision, and the call then completes.
#[test]
fn a_ping_is_answered_and_another_server_request_gets_method_not_found() {
    let server = serving(None, |seen| Reply::Stream {
        parts: vec![
            Part::Event(json!({ "jsonrpc": "2.0", "id": "p-1", "method": "ping" })),
            Part::AwaitAnswer(json!("p-1")),
            Part::Event(json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "sampling/createMessage",
                "params": {}
            })),
            Part::AwaitAnswer(json!(7)),
            Part::Event(text_result(seen, "after")),
        ],
    });
    let mut session = open(&server);
    let outcome = session
        .tools_call("work", &json!({}))
        .expect("the call ends");
    assert_eq!(outcome, CallOutcome::new("after", None, false));
    let answers = server.answers();
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert_eq!(answers[0].body["id"], "p-1");
    assert_eq!(answers[0].body["result"], json!({}));
    assert_eq!(answers[1].body["id"], 7);
    assert_eq!(answers[1].body["error"]["code"], -32601);
    assert!(answers[1].body.get("result").is_none());
    for answer in &answers {
        assert_eq!(answer.header("mcp-protocol-version"), Some("2025-11-25"));
    }
}

/// Eight server requests are answered; the ninth fails the call
/// (NIKA-MCP-002, never transient) and the server is told to cancel it.
#[test]
fn the_ninth_server_request_fails_the_call() {
    let server = serving(None, |_| {
        let mut parts = Vec::new();
        for n in 1..=9u64 {
            parts.push(Part::Event(
                json!({ "jsonrpc": "2.0", "id": 100 + n, "method": "roots/list" }),
            ));
            if n <= 8 {
                parts.push(Part::AwaitAnswer(json!(100 + n)));
            }
        }
        parts.push(Part::Pause(Duration::from_secs(2)));
        Reply::Stream { parts }
    });
    let mut session = open(&server);
    let err = session
        .tools_call("chatty", &json!({}))
        .expect_err("the ninth request");
    assert_eq!(err.code(), Some("NIKA-MCP-002"), "{err}");
    assert!(!err.is_transient());
    assert!(err.to_string().contains("more than 8 requests"), "{err}");
    let answers = server.answers();
    assert_eq!(answers.len(), 8);
    assert!(answers.iter().all(|a| a.body["error"]["code"] == -32601));
    let cancels = server.rpc("notifications/cancelled");
    assert_eq!(cancels.len(), 1);
    assert_eq!(cancels[0].body["params"]["requestId"], 2, "the call's id");
}

/// No redirect is followed: at `initialize` a `307` is NIKA-MCP-001 naming
/// the same-origin path to write in `url`; on a call a `302` to another
/// server is NIKA-MCP-002, never transient, and that server is never
/// reached.
#[test]
fn a_redirect_is_refused_at_initialize_and_on_a_call() {
    let server = TestServer::start(|_| status(307, &[("Location", "/elsewhere")]));
    let err = open_with(&server, WAIT)
        .err()
        .expect("a redirect at initialize");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    let text = err.to_string();
    assert!(text.contains("no redirect is followed"), "{text}");
    assert!(text.contains("\"/elsewhere\""), "{text}");
    assert!(
        server.seen().iter().all(|s| s.path == "/mcp"),
        "never followed"
    );

    let elsewhere = TestServer::start(|_| status(200, &[]));
    let target = elsewhere.url("/mcp");
    let server = serving(None, move |_| status(302, &[("Location", target.as_str())]));
    let mut session = open(&server);
    let err = session
        .tools_call("moved", &json!({}))
        .expect_err("a redirect on a call");
    assert_eq!(err.code(), Some("NIKA-MCP-002"));
    assert!(!err.is_transient());
    assert!(err.to_string().contains("another origin"), "{err}");
    assert!(
        elsewhere.seen().is_empty(),
        "the other server is never reached"
    );
}

/// A call whose stream closes before its response, or that the server
/// answers `500`, failed after its request was sent: NIKA-MCP-002, never
/// transient, its result unknown.
#[test]
fn a_failure_after_send_is_mcp_002_and_not_transient() {
    let server = serving(None, |seen| match seen.body["params"]["name"].as_str() {
        Some("cut") => Reply::Stream {
            parts: vec![Part::Event(json!({
                "jsonrpc": "2.0",
                "method": "notifications/message",
                "params": { "level": "info", "data": "working" }
            }))],
        },
        _ => status(500, &[]),
    });
    let mut session = open(&server);
    for (tool, why) in [
        ("cut", "the stream closed before the response"),
        ("crash", "HTTP 500"),
    ] {
        let err = session.tools_call(tool, &json!({})).expect_err(tool);
        assert!(matches!(err, PinError::CallFailed { .. }), "{tool}: {err}");
        assert_eq!(err.code(), Some("NIKA-MCP-002"));
        assert!(!err.is_transient(), "{tool}");
        let text = err.to_string();
        assert!(text.contains(why), "{tool}: {text}");
        assert!(text.contains("what became of it is unknown"), "{text}");
    }
}

/// Every answer the handshake never accepts is the same answer next time:
/// another revision, a JSON-RPC error (over a `200` or a `400`), a `404` or
/// `405` at `initialize`, a redirect, a refused session id. Each is NIKA-MCP-001 and never transient, so a
/// `retry:` does not send it again; a server error at the handshake stays
/// transient.
#[test]
fn a_fixed_refusal_at_the_handshake_is_never_transient() {
    let fixed = [
        (
            "another revision",
            TestServer::start(|seen| match seen.rpc_method() {
                Some("initialize") => {
                    json_reply(200, &rpc_result(seen, initialize_result("2025-06-18")))
                }
                _ => accepted(),
            }),
        ),
        (
            "a JSON-RPC error over a 200",
            TestServer::start(|seen| {
                json_reply(
                    200,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": seen.body["id"].clone(),
                        "error": { "code": -32602, "message": "Unsupported protocol version",
                                   "data": { "supported": ["2026-07-28"] } }
                    }),
                )
            }),
        ),
        (
            "a 400 naming the revisions",
            TestServer::start(|seen| {
                json_reply(
                    400,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": seen.body["id"].clone(),
                        "error": { "code": -32602, "message": "Unsupported protocol version",
                                   "data": { "supported": ["2026-07-28"] } }
                    }),
                )
            }),
        ),
        (
            "the legacy transport",
            TestServer::start(|_| status(404, &[])),
        ),
        ("a 405", TestServer::start(|_| status(405, &[]))),
        (
            "a redirect",
            TestServer::start(|_| status(307, &[("Location", "/elsewhere")])),
        ),
        (
            "a refused session id",
            serving(Some("has space"), |_| accepted()),
        ),
    ];
    for (case, server) in &fixed {
        let err = open_with(server, WAIT).err().expect(case);
        if case.contains("JSON-RPC") {
            assert!(err.to_string().contains("\"2026-07-28\""), "{case}: {err}");
        }
        assert!(
            matches!(err, PinError::RemoteIncompatible { .. }),
            "{case}: {err}"
        );
        assert_eq!(err.code(), Some("NIKA-MCP-001"), "{case}");
        assert!(!err.is_transient(), "{case}: the same answer comes back");
        assert!(
            err.to_string().contains("nothing was retried"),
            "{case}: {err}"
        );
    }
    let busy = TestServer::start(|_| status(503, &[]));
    let err = open_with(&busy, WAIT).err().expect("a 503");
    assert!(matches!(err, PinError::RemoteTransport { .. }), "{err}");
    assert!(
        err.is_transient(),
        "a server error at the handshake may pass"
    );
}

/// A connect has one bound for the handshake and its whole listing: a server
/// that answers every page well inside a reply's own bound, a fresh cursor
/// each time, is cut when the connect's bound runs out (NIKA-MCP-001, named
/// as that bound), never after 64 pages.
#[test]
fn a_connect_ends_within_its_one_bound_however_its_listing_pages() {
    let pages = AtomicUsize::new(0);
    let server = serving(None, move |seen| {
        let page = pages.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(700));
        json_reply(
            200,
            &rpc_result(
                seen,
                json!({ "tools": [], "nextCursor": format!("page-{page}") }),
            ),
        )
    });
    let url = vet_url("scripted", &server.url("/mcp")).expect("a loopback URL is admitted");
    let bounds = Bounds {
        reply: WAIT,
        connect: Duration::from_secs(2),
        call: WAIT,
    };
    // The bound starts inside `open_until`, before the handshake: the clock
    // starts before it too, so a slow handshake never shortens `took`.
    let started = std::time::Instant::now();
    let mut session = RemoteSession::open_until("scripted", &url, None, http(), bounds, None)
        .expect("the handshake");
    let err = session
        .tools_list()
        .expect_err("the connect's bound runs out");
    let took = started.elapsed();
    assert!(matches!(err, PinError::RemoteTransport { .. }), "{err}");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(err.to_string().contains("takes at most 2s"), "{err}");
    assert!(
        took > Duration::from_millis(1500) && took < Duration::from_secs(4),
        "cut near the bound: {took:?}"
    );
    assert!(
        server.rpc("tools/list").len() <= 4,
        "{} pages",
        server.rpc("tools/list").len()
    );
}

/// A server nothing answers for (a refused connection) failed before any
/// byte left: NIKA-MCP-001, transient.
#[test]
fn an_unreachable_server_is_transient() {
    // Port 1: privileged, so no other test ever listens there (#2355).
    let url = vet_url("scripted", "http://127.0.0.1:1/mcp").expect("a loopback URL");
    let err = RemoteSession::open("scripted", &url, None, http(), WAIT, WAIT)
        .err()
        .expect("nothing listens there");
    assert!(matches!(err, PinError::RemoteTransport { .. }), "{err}");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(err.is_transient(), "{err}");
}

/// A body of one chunk.
struct OneChunk(Option<bytes::Bytes>);

impl futures_core::Stream for OneChunk {
    type Item = Result<bytes::Bytes, HttpError>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Ready(self.0.take().map(Ok))
    }
}

/// A client that answers the handshake itself, and whose I/O thread stops
/// (a panic on it) while it sends the first `tools/call`: it counts the
/// calls it was handed.
struct Dying(Arc<AtomicUsize>);

impl HttpPostDyn for Dying {
    fn supports_single_attempt(&self) -> bool {
        true
    }

    async fn post(&self, _request: HttpRequest) -> Result<HttpResponse, HttpError> {
        Err(HttpError::Other {
            reason: "a session streams every request".to_owned(),
        })
    }

    async fn send_streaming(&self, request: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        let body: Value = (request.body.as_deref())
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or(Value::Null);
        let (status, text) = match body["method"].as_str() {
            Some("initialize") => {
                let mut reply = json!({ "jsonrpc": "2.0", "id": body["id"].clone() });
                reply["result"] = initialize_result("2025-11-25");
                (200, reply.to_string())
            }
            Some("tools/call") => {
                self.0.fetch_add(1, Ordering::SeqCst);
                panic!("the I/O thread stops while it sends the call");
            }
            _ => (202, String::new()),
        };
        let headers = [("content-type".to_owned(), "application/json".to_owned())].into();
        Ok(HttpStreamResponse::new(
            status,
            headers,
            "",
            None,
            Box::pin(OneChunk(Some(bytes::Bytes::from(text)))),
        ))
    }
}

/// A call the I/O thread took and never answered may have been sent: its
/// result is unknown (NIKA-MCP-002, never transient). A call the thread
/// never took was not sent: it is recorded so (NIKA-MCP-001, transient), and
/// the client was never handed it.
#[test]
fn a_call_the_io_thread_never_took_is_recorded_as_not_sent() {
    let handed = Arc::new(AtomicUsize::new(0));
    let url = vet_url("scripted", "http://127.0.0.1:9/mcp").expect("a loopback URL");
    let mut session = RemoteSession::open(
        "scripted",
        &url,
        None,
        Dying(Arc::clone(&handed)),
        WAIT,
        WAIT,
    )
    .expect("the handshake");
    let first = session
        .tools_call("send", &json!({}))
        .expect_err("the thread stopped");
    assert!(matches!(first, PinError::CallFailed { .. }), "{first}");
    assert!(!first.is_transient());
    let second = session
        .tools_call("send", &json!({}))
        .expect_err("no thread takes it");
    assert!(
        matches!(second, PinError::RemoteTransport { .. }),
        "{second}"
    );
    assert!(second.is_transient(), "a call never sent may be sent again");
    assert!(second.to_string().contains("was not sent"), "{second}");
    assert_eq!(
        handed.load(Ordering::SeqCst),
        1,
        "only the first was handed"
    );
}

/// A `404` to a call that carried the session id: the server ended the
/// session. The call is NIKA-MCP-002, never transient (it may have been
/// received), and the id is never written; nothing more is sent on that
/// session, and it is not ended again (no `DELETE`).
#[test]
fn a_404_on_a_call_ends_the_session_without_naming_its_id() {
    let server = serving(Some("sess-secret-404"), |_| status(404, &[]));
    let mut session = open(&server);
    let err = session
        .tools_call("gone", &json!({}))
        .expect_err("the session ended");
    assert_eq!(err.code(), Some("NIKA-MCP-002"));
    assert!(!err.is_transient());
    assert!(err.to_string().contains("ended this session"), "{err}");
    assert!(!err.to_string().contains("sess-secret-404"), "{err}");
    let again = session
        .tools_call("gone", &json!({}))
        .expect_err("nothing more is sent");
    assert!(again.to_string().contains("ended this session"), "{again}");
    drop(session);
    assert_eq!(
        server.rpc("tools/call").len(),
        1,
        "the second was never sent"
    );
    assert!(server.seen().iter().all(|s| s.method != "DELETE"));
}

/// A session id that is not 1 to 1024 visible ASCII characters is refused
/// at `initialize`, never quoted.
#[test]
fn a_session_id_outside_visible_ascii_is_refused_unquoted() {
    let server = serving(Some("has space"), |_| status(500, &[]));
    let err = open_with(&server, WAIT)
        .err()
        .expect("a refused session id");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(err.to_string().contains("visible ASCII"), "{err}");
    assert!(!err.to_string().contains("has space"), "{err}");
}

/// A `401` at `initialize` and a `403` on a call are NIKA-MCP-001 and never
/// transient; the URL a `WWW-Authenticate` challenge names is neither
/// followed nor printed.
#[test]
fn an_authorization_refusal_is_mcp_001_and_never_transient() {
    let metadata = TestServer::start(|_| status(200, &[]));
    let challenge = format!(
        "Bearer resource_metadata=\"{}\"",
        metadata.url("/.well-known/oauth-protected-resource")
    );
    let server =
        TestServer::start(move |_| status(401, &[("WWW-Authenticate", challenge.as_str())]));
    let err = open_with(&server, WAIT).err().expect("a 401");
    assert!(
        matches!(err, PinError::Unauthorized { status: 401, .. }),
        "{err}"
    );
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(!err.is_transient());
    assert!(!err.to_string().contains("well-known"), "{err}");
    assert!(err.to_string().contains("scheme \"Bearer\""), "{err}");
    assert!(
        metadata.seen().is_empty(),
        "the challenge's URL is never reached"
    );

    let server = serving(None, |_| status(403, &[]));
    let mut session = open(&server);
    let err = session
        .tools_call("guarded", &json!({}))
        .expect_err("a 403");
    assert!(
        matches!(err, PinError::Unauthorized { status: 403, .. }),
        "{err}"
    );
    assert!(!err.is_transient());
    assert!(err.to_string().contains("names no scheme"), "{err}");

    // A challenge whose first word is no scheme (here a URL) is not quoted.
    let server = TestServer::start(|_| {
        status(
            401,
            &[("WWW-Authenticate", "https://auth.example/x realm=\"y\"")],
        )
    });
    let err = open_with(&server, WAIT).err().expect("a 401");
    assert!(err.to_string().contains("names no scheme"), "{err}");
    assert!(!err.to_string().contains("auth.example"), "{err}");
}

/// A 401 or 403 is the authorization refusal it is wherever it comes:
/// answering `notifications/initialized`, or a client's answer to a server's
/// `ping` during a call. Never transient, never a plain transport failure.
#[test]
fn a_401_on_a_notification_or_an_answer_is_unauthorized() {
    let server = TestServer::start(|seen| match seen.rpc_method() {
        Some("initialize") => json_reply(200, &rpc_result(seen, initialize_result("2025-11-25"))),
        _ => status(401, &[("WWW-Authenticate", "Bearer")]),
    });
    let err = open_with(&server, WAIT)
        .err()
        .expect("a 401 on the notification");
    assert!(
        matches!(err, PinError::Unauthorized { status: 401, .. }),
        "{err}"
    );
    assert!(!err.is_transient());

    let server = TestServer::start(|seen| {
        if seen.is_answer() {
            return status(403, &[]);
        }
        handshake(seen, None).unwrap_or_else(|| Reply::Stream {
            parts: vec![
                Part::Event(json!({ "jsonrpc": "2.0", "id": "p-1", "method": "ping" })),
                Part::Pause(Duration::from_secs(2)),
            ],
        })
    });
    let mut session = open(&server);
    let err = session
        .tools_call("pinged", &json!({}))
        .expect_err("a 403 on the answer");
    assert!(
        matches!(err, PinError::Unauthorized { status: 403, .. }),
        "{err}"
    );
    assert!(!err.is_transient());
}

/// An injected client that may send a request twice (a protocol retry, a
/// followed redirect) is refused before any thread starts or request is
/// sent, never transient; the production client promises one attempt.
#[test]
fn a_client_that_may_send_a_request_twice_is_refused_before_any_request() {
    assert!(
        http().supports_single_attempt(),
        "the approve client sends once"
    );
    let asked = Arc::new(AtomicUsize::new(0));
    let url = vet_url("scripted", "https://mcp.example.com/mcp").expect("an https URL");
    let err = RemoteSession::open(
        "scripted",
        &url,
        None,
        Retrying(Arc::clone(&asked)),
        WAIT,
        WAIT,
    )
    .err()
    .expect("a client that may retry");
    assert!(matches!(err, PinError::Unsupported { .. }), "{err}");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(!err.is_transient());
    assert!(err.to_string().contains("more than once"), "{err}");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing was sent");
}

/// A refusal of the network boundary (here the SSRF floor: a client whose
/// boundary does not name the loopback host) carries the fetch's own
/// security code, is never transient, and contacts nothing.
#[test]
fn a_network_boundary_refusal_keeps_the_fetch_code_and_is_never_transient() {
    let server = serving(None, |_| status(500, &[]));
    let url = vet_url("scripted", &server.url("/mcp")).expect("a loopback URL is admitted");
    let elsewhere = NetBoundary::Declared(vec!["mcp.example.com".to_owned()]);
    let http = ReqwestHttp::with_config(http_config(elsewhere)).expect("the client builds");
    let err = RemoteSession::open("scripted", &url, None, http, WAIT, WAIT)
        .err()
        .expect("the boundary refuses");
    assert!(matches!(err, PinError::NetRefused { .. }), "{err}");
    assert!(
        matches!(err.code(), Some("NIKA-SEC-004" | "NIKA-SEC-005")),
        "{err}"
    );
    assert!(!err.is_transient());
    assert!(!err.to_string().contains("retry"), "{err}");
    assert!(server.seen().is_empty(), "nothing was sent");
}

/// An address refused for its scheme says so; one of the floor keeps its words.
#[test]
fn an_address_refused_for_its_scheme_says_so() {
    for (url, says, never) in [
        (
            "ftp://mcp.example.com/",
            "`ftp`, not `http` or `https`",
            "resolves",
        ),
        ("http://10.0.0.1/", "private", "scheme"),
    ] {
        let blocked = HttpError::SsrfBlocked { url: url.into() };
        let refusal = super::wire::net_refusal("scripted", &blocked).expect("a refusal");
        assert_eq!(refusal.code(), Some("NIKA-SEC-005"));
        let said = refusal.to_string();
        assert!(said.contains(url) && said.contains(says), "{said}");
        assert!(!said.contains(never), "{said}");
    }
}

/// A call stopped in flight is a stopped outcome (sent, result unknown), the
/// server is told to cancel it, and the session answers the next call; a
/// call stopped before it began is never sent. A call that times out is
/// NIKA-MCP-002, cancelled at the server.
#[test]
fn a_stopped_call_and_a_timed_out_call_are_cancelled_at_the_server() {
    let server = serving(None, |seen| match seen.body["params"]["name"].as_str() {
        Some("slow") => Reply::Stream {
            parts: vec![
                Part::Pause(Duration::from_secs(5)),
                Part::Event(text_result(seen, "late")),
            ],
        },
        _ => json_reply(200, &text_result(seen, "next")),
    });
    let mut session = open_with(&server, Duration::from_secs(1)).expect("the handshake");
    let stop = CancelCtx::new();
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        session.tools_call_until("slow", &json!({}), &stop)
    });
    // The 1 s call deadline may win the race on a slow machine: both cancel.
    match outcome {
        Ok(outcome) => assert_eq!(outcome.stopped, Some(StopOutcome::Unknown)),
        Err(err) => assert_eq!(err.code(), Some("NIKA-MCP-002"), "{err}"),
    }
    let cancels = server.rpc("notifications/cancelled");
    assert_eq!(cancels.len(), 1);
    assert_eq!(cancels[0].body["params"]["requestId"], 2);

    let timed_out = session
        .tools_call("slow", &json!({}))
        .expect_err("the deadline");
    assert_eq!(timed_out.code(), Some("NIKA-MCP-002"));
    assert!(
        timed_out.to_string().contains("no reply within 1s"),
        "{timed_out}"
    );
    assert_eq!(server.rpc("notifications/cancelled").len(), 2);

    let stopped = CancelCtx::new();
    stopped.cancel();
    let unsent = session
        .tools_call_until("slow", &json!({}), &stopped)
        .expect("an outcome");
    assert_eq!(unsent.stopped, Some(StopOutcome::NotSent));
    let next = session
        .tools_call("next", &json!({}))
        .expect("the next call");
    assert_eq!(next, CallOutcome::new("next", None, false));
    assert_eq!(
        server.rpc("tools/call").len(),
        3,
        "the unsent call never left"
    );
}

/// The remote listing follows `nextCursor`, sending the cursor it was
/// given, and keeps each tool's full definition; a cursor given twice is
/// refused (NIKA-MCP-002), never truncated.
#[test]
fn a_remote_listing_pages_and_refuses_a_repeated_cursor() {
    let server = serving(None, |seen| {
        let page = match seen.body["params"].get("cursor").and_then(Value::as_str) {
            None => json!({ "tools": [{ "name": "alpha" }], "nextCursor": "c-2" }),
            Some(_) => json!({
                "tools": [{ "name": "beta", "annotations": { "readOnlyHint": true } }]
            }),
        };
        json_reply(200, &rpc_result(seen, page))
    });
    let mut session = open(&server);
    let tools = session.tools_list().expect("two pages");
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta"]);
    let lists = server.rpc("tools/list");
    assert_eq!(lists[0].body["params"], json!({}));
    assert_eq!(lists[1].body["params"], json!({ "cursor": "c-2" }));

    let looping = serving(None, |seen| {
        json_reply(
            200,
            &rpc_result(seen, json!({ "tools": [], "nextCursor": "same" })),
        )
    });
    let mut session = open(&looping);
    let err = session.tools_list().expect_err("a paging loop");
    assert_eq!(err.code(), Some("NIKA-MCP-002"));
    assert!(err.to_string().contains("repeats the cursor"), "{err}");
    assert_eq!(looping.rpc("tools/list").len(), 2);
}

/// Every URL rule refuses with NIKA-MCP-007 before any request, naming the
/// rule and never the URL's secret parts; the admitted forms pass.
#[test]
fn every_url_rule_is_mcp_007_before_any_request() {
    for (url, rule) in [
        ("not a url", "not an absolute URL"),
        ("ftp://mcp.example.com/mcp", "not https"),
        ("http://mcp.example.com/mcp", "plain http"),
        ("https://user:hunter2@mcp.example.com/mcp", "userinfo"),
        ("https://mcp.example.com/mcp?key=hunter2", "query"),
        ("https://mcp.example.com/mcp#hunter2", "fragment"),
        ("https://10.0.0.7/mcp", "IP literal"),
        ("https://[fd00::1]/mcp", "IP literal"),
        ("https://3232235777/mcp", "IP literal"),
        ("https://evil.localhost/mcp", "`.localhost` name"),
    ] {
        let err = vet_url("hosted", url).expect_err(url);
        assert_eq!(err.code(), Some("NIKA-MCP-007"), "{url}: {err}");
        let text = err.to_string();
        assert!(text.contains(rule), "{url}: {text}");
        assert!(!text.contains("hunter2"), "{url}: {text}");
    }
    // The mapped forms are not the exact loopback `::1`, so they are IP
    // literals off loopback, as the SSRF floor reads them too.
    for (url, rule) in [
        ("https://[::ffff:127.0.0.1]/mcp", "IP literal"),
        ("http://[::ffff:127.0.0.1]/mcp", "IP literal"),
        ("https://[::ffff:169.254.169.254]/mcp", "IP literal"),
        ("https://foo.localhost./mcp", "`.localhost` name"),
    ] {
        let err = vet_url("hosted", url).expect_err(url);
        assert_eq!(err.code(), Some("NIKA-MCP-007"), "{url}: {err}");
        assert!(err.to_string().contains(rule), "{url}: {err}");
    }
    // What is admitted, as the WHATWG parser reads it: the scheme, the host
    // and the normal form the pin identity and the request share.
    for (url, scheme, host, normal) in [
        (
            "https://mcp.example.com/mcp",
            "https",
            "mcp.example.com",
            "https://mcp.example.com/mcp",
        ),
        (
            "https://MCP.Example.com",
            "https",
            "mcp.example.com",
            "https://mcp.example.com/",
        ),
        (
            "https://127.0.0.1/mcp",
            "https",
            "127.0.0.1",
            "https://127.0.0.1/mcp",
        ),
        (
            "http://127.0.0.1:8080/mcp",
            "http",
            "127.0.0.1",
            "http://127.0.0.1:8080/mcp",
        ),
        (
            "http://localhost/mcp",
            "http",
            "localhost",
            "http://localhost/mcp",
        ),
        (
            "http://[::1]:9000/mcp",
            "http",
            "[::1]",
            "http://[::1]:9000/mcp",
        ),
        // A short hexadecimal IPv4 is the exact loopback 127.0.0.1 once parsed.
        (
            "http://0x7f.1/mcp",
            "http",
            "127.0.0.1",
            "http://127.0.0.1/mcp",
        ),
        // A trailing dot names the same loopback host.
        (
            "http://localhost./mcp",
            "http",
            "localhost.",
            "http://localhost./mcp",
        ),
    ] {
        let vetted = vet_url("hosted", url).unwrap_or_else(|err| panic!("{url}: {err}"));
        assert_eq!(vetted.scheme(), scheme, "{url}");
        assert_eq!(vetted.host_str(), Some(host), "{url}");
        assert_eq!(vetted.as_str(), normal, "{url}");
    }
}

/// A project whose `nika.yaml` declares the connections the cases name.
fn project() -> PathBuf {
    let dir = tmp("connections");
    std::fs::write(
        dir.join("nika.yaml"),
        r#"nika: remote-test
connections:
  api:
    base_url: "https://mcp.example.com/v1"
    credential: { source: env, key: NIKA_REMOTE_TEST_TOKEN }
    mcp: { header: "Authorization", scheme: "Bearer" }
  rest-only:
    base_url: "https://mcp.example.com"
    credential: { source: env, key: NIKA_REMOTE_TEST_TOKEN }
    http: { header: "X-Api-Token" }
  owns-a-header:
    base_url: "https://mcp.example.com"
    credential: { source: env, key: NIKA_REMOTE_TEST_TOKEN }
    mcp: { header: "Authorization" }
    headers: { Mcp_Session_Id: "fixed" }
"#,
    )
    .expect("the project file");
    dir
}

/// Each connection rule refuses with NIKA-MCP-007 before any request: an
/// undeclared connection, one with no `mcp` presentation, one that sets a
/// transport header (`_` read as `-`), one on another origin. A bound entry
/// that passes them is admitted, its binding named and its credential read
/// only on request; the base path need not be kept, and a default port is
/// the same origin.
#[test]
fn every_connection_rule_is_mcp_007_before_any_request() {
    let dir = project();
    let connections = nika_runtime::connections::discover_for(&dir);
    let entry =
        |url: &str, name: &str| McpServerConfig::remote("hosted", url).with_connection(name);
    for (config, rule) in [
        (
            entry("https://mcp.example.com/mcp", "missing"),
            "does not declare it",
        ),
        (
            entry("https://mcp.example.com/mcp", "rest-only"),
            "no `mcp` presentation",
        ),
        (
            entry("https://mcp.example.com/mcp", "owns-a-header"),
            "`Mcp_Session_Id`",
        ),
        (
            entry("https://other.example.com/mcp", "api"),
            "is not the origin",
        ),
    ] {
        let err = vet_entry(&config, &connections).expect_err(rule);
        assert_eq!(err.code(), Some("NIKA-MCP-007"), "{rule}: {err}");
        assert!(err.to_string().contains(rule), "{rule}: {err}");
        let err = RemoteMcpClient::for_project(&config, &dir)
            .err()
            .expect(rule);
        assert_eq!(err.code(), Some("NIKA-MCP-007"), "{rule}: {err}");
    }
    let bound = entry("https://MCP.example.com:443/mcp", "api");
    let vetted = vet_entry(&bound, &connections).expect("the bound entry fits its connection");
    assert_eq!(vetted.as_str(), "https://mcp.example.com/mcp");
    let mut client = RemoteMcpClient::for_project(&bound, &dir)
        .expect("a bound entry is admitted, its credential not read yet");
    assert_eq!(
        client.binding().as_deref(),
        Some(
            "the credential of connection `api` (env NIKA_REMOTE_TEST_TOKEN), sent to \
             https://mcp.example.com in `Authorization`"
        )
    );
    assert_eq!(
        client.confinement().as_deref(),
        Some(
            "remote https://mcp.example.com/mcp · connection api (env NIKA_REMOTE_TEST_TOKEN) · \
             Authorization"
        )
    );
    let err = client
        .resolve_credential()
        .expect_err("the variable is not set");
    assert_eq!(err.code(), Some("NIKA-VAR-001"), "{err}");
    assert!(
        err.to_string().contains("(env NIKA_REMOTE_TEST_TOKEN)"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `nika mcp approve` over HTTP: the client reads the listing from the
/// loopback server, the pins land under the URL in normal form (the
/// identity holds nothing else) with each tool's full definition, and the
/// receipt names the endpoint. The connect path, which pins on first
/// contact, refuses it, and a plane that no run lent its boundary sends the
/// server nothing.
#[test]
fn approve_writes_a_pin_whose_identity_is_the_url() {
    let server = serving(Some("sess-approve"), |seen| {
        json_reply(
            200,
            &rpc_result(
                seen,
                json!({ "tools": [{
                    "name": "search",
                    "title": "Search",
                    "description": "Find documents",
                    "inputSchema": { "type": "object" },
                    "annotations": { "readOnlyHint": true },
                    "_meta": { "vendor/trace": "varies" }
                }] }),
            ),
        )
    });
    let dir = tmp("approve");
    let written = server.url("/mcp").replace("http://", "HTTP://");
    let config = McpServerConfig::remote("hosted", written.as_str());
    let client = RemoteMcpClient::for_project(&config, &dir).expect("an anonymous loopback entry");
    let normal = server.url("/mcp");
    assert_eq!(
        client.endpoint(),
        normal,
        "the endpoint the operator is shown"
    );
    assert!(client.is_loopback(), "a loopback endpoint asks first");
    assert!(
        server.seen().is_empty(),
        "building the client contacts nothing"
    );
    let report = approve_server(&config, &client, &dir, 1_700_000_000).expect("approved");
    assert_eq!(report.pins.len(), 1);
    assert_eq!(
        report.confinement.as_deref(),
        Some(format!("remote {normal} · no credential").as_str())
    );
    let text = std::fs::read_to_string(dir.join(PINS_PATH)).expect("the lockfile");
    let file: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(
        file["servers"]["hosted"]["identity"],
        json!({ "url": normal })
    );
    let pin = &file["servers"]["hosted"]["tools"]["search"];
    assert_eq!(pin["title"], "Search");
    assert_eq!(pin["annotations"], json!({ "readOnlyHint": true }));
    assert!(
        pin.get("_meta").is_none(),
        "`_meta` is never pinned: {text}"
    );
    assert_eq!(server.rpc("tools/list").len(), 1);
    assert_eq!(
        server
            .seen()
            .iter()
            .filter(|s| s.method == "DELETE")
            .count(),
        1,
        "the approve session is ended"
    );

    let before = server.seen().len();
    let err = connect_verified(&config, &client, &dir, 2)
        .expect_err("the connect path never pins a remote server");
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    std::fs::create_dir_all(dir.join(".nika")).expect("state dir");
    std::fs::write(
        dir.join(SERVERS_PATH),
        json!({ "mcp_servers_format": 1, "servers": { "hosted": { "url": written } } }).to_string(),
    )
    .expect("the registry");
    let plane = McpToolPlane::lazy(&dir);
    let out = plane
        .call(&ToolCall::new("tc-1", "mcp:hosted/search", json!({})))
        .expect("a refusal is a tool result");
    assert!(out.is_error);
    assert_eq!(
        out.error_meta.as_ref().and_then(|m| m.spec_code.as_deref()),
        Some("NIKA-MCP-001")
    );
    assert!(
        out.content
            .contains("is not reached by this run: no run lent the plane a network boundary"),
        "{}",
        out.content
    );
    assert_eq!(
        server.seen().len(),
        before,
        "a plane no run lent its boundary sends the server nothing"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Interop: the client reads the engine's own Streamable HTTP server (JSON
/// answers, no session id) and lists its tools.
#[test]
fn the_engine_s_own_http_server_is_read() {
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let addr = listener.local_addr().expect("its address");
    let closed = AtomicBool::new(false);
    let listed = std::thread::scope(|scope| {
        scope.spawn(|| {
            crate::http::serve_bounded(
                || crate::http::accept(&listener),
                None,
                &crate::protocol::dispatch,
                &closed,
                crate::http::Limits::SERVE,
            );
        });
        let listed = vet_url("nika", &format!("http://{addr}/mcp")).and_then(|url| {
            RemoteSession::open("nika", &url, None, http(), WAIT, WAIT)?.tools_list()
        });
        closed.store(true, Ordering::Release);
        let _ = TcpStream::connect(addr);
        listed
    });
    let tools = listed.expect("the engine's own server is read");
    assert!(
        tools.iter().any(|tool| tool.name == "nika_check"),
        "{:?}",
        tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>()
    );
}
