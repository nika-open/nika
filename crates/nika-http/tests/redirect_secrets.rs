// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A redirect to another origin and the run's secrets. Both origins sit inside the declared
//! boundary (`*`), so only the secret rule decides. Each case is judged where it matters: at the
//! server the redirect points to, which records every request it receives.
//!
//! - a header whose value carries a secret is dropped; a header that carries none is kept;
//! - a hop that keeps its body (a 307 or 308, and a 301 or 302 for every method but POST) is
//!   refused before any contact when that body would resend a secret, however short;
//! - a hop whose URL would carry a secret is refused before any contact;
//! - a secret is also looked for percent-encoded, as a form body or a query carries it;
//! - on the same origin, nothing changes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// The port-space guard is a std Mutex held across each async test on purpose: it serialises the
// loopback fixtures, and nothing else contends for it.
#![allow(clippy::await_holding_lock)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use nika_http::{HttpConfig, NetBoundary, ReqwestHttp, SsrfMode};
use nika_kernel::http::{HttpGetDyn as _, HttpPostDyn as _, RequestSecrets};
use nika_kernel::{HttpError, HttpMethod, HttpRequest};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The secret the run resolved, as a header and a body carry it.
const SECRET: &str = "s3cret-token-0123456789";

/// One fixture server at a time: the tests share loopback port space.
static NET_LOCK: Mutex<()> = Mutex::new(());

fn net_guard() -> std::sync::MutexGuard<'static, ()> {
    NET_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Every request a server received: its head (lowercase) and its body.
type Received = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// Serve `responses` in order (the last repeats) on a loopback port, recording each request.
async fn serve(responses: Vec<String>) -> (SocketAddr, Received) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received: Received = Arc::default();
    let log = Arc::clone(&received);
    tokio::spawn(async move {
        let mut i = 0usize;
        while let Ok((mut sock, _)) = listener.accept().await {
            let response = responses[i.min(responses.len() - 1)].clone();
            i += 1;
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let request = read_request(&mut sock).await;
                log.lock().unwrap().push(request);
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    (addr, received)
}

/// The request head and its `Content-Length` body.
async fn read_request(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    let head_end = loop {
        match sock.read(&mut tmp).await {
            Ok(n) if n > 0 => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
            }
            _ => return (String::from_utf8_lossy(&buf).to_lowercase(), Vec::new()),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < length {
        match sock.read(&mut tmp).await {
            Ok(n) if n > 0 => body.extend_from_slice(&tmp[..n]),
            _ => break,
        }
    }
    (head, body)
}

fn ok() -> String {
    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned()
}

fn redirect(status: u16, location: &str) -> String {
    format!(
        "HTTP/1.1 {status} Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: \
         close\r\n\r\n"
    )
}

/// A client whose declared boundary admits every host, so only the secret rule decides.
fn client() -> ReqwestHttp {
    let mut config = HttpConfig::new();
    config.ssrf = SsrfMode::Disabled;
    config.net = NetBoundary::Declared(vec!["*".to_owned()]);
    ReqwestHttp::with_config(config).expect("client builds")
}

fn with_secret(mut request: HttpRequest) -> HttpRequest {
    request.secrets = RequestSecrets::new([SECRET]);
    request
}

/// A 302 to another origin: the header that carries the secret does not reach it, the plain
/// header does.
#[tokio::test]
async fn a_header_that_carries_a_secret_is_dropped_on_a_redirect_to_another_origin() {
    let _net = net_guard();
    let (target, received) = serve(vec![ok()]).await;
    let (start, _) = serve(vec![redirect(302, &format!("http://{target}/final"))]).await;
    let mut request = with_secret(HttpRequest::get(format!("http://{start}/start")));
    request
        .headers
        .insert("X-Service-Token".to_owned(), format!("Token {SECRET}"));
    request
        .headers
        .insert("X-Request-Id".to_owned(), "plain-id-42".to_owned());
    let response = client()
        .get(request)
        .await
        .expect("the redirect is followed");
    assert_eq!(response.status, 200);
    let received = received.lock().unwrap();
    assert_eq!(received.len(), 1, "the target is reached once");
    let (head, _) = &received[0];
    assert!(
        !head.contains("x-service-token"),
        "the secret header reached the target: {head}"
    );
    assert!(
        !head.contains(&SECRET.to_lowercase()),
        "the secret reached the target: {head}"
    );
    assert!(
        head.contains("x-request-id: plain-id-42"),
        "the plain header was lost: {head}"
    );
}

/// On the same origin the header still rides the hop.
#[tokio::test]
async fn on_the_same_origin_the_secret_header_still_rides_the_hop() {
    let _net = net_guard();
    let (server, received) = serve(vec![redirect(302, "/final"), ok()]).await;
    let mut request = with_secret(HttpRequest::get(format!("http://{server}/start")));
    request
        .headers
        .insert("X-Service-Token".to_owned(), SECRET.to_owned());
    client()
        .get(request)
        .await
        .expect("the redirect is followed");
    let received = received.lock().unwrap();
    assert_eq!(received.len(), 2);
    assert!(
        received[1]
            .0
            .contains(&format!("x-service-token: {}", SECRET.to_lowercase())),
        "the same-origin hop lost the header: {}",
        received[1].0
    );
}

/// A 307 or 308 to another origin keeps its method and body: with a secret in the body, the hop
/// is refused, it names the host and never the secret, and the target is never contacted.
#[tokio::test]
async fn a_307_or_308_that_would_resend_a_secret_in_its_body_is_refused() {
    for status in [307, 308] {
        let _net = net_guard();
        let (target, received) = serve(vec![ok()]).await;
        let (start, _) = serve(vec![redirect(status, &format!("http://{target}/final"))]).await;
        let mut request = with_secret(HttpRequest::post(format!("http://{start}/start")));
        request.body = Some(format!("{{\"token\":\"{SECRET}\"}}").into());
        let error = client()
            .post(request)
            .await
            .expect_err("the hop is refused");
        let HttpError::RedirectWouldCarrySecret { host, carrier } = &error else {
            panic!("{status}: expected the secret-redirect refusal, got {error:?}");
        };
        assert_eq!(
            (host.as_str(), *carrier),
            ("127.0.0.1", "the request body"),
            "{status}"
        );
        assert!(
            !error.to_string().contains(SECRET),
            "{status}: the error names the secret"
        );
        assert!(
            received.lock().unwrap().is_empty(),
            "{status}: the target was contacted"
        );
    }
}

/// A 307 to another origin whose body carries no secret is followed, body and all.
#[tokio::test]
async fn a_307_whose_body_carries_no_secret_is_followed() {
    let _net = net_guard();
    let (target, received) = serve(vec![ok()]).await;
    let (start, _) = serve(vec![redirect(307, &format!("http://{target}/final"))]).await;
    let mut request = with_secret(HttpRequest::post(format!("http://{start}/start")));
    request.body = Some("{\"query\":\"plain\"}".into());
    client()
        .post(request)
        .await
        .expect("the redirect is followed");
    let received = received.lock().unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].1, b"{\"query\":\"plain\"}");
}

/// A hop whose URL would carry a secret is refused before any contact, whatever its status.
#[tokio::test]
async fn a_hop_whose_url_would_carry_a_secret_is_refused() {
    for status in [302, 307] {
        let _net = net_guard();
        let (target, received) = serve(vec![ok()]).await;
        let location = format!("http://{target}/final?key={SECRET}");
        let (start, _) = serve(vec![redirect(status, &location)]).await;
        let request = with_secret(HttpRequest::get(format!("http://{start}/start")));
        let error = client().get(request).await.expect_err("the hop is refused");
        let HttpError::RedirectWouldCarrySecret { host, carrier } = &error else {
            panic!("{status}: expected the secret-redirect refusal, got {error:?}");
        };
        assert_eq!(
            (host.as_str(), *carrier),
            ("127.0.0.1", "the URL"),
            "{status}"
        );
        assert!(
            !error.to_string().contains(SECRET),
            "{status}: the error names the secret"
        );
        assert!(
            received.lock().unwrap().is_empty(),
            "{status}: the target was contacted"
        );
    }
}

/// Assert that `error` is the secret-redirect refusal for `carrier`, that it never names the
/// secret, and that the target received nothing.
fn assert_refused(error: &HttpError, carrier: &str, secret: &str, received: &Received, case: &str) {
    let HttpError::RedirectWouldCarrySecret { host, carrier: got } = error else {
        panic!("{case}: expected the secret-redirect refusal, got {error:?}");
    };
    assert_eq!((host.as_str(), *got), ("127.0.0.1", carrier), "{case}");
    assert!(
        !error.to_string().contains(secret),
        "{case}: the error names the secret"
    );
    assert!(
        received.lock().unwrap().is_empty(),
        "{case}: the target was contacted"
    );
}

/// A 301 or 302 drops the body of a POST only: a PUT, a PATCH or a DELETE keeps it, so a hop to
/// another origin that would resend a secret in it is refused like a 307.
#[tokio::test]
async fn a_301_or_302_that_keeps_a_body_with_a_secret_is_refused() {
    for (status, method) in [
        (301, HttpMethod::Put),
        (302, HttpMethod::Put),
        (302, HttpMethod::Patch),
        (302, HttpMethod::Delete),
    ] {
        let _net = net_guard();
        let (target, received) = serve(vec![ok()]).await;
        let (start, _) = serve(vec![redirect(status, &format!("http://{target}/final"))]).await;
        let mut request = with_secret(HttpRequest::post(format!("http://{start}/start")));
        request.method = method;
        request.body = Some(format!("{{\"token\":\"{SECRET}\"}}").into());
        let error = client()
            .post(request)
            .await
            .expect_err("the hop is refused");
        let case = format!("{status} {method:?}");
        assert_refused(&error, "the request body", SECRET, &received, &case);
    }
}

/// A POST on a 302 becomes a bodyless GET: the secret body is not resent, so the hop is followed.
#[tokio::test]
async fn a_post_demoted_by_a_302_is_followed_without_its_body() {
    let _net = net_guard();
    let (target, received) = serve(vec![ok()]).await;
    let (start, _) = serve(vec![redirect(302, &format!("http://{target}/final"))]).await;
    let mut request = with_secret(HttpRequest::post(format!("http://{start}/start")));
    request.body = Some(format!("{{\"token\":\"{SECRET}\"}}").into());
    client()
        .post(request)
        .await
        .expect("the demoted hop is followed");
    let received = received.lock().unwrap();
    assert_eq!(received.len(), 1);
    assert!(received[0].0.starts_with("get "), "{}", received[0].0);
    assert!(received[0].1.is_empty(), "the body was resent");
}

/// A body is judged on every secret, however short, as the masker scrubs a payload: a six-byte
/// code in a 307 body is refused.
#[tokio::test]
async fn a_short_secret_in_a_kept_body_is_refused() {
    const SHORT: &str = "482913";
    let _net = net_guard();
    let (target, received) = serve(vec![ok()]).await;
    let (start, _) = serve(vec![redirect(307, &format!("http://{target}/final"))]).await;
    let mut request = HttpRequest::post(format!("http://{start}/start"));
    request.secrets = RequestSecrets::new([SHORT]);
    request.body = Some(format!("{{\"code\":\"{SHORT}\"}}").into());
    let error = client()
        .post(request)
        .await
        .expect_err("the hop is refused");
    assert_refused(&error, "the request body", SHORT, &received, "six bytes");
}

/// A secret with characters a form or a query escapes travels percent-encoded: it is found in
/// that form too, in a form body kept by a 307 and in the URL of any redirect.
#[tokio::test]
async fn a_percent_encoded_secret_is_found_in_a_form_body_and_in_a_url() {
    const ODD: &str = "k3y/with+odd chars=0123";
    const FORM: &str = "k3y%2Fwith%2Bodd+chars%3D0123";
    const QUERY: &str = "k3y%2fwith%2Bodd%20chars%3d0123";
    {
        let _net = net_guard();
        let (target, received) = serve(vec![ok()]).await;
        let (start, _) = serve(vec![redirect(307, &format!("http://{target}/final"))]).await;
        let mut request = HttpRequest::post(format!("http://{start}/start"));
        request.secrets = RequestSecrets::new([ODD]);
        request.headers.insert(
            "content-type".to_owned(),
            "application/x-www-form-urlencoded".to_owned(),
        );
        request.body = Some(format!("user=me&token={FORM}").into());
        let error = client()
            .post(request)
            .await
            .expect_err("the hop is refused");
        assert_refused(&error, "the request body", ODD, &received, "form body");
    }
    {
        let _net = net_guard();
        let (target, received) = serve(vec![ok()]).await;
        let location = format!("http://{target}/final?key={QUERY}");
        let (start, _) = serve(vec![redirect(302, &location)]).await;
        let mut request = HttpRequest::get(format!("http://{start}/start"));
        request.secrets = RequestSecrets::new([ODD]);
        let error = client().get(request).await.expect_err("the hop is refused");
        assert_refused(&error, "the URL", ODD, &received, "query");
    }
}
