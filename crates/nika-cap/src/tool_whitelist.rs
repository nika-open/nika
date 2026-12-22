// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A list of tools: default-deny, gitignore-style globs (spec `02-verbs.md`
//! §Tool whitelist, a **portability invariant**: a v0.1-compliant engine MUST
//! implement these semantics canonically).
//!
//! ONE matcher for the two lists a workflow writes, an agent's `tools:` and
//! the grants of `permits.tools`, read by the runtime (the `agent:` verb
//! admits each tool call through it, the dispatch gate each tool) and by the
//! check, so the two cannot disagree on what a list admits. It lives here, at
//! L0, because both sides depend on this crate.
//!
//! Match rules (canonical, verbatim from the spec):
//! - `*` matches any sequence EXCEPT the path separator `/`, so
//!   `mcp:browser/*` admits `mcp:browser/navigate`, never
//!   `mcp:browser/tab/open`;
//! - the namespace colon is never crossed by `*` either: `nika:*` can never
//!   reach an `mcp:` tool, and a bare `*` admits NO namespaced id
//!   (least-privilege by construction);
//! - `**` matches any sequence including `/` (rare, use sparingly);
//! - order matters: LATER rules override earlier ones;
//! - negation via the `!` prefix (`["mcp:browser/*",
//!   "!mcp:browser/navigate"]` denies navigate).
//!
//! Absent/empty list = NO tools (the pure-conversation agent). The matcher is
//! TOTAL (any pattern × any candidate, never panics, O(n·m), property-tested:
//! the candidate is MODEL-controlled input).
//!
//! A grant list ([`ToolWhitelist::of_grants`]) reads each line, the order and
//! the `!` the same way, except the bare `*`, which a grant reads as every
//! tool. Where two grant lists compose, [`lists`] keeps what either denies.

pub(crate) mod lists;

/// One parsed rule: a glob pattern and its negation flag.
#[derive(Debug, Clone)]
struct Rule {
    tokens: Vec<Tok>,
    negated: bool,
}

/// A compiled list of tools (default-deny, last match wins).
#[derive(Debug, Clone)]
pub struct ToolWhitelist {
    rules: Vec<Rule>,
}

impl ToolWhitelist {
    /// Compile from the spec `tools:` list (empty = deny everything).
    #[must_use]
    pub fn new<S: AsRef<str>>(patterns: impl IntoIterator<Item = S>) -> Self {
        Self::read(patterns, compile)
    }

    /// Compile from the spec `permits.tools` list: the same rules, a bare `*` read as every tool.
    #[must_use]
    pub fn of_grants<S: AsRef<str>>(patterns: impl IntoIterator<Item = S>) -> Self {
        // Kept as the "every tool" grant until nika-open/nika-spec#463 decides.
        Self::read(patterns, |body| {
            compile(if body == "*" { "**" } else { body })
        })
    }

    fn read<S: AsRef<str>>(
        patterns: impl IntoIterator<Item = S>,
        tokens: impl Fn(&str) -> Vec<Tok>,
    ) -> Self {
        let rules = patterns
            .into_iter()
            .map(|raw| {
                let raw = raw.as_ref();
                let (negated, body) = match raw.strip_prefix('!') {
                    Some(rest) => (true, rest),
                    None => (false, raw),
                };
                Rule {
                    tokens: tokens(body),
                    negated,
                }
            })
            .collect();
        Self { rules }
    }

    /// Does the rule list admit this tool id? Every rule is consulted in
    /// order; the LAST matching rule decides (gitignore semantics). No match
    /// = denied (default-deny).
    #[must_use]
    pub fn admits(&self, tool: &str) -> bool {
        self.last_match(tool).is_some_and(|rule| !rule.negated)
    }

    /// Whether a `!` rule decides this tool id: the list says no, where a list that names it
    /// nowhere says nothing.
    pub(crate) fn denies(&self, tool: &str) -> bool {
        self.last_match(tool).is_some_and(|rule| rule.negated)
    }

    fn last_match(&self, tool: &str) -> Option<&Rule> {
        let candidate: Vec<char> = tool.chars().collect();
        (self.rules.iter().rev()).find(|rule| glob_match(&rule.tokens, &candidate))
    }

    /// True when the list is empty (the pure-conversation agent).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The index of the FIRST (non-negated) rule that matches: the author's
    /// `tools:` position. The request's tool order follows it (the offline
    /// mock rehearsal invokes the first granted tool, so the author's order
    /// is semantics there); a tool no positive rule names sorts last.
    #[must_use]
    pub fn author_rank(&self, tool: &str) -> usize {
        let candidate: Vec<char> = tool.chars().collect();
        self.rules
            .iter()
            .position(|rule| !rule.negated && glob_match(&rule.tokens, &candidate))
            .unwrap_or(usize::MAX)
    }

    /// May the list admit SOME tool id that begins with `prefix`? The check
    /// reads it for the ids it cannot enumerate (`mcp:` tools: their servers
    /// name them). True when a positive rule can match a string that begins
    /// with `prefix` and no later negated rule matches every such string.
    ///
    /// Fail-closed: it never answers `false` when [`Self::admits`] admits
    /// some `prefix…` id (property-tested), and it answers `true` when the
    /// only thing that takes those ids back is several later negations
    /// together (`["mcp:**", "!mcp:a*", "!mcp:[!a]*"]` cannot be written, but
    /// a union of narrower negations is not summed).
    #[must_use]
    pub fn may_admit_prefixed(&self, prefix: &str) -> bool {
        self.rules.iter().enumerate().any(|(at, rule)| {
            !rule.negated
                && !after_prefix(&rule.tokens, prefix).is_empty()
                && !self.rules[at + 1..]
                    .iter()
                    .any(|later| later.negated && covers_prefixed(&later.tokens, prefix))
        })
    }
}

/// Pattern token: literal char, `*` (bounded), or `**` (unbounded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tok {
    Lit(char),
    /// `*`: any run of characters EXCEPT `/` and `:`.
    Star,
    /// `**`: any run of characters, separators included.
    DoubleStar,
}

pub(crate) fn compile(pattern: &str) -> Vec<Tok> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' {
            if chars.get(i + 1) == Some(&'*') {
                tokens.push(Tok::DoubleStar);
                i += 2;
            } else {
                tokens.push(Tok::Star);
                i += 1;
            }
        } else {
            tokens.push(Tok::Lit(chars[i]));
            i += 1;
        }
    }
    tokens
}

/// May a bounded `*` swallow `c`? (`**` swallows anything.)
pub(crate) fn star_admits(c: char) -> bool {
    c != '/' && c != ':'
}

/// Whether the one glob `pattern` admits the tool id `id` in 02's reading.
#[cfg(test)]
pub(crate) fn pattern_admits(pattern: &str, id: &str) -> bool {
    let id: Vec<char> = id.chars().collect();
    glob_match(&compile(pattern), &id)
}

/// Glob match by one forward pass over the pattern: `reached[j]` holds
/// when the tokens read so far match `candidate[..j]`. O(n·m) time and
/// O(m) space, total, and CORRECT when bounded `*` and unbounded `**` are
/// interleaved (each token moves every reachable position at once, so an
/// earlier `**` is never forgotten when a later `*` dead-ends on a
/// separator: the `**a*b` vs `a/ab` class, pinned by test).
fn glob_match(pattern: &[Tok], candidate: &[char]) -> bool {
    let mut reached = vec![false; candidate.len() + 1];
    let mut next = reached.clone();
    reached[0] = true;
    for tok in pattern {
        match *tok {
            Tok::Lit(l) => {
                next[0] = false;
                for (j, &c) in candidate.iter().enumerate() {
                    next[j + 1] = reached[j] && c == l;
                }
            }
            // A star takes nothing, or one more admitted character.
            Tok::Star | Tok::DoubleStar => {
                next[0] = reached[0];
                for (j, &c) in candidate.iter().enumerate() {
                    let takes = *tok == Tok::DoubleStar || star_admits(c);
                    next[j + 1] = reached[j + 1] || (next[j] && takes);
                }
            }
        }
        std::mem::swap(&mut reached, &mut next);
    }
    reached[candidate.len()]
}

/// The pattern positions alive once `prefix` is consumed (an NFA run over
/// the tokens, a star staying on its own position). Empty when no string
/// that begins with `prefix` can match; any alive position can finish on
/// some suffix (a literal tail is spelled, a star takes nothing).
fn after_prefix(pattern: &[Tok], prefix: &str) -> Vec<usize> {
    let mut alive = closure(pattern, vec![0]);
    for c in prefix.chars() {
        let mut next = Vec::new();
        for &i in &alive {
            match pattern.get(i) {
                Some(Tok::Lit(l)) if *l == c => next.push(i + 1),
                Some(Tok::Star) if star_admits(c) => next.push(i),
                Some(Tok::DoubleStar) => next.push(i),
                _ => {}
            }
        }
        alive = closure(pattern, next);
        if alive.is_empty() {
            break;
        }
    }
    alive
}

/// Add every position a star can skip to, without consuming anything.
fn closure(pattern: &[Tok], mut alive: Vec<usize>) -> Vec<usize> {
    let mut at = 0;
    while at < alive.len() {
        let i = alive[at];
        if matches!(pattern.get(i), Some(Tok::Star | Tok::DoubleStar)) && !alive.contains(&(i + 1))
        {
            alive.push(i + 1);
        }
        at += 1;
    }
    alive.sort_unstable();
    alive.dedup();
    alive
}

/// Does the pattern match EVERY string that begins with `prefix`? Once the
/// prefix is consumed, a position from which only `**` tokens remain
/// matches any suffix.
fn covers_prefixed(pattern: &[Tok], prefix: &str) -> bool {
    after_prefix(pattern, prefix).into_iter().any(|i| {
        let rest = &pattern[i..];
        !rest.is_empty() && rest.iter().all(|t| *t == Tok::DoubleStar)
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
