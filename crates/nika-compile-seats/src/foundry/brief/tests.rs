// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use nika_compile::KnowledgeReference;
use nika_compile_reader::plan::Plan;

use super::*;
use crate::shelf::{NOT_IN_USE, contracts, rendered};

fn row(kind: &str, name: &str) -> Value {
    json!({"kind": kind, "id": format!("{kind}:{name}"), "title": format!("Title of {name}"),
        "purpose": "Read a table and total it.", "notes": "A note.", "scope": "The scope.",
        "why_wrong": "The total is a model's.", "what": "What it is.",
        "constructs": ["for_each"], "callables": ["nika:jq"],
        "description": "What it does.", "args": ["path", "mode"], "sha256": "f00d"})
}

fn whole(row: &Value) -> String {
    format!("{}\n{}", row["id"], "whole entry ".repeat(400))
}

/// A pack of one close block and one far block, a pattern and a builtin, whose door states the
/// line of all but the close block, and the line of each builtin, as `Snapshot::pack` does.
fn pack() -> AuthoringKnowledge {
    let rows = [
        row("block", "close"),
        row("block", "far"),
        row("pattern", "sum"),
        row("callable", "nika:chart"),
        row("callable", "nika:fetch"),
    ];
    let references = (rows.iter())
        .map(|row| KnowledgeReference {
            kind: row["kind"].as_str().unwrap().to_owned(),
            id: row["id"].as_str().unwrap().to_owned(),
            text: whole(row),
        })
        .collect();
    let stated = |rows: &[Value]| -> Value {
        (rows.iter())
            .map(|row| {
                let mut stated = stand_in(&line(row).unwrap(), Some(&whole(row)));
                stated["why"] = json!("0.20 of the closest");
                (row["id"].as_str().unwrap().to_owned(), stated)
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    AuthoringKnowledge {
        references,
        selection: json!({ONE_LINE: {"rows": stated(&rows[1..3]), BUILTINS: stated(&rows[3..])}}),
        ..AuthoringKnowledge::default()
    }
}

/// The contracts an author reads beside [`pack`], for a request that edits `base`.
fn read(base: Option<&str>) -> Vec<Reference> {
    let pack = pack();
    contracts(
        &shown(&pack),
        &Plan::default(),
        &lines(&pack, BUILTINS),
        base,
    )
}

#[test]
fn a_line_says_the_id_and_the_purpose_and_never_the_bookkeeping() {
    assert_eq!(
        line(&row("block", "total")).unwrap(),
        "block:total — Title of total. Read a table and total it."
    );
    assert_eq!(
        line(&row("pattern", "sum")).unwrap(),
        "pattern:sum — Title of sum. Read a table and total it. A note. Uses for_each, nika:jq."
    );
    assert_eq!(
        line(&row("callable", "nika:fetch")).unwrap(),
        "nika:fetch — What it does. args: path, mode"
    );
    let mut long = row("block", "long");
    long["purpose"] = json!("é".repeat(200) + " " + &"word\n".repeat(200));
    let cut = line(&long).unwrap();
    assert!(!cut.contains('\n') && cut.ends_with("word…"), "{cut}");
    assert!(cut.chars().count() <= LONGEST + 1, "{cut}");
    assert_eq!(line(&row("source", "studio")), None);
}

/// Red when a line that is all an author reads of its entry is cut: a pattern's rule and a
/// builtin's arguments arrive to their last word.
#[test]
fn a_pattern_and_a_builtin_are_said_to_their_last_word() {
    let mut pattern = row("pattern", "long");
    pattern["purpose"] = json!("Write the rule first. ".repeat(40) + "THE LAST LAW");
    assert!(
        line(&pattern)
            .unwrap()
            .contains("THE LAST LAW A note. Uses ")
    );
    let mut builtin = row("callable", "nika:chart");
    builtin["description"] = json!("What it draws. ".repeat(40));
    assert!(line(&builtin).unwrap().ends_with(" args: path, mode"));
}

/// Red when the whole shelf comes back: only the close block is sent whole, every other row is
/// still named, and the receipts say which form was sent, of what and why.
#[test]
fn only_the_close_rows_are_read_whole_and_every_other_one_is_still_named() {
    let pack = pack();
    let shown = shown(&pack);
    let contracts = read(None);
    let text = rendered(&shown, &contracts);
    assert_eq!(text.matches("whole entry ").count(), 400, "one whole block");
    assert!(text.contains("## block:close\n"), "{text}");
    for named in ["- block:far — ", "- pattern:sum — ", "- nika:chart — "] {
        assert_eq!(text.matches(named).count(), 1, "{named}: {text}");
    }
    let far = receipt(&shown[1], Some(&pack));
    assert_eq!(far["kind"], "line");
    assert_eq!(far["one_line_of"]["why"], "0.20 of the closest");
    assert_eq!(
        far["one_line_of"]["sha256"],
        json!(sha256(&pack.references[1].text))
    );
    let close = receipt(&shown[0], Some(&pack));
    assert_eq!(close["kind"], "block");
    assert!(close.get("one_line_of").is_none(), "{close}");
}

#[test]
fn a_pack_a_seat_judged_and_a_pack_that_states_no_line_are_read_whole() {
    let mut judged_pack = pack();
    judged(&mut judged_pack);
    let whole = shown(&judged_pack);
    assert!(whole.iter().all(|r| r.kind != LINE && r.text.len() > 4000));
    let blocks = json!([{"component": {"id": "block:far"}, "purpose": "p", "holes": [{"name": "a", "type": "string"}]}]);
    assert_eq!(offered(blocks.clone(), Some(&judged_pack)), blocks);
    assert_eq!(offered(blocks.clone(), None), blocks);
}

/// Shortening twice is shortening once, and a door that folded the pack reads the same rows.
#[test]
fn a_shortened_pack_shows_the_same_references() {
    let mut folded = pack();
    shorten(&mut folded);
    assert_eq!(shown(&folded), shown(&pack()));
    assert!(with_contracts(&folded, "callable:nika:fetch"));
    assert!(!with_contracts(&folded, "block:far"));
    let once = folded.clone();
    shorten(&mut folded);
    assert_eq!(folded, once);
}

#[test]
fn a_component_far_from_the_request_keeps_what_composing_it_states() {
    let hole = json!({"name": "const.source_path", "type": "string", "note": "a long note"});
    let block = |id: &str| json!({"component": {"id": id, "version": "r3"}, "title": "T", "purpose": "P", "holes": [hole], "effects": ["fs.read"]});
    let listed = offered(
        json!([block("block:close"), block("block:far")]),
        Some(&pack()),
    );
    assert_eq!(listed[0], block("block:close"));
    assert_eq!(
        listed[1],
        json!({"component": {"id": "block:far", "version": "r3"}, "title": "T",
            "holes": ["const.source_path"], "effects": ["fs.read"]})
    );
}

/// A contract the author may need is never cut on a guess: every everyday builtin goes whole, the
/// network ones included, whatever the words of the request. Another builtin goes whole when the
/// file being edited uses it, as its line otherwise, and each receipt says which and of what.
#[test]
fn an_everyday_contract_and_one_the_edited_file_uses_are_read_whole() {
    let sent = |contracts: &[Reference], id: &str| {
        let sent: Vec<&Reference> = contracts.iter().filter(|r| r.id == id).collect();
        assert_eq!(sent.len(), 1, "{id}");
        receipt(sent[0], Some(&pack()))
    };
    let created = read(None);
    let fetch = sent(&created, "nika:fetch");
    assert_eq!(fetch["kind"], "callable");
    assert!(fetch["bytes"].as_u64().unwrap() > 20_000, "{fetch}");
    assert_eq!(
        fetch["contract_of"]["sha256"],
        json!(sha256(&whole(&row("callable", "nika:fetch"))))
    );
    assert_eq!(sent(&created, "nika:notify")["kind"], "callable");
    let chart = sent(&created, "nika:chart");
    assert_eq!(chart["kind"], LINE);
    assert_eq!(chart["one_line_of"]["why"], NOT_IN_USE);
    // The three spellings `nika check` accepts.
    for tool in ["\"nika:chart\"", "'nika:chart'", "nika:chart"] {
        let base = format!("tasks:\n  draw:\n    invoke: {{ tool: {tool}, args: {{}} }}\n");
        let chart = sent(&read(Some(&base)), "nika:chart");
        assert_eq!(chart["kind"], "callable", "{tool}");
        assert!(chart["contract_of"]["sha256"].is_string(), "{chart}");
    }
}
