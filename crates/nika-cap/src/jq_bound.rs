// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bound on a jq program, checked before any seam hands it to the jq lexer.
//!
//! jaq lexes, parses and compiles a program by recursion, with no limit of its own, and
//! evaluates the tree it builds the same way. A seam that compiles a program it did not write
//! bounds it first, with one linear scan that never recurses. The scan refuses a program longer
//! than [`MAX_JQ_PROGRAM_BYTES`]. It then reads the program token by token as jaq's lexer
//! (`load::lex`) does, and stops at the first byte that lexer refuses: past it, the lexer's
//! recovery reads the rest in a way the scan does not follow. Last, it estimates how deep the
//! tree jaq builds from the program goes, and refuses an estimate past
//! [`MAX_JQ_PROGRAM_DEPTH`].
//!
//! **The estimate may over-count. It may never under-count.**
//!
//! The scan reads the program as blocks: the whole program, each group in it, `( … )`, `[ … ]`,
//! `{ … }` and the `\( … )` of a string interpolation, and the body of each definition, from the
//! `:` that ends its head (`def NAME:` or `def NAME(PARAMS):`) to the `;` that ends the body (a
//! closing bracket, or the end of the program, also ends a body left open). Nothing else opens a
//! block. Every token adds its weight to one running count, the count of the block it stands in,
//! and nothing lowers or restarts that count: no keyword, no `end`, no `,`, `;` or `:`. A block's
//! depth is its own count, plus the depth of its deepest child block, plus [`OPEN`]. The weights:
//!
//! - one for each symbol: an operator (a prefix `-` included), `.`, `..`, `.key`, `,`, `;` and
//!   `?`, and one for the token of each child block (a body's token stands at its `:`);
//! - one for each keyword, wherever it stands (an object key, a field, the name of a function):
//!   `def`, `if`, `then`, `elif`, `else`, `end`, `try`, `catch`, `label`, `break`, `reduce`,
//!   `foreach`, `as`, `and`, `or`, `import`, `include` and `module`;
//! - one for each part of a string after its first (a run of text, an escape, an interpolation);
//! - nothing for a number, a variable, a format, any other word, a `:`, a closing bracket or the
//!   `;` that ends a body, which closes it as a bracket does.
//!
//! Why that holds: jaq's parser (`load::parse`) and compiler (`compile`) nest one level for an
//! operator, a prefix, a keyword construct, a path step, a call's arguments and an array, each of
//! which the block counts at a token of its own. jaq compiles a list (the entries of an object,
//! the parts of a string, the `elif`s of an `if`, the arguments of a call, the steps of a path, the
//! elements of a pattern) into a chain one level deeper per element, and each element after the
//! first stands behind a `,`, a `;`, a part, a step or a keyword the block counts. jaq reads a run
//! of definitions in a loop and holds each body as a subtree of its own, beside the term the run
//! scopes over: a body counts once, as deep as it is, as a group does, and a definition nests two
//! levels, paid by its `def` and by its body's token. Along one branch of a block, what no token
//! pays for is at most [`OPEN`] levels: the deepest such run is an object entry written as its
//! key alone (`{a}` compiles to the entry, the path `.a`, its step and the key). A test parses
//! generated programs with jaq-core, measures the height of each parsed term, and holds that the
//! estimate is never below it.
//!
//! What tests hold, with jaq-core 3.1.1 in a release build: for each construct and for mixes of
//! them, the deepest program the estimate admits compiles and evaluates on a 1 MiB stack (the
//! size of wasm32's) and on the 2 MiB stack of a runtime worker; a debug build needs about seven
//! times the stack. Over generated programs, the scan refuses as malformed exactly what jaq's
//! lexer refuses.
//!
//! Measured on 26 November 2026 and not held by a test: the 341 literal programs of the examples,
//! the pack, the specification and the docs all pass, the deepest estimate at 83 and nine in ten at
//! 42 or less, as do the 364 of the engine's own test workflows (the deepest at 152). The exact
//! decimal laws the compiler writes in front of a rule estimate at 115, or 175 with arithmetic,
//! which a test holds leaves room for a rule of forty stages. The bound refuses programs jaq would
//! run, measured at the bound: an array literal of more than 248 numbers or strings, or of more
//! than 122 objects; an object literal of more than 248 entries with literal values, or of more
//! than 82 whose values are two-step paths; a pipe of more than 126 stages; a path of more than 252
//! steps; a string with more than 126 escapes between runs of text; an `if` with more than 82
//! `elif`s whose conditions are paths; a run of more than 124 `def`s; a call with more than 248
//! arguments. The refusal says to group a long section in parentheses, which counts once as deep as
//! its deepest group, or to split the step. Of the shapes the test ran on 25 November, the deepest
//! program the bound admits needs 369 KiB of stack to compile and run in a release build (a chain
//! of 252 operators). The scan does not bound evaluation that goes through a definition: how deep a
//! call goes depends on the definitions it reaches and on the data, not on how the program is
//! written, so a program within the bound that calls a definition can need more stack than that,
//! and nothing here limits it.

/// The longest jq program a seam compiles, in bytes.
pub const MAX_JQ_PROGRAM_BYTES: usize = 64 * 1024;

/// The deepest jq program a seam compiles, in estimated levels.
pub const MAX_JQ_PROGRAM_DEPTH: usize = 256;

/// The levels a block can add along one branch that no token of it pays for: an object entry
/// written as its key alone compiles to the entry, the path `.key`, its step and the key.
const OPEN: usize = 4;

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

/// What to do with a program too long.
const LONG_REPAIR: &str =
    "move the literal list into `const:` or an input, or split the expression across tasks";

/// What to do with a program too deep.
const DEEP_REPAIR: &str = "group a long section in parentheses, as `(.a | .b) | (.c | .d)` or \
                           `[(1, 2), (3, 4)]`, since a group counts once, as deep as it is; or \
                           move the literal list into `const:` or an input, or split the step \
                           across tasks";

impl std::fmt::Display for JqBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong { bytes } => write!(
                f,
                "the program is {bytes} bytes, over the {MAX_JQ_PROGRAM_BYTES}-byte bound: \
                 {LONG_REPAIR}"
            ),
            Self::TooDeep { depth } => write!(
                f,
                "the program's nesting depth exceeds {MAX_JQ_PROGRAM_DEPTH} levels (estimated \
                 ≥{depth}: each operator, keyword, path step, `,`, `;` and string part after the \
                 first counts one, and of the groups inside a group only the deepest): \
                 {DEEP_REPAIR}"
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
    estimate(program, MAX_JQ_PROGRAM_DEPTH)?;
    Ok(())
}

/// Read `program` left to right: its estimated depth, or the first byte jaq's lexer refuses or
/// the first estimate past `cap`, whichever comes first. The estimate only grows as the scan
/// reads on, so it is checked after each token.
fn estimate(program: &str, cap: usize) -> Result<usize, JqBound> {
    let mut scan = Scan::new(program);
    loop {
        if scan.in_string() {
            scan.string_part()?;
        } else {
            scan.space();
            if scan.at >= scan.bytes.len() {
                scan.end()?;
                return Ok(scan.depth());
            }
            scan.token()?;
        }
        let depth = scan.depth();
        if depth > cap {
            return Err(JqBound::TooDeep { depth });
        }
    }
}

/// The bytes that continue a symbol jaq's lexer started (its `tl_op`).
const SYMBOL_TAIL: &[u8] = b"|=!<>+*/%";

/// The words that weigh one wherever they stand.
const KEYWORDS: &[&str] = &[
    "def", "if", "then", "elif", "else", "end", "try", "catch", "label", "break", "reduce",
    "foreach", "as", "and", "or", "import", "include", "module",
];

/// A block: what jaq's lexer delimits, or the body of a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Top,
    Paren,
    Bracket,
    Brace,
    Interpolation,
    /// The body of a `def`, from the `:` of its head to the `;` that ends it. jaq's lexer
    /// delimits nothing here: a closing bracket, or the end of the program, also closes it.
    Body,
}

impl Kind {
    /// The byte that closes it, for a block jaq's lexer delimits.
    const fn closer(self) -> Option<u8> {
        match self {
            Self::Paren | Self::Interpolation => Some(b')'),
            Self::Bracket => Some(b']'),
            Self::Brace => Some(b'}'),
            Self::Top | Self::Body => None,
        }
    }

    /// What jaq's lexer expects where a token cannot start inside it. A body is never asked:
    /// the scan asks the innermost block the lexer delimits.
    const fn expected(self) -> &'static str {
        match self {
            Self::Paren | Self::Interpolation => "a closing parenthesis",
            Self::Bracket => "a closing bracket",
            Self::Brace => "a closing brace",
            Self::Top | Self::Body => "a token",
        }
    }
}

/// Where a block stands in the head of a definition, `def NAME(PARAMS):`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Head {
    /// No head is being read.
    None,
    /// `def` was read: the next word or format is the name.
    Name,
    /// The name was read: `(` opens the parameters, `:` the body.
    Params,
    /// The parameters were read: `:` opens the body.
    Colon,
}

/// One open block.
#[derive(Debug, Clone, Copy)]
struct Block {
    kind: Kind,
    /// The weight of every token read in it so far.
    own: usize,
    /// The depth of its deepest closed child block.
    child: usize,
    /// The head of a definition read in it, up to the `:` that opens its body.
    head: Head,
}

impl Block {
    const fn new(kind: Kind) -> Self {
        Self {
            kind,
            own: 0,
            child: 0,
            head: Head::None,
        }
    }
}

/// One open string: its parts are tokens of the block it stands in.
#[derive(Debug, Clone, Copy)]
struct Text {
    /// The block count when it began: its interpolations are the blocks above.
    blocks: usize,
    /// Its parts so far.
    parts: usize,
}

struct Scan<'a> {
    program: &'a str,
    bytes: &'a [u8],
    at: usize,
    blocks: Vec<Block>,
    strings: Vec<Text>,
}

impl<'a> Scan<'a> {
    fn new(program: &'a str) -> Self {
        Self {
            program,
            bytes: program.as_bytes(),
            at: 0,
            blocks: vec![Block::new(Kind::Top)],
            strings: Vec::new(),
        }
    }

    /// The estimate so far: each open block's depth, its open child block counted as if it
    /// closed now. Every open block weighs at least [`OPEN`] plus one, so under the bound there
    /// are at most about fifty of them to fold.
    fn depth(&self) -> usize {
        self.blocks
            .iter()
            .rev()
            .fold(0, |inner, block| OPEN + block.own + block.child.max(inner))
    }

    /// Add `weight` to the innermost block.
    fn count(&mut self, weight: usize) {
        if let Some(block) = self.blocks.last_mut() {
            block.own += weight;
        }
    }

    fn kind(&self) -> Kind {
        self.blocks.last().map_or(Kind::Top, |block| block.kind)
    }

    /// The innermost block jaq's lexer delimits: a definition's body is none.
    fn delimited(&self) -> Kind {
        self.blocks
            .iter()
            .rev()
            .map(|block| block.kind)
            .find(|kind| *kind != Kind::Body)
            .unwrap_or(Kind::Top)
    }

    /// The head of a definition the innermost block was reading; it reads none from here.
    fn take_head(&mut self) -> Head {
        self.blocks.last_mut().map_or(Head::None, |block| {
            std::mem::replace(&mut block.head, Head::None)
        })
    }

    fn set_head(&mut self, head: Head) {
        if let Some(block) = self.blocks.last_mut() {
            block.head = head;
        }
    }

    fn in_string(&self) -> bool {
        self.strings
            .last()
            .is_some_and(|text| text.blocks == self.blocks.len())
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

    /// At the end of the program, every block jaq's lexer delimits must be closed. A
    /// definition's body still open ends here.
    fn end(&mut self) -> Result<(), JqBound> {
        while self.kind() == Kind::Body {
            self.fold();
        }
        match self.kind() {
            Kind::Top => Ok(()),
            open => Err(self.malformed(open.expected())),
        }
    }

    /// One token of code, read as jaq's lexer reads it, and its weight.
    fn token(&mut self) -> Result<(), JqBound> {
        let start = self.at;
        let Some(first) = self.byte(0) else {
            return Ok(());
        };
        let head = self.take_head();
        match first {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                self.at += 1;
                self.module_then_ident()?;
                let word = &self.program[start..self.at];
                if KEYWORDS.contains(&word) {
                    self.count(1);
                }
                // The word after `def` is its name, keyword or not.
                if head == Head::Name {
                    self.set_head(Head::Params);
                } else if word == "def" {
                    self.set_head(Head::Name);
                }
            }
            b'$' | b'@' => {
                self.at += 1;
                self.ident1()?;
                if first == b'@' && head == Head::Name {
                    self.set_head(Head::Params);
                }
            }
            b'0'..=b'9' => self.number()?,
            b'.' => {
                self.dot();
                self.count(1);
            }
            b'|' | b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' => {
                self.at += 1;
                while self.byte(0).is_some_and(|b| SYMBOL_TAIL.contains(&b)) {
                    self.at += 1;
                }
                self.count(1);
            }
            b':' => {
                self.at += 1;
                if matches!(head, Head::Params | Head::Colon) {
                    self.push(Kind::Body);
                }
            }
            // The `;` that ends a definition's body closes it, as a closing bracket does.
            b';' => {
                self.at += 1;
                if self.kind() == Kind::Body {
                    self.fold();
                } else {
                    self.count(1);
                }
            }
            b',' | b'?' => {
                self.at += 1;
                self.count(1);
            }
            b'"' => {
                self.at += 1;
                self.strings.push(Text {
                    blocks: self.blocks.len(),
                    parts: 0,
                });
            }
            b'(' => {
                if head == Head::Params {
                    self.set_head(Head::Colon);
                }
                self.open(Kind::Paren);
            }
            b'[' => self.open(Kind::Bracket),
            b'{' => self.open(Kind::Brace),
            b')' | b']' | b'}' => self.close(first)?,
            _ => return Err(self.malformed(self.delimited().expected())),
        }
        Ok(())
    }

    /// Open a child block past its opening byte.
    fn open(&mut self, kind: Kind) {
        self.at += 1;
        self.push(kind);
    }

    /// Open a child block where the scan stands: its token weighs one in the block it stands in.
    fn push(&mut self, kind: Kind) {
        self.count(1);
        self.blocks.push(Block::new(kind));
    }

    /// Close the innermost block: its depth joins the block it stands in as a child. The whole
    /// program is never closed.
    fn fold(&mut self) {
        if self.blocks.len() > 1
            && let Some(block) = self.blocks.pop()
        {
            let depth = OPEN + block.own + block.child;
            if let Some(parent) = self.blocks.last_mut() {
                parent.child = parent.child.max(depth);
            }
        }
    }

    /// A closing bracket closes the definitions' bodies still open inside its block, then must
    /// match that block, as jaq's lexer requires.
    fn close(&mut self, closer: u8) -> Result<(), JqBound> {
        while self.kind() == Kind::Body {
            self.fold();
        }
        let kind = self.kind();
        if kind.closer() != Some(closer) {
            return Err(self.malformed(kind.expected()));
        }
        self.at += 1;
        self.fold();
        Ok(())
    }

    /// One part of an open string, or its closing quote.
    fn string_part(&mut self) -> Result<(), JqBound> {
        let rest = &self.bytes[self.at..];
        match rest {
            [] => Err(self.malformed("a closing quote")),
            [b'"', ..] => {
                self.at += 1;
                self.strings.pop();
                Ok(())
            }
            [b'\\', b'(', ..] => {
                self.at += 2;
                self.part();
                self.push(Kind::Interpolation);
                Ok(())
            }
            [
                b'\\',
                b'\\' | b'/' | b'"' | b'b' | b'f' | b'n' | b'r' | b't',
                ..,
            ] => {
                self.at += 2;
                self.part();
                Ok(())
            }
            [b'\\', b'u', ..] => {
                self.at += 2;
                self.unicode()?;
                self.part();
                Ok(())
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
                self.part();
                Ok(())
            }
        }
    }

    /// A part of the innermost string: each after the first weighs one.
    fn part(&mut self) {
        let Some(text) = self.strings.last_mut() else {
            return;
        };
        text.parts += 1;
        if text.parts > 1 {
            self.count(1);
        }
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

    /// `..`, `.key` or `.`.
    fn dot(&mut self) {
        self.at += 1;
        match self.byte(0) {
            Some(b'.') => self.at += 1,
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
                self.at += 1;
                self.ident0();
            }
            _ => {}
        }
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
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
