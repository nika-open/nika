// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A failure line that names a direct child of the macOS per-user temp
//! folder: what is classified as the confinement's refusal, and what stays
//! the tool's own outcome. Every folder id here is synthetic.

use super::*;

/// A per-user temp folder in the shape `confstr` returns
/// (`/var/folders/<two>/<id>/T`), with an id no machine holds.
const TEMP: &str = "/var/folders/xx/synthetic0user0folder0id/T";

/// The reason of the refusal `stderr` is classified as, through the same
/// conversion `capture: structured` meets: a refusal is an error there,
/// never `exit_code` data.
fn blocked(status: i32, stderr: &str) -> String {
    let outcome = apply(classify_terminal_outcome(status, stderr));
    assert!(
        matches!(outcome, Err(nika_kernel::ShellError::Blocked { .. })),
        "expected a refusal for {stderr:?}, got {outcome:?}"
    );
    match outcome {
        Err(nika_kernel::ShellError::Blocked { reason }) => reason,
        _ => String::new(),
    }
}

/// A confined Apple tool writes its scratch file through the per-user temp
/// folder (`confstr`), not `TMPDIR`. Measured on macOS 27.3 under a
/// deny-default profile that grants the input and `./out`, with `TMPDIR`
/// set to `./out`: `sips … --out ./out/t.jpg` exits 13 with a stderr of this
/// shape, and exits 0 once the profile grants that folder. No line of it
/// names a denial, so the exit read as the tool's own (`NIKA-EXEC-001`).
#[test]
fn a_failure_on_a_direct_child_of_the_per_user_temp_folder_is_classified_as_the_confinement() {
    let file = format!("{TEMP}/00000000-0000-4000-8000-000000000000");
    let sips = format!(
        "Error: Cannot write to file {file}\nError 13: an unknown error occurred\nTry 'sips --help' for help using this tool\n"
    );
    let reason = blocked(13, &sips);
    for fact in [
        "classified as a seatbelt refusal (status 13)",
        &format!("names `{file}`"),
        &format!("per-user temp folder `{TEMP}`"),
        "`TMPDIR`",
        "check `permits.fs` and OS access",
        "the tool's own failure on that file reads the same",
    ] {
        assert!(reason.contains(fact), "`{fact}` missing: {reason}");
    }
    // The classifier never sees the grants: it claims no missing grant and
    // names no access class.
    for claim in [
        "does not grant",
        "permits.fs.write",
        "permits.fs.read",
        "/**",
    ] {
        assert!(!reason.contains(claim), "`{claim}` is not known: {reason}");
    }
    // Status 0 is the inner process, whatever stderr says.
    assert!(apply(classify_terminal_outcome(0, &sips)).is_ok());
}

/// Each failure word classifies the line by itself, whatever its case, and
/// the resolved spelling (`/private/var/folders`) names its own folder.
#[test]
fn every_failure_word_classifies_a_direct_child() {
    let file = format!("/private{TEMP}/out.tmp");
    let lines = [
        format!("conv: cannot create {file}"),
        format!("conv: can't create {file}"),
        format!("conv: could not create {file}"),
        format!("conv: couldn't create {file}"),
        format!("conv: unable to create {file}"),
        format!("conv: write denied for {file}"),
        format!("conv: writing is not permitted: {file}"),
        format!("Error creating {file}"),
        format!("conv: create failed: {file}"),
    ];
    // One row per word, each row holding that word alone.
    for (line, word) in lines.iter().zip(FAILURE_WORDS) {
        let said = line.replace(&file, "").to_ascii_lowercase();
        let held: Vec<&str> = FAILURE_WORDS
            .into_iter()
            .filter(|word| said.contains(word))
            .collect();
        assert_eq!(held, [word], "{line}");
    }
    assert_eq!(lines.len(), FAILURE_WORDS.len(), "a row per failure word");
    for line in lines {
        assert_eq!(
            user_temp_failure(&line),
            Some((file.as_str(), format!("/private{TEMP}").as_str())),
            "{line}"
        );
        let reason = blocked(1, &line);
        assert!(
            reason.contains(&format!("per-user temp folder `/private{TEMP}`")),
            "{line}: {reason}"
        );
    }
}

/// The path is cut where it ends on the line, text after it or not.
#[test]
fn the_named_path_is_the_one_stderr_holds_when_text_follows_it() {
    for (line, path) in [
        // unquoted: up to the first space
        (
            format!("Error: Cannot write to file {TEMP}/scratch.tmp (pass 2 of 3)"),
            format!("{TEMP}/scratch.tmp"),
        ),
        // `prog: path: message`
        (
            format!("conv: {TEMP}/out.bin: write failed"),
            format!("{TEMP}/out.bin"),
        ),
        // quoted: up to the closing quote, a space in the name kept
        (
            format!("error: unable to open '{TEMP}/a b (1).tmp' for writing"),
            format!("{TEMP}/a b (1).tmp"),
        ),
        (
            format!("error: could not create \"{TEMP}/a b.tmp\", giving up"),
            format!("{TEMP}/a b.tmp"),
        ),
    ] {
        assert_eq!(
            user_temp_failure(&line),
            Some((path.as_str(), TEMP)),
            "{line}"
        );
    }
}

/// Review scenario: `nika try` stages its room in the per-user temp folder
/// (`…/T/nika-rehearsal-*/nika-try-<stem>/`), and so does any `mktemp -d`
/// workspace. A tool that fails on its own file in there is the tool's
/// outcome: only a direct child of `T` has the measured shape.
#[test]
fn a_file_deeper_in_the_per_user_temp_folder_stays_the_process_outcome() {
    for (status, stderr) in [
        (
            2,
            format!(
                "python3: can't open file '/private{TEMP}/nika-rehearsal-Ab12Cd/nika-try-demo/missing.py': [Errno 2] No such file or directory\n"
            ),
        ),
        (
            1,
            format!("error: cannot open {TEMP}/tmp.Xy12AbCd/input.csv\n"),
        ),
        // a name with a space would hide the deeper path of an unquoted one
        (
            1,
            format!("error: cannot open {TEMP}/my room (2)/missing.py\n"),
        ),
        // the runner's own per-spawn scratch, and a file in it
        (
            1,
            format!("error: cannot empty {TEMP}/nika-scratch-7-0-0000beef\n"),
        ),
        (
            1,
            format!("Traceback: error in {TEMP}/nika-scratch-7-0-0000beef/run.py\n"),
        ),
    ] {
        assert!(
            apply(classify_terminal_outcome(status, &stderr)).is_ok(),
            "the tool's own outcome: {stderr}"
        );
    }
}

/// Review scenario: a cache warning that names the per-user temp folder,
/// then a real denial on another path. The proven denial is the one
/// reported, with its own words.
#[test]
fn a_proven_denial_outranks_a_per_user_temp_failure_line() {
    let stderr = format!(
        "warning: cannot write bytecode cache {TEMP}/mod.cpython-312.pyc\ncat: ./vault/key.pem: Operation not permitted\n"
    );
    let reason = blocked(1, &stderr);
    assert!(
        reason.contains("stderr reports `./vault/key.pem` was denied"),
        "{reason}"
    );
    assert!(
        !reason.contains("var/folders") && !reason.contains("permits.fs.write"),
        "the warning is not the denial: {reason}"
    );
    // A denial of the temp file itself keeps the denial's words too.
    let denied = blocked(
        1,
        &format!("touch: {TEMP}/cache.db: Operation not permitted\n"),
    );
    assert!(
        denied.contains(&format!("stderr reports `{TEMP}/cache.db` was denied")),
        "{denied}"
    );
}

/// #2144 · on macOS, `mktemp` with no template writes in the per-user temp folder whatever
/// `TMPDIR` says, and a confined spawn is denied there. The denial keeps its own words and
/// adds the folder and the template form that stays in the task's `TMPDIR`. The stderr is
/// the shape `mktemp` printed under a deny-default profile on macOS 27.
#[test]
fn a_denial_in_the_per_user_temp_folder_names_it_and_the_mktemp_template() {
    let teaching = |reason: &str| reason.contains("is the macOS per-user temp folder");
    let file = format!("{TEMP}/tmp.AbCdEf01");
    let mktemp = format!("mktemp: mkstemp failed on {file}: Operation not permitted\n");
    let reason = blocked(1, &mktemp);
    for fact in [
        &format!(
            "seatbelt refused the confined process (status 1): stderr reports `mkstemp failed on {file}` was denied · "
        ),
        &format!("`{TEMP}` is the macOS per-user temp folder"),
        "whatever `TMPDIR` says",
        "only through `permits.fs`",
        "mktemp \"${TMPDIR:-/tmp}/name.XXXXXX\"",
    ] {
        assert!(reason.contains(fact), "`{fact}` missing: {reason}");
    }
    // A denial elsewhere, deeper in the folder (a directory someone made there) or in the
    // runner's own scratch folder adds nothing.
    for stderr in [
        "cat: ./vault/key.pem: Operation not permitted\n".to_owned(),
        format!("cp: {TEMP}/room/x: Operation not permitted\n"),
        format!("touch: {TEMP}/nika-scratch-0a1b: Operation not permitted\n"),
        format!("sandbox-exec: deny(1) file-write-create {TEMP}/../x\n"),
        format!("sandbox-exec: deny(1) file-write-create {TEMP}/..\n"),
    ] {
        let reason = blocked(1, &stderr);
        assert!(!teaching(&reason), "{reason}");
    }
    // A write denial `sandbox-exec` names on the temp file carries the same lines.
    let written = blocked(
        1,
        &format!("sandbox-exec: deny(1) file-write-create {TEMP}/tmp.AbCdEf01\n"),
    );
    assert!(
        written.contains(&format!("a write denial of `{TEMP}/tmp.AbCdEf01`")) && teaching(&written),
        "{written}"
    );
    // A proven denial of the temp file by its own name carries the same lines.
    let denied = blocked(
        1,
        &format!("touch: {TEMP}/cache.db: Operation not permitted\n"),
    );
    assert!(
        denied.contains(&format!("stderr reports `{TEMP}/cache.db` was denied · "))
            && teaching(&denied),
        "{denied}"
    );
}

#[test]
fn a_line_outside_the_measured_shape_stays_the_process_outcome() {
    let folders = "/var/folders";
    for stderr in [
        // a mention that is no failure
        format!("wrote cache to {TEMP}/cache.bin\n"),
        // the failure word is only in the path itself
        format!("wrote 3 lines to {TEMP}/errors.log\n"),
        format!("see {TEMP}/failed-items.txt\n"),
        // the folder itself, no file in it
        format!("error: bad temp root {TEMP}\n"),
        format!("error: bad temp root {TEMP}/\n"),
        // an empty component
        format!("error: cannot open {folders}//synthetic0user0folder0id/T/x\n"),
        format!("error: cannot open {folders}/xx//T/x\n"),
        format!("error: cannot open {folders}/xx/synthetic0user0folder0id//x\n"),
        // a `.` or `..` component: the path names another folder than it spells
        format!("error: cannot open {folders}/../synthetic0user0folder0id/T/x\n"),
        format!("error: cannot open {folders}/./synthetic0user0folder0id/T/x\n"),
        format!("error: cannot open {folders}/xx/../T/x\n"),
        format!("error: cannot open {folders}/xx/./T/x\n"),
        format!("error: cannot open '{TEMP}/..'\n"),
        format!("error: cannot open '{TEMP}/.'\n"),
        format!("error: cannot open {TEMP}/..\n"),
        // `C` is the per-user cache folder, `0` another sibling: not measured
        format!("error: cannot open {folders}/xx/synthetic0user0folder0id/C/cache.db\n"),
        format!("error: cannot open {folders}/xx/synthetic0user0folder0id/0/state.db\n"),
        // the root is the middle of another path
        format!("error: cannot open .{TEMP}/x\n"),
        format!("error: cannot open /data{TEMP}/x\n"),
        // a `/` after an unquoted path: a name with a space could hide a
        // deeper path there, so the line is not read
        format!("conv: {TEMP}/out.bin: Input/output error\n"),
        // an opening quote that never closes
        format!("error: cannot open '{TEMP}/x\n"),
        // a failure elsewhere
        "error: cannot open ./input.csv\n".to_owned(),
    ] {
        assert_eq!(user_temp_failure(&stderr), None, "{stderr}");
        assert!(
            apply(classify_terminal_outcome(3, &stderr)).is_ok(),
            "the tool's own outcome: {stderr}"
        );
    }
}

/// Review scenario: `python3 m.py` on a script that is not there exits 2 with
/// `can't open file '…/T/m.py': [Errno 2] No such file or directory`. The
/// line names its own cause, and it is no denial: the exit is the tool's,
/// and a task that reads its exit code under `capture: structured` gets it.
#[test]
fn a_line_that_states_another_cause_stays_the_process_outcome() {
    let python =
        format!("python3: can't open file '{TEMP}/m.py': [Errno 2] No such file or directory\n");
    assert_eq!(user_temp_failure(&python), None, "{python}");
    assert!(
        apply(classify_terminal_outcome(2, &python)).is_ok(),
        "the tool's own outcome: {python}"
    );
    // Each standard text, said after the path, before it, and in capitals.
    for cause in OTHER_CAUSES {
        for line in [
            format!("Error: Cannot write to file {TEMP}/scratch.tmp: {cause}"),
            format!("conv: {cause}: cannot create '{TEMP}/scratch.tmp'"),
            format!(
                "Error: Cannot write to file {TEMP}/scratch.tmp ({})",
                cause.to_ascii_uppercase()
            ),
        ] {
            assert_eq!(user_temp_failure(&line), None, "{line}");
            assert!(
                apply(classify_terminal_outcome(1, &line)).is_ok(),
                "the tool's own outcome: {line}"
            );
        }
    }
    assert_eq!(
        OTHER_CAUSES,
        [
            "no such file or directory",
            "no space left on device",
            "is a directory",
            "not a directory",
            "file exists",
            "file name too long",
            "too many open files",
        ],
        "the list is closed: a text added here is a decision"
    );
    // `Read-only file system` is not one of them: the shared denial signal
    // reads it as a denial before this class is consulted, in its own words.
    let read_only = blocked(
        1,
        &format!("Error: Cannot write to file {TEMP}/scratch.tmp: Read-only file system\n"),
    );
    assert!(
        read_only.starts_with("seatbelt refused the confined process (status 1)")
            && !read_only.contains("per-user temp folder"),
        "{read_only}"
    );
    // The text is read where the line speaks, never in the file's own name:
    // the measured line, which states no cause, is classified on such a name.
    let named = format!("Error: Cannot write to file '{TEMP}/file exists.tmp'");
    assert_eq!(
        user_temp_failure(&named),
        Some((format!("{TEMP}/file exists.tmp").as_str(), TEMP)),
        "{named}"
    );
    // A line states its own cause only: another line of the same stderr is
    // read by itself.
    let two = format!(
        "ls: ./gone: No such file or directory\nError: Cannot write to file {TEMP}/scratch.tmp\n"
    );
    let reason = blocked(13, &two);
    assert!(
        reason.contains(&format!("names `{TEMP}/scratch.tmp`")),
        "{reason}"
    );
}
