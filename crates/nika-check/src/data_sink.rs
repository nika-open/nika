// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The data-as-code sink, judged in [`nika_check_analyzer::data_sink`] (below the
//! 25k prod-LOC wall, ADR-154) and re-exported here, beside the tests that read a report.

pub use nika_check_analyzer::data_sink::SinkFinding;
pub(crate) use nika_check_analyzer::data_sink::{scan_data_sink, would_fire};

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::{FileId, ParseMode, parse};

    fn findings_of(yaml: &str) -> Vec<SinkFinding> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        scan_data_sink(&wf)
    }

    const BASE: &str =
        "nika: w\npermits:\n  net: { http: [\"data.example.com\"] }\n  tools: [\"nika:fetch\"]\n";

    // ── the conformance fixtures 018-022, mirrored one test each ──

    #[test]
    fn fixture_018_serialized_class_is_refused() {
        let y = format!(
            "{BASE}tasks:\n  grab:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"https://data.example.com/models/legacy.pkl\" }}\n"
        );
        let f = findings_of(&y);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].wire_code(), "NIKA-SEC-008");
        assert_eq!(f[0].class, "serialized-executable");
        assert_eq!(f[0].ext, ".pkl");
        assert_eq!(f[0].task, "grab");
    }

    #[test]
    fn fixture_019_script_class_is_refused() {
        let y = format!(
            "{BASE}tasks:\n  grab:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"https://data.example.com/setup.sh\" }}\n"
        );
        let f = findings_of(&y);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].class, "script/interpreter");
    }

    #[test]
    fn fixture_020_inert_data_passes() {
        let y = format!(
            "{BASE}tasks:\n  rows:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"https://data.example.com/q3/rows.csv\" }}\n  feed:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"https://data.example.com/feed.json\" }}\n"
        );
        assert!(findings_of(&y).is_empty());
    }

    #[test]
    fn fixture_021_the_declared_door_silences() {
        let y = format!(
            "{BASE}tasks:\n  archive:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"https://data.example.com/models/legacy.pkl\" }}\n    lift:\n      - law: data-as-code\n        because: \"archived for provenance · never loaded by any child of this workflow\"\n"
        );
        assert!(findings_of(&y).is_empty());
    }

    #[test]
    fn dynamic_url_defers_and_resolvable_ones_classify() {
        // no default → the run twin owns it (law 3)
        let dynamic = format!(
            "{BASE}inputs:\n  artifact: {{ type: string }}\ntasks:\n  grab:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"${{{{ inputs.artifact }}}}\" }}\n"
        );
        assert!(findings_of(&dynamic).is_empty());
        // a declared string default resolves · classify
        let defaulted = format!(
            "{BASE}inputs:\n  artifact: {{ type: string, required: false, default: \"https://data.example.com/a.pkl\" }}\ntasks:\n  grab:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"${{{{ inputs.artifact }}}}\" }}\n"
        );
        assert_eq!(findings_of(&defaulted).len(), 1);
        // the trusted const root resolves too (the oracle parity)
        let via_const = format!(
            "{BASE}const:\n  artifact: \"https://data.example.com/a.pkl\"\ntasks:\n  grab:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"${{{{ const.artifact }}}}\" }}\n"
        );
        assert_eq!(findings_of(&via_const).len(), 1);
    }

    #[test]
    fn the_query_carries_no_verdict() {
        let y = format!(
            "{BASE}tasks:\n  grab:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \"https://data.example.com/render?file=x.py\" }}\n"
        );
        assert!(findings_of(&y).is_empty(), "NEP-0006 law 4 · path only");
    }
}
