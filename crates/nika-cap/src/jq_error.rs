// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bound on the message of a jq runtime error, kept by every seam that reports one to a run.
//!
//! jq quotes the value it failed on whole (`cannot use <value> as string`), between the few
//! words that say what it could not do with it, and a value has no bound. jaq keeps the parts of
//! its error private, so a seam bounds the message, not the value inside it: the words that say
//! what failed stay at both ends.

use std::borrow::Cow;

/// How many characters of the message are kept at its head.
const HEAD: usize = 200;
/// How many are kept at its tail.
const TAIL: usize = 40;

/// The message of a jq runtime error within its bound. A message of more than 240 characters
/// keeps its first 200 and its last 40, an ellipsis between them, and states its full length
/// (`… (N characters in full)`); a shorter one is returned as it is. The bound counts
/// characters, so the cut never falls inside one.
#[must_use]
pub fn jq_error_within_bound(message: &str) -> Cow<'_, str> {
    let total = message.chars().count();
    if total <= HEAD + TAIL {
        return Cow::Borrowed(message);
    }
    let head: String = message.chars().take(HEAD).collect();
    let tail: String = message.chars().skip(total - TAIL).collect();
    Cow::Owned(format!("{head}…{tail} ({total} characters in full)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_within_the_bound_is_returned_as_it_is() {
        for message in [
            String::new(),
            "cannot use 30 as string".to_owned(),
            "x".repeat(240),
        ] {
            let kept = jq_error_within_bound(&message);
            assert!(matches!(kept, Cow::Borrowed(_)), "{}", message.len());
            assert_eq!(kept, message.as_str());
        }
        // 240 characters of two bytes each are within the bound too.
        let wide = "é".repeat(240);
        assert_eq!(jq_error_within_bound(&wide), wide.as_str());
    }

    #[test]
    fn a_longer_message_keeps_both_ends_and_states_its_length() {
        let said = format!("cannot use {} as string", "Q".repeat(4030));
        assert_eq!(
            jq_error_within_bound(&said),
            format!(
                "cannot use {}…{} as string (4051 characters in full)",
                "Q".repeat(189),
                "Q".repeat(30)
            )
        );
        // One character past the bound, cut between two characters of two bytes.
        assert_eq!(
            jq_error_within_bound(&"é".repeat(241)),
            format!(
                "{}…{} (241 characters in full)",
                "é".repeat(200),
                "é".repeat(40)
            )
        );
    }

    /// Whatever the length of the message, what is kept has a length of its own: the two ends,
    /// the ellipsis and the count.
    #[test]
    fn what_is_kept_does_not_grow_with_the_message() {
        for total in [241_usize, 4_051, 1_398_158] {
            let kept = jq_error_within_bound(&"x".repeat(total)).into_owned();
            let stated = format!(" ({total} characters in full)");
            assert_eq!(kept.chars().count(), 200 + 1 + 40 + stated.len(), "{total}");
            assert!(kept.ends_with(&stated), "{total}");
        }
    }
}
