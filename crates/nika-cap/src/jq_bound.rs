// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bound on a jq program, checked before any seam hands it to the jq lexer.
//!
//! jaq lexes, parses and compiles a program by recursion, with no limit of its own, and
//! evaluates the tree it builds the same way. A seam that compiles a program it did not write
//! bounds it first, with one linear scan that never recurses. The scan refuses a program longer
//! than [`MAX_JQ_PROGRAM_BYTES`]. It then reads the program token by token as jaq's lexer
//! (`load::lex`) does, and stops at the first byte that lexer refuses: past it, the lexer's
//! recovery reads the rest in a way the scan does not follow. Last, it estimates from above how
//! deep the tree jaq builds from the program goes.
//!
//! The estimate follows jaq-core's parser (`load::parse`) and compiler (`compile`). A bracket, a
//! string interpolation and an `if` … `end` open a nested construct and cost two levels; `def`
//! and `label` hold the rest of their term inside them and cost two (a run of `def`s read one
//! after another costs two once). Each of these costs one, because jaq nests it one level into
//! the tree it compiles and evaluates: a binary operator, a step of a path, an object entry, a
//! part of a string (a run of text, an escape, an interpolation), an `elif`, a prefix `-`, `try`,
//! `catch`, `reduce` and `foreach`, and a run of postfix `?`. A term's deepest operand stays
//! counted while its operators follow, since a left-associative chain puts its first operand at
//! the bottom of the tree. A term ends at a `;`, at the `then`, `elif` and `else` of an `if`, at
//! the `,` between two object entries, and at its closing bracket.
//!
//! What tests hold, with jaq-core 3.1.1 in a release build: for each construct and for mixes of
//! them, the deepest program the estimate admits compiles and evaluates on a 1 MiB stack (the
//! size of wasm32's) and on the 2 MiB stack of a runtime worker; a debug build needs about seven
//! times the stack. Over generated programs, the scan refuses as malformed exactly what jaq's
//! lexer refuses. Measured on 24 November 2026 and not held by a test: the 713 literal programs
//! of the examples, the pack and the specification all pass, the longest at 3,825 bytes and the
//! deepest estimate at 96. The scan does not bound evaluation that goes through a definition: how
//! deep a call goes depends on the definitions it reaches and on the data, not on how the
//! program is written.

/// The longest jq program a seam compiles, in bytes.
pub const MAX_JQ_PROGRAM_BYTES: usize = 64 * 1024;

/// The deepest jq program a seam compiles, in estimated levels.
pub const MAX_JQ_PROGRAM_DEPTH: usize = 256;

/// Why a jq program is refused before it is lexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JqBound {
    /// Longer than [`MAX_JQ_PROGRAM_BYTES`].
    TooLong {
        /// The program's length in bytes.
        bytes: usize,
    },
    /// Deeper than [`MAX_JQ_PROGRAM_DEPTH`].
    TooDeep {
        /// The estimate where the scan stopped: the first level past the bound.
        depth: usize,
    },
    /// A byte jaq's lexer refuses, where the scan stopped.
    Malformed {
        /// The byte offset of the refused byte in the program.
        offset: usize,
        /// What jaq's lexer expects there.
        expected: &'static str,
        /// The character found there; `None` at the end of the program.
        found: Option<char>,
    },
}

/// What to do with a program too long or too deep.
const REPAIR: &str =
    "move the literal list into `const:` or an input, or split the expression across tasks";

impl std::fmt::Display for JqBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong { bytes } => write!(
                f,
                "the program is {bytes} bytes, over the {MAX_JQ_PROGRAM_BYTES}-byte bound: \
                 {REPAIR}"
            ),
            Self::TooDeep { depth } => write!(
                f,
                "the program's nesting depth exceeds {MAX_JQ_PROGRAM_DEPTH} levels (measured \
                 ≥{depth}; a bracket, `if`, `def` or `label` counts two, and an operator, a path \
                 step, an object entry, a string part or an `elif` one): {REPAIR}"
            ),
            Self::Malformed {
                offset,
                expected,
                found,
            } => {
                write!(
                    f,
                    "the program cannot be read at byte {offset}: expected {expected}, found "
                )?;
                match found {
                    Some(c) => write!(f, "{c:?}"),
                    None => f.write_str("the end of the program"),
                }
            }
        }
    }
}

/// Bound a jq program before it is lexed: refuse it when it is too long, when jaq's lexer would
/// refuse it, or when it nests too deep.
///
/// # Errors
///
/// [`JqBound::TooLong`] past [`MAX_JQ_PROGRAM_BYTES`]; else, whichever comes first reading left
/// to right, [`JqBound::Malformed`] at a byte jaq's lexer refuses or [`JqBound::TooDeep`] past
/// [`MAX_JQ_PROGRAM_DEPTH`].
pub fn jq_program_bound(program: &str) -> Result<(), JqBound> {
    if program.len() > MAX_JQ_PROGRAM_BYTES {
        return Err(JqBound::TooLong {
            bytes: program.len(),
        });
    }
    read(program, MAX_JQ_PROGRAM_DEPTH)
}

/// Read `program` left to right: the first byte jaq's lexer refuses or the first estimated depth
/// past `cap`, whichever comes first.
fn read(program: &str, cap: usize) -> Result<(), JqBound> {
    let mut scan = Scan::new(program);
    loop {
        let depth = if scan.in_string() {
            scan.string_part()?
        } else {
            scan.space();
            if scan.at >= scan.bytes.len() {
                return scan.end();
            }
            scan.token()?
        };
        if depth > cap {
            return Err(JqBound::TooDeep { depth });
        }
    }
}

/// The cost of a construct that nests a whole term.
const HEAVY: usize = 2;

/// The bytes that continue a symbol jaq's lexer started (its `tl_op`).
const SYMBOL_TAIL: &[u8] = b"|=!<>+*/%";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Top,
    Paren,
    Bracket,
    Brace,
    If,
    Interpolation,
}

impl Kind {
    /// The byte that closes it, for the constructs jaq's lexer delimits.
    const fn closer(self) -> Option<u8> {
        match self {
            Self::Paren | Self::Interpolation => Some(b')'),
            Self::Bracket => Some(b']'),
            Self::Brace => Some(b'}'),
            Self::Top | Self::If => None,
        }
    }

    /// What jaq's lexer expects where a token cannot start inside it.
    const fn expected(self) -> &'static str {
        match self {
            Self::Paren | Self::Interpolation => "a closing parenthesis",
            Self::Bracket => "a closing bracket",
            Self::Brace => "a closing brace",
            Self::Top | Self::If => "a token",
        }
    }
}

/// One open construct and the term being read inside it.
#[derive(Debug, Clone, Copy)]
struct Frame {
    kind: Kind,
    /// The depth of the operand it belongs to.
    opened_at: usize,
    /// The depth its content starts at; each object entry and `elif` adds one.
    base: usize,
    /// Levels held until the term ends (a `def` or `label`, and what wrapped it).
    held: usize,
    /// Binary operators of the term so far.
    chain: usize,
    /// The operand being read: its prefixes, path steps and the brackets closed inside it.
    atom: usize,
    /// The deepest operand of the term already read.
    peak: usize,
    /// `reduce` / `foreach` whose `as` is still to come.
    folds: usize,
    /// `def` bodies not yet closed by their `;`.
    bodies: usize,
    /// The deepest depth reached inside it.
    deepest: usize,
}

impl Frame {
    const fn new(kind: Kind, opened_at: usize, base: usize) -> Self {
        Self {
            kind,
            opened_at,
            base,
            held: 0,
            chain: 0,
            atom: 0,
            peak: 0,
            folds: 0,
            bodies: 0,
            deepest: base,
        }
    }

    /// The depth the term reaches with every operand read so far.
    fn depth(&self) -> usize {
        self.base + self.held + self.chain + self.peak.max(self.atom)
    }

    /// The depth a construct opened inside the current operand starts from.
    const fn operand_depth(&self) -> usize {
        self.base + self.held + self.chain + self.atom
    }

    /// The current operand ends: a sibling follows.
    fn end_operand(&mut self) {
        self.peak = self.peak.max(self.atom);
        self.atom = 0;
    }

    /// A new term starts, `step` levels deeper: after `then` or `else` (0), after `elif` or the
    /// `,` between object entries (1).
    const fn next_term(&mut self, step: usize) {
        let deepest = self.deepest;
        *self = Self::new(self.kind, self.opened_at, self.base + step);
        self.deepest = deepest;
    }
}

/// One open string.
#[derive(Debug, Clone, Copy)]
struct Text {
    /// The frame count when it began: its interpolations are the frames above.
    frames: usize,
    /// The depth of the operand it belongs to.
    opened_at: usize,
    /// Its parts so far: jaq adds them up right to left, one level each.
    parts: usize,
    /// The deepest of its interpolations, above `opened_at`.
    peak: usize,
}

impl Text {
    fn depth(&self) -> usize {
        self.opened_at + self.parts.max(self.peak)
    }
}

struct Scan<'a> {
    program: &'a str,
    bytes: &'a [u8],
    at: usize,
    frames: Vec<Frame>,
    strings: Vec<Text>,
    /// The last token ends an operand, so a `-` here is binary.
    after_operand: bool,
    /// The last token is the `;` closing a `def` body: a `def` here continues the same run.
    after_def_body: bool,
    /// The last token is a `?`: jaq folds a run of them into one.
    after_question: bool,
}

impl<'a> Scan<'a> {
    fn new(program: &'a str) -> Self {
        Self {
            program,
            bytes: program.as_bytes(),
            at: 0,
            frames: vec![Frame::new(Kind::Top, 0, 0)],
            strings: Vec::new(),
            after_operand: false,
            after_def_body: false,
            after_question: false,
        }
    }

    fn top(&mut self) -> &mut Frame {
        let at = self.frames.len() - 1;
        &mut self.frames[at]
    }

    fn in_string(&self) -> bool {
        self.strings
            .last()
            .is_some_and(|text| text.frames == self.frames.len())
    }

    fn byte(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.at + ahead).copied()
    }

    fn malformed(&self, expected: &'static str) -> JqBound {
        JqBound::Malformed {
            offset: self.at,
            expected,
            found: self
                .program
                .get(self.at..)
                .and_then(|rest| rest.chars().next()),
        }
    }

    /// The innermost construct jaq's lexer delimits.
    fn innermost(&self) -> Kind {
        self.frames
            .iter()
            .rev()
            .map(|frame| frame.kind)
            .find(|kind| *kind != Kind::If)
            .unwrap_or(Kind::Top)
    }

    /// Record the depth the innermost frame reaches now.
    fn reach(&mut self) -> usize {
        let frame = self.top();
        let depth = frame.depth();
        frame.deepest = frame.deepest.max(depth);
        depth
    }

    /// Whitespace (as Rust's `str::trim_start` reads it, which jaq uses) and comments.
    fn space(&mut self) {
        while let Some(c) = self.program.get(self.at..).and_then(|r| r.chars().next()) {
            if c == '#' {
                self.at += comment_len(&self.bytes[self.at..]);
            } else if c.is_whitespace() {
                self.at += c.len_utf8();
            } else {
                return;
            }
        }
    }

    /// At the end of the program, every construct jaq's lexer delimits must be closed.
    fn end(&self) -> Result<(), JqBound> {
        match self.innermost() {
            Kind::Top => Ok(()),
            open => Err(self.malformed(open.expected())),
        }
    }

    /// One token of code: the depth it reaches.
    fn token(&mut self) -> Result<usize, JqBound> {
        let after_def_body = std::mem::take(&mut self.after_def_body);
        let after_question = std::mem::take(&mut self.after_question);
        let start = self.at;
        let Some(first) = self.byte(0) else {
            return Ok(self.reach());
        };
        Ok(match first {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                self.at += 1;
                self.module_then_ident()?;
                self.word(start, after_def_body)
            }
            b'$' | b'@' => {
                self.at += 1;
                self.ident1()?;
                self.operand()
            }
            b'0'..=b'9' => {
                self.number()?;
                self.operand()
            }
            b'.' => self.dot(),
            b'|' | b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' => {
                self.at += 1;
                while self.byte(0).is_some_and(|b| SYMBOL_TAIL.contains(&b)) {
                    self.at += 1;
                }
                if &self.bytes[start..self.at] == b"-" && !self.after_operand {
                    self.prefix()
                } else {
                    self.binary()
                }
            }
            b':' | b';' | b',' | b'?' => {
                self.at += 1;
                self.punctuation(first, after_question)
            }
            b'"' => {
                self.at += 1;
                let opened_at = self.top().operand_depth();
                self.strings.push(Text {
                    frames: self.frames.len(),
                    opened_at,
                    parts: 0,
                    peak: 0,
                });
                opened_at
            }
            b'(' => self.open(Kind::Paren),
            b'[' => self.open(Kind::Bracket),
            b'{' => self.open(Kind::Brace),
            b')' | b']' | b'}' => self.close(first)?,
            _ => return Err(self.malformed(self.innermost().expected())),
        })
    }

    /// `:`, `;`, `,` and `?`, one byte each.
    fn punctuation(&mut self, which: u8, after_question: bool) -> usize {
        match which {
            // A key and its value, a slice's two ends: siblings.
            b':' => {
                self.after_operand = false;
                self.top().end_operand();
            }
            b';' => {
                let frame = self.top();
                (frame.chain, frame.atom, frame.peak, frame.folds) = (0, 0, 0, 0);
                if frame.bodies > 0 {
                    frame.bodies -= 1;
                    self.after_def_body = true;
                }
                self.after_operand = false;
            }
            // Between object entries only while nothing holds the term: the body of a `label`
            // or `def` reads on through commas.
            b',' if self.top().kind == Kind::Brace && self.top().held == 0 => {
                self.top().next_term(1);
                self.after_operand = false;
            }
            b',' => return self.binary(),
            _ => {
                self.after_question = true;
                if !after_question {
                    self.top().atom += 1;
                }
            }
        }
        self.reach()
    }

    /// Open a bracket inside the current operand.
    fn open(&mut self, kind: Kind) -> usize {
        self.at += 1;
        let opened_at = self.top().operand_depth();
        self.push(kind, opened_at)
    }

    fn push(&mut self, kind: Kind, opened_at: usize) -> usize {
        self.frames
            .push(Frame::new(kind, opened_at, opened_at + HEAVY));
        self.after_operand = false;
        self.reach()
    }

    /// Pop the innermost frame: what it reached joins the operand or the string it belongs to.
    fn pop(&mut self) {
        if self.frames.len() <= 1 {
            return;
        }
        let Some(frame) = self.frames.pop() else {
            return;
        };
        if frame.kind == Kind::Interpolation {
            if let Some(text) = self.strings.last_mut() {
                text.peak = text.peak.max(frame.deepest.saturating_sub(text.opened_at));
                text.parts += 1;
            }
        } else {
            self.top().atom += frame.deepest.saturating_sub(frame.opened_at);
        }
    }

    /// A closing bracket: it closes the `if`s left open inside it, then must match the innermost
    /// bracket, as jaq's lexer requires.
    fn close(&mut self, closer: u8) -> Result<usize, JqBound> {
        while self.top().kind == Kind::If {
            self.pop();
        }
        let kind = self.top().kind;
        if kind.closer() != Some(closer) {
            return Err(self.malformed(kind.expected()));
        }
        self.at += 1;
        self.pop();
        if kind == Kind::Interpolation {
            return Ok(self.strings.last().map_or(0, Text::depth));
        }
        self.after_operand = true;
        Ok(self.reach())
    }

    /// One part of an open string, or its closing quote.
    fn string_part(&mut self) -> Result<usize, JqBound> {
        let rest = &self.bytes[self.at..];
        match rest {
            [] => Err(self.malformed("a closing quote")),
            [b'"', ..] => {
                self.at += 1;
                let depth = self.strings.pop().map_or(0, |t| t.parts.max(t.peak));
                self.top().atom += depth;
                self.after_operand = true;
                Ok(self.reach())
            }
            [b'\\', b'(', ..] => {
                self.at += 2;
                let opened_at = self
                    .strings
                    .last()
                    .map_or(0, |text| text.opened_at + text.parts);
                Ok(self.push(Kind::Interpolation, opened_at))
            }
            [
                b'\\',
                b'\\' | b'/' | b'"' | b'b' | b'f' | b'n' | b'r' | b't',
                ..,
            ] => {
                self.at += 2;
                Ok(self.string_part_read())
            }
            [b'\\', b'u', ..] => {
                self.at += 2;
                self.unicode()?;
                Ok(self.string_part_read())
            }
            [b'\\', ..] => {
                self.at += 1;
                Err(self.malformed("a string escape"))
            }
            _ => {
                let run = rest
                    .iter()
                    .position(|b| matches!(b, b'\\' | b'"'))
                    .unwrap_or(rest.len());
                self.at += run;
                Ok(self.string_part_read())
            }
        }
    }

    fn string_part_read(&mut self) -> usize {
        self.strings.last_mut().map_or(0, |text| {
            text.parts += 1;
            text.depth()
        })
    }

    /// The four hexadecimal digits of a `\u` escape, naming a Unicode scalar value.
    fn unicode(&mut self) -> Result<(), JqBound> {
        let digits = self.at;
        let mut value = 0_u32;
        for _ in 0..4 {
            let Some(digit) = self.byte(0).and_then(|b| char::from(b).to_digit(16)) else {
                return Err(self.malformed("four hexadecimal digits"));
            };
            value = value * 16 + digit;
            self.at += 1;
        }
        if char::from_u32(value).is_none() {
            self.at = digits;
            return Err(self.malformed("the code of a Unicode scalar value"));
        }
        Ok(())
    }

    /// `[a-zA-Z0-9_]*`.
    fn ident0(&mut self) {
        while self
            .byte(0)
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            self.at += 1;
        }
    }

    /// `[a-zA-Z_][a-zA-Z0-9_]*`.
    fn ident1(&mut self) -> Result<(), JqBound> {
        if !self
            .byte(0)
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        {
            return Err(self.malformed("an identifier"));
        }
        self.at += 1;
        self.ident0();
        Ok(())
    }

    /// The rest of a word after its first byte, with one `::` module step.
    fn module_then_ident(&mut self) -> Result<(), JqBound> {
        self.ident0();
        if self.bytes[self.at..].starts_with(b"::") {
            self.at += 2;
            if matches!(self.byte(0), Some(b'@' | b'$')) {
                self.at += 1;
            }
            self.ident1()?;
        }
        Ok(())
    }

    /// A number: digits, an optional fraction and an optional exponent, each with a digit.
    fn number(&mut self) -> Result<(), JqBound> {
        while self.byte(0).is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        if self.byte(0) == Some(b'.') {
            self.at += 1;
            self.digits1()?;
        }
        if matches!(self.byte(0), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.byte(0), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits1()?;
        }
        Ok(())
    }

    fn digits1(&mut self) -> Result<(), JqBound> {
        if !self.byte(0).is_some_and(|b| b.is_ascii_digit()) {
            return Err(self.malformed("a digit"));
        }
        while self.byte(0).is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        Ok(())
    }

    /// `..`, `.key` or `.`: a step of a path, except the recursion `..`.
    fn dot(&mut self) -> usize {
        self.at += 1;
        match self.byte(0) {
            Some(b'.') => self.at += 1,
            Some(b) => {
                if b.is_ascii_alphabetic() || b == b'_' {
                    self.at += 1;
                    self.ident0();
                }
                self.top().atom += 1;
            }
            None => self.top().atom += 1,
        }
        self.operand()
    }

    /// An identifier or a keyword; a keyword written directly before `:` is an object key.
    fn word(&mut self, start: usize, after_def_body: bool) -> usize {
        let key = self.byte(0) == Some(b':') && self.byte(1) != Some(b':');
        let in_if = self.top().kind == Kind::If;
        match &self.bytes[start..self.at] {
            _ if key => self.operand(),
            b"if" => self.push_if(),
            b"end" if in_if => {
                self.pop();
                self.after_operand = true;
                self.reach()
            }
            b"then" | b"else" if in_if => self.next_branch(0),
            b"elif" if in_if => self.next_branch(1),
            b"reduce" | b"foreach" => {
                self.top().folds += 1;
                self.prefix()
            }
            b"try" | b"catch" => self.prefix(),
            b"def" => self.def(after_def_body),
            b"label" => self.hold(),
            // The `as` of a `reduce` / `foreach`: its pattern and arguments are still inside it.
            b"as" if self.top().folds > 0 => {
                self.top().folds -= 1;
                self.after_operand = false;
                self.reach()
            }
            b"and" | b"or" | b"as" => self.binary(),
            _ => self.operand(),
        }
    }

    fn push_if(&mut self) -> usize {
        let opened_at = self.top().operand_depth();
        self.push(Kind::If, opened_at)
    }

    /// The next part of an `if`: jaq nests each `elif` one level inside the one before.
    fn next_branch(&mut self, step: usize) -> usize {
        self.top().next_term(step);
        self.after_operand = false;
        self.reach()
    }

    /// A `def`: its body, then the rest of its term, parse inside it. A `def` right after the
    /// `;` of another one is read in the same loop and nests no further.
    fn def(&mut self, after_def_body: bool) -> usize {
        self.top().bodies += 1;
        if after_def_body {
            self.after_operand = false;
            return self.reach();
        }
        self.hold()
    }

    /// The rest of the term parses inside this construct: what wraps it stays until it ends.
    fn hold(&mut self) -> usize {
        self.after_operand = false;
        let frame = self.top();
        frame.held += frame.chain + frame.atom + HEAVY;
        (frame.chain, frame.atom, frame.peak) = (0, 0, 0);
        self.reach()
    }

    fn operand(&mut self) -> usize {
        self.after_operand = true;
        self.reach()
    }

    fn prefix(&mut self) -> usize {
        self.after_operand = false;
        self.top().atom += 1;
        self.reach()
    }

    fn binary(&mut self) -> usize {
        self.after_operand = false;
        let frame = self.top();
        frame.end_operand();
        frame.chain += 1;
        self.reach()
    }
}

/// A `#` comment: to the end of the line, and on past each line that ends with an odd number of
/// backslashes, where jaq continues the comment.
fn comment_len(rest: &[u8]) -> usize {
    let mut at = 0;
    loop {
        let Some(newline) = rest[at..].iter().position(|&b| b == b'\n') else {
            return rest.len();
        };
        let line = &rest[at..at + newline];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        at += newline + 1;
        if line.iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0 {
            return at;
        }
    }
}

#[cfg(test)]
mod tests;
