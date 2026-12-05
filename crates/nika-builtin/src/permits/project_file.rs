// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A judged write never writes a project file, under its own name or under another name the
//! volume opens as one (ADR-157), in every project. The file a write lands on is judged by its
//! device and inode against the project file of its folder ([`FILE_NAMES`]) and against every
//! file the boundary keeps: before the write, and again after a write that created it. A backend
//! that does not say which file stands at a path is judged by the project file's name alone.

use std::path::{Path, PathBuf};

use nika_kernel::io::fs::{FsError, FsMetaDyn, FsWriteDyn};
use nika_vocab::project::FILE_NAMES;

use super::{AUTH_STORE, FsBoundary, identity_of};
use crate::BuiltinFailure;

impl FsBoundary {
    /// Before a write to `path`: `Err` (`NIKA-AUTH-012`) when `path` is named as a project file,
    /// or when the file standing at `path` is, by its device and inode, the project file of its
    /// folder or a file this boundary keeps. `Ok(true)` when nothing stands at `path` yet, so the
    /// write creates it and [`Self::refuse_created_alias`] judges the created file.
    pub(crate) async fn refuse_project_alias<F: FsMetaDyn>(
        &self,
        fs: &F,
        path: &Path,
    ) -> Result<bool, BuiltinFailure> {
        let named = path.file_name().and_then(|name| name.to_str());
        if let Some(name) = named.filter(|name| FILE_NAMES.contains(name)) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{}` is a project file (`{name}`) · a workflow never writes or creates one; \
                     the operator does",
                    path.display()
                ),
            ));
        }
        let identity = match fs.metadata(path).await {
            Ok(meta) => meta
                .identity
                .and_then(|id| identity_of(id.device, id.inode)),
            Err(FsError::NotFound { .. }) => return Ok(true),
            Err(_) => return Ok(false),
        };
        let Some(protected) = self.protected_as(fs, path, identity).await else {
            return Ok(false);
        };
        Err(BuiltinFailure::new(
            AUTH_STORE,
            format!(
                "`{}` opens the same file as `{}`, which a workflow never writes under any name · \
                 the operator edits it",
                path.display(),
                protected.display()
            ),
        ))
    }

    /// After a write that created `path`: `Err` (`NIKA-AUTH-012`) when the created file is, by its
    /// device and inode, the project file of its folder or a file this boundary keeps. The created
    /// file is removed first, and the refusal says whether it was.
    pub(crate) async fn refuse_created_alias<F: FsMetaDyn + FsWriteDyn>(
        &self,
        fs: &F,
        path: &Path,
    ) -> Result<(), BuiltinFailure> {
        let identity = identity_at(fs, path).await;
        let Some(protected) = self.protected_as(fs, path, identity).await else {
            return Ok(());
        };
        let removal = match fs.remove_regular_file(path).await {
            // The plain removal follows the same path the write followed.
            Err(error) if !matches!(error, FsError::NotFound { .. }) => fs.remove_file(path).await,
            regular => regular,
        };
        let removed = match removal {
            Ok(()) => "the created file was removed".to_owned(),
            Err(FsError::NotFound { .. }) => "the created file is no longer there".to_owned(),
            Err(error) => format!("the created file could not be removed ({error})"),
        };
        Err(BuiltinFailure::new(
            AUTH_STORE,
            format!(
                "`{}` created the same file as `{}`, which a workflow never writes or creates \
                 under any name · {removed}",
                path.display(),
                protected.display()
            ),
        ))
    }

    /// The project file of `path`'s folder, or the kept file, that `identity` is. Each is read
    /// through `fs` at the time of the call, so a file that came to exist after the boundary was
    /// built is judged too.
    async fn protected_as<F: FsMetaDyn>(
        &self,
        fs: &F,
        path: &Path,
        identity: Option<(u64, u64)>,
    ) -> Option<PathBuf> {
        let identity = identity?;
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(folder) = path.parent() {
            candidates.extend(FILE_NAMES.iter().map(|name| folder.join(name)));
        }
        candidates.extend(self.kept.iter().map(|file| file.path().to_path_buf()));
        for candidate in candidates {
            if identity_at(fs, &candidate).await == Some(identity) {
                return Some(candidate);
            }
        }
        None
    }
}

/// The device and inode `fs` reports for the file at `path`, when it says (a volume that reports
/// inode 0 gives none).
async fn identity_at<F: FsMetaDyn>(fs: &F, path: &Path) -> Option<(u64, u64)> {
    let id = fs.metadata(path).await.ok()?.identity?;
    identity_of(id.device, id.inode)
}
