// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One builtin on one page: its contract, the calls that use it, a small
//! workflow that checks clean, and the codes it fails with. The MCP
//! `nika_tools` tool answers it for a `name:`, and `nika explain
//! nika:<name>` prints it: one source, so the two cannot disagree.

use serde_json::{Value, json};

use crate::needs::NEEDS;

/// The smallest workflow that uses each builtin: the grants beside the tool
/// itself, and the arguments of the call. `nika-cli-host` checks every one
/// of them with the real checker.
const EXAMPLES: &[(&str, &str, &str)] = &[
    ("log", "", "{ message: \"3 new items\", level: info }"),
    (
        "emit",
        "",
        "{ event_type: items.new, payload: { count: 3 } }",
    ),
    (
        "assert",
        "",
        "{ condition: \"${{ 2 < 3 }}\", message: \"over the limit\" }",
    ),
    (
        "prompt",
        "",
        "{ message: \"Send the report?\", mode: confirm }",
    ),
    ("wait", "", "{ duration: \"2s\" }"),
    (
        "read",
        "fs: { read: [\"./notes.md\"] }",
        "{ path: ./notes.md }",
    ),
    (
        "write",
        "fs: { write: [\"./out/report.json\"] }",
        "{ path: ./out/report.json, content: { count: 3 }, overwrite: true, create_dirs: true }",
    ),
    (
        "edit",
        "fs: { read: [\"./notes.md\"], write: [\"./notes.md\"] }",
        "{ path: ./notes.md, find: draft, replace: final }",
    ),
    (
        "remove_file",
        "fs: { write: [\"./out/old.json\"] }",
        "{ path: ./out/old.json }",
    ),
    (
        "glob",
        "fs: { read: [\"./notes/**\"] }",
        "{ pattern: \"./notes/**/*.md\", exclude: \"./notes/README.md\" }",
    ),
    (
        "grep",
        "fs: { read: [\"./notes/**\"] }",
        "{ pattern: \"TODO\", path: ./notes }",
    ),
    (
        "jq",
        "",
        "{ input: [{ n: 2 }, { n: 1 }], expression: \"sort_by(.n) | map(.n)\" }",
    ),
    ("json_diff", "", "{ before: { a: 1 }, after: { a: 2 } }"),
    (
        "validate",
        "",
        "{ data: { n: 1 }, schema: { type: object, required: [n] } }",
    ),
    (
        "json_merge_patch",
        "",
        "{ target: { a: 1 }, patch: { b: 2 } }",
    ),
    (
        "convert",
        "",
        "{ input: \"a,b\\n1,2\\n\", from: csv, to: json }",
    ),
    ("uuid", "", "{}"),
    ("date", "", "{ op: now, tz: Europe/Paris }"),
    ("hash", "", "{ content: \"some text\", algo: sha256 }"),
    (
        "decide",
        "fs: { read: [\"./publish.bundle.json\"] }",
        "{ bundle: ./publish.bundle.json, evidence: { t: \"2026-01-05T09:00:00Z\", evidence: [] } }",
    ),
    (
        "fetch",
        "net: { http: [\"example.com\"] }",
        "{ url: \"https://example.com/feed.xml\", mode: feed }",
    ),
    (
        "notify",
        "net: { http: [\"hooks.example.com\"] }",
        "{ target: \"https://hooks.example.com/in\", message: \"3 new items\" }",
    ),
    ("inspect", "", "{ view: cost }"),
    (
        "chart",
        "fs: { write: [\"./out/count.svg\"] }",
        "{ data: [{ day: mon, n: 3 }, { day: tue, n: 5 }], chart: { type: bar, x: day, y: n }, out: ./out/count.svg }",
    ),
    (
        "tts_generate",
        "fs: { write: [\"./out/**\"] }",
        "{ text: \"Three new items.\", output_dir: ./out, provider: mock }",
    ),
    (
        "image_generate",
        "fs: { write: [\"./out/**\"] }",
        "{ prompt: \"a lighthouse at dawn\", output_dir: ./out, provider: mock }",
    ),
    (
        "image_fx",
        "fs: { read: [\"./photo.png\"], write: [\"./out/photo.png\"] }",
        "{ input: ./photo.png, ops: [{ resize: { width: 800 } }], out: ./out/photo.png }",
    ),
    (
        "image_compose",
        "fs: { read: [\"./a.png\", \"./b.png\"], write: [\"./out/sheet.png\"] }",
        "{ inputs: [./a.png, ./b.png], layout: row, out: ./out/sheet.png }",
    ),
];

/// The workflow of [`EXAMPLES`] for `name`, or the agent that is offered a
/// tool only an agent loop may call.
fn example(name: &str) -> Option<String> {
    if matches!(name, "done" | "compose") {
        return Some(format!(
            "nika: try-{name}\nmodel: mock/echo\npermits:\n  tools: [\"nika:{name}\"]\ntasks:\n  \
             one:\n    agent:\n      prompt: \"Count the words of « one two ».\"\n      tools: \
             [\"nika:{name}\"]\n      max_turns: 3\n      max_tokens_total: 500\n"
        ));
    }
    let (_, grants, args) = EXAMPLES.iter().find(|(tool, ..)| *tool == name)?;
    let grants = if grants.is_empty() {
        String::new()
    } else {
        format!("  {grants}\n")
    };
    Some(format!(
        "nika: try-{}\npermits:\n  tools: [\"nika:{name}\"]\n{grants}tasks:\n  one:\n    invoke:\n      \
         tool: \"nika:{name}\"\n      args: {args}\n",
        name.replace('_', "-")
    ))
}

/// The page of one builtin (`fetch` or `nika:fetch`): its row of
/// [`crate::tools_json`], the `calls` of the need table, an `example`
/// workflow, and the `codes` prefix of its own failures. `None` for a name
/// that is no builtin.
#[must_use]
pub fn card(name: &str) -> Option<Value> {
    let bare = name.strip_prefix(crate::NAMESPACE).unwrap_or(name);
    let wanted = format!("{}{bare}", crate::NAMESPACE);
    let mut row = crate::tools_json()["tools"]
        .as_array()?
        .iter()
        .find(|row| row["name"] == wanted)?
        .clone();
    let calls: Vec<Value> = NEEDS
        .iter()
        .filter(|need| need.tool == bare)
        .map(|need| json!({ "for": need.job, "with": need.with, "gives": need.gives }))
        .collect();
    let page = row.as_object_mut()?;
    page.insert("calls".to_owned(), json!(calls));
    page.insert("example".to_owned(), json!(example(bare)));
    page.insert(
        "codes".to_owned(),
        json!(format!("NIKA-BUILTIN-{}-*", bare.to_ascii_uppercase())),
    );
    Some(row)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::card;

    #[test]
    fn every_builtin_has_a_whole_page() {
        for def in crate::tool_defs() {
            let page = card(&def.name).expect("a page");
            assert_eq!(page["name"], def.name);
            assert_eq!(page["parameters"], def.parameters);
            assert!(!page["calls"].as_array().expect("calls").is_empty());
            let example = page["example"].as_str().expect("an example");
            assert!(example.contains(&def.name), "{example}");
        }
        assert_eq!(card("fetch"), card("nika:fetch"));
        assert!(card("nika:ghost").is_none());
    }
}
