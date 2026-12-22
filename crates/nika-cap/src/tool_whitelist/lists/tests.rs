// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use proptest::prelude::*;

use super::*;
use crate::{Permits, ToolGrant};

fn lines(list: &[&str]) -> Vec<String> {
    list.iter().map(|line| (*line).to_owned()).collect()
}

fn granting(list: &[String]) -> Permits {
    let mut permits = Permits::new();
    permits.tools = Some(list.to_vec());
    permits
}

/// Every tool the generated patterns can tell apart, pure builtins (`nika:hash` · `nika:jq`)
/// among them.
const IDS: &[&str] = &[
    "nika:read",
    "nika:write",
    "nika:hash",
    "nika:jq",
    "nika:a/read",
    "mcp:files/read",
    "mcp:files/write",
    "mcp:files/a/read",
    "mcp:web/read",
    "mcp:web/write",
];

fn pattern() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "*",
        "**",
        "nika:*",
        "nika:**",
        "nika:read",
        "nika:write",
        "nika:hash",
        "nika:jq",
        "nika:h*",
        "nika:*r*",
        "mcp:**",
        "mcp:*/*",
        "mcp:files/*",
        "mcp:files/**",
        "mcp:web/*",
        "mcp:*/read",
        "mcp:*/write",
        "mcp:files/read",
        "mcp:f*/r*",
    ])
}

fn list() -> impl Strategy<Value = Vec<String>> {
    let line = (pattern(), prop::bool::weighted(0.4))
        .prop_map(|(body, denies)| format!("{}{body}", if denies { "!" } else { "" }));
    prop::collection::vec(line, 0..6)
}

/// A list says yes, no, or nothing.
fn says(list: &[String], id: &str) -> Option<bool> {
    let read = ToolWhitelist::of_grants(list);
    match (read.admits(id), read.denies(id)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
        both => panic!("{list:?} says two things of {id}: {both:?}"),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4096))]

    /// What the meet admits both sides admit, and a tool either side denies the meet never admits.
    /// A pure builtin either side denies is denied, not only outside: it needs no grant.
    #[test]
    fn a_meet_keeps_both_grants_and_every_denial(a in list(), b in list()) {
        let met = granting(&a).intersect(&granting(&b)).tools.unwrap_or_default();
        for id in IDS {
            let (x, y) = (says(&a, id), says(&b, id));
            if says(&met, id) == Some(true) {
                prop_assert_eq!((x, y), (Some(true), Some(true)), "{} in {:?}", id, met);
            }
            if [x, y].contains(&Some(false)) && PURE_INTERNAL_TOOLS.contains(id) {
                prop_assert_eq!(says(&met, id), Some(false), "{} in {:?}", id, met);
            }
        }
    }

    /// The check meets caller and child, the run child and caller: the same list, line for line.
    #[test]
    fn a_meet_of_lists_that_deny_has_one_spelling(a in list(), b in list()) {
        prop_assume!(denies_any(&a) || denies_any(&b));
        prop_assert_eq!(meet(&a, &b), meet(&b, &a));
    }

    /// A list met with itself, or with one that grants everything, admits what it admits.
    #[test]
    fn a_meet_with_a_wider_side_loses_nothing(a in list()) {
        for other in [a.clone(), lines(&["**"])] {
            let met = granting(&a).intersect(&granting(&other)).tools.unwrap_or_default();
            for id in IDS {
                prop_assert_eq!(
                    says(&met, id) == Some(true), says(&a, id) == Some(true), "{} in {:?}", id, met
                );
            }
        }
    }

    /// The meet never grows past its two sides, so a chain of calls stays bounded.
    #[test]
    fn a_meet_stays_as_long_as_its_sides(a in list(), b in list()) {
        let met = granting(&a).intersect(&granting(&b)).tools.unwrap_or_default();
        prop_assert!(met.len() <= a.len() + b.len() + PURE_INTERNAL_TOOLS.len());
    }

    /// The join admits what either side admits.
    #[test]
    fn a_join_admits_what_either_side_admits(a in list(), b in list()) {
        let joined = granting(&a).union(&granting(&b)).tools.unwrap_or_default();
        for id in IDS {
            if says(&a, id) == Some(true) || says(&b, id) == Some(true) {
                prop_assert_eq!(says(&joined, id), Some(true), "{} in {:?}", id, joined);
            }
        }
    }

    /// An agent list that fits asks for nothing the grants refuse, and for one tool id the answer
    /// is the grant's own, with the line that decides it.
    #[test]
    fn a_list_that_fits_asks_for_nothing_refused(granted in list(), asked in list()) {
        let permits = granting(&granted);
        let held = permits.tool_grants(&asked);
        prop_assert_eq!(held.len(), asked.len());
        let fits = held.iter().all(|held| *held == ToolGrant::Granted);
        let reads = ToolWhitelist::new(&asked);
        for id in IDS {
            if fits && reads.admits(id) {
                prop_assert!(permits.allows_tool(id), "{} asked by {:?}", id, asked);
            }
            prop_assert_eq!(permits.covers_tool_pattern(id), permits.allows_tool(id));
            let held = permits.tool_grants(&[id])[0];
            let denied = matches!(held, ToolGrant::Denied(_));
            prop_assert_eq!(denied, says(&granted, id) == Some(false));
            if let ToolGrant::Denied(line) = held {
                prop_assert!(ToolWhitelist::of_grants([&line[1..]]).admits(id), "{} · {}", line, id);
            }
        }
    }

    /// Two patterns overlap exactly when a tool id matches both: a match is found, and a claim of
    /// none has no witness.
    #[test]
    fn overlapping_patterns_share_a_tool(
        a in "[ab*]{0,4}[:/]?[ab*]{0,3}", b in "[ab*]{0,4}[:/]?[ab*]{0,3}",
        id in "[ab]{0,3}[:/]?[ab]{0,3}",
    ) {
        let (left, right) = (super::super::compile(&a), super::super::compile(&b));
        prop_assert_eq!(overlap(&left, &right), overlap(&right, &left));
        let one = |glob: &str| ToolWhitelist::new([glob]).admits(&id);
        if one(&a) && one(&b) {
            prop_assert!(overlap(&left, &right), "{} matches {} and {}", id, a, b);
        }
    }
}

/// Lists no line of which denies keep the pattern meet and the pattern join, line for line.
#[test]
fn lists_without_a_denial_compose_as_before() {
    let (a, b) = (
        lines(&["nika:*", "mcp:*/read", "mcp:web/*"]),
        lines(&["nika:write", "mcp:files/read", "nika:read"]),
    );
    let (a, b) = (granting(&a), granting(&b));
    assert_eq!(
        a.intersect(&b).tools,
        Some(lines(&["nika:write", "mcp:files/read", "nika:read"]))
    );
    assert_eq!(
        a.union(&b).tools,
        Some(lines(&[
            "nika:*",
            "mcp:*/read",
            "mcp:web/*",
            "nika:write",
            "mcp:files/read",
            "nika:read"
        ]))
    );
    assert_eq!(a.intersect(&Permits::new()).tools, None);
}

/// A side that grants nothing still takes the other's denials, and a layered list keeps its layers.
#[test]
fn a_meet_reads_as_its_author_wrote_it() {
    for (a, b, met) in [
        (
            &["nika:*", "!nika:write"][..],
            &["nika:read"][..],
            &["nika:read", "!nika:write"][..],
        ),
        (&["nika:*", "!nika:hash"], &[], &["!nika:hash"]),
        (
            &["**", "!mcp:**", "mcp:files/*", "!mcp:files/delete"],
            &["mcp:*/*", "nika:read"],
            &["mcp:files/*", "nika:read", "!mcp:files/delete"],
        ),
    ] {
        assert_eq!(meet(&lines(a), &lines(b)), lines(met), "{a:?} · {b:?}");
    }
    let alone = granting(&lines(&["nika:*", "!nika:hash"])).intersect(&Permits::new());
    assert_eq!(alone.tools, Some(lines(&["!nika:hash"])));
}

#[test]
fn patterns_overlap_where_a_tool_matches_both() {
    for (a, b, shared) in [
        ("nika:*", "nika:write", true),
        ("nika:w*", "nika:*e", true),
        ("mcp:*/read", "mcp:files/*", true),
        ("nika:*", "mcp:*", false),
        ("nika:*", "nika:a/b", false),
        ("nika:**", "nika:a/b", true),
        ("*", "nika:read", false),
        ("nika:r*", "nika:w*", false),
        ("", "**", true),
    ] {
        let (left, right) = (super::super::compile(a), super::super::compile(b));
        assert_eq!(overlap(&left, &right), shared, "{a} · {b}");
        assert_eq!(overlap(&right, &left), shared, "{b} · {a}");
    }
}
