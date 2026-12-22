// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `run:` declaration's law over the body, judged in [`nika_check_analyzer::run_decl`] (below the
//! 25k prod-LOC wall, ADR-154) and re-exported here, beside the tests that read a report.

pub use nika_check_analyzer::run_decl::RunDeclFinding;
pub(crate) use nika_check_analyzer::run_decl::{VISION_ROUTE_CODE, scan};

#[cfg(test)]
mod tests {
    use super::*;
    use nika_check_analyzer::run_decl::{RUN_DECL_CODE, scan_run_decl};
    use nika_schema::{FileId, ParseMode, parse};

    fn findings_of(yaml: &str) -> Vec<RunDeclFinding> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        scan_run_decl(&wf)
    }

    const HEAD: &str = "nika: w\npermits: { exec: [\"flaky\"] }\n";

    #[test]
    fn entropy_none_times_retry_jitter_is_a_finding() {
        let y = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000, jitter: true }}\n"
        );
        let f = findings_of(&y);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].wire_code(), "NIKA-PARSE-028");
        assert_eq!(f[0].task, "flaky");
        assert_eq!(f[0].source, "retry jitter");
        assert!(
            f[0].detail.contains("strict determinism"),
            "{}",
            f[0].detail
        );
        assert!(f[0].fix.contains("seeded"), "{}", f[0].fix);
    }

    #[test]
    fn entropy_none_times_uuid_is_a_finding_both_surfaces() {
        let invoke = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  mint:\n    invoke: {{ tool: \"nika:uuid\" }}\n"
        );
        let f = findings_of(&invoke);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].source, "nika:uuid");
        assert!(f[0].detail.contains("non-hermetic"), "{}", f[0].detail);

        let agent = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  loop:\n    agent:\n      prompt: \"x\"\n      tools: [\"nika:uuid\"]\n"
        );
        let f = findings_of(&agent);
        assert_eq!(f.len(), 1, "the exact whitelist entry is judged: {f:?}");
    }

    /// A profile declared with no protocol selects `acp`: a `vision:` URL entry is judged as on
    /// a seat, and the finding names the key that selected it.
    #[test]
    fn a_profile_alone_judges_vision_as_on_a_seat() {
        let y = "nika: w\nrun:\n  access: { via: antigravity, profile: brief }\ntasks:\n  look:\n    \
                 agent:\n      prompt: \"x\"\n      vision:\n        - { source: url, url: \
                 \"https://example.com/a.png\" }\n";
        let wf = parse(y, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let f = scan(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].source, "vision");
        assert!(
            f[0].detail.starts_with(
                "`run.access.profile` selects `acp`, which runs this `agent:` on a seat"
            ),
            "{}",
            f[0].detail
        );
    }

    /// One agent task `banner` drawing an image under `run`, its route lines.
    fn drawn(run: &str) -> String {
        format!(
            "nika: w\n{run}permits:\n  tools: [\"nika:image_generate\"]\ntasks:\n  banner:\n    \
             agent:\n      prompt: \"x\"\n      images:\n        draw: {{ model: \
             \"openai/gpt-image-2\" }}\n"
        )
    }

    fn draw_findings(run: &str) -> Vec<RunDeclFinding> {
        let wf = parse(&drawn(run), FileId::new(0), ParseMode::Strict).expect("fixture parses");
        scan(&wf)
    }

    /// Spec 02 §Harness images `draw:` · verbs-shape 048 and 049: a declared route whose
    /// application brings an image channel of its own refuses the engine's image tool at check,
    /// `NIKA-INFER-006`, the finding naming the channel. A profile alone, or no protocol at all,
    /// still declares the route.
    #[test]
    fn a_draw_on_a_declared_seat_with_its_own_image_channel_is_refused() {
        for (run, channel) in [
            (
                "run:\n  access: { via: codex, protocol: acp }\n",
                "image bytes on the session",
            ),
            (
                "run:\n  access: { via: antigravity, protocol: acp }\n",
                "a session folder",
            ),
            (
                "run:\n  access: { via: antigravity, profile: brief }\n",
                "a session folder",
            ),
            (
                "run:\n  access: { via: codex }\n",
                "image bytes on the session",
            ),
        ] {
            let f = draw_findings(run);
            assert_eq!(f.len(), 1, "{run}: {f:?}");
            assert_eq!(f[0].wire_code(), "NIKA-INFER-006");
            assert_eq!(f[0].task, "banner");
            assert_eq!(f[0].source, "images draw");
            assert!(
                f[0].detail.contains(&format!("({channel})")),
                "{run}: {}",
                f[0].detail
            );
            assert!(f[0].fix.contains("drop `images.draw:`"), "{}", f[0].fix);
        }
    }

    /// A declared seat the engine serves no tool of its own refuses the draw at check,
    /// `NIKA-INFER-006`, the finding naming the one seat that takes it.
    #[test]
    fn a_draw_on_a_declared_seat_the_engine_does_not_serve_is_refused() {
        for via in [
            "gemini-cli",
            "qwen-code",
            "kimi-code",
            "opencode",
            "copilot",
            "grok-build",
            "acme-agent",
        ] {
            let f = draw_findings(&format!(
                "run:\n  access: {{ via: {via}, protocol: acp }}\n"
            ));
            assert_eq!(f.len(), 1, "{via}: {f:?}");
            assert_eq!(f[0].wire_code(), "NIKA-INFER-006");
            assert_eq!((f[0].task.as_str(), f[0].source), ("banner", "images draw"));
            assert!(
                f[0].detail.contains("`claude-code` seat alone"),
                "{}",
                f[0].detail
            );
            assert!(f[0].fix.contains("drop `images.draw:`"), "{}", f[0].fix);
        }
    }

    /// The `claude-code` seat takes the draw, and an undeclared route resolves at launch: neither
    /// is this lane's. A declared `protocol: api` refuses it on any other route, with a message
    /// that names no seat's image channel.
    #[test]
    fn a_draw_elsewhere_is_not_this_lanes() {
        for run in [
            "run:\n  access: { via: codex, protocol: api }\n",
            "run:\n  access: { via: openai, protocol: api }\n",
        ] {
            let api = draw_findings(run);
            assert_eq!(api.len(), 1, "{run}: {api:?}");
            assert_eq!(api[0].wire_code(), "NIKA-INFER-006");
            assert!(
                api[0].detail.contains("seats no agent session"),
                "{}",
                api[0].detail
            );
        }
        for run in [
            "run:\n  access: { via: claude-code, protocol: acp }\n",
            // `protocol: api` on the served seat is the `images:` refusal's, not this lane's.
            "run:\n  access: { via: claude-code, protocol: api }\n",
            "run:\n  entropy: ambient\n",
            "",
        ] {
            assert!(draw_findings(run).is_empty(), "{run}");
        }
    }

    /// An agent task `look` with a file image under the run's `run` lines and its own `own` block.
    fn looking(run: &str, own: &str) -> Vec<RunDeclFinding> {
        let y = format!(
            "nika: w\ninputs:\n  seat: {{ type: {{ enum: [claude-code, codex] }}, default: \
             claude-code }}\n{run}permits:\n  tools: [\"nika:image_generate\"]\ntasks:\n  look:\n    \
             agent:\n      prompt: \"x\"\n{own}"
        );
        scan(&parse(&y, FileId::new(0), ParseMode::Strict).expect("fixture parses"))
    }

    const SEES: &str = "      vision: [{ source: file, path: \"./a.png\" }]\n";
    const DRAWS: &str = "      images: { draw: { model: \"openai/gpt-image-2\" } }\n";

    /// `vision:` is judged on the task's own route, never the run's, and a key the task leaves
    /// out is absent, never read from the run's (verbs-shape 051, 052, 053).
    #[test]
    fn vision_is_judged_on_the_tasks_own_route() {
        let api = "run:\n  access: { via: openai, protocol: api }\n";
        let seat = "run:\n  access: { via: codex, protocol: acp }\n";
        let own = |access: &str| format!("      access: {access}\n{SEES}");
        assert!(looking(api, &own("{ via: codex, protocol: acp }")).is_empty());
        assert!(
            looking(api, &own("{ via: codex }")).is_empty(),
            "the run's `protocol: api` never merges in"
        );
        let f = looking(seat, &own("{ via: openai, protocol: api }"));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!((f[0].task.as_str(), f[0].code), ("look", "NIKA-INFER-006"));
        assert!(
            f[0].detail.starts_with("`agent.access.protocol: api` runs"),
            "the field the task wrote: {}",
            f[0].detail
        );
        assert!(f[0].fix.contains("`agent.access: {"), "{}", f[0].fix);
    }

    /// `images.draw` is judged on the task's own route, and each route an input can pick as if
    /// it were written there, whatever the default is (verbs-shape 054 to 057).
    #[test]
    fn a_draw_is_judged_on_the_tasks_own_route_and_on_every_member_of_a_choice() {
        let codex = "run:\n  access: { via: codex, protocol: acp }\n";
        let claude = "run:\n  access: { via: claude-code, protocol: acp }\n";
        let own = |access: &str| format!("      access: {access}\n{DRAWS}");
        assert!(looking(codex, &own("{ via: claude-code, protocol: acp }")).is_empty());
        let picked = "{ via: \"${{ inputs.seat }}\", protocol: acp }";
        for (run, body, field) in [
            (
                claude.to_owned(),
                own("{ via: codex, protocol: acp }"),
                "agent.access.via",
            ),
            (claude.to_owned(), own(picked), "agent.access.via"),
            (
                format!("run:\n  access: {picked}\n"),
                DRAWS.to_owned(),
                "run.access.via",
            ),
        ] {
            let f = looking(&run, &body);
            assert_eq!(f.len(), 1, "codex alone is refused: {f:?}");
            assert_eq!(f[0].code, "NIKA-INFER-006");
            assert!(
                f[0].detail.starts_with(&format!("`{field}: codex` runs")),
                "{}",
                f[0].detail
            );
        }
    }

    /// The check report carries the finding into the conformance surface as `NIKA-INFER-006`
    /// (validation), the code fixtures 048 and 049 expect.
    #[test]
    fn a_draw_route_finding_is_infer_006_on_the_conformance_surface() {
        let wf = parse(
            &drawn("run:\n  access: { via: codex, protocol: acp }\n"),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = crate::check(&wf);
        let codes: Vec<String> = (report.extra_conformance_codes().iter())
            .map(ToString::to_string)
            .collect();
        assert_eq!(codes, ["NIKA-INFER-006"], "{codes:?}");
        assert!(!report.is_clean());
    }

    #[test]
    fn the_strict_lane_stays_silent_when_the_body_is_clean() {
        // `jitter: false` — the deterministic capped backoff.
        let y = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  plain:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 3, backoff_ms: 1000, jitter: false }}\n"
        );
        assert!(findings_of(&y).is_empty());
        // A declared-but-DEAD jitter consumes no entropy (the stream is
        // never consulted): single-attempt · or a zero backoff.
        let one_attempt = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  plain:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 1, backoff_ms: 1000, jitter: true }}\n"
        );
        assert!(
            findings_of(&one_attempt).is_empty(),
            "max_attempts: 1 never retries — the jitter is dead"
        );
        let zero_backoff = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  plain:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 3, backoff_ms: 0, jitter: true }}\n"
        );
        assert!(
            findings_of(&zero_backoff).is_empty(),
            "backoff_ms: 0 delays nothing — the jitter is dead"
        );
    }

    #[test]
    fn the_jitter_default_is_judged_live() {
        // `jitter` defaults TRUE (spec 05 · anti-thundering-herd) — a bare
        // retry: block under entropy: none IS an entropy claim.
        let y = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000 }}\n"
        );
        let f = findings_of(&y);
        assert_eq!(f.len(), 1, "the default jitter is a live source: {f:?}");
        assert_eq!(f[0].source, "retry jitter");
    }

    #[test]
    fn other_declarations_and_the_absent_block_never_fire() {
        for run_block in [
            "run: { entropy: { seeded: 42 } }",
            "run: { entropy: ambient }",
        ] {
            let y = format!(
                "{HEAD}{run_block}\ntasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000, jitter: true }}\n"
            );
            assert!(
                findings_of(&y).is_empty(),
                "{run_block} names (or honestly keeps) its stream"
            );
        }
        // No run: block at all — the status quo declares nothing.
        let y = format!(
            "{HEAD}tasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000, jitter: true }}\n"
        );
        assert!(findings_of(&y).is_empty());
    }

    /// The emitted⊆registered ratchet, run-declaration tier (the
    /// `composition.rs` / `permit_taint.rs` pattern): every F-P3 mint the
    /// engine stamps — the check-side 028 here, the parse-side 026/027 in
    /// nika-schema's envelope — must exist in the vendored canon registry.
    #[test]
    fn the_run_decl_codes_are_registered_in_the_canon() {
        let registered: std::collections::BTreeSet<String> = nika_pack::error_codes()
            .into_iter()
            .map(|row| row.code.to_string())
            .collect();
        for code in [
            "NIKA-PARSE-026",
            "NIKA-PARSE-027",
            RUN_DECL_CODE,
            VISION_ROUTE_CODE,
        ] {
            assert!(
                registered.contains(code),
                "`{code}` is not in the canon registry (spec/05-errors.md SSOT)"
            );
        }
    }
}
