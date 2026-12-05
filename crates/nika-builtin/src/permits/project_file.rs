// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A judged write never writes a project file, under its own name or under another name the
//! volume opens as one (ADR-157), in every project. A write is judged by its name first, its
//! trailing dots and spaces left out and in any letter case: a project file's name
//! ([`FILE_NAMES`]), one of a project's MCP files in its `.nika` folder ([`MCP_STATE_FILES`]), and
//! the folder and name of a file the boundary keeps. The write then lands in its folder's
//! canonical path ([`Landing`]), and the file it lands on is judged by its device and inode
//! against the project file of that folder, every file the boundary keeps and every credential
//! file it withholds: before the write, and again after a write that created it. A created file
//! so refused is removed while its path still opens the file judged.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use nika_kernel::io::fs::{FsError, FsMetaDyn, FsReadDyn, FsWriteDyn};
use nika_vocab::project::{FILE_NAMES, MCP_STATE_FILES, is_project_file_name};

use super::{AUTH_STORE, FsBoundary, WithheldFile, identity_of};
use crate::BuiltinFailure;

/// Where a judged write lands, judged before the write ([`FsBoundary::judge_landing`]).
pub(crate) struct Landing {
    /// Where the write goes: the file's name in its folder's canonical path when the backend
    /// says, by device and inode, that the canonical folder is the folder the path names; the
    /// path as written otherwise. The write, its judgment and the removal of a refused created
    /// file all use it, so all three reach the same file.
    pub(crate) target: PathBuf,
    /// Nothing stood at `target` before the write, or what stood there could not be read: the
    /// file is judged again after the write.
    created: bool,
}

impl Landing {
    /// `error`, reported by a write at [`Self::target`], in the spelling of `written`, the path
    /// the caller wrote: a path the backend named in the target's folder is named in its own.
    pub(crate) fn spelled(&self, error: FsError, written: &Path) -> FsError {
        let (Some(at), Some(own)) = (self.target.parent(), written.parent()) else {
            return error;
        };
        if at == own {
            return error;
        }
        let spell = |reported: String| match Path::new(&reported).strip_prefix(at) {
            Ok(rest) => own.join(rest).display().to_string(),
            Err(_) => reported,
        };
        match error {
            FsError::NotFound { path } => FsError::NotFound { path: spell(path) },
            FsError::PermissionDenied { path } => FsError::PermissionDenied { path: spell(path) },
            FsError::AlreadyExists { path } => FsError::AlreadyExists { path: spell(path) },
            FsError::InvalidData { path, reason } => FsError::InvalidData {
                path: spell(path),
                reason,
            },
            FsError::SymlinkRefused { path } => FsError::SymlinkRefused { path: spell(path) },
            other => other,
        }
    }
}

/// A file no workflow writes, that a written file is by its device and inode.
enum Protected {
    /// A project file or a kept file, named as the refusal shows it.
    File(PathBuf),
    /// A project connection's credential file.
    Credential,
}

impl FsBoundary {
    /// Before a write to `path`: `Err` (`NIKA-AUTH-012`) when `path`, or its name in its folder's
    /// canonical path, is named as a file no workflow writes ([`Self::refuse_named`]), or when the
    /// file standing there is, by its device and inode, the project file of that folder, a file
    /// this boundary keeps or a credential file it withholds. Otherwise where the write lands.
    pub(crate) async fn judge_landing<F: FsReadDyn + FsMetaDyn>(
        &self,
        fs: &F,
        path: &Path,
    ) -> Result<Landing, BuiltinFailure> {
        self.refuse_named((path, path))?;
        let target = canonical_landing(fs, path).await;
        if target != path {
            self.refuse_named((&target, path))?;
        }
        let identity = match fs.metadata(&target).await {
            Ok(meta) => meta
                .identity
                .and_then(|id| identity_of(id.device, id.inode)),
            // A file that cannot be judged before the write is judged after it.
            Err(_) => {
                return Ok(Landing {
                    target,
                    created: true,
                });
            }
        };
        let protected = self.protected_as(fs, (&target, path), identity).await;
        let shown = path.display();
        let refusal = match protected {
            None => {
                return Ok(Landing {
                    target,
                    created: false,
                });
            }
            Some(Protected::File(file)) => format!(
                "`{shown}` opens the same file as `{}`, which a workflow never writes under any \
                 name · the operator edits it",
                file.display()
            ),
            Some(Protected::Credential) => format!(
                "`{shown}` opens the credential file of a project connection · a workflow never \
                 reads or writes it; the connection sends the credential itself"
            ),
        };
        Err(BuiltinFailure::new(AUTH_STORE, refusal))
    }

    /// After a write to `path` that landed at `landing`: `Err` (`NIKA-AUTH-012`) when the write
    /// created the file and it is, by its device and inode, the project file of its folder, a
    /// file this boundary keeps or a credential file it withholds. The created file is removed
    /// first, only while its path still opens the file judged, and the refusal says whether it
    /// was.
    pub(crate) async fn judge_landed<F: FsMetaDyn + FsWriteDyn>(
        &self,
        fs: &F,
        path: &Path,
        landing: &Landing,
    ) -> Result<(), BuiltinFailure> {
        if !landing.created {
            return Ok(());
        }
        let target = landing.target.as_path();
        let identity = identity_at(fs, target).await;
        let Some(protected) = self.protected_as(fs, (target, path), identity).await else {
            return Ok(());
        };
        let removed = remove_judged(fs, target, identity).await;
        let what = match protected {
            Protected::File(file) => format!(
                "the same file as `{}`, which a workflow never writes or creates under any name",
                file.display()
            ),
            Protected::Credential => "the credential file of a project connection, which a \
                                      workflow never writes or creates"
                .to_owned(),
        };
        Err(BuiltinFailure::new(
            AUTH_STORE,
            format!("`{}` created {what} · {removed}", path.display()),
        ))
    }

    /// `Err` (`NIKA-AUTH-012`) when `judged` is named, its trailing dots and spaces left out
    /// (some volumes open such a name as the name without them) and in any letter case: as a
    /// project file; as one of a project's MCP files in its `.nika` folder, in every project; or
    /// as a file this boundary keeps, by its folder and name. The refusal names `shown`, the path
    /// as the caller wrote it.
    fn refuse_named(&self, (judged, shown): (&Path, &Path)) -> Result<(), BuiltinFailure> {
        let Some(name) = judged.file_name().and_then(|name| name.to_str()) else {
            return Ok(());
        };
        if is_project_file_name(name.trim_end_matches(TRAILING)) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{}` is a project file (`{name}`) · a workflow never writes or creates one; \
                     the operator does",
                    shown.display()
                ),
            ));
        }
        let Some(tail) = folded_tail(judged) else {
            return Ok(());
        };
        let state = (MCP_STATE_FILES.iter())
            .find(|file| folded_tail(Path::new(file)).as_ref() == Some(&tail))
            .map(PathBuf::from);
        let kept = || {
            (self.kept.iter())
                .find(|file| folded_tail(file.path()).as_ref() == Some(&tail))
                .map(|file| file.path().to_path_buf())
        };
        let Some(file) = state.or_else(kept) else {
            return Ok(());
        };
        Err(BuiltinFailure::new(
            AUTH_STORE,
            format!(
                "`{}` is named as `{}`, which a workflow never writes or creates under any name · \
                 the operator does",
                shown.display(),
                file.display()
            ),
        ))
    }

    /// The file no workflow writes that `identity` is: the project file of `target`'s folder or,
    /// when that folder is a `.nika` folder, one of its MCP files, in every project (named in
    /// `path`'s folder, as the caller wrote it); a kept file; or a withheld credential file. Each
    /// is read through `fs` at the time of the call, so a file that came to exist after the
    /// boundary was built is judged too.
    async fn protected_as<F: FsMetaDyn>(
        &self,
        fs: &F,
        (target, path): (&Path, &Path),
        identity: Option<(u64, u64)>,
    ) -> Option<Protected> {
        let identity = identity?;
        if let (Some(at), Some(own)) = (target.parent(), path.parent()) {
            let state = (at.file_name().and_then(|folder| folder.to_str()))
                .is_some_and(|folder| fold(folder) == STATE_FOLDER);
            let states = (MCP_STATE_FILES.iter())
                .filter(|_| state)
                .filter_map(|file| Path::new(file).file_name());
            let names = (FILE_NAMES.iter().map(OsStr::new)).chain(states);
            for name in names {
                if identity_at(fs, &at.join(name)).await == Some(identity) {
                    return Some(Protected::File(own.join(name)));
                }
            }
        }
        for file in &*self.kept {
            if is_file(fs, file, identity).await {
                return Some(Protected::File(file.path().to_path_buf()));
            }
        }
        for file in &*self.withheld {
            if is_file(fs, file, identity).await {
                return Some(Protected::Credential);
            }
        }
        None
    }
}

/// The characters some volumes leave out at the end of a name.
const TRAILING: [char; 2] = ['.', ' '];

/// The folder a project's MCP files live in, folded.
const STATE_FOLDER: &str = ".nika";

/// `name` as a volume may open it: its trailing dots and spaces left out, in Unicode lowercase,
/// and U+017F (LATIN SMALL LETTER LONG S) read as `s`, as APFS opens it.
fn fold(name: &str) -> String {
    (name.trim_end_matches(TRAILING).chars())
        .flat_map(char::to_lowercase)
        .map(|c| if c == '\u{17F}' { 's' } else { c })
        .collect()
}

/// A path's folder name and file name, each folded ([`fold`]): the two names a volume opens the
/// file by in its folder.
fn folded_tail(path: &Path) -> Option<(String, String)> {
    let name = path.file_name()?.to_str()?;
    let folder = path.parent()?.file_name()?.to_str()?;
    Some((fold(folder), fold(name)))
}

/// `path`'s name in its folder's canonical path, when `fs` says, by device and inode, that the
/// canonical folder is the folder `path` names; `path` as written otherwise (a backend that
/// reports no file identity, or that does not serve the canonical path it names). A folder the
/// write creates is named below the canonical path of the nearest folder that exists.
async fn canonical_landing<F: FsReadDyn + FsMetaDyn>(fs: &F, path: &Path) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.to_path_buf();
    };
    let here = Path::new(".");
    let mut folder = (path.parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(here);
    let mut created: Vec<&OsStr> = Vec::new();
    loop {
        if let Ok(canonical) = fs.canonicalize(folder).await {
            let named = identity_at(fs, folder).await;
            if named.is_none() || identity_at(fs, &canonical).await != named {
                return path.to_path_buf();
            }
            let mut target = canonical;
            target.extend(created.iter().rev());
            target.push(name);
            return target;
        }
        let (Some(parent), Some(Component::Normal(own))) =
            (folder.parent(), folder.components().next_back())
        else {
            return path.to_path_buf();
        };
        created.push(own);
        folder = Some(parent)
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(here);
    }
}

/// Remove the created file at `target` while its path still opens the file judged (`judged`),
/// and say what became of it.
async fn remove_judged<F: FsMetaDyn + FsWriteDyn>(
    fs: &F,
    target: &Path,
    judged: Option<(u64, u64)>,
) -> String {
    let now = match fs.metadata(target).await {
        Ok(meta) => meta
            .identity
            .and_then(|id| identity_of(id.device, id.inode)),
        Err(FsError::NotFound { .. }) => return "the created file is no longer there".to_owned(),
        Err(error) => return format!("the created file could not be removed ({error})"),
    };
    if now.is_none() || now != judged {
        return "the created file could not be removed (its path no longer opens the file judged)"
            .to_owned();
    }
    match fs.remove_regular_file(target).await {
        Ok(()) => "the created file was removed".to_owned(),
        Err(FsError::NotFound { .. }) => "the created file is no longer there".to_owned(),
        Err(error) => format!("the created file could not be removed ({error})"),
    }
}

/// Whether `identity` is `file`'s: the one it had when the boundary was built, or the one `fs`
/// reports at its path now.
async fn is_file<F: FsMetaDyn>(fs: &F, file: &WithheldFile, identity: (u64, u64)) -> bool {
    file.identity() == Some(identity) || identity_at(fs, file.path()).await == Some(identity)
}

/// The device and inode `fs` reports for the file at `path`, when it says (a volume that reports
/// inode 0 gives none).
async fn identity_at<F: FsMetaDyn>(fs: &F, path: &Path) -> Option<(u64, u64)> {
    let id = fs.metadata(path).await.ok()?.identity?;
    identity_of(id.device, id.inode)
}
