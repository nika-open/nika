// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `xargs` runs a command on words it reads from its stdin, which the line
//! does not show. The guard reads the command the line writes with a mark
//! where those words go, as an expansion no line gives a value: `xargs bash
//! ./x.sh` names its script, `xargs bash` and `xargs nika` do not say what
//! they run.

use std::path::Path;

use super::lex::Tok;
use super::unread::unread;
use super::{SegCtx, Verdict, judged};

/// The words xargs adds after the command it is given.
const REST: &str = "${xargs:rest}";

/// The one word that replaces the mark of `-I`.
const ITEM: &str = "${xargs:item}";

/// Whether a word stands for all those xargs adds.
pub(super) fn is_rest(word: &Tok) -> bool {
    word.dynamic && word.text == REST
}

/// Whether a word stands for one that xargs writes.
pub(super) fn is_item(word: &Tok) -> bool {
    word.dynamic && word.text == ITEM
}

/// Whether xargs writes a word, or part of it.
pub(super) fn writes(word: &Tok) -> bool {
    word.dynamic && (word.text.contains(REST) || word.text.contains(ITEM))
}

/// The xargs options that swallow the NEXT word as their value (BSD and
/// GNU — attached forms like `-I{}` or `-n1` ride one word).
const VALUE_FLAGS: &[&str] = &[
    "-E",
    "-I",
    "-J",
    "-L",
    "-n",
    "-P",
    "-R",
    "-S",
    "-s",
    "-a",
    "-d",
    "--arg-file",
    "--delimiter",
    "--max-args",
    "--max-procs",
    "--max-chars",
    "--process-slot-var",
];

/// Where xargs puts the words it reads.
enum Place<'a> {
    /// After the command's own.
    End,
    /// Each of them in turn, where the command writes this mark (`-I`).
    Each(&'a str),
    /// All of them, in the place of the first word that is the mark (BSD's
    /// `-J`).
    All(&'a str),
}

impl<'a> Place<'a> {
    /// What an option says of it, and `next` the word after the option.
    fn of(option: &'a str, next: Option<&'a str>) -> Option<Self> {
        let value = |inline: &'a str| {
            if inline.is_empty() {
                next.map(Self::Each)
            } else {
                Some(Self::Each(inline))
            }
        };
        match option {
            // GNU: the mark is `{}` unless the option names another.
            "-i" | "--replace" => Some(Self::Each("{}")),
            "-J" => next.map(Self::All),
            _ => {
                if let Some(mark) = option.strip_prefix("-I") {
                    value(mark)
                } else if let Some(mark) = option.strip_prefix("--replace=") {
                    value(mark)
                } else if let Some(mark) = option.strip_prefix("-J") {
                    Some(Self::All(mark))
                } else {
                    option.strip_prefix("-i").map(Self::Each)
                }
            }
        }
    }

    /// The command `words` name, with what xargs writes marked.
    fn fill(&self, words: &[&Tok]) -> Vec<Tok> {
        let mut filled: Vec<Tok> = words.iter().map(|word| (*word).clone()).collect();
        match self {
            Self::End => filled.push(Tok::computed(REST)),
            Self::Each(mark) => {
                for word in filled.iter_mut().filter(|word| word.text.contains(mark)) {
                    *word = Tok::computed(&word.text.replace(mark, ITEM));
                }
            }
            Self::All(mark) => {
                if let Some(word) = filled.iter_mut().find(|word| word.text == *mark) {
                    *word = Tok::computed(REST);
                }
            }
        }
        filled
    }
}

/// `xargs [opts] CMD …` — the argv's tail rides stdin, so a command the
/// guard would judge is unknowable (VISIBLE); any other command — or
/// none: xargs then runs `echo` — is no affair of the guard's. The command
/// reads nothing from the pipe: xargs does.
pub(super) fn xargs_command(words: &[&Tok], ctx: SegCtx, cwd: Option<&Path>) -> Option<Verdict> {
    let mut place = Place::End;
    let mut k = 1;
    while let Some(word) = words.get(k)
        && word.text.starts_with('-')
    {
        let text = word.text.as_str();
        let next = words.get(k + 1).map(|next| next.text.as_str());
        place = Place::of(text, next).unwrap_or(place);
        k += if VALUE_FLAGS.contains(&text) { 2 } else { 1 };
    }
    let command = words.get(k..).filter(|command| !command.is_empty())?;
    let filled = place.fill(command);
    let ctx = SegCtx {
        fed_by_pipe: false,
        feed: None,
        ..ctx
    };
    judged(&filled.iter().collect::<Vec<_>>(), ctx, cwd).map(|found| {
        found.told(unread(
            "xargs builds the argv from stdin — the run's file is unknowable",
            "run nika on each file by its name",
        ))
    })
}
