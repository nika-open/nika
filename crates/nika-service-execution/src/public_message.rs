// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one bound of a diagnosis that leaves the process: a job's record, its settled event and
//! a door's refusal carry it (#2422).
//!
//! A sentence that says why a run failed is a few hundred bytes, so the bound keeps it whole.
//! Past the bound the text ends on a whole word and says that it was cut, with the place that
//! holds the rest when there is one: the run's trace and the task that failed. It says « the
//! rest », not « the whole text »: a tool's or a command's own words reach the journal already
//! limited to their end by the verb that ran them.

use crate::offer::cut_on_char_boundary;

/// The longest public diagnosis, the words that say it was cut included. A resident keeps every
/// job in one file of at most 16 MiB and forgets none by default, so the bound stays near what a
/// sentence needs, and a second copy keeps less ([`shortened_message`]).
const MAX_BYTES: usize = 1_024;

/// The longest copy of a diagnosis kept beside the whole one.
const COPY_MAX_BYTES: usize = 240;

/// `message` whole when it holds in the bound; otherwise its first words, then a marker that
/// says it was cut and, when `held_in` names it, where the rest is.
///
/// A message that went through this once is returned as it is.
#[must_use]
pub fn bounded_message(message: String, held_in: Option<&str>) -> String {
    cut(message, MAX_BYTES, held_in)
}

/// The first words of `message`, for a copy kept beside the whole text: at most 240 bytes, and
/// the same mark when it was cut. The short form of a short form is itself.
#[must_use]
pub fn shortened_message(message: &str) -> String {
    cut(message.to_owned(), COPY_MAX_BYTES, None)
}

fn cut(mut message: String, max: usize, held_in: Option<&str>) -> String {
    if message.len() <= max {
        return message;
    }
    let marker = held_in
        .map(|place| format!(" … [cut: the rest is in {place}]"))
        // A place longer than half the bound would leave no message to read.
        .filter(|marker| marker.len() <= max / 2)
        .unwrap_or_else(|| " … [cut]".to_owned());
    let room = max - marker.len();
    let between_words = message
        .get(room..)
        .is_some_and(|rest| rest.starts_with(char::is_whitespace));
    cut_on_char_boundary(&mut message, room);
    // A word longer than half the room is cut inside: ending before it would lose the message.
    if !between_words
        && let Some(end) = message.rfind(char::is_whitespace)
        && end >= room / 2
    {
        message.truncate(end);
    }
    message.truncate(message.trim_end().len());
    message.push_str(&marker);
    message
}

#[cfg(test)]
mod tests {
    use super::{COPY_MAX_BYTES, MAX_BYTES, bounded_message, shortened_message};

    const PLACE: &str = "trace `4f`, task `render`";

    /// A diagnosis of a few hundred bytes is whole, up to the bound itself.
    #[test]
    fn a_message_within_the_bound_is_whole() {
        for length in [0, 240, 241, 640, MAX_BYTES] {
            let raw = "w".repeat(length);
            assert_eq!(bounded_message(raw.clone(), Some(PLACE)), raw, "{length}");
        }
    }

    /// Past the bound, whole words, then the marker and the place of the rest; a second
    /// pass changes nothing.
    #[test]
    fn a_longer_message_ends_on_a_word_and_names_the_place() {
        let raw = (0..400)
            .map(|word| format!("word{word}"))
            .collect::<Vec<_>>()
            .join(" ");
        let cut = bounded_message(raw.clone(), Some(PLACE));
        let marker = " … [cut: the rest is in trace `4f`, task `render`]";
        let kept = cut.strip_suffix(marker).expect("the marker ends it");
        assert!(cut.len() <= MAX_BYTES, "{}", cut.len());
        assert!(
            cut.len() > MAX_BYTES - "word400 ".len(),
            "the room is used: {}",
            cut.len()
        );
        assert!(
            raw.strip_prefix(kept)
                .is_some_and(|rest| rest.starts_with(' ')),
            "a whole word ends it: {kept}"
        );
        assert_eq!(bounded_message(cut.clone(), None), cut);
        let unplaced = bounded_message(raw, None);
        assert!(unplaced.ends_with(" … [cut]"), "{unplaced}");
    }

    /// One word longer than the bound is cut inside, on a character boundary.
    #[test]
    fn one_oversized_word_is_cut_on_a_character_boundary() {
        let cut = bounded_message(format!("task `a`: {}", "€".repeat(1_000)), None);
        assert!(cut.len() <= MAX_BYTES, "{}", cut.len());
        let kept = cut.strip_suffix(" … [cut]").expect("the marker ends it");
        let euros = kept
            .strip_prefix("task `a`: ")
            .expect("the first words stay");
        assert!(euros.chars().all(|c| c == '€'), "{euros}");
        assert!(
            euros.len() > MAX_BYTES - 30,
            "the room is used: {}",
            euros.len()
        );
    }

    /// A copy keeps the first words on a whole word, says that it was cut, and is its own short
    /// form; a message that holds in it is whole.
    #[test]
    fn a_copy_keeps_the_first_words_and_is_its_own_short_form() {
        let whole = format!("task `render`: {}", "the image was not saved, ".repeat(20));
        let copy = shortened_message(&whole);
        let kept = copy.strip_suffix(" … [cut]").expect("the marker ends it");
        assert!(copy.len() <= COPY_MAX_BYTES, "{}", copy.len());
        assert!(copy.len() > COPY_MAX_BYTES - 10, "{}", copy.len());
        assert!(
            whole
                .strip_prefix(kept)
                .is_some_and(|rest| rest.starts_with(' ')),
            "a whole word ends it: {kept}"
        );
        assert_eq!(shortened_message(&copy), copy);
        let short = "w".repeat(COPY_MAX_BYTES);
        assert_eq!(shortened_message(&short), short);
    }

    /// A place that would leave no message to read is not named.
    #[test]
    fn a_place_longer_than_the_message_is_left_out() {
        let place = format!("task `{}`", "t".repeat(MAX_BYTES));
        let cut = bounded_message("word ".repeat(400), Some(&place));
        assert!(cut.len() <= MAX_BYTES, "{}", cut.len());
        assert!(cut.ends_with("word … [cut]"), "{cut}");
    }
}
