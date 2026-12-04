// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run reaches an anonymous remote MCP server: approved through `nika mcp
//! approve`'s own client, then called through the run's MCP plane, against
//! scripted loopback servers (no real network). The runtime cases compose
//! the production runtime under the workflow's `permits:`; the plane cases
//! lend the plane the boundary a run would.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use nika_check::CheckReport;
use nika_kernel::CancelCtx;
use nika_kernel::tool_executor::{ToolCall, ToolResult};
use nika_runtime::{McpRunScope, RunOutcome, RuntimeError, VecSink};
use nika_schema::raw::RawWorkflow;
use serde_json::{Value, json};

use super::RemoteMcpClient;
use super::test_server::{
    Part, Reply, Seen, TestServer, handshake, json_reply, rpc_result, status,
};
use crate::client::{McpServerConfig, SERVERS_PATH, ToolsListDyn, approve_server};
use crate::dispatch::{McpToolPlane, run_plane};
use crate::pin::{McpToolDef, PinError};

/// What every session id the scripted servers give starts with: no event,
/// trace line or error may hold it.
const SESSION: &str = "sess-secret";

/// One remote call, under a boundary that admits the loopback server.
const SEARCH: &str = r#"nika: remote-search
permits:
  tools: ["mcp:hosted/search"]
  net: { http: ["127.0.0.1"] }
tasks:
  search:
    invoke: { tool: "mcp:hosted/search", args: { q: "nika" } }
"#;

/// A server that gives each session its own id (`sess-secret-<n>`), answers
/// what every session needs alike, and `answer` for the rest.
fn scripted(answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> TestServer {
    let sessions = AtomicUsize::new(0);
    TestServer::start(move |seen| {
        if seen.rpc_method() == Some("initialize") {
            let id = format!("{SESSION}-{}", sessions.fetch_add(1, Ordering::SeqCst) + 1);
            return handshake(seen, Some(&id)).expect("an initialize is answered");
        }
        handshake(seen, None).unwrap_or_else(|| answer(seen))
    })
}

/// The listing every session reads: one tool, `search`.
fn listing(seen: &Seen) -> Reply {
    json_reply(
        200,
        &rpc_result(
            seen,
            json!({ "tools": [{
                "name": "search",
                "description": "Find documents",
                "inputSchema": { "type": "object" }
            }] }),
        ),
    )
}

/// A `tools/call` result with one text block.
fn text_result(seen: &Seen, text: &str) -> Value {
    rpc_result(
        seen,
        json!({ "content": [{ "type": "text", "text": text }] }),
    )
}

/// A project whose registry names `hosted` at `url`.
fn project_at(tag: &str, url: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nika-mcp-run-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".nika")).expect("the state dir");
    let registry = json!({ "mcp_servers_format": 1, "servers": { "hosted": { "url": url } } });
    std::fs::write(dir.join(SERVERS_PATH), registry.to_string()).expect("the registry");
    dir
}

/// A project whose registry names `hosted` at `server`'s `/mcp`, its tools
/// approved through `nika mcp approve`'s own client.
fn approved_project(tag: &str, server: &TestServer) -> PathBuf {
    let url = server.url("/mcp");
    let dir = project_at(tag, &url);
    let config = McpServerConfig::remote("hosted", url.as_str());
    let client = RemoteMcpClient::for_project(&config, &dir).expect("an anonymous loopback entry");
    approve_server(&config, &client, &dir, 1_700_000_000).expect("approved");
    dir
}

fn parsed(source: &str) -> RawWorkflow {
    nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses")
}

/// The check that reads the project's registry and pins, as `nika run`'s
/// does: clean, or the fixture is wrong.
fn composed_report(dir: &Path, wf: &RawWorkflow) -> CheckReport {
    let report = nika_check::check_composed(wf, "wf.nika", &mut |path| {
        std::fs::read_to_string(dir.join(path)).map_err(|e| e.to_string())
    });
    assert!(report.is_clean(), "{:#?}", report.findings);
    report
}

/// Compose the production runtime under `wf`'s `permits:`, install the run's
/// MCP plane over `dir`, and run `wf` under `cap`.
async fn run(
    dir: &Path,
    wf: &RawWorkflow,
    report: &CheckReport,
    cap: Option<f64>,
) -> (Result<RunOutcome, RuntimeError>, VecSink) {
    let caps = nika_runtime::compose::capabilities_of(wf);
    let runtime = nika_runtime::compose::production_runtime("mock/echo", caps, None)
        .expect("the runtime composes")
        .with_max_cost_usd(cap)
        .with_mcp_plane(run_plane(dir));
    let mut stamper = nika_runtime::DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime.run(wf, report, &mut stamper, &mut sink).await;
    (outcome, sink)
}

/// The plane over `dir`, lent the boundary a run under `SEARCH` lends it.
fn bound_plane(dir: &Path) -> McpToolPlane {
    let plane = McpToolPlane::lazy(dir);
    plane.bind_run(McpRunScope::new(vec!["127.0.0.1".to_owned()]));
    plane
}

fn search(id: &str) -> ToolCall {
    ToolCall::new(id, "mcp:hosted/search", json!({ "q": "nika" }))
}

fn code(result: &ToolResult) -> Option<&str> {
    (result.error_meta.as_ref()).and_then(|meta| meta.spec_code.as_deref())
}

fn transient(result: &ToolResult) -> bool {
    (result.error_meta.as_ref()).is_some_and(|meta| meta.transient)
}

fn deletes(server: &TestServer) -> usize {
    (server.seen().iter())
        .filter(|seen| seen.method == "DELETE")
        .count()
}

/// Wait until `done`, at most ten seconds.
fn wait_for(done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Approve, then run: the run opens one session, verifies the served tools
/// against the pins before the call, delivers the tool's value as the task's
/// output, and ends its session with one `DELETE` before the run returns.
/// No event holds the session id the server gave.
#[tokio::test]
async fn approve_then_run_calls_the_remote_tool_and_delivers_its_result() {
    let server = scripted(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => json_reply(
            200,
            &rpc_result(
                seen,
                json!({
                    "content": [{ "type": "text", "text": "3 hits" }],
                    "structuredContent": { "hits": 3 }
                }),
            ),
        ),
    });
    let dir = approved_project("deliver", &server);
    let before = server.seen().len();
    let wf = parsed(SEARCH);
    let (outcome, sink) = run(&dir, &wf, &composed_report(&dir, &wf), None).await;
    let outcome = outcome.expect("the run");
    assert!(outcome.ok, "{:#?}", outcome.records["search"].error);
    assert_eq!(outcome.records["search"].output, json!({ "hits": 3 }));
    let mut seen = server.seen();
    let ran = seen.split_off(before);
    let steps: Vec<String> = (ran.iter())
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
        ],
        "one session, verified before the call, ended once by the run"
    );
    assert_eq!(
        ran[3].body["params"],
        json!({ "name": "search", "arguments": { "q": "nika" } })
    );
    let events = format!("{:?}", sink.events());
    assert!(!events.contains(SESSION), "no event holds the session id");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A remote host outside the run's `permits.net.http` is refused by the
/// run's own client before any request (NIKA-SEC-004, never transient), even
/// under a report that did not read the registry (the check that reads it
/// refuses it already).
#[tokio::test]
async fn a_host_outside_the_runs_boundary_is_refused_at_run_before_any_request() {
    struct Listed;
    impl ToolsListDyn for Listed {
        fn tools_list(&self) -> Result<Vec<McpToolDef>, PinError> {
            Ok(vec![McpToolDef::new(
                "search",
                "Find documents",
                json!({ "type": "object" }),
            )])
        }
    }
    let url = "https://mcp.example.com/mcp";
    let dir = project_at("boundary", url);
    approve_server(&McpServerConfig::remote("hosted", url), &Listed, &dir, 1).expect("approved");
    let wf = parsed(&SEARCH.replace("127.0.0.1", "api.other.com"));
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:#?}", report.findings);
    let (outcome, _) = run(&dir, &wf, &report, None).await;
    let outcome = outcome.expect("the run");
    assert!(!outcome.ok);
    let error = (outcome.records["search"].error.as_ref()).expect("the refusal");
    assert_eq!(error.code, "NIKA-SEC-004", "{}", error.message);
    assert!(!error.transient);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Under a cost cap, a remote call reads unpriced (no price is held for
/// it), so the run is refused before any task (NIKA-1709), naming a price
/// row as the remedy, never a local run: no event, and nothing reaches the
/// server.
#[tokio::test]
async fn under_a_cost_cap_a_remote_call_refuses_the_run_before_any_request() {
    let server = scripted(listing);
    let dir = approved_project("cap", &server);
    let before = server.seen().len();
    let wf = parsed(SEARCH);
    let (outcome, sink) = run(&dir, &wf, &composed_report(&dir, &wf), Some(1.0)).await;
    let message = match outcome {
        Err(RuntimeError::BudgetFloor { message, .. }) => message,
        other => panic!("the cap refusal (NIKA-1709), not ok={}", other.is_ok()),
    };
    assert!(
        message.contains("task `search` (`mcp:hosted/search`) reads unpriced"),
        "{message}"
    );
    assert!(
        message.contains("Add a price row for the server, or run without a cost cap"),
        "a remote server's remedy: {message}"
    );
    assert!(!message.contains("run the server local"), "{message}");
    assert!(sink.events().is_empty(), "refused before any event");
    assert_eq!(server.seen().len(), before, "nothing reached the server");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `for_each` fan-out onto one server, three iterations at once: they
/// share one session, and its calls reach the server one at a time.
#[tokio::test]
async fn a_for_each_fan_out_shares_one_session_and_its_calls_wait_their_turn() {
    let in_flight = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let (now, peak) = (Arc::clone(&in_flight), Arc::clone(&most));
    let server = scripted(move |seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => {
            let at = now.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(at, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(100));
            now.fetch_sub(1, Ordering::SeqCst);
            json_reply(200, &text_result(seen, "ok"))
        }
    });
    let dir = approved_project("fan", &server);
    let sessions = server.rpc("initialize").len();
    let wf = parsed(&SEARCH.replace(
        "    invoke: { tool: \"mcp:hosted/search\", args: { q: \"nika\" } }",
        "    for_each: { items: [\"a\", \"b\", \"c\"], max_parallel: 3 }\n    invoke: { tool: \"mcp:hosted/search\", args: { q: \"${{ item }}\" } }",
    ));
    let (outcome, _) = run(&dir, &wf, &composed_report(&dir, &wf), None).await;
    assert!(outcome.expect("the run").ok);
    assert_eq!(
        server.rpc("initialize").len() - sessions,
        1,
        "one session for the fan-out"
    );
    assert_eq!(server.rpc("tools/call").len(), 3);
    assert_eq!(
        most.load(Ordering::SeqCst),
        1,
        "one call in flight on the session at a time"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The server ends the session mid-run (a `404` to a call that carried its
/// id): that call fails NIKA-MCP-002, never transient, without the id; the
/// next call opens a new session, verified against the pins before it.
#[test]
fn a_session_the_server_ended_fails_that_call_and_the_next_opens_another() {
    let calls = AtomicUsize::new(0);
    let server = scripted(move |seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ if calls.fetch_add(1, Ordering::SeqCst) == 1 => status(404, &[]),
        _ => json_reply(200, &text_result(seen, "ok")),
    });
    let dir = approved_project("expiry", &server);
    let plane = bound_plane(&dir);
    let first = plane.call(&search("tc-1")).expect("a result");
    assert!(!first.is_error, "{}", first.content);
    let ended = plane.call(&search("tc-2")).expect("a result");
    assert!(ended.is_error);
    assert_eq!(code(&ended), Some("NIKA-MCP-002"), "{}", ended.content);
    assert!(!transient(&ended), "it may have been received");
    assert!(!ended.content.contains(SESSION), "{}", ended.content);
    let next = plane.call(&search("tc-3")).expect("a result");
    assert!(!next.is_error, "{}", next.content);
    assert_eq!(
        server.rpc("initialize").len(),
        3,
        "approve, the first session, the one after the expiry"
    );
    assert_eq!(
        server.rpc("tools/list").len(),
        3,
        "every connect verifies the pins first"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A call stopped while the server works is cancelled at the server and
/// fails as stopped (sent, its result unknown); the run then ends the
/// session with exactly one `DELETE`, and dropping the plane sends none.
#[test]
fn a_call_stopped_in_flight_is_cancelled_and_the_run_ends_its_session_once() {
    let server = scripted(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => Reply::Stream {
            parts: vec![
                Part::Pause(Duration::from_secs(3)),
                Part::Event(text_result(seen, "late")),
            ],
        },
    });
    let dir = approved_project("stop", &server);
    let before = deletes(&server);
    let plane = Arc::new(bound_plane(&dir));
    let stop = CancelCtx::new();
    let (running, stopping) = (Arc::clone(&plane), stop.clone());
    let call = std::thread::spawn(move || running.call_until(&search("tc-1"), &stopping));
    wait_for(|| server.rpc("tools/call").len() == 1);
    stop.cancel();
    let out = call.join().expect("the call thread").expect("a result");
    assert_eq!(code(&out), Some("NIKA-CANCEL-001"), "{}", out.content);
    assert!(out.content.contains("after it was sent"), "{}", out.content);
    wait_for(|| server.rpc("notifications/cancelled").len() == 1);
    assert_eq!(server.rpc("notifications/cancelled").len(), 1);
    plane.end_run();
    assert_eq!(deletes(&server) - before, 1, "the run ends its session");
    drop(plane);
    assert_eq!(deletes(&server) - before, 1, "and never twice");
    let _ = std::fs::remove_dir_all(&dir);
}
