// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where a run keeps its trace (#2383). A workflow named by an absolute path belongs to a project
//! the caller's folder may have nothing to do with: its trace goes to that project, where
//! `nika trace ls` and every reader of `.nika/traces` run from there find it, and an agent whose
//! shell starts elsewhere scatters none. Every other run keeps `.nika/traces` of the folder it
//! was started from.
//!
//! Only the trace moves. Paths in the workflow, its permits and the rest of `.nika/` resolve from
//! the folder the run was started from, as before.

use std::path::{Path, PathBuf};

use nika_dap::store::TRACE_DIR;

/// The trace folder of a run of `file` started from the current directory, as the run names it:
/// `.nika/traces`, or the absolute path of the workflow's own one.
pub(super) fn of(file: &str) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    of_from(file, &cwd)
}

/// [`of`], started from `cwd`.
fn of_from(file: &str, cwd: &Path) -> PathBuf {
    elsewhere(Path::new(file), cwd)
        .map_or_else(|| PathBuf::from(TRACE_DIR), |home| home.join(TRACE_DIR))
}

/// Whether `traces` is the trace folder of the folder the run was started from.
pub(super) fn is_here(traces: &Path) -> bool {
    traces == Path::new(TRACE_DIR)
}

/// The folder other than `cwd` that keeps the trace of the workflow at `file`: the folder of the
/// nearest `nika.yaml` above it, else the workflow's own folder when it is outside `cwd`. `None`
/// when `cwd` keeps it: a relative path, a file that is not there, a workflow under `cwd` when
/// `cwd` is in its project or it belongs to none, or a folder that is not this user's to write.
fn elsewhere(file: &Path, cwd: &Path) -> Option<PathBuf> {
    if !file.is_absolute() || !file.is_file() {
        return None;
    }
    // Both by their real path, so `/tmp` and `/private/tmp` are one folder.
    let folder = std::fs::canonicalize(file.parent()?).ok()?;
    let cwd = std::fs::canonicalize(cwd).ok()?;
    let project = folder
        .ancestors()
        .find(|dir| dir.join(nika_vocab::project::FILE_NAME).is_file())
        .map(Path::to_path_buf);
    // Started from the workflow's own folder or one above it, still in its project: no other place.
    if folder.starts_with(&cwd)
        && project
            .as_ref()
            .is_none_or(|project| cwd.starts_with(project))
    {
        return None;
    }
    let home = project.unwrap_or(folder);
    (home != cwd && keeps_ours(&home)).then_some(home)
}

/// Whether `home` is this user's folder to write, and what stands of `.nika/traces` below it too:
/// a trace holds outputs and file contents, so it never goes into a folder another user owns or
/// can write (a shared `/tmp`, a folder open to its group or to everyone), nor through a link.
fn keeps_ours(home: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let user = nix::unistd::geteuid().as_raw();
    let ours = |dir: &Path| match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            let mode = meta.mode();
            meta.is_dir() && meta.uid() == user && mode & 0o200 != 0 && mode & 0o022 == 0
        }
        Err(error) => error.kind() == std::io::ErrorKind::NotFound && dir != home,
    };
    let traces = home.join(TRACE_DIR);
    let below = traces.parent().is_none_or(ours);
    ours(home) && below && ours(&traces)
}

/// What the run's close says of its trace folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Recorded<'a> {
    /// No trace was written.
    No,
    /// In `.nika/traces` here, which the trace verbs read from this folder.
    Here,
    /// In the trace folder of another project, at this path.
    In(&'a Path),
}

impl<'a> Recorded<'a> {
    /// From the folder of the trace written, when one was.
    pub(super) fn of(dir: Option<&'a Path>) -> Self {
        match dir {
            None => Self::No,
            Some(dir) if is_here(dir) => Self::Here,
            Some(dir) => Self::In(dir),
        }
    }
}

impl From<bool> for Recorded<'_> {
    fn from(here: bool) -> Self {
        if here { Self::Here } else { Self::No }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// A folder tree: `shell/` (the caller), `shell/jobs/`, `project/` with a `nika.yaml`,
    /// `project/jobs/` and `loose/`, each `jobs` and `loose` holding a `job.nika`.
    fn tree() -> (tempfile::TempDir, PathBuf) {
        let held = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(held.path()).expect("real path");
        for dir in ["shell/jobs", "project/jobs", "loose"] {
            std::fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        // Whatever the umask: open to its owner alone for writing.
        for dir in ["shell", "shell/jobs", "project", "project/jobs", "loose"] {
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(root.join(dir), mode).expect("chmod");
        }
        for file in ["shell/jobs", "project/jobs", "loose"] {
            std::fs::write(root.join(file).join("job.nika"), "nika: job\n").expect("workflow");
        }
        std::fs::write(root.join("project/nika.yaml"), "nika: project\n").expect("project file");
        (held, root)
    }

    fn at(root: &Path, file: &str, cwd: &str) -> PathBuf {
        let file = root.join(file);
        of_from(&file.to_string_lossy(), &root.join(cwd))
    }

    #[test]
    fn an_absolute_path_keeps_its_trace_in_its_own_project() {
        let (_held, root) = tree();
        let project = root.join("project").join(TRACE_DIR);
        assert_eq!(at(&root, "project/jobs/job.nika", "shell"), project);
        assert_eq!(
            at(&root, "project/jobs/job.nika", "."),
            project,
            "a parent folder"
        );
        assert_eq!(
            at(&root, "loose/job.nika", "shell"),
            root.join("loose").join(TRACE_DIR)
        );
        // The folder the run was started from already is the project: its path stays short.
        let here = PathBuf::from(TRACE_DIR);
        assert_eq!(at(&root, "project/jobs/job.nika", "project"), here);
        assert_eq!(
            at(&root, "project/jobs/job.nika", "project/jobs"),
            here,
            "the workflow's own folder, in its project"
        );
        assert_eq!(
            at(&root, "shell/jobs/job.nika", "shell"),
            here,
            "no project, under here"
        );
    }

    #[test]
    fn every_other_run_keeps_its_trace_where_it_was_started() {
        let (_held, root) = tree();
        let here = PathBuf::from(TRACE_DIR);
        let from = root.join("shell");
        for file in ["../project/jobs/job.nika", "jobs/job.nika", "-"] {
            assert_eq!(of_from(file, &from), here, "{file}");
        }
        assert_eq!(at(&root, "project/jobs/gone.nika", "shell"), here);
        // Never into a folder this user cannot write, nor one its group or everyone can write, nor
        // through a link.
        for mode in [0o500, 0o775, 0o757] {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(root.join("loose"), mode).expect("chmod");
            assert_eq!(at(&root, "loose/job.nika", "shell"), here);
        }
        let open = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(root.join("loose"), open).expect("chmod");
        assert_eq!(
            at(&root, "loose/job.nika", "shell"),
            root.join("loose").join(TRACE_DIR)
        );
        std::os::unix::fs::symlink(root.join("shell"), root.join("loose/.nika")).expect("link");
        assert_eq!(at(&root, "loose/job.nika", "shell"), here);
    }

    #[test]
    fn the_close_names_the_folder_only_when_it_is_elsewhere() {
        assert_eq!(Recorded::of(None), Recorded::No);
        assert_eq!(Recorded::of(Some(Path::new(TRACE_DIR))), Recorded::Here);
        let elsewhere = Path::new("/srv/project/.nika/traces");
        assert_eq!(Recorded::of(Some(elsewhere)), Recorded::In(elsewhere));
        assert_eq!(
            (Recorded::from(true), Recorded::from(false)),
            (Recorded::Here, Recorded::No)
        );
    }
}
