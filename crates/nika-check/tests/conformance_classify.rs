// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
#![allow(clippy::disallowed_methods)]

//! Spec conformance · the classification cases outside the `core` tier (spec 02
//! §Classification): the decision provider's fixtures under `stdlib/providers` and the envelope
//! case of a secret in a criterion. The `core/infer-classify` fixtures run in the core suite.

mod common;

use common::{fixture_dirs, fixture_verdict, skip_in_mutants_sandbox, spec_dir};
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// The decision provider's fixtures: a valid exact version, an unlisted version that takes the
/// provider's interface, and a free-text `infer:` on a decision model.
const DECISION_PROVIDER: [&str; 3] = [
    "008-valid-decision-typesafe",
    "009-typesafe-unlisted-version-refused",
    "010-typesafe-without-classify-refused",
];

#[test]
fn the_decision_provider_fixtures_hold() {
    if skip_in_mutants_sandbox() {
        return;
    }
    let root = spec_dir().join("conformance/tests/stdlib/providers");
    let mut walked = Vec::new();
    let mut failures = Vec::new();
    for dir in fixture_dirs(&root) {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !DECISION_PROVIDER.contains(&name) {
            continue;
        }
        walked.push(name.to_owned());
        if let Some(failure) = fixture_verdict(&dir, false) {
            failures.push(format!("{name} · {failure}"));
        }
    }
    walked.sort();
    assert_eq!(
        walked, DECISION_PROVIDER,
        "the pinned spec lacks a decision-provider fixture — set NIKA_SPEC_DIR to its pin"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// `conformance/envelope/secrets-leak-classify-criterion.nika`: a criterion reaches the provider
/// with the prompt, so a secret in one with no `egress:` is the `infer` leak (`NIKA-SEC-006`).
#[test]
fn a_secret_in_a_criterion_is_an_infer_leak() {
    if skip_in_mutants_sandbox() {
        return;
    }
    let path = spec_dir().join("conformance/envelope/secrets-leak-classify-criterion.nika");
    let source = std::fs::read_to_string(&path).expect("the envelope fixture");
    assert!(source.contains("Expected: check-reject (NIKA-SEC-006)"));
    let wf = parse(&source, FileId::new(0), ParseMode::Strict).expect("parses");
    let report = nika_check::check(&wf);
    let leaks: Vec<(&str, &str, &str)> = report
        .secret_leaks
        .iter()
        .map(|l| (l.task.as_str(), l.secret.as_str(), l.sink))
        .collect();
    assert_eq!(leaks, [("kind", "brand", "infer")]);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.code.as_deref() == Some("NIKA-SEC-006")),
        "the leak is a SEC-006 finding"
    );
}
