// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A literal `mkdir` on a write grant's folder — a check HINT, two rules.
//!
//! - `folder-grant/001`: `mkdir out` or `mkdir -p out` under
//!   `permits.fs.write: ["out"]`, no other grant names the folder `out`, and
//!   `out` is at no project path, in any letter case or Unicode form.
//!   A grant written without a trailing `/`, without `*` and holding no other
//!   grant does not say that it names a folder, so the folder is not made
//!   before the command starts. Written `out/` (or `out/**`), the grant names
//!   the folder: the engine makes it before the command starts, and the jail
//!   holds it. A tool that must create the folder itself is granted the folder
//!   that holds it.
//! - `folder-grant/002`, where the engine makes folders (Linux and macOS):
//!   `mkdir out` without `-p` under a grant that names the folder `out`
//!   (`out/`, `out/**`, `out` holding another grant), at no project path in any
//!   letter case or Unicode form. The
//!   engine makes `out` before the command runs, unless a link stands above
//!   it, which the check cannot see; a plain `mkdir` then stops at "File
//!   exists": drop it, or use `mkdir -p`.
//!
//! Only grants under the run root are judged: relative, without `~` and not
//! climbing out with `..`. A computed operand, a computed `cwd:`, a `mkdir`
//! reached by a path and an operand after a `cd` in the same shell line stay
//! silent. Advisory (`is_clean` ignores both).

use nika_cap::lexically_normalize;
use nika_schema::raw::{RawAction, RawWorkflow};
use nika_schema::types::project::{FILE_NAMES, MCP_STATE_FILES};

use crate::exec_read_path::Site;

/// Stable rule id of the folder spelling (`nika explain` teaches the same token).
pub const RULE: &str = "folder-grant/001";

/// Stable rule id of a plain `mkdir` on a folder the engine makes.
pub const PLAIN_MKDIR_RULE: &str = "folder-grant/002";

/// Scan `exec:` tasks for a literal `mkdir` operand on a write grant's folder:
/// a bare grant ([`RULE`]), or a folder the engine makes reached by a `mkdir`
/// without `-p` ([`PLAIN_MKDIR_RULE`]).
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<Site> {
    let grants: Vec<&str> = (wf.permits.as_ref())
        .and_then(|permits| permits.value.fs.as_ref())
        .map(|fs| {
            (fs.write.iter().map(String::as_str))
                .filter(|g| in_root(g))
                .collect()
        })
        .unwrap_or_default();
    if grants.is_empty() {
        return Vec::new();
    }
    let roots: Vec<String> = grants.iter().map(|grant| literal_root(grant)).collect();
    let mut bare = Vec::new();
    let mut made = Vec::new();
    for (grant, root) in grants.iter().zip(&roots) {
        let holds = roots
            .iter()
            .any(|other| other.starts_with(&format!("{root}/")));
        if grant.contains('*') || folder_intent(grant) || holds {
            if root != "." && !at_a_project_path(root) {
                made.push(root.clone());
            }
        } else {
            bare.push((root.clone(), *grant));
        }
    }
    // Another grant names the same folder, or the grant is at a project path: no
    // spelling of it is a folder the engine makes.
    bare.retain(|(root, _)| !made.contains(root) && !at_a_project_path(root));
    let walks = cfg!(any(target_os = "linux", target_os = "macos"));
    let mut out = Vec::new();
    for task in &wf.tasks {
        let RawAction::Exec(exec) = &task.value.action else {
            continue;
        };
        let cwd = exec.cwd.as_ref().map(|c| c.value.as_str());
        if cwd.is_some_and(|c| c.contains("${{")) {
            continue;
        }
        for (operand, parents) in crate::native_first::mkdir_operands(&exec.command) {
            if operand.contains("${{") {
                continue;
            }
            let folded = lexically_normalize(&joined(cwd, &operand));
            let id = task.value.id.value.clone();
            if let Some((_, grant)) = bare.iter().find(|(root, _)| *root == folded) {
                out.push((id, RULE, spelling_advice(&operand, grant, &folded)));
            } else if walks && !parents && made.contains(&folded) {
                out.push((
                    id,
                    PLAIN_MKDIR_RULE,
                    format!(
                        "the engine makes `{operand}` before the command runs, unless a link \
                         stands above it; drop this mkdir or use `mkdir -p`"
                    ),
                ));
            }
        }
    }
    out
}

/// The advice of [`RULE`]: write the grant as a folder, or grant the folder
/// that holds it for a tool that must create the folder itself.
fn spelling_advice(operand: &str, grant: &str, folded: &str) -> String {
    let holder = folded
        .strip_prefix("./")
        .and_then(|inner| inner.rsplit_once('/'))
        .map_or_else(|| "./".to_owned(), |(parent, _)| format!("{parent}/"));
    format!(
        "`mkdir` makes the folder `{operand}`, granted for writing as `{grant}`, which does \
         not say it names a folder: write `{grant}/` in `permits.fs.write`, and the folder \
         is made before the command starts. For a tool that must create the folder itself, \
         grant the folder that holds it (`{holder}`) instead"
    )
}

/// A grant under the run root: relative, without `~`, not computed, and not
/// climbing out of the root with `..`.
fn in_root(grant: &str) -> bool {
    !grant.starts_with('/')
        && !grant.starts_with('~')
        && !grant.starts_with('$')
        && !grant.contains("${{")
        && !lexically_normalize(grant).starts_with("..")
}

/// Whether the folded `folder` is at or under a project path (`nika.yaml`,
/// `.nika`), where the engine makes nothing, in any letter case, Unicode
/// included: the rule of the shared vocabulary's `is_project_file_name`.
fn at_a_project_path(folder: &str) -> bool {
    let names: Vec<&str> = (FILE_NAMES.iter().copied())
        .chain(
            MCP_STATE_FILES
                .iter()
                .filter_map(|file| file.split_once('/').map(|(top, _)| top)),
        )
        .collect();
    folder.split('/').any(|component| {
        let lowered: String = (component.chars())
            .flat_map(char::to_lowercase)
            .map(|c| if c == '\u{17F}' { 's' } else { c })
            .collect();
        names.contains(&lowered.as_str())
    })
}

/// Whether `grant` is written as a folder: a trailing `/`, or a last
/// component `.` or `..`.
fn folder_intent(grant: &str) -> bool {
    grant.ends_with('/') || matches!(grant.rsplit('/').next(), Some("." | ".."))
}

/// The folder part of `grant` before its first `*` component, folded (`./`
/// rooted, as [`lexically_normalize`] spells it).
fn literal_root(grant: &str) -> String {
    let literal: Vec<&str> = grant
        .split('/')
        .take_while(|component| !component.contains('*'))
        .collect();
    lexically_normalize(&literal.join("/"))
}

/// `operand` as seen from the run root: under the literal `cwd`, if any.
fn joined(cwd: Option<&str>, operand: &str) -> String {
    match cwd {
        Some(cwd) if !operand.starts_with('/') && !operand.starts_with('~') => {
            format!("{}/{operand}", cwd.trim_end_matches('/'))
        }
        _ => operand.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn sites_of(yaml: &str) -> Vec<Site> {
        let parsed = parse(yaml, FileId::new(0), ParseMode::Strict);
        assert!(parsed.is_ok(), "fixture must parse: {yaml}");
        parsed.map(|wf| scan(&wf)).unwrap_or_default()
    }

    /// An argv lives in `command:`, a shell line in `shell:`.
    fn mkdir_yaml(write: &str, command: &str) -> String {
        let field = if command.starts_with('[') {
            "command"
        } else {
            "shell"
        };
        format!(
            "nika: t\npermits:\n  exec: [\"mkdir\", \"cp\"]\n  fs: {{ write: [{write}] }}\n\
             tasks:\n  t:\n    exec: {{ {field}: {command} }}\n"
        )
    }

    #[test]
    fn a_mkdir_on_a_bare_grant_names_the_folder_spelling() {
        for (write, command, operand, holder) in [
            ("\"out\"", "[\"mkdir\", \"out\"]", "out", "./"),
            ("\"out\"", "[\"mkdir\", \"-p\", \"out\"]", "out", "./"),
            (
                "\"./out\"",
                "[\"mkdir\", \"-m\", \"755\", \"out\"]",
                "out",
                "./",
            ),
            ("\"out\"", "\"mkdir -p ./out && cp a out/a\"", "./out", "./"),
            (
                "\"build/out\"",
                "[\"mkdir\", \"--\", \"build/out\"]",
                "build/out",
                "build/",
            ),
        ] {
            let sites = sites_of(&mkdir_yaml(write, command));
            assert_eq!(sites.len(), 1, "{command}: {sites:?}");
            let (task, rule, advice) = &sites[0];
            assert_eq!((task.as_str(), *rule), ("t", RULE), "{command}");
            let grant = write.trim_matches('"');
            assert_eq!(
                advice,
                &format!(
                    "`mkdir` makes the folder `{operand}`, granted for writing as `{grant}`, \
                     which does not say it names a folder: write `{grant}/` in \
                     `permits.fs.write`, and the folder is made before the command starts. \
                     For a tool that must create the folder itself, grant the folder that \
                     holds it (`{holder}`) instead"
                ),
                "{command}"
            );
        }
    }

    #[test]
    fn a_folder_grant_or_another_path_stays_silent() {
        for (write, command) in [
            ("\"out/\"", "[\"mkdir\", \"-p\", \"out\"]"),
            ("\"out/**\"", "[\"mkdir\", \"-p\", \"out\"]"),
            ("\"out\"", "[\"mkdir\", \"other\"]"),
            ("\"out\"", "[\"mkdir\", \"out/sub\"]"),
            ("\"out\"", "[\"cp\", \"a\", \"out\"]"),
            ("\"out\"", "[\"./mkdir\", \"out\"]"),
            ("\"out\"", "[\"mkdir\", \"-m\", \"out\", \"x\"]"),
        ] {
            let sites = sites_of(&mkdir_yaml(write, command));
            assert!(sites.is_empty(), "{write} · {command}: {sites:?}");
        }
    }

    /// A list of grants, as `fs.write` holds them, in YAML.
    fn writes(list: &[&str]) -> String {
        (list.iter())
            .map(|grant| format!("\"{grant}\""))
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[test]
    fn no_folder_spelling_hint_for_a_folder_grant_outside_the_root_or_another_operand() {
        for (list, command) in [
            (
                &["out", "out/report.json"][..],
                "[\"mkdir\", \"-p\", \"out\"]",
            ),
            (&["/abs/out"], "[\"mkdir\", \"-p\", \"/abs/out\"]"),
            (&["~/out"], "[\"mkdir\", \"-p\", \"~/out\"]"),
            (&["../out"], "[\"mkdir\", \"-p\", \"../out\"]"),
            (&["755"], "[\"mkdir\", \"-pm\", \"755\", \"out\"]"),
            (&["out"], "\"cd sub && mkdir -p out\""),
        ] {
            let sites = sites_of(&mkdir_yaml(&writes(list), command));
            assert!(sites.is_empty(), "{list:?} · {command}: {sites:?}");
        }
    }

    #[test]
    fn a_plain_mkdir_on_a_folder_the_engine_makes_says_to_drop_it() {
        for (list, command, operand) in [
            (&["out/"][..], "[\"mkdir\", \"out\"]", "out"),
            (&["out/**"], "[\"mkdir\", \"./out\"]", "./out"),
            (&["out", "out/report.json"], "[\"mkdir\", \"out\"]", "out"),
            (
                &["build/out/"],
                "\"mkdir build/out && cp a build/out/a\"",
                "build/out",
            ),
            (&["out", "out/"], "[\"mkdir\", \"out\"]", "out"),
        ] {
            let sites = sites_of(&mkdir_yaml(&writes(list), command));
            assert_eq!(sites.len(), 1, "{list:?} · {command}: {sites:?}");
            let (task, rule, advice) = &sites[0];
            assert_eq!(
                (task.as_str(), *rule),
                ("t", "folder-grant/002"),
                "{command}"
            );
            assert_eq!(
                advice,
                &format!(
                    "the engine makes `{operand}` before the command runs, unless a link \
                     stands above it; drop this mkdir or use `mkdir -p`"
                ),
                "{command}"
            );
        }
        for (list, command) in [
            (&["out/"][..], "[\"mkdir\", \"-p\", \"out\"]"),
            (&["out/**"], "[\"mkdir\", \"--parents\", \"out\"]"),
            (&["out/"], "[\"mkdir\", \"--parent\", \"out\"]"),
            (&["out/"], "[\"mkdir\", \"-vp\", \"out\"]"),
            (&[".nika/cache/"], "[\"mkdir\", \".nika/cache\"]"),
            (&["sub/nika.yaml/x/"], "[\"mkdir\", \"sub/nika.yaml/x\"]"),
        ] {
            let sites = sites_of(&mkdir_yaml(&writes(list), command));
            assert!(sites.is_empty(), "{list:?} · {command}: {sites:?}");
        }
    }

    /// Another grant of the same folder names it: the engine makes it, so a
    /// `mkdir -p` on it needs no other spelling.
    #[test]
    fn a_bare_grant_beside_a_folder_grant_of_the_same_folder_stays_silent() {
        for list in [&["out", "out/**"][..], &["out", "out/"], &["out/", "out"]] {
            let sites = sites_of(&mkdir_yaml(&writes(list), "[\"mkdir\", \"-p\", \"out\"]"));
            assert!(sites.is_empty(), "{list:?}: {sites:?}");
        }
    }

    /// A grant at or under a project path names no folder the engine
    /// makes, in any letter case or Unicode form: neither rule fires.
    #[test]
    fn a_grant_at_a_project_path_in_any_spelling_stays_silent() {
        for (list, command) in [
            (&[".nika/cache"][..], "[\"mkdir\", \".nika/cache\"]"),
            (&[".NIKA/x/"], "[\"mkdir\", \".NIKA/x\"]"),
            (&[".ni\u{212A}a/x/"], "[\"mkdir\", \".ni\u{212A}a/x\"]"),
            (&["sub/NIKA.YAML/x/"], "[\"mkdir\", \"sub/NIKA.YAML/x\"]"),
        ] {
            let sites = sites_of(&mkdir_yaml(&writes(list), command));
            assert!(sites.is_empty(), "{list:?} · {command}: {sites:?}");
        }
    }

    #[test]
    fn the_cwd_joins_the_operand_and_a_computed_one_stays_silent() {
        let yaml = "nika: t\npermits:\n  exec: [\"mkdir\"]\n  fs: { write: [\"build/out\"] }\n\
                    tasks:\n  t:\n    exec: { command: [\"mkdir\", \"out\"], cwd: build }\n";
        assert_eq!(sites_of(yaml).len(), 1, "build + out is the grant");
        let computed = "nika: t\ninputs:\n  dir: { type: string }\npermits:\n  exec: [\"mkdir\"]\n  \
                        fs: { write: [\"out\"] }\ntasks:\n  t:\n    \
                        exec: { command: [\"mkdir\", \"${{ inputs.dir }}\"] }\n";
        assert!(
            sites_of(computed).is_empty(),
            "a computed operand is the run's"
        );
    }
}
