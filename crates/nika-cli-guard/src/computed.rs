// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A command word the shell computes (`$N run x` · `"$EDITOR" notes.txt`)
//! names a program the guard cannot know. It never guesses one into an
//! allow, and it does not refuse every such line either: the words after
//! the command word, and what feeds it, say whether it could be a run.

use std::path::Path;

use super::lex::Tok;
use super::script::read_text;
use super::unread::{names_nika, quoted, text_of, through, unread};
use super::{Feed, Known, SegCtx, Verdict, Written, analyze_command, basename, fold, value, xargs};

/// Judge a command whose first word the shell computes: as the line writes
/// it, then with each value the line gives the word, which can only refuse
/// ([`value`]). The command may move the shell, so its directory is not the
/// caller's.
pub(super) fn computed_command(
    words: &[&Tok],
    ctx: SegCtx,
    start: Option<&Path>,
) -> Option<Verdict> {
    let (first, rest) = words.split_first()?;
    value::runs_its_words(first);
    let written = dynamic_command(first, rest, ctx);
    let may_run = |text: &str| names_nika(text) || shows_a_run(text) || text.contains(COMPUTES);
    let readings = match value::readings(first, may_run) {
        Ok(readings) => readings,
        Err(more) => return Some(fold(written.into_iter().chain([more]).collect())),
    };
    let found = readings.iter().find_map(|words| {
        let mut command: Vec<&Tok> = words.iter().collect();
        command.extend_from_slice(rest);
        let mut here = start.map(Path::to_path_buf);
        value::with_values(first, || {
            analyze_command(&command, ctx.wrapped(), &mut here)
        })
        .filter(Verdict::refuses)
        .map(|found| through(first, &text_of(words), &found))
    });
    match (found, written) {
        (Some(found), Some(written)) => Some(fold(vec![found, written])),
        (found, written) => found.or(written),
    }
}

/// A call of a function of the line whose body runs the words it is called
/// with (`f() { "$@"; }; f nika run x` · `f() { bash -c "$1"; }; f 'nika run
/// x'`): a run or a script shown among them is judged, from a directory the
/// guard does not know. What the call reads may be the function's own: it is
/// no script the line shows.
pub(super) fn called_with(name: &str, words: &[&Tok], ctx: SegCtx) -> Option<Verdict> {
    let runs = value::run_by(name);
    let ctx = SegCtx {
        fed_by_pipe: false,
        feed: None,
        ..ctx.wrapped()
    };
    let shown = |w: &&Tok| {
        !w.dynamic
            && matches!(
                Known::of(basename(&w.text)),
                Some(Known::Nika | Known::Shell)
            )
    };
    let mut found = Vec::new();
    if runs.all
        && let Some(at) = words.iter().skip(1).position(shown)
    {
        found.extend(analyze_command(&words[at + 1..], ctx, &mut None));
    }
    let texts = runs.texts.iter().filter_map(|n| words.get(*n));
    found.extend(texts.map(|text| read_text(text, 0, None, ctx, ctx.within)));
    Some(fold(found)).filter(|verdict| *verdict != Verdict::NotOurs)
}

/// A command word with a brace list in it (`{nika,run,x}` · `b{ash,} …`):
/// the shell writes several words where the line shows one. It is the
/// guard's affair where a run could come of it.
pub(super) fn brace_command(first: &Tok, rest: &[&Tok], ctx: SegCtx) -> Option<Verdict> {
    let may_run = names_nika(&first.text)
        || spells_a_run(&first.text)
        || is_fed(rest, ctx)
        || may_carry_a_run(rest, ctx.written);
    may_run.then(|| {
        Verdict::Unavailable(unread(
            &format!(
                "the command word rides a brace expansion ({}) — the guard judges the command a line names, it never guesses an expansion",
                quoted(&first.text)
            ),
            "write each word of the command in full",
        ))
    })
}

/// A dynamic command word (`$(echo nika) run x` · `$N run x`) is
/// UNKNOWABLE — the guard never guesses an expansion into an allow. It
/// stays no affair of the guard's only when nothing could make it a run:
/// no script fed by a pipe, a heredoc or a redirect, and no word after it
/// that may carry one (`"$EDITOR" notes.txt` · `"$N" check wf.nika` were
/// refused, and the refusal taught agents to hide their commands in
/// script files the guard never sees).
///
/// `run` right after it, or after nika's own options, is the most ordinary
/// way to start a workflow through a variable (`"$NIKA" run x`): the line
/// shows a run, whatever it names.
fn dynamic_command(first: &Tok, rest: &[&Tok], ctx: SegCtx) -> Option<Verdict> {
    if past_global_options(rest)
        .first()
        .is_some_and(|next| !next.dynamic && next.text == "run")
    {
        return Some(rides_an_expansion(&first.text, ctx.written).told_shown());
    }
    if is_fed(rest, ctx) && ctx.written == Written::Whole {
        return Some(Verdict::Unavailable(unread(
            &format!(
                "the command word rides an expansion ({}), and what it reads {} — the guard cannot see a script it would run",
                quoted(&first.text),
                rides_the_feed(ctx)
            ),
            "name the command itself",
        )));
    }
    (is_fed(rest, ctx) || xargs::writes(first) || may_carry_a_run(rest, ctx.written))
        .then(|| rides_an_expansion(&first.text, ctx.written))
}

/// What follows the options nika takes before its verb (`--plain` ·
/// `--color never`).
fn past_global_options<'a, 'b>(mut words: &'a [&'b Tok]) -> &'a [&'b Tok] {
    while let [option, rest @ ..] = words {
        words = match option.text.split('=').next() {
            Some("--plain" | "--ascii") => rest,
            Some("--color" | "--hyperlink") if option.text.contains('=') => rest,
            Some("--color" | "--hyperlink") => rest.get(1..).unwrap_or_default(),
            _ => break,
        };
    }
    words
}

/// Whether bytes the line does not show reach a command that may be a
/// shell. Those that feed the block around it do when it has no word of
/// its own (`while read c; do $c; done < f`); a word names what it works on.
fn is_fed(rest: &[&Tok], ctx: SegCtx) -> bool {
    ctx.fed() && (!ctx.by_block || rest.is_empty())
}

/// How those bytes come.
pub(super) fn rides_the_feed(ctx: SegCtx) -> &'static str {
    match ctx.feed {
        Some(Feed::Heredoc) => "rides a heredoc",
        Some(Feed::Redirect) if !ctx.fed_by_pipe => "rides the redirect",
        _ => "rides the pipe",
    }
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

/// What a shell may write another word with: an expansion, a brace list or a
/// glob.
const COMPUTES: [char; 6] = ['$', '`', '{', '*', '?', '['];

/// Whether a text could start a run of nika's in the shell that reads it.
pub(super) fn may_run_nika(text: &str) -> bool {
    text.contains(COMPUTES) || (names_nika(text) && spells_a_run(text))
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
    let word = quoted(word);
    Verdict::Unavailable(if written == Written::Whole {
        unread(
            &format!(
                "the command word rides an expansion ({word}) — the guard judges the command a line names, it never guesses an expansion"
            ),
            "name the command itself",
        )
    } else {
        unread(
            &format!(
                "the command word rides an expansion ({word}) once the shell leaves out an empty word of the wrapper before it"
            ),
            "quote the variable that stands alone (`\"$X\"`): it is then never left out",
        )
    })
}
