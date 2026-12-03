// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tool whitelist: default-deny, gitignore-style globs (spec §3,
//! `02-verbs.md` §Tool whitelist, a **portability invariant**: a
//! v0.1-compliant engine MUST implement these semantics canonically).
//!
//! The matcher is [`nika_cap::ToolWhitelist`]: `*` stops at `/` and `:`,
//! `**` crosses them, the LAST matching rule decides and `!` negates. It
//! lives at L0 so the check reads an agent's list with the same matcher this
//! verb admits each call through (the order and trifecta laws judge what the
//! agent can call at run). This type keeps the verb's public surface.
//!
//! Absent/empty list = NO tools (the pure-conversation agent). The matcher
//! is TOTAL: any pattern × any candidate, never panics, O(n·m).

/// A compiled whitelist (default-deny, last-match-wins).
#[derive(Debug, Clone)]
pub struct Whitelist {
    inner: nika_cap::ToolWhitelist,
}

impl Whitelist {
    /// Compile from the spec `tools:` list (empty = deny everything).
    #[must_use]
    pub fn new(patterns: &[String]) -> Self {
        Self {
            inner: nika_cap::ToolWhitelist::new(patterns),
        }
    }

    /// Does the rule list admit this tool id? Every rule is consulted in
    /// order; the LAST matching rule decides (gitignore semantics). No
    /// match = denied (default-deny).
    #[must_use]
    pub fn admits(&self, tool: &str) -> bool {
        self.inner.admits(tool)
    }

    /// True when the list is empty (the pure-conversation agent).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// The index of the FIRST (non-negated) rule that matches: the
    /// author's `tools:` position. The request's tool order follows it
    /// (the offline mock rehearsal invokes the first granted tool, so
    /// the author's order is semantics there · gauntlet 2026-07-31); a
    /// tool no positive rule names sorts last.
    #[must_use]
    pub fn author_rank(&self, tool: &str) -> usize {
        self.inner.author_rank(tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wl(patterns: &[&str]) -> Whitelist {
        let owned: Vec<String> = patterns.iter().map(|s| (*s).to_owned()).collect();
        Whitelist::new(&owned)
    }

    /// The verb admits through the shared matcher (its own tests live in
    /// `nika_cap::ToolWhitelist`): the spec's forms, read the same way.
    #[test]
    fn the_verb_reads_the_shared_matcher() {
        let carved = wl(&["mcp:browser/*", "!mcp:browser/navigate", "nika:f*"]);
        assert!(carved.admits("mcp:browser/click"));
        assert!(!carved.admits("mcp:browser/navigate"), "negation carves");
        assert!(!carved.admits("mcp:browser/tab/open"), "* stops at /");
        assert!(carved.admits("nika:fetch"), "a `*` inside a name");
        assert!(
            !wl(&["*"]).admits("nika:read"),
            "a bare * admits no namespaced id"
        );
        assert!(wl(&["nika:**"]).admits("nika:fetch"));
        assert!(wl(&[]).is_empty());
        let check = nika_cap::ToolWhitelist::new(["nika:*", "!nika:fetch"]);
        let verb = wl(&["nika:*", "!nika:fetch"]);
        for tool in ["nika:fetch", "nika:read", "mcp:x/y"] {
            assert_eq!(verb.admits(tool), check.admits(tool), "{tool}");
        }
    }
}

#[cfg(test)]
mod author_rank_tests {
    use super::*;

    /// The author's `tools:` position ranks the request order — done
    /// listed first ranks first (the offline-rehearsal door), read
    /// listed first ranks first, and an unnamed tool sorts last.
    #[test]
    fn author_rank_follows_the_tools_list_order() {
        let done_first = Whitelist::new(&["nika:done".into(), "nika:read".into()]);
        assert!(done_first.author_rank("nika:done") < done_first.author_rank("nika:read"));

        let read_first = Whitelist::new(&["nika:read".into(), "nika:done".into()]);
        assert!(read_first.author_rank("nika:read") < read_first.author_rank("nika:done"));
        assert_eq!(read_first.author_rank("nika:write"), usize::MAX);

        // A glob ranks at ITS position for everything it admits; a later
        // negation removes admission but never mints a rank.
        let globbed = Whitelist::new(&["nika:*".into(), "!nika:write".into()]);
        assert_eq!(globbed.author_rank("nika:read"), 0);
        assert!(!globbed.admits("nika:write"));
    }
}
