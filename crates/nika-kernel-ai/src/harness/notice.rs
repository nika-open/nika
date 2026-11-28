// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a harness tells the person apart from its answer (ACP: a `notice` session update): a
//! mode it could not start in, a fallback it took, a configuration warning. A notice is never
//! message text and never a verdict: it enters no answer, and its severity fails nothing.
//!
//! Its texts are RECEIVED text: kept as they are given, line breaks and control characters
//! included, only bounded in bytes against a harness that sends without end. The ACP reader gives
//! them as the harness sent them but for a host's label repeated on a description's lines, which it
//! takes off first (`nika-harness`). They may hold anything the harness saw, so whatever shows or
//! records them folds each onto one line ([`crate::text::one_line`]), masks the run's secrets in
//! the folded text, and only then cuts it to the line it shows ([`HarnessNotice::shown`]): fold,
//! mask, cut. A secret is found whole in the folded text, where a cut would have halved one that
//! crosses it.

use crate::text::{blank, one_line};

/// How serious the harness says its notice is. The three protocol words read as themselves;
/// any other value (an extension word starting with `_`, a word a later protocol adds) is
/// [`Self::Other`], and the word itself is never kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoticeSeverity {
    /// `info`.
    Info,
    /// `warning`.
    Warning,
    /// `error`: the harness's word about something it noticed, never the turn's failure.
    Error,
    /// Any other value, or none.
    Other,
}

impl NoticeSeverity {
    /// The severity a wire word names; any other word is [`Self::Other`].
    #[must_use]
    pub fn parse(word: &str) -> Self {
        match word {
            "info" => Self::Info,
            "warning" => Self::Warning,
            "error" => Self::Error,
            _ => Self::Other,
        }
    }

    /// The stable spelling: `info`, `warning`, `error` or `other`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Other => "other",
        }
    }
}

/// One notice the harness sent during a turn: its severity, its title and its description, as
/// received. A text over its byte bound keeps its head, cut on a character boundary, and ends
/// with [`HarnessNotice::MARKER`]. Fold a text onto one line ([`crate::text::one_line`]), mask
/// the run's secrets in it, then cut it with [`HarnessNotice::shown`], before showing or
/// recording it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessNotice {
    severity: NoticeSeverity,
    title: String,
    description: Option<String>,
}

impl HarnessNotice {
    /// The most bytes of a title kept as received, its marker included.
    pub const MAX_TITLE_BYTES: usize = 4_096;
    /// The most bytes of a description kept as received, its marker included.
    pub const MAX_DESCRIPTION_BYTES: usize = 16_384;
    /// The most characters a shown title holds, its marker included.
    pub const SHOWN_TITLE_CHARS: usize = 256;
    /// The most characters a shown description holds, its marker included.
    pub const SHOWN_DESCRIPTION_CHARS: usize = 1_000;
    /// The most notices a backend surfaces in one turn; it counts the others
    /// (`HarnessOutcome::notices`) without reading their texts.
    pub const MAX_SURFACED_PER_TURN: u32 = 16;
    /// The last character of a text that was cut.
    pub const MARKER: char = '\u{2026}';

    /// A notice of `severity` titled `title` (INV-019), bounded to [`Self::MAX_TITLE_BYTES`];
    /// `None` when the title would show nothing ([`crate::text::blank`]), which is no notice.
    #[must_use]
    pub fn new(severity: NoticeSeverity, title: &str) -> Option<Self> {
        (!blank(title)).then(|| Self {
            severity,
            title: bounded(title, Self::MAX_TITLE_BYTES),
            description: None,
        })
    }

    /// With `description`, bounded to [`Self::MAX_DESCRIPTION_BYTES`]; one that would show
    /// nothing is none.
    #[must_use]
    pub fn with_description(mut self, description: &str) -> Self {
        self.description =
            (!blank(description)).then(|| bounded(description, Self::MAX_DESCRIPTION_BYTES));
        self
    }

    /// How serious the harness says it is.
    #[must_use]
    pub const fn severity(&self) -> NoticeSeverity {
        self.severity
    }

    /// Its title as received: never blank, at most [`Self::MAX_TITLE_BYTES`] bytes.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Its description as received, when it has one: at most [`Self::MAX_DESCRIPTION_BYTES`]
    /// bytes.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// The line a text shows, the last step of fold, mask, cut: the text whole when it holds at
    /// most `max_chars` characters, else its first `max_chars - 1` characters and the marker,
    /// folded onto one line ([`crate::text::one_line`]). A caller folds the received text and
    /// masks the run's secrets in the folded text before this cut: on a folded text the fold
    /// here only drops a blank the cut left before the marker, and a cut of a masked text shows
    /// nothing the text did not. The byte bound's cut comes earlier and can end inside a
    /// secret; the run's sink masks the head it leaves from 4 bytes, so a shorter head may stay
    /// in view.
    #[must_use]
    pub fn shown(text: &str, max_chars: usize) -> String {
        match text.char_indices().nth(max_chars.saturating_sub(1)) {
            Some((end, _)) if text[end..].chars().nth(1).is_some() => {
                let mut line = one_line(&text[..end]);
                line.push(Self::MARKER);
                line
            }
            _ => one_line(text),
        }
    }
}

/// `text` when it holds at most `max` bytes; otherwise its head, cut on a character boundary,
/// and the marker, at most `max` bytes in all.
fn bounded(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub(HarnessNotice::MARKER.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &text[..end], HarnessNotice::MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three protocol words read as themselves; an extension word, a reserved one, a
    /// spelling in capitals and no word at all read as `other`, which never echoes the word.
    #[test]
    fn a_severity_reads_as_a_protocol_word_or_as_other() {
        for word in ["info", "warning", "error"] {
            assert_eq!(NoticeSeverity::parse(word).as_str(), word);
        }
        assert_eq!(NoticeSeverity::parse("error"), NoticeSeverity::Error);
        for other in ["_custom", "critical", "Warning", "", "warning\u{1b}[2J"] {
            assert_eq!(
                NoticeSeverity::parse(other),
                NoticeSeverity::Other,
                "{other:?}"
            );
            assert_eq!(NoticeSeverity::parse(other).as_str(), "other");
        }
    }

    /// A text is kept as received: its line breaks, tabs and control characters stay, for the
    /// masking to find a secret whole.
    #[test]
    fn a_notice_keeps_its_texts_as_received() {
        let notice = HarnessNotice::new(NoticeSeverity::Error, "Hook\nfailed\u{1b}[2J")
            .expect("a notice")
            .with_description("line one\r\n\tline two");
        assert_eq!(notice.title(), "Hook\nfailed\u{1b}[2J");
        assert_eq!(notice.description(), Some("line one\r\n\tline two"));
    }

    /// A text at its byte bound is kept whole; past it, its head on a character boundary and
    /// the marker, never more than the bound, in a multi-byte script too.
    #[test]
    fn a_title_and_a_description_are_bounded_in_bytes_with_the_marker() {
        let exact = "t".repeat(HarnessNotice::MAX_TITLE_BYTES);
        let notice = HarnessNotice::new(NoticeSeverity::Info, &exact).expect("a notice");
        assert_eq!(notice.title(), exact);
        // 2 049 two-byte characters: 4 098 bytes; 4 093 bytes before the marker back off to
        // 4 092, so 2 046 characters and the marker, 4 095 bytes.
        let over = "\u{e9}".repeat(2_049);
        let notice = HarnessNotice::new(NoticeSeverity::Info, &over).expect("a notice");
        assert_eq!(
            notice.title(),
            format!("{}\u{2026}", "\u{e9}".repeat(2_046))
        );
        assert_eq!(notice.title().len(), 4_095);
        let long = "d".repeat(HarnessNotice::MAX_DESCRIPTION_BYTES + 1);
        let notice = notice.with_description(&long);
        assert_eq!(
            notice.description(),
            Some(format!("{}\u{2026}", "d".repeat(16_381)).as_str())
        );
        let whole = "d".repeat(HarnessNotice::MAX_DESCRIPTION_BYTES);
        let notice = notice.with_description(&whole);
        assert_eq!(notice.description(), Some(whole.as_str()));
    }

    /// A title that would show nothing is no notice; such a description is none.
    #[test]
    fn a_blank_title_is_no_notice_and_a_blank_description_is_none() {
        for blank in ["", "  ", "\n\t", "\u{1b}", "\u{200B}\u{202E}"] {
            assert_eq!(HarnessNotice::new(NoticeSeverity::Warning, blank), None);
        }
        let notice = HarnessNotice::new(NoticeSeverity::Warning, "Model fallback")
            .expect("a notice")
            .with_description(" \n\u{FEFF}");
        assert_eq!(notice.description(), None);
        assert_eq!(notice.severity(), NoticeSeverity::Warning);
        assert_eq!(notice.title(), "Model fallback");
    }

    /// A shown line is folded onto one line; past its bound it keeps its first `bound - 1`
    /// characters, folded, and the marker.
    #[test]
    fn a_shown_line_is_folded_and_cut_to_its_bound() {
        assert_eq!(
            HarnessNotice::shown("Hook\nfailed\u{1b}[2J \u{202E}twice", 256),
            "Hook failed [2J twice"
        );
        let exact = "t".repeat(256);
        assert_eq!(HarnessNotice::shown(&exact, 256), exact);
        let over = format!("{}\nmore", "\u{e9}".repeat(300));
        assert_eq!(
            HarnessNotice::shown(&over, 256),
            format!("{}\u{2026}", "\u{e9}".repeat(255))
        );
        assert_eq!(
            HarnessNotice::shown(&"d ".repeat(600), 1_000),
            format!("{}d\u{2026}", "d ".repeat(499))
        );
    }

    /// Inside `shown`, its own cut comes before its own fold: whitespace or invisible characters
    /// in front of a text past the bound never pull what lies beyond the bound into the line.
    /// (A caller's order stays fold, mask, cut: this is the last step's own work.)
    #[test]
    fn a_fold_never_pulls_text_from_beyond_the_cut() {
        let padded = format!("{}beyond", " ".repeat(300));
        assert_eq!(HarnessNotice::shown(&padded, 256), "\u{2026}");
        let hidden = format!("Title{}beyond", "\u{200B}".repeat(300));
        assert_eq!(HarnessNotice::shown(&hidden, 256), "Title\u{2026}");
    }
}
