// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A duration beside a comparison (« more than 5 days late », « older than a week », « depuis
//! moins de 2 semaines ») bounds a condition on the items; it never says when the work runs.
//! Its words are set aside before a cadence, a time of day or a period multiple is read, so
//! « for every order more than 5 days late » states no schedule and « every Monday for the
//! orders more than 5 days late » states Monday alone. A counted period a quantifier opens
//! (« every 5 days », « tous les 15 jours »), or one counted inside the longer period a cadence
//! names (« every month on the last 3 days »), stays the cadence it is. EN and FR.

/// The units a duration counts, folded, each longer than the one before it.
const UNITS: &[&str] = &[
    "minute minutes",
    "hour hours heure heures",
    "day days jour jours",
    "week weeks semaine semaines",
    "month months mois",
    "quarter quarters trimestre trimestres",
    "year years an ans annee annees",
];

/// What joins a counted period to the period it is counted in (« every month on the last 3
/// days », « chaque mois les 3 derniers jours »).
const JOINS: &str = "on in during over within the its last past next first final sur dans pendant \
    au aux a les des ses l";

/// The counts [`crate::multiple::count`] leaves out: one, and the articles that say it.
const ONE: &str = "1 a an one un une";

/// What may stand between the count and its unit (« 5 business days »).
const KINDS: &str = "business working calendar full whole";

/// What makes a counted period a window by itself, on either side of the unit (« les 5 derniers
/// jours »).
const WINDOW: &str = "derniers dernieres prochains prochaines";

/// What opens, right after the unit, a place in a calendar or a frequency when a period follows
/// (« the last 2 days of every month », « at least 2 days a week »): the count is the
/// schedule's, and it keeps its question.
const PLACED: &str = "of in du de des before after avant apres a per par";

/// What may follow the unit without changing what it says (« 5 jours ouvrés de retard »).
const QUALIFIERS: &str = "ouvre ouvres ouvrable ouvrables calendaires pleins pleines entiers";

/// The comparisons that end right before the count.
const BEFORE: &[&str] = &[
    "more than",
    "less than",
    "fewer than",
    "greater than",
    "longer than",
    "shorter than",
    "older than",
    "newer than",
    "younger than",
    "at least",
    "at most",
    "up to",
    "over",
    "under",
    "within",
    "exceeding",
    "last",
    "past",
    "next",
    "late by",
    "overdue by",
    "plus de",
    "plus d",
    "moins de",
    "moins d",
    "au moins",
    "au plus",
    "jusqu a",
    "depuis",
    "il y a",
    "superieur a",
    "superieure a",
    "inferieur a",
    "inferieure a",
];

/// The comparisons that start right after the unit.
const AFTER: &[&str] = &[
    "late",
    "ago",
    "old",
    "older",
    "overdue",
    "past due",
    "or more",
    "or less",
    "or older",
    "de retard",
    "en retard",
    "d anciennete",
    "ou plus",
    "ou moins",
];

/// What opens a cadence or a frequency right before a count: never a comparison, whatever
/// follows (« every 5 days », « twice a day »).
const QUANTIFIERS: &[&str] = &[
    "every",
    "each",
    "chaque",
    "tous les",
    "toutes les",
    "tout les",
    "toute les",
    "once",
    "twice",
    "times",
    "fois",
];

/// What names the period a cadence repeats on, right before its unit.
const REPEATS: &[&str] = &["every", "each", "chaque", "tous les", "toutes les"];

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// How long the unit `word` is, among [`UNITS`].
fn length(word: &str) -> Option<usize> {
    UNITS.iter().position(|names| listed(names, word))
}

/// Whether `before` ends on the period a cadence repeats on, and a unit of `counted` length is
/// a part of it: the count says when in that period the work runs, and keeps its question.
fn inside(before: &[&str], counted: Option<usize>) -> bool {
    let Some(at) = before.iter().rposition(|word| !listed(JOINS, word)) else {
        return false;
    };
    let (Some(period), Some(head)) = (before.get(at), before.get(..at)) else {
        return false;
    };
    length(period).is_some() && length(period) > counted && ends(head, REPEATS)
}

/// Whether the words end on one of the phrases.
fn ends(words: &[&str], phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        let phrase: Vec<&str> = phrase.split(' ').collect();
        words.ends_with(&phrase)
    })
}

/// Whether the words start on one of the phrases.
fn starts(words: &[&str], phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        let phrase: Vec<&str> = phrase.split(' ').collect();
        words.starts_with(&phrase)
    })
}

/// A count and its unit written as one word (« 48h »).
fn fused(word: &str) -> bool {
    word.strip_suffix(['h', 'd', 'j'])
        .is_some_and(|count| !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()))
}

/// How many words of `words`, from the first, say one compared duration after the words
/// `before`; none when they say none.
fn compared(before: &[&str], words: &[&str]) -> Option<usize> {
    let first = words.first()?;
    if ends(before, QUANTIFIERS) {
        return None;
    }
    let is = |at: usize, list: &str| words.get(at).is_some_and(|w| listed(list, w));
    let mut end = 1;
    let mut window = false;
    let mut counted = length(if first.ends_with('h') { "hour" } else { "day" });
    if !fused(first) {
        if !listed(ONE, first) && crate::multiple::count(first).is_none() {
            return None;
        }
        while is(end, KINDS) || is(end, WINDOW) {
            window |= is(end, WINDOW);
            end += 1;
        }
        counted = words.get(end).and_then(|unit| length(unit));
        counted?;
        end += 1;
    }
    while is(end, QUALIFIERS) {
        end += 1;
    }
    let rest = words.get(end..)?;
    let placed = rest.first().is_some_and(|w| listed(PLACED, w))
        && rest.iter().skip(1).any(|w| length(w).is_some());
    let said = !placed && !inside(before, counted) && (window || ends(before, BEFORE));
    (starts(rest, AFTER) || said).then_some(end)
}

/// The words of a folded phrase without its compared durations. A word that holds an
/// apostrophe (« d'une ») is read by its parts and goes as one.
pub(crate) fn without_compared<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let parts: Vec<(usize, &str)> = (words.iter().enumerate())
        .flat_map(|(at, word)| word.split('\'').map(move |part| (at, part)))
        .filter(|(_, part)| !part.is_empty())
        .collect();
    let spoken: Vec<&str> = parts.iter().map(|(_, part)| *part).collect();
    let mut aside = vec![false; words.len()];
    let mut at = 0;
    while at < spoken.len() {
        let taken = compared(&spoken[..at], &spoken[at..]).unwrap_or(0);
        for (word, _) in parts.iter().skip(at).take(taken) {
            if let Some(aside) = aside.get_mut(*word) {
                *aside = true;
            }
        }
        at += taken.max(1);
    }
    (words.iter().zip(aside))
        .filter(|(_, aside)| !aside)
        .map(|(word, _)| *word)
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::multiple::unbindable;
    use crate::{TriggerForm, classify, phrase_words, schedule, stated_cadence};
    use nika_compile_reader::hot;

    /// The cadence, the time of day and the unbindable period a phrase states.
    fn read(phrase: &str) -> (Option<&'static str>, Option<String>, bool) {
        let folded = hot::fold(phrase);
        let words = phrase_words(&folded);
        let (cadence, at) = stated_cadence(&words);
        (cadence, at, unbindable(&words))
    }

    #[test]
    fn a_duration_beside_a_comparison_states_no_schedule() {
        for phrase in [
            "for every order in ./in/orders.json that is more than 5 days late",
            "for each invoice at least 2 weeks overdue",
            "for each ticket older than a week",
            "for each ticket opened within the last 48 hours",
            "for each file from the past 24h",
            "for every parcel sent 3 days ago",
            "for each invoice 10 business days late",
            "for each account two months old or more",
            "for each subscription ending in the next 30 days",
            "pour chaque facture avec plus de 5 jours de retard",
            "pour chaque commande passée depuis moins de 2 semaines",
            "pour chaque commande de plus d'une semaine",
            "pour chaque facture à 10 jours ouvrés de retard",
            "pour chaque ticket ouvert il y a 3 jours",
            "pour chaque client inscrit dans les 7 derniers jours",
            "chaque fichier vieux d'au moins un mois",
        ] {
            assert_eq!(read(phrase), (None, None, false), "{phrase}");
            assert_eq!(classify(phrase), TriggerForm::Distributive, "{phrase}");
        }
    }

    #[test]
    fn a_cadence_beside_a_compared_duration_is_the_only_one_read() {
        for (phrase, cadence, at) in [
            (
                "every monday for the invoices more than 5 days late",
                "weekly",
                None,
            ),
            (
                "every day at 9 for the tickets older than 2 weeks",
                "daily",
                Some("09:00"),
            ),
            (
                "chaque lundi à 8h pour les factures de plus de 5 jours de retard",
                "weekly",
                Some("08:00"),
            ),
            (
                "tous les matins pour les commandes de plus d'un mois",
                "daily",
                None,
            ),
            // The count is longer than the period, or bounds the items the period is about.
            (
                "every day at 9 for the next 2 weeks",
                "daily",
                Some("09:00"),
            ),
            ("every day in the next 30 days", "daily", None),
            (
                "every month for the invoices of the last 3 days",
                "monthly",
                None,
            ),
            ("chaque mois sur les 2 dernières années", "monthly", None),
        ] {
            let at = at.map(str::to_owned);
            assert_eq!(read(phrase), (Some(cadence), at, false), "{phrase}");
            assert_eq!(classify(phrase), TriggerForm::Schedule, "{phrase}");
        }
    }

    #[test]
    fn a_quantified_period_stays_the_cadence_it_is() {
        for (phrase, cadence, multiple) in [
            ("every 5 days", "daily", true),
            ("every 5 days late at night", "daily", true),
            ("each monday", "weekly", false),
            ("daily", "daily", false),
            ("every 2 hours", "hourly", false),
            ("one run a day", "daily", false),
            ("at least once a week", "weekly", false),
            ("twice a week", "weekly", true),
            ("tous les 15 jours", "daily", true),
            ("toutes les 2 semaines", "weekly", true),
            ("au moins une fois par jour", "daily", false),
            ("une semaine sur deux", "weekly", true),
            ("on the last 2 days of every month", "monthly", true),
            ("les 2 derniers jours du mois", "monthly", false),
            ("every month on the last 3 days", "monthly", true),
            ("every month, the last 3 days", "monthly", true),
            ("each month during its last 2 weeks", "weekly", true),
            ("chaque mois les 3 derniers jours", "monthly", false),
            ("tous les mois sur les 3 derniers jours", "monthly", false),
            (
                "at least 2 days before the end of every month",
                "monthly",
                true,
            ),
            ("at least 2 days a week", "weekly", true),
            ("the last day of every month", "monthly", false),
        ] {
            assert_eq!(read(phrase), (Some(cadence), None, multiple), "{phrase}");
            assert_eq!(classify(phrase), TriggerForm::Schedule, "{phrase}");
        }
        let hourly = schedule::fields("every 2 hours");
        assert_eq!(hourly.as_deref(), Some("0 */2 * * *"));
    }
}
