// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bound on a jq program, checked before any seam hands it to the jq parser.
//!
//! jaq lexes, parses, compiles and evaluates a program by recursion, about one call per level of
//! nesting, with no limit of its own. A seam that compiles a program it did not write bounds it
//! first, with one linear scan that never recurses: the program's length, and an upper estimate
//! of how deep the parse goes.
//!
//! The estimate counts what makes the parser descend (jaq-core's `load::parse`). A bracket, a
//! string interpolation and an `if` … `end` open a nested construct and cost two levels; `def`
//! and `label` hold the rest of their term inside them and cost two (a run of `def`s read one
//! after another costs two once). A prefix `-`, `try`, `catch`, `reduce` and `foreach` each wrap
//! what follows them and cost one, until the next operator. Every binary operator (`|`, `,`,
//! `as`, `=` and its update forms, arithmetic, comparison, `and`, `or`, `//`) costs one, since a
//! chain of them builds a tree as deep as the chain. A term ends at a `;`, at `then`, `elif` and
//! `else`, at the `,` between two object entries, and at its closing bracket.
//!
//! Measured on the 713 literal programs of the examples, the pack and the specification
//! (24 November 2026, jaq-core 3.1.1): the longest is 3,825 bytes and the deepest estimate 84.
//! Both bounds leave a wide margin above them, and the deepest program the estimate admits needs
//! at most 417 KiB of stack in a release build, inside the 1 MiB wasm32 stack of the browser
//! checker and the 2 MiB runtime workers.

/// The longest jq program a seam compiles, in bytes.
pub const MAX_JQ_PROGRAM_BYTES: usize = 64 * 1024;

/// The deepest jq program a seam compiles, in estimated parse levels.
pub const MAX_JQ_PROGRAM_DEPTH: usize = 256;

/// Why a jq program is refused before it is parsed.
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
}

impl std::fmt::Display for JqBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong { bytes } => write!(
                f,
                "the program is {bytes} bytes, over the {MAX_JQ_PROGRAM_BYTES}-byte bound: split \
                 it into several `nika:jq` tasks, and pass literal data through `input:`"
            ),
            Self::TooDeep { depth } => write!(
                f,
                "the program's nesting depth exceeds {MAX_JQ_PROGRAM_DEPTH} levels (measured \
                 ≥{depth}; a bracket, `if`, `def` or `label` counts two, an operator, a prefix \
                 `-` or a `try` one): split it into several `nika:jq` tasks, and pass literal \
                 data through `input:`"
            ),
        }
    }
}

/// Bound a jq program before it is parsed: refuse it when it is too long or nests too deep.
///
/// # Errors
///
/// [`JqBound::TooLong`] past [`MAX_JQ_PROGRAM_BYTES`], else [`JqBound::TooDeep`] past
/// [`MAX_JQ_PROGRAM_DEPTH`].
pub fn jq_program_bound(program: &str) -> Result<(), JqBound> {
    if program.len() > MAX_JQ_PROGRAM_BYTES {
        return Err(JqBound::TooLong {
            bytes: program.len(),
        });
    }
    match first_depth_over(program, MAX_JQ_PROGRAM_DEPTH) {
        Some(depth) => Err(JqBound::TooDeep { depth }),
        None => Ok(()),
    }
}

/// The first estimated depth past `cap`, reading `program` left to right; `None` within it.
fn first_depth_over(program: &str, cap: usize) -> Option<usize> {
    let bytes = program.as_bytes();
    let mut scan = Scan::default();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let (step, depth) = if scan.in_string() {
            scan.string_byte(rest)
        } else if rest[0].is_ascii_whitespace() {
            (1, 0)
        } else if rest[0] == b'#' {
            (comment_len(rest), 0)
        } else {
            scan.token(rest)
        };
        if depth > cap {
            return Some(depth);
        }
        at += step.max(1);
    }
    None
}

/// The cost of a construct that nests a whole term.
const HEAVY: usize = 2;

/// The binary operators, longest first so a prefix never shadows a longer spelling.
const OPERATORS: [&[u8]; 23] = [
    b"?//", b"//=", b"|=", b"+=", b"-=", b"*=", b"/=", b"%=", b"==", b"!=", b"<=", b">=", b"//",
    b"|", b",", b"+", b"-", b"*", b"/", b"%", b"=", b"<", b">",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Top,
    Paren,
    Bracket,
    Brace,
    If,
    Interpolation,
}

/// One open construct and the term being read inside it.
#[derive(Debug, Clone, Copy)]
struct Frame {
    kind: Kind,
    /// The depth the construct's content starts at.
    base: usize,
    /// Levels held until the term ends (a `def` or `label`, and what wrapped it).
    held: usize,
    /// Binary operators of the term so far.
    chain: usize,
    /// Prefix constructs wrapping the current operand.
    prefix: usize,
    /// `reduce` / `foreach` whose `as` is still to come.
    folds: usize,
    /// `def` bodies not yet closed by their `;`.
    bodies: usize,
}

impl Frame {
    const fn new(kind: Kind, base: usize) -> Self {
        Self {
            kind,
            base,
            held: 0,
            chain: 0,
            prefix: 0,
            folds: 0,
            bodies: 0,
        }
    }

    const fn depth(&self) -> usize {
        self.base + self.held + self.chain + self.prefix
    }

    /// A new term starts after `then`, `elif`, `else` or an object entry: the last one unwound.
    const fn next_term(&mut self) {
        *self = Self::new(self.kind, self.base);
    }
}

struct Scan {
    frames: Vec<Frame>,
    /// The frame count when each open string began; its interpolations are frames above it.
    strings: Vec<usize>,
    /// The last token ends an operand, so a `-` here is binary.
    after_operand: bool,
    /// The last token is the `;` closing a `def` body: a `def` here continues the same run.
    after_def_body: bool,
}

impl Default for Scan {
    fn default() -> Self {
        Self {
            frames: vec![Frame::new(Kind::Top, 0)],
            strings: Vec::new(),
            after_operand: false,
            after_def_body: false,
        }
    }
}

impl Scan {
    fn top(&mut self) -> &mut Frame {
        let at = self.frames.len() - 1;
        &mut self.frames[at]
    }

    fn in_string(&self) -> bool {
        self.strings.last() == Some(&self.frames.len())
    }

    fn open(&mut self, kind: Kind) -> usize {
        let base = self.top().depth() + HEAVY;
        self.frames.push(Frame::new(kind, base));
        self.after_operand = false;
        base
    }

    /// Close the innermost construct when it is of `kind`; an unmatched closer closes nothing.
    fn close(&mut self, kind: Kind) -> usize {
        if self.frames.len() > 1 && self.top().kind == kind {
            self.frames.pop();
        }
        self.after_operand = true;
        0
    }

    fn string_byte(&mut self, rest: &[u8]) -> (usize, usize) {
        match rest {
            [b'\\', b'(', ..] => (2, self.open(Kind::Interpolation)),
            [b'\\', ..] => (2, 0),
            [b'"', ..] => {
                self.strings.pop();
                self.after_operand = true;
                (1, 0)
            }
            _ => (1, 0),
        }
    }

    /// One token of code: the bytes it spans and the depth it reaches.
    fn token(&mut self, rest: &[u8]) -> (usize, usize) {
        let after_def_body = std::mem::take(&mut self.after_def_body);
        match rest[0] {
            b'"' => {
                self.strings.push(self.frames.len());
                (1, self.top().depth())
            }
            b'(' => (1, self.open(Kind::Paren)),
            b'[' => (1, self.open(Kind::Bracket)),
            b'{' => (1, self.open(Kind::Brace)),
            b')' if self.top().kind == Kind::Interpolation => {
                self.frames.pop();
                (1, 0)
            }
            b')' => (1, self.close(Kind::Paren)),
            b']' => (1, self.close(Kind::Bracket)),
            b'}' => (1, self.close(Kind::Brace)),
            b';' => {
                let frame = self.top();
                (frame.chain, frame.prefix, frame.folds) = (0, 0, 0);
                if frame.bodies > 0 {
                    frame.bodies -= 1;
                    self.after_def_body = true;
                }
                self.after_operand = false;
                (1, 0)
            }
            b':' => {
                self.after_operand = false;
                (1, 0)
            }
            b',' if self.top().kind == Kind::Brace => {
                self.top().next_term();
                self.after_operand = false;
                (1, 0)
            }
            // A postfix `?` adds no level: jaq folds a run of them into one.
            b'?' if !rest.starts_with(b"?//") => (1, 0),
            b'$' | b'@' => (1 + word_len(&rest[1..]), self.operand()),
            b'.' | b'0'..=b'9' => (number_or_path_len(rest), self.operand()),
            c if c.is_ascii_alphabetic() || c == b'_' => self.word(rest, after_def_body),
            _ => match OPERATORS.iter().find(|op| rest.starts_with(op)) {
                Some(op) if *op == b"-" && !self.after_operand => (1, self.prefix()),
                Some(op) => (op.len(), self.binary()),
                None => (1, 0),
            },
        }
    }

    /// An identifier or a keyword; a keyword written directly before `:` is an object key.
    fn word(&mut self, rest: &[u8], after_def_body: bool) -> (usize, usize) {
        let len = ident_len(rest);
        let key = rest.get(len) == Some(&b':') && rest.get(len + 1) != Some(&b':');
        let depth = match &rest[..len] {
            _ if key => self.operand(),
            b"if" => self.open(Kind::If),
            b"end" if self.top().kind == Kind::If => self.close(Kind::If),
            b"then" | b"elif" | b"else" => {
                self.top().next_term();
                self.after_operand = false;
                0
            }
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
                self.top().depth()
            }
            b"and" | b"or" | b"as" => self.binary(),
            _ => self.operand(),
        };
        (len, depth)
    }

    /// A `def`: its body, then the rest of its term, parse inside it. A `def` right after the
    /// `;` of another one is read in the same loop and nests no further.
    fn def(&mut self, after_def_body: bool) -> usize {
        self.top().bodies += 1;
        if after_def_body {
            self.after_operand = false;
            return self.top().depth();
        }
        self.hold()
    }

    /// The rest of the term parses inside this construct: what wraps it stays until it ends.
    fn hold(&mut self) -> usize {
        self.after_operand = false;
        let frame = self.top();
        frame.held += frame.chain + frame.prefix + HEAVY;
        (frame.chain, frame.prefix) = (0, 0);
        frame.depth()
    }

    fn operand(&mut self) -> usize {
        self.after_operand = true;
        self.top().depth()
    }

    fn prefix(&mut self) -> usize {
        self.after_operand = false;
        let frame = self.top();
        frame.prefix += 1;
        frame.depth()
    }

    fn binary(&mut self) -> usize {
        self.after_operand = false;
        let frame = self.top();
        frame.chain += 1;
        frame.prefix = 0;
        frame.depth()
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

fn word_len(rest: &[u8]) -> usize {
    rest.iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
        .count()
}

/// An identifier, with its `::` module path.
fn ident_len(rest: &[u8]) -> usize {
    let mut len = word_len(rest);
    while rest[len..].starts_with(b"::") && rest.get(len + 2).is_some_and(u8::is_ascii_alphabetic) {
        len += 2 + word_len(&rest[len + 2..]);
    }
    len
}

/// A number (`1.5e-3`) or a path (`.a.b`, `..`).
fn number_or_path_len(rest: &[u8]) -> usize {
    let number = rest[0].is_ascii_digit();
    let mut len = 1;
    while let Some(&b) = rest.get(len) {
        let exponent_sign =
            number && matches!(b, b'-' | b'+') && matches!(rest[len - 1], b'e' | b'E');
        if !(b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || exponent_sign) {
            break;
        }
        len += 1;
    }
    len
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The estimate itself: the least cap the program stays within.
    fn depth(program: &str) -> usize {
        let (mut lo, mut hi) = (0_usize, 1 << 20);
        while lo < hi {
            let mid = usize::midpoint(lo, hi);
            if first_depth_over(program, mid).is_some() {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    #[test]
    fn a_program_past_the_length_bound_is_refused_by_its_length() {
        let dashes = "-".repeat(100_000) + "1";
        assert_eq!(
            jq_program_bound(&dashes),
            Err(JqBound::TooLong { bytes: 100_001 })
        );
        let one_over = ".".repeat(MAX_JQ_PROGRAM_BYTES + 1);
        assert_eq!(
            jq_program_bound(&one_over),
            Err(JqBound::TooLong {
                bytes: MAX_JQ_PROGRAM_BYTES + 1
            })
        );
    }

    /// Each construct jaq's parser recurses on, repeated 300 times: the estimate grows by its
    /// cost each time, and past the bound the program is refused.
    #[test]
    fn every_construct_the_parser_recurses_on_is_counted() {
        let n = 300;
        let nested = |open: &str, close: &str| open.repeat(n) + "1" + &close.repeat(n);
        for (name, program, cost) in [
            ("prefix minus", "-".repeat(n) + "1", 1),
            ("try", "try ".repeat(n) + "1", 1),
            (
                "try catch",
                "try ".repeat(n) + "1" + &" catch 0".repeat(n),
                1,
            ),
            (
                "reduce",
                "reduce ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
                1,
            ),
            (
                "foreach",
                "foreach ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
                1,
            ),
            ("pipe", ".a | ".repeat(n) + ".", 1),
            ("binding", ". as $x | ".repeat(n) + "1", 2),
            ("addition", "1 + ".repeat(n) + "1", 1),
            ("comma", "1, ".repeat(n) + "1", 1),
            ("and", "true and ".repeat(n) + "true", 1),
            ("update", ".a |= ".repeat(n) + "1", 1),
            ("label", "label $a | ".repeat(n) + "1", 3),
            ("def after a term", "1 | def f: 1; ".repeat(n) + "1", 3),
            ("if", nested("if true then ", " else 0 end"), 2),
            ("paren", nested("(", ")"), 2),
            ("array", nested("[", "]"), 2),
            ("object", nested("{a: ", "}"), 2),
            ("interpolation", nested("\"\\(", ")\""), 2),
        ] {
            assert!(depth(&program) >= n * cost, "{name}: {}", depth(&program));
            assert!(
                matches!(jq_program_bound(&program), Err(JqBound::TooDeep { .. })),
                "{name}"
            );
        }
    }

    /// The postfix forms jaq reads in a loop, the entries of one object and a run of `def`s
    /// stay flat, and text inside strings and comments holds no structure.
    #[test]
    fn what_the_parser_reads_in_a_loop_stays_flat() {
        for (name, program, most) in [
            (
                "object entries",
                entries(2_000, |k| format!("k{k}: .a + 1")),
                4,
            ),
            ("negative values", entries(500, |k| format!("k{k}: -1")), 3),
            ("path", ".a".to_owned() + &"[0].b?".repeat(2_000), 2),
            ("postfix try", ".a".to_owned() + &"?".repeat(2_000), 0),
            ("def run", "def f: 1; ".repeat(1_000) + "f", 3),
            ("string", format!("\"{}\"", "(([[{{".repeat(2_000)), 0),
            ("comment", format!("# {}\n.", "(((".repeat(2_000)), 0),
            (
                "continued comment",
                format!("# a \\\n {}\n.", "(((".repeat(2_000)),
                0,
            ),
            ("subtraction", "1 - -1".to_owned(), 2),
            ("exponent", "1.5e-3 + 1E+2".to_owned(), 1),
            (
                "keyword keys",
                "{if: 1, then: 2, end: 3, def: 4}".to_owned(),
                2,
            ),
            ("module path", "a::b::c(.)".to_owned(), 2),
        ] {
            assert!(depth(&program) <= most, "{name}: {}", depth(&program));
            assert_eq!(jq_program_bound(&program), Ok(()), "{name}");
        }
    }

    /// What holds the parse inside it while more follows is still counted when the rest comes:
    /// prefixes before a `def` or a bracketed postfix, a `try` while its `catch` parses, and a
    /// `reduce` while its arguments parse.
    #[test]
    fn what_stays_open_while_the_rest_parses_is_still_counted() {
        let n = 100;
        let deep = "(".repeat(n) + "1" + &")".repeat(n);
        for (name, program) in [
            ("prefix before def", "-".repeat(n) + "def f: 1; " + &deep),
            (
                "prefix before a postfix",
                "-".repeat(n) + ".a[" + &deep + "]",
            ),
            (
                "try while catch",
                "try ".repeat(n) + "1" + &format!(" catch {deep}").repeat(n),
            ),
            (
                "reduce while its arguments",
                "reduce ".repeat(n) + ".[]" + &format!(" as $x (0; {deep})").repeat(n),
            ),
            ("pipe before def", ".a | ".repeat(n) + "def f: 1; " + &deep),
        ] {
            assert!(depth(&program) >= n + 2 * n, "{name}: {}", depth(&program));
        }
    }

    #[test]
    fn a_long_flat_program_just_under_the_length_bound_passes() {
        let mut program = String::from("{");
        let mut k = 0;
        while program.len() < MAX_JQ_PROGRAM_BYTES - 64 {
            program.push('k');
            program.push_str(&k.to_string());
            program.push_str(": (.a | tostring), ");
            k += 1;
        }
        program.push_str("last: 1}");
        assert!(program.len() <= MAX_JQ_PROGRAM_BYTES, "{}", program.len());
        assert_eq!(jq_program_bound(&program), Ok(()));
    }

    #[test]
    fn each_refusal_says_what_to_do() {
        let deep = jq_program_bound(&("try ".repeat(1_000) + "1")).err();
        let long = jq_program_bound(&".".repeat(MAX_JQ_PROGRAM_BYTES + 1)).err();
        assert_eq!(deep, Some(JqBound::TooDeep { depth: 257 }));
        for text in [deep, long].iter().flatten().map(ToString::to_string) {
            assert!(
                text.contains(
                    "split it into several `nika:jq` tasks, and pass literal data \
                     through `input:`"
                ),
                "{text}"
            );
        }
    }

    fn entries(n: usize, entry: impl Fn(usize) -> String) -> String {
        format!("{{{}}}", (0..n).map(entry).collect::<Vec<_>>().join(", "))
    }
}
