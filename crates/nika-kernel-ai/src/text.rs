// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Received words made safe to show on one line: a provider's error message, a harness's
//! report or notice. One fold for every crate that shows such words, so no two of them disagree
//! on what a terminal may be sent.

use std::collections::BTreeSet;

/// What a key, or any value shaped like one, reads as.
pub(crate) const WITHHELD: &str = "[withheld]";

/// The shortest piece of a key that [`without_key`] withholds.
const KEY_PIECE: usize = 6;

/// The shortest key that [`without_key`] withholds: a shorter one stands in plain words.
const KEY_SHORTEST: usize = 3;

/// The words of a provider's refusal never hold the key: `text`, where `key` and every piece of
/// it of 6 characters or more read `[withheld]`. The rest is kept as written, or on [`one_line`]
/// when the key only shows there. A key of 1 or 2 characters is left alone.
#[must_use]
pub fn without_key(text: &str, key: &str) -> String {
    let folded = one_line(key);
    if folded.chars().count() < KEY_SHORTEST {
        return text.to_owned();
    }
    // Each reads the words as they came, so neither reads a mark of the other.
    let kept = without_pieces(text, key);
    let shown = without_pieces(&one_line(text), &folded);
    if one_line(&kept) == shown {
        kept
    } else {
        shown
    }
}

fn without_pieces(text: &str, key: &str) -> String {
    let hidden: BTreeSet<&str> = pieces(key).map(|(_, piece)| piece).collect();
    if hidden.is_empty() {
        return text.replace(key, WITHHELD);
    }
    let mut kept = String::with_capacity(text.len());
    let mut hidden_to = None;
    for (at, piece) in pieces(text).filter(|(_, piece)| hidden.contains(piece)) {
        if hidden_to.is_none_or(|end| at > end) {
            kept.push_str(&text[hidden_to.unwrap_or(0)..at]);
            kept.push_str(WITHHELD);
        }
        hidden_to = Some(at + piece.len());
    }
    kept.push_str(&text[hidden_to.unwrap_or(0)..]);
    kept
}

/// Every run of [`KEY_PIECE`] characters of `text`, with the byte it starts at.
fn pieces(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let starts = text.char_indices().map(|(at, _)| at);
    let ends = starts.clone().chain([text.len()]).skip(KEY_PIECE);
    starts.zip(ends).map(|(from, to)| (from, &text[from..to]))
}

/// Whether `word` is shaped like a key: a known key prefix (`sk-`, `ghp_`…), a run of 32 or more
/// letters and digits, a run of 16 or more mixing both, or a UUID. The shape the provider errors
/// withhold by; a program or a host shaped so is never shown, its ask refused.
#[must_use]
pub fn shaped_like_a_key(word: &str) -> bool {
    crate::provider::http_error::credential_shaped(word)
}

/// `text` on one line that cannot steer the terminal it is shown on: every run of control
/// characters and whitespace (a newline, a carriage return, an escape) becomes one space, every
/// [`invisible`] character is dropped, and the line is trimmed at its end, so received words
/// cannot rewrite, hide or reorder the line they are shown on.
#[must_use]
pub fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.chars().filter(|&c| !invisible(c)) {
        if c.is_control() || c.is_whitespace() {
            if !line.is_empty() && !line.ends_with(' ') {
                line.push(' ');
            }
        } else {
            line.push(c);
        }
    }
    line.truncate(line.trim_end().len());
    line
}

/// Whether `c` changes what a terminal shows without being seen: exactly the union of the format
/// characters (general category `Cf`) and the `Default_Ignorable_Code_Point` characters of
/// Unicode 16.0.0, as `extracted/DerivedGeneralCategory.txt` and `DerivedCoreProperties.txt`
/// list them, merged into 25 ranges. That is a direction mark, override or isolate, a
/// zero-width character, a Hangul filler, a Khmer inherent vowel (U+17B4, U+17B5), a variation
/// selector (U+E0100 to U+E01EF are selectors 17 to 256), a tag, the Arabic, Syriac, Kaithi,
/// Egyptian, shorthand and musical format controls, and the code points reserved as
/// default-ignorable (U+2065, U+FFF0 to U+FFF8, U+E0080 to U+E00FF, U+E01F0 to U+E0FFF). It holds every
/// character the run's display refuses to print (`nika_display::render::is_format_char`), so a
/// line this fold made prints there; a test on each side pins the same sample list.
#[must_use]
pub const fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{34F}'
            | '\u{600}'..='\u{605}'
            | '\u{61C}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{890}'..='\u{891}'
            | '\u{8E2}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Whether `c` is a control character: exactly general category `Cc` of Unicode 16.0.0, as
/// `extracted/DerivedGeneralCategory.txt` lists it (C0, DEL and C1). Pinned to that version, where
/// `char::is_control` follows the toolchain's.
const fn control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1F}' | '\u{7F}'..='\u{9F}')
}

/// Whether `c` has the `White_Space` property: exactly as `PropList.txt` of Unicode 16.0.0 lists
/// it, 25 code points in 10 ranges. Pinned to that version, where `char::is_whitespace` follows
/// the toolchain's.
const fn white_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | '\u{20}'
            | '\u{85}'
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'..='\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

/// Whether a tool name may not hold `c`: exactly the union of four properties of Unicode
/// 16.0.0, general categories `Cc` and `Cf`, `White_Space` and `Default_Ignorable_Code_Point`
/// (4290 code points in 29 merged ranges). The spec's name set, with no other refusal: a letter
/// of any script, a digit, a mark or a sign outside it is a name's.
#[must_use]
pub const fn refused_in_a_name(c: char) -> bool {
    control(c) || white_space(c) || invisible(c)
}

/// `text` as a terminal or a log may show it, one character for one: every control character
/// (C0, DEL and C1: an escape sequence, a line feed, a carriage return, a CSI) and every
/// [`invisible`] character (a direction override, a zero-width character, a tag) becomes U+FFFD,
/// so received words can neither steer the terminal, forge a row nor reorder what the reader
/// sees. Where [`one_line`] folds a message, this keeps a name recognizable: a tool name, an
/// adapter's token.
#[must_use]
pub fn shown(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || invisible(c) {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect()
}

/// Whether `text` would show nothing on one line: it is empty or holds only control,
/// whitespace and [`invisible`] characters. It reads `text` without copying it.
#[must_use]
pub fn blank(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_control() || c.is_whitespace() || invisible(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of a provider's refusal never hold the key, nor 6 characters of it in a row.
    #[test]
    fn the_words_of_a_refusal_never_hold_the_key() {
        const KEY: &str = "sk-fixture-Zq7Rt9LmXw2Vb4Nc6Kd8Pf1Gh3Js5";
        let split: String = KEY.chars().flat_map(|c| [c, '\u{200B}']).collect();
        for (said, kept) in [
            (
                format!("Bearer {KEY} is refused"),
                "Bearer [withheld] is refused",
            ),
            (format!("{KEY}{KEY}"), "[withheld]"),
            (format!("ends with {}", &KEY[31..]), "ends with [withheld]"),
            (
                format!("starts with {}", &KEY[..6]),
                "starts with [withheld]",
            ),
            (format!("a\n{} b", &KEY[12..24]), "a\n[withheld] b"),
            (
                format!("x{}y{}", &KEY[..9], &KEY[20..30]),
                "x[withheld]y[withheld]",
            ),
            (format!("read as {split}."), "read as [withheld]."),
            (format!("{}***{}", &KEY[..5], &KEY[36..]), "sk-fi***3Js5"),
            ("no such\n  model".to_owned(), "no such\n  model"),
        ] {
            assert_eq!(without_key(&said, KEY), kept);
        }
        assert_eq!(
            without_key("clé-été-hiver refusée", "clé-été-hiver"),
            "[withheld] refusée"
        );
        for (said, key, kept) in [
            ("this key is withheld", "withheld", "this key is [withheld]"),
            ("this key is withheld", "held", "this key is with[withheld]"),
            ("go with [it]", "with", "go [withheld] [it]"),
            ("key k12 refused", "k12", "key [withheld] refused"),
            ("this key is refused", "is", "this key is refused"),
            ("key refused", "", "key refused"),
            ("key refused", " \n ", "key refused"),
        ] {
            assert_eq!(without_key(said, key), kept, "{key}");
        }
    }

    /// A key's shapes, and words that are none.
    #[test]
    fn a_key_is_read_by_its_shape() {
        for key in [
            "sk-live-7f3a91c2d4e5f6a7",
            "a1b2c3d4e5f6g7h8i9.example",
            "0123456789abcdef0123456789abcdef",
        ] {
            assert!(shaped_like_a_key(key), "{key}");
        }
        for word in ["curl", "evil.example", "git", "eur-lex.europa.eu"] {
            assert!(!shaped_like_a_key(word), "{word}");
        }
    }

    /// Line breaks, tabs and an escape become one space each run; a direction override, a
    /// zero-width space and a tag vanish; the end is trimmed and the start keeps no space.
    #[test]
    fn received_words_fold_onto_one_safe_line() {
        assert_eq!(
            one_line("\n  Model\r\n\tfallback\u{1b}[2J \u{202E}used\u{200B} Sonnet\u{E0041} \n"),
            "Model fallback [2J used Sonnet"
        );
        assert_eq!(one_line("plain words"), "plain words");
        assert_eq!(one_line(""), "");
    }

    /// Every control (an OSC 52 clipboard write, a line feed that forges a row, DEL, a C1 CSI)
    /// and every invisible character becomes U+FFFD, one for one; other text is kept as is.
    #[test]
    fn shown_text_keeps_its_characters_and_masks_every_steering_one() {
        assert_eq!(
            shown("x\u{1b}]52;c;Y3VybA==\u{7}"),
            "x\u{FFFD}]52;c;Y3VybA==\u{FFFD}"
        );
        assert_eq!(
            shown("ok\n  forged  blake3:00"),
            "ok\u{FFFD}  forged  blake3:00"
        );
        assert_eq!(
            shown("a\u{7f}b\u{9b}2Jc\u{202E}d\u{200B}e"),
            "a\u{FFFD}b\u{FFFD}2Jc\u{FFFD}d\u{FFFD}e"
        );
        assert_eq!(shown("search_docs · é"), "search_docs · é");
    }

    /// Blank is what would show nothing: control, whitespace and invisible characters only.
    #[test]
    fn a_text_of_controls_whitespace_and_invisibles_is_blank() {
        for text in ["", " ", "\n\t", "\u{1b}", "\u{200B}\u{FEFF}", " \u{202E} "] {
            assert!(blank(text), "{text:?}");
            assert_eq!(one_line(text), "");
        }
        for text in ["a", " \u{200B}x", "\u{1b}[2J"] {
            assert!(!blank(text), "{text:?}");
        }
    }

    /// The first and last character of each range the display refuses to print
    /// (`nika_display::render::is_format_char`, which pins the same list): every one is
    /// invisible, so the fold drops it and a line it made prints.
    const DISPLAY_REFUSES: [char; 32] = [
        '\u{00ad}',
        '\u{0600}',
        '\u{0605}',
        '\u{061c}',
        '\u{06dd}',
        '\u{070f}',
        '\u{0890}',
        '\u{0891}',
        '\u{08e2}',
        '\u{180e}',
        '\u{200b}',
        '\u{200f}',
        '\u{202a}',
        '\u{202e}',
        '\u{2060}',
        '\u{2064}',
        '\u{2066}',
        '\u{206f}',
        '\u{feff}',
        '\u{fff9}',
        '\u{fffb}',
        '\u{110bd}',
        '\u{110cd}',
        '\u{13430}',
        '\u{1343f}',
        '\u{1bca0}',
        '\u{1bca3}',
        '\u{1d173}',
        '\u{1d17a}',
        '\u{e0001}',
        '\u{e0020}',
        '\u{e007f}',
    ];

    #[test]
    fn every_character_the_display_refuses_is_invisible() {
        for c in DISPLAY_REFUSES {
            assert!(invisible(c), "U+{:04X}", u32::from(c));
            assert_eq!(one_line(&format!("a{c}b")), "ab", "U+{:04X}", u32::from(c));
        }
    }

    /// `Cf` ∪ `Default_Ignorable_Code_Point` of Unicode 16.0.0, merged, as computed from
    /// `extracted/DerivedGeneralCategory.txt` and `DerivedCoreProperties.txt` of that version.
    const UCD_16_CF_OR_DEFAULT_IGNORABLE: [(u32, u32); 25] = [
        (0xAD, 0xAD),
        (0x34F, 0x34F),
        (0x600, 0x605),
        (0x61C, 0x61C),
        (0x6DD, 0x6DD),
        (0x70F, 0x70F),
        (0x890, 0x891),
        (0x8E2, 0x8E2),
        (0x115F, 0x1160),
        (0x17B4, 0x17B5),
        (0x180B, 0x180F),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x206F),
        (0x3164, 0x3164),
        (0xFE00, 0xFE0F),
        (0xFEFF, 0xFEFF),
        (0xFFA0, 0xFFA0),
        (0xFFF0, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0000, 0xE0FFF),
    ];

    /// The set is exactly the UCD list: every scalar value is invisible when, and only when,
    /// one of the 25 ranges holds it.
    #[test]
    fn invisible_is_exactly_cf_and_default_ignorable_of_unicode_16() {
        let listed = |point: u32| {
            (UCD_16_CF_OR_DEFAULT_IGNORABLE.iter())
                .any(|(low, high)| (*low..=*high).contains(&point))
        };
        let mut held = 0u32;
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            assert_eq!(invisible(c), listed(u32::from(c)), "U+{:04X}", u32::from(c));
            held += u32::from(invisible(c));
        }
        assert_eq!(held, 4206, "the 25 ranges hold 4206 code points");
    }

    /// `Cc` of Unicode 16.0.0, from `extracted/DerivedGeneralCategory.txt`.
    const UCD_16_CC: [(u32, u32); 2] = [(0x0, 0x1F), (0x7F, 0x9F)];

    /// `White_Space` of Unicode 16.0.0, from `PropList.txt`.
    const UCD_16_WHITE_SPACE: [(u32, u32); 10] = [
        (0x9, 0xD),
        (0x20, 0x20),
        (0x85, 0x85),
        (0xA0, 0xA0),
        (0x1680, 0x1680),
        (0x2000, 0x200A),
        (0x2028, 0x2029),
        (0x202F, 0x202F),
        (0x205F, 0x205F),
        (0x3000, 0x3000),
    ];

    /// `Cc` ∪ `White_Space` ∪ `Cf` ∪ `Default_Ignorable_Code_Point` of Unicode 16.0.0, merged,
    /// as computed from `extracted/DerivedGeneralCategory.txt`, `PropList.txt` and
    /// `DerivedCoreProperties.txt` of that version.
    const UCD_16_REFUSED_IN_A_NAME: [(u32, u32); 29] = [
        (0x0, 0x20),
        (0x7F, 0xA0),
        (0xAD, 0xAD),
        (0x34F, 0x34F),
        (0x600, 0x605),
        (0x61C, 0x61C),
        (0x6DD, 0x6DD),
        (0x70F, 0x70F),
        (0x890, 0x891),
        (0x8E2, 0x8E2),
        (0x115F, 0x1160),
        (0x1680, 0x1680),
        (0x17B4, 0x17B5),
        (0x180B, 0x180F),
        (0x2000, 0x200F),
        (0x2028, 0x202F),
        (0x205F, 0x206F),
        (0x3000, 0x3000),
        (0x3164, 0x3164),
        (0xFE00, 0xFE0F),
        (0xFEFF, 0xFEFF),
        (0xFFA0, 0xFFA0),
        (0xFFF0, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0000, 0xE0FFF),
    ];

    /// Whether one of `ranges` holds `point`.
    fn listed(ranges: &[(u32, u32)], point: u32) -> bool {
        (ranges.iter()).any(|(low, high)| (*low..=*high).contains(&point))
    }

    /// Each of the name rule's predicates is exactly its UCD list over every scalar value:
    /// `Cc` (65 code points), `White_Space` (25) and the union of the four (4290).
    #[test]
    fn refused_in_a_name_is_exactly_the_four_properties_of_unicode_16() {
        let (mut controls, mut spaces, mut refused) = (0u32, 0u32, 0u32);
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            let point = u32::from(c);
            assert_eq!(control(c), listed(&UCD_16_CC, point), "Cc U+{point:04X}");
            assert_eq!(
                white_space(c),
                listed(&UCD_16_WHITE_SPACE, point),
                "White_Space U+{point:04X}"
            );
            assert_eq!(
                refused_in_a_name(c),
                listed(&UCD_16_REFUSED_IN_A_NAME, point),
                "U+{point:04X}"
            );
            controls += u32::from(control(c));
            spaces += u32::from(white_space(c));
            refused += u32::from(refused_in_a_name(c));
        }
        assert_eq!((controls, spaces, refused), (65, 25, 4290));
    }

    /// The edges of each range this set widened against the earlier hand list: the first and
    /// last point of each, and the point just outside, read one by one.
    #[test]
    fn the_widened_ranges_hold_their_edges_and_nothing_past_them() {
        for (point, expected) in [
            (0x34E, false),
            (0x34F, true),
            (0x350, false),
            (0x115E, false),
            (0x115F, true),
            (0x1160, true),
            (0x1161, false),
            (0x17B3, false),
            (0x17B4, true),
            (0x17B5, true),
            (0x17B6, false),
            (0x180A, false),
            (0x180B, true),
            (0x180F, true),
            (0x1810, false),
            (0x2065, true),
            (0x3163, false),
            (0x3164, true),
            (0x3165, false),
            (0xFF9F, false),
            (0xFFA0, true),
            (0xFFA1, false),
            (0xFFEF, false),
            (0xFFF0, true),
            (0xFFFB, true),
            (0xFFFC, false),
            (0xE0080, true),
            (0xE01F0, true),
            (0xE0FFF, true),
            (0xE1000, false),
        ] {
            let c = char::from_u32(point).expect("a scalar value");
            assert_eq!(invisible(c), expected, "U+{point:04X}");
        }
    }
}
