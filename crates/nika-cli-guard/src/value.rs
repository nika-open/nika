// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the line itself says a variable holds: `NAME=value` with a value
//! the line writes out, `NAME=(words …)`, and the words of a `for NAME in
//! …`. A command word or a shell's script that reads such a variable is
//! judged again with the value in its place.
//!
//! A value may add a refusal and never takes one away. Which value a
//! variable holds when the shell reads it is the shell's to know: a sourced
//! file, a `read`, a `trap` or a list in the background may change it, and
//! zsh does not split it as bash does.
//!
//! What a function of the line runs of the words it is called with
//! ([`Runs`]) is known here too.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::count::{ONE_READING, too_long};
use super::flow::Cases;
use super::lex::{Read, Seg, Tok, lex, strip_redirects};
use super::unread::{text_of, unread};
use super::{Verdict, assigned_name};

/// The values one word is tried with. Past them it is refused where one of
/// them could name a run ([`too_many`]).
const MAX_VALUES: usize = 16;

/// The bytes all the values of a line may take, copies and readings counted.
/// Past them a word that reads one asks for more than the guard gives a line
/// ([`too_long`]).
const MAX_HELD: usize = 1024 * 1024;

/// What a variable holds.
#[derive(Debug, Clone)]
enum Value {
    Text(String),
    Items(Vec<Tok>),
}

impl Value {
    fn size(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Items(items) => items
                .iter()
                .map(|item| item.text.len() + size_of::<Tok>())
                .sum(),
        }
    }

    /// This value with another added to its end.
    fn then(self, more: Self) -> Self {
        match (self, more) {
            (Self::Text(first), Self::Text(more)) => Self::Text(first + &more),
            (Self::Items(mut first), Self::Items(more)) => {
                first.extend(more);
                Self::Items(first)
            }
            (_, more) => more,
        }
    }
}

/// One text the guard reads: the line, a substitution in it, or a script.
#[derive(Debug)]
struct Level {
    vars: BTreeMap<String, Vec<Value>>,
    /// The segment being judged.
    at: usize,
    /// The functions the text defines, each with the segment that opens it.
    functions: Vec<(usize, String)>,
    /// What those that run their words run of them.
    runs: BTreeMap<String, Runs>,
}

/// What a function runs of the words it is called with.
#[derive(Debug, Default)]
pub(super) struct Runs {
    /// All of them are a command (`f() { "$@"; }`).
    pub(super) all: bool,
    /// Which ones are texts a shell reads (`f() { bash -c "$1"; }`).
    pub(super) texts: BTreeSet<usize>,
}

#[derive(Debug, Default)]
struct Levels {
    open: Vec<Level>,
    /// The names being read with their values: a value that names its own
    /// variable (`c=("${c[@]}" x)`) is read once.
    busy: BTreeSet<String>,
    /// The bytes of values so far ([`MAX_HELD`]).
    held: usize,
}

impl Levels {
    fn holds(&mut self, size: usize) -> bool {
        self.held = self.held.saturating_add(size);
        self.held <= MAX_HELD
    }
}

thread_local! {
    static LEVELS: RefCell<Levels> = RefCell::default();
}

/// A new line: no variable is known.
pub(super) fn start() {
    LEVELS.set(Levels::default());
}

/// A text being read, until it is dropped.
pub(super) struct Scope;

impl Drop for Scope {
    fn drop(&mut self) {
        LEVELS.with_borrow_mut(|levels| levels.open.pop());
    }
}

/// Read what the segments of a text assign.
pub(super) fn open(segs: &[Seg]) -> Scope {
    let functions = segs.iter().enumerate();
    let mut level = Level {
        vars: BTreeMap::new(),
        at: 0,
        functions: functions
            .filter_map(|(at, seg)| Some((at, defined(seg)?.to_ascii_lowercase())))
            .collect(),
        runs: BTreeMap::new(),
    };
    LEVELS.with_borrow_mut(|levels| {
        for (name, adds, value) in segs.iter().flat_map(assigned) {
            let known = level.vars.entry(name).or_default();
            // `NAME+=…` adds to the value before it.
            let before = known.last().filter(|_| adds);
            if !levels.holds(value.size() + before.map_or(0, Value::size)) {
                break;
            }
            let value = match before {
                Some(before) => before.clone().then(value),
                None => value,
            };
            known.push(value);
        }
        levels.open.push(level);
    });
    Scope
}

/// The segment `at` is being judged.
pub(super) fn at(segment: usize) {
    LEVELS.with_borrow_mut(|levels| {
        if let Some(level) = levels.open.last_mut() {
            level.at = segment;
        }
    });
}

/// The function a segment opens (`f() …` · `function f …`).
fn defined(seg: &Seg) -> Option<&str> {
    let named = seg
        .toks
        .windows(3)
        .find(|w| w[0].op.is_none() && super::is_paren(&w[1], "(") && super::is_paren(&w[2], ")"));
    let word = named.map(|w| &w[0]).or_else(|| {
        let at = seg.toks.iter().position(|t| t.text == "function")?;
        seg.toks.get(at + 1)
    })?;
    Some(&word.text)
}

/// A command word that is what the function around it is called with: all of
/// it (`"$@"`), or one word (`$1`), which a shell reads as a text.
pub(super) fn runs_its_words(word: &Tok) {
    let name = word.text.trim_start_matches('$').trim_start_matches('{');
    if name.len() == word.text.len() {
        return;
    }
    let all = name.starts_with(['@', '*']);
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    let one = name[..digits]
        .parse::<usize>()
        .ok()
        .filter(|n| (1..100).contains(n));
    if !all && one.is_none() {
        return;
    }
    LEVELS.with_borrow_mut(|levels| {
        for level in &mut levels.open {
            let opened = level.functions.partition_point(|(at, _)| *at <= level.at);
            if let Some((_, name)) = level.functions[..opened].last() {
                let runs = level.runs.entry(name.clone()).or_default();
                runs.all |= all;
                runs.texts.extend(one);
            }
        }
    });
}

/// What a call of `name` (in lower case) runs of its own words, where the
/// line defines it.
pub(super) fn run_by(name: &str) -> Runs {
    let mut runs = Runs::default();
    LEVELS.with_borrow(|levels| {
        for known in levels.open.iter().filter_map(|level| level.runs.get(name)) {
            runs.all |= known.all;
            runs.texts.extend(&known.texts);
        }
    });
    runs
}

/// The variables a segment assigns in plain sight, and whether each value
/// is added to the one before it.
fn assigned(seg: &Seg) -> Vec<(String, bool, Value)> {
    let words = strip_redirects(&seg.toks);
    if let [first, name, sep, items @ ..] = words.as_slice()
        && matches!(first.text.as_str(), "for" | "select")
        && sep.text == "in"
        && !name.dynamic
    {
        return items
            .iter()
            .filter(|item| literal(item))
            .map(|item| (name.text.clone(), false, Value::Text(item.text.clone())))
            .collect();
    }
    words
        .iter()
        .filter_map(|word| {
            let (name, value) = word.text.split_once('=')?;
            let (name, adds) = name.strip_suffix('+').map_or((name, false), |n| (n, true));
            if word.op.is_some() || assigned_name(&word.text) != Some(name) {
                return None;
            }
            if word.items {
                let body = value.strip_prefix('(')?.strip_suffix(')')?;
                let mut items = lex(body, Cases::Read);
                items.retain(|item| item.op.is_none());
                Some((format!("{name}[@]"), adds, Value::Items(items)))
            } else {
                literal(word).then(|| (name.to_owned(), adds, Value::Text(value.to_owned())))
            }
        })
        .collect()
}

/// Whether the text of a word is what the shell makes of it.
fn literal(word: &Tok) -> bool {
    word.op.is_none() && !word.dynamic && !word.opaque && !word.brace
}

fn too_many() -> Verdict {
    Verdict::Unavailable(unread(
        "a variable of this command takes more values than the guard tries",
        "give it fewer values, or write the command without the variable",
    ))
}

/// The words a word makes with each value the line gives its variables, when
/// its every expansion is one of them; none for any other word, nor for one
/// with more values than the guard tries when no text they make is one that
/// `may_run`. A refusal when one is, or when they are more than it reads.
pub(super) fn readings(
    word: &Tok,
    may_run: impl Fn(&str) -> bool,
) -> Result<Vec<Vec<Tok>>, Verdict> {
    /// What [`MAX_HELD`] leaves room for.
    const MOST: usize = MAX_HELD / ONE_READING;
    let names: Option<Vec<&String>> = word.reads.iter().map(|read| read.name.as_ref()).collect();
    let Some(names) = names.filter(|names| !names.is_empty() && !word.opaque) else {
        return Ok(Vec::new());
    };
    LEVELS.with_borrow_mut(|levels| {
        // The budget ran out before every value was read.
        if levels.held > MAX_HELD {
            return Err(too_long());
        }
        let mut found: Vec<Vec<&Value>> = Vec::with_capacity(names.len());
        let (mut tries, mut size) = (1_usize, 0_usize);
        for (name, read) in names.iter().zip(&word.reads) {
            let known = levels.open.iter().rev();
            let values: Vec<&Value> = known
                .filter(|_| !levels.busy.contains(*name))
                .filter_map(|level| level.vars.get(*name))
                .flatten()
                .take(if tries > MOST { 1 } else { MOST + 1 })
                .collect();
            // An array fills a word of its own only.
            let whole = read.start == 0 && read.end == word.text.len();
            let items = |value: &&Value| matches!(value, Value::Items(_));
            if values.is_empty() || (!whole && values.iter().any(items)) {
                return Ok(Vec::new());
            }
            tries = tries.saturating_mul(values.len());
            let longest = values.iter().map(|value| value.size()).max();
            size = size.saturating_add(longest.unwrap_or_default());
            found.push(values);
        }
        let one = size.saturating_add(word.text.len() + ONE_READING);
        let size = one.saturating_mul(tries);
        levels.held = levels.held.saturating_add(size);
        let few = tries <= MAX_VALUES;
        if levels.held > MAX_HELD {
            return Err(if few { too_long() } else { too_many() });
        }
        let nth = |mut n: usize| {
            let pick = found.iter().map(|values| {
                let value = values[n % values.len()];
                n /= values.len();
                value
            });
            written_out(word, pick)
        };
        if few {
            Ok((0..tries).map(nth).collect())
        } else if (0..tries).any(|n| may_run(&text_of(&nth(n)))) {
            Err(too_many())
        } else {
            Ok(Vec::new())
        }
    })
}

/// The words `word` makes with `values` in place of its reads: a value
/// outside quotes splits on its blanks.
fn written_out<'a>(word: &Tok, values: impl Iterator<Item = &'a Value>) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    let mut open: Option<String> = None;
    let mut texts = true;
    let flush = |open: &mut Option<String>, out: &mut Vec<Tok>| {
        out.extend(open.take().map(Tok::plain));
    };
    let blank = |c: char| matches!(c, ' ' | '\t' | '\n');
    let mut from = 0;
    for (read, value) in word.reads.iter().zip(values) {
        let Read {
            start, end, bare, ..
        } = read;
        let before = &word.text[from..*start];
        if !before.is_empty() {
            open.get_or_insert_default().push_str(before);
        }
        from = *end;
        match value {
            Value::Items(items) => {
                texts = false;
                flush(&mut open, &mut out);
                out.extend(items.iter().cloned());
            }
            Value::Text(text) if !bare => open.get_or_insert_default().push_str(text),
            Value::Text(text) => {
                for (k, part) in text.split(blank).enumerate() {
                    if k > 0 {
                        flush(&mut open, &mut out);
                    }
                    if !part.is_empty() {
                        open.get_or_insert_default().push_str(part);
                    }
                }
            }
        }
    }
    let rest = &word.text[from..];
    if !rest.is_empty() {
        open.get_or_insert_default().push_str(rest);
    }
    flush(&mut open, &mut out);
    // A quoted word of texts alone is a word all the same.
    if out.is_empty() && word.quoted && texts {
        out.push(Tok::plain(String::new()));
    }
    out
}

/// Judge with the values of a `word`'s variables in place, those variables
/// left alone meanwhile.
pub(super) fn with_values<T>(word: &Tok, judge: impl FnOnce() -> T) -> T {
    let names = word.reads.iter().filter_map(|read| read.name.as_ref());
    let added: Vec<&String> = LEVELS.with_borrow_mut(|levels| {
        names
            .filter(|name| levels.busy.insert((*name).clone()))
            .collect()
    });
    let verdict = judge();
    LEVELS.with_borrow_mut(|levels| {
        for name in added {
            levels.busy.remove(name);
        }
    });
    verdict
}
