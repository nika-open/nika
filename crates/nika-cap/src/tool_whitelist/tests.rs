// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use proptest::prelude::*;

fn wl(patterns: &[&str]) -> ToolWhitelist {
    ToolWhitelist::new(patterns)
}

#[test]
fn exact_and_server_scoped_forms() {
    let list = wl(&["nika:read", "mcp:browser/*", "nika:done"]);
    assert!(list.admits("nika:read"));
    assert!(list.admits("nika:done"));
    assert!(list.admits("mcp:browser/click"));
    assert!(list.admits("mcp:browser/navigate"));
    assert!(!list.admits("nika:write"), "exact is exact");
    assert!(!list.admits("mcp:shell/run"), "server scope bounds");
    assert!(!list.admits("nika:read2"), "no implicit prefix");
}

#[test]
fn star_never_crosses_slash_or_colon() {
    // The spec's own example: mcp:browser/* matches mcp:browser/navigate
    // but NOT mcp:browser/tab/open.
    let server = wl(&["mcp:browser/*"]);
    assert!(server.admits("mcp:browser/navigate"));
    assert!(!server.admits("mcp:browser/tab/open"), "* stops at /");

    // The namespace colon is never crossed: nika:* stays in nika:.
    let ns = wl(&["nika:*"]);
    assert!(ns.admits("nika:read"));
    assert!(ns.admits("nika:done"));
    assert!(!ns.admits("mcp:browser/click"));
    assert!(!ns.admits("nika:a/b"), "* stops at / inside the namespace");

    // A bare * admits NO namespaced id (every real tool id carries `nika:`
    // or `mcp:`: least-privilege by construction).
    let bare = wl(&["*"]);
    assert!(!bare.admits("nika:read"));
    assert!(!bare.admits("mcp:browser/click"));
    assert!(bare.admits("plain"), "un-namespaced text only");
}

/// A `.` in an MCP tool name is an ordinary character, never a separator (spec 02): `mcp:files/*`
/// and `mcp:files/files.*` admit `files.read`; the dotted glob admits only names that start
/// with `files.`.
#[test]
fn a_dot_is_an_ordinary_character_of_a_tool_name() {
    let server = wl(&["mcp:files/*"]);
    assert!(server.admits("mcp:files/files.read"));
    let dotted = wl(&["mcp:files/files.*"]);
    assert!(dotted.admits("mcp:files/files.read"));
    assert!(dotted.admits("mcp:files/files.write"));
    assert!(!dotted.admits("mcp:files/read"));
    assert!(!dotted.admits("mcp:files/filesXread"), "`.` is literal");
    assert!(dotted.may_admit_prefixed("mcp:"));
}

#[test]
fn double_star_crosses_separators() {
    let deep = wl(&["mcp:browser/**"]);
    assert!(deep.admits("mcp:browser/navigate"));
    assert!(deep.admits("mcp:browser/tab/open"), "** crosses /");

    let universe = wl(&["**"]);
    assert!(universe.admits("nika:read"));
    assert!(universe.admits("mcp:browser/tab/open"));
}

/// The three inputs a review named: a `**` in the namespace, a `*` inside a
/// name, and a family taken back by later negations.
#[test]
fn the_reviewed_forms() {
    let namespace = wl(&["nika:**"]);
    assert!(namespace.admits("nika:fetch"));
    assert!(
        !namespace.admits("mcp:web/get"),
        "`nika:**` stays in `nika:`"
    );

    let inside = wl(&["nika:f*"]);
    assert!(inside.admits("nika:fetch"), "a `*` inside a name");
    assert!(!inside.admits("nika:read"));

    let carved = wl(&["nika:*", "!nika:fetch", "!nika:notify"]);
    assert!(!carved.admits("nika:fetch"), "the later negation wins");
    assert!(!carved.admits("nika:notify"));
    assert!(carved.admits("nika:read"));
}

#[test]
fn interleaved_double_star_then_bounded_star() {
    // The single-slot-backtrack counterexample: `**` swallows the
    // separator, the later bounded `*` matches the rest. A naive matcher
    // dead-ends the `*` on `/` and forgets the `**`.
    let mixed = wl(&["**a*b"]);
    assert!(mixed.admits("a/ab"), "** = `a/`, a, * = ``, b");
    assert!(mixed.admits("xx/yy/ab"), "** crosses both separators");
    assert!(!mixed.admits("a/ac"), "the trailing literal b still binds");

    // The reverse order (bounded then unbounded) is also exact.
    let rev = wl(&["mcp:*/**"]);
    assert!(rev.admits("mcp:browser/tab/open"));
    assert!(!rev.admits("mcp:browser"), "the literal / must be present");
}

#[test]
fn negation_and_order_last_match_wins() {
    // The spec's own example: allow the server, carve out navigate.
    let carved = wl(&["mcp:browser/*", "!mcp:browser/navigate"]);
    assert!(carved.admits("mcp:browser/click"));
    assert!(!carved.admits("mcp:browser/navigate"), "negation carves");

    // Later rules override earlier ones, both directions.
    let re_allowed = wl(&["!nika:read", "nika:read"]);
    assert!(re_allowed.admits("nika:read"), "later allow wins");
    let re_denied = wl(&["nika:*", "!nika:read"]);
    assert!(!re_denied.admits("nika:read"), "later deny wins");
    assert!(re_denied.admits("nika:write"));

    // A pure-negation list admits nothing (default-deny floor).
    let only_neg = wl(&["!nika:read"]);
    assert!(!only_neg.admits("nika:read"));
    assert!(!only_neg.admits("nika:write"));
}

#[test]
fn empty_is_default_deny() {
    let list = wl(&[]);
    assert!(list.is_empty());
    assert!(!list.admits("nika:read"));
    assert!(!list.admits(""));
    assert!(!list.may_admit_prefixed("mcp:"));
}

#[test]
fn interior_star_and_adjacent_stars() {
    let interior = wl(&["mcp:*/click"]);
    assert!(interior.admits("mcp:browser/click"));
    assert!(interior.admits("mcp:ui/click"));
    assert!(!interior.admits("mcp:browser/hover"));
    assert!(
        !interior.admits("mcp:a/b/click"),
        "the interior * cannot swallow a /"
    );

    let suffix = wl(&["*:done"]);
    assert!(suffix.admits("nika:done"), "* matches the namespace word");
    assert!(!suffix.admits("nika:done2"));
    assert!(!suffix.admits("a:b:done"), "* cannot swallow the first :");
}

/// The author's `tools:` position ranks the request order; a glob ranks at
/// ITS position for everything it admits, and a later negation removes
/// admission but never mints a rank.
#[test]
fn author_rank_follows_the_tools_list_order() {
    let done_first = wl(&["nika:done", "nika:read"]);
    assert!(done_first.author_rank("nika:done") < done_first.author_rank("nika:read"));
    let read_first = wl(&["nika:read", "nika:done"]);
    assert!(read_first.author_rank("nika:read") < read_first.author_rank("nika:done"));
    assert_eq!(read_first.author_rank("nika:write"), usize::MAX);

    let globbed = wl(&["nika:*", "!nika:write"]);
    assert_eq!(globbed.author_rank("nika:read"), 0);
    assert!(!globbed.admits("nika:write"));
}

/// The ids the check cannot enumerate (`mcp:` tools): a positive rule that
/// can reach the prefix, unless a later negation takes every such id back.
#[test]
fn may_admit_prefixed_reads_order_and_reach() {
    let mcp = |patterns: &[&str]| wl(patterns).may_admit_prefixed("mcp:");
    assert!(mcp(&["mcp:browser/*"]));
    assert!(mcp(&["mcp:**"]));
    assert!(mcp(&["**"]), "`**` reaches every namespace");
    assert!(
        mcp(&["*:**"]),
        "`*` takes the namespace word, `**` the rest"
    );
    assert!(
        mcp(&["mcp:x/y", "!mcp:x/z"]),
        "a narrower negation leaves `y`"
    );
    assert!(
        mcp(&["!mcp:**", "mcp:x/y"]),
        "a later rule wins over the negation"
    );
    assert!(!mcp(&["nika:*"]));
    assert!(!mcp(&["*"]), "a bare `*` cannot cross the colon");
    assert!(!mcp(&["m*"]), "`m*` stops before the colon");
    assert!(
        !mcp(&["mcp:**", "!mcp:**"]),
        "the later negation takes all back"
    );
    assert!(!mcp(&["mcp:a/*", "!**"]));
    assert!(!mcp(&["!mcp:a/b"]), "a negation alone admits nothing");
}

proptest! {
    /// Totality: any pattern × any candidate never panics (the candidate
    /// string is MODEL-controlled input).
    #[test]
    fn matcher_is_total(pattern in ".{0,24}", candidate in ".{0,24}") {
        let list = ToolWhitelist::new([pattern.as_str()]);
        let _ = list.admits(&candidate);
        let _ = list.may_admit_prefixed(&candidate);
    }

    /// Identity: a glob-free, negation-free pattern admits exactly itself.
    #[test]
    fn exact_patterns_admit_exactly_themselves(id in "[a-z:/_-]{1,16}") {
        prop_assume!(!id.contains('*'));
        let list = ToolWhitelist::new([id.as_str()]);
        let extended = format!("{id}x");
        prop_assert!(list.admits(&id));
        prop_assert!(!list.admits(&extended));
    }

    /// `prefix*` admits separator-free extensions and refuses any extension
    /// containing `/` or `:` (the canonical bound).
    #[test]
    fn star_bound_is_exact(prefix in "[a-z:]{1,8}", ext in "[a-z]{0,8}", sep in "[/:]") {
        let list = ToolWhitelist::new([format!("{prefix}*")]);
        let within = format!("{prefix}{ext}");
        let beyond = format!("{prefix}{ext}{sep}tail");
        prop_assert!(list.admits(&within));
        prop_assert!(!list.admits(&beyond));
    }

    /// `prefix**` admits EVERY extension, separators included.
    #[test]
    fn double_star_admits_everything(prefix in "[a-z:]{1,8}", ext in "[a-z/:]{0,12}") {
        let list = ToolWhitelist::new([format!("{prefix}**")]);
        let candidate = format!("{prefix}{ext}");
        prop_assert!(list.admits(&candidate));
    }

    /// Fail-closed: whenever the list admits an `mcp:` id, the prefix
    /// reading says it may.
    #[test]
    fn may_admit_prefixed_never_misses_an_admitted_id(
        rules in proptest::collection::vec("!?[mcpa:/*]{0,8}", 0..4),
        tail in "[mcpa:/]{0,6}",
    ) {
        let list = ToolWhitelist::new(&rules);
        let candidate = format!("mcp:{tail}");
        if list.admits(&candidate) {
            prop_assert!(list.may_admit_prefixed("mcp:"), "{rules:?} admits {candidate}");
        }
    }
}
