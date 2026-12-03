// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Reference images at parse: an agent's `vision:` is a closed list of 1 to 8
//! entries, each `{ source: file, path }` or `{ source: url, url }`, neither value empty and
//! no other key. Anything else is `NIKA-PARSE` before any path is judged; `infer.vision`
//! keeps its own shape.

use std::fmt::Write as _;

use crate::error::SchemaError;
use crate::parser::{ParseMode, parse};
use crate::raw::{RawAction, VisionInput};
use crate::source::FileId;

fn parse_strict(yaml: &str) -> Result<crate::raw::RawWorkflow, SchemaError> {
    parse(yaml, FileId::new(0), ParseMode::Strict)
}

/// One `agent:` task whose `vision:` is `body` (indented under the field).
fn agent(body: &str) -> String {
    format!(
        "nika: look\ntasks:\n  look:\n    agent:\n      prompt: \"Describe it.\"\n      \
         vision:{body}"
    )
}

fn files(n: usize) -> String {
    let mut out = String::new();
    for i in 0..n {
        let _ = write!(
            out,
            "\n        - source: file\n          path: \"./refs/{i}.png\""
        );
    }
    out + "\n"
}

fn refused(yaml: &str) -> String {
    let err = parse_strict(yaml).expect_err("the shape is refused at parse");
    let code = err.spec_code().to_string();
    assert!(code.starts_with("NIKA-PARSE"), "{code}: {err}");
    err.to_string()
}

/// The parsed `vision:` of the workflow's only task, an `agent:`.
fn agent_vision(yaml: &str) -> Vec<VisionInput> {
    let wf = parse_strict(yaml).expect("the shape parses");
    let RawAction::Agent(action) = &wf.tasks[0].value.action else {
        panic!("an agent task");
    };
    action
        .vision
        .iter()
        .map(|entry| entry.value.clone())
        .collect()
}

fn path_of(entry: &VisionInput) -> &str {
    match entry {
        VisionInput::File { path } => &path.value,
        other => panic!("a `source: file` entry, got {other:?}"),
    }
}

#[test]
fn one_to_eight_file_or_url_entries_parse() {
    for n in [1, 8] {
        let vision = agent_vision(&agent(&files(n)));
        assert_eq!(vision.len(), n, "every entry is kept");
        let paths: Vec<&str> = vision.iter().map(path_of).collect();
        let written: Vec<String> = (0..n).map(|i| format!("./refs/{i}.png")).collect();
        assert_eq!(paths, written, "each path as written, in list order");
    }
    let url = "\n        - source: url\n          url: \"https://example.com/a.png\"\n";
    let vision = agent_vision(&agent(url));
    assert!(
        matches!(vision.as_slice(), [VisionInput::Url { url }] if url.value == "https://example.com/a.png"),
        "the schema admits `source: url`, the route refuses it: {vision:?}"
    );
}

#[test]
fn an_empty_list_or_a_ninth_entry_is_refused_at_parse() {
    let empty = refused(&agent(" []\n"));
    assert!(empty.contains("at least one entry"), "{empty}");
    let nine = refused(&agent(&files(9)));
    assert!(nine.contains("at most 8"), "{nine}");
}

#[test]
fn an_empty_path_or_url_is_refused_at_parse() {
    let path = refused(&agent("\n        - source: file\n          path: \"\"\n"));
    assert!(path.contains("empty `path`"), "{path}");
    let url = refused(&agent("\n        - source: url\n          url: \"\"\n"));
    assert!(url.contains("empty `url`"), "{url}");
}

#[test]
fn an_entry_outside_the_closed_shape_is_refused_at_parse() {
    for entry in [
        "\n        - path: \"./refs/a.png\"\n",
        "\n        - source: file\n          path: \"./refs/a.png\"\n          detail: high\n",
        "\n        - source: file\n",
        "\n        - source: file\n          path: \"./a.png\"\n          url: \"https://e.com/a.png\"\n",
        "\n        - source: url\n          url: \"https://e.com/a.png\"\n          path: \"./a.png\"\n",
    ] {
        refused(&agent(entry));
    }
}

/// `infer.vision` is unchanged: the agent's bounds do not reach it.
#[test]
fn infer_vision_keeps_its_own_shape() {
    let yaml = format!(
        "nika: look\nmodel: openai/gpt-4o-mini\ntasks:\n  look:\n    infer:\n      prompt: \
         \"Describe it.\"\n      vision:{}",
        files(9)
    );
    let wf = parse_strict(&yaml).expect("an infer task keeps its own list");
    let RawAction::Infer(action) = &wf.tasks[0].value.action else {
        panic!("an infer task");
    };
    assert_eq!(
        action.vision.len(),
        9,
        "past the agent's 8, every entry kept"
    );
    assert_eq!(path_of(&action.vision[8].value), "./refs/8.png");
}
