// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder at run (spec 10 §The state folder · `NIKA-AUTH-013`): a grant that names a
//! state folder admits nothing until the folder it names is the project's own, judged on the
//! filesystem by file identity, a link included.
//!
//! The project root is the anchor relative paths resolve at: `.` read through the same backend
//! that judges and performs the effect (the run's selected root for an anchored backend). A grant
//! `./.nika/state/<name>/…` reaches `<root>/.nika/state/<name>` and nothing else: `.nika`,
//! `.nika/state` and `<name>` are real directories, never a link and never a file, or absent
//! with everything below them before the first write creates them.
//!
//! A walk (`nika:grep`, `nika:glob`) rooted outside every state folder leaves the paths in one
//! out without a word, as a wide glob never reaches into one.

use std::path::Path;

use nika_kernel::io::fs::FsReadDyn;

use super::{AUTH_STATE, FsAccess, FsBoundary, lexical_only, resolve_effective};
use crate::BuiltinFailure;

impl FsBoundary {
    /// Whether a walk rooted at `root` leaves out, without a word, every path in a `.nika/state`
    /// folder ([`in_state_folder`]): a root in no state folder, under any boundary, declared or
    /// not. A wide glob never reaches into a state folder; a walk rooted in one reaches it and is
    /// judged path by path.
    pub(crate) async fn walk_skips_state_folders<F: FsReadDyn>(&self, fs: &F, root: &str) -> bool {
        !in_state_folder(fs, root).await
    }

    /// [`Self::enforce`] of a write a chart, an image or speech lands: its output, or the folder it
    /// lands in, is refused first when it lies in a state folder ([`refuse_state_output`]).
    pub(crate) async fn enforce_output<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
    ) -> Result<(), BuiltinFailure> {
        refuse_state_output(fs, path).await?;
        self.enforce(fs, path, FsAccess::Write).await
    }

    /// [`Self::enforce_output`] of a file in `folder` whose name changes with its bytes: its
    /// refusal offers the folder, never a name the next run would not give again.
    pub(crate) async fn enforce_output_in<F: FsReadDyn>(
        &self,
        fs: &F,
        folder: &str,
        path: &str,
    ) -> Result<(), BuiltinFailure> {
        refuse_state_output(fs, path).await?;
        self.enforce_within(fs, path, FsAccess::Write, Some(folder))
            .await
    }

    /// `paths`, a walk rooted at `root`, in their order, without the paths in a state folder
    /// when the walk leaves them out ([`Self::walk_skips_state_folders`]).
    pub(crate) async fn walk_keeps<F: FsReadDyn>(
        &self,
        fs: &F,
        root: &str,
        paths: Vec<String>,
    ) -> Vec<String> {
        if !self.walk_skips_state_folders(fs, root).await {
            return paths;
        }
        let mut kept = Vec::with_capacity(paths.len());
        for path in paths {
            if !in_state_folder(fs, &path).await {
                kept.push(path);
            }
        }
        kept
    }
}

/// `Err` (`NIKA-AUTH-013`) when `path`, the output of a chart, an image or speech or the folder it
/// lands in, lies in a state folder, as named or as resolved: a state folder holds only what
/// `nika:write` and `nika:edit` write there, whose bytes the engine records.
pub(crate) async fn refuse_state_output<F: FsReadDyn>(
    fs: &F,
    path: &str,
) -> Result<(), BuiltinFailure> {
    if !in_state_folder(fs, path).await {
        return Ok(());
    }
    Err(BuiltinFailure::new(
        AUTH_STATE,
        format!(
            "`{path}` lies in a `.nika/state` folder · a chart, an image or speech never lands \
             there: a state folder holds only what nika:write and nika:edit write"
        ),
    ))
}

/// Whether `path` lies in a `.nika/state` folder, as named or once resolved through the backend,
/// a link included.
pub(crate) async fn in_state_folder<F: FsReadDyn>(fs: &F, path: &str) -> bool {
    if nika_cap::names_state_folder(path) {
        return true;
    }
    let resolved = resolve_effective(fs, Path::new(path)).await;
    nika_cap::names_state_folder(&resolved.to_string_lossy())
}

/// Why `effective`, a resolved path, is in a state folder through the project root itself: a path
/// is judged whole, so in a project whose root is or lies in a state folder, every path under that
/// root is in that folder and any grant that reaches it reaches that folder. `None` when the root
/// lies in no state folder, or `effective` is not under it.
pub(super) async fn nested_root_reach<F: FsReadDyn>(fs: &F, effective: &Path) -> Option<String> {
    let root = lexical_only(&fs.canonicalize(Path::new(".")).await.ok()?);
    let nested = nika_cap::names_state_folder(&root.to_string_lossy());
    (nested && lexical_only(effective).starts_with(&root)).then(|| {
        format!(
            "the project root `{}` is or lies in a `.nika/state` folder, so every path under it \
             is in that folder",
            root.display()
        )
    })
}

/// `Ok` when `glob`, a grant that names a state folder, may admit a path: it is spelled as the
/// own entry (`./.nika/state/<name>/…` or `.nika/state/<name>/…`, byte for byte), the folders on
/// its way under the project root are real directories or absent ([`real_directories`]), and the
/// folder it names resolves to the canonical project root joined with `.nika/state/<name>`.
/// `Err` carries why it may not.
pub(super) async fn admits_grant<F: FsReadDyn>(fs: &F, glob: &str) -> Result<(), String> {
    let Some(name) = own_folder_name(glob) else {
        return Err(format!(
            "the grant `{glob}` names a `.nika/state` folder other than as \
             `./.nika/state/<name>/` or `.nika/state/<name>/`, or a path under it, spelled byte \
             for byte"
        ));
    };
    let Ok(root) = fs.canonicalize(Path::new(".")).await else {
        return Err(format!(
            "the project root the grant `{glob}` resolves against cannot be resolved"
        ));
    };
    // A path is judged whole: in a project whose root is or lies in a state folder, every path
    // under that root is in that folder, which is never a workflow's own.
    if nika_cap::names_state_folder(&root.to_string_lossy()) {
        return Err(format!(
            "the project root `{}` is or lies in a `.nika/state` folder, so the grant `{glob}` \
             names no folder of the workflow's own",
            root.display()
        ));
    }
    real_directories(&root, name)?;
    let folder = Path::new(".nika").join("state").join(name);
    let reached = lexical_only(&resolve_effective(fs, &folder).await);
    let own = lexical_only(&root.join(&folder));
    if reached != own {
        return Err(format!(
            "the grant `{glob}` reaches `{}`, not the project's own state folder `{}` (real \
             directories with no symbolic link on the way)",
            reached.display(),
            own.display()
        ));
    }
    Ok(())
}

/// The `<name>` of a grant spelled as the own entry of the workflow named `<name>`
/// ([`nika_cap::own_state_entry`]); `None` for any other grant that names a state folder.
fn own_folder_name(glob: &str) -> Option<&str> {
    let rest = glob.strip_prefix("./").unwrap_or(glob);
    let name = rest.strip_prefix(".nika/state/")?.split('/').next()?;
    (!name.contains('*') && nika_cap::own_state_entry(glob, name)).then_some(name)
}

/// `.nika`, `.nika/state` and `<name>` under `root`, in that order: each a real directory,
/// judged without following a link, or absent, and then everything below it is absent too.
/// Judged on the host for a root the backend gives as a host path; a backend that resolves no
/// absolute root has no host folder to judge, and its own resolution judges the links.
fn real_directories(root: &Path, name: &str) -> Result<(), String> {
    if !root.is_absolute() {
        return Ok(());
    }
    let mut at = root.to_path_buf();
    for part in [".nika", "state", name] {
        at.push(part);
        let found = std::fs::symlink_metadata(&at); // seam-bypass-ok: a folder's kind, no content
        match found {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta) => {
                let kind = if meta.file_type().is_symlink() {
                    "a symbolic link"
                } else {
                    "not a directory"
                };
                return Err(format!(
                    "`{}` is {kind}: a state folder and the folders above it are real \
                     directories",
                    at.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(format!("`{}` cannot be judged: {error}", at.display()));
            }
        }
    }
    Ok(())
}
