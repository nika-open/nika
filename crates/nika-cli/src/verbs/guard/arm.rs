// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A segment cut by its first `)` (`pattern) body` · `(pattern) body`):
//! in a `case` arm the words before it are a pattern and the words after
//! it the arm's body, but the same shape closes a subshell whose last
//! command is followed by a keyword (`(true; cmd) then …`). Both sides are
//! judged and the worse verdict stands: a pattern (`*` · `x`) is no affair
//! of the guard's, a command there is.

use std::path::PathBuf;

use super::computed::{may_carry_a_run, rides_an_expansion};
use super::lex::Tok;
use super::{SegCtx, Verdict, analyze_command, fold, is_paren};

/// The words before and after a segment's first `)`, when that shape
/// holds: an optional leading `(`, plain words before the `)`, and a word
/// or a `(` after it.
pub(super) fn split<'a, 'b>(words: &'a [&'b Tok]) -> Option<(&'a [&'b Tok], &'a [&'b Tok])> {
    let start = usize::from(words.first().is_some_and(|w| is_paren(w, "(")));
    let close = words.iter().position(|w| is_paren(w, ")"))?;
    let before = words.get(start..close)?;
    let after = &words[close + 1..];
    let opens = after
        .first()
        .is_some_and(|w| w.op.is_none() || is_paren(w, "("));
    (!before.is_empty() && before.iter().all(|w| w.op.is_none()) && opens)
        .then_some((before, after))
}

/// Judge both sides: the words before the `)` on a scratch directory, the
/// words after it as any command; the worse verdict stands.
pub(super) fn judge(
    before: &[&Tok],
    after: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
) -> Option<Verdict> {
    let mut scratch = cwd.clone();
    let mut verdicts: Vec<Verdict> = [
        analyze_command(before, ctx, &mut scratch),
        analyze_command(after, ctx, cwd),
    ]
    .into_iter()
    .flatten()
    .collect();
    // A subshell closed before a keyword (`(…; $cmd) then …`): a dynamic
    // command word there is weighed against the words after the `)` too,
    // as a segment it ends always was. A `case` arm's body never opens
    // with these words.
    let closes_a_list = after
        .first()
        .is_some_and(|w| CLOSERS.contains(&w.text.as_str()));
    if let Some(word) = before.first().filter(|w| w.dynamic)
        && closes_a_list
        && may_carry_a_run(after, ctx.written)
    {
        verdicts.push(rides_an_expansion(&word.text, ctx.written));
    }
    (!verdicts.is_empty()).then(|| fold(verdicts))
}

/// The words that follow a complete command list, never open one.
const CLOSERS: &[&str] = &["then", "do", "done", "fi", "esac", "elif", "else", "}"];
