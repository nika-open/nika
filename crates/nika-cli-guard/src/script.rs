// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The texts a shell reads as commands: a `-c` script, the script a pipe or
//! a redirect feeds, an `eval`, a `trap`. A text the line writes is judged
//! as a line; one that rides variables is judged with the values the line
//! gives them too ([`super::value`]).

use std::path::{Path, PathBuf};

use super::computed::{may_carry_a_run, may_run_nika, rides_the_feed};
use super::lex::Tok;
use super::unread::{quoted, text_of, through, unread};
use super::xargs::{is_item, is_rest};
use super::{Feed, SegCtx, Verdict, Within, basename, fold, judge_line_at, value};

/// A shell wrapper: only the `-c` script string is judgeable (`bash
/// foo.sh` hides its commands in a file the guard cannot see — no
/// verdict, like any non-nika command). A heredoc, pipe- or
/// redirect-fed script is bytes the line does not show — VISIBLE
/// degradation, never the silent pass (audit 2026-07-31). A pipe or a
/// redirect into a shell that runs a NAMED script file is that script's
/// data, never its commands (2026-12-11).
pub(super) fn shell_script(
    words: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
) -> Option<Verdict> {
    let shell = words
        .first()
        .map(|w| basename(&w.text).to_ascii_lowercase());
    let within = Within {
        posix: matches!(shell.as_deref(), Some("sh" | "dash")),
        ..ctx.within
    };
    // A heredoc fed to a shell IS its script — bytes the lexer keeps as
    // the command's data, never as commands: unjudgeable, full stop.
    if matches!(ctx.feed, Some(Feed::Heredoc)) {
        return Some(Verdict::Unavailable(unread(
            "a heredoc script feeds the shell — the guard cannot see the bytes it would run",
            "write its commands on the line",
        )));
    }
    // `+c` is `-c` too: bash and dash read both signs of an option cluster.
    let inline = |word: &&Tok| {
        let text = word.text.as_str();
        text.starts_with(['-', '+']) && !text.starts_with("--") && text[1..].contains('c')
    };
    let mut k = 1;
    while let Some(word) = words.get(k) {
        if inline(word) {
            let read = |(script, skip)| read_text(script, skip, cwd.as_deref(), ctx, within);
            let found: Vec<Verdict> = scripts(words, k).into_iter().map(read).collect();
            return (!found.is_empty()).then(|| fold(found));
        }
        // A long option that swallows the NEXT word as its value.
        k += if LONG_OPTIONS_WITH_A_VALUE.contains(&word.text.as_str()) {
            2
        } else {
            1
        };
    }
    // No `-c` script: a shell that reads its SCRIPT from stdin while
    // stdin rides a pipe or an input redirect (`sh < run.sh` · `curl … |
    // bash -s`) runs bytes the line does not show — unseeable, so
    // VISIBLE. A NAMED script file (`bash foo.sh < in.txt`) reads stdin
    // as data only: no verdict, the same as `bash foo.sh`.
    match operand(words, cwd.as_deref(), ctx.by_block) {
        Operand::Unknown => Some(Verdict::Unavailable(unread(
            "xargs writes the shell's own words from stdin — the guard cannot see the script they would run",
            "name the script on the line",
        ))),
        Operand::Stdin if ctx.fed() => Some(Verdict::Unavailable(unread(
            &format!(
                "a script {} into the shell — the guard cannot see the bytes it would run",
                rides_the_feed(ctx)
            ),
            "save it to a file and run that file by its name",
        ))),
        Operand::File | Operand::Stdin => None,
    }
}

/// What a shell may take for the script of the `-c` at `words[k]`, each
/// with where it starts in its word: the first word after the options, more
/// of which may follow the `-c` (`-ce X` · `-c -e X` · `-co errexit X` · `-c
/// -- X`). An expansion outside quotes may be an option too, or no word at
/// all: the word after it counts as well. A `-cSCRIPT` is one to no shell;
/// it is read all the same.
fn scripts<'a>(words: &[&'a Tok], k: usize) -> Vec<(&'a Tok, usize)> {
    let mut found = Vec::new();
    let cluster = words[k];
    let attached = cluster.text.find('c').map_or(0, |at| at + 1);
    let (opened, rest) = cluster.text.split_at(attached);
    let letters = !cluster.dynamic && rest.chars().all(|c| c.is_ascii_alphabetic());
    if !letters {
        found.push((cluster, attached));
    }
    let mut options = true;
    let mut at = k + 1 + values_after(if letters { &cluster.text } else { opened });
    while let Some(&word) = words.get(at) {
        let text = word.text.as_str();
        if options && !word.dynamic && text.starts_with(['-', '+']) {
            options = !matches!(text, "-" | "--");
            at += 1 + values_after(text);
            continue;
        }
        found.push((word, 0));
        if !word.dynamic || stands(word) {
            break;
        }
        at += 1;
    }
    found
}

/// How many words after a shell's option are its values: one for each `o`
/// or `O` of a cluster (`-o pipefail` · `+O extglob` · `-eo pipefail`) and
/// for each of [`LONG_OPTIONS_WITH_A_VALUE`]; any other long one takes none.
fn values_after(option: &str) -> usize {
    if LONG_OPTIONS_WITH_A_VALUE.contains(&option) {
        1
    } else if option.starts_with("--") {
        0
    } else {
        option.matches(['o', 'O']).count()
    }
}

/// Judge a text another shell reads, or this one later: as the line writes
/// it, then with the values the line gives the variables in it, which can
/// only refuse. The text starts `skip` bytes into the word.
pub(super) fn read_text(
    word: &Tok,
    skip: usize,
    cwd: Option<&Path>,
    ctx: SegCtx,
    within: Within,
) -> Verdict {
    let judge = |text: &str| {
        let text = text.get(skip..).unwrap_or_default();
        judge_line_at(text, cwd, ctx.depth, within)
    };
    let written = judge(&word.text);
    if written.refuses() {
        return written;
    }
    let readings = match value::readings(word, may_run_nika) {
        Ok(readings) => readings,
        Err(more) => return more,
    };
    let found = readings.iter().find_map(|words| {
        let text = text_of(words);
        let found = value::with_values(word, || judge(&text));
        found.refuses().then(|| through(word, &text, &found))
    });
    found.unwrap_or(written)
}

/// The long shell options that take the NEXT word as their value: bash's
/// `--rcfile` and `--init-file`, zsh's `--emulate`.
const LONG_OPTIONS_WITH_A_VALUE: [&str; 3] = ["--rcfile", "--init-file", "--emulate"];

/// Where a shell with no `-c` finds its script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operand {
    /// A file the line names, or stands for one.
    File,
    /// Its stdin.
    Stdin,
    /// A word `xargs` writes: a file, or a `-c` and its script.
    Unknown,
}

/// Where a shell reads its script from (bash/sh argument parsing): its
/// stdin when no script operand follows the options, when an `s` stands in
/// an option cluster (`-s` · `-es` · `+s`), or when the operand may name
/// stdin ([`names_stdin`]). An option may take the next words
/// ([`values_after`]); a lone `--` or `-` ends the options. An expansion
/// may become any word, or none: it counts as stdin, never as a file. In a
/// block fed from outside (`while read f; do bash "$f"; done < list`) a
/// quoted one is a word still, and counts as the file it most likely names.
fn operand(words: &[&Tok], cwd: Option<&Path>, by_block: bool) -> Operand {
    let computed = |k: usize| {
        let after = words.get(k + 1..).unwrap_or_default();
        if words[k..].iter().any(|w| is_rest(w)) {
            Operand::Unknown
        } else if (is_item(words[k]) && !may_carry_a_run(after, super::Written::Whole))
            || (by_block && stands(words[k]))
        {
            Operand::File
        } else {
            Operand::Stdin
        }
    };
    let mut k = 1;
    while let Some(w) = words.get(k) {
        if w.dynamic {
            return computed(k);
        }
        let text = w.text.as_str();
        if !text.starts_with(['-', '+']) {
            break; // the script operand
        }
        if text == "--" || text == "-" {
            k += 1;
            break;
        }
        let long = text.starts_with("--");
        let cluster = &text[1..];
        if !long && cluster.contains('s') {
            return Operand::Stdin;
        }
        let values = values_after(text);
        if words.iter().skip(k + 1).take(values).any(|v| v.dynamic) {
            return Operand::Stdin;
        }
        k += 1 + values;
    }
    match words.get(k) {
        None => Operand::Stdin,
        Some(w) if w.dynamic => computed(k),
        Some(w) if names_stdin(&w.text, cwd) => Operand::Stdin,
        Some(_) => Operand::File,
    }
}

/// Whether an expansion is one word still when its value is empty: every
/// variable it reads stands in double quotes.
fn stands(word: &Tok) -> bool {
    word.quoted && word.reads.iter().all(|read| !read.bare)
}

/// A script operand that may name the shell's own stdin: `-`, a path
/// whose last segment is `stdin` (`/dev/stdin`), or an fd path
/// (`/dev/fd/0` · `/proc/self/fd/0`) — any fd, since a line can dup stdin
/// onto another (`bash /dev/fd/3 3<&0`). The path is read after empty and
/// `.` segments fold (`//dev/stdin` · `/dev/./stdin`), a relative one
/// placed under the tracked `cd` (`cd /dev/fd && bash 0`). A path the
/// judge cannot place without the filesystem (a `..` segment, a `~` home)
/// counts as stdin, and so does a relative name whose last segment is a
/// bare number (`0` · `./0`), an fd name in any directory the line may sit
/// in. After a `cd` the guard could not follow the name alone says it: only
/// those are names of stdin, wherever the line sits (`cd "$D" && x | bash
/// gate.sh` runs the file). What a named file holds is the file's business,
/// as for `bash foo.sh`.
fn names_stdin(operand: &str, cwd: Option<&Path>) -> bool {
    if operand == "-" || operand.starts_with('~') {
        return true;
    }
    let relative = !operand.starts_with('/');
    let placed = match cwd {
        Some(dir) if relative => format!("{}/{operand}", dir.display()),
        _ => operand.to_owned(),
    };
    let segments: Vec<&str> = placed
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    let bare_number = |segment: &&str| segment.bytes().all(|b| b.is_ascii_digit());
    (relative && segments.last().is_some_and(bare_number))
        || segments.contains(&"..")
        || matches!(segments.as_slice(), [.., "stdin"] | [.., "fd", _])
}

/// `eval` with static text judges the text itself — the same bytes the
/// shell would re-parse (the arguments join on spaces, as eval does). An
/// expansion in it is unknowable, VISIBLE, unless the text shows a run all
/// the same. The directory is unknown after it.
pub(super) fn eval_command(
    words: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
) -> Option<Verdict> {
    let rest = &words[1..];
    if rest.is_empty() {
        return None; // a bare `eval` runs nothing
    }
    // The text may move the shell: the directory is unknown after it.
    let here = cwd.take();
    let joined;
    let text: &Tok = if let [one] = rest {
        one
    } else {
        let texts: Vec<&str> = rest.iter().map(|word| word.text.as_str()).collect();
        joined = Tok::plain(texts.join(" "));
        &joined
    };
    let found = read_text(text, 0, here.as_deref(), ctx, ctx.within);
    let ridden = rest.iter().find(|word| word.dynamic);
    Some(match ridden {
        Some(word) if !matches!(found, Verdict::Deny(_) | Verdict::Shown(_)) => {
            unseen_eval(&word.text)
        }
        _ => found,
    })
}

/// The answer to an `eval` over a value the line does not show.
fn unseen_eval(text: &str) -> Verdict {
    Verdict::Unavailable(unread(
        &format!(
            "eval rides an expansion ({}) — the shell reads the value as part of a command, and the line does not show it",
            quoted(text)
        ),
        "write the command without eval, or start nika in a command of its own",
    ))
}

/// `trap TEXT SIGNAL …`: the shell runs the text on a signal, on an error,
/// before each command or when it ends, wherever it is then. `trap -`, `trap
/// ''`, `trap -p` and a lone signal set no text.
pub(super) fn trap_command(words: &[&Tok], ctx: SegCtx) -> Option<Verdict> {
    let rest = match words.get(1..)? {
        [dashes, rest @ ..] if dashes.text == "--" && !dashes.dynamic => rest,
        [option, ..] if option.text.starts_with('-') && !option.dynamic => return None,
        rest => rest,
    };
    let [text, _signal, ..] = rest else {
        return None;
    };
    Some(read_text(text, 0, None, ctx, ctx.within))
}
