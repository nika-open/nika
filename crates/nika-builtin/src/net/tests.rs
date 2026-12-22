// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use nika_kernel_mock::{MockClock, MockFs, MockHttp};

fn args(v: serde_json::Value) -> Args {
    match v {
        serde_json::Value::Object(map) => map,
        other => panic!("test arg must be an object, got {other}"),
    }
}

/// Test adapter — shadows `super::fetch` with the no-fs/no-boundary
/// shape most cases need (multipart file-part tests call
/// `super::fetch` with a real `MockFs` + declared boundary).
async fn fetch(http: &MockHttp, args: &Args) -> BuiltinOutcome {
    super::fetch(http, &MockFs::new(), &FsBoundary::unbounded(), args).await
}

#[tokio::test]
async fn fetch_raw_returns_body_verbatim_fails_on_4xx() {
    // mode: raw is the transport-passthrough (no extraction).
    let http = MockHttp::new().enqueue_ok(200, "hello world".as_bytes().to_vec());
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "raw" })),
    )
    .await
    .expect("ok");
    assert_eq!(out, serde_json::Value::String("hello world".to_owned()));

    let http = MockHttp::new().enqueue_ok(404, Vec::new());
    let fail = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" }))).await;
    assert!(
        matches!(fail, Err(f) if f.code == "NIKA-BUILTIN-FETCH-001" && f.message.contains("404"))
    );
}

#[tokio::test]
async fn non_2xx_failure_message_never_echoes_userinfo() {
    let http = MockHttp::new().enqueue_ok(404, Vec::new());
    let fail = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://user:hunter2@x.test/a" })),
    )
    .await;
    let Err(f) = fail else {
        panic!("404 must fail")
    };
    assert!(
        !f.message.contains("hunter2"),
        "credential echoed: {}",
        f.message
    );
    assert!(f.message.contains("https://x.test/a"), "{}", f.message);
}

#[tokio::test]
async fn fetch_default_mode_is_markdown_extraction() {
    // No mode: → markdown (the spec default · extract-modes-v0.1.md).
    let html = b"<html><body><h1>Title</h1><p>Body text.</p>\
                 <script>evil()</script></body></html>"
        .to_vec();
    let http = MockHttp::new().enqueue_ok(200, html);
    let out = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" })))
        .await
        .expect("ok");
    let md = out.as_str().expect("string");
    assert!(md.contains("# Title"), "heading→markdown: {md}");
    assert!(md.contains("Body text."), "prose survives");
    assert!(!md.contains("evil()"), "script stripped: {md}");
}

#[tokio::test]
async fn fetch_page_modes_return_a_body_served_as_text_unchanged() {
    // A CSV export read as HTML lost its line breaks and gained markdown
    // escapes (`A\_1`), and `nika:convert` then found no rows.
    let csv = "name,amount\nA_1,10\nB *2*,20\n";
    for (content_type, mode) in [
        ("text/csv; charset=utf-8", None),
        ("text/plain", Some("text")),
        ("application/json", Some("article")),
        ("application/problem+json", Some("markdown")),
        ("TEXT/MARKDOWN", None),
    ] {
        let http = MockHttp::new().enqueue_ok_with_headers(
            200,
            [("Content-Type", content_type)],
            csv.as_bytes().to_vec(),
        );
        let mut call = serde_json::json!({ "url": "https://x.test/export" });
        if let Some(mode) = mode {
            call["mode"] = serde_json::Value::from(mode);
        }
        let out = fetch(&http, &args(call)).await.expect("ok");
        assert_eq!(out.as_str(), Some(csv), "{content_type}");
    }
}

#[tokio::test]
async fn fetch_page_modes_still_clean_a_page_or_an_untyped_body() {
    let html = "<h1>Title</h1><p>Hello <b>world</b></p>";
    for content_type in [
        Some("text/html; charset=utf-8"),
        Some("application/xhtml+xml"),
        None,
    ] {
        let headers: Vec<(&str, &str)> = content_type
            .map(|value| ("Content-Type", value))
            .into_iter()
            .collect();
        let http = MockHttp::new().enqueue_ok_with_headers(200, headers, html.as_bytes().to_vec());
        let out = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" })))
            .await
            .expect("ok");
        let md = out.as_str().expect("string");
        assert!(
            md.contains("# Title") && md.contains("**world**"),
            "{content_type:?}: {md}"
        );
    }
}

#[tokio::test]
async fn fetch_reads_an_undeclared_legacy_text_body_as_windows_1252() {
    // A spreadsheet export in windows-1252 with no charset: 'é' = 0xE9.
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/csv")],
        b"caf\xe9;12\n".to_vec(),
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test/e.csv" })),
    )
    .await
    .expect("ok");
    assert_eq!(out.as_str(), Some("café;12\n"));
}

#[tokio::test]
async fn fetch_mode_jq_composes_the_one_jq_engine() {
    let json = br#"{"items":[{"name":"a"},{"name":"b"}]}"#.to_vec();
    let http = MockHttp::new().enqueue_ok(200, json);
    let out = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://api.test", "mode": "jq", "jq": "[.items[].name]"
        })),
    )
    .await
    .expect("ok");
    assert_eq!(out, serde_json::json!(["a", "b"]));

    // The one-output law is the jq engine's (a bare stream is rejected
    // with the [ … ]-collect advice · NOT re-implemented here).
    let json = br#"{"items":[{"name":"a"},{"name":"b"}]}"#.to_vec();
    let http = MockHttp::new().enqueue_ok(200, json);
    let stream = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://api.test", "mode": "jq", "jq": ".items[].name"
        })),
    )
    .await
    .expect_err("stream is a single-output violation");
    assert!(stream.message.contains("[ … ]"), "{}", stream.message);
}

/// The `jq:` of a fetch goes through the bound of the jq engine it composes: past it, the
/// response is never handed to jaq, and the refusal is typed.
#[tokio::test]
async fn fetch_mode_jq_refuses_a_program_past_the_jq_bound() {
    let parens = "(".repeat(60_000);
    for (expression, says) in [
        ("-".repeat(100_000) + "1", "over the 65536-byte bound"),
        (
            "try ".repeat(1_000) + "1",
            "nesting depth exceeds 256 levels",
        ),
        (
            format!("\"\\(]\"{parens}"),
            "cannot be read at byte 3: expected a closing parenthesis, found ']'",
        ),
    ] {
        let http = MockHttp::new().enqueue_ok(200, br#"{"a": 1}"#.to_vec());
        let err = fetch(
            &http,
            &args(serde_json::json!({
                "url": "https://api.test", "mode": "jq", "jq": expression
            })),
        )
        .await
        .expect_err("bounded");
        assert_eq!(err.code, "NIKA-BUILTIN-JQ-001", "{}", err.message);
        assert!(
            err.message.starts_with("jq program refused — ") && err.message.contains(says),
            "{says} · {}",
            err.message
        );
    }
}

#[tokio::test]
async fn fetch_mode_jq_on_non_json_is_a_clear_error() {
    let http = MockHttp::new().enqueue_ok(200, b"<html>not json</html>".to_vec());
    let err = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://x.test", "mode": "jq", "jq": "."
        })),
    )
    .await
    .expect_err("html is not json");
    assert!(err.code == "NIKA-BUILTIN-FETCH-001" && err.message.contains("not JSON"));
}

#[tokio::test]
async fn fetch_mode_selector_extracts_matches() {
    let html = b"<div class=\"x\"><p>one</p></div><div class=\"x\"><p>two</p></div>".to_vec();
    let http = MockHttp::new().enqueue_ok(200, html);
    let out = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://x.test", "mode": "selector", "selector": "div.x"
        })),
    )
    .await
    .expect("ok");
    let s = out.as_str().expect("string");
    assert!(s.contains("<p>one</p>") && s.contains("<p>two</p>"), "{s}");
}

#[tokio::test]
async fn fetch_unknown_mode_fails_before_the_network() {
    let http = MockHttp::new(); // no response enqueued
    let err = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "html" })),
    )
    .await
    .expect_err("html is not a mode");
    assert_eq!(err.code, "NIKA-BUILTIN-FETCH-001");
    assert!(err.message.contains("closed"), "{}", err.message);
    assert!(http.sent_requests().is_empty(), "no request was spent");
}

#[tokio::test]
async fn fetch_raw_rejects_non_utf8_body() {
    // 0xFF is never valid UTF-8 — raw is the spec's text contract.
    let http = MockHttp::new().enqueue_ok(200, vec![0xff, 0xfe, 0x00]);
    let err = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "raw" })),
    )
    .await
    .expect_err("non-utf8 raw");
    assert!(err.message.contains("not valid UTF-8"), "{}", err.message);
}

#[tokio::test]
async fn fetch_runtime_mirrors_the_pairing_rules() {
    // A templated mode bypasses the STATIC checker — the runtime
    // must reject the same pairings loud, never silently drop args.
    let http = MockHttp::new(); // nothing enqueued — must fail pre-network
    let err = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://x.test", "mode": "text", "selector": "div"
        })),
    )
    .await
    .expect_err("selector with non-selector mode");
    assert!(err.message.contains("mode: selector"), "{}", err.message);

    let err = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://x.test", "jq": ".x"
        })),
    )
    .await
    .expect_err("jq with the default markdown mode");
    assert!(err.message.contains("mode: jq"), "{}", err.message);
    assert!(http.sent_requests().is_empty(), "no request spent");
}

#[tokio::test]
async fn fetch_metadata_merges_link_header_alternates() {
    let html = br#"<html lang="en"><head><title>T</title></head><body></body></html>"#.to_vec();
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [(
            "Link",
            r#"<https://x.test/fr/>; rel="alternate"; hreflang="fr", <https://x.test/de/>; rel="alternate"; hreflang="de""#,
        )],
        html,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "metadata" })),
    )
    .await
    .expect("ok");
    assert_eq!(out["alternates"][0]["lang"], "fr");
    assert_eq!(out["alternates"][1]["href"], "https://x.test/de/");
    assert_eq!(out["title"], "T", "the HTML head still mined");
}

/// #2389 · `mode: metadata` and `response.headers: true` read one `Link` header alike: a comma in
/// a quoted title ends nothing, a relative target resolves against the answer.
#[tokio::test]
async fn fetch_metadata_and_links_agree_on_a_quoted_comma() {
    use nika_kernel::io::http::{HttpResponse, RedirectHop};
    let link = r#"<https://a.example/fr>; rel="alternate"; title="Prix, tarifs"; hreflang="fr", </de>; rel=alternate; hreflang=de"#;
    let response = HttpResponse::new(
        200,
        std::collections::BTreeMap::from([("link".to_owned(), link.to_owned())]),
        bytes::Bytes::from_static(b"<html><head><title>T</title></head></html>"),
        "https://x.test/01/a?key=k-1",
    )
    .with_hops(vec![
        RedirectHop::new("https://x.test/01/a?key=k-1", 200)
            .with_headers([("link".to_owned(), link.to_owned())]),
    ]);
    let out = fetch(
        &MockHttp::new().enqueue_response(response),
        &args(serde_json::json!({
            "url": "https://x.test/01/a?key=k-1", "mode": "metadata",
            "response": {"accept": [200], "headers": true}
        })),
    )
    .await
    .expect("ok");
    assert_eq!(
        out["body"]["alternates"],
        serde_json::json!([
            {"hreflang": "fr", "lang": "fr", "href": "https://a.example/fr"},
            {"hreflang": "de", "lang": "de", "href": "https://x.test/de"},
        ])
    );
    let links = |key: &str| -> Vec<&serde_json::Value> {
        let links = out["links"].as_array().expect("a list");
        links.iter().map(|link| &link[key]).collect()
    };
    assert_eq!(links("hreflang"), ["fr", "de"]);
    assert_eq!(links("href"), ["https://a.example/fr", "https://x.test/de"]);
}

#[tokio::test]
async fn fetch_decodes_declared_charset_for_extraction() {
    // "Café" in ISO-8859-1: 'é' = 0xE9. UTF-8-lossy would corrupt it;
    // charset-aware decode recovers it.
    let body = vec![
        b'<', b'p', b'>', b'C', b'a', b'f', 0xe9, b'<', b'/', b'p', b'>',
    ];
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/html; charset=iso-8859-1")],
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert_eq!(out.as_str(), Some("Café"), "ISO-8859-1 é recovered");
}

#[tokio::test]
async fn fetch_bom_overrides_header_charset() {
    // WHATWG: the BOM is more authoritative than the header. A
    // UTF-16LE body with a misleading `charset=utf-8` header must
    // decode via the BOM, not mojibake as UTF-8 (the audit's P3).
    // "Hi" in UTF-16LE with BOM: FF FE 48 00 69 00.
    let body = vec![0xff, 0xfe, b'H', 0x00, b'i', 0x00];
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/html; charset=utf-8")],
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert_eq!(
        out.as_str(),
        Some("Hi"),
        "UTF-16LE BOM beat the lying header"
    );
}

#[tokio::test]
async fn fetch_meta_charset_prescan_when_header_absent() {
    // No charset in the header → the <meta charset> prescan recovers
    // it (the legacy-page gap). 'é' = 0xE9 in ISO-8859-1.
    let mut body = br#"<html><head><meta charset="iso-8859-1"></head><body><p>Caf"#.to_vec();
    body.push(0xe9);
    body.extend_from_slice(b"</p></body></html>");
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/html")], // NO charset param
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert!(
        out.as_str().is_some_and(|s| s.contains("Café")),
        "meta-charset prescan recovered ISO-8859-1: {out:?}"
    );
}

#[test]
fn meta_charset_ignores_a_meta_inside_a_comment() {
    // A `<meta charset>` living in a comment is NOT a declaration (the
    // WHATWG prescan steps over comments) — the real one downstream wins.
    assert_eq!(
        meta_charset(b"<!-- <meta charset=koi8-r> --><meta charset=shift_jis>"),
        Some(encoding_rs::SHIFT_JIS),
        "the commented <meta> must be skipped; the real one wins"
    );
    // Comment-only → no declaration (decode falls back to UTF-8 upstream).
    assert_eq!(
        meta_charset(b"<!-- <meta charset=koi8-r> -->"),
        None,
        "a <meta> seen only inside a comment yields no charset"
    );
}

#[tokio::test]
async fn fetch_header_charset_beats_meta_prescan() {
    // Precedence: a Content-Type charset OUTRANKS a (conflicting)
    // <meta> declaration. Body is ISO-8859-1 (0xE9 = é); meta lies
    // "utf-8", header says "iso-8859-1" → header wins, é recovered.
    let mut body = br#"<html><head><meta charset="utf-8"></head><body><p>Caf"#.to_vec();
    body.push(0xe9);
    body.extend_from_slice(b"</p></body></html>");
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/html; charset=iso-8859-1")],
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert!(out.as_str().is_some_and(|s| s.contains("Café")), "{out:?}");
}

#[tokio::test]
async fn fetch_charset_matrix_windows1252_shiftjis_quoted() {
    // windows-1252: € = 0x80 (the byte ISO-8859-1 maps to a C1
    // control — the label distinction is real).
    let body = vec![b'<', b'p', b'>', 0x80, b'5', b'<', b'/', b'p', b'>'];
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/html; charset=windows-1252")],
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert_eq!(out.as_str(), Some("€5"), "windows-1252 euro sign");

    // Shift_JIS: 日本 = 93 FA 96 7B.
    let body = vec![
        b'<', b'p', b'>', 0x93, 0xfa, 0x96, 0x7b, b'<', b'/', b'p', b'>',
    ];
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [("Content-Type", "text/html; charset=Shift_JIS")],
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert_eq!(out.as_str(), Some("日本"), "Shift_JIS kanji");

    // Quote-aware param split: a `;` inside a QUOTED earlier param
    // must not hide the real charset (review lens 2 · P3-3).
    let body = vec![
        b'<', b'p', b'>', b'C', b'a', b'f', 0xe9, b'<', b'/', b'p', b'>',
    ];
    let http = MockHttp::new().enqueue_ok_with_headers(
        200,
        [(
            "Content-Type",
            r#"text/html; title="a;charset=koi8-r"; charset=iso-8859-1"#,
        )],
        body,
    );
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "mode": "text" })),
    )
    .await
    .expect("ok");
    assert_eq!(
        out.as_str(),
        Some("Café"),
        "quoted ; did not derail the scan"
    );
}

#[tokio::test]
async fn fetch_huge_body_extracts_without_distortion() {
    // ~600 KB of repeated paragraphs: the blocking-pool handoff +
    // markdown pipeline must hold shape (no truncation · no panic).
    let para = "<p>Sixty kilobyte stress paragraph with stable words.</p>";
    let html = format!("<html><body>{}</body></html>", para.repeat(10_000));
    let http = MockHttp::new().enqueue_ok(200, html.into_bytes());
    let out = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" })))
        .await
        .expect("ok");
    let md = out.as_str().expect("string");
    assert_eq!(
        md.matches("Sixty kilobyte stress paragraph").count(),
        10_000,
        "every paragraph survived"
    );
}

#[tokio::test]
async fn fetch_non_string_header_value_is_loud() {
    let http = MockHttp::new();
    let err = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://x.test", "headers": { "x-count": 1 }
        })),
    )
    .await
    .expect_err("non-string header");
    assert!(err.message.contains("x-count"), "{}", err.message);
    assert!(http.sent_requests().is_empty(), "failed before the wire");
}

#[tokio::test]
async fn fetch_transient_follows_the_spec_status_table() {
    // 5xx · 408 · 429 are transient; other 4xx are not (stdlib §fetch).
    for (status, expect) in [
        (503, true),
        (500, true),
        (408, true),
        (429, true),
        (404, false),
    ] {
        let http = MockHttp::new().enqueue_ok(status, Vec::new());
        let fail = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" })))
            .await
            .expect_err("non-2xx fails");
        assert_eq!(fail.transient, expect, "HTTP {status}");
    }
    // The boundary neighbours of the 5xx range stay non-transient.
    assert!(!is_transient_status(499));
    assert!(is_transient_status(599));
    assert!(!is_transient_status(600));
    assert!(!is_transient_status(200));
}

#[tokio::test]
async fn fetch_transport_failures_are_transient() {
    // BUG-D: connection + timeout transport errors are the textbook
    // transient case (DNS/connection-refused/reset surface as
    // HttpError::Connection) — they must be retryable so `retry:` works.
    use nika_kernel::io::http::HttpError;
    for err in [
        HttpError::Timeout { duration_ms: 5000 },
        HttpError::Connection {
            reason: "connection refused".to_owned(),
        },
        // #2361 · a failed lookup or handshake, told apart, stays as retryable as the
        // connection failure it was reported as before.
        HttpError::Dns {
            host: "x.test".to_owned(),
            reason: "no address".to_owned(),
        },
        HttpError::Tls {
            reason: "https://x.test: handshake".to_owned(),
        },
    ] {
        let http = MockHttp::new().enqueue_err(err);
        let fail = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" })))
            .await
            .expect_err("transport failure");
        assert_eq!(fail.code, "NIKA-BUILTIN-FETCH-001");
        assert!(fail.transient, "a transport failure is retryable");
    }
    // An SSRF/scheme rejection (a deterministic refusal) is NOT transient,
    // and speaks the security-plane NIKA-SEC-005 (not the generic
    // FETCH-001) so it derives `security_error` + never reaches an agent.
    let http = MockHttp::new().enqueue_err(HttpError::SsrfBlocked {
        url: "http://127.0.0.1".to_owned(),
    });
    let fail = fetch(
        &http,
        &args(serde_json::json!({ "url": "http://127.0.0.1" })),
    )
    .await
    .expect_err("ssrf blocked");
    assert!(!fail.transient, "an SSRF block is a deterministic refusal");
    assert_eq!(fail.code, "NIKA-SEC-005", "SSRF is the security-plane code");
}

/// A reading whose future is dropped, as a task's `timeout:` drops a fetch's and a crawl's, ends:
/// the page it reads answers an error, and its thread is free again.
#[tokio::test]
async fn a_dropped_reading_ends() {
    let (starts, started) = tokio::sync::oneshot::channel();
    let (ends, ended) = tokio::sync::oneshot::channel();
    let reading = super::while_read("NIKA-BUILTIN-FETCH-001", move || {
        let _ = starts.send(());
        let opts = nika_extract::ExtractOptions::new();
        // Bounded, so that a reading nothing ends fails here rather than hangs.
        let read = (0..1_000_000)
            .find_map(|_| nika_extract::extract("<p>x", ExtractMode::Text, &opts).err());
        let _ = ends.send(read.map(|refusal| refusal.to_string()));
    });
    tokio::select! {
        biased;
        _ = reading => panic!("nothing ended the reading"),
        begun = started => begun.expect("the reading started"),
    }
    let refusal = ended.await.expect("the reading ended").expect("a refusal");
    assert!(refusal.contains("stopped"), "{refusal}");
}

/// The task's `timeout:` rides the fetch request as its total
/// deadline (stdlib §fetch: honor the task-level timeout); without one, the
/// request leaves the transport its default.
#[tokio::test]
async fn the_task_timeout_rides_the_fetch_request() {
    for deadline in [Some(std::time::Duration::from_secs(180)), None] {
        let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
        let request = args(serde_json::json!({ "url": "https://x.test", "mode": "raw" }));
        let clock = JqClock::at(nika_types::timestamp::Timestamp::EPOCH);
        super::fetch_with_clock(
            &http,
            &MockFs::new(),
            &FsBoundary::unbounded(),
            &request,
            clock,
            (
                deadline,
                &RequestSecrets::default(),
                None,
                &MockClock::new(),
            ),
        )
        .await
        .expect("ok");
        assert_eq!(http.sent_requests()[0].timeout, deadline);
    }
}

/// A fetch that met the transport's own deadline names the setting that
/// gives it longer, the task's `timeout:`. A bound that fires before a
/// declared task `timeout:` (the name lookup's) is not the task's, so the
/// message does not send the author there. Both are `timeout` (#2361); the
/// task's own `timeout:` running out is `failure_tests`' case.
#[tokio::test]
async fn a_timed_out_fetch_names_the_task_timeout() {
    use nika_kernel::io::http::HttpError;
    use nika_kernel::runtime::tool_executor::RequestFailure;
    for (deadline, named) in [
        (None, true),
        (Some(std::time::Duration::from_secs(180)), false),
    ] {
        let http = MockHttp::new().enqueue_err(HttpError::Timeout {
            duration_ms: 30_000,
        });
        let request = args(serde_json::json!({ "url": "https://x.test" }));
        let clock = JqClock::at(nika_types::timestamp::Timestamp::EPOCH);
        let fail = super::fetch_with_clock(
            &http,
            &MockFs::new(),
            &FsBoundary::unbounded(),
            &request,
            clock,
            (
                deadline,
                &RequestSecrets::default(),
                None,
                &MockClock::new(),
            ),
        )
        .await
        .expect_err("timed out");
        assert_eq!(fail.code, "NIKA-BUILTIN-FETCH-001");
        assert_eq!(fail.failure, Some(RequestFailure::Timeout));
        assert_eq!(
            fail.message.contains("`timeout:`"),
            named,
            "{}",
            fail.message
        );
        assert!(fail.transient, "a GET that timed out stays retryable");
    }
}

#[tokio::test]
async fn keyless_mutating_fetch_is_never_transient() {
    // #1371 · the effect-safe retry law: a POST/PUT/DELETE/PATCH WITHOUT an
    // `idempotency-key` header types EVERY failure non-transient — the
    // failure may be ambiguous (the server may have committed before the
    // socket dropped or the 500 was emitted) and a blind replay doubles
    // the effect. One attempt; the static NIKA-SEC-016 refusal owns the
    // declared-`retry:` teaching.
    use nika_kernel::io::http::HttpError;
    for method in ["POST", "PUT", "DELETE", "PATCH", "post"] {
        // The issue's core evidence: a post-commit HTTP 500 used to be
        // transient → declared retry triple-charged. Now one attempt.
        let http = MockHttp::new().enqueue_ok(500, Vec::new());
        let fail = fetch(
            &http,
            &args(serde_json::json!({
                "url": "https://api.test/charge", "method": method, "body": { "a": 1 }
            })),
        )
        .await
        .expect_err("non-2xx fails");
        assert!(
            !fail.transient,
            "{method} keyless + 500 is never retry-eligible (the ambiguous commit)"
        );
        // The canonical ambiguous case: a transport failure AFTER the
        // request may have landed — same law, one attempt.
        let http = MockHttp::new().enqueue_err(HttpError::Connection {
            reason: "socket dropped mid-response".to_owned(),
        });
        let fail = fetch(
            &http,
            &args(serde_json::json!({
                "url": "https://api.test/charge", "method": method, "body": { "a": 1 }
            })),
        )
        .await
        .expect_err("transport failure");
        assert!(
            !fail.transient,
            "{method} keyless + transport drop is never retry-eligible"
        );
    }
}

#[tokio::test]
async fn keyed_mutating_fetch_keeps_the_spec_status_table() {
    // #1371 · with an `idempotency-key` header the receiver dedups the
    // replay — retry works: 5xx/408/429 stay transient, other 4xx do not.
    use nika_kernel::io::http::HttpError;
    for (status, expect) in [(500, true), (503, true), (429, true), (404, false)] {
        let http = MockHttp::new().enqueue_ok(status, Vec::new());
        let fail = fetch(
            &http,
            &args(serde_json::json!({
                "url": "https://api.test/charge",
                "method": "POST",
                // Any-case header name discharges the hazard (RFC 9110 §5.1).
                "headers": { "Idempotency-Key": "order-7" },
                "body": { "a": 1 }
            })),
        )
        .await
        .expect_err("non-2xx fails");
        assert_eq!(fail.transient, expect, "keyed POST · HTTP {status}");
    }
    // Keyed + transport: the receiver's dedup makes the replay safe.
    let http = MockHttp::new().enqueue_err(HttpError::Connection {
        reason: "socket dropped mid-response".to_owned(),
    });
    let fail = fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://api.test/charge",
            "method": "POST",
            "headers": { "idempotency-key": "order-7" },
            "body": { "a": 1 }
        })),
    )
    .await
    .expect_err("transport failure");
    assert!(
        fail.transient,
        "keyed POST + transport drop stays retryable"
    );
}

#[tokio::test]
async fn read_only_methods_keep_the_spec_status_table() {
    // #1371 · GET/HEAD replay nothing — retry free, key or no key:
    // the status table is UNCHANGED for read-only methods.
    use nika_kernel::io::http::HttpError;
    for method in ["GET", "HEAD"] {
        let http = MockHttp::new().enqueue_ok(500, Vec::new());
        let fail = fetch(
            &http,
            &args(serde_json::json!({ "url": "https://api.test/x", "method": method })),
        )
        .await
        .expect_err("non-2xx fails");
        assert!(fail.transient, "{method} + 500 stays transient");
        let http = MockHttp::new().enqueue_err(HttpError::Connection {
            reason: "dns resolution failed".to_owned(),
        });
        let fail = fetch(
            &http,
            &args(serde_json::json!({ "url": "https://api.test/x", "method": method })),
        )
        .await
        .expect_err("transport failure");
        assert!(fail.transient, "{method} + transport stays transient");
    }
}

#[tokio::test]
async fn host_not_allowed_surfaces_as_nika_sec_004() {
    // A permits.net.http escape (the kernel HostNotAllowed) is the
    // spec-plane NIKA-SEC-004 capability denial — NOT a transport
    // failure, NEVER retryable, distinct from the SSRF floor's
    // NIKA-SEC-005. This is the user-facing half of the runtime boundary.
    let http = MockHttp::new().enqueue_err(HttpError::HostNotAllowed {
        host: "evil.com".to_owned(),
    });
    let fail = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://evil.com" })),
    )
    .await
    .expect_err("host outside permits.net.http");
    assert_eq!(
        fail.code, "NIKA-SEC-004",
        "a declared-boundary escape is the security code"
    );
    assert!(!fail.transient, "a capability denial is never retryable");
    assert!(fail.message.contains("net.http"), "{}", fail.message);
    // The refused host IS the one written in the file: no hop to name.
    assert!(!fail.message.contains("redirect"), "{}", fail.message);

    // notify's webhook `target:` rides the very same boundary.
    let http = MockHttp::new().enqueue_err(HttpError::HostNotAllowed {
        host: "evil.com".to_owned(),
    });
    let fail = notify(
        &http,
        &args(serde_json::json!({ "target": "https://evil.com", "message": "x" })),
    )
    .await
    .expect_err("notify target outside permits.net.http");
    assert_eq!(fail.code, "NIKA-SEC-004", "notify honors the same boundary");
}

#[tokio::test]
async fn sec_004_on_a_redirect_hop_names_the_host_check_audited() {
    // #1582 · check green ≠ run: `nika check` audits the URL written in
    // the file; a 3xx hop onto another host is judged at run. The refusal
    // bridges the two doors: the audited host and the exact grant.
    let http = MockHttp::new().enqueue_err(HttpError::HostNotAllowed {
        host: "files-03.restcountries.com".to_owned(),
    });
    let fail = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://restcountries.com/v3.1/name/france" })),
    )
    .await
    .expect_err("redirect hop outside permits.net.http");
    assert_eq!(fail.code, "NIKA-SEC-004", "a hop escape is the same code");
    assert!(!fail.transient, "never retryable");
    let msg = &fail.message;
    assert!(msg.contains("redirect from `restcountries.com`"), "{msg}");
    assert!(
        msg.contains("add `files-03.restcountries.com` to permits.net.http"),
        "{msg}"
    );

    // notify's webhook `target:` rides the same door.
    let http = MockHttp::new().enqueue_err(HttpError::HostNotAllowed {
        host: "hooks.example.net".to_owned(),
    });
    let fail = notify(
        &http,
        &args(serde_json::json!({ "target": "https://example.net/hook", "message": "x" })),
    )
    .await
    .expect_err("notify redirect hop outside permits.net.http");
    assert_eq!(fail.code, "NIKA-SEC-004");
    assert!(
        fail.message.contains("redirect from `example.net`"),
        "{}",
        fail.message
    );
}

#[tokio::test]
async fn sec_004_direct_refusal_is_never_called_a_redirect() {
    // Normalization parity with the transport (`nika-http`'s `host_of`):
    // case · FQDN dot · IPv6 brackets · `\@` userinfo — a spelling
    // difference is the SAME host the file names, never a hop.
    for (requested, refused) in [
        ("https://ALLOWED.com./x", "allowed.com"),
        ("http://[::1]:8080/x", "::1"),
        (r"https://evil.com\@allowed.com/x", "evil.com"),
    ] {
        let http = MockHttp::new().enqueue_err(HttpError::HostNotAllowed {
            host: refused.to_owned(),
        });
        let fail = fetch(&http, &args(serde_json::json!({ "url": requested })))
            .await
            .expect_err("host outside permits.net.http");
        assert_eq!(fail.code, "NIKA-SEC-004");
        assert!(
            !fail.message.contains("redirect"),
            "{requested}: {}",
            fail.message
        );
    }
}

#[test]
fn url_host_agrees_with_the_transport_on_the_pinned_vectors() {
    // The hop detector reads the file's host the way the transport does
    // — pinned by the shared vector table so check · run · this bridge
    // can never drift (a drift would call a spelling a redirect).
    for (raw, expected) in nika_types::net::HOST_EXTRACTION_VECTORS {
        let got = url::Url::parse(raw).ok().and_then(|u| url_host(&u));
        assert_eq!(got.as_deref(), *expected, "vector {raw:?}");
    }
}

#[tokio::test]
async fn notify_ssrf_blocked_surfaces_as_nika_sec_005() {
    // The SSRF floor on the webhook `target:` is the security-plane
    // NIKA-SEC-005 (non-transient · never agent-fed) — same as fetch.
    let http = MockHttp::new().enqueue_err(HttpError::SsrfBlocked {
        url: "http://169.254.169.254".to_owned(),
    });
    let fail = notify(
        &http,
        &args(serde_json::json!({ "target": "http://169.254.169.254", "message": "x" })),
    )
    .await
    .expect_err("notify target is an SSRF block");
    assert_eq!(fail.code, "NIKA-SEC-005", "SSRF is the security floor code");
    assert!(!fail.transient, "an SSRF block is a deterministic refusal");
}

#[tokio::test]
async fn fetch_failure_details_carry_the_status_code() {
    // `details.status_code` is normative (stdlib §fetch) — branching
    // on 403 vs 429 must never mean parsing the human message.
    let http = MockHttp::new().enqueue_ok(429, Vec::new());
    let fail = fetch(&http, &args(serde_json::json!({ "url": "https://x.test" })))
        .await
        .expect_err("non-2xx fails");
    assert_eq!(
        fail.details,
        Some(serde_json::json!({ "status_code": 429 })),
        "machine-readable status in details"
    );
    // Transport-plane failures carry no status (no response existed).
    let empty = MockHttp::new();
    let transport = fetch(
        &empty,
        &args(serde_json::json!({ "url": "https://x.test" })),
    )
    .await
    .expect_err("no canned response = transport error");
    assert_eq!(transport.details, None);
}

#[tokio::test]
async fn fetch_head_succeeds_with_an_empty_body() {
    // HEAD carries no body per HTTP — a 200 HEAD is an empty-string
    // success, not an error.
    let http = MockHttp::new().enqueue_ok(200, Vec::new());
    let out = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "method": "HEAD" })),
    )
    .await
    .expect("ok");
    assert_eq!(out, serde_json::Value::String(String::new()));
}

#[tokio::test]
async fn fetch_post_carries_the_body() {
    let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
    fetch(
        &http,
        &args(serde_json::json!({
            "url": "https://x.test", "method": "POST", "body": {"a": 1}
        })),
    )
    .await
    .expect("ok");
    let sent = http.sent_requests();
    assert_eq!(sent.len(), 1);
    assert!(matches!(sent[0].method, HttpMethod::Post));
    assert!(sent[0].body.is_some());
}

#[tokio::test]
async fn fetch_a_json_body_names_its_type_unless_the_author_did() {
    // « objects auto-JSON » went out untyped: a receiver that parses by
    // content type read the body as empty.
    let calls = [
        (
            serde_json::json!({ "text": "hello" }),
            None,
            Some("application/json"),
        ),
        (serde_json::json!([1, 2]), None, Some("application/json")),
        (
            serde_json::json!({ "a": 1 }),
            Some("application/vnd.api+json"),
            Some("application/vnd.api+json"),
        ),
        (serde_json::json!("a=1"), None, None),
    ];
    for (body, declared, expected) in calls {
        let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
        let mut call = serde_json::json!({
            "url": "https://x.test/hook", "method": "POST", "mode": "raw", "body": body
        });
        if let Some(declared) = declared {
            call["headers"] = serde_json::json!({ "Content-Type": declared });
        }
        fetch(&http, &args(call)).await.expect("ok");
        let sent = http.sent_requests();
        let types: Vec<&str> = sent[0]
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(
            types,
            expected.into_iter().collect::<Vec<_>>(),
            "{declared:?}"
        );
    }
}

#[tokio::test]
async fn fetch_maps_every_method_to_the_request() {
    for (name, expected) in [
        ("GET", HttpMethod::Get),
        ("POST", HttpMethod::Post),
        ("PUT", HttpMethod::Put),
        ("DELETE", HttpMethod::Delete),
        ("PATCH", HttpMethod::Patch),
        ("HEAD", HttpMethod::Head),
    ] {
        let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
        fetch(
            &http,
            &args(serde_json::json!({ "url": "https://x.test", "method": name })),
        )
        .await
        .expect("ok");
        let sent = http.sent_requests();
        assert_eq!(sent.len(), 1, "{name} sent one request");
        assert_eq!(
            std::mem::discriminant(&sent[0].method),
            std::mem::discriminant(&expected),
            "{name} maps to its HttpMethod"
        );
    }
    // An unsupported method is a build-request failure.
    let http = MockHttp::new();
    let bad = fetch(
        &http,
        &args(serde_json::json!({ "url": "https://x.test", "method": "TRACE" })),
    )
    .await;
    assert!(matches!(bad, Err(f) if f.code == "NIKA-BUILTIN-FETCH-001"));
    assert!(
        http.sent_requests().is_empty(),
        "TRACE never reached the wire"
    );
}

#[tokio::test]
async fn notify_webhook_only_at_v0_1() {
    let http = MockHttp::new().enqueue_ok(200, Vec::new());
    let out = notify(
        &http,
        &args(serde_json::json!({ "target": "https://hooks.x", "message": "done" })),
    )
    .await
    .expect("ok");
    assert_eq!(out, serde_json::Value::Null);

    let http = MockHttp::new();
    let unconfigured = notify(
        &http,
        &args(serde_json::json!({ "channel": "slack", "target": "x", "message": "y" })),
    )
    .await;
    assert!(matches!(unconfigured, Err(f) if f.code == "NIKA-BUILTIN-NOTIFY-001"));

    // A 5xx webhook delivery is transient (same status table as fetch).
    let http = MockHttp::new().enqueue_ok(503, Vec::new());
    let retry = notify(
        &http,
        &args(serde_json::json!({ "target": "https://hooks.x", "message": "m" })),
    )
    .await
    .expect_err("5xx fails");
    assert!(retry.code == "NIKA-BUILTIN-NOTIFY-002" && retry.transient);
}

#[tokio::test]
async fn notify_data_rides_the_payload_and_is_absent_when_not_given() {
    // With data: the payload is { message, severity, data } —
    // receivers branch on machine fields, never parse the message.
    let http = MockHttp::new().enqueue_ok(200, Vec::new());
    notify(
        &http,
        &args(serde_json::json!({
            "target": "https://hooks.x", "message": "done",
            "data": { "run": "r-42", "count": 7 }
        })),
    )
    .await
    .expect("ok");
    let sent = http.sent_requests();
    let body: serde_json::Value =
        serde_json::from_slice(sent[0].body.as_ref().expect("body")).expect("json");
    assert_eq!(
        body,
        serde_json::json!({
            "message": "done", "severity": "info",
            "data": { "run": "r-42", "count": 7 }
        })
    );

    // Without data: the key is ABSENT (not null — spec §notify).
    let http = MockHttp::new().enqueue_ok(200, Vec::new());
    notify(
        &http,
        &args(serde_json::json!({ "target": "https://hooks.x", "message": "m" })),
    )
    .await
    .expect("ok");
    let sent = http.sent_requests();
    let body: serde_json::Value =
        serde_json::from_slice(sent[0].body.as_ref().expect("body")).expect("json");
    assert_eq!(
        body,
        serde_json::json!({ "message": "m", "severity": "info" })
    );
    assert!(body.get("data").is_none(), "absent, never null");
}

/// The one request body a notify call sent.
fn sent_body(http: &MockHttp) -> serde_json::Value {
    let sent = http.sent_requests();
    assert_eq!(sent.len(), 1, "one delivery");
    serde_json::from_slice(sent[0].body.as_ref().expect("body")).expect("json")
}

#[tokio::test]
async fn notify_gives_a_slack_incoming_webhook_its_text_field() {
    // Slack refuses a body without `text` (`no_text`): the message, the
    // severity and the data become plain text, controls as entities.
    let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
    notify(
        &http,
        &args(serde_json::json!({
            "channel": "webhook",
            "target": "https://hooks.slack.com/services/T0/B0/X",
            "message": "Run <!channel> finished & ok", "severity": "warning",
            "data": { "count": 2 }
        })),
    )
    .await
    .expect("ok");
    assert_eq!(
        sent_body(&http),
        serde_json::json!({
            "text": "[warning] Run &lt;!channel&gt; finished &amp; ok\n{\"count\":2}",
            "mrkdwn": false
        })
    );
    let sent = http.sent_requests();
    assert_eq!(
        sent[0].headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
}

#[tokio::test]
async fn notify_gives_a_discord_webhook_content_that_mentions_no_one() {
    let http = MockHttp::new().enqueue_ok(204, Vec::new());
    notify(
        &http,
        &args(serde_json::json!({
            "target": "https://discord.com/api/webhooks/1/tok",
            "message": "@everyone **deploy** done <@1>"
        })),
    )
    .await
    .expect("ok");
    assert_eq!(
        sent_body(&http),
        serde_json::json!({
            "content": r"@everyone \*\*deploy\*\* done \<@1\>",
            "allowed_mentions": { "parse": [] }
        })
    );
}

#[tokio::test]
async fn notify_keeps_the_stdlib_payload_beyond_the_two_chat_receivers() {
    // A Slack Workflow Builder trigger takes custom variables, Discord's
    // `/slack` adapter is not its execute form, and a look-alike path on
    // another host is any receiver: none is reshaped.
    for target in [
        "https://hooks.slack.com/triggers/T0/1/x",
        "https://discord.com/api/webhooks/1/tok/slack",
        "https://hooks.example.test/services/T0/B0/X",
    ] {
        let http = MockHttp::new().enqueue_ok(200, Vec::new());
        notify(
            &http,
            &args(serde_json::json!({ "target": target, "message": "m" })),
        )
        .await
        .expect("ok");
        assert_eq!(
            sent_body(&http),
            serde_json::json!({ "message": "m", "severity": "info" }),
            "{target}"
        );
    }
}

#[tokio::test]
async fn notify_refusal_names_the_receiver_answer_and_its_status() {
    let http = MockHttp::new().enqueue_ok(400, b"no_text".to_vec());
    let failure = notify(
        &http,
        &args(serde_json::json!({ "target": "https://hooks.example.test/x", "message": "m" })),
    )
    .await
    .expect_err("400 fails");
    assert_eq!(failure.code, "NIKA-BUILTIN-NOTIFY-002");
    assert_eq!(
        failure.message,
        "webhook returned HTTP 400; the receiver said: \"no_text\""
    );
    assert!(!failure.transient);
    assert_eq!(
        failure.details,
        Some(serde_json::json!({ "status_code": 400 }))
    );

    // An answer without words keeps the bare status.
    let http = MockHttp::new().enqueue_ok(502, Vec::new());
    let failure = notify(
        &http,
        &args(serde_json::json!({ "target": "https://hooks.example.test/x", "message": "m" })),
    )
    .await
    .expect_err("502 fails");
    assert_eq!(failure.message, "webhook returned HTTP 502");
    assert!(failure.transient);
}

/// A `nika:fetch` call carries the run's secrets into its request, where the transport reads them
/// on a redirect to another origin.
#[tokio::test]
async fn the_call_secrets_ride_the_fetch_request() {
    use crate::test_rig::{call, dispatcher};
    use nika_kernel::tool_executor::ToolExecuteDyn as _;
    let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
    let rig = dispatcher(
        MockFs::new(),
        http.clone(),
        nika_kernel_mock::MockClock::new(),
    );
    let fetch = call(
        "nika:fetch",
        serde_json::json!({ "url": "https://x.test", "mode": "raw" }),
    )
    .with_secrets(RequestSecrets::new(["the-run-secret-value"]));
    rig.execute(fetch).await.expect("the fetch answers");
    let sent = &http.sent_requests()[0];
    assert!(sent.secrets.found_in(b"Bearer the-run-secret-value"));
    assert!(!sent.secrets.found_in(b"an ordinary header value"));
}

/// The refusal of a redirect that would carry a secret is a security refusal that names the host
/// and never the secret.
#[test]
fn a_refused_secret_redirect_is_a_security_refusal_naming_the_host() {
    use nika_kernel::io::http::HttpError;
    let error = HttpError::RedirectWouldCarrySecret {
        host: "elsewhere.test".to_owned(),
        carrier: "the request body",
    };
    let failure = super::net_security_failure(&error).expect("a security refusal");
    assert_eq!(failure.code, crate::permits::SEC_DENIED);
    assert_eq!(
        failure.message,
        "a redirect to another origin, `elsewhere.test`, would receive a secret in the request \
         body · the hop was refused before any contact; a secret is sent only to the host the \
         request names"
    );
}

/// `nika:notify` over the real transport: a webhook that answers 307 toward another origin would
/// receive the message body again, so with a secret in that body the hop is refused, as the
/// fetch refusal reads (NIKA-SEC-004), and the other origin is never contacted.
#[tokio::test]
async fn a_notify_redirected_to_another_origin_with_a_secret_body_is_refused() {
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    const SECRET: &str = "notify-s3cret-0123456789";
    async fn serve(response: String) -> (std::net::SocketAddr, Arc<Mutex<usize>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let contacts = Arc::new(Mutex::new(0usize));
        let seen = Arc::clone(&contacts);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                *seen.lock().unwrap() += 1;
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        (addr, contacts)
    }
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (target, contacts) = serve(ok.to_owned()).await;
    let (start, _) = serve(format!(
        "HTTP/1.1 307 Redirect\r\nLocation: http://{target}/hook\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    ))
    .await;
    let mut config = nika_http::HttpConfig::new();
    config.ssrf = nika_http::SsrfMode::Disabled;
    config.net = nika_http::NetBoundary::Declared(vec!["*".to_owned()]);
    let http = nika_http::ReqwestHttp::with_config(config).expect("client builds");
    let args = args(serde_json::json!({
        "target": format!("http://{start}/hook"),
        "message": format!("rotated key {SECRET}"),
    }));
    let failure = notify_with_secrets(&http, &args, &RequestSecrets::new([SECRET]))
        .await
        .expect_err("the hop is refused");
    assert_eq!(failure.code, crate::permits::SEC_DENIED, "{failure:?}");
    assert!(
        failure.message.contains("`127.0.0.1`"),
        "{}",
        failure.message
    );
    assert!(
        !failure.message.contains(SECRET),
        "the refusal names the secret"
    );
    assert_eq!(
        *contacts.lock().unwrap(),
        0,
        "the other origin was contacted"
    );
}

/// One fetch over the real transport, bound to `bound` when given.
async fn connection_fetch(
    http: &nika_http::ReqwestHttp,
    value: serde_json::Value,
    bound: Option<&nika_kernel::http::CallConnection>,
) -> BuiltinOutcome {
    super::fetch_with_clock(
        http,
        &MockFs::new(),
        &FsBoundary::default(),
        &args(value),
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (None, &RequestSecrets::default(), bound, &MockClock::new()),
    )
    .await
}

/// `nika:fetch` through a project connection, over the real transport (ADR-157): the path
/// resolves under the base URL, and the server receives the credential in its header with the
/// connection's literal headers beside the author's; a path that leaves the base, a header the
/// transport keeps, and a call the run bound no connection for are refused before any request.
#[tokio::test]
async fn a_connection_fetch_sends_its_credential_under_its_base_url() {
    use nika_kernel::http::{CallConnection, RequestCredential};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    const TOKEN: &str = "conn-token-0123456789";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let heads: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&heads);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
            let _ = sock.shutdown().await;
        }
    });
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
        std::collections::BTreeMap::from([("X-Org".to_owned(), "my-team".to_owned())]),
        false,
    );
    let ok = connection_fetch(
        &http,
        serde_json::json!({
            "connection": "api", "path": "/search?q=nika", "mode": "raw",
            "headers": { "X-Request-Id": "r-1" }
        }),
        Some(&connection),
    )
    .await;
    assert!(ok.is_ok(), "{ok:?}");
    {
        let heads = heads.lock().unwrap();
        assert_eq!(heads.len(), 1);
        let head = &heads[0];
        assert!(head.starts_with("get /v1/search?q=nika http/1.1"), "{head}");
        assert!(head.contains(&format!("x-api-token: {TOKEN}")), "{head}");
        assert!(head.contains("x-org: my-team"), "{head}");
        assert!(head.contains("x-request-id: r-1"), "{head}");
    }
    for (value, bound, code) in [
        (
            serde_json::json!({ "connection": "api", "path": "/../admin" }),
            Some(&connection),
            "NIKA-SEC-017",
        ),
        (
            serde_json::json!({ "connection": "api", "path": "/x", "headers": { "Host": "elsewhere.test" } }),
            Some(&connection),
            "NIKA-SEC-018",
        ),
        (
            serde_json::json!({ "connection": "api", "path": "/x" }),
            None,
            "NIKA-BUILTIN-FETCH-002",
        ),
        // The operator's literal header: an author never overrides it, in any case.
        (
            serde_json::json!({ "connection": "api", "path": "/x", "headers": { "x-org": "other" } }),
            Some(&connection),
            "NIKA-SEC-018",
        ),
        (
            serde_json::json!({ "connection": "api", "path": "/x", "headers": { "X_Real_IP": "1.2.3.4" } }),
            Some(&connection),
            "NIKA-SEC-018",
        ),
    ] {
        let refused = connection_fetch(&http, value.clone(), bound)
            .await
            .expect_err("refused");
        assert_eq!(refused.code, code, "{value}: {refused:?}");
        assert!(!refused.message.contains(TOKEN));
    }
    assert_eq!(
        heads.lock().unwrap().len(),
        1,
        "no refused call reached the server"
    );
}

/// A connection fetch whose server sends the credential back (ADR-157 echo scan), over the real
/// transport: the workflow receives the response with every form of the key masked and the
/// warning names the connection; under `on_echo: fail` the same response is refused with
/// `NIKA-SEC-019` and never released.
#[tokio::test]
async fn a_connection_response_that_echoes_its_credential_is_masked_or_refused() {
    use nika_kernel::http::{CallConnection, RequestCredential};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    const TOKEN: &str = "conn-token-0123456789";
    // Its standard base64, computed outside the scan under test.
    let b64 = "Y29ubi10b2tlbi0wMTIzNDU2Nzg5";
    let body = format!(r#"{{"echo":"{TOKEN}","b64":"{b64}","id":7}}"#);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = body.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 8192];
            let _ = sock.read(&mut buf).await;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{served}",
                served.len()
            );
            let _ = sock.write_all(reply.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    let mut config = nika_http::HttpConfig::new();
    config.ssrf = nika_http::SsrfMode::Disabled;
    config.net = nika_http::NetBoundary::Declared(vec!["*".to_owned()]);
    let http = nika_http::ReqwestHttp::with_config(config).expect("client builds");
    let bound = |fails: bool| {
        CallConnection::new(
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
        )
    };
    let fetch = |connection: CallConnection| {
        let http = http.clone();
        async move {
            super::fetch_with_echo(
                &http,
                &MockFs::new(),
                &FsBoundary::default(),
                &args(serde_json::json!({ "connection": "api", "path": "/me", "mode": "raw" })),
                JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
                (
                    None,
                    &RequestSecrets::default(),
                    Some(&connection),
                    &MockClock::new(),
                ),
            )
            .await
        }
    };
    let (masked, warning) = fetch(bound(false)).await;
    let released = format!("{:?}", masked.expect("released, masked"));
    assert!(
        !released.contains(TOKEN) && !released.contains(b64),
        "{released}"
    );
    assert!(
        released.contains("***") && released.contains("\\\"id\\\":7"),
        "{released}"
    );
    let warning = warning.expect("the echo is reported");
    assert!(
        warning.contains("connection `api`") && !warning.contains(TOKEN),
        "{warning}"
    );
    let (refused, _) = fetch(bound(true)).await;
    let refused = refused.expect_err("on_echo: fail refuses the response");
    assert_eq!(refused.code, "NIKA-SEC-019", "{refused:?}");
    assert!(!refused.message.contains(TOKEN), "{refused:?}");
}

/// A host the transport withheld (it held one of the run's secrets) is never named: both refusals
/// say « another origin » and print no host; a host it kept is named.
#[test]
fn a_withheld_redirect_host_is_never_named_in_the_failure() {
    let withheld = [
        HttpError::ConnectionLeftOrigin {
            host: String::new(),
        },
        HttpError::RedirectWouldCarrySecret {
            host: String::new(),
            carrier: "the URL",
        },
    ];
    for error in withheld {
        let failure = super::net_security_failure(&error).expect("a security failure");
        assert!(
            failure.message.contains("another origin"),
            "{}",
            failure.message
        );
        assert!(!failure.message.contains("``"), "{}", failure.message);
    }
    let named = HttpError::ConnectionLeftOrigin {
        host: "evil.example".to_owned(),
    };
    let failure = super::net_security_failure(&named).expect("a security failure");
    assert!(
        failure.message.contains("`evil.example`"),
        "{}",
        failure.message
    );
    let kept = HttpError::ConnectionKeptHeader {
        header: "Host".to_owned(),
    };
    let failure = super::net_security_failure(&kept).expect("a security failure");
    assert_eq!(failure.code, "NIKA-SEC-018", "{}", failure.message);
}
