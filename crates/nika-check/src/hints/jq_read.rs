// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One reading of a jq program, shared by the hints that judge one.
//!
//! The program is read once, left to right, token by token as jaq's lexer
//! delimits them: a comment is no code, and a string is no code except
//! inside its `\( … )`. A hint keeps its own judgment over the tokens
//! (`jq_as_map`, `jq_status_word`); none reads the text another way.

/// Whether a hint reads the program: one the bound the run applies admits
/// (`nika_cap::jq_program_bound`), so never more than its byte bound.
/// A program that bound refuses is a finding of its own, and no hint is
/// added to it. One refusal is read all the same: the `${{` of a template,
/// which is no jq (the bound stops there as at any byte jaq refuses) and
/// which the run replaces before jaq reads the program. The text around it
/// is what the author wrote, and its length was judged first. Its depth was
/// not, and costs a reading nothing: a judge keeps its open levels in a
/// list and never recurses.
pub(super) fn is_read(expr: &str) -> bool {
    match nika_cap::jq_program_bound(expr) {
        Ok(()) => true,
        Err(nika_cap::JqBound::Malformed { offset, .. }) => expr
            .get(offset.saturating_sub(1)..)
            .is_some_and(|rest| rest.starts_with("${{")),
        Err(_) => false,
    }
}

/// One token of a jq program. Spaces and comments are none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Token<'a> {
    /// A word, with its one `::` module step when it has one (`m::end`).
    Word(&'a str),
    /// `$name`, with its `$`: a lone `$` when no name follows.
    Var(&'a str),
    /// A lone `.`.
    Dot,
    /// `..`.
    Recurse,
    /// `.name`: the name.
    Field(&'a str),
    /// A run of operator bytes: `|`, `==`, `|=`, `//`, `-`.
    Symbol(&'a str),
    /// `:`.
    Colon,
    /// `;`.
    Semi,
    /// `,`.
    Comma,
    /// The `"` that opens a string.
    Quote,
    /// The `\(` that opens code inside a string, up to its `)`.
    Interpolation,
    /// The `"` that closes a string, with the string's text when it holds
    /// no backslash: no escape and no interpolation.
    Unquote(Option<&'a str>),
    /// `(`, `[` or `{`.
    Open(u8),
    /// `)`, `]` or `}`.
    Close,
    /// A number or a format (`@base64`).
    Literal,
    /// `?`, or a byte that is no jq.
    Other(u8),
}

/// A string being read.
struct OpenString {
    /// How many brackets were open where it began: the reader reads text
    /// while that many are open, and code inside its `\(`.
    home: usize,
    /// Where its text starts, after the quote.
    start: usize,
    /// Whether it holds no backslash so far.
    plain: bool,
}

/// The reader of one program. `tick` is called once for each byte it reads:
/// a test counts them and holds a reading to linear work.
pub(super) struct Reader<'a, F> {
    text: &'a str,
    at: usize,
    /// How many brackets are open, the `\(` of a string included.
    depth: usize,
    /// The strings being read, the innermost last.
    strings: Vec<OpenString>,
    tick: F,
}

impl<'a, F: FnMut()> Reader<'a, F> {
    pub(super) fn new(text: &'a str, tick: F) -> Self {
        Self {
            text,
            at: 0,
            depth: 0,
            strings: Vec::new(),
            tick,
        }
    }

    /// Count one step of a judge's own work beside the bytes read.
    pub(super) fn count(&mut self) {
        (self.tick)();
    }

    /// The byte `ahead` of where the reader stands. Every read of the
    /// program goes through here, and counts.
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

    /// The next token, or none when the program ends.
    pub(super) fn token(&mut self) -> Option<Token<'a>> {
        if self
            .strings
            .last()
            .is_some_and(|open| open.home == self.depth)
        {
            return self.string_part();
        }
        loop {
            let first = self.peek(0)?;
            let (text, start) = (self.text, self.at);
            self.at += 1;
            if first.is_ascii_whitespace() || first == 0x0B {
                continue;
            }
            // jaq trims every Unicode space, not only the ASCII ones.
            if first >= 0x80
                && let Some(space) = text.get(start..).and_then(|rest| rest.chars().next())
                && space.is_whitespace()
            {
                self.at = start.saturating_add(space.len_utf8());
                continue;
            }
            if first == b'#' {
                self.comment();
                continue;
            }
            return Some(self.code(first, start));
        }
    }

    /// The token of code that starts with `first`, read at `start`.
    fn code(&mut self, first: u8, start: usize) -> Token<'a> {
        let text = self.text;
        match first {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                self.word_tail();
                Token::Word(text.get(start..self.at).unwrap_or_default())
            }
            b'$' => {
                self.run(is_word);
                Token::Var(text.get(start..self.at).unwrap_or_default())
            }
            b'.' => self.dot(),
            b'|' | b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' => {
                self.run(|b| b"|=!<>+*/%".contains(&b));
                Token::Symbol(text.get(start..self.at).unwrap_or_default())
            }
            b':' => Token::Colon,
            b';' => Token::Semi,
            b',' => Token::Comma,
            b'"' => {
                self.strings.push(OpenString {
                    home: self.depth,
                    start: self.at,
                    plain: true,
                });
                Token::Quote
            }
            b'(' | b'[' | b'{' => {
                self.depth = self.depth.saturating_add(1);
                Token::Open(first)
            }
            b')' | b']' | b'}' => {
                self.depth = self.depth.saturating_sub(1);
                // A string that began inside the bracket is gone with it.
                while self
                    .strings
                    .last()
                    .is_some_and(|open| open.home > self.depth)
                {
                    self.strings.pop();
                }
                Token::Close
            }
            b'0'..=b'9' | b'@' => {
                self.number_or_format();
                Token::Literal
            }
            _ => Token::Other(first),
        }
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

    /// What a `.` starts: `..`, `.name` or a lone `.`.
    fn dot(&mut self) -> Token<'a> {
        let text = self.text;
        match self.peek(0) {
            Some(b'.') => {
                self.at += 1;
                Token::Recurse
            }
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
                let start = self.at;
                self.run(is_word);
                Token::Field(text.get(start..self.at).unwrap_or_default())
            }
            _ => Token::Dot,
        }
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

    /// The text of the innermost string, up to the `\(` that opens code
    /// inside it or to its closing quote. An escape is two bytes of text.
    fn string_part(&mut self) -> Option<Token<'a>> {
        let text = self.text;
        loop {
            match self.peek(0)? {
                b'"' => {
                    let end = self.at;
                    self.at += 1;
                    let open = self.strings.pop()?;
                    let plain = open.plain.then(|| text.get(open.start..end)).flatten();
                    return Some(Token::Unquote(plain));
                }
                b'\\' => {
                    if let Some(open) = self.strings.last_mut() {
                        open.plain = false;
                    }
                    let code = self.peek(1) == Some(b'(');
                    self.at += 2;
                    if code {
                        self.depth = self.depth.saturating_add(1);
                        return Some(Token::Interpolation);
                    }
                }
                _ => self.at += 1,
            }
        }
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(program: &str) -> Vec<Token<'_>> {
        let mut read = Reader::new(program, || {});
        std::iter::from_fn(|| read.token()).collect()
    }

    /// Each token is delimited as jaq's lexer does it: a field keeps its
    /// name, a run of operator bytes is one symbol, a word keeps its module
    /// step, and spaces are no token.
    #[test]
    fn a_program_reads_as_its_tokens() {
        use Token::{
            Close, Colon, Comma, Dot, Field, Literal, Open, Other, Recurse, Semi, Symbol, Var, Word,
        };
        assert_eq!(
            tokens(".tasks[0].status == $w | m::end, .. // 1.5; {a: @base64}?"),
            [
                Field("tasks"),
                Open(b'['),
                Literal,
                Close,
                Field("status"),
                Symbol("=="),
                Var("$w"),
                Symbol("|"),
                Word("m::end"),
                Comma,
                Recurse,
                Symbol("//"),
                Literal,
                Semi,
                Open(b'{'),
                Word("a"),
                Colon,
                Literal,
                Close,
                Other(b'?'),
            ]
        );
        assert_eq!(tokens(".\u{a0}|\t.x"), [Dot, Symbol("|"), Field("x")]);
        assert_eq!(
            tokens(".a|=.b-$"),
            [Field("a"), Symbol("|="), Field("b"), Symbol("-"), Var("$"),]
        );
    }

    /// A string is text up to its closing quote: it carries that text when
    /// it holds no backslash, and the code inside a `\( … )` is read as code.
    #[test]
    fn a_string_is_text_and_its_interpolation_is_code() {
        use Token::{Close, Field, Interpolation, Quote, Symbol, Unquote};
        assert_eq!(tokens(r#""failed""#), [Quote, Unquote(Some("failed"))]);
        assert_eq!(tokens(r#""""#), [Quote, Unquote(Some(""))]);
        assert_eq!(tokens(r#""a\"b""#), [Quote, Unquote(None)]);
        assert_eq!(
            tokens(r#""n: \(.n | "x") end" | .y"#),
            [
                Quote,
                Interpolation,
                Field("n"),
                Symbol("|"),
                Quote,
                Unquote(Some("x")),
                Close,
                Unquote(None),
                Symbol("|"),
                Field("y"),
            ]
        );
        // What a string holds is no token: a `#`, a bracket, an operator.
        assert_eq!(tokens("\"# ) | ==\""), [Quote, Unquote(Some("# ) | =="))]);
        // A string the program never closes ends the reading.
        assert_eq!(tokens(r#".a | "open"#), [Field("a"), Symbol("|"), Quote]);
    }

    /// A comment is no token, to the end of its line and past each line
    /// that ends with an odd number of backslashes.
    #[test]
    fn a_comment_is_no_token() {
        use Token::{Field, Symbol};
        assert_eq!(
            tokens(".a # .b | .c\n| .d"),
            [Field("a"), Symbol("|"), Field("d")]
        );
        assert_eq!(
            tokens(".a # one \\\n| .b\n| .c"),
            [Field("a"), Symbol("|"), Field("c")]
        );
        assert_eq!(tokens("# only a comment"), []);
    }

    /// The work is counted, not timed: the reader calls its counter once for
    /// each byte it reads, and reads no byte any other way.
    #[test]
    fn the_reader_reads_each_byte_a_bounded_number_of_times() {
        let count = |program: &str| {
            let mut ticks = 0_usize;
            let mut read = Reader::new(program, || ticks += 1);
            while read.token().is_some() {}
            ticks
        };
        let shapes: [fn(usize) -> String; 5] = [
            |n| "a|.|".repeat(n),
            |n| "\"\\(".repeat(n) + &")\"".repeat(n),
            |n| "# \\\\\n".repeat(n),
            |n| ".status == \"failed\" or ".repeat(n) + "1",
            |n| "\"a\\\"b\" ".repeat(n),
        ];
        for shape in shapes {
            let mut last = 0_usize;
            for n in [50, 100, 200, 400, 800] {
                let program = shape(n);
                let ticks = count(&program);
                assert!(
                    ticks <= 3 * program.len() + 3,
                    "{ticks} ticks for {} bytes: {program:.40}",
                    program.len()
                );
                assert!(last == 0 || ticks <= 2 * last + 8, "{ticks} after {last}");
                last = ticks;
            }
        }
    }
}
