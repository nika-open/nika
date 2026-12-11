// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The directory a line's own shell is in, segment after segment. After
//! each segment the guard holds either the directory bash, zsh and sh
//! would all be in, or nothing (`None`: unknown). A form it cannot place,
//! or that one shell runs differently from another, makes the directory
//! unknown, and a command that runs elsewhere (a pipeline, a background
//! job, another program) leaves it where it was. An unknown directory is
//! never a guess: a relative workflow then resolves to nothing, and a
//! relative script name counts as stdin.

use std::path::{Path, PathBuf};

use super::lex::{Op, Seg, Tok};
use super::{Runs, SegCtx};

/// A directory builtin (`cd` · `pushd` · `popd` · `chdir`) as the line's
/// own shell runs it.
pub(super) fn apply_dir(name: &str, words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) {
    // A pipeline runs its commands in subshells, and a wrapper runs
    // another program: the shell itself stays where it is.
    if ctx.piped || ctx.runs == Runs::Elsewhere {
        return;
    }
    // `popd` returns to a stack the shell held before the line; `chdir`
    // is a zsh builtin bash does not have; dash has no `pushd`.
    if ctx.runs == Runs::Unsure
        || matches!(name, "popd" | "chdir")
        || (ctx.within.posix && name == "pushd")
    {
        *cwd = None;
        return;
    }
    match target(name, words.get(1..).unwrap_or_default()) {
        Some(dir) => place(dir, ctx.within.cdpath, cwd),
        None => *cwd = None,
    }
}

/// A file the line's own shell runs (`source` · `.`): it may change the
/// directory, and the guard does not read it.
pub(super) fn sourced(ctx: SegCtx, cwd: &mut Option<PathBuf>) {
    if !ctx.piped && ctx.runs != Runs::Elsewhere {
        *cwd = None;
    }
}

/// The one directory a `cd` or `pushd` names, after the options every
/// shell reads alike (`-L` · `-P` for `cd`, and `--`). No operand (HOME,
/// or a swap of the stack), `-` (the previous directory), a stack entry
/// (`+1` · `-2`), any other option, two operands (zsh's `cd old new`) or
/// an expansion give none.
fn target<'a>(name: &str, args: &[&'a Tok]) -> Option<&'a str> {
    let mut rest = args;
    while let Some(first) = rest.first() {
        match first.text.as_str() {
            "--" if !first.dynamic => {
                rest = &rest[1..];
                break;
            }
            "-L" | "-P" if name == "cd" && !first.dynamic => rest = &rest[1..],
            _ => break,
        }
    }
    match rest {
        &[one] if !one.dynamic && !one.text.starts_with(['-', '+', '~']) => Some(one.text.as_str()),
        _ => None,
    }
}

/// Move to `dir`: an absolute directory replaces, a relative one joins.
/// When the line sets `CDPATH`, a relative name the shell would look up
/// there (any name but `.`, `..` and those starting `./` or `../`) is
/// unknown.
fn place(dir: &str, cdpath: bool, cwd: &mut Option<PathBuf>) {
    let path = Path::new(dir);
    if path.is_absolute() {
        *cwd = Some(path.to_path_buf());
        return;
    }
    let dotted = matches!(dir, "." | "..") || dir.starts_with("./") || dir.starts_with("../");
    if cdpath && !dotted {
        *cwd = None;
    } else if let Some(base) = cwd {
        *base = base.join(path);
    }
}

/// Whether the line names `CDPATH` (or zsh's `cdpath` array) anywhere: a
/// relative `cd` may then land elsewhere than under the current directory.
pub(super) fn mentions_cdpath(segs: &[Seg]) -> bool {
    segs.iter()
        .flat_map(|seg| &seg.toks)
        .any(|t| t.text.to_ascii_lowercase().contains("cdpath"))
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

/// Where a segment sits in its and-or list (`a && cd x || b`): a command
/// after the list's first may not run at all.
#[derive(Debug, Default)]
pub(super) struct List {
    /// A segment of this list has already run.
    started: bool,
    /// An `||` came before the current segment in this list.
    after_or: bool,
    /// A move that holds only while `&&` carries the list on.
    pending: bool,
}

impl List {
    /// Read the operator before a segment: a new list forgets a move
    /// that held only within the last one, and an `||` forgets it too.
    pub(super) fn enter(&mut self, before: Option<Op>, cwd: &mut Option<PathBuf>) {
        match before {
            None | Some(Op::Seq | Op::Background) => {
                if self.pending {
                    *cwd = None;
                }
                *self = Self::default();
            }
            Some(Op::Or) => {
                if self.pending {
                    *cwd = None;
                    self.pending = false;
                }
                self.after_or = true;
                self.started = true;
            }
            Some(_) => self.started = true,
        }
    }

    /// Keep the directory a segment left (`here`), or forget it: a move
    /// inside a block or after an `||` may never have run; a move after
    /// the list's first command holds only while `&&` carries on.
    pub(super) fn settle(
        &mut self,
        inside: bool,
        here: Option<PathBuf>,
        cwd: &mut Option<PathBuf>,
    ) {
        if here == *cwd {
            return;
        }
        if inside || self.after_or {
            *cwd = None;
            return;
        }
        *cwd = here;
        if self.started {
            self.pending = true;
        }
    }

    /// The line's end closes its last list.
    pub(super) fn close(&mut self, cwd: &mut Option<PathBuf>) {
        self.enter(None, cwd);
    }
}

/// The blocks a line opens: a command inside an `if`, a loop, a `case`
/// or a function body may not run, or not now.
#[derive(Debug, Default)]
pub(super) struct Blocks {
    stack: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    /// `if` · `while` · `until` · `for` · `select` · `case`.
    Flow,
    /// A function body: defined now, run later or never.
    Function,
    /// `{ … }`: runs here and now.
    Group,
}

impl Blocks {
    /// Read the keywords of one segment: its closers first, then the
    /// blocks it opens.
    pub(super) fn read(&mut self, seg: &Seg) {
        let words: Vec<&Tok> = seg
            .toks
            .iter()
            .filter(|t| t.op != Some(Op::Redirect))
            .collect();
        if words
            .first()
            .is_some_and(|w| !w.dynamic && matches!(w.text.as_str(), "fi" | "done" | "esac" | "}"))
        {
            self.stack.pop();
        }
        let function = words.first().is_some_and(|w| w.text == "function");
        let mut leading = true;
        for (k, w) in words.iter().enumerate() {
            if w.dynamic {
                leading = false;
                continue;
            }
            let after_paren =
                k > 0 && words[k - 1].op == Some(Op::Paren) && words[k - 1].text == ")";
            match w.text.as_str() {
                "{" if w.op.is_none() && (function || after_paren) => {
                    self.stack.push(Block::Function);
                }
                "{" if w.op.is_none() && leading => self.stack.push(Block::Group),
                "if" | "while" | "until" | "for" | "select" | "case" if leading => {
                    self.stack.push(Block::Flow);
                }
                "then" | "do" | "else" | "elif" | "!" | "(" if leading => {}
                _ => leading = false,
            }
        }
    }

    /// Whether the segment sits in a block that may not run it now.
    pub(super) fn inside(&self) -> bool {
        self.stack
            .iter()
            .any(|b| matches!(b, Block::Flow | Block::Function))
    }
}
