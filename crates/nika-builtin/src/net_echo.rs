// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The echo scan of a connection fetch (ADR-157 · stdlib §`nika:fetch` · Connections).
//!
//! Before a value is released to the workflow, the engine looks for the connection's credential in
//! the raw response (its body, which a status listed in `response.accept` keeps too, and its
//! headers) and in the value extracted from it, because an extraction can restore what the first
//! scan could not see, and in the text of a failure (its message and details) before the
//! workflow sees it. It looks for the forms an echo takes: raw (in either case when the
//! credential is all hex digits); JSON-escaped, with the `\/` and `\uXXXX` spellings;
//! percent-encoded, a space as `+` and as `%20`; hex in either case; and base64, standard and
//! URL-safe, after 0, 1 and 2 preceding bytes. A raw, hex or base64 form is also found wrapped
//! across lines, written as line breaks or as JSON `\n` escapes. A partial encoding is found by
//! decoding the response, view by view over the whole text ([`nika_extract::echo_views`]: percent, double percent,
//! JSON, both compositions, HTML entities), each decoded byte tied to the span it came from, a
//! credential of hex digits looked for in either case. Object keys are scanned as well as
//! values. Each hit becomes `***`, and the call's warning names the connection, the count and
//! the forms, never the value; under `on_echo: fail` the task fails instead (`NIKA-SEC-019`).
//!
//! The same scan serves every other transport that calls a project connection
//! ([`ConnectionEcho`]): a remote MCP server bound to one (ADR-158 §5).
//!
//! This is defence in depth, not proof: a server can return the credential transformed beyond
//! these forms, and a token derived from it is a new value the engine does not know.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use nika_extract::echo_views as views;
use nika_kernel::http::HttpResponse;
use nika_kernel::io::http::RedirectHop;

use crate::{BuiltinFailure, BuiltinOutcome};

#[cfg(test)]
mod views_tests;

/// The credential came back and the connection declares `on_echo: fail`.
pub(crate) const SEC_ECHO: &str = "NIKA-SEC-019";

/// The marker a hit becomes, the masker's own.
const MASK: &[u8] = b"***";

/// A base64 stretch shorter than this is not looked for: a few characters ride inside ordinary
/// encoded text.
const BASE64_MIN: usize = 8;

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// The scan of one connection call: its name, the forms of its credential (longest first), what
/// it found, and whether a hit fails the task.
pub(crate) struct Echo {
    connection: String,
    raw: Vec<u8>,
    forms: Vec<(Vec<u8>, &'static str)>,
    found: std::sync::Mutex<BTreeMap<&'static str, usize>>,
    fails: bool,
}

impl Echo {
    /// The scan of the call `args` names, bound to `connection`; `None` for a call that names no
    /// connection.
    pub(crate) fn for_call(
        args: &crate::Args,
        connection: Option<&nika_kernel::http::CallConnection>,
    ) -> Option<Self> {
        let connection_name = args.get("connection")?.as_str()?;
        Some(Self::of(connection_name, connection?))
    }

    /// The scan of a call to the connection `name`, whose credential `connection` carries.
    fn of(name: &str, connection: &nika_kernel::http::CallConnection) -> Self {
        Self {
            connection: name.to_owned(),
            raw: connection.raw().expose().as_bytes().to_vec(),
            forms: forms(connection.raw().expose()),
            found: std::sync::Mutex::default(),
            fails: connection.echo_fails(),
        }
    }

    /// [`Self::mask_response`] when the call has a scan, the response untouched otherwise.
    pub(crate) fn mask_maybe(echo: Option<&Self>, response: HttpResponse) -> HttpResponse {
        match echo {
            Some(echo) => echo.mask_response(response),
            None => response,
        }
    }

    /// Mask the credential in the raw response: its body, its header values, its final URL and
    /// every answer of its redirect chain (a server may echo the credential into a `Location`,
    /// which the next hop's URL then carries).
    pub(crate) fn mask_response(&self, mut response: HttpResponse) -> HttpResponse {
        if let Some(masked) = self.mask(&response.body) {
            response.body = masked.into();
        }
        for value in response.headers.values_mut() {
            self.mask_text(value);
        }
        self.mask_text(&mut response.final_url);
        self.mask_hops(&mut response.hops);
        response
    }

    /// Mask the credential in each answer of a redirect chain: its URL, `Location`, type and
    /// every response header it kept (#2331).
    fn mask_hops(&self, hops: &mut [RedirectHop]) {
        for hop in hops {
            self.mask_text(&mut hop.url);
            for header in [&mut hop.location, &mut hop.content_type]
                .into_iter()
                .flatten()
            {
                self.mask_text(header);
            }
            for (_, value) in &mut hop.headers {
                self.mask_text(value);
            }
        }
    }

    /// Mask the credential in the value extracted from the response, then release it: with a hit,
    /// the warning that names the connection, or the refusal under `on_echo: fail`.
    pub(crate) fn release(&self, mut value: serde_json::Value) -> (BuiltinOutcome, Option<String>) {
        self.mask_value(&mut value);
        match self.verdict() {
            Ok(warning) => (Ok(value), warning),
            Err(refusal) => (Err(BuiltinFailure::new(SEC_ECHO, refusal)), None),
        }
    }

    /// What the scan found so far: nothing, the warning that names the connection, the count and
    /// the forms, or the refusal under `on_echo: fail`. Never the value.
    fn verdict(&self) -> Result<Option<String>, String> {
        let found = self.found();
        if found.is_empty() {
            return Ok(None);
        }
        let count: usize = found.values().sum();
        let forms = found.keys().copied().collect::<Vec<_>>().join(", ");
        let what = format!(
            "the response of connection `{}` carried its credential {count} time(s) ({forms})",
            self.connection
        );
        if self.fails {
            return Err(format!("{what} · the connection declares on_echo: fail"));
        }
        Ok(Some(format!("{what} · masked as ***")))
    }

    /// Mask the credential in a failure's message and details, then release it: the masked
    /// failure, with the warning when it carried the credential, or the refusal under
    /// `on_echo: fail`.
    pub(crate) fn release_failure(
        &self,
        mut failure: BuiltinFailure,
    ) -> (BuiltinOutcome, Option<String>) {
        self.mask_text(&mut failure.message);
        if let Some(details) = failure.details.as_mut() {
            self.mask_value(details);
        }
        if let Some(stopped) = failure.redirect.as_mut() {
            self.mask_hops(stopped.hops_mut());
        }
        match self.release(serde_json::Value::Null) {
            (Err(refused), warning) => (Err(refused), warning),
            (Ok(_), warning) => (Err(failure), warning),
        }
    }

    /// What the scan found so far, by form.
    fn found(&self) -> BTreeMap<&'static str, usize> {
        self.found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn mask_value(&self, value: &mut serde_json::Value) {
        match value {
            serde_json::Value::String(text) => self.mask_text(text),
            serde_json::Value::Array(items) => {
                for item in items {
                    self.mask_value(item);
                }
            }
            serde_json::Value::Object(map) => {
                // A key is text the workflow reads too.
                for (mut key, mut item) in std::mem::take(map) {
                    self.mask_text(&mut key);
                    self.mask_value(&mut item);
                    map.insert(key, item);
                }
            }
            _ => {}
        }
    }

    fn mask_text(&self, text: &mut String) {
        if let Some(masked) = self.mask(text.as_bytes()) {
            // Every form is replaced whole by ASCII, so valid UTF-8 stays valid.
            *text = String::from_utf8_lossy(&masked).into_owned();
        }
    }

    /// `bytes` with every form replaced by `***`, longest form first; `None` when none is there.
    fn mask(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut out: Option<Vec<u8>> = None;
        for (form, name) in &self.forms {
            let current = out.as_deref().unwrap_or(bytes);
            if let Some((masked, hits)) = replace_all(current, form) {
                self.count(name, hits);
                out = Some(masked);
            }
        }
        let current = out.as_deref().unwrap_or(bytes);
        let mut hits = views::decoded_hits(current, &self.raw);
        // The forms a line break can split: an encoder wraps base64, a writer hard-wraps the rest.
        let wrappable: Vec<(&[u8], &'static str)> = (self.forms.iter())
            .filter(|(_, name)| matches!(*name, "raw" | "hex" | "base64"))
            .map(|(form, name)| (form.as_slice(), *name))
            .collect();
        views::merge(&mut hits, views::unwrapped_hits(current, &wrappable));
        if hits.is_empty() {
            return out;
        }
        for (_, name) in hits.values() {
            self.count(name, 1);
        }
        Some(masked_spans(current, &hits))
    }

    fn count(&self, name: &'static str, hits: usize) {
        *self
            .found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(name)
            .or_default() += hits;
    }
}

/// The echo scan of a call to a project connection made by another transport than `nika:fetch`
/// (ADR-158 §5): a remote MCP server bound to a connection. It looks for the same forms, through
/// the same views, as a connection fetch's scan. The transport passes every text the server sends
/// through it before the engine releases any of it, then reads what it found with
/// [`Self::release`].
pub struct ConnectionEcho(Echo);

impl ConnectionEcho {
    /// The scan of a call to the connection `name`, whose credential `connection` carries.
    #[must_use]
    pub fn new(name: &str, connection: &nika_kernel::http::CallConnection) -> Self {
        Self(Echo::of(name, connection))
    }

    /// `bytes` with every echo of the credential replaced by `***`, or `None`, and no copy, when
    /// they hold none. Each hit counts.
    #[must_use]
    pub fn mask_bytes(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        self.0.mask(bytes)
    }

    /// Mask every echo of the credential in `text`. Each hit counts.
    pub fn mask_text(&self, text: &mut String) {
        self.0.mask_text(text);
    }

    /// Mask every echo of the credential in each string of `value`, object keys included. Each
    /// hit counts.
    pub fn mask_value(&self, value: &mut serde_json::Value) {
        self.0.mask_value(value);
    }

    /// Whether the scan found the credential in anything it read so far.
    #[must_use]
    pub fn found(&self) -> bool {
        !self.0.found().is_empty()
    }

    /// What the scan found, as the call releases it: `Ok(None)` when nothing, `Ok(Some(warning))`
    /// naming the connection, the count and the forms (the hits are already `***`).
    ///
    /// # Errors
    ///
    /// The refusal, naming the same, when the connection declares `on_echo: fail`: the call fails
    /// (`NIKA-SEC-019`).
    pub fn release(&self) -> Result<Option<String>, String> {
        self.0.verdict()
    }
}

/// `text` with each span of `hits` replaced by `***`.
fn masked_spans(text: &[u8], hits: &views::Hits) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut copied = 0;
    for (&start, &(end, _)) in hits {
        out.extend_from_slice(text.get(copied..start).unwrap_or_default());
        out.extend_from_slice(MASK);
        copied = end;
    }
    out.extend_from_slice(text.get(copied..).unwrap_or_default());
    out
}

/// `haystack` with every non-overlapping `needle` replaced by `***`, and how many there were
/// (a linear search, whatever the needle); `None`, and no copy, when there is none.
fn replace_all(haystack: &[u8], needle: &[u8]) -> Option<(Vec<u8>, usize)> {
    let found = views::Needle::new(needle).find_all(haystack);
    if found.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut copied = 0;
    for at in &found {
        out.extend_from_slice(haystack.get(copied..*at).unwrap_or_default());
        out.extend_from_slice(MASK);
        copied = at + needle.len();
    }
    out.extend_from_slice(haystack.get(copied..).unwrap_or_default());
    Some((out, found.len()))
}

/// The forms an echo of `raw` takes, deduplicated, longest first.
fn forms(raw: &str) -> Vec<(Vec<u8>, &'static str)> {
    let mut out: Vec<(Vec<u8>, &'static str)> = Vec::new();
    let mut push = |form: Vec<u8>, name: &'static str| {
        if !form.is_empty() && !out.iter().any(|(known, _)| *known == form) {
            out.push((form, name));
        }
    };
    push(raw.as_bytes().to_vec(), "raw");
    // A credential of hex digits reads the same to its server in either case.
    if raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        push(raw.to_ascii_lowercase().into_bytes(), "raw");
        push(raw.to_ascii_uppercase().into_bytes(), "raw");
    }
    let json = serde_json::to_string(raw).unwrap_or_default();
    let json = json
        .get(1..json.len().saturating_sub(1))
        .unwrap_or_default();
    push(json.as_bytes().to_vec(), "json");
    push(json.replace('/', "\\/").into_bytes(), "json");
    for upper in [false, true] {
        let escaped: String = raw
            .encode_utf16()
            .map(|unit| {
                if upper {
                    format!("\\u{unit:04X}")
                } else {
                    format!("\\u{unit:04x}")
                }
            })
            .collect();
        push(escaped.into_bytes(), "json");
        push(percent(raw, upper, true).into_bytes(), "percent");
        push(percent(raw, upper, false).into_bytes(), "percent");
        let hex: String = raw
            .bytes()
            .map(|b| {
                if upper {
                    format!("{b:02X}")
                } else {
                    format!("{b:02x}")
                }
            })
            .collect();
        push(hex.into_bytes(), "hex");
    }
    for alphabet in [STANDARD, URL_SAFE] {
        for offset in 0..3 {
            let stable = base64_stable(raw.as_bytes(), offset, alphabet);
            if stable.len() >= BASE64_MIN {
                push(stable, "base64");
            }
        }
    }
    out.sort_by_key(|(form, _)| std::cmp::Reverse(form.len()));
    out
}

/// `raw` percent-encoded: every byte outside the unreserved set as `%XX` (hex in `upper` case),
/// a space as `+` when `plus` (a form body) and as `%20` otherwise (a URL).
fn percent(raw: &str, upper: bool, plus: bool) -> String {
    let mut out = String::with_capacity(raw.len() * 3);
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' if plus => out.push('+'),
            other if upper => {
                let _ = write!(out, "%{other:02X}");
            }
            other => {
                let _ = write!(out, "%{other:02x}");
            }
        }
    }
    out
}

/// The base64 characters of `raw` that do not depend on its neighbours, when `raw` follows
/// `offset` other bytes inside a longer encoded string (the three alignments a value can take).
fn base64_stable(raw: &[u8], offset: usize, alphabet: &[u8; 64]) -> Vec<u8> {
    let mut input = vec![0u8; offset];
    input.extend_from_slice(raw);
    let encoded = base64(&input, alphabet);
    // The first characters mix the preceding bytes in; the last one, the following bytes.
    let start = [0, 2, 3][offset.min(2)];
    let end = input.len() * 8 / 6;
    encoded
        .get(start..end)
        .map(<[u8]>::to_vec)
        .unwrap_or_default()
}

/// Base64 without padding.
fn base64(bytes: &[u8], alphabet: &[u8; 64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let chars = chunk.len() + 1;
        for i in 0..chars {
            let index = (n >> (18 - 6 * i)) & 0x3f;
            out.push(alphabet[index as usize]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo(raw: &str, fails: bool) -> Echo {
        Echo {
            connection: "api".to_owned(),
            raw: raw.as_bytes().to_vec(),
            forms: forms(raw),
            found: std::sync::Mutex::default(),
            fails,
        }
    }

    /// A server that echoes the credential into a `Location` reaches the workflow through the
    /// hops a `redirects:` call reports, and through a stopped chain's details: both are masked,
    /// with the final URL.
    #[test]
    fn an_echo_in_a_redirect_chain_is_masked_in_every_hop() {
        use nika_kernel::runtime::tool_executor::StoppedRedirect;
        const RAW: &str = "s3cr3t-token-0123";
        let hops = || {
            vec![
                RedirectHop::new("https://api.test/v1/a", 302)
                    .with_location(Some(format!("/v1/b?k={RAW}"))),
                RedirectHop::new(format!("https://api.test/v1/b?k={RAW}"), 200)
                    .with_content_type(Some(format!("text/plain; t={RAW}")))
                    .with_headers([("x-echo".to_owned(), format!("seen {RAW}"))]),
            ]
        };
        let scan = echo(RAW, false);
        let response = scan.mask_response(
            HttpResponse::new(
                200,
                std::collections::BTreeMap::new(),
                bytes::Bytes::new(),
                format!("https://api.test/v1/b?k={RAW}"),
            )
            .with_hops(hops()),
        );
        let seen = format!("{} {:?}", response.final_url, response.hops);
        assert!(!seen.contains(RAW), "{seen}");
        assert_eq!(response.hops[0].location.as_deref(), Some("/v1/b?k=***"));
        assert_eq!(response.hops[1].url, "https://api.test/v1/b?k=***");
        assert_eq!(
            response.hops[1].headers[0].1, "seen ***",
            "#2331 · a kept header too"
        );
        assert_eq!(response.final_url, "https://api.test/v1/b?k=***");

        let failure = BuiltinFailure::new("NIKA-BUILTIN-FETCH-001", "too many redirects (max 1)")
            .with_redirect(StoppedRedirect::Limit {
                max: 1,
                hops: hops(),
            });
        let (outcome, warning) = echo(RAW, false).release_failure(failure);
        let failure = outcome.expect_err("still the failure");
        let stopped = format!("{:?}", failure.redirect);
        assert!(!stopped.contains(RAW), "{stopped}");
        assert!(stopped.contains("***"), "{stopped}");
        assert!(warning.is_some_and(|w| w.contains("connection `api`")));
    }

    /// Each form an echo takes is masked, and the warning names the forms, never the value.
    #[test]
    fn every_echo_form_is_masked_and_named() {
        const RAW: &str = "s3cr3t/tok+en value";
        let scan = echo(RAW, false);
        let encoded_b64 =
            String::from_utf8(base64(format!("user:{RAW}").as_bytes(), STANDARD)).expect("ascii");
        for (body, form) in [
            (format!("{{\"echo\":\"{RAW}\"}}"), "raw"),
            (
                format!("{{\"echo\":\"{}\"}}", RAW.replace('/', "\\/")),
                "json",
            ),
            (format!("k={}", percent(RAW, true, true)), "percent"),
            (format!("k={}", percent(RAW, false, false)), "percent"),
            (format!("dump {}", hex_of(RAW, true)), "hex"),
            (format!("auth Basic {encoded_b64}"), "base64"),
        ] {
            let scan = echo(RAW, false);
            let masked = scan
                .mask(body.as_bytes())
                .unwrap_or_else(|| panic!("{form}: {body}"));
            let masked = String::from_utf8(masked).expect("utf-8");
            assert!(masked.contains("***"), "{form}: {masked}");
            assert!(!masked.contains(RAW), "{form}: {masked}");
            assert!(
                scan.found().contains_key(form),
                "{form}: {:?}",
                scan.found()
            );
        }
        let (outcome, warning) = scan.release(serde_json::json!({ "said": RAW }));
        assert_eq!(
            outcome.expect("masked, not failed"),
            serde_json::json!({ "said": "***" })
        );
        let warning = warning.expect("a warning");
        assert!(
            warning.contains("connection `api`") && warning.contains("raw"),
            "{warning}"
        );
        assert!(!warning.contains(RAW));
    }

    /// A partial encoding is found by decoding the response, not by encoding the credential: a
    /// percent-encoder that keeps `/` (Python's `quote`), one that escapes `+` but leaves `=`, and
    /// a JSON writer that escapes only some characters. Each hit masks exactly its own span.
    #[test]
    fn a_partially_encoded_echo_is_found_by_decoding_the_response() {
        const RAW: &str = "ab+c/d=ef0123456789";
        for (body, form) in [
            ("q=ab%2Bc/d%3Def0123456789&x=1", "percent"),
            ("q=ab%2bc/d=ef0123456789&x=1", "percent"),
            ("{\"t\":\"ab\\u002bc\\/d=ef0123456789\",\"x\":1}", "json"),
            ("{\"t\":\"\\u0061b+c/d\\u003def0123456789\"}", "json"),
        ] {
            let scan = echo(RAW, false);
            let masked = scan
                .mask(body.as_bytes())
                .unwrap_or_else(|| panic!("{form} not found: {body}"));
            let masked = String::from_utf8(masked).expect("utf-8");
            assert!(masked.contains("***"), "{form}: {masked}");
            assert!(!masked.contains("ef0123456789"), "{form}: {masked}");
            assert!(
                masked.contains('x') || masked.ends_with("\"}"),
                "{form}: {masked}"
            );
            assert!(
                scan.found().contains_key(form),
                "{form}: {:?}",
                scan.found()
            );
        }
    }

    /// Under `on_echo: fail` a hit fails the task; a clean response passes untouched.
    #[test]
    fn on_echo_fail_refuses_and_a_clean_response_passes() {
        let scan = echo("tok-0123456789", true);
        let (outcome, _) = scan.release(serde_json::json!(["ok", "tok-0123456789"]));
        let failure = outcome.expect_err("refused");
        assert_eq!(failure.code, SEC_ECHO);
        assert!(!failure.message.contains("tok-0123456789"));
        let clean = echo("tok-0123456789", true);
        let (outcome, warning) = clean.release(serde_json::json!({ "ok": true }));
        assert_eq!(outcome.expect("clean"), serde_json::json!({ "ok": true }));
        assert!(warning.is_none());
    }

    /// The three base64 alignments each find the credential inside a longer encoded string.
    #[test]
    fn base64_is_found_at_every_alignment() {
        const RAW: &[u8] = b"credential-0123456789";
        for prefix in ["", "a", "ab", "abc", "abcd"] {
            let mut whole = prefix.as_bytes().to_vec();
            whole.extend_from_slice(RAW);
            whole.extend_from_slice(b"-tail");
            for alphabet in [STANDARD, URL_SAFE] {
                let encoded = base64(&whole, alphabet);
                let found = (0..3).any(|offset| {
                    let stable = base64_stable(RAW, offset, alphabet);
                    !views::Needle::new(&stable).find_all(&encoded).is_empty()
                });
                assert!(found, "prefix {prefix:?}");
            }
        }
    }

    fn hex_of(raw: &str, upper: bool) -> String {
        raw.bytes()
            .map(|b| {
                if upper {
                    format!("{b:02X}")
                } else {
                    format!("{b:02x}")
                }
            })
            .collect()
    }

    /// The public scan a remote MCP transport uses: built from the connection's name and its
    /// bound call, it masks every form it reads, and its release names the connection, the count
    /// and the forms, or refuses under `on_echo: fail`.
    #[test]
    fn the_public_scan_masks_and_releases_like_a_fetch() {
        use nika_kernel::http::{CallConnection, RequestCredential};
        let call = |fails: bool| {
            CallConnection::new(
                "https://mcp.example.com",
                (
                    RequestCredential::new(
                        "https://mcp.example.com",
                        "Authorization",
                        nika_kernel::Secret::new("Bearer tok/en-123"),
                    ),
                    nika_kernel::Secret::new("tok/en-123"),
                ),
                BTreeMap::new(),
                fails,
            )
        };
        let scan = ConnectionEcho::new("api", &call(false));
        assert_eq!(scan.release(), Ok(None));
        let masked = scan.mask_bytes(br#"{"text":"tok\/en-123 and tok/en-123"}"#);
        assert_eq!(masked.as_deref(), Some(&br#"{"text":"*** and ***"}"#[..]));
        let mut text = "said tok/en-123".to_owned();
        scan.mask_text(&mut text);
        assert_eq!(text, "said ***");
        let mut value = serde_json::json!({ "tok/en-123": ["tok/en-123"] });
        scan.mask_value(&mut value);
        assert_eq!(value, serde_json::json!({ "***": ["***"] }));
        assert!(scan.found());
        assert_eq!(
            scan.release(),
            Ok(Some(
                "the response of connection `api` carried its credential 5 time(s) (json, raw) · \
                 masked as ***"
                    .to_owned()
            ))
        );
        let failing = ConnectionEcho::new("api", &call(true));
        assert_eq!(failing.mask_bytes(b"clean"), None);
        failing.mask_text(&mut "tok/en-123".to_owned());
        assert_eq!(
            failing.release(),
            Err(
                "the response of connection `api` carried its credential 1 time(s) (raw) · the \
                 connection declares on_echo: fail"
                    .to_owned()
            )
        );
    }
}
