// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `fs-literal-chars` hint: a `permits.fs` entry that holds `?`, `[` or `]`.
//!
//! A `permits.fs` entry has two wildcards: `*`, any run of characters inside
//! one name, and `**`, any number of folders. `?` and `[`…`]` are read as the
//! characters themselves, at check and at run (`nika_cap::glob_admits`),
//! while a shell and a gitignore file read them as wildcards. An entry
//! written `./[0-9] - Arc*/**` for « a folder whose name starts with a digit »
//! matches only a folder whose name starts with the text `[0-9] - Arc`, and
//! its author learned it when the run refused the read.
//!
//! The hint says how the entry reads, before that run. It changes no
//! verdict: a name that really holds these characters is granted exactly as
//! written, and the hint says that too.

use nika_schema::raw::RawWorkflow;

use super::{Hint, hint};

/// The hint kind (`nika explain fs-literal-chars` · the catalog row).
const KIND: &str = "fs-literal-chars";

/// The characters a shell reads as wildcards and a `permits.fs` entry
/// reads as themselves.
const LITERAL_CHARS: [char; 3] = ['?', '[', ']'];

/// One hint per `permits.fs` entry that holds `?`, `[` or `]`: the read
/// entries first, each list in the order written.
pub(super) fn push_fs_literal_chars_hints(hints: &mut Vec<Hint>, wf: &RawWorkflow) {
    let Some(fs) = wf.permits.as_ref().and_then(|p| p.value.fs.as_ref()) else {
        return;
    };
    for (side, entries) in [("read", &fs.read), ("write", &fs.write)] {
        for entry in entries {
            if let Some(advice) = advice(side, entry) {
                hints.push(hint(KIND, "-", advice));
            }
        }
    }
}

/// What one entry is told, `None` when it holds none of the three
/// characters: which ones it holds, that only `*` and `**` are wildcards,
/// and the text a path must hold for the entry to match it.
fn advice(side: &str, entry: &str) -> Option<String> {
    let held: Vec<String> = LITERAL_CHARS
        .iter()
        .filter(|c| entry.contains(**c))
        .map(|c| format!("`{c}`"))
        .collect();
    if held.is_empty() {
        return None;
    }
    Some(format!(
        "`permits.fs.{side}` entry `{entry}` holds {held}. In a permits.fs entry only `*` and \
         `**` are wildcards: `?`, `[` and `]` are read as the characters themselves. This \
         entry matches only a path that holds {text} as written. To match a set of names, \
         write `*` (any characters inside one name); a name that really holds these \
         characters needs no change",
        held = listed(&held),
        text = listed(&literal_runs(entry)),
    ))
}

/// The runs of an entry that hold one of the three characters, each once,
/// in the order written. A run is what stands between two `/` and two `*`
/// of the entry: the text the matcher compares with a path character for
/// character (`nika_cap::glob_admits`, one name at a time, each name cut at
/// its `*`).
fn literal_runs(entry: &str) -> Vec<String> {
    let mut runs: Vec<String> = Vec::new();
    for run in entry.split('/').flat_map(|name| name.split('*')) {
        let quoted = format!("`{run}`");
        if run.contains(LITERAL_CHARS) && !runs.contains(&quoted) {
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

    /// The whole advice for one entry: the characters it holds, and the
    /// text a path must hold for the entry to match it.
    fn advice(side: &str, entry: &str, held: &str, text: &str) -> String {
        format!(
            "`permits.fs.{side}` entry `{entry}` holds {held}. In a permits.fs entry only `*` \
             and `**` are wildcards: `?`, `[` and `]` are read as the characters themselves. \
             This entry matches only a path that holds {text} as written. To match a set of \
             names, write `*` (any characters inside one name); a name that really holds these \
             characters needs no change"
        )
    }

    /// Each entry that holds one of the three characters is told how it
    /// reads: which characters, that only `*` and `**` are wildcards, and
    /// what the entry therefore matches. The read entries come first, and
    /// an entry of names and stars is passed over.
    #[test]
    fn an_entry_with_a_bracket_or_a_question_mark_is_told_how_it_reads() {
        let hints = hints_under(
            "permits:\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"./[0-9] - Arc*/**\", \
             \"./in/**\", \"./ch?pter-*/p[1].txt\"]\n    write: [\"./out/page-?.png\", \
             \"./out/*\", \"./out/a]b/**\"]\n",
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
        let first = advice("read", "./[0-9] - Arc*/**", "`[` and `]`", "`[0-9] - Arc`");
        let second = advice(
            "read",
            "./ch?pter-*/p[1].txt",
            "`?`, `[` and `]`",
            "`ch?pter-` and `p[1].txt`",
        );
        let third = advice("write", "./out/page-?.png", "`?`", "`page-?.png`");
        let fourth = advice("write", "./out/a]b/**", "`]`", "`a]b`");
        assert_eq!(
            told,
            [
                (KIND, None, "-", first.as_str()),
                (KIND, None, "-", second.as_str()),
                (KIND, None, "-", third.as_str()),
                (KIND, None, "-", fourth.as_str()),
            ]
        );
    }

    /// No such character, no hint: names, `*` and `**` read as an author
    /// expects. Neither does a file with no `fs:` block or no `permits:`.
    #[test]
    fn an_entry_of_names_and_stars_draws_no_such_hint() {
        for permits in [
            "permits:\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"./in/**\", \"./a/*.csv\", \
             \"data\", \"./*Part*/**\"]\n    write: [\"./out/*\"]\n",
            "permits:\n  tools: [\"nika:jq\"]\n",
            "",
        ] {
            assert_eq!(hints_under(permits), Vec::new(), "{permits}");
        }
    }

    /// What the hint says is what the matcher does, at check and at run:
    /// the entry admits the name that holds the characters, and not the
    /// name a shell would have matched with them.
    #[test]
    fn the_hint_says_what_the_matcher_does() {
        for (entry, as_written, as_a_shell_reads_it) in [
            (
                "./[0-9] - Arc*/**",
                "./[0-9] - Arc one/a.webp",
                "./1 - Arc one/a.webp",
            ),
            ("./out/page-?.png", "./out/page-?.png", "./out/page-1.png"),
            ("./out/a]b/**", "./out/a]b/c.txt", "./out/ab/c.txt"),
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
                "a `permits.fs` entry that holds `?`, `[` or `]`. An entry has two wildcards: \
                 `*` (any characters inside one name) and `**` (any number of folders). `?` \
                 and `[`…`]` are read as the characters themselves, at check and at run, so \
                 `./[0-9]*/**` matches a folder whose name starts with the text `[0-9]`, not \
                 with a digit. To match a set of names write `*`, or one entry per name; a \
                 name that really holds these characters is granted as written and needs no \
                 change. Advisory (`is_clean` ignores it)"
            )
        );
    }
}
