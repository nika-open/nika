// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The effect-safe retry law, judged in [`nika_check_analyzer::retry_safety`] (below the
//! 25k prod-LOC wall, ADR-154) and re-exported here, beside the tests that read a report.

pub use nika_check_analyzer::retry_safety::RetrySafetyFinding;
pub(crate) use nika_check_analyzer::retry_safety::scan;

#[cfg(test)]
mod tests {
    use crate::check;
    use nika_check_analyzer::retry_safety::RETRY_SAFETY_CODE;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn report(yaml: &str) -> crate::CheckReport {
        check(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses"))
    }

    /// One fetch task under a fitting boundary, so the ONLY dirtiness a
    /// case can carry is this lane's finding.
    fn fetch_wf(task_yaml: &str) -> String {
        format!(
            "nika: w\npermits:\n  net: {{ http: [\"api.example.com\"] }}\n  tools: [\"nika:fetch\"]\ntasks:\n  pay:\n{task_yaml}"
        )
    }

    /// THE issue's repro (#1371): `retry×3` on a keyless `nika:fetch` POST
    /// checked GREEN and triple-charged at run (3 calls · 3 charges the run
    /// never admitted). The check now refuses — a finding, not a hint.
    #[test]
    fn the_issues_repro_is_a_sec016_finding() {
        let r = report(&fetch_wf(
            "    retry: { max_attempts: 3 }\n    invoke:\n      tool: nika:fetch\n      args: { url: \"https://api.example.com/charge\", method: POST, body: { a: 1 } }\n",
        ));
        assert!(
            !r.is_clean(),
            "the repro must not check clean: {:#?}",
            r.findings
        );
        let hit = r
            .findings
            .iter()
            .find(|f| f.kind == "retry_safety")
            .expect("the retry-safety row in findings[]");
        assert_eq!(hit.code.as_deref(), Some("NIKA-SEC-016"));
        assert_eq!(
            hit.docs_url.as_deref(),
            Some("https://nika.sh/language/errors/NIKA-SEC-016")
        );
        assert_eq!(hit.task.as_deref(), Some("pay"));
        assert!(hit.message.contains("POST"), "{}", hit.message);
        assert!(
            hit.message.contains("idempotency-key"),
            "the teaching names the key: {}",
            hit.message
        );
    }

    /// Every effect-replaying method is refused — the law is the method
    /// table, not the issue's one POST.
    #[test]
    fn every_mutating_method_is_refused() {
        for method in ["POST", "PUT", "DELETE", "PATCH"] {
            let r = report(&fetch_wf(&format!(
                "    retry: {{ max_attempts: 2 }}\n    invoke:\n      tool: nika:fetch\n      args: {{ url: \"https://api.example.com/x\", method: {method} }}\n"
            )));
            assert_eq!(
                r.retry_safety_findings.len(),
                1,
                "{method} without the key must earn the finding: {:#?}",
                r.findings
            );
            assert_eq!(r.retry_safety_findings[0].wire_code(), "NIKA-SEC-016");
            assert!(
                r.retry_safety_findings[0].detail.contains(method),
                "the witness names the method: {}",
                r.retry_safety_findings[0].detail
            );
        }
    }

    /// The declared `idempotency-key` header discharges the hazard — the
    /// receiver dedups the replay, retry keeps working, the file checks
    /// clean (and the old advisory hint is gone with the promotion).
    #[test]
    fn the_declared_key_discharges_the_hazard() {
        for header in ["idempotency-key", "Idempotency-Key"] {
            let r = report(&fetch_wf(&format!(
                "    retry: {{ max_attempts: 2 }}\n    invoke:\n      tool: nika:fetch\n      args:\n        url: \"https://api.example.com/charge\"\n        method: POST\n        headers: {{ {header}: \"order-7\" }}\n        body: {{ a: 1 }}\n"
            )));
            assert!(
                r.retry_safety_findings.is_empty(),
                "{header} discharges the hazard: {:#?}",
                r.retry_safety_findings
            );
            assert!(
                r.is_clean(),
                "{header} + retry is the legal shape: {:#?}",
                r.findings
            );
        }
    }

    /// Read-only retry behavior is UNCHANGED: explicit GET, the GET
    /// default (no `method:`), and HEAD never earn the finding.
    #[test]
    fn get_and_head_retry_make_no_claim() {
        for args in [
            "{ url: \"https://api.example.com/x\", method: GET }",
            "{ url: \"https://api.example.com/x\" }",
            "{ url: \"https://api.example.com/x\", method: HEAD }",
        ] {
            let r = report(&fetch_wf(&format!(
                "    retry: {{ max_attempts: 3 }}\n    invoke:\n      tool: nika:fetch\n      args: {args}\n"
            )));
            assert!(
                r.retry_safety_findings.is_empty(),
                "{args} retries free: {:#?}",
                r.retry_safety_findings
            );
            assert!(r.is_clean(), "{args} stays clean: {:#?}", r.findings);
        }
    }

    /// `max_attempts: 1` is no retry at all — no claim.
    #[test]
    fn a_single_attempt_is_no_retry() {
        let r = report(&fetch_wf(
            "    retry: { max_attempts: 1 }\n    invoke:\n      tool: nika:fetch\n      args: { url: \"https://api.example.com/charge\", method: POST }\n",
        ));
        assert!(r.retry_safety_findings.is_empty());
        assert!(r.is_clean(), "{:#?}", r.findings);
    }

    /// `on_codes:` does NOT buy off the law: it retries regardless of
    /// `transient`, so on a keyless mutating call it is the one shape
    /// that would still blind-replay at run — refused wholesale.
    #[test]
    fn on_codes_does_not_buy_off_the_law() {
        let r = report(&fetch_wf(
            "    retry: { max_attempts: 3, on_codes: [NIKA-BUILTIN-FETCH-001] }\n    invoke:\n      tool: nika:fetch\n      args: { url: \"https://api.example.com/charge\", method: POST }\n",
        ));
        assert_eq!(
            r.retry_safety_findings.len(),
            1,
            "the on_codes blind replay is refused: {:#?}",
            r.findings
        );
    }

    /// A templated method makes NO claim — it is not in the closed
    /// effect-replaying set statically; the runtime classification
    /// re-judges the resolved call (the belt holds there).
    #[test]
    fn a_templated_method_makes_no_claim() {
        let r = report(&fetch_wf(
            "    retry: { max_attempts: 2 }\n    invoke:\n      tool: nika:fetch\n      args: { url: \"https://api.example.com/charge\", method: \"${{ inputs.m }}\" }\n",
        ));
        assert!(
            r.retry_safety_findings.is_empty(),
            "no lie in the refusal direction: {:#?}",
            r.retry_safety_findings
        );
    }

    /// An undecidable `headers:` shape makes NO claim: a whole-headers
    /// template, or a templated header KEY, hides whether the key rides
    /// the call — silence, never a false red.
    #[test]
    fn an_undecidable_headers_shape_makes_no_claim() {
        for headers in ["\"${{ inputs.h }}\"", "{ \"${{ inputs.k }}\": \"v\" }"] {
            let r = report(&fetch_wf(&format!(
                "    retry: {{ max_attempts: 2 }}\n    invoke:\n      tool: nika:fetch\n      args:\n        url: \"https://api.example.com/charge\"\n        method: POST\n        headers: {headers}\n"
            )));
            assert!(
                r.retry_safety_findings.is_empty(),
                "headers {headers} is undecidable — no claim: {:#?}",
                r.retry_safety_findings
            );
        }
    }

    /// The other retry-effects classes stay OUT of this lane: `exec:`,
    /// `mcp:*`, `nika:notify` keep their advisory hint (their effect
    /// contract is genuinely unknowable, not provably keyless).
    #[test]
    fn other_retried_effects_stay_out_of_this_lane() {
        for yaml in [
            "nika: w\npermits:\n  exec: true\ntasks:\n  t:\n    retry: { max_attempts: 2 }\n    exec: { shell: \"./deploy.sh\" }\n",
            "nika: w\npermits:\n  tools: [\"mcp:slack/send\"]\ntasks:\n  t:\n    retry: { max_attempts: 2 }\n    invoke: { tool: \"mcp:slack/send\", args: { text: \"hi\" } }\n",
            "nika: w\npermits:\n  tools: [\"nika:notify\"]\n  net: { http: [\"hooks.example.com\"] }\ntasks:\n  t:\n    retry: { max_attempts: 2 }\n    invoke: { tool: \"nika:notify\", args: { target: \"https://hooks.example.com/x\", message: \"boom\" } }\n",
        ] {
            let r = report(yaml);
            assert!(
                r.retry_safety_findings.is_empty(),
                "no SEC-016 outside keyless-mutating-fetch: {:#?}",
                r.retry_safety_findings
            );
        }
    }

    /// The emitted⊆registered ratchet (the `exec_floor.rs` pattern): the
    /// wire code this lane stamps must exist in the vendored canon
    /// registry — an unregistered refusal 404s the `docs_url` every
    /// finding carries.
    #[test]
    fn the_retry_safety_code_is_registered_in_the_canon() {
        let registered: std::collections::BTreeSet<String> = nika_pack::error_codes()
            .into_iter()
            .map(|row| row.code.to_string())
            .collect();
        assert!(
            registered.contains(RETRY_SAFETY_CODE),
            "`{RETRY_SAFETY_CODE}` is not in the canon registry (spec/05-errors.md SSOT)"
        );
    }
}
