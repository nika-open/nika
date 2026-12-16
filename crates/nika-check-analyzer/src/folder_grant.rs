// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A literal `mkdir` on a write grant's folder — a check HINT.
//!
//! This first version finds none: its tests say what it is to find.

use nika_schema::raw::RawWorkflow;

use crate::exec_read_path::Site;

/// Stable rule id of the folder spelling (`nika explain` teaches the same token).
pub const RULE: &str = "folder-grant/001";

/// Stable rule id of a plain `mkdir` on a folder the engine makes.
pub const PLAIN_MKDIR_RULE: &str = "folder-grant/002";

/// Scan `exec:` tasks for a literal `mkdir` operand on a write grant's folder.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<Site> {
    let _ = wf;
    Vec::new()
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
