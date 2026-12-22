// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One list of grants against another: whether it grants what a list asks for, and the list two
//! boundaries compose into when one of them denies a tool (`!`).
//!
//! A list is ordered, so the meet of two lists that deny is written back as an ordered list. It
//! may leave out a tool both sides admit, and never admits one either side does not. Lists without
//! a `!` line keep the pattern meet of [`crate::Permits::intersect`].

use std::cmp::Reverse;
use std::collections::BTreeSet;

use super::{Rule, Tok, ToolWhitelist, star_admits};
use crate::effect::PURE_INTERNAL_TOOLS;
use crate::subsume::covers;

/// Whether the list holds a `!` line.
pub(crate) fn denies_any(list: &[String]) -> bool {
    list.iter().any(|line| line.starts_with('!'))
}

impl ToolWhitelist {
    /// Whether these grants hold every tool each entry of `asked` asks for, a tool a later `!`
    /// entry of `asked` denies left out. `Err` names the last `!` rule that denies one of them, or
    /// nothing when no grant contains the entry and no rule denies it whole.
    pub(crate) fn grants_each(&self, asked: &Self) -> Vec<Result<(), Option<usize>>> {
        (asked.rules.iter().enumerate())
            .map(|(at, entry)| self.grants_entry(entry, &asked.rules[at + 1..]))
            .collect()
    }

    /// [`Self::grants_each`] for `entry`, which the rules `later` follow in its own list.
    fn grants_entry(&self, entry: &Rule, later: &[Rule]) -> Result<(), Option<usize>> {
        if entry.negated {
            return Ok(());
        }
        let asked_all_the_same = |denial: &Rule| {
            !(later.iter()).any(|rule| rule.negated && covers(&rule.tokens, &denial.tokens))
        };
        let Some(live) = self.denials_of(&entry.tokens) else {
            return Err(self.rules.iter().rposition(|rule| {
                rule.negated && covers(&rule.tokens, &entry.tokens) && asked_all_the_same(rule)
            }));
        };
        match (live.into_iter().rev()).find(|&line| asked_all_the_same(&self.rules[line])) {
            None => Ok(()),
            denied => Err(denied),
        }
    }

    /// Whether these grants hold every tool of the grants `asked`.
    fn grants(&self, asked: &Self) -> bool {
        self.grants_each(asked).iter().all(Result::is_ok)
    }

    /// The `!` rules that take back a tool of `pattern` once the last rule that contains it has
    /// granted it, one a later rule grants again whole left out. `None`: no rule contains it.
    fn denials_of(&self, pattern: &[Tok]) -> Option<Vec<usize>> {
        let granted =
            (self.rules.iter()).rposition(|rule| !rule.negated && covers(&rule.tokens, pattern))?;
        let denials = (granted + 1..self.rules.len()).filter(|&at| {
            let rule = &self.rules[at];
            rule.negated && overlap(&rule.tokens, pattern) && !self.granted_again(at)
        });
        Some(denials.collect())
    }

    /// Whether a rule after the `!` rule `at` grants everything it denies.
    fn granted_again(&self, at: usize) -> bool {
        (self.rules[at + 1..].iter())
            .any(|later| !later.negated && covers(&later.tokens, &self.rules[at].tokens))
    }

    /// Whether no rule after the `!` rule `at` grants a tool it denies: it denies all it names.
    fn denies_whole(&self, at: usize) -> bool {
        !(self.rules[at + 1..].iter())
            .any(|later| !later.negated && overlap(&later.tokens, &self.rules[at].tokens))
    }
}

/// One of the two lists that compose, as written and compiled.
type Side<'a> = (&'a [String], &'a ToolWhitelist);

/// What both lists grant, and what either denies.
///
/// The list of the side the other one holds whole; else [`common`]. Then the lines of either side
/// that deny all they name, and each pure builtin either side denies: such a builtin runs without
/// a grant, so only a line of the meet can still deny it.
pub(crate) fn meet(a: &[String], b: &[String]) -> Vec<String> {
    // One order for both: the check meets caller and child, the run child and caller.
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let (x, y) = (ToolWhitelist::of_grants(a), ToolWhitelist::of_grants(b));
    let sides = [(a, &x), (b, &y)];
    let mut met: Vec<&str> = if y.grants(&x) {
        a.iter().map(String::as_str).collect()
    } else if x.grants(&y) {
        b.iter().map(String::as_str).collect()
    } else {
        common(sides)
    };
    for (list, rules) in sides {
        let whole = (list.iter().enumerate())
            .filter(|(at, line)| line.starts_with('!') && rules.denies_whole(*at));
        met.extend(whole.map(|(_, line)| line.as_str()));
    }
    let mut met = last_of_each(&met);
    let read = ToolWhitelist::of_grants(&met);
    let denied = (PURE_INTERNAL_TOOLS.iter())
        .filter(|tool| (x.denies(tool) || y.denies(tool)) && !read.denies(tool));
    met.extend(denied.map(|tool| format!("!{tool}")));
    met
}

/// Each pattern of either side that a rule of both contains, followed by the `!` lines of either
/// that take back a tool of it, the wider patterns first. One a line takes back whole is left out.
fn common(sides: [Side<'_>; 2]) -> Vec<&str> {
    let mut kept: Vec<(&str, &[Tok], Vec<&str>)> = Vec::new();
    for (list, rules) in sides {
        for (line, rule) in list.iter().zip(&rules.rules) {
            if rule.negated || kept.iter().any(|(known, ..)| *known == line) {
                continue;
            }
            if let Some(denials) = taken_back(sides, &rule.tokens) {
                kept.push((line, &rule.tokens, denials));
            }
        }
    }
    let within = |wide: &[Tok]| (kept.iter().filter(|(_, narrow, _)| covers(wide, narrow))).count();
    let mut order: Vec<usize> = (0..kept.len()).collect();
    order.sort_by_cached_key(|&at| Reverse(within(kept[at].1)));
    (order.into_iter())
        .flat_map(|at| std::iter::once(kept[at].0).chain(kept[at].2.iter().copied()))
        .collect()
}

/// The `!` lines of either side that take back a tool of `pattern`, which a rule of both contains.
/// `None`: one side grants none of it.
fn taken_back<'a>(sides: [Side<'a>; 2], pattern: &[Tok]) -> Option<Vec<&'a str>> {
    let mut denials = Vec::new();
    for (list, rules) in sides {
        for at in rules.denials_of(pattern)? {
            if covers(&rules.rules[at].tokens, pattern) {
                return None;
            }
            denials.push(list[at].as_str());
        }
    }
    Some(denials)
}

/// A list that grants what either list grants. It may grant a tool one denies and the other does
/// not name.
pub(crate) fn join(a: &[String], b: &[String]) -> Vec<String> {
    let (x, y) = (ToolWhitelist::of_grants(a), ToolWhitelist::of_grants(b));
    if x.grants(&y) {
        return a.to_vec();
    }
    if y.grants(&x) {
        return b.to_vec();
    }
    let granted = b.iter().filter(|line| !line.starts_with('!'));
    let lines: Vec<&str> = a.iter().chain(granted).map(String::as_str).collect();
    last_of_each(&lines)
}

/// Each line at its last place: an earlier one never decides, for the later one matches the same.
fn last_of_each(lines: &[&str]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out: Vec<String> = (lines.iter().rev())
        .filter(|line| seen.insert(**line))
        .map(|line| (*line).to_owned())
        .collect();
    out.reverse();
    out
}

/// Whether some tool id matches both patterns: one pass over the pairs of positions, where a star
/// takes nothing or a character the other side takes at the same time. O(|a|·|b|).
fn overlap(a: &[Tok], b: &[Tok]) -> bool {
    let takes = |star: Option<&Tok>, c: char| match star {
        Some(Tok::Star) => star_admits(c),
        Some(Tok::DoubleStar) => true,
        _ => false,
    };
    let is_star = |tok: Option<&Tok>| matches!(tok, Some(Tok::Star | Tok::DoubleStar));
    let width = b.len() + 1;
    let mut reached = vec![false; (a.len() + 1) * width];
    reached[0] = true;
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            if !reached[i * width + j] {
                continue;
            }
            let (left, right) = (a.get(i), b.get(j));
            if let (Some(Tok::Lit(c)), Some(Tok::Lit(d))) = (left, right) {
                if c == d {
                    reached[(i + 1) * width + j + 1] = true;
                }
                continue;
            }
            if is_star(left) || matches!(left, Some(Tok::Lit(c)) if takes(right, *c)) {
                reached[(i + 1) * width + j] = true;
            }
            if is_star(right) || matches!(right, Some(Tok::Lit(d)) if takes(left, *d)) {
                reached[i * width + j + 1] = true;
            }
        }
    }
    reached[a.len() * width + b.len()]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
