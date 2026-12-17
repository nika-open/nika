// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The options law of an `infer:` classification (spec 02 §Classification), in one place: the
//! parser judges a literal mapping with it, the check judges a constant's value with it, and the
//! run judges a rendered mapping with it before any provider call. Pure and allocation-light.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The most options a classification offers of its own (`none` may add one more).
pub const MAX_OPTIONS: usize = 32;

/// The key of the option `none:` adds, « none of the options fits ». The task's own options never
/// use it, whatever `none:` says.
pub const NONE_KEY: &str = "none";

/// The criterion `none` carries where a choice interface has no « none of these » of its own.
pub const NONE_CRITERION: &str = "none of the other options fits";

/// The schema id of the `infer_classified` trace record (spec 17 §Classification records).
pub const RECORD_SCHEMA: &str = "nika/infer-classification@1";

/// Where a decision model answers, said by every refusal of one named where it cannot be asked
/// (spec 02 §Decision models · #2368): the check's, the launch's and the run's.
pub const DECISION_ANSWERS: &str =
    "an infer: with classify:, `nika compile --decision-model` and the Session ask one";

/// Whether `key` is an option key: `^[a-z][a-z0-9_]*$`, the task-id pattern, so the key reads
/// the same in CEL, in jq and in a path.
#[must_use]
pub fn is_option_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The fewest options a classification offers of its own: one is a question when `none` is
/// offered (« is this X? »), two under `none: false`.
#[must_use]
pub const fn least_options(offers_none: bool) -> usize {
    if offers_none { 1 } else { 2 }
}

/// The options law over one mapping, each entry its key and its criterion (`None` for a value
/// that is not a string). Returns one detail per breach, empty when the mapping is lawful: the
/// entry count against `none:`, a key off the pattern or `none`, a criterion that is not a
/// non-empty string.
#[must_use]
pub fn options_findings<'a, I>(entries: I, offers_none: bool) -> Vec<String>
where
    I: IntoIterator<Item = (&'a str, Option<&'a str>)>,
{
    let mut findings = Vec::new();
    let mut count = 0_usize;
    for (key, criterion) in entries {
        count += 1;
        if !is_option_key(key) {
            findings.push(format!(
                "classify.options.{key}: an option key matches ^[a-z][a-z0-9_]*$ (the task-id \
                 pattern)"
            ));
        } else if key == NONE_KEY {
            findings.push(
                "classify.options.none: `none` is the key the engine reserves for « none of \
                 the options fits » · offer it with none: true"
                    .to_string(),
            );
        }
        if criterion.is_none_or(str::is_empty) {
            findings.push(format!(
                "classify.options.{key}: a criterion is a non-empty string, what the input \
                 must be for the option to fit"
            ));
        }
    }
    let least = least_options(offers_none);
    if !(least..=MAX_OPTIONS).contains(&count) {
        let entries = if count == 1 { "entry" } else { "entries" };
        let why = if offers_none {
            "with none offered"
        } else {
            "under none: false, where one option asks no question"
        };
        findings.insert(
            0,
            format!(
                "classify.options: holds {count} {entries} · a classification offers \
                 {least} to {MAX_OPTIONS} {why}"
            ),
        );
    }
    findings
}

/// The offered keys: the task's own in code-point order, then `none` when it is offered. Every
/// list of them (the closed schema a generative model is asked with, the trace record) follows
/// this order.
#[must_use]
pub fn offered_keys<'a, I>(own: I, offers_none: bool) -> Vec<String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut keys: Vec<String> = own.into_iter().map(ToString::to_string).collect();
    keys.sort_unstable();
    keys.dedup();
    if offers_none {
        keys.push(NONE_KEY.to_string());
    }
    keys
}

/// Whether a string `options` is one whole `${{ }}` expression: it begins with `${{`, ends with
/// `}}`, and holds no `}}` before its end, inside a CEL string included, so a schema pattern and
/// a checker draw the same line (`${{ a }} ${{ b }}` is two islands).
#[must_use]
pub fn is_whole_expression(text: &str) -> bool {
    text.starts_with("${{") && text.ends_with("}}") && text.find("}}") == Some(text.len() - 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn option_keys_follow_the_task_id_pattern() {
        for key in ["a", "invoice", "about_rust", "k00"] {
            assert!(is_option_key(key), "{key}");
        }
        for key in ["", "Invoice", "product-page", "0k", "_a", "é"] {
            assert!(!is_option_key(key), "{key}");
        }
    }

    #[test]
    fn the_law_counts_against_none_and_names_each_breach() {
        assert!(
            options_findings([("about_rust", Some("the text is about Rust"))], true).is_empty()
        );
        let one = options_findings([("invoice", Some("asks for payment"))], false);
        assert_eq!(one.len(), 1);
        assert!(one[0].contains("holds 1 entry"), "{one:?}");
        assert!(one[0].contains("2 to 32"), "{one:?}");

        let bad = options_findings(
            [
                ("product-page", Some("x")),
                ("none", Some("nothing fits")),
                ("receipt", Some("")),
                ("total", None),
            ],
            true,
        );
        assert_eq!(bad.len(), 4, "{bad:?}");
        assert!(bad[0].contains("product-page") && bad[0].contains("^[a-z]"));
        assert!(bad[1].contains("reserves"));
        assert!(bad[2].contains("receipt") && bad[2].contains("non-empty"));
        assert!(bad[3].contains("total") && bad[3].contains("non-empty"));

        let keys: Vec<String> = (0..33).map(|i| format!("k{i:02}")).collect();
        let many = options_findings(keys.iter().map(|k| (k.as_str(), Some("c"))), true);
        assert_eq!(
            many,
            vec![String::from(
                "classify.options: holds 33 entries · a classification offers 1 to 32 with none offered"
            )]
        );
    }

    #[test]
    fn offered_keys_are_in_code_point_order_then_none() {
        assert_eq!(
            offered_keys(["receipt", "invoice", "contract"], true),
            ["contract", "invoice", "receipt", "none"]
        );
        assert_eq!(offered_keys(["b", "a"], false), ["a", "b"]);
    }

    #[test]
    fn a_whole_expression_is_one_island() {
        assert!(is_whole_expression("${{ inputs.labels }}"));
        assert!(is_whole_expression("${{ const.labels }}"));
        assert!(!is_whole_expression(
            "${{ inputs.first }} ${{ inputs.second }}"
        ));
        assert!(!is_whole_expression("${{ \"}}\" }}"));
        assert!(!is_whole_expression("labels"));
        assert!(!is_whole_expression("${{ a }}}"));
    }
}
