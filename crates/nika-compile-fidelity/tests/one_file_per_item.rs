// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! « One text file per guest in ./out/welcome » names its destination: the folder, one file per
//! item. A `nika:write` under a `for_each:` that writes each item inside that folder carries it,
//! whether its path is composed in place or computed by an earlier task; a write outside the
//! folder, one file for the whole list, or a file that holds no produced result does not.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use nika_compile_fidelity::fidelity::{Diagnostic, laws};
use nika_compile_reader::lexicon;
use serde_json::{Value, json};

const COPIED: [(&str, &str); 2] = [
    (
        "Read ./in/guests.csv and write one text file per guest in ./out/welcome",
        "./out/welcome",
    ),
    (
        "Lis ./in/guests.csv et écris un fichier texte par invité dans ./out/accueil",
        "./out/accueil",
    ),
];

const DRAFTED: [(&str, &str); 2] = [
    (
        "Read ./in/guests.csv and draft a welcome note for each guest, one text file per guest in ./out/welcome.",
        "./out/welcome",
    ),
    (
        "Lis ./in/guests.csv et rédige un mot de bienvenue pour chaque invité, un fichier texte par invité dans ./out/accueil.",
        "./out/accueil",
    ),
];

/// Every guest gets a drafted note, and `save` writes the files `plan` computes.
fn computed(folder: &str) -> Value {
    json!({
        "nika": "welcome-notes",
        "const": {"source_path": "./in/guests.csv", "out_dir": folder},
        "permits": {
            "tools": ["nika:read", "nika:convert", "nika:jq", "nika:write"],
            "fs": {"read": ["./in/guests.csv"], "write": [format!("{folder}/**")]}
        },
        "tasks": {
            "source": {"invoke": {"tool": "nika:read", "args": {"path": "${{ const.source_path }}"}}},
            "guests": {"with": {"text": "${{ tasks.source.output }}"},
                "invoke": {"tool": "nika:convert", "args": {"input": "${{ with.text }}", "from": "csv", "to": "json"}}},
            "notes": {"with": {"guests": "${{ tasks.guests.output }}"},
                "for_each": {"items": "${{ with.guests }}"},
                "infer": {"prompt": "Write a welcome note for this guest: ${{ item }}"}},
            "plan": {"with": {"guests": "${{ tasks.guests.output }}", "notes": "${{ tasks.notes.output }}", "dir": "${{ const.out_dir }}"},
                "invoke": {"tool": "nika:jq", "args": {
                    "input": {"guests": "${{ with.guests }}", "notes": "${{ with.notes }}", "dir": "${{ with.dir }}"},
                    "expression": ". as $all | [range(0; .guests | length) as $i | {path: ($all.dir + \"/\" + $all.guests[$i].name + \".txt\"), content: $all.notes[$i]}]"}}},
            "save": {"with": {"files": "${{ tasks.plan.output }}"},
                "for_each": {"items": "${{ with.files }}"},
                "invoke": {"tool": "nika:write", "args": {"path": "${{ item.path }}", "content": "${{ item.content }}"}}}
        }
    })
}

/// The same work, each path composed in the write itself.
fn composed(folder: &str) -> Value {
    let mut doc = computed(folder);
    doc["tasks"]["save"]["invoke"]["args"]["path"] =
        json!("${{ const.out_dir }}/${{ item.name }}.txt");
    doc
}

/// What the laws say of the destination.
fn destination(intent: &str, doc: &Value) -> Vec<String> {
    let intent = lexicon::fold_apostrophes(intent);
    let plan = lexicon::read(&intent).plan;
    let mut found: Vec<Diagnostic> = Vec::new();
    laws(&intent, &plan, doc, &[], &[], &[], &mut found);
    (found.into_iter())
        .filter(|d| d.kind == "destination")
        .map(|d| d.message)
        .collect()
}

#[test]
fn a_write_of_each_item_inside_the_stated_folder_carries_it() {
    for (intent, folder) in COPIED.into_iter().chain(DRAFTED) {
        for doc in [computed(folder), composed(folder)] {
            assert_eq!(destination(intent, &doc), Vec::<String>::new(), "{intent}");
        }
    }
}

#[test]
fn a_write_outside_the_folder_or_one_file_for_the_list_is_refused() {
    for (intent, folder) in COPIED.into_iter().chain(DRAFTED) {
        // Another folder, in the path itself and in what a computed path may reach.
        let mut outside = composed(folder);
        outside["const"]["out_dir"] = json!("./in/copies");
        let mut beyond = computed(folder);
        beyond["permits"]["fs"]["write"] = json!(["./in/copies/**"]);
        let mut climbing = composed(folder);
        climbing["tasks"]["save"]["invoke"]["args"]["path"] =
            json!(format!("{folder}/../${{{{ item.name }}}}.txt"));
        // One file for the whole list, once and written again for each item.
        let mut once = computed(folder);
        once["tasks"]["save"] = json!({"with": {"files": "${{ tasks.plan.output }}"},
            "invoke": {"tool": "nika:write", "args": {"path": format!("{folder}/guests.txt"), "content": "${{ with.files }}"}}});
        let mut again = composed(folder);
        again["tasks"]["save"]["invoke"]["args"]["path"] = json!(format!("{folder}/guests.txt"));
        // Nothing written at all.
        let mut dropped = computed(folder);
        dropped["tasks"].as_object_mut().unwrap().remove("save");
        for doc in [outside, beyond, climbing, once, again, dropped] {
            let said = destination(intent, &doc);
            assert_eq!(said.len(), 1, "{intent}\n{doc:#}\n{said:#?}");
            for named in [
                "UNWRITTEN DESTINATION",
                "one file per item",
                folder,
                "`for_each:`",
            ] {
                assert!(said[0].contains(named), "{}", said[0]);
            }
        }
    }
}

#[test]
fn a_file_that_holds_no_produced_note_is_refused_when_the_request_asks_one() {
    for (intent, folder) in DRAFTED {
        let mut raw = composed(folder);
        raw["tasks"]["save"]["with"]["files"] = json!("${{ tasks.guests.output }}");
        let said = destination(intent, &raw);
        assert_eq!(said.len(), 1, "{intent}: {said:#?}");
        assert!(said[0].contains("`content` must read it"), "{}", said[0]);
    }
}

/// Items the request lists itself may have a task each; one file still is not one per item.
#[test]
fn a_write_for_each_listed_item_carries_the_folder() {
    let intent = "Read ./in/notice.md and write one text file per language in ./out/notices: English, French and German";
    let write = |language: &str| {
        json!({"with": {"text": format!("${{{{ tasks.in_{language}.output }}}}")},
            "invoke": {"tool": "nika:write", "args": {"path": format!("./out/notices/{language}.txt"), "content": "${{ with.text }}"}}})
    };
    let mut doc = json!({"nika": "notices", "tasks": {
        "source": {"invoke": {"tool": "nika:read", "args": {"path": "./in/notice.md"}}}
    }});
    for language in ["english", "french", "german"] {
        doc["tasks"][format!("in_{language}")] = json!({
            "with": {"text": "${{ tasks.source.output }}"},
            "infer": {"prompt": format!("Write this notice in {language}: ${{{{ with.text }}}}")}});
    }
    doc["tasks"]["english"] = write("english");
    assert_eq!(destination(intent, &doc).len(), 1, "one file for the list");
    doc["tasks"]["again"] = write("english");
    assert_eq!(destination(intent, &doc).len(), 1, "the same file twice");
    doc["tasks"]["french"] = write("french");
    doc["tasks"]["german"] = write("german");
    assert_eq!(destination(intent, &doc), Vec::<String>::new());
}

/// « Into a file » and « one report per week » keep the law they had.
#[test]
fn an_unnamed_single_file_and_a_file_per_period_keep_their_law() {
    let intent = "Summarize ./in/notes.md into a file";
    let doc = json!({"nika": "summary", "tasks": {
        "source": {"invoke": {"tool": "nika:read", "args": {"path": "./in/notes.md"}}},
        "draft": {"with": {"text": "${{ tasks.source.output }}"}, "infer": {"prompt": "Summarize: ${{ with.text }}"}}
    }});
    let said = destination(intent, &doc);
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(said[0].contains("a file it does not name"), "{}", said[0]);
    let mut written = doc;
    written["tasks"]["save"] = json!({"with": {"text": "${{ tasks.draft.output }}"},
        "invoke": {"tool": "nika:write", "args": {"path": "${{ const.output_path }}", "content": "${{ with.text }}"}}});
    written["const"] = json!({"output_path": ""});
    assert_eq!(destination(intent, &written), Vec::<String>::new());
}

/// Where the words leave a doubt, one file in the folder carries the write and so does one for
/// each item; a file elsewhere keeps the law of a file the request does not name.
#[test]
fn one_file_or_several_carry_a_write_whose_words_leave_a_doubt() {
    for (intent, folder) in [
        (
            "Read ./in/guests.csv and write one summary per run in ./out/reports",
            "./out/reports",
        ),
        (
            "Read ./in/guests.csv and write one summary per country in ./out/reports",
            "./out/reports",
        ),
        (
            "Lis ./in/guests.csv et écris un rapport par mail dans ./out/rapports",
            "./out/rapports",
        ),
        (
            "Lis ./in/guests.csv et écris un tableau trié par nom dans ./out/rapports",
            "./out/rapports",
        ),
    ] {
        let mut once = computed(folder);
        once["tasks"]["save"] = json!({"with": {"files": "${{ tasks.plan.output }}"},
            "invoke": {"tool": "nika:write", "args": {"path": format!("{folder}/report.md"), "content": "${{ with.files }}"}}});
        for doc in [once.clone(), composed(folder), computed(folder)] {
            assert_eq!(destination(intent, &doc), Vec::<String>::new(), "{intent}");
        }
        once["tasks"].as_object_mut().unwrap().remove("save");
        let said = destination(intent, &once);
        assert_eq!(said.len(), 1, "{intent}: {said:#?}");
        assert!(!said[0].contains("one file per item"), "{}", said[0]);
    }
}
