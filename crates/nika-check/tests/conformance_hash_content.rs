// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Judge the independent spec's `nika:hash` binary-content and labelled-digest
//! cases (`stdlib/hash/023` to `036`) through the composed check. The earlier
//! hash cases also cover `op: sign | verify`, which the spec states ahead of
//! this engine; they are not claimed here.

mod common;

#[test]
fn hash_content_encoding_and_labelled_digest_conformance() {
    if common::skip_in_mutants_sandbox() {
        return;
    }
    let root = common::spec_dir().join("conformance/tests/stdlib/hash");
    let mut total = 0;
    let mut failures = Vec::new();
    for dir in common::fixture_dirs(&root) {
        let Some(number) = dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.get(..3))
            .and_then(|digits| digits.parse::<u32>().ok())
        else {
            continue;
        };
        if !(23..=36).contains(&number) {
            continue;
        }
        total += 1;
        if let Some(failure) = common::fixture_verdict(&dir, true) {
            failures.push(format!("{}: {failure}", dir.display()));
        }
    }
    assert_eq!(total, 14, "hash content corpus missing or truncated");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
