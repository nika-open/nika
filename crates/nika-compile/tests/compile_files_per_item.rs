// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! « One text file per guest in ./out/welcome » is many files in a folder the request names. The
//! deterministic door writes one file at one path: it hands the request to an author instead of
//! asking which one file should receive the folder. A folder with no word of one file per item, or
//! with a doubt about it, keeps that question.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use nika_compile::{CompileRequest, DiagnosticKind, Strategy, compile};

#[test]
fn a_file_per_item_is_never_asked_for_one_path() {
    for intent in [
        "Read ./in/guests.csv and write a file for each guest in ./out/welcome/",
        "Lis ./in/guests.csv et écris un fichier texte par invité dans ./out/accueil",
        "Read ./in/guests.csv, draft a note for each guest and save each note in its own file in ./out/welcome",
    ] {
        let out = compile(&CompileRequest::create(intent)).expect("compile");
        let keys: Vec<&str> = out.questions.iter().map(|q| q.key.as_str()).collect();
        assert!(!keys.contains(&"const.output_path"), "{intent}: {keys:?}");
        assert_ne!(out.provenance.strategy, Some(Strategy::Hot), "{out:#?}");
        let said = (out.diagnostics.iter())
            .find(|d| d.kind == DiagnosticKind::Unknown && d.target == "intent")
            .expect(intent);
        for named in ["one file per item in a folder", "--authoring-model"] {
            assert!(said.message.contains(named), "{}", said.message);
        }
    }
}

#[test]
fn a_folder_alone_still_asks_its_file() {
    for intent in [
        "Read ./in/guests.csv and write the notes in ./out/welcome",
        // What is written once a run, sorted or sent is no file per item.
        "Read ./in/guests.csv and write one summary per run in ./out/reports",
        "Lis ./in/guests.csv et écris un rapport par mail dans ./out/rapports",
    ] {
        let out = compile(&CompileRequest::create(intent)).expect("compile");
        assert_eq!(out.provenance.strategy, Some(Strategy::Hot), "{out:#?}");
        assert!(
            out.questions.iter().any(|q| q.key == "const.output_path"),
            "{out:#?}"
        );
    }
}
