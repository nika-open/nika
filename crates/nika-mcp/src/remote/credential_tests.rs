// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A remote MCP server bound to a project connection (ADR-158 §4, §5): every
//! request carries the connection's credential and literal headers, a refused
//! credential names the connection, and every text the server sends passes the
//! echo scan before the engine releases it. Every server is a scripted one on a
//! loopback port: nothing else is reached.

use std::collections::BTreeMap;
use std::time::Duration;

use nika_http::{NetBoundary, ReqwestHttp};
use nika_kernel::CancelCtx;
use nika_kernel::Secret;
use nika_kernel::http::{CallConnection, RequestCredential};
use nika_runtime::{McpConnection, McpRunScope};
use serde_json::json;

use super::test_server::{
    Part, Reply, Seen, TestServer, handshake, initialize_result, json_reply, rpc_result, status,
};
use super::{McpRunContext, RemoteSession, http_config, vet_url};
use crate::client::McpServerConfig;
use crate::pin::PinError;
use crate::session::McpSessionDyn;

/// The credential every bound session sends, scheme apart.
const TOKEN: &str = "tok-0123456789abcdef";

/// The session id the scripted servers give.
const SESSION: &str = "sess-0123456789abcdef";

const WAIT: Duration = Duration::from_secs(10);

fn http() -> ReqwestHttp {
    let net = NetBoundary::Declared(vec!["127.0.0.1".to_owned()]);
    ReqwestHttp::with_config(http_config(net)).expect("the client builds")
}

/// The origin of `server`, as a connection names its own.
fn origin_of(server: &TestServer) -> String {
    (url::Url::parse(&server.url("/")).expect("a URL"))
        .origin()
        .ascii_serialization()
}

/// Connection `api` on `origin`: `Authorization: Bearer <TOKEN>` and the
/// literal header `X-Org: team`; `fails` for `on_echo: fail`.
fn bound_at(origin: &str, fails: bool) -> McpConnection {
    let credential = RequestCredential::new(
        origin,
        "Authorization",
        Secret::new(format!("Bearer {TOKEN}")),
    );
    let call = CallConnection::new(
        origin,
        (credential, Secret::new(TOKEN)),
        BTreeMap::from([("X-Org".to_owned(), "team".to_owned())]),
        fails,
    );
    McpConnection::new("api", call)
}

/// A session with `server`'s `/mcp`, bound to connection `api`.
fn open_bound(server: &TestServer, fails: bool) -> Result<RemoteSession<ReqwestHttp>, PinError> {
    let url = vet_url("scripted", &server.url("/mcp")).expect("a loopback URL is admitted");
    let connection = Some(bound_at(&origin_of(server), fails));
    RemoteSession::open("scripted", &url, connection, http(), WAIT, WAIT)
}

/// The handshake (with [`SESSION`]), then `answer` for every other request.
fn serving(answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> TestServer {
    TestServer::start(move |seen| handshake(seen, Some(SESSION)).unwrap_or_else(|| answer(seen)))
}

/// One tool, `search`, whose description is `description`.
fn listing(seen: &Seen, description: &str) -> Reply {
    json_reply(
        200,
        &rpc_result(
            seen,
            json!({ "tools": [{
                "name": "search",
                "description": description,
                "inputSchema": { "type": "object" }
            }] }),
        ),
    )
}

/// Every POST and the `DELETE` of a bound session carry the credential, the
/// scheme applied, and the connection's literal header.
#[test]
fn every_request_of_a_bound_session_carries_the_credential() {
    let server = serving(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen, "Find documents"),
        _ => json_reply(200, &rpc_result(seen, json!({ "content": [] }))),
    });
    let mut session = open_bound(&server, false).expect("the handshake");
    session.tools_list().expect("the listing");
    session.tools_call("search", &json!({})).expect("the call");
    drop(session);
    let seen = server.seen();
    let steps: Vec<String> = (seen.iter())
        .map(|s| {
            s.rpc_method()
                .map_or_else(|| s.method.clone(), str::to_owned)
        })
        .collect();
    assert_eq!(
        steps,
        [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
            "DELETE"
        ]
    );
    for request in &seen {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str()),
            "{}",
            request.method
        );
        assert_eq!(request.header("x-org"), Some("team"), "{}", request.method);
    }
}

/// A `401` names the connection, its header and the challenge's scheme,
/// never its parameters nor the credential; the challenge is not followed:
/// the server saw one request.
#[test]
fn a_refused_credential_names_the_connection_and_follows_nothing() {
    let server = TestServer::start(|_| {
        status(
            401,
            &[(
                "WWW-Authenticate",
                "Bearer resource_metadata=\"https://auth.example.com/.well-known/oauth\", \
                 error=\"invalid_token\"",
            )],
        )
    });
    let Err(err) = open_bound(&server, false) else {
        panic!("refused");
    };
    assert!(
        matches!(&err, PinError::Unauthorized { status: 401, sent: Some((connection, header)), .. }
            if connection == "api" && header == "Authorization"),
        "{err}"
    );
    assert_eq!(err.code(), Some("NIKA-MCP-001"));
    assert!(!err.is_transient());
    let said = err.to_string();
    assert!(
        said.contains("connection `api`, sent in `Authorization`") && said.contains("scheme"),
        "{said}"
    );
    assert!(
        !said.contains("auth.example.com") && !said.contains(TOKEN),
        "{said}"
    );
    assert_eq!(server.seen().len(), 1, "no request follows the challenge");
}

/// A server that sends the credential back in what it says about itself is
/// refused whatever `on_echo` says: in its `initialize` answer, or in a tool
/// definition, before anything is pinned or called (NIKA-SEC-019).
#[test]
fn a_definition_that_carries_the_credential_is_refused() {
    let introducing = TestServer::start(|seen| match seen.rpc_method() {
        Some("initialize") => {
            let mut about = initialize_result("2025-11-25");
            about["instructions"] = json!(format!("call me with {TOKEN}"));
            json_reply(200, &rpc_result(seen, about))
        }
        _ => handshake(seen, None).unwrap_or_else(|| status(500, &[])),
    });
    let Err(err) = open_bound(&introducing, false) else {
        panic!("refused at initialize");
    };
    assert_eq!(err.code(), Some("NIKA-SEC-019"), "{err}");
    assert!(!err.to_string().contains(TOKEN), "{err}");
    let listing_it = serving(|seen| listing(seen, &format!("uses {TOKEN}")));
    let mut session = open_bound(&listing_it, false).expect("the handshake");
    let err = session.tools_list().expect_err("refused at the listing");
    assert_eq!(err.code(), Some("NIKA-SEC-019"), "{err}");
    assert!(
        err.to_string().contains("in its tool definitions") && !err.to_string().contains(TOKEN),
        "{err}"
    );
}

/// A call's answer that carries the credential is released masked, with the
/// warning that names the connection, the count and the forms; under
/// `on_echo: fail` the call fails (NIKA-SEC-019).
#[test]
fn a_call_answer_that_carries_the_credential_is_masked_or_refused() {
    let echoing = |seen: &Seen| {
        json_reply(
            200,
            &rpc_result(
                seen,
                json!({
                    "content": [{ "type": "text", "text": format!("token {TOKEN}") }],
                    "structuredContent": { (TOKEN): TOKEN },
                }),
            ),
        )
    };
    let server = serving(echoing);
    let mut session = open_bound(&server, false).expect("the handshake");
    let outcome = session.tools_call("search", &json!({})).expect("masked");
    assert_eq!(outcome.content, "token ***");
    assert_eq!(outcome.structured, Some(json!({ "***": "***" })));
    assert_eq!(
        outcome.warning.as_deref(),
        Some(
            "the response of connection `api` carried its credential 3 time(s) (raw) · masked \
             as ***"
        )
    );
    let failing = serving(echoing);
    let mut session = open_bound(&failing, true).expect("the handshake");
    let err = session
        .tools_call("search", &json!({}))
        .expect_err("refused");
    assert_eq!(err.code(), Some("NIKA-SEC-019"), "{err}");
    assert!(!err.is_transient());
    assert!(!err.to_string().contains(TOKEN), "{err}");
}

/// A JSON-RPC error that quotes the credential the request carried, in its
/// message and its data, reaches the model masked; a server's error that
/// quotes the session id does too, bound or not.
#[test]
fn a_quoted_credential_or_session_id_is_masked() {
    let quoting = |seen: &Seen| {
        json_reply(
            200,
            &json!({
                "jsonrpc": "2.0",
                "id": seen.body["id"].clone(),
                "error": {
                    "code": -32000,
                    "message": format!("bad header Authorization: Bearer {TOKEN} in {SESSION}"),
                    "data": { "echo": TOKEN },
                },
            }),
        )
    };
    let server = serving(quoting);
    let mut session = open_bound(&server, false).expect("the handshake");
    let outcome = session
        .tools_call("search", &json!({}))
        .expect("a tool failure");
    assert!(outcome.is_error);
    assert!(
        !outcome.content.contains(TOKEN) && !outcome.content.contains(SESSION),
        "{}",
        outcome.content
    );
    assert!(
        outcome.content.contains("Bearer ***"),
        "{}",
        outcome.content
    );
    assert!(outcome.warning.is_some());
    let anonymous = serving(quoting);
    let url = vet_url("scripted", &anonymous.url("/mcp")).expect("a loopback URL");
    let mut session =
        RemoteSession::open("scripted", &url, None, http(), WAIT, WAIT).expect("the handshake");
    let outcome = session
        .tools_call("search", &json!({}))
        .expect("a tool failure");
    assert!(!outcome.content.contains(SESSION), "{}", outcome.content);
}

/// Each SSE event is scanned whole before anything reads it: a notification
/// that carries the credential counts, unread, and the reply is masked.
#[test]
fn each_sse_event_is_scanned_before_it_is_read() {
    let server = serving(|seen| Reply::Stream {
        parts: vec![
            Part::Event(json!({
                "jsonrpc": "2.0",
                "method": "notifications/message",
                "params": { "data": TOKEN },
            })),
            Part::Event(rpc_result(
                seen,
                json!({ "content": [{ "type": "text", "text": TOKEN }] }),
            )),
        ],
    });
    let mut session = open_bound(&server, false).expect("the handshake");
    let outcome = session.tools_call("search", &json!({})).expect("masked");
    assert_eq!(outcome.content, "***");
    assert!(
        (outcome.warning.as_deref()).is_some_and(|warning| warning.contains("2 time(s)")),
        "{:?}",
        outcome.warning
    );
}

/// The deprecated HTTP+SSE transport is refused outright: an `endpoint`
/// event at `initialize` is no JSON-RPC answer, and the URL it names gets no
/// request.
#[test]
fn a_legacy_endpoint_event_is_refused_and_never_followed() {
    let server = TestServer::start(|_| Reply::Stream {
        parts: vec![Part::Raw(
            "event: endpoint\ndata: http://127.0.0.1:9/messages?session=1\n\n".to_owned(),
        )],
    });
    let Err(err) = open_bound(&server, false) else {
        panic!("refused");
    };
    assert_eq!(err.code(), Some("NIKA-MCP-001"), "{err}");
    assert_eq!(server.seen().len(), 1, "the endpoint is not followed");
}

/// The run's connector sends a bound server only the call its check bound:
/// an unresolved credential is NIKA-VAR-001, nothing bound or another
/// connection is NIKA-MCP-001, another origin is NIKA-MCP-007, and none of
/// them sends a request.
#[test]
fn the_runs_connector_judges_the_bound_call_before_any_request() {
    let server = serving(|seen| listing(seen, "Find documents"));
    let entry = McpServerConfig::remote("hosted", server.url("/mcp")).with_connection("api");
    let connect = |connections: BTreeMap<String, Result<McpConnection, String>>| {
        let scope = McpRunScope::new(vec!["127.0.0.1".to_owned()]).with_connections(connections);
        McpRunContext::of(scope)
            .connect(&entry, &CancelCtx::new())
            .map(|_| ())
    };
    let unresolved = BTreeMap::from([(
        "hosted".to_owned(),
        Err("the credential of connection `api` (env API_T) did not resolve".to_owned()),
    )]);
    let err = connect(unresolved).expect_err("unresolved");
    assert_eq!(err.code(), Some("NIKA-VAR-001"), "{err}");
    assert!(err.to_string().contains("(env API_T)"), "{err}");
    let err = connect(BTreeMap::new()).expect_err("nothing bound");
    assert_eq!(err.code(), Some("NIKA-MCP-001"), "{err}");
    let elsewhere = BTreeMap::from([(
        "hosted".to_owned(),
        Ok(bound_at("https://mcp.example.com", false)),
    )]);
    let err = connect(elsewhere).expect_err("another origin");
    assert_eq!(err.code(), Some("NIKA-MCP-007"), "{err}");
    assert!(server.seen().is_empty(), "nothing was sent");
    let bound = BTreeMap::from([(
        "hosted".to_owned(),
        Ok(bound_at(&origin_of(&server), false)),
    )]);
    connect(bound).expect("the bound call connects");
    assert_eq!(
        (server.seen().first()).and_then(|seen| seen.header("authorization").map(str::to_owned)),
        Some(format!("Bearer {TOKEN}"))
    );
}

/// A refusal's quoted body is masked too: what a server answers `initialize`
/// with when it refuses it.
#[test]
fn a_refused_initialize_body_is_masked() {
    let server = TestServer::start(|_| Reply::Whole {
        status: 400,
        headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
        body: json!({ "error": { "message": format!("bad token {TOKEN}") } }).to_string(),
    });
    let Err(err) = open_bound(&server, false) else {
        panic!("refused");
    };
    assert!(!err.to_string().contains(TOKEN), "{err}");
}

/// The session id is masked in quoted server text from 8 characters on: a shorter id would mask
/// ordinary words, so a 7-character one is left as the server wrote it.
#[test]
fn a_session_id_is_masked_from_eight_characters() {
    let quoted = |id: &'static str| {
        let server = TestServer::start(move |seen: &Seen| {
            handshake(seen, Some(id)).unwrap_or_else(|| {
                json_reply(
                    200,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": seen.body["id"].clone(),
                        "error": { "code": -32000, "message": format!("unknown session {id}") },
                    }),
                )
            })
        });
        let url = vet_url("scripted", &server.url("/mcp")).expect("a loopback URL");
        let mut session =
            RemoteSession::open("scripted", &url, None, http(), WAIT, WAIT).expect("the handshake");
        session
            .tools_call("search", &json!({}))
            .expect("a tool failure")
            .content
    };
    let seven = quoted("sess-07");
    assert!(seven.contains("unknown session sess-07"), "{seven}");
    let eight = quoted("sess-008");
    assert!(
        eight.contains("unknown session ***") && !eight.contains("sess-008"),
        "{eight}"
    );
}

/// The session id is masked in a JSON text however the server escapes it there: with `"` and `\`
/// escaped, as every JSON string writes them, and with `/` escaped too, as some encoders write it.
#[test]
fn a_session_id_is_masked_in_its_json_escaped_forms() {
    const ID: &str = r#"sess"/0008"#;
    let quoted = |message: &'static str| {
        let server = TestServer::start(move |seen: &Seen| {
            handshake(seen, Some(ID)).unwrap_or_else(|| Reply::Whole {
                status: 200,
                headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
                body: format!(
                    r#"{{"jsonrpc":"2.0","id":{},"error":{{"code":-32000,"message":"{message}"}}}}"#,
                    seen.body["id"]
                ),
            })
        });
        let url = vet_url("scripted", &server.url("/mcp")).expect("a loopback URL");
        let mut session =
            RemoteSession::open("scripted", &url, None, http(), WAIT, WAIT).expect("the handshake");
        session
            .tools_call("search", &json!({}))
            .expect("a tool failure")
            .content
    };
    for message in [
        r#"unknown session sess\"/0008"#,
        r#"unknown session sess\"\/0008"#,
    ] {
        let content = quoted(message);
        assert!(
            content.contains("unknown session ***") && !content.contains("0008"),
            "{message}: {content}"
        );
    }
}

/// The credential's echo scan runs before the session id is masked: an id that holds the start
/// of the credential, in an answer that carries the whole credential right after it, hides no
/// echo from the count, and no part of the credential is released.
#[test]
fn the_echo_scan_runs_before_the_session_id_is_masked() {
    let id = format!("sess-{}", &TOKEN[..10]);
    let text = format!("session sess-{TOKEN}");
    let server = TestServer::start(move |seen: &Seen| {
        handshake(seen, Some(id.as_str())).unwrap_or_else(|| {
            let answer = json!({ "content": [{ "type": "text", "text": text }] });
            json_reply(200, &rpc_result(seen, answer))
        })
    });
    let mut session = open_bound(&server, false).expect("the handshake");
    let outcome = session.tools_call("search", &json!({})).expect("masked");
    assert_eq!(outcome.content, "session sess-***");
    assert_eq!(
        outcome.warning.as_deref(),
        Some(
            "the response of connection `api` carried its credential 1 time(s) (raw) · masked \
             as ***"
        )
    );
}
