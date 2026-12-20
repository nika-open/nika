// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A command word the shell computes (`$N run x` · `"$EDITOR" notes.txt`)
//! names a program the guard cannot know. It never guesses one into an
//! allow, and it does not refuse every such line either: the words after
//! the command word, and what feeds it, say whether it could be a run.

use super::lex::Tok;
use super::{SegCtx, Verdict, Written};

/// A dynamic command word (`$(echo nika) run x` · `$N run x`) is
/// UNKNOWABLE — the guard never guesses an expansion into an allow. It
/// stays no affair of the guard's only when nothing could make it a run:
/// no script fed by a pipe, a heredoc or a redirect, and no word after it
/// that may carry one (`"$EDITOR" notes.txt` · `"$N" check wf.nika` were
/// refused, and the refusal taught agents to hide their commands in
/// script files the guard never sees).
pub(super) fn dynamic_command(first: &Tok, rest: &[&Tok], ctx: SegCtx) -> Option<Verdict> {
    let may_run = ctx.fed_by_pipe || ctx.feed.is_some() || may_carry_a_run(rest, ctx.written);
    may_run.then(|| rides_an_expansion(&first.text, ctx.written))
}

/// Whether the words after a dynamic command word could make it a run.
/// As the line writes them: another expansion, or the letters of `run`.
/// In a guess ([`Written::Guessed`]): `run` as a word of its own in a
/// word the line writes. In both: what a shell would expand in its
/// script, behind a word that may be its `-c` (`'nika r${x}un'` is plain
/// text to the line and a run to that shell; the same `$` in
/// `"$AWK" '{print $2}'` is awk's).
pub(super) fn may_carry_a_run(words: &[&Tok], written: Written) -> bool {
    let mut script = false;
    words.iter().any(|w| {
        script |= may_open_a_script(&w.text);
        if script && (w.dynamic || w.text.contains(['$', '`'])) {
            return true;
        }
        if written == Written::Guessed {
            names_a_run(&w.text)
        } else {
            w.dynamic || spells_a_run(&w.text)
        }
    })
}

/// Whether a word may be the option that makes a later one a shell's
/// script, alone or in a cluster, under either sign (`-c` · `-lc` · `+c`).
fn may_open_a_script(text: &str) -> bool {
    !text.starts_with("--")
        && text
            .strip_prefix(['-', '+'])
            .is_some_and(|cluster| cluster.contains('c'))
}

/// Whether a text holds the letters of `run` once the quotes and the
/// backslashes a shell removes are gone (`r\un` · `r""un`).
fn spells_a_run(text: &str) -> bool {
    text.replace(['\\', '"', '\''], "")
        .to_ascii_lowercase()
        .contains("run")
}

/// Whether a text could hold a run for a shell that reads it as its
/// script: the letters of `run`, or an expansion that may write them
/// (`r${x}un`), which a quoted word keeps as plain text.
pub(super) fn shows_a_run(text: &str) -> bool {
    text.contains(['$', '`']) || spells_a_run(text)
}

/// Whether `run` stands as a word of its own in a text, under any case:
/// as a shell reads it, its quotes and backslashes gone, or as `env -S`
/// does, each of its escapes a blank (`nika\_run`). A blank ends a word,
/// and so does what ends a command (`run;` · `run)` · `run>log`).
/// `--dry-run` and `runtests` name none.
fn names_a_run(text: &str) -> bool {
    let shell = text.replace(['\\', '"', '\''], "");
    let mut env = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
                env.push(' ');
            }
            '"' | '\'' => {}
            _ => env.push(c),
        }
    }
    [shell, env].iter().any(|read| {
        read.split(|c: char| c.is_whitespace() || ";|&)<>`".contains(c))
            .any(|word| word.eq_ignore_ascii_case("run"))
    })
}

/// The answer to a command word that rides an expansion: the guard never
/// guesses one into an allow. In a reading that leaves a word out, it
/// says so: the line can be written so that no word is.
pub(super) fn rides_an_expansion(word: &str, written: Written) -> Verdict {
    Verdict::Unavailable(if written == Written::Whole {
        format!(
            "the command word rides an expansion (`{word}`) — the guard judges the command a line names, it never guesses an expansion"
        )
    } else {
        format!(
            "the command word rides an expansion (`{word}`) once the shell leaves out an empty word of the wrapper before it — a quoted variable standing alone (`\"$X\"`) is never left out"
        )
    })
}
