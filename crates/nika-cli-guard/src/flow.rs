// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where a reader stands in a list of commands: which word may be a
//! keyword, which blocks are open, and which `)` ends a `case` pattern
//! rather than a subshell or the substitution around the list. The two
//! readers of a line share it: the one that looks for the end of a `$( … )`
//! ([`super::span`]) and the one that cuts a line into commands
//! ([`super::lex::segments`]).

/// Whether a reader knows `case`. The shells do, but for the bash 3.2 of
/// macOS inside a `$( … )`: it counts the parens there, takes the first
/// pattern's `)` for the end, and lets the rest of the line go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cases {
    Read,
    Counted,
}

/// One thing a reader meets in a list of commands.
#[derive(Debug, Clone, Copy)]
pub(super) enum Item<'a> {
    /// A word, with its text when it may be a keyword: no quote, no escape
    /// and no expansion in it.
    Word(Option<&'a str>),
    Newline,
    /// `;` · `&` · `&&`
    Next,
    /// `|` · `|&` · `||`
    Bar,
    /// `;;` · `;&` · `;;&` · `;|`
    NextArm,
    Open,
    Close,
    /// A redirect, and whether the next word is its target.
    Redirect {
        target: bool,
    },
}

/// What the thing just read is to the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Plain,
    /// Part of a `case` pattern: no command, and no pipe.
    Pattern,
    /// The `)` that ends a pattern: the arm's commands follow.
    Arm,
    /// A `)` or a `}` that closes nothing this list opened.
    Unopened,
}

/// Which word may come next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// A command: a keyword counts.
    Command,
    /// The same, after `time` and its `-p`.
    Timed,
    /// A name, then a command (`coproc NAME …` · `repeat 3 …`).
    Named,
    /// A word of the command before it.
    Words,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Paren,
    /// `{ … }`
    Group,
    /// `if … fi` · `while … done` · `for … done`
    Block,
    /// `case … esac`, or zsh's `case … { … }`.
    Case {
        brace: bool,
        part: Part,
    },
}

/// Where a reader stands in a `case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Subject,
    In,
    /// Before a pattern, or the `esac`.
    Patterns,
    /// In a pattern: how many of its own parens are open, whether it opened
    /// on one, and whether the last thing read is a word (a pattern holds
    /// no two words in a row).
    Pattern {
        nested: usize,
        led: bool,
        word: bool,
    },
    /// In an arm's commands. `led`: its pattern opened on a paren, and no
    /// command ended since, so a further `)` is still the pattern's
    /// (zsh's `(a|(b)))` · `(a|b)*)`).
    Body {
        led: bool,
    },
}

#[derive(Debug)]
pub(super) struct Flow {
    cases: Cases,
    open: Vec<Frame>,
    at: At,
    /// The next word is a redirect's target.
    target: bool,
}

impl Flow {
    pub(super) fn new(cases: Cases) -> Self {
        Self {
            cases,
            open: Vec::new(),
            at: At::Command,
            target: false,
        }
    }

    /// How many blocks are open.
    pub(super) fn depth(&self) -> usize {
        self.open.len()
    }

    /// Whether a word here may be a keyword.
    pub(super) fn at_command(&self) -> bool {
        self.at != At::Words && !self.in_a_header()
    }

    pub(super) fn read(&mut self, item: Item<'_>) -> Role {
        if self.in_a_header() {
            if let Some(role) = self.header(item) {
                return role;
            }
            self.open.pop();
        }
        match item {
            Item::Word(text) => return self.word(text),
            Item::Newline | Item::Next => {
                if let Some(Frame::Case {
                    part: Part::Body { led },
                    ..
                }) = self.open.last_mut()
                {
                    *led = false;
                }
            }
            Item::Bar => {}
            Item::NextArm => {
                if self.close_to(|frame| matches!(frame, Frame::Case { .. }), false)
                    && let Some(Frame::Case { part, .. }) = self.open.last_mut()
                {
                    *part = Part::Patterns;
                }
            }
            Item::Open => self.open.push(Frame::Paren),
            Item::Close => return self.close(),
            Item::Redirect { target } => {
                self.target = target;
                return Role::Plain;
            }
        }
        self.target = false;
        self.at = At::Command;
        Role::Plain
    }

    /// Whether the last block open is a `case` before one of its arms.
    fn in_a_header(&self) -> bool {
        matches!(
            self.open.last(),
            Some(Frame::Case { part, .. }) if !matches!(part, Part::Body { .. })
        )
    }

    /// Read on in a `case` header or pattern; `None` for what neither holds.
    fn header(&mut self, item: Item<'_>) -> Option<Role> {
        let Some(Frame::Case { brace, part }) = self.open.last_mut() else {
            return None;
        };
        let (next, role) = match (*part, item) {
            (Part::Subject, Item::Word(_)) => (Part::In, Role::Plain),
            (Part::Subject | Part::In | Part::Patterns, Item::Newline)
            | (Part::Patterns, Item::NextArm) => (*part, Role::Plain),
            (Part::In, Item::Word(Some(word @ ("in" | "{")))) => {
                *brace = word == "{";
                (Part::Patterns, Role::Plain)
            }
            (Part::Patterns, Item::Word(Some(word)))
                if word == if *brace { "}" } else { "esac" } =>
            {
                self.open.pop();
                self.at = At::Command;
                return Some(Role::Plain);
            }
            (Part::Patterns, Item::Open) => (pattern(0, true, false), Role::Pattern),
            (Part::Patterns, Item::Word(_)) => (pattern(0, false, true), Role::Pattern),
            (Part::Patterns, Item::Redirect { .. }) => (pattern(0, false, false), Role::Pattern),
            (Part::Pattern { nested, led, word }, Item::Word(_)) if !word => {
                (pattern(nested, led, true), Role::Pattern)
            }
            (Part::Pattern { nested, led, .. }, Item::Bar | Item::Redirect { .. }) => {
                (pattern(nested, led, false), Role::Pattern)
            }
            (Part::Pattern { nested, led, .. }, Item::Open) => {
                (pattern(nested + 1, led, false), Role::Pattern)
            }
            (Part::Pattern { nested, led, .. }, Item::Close) if nested > 0 => {
                (pattern(nested - 1, led, false), Role::Pattern)
            }
            (Part::Pattern { led, .. }, Item::Close) => {
                self.at = At::Command;
                (Part::Body { led }, Role::Arm)
            }
            _ => return None,
        };
        *part = next;
        Some(role)
    }

    fn word(&mut self, text: Option<&str>) -> Role {
        if std::mem::take(&mut self.target) {
            return Role::Plain;
        }
        let at = std::mem::replace(&mut self.at, At::Words);
        let Some(text) = text else {
            if at == At::Named {
                self.at = At::Command;
            }
            return Role::Plain;
        };
        match text {
            // zsh's short forms put a body right after these, wherever they
            // stand (`if [[ … ]] {` · `while (( … )) cmd`).
            "{" => {
                self.open.push(Frame::Group);
                self.at = At::Command;
            }
            "]]" | "((" => self.at = At::Command,
            _ if at == At::Words => {}
            "}" => {
                self.at = At::Command;
                if !self.close_to(|frame| *frame == Frame::Group, true) {
                    return Role::Unopened;
                }
            }
            "fi" | "done" => {
                self.close_to(|frame| *frame == Frame::Block, true);
                self.at = At::Command;
            }
            "esac" => {
                self.close_to(|frame| matches!(frame, Frame::Case { .. }), true);
                self.at = At::Command;
            }
            "case" if self.cases == Cases::Read => self.open.push(Frame::Case {
                brace: false,
                part: Part::Subject,
            }),
            "if" | "while" | "until" => {
                self.open.push(Frame::Block);
                self.at = At::Command;
            }
            "for" | "select" => self.open.push(Frame::Block),
            "then" | "do" | "else" | "elif" | "!" => self.at = At::Command,
            "time" => self.at = At::Timed,
            "coproc" | "repeat" | "function" => self.at = At::Named,
            _ if at == At::Named => self.at = At::Command,
            _ if at == At::Timed && text.starts_with('-') => self.at = At::Timed,
            _ => {}
        }
        Role::Plain
    }

    /// Close the blocks down to the last one `found` names, that one too
    /// when `itself`. A paren or a `case` holds what is open around it.
    fn close_to(&mut self, found: impl Fn(&Frame) -> bool, itself: bool) -> bool {
        for at in (0..self.open.len()).rev() {
            let frame = self.open[at];
            if found(&frame) {
                self.open.truncate(if itself { at } else { at + 1 });
                return true;
            }
            if matches!(frame, Frame::Paren | Frame::Case { .. }) {
                return false;
            }
        }
        false
    }

    fn close(&mut self) -> Role {
        self.target = false;
        self.at = At::Command;
        let holds = |frame: &Frame| matches!(frame, Frame::Paren | Frame::Case { .. });
        let Some(at) = self.open.iter().rposition(holds) else {
            return Role::Unopened;
        };
        match self.open[at] {
            Frame::Paren => {
                self.open.truncate(at);
                Role::Plain
            }
            Frame::Case {
                part: Part::Body { led: true },
                ..
            } => {
                self.open.truncate(at + 1);
                Role::Arm
            }
            _ => Role::Unopened,
        }
    }
}

fn pattern(nested: usize, led: bool, word: bool) -> Part {
    Part::Pattern { nested, led, word }
}
