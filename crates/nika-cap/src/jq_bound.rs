// SPDX-License-Identifier: Apache-2.0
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
//! An update operator (`=`, `|=`, `+=`, `-=`, `*=`, `/=`, `%=` and `//=`) adds its left side
//! again, counted in full, to a second count of the block. The left side starts after the last
//! `|`, `,` or `;` of the block, or after the `if`, `then`, `elif` or `else` of the branch it
//! stands in; once that `if` reads its `end`, the whole `if` joins the left side it stood in. It
//! weighs [`UPDATE`] for each of its tokens and each closed child block whole: every token of the
//! child at [`UPDATE`], every child of the child whole, never less than the child's depth. A
//! block's depth adds the heaviest left side any of its updates charged, plus [`OPEN`]. jaq reads
//! a word of `if … end` as a call once a definition has that name: from such a definition on, an
//! `if` starts no branch, and its block starts no left side again.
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
//! key alone (`{a}` compiles to the entry, the path `.a`, its step and the key). jaq updates a
//! path as it reads it (`update` in jaq-core's `filter.rs`): a pipe runs its right side's update
//! inside its left side's, a path updates its base and then each step inside the one before, and
//! a `,`, an `if` or a `//` updates one part at a time; what updates no path (a literal, an
//! object, an operator, a nested update, a `try`, a `label`) fails at once. Under an update a
//! group therefore costs every stage in it, which counting it whole covers, and three levels a
//! token cover the deepest run of one (a stage, its path, its step). A test parses generated
//! programs with jaq-core, measures the height of each parsed term, an update's as jaq nests it
//! through the paths written in the program, and holds that the estimate is never below it.
//!
//! What tests hold: for each construct, for mixes of them and for the update shapes they build,
//! each written inline in the program (an update of a group, doubled up to three times, of a
//! long path or after a long pipeline, a chain of updates, updates in a pipeline or in the right
//! side of another, and each update operator), the deepest program the estimate admits compiles
//! and evaluates where the runtime runs it: on the stack one evaluation is given
//! ([`JqEvalBound`]), asked from the 2 MiB thread of a runtime worker and from a 1 MiB one, in a
//! debug build as in a release one, and is not stopped there. For each construct, it also
//! compiles on a 1 MiB stack in a release build (the size of wasm32's, where the browser
//! checker compiles a program and never evaluates it); a debug build needs about seven times
//! that. The programs that evaluate run in a child process: a program that ends the child fails
//! the test, never the test runner. Over generated programs, the scan refuses as malformed
//! exactly what jaq's lexer refuses.
//!
//! Measured on 27 November 2026 and not held by a test: the 591 literal programs of the examples,
//! the pack and the specification all pass, the deepest estimate at 202 and nine in ten at 91 or
//! less, as do the 490 under the engine's crates (the deepest at 202). Counting an update's left
//! side raised the estimate of two of the 591 and five of the 490, and refused none. The exact
//! decimal laws the compiler writes in front of a rule estimate at 115, or 175 with arithmetic;
//! the rule after them stands in a group of its own, which tests hold leaves room for a rule of
//! 109 pipe stages after the first law set and 77 after both. The bound refuses programs jaq would
//! run, measured at the bound: an array literal of more than 248 numbers or strings, or of more
//! than 122 objects; an object literal of more than 248 entries with literal values, or of more
//! than 82 whose values are two-step paths; a pipe of more than 126 stages; a path of more than 252
//! steps; a string with more than 126 escapes between runs of text; an `if` with more than 82
//! `elif`s whose conditions are paths; a run of more than 124 `def`s; a call with more than 248
//! arguments. A program without an update estimates as it did before updates were counted, so
//! those limits stand. Since 27 November the bound also refuses updates it admitted before: one
//! whose left side is a group of more than 29 pipe stages (123 before), a path of more than 61
//! steps (251), or an `if` with a branch of more than 28 stages (123), 26 (120) when the `if`
//! stands in parentheses; a chain of more than 31 updates (126); more than 14 updates, each in
//! the right side of the one before (36); three updates nested so, of more than 15 stages each
//! (119). The refusal says to group a long section in parentheses, which counts once as deep as
//! its deepest group, except on the left of an update, or to split the step. Of the shapes the
//! test ran on 25 November, the deepest program the bound admits needs 369 KiB of stack to
//! compile and run in a release build (a chain of 252 operators); the update shapes were not
//! measured so.
//!
//! The bound judges the program's text, not its evaluation: how deep a program goes when it runs
//! is not what it judges. A program that passes can still call itself without end, or as deep as
//! its input. That is [`JqEvalBound`]'s part: the seam that evaluates a program gives it a fixed
//! stack and stops it when its terms spend that stack (the guard lives with the evaluators, in
//! `nika-dataflow`; this crate holds the refusal and its words).

/// The longest jq program a seam compiles, in bytes.
pub const MAX_JQ_PROGRAM_BYTES: usize = 64 * 1024;

/// The deepest jq program a seam compiles, in estimated levels.
pub const MAX_JQ_PROGRAM_DEPTH: usize = 256;

/// The levels a block can add along one branch that no token of it pays for: an object entry
/// written as its key alone compiles to the entry, the path `.key`, its step and the key.
const OPEN: usize = 4;

/// What one token of the left side of an update weighs: jaq updates a path step by step, each
/// stage of a pipe inside the one before, and one token there (`.key`, `|`) can stand for three
/// levels (the stage, its path and its step).
const UPDATE: usize = 3;

/// The operators that update their left side as a path.
const UPDATES: &[&str] = &["=", "|=", "+=", "-=", "*=", "/=", "%=", "//="];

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
                           `[(1, 2), (3, 4)]`, since a group counts once, as deep as it is, \
                           except on the left of an update (`|=`, `=`, `+=` and the others), \
                           where every part counts: shorten what the update changes there; or \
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
                 first counts one, of the groups inside a group only the deepest, and the left \
                 side of an update again, three times over, every group in it whole): \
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

impl std::error::Error for JqBound {}

/// Why a jq evaluation was stopped while it ran, or never started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JqEvalBound {
    /// The program recursed deeper than the stack one evaluation is given.
    TooDeep {
        /// The stack one evaluation is given, in bytes.
        stack_bytes: usize,
    },
    /// The stack an evaluation has left cannot be measured here, so none is started: an
    /// evaluation that cannot be stopped would end the process instead of failing.
    Unmeasured,
    /// The program entered more terms than its caller gives one evaluation.
    TooLong {
        /// The terms one evaluation is given.
        steps: u64,
    },
}

/// What to do with a program that recurses too deep.
const RECURSION_REPAIR: &str = "give the recursion a base case its input reaches, or bound its \
                                depth (count down a `$depth` argument, or take `limit(n; …)` of \
                                a generator), or fold the input with `reduce` or `foreach` \
                                instead of recursing, or split the step across tasks";

/// `bytes` as a stack size reads: whole mebibytes when it is that, else bytes.
fn stack_size(bytes: usize) -> String {
    const MIB: usize = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}

impl std::fmt::Display for JqEvalBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooDeep { stack_bytes } => write!(
                f,
                "the program recursed deeper than the {} of stack one jq evaluation is given (a \
                 definition or a closure that calls itself without end, or as deep as its \
                 input): {RECURSION_REPAIR}",
                stack_size(*stack_bytes)
            ),
            Self::Unmeasured => f.write_str(
                "the stack a jq evaluation has left cannot be measured on this platform, and an \
                 evaluation that cannot be stopped is not started",
            ),
            Self::TooLong { steps } => write!(
                f,
                "the program took more than {steps} steps (a loop or a generator without end, or \
                 work that grows much faster than its input)"
            ),
        }
    }
}

impl std::error::Error for JqEvalBound {}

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
    /// What the block weighs as part of the left side of an update: [`UPDATE`] for each token
    /// read in it so far, and each closed child block in full ([`Block::whole`]).
    whole: usize,
    /// The same weight, from where the left side of the next update can start: the last `|`,
    /// `,` or `;` of the block, the end of a definition's body, or the word that starts the
    /// branch of an `if` the scan stands in ([`Branch`]).
    side: usize,
    /// The heaviest left side an update operator of the block has charged, plus [`OPEN`].
    lift: usize,
    /// Whether a `|`, `,` or `;` can still start a left side: once a program names a definition
    /// like a word of `if … end`, an `if` read in the block stops it ([`Scan::branch`]).
    splits: bool,
}

impl Block {
    const fn new(kind: Kind) -> Self {
        Self {
            kind,
            own: 0,
            child: 0,
            head: Head::None,
            whole: 0,
            side: 0,
            lift: 0,
            splits: true,
        }
    }

    /// Its depth once closed: its own tokens, the heaviest update it charged, its deepest child.
    fn depth(&self, inner: usize) -> usize {
        (OPEN + self.own)
            .saturating_add(self.lift)
            .saturating_add(self.child.max(inner))
    }

    /// What it weighs inside the left side of an update: every part of it, and never less than
    /// its depth.
    fn whole(&self) -> usize {
        OPEN.saturating_add(self.whole).max(self.depth(0))
    }
}

/// An `if` open in a block, up to its `end`: a `|`, `,` or `;` inside it, and its `then`,
/// `elif` and `else`, start a left side within it; at its `end` the left side is again the one
/// the `if` stood in, with the whole `if` added.
#[derive(Debug, Clone, Copy)]
struct Branch {
    /// How many blocks were open when the `if` was read: its block is the last of them.
    blocks: usize,
    /// The block's left side before the `if`.
    side: usize,
    /// The block's [`Block::whole`] count before the `if`.
    whole: usize,
}

/// The words of `if … end`.
const IF_WORDS: &[&str] = &["if", "then", "elif", "else", "end"];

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
    branches: Vec<Branch>,
    /// Whether a definition is named like a word of `if … end`: from there such a word may be
    /// a call, and no `if` is read as a branch.
    if_names: bool,
}

impl<'a> Scan<'a> {
    fn new(program: &'a str) -> Self {
        Self {
            program,
            bytes: program.as_bytes(),
            at: 0,
            blocks: vec![Block::new(Kind::Top)],
            strings: Vec::new(),
            branches: Vec::new(),
            if_names: false,
        }
    }

    /// The estimate so far: each open block's depth, its open child block counted as if it
    /// closed now. Every open block weighs at least [`OPEN`] plus one, so under the bound there
    /// are at most about fifty of them to fold.
    fn depth(&self) -> usize {
        self.blocks
            .iter()
            .rev()
            .fold(0, |inner, block| block.depth(inner))
    }

    /// Add `weight` to the innermost block.
    fn count(&mut self, weight: usize) {
        if let Some(block) = self.blocks.last_mut() {
            block.own += weight;
            block.whole = block.whole.saturating_add(UPDATE * weight);
            block.side = block.side.saturating_add(UPDATE * weight);
        }
    }

    /// An update operator: it charges its left side, everything read in its block since that side
    /// can have started.
    fn charge(&mut self) {
        if let Some(block) = self.blocks.last_mut() {
            block.lift = block.lift.max(OPEN.saturating_add(block.side));
        }
    }

    /// A `|`, `,` or `;`: the left side of an update after it starts here.
    fn split(&mut self) {
        if let Some(block) = self.blocks.last_mut()
            && block.splits
        {
            block.side = 0;
        }
    }

    /// A word outside a definition's head: its weight, and where it starts or ends a branch of
    /// an `if` for the left side of an update.
    fn branch(&mut self, word: &str) {
        let open = self.blocks.len();
        if word == "if"
            && !self.if_names
            && let Some(block) = self.blocks.last()
        {
            self.branches.push(Branch {
                blocks: open,
                side: block.side,
                whole: block.whole,
            });
        }
        if KEYWORDS.contains(&word) {
            self.count(1);
        }
        let within = !self.if_names && self.branches.last().is_some_and(|b| b.blocks == open);
        let names = self.if_names;
        let Some(block) = self.blocks.last_mut() else {
            return;
        };
        match word {
            "if" if names => block.splits = false,
            "if" | "then" | "elif" | "else" if within => block.side = 0,
            "end" if within => {
                if let Some(branch) = self.branches.pop() {
                    block.side = branch
                        .side
                        .saturating_add(block.whole.saturating_sub(branch.whole));
                }
            }
            _ => {}
        }
    }

    /// A definition named like a word of `if … end`: from here every open `if` is read as if it
    /// ended now and its block starts no left side again.
    fn name_like_if(&mut self) {
        self.if_names = true;
        while let Some(branch) = self.branches.pop() {
            if let Some(block) = self.blocks.get_mut(branch.blocks.saturating_sub(1)) {
                block.side = branch
                    .side
                    .saturating_add(block.whole.saturating_sub(branch.whole));
                block.splits = false;
            }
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
                // The word after `def` is its name, keyword or not.
                if head == Head::Name {
                    if KEYWORDS.contains(&word) {
                        self.count(1);
                    }
                    if IF_WORDS.contains(&word) {
                        self.name_like_if();
                    }
                    self.set_head(Head::Params);
                } else {
                    self.branch(word);
                    if word == "def" {
                        self.set_head(Head::Name);
                    }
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
                let symbol = &self.program[start..self.at];
                if UPDATES.contains(&symbol) {
                    self.charge();
                } else if symbol == "|" {
                    self.split();
                }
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
                self.split();
            }
            b',' => {
                self.at += 1;
                self.count(1);
                self.split();
            }
            b'?' => {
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

    /// Close the innermost block: its depth joins the block it stands in as a child, and all of
    /// it the left side an update there can charge. The whole program is never closed.
    fn fold(&mut self) {
        while self
            .branches
            .last()
            .is_some_and(|branch| branch.blocks >= self.blocks.len())
        {
            self.branches.pop();
        }
        if self.blocks.len() > 1
            && let Some(block) = self.blocks.pop()
            && let Some(parent) = self.blocks.last_mut()
        {
            parent.child = parent.child.max(block.depth(0));
            parent.whole = parent.whole.saturating_add(block.whole());
            parent.side = parent.side.saturating_add(block.whole());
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
