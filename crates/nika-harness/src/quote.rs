// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a refusal quotes of a program's own words.
//!
//! A refusal may quote what a seat's program printed: a version line, a
//! feature listing, a catalog rendering, an event name, the error of a
//! turn. Those words reach the run's events and its trace, so they are
//! quoted on one bounded line with no path, no control character
//! ([`public_reason`]) and no run of characters that could be a key or a
//! token ([`masked`]).

use crate::offer::public_reason;

/// The shortest run of token characters a quote keeps no longer.
const TOKEN_RUN: usize = 20;

/// `text` with every run of [`TOKEN_RUN`] or more token characters (ASCII
/// letters and digits, `_ + / = -`) replaced by `…`. A run that opens on
/// `/` keeps it, so a masked path still reads as a path and is dropped.
fn masked(text: &str) -> String {
    fn flush(out: &mut String, run: &mut String) {
        if run.chars().count() >= TOKEN_RUN {
            if run.starts_with('/') {
                out.push('/');
            }
            out.push('…');
        } else {
            out.push_str(run);
        }
        run.clear();
    }
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '/' | '=' | '-') {
            run.push(c);
        } else {
            flush(&mut out, &mut run);
            out.push(c);
        }
    }
    flush(&mut out, &mut run);
    out
}

/// All of `text` as a refusal quotes it: masked, then folded to one
/// bounded line with no path.
pub(crate) fn quoted(text: &str) -> String {
    public_reason(&masked(text)).trim_end().to_owned()
}

/// The first line of `text` that holds anything, as [`quoted`] shows it.
pub(crate) fn quoted_first_line(text: &str) -> String {
    quoted(text.trim().lines().next().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quote keeps its words and loses every run that could be a key or
    /// a token; a run one character short of the bound stays.
    #[test]
    fn a_quote_keeps_no_token_like_run() {
        assert_eq!(
            masked(
                "error: auth failed for sk-abcdefghijklmnopqrstuvwx with \
                 dGhpcyBpcyBhIGxvbmcgYmFzZTY0IHN0cmluZw== (abcdefghijklmnopqrs)"
            ),
            "error: auth failed for … with … (abcdefghijklmnopqrs)"
        );
        assert_eq!(
            quoted("unrecognized subcommand 'models'"),
            "unrecognized subcommand 'models'"
        );
        assert_eq!(masked(""), "");
    }

    /// A whole stream folds to one line; a path is dropped, a token masked.
    #[test]
    fn a_whole_stream_is_one_line_with_no_path_and_no_token() {
        assert_eq!(
            quoted(
                "error: invalid key ghp_abcdefghijklmnopqrstuvwxyz0123456789\n\
                 \tread from /Users/someone/.codex/auth.json\n"
            ),
            "error: invalid key … read from"
        );
    }

    /// The first line that holds anything is the one quoted.
    #[test]
    fn the_first_line_is_the_first_that_holds_anything() {
        assert_eq!(
            quoted_first_line(
                "\n  codex 0.160.1 token=abcdefghijklmnopqrstuvwxyz0123\nsecond line"
            ),
            "codex 0.160.1 …"
        );
        assert_eq!(quoted_first_line(""), "");
    }

    /// A path whose first run is masked keeps its leading `/`, so it is
    /// still read as a path and dropped.
    #[test]
    fn a_masked_path_is_still_dropped() {
        assert_eq!(
            masked("/Users/christopher-alexander/.codex/auth.json"),
            "/….codex/auth.json"
        );
        assert_eq!(
            quoted("read from /Users/christopher-alexander/.codex/auth.json"),
            "read from"
        );
        assert_eq!(
            quoted("read from `~/christopher-alexander-home/x`"),
            "read from"
        );
    }

    /// However long the stream, the quote stays bounded: the cut falls
    /// at the bound of a reason.
    #[test]
    fn a_long_stream_stays_bounded() {
        assert_eq!(quoted(&"word ".repeat(400)), "word ".repeat(48).trim_end());
        assert_eq!("word ".repeat(48).len(), crate::offer::MAX_REASON_BYTES);
    }
}
