// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a fetch records shows a secret of the run masked, in every form an address carries it:
//! the output's `url`, its hops, and the links `mode: metadata` and `mode: links` resolve. A
//! connection's echo scan reads the answers first, as received.

use std::net::SocketAddr;

use nika_kernel::io::http::RedirectHop;
use nika_kernel_mock::{MockClock, MockFs, MockHttp};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

/// The secret: ten bytes, so every form of it counts.
const SECRET: &str = "pa ss-word";

/// The final answer of a chain.
const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

/// A server that answers each connection in turn with the next of `replies`.
async fn serve(replies: Vec<String>) -> SocketAddr {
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
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    addr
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

/// One fetch of `call`, the run having resolved `secret`.
async fn fetched<H: HttpGetDyn + HttpPostDyn>(
    http: &H,
    secret: &str,
    call: &Value,
) -> BuiltinOutcome {
    super::fetch_with_clock(
        http,
        &MockFs::new(),
        &FsBoundary::unbounded(),
        call.as_object().expect("test args"),
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (
            None,
            &RequestSecrets::from_secrets([secret]),
            None,
            &MockClock::new(),
        ),
    )
    .await
}

/// A redirect to a path that holds the secret percent-encoded: the output's `url` and each hop
/// show it masked, never `pa%20ss-word`.
#[tokio::test]
async fn the_output_url_masks_a_secret_a_redirect_led_to() {
    let addr = serve(vec![redirect("/b/pa%20ss-word"), OK.to_owned()]).await;
    let out = fetched(
        &loopback(),
        SECRET,
        &json!({"url": format!("http://{addr}/a"), "mode": "raw",
                "response": {"accept": [200]}, "redirects": {}}),
    )
    .await
    .expect("the chain ends");
    assert_eq!(out["url"], format!("http://{addr}/b/***"));
    assert_eq!(out["hops"][0]["location"], "/b/***");
    assert_eq!(out["hops"][1]["url"], format!("http://{addr}/b/***"));
    assert!(!out.to_string().contains("pa%20ss"), "{out}");
}

/// Each form a server writes a secret back in is masked in the answers of a chain that ends and
/// of one past its limit: percent-encoded, in another case, with `+` for a space, encoded twice.
#[tokio::test]
async fn a_chain_masks_each_form_its_server_writes_a_secret_back_in() {
    for (secret, written) in [
        ("pa ss/42xy", "pa%20ss%2F42xy"),
        ("Tok-Upper-77", "tok-upper-77"),
        ("pa ss word", "pa+ss+word"),
        ("Pa ss-word", "Pa%2520ss-word"),
    ] {
        let next = format!("/b?seen={written}");
        let addr = serve(vec![redirect(&next), OK.to_owned()]).await;
        let call = json!({"url": format!("http://{addr}/a"), "mode": "raw", "redirects": {}});
        let out = fetched(&loopback(), secret, &call)
            .await
            .expect("the chain ends");
        assert_eq!(out["hops"][0]["location"], "/b?seen=***", "{secret}");
        assert_eq!(
            out["hops"][1]["url"],
            format!("http://{addr}/b?seen=***"),
            "{secret}"
        );
        let addr = serve(vec![redirect(&next), redirect("/c")]).await;
        let call = json!({"url": format!("http://{addr}/a"), "mode": "raw",
                          "redirects": {"max": 1}});
        let failure = fetched(&loopback(), secret, &call)
            .await
            .expect_err("past the limit");
        let shown = format!("{failure:?}");
        assert!(
            !shown.contains(written) && shown.contains("seen=***"),
            "{secret}: {shown}"
        );
    }
}

/// A secret written back JSON-escaped in a header is masked in the headers the output shows: the
/// run gives a call each secret raw and JSON-escaped.
#[tokio::test]
async fn a_header_masks_a_secret_written_back_json_escaped() {
    let addr = serve(vec![
        "HTTP/1.1 200 OK\r\nX-Echo: {\"k\":\"ab\\\"cd-efgh\"}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            .to_owned(),
    ])
    .await;
    let out = fetched(
        &loopback(),
        "ab\"cd-efgh",
        &json!({"url": format!("http://{addr}/a"), "mode": "raw",
                "response": {"accept": [200], "headers": true}}),
    )
    .await
    .expect("an answer");
    let echo = (out["headers"].as_array().expect("the headers").iter())
        .find(|header| header["name"] == "x-echo")
        .map(|header| header["value"].clone());
    assert_eq!(echo, Some(json!("{\"k\":\"***\"}")));
}

/// The answer's own address and its `Link` header hold the secret: the hreflang alternates of
/// `mode: metadata` and the links of `mode: links` are read from the masked header and resolved
/// against the masked address, so a relative target resolves to a masked one.
#[tokio::test]
async fn the_links_a_mode_resolves_mask_the_secret() {
    use nika_kernel::io::http::HttpResponse;
    let answer = |body: &'static [u8]| {
        let link = "</fr/pa%20ss-word>; rel=alternate; hreflang=fr, \
                    <https://y.test/PA%20SS-WORD/de>; rel=alternate; hreflang=de, \
                    <next>; rel=alternate; hreflang=it";
        HttpResponse::new(
            200,
            std::collections::BTreeMap::from([("link".to_owned(), link.to_owned())]),
            bytes::Bytes::from_static(body),
            "https://x.test/01/pa%20ss-word/page",
        )
    };
    let meta =
        MockHttp::new().enqueue_response(answer(b"<html><head><title>T</title></head></html>"));
    let out = fetched(
        &meta,
        SECRET,
        &json!({"url": "https://x.test/01/a", "mode": "metadata"}),
    )
    .await
    .expect("the page answers");
    assert_eq!(
        out["alternates"],
        json!([
            {"hreflang": "fr", "lang": "fr", "href": "https://x.test/fr/***"},
            {"hreflang": "de", "lang": "de", "href": "https://y.test/***/de"},
            {"hreflang": "it", "lang": "it", "href": "https://x.test/01/***/next"},
        ])
    );
    let links = MockHttp::new().enqueue_response(answer(
        b"<html><body><a href=\"next\">next</a></body></html>",
    ));
    let out = fetched(
        &links,
        SECRET,
        &json!({"url": "https://x.test/01/a", "mode": "links"}),
    )
    .await
    .expect("the page answers");
    let text = out.to_string();
    assert!(text.contains("https://x.test/01/***/next"), "{text}");
    assert!(!text.to_ascii_lowercase().contains("pa%20ss"), "{text}");
}

/// A transport that records no answer (a test double, a replayed capture) gives the final answer
/// alone: its URL is masked too.
#[tokio::test]
async fn the_answer_a_transport_did_not_record_is_masked() {
    use nika_kernel::io::http::HttpResponse;
    let http = MockHttp::new().enqueue_response(HttpResponse::new(
        200,
        std::collections::BTreeMap::new(),
        bytes::Bytes::from_static(b"ok"),
        "https://x.test/01/pa%20ss-word/page",
    ));
    let out = fetched(
        &http,
        SECRET,
        &json!({"url": "https://x.test/01/a", "mode": "raw", "redirects": {}}),
    )
    .await
    .expect("an answer");
    assert_eq!(out["hops"][0]["url"], "https://x.test/01/***/page");
}

/// A `Location` never shows the userinfo of the URL it names, however a server spells it (read as
/// a browser reads it, against the answer's URL); one that names none stays as written.
#[test]
fn a_location_shows_no_userinfo_however_it_is_spelled() {
    for (written, shown) in [
        (
            "https://u5er:pa55@next.test/x?y=1#z",
            "https://next.test/x?y=1#z",
        ),
        ("https:\\\\u5er:pa55@next.test/x", "https://next.test/x"),
        ("\\\\u5er:pa55@next.test/x", "https://next.test/x"),
        ("https:///u5er:pa55@next.test/x", "https://next.test/x"),
        ("//u5er@next.test/x", "https://next.test/x"),
        (
            "/next?to=https://u:p@x.test/",
            "/next?to=https://u:p@x.test/",
        ),
        ("http://next.test/a@b", "http://next.test/a@b"),
        // The answer's own scheme without two slashes begins a path, as a browser reads it.
        ("https:u5er:pa55@next.test/x", "https:u5er:pa55@next.test/x"),
        (
            "https:/u5er:pa55@next.test/x",
            "https:/u5er:pa55@next.test/x",
        ),
        ("https:/\\u5er:pa55@next.test/x", "https://next.test/x"),
        // The parser refuses these: the userinfo is cut as text.
        (
            "https://u5er:pa55@next.test:99999/x",
            "https://next.test:99999/x",
        ),
        ("file://u5er:pa55@next.test/x", "file://next.test/x"),
        ("https://u5er:pa55@[::1/x", "https://[::1/x"),
        (
            "https:\\\\u5er:pa55@next.test:99999/x",
            "https:\\\\next.test:99999/x",
        ),
        ("http:u5er:pa55@next.test:99999/x", "http:next.test:99999/x"),
        ("\\/u5er:pa55@next.test:99999/x", "\\/next.test:99999/x"),
        (
            "wss://u5er:pa55@next.test:99999/x",
            "wss://next.test:99999/x",
        ),
        (
            "foo://u5er:pa55@next.test:99999/x",
            "foo://next.test:99999/x",
        ),
    ] {
        let hop =
            RedirectHop::new("https://service.test/a", 302).with_location(Some(written.to_owned()));
        let hop = super::response::shown(hop, &RequestSecrets::default());
        assert_eq!(hop.location.as_deref(), Some(shown), "{written}");
    }
    // A relative `Location` names no userinfo, even when the answer's own URL had some.
    let hop = RedirectHop::new("https://u5er:pa55@service.test/a", 302)
        .with_location(Some("/r2?x=1".to_owned()));
    let hop = super::response::shown(hop, &RequestSecrets::default());
    assert_eq!(hop.location.as_deref(), Some("/r2?x=1"));
}

/// The credential of a connection, which the run also resolved as a secret.
const TOKEN: &str = "conn-token-0123456789";

/// A connection fetch of `/me` under `http://{addr}/v1`, with `redirects:` and `extra`, refusing
/// an echo when `fails`, the run holding the credential as a secret.
async fn connection_fetch(
    addr: SocketAddr,
    fails: bool,
    extra: &Value,
) -> (BuiltinOutcome, Option<String>) {
    use nika_kernel::http::{CallConnection, RequestCredential};
    let mut config = nika_http::HttpConfig::new();
    config.ssrf = nika_http::SsrfMode::Disabled;
    config.net = nika_http::NetBoundary::Declared(vec!["*".to_owned()]);
    let http = nika_http::ReqwestHttp::with_config(config).expect("client builds");
    let connection = CallConnection::new(
        format!("http://{addr}/v1"),
        (
            RequestCredential::new(
                format!("http://{addr}"),
                "X-Api-Token",
                nika_kernel::Secret::new(TOKEN),
            ),
            nika_kernel::Secret::new(TOKEN),
        ),
        std::collections::BTreeMap::new(),
        fails,
    );
    let mut args = json!({"connection": "api", "path": "/me", "mode": "raw", "redirects": {}});
    if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
        args.extend(extra.clone());
    }
    super::fetch_with_echo(
        &http,
        &MockFs::new(),
        &FsBoundary::default(),
        args.as_object().expect("test args"),
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (
            None,
            &RequestSecrets::from_secrets([TOKEN]),
            Some(&connection),
            &MockClock::new(),
        ),
    )
    .await
}

/// A connection's credential a server echoes in an intermediate redirect, in its `Location` or in
/// a header the output shows, is found by the echo scan before the run masks it: `on_echo: fail`
/// refuses the call (`NIKA-SEC-019`), and the default masks it and warns.
#[tokio::test]
async fn a_credential_a_redirect_echoes_is_found_before_the_run_masks_it() {
    let headers = json!({"response": {"accept": [200], "headers": true}});
    for (case, first, extra) in [
        (
            "location",
            redirect(&format!("/v1/next?t={TOKEN}")),
            json!({}),
        ),
        (
            "header",
            format!(
                "HTTP/1.1 302 Found\r\nLocation: /v1/next\r\nX-Debug: seen {TOKEN}\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            headers,
        ),
    ] {
        let addr = serve(vec![first.clone(), OK.to_owned()]).await;
        let (refused, _) = connection_fetch(addr, true, &extra).await;
        let refused = refused.expect_err(case);
        assert_eq!(refused.code, "NIKA-SEC-019", "{case}: {}", refused.message);
        let addr = serve(vec![first, OK.to_owned()]).await;
        let (kept, warning) = connection_fetch(addr, false, &extra).await;
        let kept = kept.expect(case);
        assert!(warning.is_some(), "{case}: the echo is said");
        assert!(!kept.to_string().contains(TOKEN), "{case}: {kept}");
    }
}

/// A link the parser rebuilds a secret in, from a header that held none of its forms, is masked
/// again: a tab the parser drops (in a target and in an `anchor`), a `\` it reads as `/`, a host
/// it lowercases, a `title*` it decodes. Each case alone, in the `links` of `response.headers: true`, and the first in the
/// alternates of `mode: metadata` too.
#[tokio::test]
async fn a_link_the_parser_rebuilds_a_secret_in_is_masked_again() {
    use nika_kernel::io::http::HttpResponse;
    let answer = |link: &str| {
        HttpResponse::new(
            200,
            std::collections::BTreeMap::from([("link".to_owned(), link.to_owned())]),
            bytes::Bytes::from_static(b"<html><head><title>T</title></head></html>"),
            "https://x.test/01/page",
        )
        .with_hops(vec![
            RedirectHop::new("https://x.test/01/page", 200)
                .with_headers([("link".to_owned(), link.to_owned())]),
        ])
    };
    for (case, secret, link, member, shown) in [
        (
            "tab",
            "secret-path-77",
            "</secret-pa\tth-77>; rel=alternate; hreflang=fr",
            "href",
            "https://x.test/***",
        ),
        (
            "backslash",
            "pa/ss-word",
            "</pa\\ss-word>; rel=alternate; hreflang=fr",
            "href",
            "https://x.test/***",
        ),
        (
            "host",
            "tok77",
            "<https://TOK77.test/x>; rel=alternate; hreflang=fr",
            "href",
            "https://***.test/x",
        ),
        (
            "title*",
            "tok77",
            "</x>; rel=alternate; hreflang=fr; title*=UTF-8''tok%377",
            "title",
            "***",
        ),
        (
            "anchor",
            "secret-path-77",
            "</x>; rel=alternate; hreflang=fr; anchor=\"/secret-pa\tth-77\"",
            "anchor",
            "https://x.test/***",
        ),
    ] {
        let http = MockHttp::new().enqueue_response(answer(link));
        let call = json!({"url": "https://x.test/01/page", "mode": "raw",
                          "response": {"accept": [200], "headers": true}});
        let out = fetched(&http, secret, &call).await.expect(case);
        assert_eq!(out["links"][0][member], shown, "{case}: {out}");
        if case == "tab" {
            let http = MockHttp::new().enqueue_response(answer(link));
            let call = json!({"url": "https://x.test/01/page", "mode": "metadata"});
            let out = fetched(&http, secret, &call).await.expect(case);
            assert_eq!(out["alternates"][0]["href"], shown, "{case}: {out}");
        }
    }
}

/// A credential a server echoes in an intermediate `Location`, on a chain that then fails past its
/// limit, is found by the echo scan in the failure before the run masks it: `on_echo: fail`
/// refuses the call (`NIKA-SEC-019`), and the default keeps the answers with it masked and warns.
#[tokio::test]
async fn a_credential_echoed_before_a_failure_is_found_before_the_run_masks_it() {
    for (case, rest, extra) in [(
        "past its limit",
        vec![redirect("/v1/c")],
        json!({"redirects": {"max": 1}}),
    )] {
        let chain = || [vec![redirect(&format!("/v1/next?t={TOKEN}"))], rest.clone()].concat();
        let addr = serve(chain()).await;
        let (refused, _) = connection_fetch(addr, true, &extra).await;
        let refused = refused.expect_err(case);
        assert_eq!(refused.code, "NIKA-SEC-019", "{case}: {}", refused.message);
        let addr = serve(chain()).await;
        let (failed, warning) = connection_fetch(addr, false, &extra).await;
        let failed = failed.expect_err(case);
        assert_eq!(
            failed.code, "NIKA-BUILTIN-FETCH-001",
            "{case}: {}",
            failed.message
        );
        assert!(warning.is_some(), "{case}: the echo is said");
        let shown = format!("{failed:?}");
        assert!(
            shown.contains("/v1/next?t="),
            "{case}: the answers are kept: {shown}"
        );
        assert!(!shown.contains(TOKEN), "{case}: {shown}");
    }
}
