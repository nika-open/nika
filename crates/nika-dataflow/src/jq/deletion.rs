// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `_del` and `_delpaths`, the natives under jq's `del` and `delpaths` (#2434): every path is read
//! on the value itself, then all the entries they name go at once.
//!
//! jaq defines `del(f)` as `f |= empty`. That deletes one entry after the other, each counted
//! after the one before is gone (`del(.[0, 1])` took the first and the third), and it writes a
//! null at every place `f` looks at and finds nothing. The order here is that of jq 1.7.1: the
//! paths are sorted; at each level, what goes inside an entry goes first, then the entries that
//! go whole go together. The entries left keep their order, whatever their number. A path to no
//! entry deletes nothing.
//!
//! A key of the wrong kind is an error, as in jq: a name on an array, or a path that goes on
//! after a number on an object. One case is looser. jaq reads an object by a number as null, so
//! `.[0]?` has the path `[0]` there, where jq gives none; `.[0]` has the same one, where jq
//! fails. Nothing tells the two apart here: a last key that is no name deletes nothing, and
//! `del` refuses it when jaq's own fails on the whole program.
//!
//! One pass per level, whatever the number of paths, and in place when the value has no other
//! holder: `reduce … del(.[$k])` does not copy the object at each step.
//! It moves up the keys after the one that goes, which is the price of their order: one call per
//! key, first to last, costs the square of the keys, and one call for all of them one pass.

use std::borrow::Cow;
use std::iter;
use std::ops::Range;

use jaq_core::native::{Fun, run, unary, v};
use jaq_core::path::Opt;
use jaq_core::{Bind, Cv, Error, Exn, ValR, ValT as _, ValX, ValXs};
use jaq_json::{Map, Rc, Val};
use jaq_std::ValT as _;

use super::Guarded;

/// The natives this module gives, under the names [`nika_cap::JQ_ENGINE_NATIVES`] tells the
/// checker.
pub(super) fn natives() -> [Fun<Guarded>; 2] {
    let filter = [Bind::Fun(())].into();
    [
        run(("_del", filter, |cv| Box::new(iter::once(del(cv))))),
        run(("_delpaths", v(1), |cv| {
            unary(cv, |value, paths| delpaths(value, &paths))
        })),
    ]
}

/// `del(f)`: the value without the entries `f` has a path to.
///
/// Two readings of jaq are not those of jq, and `f |= empty`, its own `del`, is asked then.
///
/// - A last key that is no name, on an object: `.tags[0]` where `tags` is an object is an error
///   in jq, `.tags[0]?` is not, and both have that path here. When jaq fails, on whatever the
///   program holds, this fails too, before the other paths delete anything.
/// - A slice of a null, null in jq and an error in jaq's walk of the paths of `.tags?[1:]`, though
///   its `del` passes over it. The two have to agree: what the other paths delete, and what jaq
///   deletes. The error stands when they do not, as when a condition read that slice
///   (`select(.tags[1:] == null)`).
fn del(mut cv: Cv<'_, Guarded>) -> ValX<'_, Val> {
    let (filter, context) = cv.0.pop_fun();
    let value = cv.1;
    let slice_of_null = Val::Null.range(None..None).err();
    let (mut keys, mut stopped) = (Vec::new(), None);
    let start = (value.clone(), <_ as Default>::default());
    for found in filter.paths((context.clone(), start)) {
        match found.map_err(Exn::get_err) {
            Ok((_, path)) => {
                let mut path: Vec<Val> = path.iter().cloned().collect();
                path.reverse();
                keys.push(spelled(Cow::Owned(path)));
            }
            Err(Ok(error)) if Some(&error) == slice_of_null.as_ref() => stopped = Some(error),
            Err(Ok(error)) => return Err(error.into()),
            Err(Err(exception)) => return Err(exception),
        }
    }
    let stray = keys.iter().find_map(|path| astray(&value, path));
    if stray.is_none() && stopped.is_none() {
        return delete(value, keys).map_err(Exn::from);
    }
    let nothing = |_: Val| -> ValXs<'_, Val> { Box::new(iter::empty()) };
    let jaq = (filter.update((context, value.clone()), Box::new(nothing))).next();
    if let (Some(key), Some(Err(_))) = (stray, &jaq) {
        return Err(wrong_key(key, OBJECT).into());
    }
    let left = delete(value, keys)?;
    match (stopped, jaq) {
        (None, _) => Ok(left),
        (Some(_), Some(Ok(same))) if same == left => Ok(left),
        (Some(error), _) => Err(error.into()),
    }
}

/// The last key of `path`, when it is no name and is read on an object of `value`.
fn astray<'a>(value: &Val, path: &'a [Val]) -> Option<&'a Val> {
    let (last, before) = path.split_last()?;
    if matches!(last, Val::TStr(_) | Val::BStr(_)) {
        return None;
    }
    // What the keys read so far: an entry, or after a slice, some entries of an array.
    let (mut entry, mut part) = (value, None);
    for key in before {
        let array = match (part.take(), entry) {
            (Some(part), _) => part,
            (None, Val::Arr(array)) => array.as_slice(),
            (None, Val::Obj(object)) => {
                entry = object.get(key)?;
                continue;
            }
            _ => return None,
        };
        let read = array.get(place(key, array.len()).ok()?)?;
        if matches!(key, Val::Obj(_)) {
            part = Some(read);
        } else {
            entry = read.first()?;
        }
    }
    (part.is_none() && matches!(entry, Val::Obj(_))).then_some(last)
}

/// `delpaths($paths)`: the value without the entries at `paths`.
fn delpaths(value: Val, paths: &Val) -> ValR<Val> {
    let Val::Arr(paths) = paths else {
        return Err(Error::str("the paths to delete are not an array of paths"));
    };
    let mut keys = Vec::with_capacity(paths.len());
    for path in paths.iter() {
        let Val::Arr(path) = path else {
            return Err(Error::str(format_args!(
                "a path to delete is an array of keys, not {}",
                kind(path)
            )));
        };
        keys.push(spelled(Cow::Borrowed(path)));
    }
    delete(value, keys)
}

/// `value` without the entries at `keys`.
fn delete(mut value: Val, mut keys: Vec<Cow<'_, [Val]>>) -> ValR<Val> {
    keys.sort_unstable();
    match keys.first() {
        None => Ok(value),
        // The value itself is no entry: jq answers null, whatever the other paths are.
        Some(path) if path.is_empty() => Ok(Val::Null),
        Some(_) => {
            without(&mut value, &keys, 0)?;
            Ok(value)
        }
    }
}

/// A path as jq writes it, which is what it is sorted by: a slice has both its ends, null for
/// an open one. `.[5:]` is `{"start":5,"end":null}` in jq and `{"start":5}` in jaq.
fn spelled(path: Cow<'_, [Val]>) -> Cow<'_, [Val]> {
    if !path.iter().any(|key| matches!(key, Val::Obj(_))) {
        return path;
    }
    let mut path = path.into_owned();
    for key in &mut path {
        if let Val::Obj(slice) = key {
            let slice = Rc::make_mut(slice);
            for end in ["start", "end"] {
                slice.entry(Val::from(end.to_owned())).or_default();
            }
        }
    }
    Cow::Owned(path)
}

/// Take the entries at `paths` out of `value`: sorted, all alike before `at` and longer than it.
/// The value stays with the caller, so that a stop on a deep one drops it from its top.
fn without(value: &mut Val, paths: Group<'_>, at: usize) -> Result<(), Error<Val>> {
    super::guard::check_stack();
    match value {
        Val::Null => Ok(()),
        Val::Obj(object) => names(Rc::make_mut(object), paths, at),
        Val::Arr(array) => places(Rc::make_mut(array), paths, at),
        Val::TStr(_) | Val::BStr(_) => {
            *value = part_of_text(std::mem::take(value), paths, at)?;
            Ok(())
        }
        other => Err(Error::str(format_args!(
            "cannot delete an entry of {}",
            kind(other)
        ))),
    }
}

/// The paths that share their key at `at`, and that key. The first of them is the shortest.
fn groups(paths: Group<'_>, at: usize) -> impl Iterator<Item = (&Val, Group<'_>)> {
    paths
        .chunk_by(move |one, next| one[at] == next[at])
        .map(move |group| (&group[0][at], group))
}

/// Paths that go through one entry.
type Group<'a> = &'a [Cow<'a, [Val]>];

/// Whether the entry the group goes through goes whole: one of its paths ends there.
fn whole(group: Group<'_>, at: usize) -> bool {
    group[0].len() == at + 1
}

/// Delete from an object.
fn names(object: &mut Map, paths: Group<'_>, at: usize) -> Result<(), Error<Val>> {
    let mut gone = Vec::new();
    for (key, group) in groups(paths, at) {
        match object.get_mut(key) {
            Some(_) if whole(group, at) => gone.push(key),
            Some(entry) => without(entry, group, at + 1)?,
            None if matches!(key, Val::TStr(_) | Val::BStr(_)) => {}
            // `.[0]?` ends here. A path that goes on was written for an array.
            None if group.iter().all(|path| path.len() == at + 1) => {}
            None => return Err(wrong_key(key, OBJECT)),
        }
    }
    if let [key] = gone.as_slice() {
        // What one pass gives, without reading the entries before it.
        object.shift_remove(*key);
    } else if !gone.is_empty() {
        object.retain(|key, _| gone.binary_search(&key).is_err());
    }
    Ok(())
}

/// Delete from an array.
fn places(array: &mut Vec<Val>, paths: Group<'_>, at: usize) -> Result<(), Error<Val>> {
    let mut gone = Vec::new();
    for (key, group) in groups(paths, at) {
        let place = place(key, array.len())?;
        if whole(group, at) {
            gone.push(key);
        } else if matches!(key, Val::Obj(_)) {
            let start = place.start;
            let mut part = Val::Arr(Rc::new(array.drain(place).collect()));
            without(&mut part, group, at + 1)?;
            if let Val::Arr(part) = part {
                array.splice(start..start, Rc::unwrap_or_clone(part));
            }
        } else if let Some(entry) = array.get_mut(place).and_then(<[Val]>::first_mut) {
            without(entry, group, at + 1)?;
        }
    }
    // Read once every change inside the entries is made, as jq does: a slice may be shorter now.
    let mut spans = Vec::with_capacity(gone.len());
    for key in gone {
        spans.push(place(key, array.len())?);
    }
    spans.retain(|span| !span.is_empty());
    spans.sort_unstable_by_key(|span| span.start);
    if let [span] = spans.as_slice() {
        array.drain(span.clone());
    } else if !spans.is_empty() {
        let mut spans = spans.into_iter().peekable();
        let mut index = 0;
        array.retain(|_| {
            while spans.next_if(|span| span.end <= index).is_some() {}
            let kept = spans.peek().is_none_or(|span| index < span.start);
            index += 1;
            kept
        });
    }
    Ok(())
}

/// The places an index or a slice names in an array of `len` entries, counted from its start:
/// none when it names an entry the array does not have.
fn place(key: &Val, len: usize) -> Result<Range<usize>, Error<Val>> {
    let from_end = |index: isize| {
        if index < 0 {
            len.checked_sub(index.unsigned_abs())
        } else {
            usize::try_from(index).ok()
        }
    };
    if let Val::Obj(slice) = key {
        let bound = |name: &str, open: usize| -> Result<usize, Error<Val>> {
            match slice.get(&Val::from(name.to_owned())) {
                None | Some(Val::Null) => Ok(open),
                Some(end) => end
                    .as_isize()
                    .map(|end| from_end(end).unwrap_or(0).min(len))
                    .ok_or_else(|| Error::str("the ends of a slice are whole numbers")),
            }
        };
        let (start, end) = (bound("start", 0)?, bound("end", len)?);
        return Ok(start..end.max(start));
    }
    let index = key
        .as_isize()
        .ok_or_else(|| wrong_key(key, "an array, whose keys are whole numbers"))?;
    Ok(from_end(index)
        .filter(|at| *at < len)
        .map_or(0..0, |at| at..at + 1))
}

/// Delete one slice of a text, which jaq reads and jq refuses.
fn part_of_text(text: Val, paths: Group<'_>, at: usize) -> ValR<Val> {
    let mut slices = groups(paths, at);
    let (Some((Val::Obj(slice), group)), None) = (slices.next(), slices.next()) else {
        return Err(Error::str("cannot delete an entry of a text"));
    };
    let bound = |name: &str| slice.get(&Val::from(name.to_owned()));
    text.map_range(bound("start")..bound("end"), Opt::Essential, |part| {
        let rest = (!whole(group, at)).then(|| {
            let mut part = part;
            without(&mut part, group, at + 1).map_err(Exn::from)?;
            Ok(part)
        });
        rest.into_iter()
    })
    .map_err(|exception| {
        exception
            .get_err()
            .unwrap_or_else(|_| Error::str("cannot delete a slice of this text"))
    })
}

/// What a key of the wrong kind was read on, most often: in the words of [`wrong_key`], with the
/// way to pass over it.
const OBJECT: &str = "an object, whose keys are names: `arrays | .[0]` reads the arrays alone";

/// A key of the wrong kind for what it is read on. A name is not repeated: it may come from data.
fn wrong_key(key: &Val, value: &str) -> Error<Val> {
    Error::str(format_args!("cannot delete by {} from {value}", kind(key)))
}

/// What a value is, in the words of a message.
fn kind(value: &Val) -> &'static str {
    match value {
        Val::Null => "null",
        Val::Bool(_) => "a boolean",
        Val::Num(_) => "a number",
        Val::BStr(_) | Val::TStr(_) => "a text",
        Val::Arr(_) => "an array",
        Val::Obj(_) => "an object",
    }
}

#[cfg(test)]
mod tests;
