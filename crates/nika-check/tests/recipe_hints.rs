// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]

//! The pack's `ci-failure-triage` recipe has a model, a law over the model's answer and writes
//! that wait for the law: it reaches zero hints, so `nika check --native-strict` passes it.

use nika_schema::{FileId, ParseMode, parse};

#[test]
fn the_ci_failure_triage_recipe_reaches_zero_hints() {
    let source = nika_pack::example("ci-failure-triage").expect("the pack carries the recipe");
    let wf = parse(source, FileId::new(0), ParseMode::Strict).expect("the recipe parses");
    let report = nika_check::check(&wf);
    let hints: Vec<(String, String, String)> = report
        .hints
        .into_iter()
        .map(|h| (h.kind.to_owned(), h.task, h.advice))
        .collect();
    assert!(
        hints == Vec::<(String, String, String)>::new(),
        "the ci failure triage recipe reaches zero hints"
    );
}
