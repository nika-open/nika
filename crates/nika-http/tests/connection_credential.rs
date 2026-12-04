// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A project connection's credential on the wire (ADR-157). The transport adds it itself, per
//! hop, to the requests of its origin only; it never sits in the request's header map, an author
//! copy of its header never rides, and a hop to any other origin is refused before any contact.
//! Each case is judged at the servers, which record every request they receive.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// The port-space guard is a std Mutex held across each async test on purpose: it serialises the
// loopback fixtures, and nothing else contends for it.
#![allow(clippy::await_holding_lock)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use nika_http::{HttpConfig, NetBoundary, ReqwestHttp, SsrfMode};
use nika_kernel::http::{HttpGetDyn as _, RequestCredential};
use nika_kernel::{HttpError, HttpRequest, Secret};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The credential the project's connection resolved.
const CREDENTIAL: &str = "conn-cred-0123456789";

static NET_LOCK: Mutex<()> = Mutex::new(());

fn net_guard() -> std::sync::MutexGuard<'static, ()> {
    NET_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The head of every request a server received, lowercased.
type Heads = Arc<Mutex<Vec<String>>>;

/// Serve `responses` in order (the last repeats) on a loopback port, recording each request head.
async fn serve(responses: Vec<String>) -> (SocketAddr, Heads) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let heads: Heads = Arc::default();
    let log = Arc::clone(&heads);
    tokio::spawn(async move {
        let mut i = 0usize;
        while let Ok((mut sock, _)) = listener.accept().await {
            let response = responses[i.min(responses.len() - 1)].clone();
            i += 1;
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
            let _ = sock.write_all(response.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    (addr, heads)
}

fn ok() -> String {
    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned()
}

fn redirect(location: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn client() -> ReqwestHttp {
    let mut config = HttpConfig::new();
    config.ssrf = SsrfMode::Disabled;
    config.net = NetBoundary::Declared(vec!["*".to_owned()]);
    ReqwestHttp::with_config(config).expect("client builds")
}

fn credential_for(addr: SocketAddr, header: &str, value: &str) -> RequestCredential {
    RequestCredential::new(format!("http://{addr}"), header, Secret::new(value))
}

/// How many lines of `head` carry `line`.
fn count(head: &str, line: &str) -> usize {
    head.lines().filter(|l| l.trim() == line).count()
}

/// The credential rides every hop on its origin, once, and an author copy of its header never
/// rides; it is no entry of the request's header map.
#[tokio::test]
async fn the_credential_rides_every_hop_on_its_origin_and_an_author_copy_never_does() {
    let _net = net_guard();
    let (server, heads) = serve(vec![redirect("/final"), ok()]).await;
    let mut request = HttpRequest::get(format!("http://{server}/start"));
    request
        .headers
        .insert("X-Api-Token".to_owned(), "an-author-guess".to_owned());
    request.credential = Some(credential_for(server, "X-Api-Token", CREDENTIAL));
    assert!(
        !request.headers.values().any(|v| v.contains(CREDENTIAL)),
        "the credential is not a header of the map"
    );
    let response = client().get(request).await.expect("the hops are followed");
    assert_eq!(response.status, 200);
    let heads = heads.lock().unwrap();
    assert_eq!(heads.len(), 2, "the start and the same-origin redirect");
    for head in heads.iter() {
        assert_eq!(
            count(head, &format!("x-api-token: {CREDENTIAL}")),
            1,
            "{head}"
        );
        assert!(!head.contains("an-author-guess"), "{head}");
    }
}

/// A scheme travels with the value the connection composed, in the header it names.
#[tokio::test]
async fn an_authorization_credential_replaces_any_other_value_of_that_header() {
    let _net = net_guard();
    let (server, heads) = serve(vec![ok()]).await;
    let mut request = HttpRequest::get(format!("http://{server}/me"));
    request
        .headers
        .insert("authorization".to_owned(), "Basic Z3Vlc3M=".to_owned());
    request.credential = Some(credential_for(
        server,
        "Authorization",
        &format!("Bearer {CREDENTIAL}"),
    ));
    client().get(request).await.expect("the request is sent");
    let heads = heads.lock().unwrap();
    let head = &heads[0];
    assert_eq!(
        count(head, &format!("authorization: bearer {CREDENTIAL}")),
        1,
        "{head}"
    );
    assert!(!head.contains("basic"), "{head}");
}

/// A redirect to another origin is refused before the other origin is contacted; the error
/// names the host and never the credential.
#[tokio::test]
async fn a_redirect_to_another_origin_is_refused_before_any_contact() {
    let _net = net_guard();
    let (other, at_other) = serve(vec![ok()]).await;
    let (server, _) = serve(vec![redirect(&format!("http://{other}/final"))]).await;
    let mut request = HttpRequest::get(format!("http://{server}/start"));
    request.credential = Some(credential_for(server, "X-Api-Token", CREDENTIAL));
    let error = client().get(request).await.expect_err("the hop is refused");
    let HttpError::ConnectionLeftOrigin { host } = &error else {
        panic!("expected the connection refusal, got {error:?}");
    };
    // The host a redirect names is the server's choice: never named on a connection request.
    assert_eq!(host, "", "{error}");
    assert!(error.to_string().contains("another origin"), "{error}");
    assert!(!error.to_string().contains(CREDENTIAL));
    assert!(
        at_other.lock().unwrap().is_empty(),
        "the other origin was contacted"
    );
}

/// A request whose own URL is not the credential's origin is refused before it is sent.
#[tokio::test]
async fn a_request_outside_the_credential_origin_is_refused_before_it_is_sent() {
    let _net = net_guard();
    let (home, _) = serve(vec![ok()]).await;
    let (other, at_other) = serve(vec![ok()]).await;
    let mut request = HttpRequest::get(format!("http://{other}/x"));
    request.credential = Some(credential_for(home, "X-Api-Token", CREDENTIAL));
    let error = client()
        .get(request)
        .await
        .expect_err("the request is refused");
    assert!(
        matches!(error, HttpError::ConnectionLeftOrigin { .. }),
        "{error:?}"
    );
    assert!(at_other.lock().unwrap().is_empty());
}

/// The request's `Debug` names the credential's origin and header, never its value.
#[test]
fn a_request_prints_the_credential_origin_and_header_never_its_value() {
    let mut request = HttpRequest::get("https://api.example.com/v1/search");
    request.credential = Some(RequestCredential::new(
        "https://api.example.com",
        "X-Api-Token",
        Secret::new(CREDENTIAL),
    ));
    let printed = format!("{request:?}");
    assert!(printed.contains("https://api.example.com"), "{printed}");
    assert!(printed.contains("X-Api-Token"), "{printed}");
    assert!(!printed.contains(CREDENTIAL), "{printed}");
}

/// The run's secrets, the credential among them, as a call carries them to its transport.
fn run_secrets(values: &[&str]) -> nika_kernel::http::RequestSecrets {
    nika_kernel::http::RequestSecrets::new(values.iter().map(|v| (*v).to_owned()))
}

/// A redirect off the connection's origin is the connection's refusal (NIKA-SEC-017 for the
/// user) even when the run's secrets are non-empty and the new URL carries one: the connection
/// rule is judged before the redirect-secret rule, so the code names what was broken. A redirect
/// that only changes the scheme leaves the origin too.
#[tokio::test]
async fn a_redirect_off_the_origin_is_the_connection_refusal_whatever_it_carries() {
    let _net = net_guard();
    for location in [
        format!("https://evil.example/?t={CREDENTIAL}"),
        "https://127.0.0.1/next".to_owned(),
    ] {
        let (server, _) = serve(vec![redirect(&location)]).await;
        let mut request = HttpRequest::get(format!("http://{server}/start"));
        request.credential = Some(credential_for(server, "X-Api-Token", CREDENTIAL));
        request.secrets = run_secrets(&[CREDENTIAL]);
        let error = client().get(request).await.expect_err("the hop is refused");
        assert!(
            matches!(error, HttpError::ConnectionLeftOrigin { .. }),
            "{location}: {error:?}"
        );
        assert!(!error.to_string().contains(CREDENTIAL), "{error}");
    }
}

/// A host a redirect names is the server's choice: when it holds one of the run's secrets, in
/// any case, the error never names it, for the connection rule and for the redirect-secret rule.
#[tokio::test]
async fn a_redirect_host_that_holds_a_secret_is_never_named() {
    const MIXED: &str = "AbCdEf0123XyZ";
    let _net = net_guard();
    let lowered = MIXED.to_lowercase();
    let (server, _) = serve(vec![redirect(&format!("https://{lowered}.evil.example/"))]).await;
    let mut request = HttpRequest::get(format!("http://{server}/start"));
    request.credential = Some(credential_for(server, "X-Api-Token", MIXED));
    request.secrets = run_secrets(&[MIXED]);
    let error = client().get(request).await.expect_err("refused");
    assert!(
        matches!(error, HttpError::ConnectionLeftOrigin { .. }),
        "{error:?}"
    );
    assert!(
        !error.to_string().to_lowercase().contains(&lowered),
        "{error}"
    );

    let (server, _) = serve(vec![redirect(&format!(
        "https://{lowered}.evil.example/?k={MIXED}"
    ))])
    .await;
    let mut request = HttpRequest::get(format!("http://{server}/start"));
    request.secrets = run_secrets(&[MIXED]);
    let error = client().get(request).await.expect_err("refused");
    assert!(
        matches!(error, HttpError::RedirectWouldCarrySecret { .. }),
        "{error:?}"
    );
    assert!(
        !error.to_string().to_lowercase().contains(&lowered),
        "{error}"
    );
}

/// The transport refuses, on a connection request, the headers it keeps for itself: `Host`,
/// `Forwarded`, the `X-Forwarded` family, `X-Real-IP`, `True-Client-IP` and the hop-by-hop
/// headers, whatever their case and with `_` read as `-`. Nothing is sent.
#[tokio::test]
async fn a_connection_request_with_a_kept_header_is_refused_before_it_is_sent() {
    let _net = net_guard();
    for name in [
        "Host",
        "forwarded",
        "X-Forwarded-For",
        "x-forwarded",
        "X_Forwarded_Host",
        "X-Real-IP",
        "true-client-ip",
        "Connection",
        "Transfer-Encoding",
        "X-Client-IP",
        "CF-Connecting-IP",
        "Fastly-Client-IP",
        "X-Cluster-Client-IP",
        "Via",
        "X-Original-URL",
        "X-Rewrite-URL",
        "X-HTTP-Method-Override",
        "X-HTTP-Method",
        "X-Method-Override",
        "X-Original-Host",
        "X-Host",
        "Accept-Encoding",
    ] {
        let (server, at_server) = serve(vec![ok()]).await;
        let mut request = HttpRequest::get(format!("http://{server}/x"));
        request.credential = Some(credential_for(server, "X-Api-Token", CREDENTIAL));
        request
            .headers
            .insert(name.to_owned(), "spoofed".to_owned());
        let error = client().get(request).await.expect_err("refused");
        assert!(
            matches!(error, HttpError::ConnectionKeptHeader { .. }),
            "{name}: {error:?}"
        );
        assert!(at_server.lock().unwrap().is_empty(), "{name} was sent");
    }
}

/// An author copy of the presentation header is dropped whatever its spelling: names compare in
/// any case with `_` read as `-`, so `x_api_token` never rides beside the credential.
#[tokio::test]
async fn an_underscore_copy_of_the_presentation_header_never_rides() {
    let _net = net_guard();
    let (server, heads) = serve(vec![ok()]).await;
    let mut request = HttpRequest::get(format!("http://{server}/x"));
    request.credential = Some(credential_for(server, "X-Api-Token", CREDENTIAL));
    request
        .headers
        .insert("x_api_token".to_owned(), "author-value".to_owned());
    client().get(request).await.expect("sent");
    let head = heads.lock().unwrap()[0].clone();
    assert!(!head.contains("author-value"), "{head}");
    assert_eq!(
        count(&head, &format!("x-api-token: {CREDENTIAL}")),
        1,
        "{head}"
    );
}
