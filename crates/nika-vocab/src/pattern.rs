// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The declared `pattern:` judged on the value (spec 09 §The regex dialect).
//!
//! The type core ([`nika_types::types`]) judges a value against its type and asks a matcher for
//! the patterns: it carries no regex engine. The one matcher is here, so every door (a launch
//! value, a default, a child's argument, a task's result) reads a pattern the same way: an
//! unanchored search in linear time, `.` never a newline, `$` the end of the text, the perl
//! classes Unicode-aware. A pattern the engine cannot read matches nothing; the check refuses it
//! where it is declared ([`unreadable_pattern`]), so a checked run never meets one.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::iter::Peekable;
use std::str::Chars;

use nika_types::text::escape_controls;
use nika_types::types::{self as type_core, NikaType, TypeMisfit};
use regex::{Regex, RegexBuilder};
use serde_json::Value;

/// The most bytes a compiled pattern may take. A repeat is compiled as that many copies, and one
/// copy of a Unicode class (`\w`) takes tens of kilobytes: the crate's own default (10 MB)
/// refuses `^\w{1,255}$`. This one holds `^[\w\s]{1,2000}$`, and stops a repeat of repeats in
/// about a second.
const COMPILED_LIMIT: usize = 128 * (1 << 20);

/// `value ∈ ty`, the declared patterns included.
#[must_use]
pub fn fits(value: &Value, ty: &NikaType, named: &BTreeMap<String, NikaType>) -> bool {
    judged(|matches| type_core::fits(value, ty, named, matches))
}

/// The first place `value` does not fit `ty`, the declared patterns included, or `None` when it
/// fits.
#[must_use]
pub fn first_misfit(
    value: &Value,
    ty: &NikaType,
    named: &BTreeMap<String, NikaType>,
) -> Option<TypeMisfit> {
    judged(|matches| type_core::first_misfit(value, ty, named, matches))
}

/// The first pattern of `ty` the engine cannot read and why, in one line: `` `a{2,1}` cannot be
/// read: … ``. `None` when each is readable.
#[must_use]
pub fn unreadable_pattern(ty: &NikaType) -> Option<String> {
    patterns(ty).into_iter().find_map(|pattern| {
        let why = match read(pattern).err()? {
            regex::Error::CompiledTooBig(_) => "too large once compiled, where a repeat \
                     counts as that many copies; repeat with `+` and bound the length with \
                     `max_len:`"
                .to_owned(),
            error => {
                let said = error.to_string();
                let last = said.lines().last().unwrap_or_default().trim();
                last.strip_prefix("error: ").unwrap_or(last).to_owned()
            }
        };
        Some(escape_controls(&format!("pattern `{pattern}` cannot be read: {why}")).into_owned())
    })
}

/// Run one judgement with the matcher, each distinct pattern compiled once.
fn judged<R>(judge: impl FnOnce(&dyn Fn(&str, &str) -> bool) -> R) -> R {
    let compiled: RefCell<BTreeMap<String, Option<Regex>>> = RefCell::default();
    judge(&|pattern, text| {
        let mut compiled = compiled.borrow_mut();
        if !compiled.contains_key(pattern) {
            compiled.insert(pattern.to_owned(), read(pattern).ok());
        }
        compiled
            .get(pattern)
            .and_then(Option::as_ref)
            .is_some_and(|regex| regex.is_match(text))
    })
}

/// The distinct patterns `ty` declares, at any depth.
fn patterns(ty: &NikaType) -> BTreeSet<&str> {
    let (mut found, mut left) = (BTreeSet::new(), vec![ty]);
    while let Some(ty) = left.pop() {
        match ty {
            NikaType::RefinedStr(bounds) => found.extend(bounds.pattern.as_deref()),
            NikaType::Array(inner) | NikaType::Map(inner) => left.push(inner),
            NikaType::Union(members) => left.extend(members),
            NikaType::Object { fields, .. } => left.extend(fields.values().map(|field| &field.ty)),
            _ => {}
        }
    }
    found
}

fn read(pattern: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(&engine_spelling(pattern))
        .size_limit(COMPILED_LIMIT)
        .build()
}

/// The pattern as the regex engine spells it. The dialect and the engine part inside a character
/// class only: there the engine reads `[`, `&&`, `~~` and `--` as set operations, and refuses a
/// `-` that follows a perl class, where the dialect knows literals and ranges.
fn engine_spelling(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        match c {
            '\\' => out.extend(chars.next()),
            '[' => class(&mut chars, &mut out),
            _ => {}
        }
    }
    out
}

/// One character class, after its `[` and up to its `]`: a `-` between two characters is a range,
/// any other is itself.
fn class(chars: &mut Peekable<Chars<'_>>, out: &mut String) {
    out.extend(chars.next_if_eq(&'^'));
    // Whether the last item can open a range, and whether the class is still empty: a `]` there
    // is a character of the class.
    let (mut opens, mut empty) = (false, true);
    while let Some(c) = chars.next() {
        match c {
            ']' if !empty => {
                out.push(c);
                return;
            }
            '-' if opens && ends_a_range(chars) => {
                out.push('-');
                if let Some(end) = chars.next() {
                    member(end, chars, out);
                }
                opens = false;
            }
            _ => opens = member(c, chars, out),
        }
        empty = false;
    }
}

/// Whether what follows a `-` is one character: neither the end of the class nor a perl class.
fn ends_a_range(chars: &Peekable<Chars<'_>>) -> bool {
    let mut ahead = chars.clone();
    match ahead.next() {
        None | Some(']') => false,
        Some('\\') => !ahead.next().is_some_and(is_perl_class),
        Some(_) => true,
    }
}

/// Write one member of a class, escaped where the engine reads an operator. `false` for a perl
/// class, which opens no range.
fn member(c: char, chars: &mut Peekable<Chars<'_>>, out: &mut String) -> bool {
    match c {
        '\\' => {
            out.push(c);
            let escaped = chars.next();
            out.extend(escaped);
            !escaped.is_some_and(is_perl_class)
        }
        '[' | ']' | '&' | '~' | '-' => {
            out.push('\\');
            out.push(c);
            true
        }
        _ => {
            out.push(c);
            true
        }
    }
}

const fn is_perl_class(c: char) -> bool {
    matches!(c, 'd' | 'D' | 'w' | 'W' | 's' | 'S')
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_types::types::{Primitive, parse_type};
    use serde_json::json;

    fn string(pattern: &str) -> NikaType {
        parse_type(
            &json!({ "string": { "pattern": pattern } }),
            &BTreeSet::new(),
            "t",
        )
        .expect("in dialect")
    }

    fn holds(pattern: &str, text: &str) -> bool {
        fits(&json!(text), &string(pattern), &BTreeMap::new())
    }

    /// Spec 09 §Semantics, one row per sentence: what a pattern takes and what it leaves out.
    #[test]
    fn a_pattern_reads_as_the_spec_says() {
        for (pattern, takes, leaves) in [
            ("b", "abc", "ac"),
            ("^a$", "a", "ba"),
            ("^a$", "a", "a\n"),
            ("^a.c$", "abc", "a\nc"),
            ("^(?:ab|cd)+$", "abcd", "abc"),
            ("^a{2,3}$", "aaa", "aaaa"),
            (r"^\d+$", "٣4", "x"),
            (r"^\w+$", "été", "a b"),
            (r"^\s$", "\u{a0}", "x"),
            (r"^a\.b\/c$", "a.b/c", "axb/c"),
        ] {
            assert!(holds(pattern, takes), "`{pattern}` takes {takes:?}");
            assert!(!holds(pattern, leaves), "`{pattern}` leaves {leaves:?}");
        }
    }

    /// A class knows characters, ranges and the perl classes: what the engine would read as a
    /// set operation or a nested class is the character itself.
    #[test]
    fn a_character_class_holds_characters_and_ranges_only() {
        for (pattern, takes, leaves) in [
            (r"^[\w-.]+$", "a-b.c", "a b"),
            (r"^[\w-]+$", "a-b", "a.b"),
            ("^[a-c-]+$", "a-c", "d"),
            ("^[a-c-e]+$", "a-e", "d"),
            ("^[-a]+$", "-a", "b"),
            ("^[+--]+$", "+,-", "."),
            ("^[a&&b]+$", "a&b", "c"),
            ("^[a~~b]+$", "a~b", "c"),
            ("^[a[b]+$", "a[b", "]"),
            ("^[[:alpha:]]$", "a]", "b]"),
            ("^[]a]+$", "]a", "b"),
            ("^[^]a]+$", "bc", "]"),
            (r"^[\]\[]+$", "[]", "a"),
            (r"^[a-\d]+$", "a-1", "b"),
            (r"^[\+-\/]+$", "+,./", "0"),
        ] {
            assert!(holds(pattern, takes), "`{pattern}` takes {takes:?}");
            assert!(!holds(pattern, leaves), "`{pattern}` leaves {leaves:?}");
        }
    }

    /// What no matcher reads is named with its reason on one line, matches nothing, and a type
    /// without a pattern has none to name.
    #[test]
    fn an_unreadable_pattern_is_named_and_fits_nothing() {
        for (pattern, why) in [
            ("a{2,1}", "repetition"),
            ("[z-a]", "range"),
            ("(a", "unclosed"),
        ] {
            let said = unreadable_pattern(&string(pattern)).expect(pattern);
            assert!(
                said.starts_with(&format!("pattern `{pattern}` cannot be read: ")),
                "{said}"
            );
            assert!(said.contains(why) && !said.contains('\n'), "{said}");
            assert!(!holds(pattern, "a"), "`{pattern}` fits nothing");
        }
        assert_eq!(unreadable_pattern(&string("^a$")), None);
        assert_eq!(unreadable_pattern(&NikaType::Unknown), None);
    }

    /// A bounded repeat of a Unicode class is a pattern like any other: it is read, and it bounds
    /// the text. A repeat of repeats is refused for its size, with what to write instead.
    #[test]
    fn a_long_repeat_of_a_class_is_read() {
        for (pattern, most) in [(r"^\w{1,255}$", 255), (r"^[\w\s]{1,2000}$", 2000)] {
            let regex = read(pattern).expect(pattern);
            assert!(
                regex.is_match(&"é".repeat(most)),
                "`{pattern}` takes {most}"
            );
            assert!(
                !regex.is_match(&"é".repeat(most + 1)),
                "`{pattern}` leaves one more"
            );
        }
        let said = unreadable_pattern(&string(r"^(\w{1,100}){1,100}$")).expect("too large");
        assert!(
            said.contains("too large once compiled") && said.contains("`max_len:`"),
            "{said}"
        );
    }

    /// A pattern is found at any depth.
    #[test]
    fn a_pattern_is_found_at_any_depth() {
        for deep in [
            NikaType::Array(Box::new(string("a"))),
            NikaType::Map(Box::new(string("a"))),
            NikaType::union_of(vec![NikaType::Prim(Primitive::Null), string("a")]),
        ] {
            assert_eq!(patterns(&deep), BTreeSet::from(["a"]), "{deep:?}");
        }
        assert!(patterns(&NikaType::Unknown).is_empty());
    }

    /// The refusal of a value names the place and the pattern, never the value.
    #[test]
    fn a_misfit_names_the_pattern_and_not_the_value() {
        let ty = NikaType::Array(Box::new(string("^a$")));
        let misfit = first_misfit(&json!(["a", "hunter2"]), &ty, &BTreeMap::new()).expect("b");
        assert_eq!(
            misfit.for_input("tags"),
            "input `tags`: `[1]` is declared string matching `^a$`, found a string that does not \
             match it"
        );
        assert_eq!(first_misfit(&json!(["a"]), &ty, &BTreeMap::new()), None);
    }
}
