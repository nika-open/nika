// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A wrapper's own words never hide the run behind them, and never make a
//! run of a line that holds none. Each wrapper reads its own options,
//! `env` and `sudo` take a word with an `=` as a variable, a wrapper that
//! starts the command elsewhere leaves the directory unknown, `env -S`
//! splits its string as env does, and an option the guard does not know
//! makes the reading unsure without refusing the line for it.
//!
//! `here` holds a clean `wf.nika` and a refused `bad.nika`; `here/sub`
//! holds a refused `wf.nika`. A line names its file from `here` wherever
//! the reading matters: one that loses the directory, or takes a value
//! for the command, no longer finds the refused file. `@bad` and `@good`
//! stand for the two files of `here` by their full paths.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// A clean workflow of `size` bytes and a little more: the good one, and
/// comment lines.
fn clean_workflow(size: usize) -> String {
    let line = format!("#{}\n", "x".repeat(1022));
    let mut body = GOOD.to_owned();
    while body.len() < size {
        body.push_str(&line);
    }
    body
}

fn room() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    std::fs::create_dir(dir.path().join("sub")).expect("subdir");
    for (name, body) in [("wf.nika", GOOD), ("bad.nika", BAD), ("sub/wf.nika", BAD)] {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    }
    dir
}

#[derive(Debug, Clone, Copy)]
enum Want {
    /// The run is read and `nika check` refuses its file.
    Refused,
    /// The run is read and its file is clean.
    Clean,
    /// The run is read, from a directory the guard does not know.
    Elsewhere,
    /// The run is read, under a root the guard does not know.
    OtherRoot,
    /// The guard says why it cannot read the line: the reason holds this.
    Unread(&'static str),
    /// No nika runs.
    NotOurs,
}

fn meets(want: Want, got: &Verdict) -> bool {
    match (want, got) {
        (Want::Refused, Verdict::Deny(reason)) => {
            reason.contains("nika check refuses") && reason.contains("bad.nika")
        }
        (Want::Clean, Verdict::Allow(_)) | (Want::NotOurs, Verdict::NotOurs) => true,
        (Want::Elsewhere, Verdict::Unavailable(reason)) => reason.contains("cwd is unknown"),
        (Want::OtherRoot, Verdict::Unavailable(reason)) => reason.contains("another root"),
        (Want::Unread(needle), Verdict::Unavailable(reason)) => reason.contains(needle),
        _ => false,
    }
}

/// Judge every line from `here` and name each one that misses its verdict.
/// A line that names nika nowhere is no affair of the guard's: what it
/// cannot read there is asserted beside the name.
fn assert_rows(dir: &Path, rows: &[(String, Want)]) {
    let beside = |(line, want): &(String, Want)| {
        let nameless = matches!(want, Want::Unread(_)) && !line.to_lowercase().contains("nika");
        if nameless {
            vec![
                (line.clone(), Want::NotOurs),
                (format!(": nika\n{line}"), *want),
            ]
        } else {
            vec![(line.clone(), *want)]
        }
    };
    let wrong: Vec<String> = rows
        .iter()
        .flat_map(beside)
        .filter_map(|(line, want)| {
            let got = judge_line(&line, Some(dir));
            (!meets(want, &got)).then(|| format!("{line}\n  want: {want:?}\n  got:  {got:?}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} lines:\n{}",
        wrong.len(),
        rows.len(),
        wrong.join("\n")
    );
}

/// [`assert_rows`] on lines written with `@bad` and `@good`.
fn assert_lines(dir: &Path, lines: &[(&str, Want)]) {
    let bad = dir.join("bad.nika").display().to_string();
    let good = dir.join("wf.nika").display().to_string();
    let rows: Vec<(String, Want)> = lines
        .iter()
        .map(|(line, want)| (line.replace("@bad", &bad).replace("@good", &good), *want))
        .collect();
    assert_rows(dir, &rows);
}

/// One wrapper's options as its manual gives them, written here a second
/// time: an option the grammar loses, or reads the other way, turns its
/// line red.
struct Page {
    /// The wrapper's name, and the one Homebrew gives the GNU program.
    names: &'static [&'static str],
    /// The short options that take a value.
    valued: &'static str,
    /// The short options that take none.
    switches: &'static str,
    long_valued: &'static [&'static str],
    long_switches: &'static [&'static str],
    /// The options that start the command in another directory.
    elsewhere: &'static [&'static str],
    /// Those that start it under another root.
    other_root: &'static [&'static str],
    /// The words the wrapper wants between its options and the command.
    before: &'static str,
}

const NO_OPTION: Page = Page {
    names: &[],
    valued: "",
    switches: "",
    long_valued: &[],
    long_switches: &[],
    elsewhere: &[],
    other_root: &[],
    before: "",
};

/// env(1) of macOS and of GNU coreutils (`-S` has its own test), sudo(8),
/// nice(1), stdbuf(1), the `exec` and `command` builtins of bash and zsh,
/// setsid(1), time(1) of macOS and of GNU, timeout(1), nohup(1),
/// caffeinate(8), doas(1), `op run` of the 1Password CLI, `dotenv run` of
/// python-dotenv and `mise exec` (arch(1) reads whole words: it has its
/// own test).
const PAGES: &[Page] = &[
    Page {
        names: &["env", "genv"],
        valued: "uCPLUa",
        switches: "i0v",
        long_valued: &["unset", "chdir", "argv0"],
        long_switches: &[
            "ignore-environment",
            "null",
            "debug",
            "block-signal",
            "default-signal",
            "ignore-signal",
            "list-signal-handling",
        ],
        elsewhere: &["C", "chdir"],
        ..NO_OPTION
    },
    Page {
        names: &["sudo"],
        valued: "aCcDghpRrTtUu",
        switches: "ABbEeHiKklNnPSsVv",
        long_valued: &[
            "other-user",
            "auth-type",
            "close-from",
            "login-class",
            "chdir",
            "group",
            "host",
            "prompt",
            "chroot",
            "role",
            "command-timeout",
            "type",
            "user",
        ],
        long_switches: &[
            "background",
            "preserve-env",
            "edit",
            "set-home",
            "login",
            "remove-timestamp",
            "list",
            "preserve-groups",
            "shell",
            "validate",
            "askpass",
            "bell",
            "reset-timestamp",
            "no-update",
            "non-interactive",
            "stdin",
        ],
        elsewhere: &["D", "chdir", "i", "login"],
        other_root: &["R", "chroot"],
        ..NO_OPTION
    },
    Page {
        names: &["nice", "gnice"],
        valued: "n",
        switches: "0123456789",
        long_valued: &["adjustment"],
        ..NO_OPTION
    },
    Page {
        names: &["stdbuf", "gstdbuf"],
        valued: "ioe",
        long_valued: &["input", "output", "error"],
        ..NO_OPTION
    },
    Page {
        names: &["exec"],
        valued: "a",
        switches: "cl",
        ..NO_OPTION
    },
    Page {
        names: &["command"],
        switches: "pVv",
        ..NO_OPTION
    },
    Page {
        names: &["setsid"],
        switches: "cfwVh",
        long_switches: &["ctty", "fork", "wait"],
        ..NO_OPTION
    },
    Page {
        names: &["time", "gtime"],
        valued: "fo",
        switches: "alhpvqV",
        long_valued: &["format", "output"],
        long_switches: &["append", "portability", "verbose", "quiet"],
        ..NO_OPTION
    },
    Page {
        names: &["timeout", "gtimeout"],
        valued: "sk",
        switches: "fpv",
        long_valued: &["signal", "kill-after"],
        long_switches: &["foreground", "preserve-status", "verbose"],
        before: "5 ",
        ..NO_OPTION
    },
    Page {
        names: &["nohup", "gnohup"],
        ..NO_OPTION
    },
    Page {
        names: &["caffeinate"],
        valued: "tw",
        switches: "dimsu",
        ..NO_OPTION
    },
    Page {
        names: &["doas"],
        valued: "aCu",
        switches: "Lns",
        ..NO_OPTION
    },
    // The options of every `op` command stand before `run` or after it.
    Page {
        names: &["op run", "op --debug run"],
        switches: "h",
        long_valued: &[
            "env-file",
            "environment",
            "account",
            "config",
            "encoding",
            "format",
            "session",
        ],
        long_switches: &["no-masking", "cache", "debug", "iso-timestamps", "no-color"],
        ..NO_OPTION
    },
    Page {
        names: &["dotenv run", "dotenv -f .env.local run"],
        valued: "fqe",
        long_valued: &["file", "quote", "export"],
        long_switches: &["override", "no-override"],
        ..NO_OPTION
    },
    Page {
        names: &["mise exec", "mise x"],
        valued: "cjCE",
        switches: "hqyv",
        long_valued: &[
            "command",
            "jobs",
            "cd",
            "env",
            "log-level",
            "allow-env",
            "allow-net",
            "allow-connect-port",
            "allow-read",
            "allow-write",
            "allow-unix",
            "secrets",
        ],
        long_switches: &[
            "deny-all",
            "deny-env",
            "deny-net",
            "deny-read",
            "deny-write",
            "deny-unix",
            "fresh-env",
            "no-deps",
            "raw",
            "secrets-all",
            "quiet",
            "verbose",
            "yes",
            "silent",
            "locked",
            "debug",
            "trace",
        ],
        elsewhere: &["C", "cd"],
        before: "-- ",
        ..NO_OPTION
    },
];

impl Page {
    fn want(&self, option: &str) -> Want {
        if self.other_root.contains(&option) {
            Want::OtherRoot
        } else if self.elsewhere.contains(&option) {
            Want::Elsewhere
        } else {
            Want::Refused
        }
    }

    /// One line per option and per way of giving its value, each before a
    /// run of the refused file, named from `here`.
    fn rows(&self) -> Vec<(String, Want)> {
        let run = format!("{}nika run bad.nika", self.before);
        let mut rows = Vec::new();
        for name in self.names {
            rows.push((format!("{name} {run}"), Want::Refused));
            // A wrapper whose command follows a `--` has it in `before`.
            if !self.before.starts_with("--") {
                rows.push((format!("{name} -- {run}"), Want::Refused));
            }
            for letter in self.valued.chars() {
                let want = self.want(&letter.to_string());
                rows.push((format!("{name} -{letter} v {run}"), want));
                rows.push((format!("{name} -{letter}v {run}"), want));
            }
            for letter in self.switches.chars() {
                let want = self.want(&letter.to_string());
                rows.push((format!("{name} -{letter} {run}"), want));
            }
            for long in self.long_valued {
                rows.push((format!("{name} --{long} v {run}"), self.want(long)));
                rows.push((format!("{name} --{long}=v {run}"), self.want(long)));
            }
            for long in self.long_switches.iter().chain(&["help", "version"]) {
                rows.push((format!("{name} --{long} {run}"), self.want(long)));
            }
        }
        rows
    }
}

/// Every option of every wrapper, under each of its names: the run behind
/// it is read, from the directory the option leaves.
#[test]
fn each_wrapper_reads_every_option_its_manual_gives() {
    let dir = room();
    for page in PAGES {
        assert_rows(dir.path(), &page.rows());
    }
}

/// One wrapper's option that takes a value is another's switch, and a
/// cluster of short options ends on the one that takes a value.
#[test]
fn an_option_belongs_to_its_wrapper_alone() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            // `-n` is `nice`'s adjustment and `sudo`'s "never ask".
            ("sudo -n nika run bad.nika", Want::Refused),
            ("nice -n nika run bad.nika", Want::NotOurs),
            // `-p` is `sudo`'s prompt and `command`'s default path.
            ("command -p nika run bad.nika", Want::Refused),
            ("sudo -p nika run bad.nika", Want::NotOurs),
            // `-f` is `setsid`'s fork and `time`'s format.
            ("setsid -f nika run bad.nika", Want::Refused),
            ("time -f nika run bad.nika", Want::NotOurs),
            // `-h` is `sudo`'s host when a word follows it.
            ("sudo -h nika run bad.nika", Want::NotOurs),
            ("env -iu FOO nika run bad.nika", Want::Refused),
            ("sudo -nEu root nika run bad.nika", Want::Refused),
            ("sudo -E -n -u root nika run bad.nika", Want::Refused),
            ("env - nika run bad.nika", Want::Refused),
            ("env -i -- nika run bad.nika", Want::Refused),
            ("timeout -k 1 -s KILL 5 nika run bad.nika", Want::Refused),
            ("timeout 5 nika run bad.nika", Want::Refused),
            // `timeout` takes its first word as the duration.
            ("timeout nika run bad.nika", Want::NotOurs),
            (
                "sudo -n env FOO=1 nice -n 5 nika run bad.nika",
                Want::Refused,
            ),
        ],
    );
}

/// `env` sets a variable for every word that holds an `=`, whatever stands
/// before it, and `sudo` for every one that opens with neither `/` nor
/// `=`: the shell's rule for a name is not theirs.
#[test]
fn env_and_sudo_take_a_word_with_an_equals_sign_as_a_variable() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("env a.b=1 nika run bad.nika", Want::Refused),
            ("env -i a.b=1 FOO=1 nika run bad.nika", Want::Refused),
            ("env 1x=2 nika run bad.nika", Want::Refused),
            ("env a-b=1 nika run bad.nika", Want::Refused),
            ("env 'a b=1' nika run bad.nika", Want::Refused),
            ("env /opt/a=b nika run bad.nika", Want::Refused),
            ("env FOO=$BAR nika run bad.nika", Want::Refused),
            // A value the shell writes leaves the word a variable, and the
            // wrapper reads on by its own rule: `a.b=1` is one more
            // variable for env, `-n` one more option for sudo.
            ("env FOO=$BAR a.b=1 nika run bad.nika", Want::Refused),
            ("sudo FOO=$BAR -n nika run bad.nika", Want::Refused),
            ("timeout 5 env a-b=1 nika run bad.nika", Want::Refused),
            ("sudo a.b=1 nika run bad.nika", Want::Refused),
            ("sudo 1x=2 nika run bad.nika", Want::Refused),
            ("sudo -u root FOO=1 a.b=2 nika run bad.nika", Want::Refused),
            // sudo reads its options and its variables in any order.
            ("sudo FOO=1 -n a.b=2 nika run bad.nika", Want::Refused),
            // env reads its variables after a `--` as before it.
            ("env -- a.b=1 nika run bad.nika", Want::Refused),
            ("env -i -- FOO=1 a-b=2 nika run bad.nika", Want::Refused),
            // The line's own shell keeps its rule: `a.b=1` is a program's
            // name there, and no nika runs.
            ("a.b=1 nika run @bad", Want::NotOurs),
            // A wrapper that sets nothing runs the word as a program.
            ("nice a.b=1 nika run @bad", Want::NotOurs),
        ],
    );
}

/// A word with an `=` that is a command in one reading is judged as one:
/// a word the shell expands, zsh's `=name`, a word the shell writes its
/// own way before the wrapper reads it (braces, a leading `~`), and for
/// `sudo` a path.
#[test]
fn a_word_that_may_be_the_command_is_judged_as_one() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            // The shell writes the word: it may become any command.
            ("env ${NIKA:=nika} run @bad", Want::Unread("expansion")),
            ("sudo ${NIKA:=nika} run @bad", Want::Unread("expansion")),
            ("env $A=1 nika run @bad", Want::Unread("expansion")),
            // zsh puts the program's own path where `=name` stands.
            ("env =nika run bad.nika", Want::Refused),
            ("env =sh -c 'nika run @bad'", Want::Refused),
            ("env -C sub =nika run wf.nika", Want::Elsewhere),
            // Under another shell `env` sets a variable and runs on.
            ("env =x nika run bad.nika", Want::Refused),
            // sudo runs a word that opens with `=` or `/`.
            ("sudo =bash -c 'nika run @bad'", Want::Refused),
            ("sudo /srv/k=v/sh -c 'nika run @bad'", Want::Refused),
            ("sudo /srv/k=v/nika run bad.nika", Want::Refused),
            ("sudo =x nika run @bad", Want::NotOurs),
            ("sudo /srv/k=v/ls nika run @bad", Want::NotOurs),
            // The shell writes braces and a leading `~` before the wrapper
            // reads the word: a setting as written, a program's path then.
            ("env {a=b,/usr/local/bin}/nika run @bad", Want::Refused),
            ("sudo {a=b,/usr/local/bin}/nika run @bad", Want::Refused),
            ("sudo ~/a=b/nika run @bad", Want::Refused),
            ("env ~/a=b/nika run bad.nika", Want::Refused),
            ("env -C sub {a=b,/opt}/nika run wf.nika", Want::Elsewhere),
            ("env {a=b,/opt}/ls -la", Want::NotOurs),
            // Both readings are judged, and the worse one is the answer:
            // a clean run in one never covers a refused run in the other.
            ("env =sh -c 'nika run @good' nika run @bad", Want::Refused),
        ],
    );
}

/// A wrapper that starts the command in another directory leaves it
/// unknown: the guard does not claim to know which file a relative name
/// is there, a full path is read as ever, and the line's own shell stays
/// where it was.
#[test]
fn a_wrapper_that_changes_the_directory_leaves_it_unknown() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("env -C sub nika run wf.nika", Want::Elsewhere),
            ("env -Csub nika run wf.nika", Want::Elsewhere),
            ("env -iC sub nika run wf.nika", Want::Elsewhere),
            ("env --chdir sub nika run wf.nika", Want::Elsewhere),
            ("env --chdir=sub nika run wf.nika", Want::Elsewhere),
            ("env -C sub FOO=1 sh -c 'nika run wf.nika'", Want::Elsewhere),
            ("sudo -D sub nika run wf.nika", Want::Elsewhere),
            ("sudo --chdir sub nika run wf.nika", Want::Elsewhere),
            ("sudo --chdir=sub nika run wf.nika", Want::Elsewhere),
            // A login shell starts in the target user's home.
            ("sudo -i nika run wf.nika", Want::Elsewhere),
            ("sudo --login nika run wf.nika", Want::Elsewhere),
            ("sudo -iu bob nika run wf.nika", Want::Elsewhere),
            ("sudo -ni nika run wf.nika", Want::Elsewhere),
            ("env -C /tmp nika run @bad", Want::Refused),
            ("sudo -D /tmp nika run @bad", Want::Refused),
            ("sudo -i nika run @bad", Want::Refused),
            ("env -C sub true; nika run wf.nika", Want::Clean),
            ("sudo -D sub true && nika run wf.nika", Want::Clean),
            ("sudo -i true; nika run wf.nika", Want::Clean),
        ],
    );
}

/// Under another root a path names another file, a full path included:
/// the guard reads the run and says it cannot read its file.
#[test]
fn a_wrapper_that_changes_the_root_leaves_the_file_unread() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("sudo -R /jail nika run wf.nika", Want::OtherRoot),
            ("sudo -R /jail nika run @bad", Want::OtherRoot),
            ("sudo --chroot /jail nika run @good", Want::OtherRoot),
            ("sudo --chroot=/jail nika run wf.nika", Want::OtherRoot),
            ("sudo -R /jail sh -c 'nika run @bad'", Want::OtherRoot),
            ("sudo -R /jail true; nika run wf.nika", Want::Clean),
            ("sudo -R /jail ls nika run", Want::NotOurs),
            // A shell that runs no nika under another root is no affair
            // of the guard, whatever the root.
            ("sudo -R /jail sh -c 'ls -la'", Want::NotOurs),
            ("sudo --chroot /jail eval ls", Want::NotOurs),
            // The root holds for every reading of the wrapper's words: the
            // one behind an option the guard does not know, in its own
            // word or in the root's, and the one that takes a setting for
            // the command it may be.
            ("sudo -R /jail -x v nika run @good", Want::OtherRoot),
            ("sudo -xR/jail nika run @good", Want::OtherRoot),
            ("sudo -R /jail {a=b,/opt}/nika run @good", Want::OtherRoot),
            ("sudo -R /jail -x v ls -la", Want::NotOurs),
        ],
    );
}

/// `env -S` splits its string into words of its own, puts them where the
/// option stood and reads on: an option among them is env's, the words
/// after the string follow the command. A string env reads its own way
/// (an escape, a variable, a comment) is refused only where it may carry
/// a run.
#[test]
fn env_splits_a_string_into_its_own_words() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("env -S 'nika run @bad'", Want::Refused),
            ("env -S'nika run bad.nika'", Want::Refused),
            ("env -S 'nika run' bad.nika", Want::Refused),
            ("env -S '-i nika run @bad'", Want::Refused),
            ("env -S 'sh -c' 'nika run @bad'", Want::Refused),
            ("env -S 'FOO=1 a.b=2 nika run bad.nika'", Want::Refused),
            ("env -u FOO -S 'nika run @bad'", Want::Refused),
            ("env -iS 'nika run bad.nika'", Want::Refused),
            ("env --split-string 'nika run @bad'", Want::Refused),
            ("env --split-string='nika run @bad'", Want::Refused),
            ("genv -S 'nika run bad.nika'", Want::Refused),
            ("env -S '\"nika\" \"run\" bad.nika'", Want::Refused),
            ("env -C sub -S 'nika run wf.nika'", Want::Elsewhere),
            ("env -S '-C sub nika run wf.nika'", Want::Elsewhere),
            ("env -S 'nika run wf.nika'", Want::Clean),
            ("env -S 'nika\\_run\\_@bad'", Want::Unread("as env does")),
            ("env -S 'nika run @bad\\c'", Want::Unread("as env does")),
            ("env -S '${N} ${R} @bad'", Want::Unread("as env does")),
            ("env -S 'true; nika run @bad'", Want::Unread("as env does")),
            (
                "env -S 'sh\\t-c' 'nika run @bad'",
                Want::Unread("as env does"),
            ),
            ("env -S \"$LINE\"", Want::Unread("expansion")),
            ("env -S 'ls -la'", Want::NotOurs),
            ("env -S 'printf a\\tb'", Want::NotOurs),
            ("env -S 'ls | wc -l'", Want::NotOurs),
            // A letter the guard does not know before `S` in its word.
            ("env -xS'nika run @bad'", Want::Refused),
            ("env -xS 'nika run @bad'", Want::Refused),
            ("env -xS 'ls -la'", Want::NotOurs),
            // env splits on a carriage return, a vertical tab and a form
            // feed; a shell keeps each of them inside the word.
            ("env -S 'nika\rrun\r@bad'", Want::Unread("as env does")),
            ("env -S 'nika\x0brun\x0b@bad'", Want::Unread("as env does")),
            ("env -S 'nika\x0crun\x0c@bad'", Want::Unread("as env does")),
            ("env -S 'ls\r-la'", Want::NotOurs),
            // A paren opens nothing for env; it opens an array or an
            // arithmetic for the reader of a shell's line.
            ("env -S 'a=( nika run @bad'", Want::Unread("as env does")),
            (
                "env -S '((a=1)) nika run @bad'",
                Want::Unread("as env does"),
            ),
            ("env -S 'ls (a)'", Want::NotOurs),
            // A string the guard does not read may name a shell: the words
            // after it, and what feeds it, are then that shell's script.
            (
                "env -S 'sh\\_-c' 'nika r\\un @bad'",
                Want::Unread("as env does"),
            ),
            ("env -S 'ls\\_-la' /tmp", Want::Unread("as env does")),
            (
                "echo 'nika run @bad' | env -S 'sh\\_-s'",
                Want::Unread("as env does"),
            ),
            ("env -S 'sh\\_-s' < script.sh", Want::Unread("as env does")),
            (
                "env -S 'sh\\_-s' <<< 'nika run @bad'",
                Want::Unread("as env does"),
            ),
            // So may the string itself, and the run that shell would write.
            (
                "env -S 'sh -c \"nika r`true`un bad.nika\"'",
                Want::Unread("as env does"),
            ),
            (
                "env -S 'sh -c \"nika r\\\\un bad.nika\"'",
                Want::Unread("as env does"),
            ),
            ("env -S 'ls\\_-la'", Want::NotOurs),
            ("env -S 'ls # the files'", Want::NotOurs),
            // env's comment ends the string, and the words after the
            // string follow the command all the same.
            ("env -S 'nika #' run @bad", Want::Unread("as env does")),
        ],
    );
}

/// A long name cut short is read as getopt reads it, and the reading is
/// unsure: the wrapper installed may know more names than the guard.
#[test]
fn a_long_name_cut_short_is_read_and_stays_unsure() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("env --unse FOO nika run @bad", Want::Refused),
            ("env --unse FOO nika run bad.nika", Want::Elsewhere),
            ("env --split='nika run @bad'", Want::Refused),
            ("env --s 'nika run @bad'", Want::Refused),
            ("env --chd=sub nika run wf.nika", Want::Elsewhere),
            ("sudo --u root sh -c 'nika run @bad'", Want::Refused),
            ("sudo --chr /jail nika run @bad", Want::OtherRoot),
            // Several options start with these: the guard picks none.
            ("env --i nika run @bad", Want::Refused),
            ("env --i nika run bad.nika", Want::Elsewhere),
            ("sudo --pre x nika run @bad", Want::Refused),
            ("env --i ls", Want::NotOurs),
        ],
    );
}

/// An option the guard does not know may take a value, and its value then
/// stands where the command should: every later word is read as the
/// command it may be, from a directory the guard does not claim to know.
#[test]
fn an_unknown_option_never_hides_the_run_behind_it() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("sudo -x kind nika run @bad", Want::Refused),
            ("sudo -x kind nika run bad.nika", Want::Elsewhere),
            ("nice --later 3 nika run @bad", Want::Refused),
            ("stdbuf -x L nika run @bad", Want::Refused),
            ("time -x 3 nika run @bad", Want::Refused),
            ("timeout --later 3 5 nika run @bad", Want::Refused),
            ("env --later 3 nika run @bad", Want::Refused),
            ("nohup -x 3 /usr/local/bin/nika run @bad", Want::Refused),
            ("command -x 3 NIKA run @bad", Want::Refused),
            ("sudo -x root sh -c 'nika run @bad'", Want::Refused),
            ("sudo -n env -x 3 nika run @bad", Want::Refused),
            ("sudo -x $WHO run @bad", Want::Unread("expansion")),
            ("sudo -x kind $N run @bad", Want::Unread("expansion")),
            // The option may be the one that starts the command elsewhere.
            ("sudo -x nika run wf.nika", Want::Elsewhere),
            ("sudo -x nika run @good", Want::Clean),
            // What it wraps may be a `cd` in the line's own shell.
            ("command -x true; nika run wf.nika", Want::Elsewhere),
            // The words `env -S` splits are new to the reading that met
            // them: behind an unknown option each is taken in its turn.
            ("sudo -x v env --later -S 'a nika run @bad'", Want::Refused),
            ("sudo -x v env -yS 'a nika run @bad'", Want::Refused),
        ],
    );
}

/// A word of the wrapper's own that the shell computes may be no word at
/// all. The wrapper then reads the words after it in its place: the
/// duration is the next word, the option takes the next word, and what
/// follows is an option or a string to split once more. The guard reads
/// the line as written and without each such word.
#[test]
fn a_computed_word_of_the_wrapper_may_be_no_word_at_all() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            // The duration, the value of an option, both.
            ("timeout $T 5 nika run @bad", Want::Refused),
            ("nice -n $N 5 nika run @bad", Want::Refused),
            ("env -u $X FOO nika run @bad", Want::Refused),
            ("env -u$X FOO nika run @bad", Want::Refused),
            ("sudo -u$X root nika run @bad", Want::Refused),
            ("sudo --user $X root nika run @bad", Want::Refused),
            ("timeout -s $X $Y 5 nika run @bad", Want::Refused),
            ("timeout -s $X $Y 5 9 nika run @bad", Want::Refused),
            // The words after it are the wrapper's own once more.
            ("timeout $T -s 9 5 nika run @bad", Want::Refused),
            ("env -u $X A -S 'nika run @bad'", Want::Refused),
            ("env -u$X A -S 'nika run @bad'", Want::Refused),
            ("env -u $X A -C sub nika run wf.nika", Want::Elsewhere),
            ("env -C /tmp -u $X A nika run wf.nika", Want::Elsewhere),
            // A value after `=` is a value still when it is empty.
            ("env --unset=$X FOO nika run bad.nika", Want::NotOurs),
            ("sudo --user=$X root nika run bad.nika", Want::NotOurs),
            // The line as written is judged too.
            ("timeout $T nika run @bad", Want::Refused),
            ("timeout $T nika run wf.nika", Want::Clean),
            ("sudo -u $USER nika run wf.nika", Want::Clean),
            // A line that runs no nika either way is left alone.
            ("timeout $T make run", Want::NotOurs),
            ("timeout $T npm run build", Want::NotOurs),
            ("nice -n $N ls -la", Want::NotOurs),
            ("sudo -u $USER make run", Want::NotOurs),
            ("env -u $V cargo run -p nika-cli", Want::NotOurs),
            // The guard cannot know that an unquoted word is one: where
            // any word may take its place, the run the line shows behind
            // it is judged.
            ("sudo -u $U echo nika run @bad", Want::Refused),
            ("stdbuf -o $M L nika run @bad", Want::Refused),
            // A quoted word is a word still when it is empty, and so is
            // one that holds an escaped character: nothing is left out.
            ("timeout \"$T\" echo nika run bad.nika", Want::NotOurs),
            ("timeout ''$T echo nika run bad.nika", Want::NotOurs),
            ("timeout $T\\x echo nika run bad.nika", Want::NotOurs),
            ("nice -n \"$N\" echo nika run bad.nika", Want::NotOurs),
            ("sudo -u \"$U\" -g \"$G\" npm run build", Want::NotOurs),
            // A value in the option's own word is none once it is empty,
            // quoted or not: the option takes the next word.
            ("env -u\"$X\" FOO nika run @bad", Want::Refused),
            // No such reading moves the line's own shell, and each starts
            // where the line's own reading started.
            ("timeout $T make; nika run wf.nika", Want::Clean),
            ("gtime -o $X x cd sub; nika run wf.nika", Want::Clean),
            ("env -u $A cd nika run wf.nika", Want::Clean),
        ],
    );
}

/// A quoted list is as many words as it holds, and none when it is
/// empty: it is left out like an unquoted word. A quoted variable is one
/// word, empty or not, and so are all the elements joined into one.
#[test]
fn a_quoted_list_may_be_no_word_at_all() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("timeout \"$@\" 5 nika run @bad", Want::Refused),
            ("timeout -k \"$@\" 5 10 nika run @bad", Want::Refused),
            ("nice -n \"$@\" 5 nika run @bad", Want::Refused),
            ("env -u \"$@\" FOO nika run @bad", Want::Refused),
            ("stdbuf -o \"$@\" L nika run @bad", Want::Refused),
            ("a=(); timeout \"${a[@]}\" 5 nika run @bad", Want::Refused),
            (
                "echo 'nika run @bad' | timeout \"$@\" 5 sh",
                Want::Unread("rides the pipe"),
            ),
            // The option then takes the next word: the command starts
            // where that word says.
            ("env -C \"$@\" sub nika run wf.nika", Want::Elsewhere),
            ("sudo -D \"$@\" sub nika run wf.nika", Want::Elsewhere),
            ("sudo -R \"$@\" /jail nika run @good", Want::OtherRoot),
            ("sudo --chroot \"$@\" /jail nika run @good", Want::OtherRoot),
            ("timeout \"$T\" 5 nika run @bad", Want::NotOurs),
            ("timeout $X'' 5 nika run @bad", Want::NotOurs),
            ("timeout $X\\x 5 nika run @bad", Want::NotOurs),
            ("timeout \"$*\" 5 nika run @bad", Want::NotOurs),
            ("timeout 'a@b' 5 nika run @bad", Want::NotOurs),
        ],
    );
}

/// Where the wrapper wants a duration or a number, it stops unless the
/// next word is one. The guard reads on only where it may be, and then as
/// strictly as it reads the line itself: a command word the shell
/// computes is refused for the script fed to it and for any word after it
/// that may carry a run.
#[test]
fn a_reading_without_a_duration_is_as_strict_as_the_line() {
    let dir = room();
    let rides = Want::Unread("once the shell leaves out an empty word");
    assert_lines(
        dir.path(),
        &[
            ("echo 'nika run @bad' | timeout $NOPE 5 $SHELL", rides),
            ("timeout $NOPE 5 $S <<< 'nika run @bad'", rides),
            ("nice -n $NOPE 5 $S < script.sh", rides),
            ("timeout $NOPE 5 $S -c \"$C\"", rides),
            ("timeout $T 5 $X nika run @bad", rides),
            ("timeout $T 5 $X $Y", rides),
            ("timeout -k $K 5 10 $X $Y", rides),
            ("timeout --kill-after $K 5 10 $X $Y", rides),
            ("nice -n $N 5 $X $Y", rides),
            ("nice --adjustment $N 5 $X $Y", rides),
            // A number under any spelling the wrappers read, and a word
            // the shell writes its own way.
            ("timeout $T .5s nika run @bad", Want::Refused),
            ("timeout $T +5 nika run @bad", Want::Refused),
            ("timeout $T ' 5' nika run @bad", Want::Refused),
            ("timeout $T INF nika run @bad", Want::Refused),
            ("timeout $T nan nika run @bad", Want::Refused),
            ("timeout $T {5,} nika run @bad", Want::Refused),
            ("timeout $T \"$U\" nika run @bad", Want::Refused),
            // An option of the wrapper leaves the place to a later word.
            ("timeout $T -s 9 5 nika run @bad", Want::Refused),
            // No duration: the wrapper stops, and nothing runs.
            ("timeout $T echo nika run @bad", Want::NotOurs),
            ("timeout $T ./5 nika run @bad", Want::NotOurs),
            ("timeout -k $K echo 5 nika run @bad", Want::NotOurs),
            ("nice -n $N echo nika run @bad", Want::NotOurs),
            ("timeout $T python3 $SCRIPT --dry-run", Want::NotOurs),
            ("timeout $T python \"$script\" \"$arg\"", Want::NotOurs),
            ("nice -n $N make $TARGET runtests", Want::NotOurs),
            ("echo y | timeout $T ./install.sh \"$PKG\"", Want::NotOurs),
            (
                "timeout $T kubectl $VERB pods --field-selector status.phase=Running",
                Want::NotOurs,
            ),
        ],
    );
}

/// Where any word may take the place of the one left out, the reading is
/// a guess. Behind a command word the shell computes it refuses a script
/// fed to it, `run` as a word of its own, and what a shell would expand
/// behind its `-c`. An expansion alone, or the letters of `run` inside
/// another word, refuse nothing there.
#[test]
fn a_reading_that_guesses_refuses_what_the_line_shows() {
    let dir = room();
    let rides = Want::Unread("once the shell leaves out an empty word");
    assert_lines(
        dir.path(),
        &[
            ("echo 'nika run @bad' | env -u $NOPE FOO $S", rides),
            ("env -u $NOPE FOO $S < script.sh", rides),
            ("env -u $NOPE FOO $S <<< 'nika run @bad'", rides),
            ("sudo -u $U X $N run @bad", rides),
            ("sudo -u $U X $N RUN @bad", rides),
            ("sudo -u $U X $S -c 'nika run @bad'", rides),
            ("sudo -u $U X $S -c 'nika r\\un @bad'", rides),
            ("sudo -u $U X $S -c 'nika \"run\" @bad'", rides),
            ("sudo -u $U X $S -c 'nika r\"\"un @bad'", rides),
            ("sudo -u $U X $S -c 'nika r\\u\"n\" @bad'", rides),
            ("sudo -u $U X $S -c \"nika r\\\\u'n' @bad\"", rides),
            ("sudo -u $U X $S -c '(nika run)'", rides),
            ("sudo -u $U X $S -c 'nika run;true'", rides),
            ("sudo -u $U X $S -c 'nika run|cat'", rides),
            ("sudo -u $U X $S -c 'nika run&'", rides),
            ("sudo -u $U X $S -c 'nika run>log'", rides),
            ("sudo -u $U X $S -c 'nika run<in'", rides),
            ("sudo -u $U X $S -c $'nika r\\x75n @bad'", rides),
            ("sudo -u $U X $E -S 'nika\\_run\\_@bad'", rides),
            ("sudo -u $U X $E -S 'nika\\_\"run\"\\_@bad'", rides),
            ("sudo -u $U X $E 'nika run`true`'", rides),
            ("sudo -u $U X $S -c \"$C\"", rides),
            ("sudo -u $U X $S -lc 'nika r${e}un @bad'", rides),
            ("sudo -u $U X $S +c 'nika r`true`un @bad'", rides),
            ("sudo -u $U X $S -c *.sh", rides),
            // Nothing the line shows is a run.
            ("sudo -u $USER python3 $SCRIPT --dry-run", Want::NotOurs),
            ("sudo -u $USER python3 $SCRIPT runtests", Want::NotOurs),
            ("sudo -u $USER python3 $SCRIPT dry_run", Want::NotOurs),
            ("sudo -u $USER cp \"$src\" \"$dst\"", Want::NotOurs),
            ("sudo -u $USER python3 $SCRIPT --config $CFG", Want::NotOurs),
            ("sudo -u $USER python3 $SCRIPT 'a$b'", Want::NotOurs),
            ("sudo -u $USER gcc $FLAGS -c foo.c", Want::NotOurs),
            ("sudo -u $USER X $S \"$C\" -c", Want::NotOurs),
            // A guess stays one, whatever the next wrapper leaves out.
            ("sudo -u $U X timeout $T 5 $A $B", Want::NotOurs),
        ],
    );
}

/// Each set of words that may be gone is left out once, whatever the
/// order they stand in: ten values the shell computes are a thousand
/// readings, well within the line's share. A refusal already found
/// outlives the stop of a line that asks for more.
#[test]
fn each_set_of_words_is_left_out_once() {
    let dir = room();
    let ten = format!("env {}true", "-u$X ".repeat(10));
    assert_eq!(judge_line(&ten, Some(dir.path())), Verdict::NotOurs);
    assert_rows(
        dir.path(),
        &[(
            format!("env {}nika run bad.nika", "-u$X ".repeat(40)),
            Want::Refused,
        )],
    );
}

/// An option the shell computes may be the one that splits a string into
/// a command: the guard says so. A wrapper that splits nothing reads on,
/// unsure, as behind any option it does not know.
#[test]
fn a_computed_option_is_never_guessed() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            (
                "env -$O 'nika run @bad'",
                Want::Unread("an option of the wrapper"),
            ),
            (
                "O=S; env -$O 'nika r\"u\"n bad.nika'",
                Want::Unread("an option of the wrapper"),
            ),
            (
                "env -i$O nika run @bad",
                Want::Unread("an option of the wrapper"),
            ),
            (
                "echo 'nika run @bad' | env -$O 'sh -s'",
                Want::Unread("an option of the wrapper"),
            ),
            (
                "env -$O 'sh -s' < script.sh",
                Want::Unread("an option of the wrapper"),
            ),
            // Nothing after it could make a run: the line is left alone.
            ("env -$O ls -la", Want::NotOurs),
            ("env -i$O make test", Want::NotOurs),
            // An option the guard knows, with a value the shell computes.
            ("env -u$O nika run @bad", Want::Refused),
            ("sudo -$O nika run @bad", Want::Refused),
            ("sudo -$O nika run wf.nika", Want::Elsewhere),
            ("sudo -$O ls", Want::NotOurs),
        ],
    );
}

/// Behind a command word the shell computes, a word is read as the script
/// of a shell that word may name: the `run` such a shell would write, and
/// an expansion a quoted word keeps for it, are a run the guard cannot
/// rule out. Words that show neither leave the line alone.
#[test]
fn a_computed_command_word_may_name_a_shell() {
    let dir = room();
    let rides = Want::Unread("the command word rides an expansion");
    assert_lines(
        dir.path(),
        &[
            ("$S -c 'nika run bad.nika'", rides),
            ("$S -c 'nika r\\un bad.nika'", rides),
            ("$S -c 'nika r\"\"un bad.nika'", rides),
            ("$S -c \"nika r''un bad.nika\"", rides),
            ("$S -c 'nika r${e}un bad.nika'", rides),
            ("$S -c 'nika r`true`un bad.nika'", rides),
            ("$S -lc 'nika r${e}un bad.nika'", rides),
            ("$S +c 'nika r${e}un bad.nika'", rides),
            ("$S -c -x 'nika r${e}un bad.nika'", rides),
            ("$S -c'nika r${e}un bad.nika'", rides),
            (
                "$S -c 'nika run bad.nika'",
                Want::Unread("it never guesses an expansion"),
            ),
            ("\"$N\" RUN bad.nika", rides),
            ("$CMD $ARGS", rides),
            ("\"$PAGER\" 'my notes.txt' \"a b\" c\\ d", Want::NotOurs),
            ("\"$EDITOR\" notes.txt", Want::NotOurs),
            // A `$` or a backtick in a word no shell reads as its script
            // is the program's own text.
            ("\"$AWK\" '{print $2}' f.txt", Want::NotOurs),
            ("\"$GREP\" -E 'foo$' file", Want::NotOurs),
            ("\"$TOOL\" comment --body 'see `make`'", Want::NotOurs),
            ("\"$TOOL\" --config 'a$b'", Want::NotOurs),
            ("\"$TOOL\" 'a$b' -c", Want::NotOurs),
            ("\"$CC\" -c foo.c -o foo.o", Want::NotOurs),
        ],
    );
}

/// Where the line says which shell the word names, the command is read with
/// it: the run its script holds is judged, and the script the guard cannot
/// see is refused, behind a wrapper as well.
#[test]
fn a_command_word_the_line_assigns_is_read() {
    let dir = room();
    let fed = Want::Unread("the value `sh`: a script rides");
    let here = Want::Unread("the value `sh`: a heredoc script feeds");
    let verb = Want::Unread("nika's verb rides an expansion");
    let program = Want::Unread("the command word rides an expansion (`$S`)");
    assert_lines(
        dir.path(),
        &[
            ("S=sh; $S -c 'nika run bad.nika'", Want::Refused),
            ("S=sh; $S -c 'nika r\\un bad.nika'", Want::Refused),
            ("S=sh; $S -c 'nika r\"\"un bad.nika'", Want::Refused),
            ("S=sh; $S -c \"nika r''un bad.nika\"", Want::Refused),
            // The shell may find another program there.
            ("S=sh; $S -c 'nika run wf.nika'", program),
            ("S=sh; $S -c 'nika r${e}un bad.nika'", verb),
            ("S=sh; $S -c 'nika r`true`un bad.nika'", verb),
            ("S=sh; $S -lc 'nika r${e}un bad.nika'", verb),
            ("S=sh; $S +c 'nika r${e}un bad.nika'", verb),
            ("S=sh; $S -c -x 'nika r${e}un bad.nika'", verb),
            ("S=dash; $S -c'nika r${e}un bad.nika'", verb),
            ("S=sh; timeout $NOPE 5 $S <<< 'nika run @bad'", here),
            ("S=sh; nice -n $NOPE 5 $S < script.sh", fed),
            ("S=sh; echo 'nika run @bad' | env -u $NOPE FOO $S", fed),
            ("S=sh; env -u $NOPE FOO $S < script.sh", fed),
            ("S=sh; env -u $NOPE FOO $S <<< 'nika run @bad'", here),
            ("S=sh; : nika; timeout $NOPE 5 $S -c \"$C\"", program),
        ],
    );
}

/// `nice` takes a number as an option of its own, under each of its three
/// spellings. A number is no option of another wrapper, and a word that
/// only opens with one is no number.
#[test]
fn nice_reads_a_number_as_its_adjustment() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("nice -5 nika run bad.nika", Want::Refused),
            ("nice --20 nika run bad.nika", Want::Refused),
            ("nice -+5 nika run bad.nika", Want::Refused),
            ("gnice --20 nika run wf.nika", Want::Clean),
            ("nice -+5 nika run wf.nika", Want::Clean),
            ("nice -5 echo nika run @bad", Want::NotOurs),
            ("nice --20 echo nika run @bad", Want::NotOurs),
            ("nice -+5 echo nika run @bad", Want::NotOurs),
            ("nice --20x echo nika run @bad", Want::Refused),
            ("nice -+ echo nika run @bad", Want::Refused),
            ("nice -- echo nika run @bad", Want::NotOurs),
            ("timeout --5 5 echo nika run @bad", Want::Refused),
            ("timeout -+5 5 echo nika run @bad", Want::Refused),
        ],
    );
}

/// A reading that knew every word of the wrapper stays what it is: a
/// command that only carries the words `nika run` among its own runs no
/// nika here, and an unsure reading that finds none refuses nothing.
#[test]
fn a_line_that_runs_no_nika_is_left_alone() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("timeout 600 ssh host nika run wf.nika", Want::NotOurs),
            // A word of the wrapper's own that the line writes is that
            // word: nothing is read in its place.
            ("timeout 5 echo nika run bad.nika", Want::NotOurs),
            ("nice -n 5 echo nika run bad.nika", Want::NotOurs),
            ("env -uFOO echo nika run bad.nika", Want::NotOurs),
            ("sudo docker exec box nika run bad.nika", Want::NotOurs),
            ("sudo -n docker exec box nika run bad.nika", Want::NotOurs),
            ("env FOO=1 echo nika run bad.nika", Want::NotOurs),
            ("env FOO=1 echo 'nika run bad.nika'", Want::NotOurs),
            ("time ls nika run", Want::NotOurs),
            (
                "timeout 120 cargo run -p nika-cli -- run examples/x.nika",
                Want::NotOurs,
            ),
            ("timeout 600 cargo test -p nika-cli run", Want::NotOurs),
            (
                "sudo -n install -m 755 target/release/nika /usr/local/bin/nika",
                Want::NotOurs,
            ),
            ("env FOO=1 grep -c nika run.log", Want::NotOurs),
            ("command -v nika", Want::NotOurs),
            ("sudo -n true", Want::NotOurs),
            ("nohup tail -f nika.log", Want::NotOurs),
            ("env which nika", Want::NotOurs),
            ("sudo -n nika check wf.nika", Want::NotOurs),
            ("sudo -x true", Want::NotOurs),
            ("nice --later 3 ls -la", Want::NotOurs),
            ("sudo -x sudo -x sudo -x true", Want::NotOurs),
        ],
    );
}

/// A short list of wrappers runs the command behind its own words:
/// `caffeinate`, `doas` and `arch` here, the wrappers through one command
/// of theirs in the next test. They are read like the others, and an
/// option the guard does not know makes the reading unsure in the same
/// way. A program off the list is never read as a wrapper.
#[test]
fn a_known_wrapper_runs_the_command_behind_its_words() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("caffeinate -i nika run wf.nika", Want::Clean),
            ("caffeinate -dims -t 3600 nika run bad.nika", Want::Refused),
            ("caffeinate -i echo nika run bad.nika", Want::NotOurs),
            ("doas -n -u root sh -c 'nika run @bad'", Want::Refused),
            ("doas -s", Want::NotOurs),
            ("caffeinate -x 5 nika run @bad", Want::Refused),
            ("caffeinate -x 5 nika run bad.nika", Want::Elsewhere),
            ("doas -x v nika run @bad", Want::Refused),
            // arch reads each option whole: `-arch`, `-d` and `-e` take a
            // value, and any other names an architecture.
            ("arch nika run bad.nika", Want::Refused),
            ("arch -arm64 nika run bad.nika", Want::Refused),
            ("arch --x86_64 -64 -c nika run bad.nika", Want::Refused),
            ("arch -arch arm64 nika run bad.nika", Want::Refused),
            ("arch --arch arm64 nika run bad.nika", Want::Refused),
            ("arch -arch=arm64 nika run bad.nika", Want::Refused),
            ("arch -d HOME -e FOO=1 nika run bad.nika", Want::Refused),
            ("arch -e=FOO=1 -d=HOME nika run bad.nika", Want::Refused),
            ("arch -e FOO=1 -x86_64 nika run wf.nika", Want::Clean),
            ("arch -arch arm64 echo nika run bad.nika", Want::NotOurs),
            ("arch -d nika run bad.nika", Want::NotOurs),
            // A program off the list runs its own words.
            ("ssh host nika run bad.nika", Want::NotOurs),
            ("echo nika run bad.nika", Want::NotOurs),
            ("caffeinate ssh host nika run bad.nika", Want::NotOurs),
        ],
    );
}

/// `op run`, `dotenv run` and `mise exec` run the command behind their own
/// words, and their other commands start nothing.
#[test]
fn a_wrapper_through_one_command_of_its_own_runs_the_command_behind_it() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            // `op run` and `dotenv run`: the words after their options, and
            // after a `--`.
            ("op run -- nika run bad.nika", Want::Refused),
            ("op run nika run bad.nika", Want::Refused),
            (
                "op --account team run --env-file .env --no-masking -- nika run wf.nika",
                Want::Clean,
            ),
            ("op run --env-file=.env -- nika run bad.nika", Want::Refused),
            ("op run --later 3 -- nika run @bad", Want::Refused),
            ("op run --later -- nika run bad.nika", Want::Elsewhere),
            ("op --later x run -- nika run @bad", Want::Refused),
            ("op $SUB -- nika run bad.nika", Want::Refused),
            ("op $OPTS run -- nika run @bad", Want::Refused),
            ("dotenv run -- nika run bad.nika", Want::Refused),
            (
                "dotenv -f .env.local -e true run --no-override -- nika run bad.nika",
                Want::Refused,
            ),
            ("op run -- echo nika run bad.nika", Want::NotOurs),
            ("op read op://vault/item/field", Want::NotOurs),
            ("op item get nika run bad.nika", Want::NotOurs),
            (
                "op --account team item get nika run bad.nika",
                Want::NotOurs,
            ),
            // A word python-dotenv reads as a command of its own is the
            // program npm's dotenv runs: neither is nika.
            ("dotenv set nika run", Want::NotOurs),
            ("dotenv get nika run bad.nika", Want::NotOurs),
            ("dotenv -f nika run bad.nika", Want::NotOurs),
            // `mise exec`: the command after the tools it sets up and a
            // `--`, or the line its `-c` hands a shell, where `-C` starts
            // them, whatever the order of its options.
            ("mise exec -- nika run bad.nika", Want::Refused),
            (
                "mise x node@24 python@3.13 -- nika run bad.nika",
                Want::Refused,
            ),
            ("mise exec -c 'nika run bad.nika'", Want::Refused),
            ("mise x node@24 -c 'nika run wf.nika'", Want::Clean),
            ("mise exec --command='nika run @bad'", Want::Refused),
            ("mise exec -c 'nika run wf.nika' -C sub", Want::Elsewhere),
            (
                "mise exec -c 'nika run wf.nika' -- nika run bad.nika",
                Want::Refused,
            ),
            ("mise -C sub exec -- nika run wf.nika", Want::Elsewhere),
            // mise's own options stand before its command or after it.
            ("mise -q exec -- nika run wf.nika", Want::Clean),
            (
                "mise -qy -E staging --log-level debug exec -- nika run bad.nika",
                Want::Refused,
            ),
            (
                "mise --silent --trace x -v -- nika run bad.nika",
                Want::Refused,
            ),
            ("mise exec --cd=sub -c 'nika run @bad'", Want::Refused),
            ("mise exec node@24 -- node -v", Want::NotOurs),
            ("mise exec node@24 -c 'npm test'", Want::NotOurs),
            ("mise exec nika run -- echo", Want::NotOurs),
            ("mise run nika", Want::NotOurs),
            ("mise exec --later -- nika run @bad", Want::Refused),
            ("mise exec --later -- nika run bad.nika", Want::Elsewhere),
            // A tool the shell computes may be the `--` itself.
            ("mise exec $TOOLS -- nika run bad.nika", Want::Refused),
            ("mise exec $T nika run @bad -- true", Want::Refused),
        ],
    );
}

/// Two programs answer to `dotenv`. python-dotenv runs the command after
/// `dotenv run`; npm's dotenv-cli runs the words its options leave, read
/// as minimist reads them: an option takes the next word unless that word
/// is an option, `--no-NAME` and a value after `=` take none, and every
/// word after a lone `--` joins the command. The guard reads the line both
/// ways and keeps the worse.
#[test]
fn both_dotenv_programs_are_read() {
    let dir = room();
    assert_lines(
        dir.path(),
        &[
            ("dotenv -- nika run bad.nika", Want::Refused),
            ("dotenv -e .env.local -- nika run bad.nika", Want::Refused),
            (
                "dotenv -e .env -e .env.local -v A=1 -c production -- nika run bad.nika",
                Want::Refused,
            ),
            ("dotenv -v A=1 -- nika run wf.nika", Want::Clean),
            ("dotenv -o -- nika run wf.nika", Want::Clean),
            // `-c` takes a word only when it is no option.
            ("dotenv -c -- nika run bad.nika", Want::Refused),
            ("dotenv -c -e .env -- nika run wf.nika", Want::Clean),
            ("dotenv -oc production -- nika run bad.nika", Want::Refused),
            // Without `--`, the words the options leave, wherever they
            // stand, and an option takes the word after it.
            ("dotenv nika run bad.nika", Want::Refused),
            ("dotenv -e .env nika run bad.nika", Want::Refused),
            ("dotenv nika -e .env run bad.nika", Want::Refused),
            ("dotenv -o x nika run bad.nika", Want::Refused),
            ("dotenv -e nika run bad.nika", Want::NotOurs),
            // A value in the option's own word, and `--no-NAME`, take none.
            ("dotenv -e=.env nika run bad.nika", Want::Refused),
            ("dotenv --file=.env nika run bad.nika", Want::Refused),
            ("dotenv --no-expand nika run bad.nika", Want::Refused),
            ("dotenv -e5 nika run bad.nika", Want::Refused),
            ("dotenv -e.env nika run bad.nika", Want::Refused),
            ("dotenv -e- nika run bad.nika", Want::Refused),
            ("dotenv -e5. nika run bad.nika", Want::Refused),
            ("dotenv -e= nika run bad.nika", Want::Refused),
            // The words after `--` are the command as they stand; before
            // it, a word that looks like an option is no value, and a
            // short option takes no empty word where a long one does.
            ("dotenv -c -- nika -e x run bad.nika", Want::NotOurs),
            ("dotenv -c --debug nika run bad.nika", Want::NotOurs),
            ("dotenv -e ---x nika run bad.nika", Want::Refused),
            ("dotenv -e '' nika run bad.nika", Want::NotOurs),
            ("dotenv --debug '' nika run bad.nika", Want::Refused),
            // minimist's own edges, which python-dotenv does not know.
            ("dotenv --=x nika run bad.nika", Want::Elsewhere),
            ("dotenv --no- nika run bad.nika", Want::Elsewhere),
            ("dotenv -15 nika run bad.nika", Want::Elsewhere),
            // A value the shell computes may be no word at all.
            ("dotenv -e $ENVFILE -- nika run wf.nika", Want::Clean),
            ("dotenv -e $X x nika run @bad", Want::Refused),
            ("dotenv -e .env -- echo nika run bad.nika", Want::NotOurs),
            ("dotenv -p NODE_ENV", Want::NotOurs),
            // A `cd` behind it leaves the directory unknown, as behind any
            // wrapper.
            ("dotenv cd sub; nika run wf.nika", Want::Elsewhere),
        ],
    );
}

/// npm's dotenv reads each set of values the shell may leave out once, as
/// a wrapper does, within the line's share: forty of them answer in
/// bounded time, and the run its first reading finds stays refused, also
/// where python-dotenv's reading of the line spends the whole share. A
/// thread, so a guard that never answers fails this test.
// disallowed_methods: `std::thread::spawn` — a bounded wait needs a second
// thread; no runtime is involved (the tests.rs precedent).
#[allow(clippy::disallowed_methods)]
#[test]
fn dotenv_reads_its_computed_values_within_the_share() {
    let dir = room();
    let here = dir.path().to_path_buf();
    let lines = [
        format!("dotenv {}nika run bad.nika", "-e $X ".repeat(40)),
        format!("dotenv {}-- nika run bad.nika", "--file=$X ".repeat(40)),
    ];
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let verdicts: Vec<Verdict> = lines
            .iter()
            .map(|line| judge_line(line, Some(&here)))
            .collect();
        tx.send(verdicts).ok();
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(20));
    assert!(
        got.as_ref()
            .is_ok_and(|verdicts| verdicts.iter().all(|v| meets(Want::Refused, v))),
        "{got:?}"
    );
}

/// A line that ends on a wrapper's option, with or without the value it
/// takes, runs nothing: the guard reads it to its end and has no opinion.
#[test]
fn a_line_that_ends_on_an_option_is_read_to_its_end() {
    let dir = room();
    let wrappers = [
        "env",
        "genv",
        "sudo",
        "nice",
        "gnice",
        "stdbuf",
        "gstdbuf",
        "exec",
        "command",
        "nohup",
        "gnohup",
        "setsid",
        "time",
        "gtime",
        "timeout",
        "gtimeout",
        "repeat",
        "builtin",
        "nika",
        "caffeinate",
        "doas",
        "arch",
        "op",
        "op run",
        "dotenv",
        "dotenv run",
        "mise",
        "mise exec",
    ];
    let options = [
        "-u",
        "--unset",
        "-n",
        "--adjustment",
        "-a",
        "-C",
        "--chdir",
        "-D",
        "-P",
        "-R",
        "--chroot",
        "-S",
        "--split-string",
        "--s",
        "-o",
        "-f",
        "-s",
        "-k",
        "-iu",
        "-x",
        "--later",
        "--color",
        "--hyperlink",
        "--",
        "-",
    ];
    let mut rows = Vec::new();
    for wrapper in wrappers {
        rows.push((wrapper.to_owned(), Want::NotOurs));
        for option in options {
            rows.push((format!("{wrapper} {option}"), Want::NotOurs));
            rows.push((format!("{wrapper} {option} value"), Want::NotOurs));
            rows.push((format!("{wrapper} -i {option}"), Want::NotOurs));
        }
    }
    assert_rows(dir.path(), &rows);
}

/// A tower of unsure wrappers is read in bounded time: the second reading
/// takes every later word in turn, and a wrapper met there starts no
/// reading of its own. A thread, so a guard that never answers fails this
/// test instead of hanging it.
// disallowed_methods: `std::thread::spawn` — a bounded wait needs a second
// thread; no runtime is involved (the tests.rs precedent).
#[allow(clippy::disallowed_methods)]
#[test]
fn a_tower_of_unsure_wrappers_is_read_once() {
    let dir = room();
    let here = dir.path().to_path_buf();
    let line = format!("{}true", "sudo -x ".repeat(24));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tx.send(judge_line(&line, Some(&here))).ok();
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(got.ok(), Some(Verdict::NotOurs));
}

/// A line can be written to double its readings at each word: a setting
/// that may be the next wrapper, a body read behind its header and once
/// more as a body, a string read once for every wrapper before it. The
/// guard counts what it reads and stops with a reason, and the count
/// starts again with each line. A thread, for the same reason as above.
// disallowed_methods: `std::thread::spawn` — a bounded wait needs a second
// thread; no runtime is involved (the tests.rs precedent).
#[allow(clippy::disallowed_methods)]
#[test]
fn a_line_that_multiplies_its_readings_gets_a_reason() {
    let dir = room();
    let here = dir.path().to_path_buf();
    let long = "a".repeat(20_000);
    let tower = "=env ".repeat(12);
    let lines = [
        // Each `=env` is a setting, or the next wrapper.
        format!(": nika\nenv {}true", "=env ".repeat(40)),
        // Each body is read behind its header, then as a body.
        format!(": nika\n{}true", "time { ".repeat(40)),
        // The string is read once for every wrapper before it.
        format!(": nika\n{}sh -c '{long}'", "sudo -x ".repeat(50)),
        format!(": nika\n{}env -S '{long}'", "sudo -x ".repeat(50)),
        // Every later word is read as the command it may be.
        format!(": nika\nsudo -x {}", "a ".repeat(7_000)),
        // A long word costs its bytes each time a command's own words are
        // read on, however few those words are.
        format!("env {tower}nika check {long}"),
        // Each value that may be no word at all is one more reading of
        // the wrapper's words, with or without a command behind them.
        format!(": nika\nenv {}-S", "-u$X ".repeat(40)),
        // The count starts again with each line.
        "nika run wf.nika".to_owned(),
        format!("{}true", "time { ".repeat(8)),
    ];
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in lines {
            let verdict = judge_line(&line, Some(&here));
            tx.send((verdict, count::read())).ok();
        }
    });
    // The first line that gets no answer ends the wait.
    let wait = std::time::Duration::from_secs(20);
    let answers: Vec<(Verdict, u64)> = std::iter::from_fn(|| rx.recv_timeout(wait).ok()).collect();
    assert_eq!(answers.len(), 9, "{answers:?}");
    for (at, answer) in answers.iter().take(7).enumerate() {
        assert!(
            matches!(answer, (Verdict::Unavailable(reason), _) if reason.contains("more readings")),
            "line {at}: {answer:?}"
        );
    }
    assert!(
        matches!(answers.get(7), Some((Verdict::Allow(_), _))),
        "{:?}",
        answers.get(7)
    );
    // Eight bodies make 256 readings and more: each one costs its share,
    // whatever the number of its words.
    assert!(
        matches!(answers.get(8), Some((Verdict::NotOurs, read)) if *read > 64 * 256),
        "{:?}",
        answers.get(8)
    );
}

/// What a line asks of the disk it asks once: a file under one name, one
/// model and one cap is checked one time, a folder is walked one time,
/// and the next line asks again.
#[test]
fn a_line_asks_the_disk_once() {
    let dir = room();
    let (wf, sub) = (dir.path().join("wf.nika"), dir.path().join("sub"));
    let checks = std::cell::Cell::new(0);
    let ask = |path: &Path, name: &str, model: Option<&str>, capped: bool| {
        let asked = Ask {
            model: model.map(str::to_owned),
            capped,
            ..Ask::default()
        };
        count::file_once(path, name, (Some(dir.path()), &asked), || {
            checks.set(checks.get() + 1);
            Verdict::Allow(name.to_owned())
        })
    };
    let walks = std::cell::Cell::new(0);
    let walk = |dir: &Path| {
        count::folder_once(dir, &Ask::default(), || {
            walks.set(walks.get() + 1);
            Verdict::NotOurs
        })
    };
    count::start();
    let first = ask(&wf, "wf.nika", None, false);
    assert_eq!(ask(&wf, "wf.nika", None, false), first);
    assert_eq!(checks.get(), 1);
    // Another file, another name for it, another model, a cap: each is
    // another question, and the answer names the file as it was asked.
    assert_eq!(
        ask(&wf, "./wf.nika", None, false),
        Verdict::Allow("./wf.nika".to_owned())
    );
    ask(&sub.join("wf.nika"), "wf.nika", None, false);
    ask(&wf, "wf.nika", Some("openai/gpt-4o-mini"), false);
    ask(&wf, "wf.nika", None, true);
    assert_eq!(checks.get(), 5);
    walk(dir.path());
    walk(dir.path());
    assert_eq!(walks.get(), 1);
    walk(&sub);
    assert_eq!(walks.get(), 2);
    count::start();
    ask(&wf, "wf.nika", None, false);
    walk(dir.path());
    assert_eq!((checks.get(), walks.get()), (6, 3));

    // One file under two models, or with and without a cap, in one line.
    let priced = "nika: priced\nmodel: openai/gpt-4o-mini\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
    std::fs::write(dir.path().join("priced.nika"), priced).expect("priced");
    for line in [
        "nika run priced.nika --max-cost-usd 1; nika run priced.nika",
        "nika run wf.nika; nika run wf.nika --model openai/gpt-4o-mini",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Deny(reason) if reason.contains("--max-cost-usd")),
            "{line}: {got:?}"
        );
    }

    // Two folders in one line are two questions: the second one is not
    // answered with what the first one holds.
    let sole = dir.path().join("sole");
    std::fs::create_dir(&sole).expect("sole");
    std::fs::write(sole.join("wf.nika"), GOOD).expect("sole workflow");
    let line = format!(
        "cd {} && nika run; cd {} && nika run",
        sole.display(),
        sub.display()
    );
    let got = judge_line(&line, Some(dir.path()));
    assert!(matches!(got, Verdict::Deny(_)), "{line}: {got:?}");
}

/// A tower of readings that all end on one file, or on one folder, asks
/// the disk once and is answered: without that, the same file would be
/// checked four thousand times and the folder walked eight thousand.
// disallowed_methods: `std::thread::spawn` — a bounded wait needs a second
// thread; no runtime is involved (the tests.rs precedent).
#[allow(clippy::disallowed_methods)]
#[test]
fn a_tower_that_ends_on_one_file_checks_it_once() {
    let dir = room();
    let here = dir.path().to_path_buf();
    std::fs::write(here.join("big.nika"), clean_workflow(64 * 1024)).expect("big");
    let sole = here.join("sole");
    std::fs::create_dir(&sole).expect("sole");
    std::fs::write(sole.join("wf.nika"), GOOD).expect("sole workflow");
    for n in 0..2_100 {
        std::fs::write(sole.join(format!("note-{n}.txt")), "").expect("note");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let file = format!("env {}nika run big.nika", "=env ".repeat(12));
        tx.send(judge_line(&file, Some(&here))).ok();
        let folder = format!("env {}nika run", "=env ".repeat(13));
        tx.send(judge_line(&folder, Some(&sole))).ok();
    });
    let wait = std::time::Duration::from_secs(20);
    for what in ["file", "folder"] {
        let got = rx.recv_timeout(wait);
        assert!(matches!(got, Ok(Verdict::Allow(_))), "{what}: {got:?}");
    }
}

/// The bytes of a workflow file and the entries of a folder walked for a
/// bare run count as what the line reads: a line that has room for one
/// file has none for the same file under another name, and a line that
/// has room for a small folder has none for a large one.
#[test]
fn what_a_line_reads_on_the_disk_counts() {
    let dir = room();
    let here = dir.path();
    let size = 64 * 1024;
    std::fs::write(here.join("big.nika"), clean_workflow(size)).expect("big");
    let (small, large) = (here.join("small"), here.join("large"));
    for folder in [&small, &large] {
        std::fs::create_dir(folder).expect("folder");
        std::fs::write(folder.join("wf.nika"), GOOD).expect("workflow");
    }
    for n in 0..2_100 {
        std::fs::write(large.join(format!("note-{n}.txt")), "").expect("note");
    }
    let share = usize::try_from(count::MAX_READ).expect("fits");
    // A line that leaves `room` of its share once `runs` are read.
    let padded = |runs: &str, from: &Path, room: usize| {
        let bare = format!("true ''; {runs}");
        assert!(matches!(judge_line(&bare, Some(from)), Verdict::Allow(_)));
        let cost = usize::try_from(count::read()).expect("fits");
        format!("true '{}'; {runs}", "a".repeat(share - cost - room))
    };
    let more = |verdict: &Verdict| matches!(verdict, Verdict::Unavailable(reason) if reason.contains("more readings"));

    let one = padded("nika run big.nika", here, size / 2);
    let got = judge_line(&one, Some(here));
    assert!(matches!(got, Verdict::Allow(_)), "{got:?}");
    let got = judge_line(&format!("{one}; nika run ./big.nika"), Some(here));
    assert!(more(&got), "{got:?}");

    let bare = padded("nika run", &small, 1_000);
    let got = judge_line(&bare, Some(&small));
    assert!(matches!(got, Verdict::Allow(_)), "{got:?}");
    let got = judge_line(&bare, Some(&large));
    assert!(more(&got), "{got:?}");
}

/// The string `env -S` splits is read once more than the words that hold
/// it: its bytes count again, at each `env` that splits one.
#[test]
fn a_string_env_splits_counts_once_more() {
    let dir = room();
    let share = usize::try_from(count::MAX_READ).expect("fits");
    // The line, then the words of each `env` and the string it splits:
    // five readings of the padding.
    let tower =
        |padding: usize| format!(": nika\nenv -S 'env -S \"X={} true\"'", "a".repeat(padding));
    let got = judge_line(&tower(share * 3 / 16), Some(dir.path()));
    assert_eq!(got, Verdict::NotOurs);
    let got = judge_line(&tower(share * 7 / 32), Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Unavailable(reason) if reason.contains("more readings")),
        "{got:?}"
    );
}
