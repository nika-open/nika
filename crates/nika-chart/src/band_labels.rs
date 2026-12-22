// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The names under a row of bands: as many as a person can read, and no two that read the same
//! when the names differ. Two hundred names, each cut to one character, were a black band.

#![allow(clippy::cast_precision_loss)] // label counts → pixels

use crate::layout::LABEL_PX;
use crate::metrics::{measure, truncate, truncate_middle};

/// The fewest characters a cut name keeps before it stops naming anything.
const LEAST_CHARS: usize = 3;

/// The air between two names.
const AIR: f64 = 4.0;

/// The names drawn under a row of bands.
pub(crate) struct BandLabels {
    /// One name in this many is drawn.
    pub(crate) every: usize,
    /// The band each name stands under, and the name as drawn.
    pub(crate) drawn: Vec<(usize, String)>,
}

/// How a name is made to fit a width.
type Cut = fn(&str, f64, f64) -> String;

/// The names of `names`, one per band `step` wide, that fit. All of them first, whole or cut at
/// their end or in their middle; then whole names, one in two, in three and so on; then cut ones.
pub(crate) fn fit<S: AsRef<str>>(names: &[S], step: f64) -> BandLabels {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    let whole: Cut = |name, _, _| name.to_owned();
    let cuts: [Cut; 2] = [truncate, truncate_middle];
    let attempts = (cuts.iter().map(|cut| (1, *cut)))
        .chain((2..names.len()).map(|every| (every, whole)))
        .chain((2..names.len()).flat_map(|every| cuts.map(|cut| (every, cut))));
    for (every, cut) in attempts {
        let room = step * (every as f64) - AIR;
        let drawn: Vec<(usize, String)> = (names.iter().enumerate())
            .step_by(every)
            .map(|(band, name)| (band, cut(name, LABEL_PX, room)))
            .collect();
        if readable(&names, &drawn, room) {
            return BandLabels { every, drawn };
        }
    }
    let widest = step * (names.len() as f64) - AIR;
    BandLabels {
        every: names.len().max(1),
        drawn: (names.first().iter())
            .map(|name| (0, truncate_middle(name, LABEL_PX, widest)))
            .collect(),
    }
}

/// Whether every drawn name fits and still names something, and two that read the same are the
/// same.
fn readable(names: &[&str], drawn: &[(usize, String)], room: f64) -> bool {
    let mut seen = std::collections::BTreeMap::new();
    drawn.iter().all(|(band, text)| {
        let Some(name) = names.get(*band).copied() else {
            return false;
        };
        let fits = if text == name {
            measure(text, LABEL_PX) <= room
        } else {
            text.chars().count() > LEAST_CHARS
        };
        fits && *seen.entry(text.as_str()).or_insert(name) == name
    })
}

/// What a person is told when names were left out, with how many the width holds.
pub(crate) fn note(names: usize, labels: &BandLabels, width: f64) -> Option<String> {
    (labels.every > 1).then(|| {
        let widest = (labels.drawn.iter())
            .map(|(_, text)| measure(text, LABEL_PX) + AIR)
            .fold(LABEL_PX, f64::max);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a small count
        let hold = (width / widest).floor().max(1.0) as usize;
        format!(
            "chart-labels-thinned · {names} categories, one name in {} is drawn: about {hold} fit \
             this width — widen the canvas (`width:`), or chart fewer categories",
            labels.every
        )
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn names_that_fit_are_drawn_whole() {
        let labels = fit(&["fetch", "jq", "infer"], 100.0);
        assert_eq!(labels.every, 1);
        assert_eq!(
            labels.drawn,
            [
                (0, "fetch".to_owned()),
                (1, "jq".to_owned()),
                (2, "infer".to_owned())
            ]
        );
        assert_eq!(note(3, &labels, 300.0), None);
        assert!(fit::<&str>(&[], 10.0).drawn.is_empty());
        // One name takes the whole width.
        assert_eq!(fit(&["a-long-name"], 30.0).drawn.len(), 1);
    }

    #[test]
    fn two_hundred_names_are_thinned_until_they_read() {
        let names: Vec<String> = (0..200).map(|i| format!("page-{i:03}")).collect();
        let labels = fit(&names, 470.0 / 200.0);
        assert!(labels.every > 5, "{}", labels.every);
        for (band, name) in &labels.drawn {
            assert_eq!(*name, names[*band], "drawn whole");
        }
        for pair in labels.drawn.windows(2) {
            let [(left, name), (right, _)] = pair else {
                continue;
            };
            let apart = (right - left) as f64 * 470.0 / 200.0;
            assert!(measure(name, LABEL_PX) <= apart, "{name} overlaps the next");
        }
        let said = note(200, &labels, 470.0).expect("a note");
        assert!(
            said.contains("200 categories")
                && said.contains(&format!("one name in {}", labels.every)),
            "{said}"
        );
    }

    #[test]
    fn long_names_that_differ_at_their_end_stay_apart() {
        let names = [
            "aggregate-metrics-collector-eu",
            "aggregate-metrics-collector-us",
        ];
        let labels = fit(&names, 90.0);
        assert_eq!(labels.every, 1);
        let texts: Vec<&str> = labels.drawn.iter().map(|(_, t)| t.as_str()).collect();
        assert!(
            texts[0].ends_with("-eu") && texts[1].ends_with("-us"),
            "{texts:?}"
        );
        // One category under two bars is one name, drawn twice.
        assert_eq!(fit(&["lun", "lun"], 60.0).drawn.len(), 2);
    }
}
