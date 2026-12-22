// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where a value first leaves its type: the place a refusal names so a person can find it
//! (#2228). It walks the value in the order [`fits`] judges it (an object's declared members in
//! name order, then the members it admits no room for; an array's items and a map's members in
//! order) and stops at the first place [`fits`] refuses. A union is entered through its one
//! member of the value's JSON kind, when there is exactly one (`object` in `object | null`).
//!
//! It says what was declared there and the kind of value found, never the value itself: an
//! input can hold something private. For the same reason a member name the caller chose (a map
//! member, or a member the object does not declare) is withheld; the path names only what the
//! type declares and the positions in a list.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

use serde_json::Value;

use super::fit::{is_integerish, within_length};
use super::{NikaType, NumBounds, Primitive, StrBounds, fits};
use crate::text::escape_controls;

/// The longest a declared member's name is written in a path, in characters; a longer name is
/// cut and followed by `…`.
const NAME_BOUND: usize = 64;

/// How many named references a union's kind check follows before it gives up (a reference
/// that names itself would otherwise never end).
const REF_DEPTH: u8 = 32;

/// The first place a value does not fit its type.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TypeMisfit {
    /// The path from the judged value to that place (`owner.age`, `tags[1]`), empty when the
    /// value itself does not fit. A declared name that is not a plain word is written quoted
    /// (`["a b"]`); a member whose name the caller chose is written `[…]`.
    pub path: String,
    /// What is wrong there, in words that follow the path: `is declared number, found string`,
    /// `is required and absent`, `has a member it does not declare, and admits no other`.
    pub why: String,
}

impl TypeMisfit {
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

/// The first place `value` does not fit `t`, or `None` when it fits. `matches` judges a declared
/// pattern, as in [`fits`].
#[must_use]
pub fn first_misfit(
    value: &Value,
    t: &NikaType,
    named: &BTreeMap<String, NikaType>,
    matches: &dyn Fn(&str, &str) -> bool,
) -> Option<TypeMisfit> {
    if fits(value, t, named, matches) {
        return None;
    }
    let mut path = String::new();
    let why = descend(value, t, named, matches, &mut path);
    Some(TypeMisfit { path, why })
}

/// Walk to the first member that does not fit, extending `path`, and say why there.
fn descend(
    value: &Value,
    t: &NikaType,
    named: &BTreeMap<String, NikaType>,
    matches: &dyn Fn(&str, &str) -> bool,
    path: &mut String,
) -> String {
    use NikaType as T;
    match t {
        T::Ref(n) => match named.get(n) {
            Some(resolved) => descend(value, resolved, named, matches, path),
            None => format!("is declared `{n}`, a type that is not resolved"),
        },
        T::Union(members) => {
            let shaped: Vec<&NikaType> = members
                .iter()
                .filter(|member| same_kind(value, member, named, 0))
                .collect();
            match shaped.as_slice() {
                [only] => descend(value, only, named, matches, path),
                [] => shallow(value, t),
                _ => format!(
                    "is declared {}, found {} that fits none of its members",
                    declared(t),
                    with_article(value)
                ),
            }
        }
        T::Array(inner) => {
            let misfit = value.as_array().and_then(|items| {
                items
                    .iter()
                    .enumerate()
                    .find(|(_, item)| !fits(item, inner, named, matches))
            });
            match misfit {
                Some((index, item)) => {
                    let _ = write!(path, "[{index}]");
                    descend(item, inner, named, matches, path)
                }
                None => shallow(value, t),
            }
        }
        T::Map(inner) => {
            let misfit = value
                .as_object()
                .and_then(|members| members.values().find(|v| !fits(v, inner, named, matches)));
            match misfit {
                Some(member) => {
                    path.push_str("[…]");
                    descend(member, inner, named, matches, path)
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
                    Some(member) if !fits(member, &field.ty, named, matches) => {
                        push_declared(path, name);
                        return descend(member, &field.ty, named, matches, path);
                    }
                    None if !field.optional => {
                        push_declared(path, name);
                        return "is required and absent".to_owned();
                    }
                    _ => {}
                }
            }
            if !additional && members.keys().any(|name| !fields.contains_key(name)) {
                return "has a member it does not declare, and admits no other".to_owned();
            }
            shallow(value, t)
        }
        _ => shallow(value, t),
    }
}

/// Does `t` take values of this JSON kind at all, whatever their content? A union is entered
/// through the one member that does.
fn same_kind(value: &Value, t: &NikaType, named: &BTreeMap<String, NikaType>, depth: u8) -> bool {
    use NikaType as T;
    match t {
        T::Ref(n) => {
            depth < REF_DEPTH
                && named
                    .get(n)
                    .is_some_and(|resolved| same_kind(value, resolved, named, depth + 1))
        }
        T::Union(members) => members
            .iter()
            .any(|member| same_kind(value, member, named, depth + 1)),
        T::Unknown => true,
        T::Never => false,
        T::Prim(Primitive::Null) => value.is_null(),
        T::Prim(Primitive::Bool) => value.is_boolean(),
        T::Prim(Primitive::Integer | Primitive::Number) | T::BoundedInt(_) | T::BoundedNum(_) => {
            value.is_number()
        }
        T::Prim(_) | T::Enum(_) | T::RefinedStr(_) => value.is_string(),
        T::Array(_) => value.is_array(),
        T::Map(_) | T::Object { .. } => value.is_object(),
    }
}

/// `path` gains a declared member: `.name` (no dot first), or `["…"]` for a name that is not a
/// plain word, escaped and cut at [`NAME_BOUND`] characters (the `…` that marks the cut stands
/// outside the quotes).
fn push_declared(path: &mut String, name: &str) {
    let shown: String = name.chars().take(NAME_BOUND).collect();
    let cut = if name.chars().nth(NAME_BOUND).is_some() {
        "…"
    } else {
        ""
    };
    let plain = !shown.is_empty()
        && shown
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !shown.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if plain {
        if !path.is_empty() {
            path.push('.');
        }
        path.push_str(&shown);
        path.push_str(cut);
    } else {
        // Quotes, backslashes and control characters escaped, and the backtick that frames
        // the path in a sentence.
        let quoted = format!("{shown:?}").replace('`', "\\u{60}");
        let _ = write!(path, "[{quoted}{cut}]");
    }
}

/// The declared type at this place and the kind of value found there.
fn shallow(value: &Value, t: &NikaType) -> String {
    format!("is declared {}, found {}", declared(t), found(value, t))
}

/// The declared type, in the spec's words, with its bounds and without its members.
fn declared(t: &NikaType) -> String {
    use NikaType as T;
    match t {
        T::Prim(p) => p.as_str().to_owned(),
        T::Enum(_) => "one of its listed strings".to_owned(),
        T::BoundedInt(b) => format!("integer{}", range(b)),
        T::BoundedNum(b) => format!("number{}", range(b)),
        T::RefinedStr(b) => format!("string{}", length(b)),
        T::Array(_) => "array".to_owned(),
        T::Map(_) => "map".to_owned(),
        T::Object { .. } => "object".to_owned(),
        T::Union(members) => {
            let mut labels: Vec<String> = Vec::new();
            for label in members.iter().map(declared) {
                if !labels.contains(&label) {
                    labels.push(label);
                }
            }
            labels.join(" or ")
        }
        T::Ref(n) => format!("`{n}`"),
        T::Never => "never (no value fits)".to_owned(),
        T::Unknown => "unknown".to_owned(),
    }
}

/// A numeric range as declared: ` from 0 to 10`, ` of at least 0`, ` of at most 10`.
fn range(b: &NumBounds) -> String {
    match (b.min, b.max) {
        (Some(lo), Some(hi)) => format!(" from {lo} to {hi}"),
        (Some(lo), None) => format!(" of at least {lo}"),
        (None, Some(hi)) => format!(" of at most {hi}"),
        (None, None) => String::new(),
    }
}

/// What a string must hold, as declared: ` of 2 to 4 characters`, then ` matching` its pattern.
fn length(b: &StrBounds) -> String {
    let bounds = match (b.min_len, b.max_len) {
        (Some(lo), Some(hi)) => format!(" of {lo} to {hi} characters"),
        (Some(lo), None) => format!(" of at least {lo} characters"),
        (None, Some(hi)) => format!(" of at most {hi} characters"),
        (None, None) => String::new(),
    };
    match &b.pattern {
        Some(pattern) => format!("{bounds} matching `{}`", escape_controls(pattern)),
        None => bounds,
    }
}

/// The kind of value found, told apart from the declared type when the kind matches but a
/// bound, a length, a pattern or the list of strings refuses it.
fn found(value: &Value, t: &NikaType) -> &'static str {
    use NikaType as T;
    match (t, value) {
        (T::BoundedInt(_) | T::Prim(Primitive::Integer), Value::Number(_))
            if !is_integerish(value) =>
        {
            "a number that is not whole"
        }
        (T::BoundedInt(_) | T::BoundedNum(_), Value::Number(_)) => "a number outside that range",
        (T::RefinedStr(b), Value::String(text)) if within_length(text, b) => {
            "a string that does not match it"
        }
        (T::RefinedStr(_), Value::String(_)) => "a string of another length",
        (T::Enum(_), Value::String(_)) => "a string that is none of them",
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

/// The JSON kind of a value with its article, for a sentence that goes on after it.
fn with_article(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a bool",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests;
