// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A crawl holds the run's secrets as a single fetch does: every request it sends refuses a
//! redirect that would carry one to another origin, and every address it records shows one masked.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use nika_kernel::http::{HttpPostDyn, RequestSecrets};
use nika_kernel_mock::{MockClock, MockFs, MockHttp};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

/// A secret whose encoded forms all differ from it: a space, a quote and a non-ASCII letter.
const SECRET: &str = "pa \"\u{e9} ss-word";
/// It, as the URL parser writes it in a path and in a query.
const ENCODED: &str = "pa%20%22%C3%A9%20ss-word";

/// The target of every request a server received, in order.
type Received = Arc<Mutex<Vec<String>>>;

/// A server that answers each connection in turn with the next of `replies` (the last one again
/// after that), and records what it was asked.
async fn serve(replies: Vec<String>) -> (SocketAddr, Received) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let received: Received = Arc::default();
    let log = Arc::clone(&received);
    tokio::spawn(async move {
        let mut at = 0usize;
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 8192];
            let read = socket.read(&mut buf).await.unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..read]).into_owned();
            log.lock().expect("log").push(
                head.split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned(),
            );
            let reply = &replies[at.min(replies.len() - 1)];
            at += 1;
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (addr, received)
}

fn html(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: \
         close\r\n\r\n{body}",
        body.len()
    )
}

fn redirect(to: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

/// The transport to loopback, the SSRF floor off.
fn loopback() -> nika_http::ReqwestHttp {
    let mut config = nika_http::HttpConfig::new();
    config.ssrf = nika_http::SsrfMode::Disabled;
    nika_http::ReqwestHttp::with_config(config).expect("client builds")
}

/// One `nika:fetch` call as a run makes it, the run having resolved [`SECRET`].
async fn fetched<H: HttpGetDyn + HttpPostDyn>(http: &H, call: &Value) -> BuiltinOutcome {
    crate::net::fetch_with_clock(
        http,
        &MockFs::new(),
        &crate::permits::FsBoundary::unbounded(),
        call.as_object().expect("test args"),
        nika_cap::JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (
            None,
            &RequestSecrets::from_secrets([SECRET]),
            None,
            &MockClock::new(),
        ),
    )
    .await
}

/// Every address a crawl records shows the secret masked: the crawl's own, each page's, the ones
/// a page's links and images resolve to, and the one an error names. The crawl itself still asks
/// for the real addresses.
#[tokio::test]
async fn every_address_a_crawl_records_masks_a_secret() {
    let root = format!("http://acme.test/{ENCODED}/?k={ENCODED}");
    let page = format!(
        "<title>Home</title><a href=\"b\">b</a><a href=\"/c?k=pa+%22%c3%a9+ss-word\">c</a>\
         <a href=\"/gone/{ENCODED}\">gone</a><img src=\"i.png\">"
    );
    let http = MockHttp::new()
        .enqueue_ok(200, page.into_bytes())
        .enqueue_ok(200, b"<title>B</title>".to_vec())
        .enqueue_ok(404, Vec::new())
        .enqueue_err(nika_kernel::HttpError::Connection {
            reason: format!("no route to http://acme.test/gone/{ENCODED}"),
        });
    let out = fetched(
        &http,
        &json!({"url": root, "traverse": {"max_pages": 5, "respect_robots": false}}),
    )
    .await
    .expect("the crawl ends");
    assert_eq!(out["url"], "http://acme.test/***/?k=***");
    let pages = out["pages"].as_array().expect("pages");
    let urls: Vec<&str> = (pages.iter())
        .filter_map(|page| page["url"].as_str())
        .collect();
    assert_eq!(
        urls,
        [
            "http://acme.test/***/?k=***",
            "http://acme.test/***/b",
            "http://acme.test/c?k=***",
            "http://acme.test/gone/***",
        ]
    );
    assert_eq!(
        pages[0]["links"],
        json!([
            "http://acme.test/***/b",
            "http://acme.test/c?k=***",
            "http://acme.test/gone/***"
        ])
    );
    assert_eq!(pages[0]["images"], json!(["http://acme.test/***/i.png"]));
    assert_eq!(
        out["assets"]["images"],
        json!(["http://acme.test/***/i.png"])
    );
    let error = pages[3]["error"]
        .as_str()
        .expect("the failed page says why");
    assert!(
        error.ends_with("no route to http://acme.test/gone/***"),
        "{error}"
    );
    let shown = out.to_string().to_lowercase();
    for form in [
        &ENCODED.to_lowercase(),
        "pa+%22%c3%a9+ss-word",
        "%c3%a9",
        "ss-word",
    ] {
        assert!(!shown.contains(form), "{form} in {shown}");
    }
    // What is masked is what the output shows, never what the crawl asks for.
    let sent: Vec<String> = http.sent_requests().into_iter().map(|r| r.url).collect();
    assert_eq!(sent[1], format!("http://acme.test/{ENCODED}/b"));
}

/// The root of a crawl answers with a redirect that would carry the secret to another origin: the
/// hop is refused as a single fetch refuses it, and the other server receives nothing.
#[tokio::test]
async fn a_crawl_never_carries_a_secret_to_the_origin_its_root_redirects_to() {
    let (other, received) = serve(vec![html("<title>Other</title>")]).await;
    let (start, _) = serve(vec![redirect(&format!("http://{other}/in?k={ENCODED}"))]).await;
    let failure = fetched(
        &loopback(),
        &json!({"url": format!("http://{start}/rk?k={ENCODED}"),
                "traverse": {"max_pages": 1, "respect_robots": false}}),
    )
    .await
    .expect_err("the hop is refused");
    assert_eq!(failure.code, "NIKA-SEC-004");
    assert!(!failure.transient);
    assert!(
        failure
            .message
            .contains("would receive a secret in the URL"),
        "{}",
        failure.message
    );
    assert!(!format!("{failure:?}").contains("ss-word"), "{failure:?}");
    assert_eq!(*received.lock().expect("log"), Vec::<String>::new());
}

/// The same hop behind a crawled link: the page is recorded as refused, the crawl goes on, and
/// the other server receives nothing.
#[tokio::test]
async fn a_crawled_link_never_carries_a_secret_to_another_origin() {
    let (other, received) = serve(vec![html("<title>Other</title>")]).await;
    let (start, _) = serve(vec![
        html("<title>Home</title><a href=\"/away\">x</a><a href=\"/next\">y</a>"),
        redirect(&format!("http://{other}/in?k={ENCODED}")),
        html("<title>Next</title>"),
    ])
    .await;
    let out = fetched(
        &loopback(),
        &json!({"url": format!("http://{start}/"),
                "traverse": {"max_pages": 5, "respect_robots": false}}),
    )
    .await
    .expect("the crawl ends");
    let refused = out["pages"][1]["error"].as_str().unwrap_or_default();
    assert!(refused.contains("secret"), "the refusal is recorded: {out}");
    assert_eq!(out["pages"][2]["title"], "Next");
    assert!(!out.to_string().contains("ss-word"), "{out}");
    assert_eq!(*received.lock().expect("log"), Vec::<String>::new());
}

/// The robots.txt request is one of the crawl's requests: its redirect is held to the same rule,
/// and its refusal keeps its security code instead of reading as an unreachable robots.txt.
#[tokio::test]
async fn a_robots_probe_never_carries_a_secret_to_another_origin() {
    let (other, received) = serve(vec![html("User-agent: *\n")]).await;
    let (start, asked) = serve(vec![redirect(&format!("http://{other}/r?k={ENCODED}"))]).await;
    let failure = fetched(
        &loopback(),
        &json!({"url": format!("http://{start}/?k={ENCODED}"), "traverse": {"max_pages": 1}}),
    )
    .await
    .expect_err("the hop is refused");
    assert_eq!(failure.code, "NIKA-SEC-004");
    assert_eq!(failure.failure, None);
    assert!(!format!("{failure:?}").contains("ss-word"), "{failure:?}");
    assert_eq!(*received.lock().expect("log"), Vec::<String>::new());
    assert_eq!(
        *asked.lock().expect("log"),
        ["/robots.txt"],
        "no page was read"
    );
}
