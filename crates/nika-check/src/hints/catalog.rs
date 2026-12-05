// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Teach a hint identity — the token `nika check` prints in `[brackets]`.
//!
//! The table lives in `nika-check-analyzer` (`hint_catalog`, below the 25k
//! prod-LOC wall, ADR-154); this module re-exports it, and keeps the test that
//! reads `hints.rs` and its submodules, whose sources live here.

pub use nika_check_analyzer::hint_catalog::hint_help;

#[cfg(test)]
mod tests {
    use super::*;

    /// The submodules of `hints.rs` that print a hint, with their source.
    const PRINTING_MODULES: &[(&str, &str)] = &[
        ("fs_literal_chars", include_str!("fs_literal_chars.rs")),
        ("invoke", include_str!("invoke.rs")),
        ("jq_as_map", include_str!("jq_as_map.rs")),
        ("jq_status_word", include_str!("jq_status_word.rs")),
        ("quarantine", include_str!("quarantine.rs")),
    ];

    /// The submodules of `hints.rs` that print none: this catalog, the jq
    /// token reader two hints share, and tests.
    const SILENT_MODULES: &[&str] = &[
        "catalog",
        "jq_read",
        "prompt_answer",
        "reasoning_cap",
        "tests",
    ];

    /// Every identity `hints.rs` and its submodules can print —
    /// `hint("<kind>", …)` and the struct-literal `kind: "<kind>"` form —
    /// has a row here, so `nika explain <kind>` never 404s on a slot `check`
    /// just printed (#1038 · the `documentation-host` and `silent-literal`
    /// kinds shipped without one). A submodule is read only when it is
    /// listed, so each `mod` of `hints.rs` must be listed as printing or not.
    #[test]
    fn every_hint_kind_the_scanner_prints_has_a_row() {
        let root = include_str!("../hints.rs");
        for line in root.lines() {
            if let Some(name) = line
                .strip_prefix("mod ")
                .and_then(|rest| rest.strip_suffix(';'))
            {
                assert!(
                    PRINTING_MODULES.iter().any(|(module, _)| *module == name)
                        || SILENT_MODULES.contains(&name),
                    "`mod {name};` of hints.rs is not listed: does it print a hint?"
                );
            }
        }
        let mut kinds: Vec<String> = Vec::new();
        let sources = std::iter::once(root).chain(PRINTING_MODULES.iter().map(|(_, text)| *text));
        for source in sources {
            for marker in ["hint(", "kind: "] {
                let mut rest = source;
                while let Some(at) = rest.find(marker) {
                    let after = rest[at + marker.len()..].trim_start();
                    if let Some(literal) = after.strip_prefix('"')
                        && let Some(end) = literal.find('"')
                    {
                        kinds.push(literal[..end].to_owned());
                    }
                    rest = &rest[at + marker.len()..];
                }
            }
        }
        kinds.sort();
        kinds.dedup();
        assert!(
            kinds.len() >= 15,
            "the scan found the hint kinds: {kinds:?}"
        );
        let missing: Vec<&String> = kinds
            .iter()
            .filter(|k| k.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
            .filter(|k| hint_help(k).is_none())
            .collect();
        assert!(
            missing.is_empty(),
            "printed hint kinds without a catalog row: {missing:?}"
        );
    }
}
