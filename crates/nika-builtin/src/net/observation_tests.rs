// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use nika_kernel_mock::{MockClock, MockFs, MockHttp};
use serde_json::{Value, json};

async fn observe(http: &MockHttp, extra: Value) -> BuiltinOutcome {
    let mut args = serde_json::Map::from_iter([
        ("url".to_owned(), json!("https://service.test/probe")),
        ("mode".to_owned(), json!("raw")),
        ("response".to_owned(), json!({"accept": [200, 404]})),
    ]);
    args.extend(extra.as_object().expect("test args").clone());
    super::fetch(http, &MockFs::new(), &FsBoundary::unbounded(), &args).await
}

#[tokio::test]
async fn accepted_status_always_returns_observation_without_response_credentials() {
    for status in [200, 404, 503] {
        let http = MockHttp::new().enqueue_ok_with_headers(
            status,
            [
                ("set-cookie", "SESSION_SECRET"),
                ("www-authenticate", "AUTH_SECRET"),
            ],
            "business body",
        );
        let result = observe(&http, json!({"response": {"accept": [status]}}))
            .await
            .expect("accepted observation");
        assert_eq!(
            result,
            json!({"status_code": status, "url": null, "body": "business body"})
        );
        assert_eq!(http.sent_requests().len(), 1);
        assert!(!result.to_string().contains("SECRET"));
    }
}

#[tokio::test]
async fn exact_set_has_no_implicit_two_hundred_or_status_coercion() {
    for status in [200, 500] {
        let http = MockHttp::new().enqueue_ok(status, "response");
        let fail = observe(&http, json!({"response": {"accept": [404]}}))
            .await
            .expect_err("unlisted status");
        assert_eq!(fail.code, "NIKA-BUILTIN-FETCH-001");
        assert_eq!(fail.transient, status == 500);
        assert_eq!(
            fail.details,
            Some(json!({"status_code": status, "accepted": [404]}))
        );
        assert_eq!(http.sent_requests().len(), 1);
    }
}

#[tokio::test]
async fn malformed_resolved_or_agent_policy_refuses_before_any_request() {
    for response in [
        Value::Null,
        json!(true),
        json!([]),
        json!({}),
        json!({"accept": []}),
        json!({"accept": [404, 404]}),
        json!({"accept": [404.0]}),
        json!({"accept": [true]}),
        json!({"accept": ["404"]}),
        json!({"accept": [199]}),
        json!({"accept": [600]}),
        json!({"accept": [404], "follow": false}),
        json!({"accept": 404}),
        json!({"accept": ["${{ inputs.code }}"]}),
        json!({"accept": (200..217).collect::<Vec<_>>()}),
    ] {
        let http = MockHttp::new();
        let fail = observe(&http, json!({"response": response}))
            .await
            .expect_err("shape");
        assert_eq!(fail.code, "NIKA-BUILTIN-FETCH-001");
        assert!(!fail.transient);
        assert!(http.sent_requests().is_empty());
    }
}

#[tokio::test]
async fn extraction_failure_keeps_known_status_without_fabricating_observation() {
    for (status, body) in [(404, "<html>missing</html>"), (204, "")] {
        let http = MockHttp::new().enqueue_ok(status, body);
        let fail = observe(
            &http,
            json!({"response": {"accept": [status]}, "mode": "jq", "jq": "."}),
        )
        .await
        .expect_err("invalid JSON body");
        assert!(!fail.transient);
        assert_eq!(
            fail.details,
            Some(json!({"status_code": status, "accepted": [status]}))
        );
    }
    let http = MockHttp::new().enqueue_ok(204, "");
    let result = observe(&http, json!({"response": {"accept": [204]}}))
        .await
        .expect("empty raw");
    assert_eq!(result["body"], "");
}

#[tokio::test]
async fn structured_body_and_final_route_are_preserved_without_url_credentials() {
    let http = MockHttp::new().enqueue_ok_final_url(
        200,
        "{\"ok\":true}",
        "https://user:pass@service.test/login?key=hidden#secret",
    );
    let result = observe(&http, json!({"mode": "jq", "jq": "."}))
        .await
        .expect("JSON observation");
    assert_eq!(
        result,
        json!({"status_code": 200, "url": "https://service.test/login", "body": {"ok": true}})
    );
    assert_eq!(http.sent_requests()[0].url, "https://service.test/probe");
}

#[tokio::test]
async fn keyless_effect_failures_keep_effect_safe_retry_law() {
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        let http = MockHttp::new().enqueue_ok(503, "may already have committed");
        let fail = observe(
            &http,
            json!({"method": method, "response": {"accept": [201, 409]}}),
        )
        .await
        .expect_err("unaccepted ambiguous status");
        assert!(!fail.transient, "{method}");
        assert_eq!(http.sent_requests().len(), 1);
        let http = MockHttp::new().enqueue_ok(409, "conflict");
        let result = observe(
            &http,
            json!({"method": method, "response": {"accept": [201, 409]}}),
        )
        .await
        .expect("named conflict is data");
        assert_eq!(result["status_code"], 409);
        assert_eq!(http.sent_requests().len(), 1);
    }
}

#[tokio::test]
async fn named_status_does_not_swallow_transport_or_security_failures() {
    for (error, code, transient) in [
        (
            HttpError::Timeout { duration_ms: 1 },
            "NIKA-BUILTIN-FETCH-001",
            true,
        ),
        (
            HttpError::Connection {
                reason: "connection refused".into(),
            },
            "NIKA-BUILTIN-FETCH-001",
            true,
        ),
        (
            HttpError::SsrfBlocked {
                url: "http://169.254.169.254/".into(),
            },
            "NIKA-SEC-005",
            false,
        ),
        (
            HttpError::HostNotAllowed {
                host: "outside.test".into(),
            },
            "NIKA-SEC-004",
            false,
        ),
        (
            HttpError::TooLarge {
                size: 67_108_865,
                max: 67_108_864,
            },
            "NIKA-BUILTIN-FETCH-001",
            false,
        ),
        (
            HttpError::Other {
                reason: "too many redirects".into(),
            },
            "NIKA-BUILTIN-FETCH-001",
            false,
        ),
    ] {
        let http = MockHttp::new().enqueue_err(error);
        let fail = observe(&http, json!({})).await.expect_err("not a response");
        assert_eq!(fail.code, code);
        assert_eq!(fail.transient, transient);
        assert!(fail.details.is_none(), "no status fabricated");
        assert_eq!(http.sent_requests().len(), 1);
    }
}

#[tokio::test]
async fn traverse_excludes_observation_and_headers_before_http() {
    for extra in [
        json!({"response": {"accept": [404]}}),
        json!({"headers": {"x-test": "v"}}),
        json!({"redirects": {"follow": false}}),
    ] {
        let http = MockHttp::new();
        let mut args = json!({"url": "https://service.test", "traverse": {"max_pages": 1}})
            .as_object()
            .expect("args")
            .clone();
        args.extend(extra.as_object().expect("extra").clone());
        let fail = super::fetch(&http, &MockFs::new(), &FsBoundary::unbounded(), &args)
            .await
            .expect_err("conflicting family");
        assert!(fail.message.contains("excludes"));
        assert!(http.sent_requests().is_empty());
    }
}

#[tokio::test]
async fn head_observation_preserves_empty_body_and_one_head_request() {
    let http = MockHttp::new().enqueue_ok(404, "");
    let result = observe(&http, json!({"method": "HEAD"}))
        .await
        .expect("HEAD observation");
    assert_eq!(result["body"], "");
    assert_eq!(result["status_code"], 404);
    let sent = http.sent_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, HttpMethod::Head);
}

/// #2331 · `response.headers: true` adds the final answer's headers as the transport recorded
/// them on its answer (in order, a repeat kept apart, a credential redacted), never the response's
/// sorted and joined header map; without the switch no header is shown.
#[tokio::test]
async fn response_headers_show_the_final_answers_headers_when_asked() {
    use nika_kernel::io::http::{HttpResponse, RedirectHop};
    let answer = || {
        HttpResponse::new(
            200,
            std::collections::BTreeMap::from([
                ("link".to_owned(), "</joined>; rel=\"x\"".to_owned()),
                ("set-cookie".to_owned(), "SESSION_SECRET".to_owned()),
            ]),
            bytes::Bytes::from_static(b"page"),
            "https://service.test/probe",
        )
        .with_hops(vec![
            RedirectHop::new("https://service.test/probe", 200).with_headers([
                ("Link".to_owned(), "</linkset>; rel=\"linkset\"".to_owned()),
                ("Set-Cookie".to_owned(), "SESSION_SECRET".to_owned()),
                ("link".to_owned(), "</next>; rel=next".to_owned()),
            ]),
        ])
    };
    let http = || MockHttp::new().enqueue_response(answer());
    let asked = observe(
        &http(),
        json!({"response": {"accept": [200], "headers": true}}),
    )
    .await
    .expect("an accepted answer");
    assert_eq!(
        asked["headers"],
        json!([
            {"name": "link", "value": "</linkset>; rel=\"linkset\""},
            {"name": "set-cookie", "value": "[redacted]"},
            {"name": "link", "value": "</next>; rel=next"},
        ])
    );
    let link = |href: &str, rel: &str| {
        json!({"href": href, "rel": [rel], "anchor": null, "type": null, "hreflang": null,
               "title": null, "params": {}})
    };
    assert_eq!(
        asked["links"],
        json!([
            link("https://service.test/linkset", "linkset"),
            link("https://service.test/next", "next"),
        ]),
        "both Link fields, parsed and resolved against the answer"
    );
    assert!(
        asked.get("hops").is_none(),
        "no chain without redirects: {asked}"
    );
    assert!(asked.get("headers_left_out").is_none(), "{asked}");
    assert!(!asked.to_string().contains("SESSION_SECRET"), "{asked}");
    let quiet = observe(&http(), json!({"response": {"accept": [200]}}))
        .await
        .expect("an accepted answer");
    assert!(
        quiet.get("headers").is_none() && quiet.get("links").is_none(),
        "{quiet}"
    );
}

/// #2331 · a transport that recorded no answer (a test double) shows no header: the response's
/// header map is sorted and joins a repeat, so it is never passed off as the answer's headers.
#[tokio::test]
async fn an_unrecorded_answer_shows_no_header() {
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("link", "</linkset>; rel=\"linkset\""), ("x-a", "1")],
        "page",
    );
    let result = observe(
        &http,
        json!({"response": {"accept": [200], "headers": true}}),
    )
    .await
    .expect("an accepted answer");
    assert_eq!(
        (&result["headers"], &result["links"]),
        (&json!([]), &json!([]))
    );
}

/// #2331 · a `Link` on an intermediate hop resolves against that hop's own URL, not the final one.
#[tokio::test]
async fn a_hop_link_resolves_against_its_own_url() {
    use nika_kernel::io::http::{HttpResponse, RedirectHop};
    let link = |at: &str| ("link".to_owned(), format!("<{at}>; rel=next"));
    let response = HttpResponse::new(
        200,
        std::collections::BTreeMap::new(),
        bytes::Bytes::from_static(b"end"),
        "https://service.test/final",
    )
    .with_hops(vec![
        RedirectHop::new("https://user:pw@service.test/one/r1?k=hidden", 302)
            .with_location(Some("/two/r2".to_owned()))
            .with_headers([link("p")]),
        RedirectHop::new("https://service.test/two/r2", 302)
            .with_location(Some("/final".to_owned()))
            .with_headers([link("../q")]),
        RedirectHop::new("https://service.test/final", 200),
    ]);
    let result = observe(
        &MockHttp::new().enqueue_response(response),
        json!({"redirects": {}, "response": {"accept": [200], "headers": true}}),
    )
    .await
    .expect("the chain lands");
    let hrefs: Vec<Value> = result["hops"]
        .as_array()
        .expect("hops")
        .iter()
        .map(|hop| hop["links"].clone())
        .collect();
    assert_eq!(
        hrefs,
        [
            json!([{"href": "https://service.test/one/p", "rel": ["next"], "anchor": null,
                    "type": null, "hreflang": null, "title": null, "params": {}}]),
            json!([{"href": "https://service.test/q", "rel": ["next"], "anchor": null,
                    "type": null, "hreflang": null, "title": null, "params": {}}]),
            json!([]),
        ]
    );
    assert_eq!(
        result["links"],
        json!([]),
        "the final answer announced none"
    );
}

/// A connection call to `https://api.test/v1/me` that refuses an echo (`on_echo: fail`), with
/// `extra` arguments, answered by `http`.
async fn echo_refusing_call(http: &MockHttp, extra: Value) -> BuiltinOutcome {
    use nika_kernel::http::{CallConnection, RequestCredential};
    let connection = CallConnection::new(
        "https://api.test/v1".to_owned(),
        (
            RequestCredential::new(
                "https://api.test",
                "X-Api-Token",
                nika_kernel::Secret::new(ECHOED),
            ),
            nika_kernel::Secret::new(ECHOED),
        ),
        std::collections::BTreeMap::new(),
        true,
    );
    let mut args = serde_json::Map::from_iter([
        ("connection".to_owned(), json!("api")),
        ("path".to_owned(), json!("/me")),
        ("mode".to_owned(), json!("raw")),
    ]);
    args.extend(extra.as_object().expect("test args").clone());
    super::fetch_with_echo(
        http,
        &MockFs::new(),
        &FsBoundary::default(),
        &args,
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (
            None,
            &RequestSecrets::default(),
            Some(&connection),
            &MockClock::new(),
        ),
    )
    .await
    .0
}

/// The credential a server sends back in a redirect's header.
const ECHOED: &str = "conn-token-0123456789";

/// The answers of a chain whose redirect echoes the credential in a header and nowhere else.
fn echoing_hops() -> Vec<nika_kernel::io::http::RedirectHop> {
    use nika_kernel::io::http::RedirectHop;
    vec![
        RedirectHop::new("https://api.test/v1/me", 302)
            .with_location(Some("/v1/next".to_owned()))
            .with_headers([("x-debug".to_owned(), format!("seen {ECHOED}"))]),
        RedirectHop::new("https://api.test/v1/next", 200),
    ]
}

/// #2331 · without `headers: true` a hop's headers change nothing: a credential a redirect echoed
/// in a header the output never shows trips no `on_echo: fail`, on a chain that lands or one the
/// transport stopped; with `headers: true` the same header is shown, so the scan refuses it.
#[tokio::test]
async fn an_unshown_hop_header_trips_no_echo_refusal() {
    use nika_kernel::io::http::HttpResponse;
    let landed = || {
        let response = HttpResponse::new(
            200,
            std::collections::BTreeMap::new(),
            bytes::Bytes::from_static(b"fine"),
            "https://api.test/v1/next",
        )
        .with_hops(echoing_hops());
        MockHttp::new().enqueue_response(response)
    };
    let shown = echo_refusing_call(&landed(), json!({"redirects": {}}))
        .await
        .expect("no header of the chain is shown, so none is scanned");
    assert_eq!(shown["body"], "fine");
    assert_eq!(shown["hops"][0]["status_code"], 302);
    assert!(shown["hops"][0].get("headers").is_none(), "{shown}");

    let asked = echo_refusing_call(
        &landed(),
        json!({"redirects": {}, "response": {"accept": [200], "headers": true}}),
    )
    .await
    .expect_err("the shown header carries the credential");
    assert_eq!(asked.code, "NIKA-SEC-019", "{asked:?}");

    let stopped = MockHttp::new().enqueue_err(HttpError::TooManyRedirects {
        max: 1,
        hops: echoing_hops(),
    });
    let mut failure = echo_refusing_call(&stopped, json!({"redirects": {"max": 1}}))
        .await
        .expect_err("the chain ran past its limit");
    assert_eq!(failure.code, "NIKA-BUILTIN-FETCH-001", "{failure:?}");
    let kept: Vec<usize> = failure
        .redirect
        .as_mut()
        .map(|stopped| {
            stopped
                .hops_mut()
                .iter()
                .map(|hop| hop.headers.len())
                .collect()
        })
        .expect("the stopped chain rides the failure");
    assert_eq!(kept, [0, 0], "a stopped hop keeps no header");
}

/// #2331 · with `redirects:` too, every hop carries its own headers, the final answer's last.
#[tokio::test]
async fn response_headers_ride_every_hop_of_a_chain() {
    use nika_kernel::io::http::RedirectHop;
    let mut response = chain();
    response.hops = response
        .hops
        .into_iter()
        .enumerate()
        .map(|(n, hop): (usize, RedirectHop)| {
            hop.with_headers([("x-hop".to_owned(), format!("h{n}"))])
        })
        .collect();
    let http = MockHttp::new().enqueue_response(response);
    let result = observe(
        &http,
        json!({"redirects": {}, "response": {"accept": [200], "headers": true}}),
    )
    .await
    .expect("the chain lands");
    let hop_headers: Vec<Value> = result["hops"]
        .as_array()
        .expect("hops")
        .iter()
        .map(|hop| hop["headers"].clone())
        .collect();
    assert_eq!(
        hop_headers,
        [
            json!([{"name": "x-hop", "value": "h0"}]),
            json!([{"name": "x-hop", "value": "h1"}]),
            json!([{"name": "x-hop", "value": "h2"}]),
        ]
    );
    assert_eq!(result["headers"], json!([{"name": "x-hop", "value": "h2"}]));
}

/// A chain as a transport reports it: every answer, the final one last.
fn chain() -> nika_kernel::io::http::HttpResponse {
    use nika_kernel::io::http::{HttpResponse, RedirectHop};
    use std::time::Duration;
    HttpResponse::new(
        200,
        std::collections::BTreeMap::from([("content-type".to_owned(), "text/plain".to_owned())]),
        bytes::Bytes::from_static(b"page /final"),
        "https://service.test/final?gtin=1",
    )
    .with_hops(vec![
        RedirectHop::new("https://user:pw@service.test/r1", 302)
            .with_location(Some("/r2?gtin=1".to_owned()))
            .with_elapsed(Duration::from_millis(3)),
        RedirectHop::new("https://service.test/r2?gtin=1", 301)
            .with_location(Some("https://service.test/final?gtin=1".to_owned()))
            .with_elapsed(Duration::from_millis(2)),
        RedirectHop::new("https://service.test/final?gtin=1", 200)
            .with_content_type(Some("text/plain".to_owned()))
            .with_elapsed(Duration::from_millis(5)),
    ])
}

#[tokio::test]
async fn redirects_reports_every_hop_with_its_query_and_location() {
    let http = MockHttp::new().enqueue_response(chain());
    let result = observe(&http, json!({"redirects": {}}))
        .await
        .expect("the chain lands");
    assert_eq!(
        result,
        json!({
            "status_code": 200,
            "url": "https://service.test/final",
            "body": "page /final",
            "hops": [
                {"url": "https://service.test/r1", "status_code": 302,
                 "location": "/r2?gtin=1", "content_type": null, "elapsed_ms": 3},
                {"url": "https://service.test/r2?gtin=1", "status_code": 301,
                 "location": "https://service.test/final?gtin=1", "content_type": null,
                 "elapsed_ms": 2},
                {"url": "https://service.test/final?gtin=1", "status_code": 200,
                 "location": null, "content_type": "text/plain", "elapsed_ms": 5},
            ],
        })
    );
    let sent = http.sent_requests();
    assert!(sent[0].follow_redirects);
    assert_eq!(
        sent[0].max_redirects, None,
        "the engine's limit when max is absent"
    );
}

#[tokio::test]
async fn redirects_alone_opts_into_the_observation_with_the_default_two_hundred() {
    let mut args = serde_json::Map::from_iter([
        ("url".to_owned(), json!("https://service.test/probe")),
        ("mode".to_owned(), json!("raw")),
        ("redirects".to_owned(), json!({"max": 2})),
    ]);
    let http = MockHttp::new().enqueue_ok(200, "fine");
    let result = super::fetch(&http, &MockFs::new(), &FsBoundary::unbounded(), &args)
        .await
        .expect("a 2xx");
    // A transport that records no hop gives the final answer alone, untimed.
    assert_eq!(
        result["hops"],
        json!([{"url": "https://service.test/probe", "status_code": 200, "location": null,
                "content_type": null, "elapsed_ms": null}])
    );
    assert_eq!(http.sent_requests()[0].max_redirects, Some(2));
    args.insert("redirects".to_owned(), json!({"follow": false}));
    let http = MockHttp::new().enqueue_ok_with_headers(302, [("location", "/next")], "");
    let fail = super::fetch(&http, &MockFs::new(), &FsBoundary::unbounded(), &args)
        .await
        .expect_err("a 302 not listed in response.accept");
    assert!(!http.sent_requests()[0].follow_redirects);
    assert!(
        fail.message.contains("`response.accept` lists its status"),
        "{}",
        fail.message
    );
}

#[tokio::test]
async fn follow_false_returns_the_redirect_as_data_when_listed() {
    let http = MockHttp::new().enqueue_ok_with_headers(307, [("location", "/next?a=1")], "");
    let result = observe(
        &http,
        json!({"response": {"accept": [200, 307]}, "redirects": {"follow": false}}),
    )
    .await
    .expect("the 307 itself");
    assert_eq!(result["status_code"], 307);
    assert_eq!(result["hops"][0]["location"], "/next?a=1");
    assert!(!http.sent_requests()[0].follow_redirects);
}

#[tokio::test]
async fn a_loop_and_a_long_chain_fail_apart_with_their_hops_when_asked() {
    use nika_kernel::io::http::{HttpError, RedirectHop};
    use nika_kernel::runtime::tool_executor::StoppedRedirect;
    fn hops() -> Vec<RedirectHop> {
        vec![
            RedirectHop::new("https://service.test/a", 302).with_location(Some("/b".to_owned())),
            RedirectHop::new("https://service.test/b", 302).with_location(Some("/a".to_owned())),
        ]
    }
    fn error(looped: bool) -> HttpError {
        if looped {
            HttpError::RedirectLoop {
                first: 0,
                hops: hops(),
            }
        } else {
            HttpError::TooManyRedirects {
                max: 1,
                hops: hops(),
            }
        }
    }
    for (looped, stopped, words) in [
        (
            true,
            StoppedRedirect::Loop {
                first: 0,
                hops: hops(),
            },
            "redirect loop: hop 2 went back to the URL of hop 1",
        ),
        (
            false,
            StoppedRedirect::Limit {
                max: 1,
                hops: hops(),
            },
            "too many redirects (max 1)",
        ),
    ] {
        let http = MockHttp::new().enqueue_err(error(looped));
        let fail = observe(&http, json!({"redirects": {"max": 1}}))
            .await
            .expect_err("the chain stopped");
        assert_eq!(fail.code, "NIKA-BUILTIN-FETCH-001");
        assert!(!fail.transient, "the same chain stops again");
        assert!(fail.message.contains(words), "{}", fail.message);
        assert_eq!(fail.redirect, Some(stopped));
        assert!(fail.details.is_none(), "no status fabricated");
        // Without `redirects:` the failure keeps its words and no hop.
        let http = MockHttp::new().enqueue_err(error(looped));
        let fail = observe(&http, json!({}))
            .await
            .expect_err("the chain stopped");
        assert!(fail.message.contains(words), "{}", fail.message);
        assert_eq!(fail.redirect, None);
    }
}

#[tokio::test]
async fn a_malformed_redirects_policy_refuses_before_any_request() {
    for redirects in [
        Value::Null,
        json!(true),
        json!({"follow": "no"}),
        json!({"max": 21}),
        json!({"max": -1}),
        json!({"follow": false, "max": 2}),
        json!({"hops": true}),
        json!({"max": "${{ inputs.max }}"}),
    ] {
        let http = MockHttp::new();
        let fail = observe(&http, json!({"redirects": redirects}))
            .await
            .expect_err("shape");
        assert_eq!(fail.code, "NIKA-BUILTIN-FETCH-001");
        assert!(http.sent_requests().is_empty(), "{redirects}");
    }
}
