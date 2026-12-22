// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! How deep a JSON text or a jq value nests, measured without recursion, and the depth every jq
//! evaluation of the engine holds its JSON to.
//!
//! `serde_json`, which reads every other JSON value of a run, reads 127 levels
//! ([`MAX_JSON_DEPTH`]) and refuses one more. jaq's reader and writer take a value of any depth,
//! so each evaluation holds jaq's JSON to the same depth where a value crosses between text and
//! jq:
//!
//! - `fromjson`, as [`natives`] installs it, measures its text before jaq's reader reads it and
//!   refuses a deeper one with a jq error `try` catches. Otherwise it is jaq's own `fromjson`:
//!   the same lazy stream with the same errors, ended at its first error.
//! - [`check_input`] measures the input text an evaluation reads.
//! - [`render`] measures the value a program emitted, then writes it.
//! - [`render_error`] measures the message of an error as it is written, and stops the writing
//!   past the bound: jaq keeps the value an error carries private.

use std::fmt::{self, Write as _};

use jaq_core::native::{Fun, bome, run, v};
use jaq_core::{Error, Exn};
use jaq_json::Val;

use super::Guarded;

/// The most levels of arrays and objects a JSON text or a jq value nests in an evaluation:
/// `serde_json`'s default, the depth every other JSON value of a run is read to.
pub(crate) const MAX_JSON_DEPTH: usize = 127;

/// What nested deeper than 127 levels, the depth `serde_json` reads, refused before jaq recursed
/// on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TooNested {
    /// The input an evaluation was given.
    Input,
    /// The value a program emitted.
    Output,
    /// The value a program's error carries.
    Error,
}

impl fmt::Display for TooNested {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, repair) = match self {
            Self::Input => (
                "the input nests arrays and objects",
                ": pass a flatter value",
            ),
            Self::Output => (
                "the output nests arrays and objects",
                ": return a flatter value",
            ),
            Self::Error => ("the error carries a value nested", ""),
        };
        write!(
            f,
            "{what} deeper than {MAX_JSON_DEPTH} levels (the depth JSON is read to){repair}"
        )
    }
}

impl std::error::Error for TooNested {}

/// jaq's natives as every jq evaluation of the engine installs them: those the capability policy
/// admits ([`nika_cap::install_jq_native`]), with `fromjson`, when it admits it, held to 127
/// levels, and the engine's own ([`nika_cap::JQ_ENGINE_NATIVES`]).
pub fn natives() -> impl Iterator<Item = Fun<Guarded>> {
    natives_under(nika_cap::install_jq_native)
}

/// jaq's natives as `admits` installs them, with `fromjson`, when `admits` admits it, held to
/// [`MAX_JSON_DEPTH`], and the three regex natives on the `regex` crate with Unicode on (#2338)
/// in place of jaq-std's ASCII ones, then the native `delpaths` and `del` call (#2434).
fn natives_under(admits: fn(&str) -> bool) -> impl Iterator<Item = Fun<Guarded>> {
    let replaced = super::unicode_regex::NAMES;
    jaq_core::funs()
        .chain(jaq_std::funs())
        .chain(jaq_json::funs())
        .filter(move |f| admits(f.0) && f.0 != "fromjson" && !replaced.contains(&f.0))
        .chain(admits("fromjson").then(fromjson))
        .chain(
            super::unicode_regex::natives()
                .into_iter()
                .chain(super::deletion::natives())
                .filter(move |f| admits(f.0)),
        )
}

/// What `fromjson` says of a text nested deeper than [`MAX_JSON_DEPTH`] levels.
fn text_too_deep() -> Error<Val> {
    Error::str(format_args!(
        "cannot parse JSON nested deeper than {MAX_JSON_DEPTH} levels"
    ))
}

/// jaq's `fromjson`, refusing a text nested deeper than [`MAX_JSON_DEPTH`] levels before jaq's
/// reader recurses on it, with a jq error `try` catches. The stream ends at its first error,
/// where jaq's repeats it: no consumer reads past an error, and the reader reads nothing the
/// measure did not.
fn fromjson() -> Fun<Guarded> {
    run(("fromjson", v(0), |cv| {
        let text = match cv.1.try_as_utf8_bytes_owned() {
            Ok(text) => text,
            Err(error) => return bome(Err(error)),
        };
        if nesting(&text) > MAX_JSON_DEPTH {
            return bome(Err(text_too_deep()));
        }
        let input = cv.1;
        let fail = move |read: Result<Val, jaq_json::read::Error>| {
            read.map_err(|e| Error::str(format_args!("cannot parse {input} as JSON: {e}")))
        };
        let values = jaq_json::bytes_valrs(text, |text| {
            Box::new(jaq_json::read::parse_many(text).map(fail))
        });
        let mut failed = false;
        Box::new(
            values
                .take_while(move |read| !std::mem::replace(&mut failed, read.is_err()))
                .map(|read| read.map_err(Exn::from)),
        )
    }))
}

/// Whether the JSON text an evaluation reads as its input nests within 127 levels, the depth
/// `serde_json` reads, measured before jaq's reader recurses on it.
///
/// # Errors
///
/// [`TooNested::Input`] when it nests deeper.
pub fn check_input(text: &[u8]) -> Result<(), TooNested> {
    if nesting(text) > MAX_JSON_DEPTH {
        Err(TooNested::Input)
    } else {
        Ok(())
    }
}

/// `value` written as JSON text, once a walk without recursion found it nests within 127
/// levels, the depth `serde_json` reads: jaq writes it by recursion.
///
/// # Errors
///
/// [`TooNested::Output`] when it nests deeper.
pub fn render(value: &Val) -> Result<String, TooNested> {
    let container = |value: &&Val| matches!(value, Val::Arr(_) | Val::Obj(_));
    let mut todo = vec![(value, 0_usize)];
    while let Some((value, depth)) = todo.pop() {
        match value {
            Val::Arr(_) | Val::Obj(_) if depth >= MAX_JSON_DEPTH => {
                return Err(TooNested::Output);
            }
            Val::Arr(items) => {
                todo.extend(items.iter().filter(container).map(|item| (item, depth + 1)));
            }
            Val::Obj(entries) => todo.extend(
                entries
                    .iter()
                    .flat_map(|(key, item)| [key, item])
                    .filter(container)
                    .map(|part| (part, depth + 1)),
            ),
            _ => {}
        }
    }
    Ok(value.to_string())
}

/// The message of `error` as jaq writes it, stopped once the text written nests deeper than
/// 127 levels, the depth `serde_json` reads. jaq writes the value an error carries a level at
/// a time, each after its opening bracket, and quotes every string it holds, so the writing
/// stops at the bound; the words jaq puts around the value hold no quote.
///
/// # Errors
///
/// [`TooNested::Error`] when the message nests deeper.
pub fn render_error(error: &Error<Val>) -> Result<String, TooNested> {
    let mut text = Measured::default();
    write!(text, "{error}").map_err(|_| TooNested::Error)?;
    Ok(text.text)
}

/// A text that measures how deep it nests as it is written, and refuses the write that takes it
/// past [`MAX_JSON_DEPTH`] levels.
#[derive(Default)]
struct Measured {
    text: String,
    nesting: Nesting,
}

impl fmt::Write for Measured {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        self.nesting.read(part.as_bytes(), false);
        if self.nesting.deepest > MAX_JSON_DEPTH {
            return Err(fmt::Error);
        }
        self.text.push_str(part);
        Ok(())
    }
}

/// How deep `text` nests arrays and objects as jaq's reader reads it: the brackets outside a
/// string (a text or a byte string, its escapes included) and outside a `#` comment. Up to the
/// reader's first error it reads every byte as this does, so it never recurses deeper than this.
pub(super) fn nesting(text: &[u8]) -> usize {
    let mut nesting = Nesting::default();
    nesting.read(text, true);
    nesting.deepest
}

/// Where a reading of JSON text stands: inside a value, a string, an escape or a comment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum At {
    #[default]
    Value,
    Str,
    Escape,
    Comment,
}

/// The brackets a reading of JSON text holds open, the most it held, and where it stands.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Nesting {
    /// The arrays and objects open where the reading stands.
    pub(super) depth: usize,
    /// The most that were open at once.
    pub(super) deepest: usize,
    at: At,
}

impl Nesting {
    /// Read `bytes` on from where the reading stands, `#` opening a comment when `comments`
    /// holds (jaq's reader skips one to the end of its line; jaq writes none).
    pub(super) fn read(&mut self, mut bytes: &[u8], comments: bool) {
        loop {
            let next = match self.at {
                At::Value => bytes.iter().position(|&byte| {
                    matches!(byte, b'"' | b'[' | b']' | b'{' | b'}') || (comments && byte == b'#')
                }),
                At::Str => bytes.iter().position(|&byte| matches!(byte, b'"' | b'\\')),
                At::Escape => Some(0),
                At::Comment => bytes.iter().position(|&byte| byte == b'\n'),
            };
            let Some((&byte, rest)) = next.and_then(|at| bytes.get(at..)?.split_first()) else {
                return;
            };
            bytes = rest;
            self.at = match (self.at, byte) {
                (At::Value, b'[' | b'{') => {
                    self.depth += 1;
                    self.deepest = self.deepest.max(self.depth);
                    At::Value
                }
                (At::Value, b']' | b'}') => {
                    self.depth = self.depth.saturating_sub(1);
                    At::Value
                }
                (At::Value, b'"') | (At::Escape, _) => At::Str,
                (At::Value, _) => At::Comment,
                (At::Str, b'\\') => At::Escape,
                (At::Str | At::Comment, _) => At::Value,
            };
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
