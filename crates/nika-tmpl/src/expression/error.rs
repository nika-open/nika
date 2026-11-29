// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Expression-layer errors — lexing · parsing · template scanning.
//!
//! Offsets are byte offsets **relative to the expression / scanned
//! string start** — callers (the schema analyzer) translate to absolute
//! file spans and wrap into their own error types.
//!
//! Display + Error are hand-written (FCI-019 · the crate's zero-dep
//! law — same pattern as the scanner's own errors). Callable help comes
//! from the definitions used by the parsers and runtime dispatch.

use std::fmt;

/// An error from the CEL v0.1-subset expression layer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExprError {
    /// A character outside the grammar's alphabet.
    UnexpectedChar {
        /// The offending character.
        ch: char,
        /// Byte offset relative to the expression start.
        offset: usize,
    },

    /// A token where another was required.
    UnexpectedToken {
        /// What the parser found.
        found: String,
        /// What the grammar required.
        expected: String,
        /// Byte offset relative to the expression start.
        offset: usize,
    },

    /// An unterminated `'…'` / `"…"` string literal.
    UnterminatedString {
        /// Byte offset of the opening quote.
        offset: usize,
    },

    /// `a < b < c` — relations are non-associative (spec side
    /// constraint 3 · « Relations do not chain »).
    ChainedRelation {
        /// Byte offset of the second relational operator.
        offset: usize,
    },

    /// A call outside the parser-owned callable set.
    UnknownFunction {
        /// The attempted function name.
        name: String,
        /// Byte offset of the name.
        offset: usize,
    },

    /// Leftover input after a complete expression.
    TrailingInput {
        /// Byte offset where the leftover begins.
        offset: usize,
    },

    /// An empty (or whitespace-only) expression.
    EmptyExpression,

    /// A `${{` island with no closing `}}` (spec `04-variables.md`).
    UnterminatedTemplate {
        /// Byte offset of the `${{` opener.
        offset: usize,
    },

    /// An integer literal outside the subset's 64-bit range.
    IntegerOutOfRange {
        /// Byte offset where the literal starts.
        offset: usize,
    },

    /// An expression that nests (or chains) deeper than the parser admits —
    /// deep grouping `((((…))))` OR a wide flat `a || a || …` chain. Refused
    /// at parse so a later AST walker cannot overflow the native stack (the
    /// stack-overflow-`DoS` class · mirrors the runtime engine's cap).
    TooDeep {
        /// Byte offset where the depth limit was exceeded.
        offset: usize,
        /// The maximum nesting depth the parser admits.
        limit: usize,
    },
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // Arithmetic is reserved in the v0.1 subset (spec 03 §Expression language): the
            // author meant an operator, so name where the value can be computed. A `-` that opens
            // no number may also join the words of a key, which brackets read.
            Self::UnexpectedChar { ch: '-', offset } => write!(
                f,
                "unexpected character `-` at offset {offset} — arithmetic is not in the \
                 expression subset: compute the value in a `nika:jq` task and read its output; \
                 a key that holds a `-` is read in brackets, as `output['content-type']`"
            ),
            Self::UnexpectedChar { ch, offset } if matches!(ch, '+' | '*' | '/' | '%') => {
                write!(
                    f,
                    "unexpected character `{ch}` at offset {offset} — arithmetic is not in the \
                     expression subset: compute the value in a `nika:jq` task and read its output"
                )
            }
            Self::UnexpectedChar { ch, offset } => {
                write!(f, "unexpected character `{ch}` at offset {offset}")
            }
            Self::UnexpectedToken {
                found,
                expected,
                offset,
            } => write!(f, "expected {expected}, found {found} at offset {offset}"),
            Self::UnterminatedString { offset } => {
                write!(f, "unterminated string literal starting at offset {offset}")
            }
            Self::ChainedRelation { offset } => write!(
                f,
                "chained relation at offset {offset} — relations do not chain (use parentheses)"
            ),
            Self::UnknownFunction { name, offset } => write!(
                f,
                "unknown function `{name}` at offset {offset} — {}",
                crate::callable::CALLABLE_HELP
            ),
            Self::TrailingInput { offset } => write!(
                f,
                "trailing input at offset {offset} after a complete expression"
            ),
            Self::EmptyExpression => write!(f, "empty expression"),
            Self::UnterminatedTemplate { offset } => write!(
                f,
                "unterminated `${{{{` template island starting at offset {offset}"
            ),
            Self::IntegerOutOfRange { offset } => write!(
                f,
                "the integer at offset {offset} is out of range: the expression subset reads \
                 whole numbers from {} to {}",
                i64::MIN,
                i64::MAX
            ),
            Self::TooDeep { offset, limit } => write!(
                f,
                "expression nests too deeply at offset {offset} (limit {limit})"
            ),
        }
    }
}

impl std::error::Error for ExprError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_carries_offsets() {
        let err = ExprError::UnexpectedChar { ch: '@', offset: 3 };
        assert!(err.to_string().contains('@'));
        assert!(err.to_string().contains('3'));
    }

    #[test]
    fn unterminated_template_display_renders_opener() {
        let err = ExprError::UnterminatedTemplate { offset: 7 };
        assert!(err.to_string().contains("${{"), "{err}");
        assert!(err.to_string().contains('7'));
    }

    /// Pin error wording and offsets, including the corrected callable help.
    #[test]
    fn display_preserves_error_wording_and_offsets() {
        let cases: Vec<(ExprError, &str)> = vec![
            (
                ExprError::UnexpectedChar { ch: '@', offset: 3 },
                "unexpected character `@` at offset 3",
            ),
            (
                ExprError::UnexpectedChar { ch: '+', offset: 9 },
                "unexpected character `+` at offset 9 — arithmetic is not in the expression \
                 subset: compute the value in a `nika:jq` task and read its output",
            ),
            (
                ExprError::UnexpectedChar { ch: '-', offset: 9 },
                "unexpected character `-` at offset 9 — arithmetic is not in the expression \
                 subset: compute the value in a `nika:jq` task and read its output; a key that \
                 holds a `-` is read in brackets, as `output['content-type']`",
            ),
            (
                ExprError::IntegerOutOfRange { offset: 5 },
                "the integer at offset 5 is out of range: the expression subset reads whole \
                 numbers from -9223372036854775808 to 9223372036854775807",
            ),
            (
                ExprError::UnexpectedToken {
                    found: "`)`".to_owned(),
                    expected: "an operand".to_owned(),
                    offset: 9,
                },
                "expected an operand, found `)` at offset 9",
            ),
            (
                ExprError::UnterminatedString { offset: 4 },
                "unterminated string literal starting at offset 4",
            ),
            (
                ExprError::ChainedRelation { offset: 6 },
                "chained relation at offset 6 — relations do not chain (use parentheses)",
            ),
            (
                ExprError::UnknownFunction {
                    name: "len".to_owned(),
                    offset: 2,
                },
                "unknown function `len` at offset 2 — global functions: `size(x)`, `has(x)`; methods: `x.size()`, `x.contains(s)`, `x.startsWith(s)`, `x.endsWith(s)`",
            ),
            (
                ExprError::TrailingInput { offset: 11 },
                "trailing input at offset 11 after a complete expression",
            ),
            (ExprError::EmptyExpression, "empty expression"),
            (
                ExprError::UnterminatedTemplate { offset: 7 },
                "unterminated `${{` template island starting at offset 7",
            ),
            (
                ExprError::TooDeep {
                    offset: 40,
                    limit: 32,
                },
                "expression nests too deeply at offset 40 (limit 32)",
            ),
        ];
        for (err, expected) in cases {
            assert_eq!(err.to_string(), expected);
        }
    }

    /// What an expression too large for an integer and a key holding a `-` are told, read by the
    /// parser: the integer is out of range, and the key is read in brackets.
    #[test]
    fn an_integer_out_of_range_and_a_hyphenated_key_are_told_what_they_are() {
        let told = |expression: &str| {
            crate::expression::parse_expression(expression)
                .err()
                .map(|err| err.to_string())
        };
        assert_eq!(
            told("with.n == 99999999999999999999"),
            Some(
                "the integer at offset 10 is out of range: the expression subset reads whole \
                 numbers from -9223372036854775808 to 9223372036854775807"
                    .to_owned()
            )
        );
        assert_eq!(
            told("with.n == -9223372036854775808"),
            None,
            "the least integer"
        );
        let hyphenated = told("tasks.x.output.content-type").unwrap_or_default();
        assert!(
            hyphenated.contains("offset 22") && hyphenated.contains("`output['content-type']`"),
            "{hyphenated}"
        );
        assert_eq!(
            told("tasks.x.output['content-type']"),
            None,
            "the key in brackets"
        );
    }
}
