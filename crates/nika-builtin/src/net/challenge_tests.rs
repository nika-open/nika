// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A bot challenge is not the page (stdlib §`nika:fetch` · « Why a request failed », `challenge`,
//! #2459): one test per rule, each drawn from the spec's fixtures `fetch-response` 039 to 043 and
//! replayed over the mock transport. What crosses to the task is read where the workflow reads
//! it: the error's `details` as the record shows them.

use std::collections::BTreeMap;

use nika_kernel::io::http::{HttpResponse, RedirectHop};
use nika_kernel_mock::MockHttp;
use serde_json::{Value, json};

use super::*;

/// One fetch of `value` over `http`, on a clock that does not move.
async fn fetched(http: &MockHttp, value: &Value) -> BuiltinOutcome {
    super::fetch_with_clock(
        http,
        &nika_kernel_mock::MockFs::new(),
        &FsBoundary::unbounded(),
        value.as_object().expect("test args"),
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (
            None,
            &RequestSecrets::default(),
            None,
            &nika_kernel_mock::MockClock::new(),
        ),
    )
    .await
}

/// The failure as the task's record shows it: its `details` (the class among them) and whether
/// it is transient.
fn crossed(failure: BuiltinFailure) -> (Value, bool) {
    let meta = crate::render("call-1", Err(failure))
        .error_meta
        .expect("a coded failure");
    let details = meta
        .details
        .map_or(Value::Null, |details| details.to_value());
    (details, meta.transient)
}

/// One answer from the fixtures' URL, its header names lowercase as every transport reports them.
fn answer(status: u16, headers: &[(&str, &str)], body: &str) -> MockHttp {
    let headers = (headers.iter())
        .map(|(name, value)| (name.to_ascii_lowercase(), (*value).to_owned()))
        .collect();
    MockHttp::new().enqueue_response(HttpResponse::new(
        status,
        headers,
        bytes::Bytes::from(body.to_owned()),
        "https://example.test/probe",
    ))
}

/// 039 · Without `response:`, an answer the default 2xx accepts whose header names a bot
/// challenge is not the page: it fails as `challenge`, names the header and the member that
/// matched, and is not transient, in every mode. It is judged at the answer's head, so a body
/// its mode could not read is still `challenge`, never `extract`.
#[tokio::test]
async fn an_accepted_answer_that_names_a_challenge_is_not_the_page() {
    for mode in ["raw", "text", "markdown"] {
        let failure = fetched(
            &answer(202, &[("x-amzn-waf-action", "challenge")], ""),
            &json!({"url": "https://example.test/probe", "method": "GET", "mode": mode}),
        )
        .await
        .expect_err("a challenge is not the page");
        assert_eq!(
            crossed(failure),
            (
                json!({"status_code": 202, "failure": "challenge",
                       "challenge": {"header": "x-amzn-waf-action", "value": "challenge"}}),
                false
            ),
            "mode {mode}"
        );
    }
    let failure = fetched(
        &answer(
            200,
            &[("cf-mitigated", "Challenge")],
            "<html>just a moment</html>",
        ),
        &json!({"url": "https://example.test/probe", "mode": "jq", "jq": ".items"}),
    )
    .await
    .expect_err("a challenge is not the page");
    assert_eq!(
        crossed(failure),
        (
            json!({"status_code": 200, "failure": "challenge",
                   "challenge": {"header": "cf-mitigated", "value": "challenge"}}),
            false
        ),
        "judged at the head: never `extract`"
    );
}

/// 040 · The status alone never names a challenge: a `202` with an empty body and no header
/// that names one is an answer (an operation still running), and so is a challenge header whose
/// members name none.
#[tokio::test]
async fn an_empty_202_without_a_challenge_is_the_page() {
    for headers in [
        &[("x-private", "must-not-be-exported")][..],
        &[("x-amzn-waf-action", "allow")][..],
        &[("cf-mitigated", "allow, managed")][..],
    ] {
        let page = fetched(
            &answer(202, headers, ""),
            &json!({"url": "https://example.test/probe", "method": "GET", "mode": "raw"}),
        )
        .await;
        assert_eq!(page.ok(), Some(json!("")), "{headers:?}");
    }
}

/// 043 · A declared `response:` reads a challenge as data, as any accepted status: that is how a
/// workflow reads one itself.
#[tokio::test]
async fn a_declared_response_reads_a_challenge_as_data() {
    let read = fetched(
        &answer(202, &[("x-amzn-waf-action", "challenge")], ""),
        &json!({"url": "https://example.test/probe", "method": "GET", "mode": "raw",
                "response": {"accept": [202]}}),
    )
    .await;
    assert_eq!(
        read.ok(),
        Some(json!({"status_code": 202, "url": "https://example.test/probe", "body": ""}))
    );
}

/// A refused answer: its status, its headers, and the challenge they name.
type Refused<'a> = (u16, &'a [(&'a str, &'a str)], Value);

/// 041 · 042 · A refused status whose answer names a bot challenge stays `status` and carries the
/// challenge, and it is not transient whatever the status table says of its status (the same
/// request meets the same challenge). The member is read from a comma-separated value without
/// regard to case and shown in lowercase; when several match, the first header of the list, then
/// the first member of its value. A 503 that names none keeps its retry class.
#[tokio::test]
async fn a_refused_status_names_its_challenge_and_is_not_transient() {
    let cases: [Refused<'_>; 5] = [
        (
            403,
            &[("cf-mitigated", "challenge")],
            json!({"header": "cf-mitigated", "value": "challenge"}),
        ),
        (
            503,
            &[("x-amzn-waf-action", "allow, Captcha")],
            json!({"header": "x-amzn-waf-action", "value": "captcha"}),
        ),
        (
            405,
            &[("x-amzn-waf-action", " CAPTCHA ,challenge")],
            json!({"header": "x-amzn-waf-action", "value": "captcha"}),
        ),
        (
            403,
            &[
                ("cf-mitigated", "challenge"),
                ("x-amzn-waf-action", "challenge"),
            ],
            json!({"header": "x-amzn-waf-action", "value": "challenge"}),
        ),
        (
            503,
            &[("cf-mitigated", "managed, challenge")],
            json!({"header": "cf-mitigated", "value": "challenge"}),
        ),
    ];
    for (status, headers, challenge) in cases {
        let failure = fetched(
            &answer(status, headers, "<html></html>"),
            &json!({"url": "https://example.test/probe", "method": "GET", "mode": "raw"}),
        )
        .await
        .expect_err("a refused status");
        assert_eq!(
            crossed(failure),
            (
                json!({"status_code": status, "failure": "status", "challenge": challenge}),
                false
            ),
            "{status} {headers:?}"
        );
    }
    let busy = fetched(
        &answer(503, &[("retry-after", "1")], ""),
        &json!({"url": "https://example.test/probe", "method": "GET", "mode": "raw"}),
    )
    .await
    .expect_err("a refused status");
    assert_eq!(
        crossed(busy),
        (json!({"status_code": 503, "failure": "status"}), true),
        "a 503 that names no challenge keeps the status table"
    );
    let listed = fetched(
        &answer(403, &[("cf-mitigated", "challenge")], ""),
        &json!({"url": "https://example.test/probe", "mode": "raw",
                "response": {"accept": [200]}}),
    )
    .await
    .expect_err("403 is not listed");
    assert_eq!(
        crossed(listed),
        (
            json!({"status_code": 403, "accepted": [200], "failure": "status",
                   "challenge": {"header": "cf-mitigated", "value": "challenge"}}),
            false
        ),
        "a declared response that does not accept the status names the challenge too"
    );
}

/// A redirect chain that ends in a challenge, as the transport reports it: every answer, the
/// challenge last, the final answer's headers on the response itself.
fn chain(last_status: u16) -> MockHttp {
    let headers = BTreeMap::from([("x-amzn-waf-action".to_owned(), "challenge".to_owned())]);
    let hops = vec![
        RedirectHop::new("https://example.test/probe", 302)
            .with_location(Some("https://final.example.test/page".to_owned())),
        RedirectHop::new("https://final.example.test/page", last_status)
            .with_headers(headers.clone()),
    ];
    MockHttp::new().enqueue_response(
        HttpResponse::new(
            last_status,
            headers,
            bytes::Bytes::new(),
            "https://final.example.test/page".to_owned(),
        )
        .with_hops(hops),
    )
}

/// The answers received ride the failure with `redirects:` as `{hops}`, with no `stopped`, the
/// challenge last: on `challenge`, and on a refused status after a redirect. Their headers stay
/// behind, as in every redirect evidence. Without `redirects:` no answer rides.
#[tokio::test]
async fn a_challenge_after_redirects_keeps_the_answers() {
    let hops = json!([
        {"url": "https://example.test/probe", "status_code": 302,
         "location": "https://final.example.test/page", "content_type": null, "elapsed_ms": null},
        {"url": "https://final.example.test/page", "status_code": 202,
         "location": null, "content_type": null, "elapsed_ms": null},
    ]);
    let failure = fetched(
        &chain(202),
        &json!({"url": "https://example.test/probe", "mode": "raw", "redirects": {}}),
    )
    .await
    .expect_err("a challenge is not the page");
    assert_eq!(
        crossed(failure),
        (
            json!({"status_code": 202, "failure": "challenge", "redirects": {"hops": hops},
                   "challenge": {"header": "x-amzn-waf-action", "value": "challenge"}}),
            false
        )
    );

    let failure = fetched(
        &chain(403),
        &json!({"url": "https://example.test/probe", "mode": "raw", "redirects": {}}),
    )
    .await
    .expect_err("a refused status");
    assert!(
        failure
            .message
            .starts_with("HTTP 403 from https://final.example.test/page: a bot challenge"),
        "the message names the URL that answered: {}",
        failure.message
    );
    let (details, transient) = crossed(failure);
    assert_eq!(details["failure"], "status");
    assert_eq!(
        details["redirects"]["hops"][1]["status_code"], 403,
        "{details}"
    );
    assert!(details["redirects"].get("stopped").is_none(), "{details}");
    assert!(!transient);

    let failure = fetched(
        &chain(202),
        &json!({"url": "https://example.test/probe", "mode": "raw"}),
    )
    .await
    .expect_err("a challenge is not the page");
    assert!(crossed(failure).0.get("redirects").is_none());
}

/// Only a challenge the fetch names crosses into the task's error: a header or a member off its
/// list, or any other shape, stays behind, never a server's free text.
#[test]
fn only_a_challenge_the_fetch_names_crosses() {
    use nika_kernel::runtime::tool_executor::RequestFailure;
    for forged in [
        json!({"header": "x-amzn-waf-action", "value": "allow"}),
        json!({"header": "server", "value": "challenge"}),
        json!({"header": "cf-mitigated", "value": "captcha"}),
        json!("challenge"),
    ] {
        let failure = BuiltinFailure::new("NIKA-BUILTIN-FETCH-001", "HTTP 202")
            .with_details(json!({"status_code": 202, "challenge": forged}))
            .with_failure(RequestFailure::Challenge);
        assert_eq!(
            crossed(failure).0,
            json!({"status_code": 202, "failure": "challenge"}),
            "{forged}"
        );
    }
}
