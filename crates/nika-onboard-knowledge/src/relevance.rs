// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! How close each recalled row is to the request, as a share of the closest row of its kind.
//!
//! The recall reaches a row through one shared word or one shared pattern, so it says what may
//! serve, never how much: on a one-sentence request it reached 209 rows, 860 KB of them. This
//! module orders what was reached by two facts a row has: its own words (BM25), and the patterns
//! it realizes among those the request's families recommend, each weighed by how few blocks
//! realize it (a pattern every block has says nothing), over the square root of how many the
//! block realizes in all (a block of everything is close to nothing in particular). A share is
//! relative to the request's own best row, so there is no count and no byte limit to tune.

use std::collections::BTreeMap;

use nika_compile_seats::foundry::recall::{rank, text_of};
use serde_json::Value;

use super::Snapshot;

/// Rows by id, each with its share of the closest row of its kind (1.0).
pub(super) type Shares = BTreeMap<String, f64>;

/// A count of rows as a number: a release holds hundreds, far below where a `u32` ends.
fn number(count: usize) -> f64 {
    u32::try_from(count).map_or(f64::from(u32::MAX), f64::from)
}

/// Each score as a share of the best one.
fn shares(mut scores: Shares) -> Shares {
    let best = scores.values().copied().fold(0.0_f64, f64::max);
    if best > 0.0 {
        for score in scores.values_mut() {
            *score /= best;
        }
    }
    scores
}

/// Two ways to be close, added.
fn both(mut one: Shares, other: Shares) -> Shares {
    for (id, score) in other {
        *one.entry(id).or_insert(0.0) += score;
    }
    one
}

/// A share as a record says it, rounded down: a row under the limit never reads as on it.
pub(super) fn said(share: f64) -> String {
    format!("{:.2}", (share * 100.0).floor() / 100.0)
}

impl Snapshot {
    /// The share of every block, example and skill the recall can reach for `intent`, whose
    /// `families` and `examples` the door already ranked: a held-out example is not among them, so
    /// no visible one is measured against a row nobody reads.
    pub(super) fn shares(
        &self,
        intent: &str,
        families: &[(String, f64)],
        examples: &[(String, f64)],
    ) -> Shares {
        let top = families.first().map_or(1.0, |(_, score)| *score);
        let family: Shares = (families.iter())
            .map(|(id, score)| (id.clone(), score / top))
            .collect();
        let words = |kind: &str, fields: &[&str]| -> Shares {
            let ranked = rank(intent, self.rows(kind), |row| text_of(row, fields));
            shares(ranked.into_iter().collect())
        };
        let mut recommended = Shares::new();
        for (id, share) in &family {
            for (pattern, _) in self.family_patterns(id) {
                let held = recommended.entry(pattern).or_insert(0.0);
                *held = held.max(*share);
            }
        }
        let patterns = both(
            shares(recommended),
            words("patterns", &["title", "purpose", "notes"]),
        );
        let blocks = both(
            shares(self.realized(&patterns)),
            words("blocks", &["title", "purpose"]),
        );
        let by_family: Shares = (self.rows("skills").iter())
            .filter_map(|row| {
                let share = family.get(row.get("family").and_then(Value::as_str)?)?;
                Some((row.get("id")?.as_str()?.to_owned(), *share))
            })
            .collect();
        let skills = both(by_family, words("skills", &["title", "scope", "when"]));
        let mut all = shares(blocks);
        all.extend(shares(examples.iter().cloned().collect()));
        all.extend(shares(skills));
        all
    }

    /// How much of `patterns` each block realizes.
    fn realized(&self, patterns: &Shares) -> Shares {
        let blocks = number(self.rows("blocks").len());
        let mut covered = Shares::new();
        for (pattern, share) in patterns {
            let realizing = self.sources(pattern, "REALIZES");
            let having = number(realizing.len());
            let rare = ((blocks - having + 0.5) / (having + 0.5)).ln_1p();
            for block in realizing {
                *covered.entry(block.to_owned()).or_insert(0.0) += share * rare;
            }
        }
        for (block, score) in &mut covered {
            *score /= number(self.targets(block, "REALIZES").len().max(1)).sqrt();
        }
        covered
    }
}
