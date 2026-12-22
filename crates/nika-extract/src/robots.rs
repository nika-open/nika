// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a site's `User-agent: *` rules let a crawl read (RFC 9309 §2.2): a group ends at the next
//! `User-agent` line and never at a blank one, the longest rule wins and `Allow` wins a tie, `*`
//! is any run of characters and a final `$` the end of the address, a rule reads the path and the
//! query, and both sides are compared in one percent-encoded form.

use std::fmt::Write as _;

use url::{Position, Url};

/// robots.txt is bounded by the L1 64 MiB response cap — far too much to
/// PARSE. A real robots.txt is a few KiB; cap the parse input + the
/// rule set so a hostile crawl target can't turn a 64 MiB body of
/// `Disallow:` lines into hundreds of MB of `String` + billions of
/// compares on the frontier (the rust-pro review's amplification).
const MAX_BYTES: usize = 512 * 1024;
const MAX_RULES: usize = 4096;

/// How many bytes one crawl may read to judge links, about a second of work: a hundred wildcard
/// rules over tens of thousands of links fit. Thousands of them beside a page of a million links
/// do not, and a link that was not judged is not crawled.
const WORK: u64 = 1 << 30;

/// The rules of one origin, and what is left of the work one crawl may spend on them.
#[derive(Debug)]
#[non_exhaustive]
pub struct Rules {
    rules: Vec<Rule>,
    work: u64,
}

#[derive(Debug)]
struct Rule {
    allow: bool,
    /// The rule's literal parts, one-form encoded; a `*` stands between two of them.
    parts: Vec<String>,
    /// The rule ends with `$`: its last part ends the address.
    anchored: bool,
    /// How specific the rule is: its length in octets (RFC 9309 §2.2.2).
    length: usize,
}

impl Rules {
    /// No rule: the site has no robots.txt, or the workflow does not read it.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            rules: Vec::new(),
            work: WORK,
        }
    }

    /// The rules of every `User-agent: *` group of `file`, comments (`#…`) stripped. An EMPTY
    /// `Disallow:` disallows nothing; a line that is no rule (`Sitemap`, `Crawl-delay`) ends no
    /// group.
    #[must_use]
    pub fn parse(file: &[u8]) -> Self {
        let text = String::from_utf8_lossy(&file[..file.len().min(MAX_BYTES)]);
        let mut rules = Vec::new();
        let mut group_is_star = false;
        let mut in_agent_run = false;
        for raw in text.trim_start_matches('\u{feff}').split(['\n', '\r']) {
            let line = raw.split('#').next().unwrap_or_default();
            let Some((field, value)) = line.split_once(':') else {
                continue;
            };
            let (field, value) = (field.trim(), value.trim());
            if field.eq_ignore_ascii_case("user-agent") {
                // Consecutive User-agent lines share one group; a User-agent
                // AFTER rules starts a new group.
                if !in_agent_run {
                    group_is_star = false;
                    in_agent_run = true;
                }
                group_is_star |= value == "*";
                continue;
            }
            let allow = field.eq_ignore_ascii_case("allow");
            if !allow && !field.eq_ignore_ascii_case("disallow") {
                continue;
            }
            in_agent_run = false;
            if group_is_star && !value.is_empty() && rules.len() < MAX_RULES {
                rules.push(Rule::of(allow, value));
            }
        }
        Self { rules, work: WORK }
    }

    /// Whether the rules let the crawl read `url`: the longest one that matches says, and none is
    /// a yes.
    pub fn allows(&mut self, url: &Url) -> bool {
        if self.rules.is_empty() {
            return true;
        }
        // An address writes `*` and `$` as they are, and a rule that means the character writes
        // it `%2A` and `%24` (RFC 9309 §2.2.3).
        let address = encoded(&url[Position::BeforePath..Position::AfterQuery])
            .replace('*', "%2A")
            .replace('$', "%24");
        let mut best: Option<(usize, bool)> = None;
        for rule in &self.rules {
            let Some(left) = self.work.checked_sub(rule.cost(&address)) else {
                self.work = 0;
                return false;
            };
            self.work = left;
            if rule.matches(&address) {
                best = best.max(Some((rule.length, rule.allow)));
            }
        }
        best.is_none_or(|(_, allow)| allow)
    }

    /// Whether [`Self::allows`] said no without judging: the crawl's work is spent.
    #[must_use]
    pub const fn spent(&self) -> bool {
        self.work == 0
    }
}

impl Rule {
    fn of(allow: bool, value: &str) -> Self {
        let (path, anchored) = match value.strip_suffix('$') {
            Some(path) => (path, true),
            None => (value, false),
        };
        // A `$` that ends nothing is the character.
        let path = encoded(path).replace('$', "%24");
        Self {
            allow,
            length: path.len() + usize::from(anchored),
            parts: path.split('*').map(str::to_owned).collect(),
            anchored,
        }
    }

    /// What judging `address` reads at most: a few bytes when its start already differs, else the
    /// address once for each part.
    fn cost(&self, address: &str) -> u64 {
        let first = self.parts.first().map_or("", String::as_str);
        if !address.starts_with(first) {
            return 16;
        }
        16 + (address.len() as u64).saturating_mul(self.parts.len() as u64)
    }

    /// Whether the rule names `address`: its first part starts it, and each other one is found
    /// after the one before, the leftmost first.
    fn matches(&self, address: &str) -> bool {
        let mut parts = self.parts.iter();
        let first = parts.next().map_or("", String::as_str);
        let Some(mut rest) = address.strip_prefix(first) else {
            return false;
        };
        let last = if self.anchored {
            parts.next_back()
        } else {
            None
        };
        for part in parts {
            let Some(at) = rest.find(part.as_str()) else {
                return false;
            };
            rest = &rest[at + part.len()..];
        }
        match last {
            Some(last) => rest.ends_with(last.as_str()),
            None => !self.anchored || rest.is_empty(),
        }
    }
}

/// `text` in the one form a rule and an address are compared in (RFC 9309 §2.2.2): an octet an
/// address writes as it is stays so and loses its encoding, any other is encoded in uppercase, and
/// an encoded reserved character keeps its own (`%2F` is no `/`).
fn encoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        at += if escaped.is_some() { 3 } else { 1 };
        let unreserved = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
        let reserved = |b: u8| b":/?#[]@!$&()*+,;=%".contains(&b);
        match escaped {
            Some(octet) if unreserved(octet) => out.push(char::from(octet)),
            None if unreserved(byte) || reserved(byte) => out.push(char::from(byte)),
            // Writing to a String is infallible.
            _ => _ = write!(out, "%{:02X}", escaped.unwrap_or(byte)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allows(file: &str, path: &str) -> bool {
        let url = Url::parse("https://www.example.com")
            .and_then(|root| root.join(path))
            .expect("a path");
        Rules::parse(file.as_bytes()).allows(&url)
    }

    #[test]
    fn a_hostile_file_keeps_a_bounded_set_of_rules() {
        // A hostile robots.txt of millions of Disallow lines can't turn
        // into an unbounded Vec (amplification cap).
        let mut body = String::from("User-agent: *\n");
        for i in 0..(MAX_RULES + 500) {
            let _ = writeln!(body, "Disallow: /p{i}");
        }
        assert_eq!(Rules::parse(body.as_bytes()).rules.len(), MAX_RULES);
    }

    #[test]
    fn only_the_groups_of_every_agent_are_read() {
        let body = "User-agent: googlebot\nDisallow: /g\n\n\
                    User-agent: *\nUser-agent: extra\nDisallow: /private # comment\n\
                    Disallow:\nAllow: /public\nDisallow: /tmp\n\n\
                    User-agent: bing\nDisallow: /b\n";
        let rules = Rules::parse(body.as_bytes()).rules;
        let kept: Vec<(bool, &str)> = (rules.iter())
            .map(|rule| (rule.allow, rule.parts[0].as_str()))
            .collect();
        assert_eq!(
            kept,
            [(false, "/private"), (true, "/public"), (false, "/tmp")]
        );
        assert!(!allows(body, "/private/deep"));
        assert!(!allows(body, "/tmp"));
        assert!(allows(body, "/public"));
        assert!(allows(body, "/g"));
        assert!(allows("", "/anything"), "no robots = allow-all");
    }

    /// RFC 9309 §5.1, the simple example: this crawler reads the group of every agent.
    #[test]
    fn the_rfc_s_simple_example() {
        const FILE: &str = "User-Agent: *\nDisallow: *.gif$\nDisallow: /example/\nAllow: /publications/\n\n\
                            User-Agent: foobot\nDisallow:/\nAllow:/example/page.html\nAllow:/example/allowed.gif\n\n\
                            User-Agent: barbot\nUser-Agent: bazbot\nDisallow: /example/page.html\n\n\
                            User-Agent: quxbot\n\nEOF";
        assert!(!allows(FILE, "/example/page.html"));
        assert!(!allows(FILE, "/a/picture.gif"));
        assert!(allows(FILE, "/a/picture.gif?v=2"));
        assert!(allows(FILE, "/publications/2022"));
        assert!(allows(FILE, "/"));
    }

    /// RFC 9309 §2.2.2 and §5.2: the longest match wins whichever comes first, and `Allow` a tie.
    #[test]
    fn the_longest_rule_wins_and_allow_a_tie() {
        const FILE: &str =
            "User-Agent: *\nAllow: /example/page/\nDisallow: /example/page/disallowed.gif\n";
        assert!(!allows(FILE, "/example/page/disallowed.gif"));
        assert!(allows(FILE, "/example/page/allowed.gif"));
        for file in [
            "User-Agent: *\nDisallow: /page\nAllow: /page\n",
            "User-Agent: *\nAllow: /page\nDisallow: /page\n",
        ] {
            assert!(allows(file, "/page"));
        }
    }

    /// RFC 9309 §2.2.2, the table of encoded characters: a rule and an address match however
    /// each writes the same octets.
    #[test]
    fn a_rule_and_an_address_match_however_each_is_encoded() {
        for (rule, path) in [
            ("/foo/bar?baz=quz", "/foo/bar?baz=quz"),
            (
                "/foo/bar?baz=https://foo.bar",
                "/foo/bar?baz=https://foo.bar",
            ),
            ("/foo/bar/ツ", "/foo/bar/ツ"),
            ("/foo/bar/ツ", "/foo/bar/%e3%83%84"),
            ("/foo/bar/%E3%83%84", "/foo/bar/ツ"),
            ("/foo/bar/%62%61%7A", "/foo/bar/baz"),
            ("/a b?q='", "/a b?q='"),
            ("/100%", "/100%"),
        ] {
            assert!(
                !allows(&format!("User-Agent: *\nDisallow: {rule}\n"), path),
                "`{rule}` names {path}"
            );
        }
        assert!(allows("User-Agent: *\nDisallow: /a%2Fb\n", "/a/b"));
    }

    /// RFC 9309 §2.2.3: `#` starts a comment, `$` ends the match, `*` is any run of characters,
    /// and a rule that means one of them writes it encoded.
    #[test]
    fn a_rule_reads_its_special_characters() {
        let file = |rule: &str| format!("User-Agent: * # everyone\nDisallow: {rule} # why\n");
        for (rule, named, other) in [
            ("/this/exactly$", "/this/exactly", "/this/exactly/not"),
            ("/this/*/exactly", "/this/path/exactly/so", "/this/exactly"),
            ("/a-%2A.html", "/a-*.html", "/a-b.html"),
            ("/foo-%24", "/foo-$", "/foo-x"),
            ("/a$b", "/a$b", "/a"),
            ("/*.pdf$", "/x.pdf.pdf", "/x.pdf?v=2"),
            ("/a*$", "/a/b", "/b"),
            ("/ab*ba$", "/ab-ba", "/aba"),
            ("/$", "/", "/x"),
        ] {
            assert!(!allows(&file(rule), named), "`{rule}` names {named}");
            assert!(allows(&file(rule), other), "`{rule}` does not name {other}");
        }
    }

    /// A blank line ends no group, the groups of one agent add up, a byte order mark, old line
    /// ends and lines that are no rule change nothing (#2432).
    #[test]
    fn a_group_is_read_whole() {
        for (file, path) in [
            ("User-agent: *\n\nDisallow: /private\n", "/private/x"),
            (
                "User-agent: *\nDisallow: /a\n\nUser-agent: *\nDisallow: /b\n",
                "/a",
            ),
            ("\u{feff}User-agent: *\nDisallow: /private\n", "/private"),
            ("User-agent: *\rDisallow: /private\r", "/private"),
            (
                "Sitemap: https://x.test/s.xml\nUSER-AGENT : *\nDISALLOW : /private\n",
                "/private",
            ),
            (
                "User-agent: *\nCrawl-delay: 10\nNoindex: /x\nDisallow: /private\n",
                "/private",
            ),
        ] {
            assert!(!allows(file, path), "{file:?} disallows {path}");
        }
        assert!(allows("User-agent: *\nDisallow:\n", "/private"));
    }

    /// A file and a page written to cost the crawler: the work ends at its bound, and what was
    /// not judged is not read.
    #[test]
    fn the_work_a_site_can_ask_for_is_bounded() {
        let mut file = String::from("User-agent: *\n");
        for i in 0..MAX_RULES {
            let _ = writeln!(file, "Disallow: /*{i}*x*y*z");
        }
        let mut rules = Rules::parse(file.as_bytes());
        let url = Url::parse(&format!("https://x.test/{}", "a".repeat(200))).expect("url");
        let judged = (0..1_000_000).take_while(|_| rules.allows(&url)).count();
        assert!((10..1_000).contains(&judged), "{judged} links");
        assert!(!rules.allows(&Url::parse("https://x.test/").expect("url")));
    }
}
