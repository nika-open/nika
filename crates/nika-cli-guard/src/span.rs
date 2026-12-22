// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where an expansion of a line ends: the `)` of a `$( … )`, the `}` of a
//! `${ … }`, the `))` of an arithmetic. A closer counts only where the
//! shell reads one. Inside a `$( … )` it reads commands: a `)` in a quote,
//! a comment, a heredoc body or a `case` pattern closes nothing. A quote
//! opens afresh in each expansion (`"$(echo "a)")"`), so what is open is a
//! stack.
//!
//! The reader never recurses and never reads a part twice but one: `$((`
//! is an arithmetic when its two parens close together, which is known at
//! the end only, and two nested command lists otherwise. Every step counts
//! in the line's share ([`super::count`]), so a tower of them gets a
//! reason, never a guard that does not answer.

use std::collections::BTreeSet;

use super::count::reads_on;
use super::flow::{Cases, Flow, Item, Role};
use super::lex::{heredoc_delimiter, heredoc_end, is_blank};

/// One expansion of a line: `end` is where its text ends, before the
/// closer, and `after` what follows the closer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) end: usize,
    pub(super) after: usize,
}

/// The end of the command list whose `(` is at `open` (`$( … )` ·
/// `<( … )`), or `None` when the line never closes it.
pub(super) fn commands(chars: &[char], open: usize, cases: Cases) -> Option<Span> {
    Scan::new(chars, cases).run(Open::List(List::new(cases, false)), open + 1)
}

/// The end of a `${ …; }`, a command list the shell itself runs, from its
/// `{` at `open`.
pub(super) fn in_shell(chars: &[char], open: usize, cases: Cases) -> Option<Span> {
    Scan::new(chars, cases).run(Open::List(List::new(cases, true)), open + 2)
}

/// Whether the `{` of a `${` at `open` opens a command list (`${ …; }` ·
/// `${| …; }`) and not a parameter.
pub(super) fn opens_in_shell(chars: &[char], open: usize) -> bool {
    chars.get(open) == Some(&'{')
        && chars
            .get(open + 1)
            .is_some_and(|&c| is_blank(c) || c == '|')
}

/// The end of the parameter whose `{` is at `open`.
pub(super) fn parameter(chars: &[char], open: usize, cases: Cases) -> Option<Span> {
    Scan::new(chars, cases).run(Open::Parameter { quoted: false }, open + 1)
}

/// The end of the arithmetic whose `((` or `[` is at `open`, or `None` when
/// it is no arithmetic: its two parens do not close together.
pub(super) fn arithmetic(chars: &[char], open: usize, cases: Cases) -> Option<Span> {
    let square = chars.get(open) == Some(&'[');
    if !square && chars.get(open..open + 2) != Some(&['(', '(']) {
        return None;
    }
    let start = open + if square { 1 } else { 2 };
    Scan::new(chars, cases).run(
        Open::Arithmetic {
            from: open,
            depth: start - open,
            square,
        },
        start,
    )
}

/// The end of the `"…"` whose first quote is at `open`.
pub(super) fn quote(chars: &[char], open: usize, cases: Cases) -> Option<Span> {
    Scan::new(chars, cases).run(Open::Quote, open + 1)
}

/// The end of the words whose `(` is at `open`: the items of an array
/// (`name=( … )`), which may hold comments, or a group of a zsh glob.
pub(super) fn words(chars: &[char], open: usize, cases: Cases, items: bool) -> Option<Span> {
    Scan::new(chars, cases).run(words_open(items), open + 1)
}

/// The index past a single-quoted text whose quote is at `at`.
fn single(chars: &[char], at: usize) -> usize {
    chars[at + 1..]
        .iter()
        .position(|&c| c == '\'')
        .map_or(chars.len(), |n| at + n + 2)
}

/// The index past a `quote`d text that knows the backslash (`$'…'` ·
/// `` `…` ``), whose quote is at `at`.
fn escaped(chars: &[char], at: usize, quote: char) -> usize {
    let mut i = at + 1;
    while let Some(&c) = chars.get(i) {
        match c {
            '\\' => i += 2,
            _ if c == quote => return i + 1,
            _ => i += 1,
        }
    }
    chars.len()
}

/// One command list being read.
#[derive(Debug)]
struct List {
    flow: Flow,
    /// It closes on `}` where a command may start, not on `)`.
    brace: bool,
    /// Where the word being read starts, and whether it holds only plain
    /// characters (it may then be a keyword).
    word: Option<usize>,
    bare: bool,
    heredocs: Vec<(String, bool)>,
}

impl List {
    fn new(cases: Cases, brace: bool) -> Self {
        Self {
            flow: Flow::new(cases),
            brace,
            word: None,
            bare: true,
            heredocs: Vec::new(),
        }
    }

    /// A character of a word at `at`.
    fn grow(&mut self, at: usize, plain: bool) {
        if self.word.is_none() {
            self.word = Some(at);
            self.bare = true;
        }
        self.bare &= plain;
    }

    /// The word being read ends before `at`.
    fn end_word(&mut self, chars: &[char], at: usize) {
        /// The longest keyword is `function`.
        const KEYWORD: usize = 8;
        if let Some(start) = self.word.take() {
            let text: Option<String> =
                (self.bare && at - start <= KEYWORD).then(|| chars[start..at].iter().collect());
            // A longer word is no keyword, and a name all the same.
            let long = if self.bare { Some("_") } else { None };
            self.flow.read(Item::Word(text.as_deref().or(long)));
        }
    }
}

/// What is open where the reader stands.
#[derive(Debug)]
enum Open {
    List(List),
    /// `"…"`
    Quote,
    /// `${…}`; `quoted`: inside a `"…"`, where `'` is a plain character.
    Parameter {
        quoted: bool,
    },
    /// `$(( … ))` · `(( … ))` · `$[ … ]`, with the index it opened at.
    Arithmetic {
        from: usize,
        depth: usize,
        square: bool,
    },
    /// The items of an array, or a glob's group. At a `fresh` word of an
    /// array a `#` opens a comment: after its `(` or a blank, unless the
    /// blank is escaped (`a\ #b` is one word) or stands in a glob's group.
    Words {
        depth: usize,
        items: bool,
        fresh: bool,
    },
}

/// The items of an array (or the words of a group), from what follows
/// their `(`.
fn words_open(items: bool) -> Open {
    Open::Words {
        depth: 1,
        items,
        fresh: true,
    }
}

struct Scan<'a> {
    chars: &'a [char],
    cases: Cases,
    open: Vec<Open>,
    i: usize,
    /// Where a `((` turned out to open two command lists.
    lists: BTreeSet<usize>,
}

impl<'a> Scan<'a> {
    fn new(chars: &'a [char], cases: Cases) -> Self {
        Self {
            chars,
            cases,
            open: Vec::new(),
            i: 0,
            lists: BTreeSet::new(),
        }
    }

    /// Read from `start`, inside `root`, to its closer.
    fn run(mut self, root: Open, start: usize) -> Option<Span> {
        /// The steps counted at once, and what each costs: it looks ahead
        /// at what is read again after it.
        const LOT: usize = 1024;
        const STEP: usize = 4;
        self.open.push(root);
        self.i = start;
        let mut steps = 0;
        while let Some(&c) = self.chars.get(self.i) {
            steps += 1;
            if steps == LOT {
                if !reads_on(LOT * STEP) {
                    return None;
                }
                steps = 0;
            }
            let end = self.i;
            self.step(c);
            if self.open.is_empty() {
                // The root closed, or was an arithmetic that is none.
                return (self.i > end).then_some(Span { end, after: self.i });
            }
        }
        None
    }

    fn next(&self) -> Option<char> {
        self.chars.get(self.i + 1).copied()
    }

    fn step(&mut self, c: char) {
        let (i, next) = (self.i, self.next());
        match self.open.last_mut() {
            Some(Open::List(list)) => {
                if c == '\\' {
                    if next != Some('\n') {
                        list.grow(i, false);
                    }
                    self.i += 2;
                } else {
                    self.in_list(c);
                }
            }
            Some(Open::Words { fresh, .. }) if c == '\\' => {
                *fresh &= next == Some('\n');
                self.i += 2;
            }
            _ if c == '\\' => self.i += 2,
            Some(Open::Quote) => match c {
                '"' => self.close(1),
                '$' | '`' => self.expansion(c, true),
                _ => self.i += 1,
            },
            Some(Open::Parameter { quoted }) => {
                let quoted = *quoted;
                match c {
                    '}' => self.close(1),
                    '\'' if quoted => self.i += 1,
                    '$' | '`' | '"' | '\'' => self.expansion(c, quoted),
                    _ => self.i += 1,
                }
            }
            Some(Open::Arithmetic { .. }) => self.in_arithmetic(c),
            Some(Open::Words {
                depth,
                items,
                fresh,
            }) => {
                let comment = std::mem::replace(fresh, *depth == 1 && is_blank(c)) && *items;
                match c {
                    '(' => {
                        *depth += 1;
                        self.i += 1;
                    }
                    ')' if *depth > 1 => {
                        *depth -= 1;
                        self.i += 1;
                    }
                    ')' => self.close(1),
                    '#' if comment => self.skip_comment(),
                    '$' | '`' | '"' | '\'' => self.expansion(c, false),
                    _ => self.i += 1,
                }
            }
            None => self.i += 1,
        }
    }

    fn close(&mut self, width: usize) {
        self.open.pop();
        self.i += width;
    }

    fn enter(&mut self, open: Open, width: usize) {
        self.open.push(open);
        self.i += width;
    }

    fn skip_comment(&mut self) {
        while self.chars.get(self.i).is_some_and(|&c| c != '\n') {
            self.i += 1;
        }
    }

    /// Read the quote or the expansion `c` opens.
    fn expansion(&mut self, c: char, quoted: bool) {
        match c {
            '"' => return self.enter(Open::Quote, 1),
            '`' => {
                self.i = escaped(self.chars, self.i, '`');
                return;
            }
            '\'' => {
                self.i = single(self.chars, self.i);
                return;
            }
            _ => {}
        }
        let cases = self.cases;
        let list = |brace| Open::List(List::new(cases, brace));
        match self.next() {
            Some('(') if self.is_arithmetic(self.i + 1) => self.enter(
                Open::Arithmetic {
                    from: self.i + 1,
                    depth: 2,
                    square: false,
                },
                3,
            ),
            Some('(') => self.enter(list(false), 2),
            Some('{') if opens_in_shell(self.chars, self.i + 1) => self.enter(list(true), 3),
            Some('{') => self.enter(Open::Parameter { quoted }, 2),
            Some('[') if !quoted => self.enter(
                Open::Arithmetic {
                    from: self.i + 1,
                    depth: 1,
                    square: true,
                },
                2,
            ),
            Some('\'') if !quoted => self.i = escaped(self.chars, self.i + 1, '\''),
            _ => self.i += 1,
        }
    }

    /// Whether the `(` at `at` may open an arithmetic: another follows, and
    /// no reading showed that they open two lists.
    fn is_arithmetic(&self, at: usize) -> bool {
        self.chars.get(at + 1) == Some(&'(') && !self.lists.contains(&at)
    }

    fn in_arithmetic(&mut self, c: char) {
        let next = self.next();
        let Some(Open::Arithmetic {
            from,
            depth,
            square,
        }) = self.open.last_mut()
        else {
            return;
        };
        let (opener, closer) = if *square { ('[', ']') } else { ('(', ')') };
        if c == opener {
            *depth += 1;
        } else if c == closer {
            *depth -= 1;
            match (*square, *depth) {
                (true, 0) => return self.close(1),
                (false, 1) if next == Some(')') => return self.close(2),
                (false, 1) => {
                    // Two lists after all: read them again as such.
                    let from = *from;
                    self.lists.insert(from);
                    self.open.pop();
                    self.reread(from);
                    return;
                }
                _ => {}
            }
        } else if matches!(c, '$' | '`' | '"') {
            return self.expansion(c, true);
        }
        self.i += 1;
    }

    /// Go back to the `((` at `from`, now known to open two lists. One the
    /// caller asked about has nothing around it: the answer is none.
    fn reread(&mut self, from: usize) {
        if self.open.is_empty() {
            self.i = 0;
            return;
        }
        let substitution = from > 0 && self.chars[from - 1] == '$';
        let bare = matches!(self.open.last(), Some(Open::List(list)) if list.word.is_none());
        self.i = if substitution && !bare {
            from - 1
        } else {
            from
        };
    }

    fn in_list(&mut self, c: char) {
        let (chars, i, next) = (self.chars, self.i, self.next());
        let Some(Open::List(list)) = self.open.last_mut() else {
            return;
        };
        match c {
            ' ' | '\t' => {
                list.end_word(chars, i);
                self.i += 1;
            }
            '\n' => {
                list.end_word(chars, i);
                list.flow.read(Item::Newline);
                self.i += 1;
                for (delimiter, strip_tabs) in std::mem::take(&mut list.heredocs) {
                    self.i = heredoc_end(chars, self.i, &delimiter, strip_tabs)
                        .map_or(chars.len(), |(_, after)| after);
                }
            }
            '#' if list.word.is_none() => self.skip_comment(),
            '(' => self.paren(),
            ')' => {
                list.end_word(chars, i);
                if list.flow.read(Item::Close) == Role::Unopened && !list.brace {
                    self.close(1);
                } else {
                    self.i += 1;
                }
            }
            '}' if list.brace && list.word.is_none() && list.flow.at_command() => {
                if list.flow.read(Item::Word(Some("}"))) == Role::Unopened {
                    self.close(1);
                } else {
                    self.i += 1;
                }
            }
            '<' | '>' => self.redirect(c),
            '=' if next == Some('(') && list.word.is_none() => {
                list.grow(i, false);
                self.enter(Open::List(List::new(self.cases, false)), 2);
            }
            '&' | '|' | ';' => {
                list.end_word(chars, i);
                let (item, width) = operator(chars, i);
                list.flow.read(item);
                self.i += width;
            }
            '$' | '`' | '"' | '\'' => {
                list.grow(i, false);
                self.expansion(c, false);
            }
            _ => {
                list.grow(i, true);
                self.i += 1;
            }
        }
    }

    /// A `(` in a command list: an array's after `name=`, an arithmetic's,
    /// or a subshell's.
    fn paren(&mut self) {
        let (chars, i) = (self.chars, self.i);
        let arithmetic = self.is_arithmetic(i);
        let Some(Open::List(list)) = self.open.last_mut() else {
            return;
        };
        if list.word.is_some() && chars[i - 1] == '=' {
            list.grow(i, false);
            return self.enter(words_open(true), 1);
        }
        let alone = list.word.is_none();
        list.end_word(chars, i);
        if arithmetic && alone {
            list.flow.read(Item::Word(Some("((")));
            return self.enter(
                Open::Arithmetic {
                    from: i,
                    depth: 2,
                    square: false,
                },
                2,
            );
        }
        list.flow.read(Item::Open);
        self.i += 1;
    }

    /// A `<` or a `>` in a command list: a process substitution, a heredoc,
    /// a here-string or a redirect.
    fn redirect(&mut self, c: char) {
        let (chars, i, next) = (self.chars, self.i, self.next());
        let Some(Open::List(list)) = self.open.last_mut() else {
            return;
        };
        if next == Some('(') {
            list.grow(i, false);
            return self.enter(Open::List(List::new(self.cases, false)), 2);
        }
        list.end_word(chars, i);
        if c == '<' && next == Some('<') && chars.get(i + 2) != Some(&'<') {
            let (delimiter, strip_tabs, quoted, after) = heredoc_delimiter(chars, i + 2);
            if quoted || !delimiter.is_empty() {
                list.heredocs.push((delimiter, strip_tabs));
            }
            list.flow.read(Item::Redirect { target: false });
            self.i = after;
            return;
        }
        list.flow.read(Item::Redirect { target: true });
        self.i += 1;
        while matches!(self.chars.get(self.i), Some('<' | '>' | '&' | '|')) {
            self.i += 1;
        }
    }
}

/// The operator at `i` in a command list, and its width.
fn operator(chars: &[char], i: usize) -> (Item<'static>, usize) {
    let next = chars.get(i + 1);
    match (chars[i], next) {
        (';', Some(';')) => (
            Item::NextArm,
            if chars.get(i + 2) == Some(&'&') { 3 } else { 2 },
        ),
        (';', Some('&' | '|')) => (Item::NextArm, 2),
        ('&', Some('&')) => (Item::Next, 2),
        ('&', Some('>')) => (Item::Redirect { target: true }, 2),
        ('|', Some('|' | '&')) => (Item::Bar, 2),
        ('|', _) => (Item::Bar, 1),
        _ => (Item::Next, 1),
    }
}
