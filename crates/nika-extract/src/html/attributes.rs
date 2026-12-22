// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! How many attributes one tag holds.
//!
//! The tokenizer compares each attribute of a tag with all those before it, so a tag is read only
//! when it holds a bounded number of them. A `<` or a `</` before a letter opens a tag, or not,
//! depending on what stands around it: here each of them is taken for one, all of them are
//! followed in one pass, and whichever the tokenizer opens is counted.

/// Attributes of one tag. Text that is no tag counts too, up to its next `>`, so the limit stands
/// far above the fullest one of the pages this crate was measured on.
pub(super) const MAX_ATTRIBUTES: usize = 4096;

/// Where the tokenizer stands in a tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Name,
    Between,
    Attribute,
    AfterAttribute,
    BeforeValue,
    DoubleQuoted,
    SingleQuoted,
    Unquoted,
}

impl At {
    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

const EVERYWHERE: [At; 8] = [
    At::Name,
    At::Between,
    At::Attribute,
    At::AfterAttribute,
    At::BeforeValue,
    At::DoubleQuoted,
    At::SingleQuoted,
    At::Unquoted,
];

/// Where `byte` leads, and whether it starts an attribute; `None` when it ends the tag.
fn step(at: At, byte: u8) -> Option<(At, bool)> {
    // A quoted value ends with its quote, and with nothing else.
    let quote = match at {
        At::DoubleQuoted => Some(b'"'),
        At::SingleQuoted => Some(b'\''),
        _ => None,
    };
    if let Some(quote) = quote {
        return Some((if byte == quote { At::Between } else { at }, false));
    }
    let blank = byte.is_ascii_whitespace();
    let next = match (at, byte) {
        (_, b'>') => return None,
        (At::BeforeValue, b'"') => At::DoubleQuoted,
        (At::BeforeValue, b'\'') => At::SingleQuoted,
        (At::BeforeValue | At::AfterAttribute, _) if blank => at,
        (At::BeforeValue, _) => At::Unquoted,
        (At::Attribute | At::AfterAttribute, b'=') => At::BeforeValue,
        (At::Attribute, _) if blank => At::AfterAttribute,
        // An unquoted value may hold a slash.
        _ if blank || (byte == b'/' && at != At::Unquoted) => At::Between,
        (At::Between | At::AfterAttribute, _) => return Some((At::Attribute, true)),
        _ => at,
    };
    Some((next, false))
}

/// Whether a tag of `source` holds more than `most` attributes.
pub(super) fn crowded(source: &str, most: usize) -> bool {
    let bytes = source.as_bytes();
    // The places a tag may stand in, a bit each, and the attributes of the fullest one there.
    // Ordinary markup stands in one place at a time, and its text in none.
    let (mut open, mut held) = (0u8, [0usize; EVERYWHERE.len()]);
    for (index, byte) in bytes.iter().enumerate() {
        if open != 0 {
            let (mut next, mut fullest) = (0u8, [0usize; EVERYWHERE.len()]);
            for (at, before) in EVERYWHERE.into_iter().zip(held) {
                if open & at.bit() == 0 {
                    continue;
                }
                let Some((to, starts)) = step(at, *byte) else {
                    continue;
                };
                let now = before + usize::from(starts);
                if now > most {
                    return true;
                }
                next |= to.bit();
                let there: &mut usize = &mut fullest[to as usize];
                *there = (*there).max(now);
            }
            (open, held) = (next, fullest);
        }
        let before = &bytes[..index];
        if byte.is_ascii_alphabetic() && (before.ends_with(b"<") || before.ends_with(b"</")) {
            // Whatever stands there already holds as many attributes or more.
            open |= At::Name.bit();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{EVERYWHERE, crowded};

    /// The attributes of the fullest tag, by this count.
    fn fullest(source: &str) -> usize {
        // An attribute takes a byte at least.
        (0..=source.len())
            .find(|most| !crowded(source, *most))
            .unwrap_or(source.len())
    }

    #[test]
    fn every_place_has_its_index() {
        for (index, at) in EVERYWHERE.into_iter().enumerate() {
            assert_eq!(at as usize, index, "{at:?}");
        }
    }

    #[test]
    fn attributes_are_counted_as_the_tokenizer_counts_them() {
        for (source, held) in [
            ("no tag, 1 < 2 and a > b", 0),
            ("<p>text of many words", 0),
            ("<p a>", 1),
            ("<p a b=c d = e/>", 3),
            ("<p a='x y z' b=\"it's > fine\" c>", 3),
            ("<p a=\"x\"b='y'c=z/1 d>", 4),
            ("<p =a = b>", 1),
            ("<title_x=\" a b c>", 3),
            ("</p a b>", 2),
            ("<p a=\"<b c d e>\" f>", 3),
            ("<!-- --!><p a b>", 2),
            ("<script>if (a <b) { x = \"1 2 3\" }</script>", 4),
            ("<p a='never closed, of many words", 1),
        ] {
            assert_eq!(fullest(source), held, "{source}");
        }
    }

    proptest::proptest! {
        /// Never fewer than the parser keeps, whatever the quotes, the blanks and the slashes.
        #[test]
        fn no_tag_the_parser_reads_holds_more(
            source in "(<|</|>|/|=|\"|'| |a|b|p |title|!--|-->|script>){0,40}"
        ) {
            let page = scraper::Html::parse_document(&source);
            let read = (page.tree.values())
                .filter_map(scraper::Node::as_element)
                .map(|element| element.attrs().count())
                .max()
                .unwrap_or(0);
            // `<html>` and `<body>` gather the attributes of all their tags.
            proptest::prop_assume!(!source.contains("body") && !source.contains("html"));
            proptest::prop_assert!(fullest(&source) >= read, "{read} read in {source}");
        }
    }
}
