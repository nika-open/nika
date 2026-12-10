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

use std::path::Path;

use nika_kernel::io::fs::FsReadDyn;

use super::{lexical_only, resolve_effective};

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
