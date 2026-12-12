// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where a value first leaves its type: the place a refusal names so a person can find it
//! (#2228). It walks the value in the order [`fits`] judges it (an object's declared members in
//! name order, then the members it admits no room for; an array's items and a map's members in
//! order) and stops at the first place [`fits`] refuses. It says what was declared there and the
//! kind of value found, never the value itself: an input can hold something private.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use core::fmt::Write as _;

use serde_json::Value;

use super::fit::is_integerish;
use super::{NikaType, Primitive, fits};

/// The longest a member's name is written in a path, in characters; a longer name is cut and
/// ends with `…`.
const NAME_BOUND: usize = 64;

/// The first place a value does not fit its type.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Misfit {
    /// The path from the judged value to that place (`owner.age`, `tags[1]`), empty when the
    /// value itself does not fit. A member whose name is not a plain word is written quoted
    /// (`["a b"]`).
    pub path: String,
    /// What is wrong there, in words that follow the path: `is declared number, found string`,
    /// `is required and absent`, `is not declared, and the object admits no other member`.
    pub why: String,
}

impl Misfit {
    /// The refusal's sentence for a declared input: ``input `card`: `owner.age` is declared
    /// number, found string``, or ``input `card` is declared object, found string`` when the
    /// value itself does not fit.
    #[must_use]
    pub fn for_input(&self, input: &str) -> String {
        if self.path.is_empty() {
            format!("input `{input}` {}", self.why)
        } else {
            format!("input `{input}`: `{}` {}", self.path, self.why)
        }
    }
}

/// The first place `value` does not fit `t`, or `None` when it fits.
#[must_use]
pub fn first_misfit(
    value: &Value,
    t: &NikaType,
    named: &BTreeMap<String, NikaType>,
) -> Option<Misfit> {
    if fits(value, t, named) {
        return None;
    }
    let mut path = String::new();
    let why = descend(value, t, named, &mut path);
    Some(Misfit { path, why })
}

/// Walk to the first member that does not fit, extending `path`, and say why there.
fn descend(
    value: &Value,
    t: &NikaType,
    named: &BTreeMap<String, NikaType>,
    path: &mut String,
) -> String {
    use NikaType as T;
    match t {
        T::Ref(n) => match named.get(n) {
            Some(resolved) => descend(value, resolved, named, path),
            None => format!("is declared `{n}`, a type that is not resolved"),
        },
        T::Array(inner) => {
            let misfit = value.as_array().and_then(|items| {
                items
                    .iter()
                    .enumerate()
                    .find(|(_, item)| !fits(item, inner, named))
            });
            match misfit {
                Some((index, item)) => {
                    let _ = write!(path, "[{index}]");
                    descend(item, inner, named, path)
                }
                None => shallow(value, t),
            }
        }
        T::Map(inner) => {
            let misfit = value
                .as_object()
                .and_then(|members| members.iter().find(|(_, v)| !fits(v, inner, named)));
            match misfit {
                Some((name, member)) => {
                    push_member(path, name);
                    descend(member, inner, named, path)
                }
                None => shallow(value, t),
            }
        }
        T::Object { fields, additional } => {
            let Some(members) = value.as_object() else {
                return shallow(value, t);
            };
            for (name, field) in fields {
                match members.get(name) {
                    Some(member) if !fits(member, &field.ty, named) => {
                        push_member(path, name);
                        return descend(member, &field.ty, named, path);
                    }
                    None if !field.optional => {
                        push_member(path, name);
                        return "is required and absent".to_owned();
                    }
                    _ => {}
                }
            }
            if !additional
                && let Some(extra) = members.keys().find(|name| !fields.contains_key(*name))
            {
                push_member(path, extra);
                return "is not declared, and the object admits no other member".to_owned();
            }
            shallow(value, t)
        }
        _ => shallow(value, t),
    }
}

/// `path` gains a member: `.name` (no dot first), or `["…"]` for a name that is not a plain
/// word, cut at [`NAME_BOUND`] characters.
fn push_member(path: &mut String, name: &str) {
    let mut shown: String = name.chars().take(NAME_BOUND).collect();
    let plain = !shown.is_empty()
        && shown
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !shown.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if name.chars().nth(NAME_BOUND).is_some() {
        shown.push('…');
    }
    if plain {
        if !path.is_empty() {
            path.push('.');
        }
        path.push_str(&shown);
    } else {
        // Quoted with its quotes, backslashes and control characters escaped.
        let _ = write!(path, "[{shown:?}]");
    }
}

/// The declared type at this place and the kind of value found there.
fn shallow(value: &Value, t: &NikaType) -> String {
    format!("is declared {}, found {}", declared(t), found(value, t))
}

/// The declared type, in the spec's words, without its members.
fn declared(t: &NikaType) -> String {
    use NikaType as T;
    match t {
        T::Prim(p) => p.as_str().to_owned(),
        T::Enum(_) => "one of its listed strings".to_owned(),
        T::BoundedInt(_) => "integer within its bounds".to_owned(),
        T::BoundedNum(_) => "number within its bounds".to_owned(),
        T::RefinedStr(_) => "string within its length bounds".to_owned(),
        T::Array(_) => "array".to_owned(),
        T::Map(_) => "map".to_owned(),
        T::Object { .. } => "object".to_owned(),
        T::Union(_) => "one of its member types".to_owned(),
        T::Ref(n) => format!("`{n}`"),
        T::Never => "never (no value fits)".to_owned(),
        T::Unknown => "unknown".to_owned(),
    }
}

/// The kind of value found, told apart from the declared type when the kind matches but a
/// bound, a length or the list of strings refuses it.
fn found(value: &Value, t: &NikaType) -> &'static str {
    use NikaType as T;
    match (t, value) {
        (T::BoundedInt(_), Value::Number(_)) if !is_integerish(value) => {
            "a number that is not whole"
        }
        (T::BoundedInt(_) | T::BoundedNum(_), Value::Number(_)) => "a number outside them",
        (T::RefinedStr(_), Value::String(_)) => "a string outside them",
        (T::Enum(_), Value::String(_)) => "a string that is none of them",
        (T::Prim(Primitive::Integer), Value::Number(_)) => "a number that is not whole",
        _ => kind(value),
    }
}

/// The JSON kind of a value, in the spec's primitive words.
fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests;
