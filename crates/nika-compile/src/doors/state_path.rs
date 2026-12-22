// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The file a workflow keeps for its next run, when the author asks the person for its path. A
//! workflow that reads the outside may keep that memory in its own state folder alone
//! (`./.nika/state/<name>/`, spec 10): anywhere else the check refuses it as a private read
//! (NIKA-SEC-009). The question offers the path that passes, and an answer the check would
//! refuse is told so with that path, before any model reads a candidate nobody can run.

use serde_json::{Value, json};

use super::answered_paths::inferred;
use crate::{CompileOutcome, DiagnosticKind};
use nika_check::analyzer::state_folder;
use nika_compile_reader::paths::{self, PathShape};

/// `path` without its leading `./`.
fn bare(path: &str) -> &str {
    path.trim_start_matches("./")
}

/// The name of the one file `text` states, when it can stand in the state folder as it is.
fn file_name(text: &str) -> Option<String> {
    let stated = paths::literals(text);
    let [PathShape::File(path)] = stated.as_slice() else {
        return None;
    };
    let name = path.rsplit('/').next()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    (!name.starts_with('.') && name.chars().all(plain)).then(|| name.to_owned())
}

/// What `source` holds under the constant `key` asks for.
fn held(source: &Value, key: &str) -> Option<String> {
    let slug = key.strip_prefix("const.")?;
    source["const"][slug].as_str().map(str::to_owned)
}

/// The same workflow with the file `key` names moved to `file` in its own state folder, and that
/// path; none unless the workflow both reads and writes that file, and is closed once it lies
/// there (`state_folder::closed`), which makes its memory no private read.
fn moved(source: &Value, key: &str, file: &str) -> Option<(String, nika_schema::raw::RawWorkflow)> {
    let current = held(source, key)?;
    let slug = key.strip_prefix("const.")?;
    let path = format!("./.nika/state/{}/{file}", source["nika"].as_str()?);
    let mut doc = source.clone();
    doc["const"][slug] = json!(path);
    for side in ["read", "write"] {
        let entries = doc.pointer_mut(&format!("/permits/fs/{side}"))?;
        let entry = (entries.as_array_mut()?.iter_mut())
            .find(|entry| entry.as_str().map(bare) == Some(bare(&current)))?;
        *entry = json!(path);
    }
    let workflow = crate::parse(&doc.to_string()).ok()?;
    let reach = nika_check::infer_permits(&workflow);
    let kept = [false, true].map(|write| inferred(&reach, write).contains(&path));
    (kept == [true, true] && state_folder::closed(&workflow)).then_some((path, workflow))
}

/// The file `question` is about: the one `answer` names, the one its own words give as an
/// example, or one named after the constant.
fn file(question: &Value, key: &str, answer: Option<&str>) -> String {
    let words = ["label", "why"].map(|field| question[field].as_str().unwrap_or_default());
    (answer.and_then(file_name))
        .or_else(|| words.into_iter().find_map(file_name))
        .unwrap_or_else(|| {
            format!(
                "{}.json",
                key.trim_start_matches("const.").replace('_', "-")
            )
        })
}

/// What the question adds when it asks where the workflow keeps its memory: the path to answer.
pub(super) fn proposal(question: &Value, source: &str) -> Option<String> {
    let key = question["key"].as_str()?;
    let source = crate::edit::literal_projection(source)?;
    let answer = held(&source, key);
    let (path, _) = moved(&source, key, &file(question, key, answer.as_deref()))?;
    Some(format!(
        "Proposed: `{path}`, in this workflow's own state folder, where what it keeps for its next run needs no approval."
    ))
}

/// Whether the answer to `question` keeps the workflow's memory where the check refuses it while
/// its own state folder passes: said on the question's key, with the path to answer.
pub(super) fn misplaced(question: &Value, source: &str, out: &mut CompileOutcome) -> bool {
    let Some(key) = question["key"].as_str() else {
        return false;
    };
    let told = || {
        let answered = crate::parse(source).ok()?;
        let source = crate::edit::literal_projection(source)?;
        let answer = held(&source, key)?;
        let (path, workflow) = moved(&source, key, &file(question, key, Some(&answer)))?;
        let refused = |workflow| {
            let report = nika_check::check(workflow);
            !(report.trifecta_findings.is_empty() && report.state_folder_findings.is_empty())
        };
        (refused(&answered) && !refused(&workflow)).then(|| {
            format!(
                "`{answer}` is outside this workflow's own state folder, and the check refuses a memory kept there: the workflow also reads the outside (NIKA-SEC-009). Answer `{path}` instead; nothing else has to change."
            )
        })
    };
    let Some(message) = told() else {
        return false;
    };
    crate::finding(out, DiagnosticKind::Missed, key, message);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMEMBERS: &str = r#"nika: seen-pages
const:
  state_file: "@ANSWER@"
permits:
  tools: ["nika:fetch", "nika:read", "nika:write"]
  net: { http: ["feeds.acme.test"] }
  fs:
    read: ["@ANSWER@"]
    write: ["./out/pages.md", "@ANSWER@"]
tasks:
  page:
    invoke: { tool: "nika:fetch", args: { url: "https://feeds.acme.test/a", mode: raw } }
  seen:
    invoke: { tool: "nika:read", args: { path: "${{ const.state_file }}" } }
    on_error: { on_codes: [NIKA-BUILTIN-READ-001], recover: "[]" }
  report:
    with: { page: "${{ tasks.page.output }}", seen: "${{ tasks.seen.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/pages.md", content: "${{ with.page }}${{ with.seen }}", overwrite: true } }
  keep:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:write", args: { path: "${{ const.state_file }}", content: "${{ with.page }}", overwrite: true } }
"#;

    fn question(label: &str) -> Value {
        json!({"key": "const.state_file", "label": label, "answer_type": "text", "why": "The request names no file."})
    }

    /// The question carries the path that passes, its file named as its own example or after the
    /// constant.
    #[test]
    fn the_question_offers_the_workflows_own_state_folder() {
        let asked = REMEMBERS.replace("@ANSWER@", "");
        for (label, file) in [
            (
                "Where is the memory kept (for example ./state/pages.json)?",
                "pages.json",
            ),
            ("Where is the memory kept?", "state-file.json"),
        ] {
            let said = proposal(&question(label), &asked).expect(label);
            let path = format!("`./.nika/state/seen-pages/{file}`");
            assert!(said.contains(&path), "{said}");
        }
        // A file the workflow only writes, or one it reads and never writes, is no memory.
        for alone in [
            asked.replace(
                "path: \"${{ const.state_file }}\", content",
                "path: \"./out/b.md\", content",
            ),
            asked.replace(
                "args: { path: \"${{ const.state_file }}\" }",
                "args: { path: \"./in/a.md\" }",
            ),
        ] {
            assert_eq!(proposal(&question("Where?"), &alone), None);
        }
    }

    /// An answer outside the folder is told so with the path that passes; one inside is not.
    #[test]
    fn an_answer_the_check_refuses_is_told_the_path_that_passes() {
        let mut out = crate::initial();
        let outside = REMEMBERS.replace("@ANSWER@", "./state/seen.json");
        assert!(misplaced(&question("Where?"), &outside, &mut out));
        let said = out.diagnostics.last().expect("a finding");
        assert_eq!(said.target, "const.state_file");
        for named in [
            "`./state/seen.json`",
            "`./.nika/state/seen-pages/seen.json`",
            "NIKA-SEC-009",
        ] {
            assert!(said.message.contains(named), "{}", said.message);
        }
        let inside = REMEMBERS.replace("@ANSWER@", "./.nika/state/seen-pages/seen.json");
        assert!(!misplaced(
            &question("Where?"),
            &inside,
            &mut crate::initial()
        ));
        // Nothing read outside this machine: the check takes the file where it is.
        let closed = outside.replace("mode: raw", "mode: raw, method: GET").replace(
            "invoke: { tool: \"nika:fetch\", args: { url: \"https://feeds.acme.test/a\", mode: raw, method: GET } }",
            "invoke: { tool: \"nika:uuid\" }",
        );
        assert!(!misplaced(
            &question("Where?"),
            &closed,
            &mut crate::initial()
        ));
    }
}
