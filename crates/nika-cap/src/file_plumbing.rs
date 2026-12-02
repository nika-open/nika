// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! File-plumbing exec operands — the native-first/002 program set as a
//! capability predicate (B05 / B29 · issue 1295).
//!
//! `permits.exec: ["cat"]` grants the PROGRAM, not a host-file read. The
//! checker and the exec runner both walk this table so a literal
//! `["cat", "/etc/passwd"]` cannot check-green and run-green. In-tree
//! relative operands stay the runtime jail's (a `cat README.md` the
//! author granted via `permits.fs.read` is not this door).

/// Programs native-first/002 names as file plumbing. ONE list: the hint
/// classifier and this capability door cannot drift.
pub const FILE_PLUMBING_PROGRAMS: &[&str] = &[
    "cat", "tee", "cp", "mv", "mkdir", "touch", "head", "tail", "ls",
];

/// Path-shaped argv operands of a file-plumbing program.
///
/// Flags (`-n`, `--number`) and stdin (`-`) are skipped; everything after
/// `--` is an operand. A program whose basename is not in
/// [`FILE_PLUMBING_PROGRAMS`] yields nothing — silence, never a guess.
#[must_use]
pub fn file_plumbing_path_operands<'a>(program: &str, args: &'a [&str]) -> Vec<&'a str> {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    if !FILE_PLUMBING_PROGRAMS.contains(&base) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut after_ddash = false;
    for a in args {
        if !after_ddash && *a == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && a.starts_with('-') && *a != "-" {
            continue;
        }
        if *a == "-" {
            continue;
        }
        out.push(*a);
    }
    out
}

/// Lexically, does the path leave the workflow's root?
///
/// Absolute, home-relative (`~` · `$HOME` · `${HOME}`), and a `..` climb
/// that goes past the anchor do; `a/../b` does not. Purely textual — the
/// check has no filesystem; symlink escapes stay the runtime gate's.
#[must_use]
pub fn path_leaves_workspace(path: &str) -> bool {
    if path.starts_with('/')
        || path.starts_with('\\')
        || path.starts_with('~')
        || path.starts_with("$HOME")
        || path.starts_with("${HOME}")
    {
        return true;
    }
    let mut depth: i32 = 0;
    for seg in path.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            _ => depth += 1,
        }
    }
    false
}

/// How a door reads the text `${{` in the words it is given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Words {
    /// The words an author wrote: `${{` opens a template the run resolves,
    /// so a word that holds it has no path yet and is not judged.
    Authored,
    /// The words of a command the run has resolved: `${{` is three
    /// characters of a name, and every word is judged.
    Resolved,
}

impl Words {
    /// Is `text` a template this reading leaves to the run?
    fn defers(self, text: &str) -> bool {
        self == Self::Authored && text.contains("${{")
    }
}

/// The first file-plumbing operand that leaves the workspace and the
/// jail does not admit. `None` is silence: not file plumbing, an in-tree
/// relative, a templated island, or an explicit host grant.
///
/// `admits` is asked about the path an operand NAMES, never about its
/// spelling: the operand is resolved against a literal `cwd`, then folded
/// ([`crate::lexically_normalize`]). The operand returned is the one the
/// author wrote.
///
/// This reads the words an author wrote, where `${{` opens a template. A
/// command the run has resolved goes to [`file_plumbing_resolved_escape`].
#[must_use]
pub fn file_plumbing_host_escape<'a>(
    program: &str,
    args: &'a [&str],
    cwd: Option<&str>,
    admits: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    argv_escape(program, args, cwd, &admits, Words::Authored)
}

/// [`file_plumbing_host_escape`] for a command the run has resolved. No
/// template is left in such a command, so every operand is judged whatever
/// characters it holds, and `cwd` is a folder name whatever it holds.
///
/// An argv reaches the program as written: nothing expands a word, so one
/// that starts with `~` or `$` is a name under `cwd` like any other.
#[must_use]
pub fn file_plumbing_resolved_escape<'a>(
    program: &str,
    args: &'a [&str],
    cwd: Option<&str>,
    admits: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    argv_escape(program, args, cwd, &admits, Words::Resolved)
}

fn argv_escape<'a>(
    program: &str,
    args: &'a [&str],
    cwd: Option<&str>,
    admits: &impl Fn(&str) -> bool,
    words: Words,
) -> Option<&'a str> {
    file_plumbing_path_operands(program, args)
        .into_iter()
        .find(|operand| leaves_every_grant(operand, cwd, admits, words))
}

/// Does `operand` name a path that leaves the workspace and that `admits`
/// refuses? `admits` receives the path resolved against a literal `cwd`
/// and folded, so every spelling of one path gets one answer. `false` is
/// silence: an in-tree relative, an admitted path, and for the words an
/// author wrote a templated island or an identity that is not statically
/// knowable (a templated cwd).
fn leaves_every_grant(
    operand: &str,
    cwd: Option<&str>,
    admits: &impl Fn(&str) -> bool,
    words: Words,
) -> bool {
    if words.defers(operand) {
        return false;
    }
    let Some(resolved) = resolve_file_operand(operand, cwd, words) else {
        return false;
    };
    path_leaves_workspace(&resolved) && !admits(&crate::lexically_normalize(&resolved))
}

/// One simple-command of an `exec.shell` line (`|` `;` `&` `` ` `` split).
fn shell_segments(line: &str) -> impl Iterator<Item = &str> {
    line.split(['|', ';', '&', '`'])
}

/// Whitespace tokens of one simple-command, the quotes around each one
/// stripped. A segment is cut into words at white space.
fn command_tokens(segment: &str) -> Vec<&str> {
    segment
        .split_whitespace()
        .map(|t| t.trim_matches(|c| c == '"' || c == '\''))
        .filter(|t| !t.is_empty())
        .collect()
}

/// A character `sh -c` expands, substitutes or groups on. One list: the
/// shell-mode floor of the exec runner refuses a line that holds one, and
/// the door of a resolved shell line refuses a file command's operand that
/// holds one ([`file_plumbing_resolved_escape_shell`]).
#[must_use]
pub const fn shell_expands(c: char) -> bool {
    matches!(c, '$' | '`' | '*' | '?' | '[' | '{' | '~' | '(')
}

/// A word of a shell line as `sh` reads it: quotes and backslashes are
/// syntax of the shell, gone from the word the command receives. `None`
/// when the word holds none of them and so reads as written.
fn sh_reading(word: &str) -> Option<String> {
    let syntax = |c: char| matches!(c, '\'' | '"' | '\\');
    word.contains(syntax)
        .then(|| word.chars().filter(|c| !syntax(*c)).collect())
}

/// `line` with its line continuations joined, `None` when it holds none.
/// `sh` removes a backslash and the newline after it before it reads
/// words. The door also joins across a carriage return between the two:
/// that is its own rule, on the strict side, since the line as written
/// is judged as well.
fn continuations_joined(line: &str) -> Option<String> {
    let joined = line.replace("\\\r\n", "").replace("\\\n", "");
    (joined.len() < line.len()).then_some(joined)
}

/// Is `word` the command word of a file command, as written or as the
/// shell reads it ([`sh_reading`])?
fn names_file_command(word: &str) -> bool {
    let names = |word: &str| {
        let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
        FILE_PLUMBING_PROGRAMS.contains(&base)
    };
    names(word) || sh_reading(word).is_some_and(|read| names(&read))
}

/// File-plumbing argv whose path operand is computed (`${{ }}`).
#[must_use]
pub fn file_plumbing_computed_operand(program: &str, args: &[&str]) -> bool {
    file_plumbing_path_operands(program, args)
        .iter()
        .any(|o| o.contains("${{"))
}

/// File-plumbing on an `exec.shell` line whose operand is computed. A
/// line continuation is joined before the line is read, and the line as
/// written is read too.
#[must_use]
pub fn file_plumbing_computed_shell(line: &str) -> bool {
    continuations_joined(line).is_some_and(|joined| computed_on(&joined)) || computed_on(line)
}

/// [`file_plumbing_computed_shell`] for one reading of the line.
fn computed_on(line: &str) -> bool {
    for segment in shell_segments(line) {
        let tokens = command_tokens(segment);
        if tokens.is_empty() || tokens[0].contains("${{") || !names_file_command(tokens[0]) {
            continue;
        }
        if tokens[1..].iter().any(|t| t.contains("${{")) {
            return true;
        }
    }
    false
}

/// Scan a literal `exec.shell` line for file-plumbing + a host path.
///
/// `exec: true` grants any program, not a host-file read. A shell string
/// `cat /etc/passwd` was the remaining confused-deputy after B05 closed
/// the argv form (persona 07 · 2026-08-31). A templated *operand* stays
/// the runtime's; a literal host path next to `${{ }}` elsewhere on the
/// line is still this door (`cat /etc/passwd; echo ${{ x }}`). `admits`
/// is asked about the folded path, as in [`file_plumbing_host_escape`].
///
/// A `shell:` line is read word by word, not parsed as a shell parses it:
/// the gate judges the file commands it recognises there, with the quotes
/// and backslashes of a word removed and a line continuation joined, and
/// what it does not read is left to the OS jail.
///
/// A word is judged as written and as the shell reads it: `sh` removes
/// the quotes and the backslashes of a word before the command receives
/// it, so the door removes them before it folds the path. The command
/// word is read the same way.
///
/// A line continuation is joined before the line is read: `sh` removes a
/// backslash and the newline after it before it cuts words. The joined
/// line is judged first and the line as written after it, and the word
/// returned is the first one either reading refuses, as that reading
/// holds it.
///
/// This reads the line an author wrote. A line the run has resolved goes
/// to [`file_plumbing_resolved_escape_shell`].
#[must_use]
pub fn file_plumbing_host_escape_shell(
    line: &str,
    cwd: Option<&str>,
    admits: impl Fn(&str) -> bool,
) -> Option<String> {
    shell_escape(line, cwd, &admits, Words::Authored)
}

/// [`file_plumbing_host_escape_shell`] for a line the run has resolved. No
/// template is left in such a line, so every command word and every
/// operand is judged whatever characters it holds.
///
/// The shell rewrites a word that holds a character it expands
/// ([`shell_expands`]) before the command receives it, and this door
/// cannot know into what: such an operand is the one returned, wherever
/// it points, and `admits` is not asked.
#[must_use]
pub fn file_plumbing_resolved_escape_shell(
    line: &str,
    cwd: Option<&str>,
    admits: impl Fn(&str) -> bool,
) -> Option<String> {
    shell_escape(line, cwd, &admits, Words::Resolved)
}

/// The one loop of check and of both run forms, over the two readings of
/// a line: with its line continuations joined, then as written.
fn shell_escape(
    line: &str,
    cwd: Option<&str>,
    admits: &impl Fn(&str) -> bool,
    words: Words,
) -> Option<String> {
    let joined = continuations_joined(line);
    joined
        .as_deref()
        .and_then(|joined| reading_escape(joined, cwd, admits, words))
        .or_else(|| reading_escape(line, cwd, admits, words))
        .map(str::to_owned)
}

/// [`shell_escape`] for one reading of the line.
fn reading_escape<'a>(
    line: &'a str,
    cwd: Option<&str>,
    admits: &impl Fn(&str) -> bool,
    words: Words,
) -> Option<&'a str> {
    for segment in shell_segments(line) {
        let tokens = command_tokens(segment);
        if tokens.is_empty() || words.defers(tokens[0]) || !names_file_command(tokens[0]) {
            continue;
        }
        for operand in &tokens[1..] {
            if operand.starts_with('-') && *operand != "-" {
                continue;
            }
            if words == Words::Resolved && operand.contains(shell_expands) {
                return Some(*operand);
            }
            let leaves = |word: &str| leaves_every_grant(word, cwd, admits, words);
            if leaves(operand) || sh_reading(operand).is_some_and(|read| leaves(&read)) {
                return Some(*operand);
            }
        }
    }
    None
}

/// Resolve a file-plumbing operand against a literal cwd. `None` = the
/// identity is not statically knowable (a templated cwd, in the words an
/// author wrote).
///
/// An absolute operand is its own identity. So is a home form (`~`, `$`)
/// in the words an author wrote: it names a home, never a place under
/// `cwd`. In a resolved command such a word is a name under `cwd`: an argv
/// expands nothing, and a shell line never brings one here.
fn resolve_file_operand(path: &str, cwd: Option<&str>, words: Words) -> Option<String> {
    let home_form = words == Words::Authored && path.starts_with(['~', '$']);
    if path.starts_with('/') || home_form {
        return Some(path.to_owned());
    }
    match cwd {
        None => Some(path.to_owned()),
        Some(c) if words.defers(c) => None,
        Some(c) if c == "." || c == "./" => Some(path.to_owned()),
        Some(c) => Some(format!("{}/{path}", c.trim_end_matches('/'))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_plumbing_host_passwd_is_an_escape() {
        let args = ["/etc/passwd"];
        let hit = file_plumbing_host_escape("cat", &args, None, |_| false);
        assert_eq!(hit, Some("/etc/passwd"));
        let granted = file_plumbing_host_escape("cat", &args, None, |p| p == "/etc/passwd");
        assert_eq!(
            granted, None,
            "an explicit host grant is the operator's act"
        );
    }

    #[test]
    fn a_cwd_readme_is_not_this_door() {
        let args = ["README.md"];
        assert_eq!(
            file_plumbing_host_escape("cat", &args, None, |_| false),
            None,
            "in-tree relative stays the runtime jail's"
        );
        assert_eq!(
            file_plumbing_host_escape("cat", &["./README.md"], None, |_| false),
            None
        );
    }

    #[test]
    fn basename_cat_is_still_file_plumbing() {
        let args = ["/etc/passwd"];
        assert_eq!(
            file_plumbing_host_escape("/usr/bin/cat", &args, None, |_| false),
            Some("/etc/passwd")
        );
    }

    #[test]
    fn shell_cat_passwd_is_an_escape() {
        assert_eq!(
            file_plumbing_host_escape_shell("cat /etc/passwd", None, |_| false).as_deref(),
            Some("/etc/passwd")
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat /etc/passwd", None, |p| p == "/etc/passwd"),
            None,
            "an explicit host grant is the operator's act"
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat README.md", None, |_| false),
            None
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat ${{ inputs.pth }}", None, |_| false),
            None,
            "host-escape stays silent on a computed operand"
        );
        assert!(file_plumbing_computed_shell("cat ${{ inputs.pth }}"));
        assert!(file_plumbing_computed_operand(
            "cat",
            &["${{ inputs.pth }}"]
        ));
        assert!(!file_plumbing_computed_operand(
            "echo",
            &["${{ inputs.pth }}"]
        ));
        assert!(!file_plumbing_computed_shell("cat README.md"));
        assert!(
            !file_plumbing_computed_shell("cat README.md; echo ${{ inputs.x }}"),
            "a template on a later simple-command is not cat's operand"
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat README.md; echo /etc/passwd", None, |_| false),
            None,
            "echo is not file-plumbing; cat's operand stays in-tree"
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat /etc/passwd; echo ${{ inputs.x }}", None, |_| {
                false
            })
            .as_deref(),
            Some("/etc/passwd"),
            "a literal host path is this door even when the line also templates"
        );
    }

    /// What `admits` is handed for each operand of an argv, in order.
    fn judged_argv(args: &[&str], cwd: Option<&str>) -> Vec<String> {
        let seen = std::cell::RefCell::new(Vec::new());
        let hit = file_plumbing_host_escape("cat", args, cwd, |p| {
            seen.borrow_mut().push(p.to_owned());
            true
        });
        assert_eq!(hit, None, "an admitted operand is no escape");
        seen.into_inner()
    }

    /// The same for an `exec.shell` line.
    fn judged_shell(line: &str, cwd: Option<&str>) -> Vec<String> {
        let seen = std::cell::RefCell::new(Vec::new());
        let hit = file_plumbing_host_escape_shell(line, cwd, |p| {
            seen.borrow_mut().push(p.to_owned());
            true
        });
        assert_eq!(hit, None, "an admitted operand is no escape");
        seen.into_inner()
    }

    /// A path operand is folded before it is judged: `admits` receives the
    /// path the operand names, never the way it is spelled.
    #[test]
    fn a_path_operand_is_folded_before_it_is_judged() {
        // (operand, cwd, what `admits` receives)
        let rows: &[(&str, Option<&str>, &str)] = &[
            ("/srv/data/../other/notes.txt", None, "/srv/other/notes.txt"),
            ("/srv/data/sub/../notes.txt", None, "/srv/data/notes.txt"),
            ("/srv/data/./notes.txt", None, "/srv/data/notes.txt"),
            ("/srv//data/notes.txt", None, "/srv/data/notes.txt"),
            ("/srv/data/notes.txt", None, "/srv/data/notes.txt"),
            ("data/../../x", None, "../x"),
            ("./a/../../x", None, "../x"),
            ("data/../../x", Some("/srv/ws"), "/srv/x"),
            ("./a/../../x", Some("/srv/ws"), "/srv/x"),
            ("data/notes.txt", Some("/srv/ws/"), "/srv/ws/data/notes.txt"),
        ];
        for (operand, cwd, folded) in rows {
            assert_eq!(
                judged_argv(&[operand], *cwd),
                vec![(*folded).to_owned()],
                "argv operand {operand:?} under cwd {cwd:?}"
            );
            assert_eq!(
                judged_shell(&format!("cat {operand}"), *cwd),
                vec![(*folded).to_owned()],
                "shell operand {operand:?} under cwd {cwd:?}"
            );
        }
        // Every operand of one command is folded, each on its own.
        assert_eq!(
            judged_argv(&["/srv/a/../b", "/srv/c/./d"], None),
            vec!["/srv/b".to_owned(), "/srv/c/d".to_owned()]
        );
        assert_eq!(
            judged_shell("cp /srv/a/../b /srv/c/./d", None),
            vec!["/srv/b".to_owned(), "/srv/c/d".to_owned()]
        );
    }

    /// A grant judges the folded operand: the matcher is asked about the
    /// path the operand names.
    #[test]
    fn a_grant_judges_the_path_an_operand_names() {
        let grant = "/srv/data/**";
        let admits = |p: &str| crate::glob_admits(grant, p);
        // (operand, the grant admits it)
        let rows: &[(&str, bool)] = &[
            ("/srv/data/notes.txt", true),
            ("/srv/data/sub/../notes.txt", true),
            ("/srv/data/../other/notes.txt", false),
            ("/srv/data/sub/../../other/notes.txt", false),
            ("/srv/data/..", false),
            ("/srv/other/../data/notes.txt", true),
        ];
        for (operand, admitted) in rows {
            let refused = (!admitted).then_some(*operand);
            assert_eq!(
                file_plumbing_host_escape("cat", &[operand], None, admits),
                refused,
                "argv operand {operand:?}"
            );
            assert_eq!(
                file_plumbing_host_escape_shell(&format!("tee {operand}"), None, admits).as_deref(),
                refused,
                "shell operand {operand:?}"
            );
        }
        // A relative operand is resolved against an absolute cwd, then folded.
        let ws = "/srv/ws/data/**";
        let in_ws = |p: &str| crate::glob_admits(ws, p);
        for operand in ["data/../../x", "./data/../../x"] {
            assert_eq!(
                file_plumbing_host_escape("cat", &[operand], Some("/srv/ws"), in_ws),
                Some(operand)
            );
            assert_eq!(
                file_plumbing_host_escape_shell(&format!("cat {operand}"), Some("/srv/ws"), in_ws)
                    .as_deref(),
                Some(operand)
            );
        }
        assert_eq!(
            file_plumbing_host_escape("cat", &["data/sub/../x"], Some("/srv/ws"), in_ws),
            None,
            "an operand that folds inside the grant is admitted"
        );
        // The same under an entry of one level and under an exact entry:
        // the entry is asked about the folded path, whatever the spelling.
        for grant in ["/srv/data/*", "/srv/data/notes.txt"] {
            let one = |p: &str| crate::glob_admits(grant, p);
            assert_eq!(
                file_plumbing_host_escape("cat", &["/srv/data/sub/../notes.txt"], None, one),
                None,
                "under {grant:?}"
            );
            assert_eq!(
                file_plumbing_host_escape("cat", &["/srv/data/sub/notes.txt"], None, one),
                Some("/srv/data/sub/notes.txt"),
                "under {grant:?}"
            );
        }
    }

    #[test]
    fn flags_and_stdin_are_not_paths() {
        assert!(file_plumbing_path_operands("cat", &["-n", "-"]).is_empty());
        assert_eq!(
            file_plumbing_path_operands("cat", &["-n", "--", "/etc/passwd"]),
            vec!["/etc/passwd"]
        );
        assert!(file_plumbing_path_operands("echo", &["/etc/passwd"]).is_empty());
    }

    #[test]
    fn a_relative_climb_leaves_the_workspace() {
        assert!(path_leaves_workspace("../secret"));
        assert!(path_leaves_workspace("/etc/passwd"));
        assert!(!path_leaves_workspace("README.md"));
        assert!(!path_leaves_workspace("a/../b"));
        let args = ["../secret"];
        assert_eq!(
            file_plumbing_host_escape("cat", &args, None, |_| false),
            Some("../secret")
        );
    }

    #[test]
    fn after_the_double_dash_a_flag_shaped_word_is_an_operand() {
        assert_eq!(
            file_plumbing_path_operands("cat", &["--", "-n"]),
            vec!["-n"]
        );
        assert_eq!(
            file_plumbing_path_operands("cat", &["--", "--", "-"]),
            vec!["--"],
            "the second `--` is an operand; `-` is stdin on either side"
        );
    }

    #[test]
    fn every_escape_prefix_is_its_own_door() {
        assert!(path_leaves_workspace("/etc/passwd"), "absolute");
        assert!(path_leaves_workspace("\\host\\share"), "windows root");
        assert!(path_leaves_workspace("~/.ssh/id_rsa"), "home tilde");
        assert!(path_leaves_workspace("$HOME/.netrc"), "bare $HOME");
        assert!(path_leaves_workspace("${HOME}/.netrc"), "braced home var");
    }

    #[test]
    fn a_dot_or_empty_segment_is_not_a_step_down() {
        assert!(path_leaves_workspace("./../secret"));
        assert!(path_leaves_workspace("a//../../secret"));
        assert!(!path_leaves_workspace("./a/../b"));
    }

    #[test]
    fn quotes_are_stripped_before_a_shell_operand_is_judged() {
        assert_eq!(
            file_plumbing_host_escape_shell("cat \"/etc/passwd\"", None, |_| false).as_deref(),
            Some("/etc/passwd")
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat '/etc/passwd'", None, |_| false).as_deref(),
            Some("/etc/passwd")
        );
    }

    #[test]
    fn an_empty_simple_command_is_skipped_by_both_shell_scanners() {
        assert!(!file_plumbing_computed_shell("echo hi |"));
        assert!(file_plumbing_computed_shell("| cat ${{ inputs.p }}"));
        assert_eq!(
            file_plumbing_host_escape_shell("| cat /etc/passwd", None, |_| false).as_deref(),
            Some("/etc/passwd")
        );
        assert_eq!(
            file_plumbing_host_escape_shell("cat README.md |", None, |_| false),
            None
        );
    }

    #[test]
    fn a_flag_is_not_a_shell_operand_under_an_absolute_cwd() {
        assert_eq!(
            file_plumbing_host_escape_shell("tail -n /var/log/syslog", Some("/srv/app"), |_| false)
                .as_deref(),
            Some("/var/log/syslog")
        );
    }

    /// The words an author wrote may hold a template, which the run
    /// resolves: such a word is not judged. A command the run has resolved
    /// holds none, so every word is judged whatever characters it holds.
    #[test]
    fn a_resolved_command_has_no_template_left_to_wait_for() {
        let grant = "/srv/data/**";
        let admits = |p: &str| crate::glob_admits(grant, p);
        // (operand, the grant admits the path it names)
        let rows: &[(&str, bool)] = &[
            ("/srv/data/${{x/notes.txt", true),
            ("/srv/data/${{x/../../other/notes.txt", false),
            ("/srv/other/${{ x }}", false),
        ];
        for (operand, admitted) in rows {
            let refused = (!admitted).then_some(*operand);
            assert_eq!(
                file_plumbing_resolved_escape("cat", &[operand], None, admits),
                refused,
                "resolved argv {operand:?}"
            );
            assert_eq!(
                file_plumbing_host_escape("cat", &[operand], None, admits),
                None,
                "authored argv {operand:?}"
            );
        }
        // A shell line: the operand, then the command word.
        for (line, operand) in [
            ("cat /srv/other/${{x", "/srv/other/${{x"),
            ("/opt/${{x/cat /srv/other/notes.txt", "/srv/other/notes.txt"),
        ] {
            assert_eq!(
                file_plumbing_resolved_escape_shell(line, None, admits).as_deref(),
                Some(operand),
                "resolved line {line:?}"
            );
            assert_eq!(
                file_plumbing_host_escape_shell(line, None, admits),
                None,
                "authored line {line:?}"
            );
        }
        // A cwd is a folder name whatever it holds.
        let in_ws = |p: &str| crate::glob_admits("/srv/ws/**", p);
        assert_eq!(
            file_plumbing_resolved_escape("cat", &["../../x"], Some("/srv/ws/${{d"), in_ws),
            Some("../../x")
        );
        assert_eq!(
            file_plumbing_resolved_escape("cat", &["../x"], Some("/srv/ws/${{d"), in_ws),
            None
        );
        assert_eq!(
            file_plumbing_host_escape("cat", &["../../x"], Some("/srv/ws/${{d"), in_ws),
            None
        );
        assert_eq!(
            resolve_file_operand("notes.md", Some("${{d"), Words::Resolved).as_deref(),
            Some("${{d/notes.md")
        );
    }

    /// A word that starts with `~` or `$`, three readings. The words an
    /// author wrote: a home, whatever the cwd. A resolved argv: a name under
    /// the cwd, since nothing expands it. A resolved shell line: refused,
    /// whatever the grants, since the shell rewrites it.
    #[test]
    fn a_resolved_command_reads_a_home_form_by_its_form() {
        // (operand, cwd, what `admits` is asked in a resolved argv)
        let rows: &[(&str, Option<&str>, &str)] = &[
            ("~/x", None, "./~/x"),
            ("$HOME/x", None, "./$HOME/x"),
            ("~/x", Some("/srv/ws"), "/srv/ws/~/x"),
            ("$HOME/x", Some("/srv/ws/"), "/srv/ws/$HOME/x"),
            ("$X/../../y", Some("/srv/ws"), "/srv/y"),
        ];
        for (operand, cwd, asked) in rows {
            let seen = std::cell::RefCell::new(Vec::new());
            let args = [*operand];
            let hit = file_plumbing_resolved_escape("cat", &args, *cwd, |p| {
                seen.borrow_mut().push(p.to_owned());
                true
            });
            assert_eq!(hit, None, "argv {operand:?} under cwd {cwd:?}");
            assert_eq!(seen.into_inner(), vec![(*asked).to_owned()], "{operand:?}");
            let line = format!("cat {operand}");
            assert_eq!(
                file_plumbing_resolved_escape_shell(&line, *cwd, |_| true).as_deref(),
                Some(*operand),
                "shell {line:?} under cwd {cwd:?}"
            );
        }
        // Under a relative cwd the name stays inside the tree: not this door.
        assert_eq!(
            file_plumbing_resolved_escape("cat", &["~/x"], Some("sub"), |_| false),
            None
        );
        // The words an author wrote keep the home form, with or without a cwd.
        for cwd in [None, Some("/srv/ws")] {
            assert_eq!(judged_argv(&["~/x"], cwd), vec!["./~/x".to_owned()]);
            assert_eq!(judged_shell("cat ~/x", cwd), vec!["./~/x".to_owned()]);
        }
        assert_eq!(
            resolve_file_operand("~/x", Some("/srv/app"), Words::Resolved).as_deref(),
            Some("/srv/app/~/x")
        );
        // On a shell line the place of the character in the word does not
        // matter (`a_resolved_shell_word_the_shell_expands_is_refused_wherever_it_points`).
        assert_eq!(
            file_plumbing_resolved_escape_shell("cat /srv/data/a~b", None, |_| true).as_deref(),
            Some("/srv/data/a~b")
        );
    }

    /// On a shell line a word is judged as written and as the shell reads
    /// it, its quotes and backslashes gone, and the command word is read the
    /// same way: `admits` is asked about the path the command receives. The
    /// word returned is the one written.
    #[test]
    fn a_shell_word_is_judged_as_the_shell_reads_it() {
        // (line, what `admits` is asked, in order)
        let rows: &[(&str, &[&str])] = &[
            ("cat a/'..'/'..'/x", &["../x"]),
            ("cat a/\"..\"/\"..\"/x", &["../x"]),
            ("cat a/.\\./.\\./x", &["../x"]),
            (
                "cat /srv/data/'..'/other/notes.txt",
                &["/srv/data/'..'/other/notes.txt", "/srv/other/notes.txt"],
            ),
            (
                "cat /srv/data/.\\./other/notes.txt",
                &["/srv/data/.\\./other/notes.txt", "/srv/other/notes.txt"],
            ),
            ("c'a't /srv/other/notes.txt", &["/srv/other/notes.txt"]),
            ("c\\at /srv/other/notes.txt", &["/srv/other/notes.txt"]),
            ("cat \"/srv/data/notes.txt\"", &["/srv/data/notes.txt"]),
        ];
        for (line, asked) in rows {
            assert_eq!(judged_shell(line, None), *asked, "authored {line}");
            let seen = std::cell::RefCell::new(Vec::new());
            let hit = file_plumbing_resolved_escape_shell(line, None, |p| {
                seen.borrow_mut().push(p.to_owned());
                true
            });
            assert_eq!(hit, None, "resolved {line}");
            assert_eq!(seen.into_inner(), *asked, "resolved {line}");
        }
        let in_data = |p: &str| crate::glob_admits("/srv/data/**", p);
        for (line, word) in [
            ("cat a/'..'/'..'/x", "a/'..'/'..'/x"),
            ("cat a/.\\./.\\./x", "a/.\\./.\\./x"),
            (
                "cat /srv/data/\"..\"/other/notes.txt",
                "/srv/data/\"..\"/other/notes.txt",
            ),
            ("c'a't /srv/other/notes.txt", "/srv/other/notes.txt"),
        ] {
            assert_eq!(
                file_plumbing_host_escape_shell(line, None, in_data).as_deref(),
                Some(word),
                "authored {line}"
            );
            assert_eq!(
                file_plumbing_resolved_escape_shell(line, None, in_data).as_deref(),
                Some(word),
                "resolved {line}"
            );
        }
    }

    /// A quoted name that holds a space is admitted where it was before.
    /// The rows pin what the grants are asked about for such a name.
    #[test]
    fn a_quoted_name_with_a_space_keeps_its_verdict() {
        assert_eq!(
            judged_shell("cat 'my file.txt'", None),
            Vec::<String>::new()
        );
        assert_eq!(
            judged_shell("cat '/srv/data/my file.txt'", None),
            vec!["/srv/data/my".to_owned()]
        );
    }

    /// A line continuation is joined before the line is read: a backslash
    /// and the newline after it are gone when the shell cuts its words. The
    /// joined line is judged first, and the word returned is the one it
    /// holds. The line as written is judged after it, so a command
    /// continued over two lines keeps the verdict it had.
    #[test]
    fn a_line_continuation_is_joined_before_the_line_is_read() {
        let in_data = |p: &str| crate::glob_admits("/srv/data/**", p);
        let rows: &[(&str, Option<&str>)] = &[
            ("cat a/..\\\n/../x", Some("a/../../x")),
            ("cat a/.\\\n./.\\\n./x", Some("a/../../x")),
            ("cat a/.\\\r\n./.\\\r\n./x", Some("a/../../x")),
            (
                "cat /srv/data/sub/..\\\n/../other/notes.txt",
                Some("/srv/data/sub/../../other/notes.txt"),
            ),
            (
                "cat /srv/data/sub/.\\\n./.\\\n./other/notes.txt",
                Some("/srv/data/sub/../../other/notes.txt"),
            ),
            ("cat \\\n/srv/other/notes.txt", Some("/srv/other/notes.txt")),
            ("c\\\nat /srv/other/notes.txt", Some("/srv/other/notes.txt")),
            (
                "echo a; c\\\nat /srv/other/notes.txt",
                Some("/srv/other/notes.txt"),
            ),
            // The verdict it had: the line as written holds a lone
            // backslash, a word the grants are asked about.
            ("cat a.txt \\\nb.txt", Some("\\")),
            ("cat /srv/data/a.txt \\\n/srv/data/b.txt", Some("\\")),
            ("cat /srv/data/sub/.\\\n./notes.txt", None),
            ("cat /srv/data/a.txt\\\n", None),
            ("echo a \\\nb", None),
        ];
        let mut wrong: Vec<String> = Vec::new();
        for (line, expected) in rows {
            let authored = file_plumbing_host_escape_shell(line, None, in_data);
            let resolved = file_plumbing_resolved_escape_shell(line, None, in_data);
            let expected = expected.map(str::to_owned);
            if authored != expected || resolved != expected {
                wrong.push(format!(
                    "{line:?}: expected {expected:?}, authored {authored:?}, resolved {resolved:?}"
                ));
            }
        }
        // A file command whose computed operand follows a continuation is
        // one command for the computed reading too.
        for (line, computed) in [
            ("c\\\nat ${{ inputs.p }}", true),
            ("cat \\\n${{ inputs.p }}", true),
            ("echo \\\n${{ inputs.p }}", false),
        ] {
            if file_plumbing_computed_shell(line) != computed {
                wrong.push(format!("{line:?}: computed expected {computed}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// On a resolved shell line a file command's operand that holds a
    /// character the shell expands is refused wherever it points, and
    /// `admits` is not asked: absolute, under a `cwd:`, or inside the tree.
    /// The same word in an argv is a name.
    #[test]
    fn a_resolved_shell_word_the_shell_expands_is_refused_wherever_it_points() {
        // (operand, cwd)
        let rows: &[(&str, Option<&str>)] = &[
            ("/srv/data/$X/notes.txt", None),
            ("/srv/data/a*.txt", None),
            ("/srv/data/a?.txt", None),
            ("/srv/data/{a,b}.txt", None),
            ("/srv/data/a~b", None),
            ("sub/$X/notes.txt", Some("/srv/ws")),
            ("sub/$X/notes.txt", None),
        ];
        for (operand, cwd) in rows {
            let line = format!("cat {operand}");
            let asked = std::cell::Cell::new(false);
            let hit = file_plumbing_resolved_escape_shell(&line, *cwd, |_| {
                asked.set(true);
                true
            });
            assert_eq!(
                hit.as_deref(),
                Some(*operand),
                "shell {line:?} under cwd {cwd:?}"
            );
            assert!(!asked.get(), "{line:?}: the grants are not asked");
            let args = [*operand];
            assert_eq!(
                file_plumbing_resolved_escape("cat", &args, *cwd, |_| true),
                None,
                "argv {operand:?} under cwd {cwd:?}"
            );
        }
    }

    #[test]
    fn an_operand_resolves_against_its_cwd_exactly_once() {
        let cwd = Some("/srv/app");
        assert_eq!(
            resolve_file_operand("/etc/passwd", cwd, Words::Authored).as_deref(),
            Some("/etc/passwd"),
            "an absolute operand ignores the cwd"
        );
        assert_eq!(
            resolve_file_operand("~/.ssh/id_rsa", cwd, Words::Authored).as_deref(),
            Some("~/.ssh/id_rsa"),
            "so does a home-relative one"
        );
        assert_eq!(
            resolve_file_operand("$HOME/.netrc", cwd, Words::Authored).as_deref(),
            Some("$HOME/.netrc"),
            "and an environment-rooted one"
        );
        assert_eq!(
            resolve_file_operand("notes.md", cwd, Words::Authored).as_deref(),
            Some("/srv/app/notes.md")
        );
        assert_eq!(
            resolve_file_operand("notes.md", Some("/srv/app/"), Words::Authored).as_deref(),
            Some("/srv/app/notes.md"),
            "a trailing slash is a spelling, not a second separator"
        );
        assert_eq!(
            resolve_file_operand("notes.md", None, Words::Authored).as_deref(),
            Some("notes.md"),
            "no cwd declared: the operand is its own identity"
        );
        assert_eq!(
            resolve_file_operand("notes.md", Some("."), Words::Authored).as_deref(),
            Some("notes.md")
        );
        assert_eq!(
            resolve_file_operand("notes.md", Some("./"), Words::Authored).as_deref(),
            Some("notes.md")
        );
        assert_eq!(
            resolve_file_operand("notes.md", Some("${{ inputs.dir }}"), Words::Authored),
            None,
            "a templated cwd has no statically knowable identity"
        );
    }
}
