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
//! A hint on a correct program misleads, so the hint speaks only when four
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
//! - **the read is on a record.** `.` where `.status` is read is still a
//!   value of the records: no stage between the records and the read
//!   reshaped it ([`Flow`]). A stage reshapes when it builds an object,
//!   lists entries (`to_entries`), merges (`add`), indexes by a key
//!   (`INDEX`) or matches a regex (`match`); the replacement of a `sub` or
//!   `gsub` reads a capture and the body of a `catch` an error, not a
//!   record. After such a stage, and after any alternative of it (`a, b`,
//!   `a // b`, a branch of an `if`), a `.status` is not judged. The
//!   condition of an `if` counts as an alternative of its branches: when
//!   it holds such a stage, a `.status` read past a `|` inside either
//!   branch is not judged (one read in the branch before any `|` still
//!   is). A filter whose argument reshapes is taken to
//!   reshape (`map(to_entries)`, and `select(…)` too: the hint does not
//!   know which filters hand `.` on), and once a name is bound to a
//!   reshaped value, a stage that reads any name is. A stage beside the
//!   read (another value of the same object, another alternative) or after
//!   it changes nothing: `{failed: (.tasks | map(select(.status ==
//!   "failed")) | length), total: (.tasks | map(.duration_ms) | add)}` is
//!   still named.
//!
//! One thing more silences the whole program: a sign that it may hold a
//! `status` that is no record's ([`casts_doubt`]). It writes one (a
//! `status:` key, a string `"status"`, a `$status`, a key that is computed
//! or interpolated, any assignment or update), it rewrites values or
//! entries or builds an object from names (`map_values`, `walk`,
//! `with_entries`, `from_entries`, `setpath`, `fromstream`, `capture`), it
//! reads a value from outside its input (`input`, `inputs`, `env`, `$ENV`,
//! `fromjson`, `import`, `include`), it defines a filter (`def`, which can
//! hide any of these), it loops a filter over its own output (`until`,
//! `while`, `repeat`, `recurse`: a condition written before the update
//! reads what the update made), or it reads an `.output` field (a record
//! carries none today; a task's own output would be the author's data). A
//! program that holds a `${{ … }}` template is not read at all: jq reads
//! what the template made of it.
//!
//! Not judged, and silent: a status compared through a group
//! (`(.status) == "failed"`), a bound name (`.status as $s | $s ==
//! "failed"`), a piped `.`, a format string, `IN(…)`, `test(…)`, an index
//! by string (`.["status"]`); a word that is no known near miss; a key
//! spelled with an escape; a program in a child workflow; a status read as
//! `${{ tasks.<id>.status }}` and compared in jq; a record that an object
//! copied (`{id, status} | select(.status == "failed")`).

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

/// What `.` is where a `.status` is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dot {
    /// A value of the records, reached with no reshaping stage.
    Record,
    /// What a reshaping stage put out, a capture or an error: it may be no
    /// record's.
    Unknown,
}

/// What `.` is through the stages of one construct. A stage that reshapes
/// puts out a value that may be no record's: after the next `|`, `.` is
/// that value.
#[derive(Clone, Copy)]
struct Flow {
    /// What `.` was when the construct opened.
    entry: Dot,
    /// What `.` is for the stage being read.
    dot: Dot,
    /// The stage being read reshapes.
    reshapes: bool,
    /// An alternative of it, read before, reshapes (`a, b`, `a // b`, a
    /// branch of an `if`): the stage puts out either.
    alts: bool,
    /// Some stage of the construct reshaped: what the construct puts out
    /// may be no record's.
    dirtied: bool,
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
    /// What `.` is in the construct.
    flow: Flow,
    /// The construct builds an object.
    brace: bool,
    /// A key of that object is being read.
    key: bool,
}

impl<'a> Side<'a> {
    const fn new(closed: Term<'a>, dot: Dot, brace: bool) -> Self {
        Self {
            term: Term::Empty,
            left: None,
            opens: false,
            closed,
            flow: Flow {
                entry: dot,
                dot,
                reshapes: false,
                alts: false,
                dirtied: false,
            },
            brace,
            key: brace,
        }
    }
}

/// What the token before was, where the next one reads differently.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Prev {
    /// Nothing the next token depends on.
    #[default]
    Plain,
    /// The word `status`: a `:` after it makes it the key of an object
    /// entry or of a pattern, or the name of a definition.
    Status,
    /// `sub`, `gsub` or `catch`: the group after it is read on a capture
    /// or on an error, not on `.`.
    Foreign,
    /// `as`: the name after it is bound, not read.
    As,
}

/// The judge of one program.
struct Judge<'a> {
    /// The open constructs, the program first. It is never closed.
    sides: Vec<Side<'a>>,
    /// The near misses compared with a `.status` so far, as written, each
    /// once whatever its case, with the status each stands for.
    found: Vec<(&'a str, &'static str)>,
    /// What the token before was.
    prev: Prev,
    /// A name was bound to a value that may be no record's. Which one is
    /// not kept: no name is trusted after it.
    bound_reshaped: bool,
}

/// The near misses a program compares a `.status` with, as written, each
/// once and in the order read, with the status each stands for. None when
/// the program may hold a `status` that is no record's (the module doc lists
/// the signs): the reading stops there. `tick` is the reader's counter; the
/// judge does no work of its own that grows with the program.
pub(super) fn miscompared(program: &str, tick: impl FnMut()) -> Vec<(&str, &'static str)> {
    let mut read = Reader::new(program, tick);
    let mut judge = Judge {
        sides: vec![Side::new(Term::Other, Dot::Record, false)],
        found: Vec::new(),
        prev: Prev::Plain,
        bound_reshaped: false,
    };
    while let Some(token) = read.token() {
        let prev = std::mem::take(&mut judge.prev);
        if casts_doubt(token, prev == Prev::Status) || !judge.token(token, prev) {
            return Vec::new();
        }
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
        // names, one that reads a value from outside the input, a
        // definition, which can hide either, or a loop over a filter's own
        // output.
        Token::Word(word) => matches!(
            word,
            "input"
                | "inputs"
                | "env"
                | "import"
                | "include"
                | "def"
                | "fromjson"
                | "fromstream"
                | "from_entries"
                | "with_entries"
                | "setpath"
                | "map_values"
                | "walk"
                | "capture"
                | "until"
                | "while"
                | "repeat"
                | "recurse"
                | "recurse_down"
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

/// A token that ends the comparison being read, by what it does to `.`.
#[derive(Clone, Copy)]
enum End {
    /// `|`: what the stage put out is `.` from here.
    Pipe,
    /// `,`, `//`, `and`, `or`, a word of an `if`: another alternative of the
    /// same stage, on the same `.`.
    Alternative,
    /// `,` or `:` in an object: a key or a value, each on the object's `.`.
    Entry {
        /// A key is read next.
        key: bool,
    },
    /// `;`: another part of a filter's arguments. It can read what the part
    /// before put out (`any(stream; condition)`, the update of a `reduce`).
    Part,
}

impl<'a> Judge<'a> {
    /// One token of a program no token cast doubt on so far. False when it
    /// casts doubt itself: a key of an object that is computed or
    /// interpolated can be `status`.
    fn token(&mut self, token: Token<'a>, prev: Prev) -> bool {
        match token {
            Token::Field(name) => self.step(name == "status"),
            Token::Dot | Token::Recurse => self.start(Term::Path),
            Token::Var(name) => self.name(name, prev == Prev::As),
            Token::Word(word) => self.word(word),
            Token::Symbol(symbol) => self.symbol(symbol),
            Token::Comma | Token::Colon => {
                let brace = self.sides.last().is_some_and(|side| side.brace);
                self.end(match (brace, token) {
                    (true, Token::Comma) => End::Entry { key: true },
                    (true, _) => End::Entry { key: false },
                    (false, _) => End::Alternative,
                });
            }
            Token::Semi => self.end(End::Part),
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
            Token::Interpolation => return self.open(None, prev),
            Token::Open(bracket) => return self.open(Some(bracket), prev),
            Token::Close => self.close(),
            // The `?` of a path leaves the path what it is.
            Token::Other(b'?') => {}
            Token::Literal | Token::Other(_) => self.set(Term::Other),
        }
        true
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

    /// A `.name` step: it opens a path or goes on with one. A `.status`
    /// read where `.` may be no record's is a step like any other.
    fn step(&mut self, status: bool) {
        let Some(side) = self.sides.last_mut() else {
            return;
        };
        let path = matches!(side.term, Term::Empty | Term::Path | Term::Status);
        side.term = match (path, status && side.flow.dot == Dot::Record) {
            (true, true) => Term::Status,
            (true, false) => Term::Path,
            (false, _) => Term::Other,
        };
    }

    /// A `$name`. Bound here, it is no operand. Read, it opens a path,
    /// unless a name was bound to a reshaped value: it may be that one.
    fn name(&mut self, name: &str, bound: bool) {
        if bound {
            self.set(Term::Other);
        } else if self.bound_reshaped {
            self.reshape();
            self.set(Term::Other);
        } else {
            self.start(if name.len() > 1 {
                Term::Path
            } else {
                Term::Other
            });
        }
    }

    /// The stage being read puts out a value that may be no record's.
    fn reshape(&mut self) {
        if let Some(side) = self.sides.last_mut() {
            side.flow.reshapes = true;
            side.flow.dirtied = true;
        }
    }

    /// A word. `and`, `or` and the words of an `if` end a comparison; a
    /// filter that lists entries, merges, indexes by a key or matches
    /// reshapes; `as` binds what the stage read so far; any other word is
    /// part of an operand that is no path.
    fn word(&mut self, word: &str) {
        match word {
            "and" | "or" | "if" | "then" | "elif" | "else" | "end" => {
                return self.end(End::Alternative);
            }
            "to_entries" | "add" | "INDEX" | "match" => self.reshape(),
            "status" => self.prev = Prev::Status,
            "sub" | "gsub" | "catch" => self.prev = Prev::Foreign,
            "as" => {
                self.prev = Prev::As;
                if let Some(side) = self.sides.last_mut() {
                    // The name holds what the stage read; `.` after the
                    // binding is `.` before it.
                    self.bound_reshaped |= side.flow.reshapes || side.flow.dot == Dot::Unknown;
                    side.flow.reshapes = false;
                }
            }
            _ => {}
        }
        self.set(Term::Other);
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
            "|" => self.end(End::Pipe),
            "//" => self.end(End::Alternative),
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
    /// read is complete, a new operand starts, and `.` is what `end` makes
    /// of it.
    fn end(&mut self, end: End) {
        self.settle();
        let Some(side) = self.sides.last_mut() else {
            return;
        };
        (side.term, side.left, side.opens) = (Term::Empty, None, false);
        let flow = &mut side.flow;
        match end {
            End::Pipe => {
                if flow.reshapes || flow.alts {
                    flow.dot = Dot::Unknown;
                }
                (flow.reshapes, flow.alts) = (false, false);
            }
            End::Alternative => {
                flow.alts |= flow.reshapes;
                flow.reshapes = false;
            }
            End::Entry { key } => {
                side.key = key;
                (flow.dot, flow.reshapes, flow.alts) = (flow.entry, false, false);
            }
            End::Part => {
                let dot = if flow.dirtied {
                    Dot::Unknown
                } else {
                    flow.entry
                };
                (flow.dot, flow.reshapes, flow.alts) = (dot, false, false);
            }
        }
    }

    /// An opening bracket, or the `\(` of a string (`None`). `.` inside is
    /// `.` outside, but in the group after `sub`, `gsub` or `catch`, where
    /// it is a capture or an error. False for a group or an interpolation
    /// where a key of an object is read: the key is computed.
    fn open(&mut self, bracket: Option<u8>, prev: Prev) -> bool {
        let Some(outer) = self.sides.last() else {
            return true;
        };
        if outer.key {
            return false;
        }
        let path = matches!(outer.term, Term::Path | Term::Status);
        let closed = if bracket == Some(b'[') && path {
            Term::Path
        } else {
            Term::Other
        };
        let dot = if prev == Prev::Foreign && bracket == Some(b'(') {
            Dot::Unknown
        } else {
            outer.flow.dot
        };
        self.sides
            .push(Side::new(closed, dot, bracket == Some(b'{')));
        true
    }

    /// A closing bracket: the comparison read inside is complete, and the
    /// operand outside goes on as a path after an index, as anything else
    /// after any other bracket. An object built, or a stage that reshaped
    /// inside, makes the stage outside reshape. A bracket that closes
    /// nothing only ends the comparison being read.
    fn close(&mut self) {
        if self.sides.len() < 2 {
            self.end(End::Alternative);
            return;
        }
        self.settle();
        if let Some(side) = self.sides.pop() {
            self.set(side.closed);
            if side.brace || side.flow.dirtied {
                self.reshape();
            }
        }
    }
}

#[cfg(test)]
mod tests;
