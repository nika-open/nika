// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `mode: metadata` (head walk · title·description·og·twitter·
//! `canonical·lang·author·published_time·favicon·alternates·jsonld`) and
//! `mode: links` (every `<a href>` → absolute URL).
//!
//! Both are TOTAL: malformed HTML yields what the parser salvages
//! (html5ever error-recovers per the WHATWG spec) — honest emptiness,
//! never a failure. The static selectors are parsed ONCE
//! (`LazyLock` — `Selector` is `Send + Sync`); the impossible
//! parse-failure branch fails SOFT (the selector is skipped).

use std::cell::Cell;
use std::sync::LazyLock;

use nika_types::extract::ExtractMode;
use scraper::{Html, Node, Selector};
use url::Url;

use crate::ExtractError;

/// A `LazyLock` over an infallible-by-construction static selector.
/// The `Option` carries the (unreachable) parse-failure branch without
/// an `expect` — consumers skip a `None` selector.
fn parse_static(css: &'static str) -> Option<Selector> {
    Selector::parse(css).ok()
}

static TITLE: LazyLock<Option<Selector>> = LazyLock::new(|| parse_static("head > title"));
static META: LazyLock<Option<Selector>> = LazyLock::new(|| parse_static("meta"));
static CANONICAL: LazyLock<Option<Selector>> =
    LazyLock::new(|| parse_static(r#"link[rel="canonical"]"#));
// `rel~=` is the CSS word-match: catches `icon` AND `shortcut icon`.
static ICON: LazyLock<Option<Selector>> = LazyLock::new(|| parse_static(r#"link[rel~="icon"]"#));
static ALTERNATES: LazyLock<Option<Selector>> =
    LazyLock::new(|| parse_static("link[rel][hreflang][href]"));
static HTML_TAG: LazyLock<Option<Selector>> = LazyLock::new(|| parse_static("html"));
static ANCHORS: LazyLock<Option<Selector>> = LazyLock::new(|| parse_static("a[href]"));
static BASE_HREF: LazyLock<Option<Selector>> = LazyLock::new(|| parse_static("base[href]"));
static JSONLD: LazyLock<Option<Selector>> =
    LazyLock::new(|| parse_static(r#"script[type="application/ld+json"]"#));
// TOP-LEVEL microdata items only: `itemscope` WITHOUT `itemprop` (an
// `itemscope itemprop` element is a PROPERTY of its parent item, surfaced
// via nesting, never as a standalone top-level item · W3C Microdata
// §"top-level microdata items").
static MICRODATA_ITEMS: LazyLock<Option<Selector>> =
    LazyLock::new(|| parse_static("[itemscope]:not([itemprop])"));

/// Cap on JSON-LD blocks surfaced — a page with thousands of
/// `<script type=ld+json>` is pathological; the real web has 1–3
/// (`Product` · `BreadcrumbList` · `Organization`). Bounds the output.
const MAX_JSONLD_BLOCKS: usize = 32;

/// Cap on JSON-LD blocks ATTEMPTED (parsed) — bounds the work when a
/// hostile page floods malformed `ld+json` scripts (each parse is
/// already body-cap-bounded; this bounds their COUNT).
const MAX_JSONLD_ATTEMPTS: usize = 256;

/// Cap on TOP-LEVEL microdata items surfaced — like [`MAX_JSONLD_BLOCKS`],
/// a page with thousands of `itemscope` roots is pathological.
const MAX_MICRODATA_ITEMS: usize = 64;

/// Max NESTED-item depth (`itemscope` inside an `itemprop` value). The
/// pre-parse depth guard already caps DOM nesting at 2048; this is a
/// tighter, defense-in-depth bound on the recursive item walk (real
/// schema.org nests 2–3 deep · `Product` → `offers` → `priceSpecification`).
const MAX_MICRODATA_DEPTH: usize = 16;

/// Cap on properties surfaced PER item — the item cap bounds the number of
/// roots, the depth cap bounds nesting, but a single `itemscope` with a
/// flat flood of `itemprop` children was unbounded (work + output O(input)).
/// 1024 is far above any real schema.org item (`Recipe`/`Product` rarely
/// exceed ~40) while bounding a hostile flat-flood page.
const MAX_PROPERTIES_PER_ITEM: usize = 1024;

/// Fold one `<meta>` tag into the metadata maps — `og:*`/`twitter:*`
/// prefixes route to their objects · the scalar names (`description` ·
/// `author` · `article:published_time`) land at the top level ·
/// first-wins (`or_insert_with` · the page's head order is canonical).
/// `property` and `name` are the attributes that name a card's `og:` and
/// `twitter:` keys: pages write each in the other one too, so the caller folds
/// the head twice, as the formats say first, and swapped for what is left.
fn fold_meta_tag(
    el: &scraper::ElementRef<'_>,
    (property, name): (&str, &str),
    out: &mut serde_json::Map<String, serde_json::Value>,
    og: &mut serde_json::Map<String, serde_json::Value>,
    twitter: &mut serde_json::Map<String, serde_json::Value>,
) {
    let Some(content) = el.value().attr("content") else {
        return;
    };
    if let Some(property) = el.value().attr(property) {
        if let Some(key) = property.strip_prefix("og:")
            && !key.is_empty()
        {
            og.entry(key.to_owned()).or_insert_with(|| content.into());
        } else if property.eq_ignore_ascii_case("article:published_time") {
            out.entry("published_time".to_owned())
                .or_insert_with(|| content.into());
        }
    }
    if let Some(name) = el.value().attr(name) {
        if let Some(key) = name.strip_prefix("twitter:")
            && !key.is_empty()
        {
            twitter
                .entry(key.to_owned())
                .or_insert_with(|| content.into());
        } else if name.eq_ignore_ascii_case("description") {
            out.entry("description".to_owned())
                .or_insert_with(|| content.into());
        } else if name.eq_ignore_ascii_case("author") {
            out.entry("author".to_owned())
                .or_insert_with(|| content.into());
        }
    }
}

/// Bytes the addresses and the structured data of a page may take, for one byte of the page and
/// beyond that, and at most: a resolved address repeats its base, and a microdata value stands
/// under each of its names.
const TIMES: usize = 32;
const SPARE: usize = 1024 * 1024;
const OUTPUT_CEILING: usize = 64 * 1024 * 1024;

/// What is left of these bytes.
pub(crate) struct Room {
    ceiling: usize,
    left: Cell<usize>,
    past: Cell<bool>,
}

impl Room {
    pub(crate) fn of(page: &str) -> Self {
        let ceiling = (page.len() * TIMES + SPARE).min(OUTPUT_CEILING);
        Self {
            ceiling,
            left: Cell::new(ceiling),
            past: Cell::new(false),
        }
    }

    /// Take `bytes`. `false` once they are spent: what is read then is refused ([`Self::judge`]).
    fn takes(&self, bytes: usize) -> bool {
        match self.left.get().checked_sub(bytes) {
            Some(left) if !self.past.get() => self.left.set(left),
            _ => self.past.set(true),
        }
        !self.past.get()
    }

    /// What was read, refused once the bytes were spent.
    pub(crate) fn judge<T>(&self, read: T, mode: ExtractMode) -> Result<T, ExtractError> {
        if self.past.get() {
            return Err(ExtractError::Html {
                mode,
                reason: format!(
                    "its addresses and structured data pass {} bytes, the most a page of its size \
                     may give: read a part of it with `mode: selector`, or all of it with \
                     `mode: raw`",
                    self.ceiling
                ),
            });
        }
        Ok(read)
    }
}

/// The bytes a value read from a page takes, near enough.
fn weight(value: &serde_json::Value) -> usize {
    // The microdata nests within `MAX_MICRODATA_DEPTH`.
    match value {
        serde_json::Value::String(text) => text.len() + 2,
        serde_json::Value::Array(items) => items.iter().map(weight).sum::<usize>() + 2,
        serde_json::Value::Object(map) => {
            (map.iter().map(|(key, value)| key.len() + weight(value) + 4)).sum::<usize>() + 2
        }
        _ => 8,
    }
}

/// Bytes an address may have and still be what the others of its page are written against: no
/// site has one that long, and each of them repeats it.
pub(crate) const MAX_BASE: usize = 8 * 1024;

/// An address as what others are written against, unless it is longer than one is.
pub(crate) fn as_base(address: Option<&str>) -> Option<Url> {
    (address.filter(|address| address.len() <= MAX_BASE))
        .and_then(|address| Url::parse(address).ok())
}

/// `mode: metadata` — the spec's documented object shape. `og`/`twitter`
/// are ALWAYS objects (stable shape for jq consumers); scalar keys are
/// omitted when absent (JSON absence over null).
pub(crate) fn metadata(body: &str, base: Option<&str>) -> Result<serde_json::Value, ExtractError> {
    let doc = &crate::html::admitted(body, ExtractMode::Metadata)?;
    let room = Room::of(body);
    room.judge(metadata_of(doc, base, &room), ExtractMode::Metadata)
}

fn metadata_of(doc: &Html, base: Option<&str>, room: &Room) -> serde_json::Value {
    // Honor `<base href>`: canonical/favicon/microdata URLs resolve against
    // the document's effective base, not the fetch URL (WHATWG).
    let base = effective_base(doc, base);
    let base = base.as_ref();
    let mut out = serde_json::Map::new();
    let mut og = serde_json::Map::new();
    let mut twitter = serde_json::Map::new();

    if let Some(sel) = TITLE.as_ref()
        && let Some(el) = doc.select(sel).next()
    {
        let title = el.text().collect::<String>().trim().to_owned();
        if !title.is_empty() {
            out.insert("title".to_owned(), title.into());
        }
    }

    fold_meta(doc, &mut out, &mut og, &mut twitter);

    if let Some(sel) = CANONICAL.as_ref()
        && let Some(href) = doc
            .select(sel)
            .next()
            .and_then(|el| el.value().attr("href"))
        && let Some(resolved) = resolve(href, base)
    {
        out.insert("canonical".to_owned(), resolved.into());
    }

    if let Some(sel) = ICON.as_ref()
        && let Some(href) = doc
            .select(sel)
            .next()
            .and_then(|el| el.value().attr("href"))
        && let Some(resolved) = resolve(href, base)
    {
        out.insert("favicon".to_owned(), resolved.into());
    }

    let alternates = collect_alternates(doc, base, room);
    if !alternates.is_empty() {
        out.insert(
            "alternates".to_owned(),
            serde_json::Value::Array(alternates),
        );
    }

    if let Some(sel) = HTML_TAG.as_ref()
        && let Some(lang) = doc
            .select(sel)
            .next()
            .and_then(|el| el.value().attr("lang"))
        && !lang.is_empty()
    {
        out.insert("lang".to_owned(), lang.into());
    }

    // schema.org structured data (JSON-LD + microdata) — the two
    // embedded-structured-data carriers, surfaced schema-agnostically for
    // the caller's jq/infer step to walk. Only inserted when non-empty.
    if let Some(blocks) = collect_jsonld(doc) {
        out.insert("jsonld".to_owned(), blocks);
    }
    if let Some(items) = collect_microdata(doc, base, room) {
        out.insert("microdata".to_owned(), items);
    }

    // Absolutize the URL-valued og/twitter keys against the effective base
    // — these are routinely relative or protocol-relative, and a social-
    // preview consumer needs the absolute URL (consistent with how
    // `canonical`/`favicon` are already resolved). Every URL-VALUED key
    // (image · url · the secure-image variant · video · audio), NOT the
    // dimension/text subkeys (`image:width`/`image:alt` stay verbatim).
    for key in ["image", "image:secure_url", "url", "video", "audio"] {
        absolutize_url(&mut og, key, base);
    }
    absolutize_url(&mut twitter, "image", base);

    out.insert("og".to_owned(), serde_json::Value::Object(og));
    out.insert("twitter".to_owned(), serde_json::Value::Object(twitter));
    serde_json::Value::Object(out)
}

/// Fold every `<meta>` of the page ([`fold_meta_tag`]), then fill a missing
/// title or description from the cards: a page with a missing/empty `<title>`
/// or no `<meta name=description>` (common on SPAs) borrows from `og:` then
/// `twitter:` — the standard extractor behavior (Mercury/readability). Only an
/// ABSENT key is filled, so an explicit `<title>` always wins, and so does what
/// the attribute the format names says over the swapped one.
fn fold_meta(
    doc: &Html,
    out: &mut serde_json::Map<String, serde_json::Value>,
    og: &mut serde_json::Map<String, serde_json::Value>,
    twitter: &mut serde_json::Map<String, serde_json::Value>,
) {
    for attributes in [("property", "name"), ("name", "property")] {
        if let Some(sel) = META.as_ref() {
            for el in doc.select(sel) {
                fold_meta_tag(&el, attributes, out, og, twitter);
            }
        }
        for key in ["title", "description"] {
            if !out.contains_key(key)
                && let Some(v) = og.get(key).or_else(|| twitter.get(key))
            {
                out.insert(key.to_owned(), v.clone());
            }
        }
    }
}

/// The languages the head announces, as `{href, hreflang}` in document order
/// (`<link rel="alternate" hreflang="fr" href="/fr">`), each target resolved
/// against `base`. `lang` repeats `hreflang`: it is the key this array used
/// when only a `Link:` header filled it.
fn collect_alternates(doc: &Html, base: Option<&Url>, room: &Room) -> Vec<serde_json::Value> {
    let Some(sel) = ALTERNATES.as_ref() else {
        return Vec::new();
    };
    doc.select(sel)
        .filter_map(|el| {
            let attr = |name| el.value().attr(name);
            let alternate = attr("rel")?
                .split_ascii_whitespace()
                .any(|rel| rel.eq_ignore_ascii_case("alternate"));
            let hreflang = attr("hreflang")?.trim();
            if !alternate || hreflang.is_empty() {
                return None;
            }
            let href = resolve(attr("href")?, base)?;
            Some(serde_json::json!({ "href": href, "hreflang": hreflang, "lang": hreflang }))
        })
        .take_while(|alternate| room.takes(weight(alternate)))
        .collect()
}

/// One JSON-LD block. A line break or a tab written raw inside a string is not
/// JSON, and pages carry it in every other description: such a block is read
/// again with those characters escaped, which changes nothing it says.
fn jsonld_block(raw: &str) -> Option<serde_json::Value> {
    let source = raw.trim();
    serde_json::from_str(source)
        .or_else(|refused| match control_characters_escaped(source) {
            Some(escaped) => serde_json::from_str(&escaped),
            None => Err(refused),
        })
        .ok()
}

/// `source` with the control characters inside its strings written `\u00XX`;
/// `None` when it holds none, or one after a `\`, which escapes nothing.
fn control_characters_escaped(source: &str) -> Option<String> {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(source.len() + 16);
    let (mut in_string, mut escaped, mut found) = (false, false, false);
    for c in source.chars() {
        if in_string && c < '\u{20}' {
            if escaped {
                return None;
            }
            found = true;
            // Writing to a String is infallible.
            let _ = write!(out, "\\u{:04x}", u32::from(c));
        } else {
            out.push(c);
        }
        if in_string {
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else {
            in_string = c == '"';
        }
    }
    found.then_some(out)
}

/// schema.org JSON-LD blocks — the highest-yield path for NON-article pages
/// (products · listings · recipes), where the useful fields live in
/// `<script type=ld+json>` not the visible DOM (WCXB arXiv:2605.21097 ·
/// +20-30 F1 on product pages). Returns the parsed blocks as a JSON array
/// (schema-agnostic — the caller's jq/infer step walks `@type`), or `None`
/// when there are none. Invalid blocks are skipped, never fatal: a malformed
/// inline script must not sink the metadata.
fn collect_jsonld(doc: &Html) -> Option<serde_json::Value> {
    let sel = JSONLD.as_ref()?;
    let blocks: Vec<serde_json::Value> = doc
        .select(sel)
        // ATTEMPT cap before the VALID cap: `take(MAX_JSONLD_BLOCKS)`
        // alone would parse every block until 32 succeed — a page of
        // 10 000 malformed ld+json scripts would parse all 10 000.
        // Bound the parse attempts first (a real page has 1–3 blocks;
        // the attempt window is generous but finite).
        .take(MAX_JSONLD_ATTEMPTS)
        .filter_map(|el| jsonld_block(&el.text().collect::<String>()))
        .take(MAX_JSONLD_BLOCKS)
        .collect();
    (!blocks.is_empty()).then_some(serde_json::Value::Array(blocks))
}

/// schema.org MICRODATA (`itemscope`/`itemprop`/`itemtype`) — the OTHER
/// embedded-structured-data carrier (26% of pages · HTTP Archive Web Almanac
/// 2024 · legacy + recipe-heavy, where JSON-LD is absent). Returns
/// `[{type, id?, properties}]` — the W3C item model, schema-agnostic like
/// `jsonld[]` (the caller's jq walks it) — or `None` when there are none.
fn collect_microdata(doc: &Html, base: Option<&Url>, room: &Room) -> Option<serde_json::Value> {
    let sel = MICRODATA_ITEMS.as_ref()?;
    let items: Vec<serde_json::Value> = doc
        .select(sel)
        .take(MAX_MICRODATA_ITEMS)
        .map(|item| microdata_item(item, base, 0, room))
        .collect();
    (!items.is_empty()).then_some(serde_json::Value::Array(items))
}

/// One microdata item → `{ type: [...]?, id: "..."?, properties: { name:
/// [values] } }` (W3C HTML Microdata item model). `properties` values are
/// ALWAYS arrays (a property may repeat · stable shape for jq consumers).
fn microdata_item(
    item: scraper::ElementRef<'_>,
    base: Option<&Url>,
    depth: usize,
    room: &Room,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    if let Some(itemtype) = item.value().attr("itemtype") {
        let types: Vec<serde_json::Value> = itemtype.split_whitespace().map(Into::into).collect();
        if !types.is_empty() {
            obj.insert("type".to_owned(), serde_json::Value::Array(types));
        }
    }
    if let Some(id) = item.value().attr("itemid").filter(|s| !s.is_empty()) {
        obj.insert("id".to_owned(), id.into());
    }

    let mut properties = serde_json::Map::new();
    // Past the nesting cap, surface the item's identity but stop recursing
    // into its properties (bounded work · the cap is far below real pages).
    if depth < MAX_MICRODATA_DEPTH {
        for prop_el in property_elements(item) {
            let Some(names) = prop_el.value().attr("itemprop") else {
                continue;
            };
            if !room.takes(0) {
                break;
            }
            let value = microdata_value(prop_el, base, depth, room);
            let bytes = weight(&value);
            for name in names.split_whitespace() {
                if !room.takes(bytes + name.len()) {
                    break;
                }
                if let Some(arr) = properties
                    .entry(name.to_owned())
                    .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                    .as_array_mut()
                {
                    arr.push(value.clone());
                }
            }
        }
    }
    obj.insert(
        "properties".to_owned(),
        serde_json::Value::Object(properties),
    );
    serde_json::Value::Object(obj)
}

/// The property elements of an item (W3C "the properties of an item"):
/// descendants carrying `itemprop`, NOT crossing into a nested `itemscope`
/// (whose own properties belong to IT). Iterative worklist — a hostile DOM
/// depth must never become stack depth (same discipline as `html::text`).
fn property_elements(item: scraper::ElementRef<'_>) -> Vec<scraper::ElementRef<'_>> {
    let mut results = Vec::new();
    // Seed with the item's direct children (NOT the item itself).
    let mut pending: Vec<scraper::ElementRef<'_>> = item
        .children()
        .filter_map(scraper::ElementRef::wrap)
        .collect();
    let mut i = 0;
    while i < pending.len() {
        let el = pending[i];
        i += 1;
        let is_scope = el.value().attr("itemscope").is_some();
        if el.value().attr("itemprop").is_some() {
            results.push(el);
            // Defense-in-depth: a single item with a flat flood of itemprop
            // children would otherwise grow `results` (and the downstream
            // per-property allocations) O(input). Stop at the cap.
            if results.len() >= MAX_PROPERTIES_PER_ITEM {
                break;
            }
        }
        // Descend ONLY through non-item elements: an `itemscope` boundary
        // ends this item's property region (its children are its own).
        if !is_scope {
            pending.extend(el.children().filter_map(scraper::ElementRef::wrap));
        }
    }
    results
}

/// One property's value (W3C "property value"): a nested item when the
/// element is itself an `itemscope`, else the element-type-specific value
/// (URL attrs resolved against `base` · `meta@content` · `time@datetime`
/// · `data`/`meter@value` · else the text content).
fn microdata_value(
    el: scraper::ElementRef<'_>,
    base: Option<&Url>,
    depth: usize,
    room: &Room,
) -> serde_json::Value {
    if el.value().attr("itemscope").is_some() {
        return microdata_item(el, base, depth + 1, room);
    }
    let attr = el.value();
    let text = || el.text().collect::<String>().trim().to_owned();
    let url = |raw: Option<&str>| {
        raw.map(|r| resolve(r, base).unwrap_or_else(|| r.to_owned()))
            .unwrap_or_default()
    };
    let value = match attr.name() {
        "meta" => attr.attr("content").unwrap_or("").to_owned(),
        "audio" | "embed" | "iframe" | "img" | "source" | "track" | "video" => {
            url(attr.attr("src"))
        }
        "a" | "area" | "link" => url(attr.attr("href")),
        "object" => url(attr.attr("data")),
        "data" | "meter" => attr.attr("value").unwrap_or("").to_owned(),
        // `time@datetime` is the machine value; fall back to the text it
        // wraps (`<time>3 days ago</time>` with no datetime attr).
        "time" => attr.attr("datetime").map_or_else(text, str::to_owned),
        _ => text(),
    };
    serde_json::Value::String(value)
}

/// `mode: links` — document-order `<a href>` targets, resolved against
/// `base`, http(s) only (mailto/javascript/tel are not crawlable),
/// deduplicated first-occurrence-wins. Without a base, relative hrefs
/// are skipped (nothing sound to resolve them against).
pub(crate) fn links(body: &str, base: Option<&str>) -> Result<serde_json::Value, ExtractError> {
    let doc = crate::html::admitted(body, ExtractMode::Links)?;
    let room = Room::of(body);
    room.judge(links_of(&doc, base, &room).into(), ExtractMode::Links)
}

/// The addresses of [`links`], in a page already parsed.
pub(crate) fn links_of(doc: &Html, base: Option<&str>, room: &Room) -> Vec<String> {
    let base = effective_base(doc, base);
    let base = base.as_ref();
    let mut seen = std::collections::BTreeSet::new();
    let mut out: Vec<String> = Vec::new();

    if let Some(sel) = ANCHORS.as_ref() {
        for el in doc.select(sel) {
            // What is cut short here is refused by the caller, which asks again.
            if crate::stop::asked() {
                break;
            }
            let Some(href) = el.value().attr("href") else {
                continue;
            };
            let Some(resolved) = resolve(href, base) else {
                continue;
            };
            if !seen.contains(&resolved) {
                if !room.takes(resolved.len()) {
                    break;
                }
                seen.insert(resolved.clone());
                out.push(resolved);
            }
        }
    }
    out
}

/// Refuse a page whose addresses pass the ceiling once each is written whole against the base,
/// as readability writes them.
pub(crate) fn whole_addresses(
    doc: &Html,
    base: Option<&str>,
    page: &str,
) -> Result<(), ExtractError> {
    let elements = || doc.tree.values().filter_map(Node::as_element);
    let declared = elements()
        .filter(|element| element.name() == "base")
        .filter_map(|element| element.attr("href"))
        .map(str::len)
        .filter(|bytes| *bytes <= MAX_BASE)
        .max();
    let fetch = base.map(str::len).filter(|bytes| *bytes <= MAX_BASE);
    let whole = declared.unwrap_or(0) + fetch.unwrap_or(0);
    let room = Room::of(page);
    for element in elements() {
        let addresses = match element.name() {
            "a" => usize::from(
                (element.attr("href")).is_some_and(|address| !address.starts_with("http")),
            ),
            // The `src`, the `poster` and every candidate of a `srcset`, which an image loaded
            // later keeps under another name.
            "img" | "picture" | "figure" | "video" | "audio" | "source" => {
                let candidates = element
                    .attrs()
                    .map(|(_, value)| value.matches(", ").count());
                3 + candidates.max().unwrap_or(0)
            }
            _ => 0,
        };
        if !room.takes(addresses.saturating_mul(whole)) {
            break;
        }
    }
    room.judge((), ExtractMode::Article)
}

/// The document's EFFECTIVE base URL (WHATWG): the first `<base href>` in
/// tree order, resolved against the fetch URL (an `href` may itself be
/// relative), else the fetch URL unchanged. Pages that declare `<base
/// href>` (CMS, AMP, doc sites) resolve every relative link/canonical/img
/// against IT, not the fetch URL — honoring it is a correctness fix. One past [`MAX_BASE`] is
/// not used.
fn effective_base(doc: &Html, fetch: Option<&str>) -> Option<Url> {
    let fetch = as_base(fetch);
    let declared = BASE_HREF
        .as_ref()
        .and_then(|sel| doc.select(sel).next())
        .and_then(|el| el.value().attr("href"))
        .filter(|href| (1..=MAX_BASE).contains(&href.len()));
    // `<base href>` resolved against the fetch URL (or absolute on its own).
    declared
        .and_then(|href| resolve_any(href, fetch.as_ref()))
        .or(fetch)
}

/// Resolve a string-valued URL key IN PLACE against `base`: a relative or
/// protocol-relative value becomes absolute; an already-absolute value is
/// kept (`Url::join` returns it unchanged); a value that can't resolve
/// stays raw. No-op when the key is absent or non-string.
fn absolutize_url(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    base: Option<&Url>,
) {
    if let Some(v) = map.get(key).and_then(serde_json::Value::as_str)
        && let Some(abs) = resolve_any(v, base)
    {
        map.insert(key.to_owned(), abs.to_string().into());
    }
}

/// Like [`resolve`] but keeps ANY scheme (the base URL itself need not be
/// http(s) to be a valid resolution root — though in practice it is).
fn resolve_any(href: &str, base: Option<&Url>) -> Option<Url> {
    match base {
        Some(base) => base.join(href).ok(),
        None => Url::parse(href).ok(),
    }
}

/// Resolve one href: against `base` when provided, else only absolute
/// http(s) URLs survive. Anything non-http(s) (mailto · javascript ·
/// tel · data) is dropped.
fn resolve(href: &str, base: Option<&Url>) -> Option<String> {
    let url = resolve_any(href, base)?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(body: &str, base: Option<&str>) -> serde_json::Value {
        super::metadata(body, base).expect("an ordinary page")
    }

    /// Every URL-VALUED og key is absolutized against the base — not just
    /// `image`/`url`. A relative `og:video`/`og:audio`/`og:image:secure_url`
    /// must surface absolute (the asymmetry that leaked relative URLs).
    #[test]
    fn og_url_valued_keys_are_absolutized() {
        let body = r#"<html><head>
          <meta property="og:video" content="/v/clip.mp4">
          <meta property="og:audio" content="/a/track.mp3">
          <meta property="og:image:secure_url" content="/i/secure.png">
          <meta property="og:image:width" content="640">
        </head></html>"#;
        let out = metadata(body, Some("https://ex.com/article"));
        let og = out.get("og").expect("og present");
        assert_eq!(og.get("video").expect("video"), "https://ex.com/v/clip.mp4");
        assert_eq!(
            og.get("audio").expect("audio"),
            "https://ex.com/a/track.mp3"
        );
        assert_eq!(
            og.get("image:secure_url").expect("secure_url"),
            "https://ex.com/i/secure.png"
        );
        // NON-url subkeys stay verbatim (a dimension, not a URL).
        assert_eq!(og.get("image:width").expect("width"), "640");
    }

    /// An empty `itemid` is dropped (the `!s.is_empty()` filter); a non-empty
    /// one surfaces as `id`.
    #[test]
    fn microdata_itemid_empty_is_dropped() {
        let with = metadata(
            r#"<div itemscope itemtype="https://schema.org/Thing" itemid="urn:x"></div>"#,
            None,
        );
        assert_eq!(with["microdata"][0].get("id").expect("id"), "urn:x");

        let without = metadata(
            r#"<div itemscope itemtype="https://schema.org/Thing" itemid=""></div>"#,
            None,
        );
        assert!(
            without["microdata"][0].get("id").is_none(),
            "empty itemid is not surfaced"
        );
    }

    /// `<object itemprop data=…>` resolves the `data` URL — a deleted match arm
    /// would fall through to the text content (empty for `<object>`).
    #[test]
    fn microdata_object_data_url_is_resolved() {
        let out = metadata(
            r#"<div itemscope itemtype="https://schema.org/X"><object itemprop="u" data="/widget"></object></div>"#,
            Some("https://ex.com/"),
        );
        assert_eq!(
            out["microdata"][0]["properties"]["u"][0],
            "https://ex.com/widget"
        );
    }

    /// Defense-in-depth: a single item with a flat flood of `itemprop` children
    /// is bounded at `MAX_PROPERTIES_PER_ITEM` (a normal item is unaffected).
    #[test]
    fn microdata_properties_are_capped_against_a_flood() {
        use std::fmt::Write as _;
        let mut body = String::from(r#"<div itemscope itemtype="https://schema.org/Thing">"#);
        for i in 0..(MAX_PROPERTIES_PER_ITEM + 50) {
            let _ = write!(body, r#"<span itemprop="p{i}">v</span>"#);
        }
        body.push_str("</div>");
        let out = metadata(&body, None);
        let props = out["microdata"][0]["properties"]
            .as_object()
            .expect("properties object");
        assert!(
            props.len() <= MAX_PROPERTIES_PER_ITEM,
            "properties bounded at the cap (got {})",
            props.len()
        );
    }
}
