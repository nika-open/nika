// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the refusal of a confined command says: one fixed sentence, chosen by the first launcher
//! line on stderr. The outcomes are the launcher's, measured in an Ubuntu 24.04 container with
//! bubblewrap 0.9.0 and the same kind of jail (the system paths read-only, one writable folder).

use super::*;

/// The reason `stderr` at `status` is refused with, through the conversion `capture: structured`
/// meets, or `None` when the status stays the program's own.
fn refusal(status: i32, stderr: &str) -> Option<String> {
    match apply(classify_terminal_outcome(status, stderr)) {
        Ok(()) => None,
        Err(nika_kernel::ShellError::Blocked { reason }) => Some(reason),
        Err(other) => Some(format!("not a refusal of the confinement: {other:?}")),
    }
}

/// The refusal with no launcher line.
fn bare(status: i32) -> String {
    format!("landlock/bwrap refused the confined process (status {status})")
}

/// The refusal for `bwrap: execvp …: No such file or directory`.
fn not_found(status: i32) -> String {
    format!(
        "landlock/bwrap refused the confined process (status {status}): stderr carries the \
         launcher's report that it could not find the command's program in the jail, which \
         holds the system folders (/usr, /bin, /sbin, /lib, /lib64) and the paths the workflow \
         grants. If the program is installed elsewhere, install it under one of them or grant \
         its folder for reading in `permits.fs.read`."
    )
}

/// The refusal for `bwrap: execvp …: Permission denied`.
fn not_executable(status: i32) -> String {
    format!(
        "landlock/bwrap refused the confined process (status {status}): stderr carries the \
         launcher's report that the command's program is not executable in the jail; make it \
         executable, or check that its folder is granted for reading."
    )
}

/// The refusal for any other launcher line.
fn other_line(status: i32) -> String {
    format!(
        "landlock/bwrap refused the confined process (status {status}): stderr carries a line \
         from the launcher; the task's stderr holds it."
    )
}

/// One row per measured case: the status, the standard error verbatim, and the whole reason
/// (`None`: the status stays the program's own, as it was).
#[test]
fn each_measured_outcome_keeps_its_kind_and_says_why() {
    let rows: [(&str, i32, &str, Option<String>); 8] = [
        (
            "absolute path outside the jail",
            1,
            "bwrap: execvp /root/bin/mytool: No such file or directory\n",
            Some(not_found(1)),
        ),
        (
            "bare name, PATH names the outside folder",
            1,
            "bwrap: execvp mytool: No such file or directory\n",
            Some(not_found(1)),
        ),
        (
            "bare name that exists nowhere",
            1,
            "bwrap: execvp nosuchtool: No such file or directory\n",
            Some(not_found(1)),
        ),
        ("the same program under /usr/local/bin", 0, "", None),
        ("the outside folder bound read-only", 0, "", None),
        (
            "present inside but not executable",
            1,
            "bwrap: execvp /usr/local/bin/noexec: Permission denied\n",
            Some(not_executable(1)),
        ),
        (
            "shell form, program outside",
            127,
            "/bin/sh: 1: /root/bin/mytool2: not found\n",
            None,
        ),
        (
            "shell form, write in a read-only folder",
            2,
            "/bin/sh: 1: cannot create /usr/x.txt: Read-only file system\n",
            Some(bare(2)),
        ),
    ];
    for (case, status, stderr, expected) in rows {
        assert_eq!(refusal(status, stderr), expected, "{case}");
    }
}

/// Each shape of launcher line gives its sentence, whatever the line holds between `execvp`
/// and the end, with blanks before or after it; a launcher line of another shape, bwrap's own
/// `Can't find source path` included, gives the third sentence.
#[test]
fn each_launcher_line_shape_gives_its_sentence() {
    for (stderr, expected) in [
        (
            "bwrap: execvp tool: No such file or directory\n",
            not_found(7),
        ),
        ("bwrap: execvp : No such file or directory\n", not_found(7)),
        (
            "  bwrap: execvp tool: No such file or directory\n",
            not_found(7),
        ),
        (
            "bwrap: execvp x: No such file or directory \n",
            not_found(7),
        ),
        (
            "bwrap: execvp x: No such file or directory \t\r\n",
            not_found(7),
        ),
        ("bwrap: execvp tool: Permission denied\n", not_executable(7)),
        (
            "bwrap: execvp tool: Permission denied  \n",
            not_executable(7),
        ),
        ("bwrap: something else\n", other_line(7)),
        (
            "bwrap: Can't find source path /x: No such file or directory\n",
            other_line(7),
        ),
        (
            "bwrap: Can't find source path /x: Permission denied\n",
            other_line(7),
        ),
        (
            "bwrap: execvp tool: No such file or directory, twice\n",
            other_line(7),
        ),
    ] {
        assert_eq!(refusal(7, stderr), Some(expected), "{stderr:?}");
    }
    assert_eq!(refusal(126, "no launcher line\n"), Some(bare(126)));
}

/// No character of the launcher line is in the reason, whatever it holds: here U+1FEF, U+FF40,
/// U+2028, U+0085 and U+3164.
#[test]
fn no_character_of_the_launcher_line_is_in_the_reason() {
    let unusual = ['\u{1FEF}', '\u{FF40}', '\u{2028}', '\u{0085}', '\u{3164}'];
    let tail: String = unusual.iter().collect();
    for (stderr, expected) in [
        (format!("bwrap: tool{tail}name\n"), other_line(1)),
        (
            format!("bwrap: execvp tool{tail}: No such file or directory\n"),
            not_found(1),
        ),
        (
            format!("bwrap: execvp tool{tail}: Permission denied\n"),
            not_executable(1),
        ),
    ] {
        let reason = refusal(1, &stderr);
        assert_eq!(reason, Some(expected), "{stderr:?}");
        let reason = reason.unwrap_or_default();
        for c in unusual {
            assert!(!reason.contains(c), "U+{:04X} in {reason:?}", u32::from(c));
        }
        assert!(!reason.contains("tool"), "{reason:?}");
    }
}

/// The first launcher line chooses the sentence.
#[test]
fn the_first_launcher_line_chooses_the_sentence() {
    for (stderr, expected) in [
        (
            "bwrap: execvp tool: Permission denied\n\
             bwrap: execvp tool: No such file or directory\n",
            not_executable(1),
        ),
        (
            "bwrap: execvp tool: No such file or directory\n\
             bwrap: execvp tool: Permission denied\n",
            not_found(1),
        ),
        (
            "bwrap: something else\n\
             bwrap: execvp tool: No such file or directory\n",
            other_line(1),
        ),
        (
            "tool: a line of its own\n\
             bwrap: execvp tool: No such file or directory\n",
            not_found(1),
        ),
    ] {
        assert_eq!(refusal(1, stderr), Some(expected), "{stderr:?}");
    }
}
