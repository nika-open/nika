// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `mode: feed` — RSS · Atom · JSON Feed normalized to the spec's
//! documented object shape via `feed-rs`.
//!
//! BYTES in, not `&str`: feed-rs owns charset detection (the XML
//! prolog's `encoding=` + BOM). Pre-transcoding the body and handing
//! over a `&str` would leave a STALE prolog declaring the old charset
//! — feed-rs would re-decode the UTF-8 bytes as Latin-1 and mojibake
//! every non-ASCII char (review lens 2 · P3-7).

use feed_rs::model::FeedType;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::metadata::MAX_BASE;
use crate::{ExtractError, stop};

/// Cap on media objects surfaced per item — a real podcast/video item has
/// 1-3 (the episode + maybe a thumbnail); a flood is pathological. Bounds
/// the output like the JSON-LD/microdata caps in `metadata`.
const MAX_MEDIA_PER_ITEM: usize = 16;

/// What reading a feed may take: `feed-rs` builds an element for each of its tags, near 1 KB for
/// an item, and gives each the whole address its `xml:base` stands for. No real feed comes near.
const MAX_ELEMENTS: usize = 4_000_000;
const ITEM: usize = 8;
const MAX_ATTRIBUTES: usize = 4_096;
const BASES_PER_BYTE: usize = 16;
const SPARE_BASES: usize = 1024 * 1024;
const MOST_BASES: usize = 128 * 1024 * 1024;

/// One `feed-rs` `MediaContent` → `{url, type?, size?, duration_secs?}`,
/// or `None` when it carries no URL (nothing to point at).
fn media_object(content: feed_rs::model::MediaContent) -> Option<serde_json::Value> {
    let url = content.url?;
    let mut obj = serde_json::Map::new();
    obj.insert("url".to_owned(), url.to_string().into());
    if let Some(t) = content.content_type {
        obj.insert("type".to_owned(), t.to_string().into());
    }
    if let Some(size) = content.size {
        obj.insert("size".to_owned(), size.into());
    }
    if let Some(d) = content.duration {
        obj.insert("duration_secs".to_owned(), d.as_secs().into());
    }
    Some(serde_json::Value::Object(obj))
}

/// Parse a feed from RAW response bytes (the builtin's entry — bypasses
/// the charset-aware text decode the other HTML modes use).
///
/// # Errors
///
/// [`ExtractError::Feed`] when the bytes are not a parseable RSS /
/// Atom / JSON feed.
pub fn feed_from_bytes(body: &[u8]) -> Result<serde_json::Value, ExtractError> {
    if let Some(reason) = refusal(body) {
        return Err(ExtractError::Feed { reason });
    }
    let parsed = parse(body).map_err(|e| ExtractError::Feed {
        reason: e.to_string(),
    })?;
    // An RSS title carries entities or not and never says which; an Atom one says it.
    let rss = matches!(
        parsed.feed_type,
        FeedType::RSS0 | FeedType::RSS1 | FeedType::RSS2
    );

    let mut out = serde_json::Map::new();
    if let Some(title) = parsed.title {
        out.insert("title".to_owned(), plain(title, rss).into());
    }
    if let Some(description) = parsed.description {
        out.insert("description".to_owned(), description.content.into());
    }
    if let Some(link) = page_link(&parsed.links) {
        out.insert("link".to_owned(), link.into());
    }
    if let Some(updated) = parsed.updated {
        out.insert("updated".to_owned(), updated.to_rfc3339().into());
    }

    let items: Vec<serde_json::Value> = parsed
        .entries
        .into_iter()
        .map(|entry| feed_item(entry, rss))
        .collect();
    out.insert("items".to_owned(), serde_json::Value::Array(items));

    Ok(serde_json::Value::Object(out))
}

/// Why a feed is not read: `feed-rs` would take far more than the feed holds. `None` for any
/// other, whether it is one or not.
fn refusal(body: &[u8]) -> Option<String> {
    let most = (body.len() * BASES_PER_BYTE + SPARE_BASES).min(MOST_BASES);
    let (mut elements, mut bases) = (0usize, 0usize);
    let past = |what: &str| Some(format!("{what}: read it with `mode: raw`"));
    let crowded = || past(&format!("it holds more than {MAX_ELEMENTS} elements"));
    if body.iter().find(|byte| matches!(byte, b'<' | b'{')) == Some(&b'{') {
        let objects = body.split(|byte| *byte == b'{').count();
        return (objects > MAX_ELEMENTS / ITEM).then(crowded).flatten();
    }
    let mut reader = Reader::from_reader(body);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.trim_markup_names_in_closing_tags = true;
    // The bytes of the base in each open element, those of the ones around it included.
    let mut open: Vec<usize> = Vec::new();
    // What is not XML is for `feed-rs` to refuse.
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(tag) => {
                if stop::asked() {
                    return Some(stop::REASON.to_owned());
                }
                let (mut held, mut base) = (0usize, open.last().copied().unwrap_or(0));
                for attribute in tag.attributes().with_checks(false).flatten() {
                    held += 1;
                    if (reader.decoder().decode(attribute.key.as_ref()))
                        .is_ok_and(|key| key == "xml:base")
                    {
                        base += attribute.value.len();
                    }
                }
                let item = matches!(tag.local_name().as_ref(), b"entry" | b"item");
                elements += if item { ITEM } else { 1 };
                bases += base;
                open.push(base);
                if held > MAX_ATTRIBUTES {
                    return past(&format!(
                        "one of its tags holds more than {MAX_ATTRIBUTES} attributes"
                    ));
                }
                if base > MAX_BASE || bases > most {
                    return past("its `xml:base` addresses are too long for its size");
                }
                if elements > MAX_ELEMENTS {
                    return crowded();
                }
            }
            Event::End(_) => {
                open.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    None
}

/// The feed as `feed-rs` reads it. A JSON Feed whose ids are not text is read
/// once more with each written as text: the format's rule for a reader (JSON
/// Feed 1.1 §items), where the parser takes strings alone and refuses the
/// whole feed.
fn parse(body: &[u8]) -> Result<feed_rs::model::Feed, feed_rs::parser::ParseFeedError> {
    feed_rs::parser::parse(body).or_else(|refused| match ids_as_text(body) {
        Some(coerced) => feed_rs::parser::parse(coerced.as_slice()),
        None => Err(refused),
    })
}

/// A JSON Feed with every item id that is a number or a boolean written as
/// text; `None` for any other document and for a feed with no such id.
fn ids_as_text(body: &[u8]) -> Option<Vec<u8>> {
    if body.trim_ascii_start().first() != Some(&b'{') {
        return None;
    }
    let mut feed: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut coerced = false;
    for id in feed
        .get_mut("items")?
        .as_array_mut()?
        .iter_mut()
        .filter_map(|item| item.get_mut("id"))
    {
        if id.is_number() || id.is_boolean() {
            *id = id.to_string().into();
            coerced = true;
        }
    }
    coerced.then(|| serde_json::to_vec(&feed).ok()).flatten()
}

/// The address of the page a feed or an item stands for: its first
/// `alternate` link (a link with no `rel` is one · RFC 4287 §4.2.7.2), never
/// the feed's own file (`self`) or its comments (`replies`) written before
/// it. The first link of all when the source names no page.
fn page_link(links: &[feed_rs::model::Link]) -> Option<String> {
    let names_the_page = |link: &&feed_rs::model::Link| {
        (link.rel.as_deref()).is_none_or(|rel| rel.eq_ignore_ascii_case("alternate"))
    };
    links
        .iter()
        .find(names_the_page)
        .or_else(|| links.first())
        .map(|link| link.href.clone())
}

/// One `feed-rs` entry → the spec's item object: `id` always, every other
/// field only when the source carries it.
fn feed_item(entry: feed_rs::model::Entry, rss: bool) -> serde_json::Value {
    let mut item = serde_json::Map::new();
    // feed-rs guarantees an id (Atom requires one; for RSS it
    // falls back to guid/link/title-hash) — always present.
    item.insert("id".to_owned(), entry.id.into());
    if let Some(title) = entry.title {
        item.insert("title".to_owned(), plain(title, rss).into());
    }
    // The spec shape wants ONE link per item: the page's.
    if let Some(link) = page_link(&entry.links) {
        item.insert("link".to_owned(), link.into());
    }
    // First author's name (singular · matching `metadata` mode's
    // `author` and the first-link precedent above). Multi-author
    // entries exist but the normalized shape carries one; an
    // empty name is omitted (JSON absence over a blank string).
    if let Some(name) = entry
        .authors
        .into_iter()
        .map(|p| p.name)
        .find(|n| !n.trim().is_empty())
    {
        item.insert("author".to_owned(), name.into());
    }
    if let Some(summary) = entry.summary {
        item.insert("summary".to_owned(), summary.content.into());
    }
    // The FULL item body — RSS `<content:encoded>` · Atom
    // `<content>` · JSON Feed `content_html`/`content_text`. This
    // is the high-value field for content pipelines (the whole
    // post, not just the summary blurb); surfaced raw (the
    // caller runs it through `markdown`/`text` if they want it
    // cleaned · same raw-passthrough discipline as `summary`).
    // Bounded by the response body cap like everything else.
    if let Some(body) = entry.content.and_then(|c| c.body) {
        item.insert("content".to_owned(), body.into());
    }
    if let Some(published) = entry.published {
        item.insert("published".to_owned(), published.to_rfc3339().into());
    }
    // The source's own revision date (Atom `<updated>`, JSON Feed
    // `date_modified`): an item may carry only that, so a date
    // filter reads `published // updated`. feed-rs copies an RSS
    // `pubDate` into `updated`; a date equal to `published` dates
    // nothing new and stays out.
    if let Some(updated) = entry.updated.filter(|at| entry.published != Some(*at)) {
        item.insert("updated".to_owned(), updated.to_rfc3339().into());
    }
    if !entry.categories.is_empty() {
        let cats: Vec<serde_json::Value> = entry
            .categories
            .into_iter()
            .map(|c| c.term.into())
            .collect();
        item.insert("categories".to_owned(), serde_json::Value::Array(cats));
    }
    // Attached media — RSS `<enclosure>` (the podcast standard) AND
    // MediaRSS `<media:content>`, both mapped by feed-rs into
    // `entry.media`. THE field for podcast/video feed consumers
    // (the audio/video URL). `[{url, type?, size?, duration_secs?}]`
    // · only entries carrying a url · capped (a real item has 1-3).
    let media: Vec<serde_json::Value> = entry
        .media
        .into_iter()
        .flat_map(|m| m.content)
        .filter_map(media_object)
        .take(MAX_MEDIA_PER_ITEM)
        .collect();
    if !media.is_empty() {
        item.insert("media".to_owned(), serde_json::Value::Array(media));
    }
    serde_json::Value::Object(item)
}

/// A title as words: an HTML title (Atom `type="html"`, as The Verge writes « Bluesky&#8217;s »)
/// keeps its text with its entities decoded and its tags dropped, never the markup a reader
/// would see verbatim; a plain title is kept as it is. Summaries and contents stay raw.
///
/// An RSS title (`rss`) does not say which it is: its entities are decoded, and what looks like a
/// tag stays (« `Vec<T>` explained » names a type).
fn plain(text: feed_rs::model::Text, rss: bool) -> String {
    if text.content_type.to_string().starts_with("text/html") {
        // Markup that is not read is kept as the feed wrote it.
        let Some(fragment) = crate::html::fragment(&text.content) else {
            return text.content;
        };
        let words: String = fragment.root_element().text().collect();
        return words.trim().to_owned();
    }
    if rss && text.content.contains('&') {
        return entities_decoded(&text.content);
    }
    text.content
}

/// `text` with its HTML entities decoded and nothing else read as markup. Only
/// a reference closed by its `;` is one: « R&D » and « AT&T » keep their `&`.
/// One pass over the text, one parse of it.
fn entities_decoded(text: &str) -> String {
    /// No named reference is longer (`&CounterClockwiseContourIntegral;`).
    const LONGEST: usize = 33;
    let mut escaped = String::with_capacity(text.len() + 16);
    for (at, c) in text.char_indices() {
        match c {
            '<' => escaped.push_str("&lt;"),
            '&' => {
                let name = text[at + 1..]
                    .bytes()
                    .take(LONGEST)
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
                    .count();
                let closed = name > 0 && text.as_bytes().get(at + 1 + name) == Some(&b';');
                escaped.push_str(if closed { "&" } else { "&amp;" });
            }
            c => escaped.push(c),
        }
    }
    crate::html::fragment(&escaped).map_or_else(
        || text.to_owned(),
        |words| words.root_element().text().collect(),
    )
}

/// The `&str` path (`extract()` API uniformity) — delegates to the
/// bytes parser.
pub(crate) fn feed(body: &str) -> Result<serde_json::Value, ExtractError> {
    feed_from_bytes(body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::feed;

    // RSS 2.0 with the two Dublin-Core/content extensions a real feed
    // carries: `<dc:creator>` (author) + `<content:encoded>` (full body).
    const RSS_RICH: &str = r#"<?xml version="1.0"?>
<rss version="2.0"
     xmlns:content="http://purl.org/rss/1.0/modules/content/"
     xmlns:dc="http://purl.org/dc/elements/1.1/">
  <channel>
    <title>Demo Feed</title>
    <item>
      <title>First post</title>
      <link>https://example.com/post-1</link>
      <dc:creator>Jane Doe</dc:creator>
      <description>Short summary blurb</description>
      <content:encoded><![CDATA[<p>The <b>full</b> post body.</p>]]></content:encoded>
    </item>
  </channel>
</rss>"#;

    const ATOM_RICH: &str = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Atom Demo</title>
  <entry>
    <title>Atom entry</title>
    <link href="https://example.com/atom-1"/>
    <author><name>John Smith</name></author>
    <summary>blurb</summary>
    <content type="html">&lt;p&gt;Atom full content&lt;/p&gt;</content>
  </entry>
</feed>"#;

    #[test]
    fn rss_surfaces_author_and_full_content_distinct_from_summary() {
        let out = feed(RSS_RICH).expect("rss parses");
        let item = &out["items"][0];
        assert_eq!(item["author"], "Jane Doe", "dc:creator → author: {out}");
        // content:encoded is the FULL body, NOT the summary — the two are
        // distinct fields and content carries the markup.
        let content = item["content"].as_str().unwrap_or_default();
        assert!(content.contains("full"), "content:encoded → content: {out}");
        assert_ne!(item["content"], item["summary"], "content ≠ summary: {out}");
    }

    /// An HTML title reads as its words, entities decoded and tags dropped (live gauntlet,
    /// 2026-10-16: « Bluesky&#8217;s AI tool » was written to a reading list as is); a plain
    /// title keeps its characters.
    #[test]
    fn an_html_title_reads_as_its_words() {
        let atom = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title type="html">The &lt;em&gt;Verge&lt;/em&gt;</title>
  <entry>
    <title type="html">Bluesky&amp;#8217;s AI &lt;em&gt;tool&lt;/em&gt; &amp;amp; games</title>
    <link href="https://example.com/b"/>
  </entry>
  <entry>
    <title>Plain &amp;#8217; stays</title>
    <link href="https://example.com/c"/>
  </entry>
</feed>"#;
        let out = feed(atom).expect("atom parses");
        assert_eq!(out["title"], "The Verge", "{out}");
        assert_eq!(
            out["items"][0]["title"], "Bluesky\u{2019}s AI tool & games",
            "{out}"
        );
        assert_eq!(out["items"][1]["title"], "Plain &#8217; stays", "{out}");
    }

    #[test]
    fn atom_surfaces_author_and_content() {
        let out = feed(ATOM_RICH).expect("atom parses");
        let item = &out["items"][0];
        assert_eq!(item["author"], "John Smith", "atom author/name: {out}");
        assert!(
            item["content"]
                .as_str()
                .is_some_and(|c| c.contains("Atom full content")),
            "atom <content> → content: {out}"
        );
    }

    #[test]
    fn missing_author_and_content_are_omitted_not_null() {
        // A minimal item has neither — absence over null (stable shape).
        let bare = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title>T</title>
  <item><title>x</title><link>https://e.test/1</link></item>
</channel></rss>"#;
        let out = feed(bare).expect("parses");
        let item = out["items"][0].as_object().expect("item object");
        assert!(!item.contains_key("author"), "no author key: {out}");
        assert!(!item.contains_key("content"), "no content key: {out}");
    }

    #[test]
    fn items_surface_enclosure_and_mediarss_media() {
        // RSS <enclosure> (the podcast standard) AND MediaRSS <media:content>
        // both surface as item `media: [{url, type, ...}]` — THE field for
        // podcast/video feed consumers. A text-only item has no media key.
        let rss = r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/"><channel>
  <title>Pod</title>
  <item>
    <title>Episode 1</title>
    <enclosure url="https://cdn.example/ep1.mp3" type="audio/mpeg" length="12345"/>
  </item>
  <item>
    <title>Video clip</title>
    <media:content url="https://cdn.example/clip.mp4" type="video/mp4"/>
  </item>
  <item><title>Text only</title><link>https://e.test/3</link></item>
</channel></rss>"#;
        let out = feed(rss).expect("parses");
        // Item 0: <enclosure> → media[0] with url + type + size.
        let m0 = &out["items"][0]["media"][0];
        assert_eq!(m0["url"], "https://cdn.example/ep1.mp3", "{out}");
        assert_eq!(m0["type"], "audio/mpeg", "{out}");
        assert_eq!(m0["size"], 12345, "enclosure length → size: {out}");
        // Item 1: MediaRSS <media:content> → media[0].
        assert_eq!(
            out["items"][1]["media"][0]["url"], "https://cdn.example/clip.mp4",
            "{out}"
        );
        assert_eq!(out["items"][1]["media"][0]["type"], "video/mp4", "{out}");
        // Item 2: no media → key omitted (absence over empty array).
        assert!(
            out["items"][2]
                .as_object()
                .expect("obj")
                .get("media")
                .is_none(),
            "text-only item has no media key: {out}"
        );
    }

    #[test]
    fn an_item_dated_only_by_its_revision_carries_updated() {
        // Atom `<updated>` alone and JSON Feed `date_modified` alone are the item's one date:
        // without `updated`, a « today » filter drops the item as undated (red before
        // 2026-10-10). A revision distinct from the publication rides beside it.
        let atom = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>T</title>
  <entry><title>a</title><updated>2026-10-10T09:30:00+02:00</updated></entry>
  <entry><title>b</title><published>2026-10-09T08:00:00Z</published>
    <updated>2026-10-10T08:00:00Z</updated></entry>
</feed>"#;
        let out = feed(atom).expect("atom parses");
        assert_eq!(
            out["items"][0]["updated"], "2026-10-10T07:30:00+00:00",
            "{out}"
        );
        assert!(out["items"][0].get("published").is_none(), "{out}");
        assert_eq!(
            out["items"][1]["published"], "2026-10-09T08:00:00+00:00",
            "{out}"
        );
        assert_eq!(
            out["items"][1]["updated"], "2026-10-10T08:00:00+00:00",
            "{out}"
        );

        let json_feed = r#"{"version": "https://jsonfeed.org/version/1.1", "title": "T",
  "items": [{"id": "1", "content_text": "x", "date_modified": "2026-10-10T07:30:00Z"}]}"#;
        let out = feed(json_feed).expect("json feed parses");
        assert_eq!(
            out["items"][0]["updated"], "2026-10-10T07:30:00+00:00",
            "{out}"
        );
        assert!(out["items"][0].get("published").is_none(), "{out}");

        // feed-rs copies an RSS `pubDate` into `updated`: the copy dates nothing new.
        let rss = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title>T</title>
  <item><title>x</title><pubDate>Sat, 10 Oct 2026 07:30:00 GMT</pubDate></item>
</channel></rss>"#;
        let out = feed(rss).expect("rss parses");
        assert_eq!(
            out["items"][0]["published"], "2026-10-10T07:30:00+00:00",
            "{out}"
        );
        assert!(out["items"][0].get("updated").is_none(), "{out}");
    }
}
