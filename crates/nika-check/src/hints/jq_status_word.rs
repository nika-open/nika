// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `jq-status-word` — a jq program compares a record's `.status` with a
//! word the record never holds.
//!
//! `nika:inspect` with `view: records` reports each task's status in the
//! closed vocabulary `success` · `failure` · `skipped` · `cancelled`, while
//! the storyboard and the error lines say `failed`. A report built on the
//! records with `select(.status == "failed")` matches nothing and drops
//! every failure without a word. `nika check` already refuses that typo in
//! a `when:` (`NIKA-DAG-007`, the `reach` lane) and reads no jq program
//! there; this hint reads the two places where a jq program is proven to
//! read the records.
//!
//! A hint on a correct program misleads, so the hint speaks only when three
//! things hold, and is silent on any doubt:
//!
//! - **the input is the records.** A `nika:jq` whose `input:` is exactly
//!   one `${{ … }}` naming the whole output of a `nika:inspect` task with
//!   the literal `view: records`, or a path under it, directly or through
//!   one `with:` binding of that task; and an `extract:` binding on the
//!   inspect task itself. Any other input (another task's output, a value
//!   built around the records, text with the reference inside) is not read:
//!   a `.status` there is the author's own data. An inspect task that
//!   declares `on_error:` is not read either: its output can be the
//!   recovered value.
//! - **the comparison is a `.status` path against one plain string.** One
//!   side of an `==` or `!=` is a path whose last step is `.status`
//!   (`.status`, `.tasks[0].status`, `$t.status`, with or without `?`), the
//!   other is one string with no escape and no interpolation, and neither
//!   side holds anything else: the comparison is bounded by the tokens jq
//!   binds more loosely than `==` (a pipe, a comma, `//`, `and`, `or`, the
//!   words of an `if`, a bracket, the end). The program is read through the
//!   shared reader (`jq_read`): a comment is no code, and a string is code
//!   only inside its `\( … )`.
//! - **the word is a known near miss.** A display word or a plain
//!   inflection ([`NEAR_MISSES`]), or a status word in another case.
//!
//! One thing more silences the whole program: a sign that it may hold a
//! `status` that is no record's ([`casts_doubt`]). It writes one (a
//! `status:` key, a string `"status"`, a `$status`, any assignment or
//! update), it rewrites values or entries or builds an object from names
//! (`map_values`, `walk`, `with_entries`, `from_entries`, `setpath`,
//! `fromstream`, `capture`), it reads a value from outside its input
//! (`input`, `inputs`, `env`, `$ENV`, `fromjson`, `import`, `include`), or
//! it reads an `.output` field (a record carries none today; a task's own
//! output would be the author's data). A program that holds a `${{ … }}`
//! template is not read at all: jq reads what the template made of it.
//!
//! Not judged, and silent: a status compared through a group
//! (`(.status) == "failed"`), a bound name (`.status as $s | $s ==
//! "failed"`), a piped `.`, a format string, `IN(…)`, `test(…)`, an index
//! by string (`.["status"]`); a word that is no known near miss; a key
//! spelled with an escape; a program in a child workflow; a status read as
//! `${{ tasks.<id>.status }}` and compared in jq.

use super::jq_read::{Reader, Token, is_read};
use super::{Hint, hint};
use crate::reach::STATUS_VOCAB;
use nika_schema::expression::{Expr, Literal, scan_templates};
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};

/// A word a record's status is mistaken for, and the status it stands for.
/// Lower case; a comparison is matched whatever its case.
const NEAR_MISSES: &[(&str, &str)] = &[
    ("succeeded", "success"),
    ("successful", "success"),
    ("ok", "success"),
    ("done", "success"),
    ("completed", "success"),
    ("failed", "failure"),
    ("fail", "failure"),
    ("error", "failure"),
    ("skip", "skipped"),
    ("canceled", "cancelled"),
    ("cancel", "cancelled"),
];

/// The length of the longest word of the vocabulary or of the near misses:
/// a longer string is neither, and is not compared with them.
const LONGEST_WORD: usize = 10;

/// The status a compared word stands for, when the word is a near miss: a
/// word of [`NEAR_MISSES`], or a status word written in another case. The
/// vocabulary's own words, and every other word, stand for nothing.
fn status_for(word: &str) -> Option<&'static str> {
    if word.len() > LONGEST_WORD {
        return None;
    }
    if let Some(status) = STATUS_VOCAB
        .iter()
        .find(|status| status.eq_ignore_ascii_case(word))
    {
        return (*status != word).then_some(*status);
    }
    NEAR_MISSES
        .iter()
        .find(|(miss, _)| miss.eq_ignore_ascii_case(word))
        .map(|(_, status)| *status)
}

/// One hint for each near miss a jq program over the records compares a
/// `.status` with: the `expression` of a `nika:jq` that reads the records,
/// and each `extract:` binding of the inspect task that produces them.
pub(super) fn push_jq_status_word_hints(hints: &mut Vec<Hint>, wf: &RawWorkflow, task: &RawTask) {
    let RawAction::Invoke(invoke) = &task.action else {
        return;
    };
    let id = task.id.value.as_str();
    if is_records_view(task) {
        for (name, program) in &task.extract {
            let place = format!("the `extract:` binding `{}` on `{id}`", name.value);
            push_for(hints, id, &place, &program.value);
        }
        return;
    }
    if invoke.tool().is_none_or(|tool| tool.value != "nika:jq") {
        return;
    }
    let Some(args) = invoke.args.as_ref().map(|args| &args.value) else {
        return;
    };
    let Some(program) = args.get("expression").and_then(|v| v.as_str()) else {
        return;
    };
    if args
        .get("input")
        .is_some_and(|input| reads_records(wf, task, input))
    {
        push_for(hints, id, &format!("`nika:jq` on `{id}`"), program);
    }
}

/// The hints of one program proven to read the records. A program that
/// holds a template is not the one jq reads, and what the template puts in
/// it may write a `status`: it is not read.
fn push_for(hints: &mut Vec<Hint>, id: &str, place: &str, program: &str) {
    if program.contains("${{") || !is_read(program) {
        return;
    }
    let vocabulary = STATUS_VOCAB.join(" · ");
    for (word, status) in miscompared(program, || {}) {
        hints.push(hint(
            "jq-status-word",
            id,
            format!(
                "{place} compares a record's `.status` with \"{word}\", which is not a status: \
                 `nika:inspect` (`view: records`) reports `{status}` (the vocabulary is \
                 {vocabulary}), so `==` never matches and `!=` always holds. Write \"{status}\""
            ),
        ));
    }
}

/// Whether a task's output is the records of the run: a `nika:inspect`
/// whose `view:` is the literal `records`, with no `on_error:` that could
/// put another value in its place.
fn is_records_view(task: &RawTask) -> bool {
    let RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    task.on_error.is_none()
        && invoke
            .tool()
            .is_some_and(|tool| tool.value == "nika:inspect")
        && invoke
            .args
            .as_ref()
            .and_then(|args| args.value.get("view"))
            .and_then(|view| view.as_str())
            == Some("records")
}

/// Whether an `input:` is the records and nothing else: one `${{ … }}`
/// that is the whole value and names the output of a records task, or a
/// path under it, directly or through one `with:` binding of `task`.
fn reads_records(wf: &RawWorkflow, task: &RawTask, input: &serde_json::Value) -> bool {
    let Some(named) = input.as_str().and_then(whole_island) else {
        return false;
    };
    let source = match with_name(&named) {
        Some(name) => {
            let bound = task
                .with
                .iter()
                .find(|(key, _)| key.value == name)
                .and_then(|(_, value)| value.value.as_str())
                .and_then(whole_island);
            match bound {
                Some(bound) => bound,
                None => return false,
            }
        }
        None => named,
    };
    output_owner(&source).is_some_and(|producer| {
        wf.tasks
            .iter()
            .any(|t| t.value.id.value == producer && is_records_view(&t.value))
    })
}

/// The expression of a text that is one `${{ … }}` and nothing around it.
fn whole_island(text: &str) -> Option<Expr> {
    let islands = scan_templates(text).ok()?;
    let [island] = islands.as_slice() else {
        return None;
    };
    (island.start == 0 && island.end == text.len()).then(|| island.expr.clone())
}

/// The name of `with.<name>` or `with['<name>']`.
fn with_name(expr: &Expr) -> Option<&str> {
    let (base, name) = member(expr)?;
    matches!(base, Expr::Ident(root) if root == "with").then_some(name)
}

/// The base and the name of `base.<name>` or `base['<name>']`.
fn member(expr: &Expr) -> Option<(&Expr, &str)> {
    match expr {
        Expr::Member { base, field } => Some((base.as_ref(), field.as_str())),
        Expr::Index { base, index } => match index.as_ref() {
            Expr::Lit(Literal::Str(name)) => Some((base.as_ref(), name.as_str())),
            _ => None,
        },
        _ => None,
    }
}

/// The task whose output an expression reads, when the expression is
/// `tasks.<id>.output` or a path under it. Every other reference owns none:
/// a status, an `extract:` binding, an input.
fn output_owner(expr: &Expr) -> Option<&str> {
    let mut at = expr;
    loop {
        if let Some((base, "output")) = member(at)
            && let Some((root, id)) = member(base)
            && matches!(root, Expr::Ident(name) if name == "tasks")
        {
            return Some(id);
        }
        at = match at {
            Expr::Member { base, .. } | Expr::Index { base, .. } => base.as_ref(),
            _ => return None,
        };
    }
}

/// What the operand being read is so far.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Term<'a> {
    /// Nothing of it is read yet.
    Empty,
    /// A path and nothing else, whose last step is not `.status`.
    Path,
    /// A path and nothing else, whose last step is `.status`.
    Status,
    /// One string and nothing else, with no escape and no interpolation.
    Word(&'a str),
    /// Anything else.
    Other,
}

/// One open construct, and the comparison being read in it.
struct Side<'a> {
    /// The operand being read.
    term: Term<'a>,
    /// The left operand of the `==` or `!=` whose right operand is `term`.
    left: Option<Term<'a>>,
    /// Whether the string being read opens the operand.
    opens: bool,
    /// What the operand outside is once the construct closes: still a path
    /// after an index (`.tasks[0]`), anything else after any other bracket.
    closed: Term<'a>,
}

impl<'a> Side<'a> {
    const fn new(closed: Term<'a>) -> Self {
        Self {
            term: Term::Empty,
            left: None,
            opens: false,
            closed,
        }
    }
}

/// The judge of one program.
struct Judge<'a> {
    /// The open constructs, the program first. It is never closed.
    sides: Vec<Side<'a>>,
    /// The near misses compared with a `.status` so far, as written, each
    /// once whatever its case, with the status each stands for.
    found: Vec<(&'a str, &'static str)>,
    /// Whether the token before was the word `status`: a `:` after it makes
    /// it the key of an object entry, the name of a definition or of a
    /// pattern.
    key: bool,
}

/// The near misses a program compares a `.status` with, as written, each
/// once and in the order read, with the status each stands for. None when
/// the program may hold a `status` that is no record's (the module doc lists
/// the signs): the reading stops there. `tick` is the reader's counter; the
/// judge does no work of its own that grows with the program.
pub(super) fn miscompared(program: &str, tick: impl FnMut()) -> Vec<(&str, &'static str)> {
    let mut read = Reader::new(program, tick);
    let mut judge = Judge {
        sides: vec![Side::new(Term::Other)],
        found: Vec::new(),
        key: false,
    };
    while let Some(token) = read.token() {
        let key = std::mem::take(&mut judge.key);
        if casts_doubt(token, key) {
            return Vec::new();
        }
        judge.token(token);
    }
    // The program ends: the comparison being read is complete.
    judge.settle();
    judge.found
}

/// Whether a token is a sign that the program may hold a `status` that is no
/// record's: every `.status` of the program is then in doubt. `key` says
/// that the token before was the word `status`.
fn casts_doubt(token: Token<'_>, key: bool) -> bool {
    match token {
        // A task's own output, were a record to carry one; a name or a
        // string that can become a `status` key; the process environment.
        Token::Field("output")
        | Token::Var("$status" | "$ENV")
        | Token::Unquote(Some("status")) => true,
        // `status:` is the key of an object entry or of a pattern, or the
        // name of a definition.
        Token::Colon => key,
        // A filter that rewrites values or entries or builds an object from
        // names, or that reads a value from outside the input.
        Token::Word(word) => matches!(
            word,
            "input"
                | "inputs"
                | "env"
                | "import"
                | "include"
                | "fromjson"
                | "fromstream"
                | "from_entries"
                | "with_entries"
                | "setpath"
                | "map_values"
                | "walk"
                | "capture"
        ),
        // An assignment or an update.
        Token::Symbol(symbol) => {
            matches!(
                symbol,
                "=" | "|=" | "+=" | "-=" | "*=" | "/=" | "%=" | "//="
            )
        }
        _ => false,
    }
}

impl<'a> Judge<'a> {
    /// One token of a program no token cast doubt on so far.
    fn token(&mut self, token: Token<'a>) {
        match token {
            Token::Field(name) => self.step(name == "status"),
            Token::Dot | Token::Recurse => self.start(Term::Path),
            Token::Var(name) => self.start(if name.len() > 1 {
                Term::Path
            } else {
                Term::Other
            }),
            Token::Word(word) => self.word(word),
            Token::Symbol(symbol) => self.symbol(symbol),
            Token::Colon | Token::Semi | Token::Comma => self.boundary(),
            Token::Quote => {
                if let Some(side) = self.sides.last_mut() {
                    side.opens = side.term == Term::Empty;
                    side.term = Term::Other;
                }
            }
            Token::Unquote(text) => {
                if let Some(side) = self.sides.last_mut()
                    && std::mem::take(&mut side.opens)
                    && let Some(text) = text
                {
                    side.term = Term::Word(text);
                }
            }
            Token::Interpolation => self.sides.push(Side::new(Term::Other)),
            Token::Open(bracket) => {
                let path = matches!(self.term(), Term::Path | Term::Status);
                self.sides.push(Side::new(if bracket == b'[' && path {
                    Term::Path
                } else {
                    Term::Other
                }));
            }
            Token::Close => self.close(),
            // The `?` of a path leaves the path what it is.
            Token::Other(b'?') => {}
            Token::Literal | Token::Other(_) => self.set(Term::Other),
        }
    }

    fn term(&self) -> Term<'a> {
        self.sides.last().map_or(Term::Other, |side| side.term)
    }

    fn set(&mut self, term: Term<'a>) {
        if let Some(side) = self.sides.last_mut() {
            side.term = term;
        }
    }

    /// A token that can only open an operand: after anything else, the
    /// operand is no path and no plain word.
    fn start(&mut self, term: Term<'a>) {
        let opens = self.term() == Term::Empty;
        self.set(if opens { term } else { Term::Other });
    }

    /// A `.name` step: it opens a path or goes on with one.
    fn step(&mut self, status: bool) {
        let path = matches!(self.term(), Term::Empty | Term::Path | Term::Status);
        self.set(match (path, status) {
            (true, true) => Term::Status,
            (true, false) => Term::Path,
            (false, _) => Term::Other,
        });
    }

    /// A word. `and`, `or` and the words of an `if` end a comparison; any
    /// other word is part of an operand that is no path.
    fn word(&mut self, word: &str) {
        if matches!(word, "and" | "or" | "if" | "then" | "elif" | "else" | "end") {
            self.boundary();
        } else {
            self.key = word == "status";
            self.set(Term::Other);
        }
    }

    /// An operator. `==` and `!=` set the operand read against the next
    /// one; `|` and `//` bind more loosely and end a comparison; any other
    /// operator makes its operand more than a path or a word.
    fn symbol(&mut self, symbol: &str) {
        match symbol {
            "==" | "!=" => {
                if let Some(side) = self.sides.last_mut() {
                    // A second one in a row compares a comparison.
                    side.left = Some(if side.left.is_none() {
                        side.term
                    } else {
                        Term::Other
                    });
                    side.term = Term::Empty;
                }
            }
            "|" | "//" => self.boundary(),
            _ => self.set(Term::Other),
        }
    }

    /// The comparison being read is complete: keep its word when one side
    /// is a `.status` path, the other a near miss not kept yet.
    fn settle(&mut self) {
        let Some((Some(Term::Status), Term::Word(word)) | (Some(Term::Word(word)), Term::Status)) =
            self.sides.last().map(|side| (side.left, side.term))
        else {
            return;
        };
        if let Some(status) = status_for(word)
            && !self
                .found
                .iter()
                .any(|(kept, _)| kept.eq_ignore_ascii_case(word))
        {
            self.found.push((word, status));
        }
    }

    /// A token that binds more loosely than a comparison: the one being
    /// read is complete, and a new operand starts.
    fn boundary(&mut self) {
        self.settle();
        if let Some(side) = self.sides.last_mut() {
            *side = Side::new(side.closed);
        }
    }

    /// A closing bracket: the comparison read inside is complete, and the
    /// operand outside goes on as a path after an index, as anything else
    /// after any other bracket. A bracket that closes nothing only ends the
    /// comparison being read.
    fn close(&mut self) {
        if self.sides.len() < 2 {
            self.boundary();
            return;
        }
        self.settle();
        if let Some(side) = self.sides.pop() {
            self.set(side.closed);
        }
    }
}

#[cfg(test)]
mod tests;
