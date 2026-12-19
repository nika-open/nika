// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The host a seat's fetch names, read before the bridge settles it
//! (`nika_cap::judge_harness_ask`): by the WHATWG parser the runtime http effect connects with,
//! for an `http` or `https` URL only. No address is read here: the seat resolves the name
//! itself when it fetches, so an address read by Nika would prove nothing about the one the
//! seat reaches, and the judge admits a name only when an entry names it exactly.

/// The host of an `http` or `https` URL, as the shared WHATWG parser reads it (the check's own
/// `url_host`). A URL of another scheme, or one whose scheme is not spelled at its start, gives
/// none, so its fetch stays unverifiable.
pub(super) fn host_of(url: &str) -> Option<String> {
    // WHATWG trims leading C0 controls and spaces before it reads the scheme.
    let lead = url.trim_start_matches(|c: char| c <= ' ');
    let scheme = lead.split_once("://")?.0;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) {
        return None;
    }
    nika_check::analyzer::static_args::url_host(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only an `http` or `https` URL gives a host, read by the WHATWG parser: its tab and
    /// newline tricks, its userinfo and its case read as the transport reads them.
    #[test]
    fn a_host_is_read_only_from_an_http_url_by_the_shared_parser() {
        for (url, host) in [
            (
                "https://eur-lex.europa.eu/eli/reg/2023/1542/oj",
                Some("eur-lex.europa.eu"),
            ),
            ("HTTP://Example.COM/x", Some("example.com")),
            ("https://user@evil.example/", Some("evil.example")),
            (
                "https://allowed.com\t.evil.com/x",
                Some("allowed.com.evil.com"),
            ),
            ("  https://lead.example/", Some("lead.example")),
            ("http://[::1]:8080/", Some("::1")),
            ("file:///etc/passwd", None),
            ("ftp://files.example/", None),
            ("ht\ttps://split.example/", None),
            ("eur-lex.europa.eu/x", None),
        ] {
            assert_eq!(host_of(url).as_deref(), host, "{url:?}");
        }
    }
}
