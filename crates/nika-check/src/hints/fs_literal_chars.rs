// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `fs-literal-chars` hint: a `permits.fs` entry that reads like a
//! pattern of a shell.
//!
//! A `permits.fs` entry has two wildcards: `*`, any run of characters inside
//! one name, and `**`, any number of folders. `?` and `[`…`]` are read as the
//! characters themselves (`nika_cap::glob_admits`), while a shell and a
//! gitignore file read them as wildcards. An entry written
//! `./[0-9] - Part*/**` for « a folder whose name starts with a digit »
//! matches only a folder whose name starts with the text `[0-9] - Part`, and
//! its author learned it when the run refused the read.
//!
//! The hint says how the entry reads, before that run. It is drawn by what
//! looks like an attempted pattern: a `?`, or a `[`…`]` with no white space
//! in it that holds a range (`0-9`), opens with `!` or `^`, holds a POSIX
//! class (`[:digit:]`) or is at most three characters long (`[Rr]`). A
//! longer name in brackets, a title or a date, draws none. One hint names
//! eight patterns at most and says how many more the entry holds. The hint
//! changes no verdict: a name that really holds these characters is granted
//! exactly as written, and the hint says that too.

use nika_schema::raw::RawWorkflow;

use super::{Hint, hint};

/// One hint per `permits.fs` entry that reads like a pattern of a shell:
/// the read entries first, each list in the order written.
pub(super) fn push_fs_literal_chars_hints(hints: &mut Vec<Hint>, wf: &RawWorkflow) {
    let Some(fs) = wf.permits.as_ref().and_then(|p| p.value.fs.as_ref()) else {
        return;
    };
    for (side, entries) in [("read", &fs.read), ("write", &fs.write)] {
        for entry in entries {
            if let Some(advice) = advice(side, entry) {
                // The kind is written here as a literal: the catalog test
                // scans this file for it (`nika explain fs-literal-chars`).
                hints.push(hint("fs-literal-chars", "-", advice));
            }
        }
    }
}

/// What one entry is told, `None` when nothing in it reads like a pattern:
/// what it holds, that only `*` and `**` are wildcards, and the text a path
/// must hold for the entry to match it.
fn advice(side: &str, entry: &str) -> Option<String> {
    told(side, entry).0
}

/// [`advice`], with the work it took ([`Scan::steps`]).
fn told(side: &str, entry: &str) -> (Option<String>, usize) {
    let mut read = scan(entry);
    if read.patterns.named.is_empty() {
        return (None, read.steps);
    }
    let held = read.patterns.listed(&mut read.steps);
    let text = read.runs.listed(&mut read.steps);
    let advice = format!(
        "`permits.fs.{side}` entry `{entry}` holds {held}, which a shell reads as a pattern. In \
         a permits.fs entry only `*` and `**` are wildcards: `?`, `[` and `]` are read as the \
         characters themselves. This entry matches only a path that holds {text} as written. \
         To match a set of names, write `*` (any characters inside one name); a name that \
         really holds these characters needs no change"
    );
    (Some(advice), read.steps)
}

/// The longest content of a bracket pair the scan reads, in characters. A
/// class a person writes is far shorter, and a longer pair draws no hint.
const PAIR_MAX: usize = 64;

/// The most patterns one hint names, and the most runs of text. Past that
/// the advice names the first ones and says how many more the entry holds.
const NAMED_MAX: usize = 8;

/// Distinct pieces of an entry in the order written: the first
/// [`NAMED_MAX`] are kept to be named, the others to be counted.
#[derive(Default)]
struct Distinct<'a> {
    named: Vec<&'a str>,
    others: Vec<&'a str>,
}

impl<'a> Distinct<'a> {
    /// Keep `piece` unless it is one of the named ones. It is compared
    /// with [`NAMED_MAX`] pieces at most, each a step.
    fn note(&mut self, piece: &'a str, steps: &mut usize) {
        *steps += self.named.len();
        if self.named.contains(&piece) {
            return;
        }
        if self.named.len() < NAMED_MAX {
            self.named.push(piece);
        } else {
            self.others.push(piece);
        }
    }

    /// `a` · `a and b` · `a, b and c`, and past [`NAMED_MAX`] distinct
    /// pieces `a, b, … and 12 more`. The others are sorted to be counted,
    /// each comparison a step: no piece is compared with every other.
    fn listed(&mut self, steps: &mut usize) -> String {
        self.others.sort_unstable_by(|a, b| {
            *steps += 1;
            a.cmp(b)
        });
        self.others.dedup();
        let named: Vec<String> = self.named.iter().map(|p| format!("`{p}`")).collect();
        match (self.others.len(), named.as_slice()) {
            (0, []) => String::new(),
            (0, [one]) => one.clone(),
            (0, [head @ .., last]) => format!("{} and {last}", head.join(", ")),
            (more, _) => format!("{} and {more} more", named.join(", ")),
        }
    }
}

/// What the scan of one entry found.
#[derive(Default)]
struct Scan<'a> {
    /// What reads like a pattern of a shell, as written: a `?`, and a
    /// `[`…`]` inside one name whose content is a character class
    /// ([`is_class`]). A bracket that holds a `*` is passed over: the
    /// entry reads that `*` as its own wildcard.
    patterns: Distinct<'a>,
    /// The runs that hold one. A run is what stands between two `/` and
    /// two `*` of the entry: the text the matcher compares with a path
    /// character for character (`nika_cap::glob_admits`, one name at a
    /// time, each name cut at its `*`).
    runs: Distinct<'a>,
    /// The work: characters looked at and pieces compared.
    steps: usize,
}

/// Read an entry run by run. The scan is one pass: its cursor only moves
/// forward, and from a `[` it looks ahead at no more than [`PAIR_MAX`]
/// characters of content. An entry with no `]` holds no pair, so only its
/// `?` is looked for.
fn scan(entry: &str) -> Scan<'_> {
    // Reading the entry once for a `]` is the first of the steps.
    let mut read = Scan {
        steps: entry.len(),
        ..Scan::default()
    };
    let marks: &[char] = if entry.contains(']') {
        &['?', '[']
    } else {
        &['?']
    };
    for run in entry.split('/').flat_map(|name| name.split('*')) {
        let mut rest = run;
        let mut holds = false;
        while let Some(at) = rest.find(marks) {
            read.steps += at + 1;
            // Both marks are one byte long: `after` is what follows the mark.
            let (mark, after) = rest[at..].split_at(1);
            let pattern = if mark == "?" {
                Some((mark, after))
            } else {
                match bracket(after, &mut read.steps) {
                    // The pair as written: its two brackets are a byte each.
                    Some((content, tail)) if is_class(content, &mut read.steps) => {
                        Some((&rest[at..at + content.len() + 2], tail))
                    }
                    _ => None,
                }
            };
            let Some((pattern, tail)) = pattern else {
                rest = after;
                continue;
            };
            read.patterns.note(pattern, &mut read.steps);
            holds = true;
            rest = tail;
        }
        read.steps += rest.len();
        if holds {
            read.runs.note(run, &mut read.steps);
        }
    }
    read
}

/// The content of the bracket pair opened just before `after`, and what
/// follows its `]`, when that content is at most [`PAIR_MAX`] characters
/// long. A POSIX class inside the pair (`[:digit:]`) is read whole, so the
/// `]` that ends it does not close the pair.
fn bracket<'a>(after: &'a str, steps: &mut usize) -> Option<(&'a str, &'a str)> {
    let (mut at, mut read) = (0, 0);
    while read <= PAIR_MAX {
        let rest = &after[at..];
        *steps += 1;
        if let Some(len) = posix_class_len(rest, steps) {
            // A class is ASCII: as many characters as bytes.
            at += len;
            read += len;
        } else if let Some(tail) = rest.strip_prefix(']') {
            return Some((&after[..at], tail));
        } else {
            at += rest.chars().next()?.len_utf8();
            read += 1;
        }
    }
    None
}

/// The length of the POSIX class `text` opens with (`[:name:]`, the name
/// made of ASCII letters, [`PAIR_MAX`] of them at most), if it opens with
/// one. The letters are read once, and nothing after them but the `:]`.
fn posix_class_len(text: &str, steps: &mut usize) -> Option<usize> {
    let name = text.strip_prefix("[:")?;
    let letters = name
        .bytes()
        .take(PAIR_MAX)
        .take_while(u8::is_ascii_alphabetic)
        .count();
    *steps += letters;
    (letters > 0 && name[letters..].starts_with(":]")).then_some(letters + 4)
}

/// Is the content of a `[`…`]` what a shell reads as a character class? It
/// holds no white space, and it is at most three characters long, opens
/// with `!` or `^`, holds a POSIX class, or holds a range ([`is_range`]).
/// An empty pair is none.
fn is_class(content: &str, steps: &mut usize) -> bool {
    let chars: Vec<char> = content.chars().collect();
    *steps += chars.len();
    if chars.is_empty() || chars.iter().any(|c| c.is_whitespace()) {
        return false;
    }
    chars.len() <= 3
        || matches!(chars[0], '!' | '^')
        || content
            .char_indices()
            .any(|(at, _)| posix_class_len(&content[at..], steps).is_some())
        || (1..chars.len() - 1).any(|dash| chars[dash] == '-' && is_range(&chars, dash))
}

/// Is the `-` at `dash` the middle of a range: two digits, two lower-case
/// or two upper-case ASCII letters, in ascending order, standing on their
/// own? `0-9` is one, and so is each half of `a-zA-Z`. `2020-2024` and
/// `pre-release` hold a `-` between two longer runs, a span and a word.
fn is_range(chars: &[char], dash: usize) -> bool {
    let (from, to) = (chars[dash - 1], chars[dash + 1]);
    let kind = char_kind(from);
    if kind.is_none() || kind != char_kind(to) || from >= to {
        return false;
    }
    let joins = |at: Option<usize>| {
        at.and_then(|at| chars.get(at))
            .is_some_and(|c| char_kind(*c) == kind)
    };
    !joins(dash.checked_sub(2)) && !joins(Some(dash + 2))
}

/// What a range is made of: digits, lower-case or upper-case ASCII letters.
fn char_kind(c: char) -> Option<u8> {
    match c {
        '0'..='9' => Some(0),
        'a'..='z' => Some(1),
        'A'..='Z' => Some(2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    /// The hint kind `nika check` prints and `nika explain` teaches.
    const KIND: &str = "fs-literal-chars";

    /// What in an entry reads like a pattern of a shell, each once, in the
    /// order written. The rows here hold fewer than the hint names.
    fn patterns(entry: &str) -> Vec<&str> {
        let read = super::scan(entry);
        assert_eq!(read.patterns.others, Vec::<&str>::new(), "{entry}");
        read.patterns.named
    }

    /// The `fs-literal-chars` hints of a pure-compute file under `permits`,
    /// which stays clean: a hint is never a refusal.
    fn hints_under(permits: &str) -> Vec<crate::Hint> {
        let yaml = format!(
            "nika: w\n{permits}tasks:\n  one:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: null, expression: \"1\" }} }}\n"
        );
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("valid fixture");
        let report = crate::check(&wf);
        assert!(report.is_clean(), "a hint is never a refusal: {report:?}");
        report
            .hints
            .into_iter()
            .filter(|hint| hint.kind == KIND)
            .collect()
    }

    /// The whole advice for one entry: what it holds that a shell reads as
    /// a pattern, and the text a path must hold for the entry to match it.
    fn advice(side: &str, entry: &str, held: &str, text: &str) -> String {
        format!(
            "`permits.fs.{side}` entry `{entry}` holds {held}, which a shell reads as a pattern. \
             In a permits.fs entry only `*` and `**` are wildcards: `?`, `[` and `]` are read as \
             the characters themselves. This entry matches only a path that holds {text} as \
             written. To match a set of names, write `*` (any characters inside one name); a \
             name that really holds these characters needs no change"
        )
    }

    /// An entry that holds what a shell reads as a pattern is told how it
    /// reads: what it holds, that only `*` and `**` are wildcards, and what
    /// the entry therefore matches. The read entries come first. Each form
    /// is drawn on both sides: a `?`, a range, a leading `!` or `^`, a POSIX
    /// class, and a bracket pair of at most three characters.
    #[test]
    fn an_entry_that_reads_like_a_shell_pattern_is_told_how_it_reads() {
        let hints = hints_under(
            "permits:\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"./[0-9] - Part*/**\", \
             \"./in/**\", \"./ch?pter-*/p[1].txt\", \"./[!_]*/[a-z0-9].md\", \
             \"./[Rr]eadme.md\", \"./img[123].png\", \"./[[:digit:]]*/**\"]\n    write: \
             [\"./out/page-?.png\", \"./out/*\", \"./out/[^.]*/x\", \"./out/[A-Z][0-9]/**\", \
             \"./out/[[:alpha:]]*.txt\", \"./out/v[12]/**\"]\n",
        );
        let told: Vec<(&str, Option<&str>, &str, &str)> = hints
            .iter()
            .map(|hint| {
                (
                    hint.kind,
                    hint.code,
                    hint.task.as_str(),
                    hint.advice.as_str(),
                )
            })
            .collect();
        let expected = [
            advice("read", "./[0-9] - Part*/**", "`[0-9]`", "`[0-9] - Part`"),
            advice(
                "read",
                "./ch?pter-*/p[1].txt",
                "`?` and `[1]`",
                "`ch?pter-` and `p[1].txt`",
            ),
            advice(
                "read",
                "./[!_]*/[a-z0-9].md",
                "`[!_]` and `[a-z0-9]`",
                "`[!_]` and `[a-z0-9].md`",
            ),
            advice("read", "./[Rr]eadme.md", "`[Rr]`", "`[Rr]eadme.md`"),
            advice("read", "./img[123].png", "`[123]`", "`img[123].png`"),
            advice(
                "read",
                "./[[:digit:]]*/**",
                "`[[:digit:]]`",
                "`[[:digit:]]`",
            ),
            advice("write", "./out/page-?.png", "`?`", "`page-?.png`"),
            advice("write", "./out/[^.]*/x", "`[^.]`", "`[^.]`"),
            advice(
                "write",
                "./out/[A-Z][0-9]/**",
                "`[A-Z]` and `[0-9]`",
                "`[A-Z][0-9]`",
            ),
            advice(
                "write",
                "./out/[[:alpha:]]*.txt",
                "`[[:alpha:]]`",
                "`[[:alpha:]]`",
            ),
            advice("write", "./out/v[12]/**", "`[12]`", "`v[12]`"),
        ];
        let expected: Vec<(&str, Option<&str>, &str, &str)> = expected
            .iter()
            .map(|advice| (KIND, None, "-", advice.as_str()))
            .collect();
        assert_eq!(told, expected);
    }

    /// What reads like a pattern of a shell, entry by entry. A `?` does. A
    /// bracket pair does when its content holds no white space and is a
    /// range standing on its own, opens with `!` or `^`, holds a POSIX
    /// class, or is at most three characters long. A longer name in
    /// brackets does not: a title, a date, a span of years, a word with a
    /// dash. Neither does a pair that holds a space or a `*`, an empty
    /// pair, or a lone bracket.
    #[test]
    fn what_reads_like_a_shell_pattern_entry_by_entry() {
        let rows: &[(&str, &[&str])] = &[
            ("./[0-9]*/**", &["[0-9]"]),
            ("./[a-z]", &["[a-z]"]),
            ("./[A-Za-z0-9_]", &["[A-Za-z0-9_]"]),
            ("./[0-9a-f]", &["[0-9a-f]"]),
            ("./[!abcd]", &["[!abcd]"]),
            ("./[^.]*", &["[^.]"]),
            ("./[[:digit:]]*/**", &["[[:digit:]]"]),
            ("./[[:alpha:][:digit:]_]x", &["[[:alpha:][:digit:]_]"]),
            ("./[Rr]eadme.md", &["[Rr]"]),
            ("./img[123].png", &["[123]"]),
            ("./p[1].txt", &["[1]"]),
            ("./[v2]/x", &["[v2]"]),
            ("./[a-]", &["[a-]"]),
            ("./[!]", &["[!]"]),
            ("./[é]", &["[é]"]),
            ("./a?b/c?d", &["?"]),
            ("./[0-9]/[0-9]/?", &["[0-9]", "?"]),
            ("./é[0-9]é?", &["[0-9]", "?"]),
            ("./[Group] Title/**", &[]),
            ("./[A-B test]/x", &[]),
            ("./[a b]/x", &[]),
            ("./[!not this]/x", &[]),
            ("./[2024-05] report", &[]),
            ("./[2020-2024]", &[]),
            ("./[pre-release]", &[]),
            ("./[TODO]", &[]),
            ("./[*a-z]", &[]),
            ("./[]", &[]),
            ("./a]b", &[]),
            ("./x[/0-9]", &[]),
            ("./in/**", &[]),
        ];
        for (entry, expected) in rows {
            assert_eq!(patterns(entry), *expected, "{entry}");
        }
    }

    /// A longer name in brackets draws no hint, on either side: a title, a
    /// pair that holds a space, a date, a span of years, a word with a dash,
    /// a lone bracket. Neither does an entry of names and stars, a file with
    /// no `fs:` block, or one with no `permits:`.
    #[test]
    fn a_bracketed_name_draws_no_hint() {
        for permits in [
            "permits:\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"./[Group] Title/**\", \
             \"./[A-B test]/x\", \"./[2024-05] report/*\", \"./[2020-2024]/**\", \
             \"./[pre-release]/x\", \"./a]b/**\", \"./x[/y\"]\n    write: \
             [\"./out/[Group] Title/**\", \"./out/[A-B test]/x\", \"./out/[draft]/*\"]\n",
            "permits:\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"./in/**\", \"./a/*.csv\", \
             \"data\", \"./*Part*/**\"]\n    write: [\"./out/*\"]\n",
            "permits:\n  tools: [\"nika:jq\"]\n",
            "",
        ] {
            assert_eq!(hints_under(permits), Vec::new(), "{permits}");
        }
    }

    /// The scan is one pass with a bounded look-ahead, and its work is
    /// counted, not timed: the characters it looks at. An entry of `[:`
    /// repeated 5,000 times holds no `]`, so it is read twice and no more.
    /// With a `]` in it the count stays under a budget per character that
    /// the length of the entry does not move.
    #[test]
    fn the_scan_reads_an_entry_in_bounded_work() {
        const REPEATS: usize = 5_000;
        let open = "[:".repeat(REPEATS);
        assert_eq!(patterns(&open), Vec::<&str>::new());
        assert_eq!(super::scan(&open).steps, 2 * open.len());
        // From one `[` the scan looks ahead at no more than PAIR_MAX + 1
        // characters, a class name it tries is read up to PAIR_MAX letters,
        // and a pair it finds is read twice more by the rule: under
        // 6 × (PAIR_MAX + 2) per character, with the two readings of the
        // whole entry.
        let per_character = 6 * (super::PAIR_MAX + 2);
        let entries = [
            format!("{open}]"),
            format!("]{open}"),
            format!("{}:]]", "[:".repeat(REPEATS)),
            format!("{}]", "[:a".repeat(REPEATS)),
            format!("{}]", "[:alpha".repeat(REPEATS)),
            format!("{}]", "[".repeat(2 * REPEATS)),
            "[a]".repeat(REPEATS),
            "[[:alpha:]]".repeat(REPEATS),
        ];
        let mut over: Vec<String> = Vec::new();
        for entry in &entries {
            let steps = super::scan(entry).steps;
            let budget = entry.len() * per_character;
            if steps > budget {
                let shape: String = entry.chars().take(12).collect();
                over.push(format!(
                    "{steps} steps for {} characters (budget {budget}): {shape}…",
                    entry.len()
                ));
            }
        }
        assert!(over.is_empty(), "{}", over.join("\n"));
        // The rule is the one of the other tests: the last three characters
        // before the `]` are a pair of at most three.
        assert_eq!(patterns(&format!("{open}]")), ["[:[:]"]);
    }

    /// A pair is read up to `PAIR_MAX` characters of content. One character
    /// more and it is not read as a pair, so it draws no hint.
    #[test]
    fn a_pair_longer_than_the_scan_reads_draws_no_hint() {
        let fits = format!("[!{}]", "a".repeat(super::PAIR_MAX - 1));
        assert_eq!(patterns(&format!("./{fits}/x")), [fits.as_str()]);
        let too_long = format!("./[!{}]/x", "a".repeat(super::PAIR_MAX));
        assert_eq!(patterns(&too_long), Vec::<&str>::new());
    }

    /// The work one hint takes for `entry`, counted: characters looked at
    /// and names compared.
    fn work(entry: &str) -> usize {
        super::told("read", entry).1
    }

    /// One hint names eight patterns at most, and eight of the runs that
    /// hold one. Past eight the advice says how many more the entry holds.
    #[test]
    fn a_hint_names_eight_patterns_and_counts_the_rest() {
        /// How the advice lists the first eight of anything.
        type Listed = fn(&[String]) -> String;
        let pairs: Vec<String> = (0..20).map(|n| format!("[{n:02}]")).collect();
        let runs: Vec<String> = pairs.iter().map(|pair| format!("{pair}a")).collect();
        let quoted = |items: &[String]| -> Vec<String> {
            items.iter().map(|item| format!("`{item}`")).collect()
        };
        // (pairs in the entry, how the advice lists the first eight)
        let rows: [(usize, Listed); 3] = [
            (20, |eight| format!("{} and 12 more", eight.join(", "))),
            (9, |eight| format!("{} and 1 more", eight.join(", "))),
            (8, |eight| {
                format!("{} and {}", eight[..7].join(", "), eight[7])
            }),
        ];
        for (count, list) in rows {
            let entry = format!("./{}/x", runs[..count].join("/"));
            let hints = hints_under(&format!(
                "permits:\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"{entry}\"]\n"
            ));
            let told: Vec<&str> = hints.iter().map(|hint| hint.advice.as_str()).collect();
            let expected = advice(
                "read",
                &entry,
                &list(&quoted(&pairs[..8])),
                &list(&quoted(&runs[..8])),
            );
            assert_eq!(told, [expected.as_str()], "{count} pairs");
        }
    }

    /// The work of one hint grows with the length of the entry, whatever
    /// the number of distinct patterns and runs it holds: 5,000 distinct
    /// pairs, each in its own run or all in one, and 5,000 distinct runs
    /// that hold a `?`. Counted, not timed.
    #[test]
    fn the_work_of_a_hint_grows_with_the_length_of_the_entry() {
        const DISTINCT: usize = 5_000;
        let digit = |n: usize| {
            let value = u32::try_from(n % 36).unwrap_or(0);
            char::from_digit(value, 36).unwrap_or('0')
        };
        let name =
            |n: usize| -> String { [digit(n / 1296), digit(n / 36), digit(n)].iter().collect() };
        let pairs: Vec<String> = (0..DISTINCT).map(|n| format!("[{}]", name(n))).collect();
        let marks: Vec<String> = (0..DISTINCT).map(|n| format!("{}?", name(n))).collect();
        let entries = [pairs.join("/"), pairs.concat(), marks.join("/")];
        // A pair of three is read and noted in under twenty steps, and
        // counting the distinct names sorts them, about thirteen
        // comparisons a name for 5,000: under twenty steps a character.
        // Comparing every name with every other takes hundreds.
        let mut over: Vec<String> = Vec::new();
        for entry in &entries {
            let (steps, budget) = (work(entry), 20 * entry.len());
            if steps > budget {
                let shape: String = entry.chars().take(12).collect();
                over.push(format!(
                    "{steps} steps for {} characters (budget {budget}): {shape}…",
                    entry.len()
                ));
            }
        }
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// What the hint says is what the matcher does (`nika_cap::glob_admits`,
    /// the one check and the run gate both call): the entry admits the name
    /// that holds the characters, and not the name a shell would have
    /// matched with them.
    #[test]
    fn the_hint_says_what_the_matcher_does() {
        for (entry, as_written, as_a_shell_reads_it) in [
            (
                "./[0-9] - Part*/**",
                "./[0-9] - Part one/a.webp",
                "./1 - Part one/a.webp",
            ),
            ("./out/page-?.png", "./out/page-?.png", "./out/page-1.png"),
            ("./out/[^.]*/x", "./out/[^.]a/x", "./out/a/x"),
        ] {
            assert!(nika_cap::glob_admits(entry, as_written), "{entry}");
            assert!(
                !nika_cap::glob_admits(entry, as_a_shell_reads_it),
                "{entry}"
            );
        }
    }

    /// `nika explain fs-literal-chars` teaches the slot `check` prints.
    #[test]
    fn the_printed_slot_has_a_teaching() {
        assert_eq!(
            crate::hint_help(KIND),
            Some(
                "a `permits.fs` entry that holds what a shell reads as a pattern: a `?`, or a \
                 bracket pair with no space in it that holds a range (`[0-9]`), opens with \
                 `!` or `^`, holds a POSIX class (`[[:digit:]]`) or is at most three \
                 characters long (`[Rr]`). An entry has two wildcards: `*` (any characters \
                 inside one name) and `**` (any number of folders). `?` and `[`…`]` are read \
                 as the characters themselves, so `./[0-9]*/**` matches a folder whose name \
                 starts with the text `[0-9]`, not with a digit. To match a set of names write \
                 `*`, or one entry per name; a name that really holds these characters is \
                 granted as written and needs no change. A longer name in brackets \
                 (`[Group] Title`, `[2024-05] report`) draws no hint. Advisory (`is_clean` \
                 ignores it)"
            )
        );
    }
}
