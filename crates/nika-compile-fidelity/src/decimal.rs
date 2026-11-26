// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Exact decimal laws emitted by the compiler; pure jq text, never evaluated here.
//! The same laws guard source transport, ordering and arithmetic in the assembled workflow.

/// Exact order keys, rank cuts and JSON number transport guards.
pub const ORDER: &str = include_str!("decimal/order.jq");

/// Bounded exact sums, averages and stated roundings, after [`ORDER`].
/// A result is emitted only where a JSON number carries it exactly.
pub const ARITHMETIC: &str = include_str!("decimal/arithmetic.jq");

#[cfg(test)]
mod tests {
    use super::{ARITHMETIC, ORDER};

    /// A compiled transform writes these laws in front of its rule, and `check`, the builtin and
    /// the compiler's own verifier refuse a program past the shared jq bound. The laws, each
    /// definition counted once as deep as its body, leave room for a rule of forty stages.
    #[test]
    fn the_laws_and_a_rule_after_them_pass_the_jq_bound() {
        let rule = vec![".a"; 40].join(" | ");
        for laws in [ORDER.to_owned(), format!("{ORDER}\n{ARITHMETIC}")] {
            assert_eq!(
                nika_cap::jq_program_bound(&format!("{laws}\n{rule}")),
                Ok(()),
                "{}",
                laws.len()
            );
        }
    }
}
