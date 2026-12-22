// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One public page a conversation's intelligence looks at while it prepares (`observe`): a GET
//! through the fetch client's guard on every hop (no private, local or credentialed address, a key
//! in the path or the query included),
//! a short deadline and a small body cap. The reply is what a person would see of the page,
//! never its whole text: its status, final address, content type, title and size. A trial keeps
//! the page whole instead ([`capture`]), through the same guard and bounds.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nika_http::{HttpConfig, ReqwestHttp};
use nika_kernel::HttpRequest;
use nika_kernel::http::{HttpGetDyn, HttpResponse};
use nika_service_execution::replay::Capture;
use serde_json::{Value, json};

use crate::reasoner::block_on;

/// The bytes a page may answer before the observation is refused.
const OBSERVED_BYTES: u64 = 512 * 1024;
/// How long a page may take.
const OBSERVED_FOR: Duration = Duration::from_secs(15);

/// Fetch `url` once with GET and say what a person would see of it.
///
/// # Errors
///
/// The address is not a public `http(s)` address without credentials, the guard refused a hop,
/// the page is too large or too slow, or the preparation was stopped.
pub fn observe(url: &str) -> Result<Value, String> {
    guarded(url).map(|response| seen(&response))
}

/// What the reply says of the page's text, which it never carries: a status, a title and a size
/// are no reading of a page, and an author once stated the prices « found on the pages » from
/// them (live test, 2026-12-21).
const NOT_READ: &str = "not read: this tool sees only a page's status, address, type, title and size · state nothing the page says; a workflow that fetches the page reads it when it runs";

/// What a person would see of the page a `response` carries, and that its text was not read.
fn seen(response: &HttpResponse) -> Value {
    let text = String::from_utf8_lossy(&response.body);
    json!({
        "status": response.status,
        "final_url": response.final_url,
        "content_type": response.headers.get("content-type"),
        "title": title(&text),
        "bytes": response.body.len(),
        "content": NOT_READ,
    })
}

/// Fetch `url` once with GET, as [`observe`] does, and keep the page whole for a trial: its
/// exact bytes, its status and content type, and when it was taken, at the address asked.
///
/// # Errors
///
/// As [`observe`].
pub fn capture(url: &str) -> Result<Capture, String> {
    let response = guarded(url)?;
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let at = u64::try_from(since.as_millis()).unwrap_or(u64::MAX);
    let kind = response.headers.get("content-type").cloned();
    let body = response.body.to_vec();
    Ok(Capture::new(url.trim(), response.status, kind, body, at))
}

/// One guarded GET of a public `http(s)` address without credentials, within the bounds.
fn guarded(url: &str) -> Result<HttpResponse, String> {
    let url = url.trim();
    let rest = (url.strip_prefix("https://"))
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| format!("`{}` is not an http(s) address", shown(url)))?;
    let (authority, target) = parts(rest);
    if authority.contains('@') {
        return Err(format!(
            "`{}` carries credentials; only public pages are observed",
            shown(url)
        ));
    }
    if carries_a_key(authority, target) {
        return Err(
            "this address carries what looks like a key; only public pages are observed".to_owned(),
        );
    }
    let mut config = HttpConfig::new();
    config.timeout = OBSERVED_FOR;
    config.max_response_bytes = OBSERVED_BYTES;
    let http = ReqwestHttp::with_config(config).map_err(|e| e.to_string())?;
    block_on(async { http.get(HttpRequest::get(url)).await })
        .map_err(|e| e.to_string())?
        .map_err(|e| {
            let why = without_values(&e.to_string());
            format!("`{}` was not observed: {why}", shown(url))
        })
}

/// The authority of `rest`, an address past its scheme, and what follows it.
fn parts(rest: &str) -> (&str, &str) {
    rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()))
}

/// `url` as a line a person reads names it: its host and its path, the values of its query left
/// out, and nothing past the host when it carries credentials or what looks like a key. A value
/// is never proved to be no key, so none is repeated.
pub(crate) fn shown(url: &str) -> String {
    let (scheme, rest) = url.trim().split_once("://").unwrap_or(("", url.trim()));
    let (authority, target) = parts(rest);
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let at = if scheme.is_empty() {
        host.to_owned()
    } else {
        format!("{scheme}://{host}")
    };
    if host != authority || carries_a_key(authority, target) {
        return format!("{at}/…");
    }
    let target = target.split('#').next().unwrap_or(target);
    let Some((path, query)) = target.split_once('?') else {
        return format!("{at}{target}");
    };
    let names: Vec<String> = (query.split('&'))
        .map(|pair| {
            (pair.split_once('=')).map_or("…".to_owned(), |(name, _)| format!("{name}=…"))
        })
        .collect();
    format!("{at}{path}?{}", names.join("&"))
}

/// `text` with each address it holds written as [`shown`] writes it: a transport's error names
/// the address it failed on, a redirect's included.
pub(crate) fn without_values(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(mark) = rest.find("://") {
        let scheme = (rest[..mark].bytes().rev())
            .take_while(u8::is_ascii_alphanumeric)
            .count();
        let ends = |c: char| c.is_whitespace() || matches!(c, '`' | '"');
        let end = rest[mark..].find(ends).map_or(rest.len(), |at| mark + at);
        out.push_str(&rest[..mark - scheme]);
        out.push_str(&shown(&rest[mark - scheme..end]));
        rest = &rest[end..];
    }
    out + rest
}

/// The last words of the name of a parameter that holds a credential, in lower case.
const KEY_NAMES: [&str; 12] = [
    "token",
    "secret",
    "password",
    "apikey",
    "api_key",
    "api-key",
    "access_key",
    "access-key",
    "signature",
    "sessid",
    "sessionid",
    "jwt",
];

/// What the keys of well-known services start with.
const KEY_STARTS: [&str; 11] = [
    "sk-",
    "sk_live_",
    "ghp_",
    "gho_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "AIza",
    "hf_",
];

/// The hosts that name a public document by a random identifier (a sheet, a file, a playlist).
const DOCUMENT_HOSTS: [&str; 4] = [
    "docs.google.com",
    "drive.google.com",
    "youtube.com",
    "youtu.be",
];

/// Whether `authority` is one of [`DOCUMENT_HOSTS`], or a host under it.
fn names_documents(authority: &str) -> bool {
    let host = authority.split(':').next().unwrap_or(authority);
    let host = host.to_ascii_lowercase();
    (DOCUMENT_HOSTS.iter()).any(|known| {
        (host.strip_suffix(known)).is_some_and(|under| under.is_empty() || under.ends_with('.'))
    })
}

/// Whether `target`, an address past its `authority`, carries what looks like a key: a parameter
/// that names one, or a segment written like one (a webhook's path is its credential). An
/// identifier (`channel_id=…`, a document of [`DOCUMENT_HOSTS`]) is none, whatever it looks like.
/// A shape, not a proof.
fn carries_a_key(authority: &str, target: &str) -> bool {
    let documents = names_documents(authority);
    target.split(['/', '?', '&', '#', ';']).any(|part| {
        let (name, value) = part.split_once('=').unwrap_or(("", part));
        let name = name.to_ascii_lowercase();
        let named = matches!(name.as_str(), "sig" | "auth")
            || KEY_NAMES.iter().any(|key| name.ends_with(key));
        let written = !name.ends_with("id")
            && (starts_like_a_key(value) || (!documents && random_like_a_key(value)));
        !value.is_empty() && (named || written)
    })
}

/// Whether `value` starts as the keys of a well-known service do.
fn starts_like_a_key(value: &str) -> bool {
    (KEY_STARTS.iter()).any(|start| (value.strip_prefix(start)).is_some_and(|rest| rest.len() >= 8))
}

/// A run of 20 or more letters of both cases and digits; a word followed by a number
/// (`Rapport2024`) is that word.
fn random_like_a_key(value: &str) -> bool {
    let random = |run: &str| {
        let has = |class: fn(&u8) -> bool| run.as_bytes().iter().any(class);
        let word = run.trim_end_matches(|c: char| c.is_ascii_digit());
        run.len() >= 20
            && has(u8::is_ascii_lowercase)
            && has(u8::is_ascii_uppercase)
            && has(u8::is_ascii_digit)
            && word.bytes().any(|b| b.is_ascii_digit())
    };
    let mut runs = value.split(|c: char| !c.is_ascii_alphanumeric());
    runs.any(random)
}

/// The page's `<title>`, its spacing folded, when it has one.
fn title(page: &str) -> Option<String> {
    let lower = page.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let words: Vec<&str> = page.get(start..end)?.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" ").chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_public_address_without_credentials_is_observed() {
        for refused in [
            "ftp://example.org",
            "example.org",
            "https://user:pw@example.org/x",
        ] {
            assert!(observe(refused).is_err(), "{refused}");
            assert!(capture(refused).is_err(), "{refused}");
        }
    }

    /// A page that answered was fetched, never read: the reply says so in words, so that its
    /// status, title and size are not taken for what the page says.
    #[test]
    fn an_observed_page_says_its_text_was_not_read() {
        let headers = [("content-type".to_owned(), "text/html".to_owned())];
        let page = "<html><head><title>Pricing</title></head><body>$19 a month</body></html>";
        let response = HttpResponse::new(
            200,
            headers.into_iter().collect(),
            page.as_bytes().to_vec().into(),
            "https://example.com/pricing".to_owned(),
        );
        let seen = seen(&response);
        assert_eq!(seen["status"], 200);
        assert_eq!(seen["title"], "Pricing");
        assert_eq!(seen["bytes"], page.len());
        let content = seen["content"].as_str().unwrap_or_default();
        assert!(content.starts_with("not read"), "{seen}");
        assert!(
            content.contains("state nothing the page says"),
            "the author is told what it may not claim: {seen}"
        );
        assert!(!seen.to_string().contains("$19"), "{seen}");
    }

    #[test]
    fn a_title_is_read_with_its_spacing_folded() {
        let page = "<html><head><TITLE>\n  Hacker   News\n</TITLE></head>";
        assert_eq!(title(page).as_deref(), Some("Hacker News"));
        assert_eq!(title("<html>no title</html>"), None);
        assert_eq!(title("<title></title>"), None);
    }

    /// An address that carries a key is a credentialed one, wherever the key stands: neither the
    /// conversation's look nor a trial's capture sends it. Refused before any connection, with a
    /// reason that never repeats the address.
    #[test]
    fn an_address_that_carries_a_key_is_never_observed() {
        for refused in [
            "https://hooks.example.org/services/T024BE7LD/B08KX/aB3dE5fG7hJ9kL2mN4pQ6rS8",
            "https://api.example.org/v1/items?api_key=abc123",
            "https://api.example.org/v1/items?page=2&access_token=abc123",
            "https://api.example.org/v1/items?sig=abc123",
            "https://api.example.org/k/sk-live-abcdefgh12",
            "https://api.example.org/k/ghp_abcdefgh12",
            "https://api.example.org/feed#token=abc123",
        ] {
            for why in [observe(refused).err(), capture(refused).err()] {
                assert_eq!(
                    why.as_deref(),
                    Some(
                        "this address carries what looks like a key; only public pages are observed"
                    ),
                    "{refused}"
                );
            }
        }
        for public in [
            "https://example.org/wiki/Championnat_de_France_de_football_2024-2025",
            "https://example.org/disk-20241212/task-scheduler",
            "https://example.org/files/TarifsReglementesElectricite2024.csv",
            "https://example.org/datasets/r/5de6d7f3-3cf0-4f63-8f0e-0a7cbf5e1c2d",
            "https://example.org/raw/4b086627b3f0c1d2e3a4b5c6d7e8f90a1b2c3d4e/README.md",
            "https://example.org/items?author=hugo&page=2&token=",
            "https://example.org/feeds/videos.xml?channel_id=UCa1B2c3D4e5F6g7H8i9J0kLmN",
            "https://docs.google.com/spreadsheets/d/1aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW2xY4zA6bC8dE0f/export?format=csv&gid=0",
            "https://docs.google.com/spreadsheets/d/e/2PACX-1vR3dE5fG7hJ9kL2mN4pQ6rS8tU0vW2xY4z/pub?output=csv",
            "https://drive.google.com/file/d/1aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW2xY/view",
            "https://www.youtube.com/playlist?list=PLa1B2c3D4e5F6g7H8i9J0kLmNoP1qR2s",
            "https://youtu.be/dQw4w9WgXcQ?list=PLa1B2c3D4e5F6g7H8i9J0kLmNoP1qR2s",
        ] {
            assert!(!keyed(public), "{public}");
        }
        // A document's host still holds keys: one a parameter names, one written as a service
        // writes its own. A host that only ends with the same letters names no document.
        for refused in [
            "https://docs.google.com/spreadsheets/d/x/export?format=csv&access_token=abc123",
            "https://docs.google.com/spreadsheets/d/x/values?q=AIzaSyA1b2C3d4E5",
            "https://notyoutube.com/hook/aB3dE5fG7hJ9kL2mN4pQ6rS8",
        ] {
            assert!(keyed(refused), "{refused}");
        }
    }

    fn keyed(url: &str) -> bool {
        url.split_once("://").is_some_and(|(_, rest)| {
            let (authority, target) = parts(rest);
            carries_a_key(authority, target)
        })
    }

    /// A line that names an address repeats no value it carries: a key is known by its shape
    /// alone, so one that has another shape would be printed.
    #[test]
    fn an_address_is_shown_without_the_values_it_carries() {
        for (url, shown_as) in [
            (
                "https://hooks.example.org/services/T024BE7LD/B08KX/aB3dE5fG7hJ9kL2mN4pQ6rS8",
                "https://hooks.example.org/…",
            ),
            ("https://user:pw@example.org/x", "https://example.org/…"),
            (
                "https://api.example.org/v1/items?api_key=abc123",
                "https://api.example.org/…",
            ),
            (
                "https://api.example.org/weather?q=Lyon&appid=0123456789abcdef#now",
                "https://api.example.org/weather?q=…&appid=…",
            ),
            (
                "https://example.org/feed.xml",
                "https://example.org/feed.xml",
            ),
            ("example.org", "example.org"),
        ] {
            assert_eq!(shown(url), shown_as);
        }
        assert_eq!(
            without_values("SSRF blocked: https://10.0.0.1/hop?sig=abc123 then `ftp://u:p@h/x` é"),
            "SSRF blocked: https://10.0.0.1/… then `ftp://h/…` é"
        );
        assert_eq!(without_values("timed out after 5ms"), "timed out after 5ms");
    }
}
