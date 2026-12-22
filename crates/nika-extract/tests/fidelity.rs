// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a mode reads is what the document holds: no row, cell, field or
//! address lost or glued while the extraction reports success (#2430). Each
//! test holds one input a mode misread, beside a neighbour whose output must
//! stay as it was.

#![allow(clippy::expect_used, clippy::panic)]

use nika_extract::{ExtractMode, ExtractOptions, extract, feed_from_bytes};
use serde_json::{Value, json};

fn read(mode: ExtractMode, body: &str) -> Value {
    let mut opts = ExtractOptions::new();
    opts.base_url = Some("https://ex.com/dir/page");
    extract(body, mode, &opts).expect("the document is readable")
}

fn text(body: &str) -> String {
    match read(ExtractMode::Text, body) {
        Value::String(out) => out,
        other => panic!("text is a string, got {other}"),
    }
}

fn markdown(body: &str) -> String {
    match read(ExtractMode::Markdown, body) {
        Value::String(out) => out,
        other => panic!("markdown is a string, got {other}"),
    }
}

fn feed(body: &str) -> Value {
    feed_from_bytes(body.as_bytes()).expect("the feed is readable")
}

// ── markdown ─────────────────────────────────────────────────────────────

#[test]
fn markdown_keeps_the_rows_of_a_table_without_a_header() {
    assert_eq!(
        markdown(
            "<table><tr><td>Name</td><td>Price</td></tr><tr><td>Widget</td><td>10</td></tr></table>"
        ),
        "|        |       |\n| ------ | ----- |\n| Name   | Price |\n| Widget | 10    |"
    );
}

#[test]
fn markdown_keeps_a_cell_beside_the_th_that_names_its_row() {
    let out = markdown(
        "<table><tr><th>Born</th><td>1990</td></tr><tr><th>Died</th><td>2020</td></tr></table>",
    );
    assert_eq!(
        out,
        "|      |      |\n| ---- | ---- |\n| Born | 1990 |\n| Died | 2020 |"
    );
    // Column names over named rows: the empty corner is a `<td>`, the first row the header.
    let out = markdown(
        "<table><tr><td></td><th>A</th><th>B</th></tr><tr><th>r1</th><td>1</td><td>2</td></tr></table>",
    );
    assert_eq!(out, "|    | A | B |\n| -- | - | - |\n| r1 | 1 | 2 |");
}

#[test]
fn markdown_keeps_every_row_of_a_table_head() {
    let out = markdown(
        "<table><thead><tr><th>2025</th><th>2026</th></tr><tr><th>Q4</th><th>Q1</th></tr></thead>\
         <tbody><tr><td>7</td><td>9</td></tr></tbody></table>",
    );
    assert_eq!(
        out,
        "| 2025 | 2026 |\n| ---- | ---- |\n| Q4   | Q1   |\n| 7    | 9    |"
    );
}

#[test]
fn markdown_leaves_a_table_it_read_whole_and_a_layout_table_as_they_were() {
    assert_eq!(
        markdown(
            "<table><thead><tr><th>Name</th><th>Price</th></tr></thead><tbody><tr><td>Widget</td>\
             <td>10 | 20</td></tr><tr><td>Gadget</td><td><b>30</b></td></tr></tbody></table>"
        ),
        "| Name   | Price   |\n| ------ | ------- |\n| Widget | 10 &#124; 20 |\n| Gadget | **30**  |"
    );
    // A page laid out in a table is no data: its headings and lists stay what they are.
    assert_eq!(
        markdown(
            "<table><tr><td><h1>Title</h1></td><td>menu</td></tr><tr><td><ul><li>one</li></ul></td>\
             <td>side</td></tr></table>"
        ),
        "# Title\n\nmenu\n\n*   one\n\nside"
    );
    // One row, one column, and a table its author marked as presentation: as before.
    assert_eq!(
        markdown("<table><tr><td>a</td><td>b</td></tr></table>"),
        "a\n\nb"
    );
    assert_eq!(
        markdown(
            "<table><tr><td>corner</td><td>title</td></tr><tr><td colspan=\"2\">all</td></tr></table>"
        ),
        "corner\n\ntitle\n\nall"
    );
    assert_eq!(
        markdown(
            "<table role=\"presentation\"><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>"
        ),
        "a\n\nb\n\nc\n\nd"
    );
}

#[test]
fn markdown_reads_a_srcset_address_that_holds_commas_whole() {
    let out = markdown(
        "<img alt=\"boat\" src=\"data:image/gif;base64,R0\" srcset=\"https://cdn.ex/w_100,h_50/a.jpg \
         100w, https://cdn.ex/w_800,h_400/a.jpg 800w\">",
    );
    assert_eq!(out, "![boat](https://cdn.ex/w_800,h_400/a.jpg)");
    // The lists without a comma in an address, spaces around it or none, read as before.
    for srcset in [
        "a.png 100w, b.png 800w, c.png 400w",
        "a.png 100w,b.png 800w,c.png 400w",
        "a.png, b.png",
        "a.png 1x, b.png 2x",
    ] {
        let out = markdown(&format!("<img alt=\"x\" src=\"\" srcset=\"{srcset}\">"));
        assert_eq!(out, "![x](b.png)", "{srcset}");
    }
}

// ── text ─────────────────────────────────────────────────────────────────

#[test]
fn text_keeps_the_cells_and_the_terms_of_a_list_apart() {
    assert_eq!(
        text(
            "<table><tr><td>Name</td><td>Price</td></tr><tr><td>Widget</td><td><p>10</p></td></tr></table>"
        ),
        "Name Price\nWidget 10"
    );
    assert_eq!(
        text("<dl><dt>Color</dt><dd>Blue</dd><dt>Size</dt><dd>L</dd></dl>"),
        "Color\nBlue\nSize\nL"
    );
    assert_eq!(
        text(
            "<select><option>Red</option><option>Green</option></select><main>M</main><nav>N</nav>"
        ),
        "Red\nGreen\nM\nN"
    );
    assert_eq!(
        text("before<div>inside</div>after"),
        "before\ninside\nafter"
    );
}

#[test]
fn text_keeps_the_lines_and_the_indentation_of_a_pre() {
    assert_eq!(
        text("<p>code:</p><pre>def f():\n    return 1  \n\n\n\tx = <b>f</b>()\n</pre><p>end</p>"),
        "code:\ndef f():\n    return 1\n\n\n\tx = f()\n\nend"
    );
    assert_eq!(text("<pre>a  b</pre><p>c   d</p>"), "a  b\nc d");
}

/// Everything the source already kept apart reads as it did: only two words that would have been
/// written as one are separated.
#[test]
fn text_leaves_what_the_source_kept_apart_as_it_was() {
    assert_eq!(
        text("<table>\n <tr>\n  <td>Name</td>\n  <td>Price</td>\n </tr>\n</table>\n<p>End</p>"),
        "Name\nPrice\n\nEnd"
    );
    assert_eq!(
        text("<dl>\n<dt>Color</dt>\n<dd>Blue</dd>\n</dl>"),
        "Color\nBlue"
    );
    assert_eq!(text("<p>one <b>two</b><i>three</i></p>"), "one twothree");
    assert_eq!(text("<p>lead <pre>a b\nc</pre></p>"), "lead\na b\nc");
    assert_eq!(text("<div>x <div>y</div></div>"), "x y");
}

// ── metadata ─────────────────────────────────────────────────────────────

#[test]
fn metadata_reads_the_languages_the_head_announces() {
    let out = read(
        ExtractMode::Metadata,
        "<html><head><link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\">\
         <link rel=\"ALTERNATE\" hreflang=\"x-default\" href=\"https://ex.com/\">\
         <link rel=\"alternate\" type=\"application/rss+xml\" href=\"/feed\"></head></html>",
    );
    let read: Vec<(&str, &str)> = out["alternates"]
        .as_array()
        .expect("alternates")
        .iter()
        .map(|entry| {
            (
                entry["hreflang"].as_str().expect("hreflang"),
                entry["href"].as_str().expect("href"),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("fr", "https://ex.com/fr"),
            ("x-default", "https://ex.com/")
        ]
    );
    let none = self::read(ExtractMode::Metadata, "<html><head></head></html>");
    assert_eq!(none.get("alternates"), None);
}

#[test]
fn metadata_reads_a_card_whichever_attribute_names_it() {
    let out = read(
        ExtractMode::Metadata,
        "<html><head><meta name=\"og:title\" content=\"T\"><meta property=\"twitter:card\" \
         content=\"summary\"><meta name=\"article:published_time\" content=\"2026-01-02\">\
         </head></html>",
    );
    assert_eq!(out["og"], json!({ "title": "T" }));
    assert_eq!(out["twitter"], json!({ "card": "summary" }));
    assert_eq!(out["published_time"], "2026-01-02");
    // What the attribute the format names says is what a page read before, wherever it stands.
    let out = read(
        ExtractMode::Metadata,
        "<html><head><meta name=\"og:title\" content=\"B\"><meta property=\"og:title\" \
         content=\"A\"><meta name=\"og:description\" content=\"od\">\
         <meta name=\"twitter:description\" content=\"td\"></head></html>",
    );
    assert_eq!(out["og"], json!({ "title": "A", "description": "od" }));
    assert_eq!(out["title"], "A");
    assert_eq!(out["description"], "td");
}

#[test]
fn metadata_reads_json_ld_whose_text_holds_a_raw_line_break() {
    let out = read(
        ExtractMode::Metadata,
        "<html><head><script type=\"application/ld+json\">{\"@type\": \"Product\",\n \
         \"description\": \"two\nlines\tand a \\\"quote\\\"\"}</script>\
         <script type=\"application/ld+json\">{ not json }</script></head></html>",
    );
    assert_eq!(
        out["jsonld"],
        json!([{ "@type": "Product", "description": "two\nlines\tand a \"quote\"" }])
    );
}

// ── sitemap ──────────────────────────────────────────────────────────────

#[test]
fn sitemap_reads_the_page_and_not_its_image() {
    let out = read(
        ExtractMode::Sitemap,
        "<?xml version=\"1.0\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" \
         xmlns:image=\"http://www.google.com/schemas/sitemap-image/1.1\"><url>\
         <loc>https://ex.com/page</loc><image:image><image:loc>https://ex.com/1.png</image:loc>\
         </image:image><image:image><image:loc>https://ex.com/2.png</image:loc></image:image>\
         <lastmod>2026-01-02</lastmod></url><url><image:image><image:loc>https://ex.com/3.png\
         </image:loc></image:image></url></urlset>",
    );
    assert_eq!(
        out,
        json!([{ "loc": "https://ex.com/page", "lastmod": "2026-01-02" }])
    );
}

// ── feed ─────────────────────────────────────────────────────────────────

#[test]
fn feed_links_to_the_page_and_not_to_itself_or_its_comments() {
    let out = feed(
        "<?xml version=\"1.0\"?><feed xmlns=\"http://www.w3.org/2005/Atom\"><id>f</id><title>F</title>\
         <link rel=\"self\" href=\"https://ex.com/feed.atom\"/><link rel=\"alternate\" \
         href=\"https://ex.com/\"/><entry><id>1</id><title>E</title><link rel=\"replies\" \
         href=\"https://ex.com/1#comments\"/><link href=\"https://ex.com/1\"/></entry><entry><id>2</id>\
         <title>G</title><link rel=\"enclosure\" href=\"https://ex.com/2.mp3\"/></entry></feed>",
    );
    assert_eq!(out["link"], "https://ex.com/");
    assert_eq!(out["items"][0]["link"], "https://ex.com/1");
    // No page is announced: the first link, as before.
    assert_eq!(out["items"][1]["link"], "https://ex.com/2.mp3");
}

#[test]
fn feed_decodes_the_entities_of_an_rss_title() {
    let titles = |title: &str| {
        feed(&format!(
            "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>{title}</title><item>\
             <title>{title}</title><link>https://ex.com/1</link></item></channel></rss>"
        ))
    };
    let out = titles("<![CDATA[Bluesky&#8217;s Q&amp;A]]>");
    assert_eq!(out["title"], "Bluesky\u{2019}s Q&A");
    assert_eq!(out["items"][0]["title"], "Bluesky\u{2019}s Q&A");
    // Nothing to decode: the words as written, a tag-like one included.
    for title in [
        "R&amp;D at AT&amp;T; and so on",
        "Use &lt;b&gt; for bold",
        "a &lt; b &amp;copy c",
        "Tom  &amp;  Co",
    ] {
        let plain = title
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        assert_eq!(titles(title)["items"][0]["title"], plain, "{title}");
    }
}

#[test]
fn feed_reads_a_json_feed_whose_ids_are_numbers() {
    let out = feed(
        "{\"version\": \"https://jsonfeed.org/version/1.1\", \"title\": \"J\", \"items\": [\
         {\"id\": 42, \"url\": \"https://ex.com/42\", \"content_text\": \"a\"}, \
         {\"id\": \"b\", \"url\": \"https://ex.com/b\", \"content_text\": \"b\"}]}",
    );
    assert_eq!(out["items"][0]["id"], "42");
    assert_eq!(out["items"][1]["id"], "b");
}
