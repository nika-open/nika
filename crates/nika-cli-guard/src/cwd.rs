// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The directory a line's own shell is in, segment after segment. The
//! guard follows one shape only: `cd` or `pushd`, written as the bare
//! name (also after `builtin`), with one target made of letters, digits,
//! `.`, `_`, `/`, `~` and `-` and no `..`, run by the line's own shell as a
//! command of a flat list joined by `;`, newlines and `&&`, or inside a
//! leading `( … )` that the closing paren undoes. Anything else that may move
//! the shell, a folder held in a variable included, leaves the directory
//! unknown (`None`) to the end of the line. An unknown
//! directory is never a guess: a relative workflow then resolves to
//! nothing, and a script's name counts as stdin only where every directory
//! could hold it as one (`0` · `../fd/0`). A line with no such command
//! keeps the directory it started in, whatever its shape.

use std::path::{Path, PathBuf};

use super::lex::{Op, Seg, Tok};
use super::{SegCtx, basename, is_paren};

/// `cd` · `pushd` · `popd` · `chdir`: the shape above moves the
/// directory; any other gives `None`.
pub(super) fn apply_dir(name: &str, words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) {
    let follows =
        ctx.plain && !ctx.piped && (name == "cd" || (name == "pushd" && !ctx.within.posix));
    let Some(dir) = follows
        .then(|| target(name, words.get(1..).unwrap_or_default()))
        .flatten()
    else {
        *cwd = None;
        return;
    };
    let path = Path::new(dir);
    // A relative name other than `./…` is looked up in `CDPATH` first.
    if ctx.within.cdpath && !path.is_absolute() && dir != "." && !dir.starts_with("./") {
        *cwd = None;
        return;
    }
    *cwd = if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        cwd.as_deref().map(|base| base.join(path))
    };
}

/// The one directory a `cd` or `pushd` names, after `-L` (`cd`) and
/// `--`: a single static word made of letters, digits, `.`, `_`, `/`,
/// `~` and `-`, starting with neither `-` nor `~`, with no `..`. Any
/// other operand list gives none.
fn target<'a>(name: &str, args: &[&'a Tok]) -> Option<&'a str> {
    let mut rest = args;
    while let Some(first) = rest.first() {
        match first.text.as_str() {
            "--" if !first.dynamic => {
                rest = &rest[1..];
                break;
            }
            "-L" if name == "cd" && !first.dynamic => rest = &rest[1..],
            _ => break,
        }
    }
    let &[one] = rest else {
        return None;
    };
    let text = one.text.as_str();
    let plain = text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '~' | '-'));
    (!one.dynamic
        && plain
        && !text.is_empty()
        && !text.starts_with(['-', '~'])
        && !text.contains(".."))
    .then_some(text)
}

/// Whether every redirect of a segment is one that cannot fail: to or
/// from `/dev/null`, or a copy onto stdin, stdout or stderr (`2>&1`).
pub(super) fn sure_redirects(toks: &[Tok]) -> bool {
    toks.iter().enumerate().all(|(k, t)| {
        if t.op != Some(Op::Redirect) {
            return true;
        }
        if t.text.contains('&') && t.text.ends_with(|c: char| c.is_ascii_digit()) {
            return matches!(t.text.rsplit('&').next(), Some("0" | "1" | "2"));
        }
        toks.get(k + 1)
            .is_some_and(|target| target.op.is_none() && target.text == "/dev/null")
    })
}

/// Whether the redirect that opens `toks` gives a command no byte to read
/// (`</dev/null`).
pub(super) fn reads_nothing(toks: &[Tok]) -> bool {
    matches!(
        toks,
        [redirect, target, ..] if matches!(redirect.text.as_str(), "<" | "0<")
            && target.op.is_none() && !target.dynamic && target.text == "/dev/null"
    )
}

/// The commands that change what later commands of the line do, or
/// where they run: once one runs, the directory is unknown to the end of
/// the line.
const RECONFIGURES: &[&str] = &[
    "alias",
    "autoload",
    "disable",
    "emulate",
    "enable",
    "function",
    "hash",
    "setopt",
    "shopt",
    "trap",
    "unalias",
    "unfunction",
    "unhash",
    "unsetopt",
];

/// The `set -o` names a line may turn on or off and keep the directory.
const SET_NAMES: &[&str] = &["errexit", "nounset", "pipefail", "xtrace", "verbose"];

/// Whether a segment defines a function (`name ( )` · `( )`), names a
/// command from [`RECONFIGURES`] anywhere, or turns on a `set` option
/// other than `-e`, `-E`, `-u`, `-x`, `-v` and [`SET_NAMES`].
pub(super) fn reconfigures(seg: &Seg) -> bool {
    let toks: Vec<&Tok> = seg
        .toks
        .iter()
        .filter(|t| t.op != Some(Op::Redirect))
        .collect();
    let empty_parens = toks
        .windows(2)
        .any(|w| is_paren(w[0], "(") && is_paren(w[1], ")"));
    let words: Vec<&str> = toks
        .iter()
        .filter(|t| t.op.is_none())
        .map(|t| t.text.as_str())
        .collect();
    empty_parens
        || words
            .iter()
            .any(|w| RECONFIGURES.contains(&basename(w).to_ascii_lowercase().as_str()))
        || words
            .iter()
            .enumerate()
            .any(|(k, w)| *w == "set" && sets_another_option(&words[k + 1..]))
}

/// Whether a segment holds a command that may move the shell: a
/// directory builtin, `eval`, `source`, `.`, `exec`, or a command word
/// that is an expansion.
fn may_move(seg: &Seg) -> bool {
    let words = || seg.toks.iter().filter(|t| t.op.is_none());
    let dynamic_command = words()
        .find(|t| !super::is_assignment(&t.text))
        .is_some_and(|t| t.dynamic);
    dynamic_command
        || words().any(|t| {
            matches!(
                basename(&t.text),
                "cd" | "pushd" | "popd" | "chdir" | "eval" | "source" | "." | "exec"
            )
        })
}

/// Whether the words after a `set` turn on an option outside the short
/// list a line may use.
fn sets_another_option(args: &[&str]) -> bool {
    let mut names = 0usize;
    for word in args {
        if names > 0 {
            if !SET_NAMES.contains(word) {
                return true;
            }
            names -= 1;
            continue;
        }
        let Some(flags) = word.strip_prefix(['-', '+']) else {
            return false; // the positional parameters
        };
        if flags.is_empty() || flags == "-" {
            return false;
        }
        if !flags
            .chars()
            .all(|c| matches!(c, 'e' | 'E' | 'u' | 'x' | 'v' | 'o'))
        {
            return true;
        }
        names += flags.matches('o').count();
    }
    false
}

/// What the whole line says about how directory changes are read.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Shape {
    /// A flow keyword, a `{ }` group or a paren other than a leading
    /// subshell: a directory change anywhere in the line gives `None`.
    pub(super) complex: bool,
    /// The line may set `CDPATH` (or zsh's `cdpath`): a relative `cd` may
    /// land elsewhere than under the current directory.
    pub(super) cdpath: bool,
    /// The line runs a command substitution in the shell itself
    /// (`${ …; }`): the directory is unknown from its start.
    pub(super) in_shell: bool,
}

/// The flow keywords and group braces of the shells.
const FLOW: &[&str] = &[
    "{", "}", "case", "do", "done", "elif", "else", "esac", "fi", "for", "function", "if",
    "select", "then", "until", "while",
];

/// The commands that may set a variable named through an expansion.
const SETTERS: &[&str] = &[
    "declare",
    "export",
    "getopts",
    "local",
    "mapfile",
    "printf",
    "read",
    "readarray",
    "readonly",
    "typeset",
];

impl Shape {
    pub(super) fn of(line: &str, segs: &[Seg], posix: bool) -> Self {
        let toks = || segs.iter().flat_map(|seg| &seg.toks);
        let dynamic = toks().any(|t| t.dynamic);
        let complex = segs.iter().any(|seg| {
            let words: Vec<&Tok> = seg
                .toks
                .iter()
                .filter(|t| t.op != Some(Op::Redirect))
                .collect();
            let leading = words
                .iter()
                .take_while(|t| is_paren(t, "(") || t.text == "!")
                .count();
            words.iter().enumerate().any(|(k, t)| {
                (t.op.is_none() && FLOW.contains(&t.text.as_str()))
                    || (is_paren(t, "(") && k >= leading)
            })
        }) || (posix
            && toks().any(|t| t.op == Some(Op::Redirect) && t.text.starts_with('&')));
        let cdpath = toks().any(|t| {
            // `CDPATH=…` · `export CDPATH` · zsh's `cdpath=(…)`, or an
            // assignment whose name is an expansion.
            t.text.to_ascii_lowercase().contains("cdpath")
                || (t.dynamic
                    && t.text.contains('=')
                    && t.text
                        .split('=')
                        .next()
                        .is_some_and(|n| n.contains(['$', '`'])))
        }) || (dynamic && toks().any(|t| SETTERS.contains(&t.text.as_str())));
        let in_shell = ["${ ", "${\t", "${\n", "${|"]
            .iter()
            .any(|s| line.contains(s));
        // A `#` that starts a word is a comment, except in an interactive
        // zsh that does not read comments: the words after it may be
        // arguments of the command before it.
        let commented = line.char_indices().any(|(i, c)| {
            c == '#'
                && line[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|p| matches!(p, ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')'))
        });
        Self {
            complex: complex || commented,
            cdpath,
            in_shell,
        }
    }
}

/// The operator that ends the and-or list segment `i` belongs to: `None`
/// for the line's end, `Seq`, or `Background` (the whole list then runs
/// in a subshell of its own).
pub(super) fn list_end(segs: &[Seg], i: usize) -> Option<Op> {
    segs.iter()
        .skip(i)
        .map(|seg| seg.after)
        .find(|after| !matches!(after, Some(Op::And | Op::Or | Op::Pipe)))
        .flatten()
}

/// Where a segment sits in its and-or list (`a && cd x`): a command after
/// the list's first runs only when the ones before it succeeded, and one
/// after an `||` only when one before it failed.
#[derive(Debug, Default, Clone)]
struct List {
    joined: Joined,
    /// This list moved the directory.
    moved: bool,
    /// A move that holds only while `&&` carries the list on.
    pending: bool,
}

/// What came before the current segment of an and-or list.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Joined {
    /// Nothing: it is the list's first command.
    #[default]
    First,
    /// Only `&&` (or `|`).
    And,
    /// An `||`, somewhere before it.
    Or,
}

/// The directory bookkeeping of one line: its and-or list, the subshells
/// it opened, and whether the directory is lost for the rest of the line.
#[derive(Debug, Default)]
pub(super) struct Track {
    list: List,
    opened: Vec<(Option<PathBuf>, List)>,
    lost: bool,
}

impl Track {
    /// Before a segment runs: read the operator that joins it, then open
    /// its subshells. `false` when the line nests deeper than `max`.
    pub(super) fn enter(&mut self, seg: &Seg, max: usize, cwd: &mut Option<PathBuf>) -> bool {
        match seg.before {
            None | Some(Op::Seq | Op::Background | Op::Arm) => {
                if self.list.pending {
                    self.lose(cwd);
                }
                self.list = List::default();
            }
            Some(Op::Or) => {
                // The command after `||` runs when one before it failed,
                // the move included.
                if self.list.moved {
                    self.lose(cwd);
                }
                self.list.joined = Joined::Or;
            }
            Some(_) => {
                if self.list.joined == Joined::First {
                    self.list.joined = Joined::And;
                }
            }
        }
        let opening = seg.toks.iter().filter(|t| is_paren(t, "(")).count();
        if self.opened.len() + opening > max {
            self.lose(cwd);
            return false;
        }
        for _ in 0..opening {
            self.opened
                .push((cwd.clone(), std::mem::take(&mut self.list)));
        }
        true
    }

    /// After a segment ran and left its shell in `here`: keep a move made
    /// in the shape the guard follows, lose the directory for any other,
    /// then close the subshells the segment closes.
    pub(super) fn leave(
        &mut self,
        seg: &Seg,
        shape: Shape,
        background: bool,
        here: Option<PathBuf>,
        cwd: &mut Option<PathBuf>,
    ) {
        if reconfigures(seg) || (here.is_none() && may_move(seg)) {
            self.lose(cwd);
        } else if here != *cwd && !self.lost {
            if here.is_none() || shape.complex || background || self.list.joined == Joined::Or {
                self.lose(cwd);
            } else {
                *cwd = here;
                self.list.moved = true;
                self.list.pending = self.list.joined == Joined::And;
            }
        }
        for _ in 0..seg.toks.iter().filter(|t| is_paren(t, ")")).count() {
            if let Some((before, list)) = self.opened.pop() {
                *cwd = before;
                self.list = list;
            }
        }
        if self.lost {
            *cwd = None;
        }
    }

    /// The directory is unknown from here to the end of the line.
    pub(super) fn lose(&mut self, cwd: &mut Option<PathBuf>) {
        self.lost = true;
        *cwd = None;
    }
}
