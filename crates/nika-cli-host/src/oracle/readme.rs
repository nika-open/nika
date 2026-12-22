// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `glob-readme` hint, answered by the folder. The static scan sees a pattern and no
//! folder, so it names every `nika:glob` whose last segment can match `README.md`. A check door
//! that reads the project's files lists the folder the pattern walks and drops the row when no
//! README is there. A folder it cannot answer for keeps the row.
//!
//! It lists names and opens no file, only below the project root: an absolute pattern, a `..`
//! and a symbolic link are not followed (each could name another disk), and at most
//! [`MAX_ENTRIES`] entries are read.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use nika_check::Hint;
use nika_schema::raw::{RawAction, RawWorkflow};

/// The entries one pattern may read before the folder counts as unread.
const MAX_ENTRIES: usize = 4096;

/// Drop from `hints` each `glob-readme` row whose folder, below the project `root`, was read
/// whole and holds no README the pattern could gather.
pub fn settle_readme_hints(hints: &mut Vec<Hint>, wf: &RawWorkflow, root: &Path) {
    hints.retain(|hint| {
        hint.kind != "glob-readme"
            || glob_pattern(wf, &hint.task).is_none_or(|pattern| holds_a_readme(root, pattern))
    });
}

/// The pattern the `nika:glob` task `task` of this file walks.
fn glob_pattern<'a>(wf: &'a RawWorkflow, task: &str) -> Option<&'a str> {
    let task = (wf.tasks.iter()).find(|t| t.value.id.value == task)?;
    let RawAction::Invoke(invoke) = &task.value.action else {
        return None;
    };
    invoke.args.as_ref()?.value.get("pattern")?.as_str()
}

/// Whether `pattern` could gather a README below `root`: true too when the folder cannot say.
///
/// It reads the folders the run's walk enters: from the longest literal folder of the pattern,
/// never into a hidden one, a symbolic link being a leaf. Without a `**`, a file is gathered at
/// one depth only, the number of segments left.
fn holds_a_readme(root: &Path, pattern: &str) -> bool {
    let Some((folder, segments)) = walk_of(root, pattern) else {
        return true;
    };
    let depth = (!segments.contains(&"**")).then_some(segments.len());
    let (mut read, mut open) = (0_usize, vec![(folder, 1_usize)]);
    while let Some((folder, level)) = open.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            return true;
        };
        for entry in entries {
            read += 1;
            let Some(entry) = entry.ok().filter(|_| read <= MAX_ENTRIES) else {
                return true;
            };
            let Ok(kind) = entry.file_type() else {
                return true;
            };
            let name = entry.file_name();
            if !kind.is_dir() {
                if is_readme(&name) && depth.is_none_or(|depth| depth == level) {
                    return true;
                }
            } else if !name.as_encoded_bytes().starts_with(b".")
                && depth.is_none_or(|depth| level < depth)
            {
                open.push((entry.path(), level + 1));
            }
        }
    }
    false
}

fn is_readme(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case("readme.md")
}

/// The folder the walk of `pattern` starts from and the segments left below it; `None` when the
/// pattern may leave `root` or the folder is not one there.
fn walk_of<'a>(root: &Path, pattern: &'a str) -> Option<(PathBuf, Vec<&'a str>)> {
    if Path::new(pattern).is_absolute() || pattern.contains('\\') {
        return None;
    }
    let mut segments: Vec<&str> = (pattern.split('/'))
        .filter(|segment| !matches!(*segment, "" | "."))
        .collect();
    if segments.contains(&"..") {
        return None;
    }
    let first_open = (segments.iter()).position(|segment| segment.contains(['*', '?', '[']))?;
    let below = segments.split_off(first_open);
    let mut folder = root.to_path_buf();
    for segment in segments {
        folder.push(segment);
        // The entry's own type: a symbolic link is not a folder of the project.
        if !std::fs::symlink_metadata(&folder).ok()?.is_dir() {
            return None;
        }
    }
    Some((folder, below))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn checked(pattern: &str, root: &Path) -> Vec<(&'static str, String)> {
        let yaml = format!(
            "nika: w\nmodel: mock/echo\npermits: {{ tools: [\"nika:glob\"], fs: {{ read: \
             [\"./**\"] }} }}\ntasks:\n  find:\n    invoke: {{ tool: \"nika:glob\", args: {{ pattern: \
             \"{pattern}\" }} }}\n  sort:\n    with: {{ files: \"${{{{ tasks.find.output }}}}\" }}\n    \
             infer: {{ prompt: \"Sort ${{{{ with.files }}}}\", max_tokens: 50 }}\n"
        );
        let wf = nika_schema::parse(
            &yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let mut hints = nika_check::check(&wf).hints;
        assert!(
            hints.iter().any(|hint| hint.kind == "glob-readme"),
            "the static scan names {pattern}"
        );
        settle_readme_hints(&mut hints, &wf, root);
        (hints.into_iter())
            .map(|hint| (hint.kind, hint.task))
            .collect()
    }

    /// The hint stays where the folder holds a README the pattern gathers, in any letter case,
    /// and leaves where the folder was read and holds none.
    #[test]
    fn the_readme_hint_stays_only_where_the_folder_holds_one() {
        let project = tempfile::tempdir().expect("a project");
        let put = |path: &str| {
            let path = project.path().join(path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            std::fs::write(path, "x").expect("written");
        };
        for file in [
            "plain/monday.md",
            "plain/deep/tuesday.md",
            "plain/deep/readme.txt",
            "plain/.git/README.md",
            "kept/monday.md",
            "kept/ReadMe.md",
            "nested/a/README.md",
            "nested/monday.md",
        ] {
            put(file);
        }
        let hinted = |pattern: &str| {
            checked(pattern, project.path())
                .iter()
                .any(|(kind, task)| *kind == "glob-readme" && task == "find")
        };
        for silent in [
            "./plain/*.md",
            "plain/*.md",
            "plain/**/*.md",
            "plain/*/*.md",
            "nested/*.md",
            "kept/*/*.md",
        ] {
            assert!(!hinted(silent), "{silent}: no README is gathered");
        }
        for kept in [
            "./kept/*.md",
            "kept/**/*.md",
            "nested/*/*.md",
            "nested/**/*.md",
            "**/*.md",
        ] {
            assert!(hinted(kept), "{kept}: a README is gathered");
        }
    }

    /// A folder this machine cannot answer for keeps the row: one that is not there yet, one
    /// outside the project, one reached through a link, one too large to read whole.
    #[test]
    fn a_folder_that_was_not_read_keeps_the_readme_hint() {
        let project = tempfile::tempdir().expect("a project");
        let outside = tempfile::tempdir().expect("another folder");
        let absolute = format!("{}/*.md", outside.path().display());
        for pattern in ["later/*.md", "../*.md", absolute.as_str()] {
            assert!(
                checked(pattern, project.path())
                    .iter()
                    .any(|(kind, _)| *kind == "glob-readme"),
                "{pattern}"
            );
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), project.path().join("linked"))
                .expect("a link");
            assert!(holds_a_readme(project.path(), "linked/*.md"));
        }
        let large = project.path().join("large");
        std::fs::create_dir(&large).expect("made");
        for n in 0..MAX_ENTRIES {
            std::fs::write(large.join(format!("{n}.md")), "").expect("written");
        }
        assert!(!holds_a_readme(project.path(), "large/*.md"));
        std::fs::write(large.join("one-more.md"), "").expect("written");
        assert!(holds_a_readme(project.path(), "large/*.md"));
    }

    /// The door that is given the project's folder answers with it; the one that reads no file
    /// keeps the row, and the paid-run stamp follows the rows.
    #[test]
    fn the_audit_asks_the_folder_when_it_has_one() {
        let project = tempfile::tempdir().expect("a project");
        std::fs::create_dir(project.path().join("notes")).expect("made");
        std::fs::write(project.path().join("notes/monday.md"), "x").expect("written");
        let source = "nika: w\nmodel: mock/echo\npermits: { tools: [\"nika:glob\"], fs: { read: \
                      [\"./notes/**\"] } }\ntasks:\n  find:\n    invoke: { tool: \"nika:glob\", args: { \
                      pattern: \"./notes/*.md\" } }\n  sort:\n    with: { files: \"${{ \
                      tasks.find.output }}\" }\n    infer: { prompt: \"Sort ${{ with.files }}\", \
                      max_tokens: 50 }\n";
        let paid_ready = |project_root: Option<&Path>| {
            let opts = super::super::AuditOptions {
                project_root,
                ..super::super::AuditOptions::default()
            };
            let mut read = |_: &str| Err("no child here".to_owned());
            let audit = super::super::audit_source(source, "w.nika", Some(&mut read), None, opts)
                .expect("the fixture parses");
            assert!(audit.verdict.clean);
            nika_check::paid_blockers(&audit.report.hints).is_empty()
        };
        assert!(!paid_ready(None));
        assert!(paid_ready(Some(project.path())));
        std::fs::write(project.path().join("notes/README.md"), "x").expect("written");
        assert!(!paid_ready(Some(project.path())));
    }
}
