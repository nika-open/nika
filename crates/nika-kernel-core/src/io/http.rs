// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! HTTP client traits — ISP decomposition of async HTTP operations.
//!
//! 2 atomic traits: `HttpGet`, `HttpPost`.
//! 1 super-trait: `HttpClient` (blanket for both).

use std::collections::BTreeMap;
use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;

/// HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HttpMethod {
    /// HTTP GET.
    Get,
    /// HTTP POST.
    Post,
    /// HTTP PUT.
    Put,
    /// HTTP PATCH.
    Patch,
    /// HTTP DELETE.
    Delete,
    /// HTTP HEAD.
    Head,
    /// HTTP OPTIONS.
    Options,
}

impl std::fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Get => f.write_str("GET"),
            Self::Post => f.write_str("POST"),
            Self::Put => f.write_str("PUT"),
            Self::Patch => f.write_str("PATCH"),
            Self::Delete => f.write_str("DELETE"),
            Self::Head => f.write_str("HEAD"),
            Self::Options => f.write_str("OPTIONS"),
        }
    }
}

/// An HTTP request.
///
/// `Debug` is hand-written: credential-bearing header VALUES are redacted
/// (`authorization` · `x-api-key` · `x-goog-api-key` · `cookie` · …) so a
/// `{:?}` log of a request can never leak an API key — the zeroize
/// guarantee on `Secret` would otherwise end at the header map.
#[derive(Clone)]
#[non_exhaustive]
pub struct HttpRequest {
    /// HTTP method.
    pub method: HttpMethod,
    /// Target URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Optional request body.
    pub body: Option<Bytes>,
    /// Request timeout.
    pub timeout: Option<Duration>,
    /// Whether to follow redirects.
    pub follow_redirects: bool,
    /// This request's own redirect limit: how many redirects it may follow, at most
    /// [`MAX_REDIRECTS_CEILING`] (a larger value is read as the ceiling). `None` keeps the
    /// client's configured limit.
    pub max_redirects: Option<u8>,
    /// The run's resolved secrets ([`RequestSecrets`]): on a redirect to another origin, a
    /// header that carries one is dropped, and a hop that would resend one in its URL or body is
    /// refused. Empty by default.
    pub secrets: RequestSecrets,
    /// A project connection's credential ([`RequestCredential`]), which the transport adds
    /// itself, per hop, to a request on its origin only, and which refuses a hop to any other
    /// origin. It never sits in [`Self::headers`]. `None` for every other request.
    pub credential: Option<RequestCredential>,
    /// The final statuses this request accepts ([`AcceptedStatuses`]). When given, the transport
    /// judges the status as soon as the answer's head arrives: an answer outside the set comes
    /// back with an empty body, its body neither read nor held to the size cap, so a cut, slow or
    /// oversized error page never hides the status (#2388). `None` reads every body, for a caller
    /// that reads the text of a refusal.
    pub accepted: Option<AcceptedStatuses>,
}

/// The final HTTP statuses a request accepts: the one judgment the transport makes at an answer's
/// head and its caller makes on the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AcceptedStatuses {
    /// Any 2xx.
    Success,
    /// Exactly these, a 2xx only when it is listed.
    Listed(Vec<u16>),
}

impl AcceptedStatuses {
    /// Whether `status` is one of them.
    #[must_use]
    pub fn admits(&self, status: u16) -> bool {
        match self {
            Self::Success => (200..300).contains(&status),
            Self::Listed(statuses) => statuses.contains(&status),
        }
    }
}

/// The run's resolved secrets, in the forms a value takes once rendered into a tool call (the
/// masker's needles: each value raw and JSON-escaped), as a request's transport reads them to
/// keep a secret to the origin the request names. A tool call carries them to its builtin, which
/// puts them on its requests. `Debug` prints how many there are, never a value.
#[derive(Clone, Default)]
pub struct RequestSecrets(std::sync::Arc<[Form]>);

/// One form of a secret, and the length of the secret as resolved, which decides how
/// [`RequestSecrets::masked`] looks for it.
#[derive(Clone)]
struct Form {
    text: Box<str>,
    raw_len: usize,
}

/// Below this length a secret is not looked for in a URL: a few characters ride inside an
/// ordinary path or query, and refusing on them would refuse ordinary redirects (the masker's
/// wide-scrub floor). A header and a body are judged on every secret, as the masker scrubs a
/// payload.
const URL_SECRET_MIN: usize = 8;

impl RequestSecrets {
    /// The forms in `values`, each read as a secret of its own length; an empty one is dropped
    /// (it would be found everywhere).
    #[must_use]
    pub fn new<I, S>(values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Box<str>>,
    {
        let kept: Vec<Form> = values
            .into_iter()
            .map(Into::<Box<str>>::into)
            .filter(|value| !value.is_empty())
            .map(|text| Form {
                raw_len: text.len(),
                text,
            })
            .collect();
        Self(kept.into())
    }

    /// The secrets in `raw`, each as resolved and JSON-escaped (the forms a value takes once
    /// rendered into a tool call), both judged by the length of the secret as resolved; an empty
    /// one is dropped.
    #[must_use]
    pub fn from_secrets<I, S>(raw: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut kept: Vec<Form> = Vec::new();
        for secret in raw {
            let secret = secret.as_ref();
            if secret.is_empty() {
                continue;
            }
            let escaped = serde_json::to_string(secret)
                .ok()
                .and_then(|quoted| Some(quoted.strip_prefix('"')?.strip_suffix('"')?.to_owned()));
            let raw_len = secret.len();
            kept.push(Form {
                text: secret.into(),
                raw_len,
            });
            kept.extend(
                escaped
                    .filter(|escaped| escaped != secret)
                    .map(|escaped| Form {
                        text: escaped.into(),
                        raw_len,
                    }),
            );
        }
        Self(kept.into())
    }

    /// Whether no secret was given.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The forms, as given.
    pub fn values(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|form| form.text.as_ref())
    }

    /// Whether `bytes` (a header value or a body) holds any of the secrets, as written or
    /// percent-encoded (`%XX`, and `+` for a space, as a form body or a query escapes them).
    #[must_use]
    pub fn found_in(&self, bytes: &[u8]) -> bool {
        self.holds(bytes, 1)
    }

    /// Whether `bytes` (a URL) holds a secret of at least eight bytes, as written or
    /// percent-encoded.
    #[must_use]
    pub fn found_in_url(&self, bytes: &[u8]) -> bool {
        self.holds(bytes, URL_SECRET_MIN)
    }

    /// Whether `host` (a host a server named, which the URL parser lowercased) holds any of the
    /// secrets, compared without regard to case: such a host is withheld from every message.
    #[must_use]
    pub fn found_in_host(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.values()
            .filter(|secret| !secret.is_empty())
            .any(|secret| host.contains(&secret.to_ascii_lowercase()))
    }

    /// `text` (an address a chain requested, a value an answer's header holds) with every secret in
    /// it masked as `***`. A secret of at least eight bytes is found as written, percent-encoded
    /// once or twice (`%XX` in either hex case, `+` for a space) and in any ASCII letter case, each
    /// of its forms (raw and JSON-escaped); a shorter one only exactly as given, in each form, as
    /// the masker scrubs a payload. The length is the secret's as resolved
    /// ([`Self::from_secrets`]), never a form's. Every hit is found before any is masked, and a run
    /// of masked characters reads `***` once. `None` when none is in it.
    #[must_use]
    pub fn masked(&self, text: &str) -> Option<String> {
        let written: View = (
            text.as_bytes().to_vec(),
            (0..text.len()).map(|at| (at, at + 1)).collect(),
        );
        let once = decoded(&written, false);
        let lowered: Vec<View> = [
            decoded(&written, true),
            decoded(&once, false),
            decoded(&once, true),
        ]
        .into_iter()
        .chain([once, written.clone()])
        .map(|(view, spans)| (view.to_ascii_lowercase(), spans))
        .collect();
        let mut hit = vec![false; text.len()];
        let mut mark = |(view, spans): &View, needle: &[u8]| {
            if needle.is_empty() || needle.len() > view.len() {
                return;
            }
            for (start, window) in view.windows(needle.len()).enumerate() {
                if window == needle {
                    hit[spans[start].0..spans[start + needle.len() - 1].1].fill(true);
                }
            }
        };
        for form in self.0.iter() {
            if form.raw_len < URL_SECRET_MIN {
                mark(&written, form.text.as_bytes());
                continue;
            }
            let needle = form.text.as_bytes().to_ascii_lowercase();
            for view in &lowered {
                mark(view, &needle);
            }
        }
        if !hit.contains(&true) {
            return None;
        }
        // A character any byte of which is masked is masked whole, each run of them once.
        let mut masked = String::with_capacity(text.len());
        let mut inside = false;
        for (at, ch) in text.char_indices() {
            if hit[at..at + ch.len_utf8()].contains(&true) {
                if !inside {
                    masked.push_str(SECRET_MASK);
                }
                inside = true;
            } else {
                inside = false;
                masked.push(ch);
            }
        }
        Some(masked)
    }

    /// Each secret of at least `min` bytes, looked for in three views of `bytes`: as written,
    /// percent-decoded with `+` read as a space (a form body), and percent-decoded with `+` kept (a
    /// URL, where `a+b%20c` spells `a+b c`).
    fn holds(&self, bytes: &[u8], min: usize) -> bool {
        let decoded = [percent_decoded(bytes, true), percent_decoded(bytes, false)];
        let views: Vec<std::borrow::Cow<'_, str>> = std::iter::once(bytes)
            .chain(decoded.iter().flatten().map(Vec::as_slice))
            .map(String::from_utf8_lossy)
            .collect();
        // A secret is UTF-8: it starts on a leading byte and ends on a complete character, so a
        // lossy view replaces no byte of an occurrence, and `str::contains` searches in linear
        // time.
        self.values()
            .filter(|secret| secret.len() >= min)
            .any(|secret| views.iter().any(|view| view.contains(secret)))
    }
}

/// How an error names a host: as written, or « another origin » when it was withheld (empty).
#[must_use]
pub fn named_host(host: &str) -> std::borrow::Cow<'_, str> {
    if host.is_empty() {
        std::borrow::Cow::Borrowed("another origin")
    } else {
        std::borrow::Cow::Owned(format!("`{host}`"))
    }
}

/// `bytes` with every `%XX` escape decoded, whichever reserved set and hex case the encoder
/// chose, and every `+` read as a space when `plus_is_space`; `None` when the view would equal
/// one already taken (the bytes as written, or the view with `+` as a space).
fn percent_decoded(bytes: &[u8], plus_is_space: bool) -> Option<Vec<u8>> {
    let escapes = bytes.contains(&b'%');
    let pluses = bytes.contains(&b'+');
    let differs = if plus_is_space {
        escapes || pluses
    } else {
        escapes && pluses
    };
    if !differs {
        return None;
    }
    let mut plain = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        match byte {
            b'+' if plus_is_space => plain.push(b' '),
            b'%' => match escaped(tail) {
                Some((value, after)) => {
                    plain.push(value);
                    rest = after;
                }
                None => plain.push(b'%'),
            },
            other => plain.push(other),
        }
    }
    Some(plain)
}

/// A view of a text and, for each of its bytes, the span of the text it comes from.
type View = (Vec<u8>, Vec<(usize, usize)>);

/// `view` with every `%XX` escape decoded, and every `+` read as a space when `plus_is_space`, each
/// byte still tied to the span of the text it comes from: decoding a decoded view reads a double
/// encoding (`%2520`), as the connection echo scan does.
fn decoded((view, spans): &View, plus_is_space: bool) -> View {
    let mut bytes = Vec::with_capacity(view.len());
    let mut from = Vec::with_capacity(view.len());
    let mut at = 0;
    while let Some(&byte) = view.get(at) {
        let (value, width) = match byte {
            b'+' if plus_is_space => (b' ', 1),
            b'%' => view
                .get(at + 1..)
                .and_then(escaped)
                .map_or((b'%', 1), |(value, _)| (value, 3)),
            _ => (byte, 1),
        };
        bytes.push(value);
        from.push((spans[at].0, spans[at + width - 1].1));
        at += width;
    }
    (bytes, from)
}

/// The byte two hex digits at the start of `tail` spell, and what follows them.
fn escaped(tail: &[u8]) -> Option<(u8, &[u8])> {
    let [high, low, after @ ..] = tail else {
        return None;
    };
    Some(((hex(*high)? << 4) | hex(*low)?, after))
}

const fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

impl std::fmt::Debug for RequestSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RequestSecrets({} forms)", self.0.len())
    }
}

/// A credential the transport adds to the requests of one origin, for a project connection
/// (ADR-157): the origin it is bound to, the header it rides and the value that header carries
/// (the scheme already applied, `Bearer <credential>`).
///
/// It is a field of its own and never a header of [`HttpRequest::headers`]: a header map is
/// printed and carried from layer to layer, and its rules are written for header names known in
/// advance, while a connection's header name is chosen by its operator. `Debug` prints the origin
/// and the header name, never the value.
#[derive(Clone)]
pub struct RequestCredential {
    origin: String,
    header: String,
    value: crate::infra::secret::Secret,
}

impl RequestCredential {
    /// A credential bound to `origin`, the ASCII serialization of a URL origin
    /// (`https://api.example.com`, the default port omitted), sent in `header` as `value`.
    #[must_use]
    pub fn new(
        origin: impl Into<String>,
        header: impl Into<String>,
        value: crate::infra::secret::Secret,
    ) -> Self {
        Self {
            origin: origin.into(),
            header: header.into(),
            value,
        }
    }

    /// The origin the credential is bound to.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The header it rides.
    #[must_use]
    pub fn header(&self) -> &str {
        &self.header
    }

    /// The header's value, for the transport that sends it.
    #[must_use]
    pub const fn value(&self) -> &crate::infra::secret::Secret {
        &self.value
    }
}

/// What `nika:fetch` needs to call one project connection (ADR-157): its base URL (the WHATWG
/// serialization the path resolves under), the credential the transport attaches, the
/// connection's literal headers, and whether an echo of the credential fails the task. The run
/// builds it from the connection the call names; `Debug` never prints the credential.
#[derive(Clone, Debug)]
pub struct CallConnection {
    base_url: String,
    credential: RequestCredential,
    raw: crate::infra::secret::Secret,
    headers: BTreeMap<String, String>,
    echo_fails: bool,
}

impl CallConnection {
    /// A connection call under `base_url`, sending `credential` (whose value is `raw` with the
    /// connection's scheme applied), with the connection's literal `headers`; `echo_fails` when
    /// the connection declares `on_echo: fail`.
    #[must_use]
    pub fn new(
        base_url: impl Into<String>,
        (credential, raw): (RequestCredential, crate::infra::secret::Secret),
        headers: BTreeMap<String, String>,
        echo_fails: bool,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            credential,
            raw,
            headers,
            echo_fails,
        }
    }

    /// The credential as the store holds it, without the scheme: what a response's echo of it is
    /// looked for as.
    #[must_use]
    pub const fn raw(&self) -> &crate::infra::secret::Secret {
        &self.raw
    }

    /// The base URL a path resolves under.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The credential the transport attaches.
    #[must_use]
    pub const fn credential(&self) -> &RequestCredential {
        &self.credential
    }

    /// The connection's literal headers.
    #[must_use]
    pub const fn headers(&self) -> &BTreeMap<String, String> {
        &self.headers
    }

    /// Whether a response that carries the credential back fails the task.
    #[must_use]
    pub const fn echo_fails(&self) -> bool {
        self.echo_fails
    }
}

impl std::fmt::Debug for RequestCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestCredential")
            .field("origin", &self.origin)
            .field("header", &self.header)
            .field("value", &"***")
            .finish()
    }
}

impl HttpRequest {
    /// Create a GET request for the given URL.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout: None,
            follow_redirects: true,
            max_redirects: None,
            secrets: RequestSecrets::default(),
            credential: None,
            accepted: None,
        }
    }

    /// Create a POST request for the given URL.
    #[must_use]
    pub fn post(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Post,
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout: None,
            follow_redirects: true,
            max_redirects: None,
            secrets: RequestSecrets::default(),
            credential: None,
            accepted: None,
        }
    }
}

/// An HTTP response.
///
/// `Debug` is hand-written: `set-cookie` (and sibling credential headers)
/// values are redacted — session tokens are credentials too.
#[derive(Clone)]
#[non_exhaustive]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers — the IMPL CONTRACT every producer upholds
    /// (reqwest natively · mocks at enqueue): names are LOWERCASE, and
    /// repeated field lines arrive COMMA-JOINED per RFC 9110 §5.2
    /// (`set-cookie` excepted: comma-unsafe, last wins). Consumers may
    /// exact-match lowercase keys (`headers.get("content-type")`).
    pub headers: BTreeMap<String, String>,
    /// Response body: empty when the request named the statuses it accepts
    /// ([`HttpRequest::accepted`]) and this one is not among them.
    pub body: Bytes,
    /// Final URL after redirects.
    pub final_url: String,
    /// Every answer of the request's redirect chain, in order, this response last. Empty when the
    /// transport does not record its hops (a test double, for one).
    pub hops: Vec<RedirectHop>,
}

impl HttpResponse {
    /// Create a new HTTP response.
    #[must_use]
    pub fn new(
        status: u16,
        headers: BTreeMap<String, String>,
        body: Bytes,
        final_url: impl Into<String>,
    ) -> Self {
        Self {
            status,
            headers,
            body,
            final_url: final_url.into(),
            hops: Vec::new(),
        }
    }

    /// The same response, with the answers of its redirect chain (this response last).
    #[must_use]
    pub fn with_hops(mut self, hops: Vec<RedirectHop>) -> Self {
        self.hops = hops;
        self
    }
}

/// The most redirects one request may follow, whatever it asks for: the bound `nika:fetch`
/// `redirects.max` is judged against.
pub const MAX_REDIRECTS_CEILING: u8 = nika_cap::MAX_FETCH_REDIRECTS;

/// One answer of a redirect chain, as the transport received it: the URL it requested, the
/// status, the `Location` the server sent, the content type, and the time from sending the
/// request to the answer's head.
///
/// `url` is the URL the transport requested, as it held it; a reader that shows it strips its
/// userinfo. `location` is the header as the server wrote it, never resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RedirectHop {
    /// The URL this answer came from.
    pub url: String,
    /// Its HTTP status.
    pub status: u16,
    /// Its `Location` header, as the server wrote it.
    pub location: Option<String>,
    /// Its `Content-Type` header.
    pub content_type: Option<String>,
    /// From sending the request to receiving the answer's head; `None` when the transport did
    /// not time it.
    pub elapsed: Option<Duration>,
    /// Its response headers in the order the transport hands them over (#2331): names lowercase,
    /// a repeated header kept as separate entries (its values together), a credential's value
    /// (`set-cookie`, the kernel's credential list) redacted, at most [`MAX_HOP_HEADERS`] entries
    /// and [`MAX_HOP_HEADER_BYTES`] bytes. Empty when the transport did not record them.
    pub headers: Vec<(String, String)>,
    /// How many headers the bound left out.
    pub headers_left_out: usize,
}

/// The most response headers one answer keeps (#2331).
pub const MAX_HOP_HEADERS: usize = 64;

/// The most bytes (names and values) of response headers one answer keeps (#2331).
pub const MAX_HOP_HEADER_BYTES: usize = 16 * 1024;

/// What a redacted header value reads as.
const REDACTED: &str = "[redacted]";

/// What a secret reads as once masked in an answer ([`RequestSecrets::masked`]): the run's own
/// marker for a secret, as its masker writes it everywhere else.
const SECRET_MASK: &str = "***";

impl RedirectHop {
    /// One answer of a chain.
    #[must_use]
    pub fn new(url: impl Into<String>, status: u16) -> Self {
        Self {
            url: url.into(),
            status,
            location: None,
            content_type: None,
            elapsed: None,
            headers: Vec::new(),
            headers_left_out: 0,
        }
    }

    /// The answer's response headers, as received: each name lowercased, a value that carries
    /// a credential ([`is_credential_header`]: `set-cookie`, `www-authenticate`, an API key, a
    /// credential-shaped name) redacted, the rest kept in order until [`MAX_HOP_HEADERS`]
    /// entries or [`MAX_HOP_HEADER_BYTES`] bytes; what is past the bound is counted, not kept.
    #[must_use]
    pub fn with_headers(mut self, headers: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut kept = Vec::new();
        let (mut bytes, mut left_out) = (0_usize, 0_usize);
        for (name, value) in headers {
            let name = name.to_ascii_lowercase();
            let value = if is_credential_header(&name) {
                REDACTED.to_owned()
            } else {
                value
            };
            let size = name.len() + value.len();
            if kept.len() == MAX_HOP_HEADERS || bytes + size > MAX_HOP_HEADER_BYTES {
                left_out += 1;
                continue;
            }
            bytes += size;
            kept.push((name, value));
        }
        self.headers = kept;
        self.headers_left_out = left_out;
        self
    }

    /// The headers as a workflow reads them: `[{name, value}, …]` in the order the transport
    /// hands them over (a repeated header's values together, where its name first appears).
    /// [`Self::headers`] is a public field anyone can set without [`Self::with_headers`], so the
    /// projection lowercases each name and redacts each credential again.
    #[must_use]
    pub fn headers_value(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.headers
                .iter()
                .map(|(name, value)| {
                    let value = if is_credential_header(name) {
                        REDACTED
                    } else {
                        value.as_str()
                    };
                    serde_json::json!({"name": name.to_ascii_lowercase(), "value": value})
                })
                .collect(),
        )
    }

    /// The time from sending the request to receiving the answer's head.
    #[must_use]
    pub fn with_elapsed(mut self, elapsed: Duration) -> Self {
        self.elapsed = Some(elapsed);
        self
    }

    /// The answer's `Location` header.
    #[must_use]
    pub fn with_location(mut self, location: Option<String>) -> Self {
        self.location = location;
        self
    }

    /// The answer's `Content-Type` header.
    #[must_use]
    pub fn with_content_type(mut self, content_type: Option<String>) -> Self {
        self.content_type = content_type;
        self
    }

    /// This answer with every secret of `secrets` masked ([`RequestSecrets::masked`]) in its URL,
    /// its `Location`, its `Content-Type` and its header values: what a reader of the answer sees,
    /// never what the chain compared.
    #[must_use]
    pub fn masked(mut self, secrets: &RequestSecrets) -> Self {
        let mask = |text: &mut String| {
            if let Some(masked) = secrets.masked(text) {
                *text = masked;
            }
        };
        mask(&mut self.url);
        let named = [self.location.as_mut(), self.content_type.as_mut()];
        let values = self.headers.iter_mut().map(|(_, value)| value);
        named.into_iter().flatten().chain(values).for_each(mask);
        self
    }

    /// The hop as a workflow reads it, the one projection the output and an error's details
    /// share: `{url, status_code, location, content_type, elapsed_ms}`. `url` keeps its query
    /// (where a redirect leads is often in it) and drops its userinfo and fragment; `location`
    /// is the header as written; a missing header, or a time not taken, is `null`.
    #[must_use]
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "url": shown_url(&self.url),
            "status_code": self.status,
            "location": self.location,
            "content_type": self.content_type,
            "elapsed_ms": self
                .elapsed
                .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)),
        })
    }
}

/// A requested URL as a hop shows it: without its fragment (never sent) and without the userinfo
/// of its authority (`scheme://user:pass@host` → `scheme://host`). The transport hands its hops
/// serialized URLs, whose authority runs from `//` to the next `/`, `?` or `#`.
fn shown_url(url: &str) -> String {
    let sent = url.split_once('#').map_or(url, |(sent, _)| sent);
    let Some((scheme, rest)) = sent.split_once("://") else {
        return sent.to_owned();
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}{tail}")
}

/// A streaming HTTP response.
#[non_exhaustive]
pub struct HttpStreamResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// Final URL after redirects.
    pub final_url: String,
    /// Content length (if known from header).
    pub content_length: Option<u64>,
    /// Body as an async stream of chunks.
    pub body: Pin<Box<dyn Stream<Item = Result<Bytes, HttpError>> + Send>>,
}

impl HttpStreamResponse {
    /// Create a new streaming HTTP response.
    ///
    /// Required by invariant #19 (`#[non_exhaustive]` + `pub fn new()`).
    #[must_use]
    pub fn new(
        status: u16,
        headers: BTreeMap<String, String>,
        final_url: impl Into<String>,
        content_length: Option<u64>,
        body: Pin<Box<dyn Stream<Item = Result<Bytes, HttpError>> + Send>>,
    ) -> Self {
        Self {
            status,
            headers,
            final_url: final_url.into(),
            content_length,
            body,
        }
    }
}

/// Header names whose VALUE is a credential (compared case-insensitively).
///
/// ONE list, two duties, because they ask the same question:
///
/// 1. **Redaction** — the value is `***` in `Debug` output. Names stay
///    visible: presence is diagnostic signal, values are credentials.
/// 2. **Cross-origin redirect** — the header is DROPPED when a redirect
///    leaves the origin the caller addressed ([`is_credential_header`],
///    consumed by `nika-http`).
///
/// The two duties used to own separate lists with the same name, in two
/// crates, and they diverged (2026-08-02). The redaction list knew
/// `x-api-key` was a credential; the redirect list — copied from a
/// general-purpose HTTP client that has never heard of it — did not. So
/// a 302 from a provider endpoint forwarded a live API key to the
/// redirect target, and `nika:fetch` teaches authors to put their
/// secret in exactly that header.
///
/// Whatever this engine SENDS as auth belongs here. `check-credential-
/// headers.sh` fails the build when a source inserts an auth header this
/// list does not name — the list cannot silently fall behind the wires
/// again.
///
/// Response-only names (`set-cookie`, `www-authenticate`,
/// `authentication-info`) are harmless in the request-strip duty: they are
/// never present to drop. A third duty reads them: the response headers
/// `nika:fetch` shows (`response.headers: true`, #2331) read `[redacted]`
/// for every name [`is_credential_header`] answers for.
pub const SENSITIVE_HEADERS: [&str; 20] = [
    "authorization",
    "proxy-authorization",
    "www-authenticate",
    "proxy-authenticate",
    "authentication-info",
    "proxy-authentication-info",
    "cookie",
    "cookie2",
    "set-cookie",
    "set-cookie2",
    "x-api-key",
    "x-goog-api-key",
    "xi-api-key",
    "api-key",
    "apikey",
    "x-auth-token",
    "x-subject-token",
    "x-csrf-token",
    "x-amzn-remapped-authorization",
    "access-token",
];

/// The words that make a header name credential-shaped wherever they sit in it.
const CREDENTIAL_WORDS: [&str; 13] = [
    "token",
    "secret",
    "session",
    "api-key",
    "api_key",
    "apikey",
    "cookie",
    "jwt",
    "password",
    "credential",
    "access-key",
    "access_key",
    "accesskey",
];

/// True when `name` carries a credential (case-insensitive): a
/// [`SENSITIVE_HEADERS`] entry, or a credential-shaped name, one that
/// contains `token`, `secret`, `session`, `api-key` (`api_key`, `apikey`),
/// `cookie`, `jwt`, `password`, `credential`, `access-key` (`access_key`,
/// `accesskey`), the CORS header `access-control-allow-credentials`
/// excepted, or `auth` outside the `content-*` family. The shape catches a
/// vendor's header the list has never heard of (`x-amz-security-token`,
/// `x-session-id`) at the price of hiding a harmless one; the list stays
/// the gate's source of truth for what this engine sends.
#[must_use]
pub fn is_credential_header(name: &str) -> bool {
    SENSITIVE_HEADERS
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
        || credential_shaped(name)
}

/// A name that contains one of [`CREDENTIAL_WORDS`] (the CORS header
/// [`CORS_ALLOW_CREDENTIALS`] excepted), or `auth` outside `content-*`.
fn credential_shaped(name: &str) -> bool {
    let contains = |word: &str| {
        name.as_bytes()
            .windows(word.len())
            .any(|window| window.eq_ignore_ascii_case(word.as_bytes()))
    };
    // One exact name, never the whole `access-control-*` family: a non-standard
    // `access-control-session-token` still carries a credential.
    let cors_flag = name.eq_ignore_ascii_case(CORS_ALLOW_CREDENTIALS);
    // A `content-*` header describes the body.
    let content_family = name
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("content-"));
    (!cors_flag && CREDENTIAL_WORDS.iter().any(|word| contains(word)))
        || (contains("auth") && !content_family)
}

/// The CORS response header that says whether a request may carry credentials: its name holds
/// the word `credential`, its value (`true`) holds none.
const CORS_ALLOW_CREDENTIALS: &str = "access-control-allow-credentials";

fn redacted_headers(headers: &BTreeMap<String, String>) -> BTreeMap<&str, &str> {
    headers
        .iter()
        .map(|(k, v)| {
            if is_credential_header(k) {
                (k.as_str(), "***")
            } else {
                (k.as_str(), v.as_str())
            }
        })
        .collect()
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &redacted_headers(&self.headers))
            .field(
                "body",
                &self.body.as_ref().map(|b| format!("<{} bytes>", b.len())),
            )
            .field("timeout", &self.timeout)
            .field("follow_redirects", &self.follow_redirects)
            .field("max_redirects", &self.max_redirects)
            .field("secrets", &self.secrets)
            .field("credential", &self.credential)
            .field("accepted", &self.accepted)
            .finish()
    }
}

impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &redacted_headers(&self.headers))
            .field("body", &format_args!("<{} bytes>", self.body.len()))
            .field("final_url", &self.final_url)
            .field("hops", &self.hops.len())
            .finish()
    }
}

impl std::fmt::Debug for HttpStreamResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpStreamResponse")
            .field("status", &self.status)
            // Same redaction as HttpResponse — a streamed response's
            // set-cookie is a credential too (the raw map here was the
            // one Debug path that leaked · review swarm 2026-06-12).
            .field("headers", &redacted_headers(&self.headers))
            .field("final_url", &self.final_url)
            .field("content_length", &self.content_length)
            .field("body", &"<stream>")
            .finish()
    }
}

/// HTTP errors.
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum HttpError {
    /// Request timed out.
    #[error("HTTP request timed out after {duration_ms}ms")]
    Timeout {
        /// Timeout duration in milliseconds.
        duration_ms: u64,
    },

    /// Connection failed.
    #[error("HTTP connection failed: {reason}")]
    Connection {
        /// Connection failure reason.
        reason: String,
    },

    /// The host name leads to no address: its lookup failed or returned none, or the transport
    /// declined by its own rule to look it up (a reserved documentation name). Told apart from
    /// [`Self::Connection`], which carried it before, so a caller can say why a request failed
    /// (#2361); a caller that retries a failed connection retries this too.
    #[error("DNS lookup failed for {host}: {reason}")]
    Dns {
        /// The host name looked up.
        host: String,
        /// Why it led to no address.
        reason: String,
    },

    /// The TLS handshake failed: the certificate, its name, or the protocol. Told apart from
    /// [`Self::Connection`], which carried it before (#2361); a caller that retries a failed
    /// connection retries this too.
    #[error("TLS handshake failed: {reason}")]
    Tls {
        /// What the TLS library reported, with the origin it was talking to.
        reason: String,
    },

    /// SSRF protection blocked the URL.
    #[error("SSRF blocked: {}{url}", other_scheme(.url).map(|scheme| format!("blocked scheme {scheme}: ")).unwrap_or_default())]
    SsrfBlocked {
        /// The blocked URL.
        url: String,
    },

    /// The URL's host is outside the workflow's declared `permits.net.http`
    /// allowlist (spec `01-envelope.md` §permits). Distinct from
    /// [`Self::SsrfBlocked`] (the engine's always-on private-range floor):
    /// this is the WORKFLOW's declared capability boundary, enforced on
    /// EVERY redirect hop. The builtin maps it to `NIKA-SEC-004`
    /// (`security_error` · non-transient · never fed back to an `agent:`
    /// model — a capability boundary is not negotiation material).
    #[error("host outside permits.net.http: {host}")]
    HostNotAllowed {
        /// The denied host (bracket-free for IPv6 · matches how permits
        /// are written).
        host: String,
    },

    /// A request that carries a project connection's credential would reach another origin, by
    /// its own URL or by a redirect: refused before any contact. Names the host, never the
    /// credential.
    #[error("a connection's request may not leave its origin: it would reach {}", named_host(.host))]
    ConnectionLeftOrigin {
        /// The other origin's host; empty when it holds one of the run's secrets (a host a
        /// redirect names is the server's choice, so it is withheld rather than printed).
        host: String,
    },

    /// A request that carries a project connection's credential sets a header the transport keeps
    /// for itself (`Host`, `Forwarded`, the `X-Forwarded` family, `X-Real-IP`, `True-Client-IP`,
    /// a hop-by-hop header): refused before it is sent.
    #[error("a connection's request may not set `{header}`: the transport keeps it for itself")]
    ConnectionKeptHeader {
        /// The header as the request named it.
        header: String,
    },

    /// Response body too large.
    #[error("HTTP response too large: {size} bytes (max {max})")]
    TooLarge {
        /// Actual size.
        size: u64,
        /// Maximum allowed size.
        max: u64,
    },

    /// Unsupported operation.
    #[error("HTTP operation unsupported: {reason}")]
    Unsupported {
        /// Description.
        reason: String,
    },

    /// A redirect to another origin would resend one of the run's secrets in its URL, or in the
    /// body a 307 or 308 keeps: the hop is refused before any contact. Names the host, never the
    /// secret.
    #[error(
        "redirect to another origin refused: {} would receive a secret in {carrier}",
        named_host(.host)
    )]
    RedirectWouldCarrySecret {
        /// The host the redirect pointed to; empty when it holds one of the run's secrets (the
        /// server chose it, so it is withheld rather than printed).
        host: String,
        /// Where the secret sat: `the URL` or `the request body`.
        carrier: &'static str,
    },

    /// The redirect chain came back to a URL it had already requested: a loop, told apart from
    /// a long chain. Not transient: the same request loops again.
    #[error("redirect loop: hop {} went back to the URL of hop {}", .hops.len(), .first + 1)]
    RedirectLoop {
        /// The zero-based hop whose URL the chain requested again.
        first: usize,
        /// The answers received, in order; the last one points back to `first`.
        hops: Vec<RedirectHop>,
    },

    /// The redirect chain was longer than the request's limit. Not transient.
    #[error("too many redirects (max {max})")]
    TooManyRedirects {
        /// The limit the request ran under.
        max: u8,
        /// The answers received, in order; the last one is a redirect not followed.
        hops: Vec<RedirectHop>,
    },

    /// Other HTTP error.
    ///
    /// Retryability contract: consumers treat `Other` as NON-transient
    /// (only `Timeout`/`Connection` earn a retry — the fetch builtin's
    /// table). Impls MUST map genuinely transient transport conditions
    /// to those variants, never park them here.
    #[error("HTTP error: {reason}")]
    Other {
        /// Error description.
        reason: String,
    },
}

impl HttpError {
    /// The scheme of a blocked URL, when it is why the URL was blocked: neither `http` nor
    /// `https`, it is refused before anything reads where the URL leads. `None` for any other
    /// error.
    #[must_use]
    pub fn blocked_scheme(&self) -> Option<&str> {
        match self {
            Self::SsrfBlocked { url } => other_scheme(url),
            _ => None,
        }
    }
}

/// The scheme `url` starts with, unless it is `http` or `https`: a letter, then letters, digits,
/// `+`, `-` and `.`, up to the first `:` (RFC 3986 §3.1).
fn other_scheme(url: &str) -> Option<&str> {
    let (scheme, _) = (url.trim_start_matches(|c: char| c <= ' ')).split_once(':')?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && (scheme.bytes()).all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte));
    let known = ["http", "https"];
    (named && !known.iter().any(|http| scheme.eq_ignore_ascii_case(http))).then_some(scheme)
}

/// HTTP GET operations.
#[trait_variant::make(HttpGetDyn: Send)]
pub trait HttpGet: Send + Sync {
    /// Send a GET request.
    ///
    /// CANCEL SAFETY: cancel-safe. Dropping the future aborts the socket
    /// read via `reqwest` / `hyper` drop logic. Response bytes not yet
    /// read are discarded by the transport; the server-side effect of
    /// GET is (by HTTP spec) idempotent and retryable.
    async fn get(&self, request: HttpRequest) -> Result<HttpResponse, HttpError>;
}

/// HTTP POST operations (includes streaming responses).
#[trait_variant::make(HttpPostDyn: Send)]
pub trait HttpPost: Send + Sync {
    /// Whether this effect guarantees one transport attempt per `post`, with
    /// no protocol retries, and honors `follow_redirects = false` exactly.
    /// Defaults to refusal for custom effects. This says nothing about billing.
    fn supports_single_attempt(&self) -> bool {
        false
    }

    /// Send a POST request.
    ///
    /// CANCEL SAFETY: NOT cancel-safe at the application layer. A dropped
    /// future may have already delivered the request body to the remote
    /// (causing a mutation) while the response read was cancelled. Callers
    /// on non-idempotent paths MUST pair POST with an idempotency key or
    /// accept that retry-on-cancel may double-commit.
    async fn post(&self, request: HttpRequest) -> Result<HttpResponse, HttpError>;

    /// Send a request and receive a streaming response.
    ///
    /// CANCEL SAFETY: cancel-safe from the reader side (drop the stream
    /// and the connection is released). Request-side safety follows
    /// `post` rules above.
    async fn send_streaming(&self, request: HttpRequest) -> Result<HttpStreamResponse, HttpError>;
}

/// Full HTTP client — blanket super-trait.
pub trait HttpClient: HttpGet + HttpPost {}
impl<T: HttpGet + HttpPost> HttpClient for T {}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2331 · a hop's headers: lowercase names, repeats kept apart and in order, a credential
    /// redacted, the bound counted rather than kept.
    #[test]
    fn hop_headers_keep_order_and_repeats_and_redact_credentials() {
        let hop = RedirectHop::new("https://a.test/", 200).with_headers([
            ("Link".to_owned(), "</ls>; rel=\"linkset\"".to_owned()),
            ("Set-Cookie".to_owned(), "sid=secret".to_owned()),
            ("link".to_owned(), "</next>; rel=\"next\"".to_owned()),
            ("X-Api-Key".to_owned(), "k-123".to_owned()),
        ]);
        assert_eq!(
            hop.headers,
            [
                ("link".to_owned(), "</ls>; rel=\"linkset\"".to_owned()),
                ("set-cookie".to_owned(), "[redacted]".to_owned()),
                ("link".to_owned(), "</next>; rel=\"next\"".to_owned()),
                ("x-api-key".to_owned(), "[redacted]".to_owned()),
            ]
        );
        assert_eq!(hop.headers_left_out, 0);
        assert_eq!(
            hop.headers_value()[0],
            serde_json::json!({"name": "link", "value": "</ls>; rel=\"linkset\""})
        );
        let many = RedirectHop::new("https://a.test/", 200)
            .with_headers((0..MAX_HOP_HEADERS + 3).map(|n| (format!("x-{n}"), "v".to_owned())));
        assert_eq!(
            (many.headers.len(), many.headers_left_out),
            (MAX_HOP_HEADERS, 3)
        );
        let big = RedirectHop::new("https://a.test/", 200).with_headers([
            ("x-big".to_owned(), "v".repeat(MAX_HOP_HEADER_BYTES)),
            ("x-small".to_owned(), "v".to_owned()),
        ]);
        assert_eq!(big.headers, [("x-small".to_owned(), "v".to_owned())]);
        assert_eq!(big.headers_left_out, 1);
    }

    /// #2331 · every credential header reads `[redacted]` in any case: the seven the spec
    /// requires, the response-side credentials the list adds, and a credential-shaped name; a
    /// name outside them keeps its value. A `pub` field set without `with_headers` is redacted
    /// again where it becomes output.
    #[test]
    fn every_credential_header_is_redacted_in_any_case() {
        let required = [
            "set-cookie",
            "set-cookie2",
            "authorization",
            "proxy-authorization",
            "www-authenticate",
            "cookie",
            "cookie2",
        ];
        let added = [
            "proxy-authenticate",
            "authentication-info",
            "proxy-authentication-info",
            "x-subject-token",
            "x-csrf-token",
            "x-amzn-remapped-authorization",
            "access-token",
        ];
        let shaped = [
            "x-amz-security-token",
            "x-session-id",
            "x-client-secret",
            "x-vendor-api-key",
            "x_api_key",
            "x-apikey",
            "x-cookie-jar",
            "x-oauth-scopes",
            "x-jwt-assertion",
            "x-user-password",
            "x-goog-credential",
            "x-access-key",
            "x_access_key",
            "x-accesskey-id",
            "access-control-session-token",
        ];
        let kept = [
            "content-type",
            "content-authoring-tool",
            "link",
            "etag",
            "cache-control",
            "x-request-id",
            "location",
            "access-control-allow-credentials",
        ];
        let cases = |name: &str| {
            let title: String = name
                .split('-')
                .map(|part| {
                    let mut chars = part.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_ascii_uppercase().to_string() + chars.as_str()
                    })
                })
                .collect::<Vec<_>>()
                .join("-");
            [name.to_owned(), name.to_ascii_uppercase(), title]
        };
        for (names, redacted) in [
            (&required[..], true),
            (&added[..], true),
            (&shaped[..], true),
            (&kept[..], false),
        ] {
            for name in names.iter().flat_map(|name| cases(name)) {
                assert_eq!(is_credential_header(&name), redacted, "{name}");
                let shown = if redacted { "[redacted]" } else { "v-1" };
                let hop = RedirectHop::new("https://a.test/", 200)
                    .with_headers([(name.clone(), "v-1".to_owned())]);
                assert_eq!(
                    hop.headers,
                    [(name.to_ascii_lowercase(), shown.to_owned())],
                    "{name}"
                );
                let mut set_directly = RedirectHop::new("https://a.test/", 200);
                set_directly.headers = vec![(name.clone(), "v-1".to_owned())];
                assert_eq!(
                    set_directly.headers_value(),
                    serde_json::json!([{"name": name.to_ascii_lowercase(), "value": shown}]),
                    "{name}"
                );
            }
        }
        for name in required.iter().chain(&added) {
            assert!(SENSITIVE_HEADERS.contains(name), "{name} is listed");
        }
    }

    /// A secret is found as written and percent-encoded, whichever hex case and space form the
    /// encoder chose; a stray `%` stays a `%`; the URL floor spares a short secret there only.
    #[test]
    fn request_secrets_read_raw_and_percent_encoded_forms() {
        let odd = RequestSecrets::new(["a/b c+de"]);
        for text in [
            "x=a/b c+de",
            "x=a%2Fb+c%2Bde",
            "x=a%2fb%20c%2bde",
            "x=%61%2F%62%20%63%2B%64%65",
        ] {
            assert!(odd.found_in(text.as_bytes()), "{text}");
            assert!(odd.found_in_url(text.as_bytes()), "{text}");
        }
        for text in ["x=a%2Fb", "x=a%2Fb%2", "x=a%zzb c+de", "%", ""] {
            assert!(!odd.found_in(text.as_bytes()), "{text}");
        }
        assert_eq!(percent_decoded(b"100%", true), Some(b"100%".to_vec()));
        assert_eq!(percent_decoded(b"plain", true), None);
        assert_eq!(
            percent_decoded(b"a%20b", false),
            None,
            "equal to the form view"
        );

        // A `+` that is part of the secret, beside a character the encoder escaped: only the
        // view that keeps `+` sees it.
        let plus = RequestSecrets::new(["key+with space"]);
        assert!(plus.found_in_url(b"https://elsewhere.test/?k=key+with%20space"));
        assert!(plus.found_in(b"k=key%2Bwith+space"));
        assert!(
            !plus.found_in(b"k=key+with+space"),
            "a form would have escaped that +"
        );

        // Bytes that are not UTF-8 around an occurrence do not hide it.
        let mut binary = vec![0xff, 0xe2];
        binary.extend_from_slice(b"a/b c+de");
        binary.push(0xc3);
        assert!(odd.found_in(&binary));

        let short = RequestSecrets::new(["482913", ""]);
        assert_eq!(format!("{short:?}"), "RequestSecrets(1 forms)");
        assert!(short.found_in(b"{\"code\":\"482913\"}"));
        assert!(!short.found_in_url(b"https://elsewhere.test/482913"));
        assert!(RequestSecrets::default().is_empty());
        assert_eq!(short.values().collect::<Vec<_>>(), ["482913"]);
    }

    /// A secret of eight bytes or more is masked as written, percent-encoded once or twice
    /// (either hex case, `+` or `%20` for a space) and in any letter case, each run of it once; text
    /// with no secret is left alone.
    #[test]
    fn a_long_secret_is_masked_in_every_form_an_address_carries() {
        let secrets = RequestSecrets::new(["Pa ss/wörd"]);
        for (text, masked) in [
            (
                "https://h.test/a?k=Pa%20ss%2Fw%C3%B6rd&n=1",
                "https://h.test/a?k=***&n=1",
            ),
            (
                "https://h.test/a?k=Pa+ss%2fw%c3%b6rd",
                "https://h.test/a?k=***",
            ),
            ("/b?k=%50%61%20ss/wörd#f", "/b?k=***#f"),
            ("/b?k=Pa%2520ss%252Fw%25C3%25B6rd", "/b?k=***"),
            ("/b?k=Pa%2Bss%252Fwörd", "/b?k=***"),
            ("/b/pa ss/WÖRD/pa%20SS/wörd", "/b/pa ss/WÖRD/***"),
            ("Pa ss/wördpa%20ss/wörd", "***"),
        ] {
            assert_eq!(secrets.masked(text).as_deref(), Some(masked), "{text}");
        }
        for text in ["https://h.test/a?k=Pa%20s", "100%", "%25", ""] {
            assert_eq!(secrets.masked(text), None, "{text}");
        }
        assert_eq!(RequestSecrets::default().masked("https://h.test/"), None);
        let host = RequestSecrets::new(["SubDomain-Key9"]);
        assert_eq!(
            host.masked("https://subdomain-key9.example/x").as_deref(),
            Some("https://***.example/x")
        );
    }

    /// A secret shorter than eight bytes is masked only exactly as given, raw or JSON-escaped:
    /// never decoded, never in another case. At eight bytes every form counts. The length is the
    /// secret's as resolved: a seven-byte secret whose JSON-escaped form has eight is short.
    #[test]
    fn a_short_secret_is_masked_only_as_given() {
        let short = RequestSecrets::from_secrets(["Ab\"c-77"]);
        assert_eq!(
            short.values().collect::<Vec<_>>(),
            ["Ab\"c-77", "Ab\\\"c-77"]
        );
        assert_eq!(short.masked("/x?k=Ab\"c-77").as_deref(), Some("/x?k=***"));
        assert_eq!(
            short.masked("{\"k\":\"Ab\\\"c-77\"}").as_deref(),
            Some("{\"k\":\"***\"}")
        );
        for text in [
            "/x?k=Ab%22c-77",
            "/x?k=ab\"c-77",
            "{\"k\":\"AB\\\"C-77\"}",
            "{\"k\":\"Ab%5C%22c-77\"}",
        ] {
            assert_eq!(short.masked(text), None, "{text}");
        }
        let seven = RequestSecrets::from_secrets(["Tok-007"]);
        assert_eq!(seven.masked("/x?t=Tok-007").as_deref(), Some("/x?t=***"));
        for text in ["/x?t=tok-007", "/x?t=Tok%2D007", "/x?t=Tok%252D007"] {
            assert_eq!(seven.masked(text), None, "{text}");
        }
        let eight = RequestSecrets::from_secrets(["Tok-0007", "ab\"cd-ef"]);
        for text in ["/x?t=tok-0007", "/x?t=Tok%2D0007", "/x?t=Tok%252D0007"] {
            assert_eq!(eight.masked(text).as_deref(), Some("/x?t=***"), "{text}");
        }
        for text in [
            "{\"k\":\"AB\\\"CD-EF\"}",
            "/x?k=ab%22cd-ef",
            "/x?k=AB%5C%22CD-EF",
        ] {
            assert!(
                eight
                    .masked(text)
                    .is_some_and(|masked| !masked.contains("cd-ef")),
                "{text}"
            );
        }
    }

    /// A secret inside another leaves no fragment of either.
    #[test]
    fn a_secret_inside_another_leaves_no_fragment() {
        let secrets = RequestSecrets::new(["abcdefgh", "abcdefgh-ijkl"]);
        assert_eq!(
            secrets
                .masked("/x?a=abcdefgh-ijkl&b=ABCDEFGH&c=abcdefgh%2Dijkl")
                .as_deref(),
            Some("/x?a=***&b=***&c=***")
        );
    }

    /// An answer is masked in its URL, its `Location`, its type and its header values, and keeps
    /// its status, its time and its headers' names.
    #[test]
    fn an_answer_is_masked_where_a_server_or_the_request_wrote_text() {
        let secrets = RequestSecrets::new(["Tok 42 Long"]);
        let hop = RedirectHop::new("https://h.test/a?t=Tok%2042%20Long", 302)
            .with_location(Some("/b?seen=tok+42+long".to_owned()))
            .with_content_type(Some("text/plain; x=tok%2042%20long".to_owned()))
            .with_elapsed(Duration::from_millis(3))
            .with_headers([("X-Echo".to_owned(), "TOK 42 LONG".to_owned())])
            .masked(&secrets);
        assert_eq!(
            (
                hop.url.as_str(),
                hop.location.as_deref(),
                hop.content_type.as_deref()
            ),
            (
                "https://h.test/a?t=***",
                Some("/b?seen=***"),
                Some("text/plain; x=***")
            )
        );
        assert_eq!(hop.headers, [("x-echo".to_owned(), "***".to_owned())]);
        assert_eq!(
            (hop.status, hop.elapsed),
            (302, Some(Duration::from_millis(3)))
        );
    }

    #[test]
    fn http_method_display() {
        assert_eq!(HttpMethod::Get.to_string(), "GET");
        assert_eq!(HttpMethod::Post.to_string(), "POST");
        assert_eq!(HttpMethod::Delete.to_string(), "DELETE");
    }

    #[test]
    fn http_request_get_defaults() {
        let req = HttpRequest::get("https://example.com");
        assert_eq!(req.method, HttpMethod::Get);
        assert_eq!(req.url, "https://example.com");
        assert!(req.headers.is_empty());
        assert!(req.body.is_none());
        assert!(req.timeout.is_none());
        assert!(req.follow_redirects);
    }

    #[test]
    fn http_request_post_defaults() {
        let req = HttpRequest::post("https://api.example.com/data");
        assert_eq!(req.method, HttpMethod::Post);
        assert!(req.follow_redirects);
    }

    #[test]
    fn http_response_new() {
        let resp = HttpResponse::new(
            200,
            BTreeMap::new(),
            Bytes::from_static(b"ok"),
            "https://example.com",
        );
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, Bytes::from_static(b"ok"));
    }

    #[test]
    fn a_hop_shows_its_query_and_hides_its_userinfo_and_fragment() {
        let hop = RedirectHop::new(
            "https://user:pass@resolver.test:8443/01/09506000134352?linkType=all#top",
            302,
        )
        .with_elapsed(Duration::from_millis(42))
        .with_location(Some("/next?x=1".to_owned()));
        assert_eq!(
            hop.to_value(),
            serde_json::json!({
                "url": "https://resolver.test:8443/01/09506000134352?linkType=all",
                "status_code": 302,
                "location": "/next?x=1",
                "content_type": null,
                "elapsed_ms": 42,
            })
        );
        for (raw, shown) in [
            ("http://h.test", "http://h.test"),
            ("http://a@h.test?q=@x", "http://h.test?q=@x"),
            ("http://h.test/p@q", "http://h.test/p@q"),
            ("not a url#frag", "not a url"),
        ] {
            assert_eq!(shown_url(raw), shown, "{raw}");
        }
    }

    #[test]
    fn http_error_timeout_display() {
        let err = HttpError::Timeout { duration_ms: 5000 };
        assert_eq!(err.to_string(), "HTTP request timed out after 5000ms");
    }

    #[test]
    fn http_error_ssrf_display() {
        let err = HttpError::SsrfBlocked {
            url: "http://169.254.169.254".into(),
        };
        assert_eq!(err.to_string(), "SSRF blocked: http://169.254.169.254");
        assert_eq!(err.blocked_scheme(), None);
    }

    /// An address blocked for its scheme says so, and any other names none.
    #[test]
    fn a_blocked_scheme_is_named() {
        let blocked = |url: &str| HttpError::SsrfBlocked { url: url.into() };
        for (url, scheme) in [
            ("localhost:8080/v1", "localhost"),
            ("ftp://h.example/a", "ftp"),
            (" file:///etc/hosts", "file"),
            ("view-source:http://h.example", "view-source"),
        ] {
            let error = blocked(url);
            assert_eq!(error.blocked_scheme(), Some(scheme), "{url}");
            assert_eq!(
                error.to_string(),
                format!("SSRF blocked: blocked scheme {scheme}: {url}")
            );
        }
        for url in [
            "HTTPS://10.0.0.1/",
            "internal.corp",
            "10.0.0.1:80",
            "[fe80::1%25eth0]",
            "",
        ] {
            assert_eq!(blocked(url).blocked_scheme(), None, "{url}");
            assert_eq!(blocked(url).to_string(), format!("SSRF blocked: {url}"));
        }
        assert_eq!(HttpError::Timeout { duration_ms: 1 }.blocked_scheme(), None);
    }

    #[test]
    fn http_error_connection_display() {
        let err = HttpError::Connection {
            reason: "DNS resolution failed".into(),
        };
        assert!(err.to_string().contains("connection failed"));
    }

    #[test]
    fn http_stream_response_new_constructor() {
        use std::task::{Context, Poll};

        struct EmptyStream;
        impl futures_core::Stream for EmptyStream {
            type Item = Result<Bytes, HttpError>;
            fn poll_next(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Option<Self::Item>> {
                Poll::Ready(None)
            }
        }

        let resp = HttpStreamResponse::new(
            200,
            BTreeMap::new(),
            "https://example.com",
            Some(100),
            Box::pin(EmptyStream),
        );
        assert_eq!(resp.status, 200);
        assert_eq!(resp.final_url, "https://example.com");
        assert_eq!(resp.content_length, Some(100));
    }

    #[test]
    fn http_stream_response_debug_format() {
        use std::task::{Context, Poll};

        struct EmptyStream;
        impl futures_core::Stream for EmptyStream {
            type Item = Result<Bytes, HttpError>;
            fn poll_next(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Option<Self::Item>> {
                Poll::Ready(None)
            }
        }

        let resp = HttpStreamResponse::new(
            200,
            BTreeMap::new(),
            "https://example.com",
            Some(100),
            Box::pin(EmptyStream),
        );
        let debug = format!("{resp:?}");
        assert!(debug.contains("HttpStreamResponse"));
        assert!(debug.contains("200"));
        assert!(debug.contains("<stream>"));
    }

    fn _assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn http_types_send_sync() {
        _assert_send_sync::<HttpRequest>();
        _assert_send_sync::<HttpResponse>();
    }

    #[test]
    fn request_debug_redacts_credential_headers() {
        let mut req = HttpRequest::post("https://api.example.com/v1");
        req.headers
            .insert("authorization".to_owned(), "Bearer sk-LEAK".to_owned());
        req.headers
            .insert("X-Api-Key".to_owned(), "sk-ant-LEAK".to_owned());
        req.headers
            .insert("x-goog-api-key".to_owned(), "g-LEAK".to_owned());
        req.headers
            .insert("content-type".to_owned(), "application/json".to_owned());
        req.body = Some(Bytes::from_static(b"{\"secret\":\"in-body\"}"));

        let debug = format!("{req:?}");
        assert!(!debug.contains("sk-LEAK"), "bearer redacted: {debug}");
        assert!(
            !debug.contains("sk-ant-LEAK"),
            "x-api-key redacted (case-insensitive)"
        );
        assert!(!debug.contains("g-LEAK"), "goog key redacted");
        assert!(!debug.contains("in-body"), "body never printed");
        assert!(debug.contains("authorization"), "header NAMES stay visible");
        assert!(debug.contains("***"), "redaction marker present");
        assert!(
            debug.contains("application/json"),
            "non-sensitive values stay readable"
        );
        assert!(
            debug.contains("<20 bytes>"),
            "body shows size only: {debug}"
        );
    }

    #[test]
    fn response_debug_redacts_set_cookie() {
        let mut headers = BTreeMap::new();
        headers.insert("set-cookie".to_owned(), "session=TOKEN-LEAK".to_owned());
        headers.insert("content-length".to_owned(), "2".to_owned());
        let resp = HttpResponse::new(200, headers, Bytes::from_static(b"ok"), "https://e.com");
        let debug = format!("{resp:?}");
        assert!(!debug.contains("TOKEN-LEAK"), "{debug}");
        assert!(debug.contains("set-cookie"));
        assert!(debug.contains("content-length"));
    }

    #[test]
    fn stream_response_debug_redacts_set_cookie() {
        use std::task::{Context, Poll};
        struct EmptyStream;
        impl futures_core::Stream for EmptyStream {
            type Item = Result<Bytes, HttpError>;
            fn poll_next(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Option<Self::Item>> {
                Poll::Ready(None)
            }
        }
        let mut headers = BTreeMap::new();
        headers.insert("set-cookie".to_owned(), "session=STREAM-LEAK".to_owned());
        let resp =
            HttpStreamResponse::new(200, headers, "https://e.com", None, Box::pin(EmptyStream));
        let debug = format!("{resp:?}");
        assert!(!debug.contains("STREAM-LEAK"), "{debug}");
        assert!(debug.contains("set-cookie"), "names stay visible");
    }
}
