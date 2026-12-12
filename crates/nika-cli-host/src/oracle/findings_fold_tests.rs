// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `findings[]` names every reason `clean` is false: the static classes, the lane refusals, and
//! the MODELS and SKILLS rungs, each a row in the unified shape. A reader that sees
//! `clean: false` always finds at least one row that says why.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;

use super::*;

/// The verdict object `nika check --json` writes for `source`, its skills resolved against this
/// crate's own folder (as the CLI resolves them against the file's), where no skill exists.
fn verdict_object(source: &str) -> Map<String, Value> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let audit = audit_source(source, "w.nika", None, Some(base), AuditOptions::default())
        .expect("the fixture parses");
    audit_json(
        &audit.wf,
        &audit.report,
        &audit.skills,
        &audit.verdict,
        Lanes::default(),
    )
    .expect("serializes")
}

fn rows_of_kind<'a>(obj: &'a Map<String, Value>, kind: &str) -> Vec<&'a Value> {
    (obj["findings"].as_array().into_iter().flatten())
        .filter(|row| row["kind"] == kind)
        .collect()
}

const CLEAN: &str = "nika: ok\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n";
const STATIC: &str = "nika: w\npermits: {}\ntasks:\n  t:\n    invoke: { tool: \"nika:write\", args: { path: \"out.md\", content: \"x\" } }\n";
const MODEL: &str = "nika: m\nmodel: acme/x\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n";
const SKILL: &str = "nika: s\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    agent:\n      prompt: \"x\"\n      skills: [\"./nope/SKILL.md\"]\n";

/// A model the MODELS rung refuses is a `model` row: its task, its code and the rung's words,
/// while `model_findings` keeps the rung's own detail.
#[test]
fn a_refused_model_is_a_findings_row() {
    let obj = verdict_object(MODEL);
    assert_eq!(obj["clean"], Value::Bool(false));
    let [row] = rows_of_kind(&obj, "model")[..] else {
        panic!("one model row: {:?}", obj["findings"]);
    };
    assert_eq!(row["gate"], "MODELS");
    assert_eq!(row["severity"], "error");
    assert_eq!(row["task"], "t");
    assert_eq!(row["code"], obj["model_findings"][0]["code"]);
    assert_eq!(
        row["docs_url"],
        format!(
            "https://nika.sh/language/errors/{}",
            row["code"].as_str().expect("a code")
        )
    );
    let message = row["message"].as_str().expect("a message");
    assert!(message.starts_with("model `acme/x`: "), "{message}");
    assert!(
        message.ends_with(obj["model_findings"][0]["why"].as_str().expect("why")),
        "{message}"
    );
    assert_eq!(obj["model_findings"].as_array().map(Vec::len), Some(1));
}

/// A skill reference the SKILLS rung refuses is a `skill` row, with the code `skill_findings`
/// carries.
#[test]
fn a_refused_skill_is_a_findings_row() {
    let obj = verdict_object(SKILL);
    assert_eq!(obj["clean"], Value::Bool(false));
    let [row] = rows_of_kind(&obj, "skill")[..] else {
        panic!("one skill row: {:?}", obj["findings"]);
    };
    assert_eq!(row["gate"], "SKILLS");
    assert_eq!(row["task"], "t");
    assert_eq!(row["code"], obj["skill_findings"][0]["code"]);
    let message = row["message"].as_str().expect("a message");
    assert!(
        message.starts_with("skill `./nope/SKILL.md`: "),
        "{message}"
    );
}

/// Over every source of `clean`: a false verdict always carries a row, and a true one carries
/// no MODELS or SKILLS row.
#[test]
fn clean_false_never_comes_with_an_empty_findings_array() {
    for (label, source, clean) in [
        ("clean", CLEAN, true),
        ("static", STATIC, false),
        ("model", MODEL, false),
        ("skill", SKILL, false),
    ] {
        let obj = verdict_object(source);
        assert_eq!(obj["clean"], Value::Bool(clean), "{label}");
        let rows = obj["findings"].as_array().map_or(0, Vec::len);
        if clean {
            assert!(rows_of_kind(&obj, "model").is_empty(), "{label}");
            assert!(rows_of_kind(&obj, "skill").is_empty(), "{label}");
        } else {
            assert!(rows > 0, "{label}: clean is false with no findings row");
        }
    }
}
