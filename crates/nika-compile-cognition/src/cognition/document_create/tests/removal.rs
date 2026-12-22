// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! « Find the empty files and delete them after I say yes », authored to its end: the candidate
//! lists the folder, asks, then removes each file with `nika:remove_file`, and no judge of the
//! door refuses it. The delete the request states was read as carried by nothing, in every round
//! of every author (live, 2026-12-21).

use super::{Scripted, policy};
use crate::{CompileOutcome, CompileRequest, CompileStatus};
use serde_json::json;

const LOCAL: &str = "Find the empty files in ./in/scratch and delete them after I say yes.";
const ELSEWHERE: &str =
    "List the files in ./in/scratch and delete them from our S3 bucket after I say yes.";

const GATED: &str = r#"nika: empty-scratch-files
const:
  folder_glob: "./in/scratch/*"
permits:
  tools: ["nika:glob", "nika:read", "nika:jq", "nika:prompt", "nika:remove_file"]
  fs:
    read: ["./in/scratch/**"]
    write: ["./in/scratch/**"]
tasks:
  files:
    invoke: { tool: "nika:glob", args: { pattern: "${{ const.folder_glob }}" } }
  texts:
    with: { paths: "${{ tasks.files.output }}" }
    for_each: { items: "${{ with.paths }}" }
    invoke: { tool: "nika:read", args: { path: "${{ item }}" } }
  empties:
    with: { paths: "${{ tasks.files.output }}", texts: "${{ tasks.texts.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { paths: "${{ with.paths }}", texts: "${{ with.texts }}" }
        expression: "[.paths, .texts] | transpose | map(select(.[1] == \"\") | .[0]) | {paths: ., count: length}"
  review:
    with: { list: "${{ tasks.empties.output.paths }}", count: "${{ tasks.empties.output.count }}" }
    when: "${{ with.count > 0 }}"
    invoke: { tool: "nika:prompt", args: { message: "Delete these empty files? ${{ with.list }}" } }
  remove:
    with: { list: "${{ tasks.empties.output.paths }}", approved: "${{ tasks.review.output }}" }
    when: "${{ with.approved == true }}"
    for_each: { items: "${{ with.list }}" }
    invoke: { tool: "nika:remove_file", args: { path: "${{ item }}" } }
"#;

/// The same candidate, its removal waiting for no one though the review still asks.
fn unheeded() -> String {
    GATED
        .replace(", approved: \"${{ tasks.review.output }}\"", "")
        .replace("    when: \"${{ with.approved == true }}\"\n", "")
}

/// The same candidate that asks no one.
fn ungated() -> String {
    let source = unheeded();
    let (before, rest) = source.split_once("  review:\n").expect("a review");
    let (_, after) = rest.split_once("  remove:\n").expect("a removal");
    format!("{before}  remove:\n{after}")
}

/// `intent` authored by a seat that writes `candidates`, one a round, and what each repair said.
async fn authored(intent: &str, candidates: &[&str]) -> (CompileOutcome, Vec<String>) {
    let answers = (candidates.iter())
        .map(|candidate| {
            json!({"candidate": candidate, "candidate_lines": [], "operations": [],
                "questions": [], "gaps": [], "notes": "scripted", "resolutions": []})
            .to_string()
        })
        .collect();
    let author = Scripted::new(answers);
    let cognition = crate::Cognition {
        provider: Some(&author),
        seat: None,
    };
    let request = CompileRequest::create(intent).with_authoring_policy(policy());
    let out = crate::compile_with_cognition_composed(&request, cognition, None, None)
        .await
        .expect("compiles");
    let repairs = author.closings().into_iter().skip(1).collect();
    (out, repairs)
}

/// The right candidate is READY as it was first written.
#[tokio::test]
async fn a_gated_removal_of_local_files_is_ready_in_its_first_round() {
    let (out, repairs) = authored(LOCAL, &[GATED]).await;
    assert_eq!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert_eq!(repairs, Vec::<String>::new());
    assert!(
        (out.candidate.as_deref()).is_some_and(|c| c.contains("nika:remove_file")),
        "{out:#?}"
    );
}

/// The approval stays owed: a removal that asks no one is sent back, then refused.
#[tokio::test]
async fn an_ungated_removal_is_refused_for_its_gate() {
    let ungated = ungated();
    let (out, repairs) = authored(LOCAL, &[&ungated, &ungated]).await;
    assert_ne!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert!(out.candidate.is_none(), "{out:#?}");
    assert!(!repairs.is_empty(), "{out:#?}");
    assert!(repairs[0].contains("MISSING APPROVAL"), "{}", repairs[0]);
    assert!(!repairs[0].contains("DROPPED EFFECT"), "{}", repairs[0]);
}

/// Words that hold no approval the reader binds: what the file removes is asked, never refused
/// nor accepted in silence. « No » runs it as written; « ask me » writes the gate, and the bytes
/// it gives ask nothing more.
#[tokio::test]
async fn an_ungated_removal_asks_one_question_and_takes_either_answer() {
    const KEY: &str = "effect.delete.approval";
    let ungated = ungated();
    for intent in [
        "Find the empty files in ./in/scratch and delete them.",
        "Find the empty files in ./in/scratch and delete them unless I object.",
        "Delete the empty files in ./in/scratch once Marie says yes.",
        "Trouve les fichiers vides de ./in/scratch et supprime ceux que je coche.",
    ] {
        let (out, repairs) = authored(intent, &[&ungated]).await;
        assert_eq!(repairs, Vec::<String>::new(), "{intent}");
        assert_eq!(out.status, CompileStatus::Incomplete, "{intent}: {out:#?}");
        assert!(out.candidate.is_none(), "{intent}");
        let keys: Vec<&str> = out.questions.iter().map(|q| q.key.as_str()).collect();
        assert_eq!(keys, [KEY], "{intent}");
        assert_eq!(
            out.questions[0].label,
            "Before it removes files of `./in/scratch/*`: ask you each time, or remove by itself?"
        );
        let record = out.provenance.plan.clone().expect("a record");
        for (word, gated) in [("automatic", false), ("human_first", true)] {
            let mut request = CompileRequest::create(intent);
            request.plan = Some(record.clone());
            (request.answers).insert(KEY.to_owned(), json!(word).to_string());
            let out = crate::compile(&request).expect("compiles");
            assert_eq!(out.questions, Vec::new(), "{intent} {word}: {out:#?}");
            let bytes = out.candidate.expect(word);
            let doc: serde_json::Value = serde_yaml_bw::from_str(&bytes).expect("yaml");
            assert_eq!(doc["tasks"].get("approve_remove").is_some(), gated);
            let when = gated.then_some("${{ with.approved == true }}");
            assert_eq!(doc["tasks"]["remove"]["when"].as_str(), when, "{bytes}");
            assert_eq!(
                doc["tasks"]["remove"]["invoke"]["args"]["path"], "${{ item }}",
                "the removal itself is the author's"
            );
        }
    }
}

/// A file that asks and does not listen is sent back to its author, whatever the request says of
/// asking: neither answer to a question about it would be true.
#[tokio::test]
async fn a_removal_that_ignores_its_review_is_refused() {
    let unheeded = unheeded();
    for intent in [
        "Find the empty files in ./in/scratch and delete them.",
        "Delete the empty files in ./in/scratch once Marie says yes.",
    ] {
        let (out, repairs) = authored(intent, &[&unheeded, &unheeded]).await;
        assert_ne!(out.status, CompileStatus::Ready, "{intent}: {out:#?}");
        assert!(out.candidate.is_none(), "{intent}");
        assert_eq!(out.questions, Vec::new(), "{intent}");
        assert!(repairs[0].contains("APPROVAL ORDER"), "{}", repairs[0]);
        let (out, _) = authored(intent, &[&unheeded, GATED]).await;
        assert_eq!(out.status, CompileStatus::Ready, "{intent}: {out:#?}");
    }
}

/// « Ask me » before a loop that sends each file's name with its rank: the gate stands before the
/// loop and reads neither, and the workflow is whole.
#[tokio::test]
async fn a_send_in_a_loop_takes_a_gate_that_reads_no_item() {
    const KEY: &str = "effect.send.approval";
    const LOOP: &str = r#"nika: scratch-names
permits:
  tools: ["nika:glob", "nika:notify"]
  fs: { read: ["./in/scratch/**"] }
  net: { http: ["hooks.acme.test"] }
tasks:
  files:
    invoke: { tool: "nika:glob", args: { pattern: "./in/scratch/*" } }
  send:
    with: { list: "${{ tasks.files.output }}" }
    for_each: { items: "${{ with.list }}" }
    invoke:
      tool: "nika:notify"
      args: { channel: webhook, severity: info, target: "https://hooks.acme.test/x", message: "${{ index }} ${{ item }}" }
"#;
    let intent = "Send the name of each file of ./in/scratch to https://hooks.acme.test/x.";
    let (out, repairs) = authored(intent, &[LOOP]).await;
    assert_eq!(repairs, Vec::<String>::new());
    let keys: Vec<&str> = out.questions.iter().map(|q| q.key.as_str()).collect();
    assert_eq!(keys, [KEY], "{out:#?}");
    let mut request = CompileRequest::create(intent).answer(KEY, "\"human_first\"");
    request.plan = out.provenance.plan.clone();
    let out = crate::compile(&request).expect("compiles");
    assert_eq!(out.questions, Vec::new(), "{out:#?}");
    let bytes = out.candidate.expect("a gated send");
    let doc: serde_json::Value = serde_yaml_bw::from_str(&bytes).expect("yaml");
    assert_eq!(
        doc["tasks"]["approve_send"]["invoke"]["args"]["message"],
        "The task `send` is about to send https://hooks.acme.test/x · ${{ with.list }}. Send?"
    );
    let clean = |d: &crate::CompileDiagnostic| !d.message.contains("NIKA-");
    assert!(out.diagnostics.iter().all(clean), "{:#?}", out.diagnostics);
}

/// A file that already asks is accepted with no question, whatever the request says of asking.
#[tokio::test]
async fn a_gated_removal_asks_no_question() {
    for intent in [
        "Find the empty files in ./in/scratch and delete them.",
        "Find the empty files in ./in/scratch and delete them, then tell me how many.",
        "Delete the empty files in ./in/scratch once Marie says yes.",
    ] {
        let (out, repairs) = authored(intent, &[GATED]).await;
        assert_eq!(out.status, CompileStatus::Ready, "{intent}: {out:#?}");
        assert_eq!(repairs, Vec::<String>::new(), "{intent}");
        assert_eq!(out.questions, Vec::new(), "{intent}");
    }
}

/// A delete held elsewhere is not done by removing files here.
#[tokio::test]
async fn a_local_removal_is_refused_for_a_delete_elsewhere() {
    let (out, repairs) = authored(ELSEWHERE, &[GATED, GATED]).await;
    assert_ne!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert!(out.candidate.is_none(), "{out:#?}");
    assert!(!repairs.is_empty(), "{out:#?}");
    assert!(repairs[0].contains("DROPPED EFFECT"), "{}", repairs[0]);
    assert!(repairs[0].contains("no local file"), "{}", repairs[0]);
}
