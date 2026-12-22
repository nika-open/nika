// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An extraction ends once its caller left.

#![allow(clippy::expect_used)]

use std::cell::Cell;
use std::rc::Rc;

use nika_extract::{
    ExtractMode, ExtractOptions, extract, feed_from_bytes, page_digest, while_wanted,
};

fn page() -> String {
    format!(
        "<article>{}</article>",
        "<p>some words of <b>prose</b></p>".repeat(20_000)
    )
}

/// Every mode that reads a page as HTML answers an error, never a value cut short, whenever the
/// caller leaves; and the next extraction on the thread is whole.
#[test]
fn an_extraction_nobody_waits_for_ends_with_an_error() {
    let body = page();
    for mode in [
        ExtractMode::Markdown,
        ExtractMode::Article,
        ExtractMode::Text,
        ExtractMode::Metadata,
        ExtractMode::Links,
    ] {
        for asks in [0, 10, 5_000] {
            let asked = Rc::new(Cell::new(0_u32));
            let count = Rc::clone(&asked);
            let read = while_wanted(
                move || {
                    count.set(count.get() + 1);
                    count.get() > asks
                },
                || extract(&body, mode, &ExtractOptions::new()),
            );
            let refusal = read.expect_err("the caller left").to_string();
            assert!(refusal.contains("stopped"), "{mode:?}: {refusal}");
        }
        assert!(
            extract(&body, mode, &ExtractOptions::new()).is_ok(),
            "{mode:?}"
        );
    }
    assert!(while_wanted(|| true, || page_digest(&body, None)).is_err());
    assert!(page_digest(&body, None).is_ok());
}

/// The caller leaving is asked for often enough that little is read after it.
#[test]
fn little_is_read_after_the_caller_left() {
    let body = page();
    let asked = Rc::new(Cell::new(0_u32));
    let count = Rc::clone(&asked);
    let read = while_wanted(
        move || {
            count.set(count.get() + 1);
            count.get() > 100
        },
        || extract(&body, ExtractMode::Markdown, &ExtractOptions::new()),
    );
    assert!(read.is_err());
    // The parse stopped at the hundred-and-first piece: what follows asks once and ends.
    assert!(asked.get() < 200, "{}", asked.get());
}

/// How many times an extraction asks, and what it gives when its caller leaves after `asks`.
fn asking(body: &str, mode: ExtractMode, asks: u32) -> (u32, Result<serde_json::Value, String>) {
    let asked = Rc::new(Cell::new(0_u32));
    let count = Rc::clone(&asked);
    let mut opts = ExtractOptions::new();
    opts.selector = Some("h2 > p");
    opts.base_url = Some("https://example.com/");
    let read = while_wanted(
        move || {
            count.set(count.get() + 1);
            count.get() > asks
        },
        || extract(body, mode, &opts),
    );
    (asked.get(), read.map_err(|refusal| refusal.to_string()))
}

/// After the parse, the conversion asks at each element, and so do the search of a selector that
/// matches nothing and the reading of the links.
#[test]
fn the_caller_is_asked_for_after_the_parse_too() {
    let body = "<a href=x><b>words</b></a> <p>x</p>".repeat(20_000);
    let (parse, _) = asking(&body, ExtractMode::Text, u32::MAX);
    for mode in [
        ExtractMode::Markdown,
        ExtractMode::Selector,
        ExtractMode::Links,
    ] {
        let (all, read) = asking(&body, mode, u32::MAX);
        assert!(read.is_ok(), "{read:?}");
        assert!(all > parse + 15_000, "{mode:?}: {all} and {parse}");
        let (_, read) = asking(&body, mode, all - 10_000);
        assert!(read.is_err_and(|refusal| refusal.contains("stopped")));
    }
    // A selector nobody waits for ends there.
    let (all, _) = asking(&body, ExtractMode::Selector, u32::MAX);
    let (asked, _) = asking(&body, ExtractMode::Selector, all - 10_000);
    assert!(asked < all - 9_990, "{asked} of {all}");
}

/// A page that nests too deep is refused where it does, not once it is built.
#[test]
fn a_page_too_deep_is_refused_while_it_is_built() {
    // The first tag hides the others from the scan that comes before the parse.
    let body = format!("<p q=\"><title>\">{}", "<div>".repeat(200_000));
    for mode in [ExtractMode::Text, ExtractMode::Markdown] {
        let (asked, read) = asking(&body, mode, u32::MAX);
        assert!(read.is_err_and(|refusal| refusal.contains("2048-level cap")));
        assert!(asked < 2_000, "{mode:?}: {asked}");
    }
}

/// A crawl's digest asks at each image of the page, and a feed at each of its tags.
#[test]
fn a_digest_and_a_feed_are_read_for_a_caller() {
    let asks = |after: u32, read: &dyn Fn() -> Result<serde_json::Value, String>| {
        let asked = Rc::new(Cell::new(0_u32));
        let count = Rc::clone(&asked);
        let read = while_wanted(
            move || {
                count.set(count.get() + 1);
                count.get() > after
            },
            read,
        );
        (asked.get(), read)
    };
    let body = "<img src=/x.png>".repeat(20_000);
    let digest =
        || page_digest(&body, Some("https://example.com/")).map_err(|refusal| refusal.to_string());
    let (asked, read) = asks(u32::MAX, &digest);
    let images = read.expect("a digest")["images"].take();
    assert_eq!(images, serde_json::json!(["https://example.com/x.png"]));
    assert!(asked > 20_000, "{asked}");

    let feed = format!(
        "<feed xmlns=\"http://www.w3.org/2005/Atom\">{}</feed>",
        "<entry/>".repeat(9_000)
    );
    let feed = || feed_from_bytes(feed.as_bytes()).map_err(|refusal| refusal.to_string());
    let (asked, read) = asks(5_000, &feed);
    assert_eq!(asked, 5_001);
    assert!(read.is_err_and(|refusal| refusal.contains("stopped")));
    assert!(asks(u32::MAX, &feed).1.is_ok());
}
