// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Two requests an author got right and the door read wrong, each followed to its end: one file
//! per item in a stated folder, refused as an unnamed destination in every round, and a
//! condition on a duration, asked for the cadence of a schedule nobody wanted (live,
//! 2026-12-22).

use super::{Scripted, policy};
use crate::{CompileOutcome, CompileRequest, CompileStatus};
use serde_json::json;

const WELCOME: &str = r#"nika: welcome-files
const:
  source_path: "./in/guests.csv"
  out_dir: "FOLDER"
permits:
  tools: ["nika:read", "nika:convert", "nika:jq", "nika:write"]
  fs:
    read: ["./in/guests.csv"]
    write: ["FOLDER/**"]
tasks:
  source:
    invoke: { tool: "nika:read", args: { path: "${{ const.source_path }}" } }
  guests:
    with: { text: "${{ tasks.source.output }}" }
    invoke: { tool: "nika:convert", args: { input: "${{ with.text }}", from: csv, to: json } }
  files:
    with: { guests: "${{ tasks.guests.output }}", dir: "${{ const.out_dir }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { guests: "${{ with.guests }}", dir: "${{ with.dir }}" }
        expression: ". as $all | [$all.guests | to_entries[] | {path: ($all.dir + \"/guest-\" + (.key + 1 | tostring) + \".txt\"), content: (.value | tojson)}]"
  save:
    with: { files: "${{ tasks.files.output }}" }
    for_each: { items: "${{ with.files }}" }
    invoke: { tool: "nika:write", args: { path: "${{ item.path }}", content: "${{ item.content }}" } }
"#;

/// The same files, each holding a drafted note: the drafts and the paths are joined by a
/// computation, and the write reads one pair at a time.
const NOTES: &str = r#"nika: welcome-notes
model: mock/echo
const:
  source_path: "./in/guests.csv"
  out_dir: "FOLDER"
permits:
  tools: ["nika:read", "nika:convert", "nika:jq", "nika:write"]
  fs:
    read: ["./in/guests.csv"]
    write: ["FOLDER/**"]
tasks:
  source:
    invoke: { tool: "nika:read", args: { path: "${{ const.source_path }}" } }
  guests:
    with: { text: "${{ tasks.source.output }}" }
    invoke: { tool: "nika:convert", args: { input: "${{ with.text }}", from: csv, to: json } }
  notes:
    with: { guests: "${{ tasks.guests.output }}" }
    for_each: { items: "${{ with.guests }}" }
    infer: { max_tokens: 400, prompt: "Write a short welcome note for this guest: ${{ item }}" }
  files:
    with: { notes: "${{ tasks.notes.output }}", dir: "${{ const.out_dir }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { notes: "${{ with.notes }}", dir: "${{ with.dir }}" }
        expression: ". as $all | [$all.notes | to_entries[] | {path: ($all.dir + \"/guest-\" + (.key + 1 | tostring) + \".txt\"), content: .value}]"
  save:
    with: { files: "${{ tasks.files.output }}" }
    for_each: { items: "${{ with.files }}" }
    invoke: { tool: "nika:write", args: { path: "${{ item.path }}", content: "${{ item.content }}" } }
"#;

const LATE: &str = r#"nika: late-invoices
const:
  source_path: "./in/invoices.csv"
  output_path: "./out/late.json"
permits:
  tools: ["nika:read", "nika:convert", "nika:date", "nika:jq", "nika:write"]
  fs:
    read: ["./in/invoices.csv"]
    write: ["./out/late.json"]
tasks:
  source:
    invoke: { tool: "nika:read", args: { path: "${{ const.source_path }}" } }
  invoices:
    with: { text: "${{ tasks.source.output }}" }
    invoke: { tool: "nika:convert", args: { input: "${{ with.text }}", from: csv, to: json } }
  now:
    invoke: { tool: "nika:date", args: { op: now } }
  late:
    with: { rows: "${{ tasks.invoices.output }}", now: "${{ tasks.now.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { rows: "${{ with.rows }}", now: "${{ with.now }}" }
        expression: "(.now | fromdateiso8601) as $now | [.rows[] | select(($now - (.due + \"T00:00:00Z\" | fromdateiso8601)) > 5 * 86400)] | tojson"
  save:
    with: { late: "${{ tasks.late.output }}" }
    invoke: { tool: "nika:write", args: { path: "${{ const.output_path }}", content: "${{ with.late }}" } }
"#;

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
    let mut request = CompileRequest::create(intent).with_authoring_policy(policy());
    if candidates[0].contains("model: mock/echo") {
        request = request.answer("model", r#""mock/echo""#);
    }
    let out = crate::compile_with_cognition_composed(&request, cognition, None, None)
        .await
        .expect("compiles");
    let repairs = author.closings().into_iter().skip(1).collect();
    (out, repairs)
}

/// The right candidate is READY as it was first written, in English and in French.
#[tokio::test]
async fn one_file_per_item_in_a_stated_folder_is_ready_in_its_first_round() {
    for (intent, candidate, folder) in [
        (
            "Read ./in/guests.csv and write one text file per guest in ./out/welcome",
            WELCOME,
            "./out/welcome",
        ),
        (
            "Lis ./in/guests.csv et écris un fichier texte par invité dans ./out/accueil",
            WELCOME,
            "./out/accueil",
        ),
        (
            "Read ./in/guests.csv and draft a welcome note for each guest, one text file per guest in ./out/welcome",
            NOTES,
            "./out/welcome",
        ),
        (
            "Lis ./in/guests.csv et rédige un mot de bienvenue pour chaque invité, un fichier texte par invité dans ./out/accueil",
            NOTES,
            "./out/accueil",
        ),
    ] {
        let right = candidate.replace("FOLDER", folder);
        let (out, repairs) = authored(intent, &[&right]).await;
        assert_eq!(repairs, Vec::<String>::new(), "{intent}");
        assert_eq!(out.status, CompileStatus::Ready, "{intent}: {out:#?}");
        assert!((out.candidate.as_deref()).is_some_and(|c| c.contains("for_each")));
    }
}

/// One file for the whole list is sent back with the folder it was asked, then refused.
#[tokio::test]
async fn one_file_for_the_whole_list_is_refused() {
    let single = WELCOME.replace("FOLDER", "./out/welcome").replace(
        "    for_each: { items: \"${{ with.files }}\" }\n    invoke: { tool: \"nika:write\", args: { path: \"${{ item.path }}\", content: \"${{ item.content }}\" } }",
        "    invoke: { tool: \"nika:write\", args: { path: \"./out/welcome/guest.txt\", content: \"${{ with.files }}\" } }",
    );
    let intent = "Read ./in/guests.csv and write one text file per guest in ./out/welcome";
    let (out, repairs) = authored(intent, &[&single, &single]).await;
    assert_ne!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert!(out.candidate.is_none(), "{out:#?}");
    assert!(!repairs.is_empty(), "{out:#?}");
    assert!(repairs[0].contains("one file per item"), "{}", repairs[0]);
}

/// A condition on a duration asks for no cadence: the workflow is whole as authored.
#[tokio::test]
async fn a_condition_on_a_duration_is_ready_without_a_cadence() {
    let intent = "For every invoice in ./in/invoices.csv that is more than 5 days late, copy its row to ./out/late.json";
    let (out, repairs) = authored(intent, &[LATE]).await;
    let keys: Vec<&str> = out.questions.iter().map(|q| q.key.as_str()).collect();
    assert_eq!(repairs, Vec::<String>::new(), "{keys:?}");
    assert_eq!(keys, Vec::<&str>::new(), "{:#?}", out.diagnostics);
    assert_eq!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
}

/// « Every Monday » beside the duration stays the schedule, whole and unasked.
#[tokio::test]
async fn a_cadence_beside_a_duration_is_the_only_schedule() {
    let intent = "Every Monday, copy the rows of ./in/invoices.csv that are more than 5 days late to ./out/late.json";
    let (out, _) = authored(intent, &[LATE]).await;
    let trigger = out.requested_trigger.as_ref().expect("a schedule");
    assert_eq!(trigger.source_hint.as_deref(), Some("every monday"));
    assert_eq!(trigger.cadence.as_deref(), Some("weekly"), "{trigger:?}");
    let keys: Vec<&str> = out.questions.iter().map(|q| q.key.as_str()).collect();
    assert!(!keys.contains(&"trigger.cadence"), "{keys:?}");
    assert!(out.candidate.is_some(), "{:#?}", out.diagnostics);
}
