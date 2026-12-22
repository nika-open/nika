// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
// Ported from jaq-std 3.0.4 `src/regex.rs` and its `re` native (MIT, Michael Färber), moved from
// `regex-bites` to `regex` and made total (no `unwrap`).

//! jq's three regex natives (`matches`, `split_matches`, `split_`) on the `regex` crate, with
//! Unicode on (#2338). Every regex filter of jq (`test`, `match`, `capture`, `scan`, `split`,
//! `splits`, `sub`, `gsub`) is a jq definition over these three. jaq-std builds them on
//! `regex-bites`, whose classes and case folding are ASCII only: `\s` missed U+00A0 and U+2003,
//! and the `i` flag did not fold `É`. Here, as in jq 1.7.1 (Oniguruma, UTF-8): `\s`, `\w`, `\d`
//! and `\b` are Unicode-aware, `i` folds by Unicode simple case folding, and `offset` and `length`
//! count code points. The flags are jq's: `g` global, `n` ignore empty matches, `i`, `x`
//! extended, `s` single line, `m` (here: `^`/`$` at line ends), `l` longest, `p` both `m` and `s`.
//! The `regex` crate runs in linear time: no pattern backtracks.

use jaq_core::native::{Fun, bome, run, v};
use jaq_core::{Cv, Error, ValR, ValT as _};
use jaq_json::Val;
use jaq_std::ValT;
use regex::bytes::{Regex, RegexBuilder};

use super::Guarded;

/// The most bytes a compiled pattern may take (the `regex` crate's own default, said here).
const COMPILED_LIMIT: usize = 10 * (1 << 20);

/// jq's regex flags: how matches are taken, and how the pattern reads.
#[derive(Default)]
struct Flags {
    global: bool,
    ignore_empty: bool,
    syntax: Vec<Syntax>,
}

/// A flag that changes how the pattern itself reads.
#[derive(Clone, Copy)]
enum Syntax {
    Insensitive,
    MultiLine,
    SingleLine,
    Longest,
    Extended,
}

impl Flags {
    /// The flags a jq call names, or the first it does not know.
    fn of(text: &str) -> Result<Self, char> {
        let mut flags = Self::default();
        for flag in text.chars() {
            match flag {
                'g' => flags.global = true,
                'n' => flags.ignore_empty = true,
                'i' => flags.syntax.push(Syntax::Insensitive),
                'm' => flags.syntax.push(Syntax::MultiLine),
                's' => flags.syntax.push(Syntax::SingleLine),
                'l' => flags.syntax.push(Syntax::Longest),
                'x' => flags.syntax.push(Syntax::Extended),
                'p' => flags.syntax.extend([Syntax::MultiLine, Syntax::SingleLine]),
                other => return Err(other),
            }
        }
        Ok(flags)
    }

    /// The pattern, compiled under these flags with Unicode on.
    fn compile(&self, pattern: &str) -> Result<Regex, regex::Error> {
        let mut builder = RegexBuilder::new(pattern);
        builder.unicode(true);
        for flag in &self.syntax {
            match flag {
                Syntax::Insensitive => builder.case_insensitive(true),
                Syntax::MultiLine => builder.multi_line(true),
                Syntax::SingleLine => builder.dot_matches_new_line(true),
                Syntax::Longest => builder.swap_greed(true),
                Syntax::Extended => builder.ignore_whitespace(true),
            };
        }
        builder.size_limit(COMPILED_LIMIT).build()
    }
}

/// The three natives, installed by every jq evaluation in place of jaq-std's ASCII ones.
pub(super) fn natives() -> [Fun<Guarded>; 3] {
    [
        run(("matches", v(2), |cv| bome(apply(false, true, cv)))),
        run(("split_matches", v(2), |cv| bome(apply(true, true, cv)))),
        run(("split_", v(2), |cv| bome(apply(true, false, cv)))),
    ]
}

/// The names of [`natives`].
pub(super) const NAMES: [&str; 3] = ["matches", "split_matches", "split_"];

/// Apply `re` under `flags` (the call's two arguments) to the input string: the parts between
/// matches when `mismatches`, each match's captures when `matches`, in order.
fn apply(mismatches: bool, matches: bool, mut cv: Cv<'_, Guarded>) -> ValR<Val> {
    let flags = cv.0.pop_var();
    let pattern = cv.0.pop_var();
    let flags = Flags::of(as_str(&flags)?)
        .map_err(|flag| Error::str(format_args!("invalid regex flag: {flag}")))?;
    let re = flags
        .compile(as_str(&pattern)?)
        .map_err(|e| Error::str(format_args!("invalid regex: {e}")))?;
    let input = cv.1;
    let bytes = input.try_as_utf8_bytes()?;
    let text = std::str::from_utf8(bytes).map_err(|_| Error::str("invalid UTF-8 string"))?;
    let mut parts: Vec<Val> = Vec::new();
    let mut last = 0;
    let mut counted = Counted::default();
    for captures in re.captures_iter(bytes) {
        let Some(whole) = captures.get(0) else {
            continue;
        };
        // The pattern reads bytes, so an empty match also stands between the bytes of one
        // character: jq has no such match.
        let inside_one = !text.is_char_boundary(whole.start());
        if whole.is_empty() && (flags.ignore_empty || inside_one) {
            continue;
        }
        if mismatches {
            parts.push(input.as_sub_str(&bytes[last..whole.start()]));
            last = whole.end();
        }
        if matches {
            let start = counted
                .upto(text, whole.start())
                .ok_or_else(half_a_character)?;
            let found: Vec<Val> = captures
                .iter()
                .zip(re.capture_names())
                .filter_map(|(group, name)| group.map(|group| (group, name)))
                .map(|(group, name)| {
                    let before = text
                        .get(whole.start()..group.start())
                        .ok_or_else(half_a_character)?;
                    let taken = text.get(group.range()).ok_or_else(half_a_character)?;
                    let fields = [
                        ("offset", (start + code_points(before)).into()),
                        ("length", code_points(taken).into()),
                        ("string", input.as_sub_str(group.as_bytes())),
                    ]
                    .into_iter()
                    .chain(name.map(|name| ("name", name.to_owned().into())))
                    .map(|(key, value)| (key.to_owned().into(), value));
                    Val::from_map(fields)
                })
                .collect::<Result<_, _>>()?;
            parts.push(found.into_iter().collect());
        }
        if !flags.global {
            break;
        }
    }
    if mismatches {
        parts.push(input.as_sub_str(&bytes[last..]));
    }
    Ok(parts.into_iter().collect())
}

/// The refusal of a match that ends inside a character, which only a pattern with Unicode turned
/// off (`(?-u:.)`) makes: no text holds half a character.
fn half_a_character() -> Error<Val> {
    Error::str("the regex matches a part of a character")
}

/// The code points before a place of a text, counted on from the last place asked: a count from
/// the start for each match would cost the square of the matches (#2536).
#[derive(Default)]
struct Counted {
    bytes: usize,
    points: isize,
}

impl Counted {
    /// The code points of `text` before the byte `end`, at or after the last one asked. `None`
    /// when `end` is inside a character.
    fn upto(&mut self, text: &str, end: usize) -> Option<isize> {
        self.points += code_points(text.get(self.bytes..end)?);
        self.bytes = end;
        Some(self.points)
    }
}

/// A string argument as `str` (jaq-std keeps its own `try_as_str` in a private trait).
fn as_str<V: ValT>(value: &V) -> Result<&str, Error<V>> {
    let bytes = value.try_as_utf8_bytes()?;
    std::str::from_utf8(bytes).map_err(|_| Error::str("invalid UTF-8 string"))
}

/// The code points of `text`, as jq counts `offset` and `length`.
fn code_points(text: &str) -> isize {
    isize::try_from(text.chars().count()).unwrap_or(isize::MAX)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::super::eval_binding;
    use nika_cap::JqClock;
    use nika_types::timestamp::Timestamp;
    use serde_json::{Value, json};

    fn jq(program: &str, input: &Value) -> Value {
        eval_binding(
            "regex",
            program,
            input,
            JqClock::at(Timestamp::from_unix_ns(1_700_000_000_000_000_000)),
        )
        .expect("the program runs")
    }

    /// #2338 · `\s` matches the no-break space and the em space, as in jq 1.7.1.
    #[test]
    fn whitespace_is_unicode_whitespace() {
        assert_eq!(
            jq(r#"[splits("\\s+")]"#, &json!("a\u{00A0}b\u{2003}c d")),
            json!(["a", "b", "c", "d"])
        );
        assert_eq!(jq(r#"test("\\s")"#, &json!("x\u{00A0}y")), json!(true));
    }

    /// #2338 · the `i` flag folds accented capitals, as Python's `lower()` comparisons expect.
    #[test]
    fn insensitive_matching_folds_unicode_case() {
        assert_eq!(jq(r#"test("été"; "i")"#, &json!("ÉTÉ")), json!(true));
        assert_eq!(
            jq(r#"gsub("é"; "E"; "i")"#, &json!("Élan, été")),
            json!("Elan, EtE")
        );
    }

    /// `offset` and `length` count code points; named groups keep their names; `capture` reads
    /// them; an absent group is left out.
    #[test]
    fn match_reports_code_point_offsets_and_named_groups() {
        assert_eq!(
            jq(
                r#"[match("(?<word>\\w+)"; "g") | [.offset, .length, .string]]"#,
                &json!("ça va")
            ),
            json!([[0, 2, "ça"], [3, 2, "va"]])
        );
        assert_eq!(
            jq(r#"capture("(?<n>\\d+)-(?<m>\\d+)")"#, &json!("lot 12-345")),
            json!({"n": "12", "m": "345"})
        );
    }

    /// #2536 · replacing costs its matches, not their square: each match used to copy the text
    /// built so far and to count the characters before it again.
    #[test]
    fn replacing_many_matches_does_not_copy_the_text_at_each() {
        let cost = |tags: usize| {
            // Long texts between the tags: the copies cost their length, the matches do not.
            let page = json!(format!("<i>{}</i>", "é".repeat(400)).repeat(tags));
            let started = std::time::Instant::now();
            assert_eq!(
                jq(r#"gsub("<[^>]+>"; " ") | length"#, &page),
                json!(tags * 402)
            );
            assert_eq!(
                jq(r#"[match("<[^>]+>"; "g")] | [length, .[-1].offset]"#, &page),
                json!([tags * 2, tags * 407 - 4])
            );
            started.elapsed()
        };
        let few = cost(500).min(cost(500)).min(cost(500));
        // Eight times the matches cost about eight times as much, and far more when each one
        // copies the text. Up to five tries, for a machine that was busy at the first.
        let many: Vec<_> = (0..5)
            .map(|_| cost(4_000))
            .take_while(|many| *many >= few * 16)
            .collect();
        assert!(many.len() < 5, "500 tags in {few:?}, 4,000 in {many:?}");
    }

    /// A pattern that can match nothing meets no match inside a character, as in jq 1.7.1: it
    /// ended the evaluation, and `splits` cut the character in two.
    #[test]
    fn an_empty_match_never_stands_inside_a_character() {
        let text = json!("aéb");
        assert_eq!(jq(r#"gsub(""; "-")"#, &text), json!("-a-é-b-"));
        assert_eq!(jq(r#"gsub("x*"; "-")"#, &text), json!("-a-é-b-"));
        assert_eq!(
            jq(r#"[match("[0-9]*"; "g").offset]"#, &text),
            json!([0, 1, 2, 3])
        );
        assert_eq!(
            jq(r#"[splits("x*")]"#, &text),
            json!(["", "a", "é", "b", ""])
        );
        assert_eq!(jq(r#"[scan("[0-9]*")]"#, &json!("é1")), json!(["", "1"]));
    }

    /// A pattern that reads bytes and takes half a character is an error `try` catches; on a text
    /// it does not cut, it answers.
    #[test]
    fn a_match_that_cuts_a_character_is_refused() {
        let bytes = r#"[match("(?-u:.)"; "g").offset]"#;
        assert_eq!(jq(bytes, &json!("ab")), json!([0, 1]));
        assert_eq!(
            jq(&format!("try {bytes} catch ."), &json!("aé")),
            json!("the regex matches a part of a character")
        );
    }

    /// The jq flags: `g` repeats, `n` drops empty matches, `x` ignores pattern whitespace, and an
    /// unknown flag or a bad pattern is a jq error `try` catches, never a panic.
    #[test]
    fn flags_and_errors_behave_as_jq() {
        assert_eq!(
            jq(r#"[scan("a")]"#, &json!("banana")),
            json!(["a", "a", "a"])
        );
        assert_eq!(
            jq(r#"[match("x*"; "gn") | .offset]"#, &json!("axxb")),
            json!([1])
        );
        assert_eq!(jq(r#"test("a b c"; "x")"#, &json!("abc")), json!(true));
        assert_eq!(
            jq(r#"try test("a"; "q") catch "caught""#, &json!("a")),
            json!("caught")
        );
        assert_eq!(
            jq(r#"try test("(") catch "caught""#, &json!("a")),
            json!("caught")
        );
        assert_eq!(
            jq(r#"sub("(?<y>\\d{4})"; "<\(.y)>")"#, &json!("in 2026, done")),
            json!("in <2026>, done")
        );
        assert_eq!(
            jq(r#"[splits(", *")]"#, &json!("a, b,c")),
            json!(["a", "b", "c"])
        );
    }
}
