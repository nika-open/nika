// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `jq-as-map` — `. as $c` then a bare `map(` maps the CURRENT value.
//!
//! Split from `hints.rs` at the 1500-LOC ceiling so the field-pipe
//! admission (issue 1038 remainder) has somewhere to live.

use super::{Hint, hint};
use nika_schema::raw::RawInvokeAction;

/// `. as $c` then a bare `map(` maps the CURRENT value (often a pair),
/// not `$c`. The jury-jq class: `($c | map(...))`.
pub(super) fn push_jq_as_map_hint(hints: &mut Vec<Hint>, id: &str, a: &RawInvokeAction) {
    let Some(tool) = a.tool() else {
        return;
    };
    if tool.value != "nika:jq" {
        return;
    }
    let Some(expr) = a
        .args
        .as_ref()
        .and_then(|args| args.value.get("expression"))
        .and_then(|v| v.as_str())
    else {
        return;
    };
    if !jq_maps_the_current_after_bind(expr) {
        return;
    }
    hints.push(hint(
        "jq-as-map",
        id,
        format!(
            "`nika:jq` on `{id}` binds `. as $name` then calls `map(` on the current \
             value — after a later construct the current value is often a pair, not \
             the bound array. Write `($name | map(...))`"
        ),
    ));
}

/// `. as $c | map(...)` maps the *current* value. `($c | map(...))` is
/// the one-way. A one-liner used to slip past the line-start detector.
/// Only a bare `map(` inside a dot binding's scope counts: a binding inside
/// a map body (`map(. as $r | ...)`) binds each element and its scope ends
/// at that body's `)`, so neither the map that encloses it nor a later map
/// that maps its output is in question (measured on 0.123.2).
fn jq_maps_the_current_after_bind(expr: &str) -> bool {
    // The DOT binding is what puts the current value in question, so it stays
    // the trigger: no `. as $name`, no hint.
    let flat = squash_ws(expr);
    flat.contains("map(")
        && flat
            .match_indices(". as $")
            .filter_map(|(at, _)| flat.get(at..))
            .any(scope_holds_a_bare_map)
}

/// How a construct opened inside a binding's scope closes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opener {
    /// `(`, `[` or `{`, closed by its bracket.
    Bracket,
    /// `def NAME:`, closed by the `;` that ends its body.
    Def,
    /// `if`, closed by its `end`.
    If,
}

/// Whether a bare `map(` follows a binding before its scope ends.
///
/// A map is bare when no stage of its own pipeline pipes into it: it maps
/// whatever value its construct received. A map that a stage pipes into
/// maps what that stage built, and its author wrote that input right before
/// it: a bound name (`($rows | map(...))`, measured 2026-08-19), a field
/// (`.paths | map(...)`, issue 1038 remainder), a longer pipeline
/// (`.y | split("\n") | map(f)`, measured on 0.125.2). The pipe after a
/// binding (`E as $x |`) pipes nothing in: it hands on the value the
/// binding received.
///
/// The scope ends at the `)`, `]` or `}` that closes the construct the
/// binding sits in, at the `;` that ends a `def` body or an argument, and at
/// the `then`, `elif`, `else` or `end` of an `if` it sits in. A `def` or an
/// `if` opened inside the scope closes at its own `;` or `end`. Brackets and
/// words inside a string literal neither open nor close anything.
fn scope_holds_a_bare_map(from_bind: &str) -> bool {
    // Each construct opened since the binding, with whether a stage had
    // piped into the level it opened in.
    let mut open: Vec<(Opener, bool)> = Vec::new();
    let mut piped = false;
    let mut in_string = false;
    let mut chars = from_bind.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if in_string => {
                chars.next();
            }
            '"' => in_string = !in_string,
            _ if in_string => {}
            '(' | '[' | '{' => {
                open.push((Opener::Bracket, piped));
                piped = false;
            }
            ')' | ']' | '}' => match close(&mut open, Opener::Bracket) {
                Some(outer) => piped = outer,
                None => return false,
            },
            ';' => match open.last().copied() {
                Some((Opener::Def, outer)) => {
                    open.pop();
                    piped = outer;
                }
                Some(_) => piped = false,
                None => return false,
            },
            ',' => piped = false,
            '|' => piped |= !hands_on(from_bind.get(..at).unwrap_or_default()),
            'm' if !piped
                && from_bind
                    .get(at..)
                    .is_some_and(|tail| tail.starts_with("map(")) =>
            {
                return true;
            }
            _ => match keyword_at(from_bind, at) {
                Some("def") => {
                    open.push((Opener::Def, piped));
                    piped = false;
                }
                Some("if") => {
                    open.push((Opener::If, piped));
                    piped = false;
                }
                Some("end") => match close(&mut open, Opener::If) {
                    Some(outer) => piped = outer,
                    None => return false,
                },
                // `then` · `elif` · `else`: a new branch of the `if`.
                Some(_) if open.is_empty() => return false,
                Some(_) => piped = false,
                None => {}
            },
        }
    }
    false
}

/// Pops what a closer ends, up to the innermost construct of `kind`: the
/// `piped` of the level that construct opened in, or `None` when the closer
/// ends a construct the binding itself sits in.
fn close(open: &mut Vec<(Opener, bool)>, kind: Opener) -> Option<bool> {
    while let Some((opener, outer)) = open.pop() {
        if opener == kind {
            return Some(outer);
        }
    }
    None
}

/// Whether the stage before a `|` binds a name (`E as $x`, `label $x`):
/// that pipe hands on the value the stage received, and pipes nothing in.
fn hands_on(before: &str) -> bool {
    let Some(head) = before
        .trim_end()
        .trim_end_matches(is_word)
        .strip_suffix('$')
    else {
        return false;
    };
    let head = head.trim_end();
    ["as", "label"].into_iter().any(|word| {
        head.strip_suffix(word)
            .is_some_and(|rest| !rest.ends_with(is_word))
    })
}

/// The jq keyword that opens or splits a construct at `at`, as a whole
/// word: neither a field (`.end`) nor a name (`$if`, `send`).
fn keyword_at(s: &str, at: usize) -> Option<&'static str> {
    if s.get(..at)?
        .ends_with(|c: char| is_word(c) || c == '$' || c == '.')
    {
        return None;
    }
    let tail = s.get(at..)?;
    ["def", "if", "then", "elif", "else", "end"]
        .into_iter()
        .find(|kw| {
            tail.strip_prefix(kw)
                .is_some_and(|after| !after.starts_with(is_word))
        })
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn squash_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if c.is_whitespace() {
            gap = true;
        } else {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        }
    }
    out
}
