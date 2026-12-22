// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! How one `permits.fs` entry reads at check: what a starred segment
//! matches, and what a refusal says about the entry it names.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

fn escapes_of(yaml: &str) -> Vec<CapabilityEscape> {
    scan_escapes(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture"))
}

/// One builtin call on `path` under one `permits.fs` side (`read` or
/// `write`), every entry and the path written as YAML strings.
fn workflow(tool: &str, side: &str, entries: &[&str], path: &str) -> String {
    let (entries, path) = (serde_json::json!(entries), serde_json::json!(path));
    let args = match tool {
        "nika:write" => format!("path: {path}, content: x"),
        "nika:glob" => format!("pattern: {path}"),
        "nika:grep" => format!("path: {path}, pattern: x"),
        _ => format!("path: {path}"),
    };
    format!(
        "nika: w\npermits:\n  tools: [\"{tool}\"]\n  fs: {{ {side}: {entries} }}\ntasks:\n  t:\n    invoke: {{ tool: \"{tool}\", args: {{ {args} }} }}\n"
    )
}

fn call(tool: &str, side: &str, entries: &[&str], path: &str) -> Vec<CapabilityEscape> {
    escapes_of(&workflow(tool, side, entries, path))
}

/// The one refusal of a call, by its text.
fn refusal(tool: &str, side: &str, entries: &[&str], path: &str) -> String {
    let found = call(tool, side, entries, path);
    assert_eq!(found.len(), 1, "one refusal for {path} under {entries:?}");
    assert!(found[0].fix.is_none(), "teaching, never a pasted widening");
    found[0].detail.clone()
}

/// The `fs` entries `nika check --infer-permits` derives for the same call.
fn inferred(tool: &str, side: &str, path: &str) -> Vec<String> {
    let yaml = workflow(tool, side, &[], path);
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture");
    let fs = crate::permits_infer::infer(&wf).permits.fs;
    fs.map_or_else(
        Vec::new,
        |fs| if side == "write" { fs.write } else { fs.read },
    )
}

/// How the refusal says an entry without a wildcard reads for `tool`.
fn names_one_path(tool: &str, side: &str, entry: &str) -> String {
    format!(
        "for `{tool}` the declared fs.{side} entry `{entry}` names one path, `{entry}` itself, \
         not the paths under it"
    )
}

/// The whole text of a refusal whose path stays inside the workspace, around
/// the part that says what to keep (`label` is how the refusal names what
/// opens the path).
fn inside(label: &str, path: &str, cat: &str, keep: &str) -> String {
    format!(
        "{label} path `{path}` is outside permits.{cat} — {keep}; widening permits.{cat} to \
         admit it is a deliberate operator choice, never the default repair (`nika check \
         --infer-permits` re-derives the boundary out loud)"
    )
}

/// The one fs refusal of a workflow, with no fix to paste.
fn sole_refusal(yaml: &str) -> String {
    let found = escapes_of(yaml);
    assert_eq!(found.len(), 1, "one refusal: {found:?}");
    assert_eq!(found[0].category, "fs");
    assert!(found[0].fix.is_none(), "teaching, never a pasted widening");
    found[0].detail.clone()
}

/// The `fs` block `nika check --infer-permits` derives for a workflow.
fn inferred_fs(yaml: &str) -> nika_cap::FsPermits {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture");
    crate::permits_infer::infer(&wf)
        .permits
        .fs
        .unwrap_or_else(|| nika_cap::FsPermits::new(vec![], vec![]))
}

/// A starred segment of an entry (`*.*`, `*`) is never the parent segment
/// `..`. An entry that declares one level up names the folders beside the
/// workspace, and the run resolves `../../x` two levels up and refuses it
/// (`NIKA-SEC-004`): the check refuses it too, where the starred segment
/// used to match the second `..`.
#[test]
fn a_starred_segment_of_an_entry_is_never_the_parent_segment() {
    for entry in ["../*.*/**", "../*/**"] {
        let climb = call("nika:read", "read", &[entry], "../../x");
        assert_eq!(climb.len(), 1, "`{entry}` refuses ../../x: {climb:?}");
        assert_eq!(climb[0].category, "fs");
        assert!(climb[0].fix.is_none(), "no grant to paste toward a climb");
    }
    assert!(
        call("nika:read", "read", &["../*.*/**"], "../v1.2/x").is_empty(),
        "the dotted folder the entry names is admitted"
    );
}

/// An entry without a wildcard names one path for a builtin file tool. With
/// `fs.read: ["."]` a read under the folder printed « keep the path inside
/// the declared fs.read (.) », which reads as a contradiction: the refusal
/// says how the entry is read and names two entries, the one for this path
/// (the entry `--infer-permits` writes for the call) and the one for the
/// whole folder. Both are teaching, never a fix, and each one declared in
/// place of the entry makes the same call clean.
#[test]
fn an_exact_entry_above_the_path_says_how_a_builtin_reads_it() {
    // (tool, side, entries, the path argument, the entry named, the entry
    // for this path, the entry for the folder)
    for (tool, side, entries, path, entry, narrow, subtree) in [
        (
            "nika:read",
            "read",
            &["."][..],
            "./x/a.jpg",
            ".",
            "./x/a.jpg",
            "./**",
        ),
        (
            "nika:read",
            "read",
            &["./"],
            "x/a.jpg",
            "./",
            "x/a.jpg",
            "./**",
        ),
        (
            "nika:read",
            "read",
            &["data"],
            "./data/in.csv",
            "data",
            "./data/in.csv",
            "data/**",
        ),
        (
            "nika:read",
            "read",
            &["./out/**", "./data"],
            "./data/sub/in.csv",
            "./data",
            "./data/sub/in.csv",
            "./data/**",
        ),
        // a folder whose name only begins with two dots is no climb
        (
            "nika:read",
            "read",
            &["./data"],
            "./data/..x/a.md",
            "./data",
            "./data/..x/a.md",
            "./data/**",
        ),
        (
            "nika:write",
            "write",
            &["./out"],
            "./out/a.md",
            "./out",
            "./out/a.md",
            "./out/**",
        ),
        // a glob opens its walk root and reaches below it
        (
            "nika:glob",
            "read",
            &["."],
            "./x/*/*.jpg",
            ".",
            "./x/**",
            "./**",
        ),
        (
            "nika:grep",
            "read",
            &["./data"],
            "./data/logs",
            "./data",
            "./data/logs/**",
            "./data/**",
        ),
    ] {
        let detail = refusal(tool, side, entries, path);
        let reach = if narrow.ends_with("/**") {
            "admits this path and what is under it"
        } else {
            "admits this path"
        };
        let want = format!(
            "{} (`{narrow}` {reach}, `{subtree}` everything under `{entry}`)",
            names_one_path(tool, side, entry)
        );
        assert!(detail.contains(&want), "{path} under {entries:?}: {detail}");
        assert!(
            !detail.contains("keep the path inside"),
            "no contradiction for {path} under {entries:?}"
        );
        // the verdict agrees with each entry the refusal names
        for named in [narrow, subtree] {
            assert!(
                call(tool, side, &[named], path).is_empty(),
                "`{named}` admits {path} for {tool}"
            );
        }
        assert_eq!(
            inferred(tool, side, path),
            [narrow],
            "--infer-permits writes the entry the refusal names for {path}"
        );
    }
}

/// With several entries above the path, the refusal names the deepest one:
/// its folder entry is the narrowest that holds the path, whatever the list
/// order.
#[test]
fn the_deepest_exact_entry_is_the_one_named() {
    for (entries, path, entry) in [
        (&[".", "./data"][..], "./data/in.csv", "./data"),
        (&["./data", "."], "./data/in.csv", "./data"),
        (
            &["./data", ".", "./data/sub"],
            "./data/sub/in.csv",
            "./data/sub",
        ),
        (
            &["./data/sub", "./data", "."],
            "./data/sub/in.csv",
            "./data/sub",
        ),
    ] {
        let detail = refusal("nika:read", "read", entries, path);
        assert!(
            detail.contains(&format!("`{entry}/**` everything under `{entry}`")),
            "{path} under {entries:?}: {detail}"
        );
        assert!(
            !detail.contains("`./**`"),
            "the whole workspace is not what is offered: {detail}"
        );
    }
}

/// An empty entry names no folder: it never earns the sentence, and no
/// entry for the host root is printed.
#[test]
fn an_empty_entry_teaches_nothing() {
    let detail = refusal("nika:read", "read", &[""], "./x");
    assert!(!detail.contains("`/**`"), "no host root entry: {detail}");
    assert!(!detail.contains("names one path"), "{detail}");
    assert!(
        detail.contains("keep the path inside the declared fs.read"),
        "{detail}"
    );
}

/// A path that climbs past an entry is not under it: `../../x` is not a
/// path of the folder `..`.
#[test]
fn a_climb_past_the_entry_is_not_under_it() {
    for (entries, path) in [(&[".."][..], "../../x"), (&["../.."], "../../../x")] {
        let detail = refusal("nika:read", "read", entries, path);
        assert!(!detail.contains("/**`"), "no entry is offered: {detail}");
        assert!(!detail.contains("names one path"), "{detail}");
        assert!(
            detail.contains("keep the path inside the declared fs.read"),
            "{detail}"
        );
    }
}

/// An entry that is no folder above the path keeps the containment voice.
#[test]
fn an_entry_that_is_not_above_the_path_keeps_the_containment_voice() {
    for (entries, path) in [
        (&["./data"][..], "./database/in.csv"),
        (&["./data/*.csv"], "./data/sub/in.csv"),
        (&["./other"], "./data/in.csv"),
    ] {
        let detail = refusal("nika:read", "read", entries, path);
        assert!(
            detail.contains("keep the path inside the declared fs.read"),
            "containment first for {path} under {entries:?}: {detail}"
        );
        assert!(!detail.contains("names one path"), "{detail}");
    }
}

/// Outside the workspace the refusal still says how the entry reads, and
/// prints no entry to paste: a grant toward the host is never the printed
/// repair, and `--infer-permits` derives none for such a path either.
#[test]
fn a_path_outside_the_workspace_gets_the_reading_without_an_entry() {
    for (entry, path) in [
        ("~", "~/notes/a.md"),
        ("/etc", "/etc/hosts"),
        ("../shared", "../shared/x.md"),
    ] {
        let detail = refusal("nika:read", "read", &[entry], path);
        assert!(
            detail.contains(&names_one_path("nika:read", "read", entry)),
            "{path}: {detail}"
        );
        assert!(!detail.contains("/**`"), "no entry to paste: {detail}");
        assert!(!detail.contains("admits this path"), "{detail}");
        assert!(
            detail.contains("does not match permits.fs.read lexically"),
            "{detail}"
        );
        assert!(
            inferred("nika:read", "read", path).is_empty(),
            "--infer-permits derives no entry for {path}"
        );
    }
}

/// The sentence is about a path the engine opens. An `exec:` child is judged
/// by the OS jail, which binds the literal prefix of an entry
/// ([`Permits::jail_admits_read`]): there an entry without a wildcard opens
/// the folder it names, whatever its name holds (`[`, `]` and `?` are literal
/// characters of an entry). A script under such an entry is admitted for the
/// child, where a builtin on the same entry and path is told the one-path
/// reading. A script beside the folder is refused, and is neither told that
/// reading nor offered a builtin's entry.
#[test]
fn an_exec_child_reads_an_exact_entry_as_the_folder_it_names() {
    let entry = "[2024]/reports";
    let child = |script: &str| -> Vec<CapabilityEscape> {
        let yaml = format!(
            "nika: w\npermits:\n  exec: [bash]\n  fs: {{ read: {} }}\ntasks:\n  t:\n    exec:\n      command: {}\n",
            serde_json::json!([entry]),
            serde_json::json!(["bash", script]),
        );
        escapes_of(&yaml)
            .into_iter()
            .filter(|e| e.category == "fs")
            .collect()
    };
    let under = "[2024]/reports/run.sh";
    let found = child(under);
    assert!(
        found.is_empty(),
        "the jail binds the folder the entry names: {found:?}"
    );
    let found = child("[2024]/other/run.sh");
    assert_eq!(found.len(), 1, "a script beside the folder: {found:?}");
    assert_eq!(
        found[0].detail,
        inside(
            "`bash`",
            "[2024]/other/run.sh",
            "fs.read",
            "keep the path inside the declared fs.read ([2024]/reports)"
        )
    );
    assert!(found[0].fix.is_none(), "no entry is offered");
    // the same entry and path through a builtin get the reading
    let builtin = refusal("nika:read", "read", &[entry], under);
    assert!(
        builtin.contains(&names_one_path("nika:read", "read", entry)),
        "{builtin}"
    );
}

/// A grant whose segment holds several stars and an entry without a
/// wildcard, in one list: the refusal and the verdict read both the same
/// way. Where the starred grant admits the path nothing is refused, so
/// nothing is said of the `.` beside it. Where it names other folders the
/// reading is of `.`, never of a starred entry, and every entry the refusal
/// names is one the verdict admits, as the starred grant is.
#[test]
fn a_many_starred_grant_and_the_exact_entry_reading_agree() {
    let path = "./1 - Part One (001-032)/c1/01.webp";
    assert!(
        call("nika:read", "read", &[".", "./*Part*/**"], path).is_empty(),
        "every star of `*Part*` is read, so the path is admitted"
    );
    let entries = [".", "./*Draft*/**", "./*Part*"];
    let detail = refusal("nika:read", "read", &entries, path);
    let want = format!(
        "{} (`{path}` admits this path, `./**` everything under `.`)",
        names_one_path("nika:read", "read", ".")
    );
    assert!(detail.contains(&want), "{detail}");
    for named in [path, "./**", "./*Part*/**", "./*Part*/*/*.webp"] {
        assert!(
            call("nika:read", "read", &[named], path).is_empty(),
            "`{named}` admits the path"
        );
    }
    // A starred entry that stops at the folder matches the folder alone. It
    // is no entry without a wildcard, so it keeps the containment voice.
    let starred = refusal("nika:read", "read", &["./*Part*"], path);
    assert!(
        starred.contains("keep the path inside the declared fs.read (./*Part*)"),
        "{starred}"
    );
    assert!(!starred.contains("names one path"), "{starred}");
    assert!(
        call(
            "nika:read",
            "read",
            &["./*Part*"],
            "./1 - Part One (001-032)"
        )
        .is_empty(),
        "the folder itself is what `./*Part*` names"
    );
}

/// An entry that itself leaves the workspace is never the base of an entry
/// to paste. `~` reads here as a folder of that name inside the workspace,
/// so `./~/x` sits under it and does not escape, while `~/**` is the
/// operator's home at run: the refusal keeps the sentence and names no
/// entry.
#[test]
fn an_entry_that_leaves_the_workspace_offers_no_entry() {
    for (entry, path) in [
        ("~", "./~/x"),
        ("~/notes", "./~/notes/a.md"),
        ("$HOME", "./$HOME/x"),
    ] {
        assert_eq!(
            refusal("nika:read", "read", &[entry], path),
            inside(
                "`nika:read`",
                path,
                "fs.read",
                &names_one_path("nika:read", "read", entry)
            ),
            "{path} under `{entry}`"
        );
    }
}

/// An `images.save` path stands for every file the seat may write, the path
/// and its numbered siblings, and `--infer-permits` writes them all. The
/// path of one image is not an entry that admits the save, so the refusal
/// names the folder entry alone.
#[test]
fn an_image_save_under_an_exact_entry_is_named_the_folder_alone() {
    let save = |write: &[&str]| {
        format!(
            "nika: w\npermits:\n  fs: {{ write: {} }}\ntasks:\n  draw:\n    agent:\n      prompt: draw\n      images: {{ save: ./out/banner.png }}\n",
            serde_json::json!(write)
        )
    };
    assert_eq!(
        sole_refusal(&save(&["./out"])),
        inside(
            "`images.save`",
            "./out/banner.png",
            "fs.write",
            "for `images.save` the declared fs.write entry `./out` names one path, `./out` \
             itself, not the paths under it (`./out/**` admits everything under `./out`)"
        )
    );
    assert!(
        escapes_of(&save(&["./out/**"])).is_empty(),
        "the entry named admits the whole save"
    );
    // the path of the first image alone leaves the second one refused
    let second = sole_refusal(&save(&["./out/banner.png"]));
    assert!(
        second.contains("`images.save · image 2` path `./out/banner-2.png`"),
        "{second}"
    );
    let mut written = inferred_fs(&save(&[])).write;
    written.sort();
    let mut every_image = nika_types::access::harness_image_paths("./out/banner.png");
    every_image.sort();
    assert_eq!(written, every_image, "--infer-permits writes every image");
    assert!(every_image.len() > 1, "a save is more than one path");
}

/// A `vision:` file and a secondary read (here a `nika:fetch` multipart
/// part) are judged like a builtin read, so they are told the same reading:
/// the entry for the path, which is the one `--infer-permits` writes for it,
/// beside the entry for the folder.
#[test]
fn a_vision_file_and_a_secondary_read_are_told_the_same_reading() {
    let vision = |read: &[&str]| {
        format!(
            "nika: w\npermits:\n  fs: {{ read: {} }}\ntasks:\n  describe:\n    infer:\n      prompt: \"Describe the flow\"\n      vision:\n        - {{ source: file, path: \"./diagrams/flow.png\" }}\n",
            serde_json::json!(read)
        )
    };
    assert_eq!(
        sole_refusal(&vision(&["./diagrams"])),
        inside(
            "`vision`",
            "./diagrams/flow.png",
            "fs.read",
            "for `vision` the declared fs.read entry `./diagrams` names one path, \
             `./diagrams` itself, not the paths under it (`./diagrams/flow.png` admits this \
             path, `./diagrams/**` everything under `./diagrams`)"
        )
    );
    for named in ["./diagrams/flow.png", "./diagrams/**"] {
        assert!(
            escapes_of(&vision(&[named])).is_empty(),
            "`{named}` admits the vision file"
        );
    }
    assert_eq!(inferred_fs(&vision(&[])).read, ["./diagrams/flow.png"]);

    let part = |read: &[&str]| {
        format!(
            "nika: w\npermits:\n  tools: [\"nika:fetch\"]\n  net: {{ http: [\"api.example.com\"] }}\n  fs: {{ read: {} }}\ntasks:\n  a:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"https://api.example.com/up\", method: POST, multipart: [{{ name: note, value: hi }}, {{ name: file, path: \"./in/a.csv\" }}] }} }}\n",
            serde_json::json!(read)
        )
    };
    assert_eq!(
        sole_refusal(&part(&["./in"])),
        inside(
            "`nika:fetch` `multipart[1].path`",
            "./in/a.csv",
            "fs.read",
            "for `nika:fetch` the declared fs.read entry `./in` names one path, `./in` \
             itself, not the paths under it (`./in/a.csv` admits this path, `./in/**` \
             everything under `./in`)"
        )
    );
    for named in ["./in/a.csv", "./in/**"] {
        assert!(
            escapes_of(&part(&[named])).is_empty(),
            "`{named}` admits the file part"
        );
    }
    assert_eq!(inferred_fs(&part(&[])).read, ["./in/a.csv"]);
}

/// A read and a write of `path` under the `permits.fs` written, the document's constants above.
fn reads_and_writes(consts: &str, fs: &str, path: &str) -> Vec<(String, Option<String>)> {
    let yaml = format!(
        "nika: w\n{consts}permits:\n  tools: [\"nika:read\", \"nika:write\"]\n{fs}tasks:\n  \
         recall:\n    invoke: {{ tool: \"nika:read\", args: {{ path: {path} }} }}\n  keep:\n    \
         invoke: {{ tool: \"nika:write\", args: {{ path: {path}, content: x }} }}\n"
    );
    (escapes_of(&yaml).into_iter())
        .map(|escape| (escape.detail, escape.fix))
        .collect()
}

/// A path that is empty names no file, so the refusal says where the empty path comes from
/// instead of quoting nothing between two backticks, and its repair is the path to write: the
/// boundary stated on the side changes neither.
#[test]
fn an_empty_path_is_refused_by_where_it_comes_from() {
    let consts = "const:\n  memory_path: \"\"\n";
    for fs in [
        "",
        "  fs: { write: [\"./out/report.md\"] }\n",
        "  fs: { read: [\"./in/a.md\"], write: [\"./out/report.md\"] }\n",
    ] {
        let found = reads_and_writes(consts, fs, "\"${{ const.memory_path }}\"");
        let said = |tool: &str, cat: &str| {
            (
                format!(
                    "`{tool}` names no file: its `path` reads `const.memory_path`, which is empty"
                ),
                Some(format!(
                    "write the path in `const.memory_path` and list the same path in \
                     permits.{cat}; while that path is still a question to a person, leave \
                     both empty (`\"\"`)"
                )),
            )
        };
        assert_eq!(
            found,
            [said("nika:read", "fs.read"), said("nika:write", "fs.write")],
            "{fs}"
        );
    }
    let found = reads_and_writes("", "", "\"\"");
    let said = |tool: &str, cat: &str| {
        (
            format!("`{tool}` names no file: its `path` is empty"),
            Some(format!(
                "write the path there and list the same path in permits.{cat}"
            )),
        )
    };
    assert_eq!(
        found,
        [said("nika:read", "fs.read"), said("nika:write", "fs.write")]
    );
}

/// One empty element of a collection known before the run is named as such, and the elements
/// that name a file are judged as before.
#[test]
fn an_empty_element_of_a_known_collection_is_named() {
    let found = escapes_of(
        "nika: w\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"./in/a.md\"] }\ntasks:\n  \
         each:\n    for_each: { items: [\"./in/a.md\", \"\"] }\n    invoke: { tool: \"nika:read\", \
         args: { path: \"${{ item }}\" } }\n",
    );
    let said: Vec<&str> = found.iter().map(|e| e.detail.as_str()).collect();
    assert_eq!(
        said,
        [
            "`nika:read` names no file: its `path` is `${{ item }}`, and one element of the \
          collection is empty"
        ]
    );
}

/// The empty path a person is still asked for stays admitted beside its empty entry: the one
/// boundary a compile writes before the answer.
#[test]
fn an_empty_path_beside_its_empty_entry_is_admitted() {
    let consts = "const:\n  memory_path: \"\"\n";
    let fs = "  fs: { read: [\"\"], write: [\"./out/report.md\", \"\"] }\n";
    let found = reads_and_writes(consts, fs, "\"${{ const.memory_path }}\"");
    assert_eq!(found, []);
}
