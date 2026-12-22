// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the guard answers when it cannot read a line. On a line that names
//! nika nowhere ([`names_nika`]) it has no opinion, unless `run` follows a
//! command the shell computes. A refusal is one line long: what could not be
//! read, then the smallest rewrite that makes it readable.

use super::lex::Tok;
use super::{PROTOCOL_BUDGET, Verdict};

/// The refusal's text: what the guard could not read, and how to write it.
pub(super) fn unread(what: &str, rewrite: &str) -> String {
    format!("{what}; {rewrite}")
}

/// Whether a line names nika anywhere, in any case: a program, a workflow
/// file, a value it assigns, a heredoc's body, a comment. Read as the shell
/// joins it, without its line continuations, its quotes (a `$'…'` and a
/// `$"…"` included) and its backslashes.
pub(super) fn names_nika(line: &str) -> bool {
    let mut bare = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next_if_eq(&'\n');
            }
            '"' | '\'' => {}
            '$' if matches!(chars.peek(), Some('"' | '\'')) => {}
            _ => bare.push(c.to_ascii_lowercase()),
        }
    }
    bare.contains("nika")
}

/// A word of the line for a refusal: on one line, and no longer than a
/// person reads.
pub(super) fn quoted(word: &str) -> String {
    const SHOWN: usize = 80;
    let clean = |c: char| if c.is_control() { ' ' } else { c };
    let mut text: String = word.chars().take(SHOWN).map(clean).collect();
    if word.chars().nth(SHOWN).is_some() {
        text.push('…');
    }
    format!("`{text}`")
}

/// The text of the words a value makes.
pub(super) fn text_of(words: &[Tok]) -> String {
    let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    texts.join(" ")
}

/// A refusal reached through a value the line gives a word.
pub(super) fn through(word: &Tok, value: &str, found: &Verdict) -> Verdict {
    let why = bounded(format!(
        "{} rides an expansion, and the line gives it the value {}: {}",
        quoted(&word.text),
        quoted(value),
        found.why()
    ));
    match found {
        Verdict::Deny(_) => Verdict::Deny(why),
        _ => found.told(why),
    }
}

/// A reason no longer than a hook may answer.
pub(super) fn bounded(mut reason: String) -> String {
    let mut end = reason.len().min(PROTOCOL_BUDGET);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    reason.truncate(end);
    reason
}
