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

fn registered(code: &str) -> bool {
    nika_pack::error_codes()
        .iter()
        .any(|known| known.code == code)
}

const CLEAN: &str = "nika: ok\nmodel: mock/echo\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n";
const STATIC: &str = "nika: w\npermits: {}\ntasks:\n  t:\n    invoke: { tool: \"nika:write\", args: { path: \"out.md\", content: \"x\" } }\n";
const MODEL: &str = "nika: m\nmodel: acme/x\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n";
const CAPACITY: &str = "nika: c\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 1000000 }\n";
const THINKING: &str = "nika: th\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    infer:\n      prompt: \"x\"\n      max_tokens: 500\n      thinking: { enabled: true }\n";
const SKILL: &str = "nika: s\nmodel: mock/echo\npermits: {}\ntasks:\n  t:\n    agent:\n      prompt: \"x\"\n      skills: [\"./nope/SKILL.md\"]\n";

/// A model the MODELS rung refuses is a `model` row: its task, its code and the rung's words,
/// while `model_findings` keeps the rung's own detail. Its code is a bare namespace the registry
/// does not hold, so the row links no page.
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
    assert!(!registered(row["code"].as_str().expect("a code")));
    assert_eq!(row.get("docs_url"), None, "no page for a bare namespace");
    let message = row["message"].as_str().expect("a message");
    assert!(message.starts_with("model `acme/x`: "), "{message}");
    assert!(
        message.ends_with(obj["model_findings"][0]["why"].as_str().expect("why")),
        "{message}"
    );
    assert_eq!(obj["model_findings"].as_array().map(Vec::len), Some(1));
}

/// A capacity or a thinking limit is a MODELS row too, with no code, since the rung names none.
#[test]
fn a_capacity_or_thinking_limit_is_a_codeless_model_row() {
    for (label, source) in [("capacity", CAPACITY), ("thinking", THINKING)] {
        let obj = verdict_object(source);
        assert_eq!(obj["clean"], Value::Bool(false), "{label}");
        let rows = rows_of_kind(&obj, "model");
        assert!(!rows.is_empty(), "{label}: {:?}", obj["findings"]);
        for row in rows {
            assert_eq!(row["gate"], "MODELS", "{label}");
            assert_eq!(row["task"], "t", "{label}");
            assert_eq!(row.get("code"), None, "{label}");
            assert_eq!(row.get("docs_url"), None, "{label}");
        }
    }
}

/// A skill reference the SKILLS rung refuses is a `skill` row, with the code `skill_findings`
/// carries and the page that code documents.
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
    let code = row["code"].as_str().expect("a code");
    assert!(registered(code), "{code}");
    assert_eq!(
        row["docs_url"],
        format!("{}/{code}", nika_schema::error::ERROR_DOCS_BASE)
    );
    let message = row["message"].as_str().expect("a message");
    assert!(
        message.starts_with("skill `./nope/SKILL.md`: "),
        "{message}"
    );
}

/// Over every source of `clean`: a false verdict carries a row of the source's own kind, and a
/// true one carries no MODELS or SKILLS row.
#[test]
fn clean_false_never_comes_with_an_empty_findings_array() {
    for (label, source, kind) in [
        ("clean", CLEAN, None),
        ("static", STATIC, Some("")),
        ("model", MODEL, Some("model")),
        ("capacity", CAPACITY, Some("model")),
        ("thinking", THINKING, Some("model")),
        ("skill", SKILL, Some("skill")),
    ] {
        let obj = verdict_object(source);
        assert_eq!(obj["clean"], Value::Bool(kind.is_none()), "{label}");
        let rows = obj["findings"].as_array().map_or(0, Vec::len);
        match kind {
            None => {
                assert!(rows_of_kind(&obj, "model").is_empty(), "{label}");
                assert!(rows_of_kind(&obj, "skill").is_empty(), "{label}");
            }
            Some("") => {
                assert!(rows > 0, "{label}: clean is false with no findings row");
                assert!(rows_of_kind(&obj, "model").is_empty(), "{label}");
                assert!(rows_of_kind(&obj, "skill").is_empty(), "{label}");
            }
            Some(kind) => {
                assert!(
                    !rows_of_kind(&obj, kind).is_empty(),
                    "{label}: no {kind} row"
                );
            }
        }
    }
}
