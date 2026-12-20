// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A workflow file's own words as a terminal or a reader may be shown them: every control and
//! text-direction character written as its code point. One escaper for every crate that shows
//! such words (the check card, `nika inspect`, the boundary a seat agent is told), so no two of
//! them disagree on what a terminal may be sent.

/// The Unicode format characters (general category Cf): invisible, yet they reorder what a
/// terminal shows (the bidirectional controls), join or split words unseen (the zero-width
/// characters) or carry hidden text (the tags). `nika_display::render::is_format_char` is this
/// table; its documentation says how it relates to the kernel's fold of received words.
#[must_use]
pub fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061c}'
            | '\u{06dd}'
            | '\u{070f}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// `text` as a terminal may print it: every control character (C0, DEL, C1, so an escape
/// sequence's ESC or CSI), every format character [`is_format_char`] names (a bidi override,
/// a zero-width space) and the line and paragraph separators (U+2028, U+2029) are written as
/// their code point, `\u{1b}`, and the rest is kept as it is.
/// Borrowed when there is nothing to escape. Text a run produced (a path a template rendered, a
/// file name an agent chose, a model's word) goes through this before it reaches a terminal.
///
/// A backslash is kept, so a Windows path reads as written; a name that holds the six
/// characters `\u{1b}` then prints like one holding the escape. The output can look escaped
/// where nothing was, and never hides a character. Default-ignorable characters outside the
/// control and format categories (a Hangul filler, a variation selector) are kept too.
#[must_use]
pub fn escape_controls(text: &str) -> alloc::borrow::Cow<'_, str> {
    use core::fmt::Write as _;
    // The line and paragraph separators (U+2028, U+2029) break a line where a reader shows them.
    let hidden =
        |c: char| c.is_control() || is_format_char(c) || matches!(c, '\u{2028}' | '\u{2029}');
    if !text.chars().any(hidden) {
        return alloc::borrow::Cow::Borrowed(text);
    }
    let mut out = alloc::string::String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if hidden(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    alloc::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ordinary text is borrowed as written; a control or a text-direction character is
    /// written as its code point, a backslash kept.
    #[test]
    fn a_hidden_character_is_written_as_its_code_point() {
        assert!(matches!(
            escape_controls("./out/**"),
            alloc::borrow::Cow::Borrowed("./out/**")
        ));
        assert_eq!(
            escape_controls("a\nb\u{1b}[2J\u{202e}c\\d"),
            "a\\u{a}b\\u{1b}[2J\\u{202e}c\\d"
        );
        // The line and paragraph separators break a line where a reader shows them.
        assert_eq!(
            escape_controls("a\u{2028}b\u{2029}c"),
            "a\\u{2028}b\\u{2029}c"
        );
    }
}
