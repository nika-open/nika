// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Why a request failed (stdlib §`nika:fetch` · « Why a request failed », #2361): one case per
//! class. Over the real transport where the class comes from the wire (a closed port, a server
//! that never answers, a reserved name, a plain server spoken TLS to, a loop, a large body); over
//! the mock where it is the engine's own judgment (a status, an extraction, a stopped chain).

use std::net::SocketAddr;
use std::time::Duration;

use nika_kernel::io::clock::ClockDyn;
use nika_kernel::runtime::tool_executor::RequestFailure;
use nika_kernel_mock::{MockClock, MockFs, MockHttp};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

const FETCH: &str = "NIKA-BUILTIN-FETCH-001";

fn args(value: &Value) -> Args {
    value.as_object().expect("test args").clone()
}

/// A transport to loopback with the SSRF floor off (as the other loopback tests), configured.
fn loopback(configure: impl FnOnce(&mut nika_http::HttpConfig)) -> nika_http::ReqwestHttp {
    let mut config = nika_http::HttpConfig::new();
    config.ssrf = nika_http::SsrfMode::Disabled;
    configure(&mut config);
    nika_http::ReqwestHttp::with_config(config).expect("client builds")
}

/// One fetch, with the task's `timeout:` when given, on a clock that does not move.
async fn fetch_over<H: HttpGetDyn + HttpPostDyn>(
    http: &H,
    value: &Value,
    deadline: Option<Duration>,
) -> BuiltinOutcome {
    fetch_timed(http, value, deadline, &MockClock::new()).await
}

/// One fetch, with the task's `timeout:` when given, read on `clock`.
async fn fetch_timed<H: HttpGetDyn + HttpPostDyn, K: ClockDyn + Sync>(
    http: &H,
    value: &Value,
    deadline: Option<Duration>,
    clock: &K,
) -> BuiltinOutcome {
    super::fetch_with_clock(
        http,
        &MockFs::new(),
        &FsBoundary::unbounded(),
        &args(value),
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (deadline, &RequestSecrets::default(), None, clock),
    )
    .await
}

/// A clock the test drives: each reading moves it `step` forward, so a request reads as having
/// taken exactly one step, whatever the wall clock did meanwhile.
pub(crate) struct Ticking {
    clock: MockClock,
    step: Duration,
}

impl Ticking {
    pub(crate) fn by(step: Duration) -> Self {
        Self {
            clock: MockClock::new(),
            step,
        }
    }
}

impl ClockDyn for Ticking {
    fn now(&self) -> std::time::Instant {
        self.clock.advance(self.step);
        self.clock.now()
    }

    fn system_now(&self) -> std::time::SystemTime {
        self.clock.system_now()
    }

    async fn sleep(&self, _duration: Duration) {}
}

/// A server that answers each connection in turn with the next of `replies`, after `delay`.
async fn serve(delay: Duration, replies: Vec<Vec<u8>>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        for reply in replies {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0_u8; 8192];
            let _ = socket.read(&mut buf).await;
            tokio::time::sleep(delay).await;
            let _ = socket.write_all(&reply).await;
            let _ = socket.shutdown().await;
        }
    });
    addr
}

fn reply(head: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn redirect(to: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .into_bytes()
}

/// What a failure says: its code, its class, and whether it may be retried.
fn said(failure: &BuiltinFailure) -> (&'static str, Option<RequestFailure>, bool) {
    (failure.code, failure.failure, failure.transient)
}

/// A port nothing listens on: the connection is refused, `connect`, retryable for a GET.
#[tokio::test]
async fn a_refused_connection_is_connect() {
    let closed = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        listener.local_addr().expect("addr")
    };
    let failure = fetch_over(
        &loopback(|_| {}),
        &json!({"url": format!("http://{closed}/"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("nothing listens");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Connect), true));
}

/// A server that answers after the transport's own bound: `timeout`, retryable for a GET. With
/// no task `timeout:` the bound is the transport's, and the message names the setting.
#[tokio::test]
async fn the_transports_own_bound_is_timeout() {
    let slow = serve(Duration::from_secs(5), vec![reply("200 OK", "late")]).await;
    let failure = fetch_over(
        &loopback(|config| config.timeout = Duration::from_millis(200)),
        &json!({"url": format!("http://{slow}/"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("the transport gives up");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Timeout), true));
    assert!(
        failure.message.contains("`timeout:`"),
        "{}",
        failure.message
    );
}

/// Whether the task's own `timeout:` ran out is read on the injected clock, the one the runtime
/// times the task's budget on, never on the wall clock: the same transport timeout settles the
/// task `NIKA-TIMEOUT-001` (never retryable, no `failure`, no details) when that clock says the
/// request outlasted the task's 200 ms, and stays FETCH-001 `timeout` (a shorter bound of the
/// transport, retryable for a GET) when it says it did not.
#[tokio::test]
async fn the_injected_clock_decides_whether_the_task_timed_out() {
    let timed_out = || MockHttp::new().enqueue_err(HttpError::Timeout { duration_ms: 200 });
    let call = json!({"url": "https://service.test/slow", "mode": "raw"});
    let deadline = Some(Duration::from_millis(200));
    let past = Ticking::by(Duration::from_millis(250));
    let failure = fetch_timed(&timed_out(), &call, deadline, &past)
        .await
        .expect_err("the task's clock ran out");
    assert_eq!(said(&failure), ("NIKA-TIMEOUT-001", None, false));
    assert_eq!(failure.details, None);
    assert!(failure.message.contains("200 ms"), "{}", failure.message);
    let within = Ticking::by(Duration::from_millis(50));
    let failure = fetch_timed(&timed_out(), &call, deadline, &within)
        .await
        .expect_err("the transport's own bound fired");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Timeout), true));
    let exactly = Ticking::by(Duration::from_millis(200));
    let failure = fetch_timed(&timed_out(), &call, deadline, &exactly)
        .await
        .expect_err("the task's clock reached its timeout");
    assert_eq!(
        failure.code, "NIKA-TIMEOUT-001",
        "the budget's own boundary"
    );
}

/// A reserved name (`.invalid`) is never looked up: `dns`, over the enforcing transport the
/// engine runs `nika:fetch` on.
#[tokio::test]
async fn a_name_that_leads_nowhere_is_dns() {
    let enforcing =
        nika_http::ReqwestHttp::with_config(nika_http::HttpConfig::new()).expect("client builds");
    let failure = fetch_over(
        &enforcing,
        &json!({"url": "https://api.nika.invalid/v1", "mode": "raw"}),
        None,
    )
    .await
    .expect_err("no address");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Dns), true));
}

/// A server that does not speak TLS, spoken TLS to: the handshake fails, `tls`.
#[tokio::test]
async fn a_failed_handshake_is_tls() {
    let plain = serve(Duration::ZERO, vec![reply("200 OK", "plain")]).await;
    let failure = fetch_over(
        &loopback(|_| {}),
        &json!({"url": format!("https://{plain}/"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("no TLS on the other side");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Tls), true));
}

/// A body past the size cap: `too_large`, not retryable.
#[tokio::test]
async fn a_body_past_the_cap_is_too_large() {
    let big = serve(Duration::ZERO, vec![reply("200 OK", &"x".repeat(64))]).await;
    let failure = fetch_over(
        &loopback(|config| config.max_response_bytes = 8),
        &json!({"url": format!("http://{big}/"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("past the cap");
    assert_eq!(
        said(&failure),
        (FETCH, Some(RequestFailure::TooLarge), false)
    );
}

/// A chain that comes back is detected without `redirects:`: `loop`, never retryable, and no
/// chain on the failure (only `redirects:` asks for it).
#[tokio::test]
async fn a_loop_is_detected_without_redirects() {
    let looping = serve(Duration::ZERO, vec![redirect("/b"), redirect("/a")]).await;
    let failure = fetch_over(
        &loopback(|_| {}),
        &json!({"url": format!("http://{looping}/a"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("the chain comes back to /a");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Loop), false));
    assert_eq!(failure.redirect, None);
}

/// With `redirects:` a stopped chain keeps its hops beside its class, for a loop and a limit;
/// without it a limit is still `limit`. Neither is retryable.
#[tokio::test]
async fn a_stopped_chain_keeps_its_hops_beside_its_class() {
    use nika_kernel::io::http::RedirectHop;
    let stopped = |class: RequestFailure| {
        let hops = vec![RedirectHop::new("https://service.test/a", 302)];
        match class {
            RequestFailure::Loop => HttpError::RedirectLoop { first: 0, hops },
            _ => HttpError::TooManyRedirects { max: 1, hops },
        }
    };
    for class in [RequestFailure::Loop, RequestFailure::Limit] {
        for asked in [true, false] {
            let mut call = json!({"url": "https://service.test/a", "mode": "raw"});
            if asked {
                call["redirects"] = json!({"max": 1});
            }
            let failure = fetch_over(&MockHttp::new().enqueue_err(stopped(class)), &call, None)
                .await
                .expect_err("the chain stopped");
            assert_eq!(said(&failure), (FETCH, Some(class), false), "{call}");
            assert_eq!(failure.redirect.is_some(), asked, "{call}");
        }
    }
}

/// An answer whose status is not accepted: `status`, its status beside it, the status table's
/// retry class (a 404 is not retryable, a 503 is).
#[tokio::test]
async fn an_unaccepted_status_is_status() {
    for (status, transient) in [(404, false), (503, true)] {
        let failure = fetch_over(
            &MockHttp::new().enqueue_ok(status, "no"),
            &json!({"url": "https://service.test/x", "mode": "raw"}),
            None,
        )
        .await
        .expect_err("not a 2xx");
        assert_eq!(
            said(&failure),
            (FETCH, Some(RequestFailure::Status), transient)
        );
        assert_eq!(failure.details, Some(json!({"status_code": status})));
    }
}

/// An accepted answer whose body is not what its mode reads (`mode: jq` on a page): `extract`,
/// the accepted status kept beside it.
#[tokio::test]
async fn a_body_its_mode_cannot_read_is_extract() {
    let page = "<html><body>not json</body></html>";
    let failure = fetch_over(
        &MockHttp::new().enqueue_ok(200, page),
        &json!({"url": "https://service.test/x", "mode": "jq", "jq": "."}),
        None,
    )
    .await
    .expect_err("a page is not JSON");
    assert_eq!(
        said(&failure),
        (FETCH, Some(RequestFailure::Extract), false)
    );
    let accepted = fetch_over(
        &MockHttp::new().enqueue_ok(404, page),
        &json!({"url": "https://service.test/x", "mode": "jq", "jq": ".",
                "response": {"accept": [404]}}),
        None,
    )
    .await
    .expect_err("a page is not JSON");
    assert_eq!(accepted.failure, Some(RequestFailure::Extract));
    assert_eq!(
        accepted.details,
        Some(json!({"status_code": 404, "accepted": [404]}))
    );
}

/// No class where no request was attempted (a policy refused before any request) or where a
/// security code answers (the SSRF floor): the spec gives those none.
#[tokio::test]
async fn no_class_before_a_request_or_on_a_security_refusal() {
    let http = MockHttp::new();
    let refused = fetch_over(
        &http,
        &json!({"url": "https://service.test/x", "response": {"accept": []}}),
        None,
    )
    .await
    .expect_err("an empty accept set");
    assert_eq!(said(&refused), (FETCH, None, false));
    assert!(http.sent_requests().is_empty(), "nothing was sent");
    let blocked = fetch_over(
        &MockHttp::new().enqueue_err(HttpError::SsrfBlocked {
            url: "http://127.0.0.1/".to_owned(),
        }),
        &json!({"url": "http://127.0.0.1/"}),
        None,
    )
    .await
    .expect_err("the floor refuses");
    assert_eq!(said(&blocked), ("NIKA-SEC-005", None, false));
}

/// #2361 review · a mode that resolves to `jq` with no `jq:` program is refused before any
/// request, so it carries no class.
#[tokio::test]
async fn a_jq_mode_without_its_program_refuses_before_the_request() {
    let http = MockHttp::new().enqueue_ok(200, "{}");
    let refused = fetch_over(
        &http,
        &json!({"url": "https://service.test/x", "mode": "jq"}),
        None,
    )
    .await
    .expect_err("no program to run");
    assert_eq!(said(&refused), (FETCH, None, false));
    assert!(refused.message.contains("`jq:`"), "{}", refused.message);
    assert!(http.sent_requests().is_empty(), "the request was not spent");
}

/// A failure the transport does not tell apart is `other`, the broader class.
#[tokio::test]
async fn an_untold_transport_failure_is_other() {
    let failure = fetch_over(
        &MockHttp::new().enqueue_err(HttpError::Other {
            reason: "response body decoding failed".to_owned(),
        }),
        &json!({"url": "https://service.test/x", "mode": "raw"}),
        None,
    )
    .await
    .expect_err("the exchange failed");
    assert_eq!(said(&failure), (FETCH, Some(RequestFailure::Other), false));
}

/// Pins today's gap (#2388): the status is not yet judged at the head. The transport reads the
/// whole body before it hands a status over, so an unaccepted 404 whose body passes the cap
/// reads `too_large`, and one whose body is cut reads `connect`, where the stdlib says `status`.
/// When the transport hands the status over first, this test changes with it.
#[tokio::test]
async fn an_unaccepted_status_whose_body_fails_is_not_yet_status() {
    let big = serve(
        Duration::ZERO,
        vec![reply("404 Not Found", &"x".repeat(64))],
    )
    .await;
    let too_large = fetch_over(
        &loopback(|config| config.max_response_bytes = 8),
        &json!({"url": format!("http://{big}/"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("past the cap");
    assert_eq!(too_large.failure, Some(RequestFailure::TooLarge));
    let cut = serve(
        Duration::ZERO,
        vec![
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort"
                .to_vec(),
        ],
    )
    .await;
    let cut = fetch_over(
        &loopback(|_| {}),
        &json!({"url": format!("http://{cut}/"), "mode": "raw"}),
        None,
    )
    .await
    .expect_err("the body stops short");
    assert_eq!(cut.failure, Some(RequestFailure::Connect));
}

/// The class crosses to the task's error beside the facts already there: `status_code` and
/// `accepted` for a status, `redirects` for a stopped chain.
#[test]
fn the_class_crosses_beside_the_other_facts() {
    use nika_kernel::io::http::RedirectHop;
    use nika_kernel::runtime::tool_executor::StoppedRedirect;
    let details = |failure: BuiltinFailure| {
        crate::render("call-1", Err(failure))
            .error_meta
            .and_then(|meta| meta.details)
            .map(|details| details.to_value())
    };
    let status = BuiltinFailure::new(FETCH, "HTTP 404")
        .with_details(json!({"status_code": 404, "accepted": [200]}))
        .with_failure(RequestFailure::Status);
    assert_eq!(
        details(status),
        Some(json!({"status_code": 404, "accepted": [200], "failure": "status"}))
    );
    let stopped = BuiltinFailure::new(FETCH, "redirect loop")
        .with_failure(RequestFailure::Loop)
        .with_redirect(StoppedRedirect::Loop {
            first: 0,
            hops: vec![RedirectHop::new("https://service.test/a", 302)],
        });
    let crossed = details(stopped).expect("details");
    assert_eq!(crossed["failure"], "loop");
    assert_eq!(crossed["redirects"]["stopped"], "loop");
}
