// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The current release (r3.6 under the r2 run contract) against its producer's record, written out
//! apart from the module's constants: the issued identity, the payload's exact inventory and kind
//! counts, the same admission on disk and in memory, and a moved, added or foreign byte refused,
//! typed. Its pins are tested beside the pin, in nika-onboard (`knowledge::pin`).

use nika_compile_seats::foundry::release::r2;

use super::*;

const R2_SNAPSHOT: &str = "6793e59ef58c77850e30cb848b27fb3371b8d9290d21492ccd953fdc61328c82";
const R2_POLICY: &str = "policy-additive-1";
const R2_POLICY_SHA256: &str = "364a70c4bdb0eee978999e46332aa59eed9f5a477db6a03ff16af05c16b0995d";
/// The payload as qualified: its files, their bytes, its rows by kind and its relations.
const R2_FILES: usize = 170;
const R2_BYTES: usize = 1_570_295;
const R2_ROWS: [(&str, usize); 15] = [
    ("blocks", 54),
    ("callables", 29),
    ("capability_interfaces", 32),
    ("constructs", 30),
    ("counterexamples", 48),
    ("diagnostics", 112),
    ("examples", 33),
    ("families", 18),
    ("intent_facets", 14),
    ("patterns", 97),
    ("pattern_packs", 31),
    ("repair_principles", 0),
    ("skeletons", 23),
    ("skills", 15),
    ("source_artifacts", 9),
];
const R2_RELATIONS: usize = 2674;

fn r2_identity() -> TrustedIdentity {
    TrustedIdentity::r2(R2_SNAPSHOT, R2_POLICY, R2_POLICY_SHA256).expect("issued")
}

/// The policy the retained r3.2 and r3.5 releases were built under.
const FORMER_POLICY: &str = "policy-r2";
const FORMER_POLICY_SHA256: &str =
    "fb070b7ac25066c86c3fe41d4253d25741565b8c494908658661b868d1ae5764";

/// The r3.5 release current before r3.6, retained as what differs from it.
const R3_5_SNAPSHOT: &str = "b9406fa6606b4c9656f72e9fe5d5898dc3842b7cf13804ad9a9f053a2568b004";
const R3_5_FILES: usize = 162;
const R3_5_BYTES: usize = 1_518_687;
const R3_5_ROWS: [(&str, usize); 3] = [("blocks", 50), ("counterexamples", 44), ("patterns", 94)];
const R3_5_RELATIONS: usize = 2564;

/// The r3.2 release current before r3.5, retained whole: the records pinned to it reopen its
/// issued bytes, never the current ones.
const R3_2_SNAPSHOT: &str = "8d52df01a5105fc4661851218e89ca172c5799bf3016aedbce1574ecac096075";
const R3_2_FILES: usize = 153;
const R3_2_BYTES: usize = 1_297_216;
const R3_2_BLOCKS: usize = 41;
const R3_2_FAMILIES: usize = 16;
const R3_2_RELATIONS: usize = 2108;

/// The typed refusal of the embedded door, under its label.
fn refused(result: Result<Snapshot, KnowledgeError>) -> RefusalCode {
    match result {
        Err(KnowledgeError::Unavailable { root, code, .. }) => {
            assert_eq!(root, PathBuf::from(LABEL));
            code
        }
        other => panic!("refused: {other:?}"),
    }
}

#[test]
fn the_current_release_is_the_issued_r2_payload_with_its_exact_counts() {
    assert_eq!(identity().unwrap(), r2_identity());
    let files = current::files();
    assert_eq!(files.len(), R2_FILES);
    assert_eq!(files.values().map(Vec::len).sum::<usize>(), R2_BYTES);
    let snapshot = admit(Some(&r2_identity())).expect("current admitted");
    assert_eq!(snapshot.manifest_sha256(), R2_SNAPSHOT);
    assert_eq!(snapshot.profile(), r2::PROFILE);
    let record = snapshot.identity();
    assert_eq!(record["dir"], LABEL, "a label, never a path on disk");
    assert_eq!(record["verification"]["admission"], r2::PROFILE);
    assert_eq!(record["verification"]["policy"]["id"], R2_POLICY);
    assert_eq!(record["verification"]["policy"]["sha256"], R2_POLICY_SHA256);
    for (stem, rows) in R2_ROWS {
        assert_eq!(snapshot.rows(stem).len(), rows, "{stem}");
    }
    assert_eq!(snapshot.relations.len(), R2_RELATIONS);
}

#[test]
#[cfg(unix)]
fn the_current_release_admits_identically_on_disk() {
    let root = tempfile::tempdir().unwrap();
    crate::fixture::write_files(root.path(), &current::files()).unwrap();
    let disk = Snapshot::open(root.path(), Some(&r2_identity())).unwrap();
    let memory = admit(Some(&r2_identity())).unwrap();
    assert_eq!(disk.manifest_sha256(), memory.manifest_sha256());
    assert_eq!(disk.rows_sha256(), memory.rows_sha256());
}

#[test]
fn a_moved_or_added_current_file_and_a_wrong_policy_are_refused() {
    let mut files = current::files();
    files
        .get_mut("blocks/validate-quarantine-total.nika")
        .expect("the composition witness's block")[0] ^= 1;
    assert_eq!(
        refused(Snapshot::from_files(LABEL, files, Some(&r2_identity()))),
        RefusalCode::PinMismatch
    );
    let mut files = current::files();
    files.insert(
        "blocks/unlisted.nika".to_owned(),
        b"nika: unlisted\n".to_vec(),
    );
    assert!(matches!(
        refused(Snapshot::from_files(LABEL, files, Some(&r2_identity()))),
        RefusalCode::ExtraFile | RefusalCode::UnexpectedFile
    ));
    let wrong = TrustedIdentity::r2(R2_SNAPSHOT, R2_POLICY, &"0".repeat(64)).unwrap();
    assert_eq!(refused(admit(Some(&wrong))), RefusalCode::PolicyMismatch);
}

#[test]
fn the_retained_r3_2_release_reopens_its_issued_bytes() {
    let pinned =
        TrustedIdentity::r2(R3_2_SNAPSHOT, FORMER_POLICY, FORMER_POLICY_SHA256).expect("issued");
    let files = r3_2_20261012::files();
    assert_eq!(files.len(), R3_2_FILES);
    assert_eq!(files.values().map(Vec::len).sum::<usize>(), R3_2_BYTES);
    let snapshot = admit(Some(&pinned)).expect("the retained r3.2 release");
    assert_eq!(snapshot.manifest_sha256(), R3_2_SNAPSHOT);
    assert_eq!(snapshot.profile(), r2::PROFILE);
    assert_eq!(snapshot.rows("blocks").len(), R3_2_BLOCKS);
    assert_eq!(snapshot.rows("families").len(), R3_2_FAMILIES);
    assert_eq!(snapshot.relations.len(), R3_2_RELATIONS);
    assert_ne!(
        R3_2_SNAPSHOT,
        identity().unwrap().snapshot_sha256(),
        "new authoring never selects it"
    );
}

/// Red when one rebuilt byte is not r3.5's: its own manifest, whose digest its pins hold, names
/// the digest of every file it had.
#[test]
fn the_retained_r3_5_release_is_rebuilt_byte_for_byte() {
    use nika_event::source_id::sha256_hex;
    let files = r3_5_20261016::files();
    assert_eq!(files.len(), R3_5_FILES);
    assert_eq!(files.values().map(Vec::len).sum::<usize>(), R3_5_BYTES);
    let manifest = &files["knowledge/manifest.json"];
    assert_eq!(sha256_hex(manifest), R3_5_SNAPSHOT);
    let manifest: serde_json::Value = serde_json::from_slice(manifest).unwrap();
    let pins = manifest["files"].as_object().unwrap();
    assert_eq!(pins.len(), R3_5_FILES - 1, "every file but the manifest");
    for (path, digest) in pins {
        assert_eq!(digest, &sha256_hex(&files[path]), "{path}");
    }
    let pinned =
        TrustedIdentity::r2(R3_5_SNAPSHOT, FORMER_POLICY, FORMER_POLICY_SHA256).expect("issued");
    let snapshot = admit(Some(&pinned)).expect("the retained r3.5 release");
    assert_eq!(snapshot.manifest_sha256(), R3_5_SNAPSHOT);
    for (stem, rows) in R3_5_ROWS {
        assert_eq!(snapshot.rows(stem).len(), rows, "{stem}");
    }
    assert_eq!(snapshot.relations.len(), R3_5_RELATIONS);
}

/// A delta is never trusted: a piece that does not fit leaves its file out, a moved byte is not
/// the pinned one, and the strict door refuses both.
#[test]
fn a_delta_that_does_not_fit_or_moves_a_byte_is_refused_by_the_door() {
    let pinned =
        TrustedIdentity::r2(R3_5_SNAPSHOT, FORMER_POLICY, FORMER_POLICY_SHA256).expect("issued");
    let whole = r3_5_20261016::files();
    let rebuilt = |pieces: serde_json::Value| {
        let delta = serde_json::json!({"without": [], "files": {"NOTICE.md": pieces}});
        let files = delta::rebuild(&delta.to_string(), whole.clone());
        Snapshot::from_files(LABEL, files, Some(&pinned))
    };
    let size = whole["NOTICE.md"].len();
    assert!(rebuilt(serde_json::json!([[0, size]])).is_ok(), "the same");
    for outside in [
        serde_json::json!([[0, size + 1]]),
        serde_json::json!([[u64::MAX, 2]]),
        serde_json::json!([[0]]),
        serde_json::json!([null]),
    ] {
        assert_eq!(refused(rebuilt(outside)), RefusalCode::MissingFile);
    }
    assert_eq!(
        refused(rebuilt(serde_json::json!([[0, size - 1], "."]))),
        RefusalCode::PinMismatch
    );
    assert!(delta::rebuild("not json", BTreeMap::new()).is_empty());
}

/// Three jobs measured with and without what they add: each reaches an author whole, its block
/// and the near miss it warns about, and its pattern by its line, in English and in French.
const JOBS: [(&str, &str, [&str; 2]); 4] = [
    (
        "quotes-checked-against-source",
        "quote-found-in-source",
        [
            "The signed leases are text files in ./in/leases. For each one, give the notice period and the rent review, with the exact sentence of the lease each time, in ./out/leases.md.",
            "Les baux signés sont en texte dans ./in/baux. Pour chacun, donne le préavis et la révision du loyer, avec la phrase exacte du bail à chaque fois, dans ./out/baux.md.",
        ],
    ),
    (
        "printed-rule-recomputed",
        "facts-a-test-reads",
        [
            "Our supplier invoices are text files in ./in/invoices. Make a table of supplier, net, tax and total in ./out/invoices.csv, and tell me which ones have a wrong tax.",
            "Les factures de nos fournisseurs sont en texte dans ./in/factures. Fais un tableau fournisseur, hors taxe, TVA et total dans ./out/factures.csv, et dis-moi celles dont la TVA est fausse.",
        ],
    ),
    (
        "model-names-then-labels",
        "model-names-then-labels",
        [
            "./in/reviews.csv holds the reviews our guests left this summer. What are the four most frequent complaints? Write each one in ./out/complaints.md with how many reviews mention it and two examples copied word for word.",
            "./in/avis.csv contient les avis laissés par nos clients cet été. Quels sont les quatre reproches qui reviennent le plus ? Écris chacun dans ./out/reproches.md avec le nombre d'avis et deux avis recopiés mot pour mot.",
        ],
    ),
    (
        "amounts-added-in-cents",
        "integer-cents",
        [
            "./in/tills.json has the evenings of our café: the sales of each evening one by one, and the money counted when we closed. Write ./out/gaps.md with the evenings where the money counted is not the sum of the sales, and the size of the gap.",
            "./in/dons.csv contient les dons reçus par l'association cette année (date, donateur, campagne, montant). Écris dans ./out/bilan.md le total reçu par campagne, de la plus généreuse à la moins généreuse, puis le total général.",
        ],
    ),
];

#[test]
fn each_measured_job_reaches_the_author_whole_in_english_and_in_french() {
    use nika_compile_seats::foundry::brief::{LINE, shown};
    let snapshot = admit(Some(&r2_identity())).expect("current admitted");
    let files = current::files();
    for (block, pattern, requests) in JOBS {
        for intent in requests {
            let pack = snapshot.pack(intent, None).expect("composed");
            let read = shown(&pack);
            let of = |id: String| read.iter().find(|r| r.id == id);
            for (id, file) in [
                (format!("block:{block}"), format!("blocks/{block}.nika")),
                (
                    format!("counterexample:authored:{block}"),
                    format!("counterexamples/authored-{block}.nika"),
                ),
            ] {
                let row = of(id.clone()).unwrap_or_else(|| panic!("{id} for {intent}"));
                assert_ne!(row.kind, LINE, "{id} for {intent}");
                let body = std::str::from_utf8(&files[&file]).expect("text");
                assert!(row.text.contains(body.trim_end()), "{id} for {intent}");
            }
            let line = of(format!("pattern:{pattern}")).expect("the pattern");
            assert_eq!(line.kind, LINE, "{intent}");
        }
    }
}

/// A near miss that names no example stands beside the block it warns about: the author reads it
/// as a line when that block is one, and a near miss that names an example keeps following it.
#[test]
fn a_near_miss_is_read_as_the_row_it_stands_beside() {
    use nika_compile_seats::foundry::brief::lines;
    let snapshot = admit(Some(&r2_identity())).expect("current admitted");
    let beside = |id: &str| snapshot.beside(snapshot.row(id).expect("the near miss"));
    assert_eq!(
        beside("counterexample:authored:printed-rule-recomputed"),
        ["block:printed-rule-recomputed"]
    );
    assert_eq!(
        beside("counterexample:boundary:ties-arrival-order"),
        ["example:boundary:ties-arrival-order", "pattern:rank-top-k"]
    );
    let pack = snapshot
        .pack(
            "Résume chaque note du dossier ./in/notes et écris un résumé par fichier",
            None,
        )
        .expect("composed");
    let lines = lines(&pack, "rows");
    for id in [
        "block:quotes-checked-against-source",
        "counterexample:authored:quotes-checked-against-source",
    ] {
        assert!(lines.contains_key(id), "{id} is not close to this request");
    }
}

/// Red when a held-out example still ranks the visible ones: each example's own sentence, its
/// corpus held out, is measured against the closest example the author can read.
#[test]
fn a_held_out_example_never_sets_the_measure_of_the_visible_ones() {
    let snapshot = admit(Some(&r2_identity())).expect("current admitted");
    let mut measured = 0;
    for row in snapshot.rows("examples") {
        let (Some(id), Some(intent), Some(corpus)) = (
            row["id"].as_str(),
            row["intent"].as_str(),
            row["corpus"].as_str(),
        ) else {
            continue;
        };
        let pack = snapshot.pack(intent, Some(corpus)).expect("composed");
        let recalled = pack.selection["examples"].as_array().expect("examples");
        assert!(recalled.iter().all(|entry| entry["id"] != id), "{id}");
        if let Some(closest) = recalled.first() {
            assert_eq!(closest["share"], "1.00", "{id}: {closest}");
            measured += 1;
        }
    }
    assert!(measured > 20, "{measured} examples measured");
}

/// A row just under the limit never reads as on it.
#[test]
fn a_share_is_said_rounded_down() {
    let said = [0.7482, 0.7499, 0.75, 1.0].map(crate::relevance::said);
    assert_eq!(said, ["0.74", "0.74", "0.75", "1.00"]);
}
