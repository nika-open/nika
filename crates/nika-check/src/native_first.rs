// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Native-first hints — historical `nika_check::native_first` path.
//!
//! Classification lives in `nika-check-analyzer` (the 15k prod-LOC
//! descent): this module is the Hint wrap plus the two public functions
//! embedders and `nika-lints` already call.

use nika_schema::raw::{RawCommand, RawWorkflow};

use super::hints::Hint;

/// The hint kind (agents route on it · `hints.rs` kind registry).
const KIND: &str = "native-first";

/// The rule ladder — most specific first inside each command segment.
/// Returns every stable rule id (`native-first/00N`) + advice body in
/// source order. ONE truth: the check hint AND the reference linter
/// ruleset (`lints::native_first`) both classify in the analyzer.
#[must_use]
pub fn classify_all(command: &RawCommand) -> Vec<(&'static str, String)> {
    nika_check_analyzer::native_first::classify_all(command)
}

/// Classify the first segment with a probable native path.
///
/// Kept as the compatibility surface for embedders that consumed the
/// original single-verdict API. New consumers should use
/// [`classify_all`] so later shell segments are never hidden.
#[must_use]
pub fn classify(command: &RawCommand) -> Option<(&'static str, String)> {
    nika_check_analyzer::native_first::classify(command)
}

/// Scan execution advisories with their stable rule identifiers.
pub(super) fn scan(wf: &RawWorkflow) -> Vec<Hint> {
    nika_check_analyzer::native_first::scan_sites(wf)
        .into_iter()
        .map(|site| (KIND, site))
        .chain(
            nika_check_analyzer::exec_read_path::scan(wf)
                .into_iter()
                .map(|site| ("exec-read-path", site)),
        )
        .chain(
            nika_check_analyzer::folder_grant::scan(wf)
                .into_iter()
                .map(|site| ("folder-grant", site)),
        )
        .map(|(kind, (task, rule, advice))| Hint {
            kind,
            code: Some(rule),
            task,
            advice: format!("{rule} · {advice}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    #[test]
    fn a_mkdir_on_a_bare_write_grant_prints_its_rule() {
        let yaml = "nika: t\npermits:\n  exec: [\"mkdir\"]\n  fs: { write: [\"out\"] }\n\
                    tasks:\n  t:\n    exec: { command: [\"mkdir\", \"-p\", \"out\"] }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse");
        let hints: Vec<_> = (crate::check(&wf).hints.into_iter())
            .filter(|hint| hint.kind == "folder-grant")
            .collect();
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert_eq!(hints[0].code, Some(nika_check_analyzer::folder_grant::RULE));
        assert!(
            hints[0]
                .advice
                .starts_with("folder-grant/001 · `mkdir` makes the folder `out`")
                && hints[0]
                    .advice
                    .contains("write `out/` in `permits.fs.write`")
                && hints[0]
                    .advice
                    .contains("grant the folder that holds it (`./`)"),
            "{}",
            hints[0].advice
        );
    }
}
