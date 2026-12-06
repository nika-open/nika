// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run reaches an anonymous remote MCP server: approved through `nika mcp
//! approve`'s own client, then called through the run's MCP plane, against
//! scripted loopback servers (no real network). The runtime cases compose
//! the production runtime under the workflow's `permits:`; the plane cases
//! lend the plane the boundary a run would.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use nika_check::CheckReport;
use nika_kernel::CancelCtx;
use nika_kernel::tool_executor::{ToolCall, ToolResult};
use nika_runtime::guard_ledger::GuardHome;
use nika_runtime::{McpRunScope, RunOutcome, RuntimeError, VecSink};
use nika_schema::raw::RawWorkflow;
use serde_json::{Value, json};

use super::RemoteMcpClient;
use super::test_server::{
    Part, Reply, Seen, TestServer, handshake, initialize_result, json_reply, rpc_result, status,
};
use crate::approvals::ApprovalRecorder;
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

/// What every session needs alike, each session given its own id
/// (`sess-secret-<n>`), and `answer` for the rest.
fn answering(
    answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static,
) -> impl Fn(&Seen) -> Reply + Send + Sync + 'static {
    let sessions = AtomicUsize::new(0);
    move |seen: &Seen| {
        if seen.rpc_method() == Some("initialize") {
            let id = format!("{SESSION}-{}", sessions.fetch_add(1, Ordering::SeqCst) + 1);
            return handshake(seen, Some(&id)).expect("an initialize is answered");
        }
        handshake(seen, None).unwrap_or_else(|| answer(seen))
    }
}

/// A server answering through [`answering`], one request per connection.
fn scripted(answer: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> TestServer {
    TestServer::start(answering(answer))
}

/// A client that serves a fixed listing without any request: approval of a
/// server the test never lets answer it.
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
    project_with(tag, &[("hosted", url)])
}

/// A project whose registry names each `(server, url)`.
fn project_with(tag: &str, servers: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nika-mcp-run-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".nika")).expect("the state dir");
    let entries: serde_json::Map<String, Value> = (servers.iter())
        .map(|(name, url)| ((*name).to_owned(), json!({ "url": url })))
        .collect();
    let registry = json!({ "mcp_servers_format": 1, "servers": entries });
    std::fs::write(dir.join(SERVERS_PATH), registry.to_string()).expect("the registry");
    dir
}

/// The operator's home of the project at `dir`: a folder of its own inside it.
fn test_home(dir: &Path) -> GuardHome {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("the home");
    GuardHome::at(&home).expect("an absolute home")
}

/// Pin `server` in `dir` with `approve`, then record its approval under the project's home, as
/// `nika mcp approve` does.
fn approve_recorded(dir: &Path, server: &str, approve: impl FnOnce()) {
    let registry = crate::client::ServerRegistry::read(dir).expect("the registry");
    let recorder =
        ApprovalRecorder::open(dir, &test_home(dir), &registry).expect("the guard folder");
    approve();
    recorder.record(server, 1_700_000_000).expect("recorded");
}

/// Approve `server` at `url` in `dir` through `nika mcp approve`'s own client.
fn approve_remote(dir: &Path, server: &str, url: &str) {
    let config = McpServerConfig::remote(server, url);
    let client = RemoteMcpClient::for_project(&config, dir).expect("an anonymous loopback entry");
    approve_recorded(dir, server, || {
        approve_server(&config, &client, dir, 1_700_000_000).expect("approved");
    });
}

/// A project whose registry names `hosted` at `server`'s `/mcp`, its tools
/// approved through `nika mcp approve`'s own client.
fn approved_project(tag: &str, server: &TestServer) -> PathBuf {
    let url = server.url("/mcp");
    let dir = project_at(tag, &url);
    approve_remote(&dir, "hosted", &url);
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
        .with_mcp_plane(run_plane(dir, Some(test_home(dir))));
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
    search_on("hosted", id)
}

fn search_on(server: &str, id: &str) -> ToolCall {
    ToolCall::new(id, format!("mcp:{server}/search"), json!({ "q": "nika" }))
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

/// Run `work` on a thread of its own.
fn on_a_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::thread::JoinHandle<T> {
    std::thread::Builder::new()
        .name("nika-mcp-test-call".to_owned())
        .spawn(work)
        .expect("a thread")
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
    let url = "https://mcp.example.com/mcp";
    let dir = project_at("boundary", url);
    approve_recorded(&dir, "hosted", || {
        let config = McpServerConfig::remote("hosted", url);
        approve_server(&config, &Listed, &dir, 1).expect("approved");
    });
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
/// it), so the run is refused before any task (NIKA-1709), naming a catalog
/// binding that prices it as the remedy, never a local run: no event, and
/// nothing reaches the server.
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
        message.contains(
            "Bind the server to a catalog entry whose remotes include its URL and that prices \
             this tool, or run without a cost cap."
        ),
        "a remote server's remedy: {message}"
    );
    assert!(!message.contains("run it local"), "{message}");
    assert!(sink.events().is_empty(), "refused before any event");
    assert_eq!(server.seen().len(), before, "nothing reached the server");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A remote entry bound to a catalog entry whose remote URLs do not include
/// its URL, or to an id the engine's catalog does not hold, is refused when
/// the run reaches it (NIKA-MCP-007, never transient), before any request: a
/// paid server never reads as a free one. The plane judges the entry as it is
/// now, even one approved before its binding was written, or before the
/// engine's catalog changed under it.
#[test]
fn a_remote_bound_to_an_entry_without_its_url_is_refused_before_any_request() {
    let server = scripted(listing);
    let url = server.url("/mcp");
    let dir = project_with(
        "catalog",
        &[("hosted", url.as_str()), ("stray", url.as_str())],
    );
    for name in ["hosted", "stray"] {
        let config = McpServerConfig::remote(name, url.as_str());
        approve_server(&config, &Listed, &dir, 1).expect("approved unbound");
    }
    let registry = json!({ "mcp_servers_format": 1, "servers": {
        "hosted": { "url": url, "catalog": "exa" },
        "stray": { "url": url, "catalog": "no-such-entry" },
    } });
    std::fs::write(dir.join(SERVERS_PATH), registry.to_string()).expect("the registry");
    let plane = bound_plane(&dir);
    for (name, why) in [
        (
            "hosted",
            "it binds catalog entry `exa` for its price, whose remote URLs \
             (https://mcp.exa.ai/mcp) do not include its `url`",
        ),
        (
            "stray",
            "it binds catalog entry `no-such-entry` for its price, and the engine's catalog \
             holds no such entry",
        ),
    ] {
        let refused = plane.call(&search_on(name, "tc-1")).expect("a result");
        assert!(refused.is_error, "{name}");
        assert_eq!(code(&refused), Some("NIKA-MCP-007"), "{}", refused.content);
        assert!(!transient(&refused), "{name}");
        let opening =
            format!("[NIKA-MCP-007] MCP server `{name}` is refused before any request: {why}\n");
        assert!(refused.content.starts_with(&opening), "{}", refused.content);
    }
    assert_eq!(server.seen().len(), 0, "nothing reached the server");
    plane.end_run();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `for_each` fan-out onto one server, three iterations at once: they
/// share one session, and its calls reach the server one at a time.
#[tokio::test]
async fn a_for_each_fan_out_shares_one_session_and_its_calls_wait_their_turn() {
    let in_flight = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let (now, peak) = (Arc::clone(&in_flight), Arc::clone(&most));
    let server = scripted(move |seen| {
        if seen.rpc_method() == Some("tools/list") {
            return listing(seen);
        }
        let at = now.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(at, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(100));
        now.fetch_sub(1, Ordering::SeqCst);
        json_reply(200, &text_result(seen, "ok"))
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
    let call = on_a_thread(move || running.call_until(&search("tc-1"), &stopping));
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

/// Two servers on one host (`/a` and `/b`) that keep their connections open:
/// each session builds its own client, so `b` never waits on a connection
/// `a`'s idle session opened, and answers well inside a reply's 15 s.
#[test]
fn two_servers_on_one_host_each_answer_promptly() {
    let server = TestServer::start_keep_alive(answering(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => json_reply(200, &text_result(seen, "ok")),
    }));
    let (a, b) = (server.url("/a"), server.url("/b"));
    let dir = project_with("one-host", &[("a", a.as_str()), ("b", b.as_str())]);
    approve_remote(&dir, "a", &a);
    approve_remote(&dir, "b", &b);
    let plane = bound_plane(&dir);
    let first = plane.call(&search_on("a", "tc-a")).expect("a result");
    assert!(!first.is_error, "{}", first.content);
    let started = Instant::now();
    let second = plane.call(&search_on("b", "tc-b")).expect("a result");
    assert!(!second.is_error, "{}", second.content);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "b waited {:?}",
        started.elapsed()
    );
    plane.end_run();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plane serves one run at a time: the end of a run withdraws its
/// boundary, so a call between runs is refused before any request, and the
/// next run's boundary is the one judged (here it does not name the
/// loopback host: the SSRF floor refuses it, nothing is sent).
#[test]
fn a_rebound_plane_judges_the_new_runs_boundary() {
    let server = scripted(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => json_reply(200, &text_result(seen, "ok")),
    });
    let dir = approved_project("rebind", &server);
    let plane = bound_plane(&dir);
    assert!(!plane.call(&search("tc-1")).expect("a result").is_error);
    plane.end_run();
    let before = server.seen().len();
    let between = plane.call(&search("tc-2")).expect("a result");
    assert_eq!(code(&between), Some("NIKA-MCP-001"), "{}", between.content);
    assert!(!transient(&between));
    assert!(
        (between.content).contains("no run lent the plane a network boundary"),
        "{}",
        between.content
    );
    plane.bind_run(McpRunScope::new(vec!["mcp.example.com".to_owned()]));
    let next = plane.call(&search("tc-3")).expect("a result");
    assert_eq!(code(&next), Some("NIKA-SEC-005"), "{}", next.content);
    assert_eq!(
        server.seen().len(),
        before,
        "nothing was sent after the run"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Three sessions whose `DELETE` the server never answers: the end of the run
/// starts closing all three, then waits for them together, so it returns
/// within about one close bound (2 s, and 1 s for the threads), not three.
#[test]
fn ending_a_run_waits_once_for_all_its_sessions() {
    let stall = Arc::new(AtomicBool::new(false));
    let stalls = Arc::clone(&stall);
    let forward = answering(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => json_reply(200, &text_result(seen, "ok")),
    });
    let slow = TestServer::start(move |seen| {
        if seen.method == "DELETE" && stalls.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(8));
        }
        forward(seen)
    });
    let urls: Vec<(String, String)> = ["a", "b", "c"]
        .iter()
        .map(|name| ((*name).to_owned(), slow.url(&format!("/{name}"))))
        .collect();
    let named: Vec<(&str, &str)> = (urls.iter())
        .map(|(name, url)| (name.as_str(), url.as_str()))
        .collect();
    let dir = project_with("teardown", &named);
    for (name, url) in &named {
        approve_remote(&dir, name, url);
    }
    stall.store(true, Ordering::SeqCst);
    let plane = bound_plane(&dir);
    for (name, _) in &named {
        let out = plane.call(&search_on(name, "tc")).expect("a result");
        assert!(!out.is_error, "{name}: {}", out.content);
    }
    let started = Instant::now();
    plane.end_run();
    let took = started.elapsed();
    assert!(took < Duration::from_millis(4500), "took {took:?}");
    wait_for(|| deletes(&slow) >= 6);
    assert_eq!(deletes(&slow), 6, "three for approval, one per run session");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A run stopped while a server answers the session's first listing page
/// slowly (3 s; the listing's own total bound is tested in `remote/tests.rs`):
/// the call stops at once, unsent, while the half-open session ends on a
/// thread of its own, its `DELETE` held by the server; the end of the run
/// waits for neither, and that session still ends, with exactly one `DELETE`.
#[test]
fn a_stop_during_a_slow_listing_ends_the_call_and_the_run_at_once() {
    let listings = AtomicUsize::new(0);
    let hold = Arc::new(AtomicBool::new(false));
    let holds = Arc::clone(&hold);
    let forward = answering(move |seen| match seen.rpc_method() {
        Some("tools/list") if listings.fetch_add(1, Ordering::SeqCst) == 0 => listing(seen),
        Some("tools/list") => {
            std::thread::sleep(Duration::from_secs(3));
            json_reply(
                200,
                &rpc_result(seen, json!({ "tools": [], "nextCursor": "next" })),
            )
        }
        _ => json_reply(200, &text_result(seen, "ok")),
    });
    let server = TestServer::start(move |seen| {
        if seen.method == "DELETE" && holds.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(5));
        }
        forward(seen)
    });
    let dir = approved_project("slow-listing", &server);
    let before = deletes(&server);
    hold.store(true, Ordering::SeqCst);
    let plane = Arc::new(bound_plane(&dir));
    let stop = CancelCtx::new();
    let (running, stopping) = (Arc::clone(&plane), stop.clone());
    let call = on_a_thread(move || running.call_until(&search("tc-1"), &stopping));
    wait_for(|| server.rpc("tools/list").len() >= 2);
    let stopped_at = Instant::now();
    stop.cancel();
    let out = call.join().expect("the call thread").expect("a result");
    assert!(
        stopped_at.elapsed() < Duration::from_millis(1500),
        "the session's close never holds the call: {:?}",
        stopped_at.elapsed()
    );
    assert_eq!(code(&out), Some("NIKA-CANCEL-001"), "{}", out.content);
    assert!(
        out.content.contains("before it was sent"),
        "{}",
        out.content
    );
    assert!(
        server.rpc("tools/call").is_empty(),
        "the call was never sent"
    );
    let ending = Instant::now();
    plane.end_run();
    assert!(
        ending.elapsed() < Duration::from_secs(4),
        "{:?}",
        ending.elapsed()
    );
    // The half-open session was handed off, not dropped: once its slow page
    // ends, it sends its own `DELETE`, and nothing sends a second.
    wait_for(|| deletes(&server) > before);
    drop(plane);
    assert_eq!(
        deletes(&server) - before,
        1,
        "the half-open session ends once"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A connect that fails keeps its class: an unreachable server (a refused
/// connection, before any byte left) may be retried; a server that answers
/// another revision never is (the same request gets the same answer).
#[test]
fn a_failed_connect_keeps_its_class() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let gone = format!("http://{}/mcp", closed.local_addr().expect("its address"));
    drop(closed);
    let other = TestServer::start(|seen| match seen.rpc_method() {
        Some("initialize") => json_reply(200, &rpc_result(seen, initialize_result("2025-06-18"))),
        _ => status(202, &[]),
    });
    let elsewhere = other.url("/mcp");
    let entries = [("gone", gone.as_str()), ("other", elsewhere.as_str())];
    let dir = project_with("classes", &entries);
    for (name, url) in entries {
        let config = McpServerConfig::remote(name, url);
        approve_server(&config, &Listed, &dir, 1).expect("approved");
    }
    let plane = bound_plane(&dir);
    let unreachable = plane.call(&search_on("gone", "tc-1")).expect("a result");
    assert_eq!(
        code(&unreachable),
        Some("NIKA-MCP-001"),
        "{}",
        unreachable.content
    );
    assert!(
        transient(&unreachable),
        "nothing was sent: {}",
        unreachable.content
    );
    let incompatible = plane.call(&search_on("other", "tc-2")).expect("a result");
    assert_eq!(
        code(&incompatible),
        Some("NIKA-MCP-001"),
        "{}",
        incompatible.content
    );
    assert!(!transient(&incompatible), "{}", incompatible.content);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The end of a run waits a bounded time (3 s) for a call still holding its
/// server's session (a stopped call whose cancel the server never answers),
/// then leaves that session to the call: the end returns within that wait,
/// and the session ends once, when its call is done.
///
/// The 2.5 s floor holds because the call keeps the session for as long as
/// its unanswered cancel notice may take (`NOTIFY_TIMEOUT`, 5 s), which is
/// longer than the run's wait (`BUSY_SESSION_WAIT`, 3 s) by a margin: were
/// the notice bound shorter, the call would release the session first and
/// the end would return early.
#[test]
fn ending_a_run_leaves_a_busy_session_to_its_call() {
    let forward = answering(|seen| match seen.rpc_method() {
        Some("tools/list") => listing(seen),
        _ => Reply::Stream {
            parts: vec![
                Part::Pause(Duration::from_secs(20)),
                Part::Event(text_result(seen, "late")),
            ],
        },
    });
    let server = TestServer::start(move |seen| {
        if seen.rpc_method() == Some("notifications/cancelled") {
            std::thread::sleep(Duration::from_secs(20));
        }
        forward(seen)
    });
    let dir = approved_project("busy", &server);
    let before = deletes(&server);
    let plane = Arc::new(bound_plane(&dir));
    let stop = CancelCtx::new();
    let (running, stopping) = (Arc::clone(&plane), stop.clone());
    let call = on_a_thread(move || running.call_until(&search("tc-1"), &stopping));
    wait_for(|| server.rpc("tools/call").len() == 1);
    stop.cancel();
    wait_for(|| server.rpc("notifications/cancelled").len() == 1);
    let ending = Instant::now();
    plane.end_run();
    let took = ending.elapsed();
    assert!(
        took > Duration::from_millis(2500) && took < Duration::from_millis(4500),
        "the end waits about 3 s: {took:?}"
    );
    assert_eq!(
        deletes(&server),
        before,
        "a session is never ended under its call"
    );
    let out = call.join().expect("the call thread").expect("a result");
    assert_eq!(code(&out), Some("NIKA-CANCEL-001"), "{}", out.content);
    wait_for(|| deletes(&server) > before);
    assert_eq!(deletes(&server) - before, 1, "ended once, after its call");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The plane reads the registry and the pins once, before any server starts, and decides from
/// that reading for the whole run.
#[test]
fn the_plane_reads_the_registry_and_pins_once_for_the_run() {
    let dir = project_at("snapshot", "https://mcp.example.com/mcp");
    let config = McpServerConfig::remote("hosted", "https://mcp.example.com/mcp");
    approve_server(&config, &Listed, &dir, 1_700_000_000).expect("approved");
    let plane = McpToolPlane::lazy(&dir);
    let names = |plane: &McpToolPlane| -> Vec<String> {
        plane.tool_defs().into_iter().map(|def| def.name).collect()
    };
    let before = names(&plane);
    assert_eq!(before, ["mcp:hosted/search"]);
    std::fs::write(
        dir.join(crate::pin::PINS_PATH),
        r#"{"mcp_pins_format":1,"servers":{}}"#,
    )
    .expect("the pins rewritten");
    std::fs::write(
        dir.join(SERVERS_PATH),
        r#"{"mcp_servers_format":1,"servers":{}}"#,
    )
    .expect("the registry rewritten");
    assert_eq!(names(&plane), before, "the snapshot holds");
    assert_eq!(
        names(&McpToolPlane::lazy(&dir)),
        Vec::<String>::new(),
        "a new plane reads the files as they are now"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
