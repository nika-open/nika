// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! RFC 8288 `Link` header fields, parsed (#2331): the links an answer announces in its headers
//! (a linkset, the next page, a canonical address), each with its target resolved against the
//! answer's URL. The parse follows the algorithm of RFC 8288 Appendix B: a field holds
//! comma-separated link values, a comma inside `<...>` or a quoted string does not end one, a
//! parameter name is case-insensitive, the first occurrence of a parameter wins, and a value that
//! does not parse is skipped without ending the field. Nothing here panics on any input.

use serde_json::{Map, Value, json};

/// The most links one answer reports.
pub(crate) const MAX_LINKS: usize = 64;

/// One link: its target and its relation types, with the target attributes RFC 8288 names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WebLink {
    /// The target, resolved against the answer's URL (as written when it cannot be).
    href: String,
    /// The relation types, lowercase, in the order written (`rel="next linkset"` gives two).
    rel: Vec<String>,
    /// The `anchor`, resolved like the target: the link's context when it is not the answer.
    anchor: Option<String>,
    /// The other parameters, names lowercase, the first occurrence of each.
    params: Vec<(String, String)>,
}

impl WebLink {
    /// The link as a workflow reads it: `{href, rel, anchor, type, hreflang, title, params}`.
    pub(crate) fn to_value(&self) -> Value {
        let param = |name: &str| {
            self.params
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let others: Map<String, Value> = self
            .params
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "type" | "hreflang" | "title"))
            .map(|(key, value)| (key.clone(), Value::String(value.clone())))
            .collect();
        json!({
            "href": self.href,
            "rel": self.rel,
            "anchor": self.anchor,
            "type": param("type"),
            "hreflang": param("hreflang"),
            "title": param("title"),
            "params": others,
        })
    }
}

/// Every link of the `Link` fields among `headers` (name, value), in order, at most
/// [`MAX_LINKS`], targets resolved against `base`.
pub(crate) fn links_of(headers: &[(String, String)], base: &str) -> Vec<WebLink> {
    let base = url::Url::parse(base).ok();
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("link"))
        .flat_map(|(_, value)| parse_field(value, base.as_ref()))
        .take(MAX_LINKS)
        .collect()
}

/// One `Link` field value: its link values, a malformed one skipped.
fn parse_field(field: &str, base: Option<&url::Url>) -> Vec<WebLink> {
    let mut cursor = Cursor::new(field);
    let mut links = Vec::new();
    loop {
        cursor.skip(|c| c.is_ascii_whitespace() || c == ',');
        if cursor.done() {
            break;
        }
        match link_value(&mut cursor, base) {
            Some(link) => links.push(link),
            None => cursor.skip_to_next_value(),
        }
        if links.len() == MAX_LINKS {
            break;
        }
    }
    links
}

/// `"<" URI-Reference ">" *( OWS ";" OWS link-param )`, then the end or a comma.
fn link_value(cursor: &mut Cursor<'_>, base: Option<&url::Url>) -> Option<WebLink> {
    cursor.eat('<')?;
    let target = cursor.take_until('>')?;
    cursor.eat('>')?;
    let mut params: Vec<(String, String)> = Vec::new();
    loop {
        cursor.skip(|c| c == ' ' || c == '\t');
        match cursor.peek() {
            None | Some(',') => break,
            Some(';') => {
                cursor.bump();
                if let Some((name, value)) = link_param(cursor)
                    && !params.iter().any(|(known, _)| *known == name)
                {
                    params.push((name, value));
                }
            }
            Some(_) => return None,
        }
    }
    let take = |params: &mut Vec<(String, String)>, name: &str| {
        params
            .iter()
            .position(|(key, _)| key == name)
            .map(|at| params.remove(at).1)
    };
    let rel = take(&mut params, "rel")
        .map(|rel| {
            rel.split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default();
    let anchor = take(&mut params, "anchor").map(|anchor| resolve(&anchor, base));
    if let Some(title) = take(&mut params, "title*").and_then(|ext| ext_value(&ext))
        && !params.iter().any(|(key, _)| key == "title")
    {
        params.push(("title".to_owned(), title));
    }
    Some(WebLink {
        href: resolve(target.trim(), base),
        rel,
        anchor,
        params,
    })
}

/// `token BWS [ "=" BWS ( token / quoted-string ) ]`, the name lowercase; a bare name reads `""`.
fn link_param(cursor: &mut Cursor<'_>) -> Option<(String, String)> {
    cursor.skip(|c| c == ' ' || c == '\t');
    let name = cursor.take_while(is_token)?.to_ascii_lowercase();
    cursor.skip(|c| c == ' ' || c == '\t');
    if cursor.peek() != Some('=') {
        return Some((name, String::new()));
    }
    cursor.bump();
    cursor.skip(|c| c == ' ' || c == '\t');
    let value = if cursor.peek() == Some('"') {
        cursor.quoted()?
    } else {
        cursor.take_while(is_token)?.to_owned()
    };
    Some((name, value))
}

/// An RFC 8187 `ext-value` (`UTF-8'lang'pct-encoded`), decoded; another charset is not read.
fn ext_value(value: &str) -> Option<String> {
    let (charset, rest) = value.split_once('\'')?;
    let (_, encoded) = rest.split_once('\'')?;
    if !charset.eq_ignore_ascii_case("utf-8") {
        return None;
    }
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut iter = encoded.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let high = iter.next().and_then(hex)?;
            let low = iter.next().and_then(hex)?;
            bytes.push((high << 4) | low);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// A reference resolved against the answer's URL; as written when there is no base or it does
/// not join.
fn resolve(reference: &str, base: Option<&url::Url>) -> String {
    base.and_then(|base| base.join(reference).ok())
        .map_or_else(|| reference.to_owned(), |url| url.to_string())
}

/// RFC 9110 `tchar`.
fn is_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

/// A position in a field value.
struct Cursor<'a> {
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    const fn new(text: &'a str) -> Self {
        Self { rest: text }
    }

    const fn done(&self) -> bool {
        self.rest.is_empty()
    }

    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn bump(&mut self) {
        if let Some(c) = self.peek() {
            self.rest = &self.rest[c.len_utf8()..];
        }
    }

    fn eat(&mut self, wanted: char) -> Option<()> {
        (self.peek() == Some(wanted)).then(|| self.bump())
    }

    fn skip(&mut self, mut skipped: impl FnMut(char) -> bool) {
        let end = self
            .rest
            .find(|c: char| !skipped(c))
            .unwrap_or(self.rest.len());
        self.rest = &self.rest[end..];
    }

    /// The text before the first `end`, which stays; `None` when there is no `end`.
    fn take_until(&mut self, end: char) -> Option<&'a str> {
        let at = self.rest.find(end)?;
        let (taken, rest) = self.rest.split_at(at);
        self.rest = rest;
        Some(taken)
    }

    /// The longest nonempty prefix whose characters all pass; `None` when the first does not.
    fn take_while(&mut self, mut kept: impl FnMut(char) -> bool) -> Option<&'a str> {
        let end = self
            .rest
            .find(|c: char| !kept(c))
            .unwrap_or(self.rest.len());
        if end == 0 {
            return None;
        }
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(taken)
    }

    /// A quoted string, its quotes dropped and its `\` escapes undone; `None` when unterminated.
    fn quoted(&mut self) -> Option<String> {
        self.eat('"')?;
        let mut value = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &self.rest[at + 1..];
                    return Some(value);
                }
                '\\' => value.push(chars.next()?.1),
                c => value.push(c),
            }
        }
        None
    }

    /// Past the malformed value: to the next comma outside `<...>` and quoted strings.
    fn skip_to_next_value(&mut self) {
        let (mut angle, mut quoted, mut escaped) = (false, false, false);
        for (at, c) in self.rest.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' if quoted => escaped = true,
                '"' if !angle => quoted = !quoted,
                '<' if !quoted => angle = true,
                '>' if !quoted => angle = false,
                ',' if !angle && !quoted => {
                    self.rest = &self.rest[at + 1..];
                    return;
                }
                _ => {}
            }
        }
        self.rest = "";
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn link(field: &str) -> Vec<Value> {
        links_of(
            &[("link".to_owned(), field.to_owned())],
            "https://id.example/01/09506000134352?x=1",
        )
        .iter()
        .map(WebLink::to_value)
        .collect()
    }

    /// The resolver case: a linkset announced in a `Link` header, resolved against the answer.
    #[test]
    fn a_linkset_link_resolves_against_the_answer() {
        assert_eq!(
            link(
                r#"</01/09506000134352?linkType=all>; rel="linkset"; type="application/linkset+json""#
            ),
            [json!({
                "href": "https://id.example/01/09506000134352?linkType=all",
                "rel": ["linkset"],
                "anchor": null,
                "type": "application/linkset+json",
                "hreflang": null,
                "title": null,
                "params": {},
            })]
        );
    }

    /// Several values in one field, a comma inside a quoted title or a target kept, several
    /// relation types, parameter names in any case, the first occurrence of a parameter winning.
    #[test]
    fn values_parameters_and_commas_follow_rfc_8288() {
        let links = link(
            r#"<https://a.example/p?a=1,2>; REL="next Prev"; Title="One, two"; title="ignored", </b>;rel=canonical;hreflang=fr;x-ext=yes"#,
        );
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(links[0]["href"], "https://a.example/p?a=1,2");
        assert_eq!(links[0]["rel"], json!(["next", "prev"]));
        assert_eq!(links[0]["title"], "One, two");
        assert_eq!(links[1]["href"], "https://id.example/b");
        assert_eq!(links[1]["rel"], json!(["canonical"]));
        assert_eq!(links[1]["hreflang"], "fr");
        assert_eq!(links[1]["params"], json!({"x-ext": "yes"}));
    }

    /// `anchor` is resolved like a target; `title*` is decoded from RFC 8187 and stands in for
    /// a missing `title`.
    #[test]
    fn anchor_and_an_encoded_title_are_read() {
        let links = link(r##"</c>; rel="describedby"; anchor="#frag"; title*=UTF-8'fr'caf%C3%A9"##);
        assert_eq!(
            links[0]["anchor"],
            "https://id.example/01/09506000134352?x=1#frag"
        );
        assert_eq!(links[0]["title"], "café");
    }

    /// A malformed value is skipped and the next one still read; repeated `Link` fields add up.
    #[test]
    fn a_malformed_value_is_skipped_and_fields_add_up() {
        let fields = [
            (
                "Link".to_owned(),
                r#"no-brackets; rel=x, </ok>; rel="next""#.to_owned(),
            ),
            ("link".to_owned(), r"<unterminated; rel=x".to_owned()),
            ("link".to_owned(), r#"</second>; rel="last""#.to_owned()),
            ("other".to_owned(), r#"</not-a-link>; rel="x""#.to_owned()),
        ];
        let rels: Vec<Vec<String>> = links_of(&fields, "https://a.example/")
            .into_iter()
            .map(|link| link.rel)
            .collect();
        assert_eq!(rels, [vec!["next".to_owned()], vec!["last".to_owned()]]);
    }

    /// One answer reports at most [`MAX_LINKS`] links.
    #[test]
    fn links_are_bounded() {
        let field = (0..MAX_LINKS + 5)
            .map(|n| format!("</{n}>; rel=item"))
            .collect::<Vec<_>>()
            .join(", ");
        assert_eq!(
            links_of(&[("link".to_owned(), field)], "https://a.example/").len(),
            MAX_LINKS
        );
    }

    proptest! {
        /// Whatever a server sends, the parse returns, bounded, and every link has a target.
        #[test]
        fn any_field_parses_without_panicking(field in ".{0,400}") {
            let links = links_of(&[("link".to_owned(), field)], "https://a.example/x");
            prop_assert!(links.len() <= MAX_LINKS);
            for link in links {
                let _ = link.to_value();
            }
        }

        /// A well-formed field of generated links gives each back, in order.
        #[test]
        fn generated_links_round_trip(paths in proptest::collection::vec("[a-z0-9]{1,8}", 1..10)) {
            let field = paths
                .iter()
                .map(|path| format!("</{path}>; rel=\"item\"; title=\"t, {path}\""))
                .collect::<Vec<_>>()
                .join(" , ");
            let links = links_of(&[("link".to_owned(), field)], "https://a.example/");
            let hrefs: Vec<String> = links.iter().map(|link| link.href.clone()).collect();
            let wanted: Vec<String> =
                paths.iter().map(|path| format!("https://a.example/{path}")).collect();
            prop_assert_eq!(hrefs, wanted);
        }
    }
}
