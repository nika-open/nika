// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a crawl reads and what it says of a page it does not: a root that fails says why as a
//! single fetch does (#2431), the site's robots rules are read as RFC 9309 writes them, and a
//! page of another site or of no text is never listed as one of this site's (#2432).

use std::time::Duration;

use nika_kernel::HttpError;
use nika_kernel::http::{HttpPostDyn, RequestSecrets};
use nika_kernel_mock::{MockClock, MockFs, MockHttp};
use serde_json::{Value, json};

use super::*;

const ROOT: &str = "https://acme.test/";

/// One crawl of [`ROOT`] as a run makes it, the task holding this `timeout:`.
async fn crawl<H: HttpGetDyn + HttpPostDyn>(
    http: &H,
    traverse: Value,
    timeout: Option<Duration>,
) -> BuiltinOutcome {
    crate::net::fetch_with_clock(
        http,
        &MockFs::new(),
        &crate::permits::FsBoundary::unbounded(),
        json!({ "url": ROOT, "traverse": traverse })
            .as_object()
            .expect("test args"),
        nika_cap::JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (timeout, &RequestSecrets::default(), None, &MockClock::new()),
    )
    .await
}

/// A page that links to `links`.
fn page(links: &[&str]) -> Vec<u8> {
    let anchors: Vec<String> = (links.iter())
        .map(|link| format!("<a href=\"{link}\">x</a>"))
        .collect();
    format!("<title>P</title>{}", anchors.concat()).into_bytes()
}

/// The paths the crawl asked for, in order.
fn asked(http: &MockHttp) -> Vec<String> {
    (http.sent_requests().iter())
        .map(|request| request.url.replacen("https://acme.test", "", 1))
        .collect()
}

#[tokio::test]
async fn a_root_that_did_not_answer_is_transient_as_a_single_fetch_is() {
    let reset = || HttpError::Connection {
        reason: "connection reset".to_owned(),
    };
    let looped = || HttpError::RedirectLoop {
        first: 0,
        hops: Vec::new(),
    };
    for (error, failure, transient) in [
        (reset(), RequestFailure::Connect, true),
        (looped(), RequestFailure::Loop, false),
    ] {
        let failed = crawl(
            &MockHttp::new().enqueue_err(error),
            json!({ "max_pages": 1, "respect_robots": false }),
            None,
        )
        .await
        .expect_err("no page");
        assert_eq!(
            (failed.failure, failed.transient),
            (Some(failure), transient),
            "{}",
            failed.message
        );
    }
}

#[tokio::test]
async fn every_request_of_a_crawl_has_the_task_s_time() {
    let http = MockHttp::new()
        .enqueue_ok(404, Vec::new())
        .enqueue_ok(200, page(&["/a"]))
        .enqueue_ok(200, page(&[]));
    let minute = Duration::from_secs(60);
    crawl(&http, json!({ "max_pages": 5 }), Some(minute))
        .await
        .expect("a crawl");
    let given: Vec<Option<Duration>> = (http.sent_requests().iter())
        .map(|request| request.timeout)
        .collect();
    assert_eq!(given, [Some(minute); 3]);
}

/// The rules of a site, whole: what the crawl then asks for is what they let it read.
#[tokio::test]
async fn a_crawl_reads_a_site_s_rules_as_written() {
    let links = [
        "/private/x",
        "/private/open/y",
        "/search?q=1",
        "/search",
        "/doc.pdf",
        "/doc.pdf?v=2",
        "/public",
    ];
    for (rules, read) in [
        (
            "User-agent: *\n\nDisallow: /private\n",
            &[
                "/search?q=1",
                "/search",
                "/doc.pdf",
                "/doc.pdf?v=2",
                "/public",
            ][..],
        ),
        (
            "\u{feff}User-agent: *\nDisallow: /private\nAllow: /private/open/\n",
            &[
                "/private/open/y",
                "/search?q=1",
                "/search",
                "/doc.pdf",
                "/doc.pdf?v=2",
                "/public",
            ],
        ),
        (
            "User-agent: *\nDisallow: /*.pdf$\nDisallow: /search?q=\nDisallow: /pri*open\n",
            &["/private/x", "/search", "/doc.pdf?v=2", "/public"],
        ),
    ] {
        let mut http = MockHttp::new()
            .enqueue_ok(200, rules)
            .enqueue_ok(200, page(&links));
        for _ in read {
            http = http.enqueue_ok(200, page(&[]));
        }
        crawl(&http, json!({ "max_pages": 25 }), None)
            .await
            .expect("a crawl");
        let asked = asked(&http);
        assert_eq!(asked[..2], ["/robots.txt", "/"], "{rules:?}");
        assert_eq!(asked[2..], *read, "{rules:?}");
    }
}

/// A link of this site that leads to another one, or to an address its rules keep closed, is an
/// entry that says so: what was read there is not listed as this site's.
#[tokio::test]
async fn a_link_that_leads_away_is_not_read_as_this_site_s_page() {
    let http = MockHttp::new()
        .enqueue_ok(200, "User-agent: *\nDisallow: /private\n")
        .enqueue_ok(200, page(&["/out", "/in", "/old"]))
        .enqueue_ok_final_url(
            200,
            b"<title>Other</title><a href=\"/more\">x</a> words".to_vec(),
            "https://user:pw@other.test/landing?k=1",
        )
        .enqueue_ok_final_url(200, page(&[]), "https://acme.test/private/x")
        .enqueue_ok_final_url(200, page(&["/new"]), "https://acme.test/moved/")
        .enqueue_ok(200, page(&[]));
    let out = crawl(&http, json!({ "max_pages": 25 }), None)
        .await
        .expect("a crawl");
    assert_eq!(
        out["pages"][1],
        json!({
            "url": "https://acme.test/out",
            "status": 200,
            "error": "leads to another origin, `https://other.test/landing?k=1`: a crawl reads \
                      the pages of its own",
        })
    );
    assert_eq!(
        out["pages"][2],
        json!({
            "url": "https://acme.test/in",
            "status": 200,
            "error": "leads to `https://acme.test/private/x`, which robots.txt disallows",
        })
    );
    // A page that moved within the site is read as before, and its links are followed.
    assert_eq!(out["pages"][3]["title"], "P");
    assert_eq!(out["pages"][3]["url"], "https://acme.test/old");
    assert_eq!(out["pages"][4]["url"], "https://acme.test/new");
    assert_eq!(out["page_count"], 5);
}

/// An address whose rules cost more to judge than the crawl has left is not read, and the entry
/// says that, never that the site closes it; a root nobody judged is refused in the same words.
#[tokio::test]
async fn an_address_nobody_judged_is_not_said_to_be_closed() {
    let rules: Vec<String> = (0..4096)
        .map(|i| format!("Disallow: /*{i}*x*y*z\n"))
        .collect();
    let rules = format!("User-agent: *\n{}", rules.concat());
    let long = format!("/{}", "a".repeat(80_000));
    let http = MockHttp::new()
        .enqueue_ok(200, rules)
        .enqueue_ok(200, page(&["/in", &long]))
        .enqueue_ok_final_url(200, page(&[]), "https://acme.test/moved");
    let out = crawl(&http, json!({ "max_pages": 25 }), None)
        .await
        .expect("a crawl");
    assert_eq!(asked(&http), ["/robots.txt", "/", "/in"]);
    assert_eq!(
        out["pages"][1],
        json!({
            "url": "https://acme.test/in",
            "status": 200,
            "error": "leads to `https://acme.test/moved`, which was not judged: the rules of \
                      robots.txt cost more to read than one crawl may spend",
        })
    );

    let costly = format!("User-agent: *\nDisallow: /{}\n", "*".repeat(500_000));
    let root = format!("{ROOT}{}", "a".repeat(3_000));
    let refused = crate::net::fetch_with_clock(
        &MockHttp::new().enqueue_ok(200, costly),
        &MockFs::new(),
        &crate::permits::FsBoundary::unbounded(),
        json!({ "url": root, "traverse": { "max_pages": 1 } })
            .as_object()
            .expect("test args"),
        nika_cap::JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (None, &RequestSecrets::default(), None, &MockClock::new()),
    )
    .await
    .expect_err("nothing to crawl");
    assert!(
        refused.message.contains("cost more to read") && !refused.message.contains("disallows"),
        "{}",
        refused.message
    );
}

/// A linked program is an entry that says so, never its source as a page's words, wherever the
/// link's own address led; a page a `.php` address serves is a page.
#[tokio::test]
async fn a_linked_program_is_no_page() {
    let script = [("Content-Type", "application/javascript")];
    let source = b"document.title = 1;".to_vec();
    let http = MockHttp::new()
        .enqueue_ok(200, page(&["/app.js", "/latest", "/index.php"]))
        .enqueue_ok_with_headers(200, script, source)
        .enqueue_ok_final_url(200, b"#!/bin/sh".to_vec(), "https://acme.test/install.sh")
        .enqueue_ok_with_headers(200, [("Content-Type", "text/html")], page(&[]));
    let spec = json!({ "max_pages": 5, "respect_robots": false });
    let out = crawl(&http, spec, None).await.expect("a crawl");
    for (at, path, extension) in [(1, "app.js", ".js"), (2, "latest", ".sh")] {
        assert_eq!(
            out["pages"][at],
            json!({
                "url": format!("https://acme.test/{path}"),
                "status": 200,
                "error": format!(
                    "no page: the address names a program (script/interpreter class · \
                     `{extension}`) and the answer is not served as HTML"
                ),
            })
        );
    }
    assert_eq!(out["pages"][3]["title"], "P");
}

/// A linked PDF is an entry that names it, never its bytes as a page's words; a root that is one
/// is a failure, as it is for a single fetch.
#[tokio::test]
async fn a_file_that_holds_no_text_is_no_page() {
    let pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n1 0 obj".to_vec();
    let http = MockHttp::new()
        .enqueue_ok(200, page(&["/doc.pdf", "/a"]))
        .enqueue_ok_with_headers(200, [("Content-Type", "application/pdf")], pdf.clone())
        .enqueue_ok(200, page(&[]));
    let alone = json!({ "max_pages": 5, "respect_robots": false });
    let out = crawl(&http, alone.clone(), None).await.expect("a crawl");
    assert_eq!(
        out["pages"][1],
        json!({
            "url": "https://acme.test/doc.pdf",
            "status": 200,
            "error": "no page: the answer is a PDF document, served as `application/pdf`",
        })
    );
    assert_eq!(out["pages"][2]["title"], "P");
    let refused = crawl(&MockHttp::new().enqueue_ok(200, pdf), alone, None)
        .await
        .expect_err("no page");
    assert_eq!(
        (refused.code, refused.failure, refused.transient),
        (C, Some(RequestFailure::Extract), false)
    );
    assert!(
        refused.message.contains("a PDF document"),
        "{}",
        refused.message
    );
}
