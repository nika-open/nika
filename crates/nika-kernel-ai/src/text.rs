// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Received words made safe to show on one line: a provider's error message, a harness's
//! report or notice. One fold for every crate that shows such words, so no two of them disagree
//! on what a terminal may be sent.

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

/// Whether `c` changes what a terminal shows without being seen: a direction mark, override or
/// isolate, a zero-width character, a tag, a variation selector or another format character
/// (the Arabic and Syriac number marks, the Kaithi, Egyptian, shorthand and musical format
/// controls). It holds every character the run's display refuses to print
/// (`nika_display::render::is_format_char`), so a line this fold made prints there; a test on
/// each side pins the same sample list.
#[must_use]
pub const fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{600}'..='\u{605}'
            | '\u{61C}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{890}'..='\u{891}'
            | '\u{8E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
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
}
