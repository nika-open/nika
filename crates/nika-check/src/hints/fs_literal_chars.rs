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
//! longer name in brackets, a title or a date, draws none. The hint changes
//! no verdict: a name that really holds these characters is granted exactly
//! as written, and the hint says that too.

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
    let found = patterns(entry);
    if found.is_empty() {
        return None;
    }
    let held: Vec<String> = found.iter().map(|p| format!("`{p}`")).collect();
    Some(format!(
        "`permits.fs.{side}` entry `{entry}` holds {held}, which a shell reads as a pattern. In \
         a permits.fs entry only `*` and `**` are wildcards: `?`, `[` and `]` are read as the \
         characters themselves. This entry matches only a path that holds {text} as written. \
         To match a set of names, write `*` (any characters inside one name); a name that \
         really holds these characters needs no change",
        held = listed(&held),
        text = listed(&literal_runs(entry, &found)),
    ))
}

/// What in an entry reads like a pattern of a shell, each once, in the
/// order written: a `?`, and a `[`…`]` inside one name whose content is a
/// character class ([`is_class`]), as written. A bracket that holds a `*`
/// is passed over: the entry reads that `*` as its own wildcard.
fn patterns(entry: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut note = |pattern: &str| {
        if !found.iter().any(|known| known == pattern) {
            found.push(pattern.to_owned());
        }
    };
    for name in entry.split('/') {
        let mut rest = name;
        while let Some(at) = rest.find(['?', '[']) {
            // Both marks are one byte long: `after` is what follows the mark.
            let (mark, after) = rest[at..].split_at(1);
            if mark == "?" {
                note("?");
                rest = after;
                continue;
            }
            match bracket(after) {
                Some((content, tail)) if !content.contains('*') && is_class(content) => {
                    note(&format!("[{content}]"));
                    rest = tail;
                }
                _ => rest = after,
            }
        }
    }
    found
}

/// The content of the bracket pair opened just before `after`, and what
/// follows its `]`. A POSIX class inside the pair (`[:digit:]`) is read
/// whole, so the `]` that ends it does not close the pair.
fn bracket(after: &str) -> Option<(&str, &str)> {
    let mut at = 0;
    while let Some(rest) = after.get(at..).filter(|rest| !rest.is_empty()) {
        if let Some(end) = posix_class_len(rest) {
            at += end;
        } else if let Some(tail) = rest.strip_prefix(']') {
            return Some((&after[..at], tail));
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// The length of the POSIX class `text` opens with (`[:name:]`, the name
/// made of ASCII letters), if it opens with one.
fn posix_class_len(text: &str) -> Option<usize> {
    let name = text.strip_prefix("[:")?;
    let end = name.find(":]")?;
    (end > 0 && name[..end].chars().all(|c| c.is_ascii_alphabetic())).then_some(end + 4)
}

/// Is the content of a `[`…`]` what a shell reads as a character class? It
/// holds no white space, and it is at most three characters long, opens
/// with `!` or `^`, holds a POSIX class, or holds a range ([`is_range`]).
/// An empty pair is none.
fn is_class(content: &str) -> bool {
    let chars: Vec<char> = content.chars().collect();
    if chars.is_empty() || chars.iter().any(|c| c.is_whitespace()) {
        return false;
    }
    chars.len() <= 3
        || matches!(chars[0], '!' | '^')
        || content
            .char_indices()
            .any(|(at, _)| posix_class_len(&content[at..]).is_some())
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

/// The runs of an entry that hold one of the patterns found, each once, in
/// the order written. A run is what stands between two `/` and two `*` of
/// the entry: the text the matcher compares with a path character for
/// character (`nika_cap::glob_admits`, one name at a time, each name cut at
/// its `*`).
fn literal_runs(entry: &str, found: &[String]) -> Vec<String> {
    let mut runs: Vec<String> = Vec::new();
    for run in entry.split('/').flat_map(|name| name.split('*')) {
        let quoted = format!("`{run}`");
        if found.iter().any(|pattern| run.contains(pattern.as_str())) && !runs.contains(&quoted) {
            runs.push(quoted);
        }
    }
    runs
}

/// `a` · `a and b` · `a, b and c`.
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    /// The hint kind `nika check` prints and `nika explain` teaches.
    const KIND: &str = "fs-literal-chars";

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
            assert_eq!(super::patterns(entry), *expected, "{entry}");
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
