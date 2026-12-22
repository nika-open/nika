// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the bytes of an answer are, before a mode reads them (#2430 · #2540): a body that is no
//! text is refused by name instead of read as characters, text is decoded in the charset it was
//! written in, and what a page or a text gave before is unchanged.

use nika_kernel_mock::{MockFs, MockHttp};
use serde_json::{Value, json};

use super::*;

const PDF: &[u8] = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n1 0 obj";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

async fn fetch(http: &MockHttp, args: &Args) -> BuiltinOutcome {
    super::fetch(http, &MockFs::new(), &FsBoundary::unbounded(), args).await
}

/// One GET of a 200 with this body and `Content-Type`.
async fn read(content_type: Option<&str>, body: &[u8], mode: &str) -> BuiltinOutcome {
    let headers: Vec<(&str, &str)> = (content_type.into_iter())
        .map(|value| ("Content-Type", value))
        .collect();
    let mut call = json!({ "url": "https://x.test/file", "mode": mode });
    if mode == "jq" {
        call["jq"] = json!(".");
    }
    fetch(
        &MockHttp::new().enqueue_ok_with_headers(200, headers, body.to_vec()),
        call.as_object().expect("test args"),
    )
    .await
}

#[tokio::test]
async fn a_page_mode_refuses_a_body_that_is_no_text() {
    for mode in ["markdown", "article", "text"] {
        for (content_type, body, what) in [
            (
                Some("application/pdf"),
                PDF,
                "a PDF document, served as `application/pdf`",
            ),
            (Some("image/png"), PNG, "a PNG image, served as `image/png`"),
            (Some("text/html"), PNG, "a PNG image, served as `text/html`"),
            (None, PDF, "a PDF document, served with no content type"),
            (
                Some("application/octet-stream"),
                b"ab\0\x01\x02cd",
                "binary data",
            ),
            (Some("text/html"), b"\x1f\x8b\x08\0\0", "a gzip archive"),
        ] {
            let refused = read(content_type, body, mode).await.expect_err("no text");
            assert_eq!(refused.code, "NIKA-BUILTIN-FETCH-001");
            assert_eq!(refused.failure, Some(RequestFailure::Extract));
            assert!(!refused.transient);
            for said in [
                what,
                &format!("`mode: {mode}`"),
                "`mode: metadata`",
                "`method: HEAD`",
            ] {
                assert!(
                    refused.message.contains(said),
                    "{said}: {}",
                    refused.message
                );
            }
        }
    }
}

/// `mode: metadata` is what keeps the status and the hops of a chain that ends on a file, and an
/// answer with no body holds nothing to refuse.
#[tokio::test]
async fn metadata_and_an_empty_body_keep_their_answer() {
    let metadata = read(Some("application/pdf"), PDF, "metadata").await;
    assert_eq!(metadata.expect("ok"), json!({"og": {}, "twitter": {}}));
    let empty = read(Some("application/pdf"), b"", "markdown").await;
    assert_eq!(empty.expect("ok"), "");
}

/// #2540 · the refusal of a binary body in `raw` or `jq` names the two calls that keep the answer.
#[tokio::test]
async fn a_strict_mode_names_what_keeps_the_answer() {
    for mode in ["raw", "jq"] {
        let refused = read(Some("application/pdf"), PDF, mode)
            .await
            .expect_err("no text");
        assert_eq!(refused.failure, Some(RequestFailure::Extract));
        for said in ["not valid UTF-8", "`mode: metadata`", "`method: HEAD`"] {
            assert!(
                refused.message.contains(said),
                "{said}: {}",
                refused.message
            );
        }
    }
}

/// A CSV or a JSONL under a type that names no text comes back as served; a page under one, or
/// text that opens as markup, is still read as a page.
#[tokio::test]
async fn text_under_a_type_that_names_none_comes_back_as_served() {
    let csv = "name,amount\nA_1,10\nB *2*,20\n";
    for content_type in [
        "application/octet-stream",
        "binary/octet-stream",
        "application/vnd.ms-excel",
        "application/jsonl; charset=utf-8",
        "audio/x-mpegurl",
    ] {
        for mode in ["markdown", "text"] {
            let out = read(Some(content_type), csv.as_bytes(), mode).await;
            assert_eq!(out.expect("ok"), csv, "{content_type} {mode}");
        }
    }
    let page = b"\n<section><h1>T</h1><p>a <b>b</b></p></section>";
    for content_type in ["application/octet-stream", "image/svg+xml", "x/y"] {
        let out = read(Some(content_type), page, "markdown").await;
        assert_eq!(out.expect("ok"), "# T\n\na **b**", "{content_type}");
    }
}

/// A byte order mark is no part of what a body opens with: a page behind one is a page under a type
/// that names none, and a text behind one is a text, in either width.
#[tokio::test]
async fn a_byte_order_mark_hides_neither_a_page_nor_a_text() {
    let page = "\u{feff}<!doctype html><h1>T</h1><p>a <b>b</b></p>";
    let csv = "\u{feff}name,amount\nA_1,10\n";
    let wide = |text: &str, bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
        text.encode_utf16().flat_map(bytes).collect()
    };
    for content_type in ["application/octet-stream", "binary/octet-stream"] {
        for body in [
            page.as_bytes().to_vec(),
            wide(page, u16::to_le_bytes),
            wide(page, u16::to_be_bytes),
        ] {
            let out = read(Some(content_type), &body, "markdown").await;
            assert_eq!(out.expect("ok"), "# T\n\na **b**", "{content_type}");
        }
        for body in [
            csv.as_bytes().to_vec(),
            wide(csv, u16::to_le_bytes),
            wide(csv, u16::to_be_bytes),
        ] {
            let out = read(Some(content_type), &body, "markdown").await;
            assert_eq!(out.expect("ok"), "name,amount\nA_1,10\n", "{content_type}");
        }
    }
}

/// A text holds what it holds: under a type that names text, separators, an end-of-file mark and a
/// closing zero come back as served, however short it is; and a short page keeps its stray byte.
#[tokio::test]
async fn a_control_byte_makes_a_short_text_no_binary() {
    for text in [
        "23.5\0",
        "a\u{1f}b\u{1e}c\u{1f}d\u{1e}",
        "hello\u{1a}",
        "\u{1e}{\"a\":1}\n\u{1e}{\"a\":2}\n",
        "8=FIX.4.2\u{1}35=0\u{1}10=161\u{1}",
    ] {
        for content_type in ["text/plain", "application/json"] {
            for mode in ["markdown", "article", "text"] {
                let out = read(Some(content_type), text.as_bytes(), mode).await;
                assert_eq!(out.expect("ok"), text, "{text:?} {content_type} {mode}");
            }
        }
    }
    for content_type in [Some("text/html"), None] {
        let out = read(content_type, b"<p>a\x01b</p>", "markdown").await;
        assert_eq!(out.expect("ok"), "a\u{1}b", "{content_type:?}");
    }
    let records = "\u{1e}{\"a\":1}\n\u{1e}{\"a\":2}\n";
    let out = read(Some("application/json-seq"), records.as_bytes(), "markdown").await;
    assert_eq!(out.expect("ok"), records);
    let digest = b"\x9f\x86\xd0\x81\x88\x4c\x7d\x65\x9a\x2f\xea\xa0\xc5\x5a\x01\x5a";
    let refused = read(Some("application/octet-stream"), digest, "markdown").await;
    assert_eq!(refused.expect_err("no text").code, "NIKA-BUILTIN-FETCH-001");
}

/// A page that declares no charset and is no UTF-8 is windows-1252, as a browser reads it; one
/// that is UTF-8 but for a broken byte stays UTF-8.
#[tokio::test]
async fn an_undeclared_legacy_page_is_read_as_windows_1252() {
    let out = read(Some("text/html"), b"<p>caf\xe9 \x93no\x94</p>", "markdown").await;
    assert_eq!(out.expect("ok"), "caf\u{e9} \u{201c}no\u{201d}");
    let mostly = "<p>caf\u{e9} \u{e0} la ".as_bytes().to_vec();
    let mostly = [mostly.as_slice(), b"cr\xe8me</p>"].concat();
    let out = read(Some("text/html"), &mostly, "markdown").await;
    assert_eq!(out.expect("ok"), "caf\u{e9} \u{e0} la cr\u{fffd}me");
}

/// A feed whose charset only `Content-Type` names keeps its accents; one that names its own, or
/// is UTF-8 whatever the server announces, is read as before.
#[tokio::test]
async fn a_feed_is_read_in_the_charset_its_answer_declares() {
    let rss = |prolog: &str, title: &[u8]| {
        let mut body = prolog.as_bytes().to_vec();
        body.extend_from_slice(b"<rss version=\"2.0\"><channel><title>");
        body.extend_from_slice(title);
        body.extend_from_slice(b"</title><item><title>x</title></item></channel></rss>");
        body
    };
    for (content_type, prolog, title) in [
        (
            "application/rss+xml; charset=ISO-8859-1",
            "<?xml version=\"1.0\"?>",
            &b"Caf\xe9"[..],
        ),
        ("text/xml; charset=windows-1252", "", b"Caf\xe9"),
        (
            "text/xml; charset=utf-8",
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>",
            b"Caf\xe9",
        ),
        (
            "text/xml; charset=iso-8859-1",
            "<?xml version=\"1.0\"?>",
            "Caf\u{e9}".as_bytes(),
        ),
        (
            "text/xml",
            "<?xml version=\"1.0\"?>",
            "Caf\u{e9}".as_bytes(),
        ),
    ] {
        let out = read(Some(content_type), &rss(prolog, title), "feed")
            .await
            .expect("ok");
        assert_eq!(out["title"], "Caf\u{e9}", "{content_type} {prolog}");
        assert_eq!(out["items"][0]["title"], "x");
    }
}

#[tokio::test]
async fn jq_reads_a_json_that_starts_with_a_byte_order_mark() {
    let out = read(Some("application/json"), b"\xef\xbb\xbf{\"a\": 1}", "jq").await;
    assert_eq!(out.expect("ok"), json!({"a": 1}));
}

/// #2431 · a `jq:` program that gives no value or several is the fetch's own failure, as the text
/// says. One that raises an error keeps the jq engine's code, which a `retry.on_codes` that polls
/// a server names, and so does one the engine refuses, before it runs or as it compiles.
#[tokio::test]
async fn a_jq_that_does_not_give_one_value_is_a_fetch_failure() {
    let fetch_s = ("NIKA-BUILTIN-FETCH-001", Some(RequestFailure::Extract));
    let engine_s = ("NIKA-BUILTIN-JQ-001", None);
    for (program, whose) in [
        (".items[]", fetch_s),
        ("empty", fetch_s),
        ("error(\"still rendering\")", engine_s),
        ("error(\"the program emitted NO value\")", engine_s),
        (".items | tonumber", engine_s),
        (".items |", engine_s),
        ("nope(.)", engine_s),
        ("env", engine_s),
        (".[", engine_s),
    ] {
        let refused = fetch(
            &MockHttp::new().enqueue_ok(200, br#"{"items": [1, 2]}"#.to_vec()),
            json!({"url": "https://x.test/", "mode": "jq", "jq": program})
                .as_object()
                .expect("test args"),
        )
        .await
        .expect_err("not one value");
        assert_eq!(
            (refused.code, refused.failure),
            whose,
            "{program}: {}",
            refused.message
        );
    }
}

/// The languages a page announces in its head and the ones its `Link` header does are one list,
/// the header's first, each address once, under the keys the text gives.
#[tokio::test]
async fn metadata_lists_the_languages_of_the_header_and_of_the_head() {
    let out = fetch(
        &MockHttp::new().enqueue_ok_with_headers(
            200,
            [("Link", "</fr>; rel=alternate; hreflang=fr")],
            b"<head><link rel=alternate hreflang=fr href=/fr><link rel=alternate hreflang=de href=/de>"
                .to_vec(),
        ),
        json!({"url": "https://x.test/", "mode": "metadata"})
            .as_object()
            .expect("test args"),
    )
    .await
    .expect("ok");
    let read: Vec<(&Value, &Value)> = (out["alternates"].as_array().expect("a list").iter())
        .map(|entry| (&entry["hreflang"], &entry["href"]))
        .collect();
    assert_eq!(
        read,
        [
            (&json!("fr"), &json!("https://x.test/fr")),
            (&json!("de"), &json!("https://x.test/de")),
        ]
    );
}
