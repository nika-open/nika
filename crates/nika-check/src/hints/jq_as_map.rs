// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `jq-as-map` — `. as $c` then a bare `map(` maps the CURRENT value.
//!
//! Split from `hints.rs` at the 1500-LOC ceiling so the field-pipe
//! admission (issue 1038 remainder) has somewhere to live.
//!
//! The program is read once, left to right, token by token as jaq's lexer
//! delimits them: a comment is no code, a string is no code except inside
//! its `\( … )`, and a word is a keyword only where jaq's parser reads one.

use super::{Hint, hint};
use nika_schema::raw::RawInvokeAction;

/// `. as $c` then a bare `map(` maps the CURRENT value (often a pair),
/// not `$c`. The jury-jq class: `($c | map(...))`.
pub(super) fn push_jq_as_map_hint(hints: &mut Vec<Hint>, id: &str, a: &RawInvokeAction) {
    let Some(tool) = a.tool() else {
        return;
    };
    if tool.value != "nika:jq" {
        return;
    }
    let Some(expr) = a
        .args
        .as_ref()
        .and_then(|args| args.value.get("expression"))
        .and_then(|v| v.as_str())
    else {
        return;
    };
    if !jq_maps_the_current_after_bind(expr) {
        return;
    }
    hints.push(hint(
        "jq-as-map",
        id,
        format!(
            "`nika:jq` on `{id}` binds `. as $name` then calls `map(` on the current \
             value — after a later construct the current value is often a pair, not \
             the bound array. Write `($name | map(...))`"
        ),
    ));
}

/// `. as $c | map(...)` maps the *current* value. `($c | map(...))` is
/// the one-way. A one-liner used to slip past the line-start detector.
/// Only a bare `map(` inside a dot binding's scope counts: a binding inside
/// a map body (`map(. as $r | ...)`) binds each element and its scope ends
/// at that body's `)`, so neither the map that encloses it nor a later map
/// that maps its output is in question (measured on 0.123.2).
fn jq_maps_the_current_after_bind(expr: &str) -> bool {
    is_read(expr) && bare_map_after_bind(expr, || {})
}

/// Whether the scan reads the program: one the bound the run applies
/// admits (`nika_cap::jq_program_bound`), so never more than its byte bound.
/// A program that bound refuses is a finding of its own, and no hint is
/// added to it. One refusal is read all the same: the `${{` of a template,
/// which is no jq (the bound stops there as at any byte jaq refuses) and
/// which the run replaces before jaq reads the program. The text around it
/// is what the author wrote, and its length was judged first. Its depth was
/// not, and costs the scan nothing: it keeps its open levels in a list and
/// never recurses.
fn is_read(expr: &str) -> bool {
    match nika_cap::jq_program_bound(expr) {
        Ok(()) => true,
        Err(nika_cap::JqBound::Malformed { offset, .. }) => expr
            .get(offset.saturating_sub(1)..)
            .is_some_and(|rest| rest.starts_with("${{")),
        Err(_) => false,
    }
}

/// Whether a bare `map(` follows a `. as $name` before that binding's scope
/// ends. `tick` is called once for each byte the scan reads and for each
/// level it closes: a test counts them and holds the scan to linear work.
///
/// A map is bare when no stage pipes a value into it between the binding
/// and the map: it maps the value the binding named. A map that a stage
/// pipes into maps what that stage built, and its author wrote that input
/// right before it: a bound name (`($rows | map(...))`, measured 2026-08-19), a field
/// (`.paths | map(...)`, issue 1038 remainder), a longer pipeline
/// (`.y | split("\n") | map(f)`, measured on 0.125.2). Four stages build
/// nothing and hand on the value they received, so their pipe pipes nothing
/// in: a binding (`E as $x |`, `E as [$a, $b] |`, `E as {a: $x} |`), a
/// `label $x |`, a `select(...) |` and a lone `. |`. Any other stage counts
/// as one that builds, a filter that returns its input included (`debug`,
/// `values`, `(.)`, a function of the program's own).
///
/// A pipeline starts where a construct opens (`(`, `[`, `{`, the `\(` of a
/// string, a `def` body, an `if`), after a `;`, after the `then`, `elif` or
/// `else` of an `if`, and at each entry of an object, whose commas separate
/// entries. Any other comma is the operator: both of its sides read what
/// was piped to them (`.rows | length, map(.n)` maps `.rows`).
///
/// A construct reads what its stage received, so each pipeline of a group,
/// of an object or of an `if` starts from what was piped to the stage the
/// construct stands in: in `.items | {total: (map(.price) | add)}` the map
/// maps `.items`, and it is no bare map. A `def` body is read as before,
/// from nothing piped: what its caller pipes is not written where it is
/// defined.
///
/// The binding is the `as $name` that follows a lone `.` (or `..`); `. as
/// [$a, $b]` binds no name to the whole value and is not one. Its scope ends
/// at the closer of the construct it sits in: a `)`, `]` or `}`, the `;`
/// that ends a `def` body or an argument, the `then`, `elif`, `else` or
/// `end` of an `if`, and the `,` that ends an object entry. A `def` or an
/// `if` opened inside the scope closes at its own `;` or `end`.
///
/// A word is no keyword where jaq reads a name: after a `.` or a `$` (a
/// field, a variable), as the key that opens an object entry (`{end: .e}`,
/// `{start, end}`), as the name after `def`, with a module path
/// (`m::end`), and, for the words of an `if`, wherever no `if` is the
/// innermost open construct. Not read apart: a call to a function the
/// program itself names `then`, `elif`, `else` or `end`, inside an `if`.
pub(super) fn bare_map_after_bind(expr: &str, tick: impl FnMut()) -> bool {
    let mut scan = Scan {
        text: expr,
        at: 0,
        levels: vec![Level::new(Opener::Top, Stage::Builds, Fed::Bare)],
        strings: Vec::new(),
        bound: 0,
        prev: Prev::Other,
        tick,
    };
    while scan.peek(0).is_some() {
        let found = if scan.strings.last() == Some(&scan.levels.len()) {
            scan.string_part();
            false
        } else {
            scan.token()
        };
        if found {
            return true;
        }
    }
    false
}

/// What opened a level of the program.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opener {
    /// The program itself: nothing closes it.
    Top,
    /// `(`, `[`, or the `\(` of a string, closed by a bracket.
    Group,
    /// `{`, closed by a bracket: its commas separate entries, and the word
    /// that opens an entry is its key.
    Object,
    /// `def`, closed by the `;` that ends its body.
    Def,
    /// `if`, closed by its `end`.
    If,
}

/// What the stage being read is so far: what its `|` will do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Nothing of it is read yet.
    Start,
    /// It hands on the value it received and builds none.
    Passes,
    /// `as` was read, after a lone `.` when `dot`: a pattern follows.
    As { dot: bool },
    /// `label` was read: a name follows.
    Label,
    /// `select` opened it: its argument follows.
    Select,
    /// It builds a value of its own.
    Builds,
}

/// The token before the one being read, where the next one depends on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
    Other,
    /// A lone `.` or `..`: an `as $name` after it is the binding.
    Dot,
    /// The word `map`, read as a call: a `(` after it opens its argument.
    Map,
}

/// What a stage reads: whether a value built by an earlier stage was piped
/// to it since the binding in scope.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fed {
    /// Nothing was piped in: a `map(` here maps what the binding named.
    Bare,
    /// A stage piped in a value it built.
    Piped,
}

/// One open construct, and the pipeline being read in it.
struct Level {
    opener: Opener,
    /// What the stage this construct stands in was fed: what each pipeline
    /// of the level starts from.
    received: Fed,
    /// What the stage being read is fed: `received`, until a stage of the
    /// pipeline pipes a value it built or a binding starts over.
    fed: Fed,
    stage: Stage,
    /// Whether a `. as $name` of this level is in scope.
    bound: bool,
    /// Whether the next token is a name and never a keyword: the key that
    /// opens an object entry, the name of a definition.
    name: bool,
    /// What the stage this level stands in is once the level closes.
    closed: Stage,
}

impl Level {
    fn new(opener: Opener, closed: Stage, received: Fed) -> Self {
        Self {
            opener,
            received,
            fed: received,
            stage: Stage::Start,
            bound: false,
            name: matches!(opener, Opener::Object | Opener::Def),
            closed,
        }
    }
}

struct Scan<'a, F> {
    text: &'a str,
    at: usize,
    /// The open constructs, the program first. It is never closed.
    levels: Vec<Level>,
    /// For each open string, how many levels were open where it began: the
    /// scan reads text while that many are open, and code inside its `\(`.
    strings: Vec<usize>,
    /// How many levels hold a binding in scope.
    bound: usize,
    prev: Prev,
    tick: F,
}

impl<F: FnMut()> Scan<'_, F> {
    /// The byte `ahead` of where the scan stands. Every read of the program
    /// goes through here, and counts.
    fn peek(&mut self, ahead: usize) -> Option<u8> {
        (self.tick)();
        self.text
            .as_bytes()
            .get(self.at.saturating_add(ahead))
            .copied()
    }

    /// Advance past the bytes `keep` admits.
    fn run(&mut self, keep: impl Fn(u8) -> bool) {
        while self.peek(0).is_some_and(&keep) {
            self.at += 1;
        }
    }

    fn set(&mut self, stage: Stage) {
        if let Some(level) = self.levels.last_mut() {
            level.stage = stage;
        }
    }

    fn stage(&self) -> Stage {
        self.levels.last().map_or(Stage::Builds, |l| l.stage)
    }

    fn opener(&self) -> Opener {
        self.levels.last().map_or(Opener::Top, |l| l.opener)
    }

    /// What the stage being read is fed.
    fn fed(&self) -> Fed {
        self.levels.last().map_or(Fed::Bare, |l| l.fed)
    }

    /// One token of code, or one byte of space. Whether it is the `(` of a
    /// bare `map(` under a binding in scope.
    fn token(&mut self) -> bool {
        let Some(first) = self.peek(0) else {
            return false;
        };
        let (text, start) = (self.text, self.at);
        self.at += 1;
        if first.is_ascii_whitespace() || first == 0x0B {
            return false;
        }
        // jaq trims every Unicode space, not only the ASCII ones.
        if first >= 0x80
            && let Some(space) = text.get(start..).and_then(|rest| rest.chars().next())
            && space.is_whitespace()
        {
            self.at = start.saturating_add(space.len_utf8());
            return false;
        }
        if first == b'#' {
            self.comment();
            return false;
        }
        let prev = std::mem::replace(&mut self.prev, Prev::Other);
        let named = self
            .levels
            .last_mut()
            .is_some_and(|level| std::mem::take(&mut level.name));
        let stage = self.stage();
        match first {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                self.word_tail();
                let word = text.get(start..self.at).unwrap_or_default();
                if named {
                    self.set(Stage::Builds);
                } else {
                    self.word(word, prev);
                }
            }
            b'$' => {
                self.run(is_word);
                let named_one = self.at > start.saturating_add(1);
                match stage {
                    Stage::As { dot } if named_one => {
                        if dot {
                            self.bind();
                        }
                        self.set(Stage::Passes);
                    }
                    Stage::Label if named_one => self.set(Stage::Passes),
                    _ => self.set(Stage::Builds),
                }
            }
            b'.' => self.dot(stage),
            b'|' | b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' => {
                self.run(|b| b"|=!<>+*/%".contains(&b));
                self.symbol(text.get(start..self.at).unwrap_or_default(), stage);
            }
            b':' => self.set(Stage::Start),
            b';' if self.opener() == Opener::Def => self.close_one(),
            b';' => self.restart(),
            b',' if self.opener() == Opener::Object => {
                self.restart();
                if let Some(level) = self.levels.last_mut() {
                    level.name = true;
                }
            }
            b'"' => {
                self.strings.push(self.levels.len());
                self.set(Stage::Builds);
            }
            b'(' | b'[' | b'{' => return self.open(first, prev, stage),
            b')' | b']' | b'}' => self.close(),
            b'0'..=b'9' | b'@' => {
                self.number_or_format();
                self.set(Stage::Builds);
            }
            // `,` as an operator, `?`, or a byte that is no jq: none of them
            // starts or ends anything read here.
            _ => self.set(Stage::Builds),
        }
        false
    }

    /// The rest of a word after its first byte, with one `::` module step,
    /// as jaq's lexer reads it: `m::end` is one word, and no keyword.
    fn word_tail(&mut self) {
        self.run(is_word);
        if self.peek(0) == Some(b':') && self.peek(1) == Some(b':') {
            self.at += 2;
            if matches!(self.peek(0), Some(b'@' | b'$')) {
                self.at += 1;
            }
            self.run(is_word);
        }
    }

    /// The rest of a number or of a format after its first byte. A number
    /// keeps the `.` of its fraction, which is no path.
    fn number_or_format(&mut self) {
        self.run(is_word);
        if self.peek(0) == Some(b'.') && self.peek(1).is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
            self.run(is_word);
        }
    }

    /// A word that is no name: the keyword it is, or a call.
    fn word(&mut self, word: &str, prev: Prev) {
        let (stage, fed) = (self.stage(), self.fed());
        let in_if = self.opener() == Opener::If;
        match word {
            "def" => self.levels.push(Level::new(Opener::Def, stage, Fed::Bare)),
            "if" => self.levels.push(Level::new(Opener::If, Stage::Builds, fed)),
            "then" | "elif" | "else" if in_if => self.restart(),
            "end" if in_if => self.close_one(),
            "as" => self.set(Stage::As {
                dot: prev == Prev::Dot,
            }),
            "label" => self.set(Stage::Label),
            "select" if stage == Stage::Start => self.set(Stage::Select),
            _ => {
                if word == "map" {
                    self.prev = Prev::Map;
                }
                self.set(Stage::Builds);
            }
        }
    }

    /// `..`, `.key` or a lone `.`, which opens a stage that hands on.
    fn dot(&mut self, stage: Stage) {
        match self.peek(0) {
            Some(b'.') => {
                self.at += 1;
                self.prev = Prev::Dot;
                self.set(Stage::Builds);
            }
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
                self.run(is_word);
                self.set(Stage::Builds);
            }
            _ => {
                self.prev = Prev::Dot;
                self.set(if stage == Stage::Start {
                    Stage::Passes
                } else {
                    Stage::Builds
                });
            }
        }
    }

    /// An operator. `|` ends a stage, which pipes what it built unless it
    /// hands on; `|=` pipes each value its left side names.
    fn symbol(&mut self, symbol: &str, stage: Stage) {
        let Some(level) = self.levels.last_mut() else {
            return;
        };
        match symbol {
            "|" => {
                if stage != Stage::Passes {
                    level.fed = Fed::Piped;
                }
                level.stage = Stage::Start;
            }
            "|=" => {
                level.fed = Fed::Piped;
                level.stage = Stage::Start;
            }
            _ => level.stage = Stage::Builds,
        }
    }

    /// `(`, `[` or `{`. Whether it opens the argument of a bare `map` under
    /// a binding in scope.
    fn open(&mut self, bracket: u8, prev: Prev, stage: Stage) -> bool {
        let fed = self.fed();
        if bracket == b'(' && prev == Prev::Map && fed == Fed::Bare && self.bound > 0 {
            return true;
        }
        // The pattern of a binding and the argument of a `select` belong to
        // a stage that hands on; any other group is a value the stage builds.
        let closed = match (bracket, stage) {
            (b'[' | b'{', Stage::As { .. }) | (b'(', Stage::Select) => Stage::Passes,
            _ => Stage::Builds,
        };
        let opener = if bracket == b'{' {
            Opener::Object
        } else {
            Opener::Group
        };
        self.levels.push(Level::new(opener, closed, fed));
        false
    }

    /// A closing bracket: it closes the group or object it ends, and with it
    /// every `def` and `if` left open inside.
    fn close(&mut self) {
        while self.levels.len() > 1 {
            let opener = self.opener();
            self.close_one();
            if matches!(opener, Opener::Group | Opener::Object) {
                return;
            }
        }
    }

    /// Close the innermost level: what it bound is out of scope, a string
    /// that began inside it is gone, and the stage it stood in goes on. A
    /// `def` is no part of a stage: it leaves the one it stood in as it was.
    fn close_one(&mut self) {
        if self.levels.len() < 2 {
            return;
        }
        let Some(level) = self.levels.pop() else {
            return;
        };
        (self.tick)();
        if level.bound {
            self.bound = self.bound.saturating_sub(1);
        }
        while self
            .strings
            .last()
            .is_some_and(|&home| home > self.levels.len())
        {
            self.strings.pop();
        }
        self.set(level.closed);
    }

    /// A new pipeline starts in the innermost level, from what the level's
    /// construct received, and what that level bound is out of scope.
    fn restart(&mut self) {
        let Some(level) = self.levels.last_mut() else {
            return;
        };
        if std::mem::take(&mut level.bound) {
            self.bound = self.bound.saturating_sub(1);
        }
        level.fed = level.received;
        level.stage = Stage::Start;
    }

    /// `. as $name`: the innermost level holds a binding from here, and the
    /// pipeline after it starts with the value the binding received.
    fn bind(&mut self) {
        let Some(level) = self.levels.last_mut() else {
            return;
        };
        if !std::mem::replace(&mut level.bound, true) {
            self.bound = self.bound.saturating_add(1);
        }
        level.fed = Fed::Bare;
    }

    /// A `#` comment: to the end of its line, and on past each line that
    /// ends with an odd number of backslashes (read before the line's one
    /// carriage return), where jaq continues the comment.
    fn comment(&mut self) {
        let (mut odd, mut cr) = (false, false);
        while let Some(byte) = self.peek(0) {
            self.at += 1;
            match byte {
                b'\n' if !odd => return,
                b'\\' => {
                    odd = cr || !odd;
                    cr = false;
                }
                b'\r' => {
                    odd &= !cr;
                    cr = true;
                }
                _ => (odd, cr) = (false, false),
            }
        }
    }

    /// One byte of an open string, an escape, its closing quote, or the
    /// `\(` that opens code inside it.
    fn string_part(&mut self) {
        match self.peek(0) {
            Some(b'"') => {
                self.at += 1;
                self.strings.pop();
            }
            Some(b'\\') => {
                if self.peek(1) == Some(b'(') {
                    let fed = self.fed();
                    self.levels
                        .push(Level::new(Opener::Group, Stage::Builds, fed));
                }
                self.at += 2;
            }
            _ => self.at += 1,
        }
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
