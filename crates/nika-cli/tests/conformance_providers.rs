// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite's whole job is the real binary, as the spec's own adapter drives it, and
// NIKA_SPEC_DIR is harness plumbing (the gate_matrix_conformance carve-out).
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

//! Spec conformance · the provider prefix at the real binary (`stdlib/providers-v0.1.md` ·
//! spec 01 §run, Declared alternatives): `nika check --json` refuses a `model:` whose provider
//! the stdlib does not list, on an `infer:`, on an `agent:` and on an alternative of a
//! `fallback:` list, under `NIKA-PROVIDER`. Each fixture is staged as the spec's adapter stages
//! it (a scratch project, `input.nika`, a bare environment) and read as it reads a report: the
//! fixtures are named one by one, so a pin without one fails here, never skips.

use std::path::{Path, PathBuf};

#[path = "support/hostless.rs"]
mod hostless;

/// The `stdlib/providers` fixtures whose verdict is the unknown prefix.
const UNKNOWN_PREFIX: [&str; 3] = [
    "001-unknown-provider-prefix",
    "006-agent-unknown-provider",
    "011-access-fallback-alternative-unknown-provider-refused",
];

fn spec_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("NIKA_SPEC_DIR") {
        return PathBuf::from(dir);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .parent()
        .expect("engine parent")
        .join("spec")
}

/// The report `nika check --json` gives of `fixture`, staged as the spec's adapter stages it.
fn checked(fixture: &Path) -> serde_json::Value {
    let scratch = tempfile::tempdir().expect("scratch");
    let (project, home) = (scratch.path().join("project"), scratch.path().join("home"));
    for dir in [&project, &home] {
        std::fs::create_dir(dir).expect("scratch dir");
    }
    std::fs::copy(fixture.join("input.yaml"), project.join("input.nika")).expect("stage");
    let out = hostless::command(env!("CARGO_BIN_EXE_nika"))
        .env_clear()
        .env("HOME", &home)
        .env("TMPDIR", scratch.path())
        .env("PATH", "/usr/bin:/bin")
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_HARNESS_HOSTS", "off")
        .current_dir(&project)
        .args(["check", "--json", "input.nika"])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let start = stdout.find('{').unwrap_or_else(|| {
        panic!(
            "no report · stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    serde_json::from_str(&stdout[start..]).expect("one JSON report")
}

#[test]
fn every_unknown_provider_fixture_is_refused_at_check() {
    let root = spec_dir().join("conformance/tests/stdlib/providers");
    assert!(
        root.is_dir(),
        "stdlib providers tier missing: {} — set NIKA_SPEC_DIR",
        root.display()
    );
    let mut failures = Vec::new();
    for name in UNKNOWN_PREFIX {
        let dir = root.join(name);
        let expected: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("expected.json"))
                .unwrap_or_else(|_| panic!("the pinned spec lacks {name} — set NIKA_SPEC_DIR")),
        )
        .expect("expected.json");
        assert_eq!(expected["valid"], false, "{name}");
        assert_eq!(
            expected["errors"][0]["namespace"], "NIKA-PROVIDER",
            "{name}"
        );
        let report = checked(&dir);
        let codes: Vec<&str> = (report["model_findings"].as_array().into_iter().flatten())
            .filter_map(|finding| finding["code"].as_str())
            .collect();
        if report["clean"] != false || !codes.iter().any(|c| c.starts_with("NIKA-PROVIDER")) {
            failures.push(format!(
                "{name} · clean {} · model finding codes {codes:?}",
                report["clean"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
