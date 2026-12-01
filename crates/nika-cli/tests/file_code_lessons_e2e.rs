// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika-cli` binary (CARGO_BIN_EXE): an exit a
// lesson gives is followed through the binary an author runs, so it spawns
// processes (the same sanctioned carve-out as bin_smoke.rs / run_verb.rs).
#![allow(clippy::disallowed_types)]

//! The exits `nika explain` gives for the `nika:read` and `nika:remove_file`
//! codes, followed as written. Each test raises the code with a small
//! workflow, reads the lesson the binary prints for it, then runs the exit
//! the lesson names and expects a green run. A lesson that sends its reader
//! to an exit the grants refuse fails here, not in the reader's project.

use std::path::Path;
use std::process::Command;

/// One isolated call: no inherited environment, a home of its own, no host
/// program, no keychain.
fn nika(room: &Path, args: &[&str]) -> (bool, String) {
    let home = room.join("home");
    std::fs::create_dir_all(&home).expect("home");
    let out = Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NO_COLOR", "1")
        .current_dir(room)
        .output()
        .expect("isolated CLI");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

/// The lesson of `code`, its line breaks folded so a sentence reads whole.
fn lesson(room: &Path, code: &str) -> String {
    let (ok, text) = nika(room, &["explain", code]);
    assert!(ok, "{code} explains: {text}");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `source` checked, then run. `Err` carries what the refusing step printed.
fn checked_run(room: &Path, source: &str) -> Result<String, String> {
    std::fs::write(room.join("job.nika"), source).expect("workflow");
    let (ok, text) = nika(room, &["check", "job.nika"]);
    if !ok {
        return Err(format!("check: {text}"));
    }
    let (ok, text) = nika(room, &["run", "job.nika", "--color", "never"]);
    if ok {
        Ok(text)
    } else {
        Err(format!("run: {text}"))
    }
}

/// A folder read as a file, under the grants given.
fn folder_read(tools: &str, read: &str) -> String {
    format!(
        "nika: folder-as-file\npermits:\n  tools: [{tools}]\n  fs: {{ read: [{read}] }}\n\
         tasks:\n  notes:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"./sub\" }} }}\n"
    )
}

/// The exit of `NIKA-BUILTIN-READ-002`: the folder globbed, each file read.
fn folder_walk(tools: &str, read: &str) -> String {
    format!(
        "nika: folder-walk\npermits:\n  tools: [{tools}]\n  fs: {{ read: [{read}] }}\n\
         tasks:\n  files:\n    invoke: {{ tool: \"nika:glob\", args: {{ pattern: \"./sub/*.txt\" }} }}\n  \
         notes:\n    with:\n      files: ${{{{ tasks.files.output }}}}\n    for_each:\n      \
         items: ${{{{ with.files }}}}\n      max_parallel: 2\n    \
         invoke: {{ tool: \"nika:read\", args: {{ path: \"${{{{ item }}}}\" }} }}\n\
         outputs:\n  notes: ${{{{ tasks.notes.output }}}}\n"
    )
}

/// One file two folders down, read by its literal path.
fn deep_read(read: &str) -> String {
    format!(
        "nika: deep-read\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: [{read}] }}\n\
         tasks:\n  note:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"./sub/deep/c.txt\" }} }}\n\
         outputs:\n  note: ${{{{ tasks.note.output }}}}\n"
    )
}

#[test]
fn the_read_002_exit_reads_a_folder_under_the_grants_it_names() {
    let room = tempfile::tempdir().expect("room");
    let room = room.path();
    std::fs::create_dir(room.join("sub")).expect("folder");
    std::fs::write(room.join("sub/a.txt"), "FIRST-NOTE\n").expect("file");
    std::fs::write(room.join("sub/b.txt"), "SECOND-NOTE\n").expect("file");
    std::fs::create_dir(room.join("sub/deep")).expect("folder");
    std::fs::write(room.join("sub/deep/c.txt"), "DEEP-NOTE\n").expect("file");

    // The code, raised: the read grant names the folder and the path is it.
    let raised = checked_run(room, &folder_read("\"nika:read\"", "\"./sub\""))
        .expect_err("a folder is no file");
    assert!(
        raised.starts_with("run: ") && raised.contains("NIKA-BUILTIN-READ-002"),
        "{raised}"
    );

    // The lesson names the grants its exit needs: the tool, the smallest
    // pair that reads one level of files, and the form for a deeper tree.
    let help = lesson(room, "NIKA-BUILTIN-READ-002");
    for grant in [
        "`nika:glob` in `permits.tools`",
        "`[\"<the folder>\", \"<the folder>/*\"]`",
        "`<the folder>/**` admits the folder and all that is under it",
    ] {
        assert!(help.contains(grant), "the exit names {grant}: {help}");
    }

    // The exit under the grants that raised the code does not run: the tool
    // is not granted, and once it is, the folder's own entry admits the
    // folder and none of its files.
    let ungranted = checked_run(room, &folder_walk("\"nika:read\"", "\"./sub\""))
        .expect_err("nika:glob is not granted");
    assert!(
        ungranted.starts_with("check: ") && ungranted.contains("nika:glob"),
        "{ungranted}"
    );
    let folder_only = checked_run(
        room,
        &folder_walk("\"nika:glob\", \"nika:read\"", "\"./sub\""),
    )
    .expect_err("an entry without a wildcard admits that one path");
    assert!(
        folder_only.starts_with("run: ") && folder_only.contains("NIKA-SEC-004"),
        "{folder_only}"
    );
    // One level of files without the folder: the walk has no root to open.
    let files_only = checked_run(
        room,
        &folder_walk("\"nika:glob\", \"nika:read\"", "\"./sub/*\""),
    )
    .expect_err("`./sub/*` does not admit `./sub`");
    assert!(
        files_only.starts_with("check: ") && files_only.contains("./sub"),
        "{files_only}"
    );

    // The exit as the lesson writes it: the pair, the smallest grant that
    // reads the folder's files, and the form for a deeper tree, which reads
    // them too.
    for read in ["\"./sub\", \"./sub/*\"", "\"./sub/**\""] {
        checked_run(room, &folder_walk("\"nika:glob\", \"nika:read\"", read))
            .unwrap_or_else(|refused| panic!("[{read}] reads the folder: {refused}"));
        let (ok, notes) = nika(room, &["run", "job.nika", "--output", "json"]);
        assert!(
            ok && notes.contains("FIRST-NOTE") && notes.contains("SECOND-NOTE"),
            "[{read}]: {notes}"
        );
    }

    // What the pair leaves out is what the wider form is for: a file deeper
    // in the tree.
    let too_deep = checked_run(room, &deep_read("\"./sub\", \"./sub/*\""))
        .expect_err("`./sub/*` admits one level of files");
    assert!(
        too_deep.starts_with("check: ") && too_deep.contains("./sub/deep/c.txt"),
        "{too_deep}"
    );
    checked_run(room, &deep_read("\"./sub/**\"")).expect("`./sub/**` admits the tree");
    let (ok, note) = nika(room, &["run", "job.nika", "--output", "json"]);
    assert!(ok && note.contains("DEEP-NOTE"), "{note}");
}

/// The lesson says a refusal the open itself meets arrives as `READ-002`
/// with `NIKA-SEC-004` in its message: a link that loops is one.
#[cfg(unix)]
#[test]
fn a_refusal_at_open_time_arrives_as_read_002_and_names_the_boundary() {
    let room = tempfile::tempdir().expect("room");
    let room = room.path();
    std::fs::create_dir(room.join("sub")).expect("folder");
    std::os::unix::fs::symlink(room.join("sub/b"), room.join("sub/a")).expect("link");
    std::os::unix::fs::symlink(room.join("sub/a"), room.join("sub/b")).expect("link");
    let looped = "nika: loop\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"./sub/**\"] }\n\
                  tasks:\n  notes:\n    invoke: { tool: \"nika:read\", args: { path: \"./sub/a\" } }\n";
    let refused = checked_run(room, looped).expect_err("a loop is never read");
    assert!(
        refused.contains("NIKA-BUILTIN-READ-002") && refused.contains("NIKA-SEC-004"),
        "{refused}"
    );
    let help = lesson(room, "NIKA-BUILTIN-READ-002");
    assert!(
        help.contains("arrives as this code, with `NIKA-SEC-004` in its message"),
        "{help}"
    );
}

#[test]
fn the_read_003_exit_reads_a_binary_file_as_bytes() {
    let room = tempfile::tempdir().expect("room");
    let room = room.path();
    std::fs::write(room.join("bin.dat"), [0xff_u8, 0xfe, 0x00, 0x01]).expect("file");
    let read = |args: &str| {
        format!(
            "nika: bytes\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: [\"./bin.dat\"] }}\n\
             tasks:\n  blob:\n    invoke: {{ tool: \"nika:read\", args: {{ {args} }} }}\n"
        )
    };
    let raised = checked_run(room, &read("path: \"./bin.dat\"")).expect_err("no UTF-8 text");
    assert!(raised.contains("NIKA-BUILTIN-READ-003"), "{raised}");
    let help = lesson(room, "NIKA-BUILTIN-READ-003");
    assert!(help.contains("args: { path: …, binary: true }"), "{help}");
    checked_run(room, &read("path: \"./bin.dat\", binary: true"))
        .expect("the same file, read as bytes");
}

#[test]
fn the_remove_file_002_exit_lets_a_missing_file_pass_and_says_what_else_it_recovers() {
    let room = tempfile::tempdir().expect("room");
    let room = room.path();
    let removal = |recovery: &str| {
        format!(
            "nika: tidy\npermits:\n  tools: [\"nika:remove_file\"]\n  \
             fs: {{ write: [\"./gone.txt\"] }}\ntasks:\n  drop:\n    \
             invoke: {{ tool: \"nika:remove_file\", args: {{ path: \"./gone.txt\" }} }}\n{recovery}"
        )
    };
    let raised = checked_run(room, &removal("")).expect_err("nothing to remove");
    assert!(raised.contains("NIKA-BUILTIN-REMOVE_FILE-002"), "{raised}");

    let help = lesson(room, "NIKA-BUILTIN-REMOVE_FILE-002");
    let exit = "on_error: { on_codes: [NIKA-BUILTIN-REMOVE_FILE-002], recover: <value> }";
    assert!(help.contains(exit), "{help}");
    let recovery = format!("    {}\n", exit.replace("<value>", "\"absent\""));
    checked_run(room, &removal(&recovery)).expect("a missing file passes");

    // The lesson's warning: the filter recovers the other causes too.
    std::fs::create_dir(room.join("gone.txt")).expect("a folder at the path");
    let unfiltered = checked_run(room, &removal("")).expect_err("a folder is not removed");
    assert!(
        unfiltered.contains("NIKA-BUILTIN-REMOVE_FILE-002"),
        "{unfiltered}"
    );
    checked_run(room, &removal(&recovery)).expect("the same filter recovers a folder too");
    assert!(
        room.join("gone.txt").is_dir(),
        "and the folder is still there"
    );
    assert!(
        help.contains("That recovers every cause above, not the missing file alone"),
        "{help}"
    );
}
