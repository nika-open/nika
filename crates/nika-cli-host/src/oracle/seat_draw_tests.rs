// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Harness images `draw:` through the one door: the image tool the engine serves rides
//! a seat that brings no image channel of its own. On `codex` (image bytes on the session) and
//! `antigravity` (its session folder) the run refuses the draw before the first prompt, so
//! `check` is not RUN READY there (`NIKA-INFER-006`); on another seat it is.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn audit(source: &str) -> Audit {
    audit_source(source, "w.nika", None, None, AuditOptions::default()).expect("the fixture parses")
}

fn seat_blockers(audit: &Audit) -> Vec<&str> {
    (audit.verdict.layers.blockers.iter())
        .filter(|b| b.starts_with("seat · "))
        .map(String::as_str)
        .collect()
}

/// One agent task `banner` drawing an image under `head` (its route lines).
fn banner(head: &str) -> String {
    format!(
        "nika: seat-draw\n{head}permits:\n  tools: [\"nika:image_generate\"]\ntasks:\n  banner:\n    \
         agent:\n      prompt: \"draw a banner\"\n      images:\n        draw: {{ model: \
         \"openai/gpt-image-2\" }}\n"
    )
}

#[test]
fn a_draw_on_a_seat_without_an_image_channel_is_run_ready() {
    let judged = audit(&banner(
        "model: anthropic/claude-sonnet-4-6\nrun:\n  access:\n    via: claude-code\n    \
         protocol: acp\n",
    ));
    assert!(judged.report.is_clean(), "{:?}", judged.report.findings);
    assert!(
        seat_blockers(&judged).is_empty(),
        "{:?}",
        judged.verdict.layers.blockers
    );
    assert!(judged.verdict.seated.contains("banner"));
}

#[test]
fn a_draw_on_a_seat_with_its_own_image_channel_is_not_run_ready() {
    for (head, channel) in [
        (
            "model: openai/gpt-6-luna\nrun:\n  access:\n    via: codex\n",
            "(image bytes on the session)",
        ),
        (
            "run:\n  access:\n    via: antigravity\n    protocol: acp\n",
            "(a session folder)",
        ),
    ] {
        let judged = audit(&banner(head));
        let blockers = seat_blockers(&judged);
        assert_eq!(blockers.len(), 1, "{head}: {blockers:?}");
        assert!(
            blockers[0].contains("`banner` is an agent:")
                && blockers[0].contains(channel)
                && blockers[0].contains("NIKA-INFER-006")
                && blockers[0].contains("drop `images.draw:`"),
            "{}",
            blockers[0]
        );
        assert!(
            !judged.report.is_clean(),
            "{head}: the declared route is refused by check itself"
        );
    }
}

#[test]
fn a_draw_on_a_seat_the_engine_does_not_serve_is_not_run_ready() {
    for via in ["gemini-cli", "opencode"] {
        let judged = audit(&banner(&format!(
            "run:\n  access:\n    via: {via}\n    protocol: acp\n"
        )));
        let blockers = seat_blockers(&judged);
        assert_eq!(blockers.len(), 1, "{via}: {blockers:?}");
        assert!(
            blockers[0].contains("`banner` is an agent:")
                && blockers[0].contains("`claude-code` seat alone")
                && blockers[0].contains("NIKA-INFER-006")
                && blockers[0].contains("drop `images.draw:`"),
            "{}",
            blockers[0]
        );
        assert!(
            !judged.report.is_clean(),
            "{via}: the declared route is refused by check itself"
        );
    }
}
