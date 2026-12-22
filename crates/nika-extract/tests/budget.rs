// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What reading a page may cost: the tree of a page is counted while it is built, its Markdown
//! is capped against its size, and an extraction ends once nobody waits for it. An ordinary large
//! page is never refused, and keeps its bytes.

#![allow(clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use nika_extract::{ExtractMode, ExtractOptions, extract, feed_from_bytes, page_digest};

/// Every mode that reads a page as HTML.
const HTML_MODES: [ExtractMode; 6] = [
    ExtractMode::Markdown,
    ExtractMode::Article,
    ExtractMode::Text,
    ExtractMode::Selector,
    ExtractMode::Metadata,
    ExtractMode::Links,
];

/// A refusal comes long before this, on a slow machine in a debug build too.
const SOON: Duration = Duration::from_secs(20);

/// `count` pieces of a page, one after the other.
fn each(count: usize, piece: impl Fn(usize) -> String) -> String {
    (0..count).map(piece).collect::<Vec<_>>().concat()
}

fn read(body: &str, mode: ExtractMode) -> Result<serde_json::Value, String> {
    let mut opts = ExtractOptions::new();
    opts.selector = Some("p");
    opts.base_url = Some("https://example.com/");
    extract(body, mode, &opts).map_err(|refusal| refusal.to_string())
}

fn text(body: &str, mode: ExtractMode) -> String {
    match read(body, mode) {
        Ok(serde_json::Value::String(text)) => text,
        other => panic!(
            "{mode:?}: {}",
            format!("{other:?}").chars().take(300).collect::<String>()
        ),
    }
}

/// The refusal of every one of these modes, which comes soon.
fn refused(body: &str, modes: &[ExtractMode]) -> Vec<String> {
    let start = Instant::now();
    let refusals = modes
        .iter()
        .map(|mode| read(body, *mode).expect_err("a refused page"))
        .collect();
    assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
    refusals
}

/// A page whose tree would be far larger than the page is refused by every mode, which names a
/// way to have it.
#[test]
fn a_page_whose_markup_multiplies_is_refused() {
    let open = each(700, |at| format!("<b i={at}>"));
    let body = format!("<p>{open}</p>{}", "<p>x".repeat(1_100));
    for refusal in refused(&body, &HTML_MODES) {
        assert!(refusal.contains("build far more"), "{refusal}");
        assert!(refusal.contains("mode: raw"), "{refusal}");
        assert!(refusal.contains(&body.len().to_string()), "{refusal}");
    }
    assert!(page_digest(&body, None).is_err());
}

/// The same when the attributes are what would grow.
#[test]
fn a_page_whose_attributes_multiply_is_refused() {
    let body = format!(
        "<p><a href=/{}></p>{}",
        "y".repeat(31_000),
        "<p>x".repeat(7_700)
    );
    for refusal in refused(&body, &HTML_MODES) {
        assert!(refusal.contains("build far more"), "{refusal}");
        assert!(refusal.contains("mode: raw"), "{refusal}");
    }
}

/// The depth of a page is the depth of its tree: a page that nests too deep is refused however
/// its first tags are written.
#[test]
fn a_page_that_nests_too_deep_is_refused_however_it_starts() {
    let nested = "<div>".repeat(20_000);
    for start in [
        "",
        "<p q=\"><title>\">",
        "<title_x>",
        "<!-- --!>",
        "<script><!--<script></script><title></script>",
    ] {
        for refusal in refused(&format!("{start}{nested}x"), &HTML_MODES) {
            assert!(refusal.contains("2048-level cap"), "{start}: {refusal}");
        }
    }
}

/// A page just under the cap is converted whatever nests, from a thread of any stack.
#[test]
fn a_page_at_the_nesting_cap_is_converted() {
    for (block, times) in [
        ("<div>", 2_040),
        ("<blockquote>", 2_040),
        ("<b>", 2_040),
        ("<em>", 2_040),
        ("<section>", 2_040),
        ("<custom-tag>", 2_040),
        ("<span>", 2_040),
        ("<ul><li>", 1_020),
        ("<table><tr><td>", 510),
    ] {
        let body = format!("{}word", block.repeat(times));
        let read = text(&body, ExtractMode::Markdown);
        assert!(read.contains("word"), "{block}: {read:.80}");
    }
}

/// The article of a page made to be costly to find is still found, and soon.
#[test]
fn the_article_of_a_page_built_against_it_is_found_soon() {
    let start = Instant::now();
    for (blocks, inside) in [
        ("<div>".repeat(2_040), "word".to_owned()),
        ("<ul><li>".repeat(1_020), "word".to_owned()),
        ("<div>".repeat(300), "<b>word</b> ".repeat(5_000)),
        (
            "<div>".repeat(100),
            "<p>some words of text</p>".repeat(5_000),
        ),
        (
            "<div><p class=comment hidden>,,,,,,,,,,,</p>".repeat(600),
            "word ".repeat(2_000),
        ),
    ] {
        let read = text(&format!("{blocks}{inside}"), ExtractMode::Article);
        assert!(read.contains("word"), "{read:.80}");
    }
    assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
}

/// The words of an ordinary comment.
const COMMENT: &str =
    "A sentence of an ordinary comment, with a comma and a <a href=\"/u/1\">link</a>. ";

/// Deep pages that sites serve keep their article: a thread of replies thirty deep, a page laid
/// out by tables inside tables, fonts never closed, and one deep place in a long page.
#[test]
fn a_deep_page_of_a_site_keeps_its_article() {
    let reply = |at: usize| {
        format!(
            "<div class=\"comment\"><div><div><div><p>Reply {at}. {}</p>",
            COMMENT.repeat(3)
        )
    };
    let thread = each(34, |of| {
        each(30, |at| reply(of * 30 + at)) + &"</div>".repeat(120)
    });
    let tables = "<table><tr><td>".repeat(40)
        + &each(500, |at| {
            format!("<p>Reply {at}. {}</p>", COMMENT.repeat(3))
        })
        + &"</table>".repeat(40);
    let fonts = each(300, |at| {
        format!(
            "<p><font size={} color=\"#{at:06x}\">Reply {at}. {COMMENT}",
            at % 7
        )
    });
    let deep_place = each(1_000, |at| {
        format!(
            "<div><section><div><p>Reply {at}. {}</p></div></section></div>",
            COMMENT.repeat(3)
        )
    }) + &"<div>".repeat(250);
    for (page, replies) in [
        (thread, 1_020),
        (tables, 500),
        (fonts, 300),
        (deep_place, 1_000),
    ] {
        let read = text(&format!("<h1>Thread</h1>{page}"), ExtractMode::Article);
        let kept = (0..replies).filter(|at| read.contains(&format!("Reply {at}. A")));
        assert_eq!(kept.count(), replies);
    }
}

/// Nested elements that hold too many attributes are refused in an article alone: it gives them
/// all to one.
#[test]
fn nested_elements_with_too_many_attributes_are_refused_as_an_article() {
    let nested = each(400, |level| {
        format!("<div {}>", each(100, |at| format!("a{level}-{at} ")))
    });
    let body = format!("{nested}<p>{}</p>", COMMENT.repeat(5));
    for refusal in refused(&body, &[ExtractMode::Article]) {
        assert!(refusal.contains("too many attributes"), "{refusal}");
        assert!(refusal.contains("mode: markdown"), "{refusal}");
    }
    for mode in [ExtractMode::Markdown, ExtractMode::Text] {
        assert!(text(&body, mode).contains("ordinary comment"), "{mode:?}");
    }
}

/// An address longer than any site has is not what the others are written against, whoever gives
/// it; a long one that a site could have is.
#[test]
fn a_base_longer_than_any_site_has_is_not_used() {
    let few = each(12, |at| {
        format!("<p>Words of paragraph {at}, and <a href=n{at}>a note</a>, with a comma.</p>")
    });
    for (length, base) in [
        (20_000, "https://example.com/".to_owned()),
        (7_000, format!("https://h.example/{}/", "y".repeat(7_000))),
    ] {
        let body = format!(
            "<base href=\"https://h.example/{}/\"><link rel=canonical href=c>{few}",
            "y".repeat(length)
        );
        let links = read(&body, ExtractMode::Links).expect("links");
        assert_eq!(links[11], format!("{base}n11"));
        assert_eq!(
            read(&body, ExtractMode::Metadata).expect("metadata")["canonical"],
            format!("{base}c")
        );
        let article = text(&body, ExtractMode::Article);
        assert!(article.contains(&format!("[a note]({base}n11)")));
    }
    let long = format!("https://example.com/{}/", "y".repeat(20_000));
    let mut opts = ExtractOptions::new();
    opts.base_url = Some(&long);
    let body = format!("{few}<a href=https://h.example/>whole</a><img src=i.png>");
    let links = extract(&body, ExtractMode::Links, &opts).expect("links");
    assert_eq!(links, serde_json::json!(["https://h.example/"]));
    let article = extract(&body, ExtractMode::Article, &opts).expect("an article");
    assert!(article.as_str().is_some_and(|read| read.contains("(n11)")));
    let digest = page_digest(&body, Some(&long)).expect("a digest");
    assert_eq!(digest["images"], serde_json::json!([]));
}

/// The addresses of a page and its title are not read again whole for each link and each heading.
#[test]
fn a_long_base_or_a_long_title_costs_once() {
    let start = Instant::now();
    let links = "<a href=x>l</a>".repeat(10_000);
    let body = format!(
        "<base href=\"http://h.example/{}/\">{links}",
        "y".repeat(200_000)
    );
    assert_eq!(
        read(&body, ExtractMode::Links),
        Ok(serde_json::json!(["https://example.com/x"]))
    );
    assert!(page_digest(&body, Some("https://example.com/")).is_ok());
    let title = "title ".repeat(10_000);
    let prose = "<p>Words of an ordinary paragraph, with commas, and more of them, still.</p>";
    let headings = "<h2>zq</h2>".repeat(4_000);
    for head in [
        format!("<title>{title}</title>"),
        format!("<meta property=og:title content=\"{title}\"><body><h1>{title}</h1>"),
        format!(
            "<script type=application/ld+json>{{\"@context\":\"https://schema.org\",\
             \"@type\":\"Article\",\"headline\":\"{title}\"}}</script>"
        ),
    ] {
        let page = format!("{head}{}{headings}{}", prose.repeat(5), prose.repeat(5));
        assert!(text(&page, ExtractMode::Article).contains("ordinary paragraph"));
    }
    assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
}

/// Blank lines that every element after them makes read again are refused past the page's size,
/// and the ones a listing has are kept.
#[test]
fn too_many_blank_lines_before_too_many_elements_are_refused() {
    let blank = "\n".repeat(100_000);
    for (open, element) in [
        ("<pre>", "<wbr>"),
        ("<pre>", "<u></u>"),
        ("<code>", "<span></span>"),
    ] {
        let body = format!("{open}x{blank}{}", element.repeat(20_000));
        for refusal in refused(&body, &[ExtractMode::Markdown]) {
            assert!(refusal.contains("blank lines"), "{refusal}");
            assert!(refusal.contains("mode: text"), "{refusal}");
        }
    }
    let listing = format!(
        "<pre>{}</pre>",
        "line<wbr>\n\n\n<b>next</b>\n".repeat(20_000)
    );
    let read = text(&listing, ExtractMode::Markdown);
    assert_eq!(read.matches("next").count(), 20_000);
    let spaced = format!("x{blank}{}", "<img src=a.png>\n".repeat(20_000));
    assert_eq!(
        text(&spaced, ExtractMode::Markdown)
            .matches("a.png")
            .count(),
        20_000
    );
}

/// A page whose parser would search its siblings again and again is refused as Markdown.
#[test]
fn a_page_whose_parser_moves_too_much_is_refused() {
    let body = format!("<table>{}", "<br>".repeat(40_000));
    for refusal in refused(&body, &[ExtractMode::Markdown]) {
        assert!(refusal.contains("build far more"), "{refusal}");
    }
}

/// A feed that would take far more than it holds is refused, and an ordinary one is whole, the
/// addresses of its items written against their `xml:base`.
#[test]
fn a_feed_that_would_take_far_more_than_it_holds_is_refused() {
    let atom = |base: &str, inside: &str| {
        format!("<feed xmlns=\"http://www.w3.org/2005/Atom\" xml:base=\"{base}\">{inside}</feed>")
    };
    let long = format!("http://h.example/{}/", "y".repeat(400_000));
    let near = format!("http://h.example/{}/", "y".repeat(8_000));
    let alone = format!("http://h.example/{}/", "y".repeat(9_000));
    let nested = each(3_000, |at| format!("<a xml:base=\"b{at}/\">")) + &"</a>".repeat(3_000);
    let entry = "<entry><link href=x /></entry>";
    let attributes = each(5_000, |at| format!(" a{at}=\"\""));
    let start = Instant::now();
    for (feed, says) in [
        (atom(&long, &entry.repeat(9_000)), "`xml:base`"),
        (atom(&alone, entry), "`xml:base`"),
        (atom(&near, &entry.repeat(9_000)), "`xml:base`"),
        (atom("http://h.example/", &nested), "`xml:base`"),
        (
            atom("http://h.example/", &"<entry/>".repeat(500_001)),
            "4000000 elements",
        ),
        (
            format!("{{\"items\":[{}", "{},".repeat(500_001)),
            "4000000 elements",
        ),
        (
            atom("http://h.example/", &format!("<a{attributes}/>")),
            "4096 attributes",
        ),
    ] {
        let refusal = feed_from_bytes(feed.as_bytes())
            .expect_err("refused")
            .to_string();
        assert!(refusal.contains(says), "{refusal}");
        assert!(refusal.contains("mode: raw"), "{refusal}");
    }
    assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
    let entries = each(20_000, |at| {
        format!(
            "<entry xml:base=\"posts/\"><id>{at}</id><title>Post {at}</title>\
             <link href=\"{at}.html\"/><updated>2026-01-01T00:00:00Z</updated></entry>"
        )
    });
    let read = feed_from_bytes(atom("http://h.example/blog/", &entries).as_bytes());
    let items = read.expect("a feed")["items"].take();
    assert_eq!(items.as_array().map(Vec::len), Some(20_000));
    assert_eq!(
        items[19_999]["link"],
        "http://h.example/blog/posts/19999.html"
    );
}

/// Finding the article reads what a `<noscript>` holds as markup, where the other modes read text:
/// it is held to the same bounds there.
#[test]
fn what_a_noscript_holds_is_held_to_the_bounds_in_an_article() {
    let opened = each(700, |at| format!("<b i={at}>"));
    let attributes = each(40_000, |at| format!("a{at} "));
    for inside in [
        format!("<p>{opened}</p>{}", "<p>x".repeat(1_100)),
        format!("{}x", "<div>".repeat(3_000)),
        format!("<p {attributes}>x"),
    ] {
        let body = format!("word<noscript>{inside}</noscript>");
        refused(&body, &[ExtractMode::Article]);
    }
    let body = "word<noscript><b>kept</b></noscript>";
    assert!(text(body, ExtractMode::Article).contains("word"));
}

/// An article is capped against its page, whatever its addresses are written against.
#[test]
fn an_article_gives_no_more_than_its_page_allows() {
    let base = format!("<base href=\"http://h.example/{}/\">", "y".repeat(8_000));
    let candidates = each(5_000, |at| format!("{at} 1x, "));
    for many in [
        each(2_400, |at| format!("<a href={at}>link</a> ")),
        each(2_400, |at| format!("<img src={at}.png>")),
        format!("<img srcset=\"{candidates}\">"),
    ] {
        for refusal in refused(&format!("{base}<p>words {many}"), &[ExtractMode::Article]) {
            assert!(refusal.contains("bytes"), "{refusal}");
            assert!(refusal.contains("mode: selector"), "{refusal}");
        }
    }
    let few = each(40, |at| {
        format!("<p>Words of paragraph {at}, and <a href=n{at}>a note</a>.</p>")
    });
    let read = text(&format!("{base}{few}"), ExtractMode::Article);
    assert_eq!(read.matches("a note").count(), 40);
}

/// Far more levels than real pages have, and the article is still found.
#[test]
fn a_deep_article_is_found() {
    let prose = each(40, |i| {
        format!("<p>Paragraph {i} of the article, with words enough.</p>")
    });
    let body = format!("{}{prose}", "<div>".repeat(200));
    let read = text(&body, ExtractMode::Article);
    assert!(
        read.contains("Paragraph 0 of") && read.contains("Paragraph 39 of"),
        "{read:.200}"
    );
}

/// A tag that holds too many attributes is refused, and so are too many given to one element by
/// several tags.
#[test]
fn a_tag_that_holds_too_many_attributes_is_refused() {
    let many = each(40_000, |at| format!("a{at} "));
    for start in ["<p ", "</p ", "<!-- --!><p ", "<p q=\"><title>\"><p "] {
        for refusal in refused(&format!("<p>{start}{many}>x"), &HTML_MODES) {
            assert!(refusal.contains("4096 attributes"), "{start}: {refusal}");
        }
    }
    let bodies = each(40_000, |at| format!("<body a{at}></body>"));
    for refusal in refused(&bodies, &HTML_MODES) {
        assert!(refusal.contains("mode: raw"), "{refusal}");
    }
}

/// What a page holds in its attributes and its scripts is not counted as attributes, and a long
/// run of one inline element is one element.
#[test]
fn long_attributes_scripts_and_runs_are_read() {
    let words = "a few <b>words</b> of a page's own data, ".repeat(5_000);
    let page = format!(
        "<p data-page=\"{words}\">kept</p><script>{}</script>",
        "if (a < b) { say('a few words'); }\n".repeat(5_000)
    );
    for mode in [ExtractMode::Markdown, ExtractMode::Text] {
        assert_eq!(text(&page, mode), "kept");
    }
    let run = format!("<p>{}</p>", "<b>ab</b>".repeat(100_000));
    let start = Instant::now();
    assert_eq!(
        text(&run, ExtractMode::Markdown),
        format!("**{}**", "ab".repeat(100_000))
    );
    assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
}

/// A page whose reading would cost out of proportion to its size is refused.
#[test]
fn a_page_too_costly_to_read_is_refused() {
    let body = format!("{}{}", "<div>".repeat(2_000), "<b>x</b>".repeat(125_000));
    for refusal in refused(&body, &[ExtractMode::Text, ExtractMode::Markdown]) {
        assert!(refusal.contains("nested"), "{refusal}");
        assert!(refusal.contains("mode: raw"), "{refusal}");
    }
}

/// A page whose Markdown passes the ceiling is refused, with the size and the two ways out.
#[test]
fn a_page_whose_markdown_passes_the_ceiling_is_refused() {
    for (block, times) in [("<blockquote>", 700), ("<ul><li>", 350)] {
        let body = format!("<article>{}{}", block.repeat(times), "x<br>".repeat(4_000));
        for refusal in refused(&body, &[ExtractMode::Markdown, ExtractMode::Article]) {
            assert!(refusal.contains("bytes"), "{refusal}");
            assert!(refusal.contains("mode: text"), "{refusal}");
            assert!(refusal.contains("mode: selector"), "{refusal}");
        }
        assert_eq!(text(&body, ExtractMode::Text).matches('x').count(), 4_000);
    }
}

/// The addresses of a page and its structured data have a ceiling too.
#[test]
fn a_page_whose_addresses_or_data_pass_the_ceiling_is_refused() {
    let base = format!("<base href=\"http://h.example/{}/\">", "y".repeat(8_000));
    let links = each(2_400, |at| format!("<a href={at}>l</a>"));
    let page = format!("{base}{links}");
    let alternates = each(1_000, |at| {
        format!("<link rel=alternate hreflang=l{at} href={at}>")
    });
    let scopes = "<div itemscope itemprop=\"a b c d\">".repeat(10);
    let items = format!("<div itemscope>{scopes}<b itemprop=z>v</b>");
    for (body, mode) in [
        (page.clone(), ExtractMode::Links),
        (format!("{base}{alternates}"), ExtractMode::Metadata),
        (items, ExtractMode::Metadata),
    ] {
        for refusal in refused(&body, &[mode]) {
            assert!(refusal.contains("bytes"), "{refusal}");
            assert!(refusal.contains("mode: selector"), "{refusal}");
        }
    }
    assert!(page_digest(&page, Some("http://h.example/")).is_err());
}

/// An item named twice, in an item, keeps its two values, and ten thousand links their address.
#[test]
fn ordinary_addresses_and_data_are_whole() {
    let links = each(10_000, |at| format!("<a href=/{at}>l</a>"));
    let item = "<div itemscope itemtype=\"https://schema.org/Product\"><p itemprop=\"name \
                alternateName\">Lamp</p><div itemprop=offers itemscope><b itemprop=price>9</b></div>\
                </div>";
    let Ok(serde_json::Value::Array(all)) = read(&links, ExtractMode::Links) else {
        panic!("links is an array");
    };
    assert_eq!(all.len(), 10_000);
    assert_eq!(all[9_999], "https://example.com/9999");
    let metadata = read(item, ExtractMode::Metadata).expect("metadata");
    assert_eq!(
        metadata["microdata"][0]["properties"],
        serde_json::json!({
            "name": ["Lamp"],
            "alternateName": ["Lamp"],
            "offers": [{"properties": {"price": ["9"]}}],
        })
    );
}

/// Captions inside captions are read once each.
#[test]
fn nested_captions_are_read_in_a_bounded_time() {
    let depth = 28;
    let body = format!(
        "{}x{}",
        "<table><thead></thead><caption>".repeat(depth),
        "</table>".repeat(depth)
    );
    let start = Instant::now();
    let _ = read(&body, ExtractMode::Markdown);
    assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
}

/// One long cell does not pad every row to its length: the table is whole, its columns not
/// padded.
#[test]
fn a_table_too_wide_to_pad_is_whole() {
    let long = "x".repeat(31_000);
    let rows = each(3_400, |at| format!("<tr><td>r{at}</td></tr>"));
    let body = format!("<table><tr><th>{long}</th></tr>{rows}</table>");
    for mode in [ExtractMode::Markdown, ExtractMode::Article] {
        let out = text(&body, mode);
        assert!(out.len() < 2 * body.len(), "{}", out.len());
        assert!(out.starts_with(&format!("| {long} |\n| - |\n| r0 |\n")));
        assert!(out.ends_with("\n| r3399 |"));
        assert_eq!(out.lines().count(), 3_402);
    }
}

/// A large table is an ordinary page: ten thousand rows, padded as before.
#[test]
fn a_large_table_keeps_its_padding() {
    let rows = each(10_000, |at| {
        format!(
            "<tr><td>{at}</td><td><a href=\"/city/{at}\">City {at}</a></td><td>{}</td></tr>",
            at * 37
        )
    });
    let body =
        format!("<table><tr><th>Rank</th><th>City</th><th>Population</th></tr>{rows}</table>");
    let out = text(&body, ExtractMode::Markdown);
    assert_eq!(out.lines().count(), 10_002);
    let last = out.lines().last().expect("a row");
    assert_eq!(last, "| 9999 | [City 9999](/city/9999) | 369963     |");
}

/// So is a long article: two megabytes of prose come whole.
#[test]
fn a_long_article_is_whole() {
    let paragraphs = each(8_000, |at| {
        format!(
            "<p>Paragraph {at} says <em>something</em> of its own, with <a href=\"/note/{at}\">a \
             note</a>, a second clause, and enough words after it to read as prose.</p>"
        )
    });
    let body = format!("<html><body><article><h1>Long</h1>{paragraphs}</article></body></html>");
    for mode in [
        ExtractMode::Markdown,
        ExtractMode::Article,
        ExtractMode::Text,
    ] {
        let out = text(&body, mode);
        assert_eq!(
            out.matches("enough words after it to read as prose.")
                .count(),
            8_000,
            "{mode:?}"
        );
    }
}
