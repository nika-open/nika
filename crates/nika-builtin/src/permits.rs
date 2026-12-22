// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Runtime `permits.fs` enforcement — the filesystem capability boundary
//! (spec `01-envelope.md` §permits · « enforced statically + at runtime ·
//! `NIKA-SEC-004` »).
//!
//! The static `nika check` surface (`nika-schema` · `permits_fit`) flags
//! the *literal* escapes; this is the runtime half the spec mandates — and
//! the ONLY surface that can confine a `${{ }}`-built or `..`/symlink path,
//! because those resolve to their real target only at run time.
//!
//! # Why canonicalization is load-bearing
//!
//! A boundary glob like `/data/in/**` matched by *literal* prefix accepts
//! `/data/in/../../etc/passwd` (the string starts with `/data/in/`) and a
//! `symlink → /` inside the boundary. Both ESCAPE. The fix: resolve the
//! EFFECTIVE path (`..` + symlinks) and the boundary root to their real
//! locations, then test descendancy — `/data/in/../../etc/passwd` resolves
//! to `/etc/passwd`, which is not under the resolved `/data/in`, so it is
//! refused with the boundary's [`BuiltinFailure`] before any I/O.
//!
//! An UNSET boundary ([`FsBoundary::unbounded`]) enforces nothing — the
//! pre-F-O8 behaviour. Post-F-O8 « absent = zero authority » the compose
//! layer never DERIVES it from a workflow (an absent `permits:` block
//! maps to the empty declared boundary); it remains only as an explicit
//! embedder construction.

use std::path::{Component, Path, PathBuf};

use nika_cap::Standing;
use nika_kernel::io::fs::{FsError, FsMetaDyn, FsReadDyn};

use crate::BuiltinFailure;

mod places;
mod project_file;
mod state_folder;
mod state_record;

use places::grant_identity;
pub(crate) use project_file::Landing;
pub(crate) use state_folder::{in_state_folder, refuse_state_output};
pub use state_record::{StateFiles, StateRecord, StateRecordStore, StateWrites};

/// The spec-canonical code for an effect outside the declared `permits:`
/// boundary (`05-errors.md` · `security_error` · never retryable, never
/// fed back to an `agent:` model).
pub(crate) const SEC_DENIED: &str = "NIKA-SEC-004";

/// The spec-canonical code for an SSRF block — a `nika:fetch`/`nika:notify`
/// URL resolving to a loopback/private/link-local/metadata target (the
/// always-on engine floor · `05-errors.md` · `security_error` · never
/// retryable, never fed back to an `agent:` model · independent of
/// `permits:` with ONE carve-out: an exact loopback literal in
/// `permits.net.http` declassifies the floor for that host only · #395).
pub(crate) const SEC_SSRF: &str = "NIKA-SEC-005";

/// A connection request leaves its connection: its path, or a redirect (ADR-157 · spec 05).
pub(crate) const SEC_LEAVES: &str = "NIKA-SEC-017";

/// A connection fetch sets a header the transport keeps for itself (ADR-157 · spec 05).
pub(crate) const SEC_KEPT_HEADER: &str = "NIKA-SEC-018";
/// A workflow reaches a project connection's credential store itself (ADR-157 · spec 10).
pub(crate) const AUTH_STORE: &str = "NIKA-AUTH-012";
/// A grant reaches a `.nika/state` folder other than as the project's own state folder of the
/// workflow (spec 10 §The state folder).
pub(crate) const AUTH_STATE: &str = "NIKA-AUTH-013";

/// A file no workflow reads or writes: a project connection's credential file, known by its
/// canonical path and, on unix, by its device and inode, so a link, a `..` spelling or another
/// working directory reaches the same verdict (ADR-157).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithheldFile {
    path: PathBuf,
    identity: Option<(u64, u64)>,
}

impl WithheldFile {
    /// The file at `path`: canonical when it exists, else its canonical directory and its name
    /// (a file not written yet stays withheld, so no workflow creates it either).
    #[must_use]
    pub fn of(path: &Path) -> Self {
        let path = canonical_or_parent(path).unwrap_or_else(|| path.to_path_buf());
        let identity = file_identity(&path);
        Self { path, identity }
    }

    /// The file's device and inode, when the volume gives one.
    #[must_use]
    pub fn identity(&self) -> Option<(u64, u64)> {
        self.identity
    }

    /// The file's canonical path (or its canonical directory and its name, when it is missing).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether `path`, read as the filesystem reads it (links followed, a missing tail kept
    /// under its canonical directory), is this file.
    #[must_use]
    pub fn is_reached_by(&self, path: &Path) -> bool {
        let effective = canonical_or_parent(path);
        self.is(effective.as_deref().unwrap_or(path))
    }

    /// Whether `effective` (a canonical path) is this file.
    fn is(&self, effective: &Path) -> bool {
        effective == self.path
            || (self.identity.is_some() && file_identity(effective) == self.identity)
    }
}

/// `path` canonical when it exists, else its canonical directory joined to its name. An
/// identity of an operator's credential file or of a candidate path: no content is read.
fn canonical_or_parent(path: &Path) -> Option<PathBuf> {
    let direct = std::fs::canonicalize(path).ok(); // seam-bypass-ok: path identity only
    direct.or_else(|| {
        let parent = std::fs::canonicalize(path.parent()?).ok()?; // seam-bypass-ok: path identity only
        Some(parent.join(path.file_name()?))
    })
}

/// A device and inode as an identity. A volume that reports inode 0 gives none: its files are
/// compared by canonical path only, so two unrelated files on it are never one.
fn identity_of(dev: u64, ino: u64) -> Option<(u64, u64)> {
    (ino != 0).then_some((dev, ino))
}

/// The device and inode of the file at `path` (unix), the identity a link cannot fake.
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(path).ok()?; // seam-bypass-ok: file identity, no content
        identity_of(meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Whether `path` names a process's environment (`/proc/<pid>/environ`), where an env
/// credential lives: as written, or once links are followed (`/proc/self` is one).
#[must_use]
pub fn is_process_environment(path: &Path) -> bool {
    let real = std::fs::canonicalize(path); // seam-bypass-ok: path identity only
    is_environ(path) || real.is_ok_and(|real| is_environ(&real))
}

/// Whether `dev` is the device an opened identity reports for a handle on procfs (Linux, judged
/// by the handle's filesystem type, every mount alike).
#[must_use]
pub fn is_proc_device(dev: u64) -> bool {
    dev == nika_kernel::fs::PROCFS_DEVICE
}

/// Linux serves one environment at several paths (`/proc/<pid>/environ`,
/// `/proc/<pid>/task/<tid>/environ`, `/proc/thread-self/environ`): any path under `/proc/` whose
/// last component is `environ` is one.
fn is_environ(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::RootDir))
        && matches!(parts.next(), Some(Component::Normal(proc)) if proc == "proc")
        && matches!(path.components().next_back(), Some(Component::Normal(last)) if last == "environ")
        && path.components().count() > 3
}

/// Which direction of `permits.fs` an op needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FsAccess {
    /// A read (or the read phase of `edit`/`grep`).
    Read,
    /// A write (or the write phase of `edit`).
    Write,
}

impl FsAccess {
    const fn category(self) -> &'static str {
        match self {
            Self::Read => "permits.fs.read",
            Self::Write => "permits.fs.write",
        }
    }
}

/// The declared filesystem boundary the fs builtins enforce at run time.
///
/// Holds the `permits.fs` glob lists verbatim (gitignore-style · the spec
/// surface). `None` lists = a category that grants nothing once a boundary
/// is present; [`FsBoundary::unbounded`] = no boundary declared at all
/// (enforce nothing · the pre-permits floor).
#[derive(Debug, Clone, Default)]
pub struct FsBoundary {
    /// `Some` once a `permits:` block is declared (then every category is
    /// default-deny unless listed) · `None` = no boundary (enforce nothing).
    declared: bool,
    read: Vec<String>,
    write: Vec<String>,
    /// The project connections' credential files, refused to every read and write whatever
    /// the globs say (ADR-157 · NIKA-AUTH-012).
    withheld: std::sync::Arc<[WithheldFile]>,
    /// A connection reads its credential from the environment: `/proc/<pid>/environ` is
    /// refused too.
    withhold_environ: bool,
    /// The project files that declare connections, refused to every write whatever the globs
    /// say (ADR-157): a run that rewrote one could drop a connection, or hand its credential to
    /// a workflow, for every later run.
    kept: std::sync::Arc<[WithheldFile]>,
    /// Each place the engine's own folder is at (`~/.nika`, and the folder it names when it is a
    /// link): no workflow reads or writes there, whatever the globs say (`NIKA-AUTH-012`).
    engine: std::sync::Arc<[std::path::PathBuf]>,
    /// The run's reads under a standing consent record: a READ this boundary refuses on a path
    /// the record holds is a difference from the record's world (a held file replaced by a link
    /// out of the boundary, say), judged before the refusal returns, whichever builtin asked.
    standing: Option<std::sync::Arc<crate::standing_reads::StandingReads>>,
    /// The run's own file as a refusal names it; `None` when nothing named it.
    file: Option<std::sync::Arc<str>>,
    /// What each file above a child run grants: a path is reached only where every one of them
    /// grants the place too ([`Self::under`]). Empty for a run nothing called.
    callers: std::sync::Arc<[places::CallerGrants]>,
}

impl FsBoundary {
    /// The same boundary, its read refusals also judged against a standing consent record.
    #[must_use]
    pub(crate) fn with_standing(
        mut self,
        standing: Option<std::sync::Arc<crate::standing_reads::StandingReads>>,
    ) -> Self {
        self.standing = standing;
        self
    }

    /// No boundary declared — the fs builtins enforce nothing (today's
    /// floor). The dispatcher's default.
    #[must_use]
    pub fn unbounded() -> Self {
        Self::default()
    }

    /// A declared boundary from the workflow's `permits.fs` glob lists.
    /// Once declared, every direction is default-deny unless its glob list
    /// admits the (canonicalized) path.
    #[must_use]
    pub fn declared(read: Vec<String>, write: Vec<String>) -> Self {
        Self {
            declared: true,
            read,
            write,
            ..Self::default()
        }
    }

    /// This boundary, refusing every read and write of `files` and, when `environ`, of a
    /// process's environment: the project connections' credential stores (ADR-157), withheld
    /// whatever the globs say and whether or not a boundary is declared.
    #[must_use]
    pub fn withholding(mut self, files: Vec<WithheldFile>, environ: bool) -> Self {
        self.withheld = files.into();
        self.withhold_environ = environ;
        self
    }

    /// This boundary, refusing every read and write that reaches the engine's own folder at any
    /// of `places` (its home spelling, and where it leads when it is a link), whatever the globs
    /// say, declared or not.
    #[must_use]
    pub fn reserving(mut self, places: Vec<std::path::PathBuf>) -> Self {
        self.engine = places.into();
        self
    }

    /// This boundary, refusing every write of the project files in `files`, the ones that declare
    /// the project's connections (ADR-157), whatever the globs say.
    #[must_use]
    pub fn keeping(mut self, files: Vec<WithheldFile>) -> Self {
        self.kept = files.into();
        self
    }

    /// `Err` (`NIKA-AUTH-012`) when `identity`, read from a handle a backend OPENED for `path`,
    /// is a withheld credential file: the name was judged clean, the open landed on the store.
    pub(crate) fn refuse_opened(
        &self,
        path: &Path,
        identity: Option<(u64, u64)>,
    ) -> Result<(), BuiltinFailure> {
        // A file on procfs is a process's view: while the environment is withheld, none is read,
        // whatever name led to it (a parent folder swapped to `/proc/self` after the name check).
        if self.withhold_environ && identity.is_some_and(|(dev, _)| is_proc_device(dev)) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{}` opened a file of procfs, where a process's environment lives, while a \
                     project connection reads its credential from the environment · a workflow \
                     never reads it",
                    path.display()
                ),
            ));
        }
        let opened = identity.filter(|id| self.withheld.iter().any(|f| f.identity == Some(*id)));
        match opened {
            None => Ok(()),
            Some(_) => Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{}` opened the credential file of a project connection (judged on the open \
                     file, after a name on its way changed) · a workflow never reads it",
                    path.display()
                ),
            )),
        }
    }

    /// `Err` (`NIKA-AUTH-012`) when a backend opened `path` but could not say which file it
    /// opened while this boundary withholds a credential store: the read cannot be judged on its
    /// open file, so it fails closed. The host and room backends say, except on a volume that
    /// reports inode 0, which tells no file identity.
    pub(crate) fn refuse_unidentified(
        &self,
        path: &Path,
        identity: Option<(u64, u64)>,
    ) -> Result<(), BuiltinFailure> {
        if identity.is_some() || !self.withholds() {
            return Ok(());
        }
        Err(BuiltinFailure::new(
            AUTH_STORE,
            format!(
                "`{}` cannot be judged on its open file while a project connection's credential \
                 is withheld · this volume does not report which file was opened",
                path.display()
            ),
        ))
    }

    /// Whether this boundary withholds a credential store (a file or a process's environment),
    /// declared or not.
    pub(crate) fn withholds(&self) -> bool {
        !self.withheld.is_empty() || self.withhold_environ
    }

    /// `Err` (`NIKA-AUTH-012`) when `path` resolves to a withheld credential store.
    async fn refuse_withheld<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
    ) -> Result<(), BuiltinFailure> {
        if !self.withholds() {
            return Ok(());
        }
        let effective = resolve_effective(fs, Path::new(path)).await;
        if self.withheld.iter().any(|file| file.is(&effective)) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{path}` is the credential file of a project connection · a workflow never \
                     reads or writes it; the connection sends the credential itself"
                ),
            ));
        }
        if self.withhold_environ && (is_environ(&effective) || is_environ(Path::new(path))) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{path}` is a process environment, where a project connection's credential \
                     lives · a workflow never reads it"
                ),
            ));
        }
        Ok(())
    }

    /// `Err` when `path` reaches a folder no workflow reaches without a grant naming it, declared
    /// boundary or not: the engine's own folder (`NIKA-AUTH-012`), and, under a boundary that
    /// declares no grant at all, any state folder (`NIKA-AUTH-013`), as named or as resolved.
    async fn refuse_reserved<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
    ) -> Result<(), BuiltinFailure> {
        if self.engine.is_empty() && self.declared {
            return Ok(());
        }
        let landing = landing_of(fs, Path::new(path)).await;
        let words = || nika_cap::Landing::at(lexical_only(Path::new(path)));
        let landing = landing.unwrap_or_else(words);
        let effective = lexical_only(&landing.place);
        // In any letter case, as every place of the engine's folder is compared: on a file
        // system that folds case, `~/.NIKA` is `~/.nika`.
        let reserved = |place: &Path| {
            let folded = Path::new(&place.to_string_lossy().to_lowercase()).to_path_buf();
            (self.engine.iter())
                .any(|engine| folded.starts_with(engine.to_string_lossy().to_lowercase()))
        };
        // A folder the path makes and climbs out of is made there too.
        let mut touched = std::iter::once(&effective).chain(&landing.left);
        if let Some(effective) = touched.find(|place| reserved(place)) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{path}` resolves to `{}`, in the engine's own folder, or `~/.nika` cannot \
                     be followed to its folder · a workflow never reads or writes there; fix \
                     `~/.nika` when it is a link",
                    effective.display()
                ),
            ));
        }
        let in_state = nika_cap::names_state_folder(path)
            || nika_cap::names_state_folder(&effective.to_string_lossy());
        if !self.declared && in_state {
            return Err(BuiltinFailure::new(
                AUTH_STATE,
                format!(
                    "`{path}` lies in a `.nika/state` folder · a workflow reaches its own only \
                     through a literal `permits.fs` entry naming it, and this one declares none"
                ),
            ));
        }
        Ok(())
    }

    /// `Err` (`NIKA-AUTH-012`) when a write to `path` resolves to a project file that declares a
    /// connection (by its canonical path or its device and inode, so a link or another spelling
    /// reaches the same verdict), or names a project file at all, existing or not, in any letter
    /// case, while any is kept.
    async fn refuse_kept<F: FsReadDyn>(&self, fs: &F, path: &str) -> Result<(), BuiltinFailure> {
        if self.kept.is_empty() {
            return Ok(());
        }
        let effective = resolve_effective(fs, Path::new(path)).await;
        if self.kept.iter().any(|file| file.is(&effective)) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{path}` is a project file that declares the project's connections · a \
                     workflow never writes it; the operator edits it"
                ),
            ));
        }
        // A new project file would govern the next run of a workflow below it: none is created
        // or written while the project's connections are kept, in any letter case (Unicode
        // included). The judged write lane also judges the file a write lands on, by its device
        // and inode, against the project file of its folder, in every project (`project_file`).
        let named = |candidate: &Path| {
            (candidate.file_name().and_then(|name| name.to_str()))
                .is_some_and(nika_vocab::project::is_project_file_name)
        };
        if named(Path::new(path)) || named(&effective) {
            return Err(BuiltinFailure::new(
                AUTH_STORE,
                format!(
                    "`{path}` is named as a project file, and the project declares connections · \
                     a workflow never writes or creates one; the operator does"
                ),
            ));
        }
        Ok(())
    }

    /// Whether a boundary is in force (a `permits:` block was declared).
    #[must_use]
    pub fn is_declared(&self) -> bool {
        self.declared
    }

    fn globs(&self, access: FsAccess) -> &[String] {
        match access {
            FsAccess::Read => &self.read,
            FsAccess::Write => &self.write,
        }
    }

    /// Enforce the boundary for one fs op on `path`.
    ///
    /// `Ok(())` when no boundary is declared OR the EFFECTIVE (canonical)
    /// path is confined to a declared glob root for `access`. `Err` (the
    /// `NIKA-SEC-004` [`BuiltinFailure`]) when the resolved path escapes —
    /// the caller returns it INSTEAD of touching the filesystem.
    ///
    /// Resolution (the security core): symlinks + `..` are resolved against
    /// the real filesystem ([`landing_of`]) — a not-yet-existing write
    /// target is judged where it lands once its folders are made, so a
    /// legitimate NEW file inside the boundary is admitted while a `..` or a
    /// link that leads out is refused, a link that leads nowhere yet
    /// included. A path nothing can follow to its end is refused. The
    /// GRANT is judged by its effective path identity (NEP-0009 law 1 —
    /// [`grant_identity`]): the ancestor canonicalized, the FINAL component
    /// held lexical, so a symlink planted AT the grant literal between
    /// check and run cannot redirect the judgment (resolved-vs-resolved
    /// followed it — the measured 2026-08-08 hole, refused as
    /// `fs.path_mismatch`, never rewritten).
    pub(crate) async fn enforce<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
    ) -> Result<(), BuiltinFailure> {
        self.enforce_judged(fs, path, access, true, None).await
    }

    /// [`Self::enforce`] of one path a walk of `folder` found, or of a file named by its own
    /// bytes in `folder`: its refusal offers the folder with all it holds, never that one name.
    /// `None` is a path a person named.
    pub(crate) async fn enforce_within<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
        folder: Option<&str>,
    ) -> Result<(), BuiltinFailure> {
        self.enforce_judged(fs, path, access, true, folder).await
    }

    /// [`Self::enforce`] of the folder `root` a walk reads, or of the one file it names.
    pub(crate) async fn enforce_walk<F: FsReadDyn + FsMetaDyn>(
        &self,
        fs: &F,
        root: &str,
    ) -> Result<(), BuiltinFailure> {
        let one_file = matches!(fs.metadata(Path::new(root)).await, Ok(meta) if !meta.is_dir);
        let folder = (!one_file).then_some(root);
        self.enforce_judged(fs, root, FsAccess::Read, true, folder)
            .await
    }

    /// The at-open RE-judgment ([`JudgedFs`](crate::judged_fs::JudgedFs))
    /// — the same op's second enforcement, SILENT: the dispatch guard
    /// already witnessed the op's decision (one fs frame per op · a
    /// confirming allow recorded twice would charge one decision twice),
    /// and a refusal here stays the coded `NIKA-SEC-004` it always was.
    pub(crate) async fn enforce_unwitnessed<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
    ) -> Result<(), BuiltinFailure> {
        self.enforce_judged(fs, path, access, false, None).await
    }

    async fn enforce_judged<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
        witness: bool,
        within: Option<&str>,
    ) -> Result<(), BuiltinFailure> {
        let judged = self.enforce_access(fs, path, access, witness, within).await;
        // A held path the boundary refuses to read is a file (or folder) the record holds
        // that cannot be read: judged here, where every read guard and every at-open
        // re-judgment passes, so no builtin refuses it without the run being latched.
        if let (Err(_), FsAccess::Read, Some(standing)) = (&judged, access, &self.standing) {
            let _ = standing.check_failed(Path::new(path));
        }
        judged
    }

    async fn enforce_access<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
        witness: bool,
        within: Option<&str>,
    ) -> Result<(), BuiltinFailure> {
        // A credential store is withheld whatever the globs say, declared or not (ADR-157).
        self.refuse_withheld(fs, path).await?;
        if matches!(access, FsAccess::Write) {
            self.refuse_kept(fs, path).await?;
        }
        self.refuse_reserved(fs, path).await?;
        if !self.declared {
            return Ok(()); // no boundary in force · no decision to witness
        }
        let judged = self.judge_places(fs, path, access).await;
        if witness {
            judged.witness(path, access);
        }
        judged.settle(fs, path, access, within).await
    }

    /// Judge the folder an output with a made-up name goes to, before anything is paid for it:
    /// `Err` when no grant can hold a file there, whatever its name. A grant that may hold one
    /// leaves the judgment to the name ([`Self::enforce_output_in`]).
    pub(crate) async fn enforce_output_folder<F: FsReadDyn>(
        &self,
        fs: &F,
        folder: &str,
    ) -> Result<(), BuiltinFailure> {
        if !self.declared {
            return Ok(());
        }
        let judged = self.judge_folder(fs, folder).await;
        if !matches!(judged.verdict, FsVerdict::Admitted) {
            judged.witness(folder, FsAccess::Write);
        }
        (judged.settle(fs, folder, FsAccess::Write, Some(folder))).await
    }

    /// Make the folders `path` lacks, then judge the write again as the folders stand: a tool that
    /// makes a file goes through here between its judgment and its write. The outer error is the
    /// refusal, the inner one the folder that could not be made.
    pub(crate) async fn make_way<F: FsReadDyn + nika_kernel::io::fs::FsWriteDyn>(
        &self,
        fs: &F,
        path: &str,
    ) -> Result<Result<(), FsError>, BuiltinFailure> {
        let folder = (Path::new(path).parent()).filter(|folder| !folder.as_os_str().is_empty());
        if let Some(folder) = folder
            && let Err(error) = fs.create_dir_all(folder).await
        {
            return Ok(Err(error));
        }
        self.enforce_unwitnessed(fs, path, FsAccess::Write).await?;
        Ok(Ok(()))
    }

    /// #433 option C · create `path`'s parent directory WHEN the boundary
    /// declares this write tree — a `permits.fs.write` glob is the author's
    /// standing declaration that the tree is theirs to make, so the two
    /// artifact writers (`nika:write` · `nika:chart`) agree in the case that
    /// matters: declared-intent auto-creates, un-declared keeps each
    /// writer's own safety default. MUST be called only AFTER a passing
    /// [`enforce`](Self::enforce) for [`FsAccess::Write`] on this path — the
    /// confinement is proven there, so a declared boundary reaching here
    /// means the target is inside a write glob. No-op when no boundary is in
    /// force (best-effort · a real fs error surfaces on the write op itself).
    /// A path in a state folder makes no folder here: its write makes them
    /// through a descriptor held on an existing ancestor, never by path.
    pub(crate) async fn ensure_write_parent<F: FsReadDyn + nika_kernel::io::fs::FsWriteDyn>(
        &self,
        fs: &F,
        path: &str,
    ) {
        if !self.declared || in_state_folder(fs, path).await {
            return;
        }
        if let Some(parent) = Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            let _ = fs.create_dir_all(parent).await;
        }
    }
}

/// The glob walk of one file's `globs`, pure of side effect: the first
/// glob that admits wins, else the first state-folder grant that would
/// reach the path but may not admit anything, else the first exact grant
/// whose identity diverged (NEP-0009 law 2), else outside.
async fn judge_by<F: FsReadDyn>(
    fs: &F,
    globs: &[String],
    path: &str,
    effective: &Path,
) -> FsVerdict {
    // The state folder law (spec 10 §The state folder) judges only where a state folder is in
    // play; it runs boxed, so the judgment of every other path keeps its own small frame.
    if touches_state_folder(globs, path, effective) {
        return Box::pin(judge_state_folder(fs, globs, path, effective)).await;
    }
    let mut mismatch = None; // the first exact grant whose identity diverged
    for glob in globs {
        match confines(fs, glob, path, effective).await {
            ConfineVerdict::Admits => return FsVerdict::Admitted,
            ConfineVerdict::Outside => {}
            ConfineVerdict::IdentityMismatch(judged) => {
                mismatch = mismatch.or(Some(judged));
            }
        }
    }
    mismatch.map_or(FsVerdict::Outside, |judged| FsVerdict::Mismatch { judged })
}

/// Whether a state folder is in play for this judgment: the path names one as named or as
/// resolved, or a grant of this access spells one.
fn touches_state_folder(globs: &[String], path: &str, effective: &Path) -> bool {
    nika_cap::names_state_folder(path)
        || nika_cap::names_state_folder(&effective.to_string_lossy())
        || (globs.iter()).any(|glob| nika_cap::names_state_folder(glob))
}

/// [`judge_by`] where a state folder is in play: a grant that spells no state folder never
/// reaches a path in one, and a grant that names one admits nothing until the folder it names
/// is the project's own.
async fn judge_state_folder<F: FsReadDyn>(
    fs: &F,
    globs: &[String],
    path: &str,
    effective: &Path,
) -> FsVerdict {
    // A path is judged whole (spec 10 §The state folder): under a project root that is or lies
    // in a state folder, every path is in that folder, whatever grant reaches it.
    if let Some(why) = state_folder::nested_root_reach(fs, effective).await {
        return FsVerdict::Reserved { why };
    }
    let mut mismatch = None; // the first exact grant whose identity diverged
    let mut reserved = None; // why the first state-folder grant that reaches it may not admit
    // A path in a state folder is reached only by a grant that spells one (spec 10 §The
    // state folder): a wide glob never reaches into one. The path is judged as named and as
    // resolved, so a name that reaches a state folder through a link is that folder.
    let resolved = effective.to_string_lossy();
    let path_reserved =
        nika_cap::names_state_folder(path) || nika_cap::names_state_folder(&resolved);
    let reaching = (globs.iter()).filter(|glob| {
        nika_cap::state_folder_admits(glob, path) && nika_cap::state_folder_admits(glob, &resolved)
    });
    for glob in reaching {
        let confined = confines(fs, glob, path, effective).await;
        // A grant that names a state folder admits nothing until the folder it names is the
        // project's own, judged on the filesystem (spec 10 §The state folder).
        if nika_cap::names_state_folder(glob)
            && let Err(why) = state_folder::admits_grant(fs, glob).await
        {
            // Refused by this law too when a link on the grant's way is what leads to the path.
            let leads = resolve_effective(fs, Path::new(&literal_root(glob).0)).await;
            let reaches = !matches!(confined, ConfineVerdict::Outside)
                || path_reserved
                || effective.starts_with(lexical_only(&leads));
            if reaches {
                reserved = reserved.or(Some(why));
            }
            continue;
        }
        match confined {
            ConfineVerdict::Admits => return FsVerdict::Admitted,
            ConfineVerdict::Outside => {}
            ConfineVerdict::IdentityMismatch(judged) => {
                mismatch = mismatch.or(Some(judged));
            }
        }
    }
    if let Some(why) = reserved {
        return FsVerdict::Reserved { why };
    }
    mismatch.map_or(FsVerdict::Outside, |judged| FsVerdict::Mismatch { judged })
}

/// Where `path` lands, symlinks and `..` followed, once each folder it names and lacks is made:
/// the one answer every judgment of this crate reads ([`nika_cap::landing`], which the exec jail
/// asks too). `None` when nothing says where: a declared boundary refuses that path, and a grant
/// that leads there admits nothing.
///
/// An existing path canonicalizes directly, through the fs seam. A path whose tail does not exist
/// yet (the common `nika:write` of a new file) is its longest existing ancestor, canonicalized,
/// with the names after it: nothing stands there, so none is a link. A path that climbs (`..`) or
/// meets a link that leads nowhere yet is walked name by name, on the host the seam names: a tool
/// that makes the missing folders makes those names lead somewhere.
async fn landing_of<F: FsReadDyn>(fs: &F, path: &Path) -> Option<nika_cap::Landing> {
    if let Ok(canon) = fs.canonicalize(path).await {
        return Some(nika_cap::Landing::at(canon));
    }
    if path.components().any(|part| part == Component::ParentDir) {
        let from = if path.is_absolute() {
            Some(PathBuf::from("/"))
        } else {
            fs.canonicalize(Path::new(".")).await.ok()
        };
        // A file plane that names no absolute root holds no link of the host.
        if let Some(from) = from.filter(|from| from.is_absolute()) {
            return nika_cap::landing(&from, path, &places::look);
        }
    }
    // Walk up to the longest existing ancestor, collecting the trailing
    // (non-existent) components to fold back lexically.
    let mut trailing: Vec<Component<'_>> = Vec::new();
    let mut cur = path;
    let base = loop {
        if let Ok(base) = fs.canonicalize(cur).await {
            break base;
        }
        match cur.parent() {
            Some(parent) if parent != cur => {
                // Keep the LAST component (file_name OR a `..`/`.`) to fold.
                if let Some(last) = cur.components().next_back() {
                    trailing.push(last);
                }
                cur = parent;
            }
            // A relative path whose first component does not exist has an
            // implicit existing ancestor: the current directory. Anchor it
            // there before folding. Returning the relative spelling here
            // made identity depend on scheduling: a concurrent writer could
            // create the first component between target and grant resolution,
            // turning only the latter absolute and causing a false denial.
            // If the fs seam cannot resolve `.` (e.g. a deliberately minimal
            // mock), keep the old lexical fail-closed fallback.
            _ if path.is_relative() => {
                let Ok(cwd) = fs.canonicalize(Path::new(".")).await else {
                    return Some(nika_cap::Landing::at(lexical_only(path)));
                };
                trailing = path.components().rev().collect();
                break cwd;
            }
            // No existing ancestor on an absolute path (or an fs seam that
            // does not model its root): preserve the lexical identity.
            _ => return Some(nika_cap::Landing::at(lexical_only(path))),
        }
    };
    let first = (trailing.iter().rev()).find(|part| matches!(part, Component::Normal(_)));
    let is_link = |name: &Component<'_>| {
        base.is_absolute() && matches!(places::look(&base.join(name)), Standing::Link(_))
    };
    if first.is_some_and(is_link) {
        let rest: PathBuf = trailing.iter().rev().collect();
        return nika_cap::landing(&base, &rest, &places::look);
    }
    let place = fold_trailing(base, trailing.iter().rev());
    Some(nika_cap::Landing::at(place))
}

/// The place `path` lands on ([`landing_of`]), its words when nothing says where: for a judgment
/// that only compares places (a file no path opens is no file it protects).
async fn resolve_effective<F: FsReadDyn>(fs: &F, path: &Path) -> PathBuf {
    let landing = landing_of(fs, path).await;
    landing.map_or_else(|| lexical_only(path), |landing| landing.place)
}

/// Fold trailing path components onto an already-canonical base.
fn fold_trailing<'a>(base: PathBuf, comps: impl Iterator<Item = &'a Component<'a>>) -> PathBuf {
    let mut out = base;
    for comp in comps {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Last-resort lexical normalization when NO ancestor exists on disk
/// (e.g. a relative path under a cwd the mock fs doesn't model). Resolves
/// `.`/`..` purely textually — sound here only because nothing on this path
/// could be canonicalized anyway.
pub(crate) fn lexical_only(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The confinement verdict for one grant against an effective path — the
/// bool it replaces could not say WHY a refusal happened, and the
/// attestation needs the class (NEP-0009 law 3).
enum ConfineVerdict {
    /// The effective path IS the granted identity or descends from it.
    Admits,
    /// No part of the grant covers the effective path.
    Outside,
    /// The task named an EXACT grant verbatim yet the resolve landed
    /// elsewhere — the grant's final component is a planted symlink
    /// (NEP-0009 law 2: refuse, never rewrite). Carries the judged
    /// identity the attestation names.
    IdentityMismatch(PathBuf),
}

/// The boundary's judgment on one op, computed ONCE from the glob set —
/// the record AND the coded refusal derive from the same value, so the
/// attested `why` and the `NIKA-SEC-004` message can never drift apart
/// (NEP-0009 law 3 · one verdict on every enforcement arm, law 4).
enum FsVerdict {
    /// The effective identity stays inside a declared glob.
    Admitted,
    /// The resolved target is outside every declared glob for the access.
    Outside,
    /// An exact grant matched the path yet the resolve landed elsewhere
    /// (NEP-0009 law 2 · carries the judged identity the attestation names).
    Mismatch { judged: PathBuf },
    /// A grant that names a state folder would reach the path, and the folder it names is not
    /// the project's own on the filesystem (spec 10 §The state folder · carries why).
    Reserved { why: String },
    /// Nothing says where the path leads ([`nika_cap::landing`]): refused, never guessed.
    Undecided,
}

impl FsVerdict {
    /// The witness record's decision word.
    fn decision(&self) -> &'static str {
        match self {
            Self::Admitted => "allow",
            Self::Outside | Self::Mismatch { .. } | Self::Reserved { .. } | Self::Undecided => {
                "deny"
            }
        }
    }

    /// The witness record's one-line attestation.
    fn why(&self, effective: &Path, access: FsAccess) -> String {
        match self {
            Self::Admitted => "the effective identity stays inside the declared set".to_owned(),
            Self::Outside => format!(
                "the resolved target `{}` is outside the declared {} set",
                effective.display(),
                access.category()
            ),
            Self::Mismatch { judged } => format!(
                "the resolved target `{}` diverges from the judged grant `{judged}`",
                effective.display(),
                judged = judged.display(),
            ),
            Self::Undecided => format!(
                "nothing says where `{}` leads: the links on its way turn in a circle, or a \
                 folder there cannot be looked into",
                effective.display()
            ),
            Self::Reserved { why } => format!(
                "the resolved target `{}` lies under a state-folder grant that admits nothing: \
                 {why}",
                effective.display()
            ),
        }
    }
}

/// Whether `effective` (already canonical) is confined to `glob`'s declared
/// root, judging the grant by its effective path identity ([`grant_identity`]
/// — NEP-0009). `named` is the path the task asked for, used only to tell
/// a planted-symlink-at-the-grant (the task named the grant verbatim) from
/// an ordinary out-of-boundary miss. The root is the glob's longest LITERAL
/// directory prefix (the part before any `*`). Confinement = `effective` IS
/// the root identity or a descendant of it — the descendancy test a
/// literal-prefix string match fails to make.
async fn confines<F: FsReadDyn>(
    fs: &F,
    glob: &str,
    named: &str,
    effective: &Path,
) -> ConfineVerdict {
    let (root_lit, tail) = literal_root(glob);
    // Both sides compare in the lexically-folded form: a canonical
    // (real-fs) path is already folded, so this is a no-op there, and a
    // mocked/relative path keeps its literal identity (`./x` ≡ `x`) —
    // the identity judgment never forks on spelling.
    let effective = &lexical_only(effective);
    // The permit root is judged by its IDENTITY (ancestor canonicalized,
    // final component lexical — never the fully-resolved form that
    // follows a planted final symlink). A raw `canonicalize` also failed
    // CLOSED on a not-yet-existing target — the common `nika:write` of a
    // new file (and exactly what `nika check --infer-permits` emits):
    // `nika check` passed, `nika run` then died on NIKA-SEC-004. The
    // identity fold admits the declared new file/dir while a fake root
    // still resolves to a path no real effective path can match —
    // fail-closed preserved. (A `..` inside a permit literal — e.g.
    // `out/../secret/**` — resolves here too, WIDENING the declared
    // boundary; that is author responsibility, not an escape: the
    // boundary only ever ADMITS on a match · authors should write
    // canonical `permits.fs` paths.)
    let Some(canon_root) = grant_identity(fs, &root_lit).await else {
        return ConfineVerdict::Outside; // the grant names no place anyone can say
    };
    let Some(tail) = tail else {
        // An exact path (no wildcard) — the resolved target must BE the
        // grant's identity. The measured hole: the grant literal swapped
        // for a symlink BETWEEN check and run — resolved-vs-resolved
        // followed the plant on both sides and compared equal, serving
        // the out-of-bounds target through the in-process builtin the
        // sandbox never sees.
        if *effective == canon_root {
            return ConfineVerdict::Admits;
        }
        return if Path::new(named) == Path::new(&root_lit) {
            ConfineVerdict::IdentityMismatch(canon_root)
        } else {
            ConfineVerdict::Outside
        };
    };
    // Descendancy is NECESSARY but not SUFFICIENT. The wildcard half of the
    // permit is then re-applied to whatever the path has beyond the root.
    //
    // It used to be discarded. `literal_root` returned a bare `true` and this
    // arm admitted any descendant of the literal prefix, so `data/*.csv` meant
    // `data/**` and the extension was decoration. Measured on the published
    // 0.106.1, no attacker, no symlink, no traversal:
    //
    //     read:  ["data/*.csv"]  →  read  data/sub/deeper/private.key
    //     write: ["out/*.md"]    →  wrote out/sub/pwned.sh
    //
    // Both green at check with 0 hints, and the read's content landed in the
    // signed trace.
    //
    // The differential proptest that exists to catch exactly this drift was
    // scoped away from mid-pattern globs, on the grounds that "glob-pattern ⊆
    // permits-glob inclusion is not soundly decidable". That theorem is true
    // and it is about a different question: deciding whether one PATTERN is
    // contained in another. Here a CONCRETE resolved path is matched against
    // one pattern, which is ordinary glob matching and entirely decidable.
    // A correct theorem justified a shortcut on a problem it does not govern.
    let Ok(rest) = effective.strip_prefix(&canon_root) else {
        return ConfineVerdict::Outside;
    };
    // An empty remainder is the root itself: `<root>/**` admits it (zero
    // segments), `<root>/*` does not (it wants exactly one).
    if nika_cap::glob_admits(&tail, &rest.to_string_lossy()) {
        ConfineVerdict::Admits
    } else {
        ConfineVerdict::Outside
    }
}

/// Split a gitignore-style permit glob into its literal directory prefix and
/// the wildcard pattern that follows it.
///
/// `/data/in/**` → (`/data/in`, Some(`**`)) · `/var/*.log` → (`/var`,
/// Some(`*.log`)) · `/srv/*/cache/**` → (`/srv`, Some(`*/cache/**`)) ·
/// `/etc/x` → (`/etc/x`, None).
///
/// The prefix is resolved (symlinks and all) so the boundary is checked
/// against real filesystem identity; the TAIL is then matched lexically
/// against what remains. Returning the tail is the whole point: dropping it
/// — which the previous `(String, bool)` shape forced — turned every
/// wildcard permit into "any descendant of the literal prefix".
fn literal_root(glob: &str) -> (String, Option<String>) {
    if !glob.contains('*') {
        return (glob.to_owned(), None);
    }
    let mut root = PathBuf::new();
    let mut rest: Vec<String> = Vec::new();
    for comp in Path::new(glob).components() {
        let part = comp.as_os_str().to_string_lossy();
        if !rest.is_empty() || part.contains('*') {
            rest.push(part.into_owned());
        } else {
            root.push(comp.as_os_str());
        }
    }
    (root.to_string_lossy().into_owned(), Some(rest.join("/")))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn literal_root_splits_at_the_first_wildcard() {
        assert_eq!(
            literal_root("/data/in/**"),
            ("/data/in".to_owned(), Some("**".to_owned())),
            "trailing /** → the dir prefix, and the ** is KEPT"
        );
        // This one used to assert `true` for the second field, which is how a
        // test came to pin the fail-open: `*.log` was dropped, so the permit
        // admitted `/var/log/secrets/id_rsa`. The pattern must survive the
        // split or there is nothing left to enforce.
        assert_eq!(
            literal_root("/var/log/*.log"),
            ("/var/log".to_owned(), Some("*.log".to_owned())),
            "a *.ext segment ends the prefix and BECOMES the tail"
        );
        assert_eq!(
            literal_root("/etc/cron.d/x"),
            ("/etc/cron.d/x".to_owned(), None),
            "no wildcard → the whole path is literal"
        );
        assert_eq!(
            literal_root("/srv/*/cache/**"),
            ("/srv".to_owned(), Some("*/cache/**".to_owned())),
            "a mid-path wildcard keeps every following segment"
        );
    }

    #[test]
    fn lexical_only_resolves_dot_and_dotdot() {
        assert_eq!(lexical_only(Path::new("/a/b/../c")), PathBuf::from("/a/c"));
        assert_eq!(lexical_only(Path::new("/a/./b")), PathBuf::from("/a/b"));
        assert_eq!(
            lexical_only(Path::new("/a/b/../../x")),
            PathBuf::from("/x"),
            "two `..` climb two levels"
        );
    }

    #[test]
    fn fold_trailing_applies_parentdir_and_curdir() {
        let base = PathBuf::from("/real/base");
        let comps = [
            Component::Normal("sub".as_ref()),
            Component::Normal("f".as_ref()),
        ];
        assert_eq!(
            fold_trailing(base.clone(), comps.iter()),
            PathBuf::from("/real/base/sub/f")
        );
        let up = [Component::ParentDir, Component::Normal("out".as_ref())];
        assert_eq!(
            fold_trailing(base, up.iter()),
            PathBuf::from("/real/out"),
            "a trailing `..` pops the canonical base"
        );
    }

    #[test]
    fn unbounded_is_not_declared() {
        assert!(!FsBoundary::unbounded().is_declared());
        assert!(FsBoundary::declared(vec![], vec![]).is_declared());
    }
}

/// The SECURITY tests — proven against the REAL filesystem (`TokioFs`),
/// because the escape vectors (`..` + symlinks) only resolve through a true
/// `canonicalize`; `MockFs::canonicalize` is a no-op. Each test owns a
/// unique `/tmp` scratch dir (parallel-safe) and tears it down.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod fs_security_tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use nika_fs::{AnchoredFs, TokioFs};

    use super::{AUTH_STATE, FsAccess, FsBoundary};
    use crate::BuiltinFailure;

    static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

    /// A unique scratch dir under the system temp root, with an `allowed/`
    /// subtree that the boundary will admit and a sibling SECRET outside it.
    struct Scratch {
        root: std::path::PathBuf,
    }

    /// Best-effort cleanup for a test path that must start nonexistent.
    struct Cleanup(std::path::PathBuf);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Scratch {
        fn new() -> Self {
            let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("nika-permits-test-{}-{n}", std::process::id()));
            std::fs::create_dir_all(root.join("allowed/sub")).unwrap();
            std::fs::write(root.join("allowed/in.txt"), b"inside").unwrap();
            std::fs::write(root.join("allowed/sub/deep.txt"), b"deep").unwrap();
            std::fs::write(root.join("secret.txt"), b"outside the boundary").unwrap();
            Self { root }
        }

        /// `<root>/allowed/**` — the declared boundary glob (both directions).
        fn boundary(&self) -> FsBoundary {
            let glob = format!("{}/allowed/**", self.root.display());
            FsBoundary::declared(vec![glob.clone()], vec![glob])
        }

        fn path(&self, rel: &str) -> String {
            self.root.join(rel).to_string_lossy().into_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// The project anchored at the scratch root: relative paths and relative grants resolve
    /// there, as they do in a run.
    fn project(s: &Scratch) -> AnchoredFs {
        AnchoredFs::new(s.root.clone())
    }

    /// The own folder of the workflow `me`, read and written.
    fn own_folder() -> FsBoundary {
        let own = "./.nika/state/me/**".to_owned();
        FsBoundary::declared(vec![own.clone()], vec![own])
    }

    /// The code a judgment refused with, `None` on an admission.
    fn refused(judged: &Result<(), BuiltinFailure>) -> Option<&'static str> {
        judged.as_ref().err().map(|failure| failure.code)
    }

    #[tokio::test]
    async fn a_wide_glob_never_reaches_into_a_state_folder_at_run() {
        // Spec 10 §The state folder: a path in a `.nika/state` folder is reached only by a grant
        // that spells one, so `./**` refuses it and the own folder's glob admits it.
        let s = Scratch::new();
        let fs = project(&s);
        std::fs::create_dir_all(s.root.join(".nika/state/me")).unwrap();
        std::fs::write(s.root.join(".nika/state/me/cursor.json"), b"{}").unwrap();
        let file = "./.nika/state/me/cursor.json";
        let wide = "./**".to_owned();
        let wide_only = FsBoundary::declared(vec![wide.clone()], vec![wide.clone()]);
        assert!(wide_only.enforce(&fs, file, FsAccess::Read).await.is_err());
        assert!(wide_only.enforce(&fs, file, FsAccess::Write).await.is_err());
        assert!(
            (wide_only
                .enforce(&fs, "./allowed/in.txt", FsAccess::Read)
                .await)
                .is_ok(),
            "the wide glob still reaches every other path"
        );
        // Real directories all the way: the own folder's glob admits its files.
        let own = "./.nika/state/me/**".to_owned();
        let with_own = FsBoundary::declared(vec![wide, own.clone()], vec![own]);
        assert!(with_own.enforce(&fs, file, FsAccess::Read).await.is_ok());
        assert!(with_own.enforce(&fs, file, FsAccess::Write).await.is_ok());
    }

    #[tokio::test]
    async fn a_project_whose_root_lies_in_a_state_folder_holds_every_path_in_it() {
        // Spec 10 §The state folder: a path is judged whole, so in a project whose root lies in
        // the state folder of `w`, every path under that root, the workflow's own folder
        // included, is in that folder, which is never its own.
        let s = Scratch::new();
        let nested = s.root.join(".nika/state/w/proj");
        std::fs::create_dir_all(nested.join(".nika/state/me")).unwrap();
        std::fs::write(nested.join("data.txt"), b"x").unwrap();
        std::fs::write(nested.join(".nika/state/me/cursor.json"), b"{}").unwrap();
        let fs = AnchoredFs::new(std::fs::canonicalize(&nested).unwrap());
        let (wide, own) = ("./**".to_owned(), "./.nika/state/me/**".to_owned());
        let boundary = FsBoundary::declared(vec![wide.clone(), own.clone()], vec![wide, own]);
        for path in ["./data.txt", "./.nika/state/me/cursor.json"] {
            for access in [FsAccess::Read, FsAccess::Write] {
                let judged = boundary.enforce(&fs, path, access).await;
                assert_eq!(refused(&judged), Some(AUTH_STATE), "{path}: {judged:?}");
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_into_a_state_folder_is_that_folder_at_run() {
        // `./sub/link -> ./.nika/state/me`: the path names no state folder, the file it reaches
        // is in one, so a wide glob leaves it out and the own folder's grant reaches it.
        let s = Scratch::new();
        let fs = project(&s);
        std::fs::create_dir_all(s.root.join(".nika/state/me")).unwrap();
        std::fs::write(s.root.join(".nika/state/me/cursor.json"), b"{}").unwrap();
        std::fs::create_dir_all(s.root.join("sub")).unwrap();
        std::os::unix::fs::symlink(s.root.join(".nika/state/me"), s.root.join("sub/link")).unwrap();
        let file = "./sub/link/cursor.json";
        let wide = "./**".to_owned();
        let wide_only = FsBoundary::declared(vec![wide.clone()], vec![wide.clone()]);
        for access in [FsAccess::Read, FsAccess::Write] {
            let judged = wide_only.enforce(&fs, file, access).await;
            assert!(judged.is_err(), "{access:?}: {judged:?}");
        }
        assert!(
            (wide_only
                .enforce(&fs, "./allowed/in.txt", FsAccess::Read)
                .await)
                .is_ok(),
            "the wide glob still reaches every other path"
        );
        let own = "./.nika/state/me/**".to_owned();
        let with_own = FsBoundary::declared(vec![wide, own], vec![]);
        let judged = with_own.enforce(&fs, file, FsAccess::Read).await;
        assert!(judged.is_ok(), "{judged:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_state_folder_under_a_linked_ancestor_is_refused_at_run() {
        // `.nika/state` is a link to a folder outside the project: the own grant admits nothing
        // through it, by its name in the project or by the path it lands on.
        let s = Scratch::new();
        let away = Scratch::new();
        let fs = project(&s);
        std::fs::create_dir_all(away.root.join("me")).unwrap();
        std::fs::write(away.root.join("me/hosts.yml"), b"token: x").unwrap();
        std::fs::create_dir_all(s.root.join(".nika")).unwrap();
        std::os::unix::fs::symlink(&away.root, s.root.join(".nika/state")).unwrap();
        let boundary = own_folder();
        let landed = away.path("me/hosts.yml");
        for path in ["./.nika/state/me/hosts.yml", landed.as_str()] {
            for access in [FsAccess::Read, FsAccess::Write] {
                let judged = boundary.enforce(&fs, path, access).await;
                assert_eq!(
                    refused(&judged),
                    Some(AUTH_STATE),
                    "{path} {access:?}: {judged:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_state_folder_that_is_a_link_is_refused_at_run() {
        // `<name>` itself is a link, to a folder outside the project or inside it.
        for inside in [false, true] {
            let s = Scratch::new();
            let away = Scratch::new();
            let fs = project(&s);
            let target = if inside {
                s.root.join("allowed")
            } else {
                away.root.clone()
            };
            std::fs::write(target.join("cursor.json"), b"{}").unwrap();
            std::fs::create_dir_all(s.root.join(".nika/state")).unwrap();
            std::os::unix::fs::symlink(&target, s.root.join(".nika/state/me")).unwrap();
            let boundary = own_folder();
            for access in [FsAccess::Read, FsAccess::Write] {
                let judged = boundary
                    .enforce(&fs, "./.nika/state/me/cursor.json", access)
                    .await;
                assert_eq!(refused(&judged), Some(AUTH_STATE), "{inside}: {judged:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_state_folder_not_written_yet_is_admitted_and_its_write_creates_it() {
        // Before the first write nothing exists: `.nika`, `.nika/state` and `<name>` are all
        // absent, the write is admitted, and the folders it creates are its own.
        let s = Scratch::new();
        let fs = project(&s);
        let file = "./.nika/state/me/cursor.json";
        assert!(
            !s.root.join(".nika").exists(),
            "precondition: no `.nika` folder"
        );
        let boundary = own_folder();
        assert!(boundary.enforce(&fs, file, FsAccess::Write).await.is_ok());
        boundary.ensure_write_parent(&fs, file).await;
        assert!(
            !s.root.join(".nika").exists(),
            "a state folder's folders are made by its write, never by path ahead of it"
        );
        let judged = crate::judged_fs::JudgedFs::new(&fs, &boundary);
        nika_kernel::io::fs::FsWriteDyn::write(&judged, Path::new(file), b"{}")
            .await
            .unwrap();
        assert!(
            s.root.join(".nika/state/me").is_dir(),
            "the write creates its folder"
        );
        assert!(boundary.enforce(&fs, file, FsAccess::Read).await.is_ok());
        // `.nika` and `.nika/state` are real directories, another workflow's `<name>` is not
        // there yet: its first write is admitted too.
        let you = "./.nika/state/you/**".to_owned();
        let other = FsBoundary::declared(vec![], vec![you]);
        let judged = other
            .enforce(&fs, "./.nika/state/you/cursor.json", FsAccess::Write)
            .await;
        assert!(judged.is_ok(), "{judged:?}");
    }

    #[tokio::test]
    async fn a_state_folder_that_is_a_file_is_refused_at_run() {
        let s = Scratch::new();
        let fs = project(&s);
        std::fs::create_dir_all(s.root.join(".nika")).unwrap();
        std::fs::write(s.root.join(".nika/state"), b"not a folder").unwrap();
        let judged = own_folder()
            .enforce(&fs, "./.nika/state/me/cursor.json", FsAccess::Write)
            .await;
        assert_eq!(refused(&judged), Some(AUTH_STATE), "{judged:?}");
    }

    #[tokio::test]
    async fn a_grant_that_spells_a_state_folder_otherwise_admits_nothing_at_run() {
        // An absolute spelling of the own folder is not the own entry, byte for byte.
        let s = Scratch::new();
        let fs = project(&s);
        std::fs::create_dir_all(s.root.join(".nika/state/me")).unwrap();
        std::fs::write(s.root.join(".nika/state/me/cursor.json"), b"{}").unwrap();
        let absolute = format!("{}/.nika/state/me/**", s.root.display());
        let boundary = FsBoundary::declared(vec![absolute], vec![]);
        let judged = boundary
            .enforce(&fs, &s.path(".nika/state/me/cursor.json"), FsAccess::Read)
            .await;
        assert_eq!(refused(&judged), Some(AUTH_STATE), "{judged:?}");
    }

    #[tokio::test]
    async fn declared_write_tree_creates_the_parent() {
        // #433 option C · a `permits.fs.write` glob for `allowed/**` is the
        // author's declaration that the tree is theirs to make, so a new
        // sub-directory under it is created (both writers inherit this via
        // the guarded seam · uniform declared-intent behavior).
        let s = Scratch::new();
        let fs = TokioFs;
        let target = s.path("allowed/newdir/x.txt");
        let parent = s.path("allowed/newdir");
        assert!(!std::path::Path::new(&parent).exists(), "precondition");
        s.boundary().ensure_write_parent(&fs, &target).await;
        assert!(
            std::path::Path::new(&parent).exists(),
            "the declared write tree's parent is created"
        );
    }

    #[tokio::test]
    async fn concurrent_parent_creation_keeps_relative_write_identity_stable() {
        // The image-fx batch race measured on Linux CI: one fan-out item
        // resolved its target while `out/` did not exist, then its sibling
        // created `out/darkroom/` before the same judgment resolved the grant.
        // The target stayed relative while the grant became absolute, so two
        // spellings of the SAME path compared unequal and NIKA-SEC-004 fired.
        let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::path::PathBuf::from(format!(".nika-permits-race-{}-{n}", std::process::id()));
        let _cleanup = Cleanup(root.clone());
        let target = root.join("out/darkroom/sunset.png");
        let named = target.to_string_lossy().into_owned();
        let boundary =
            FsBoundary::declared(vec![], vec![format!("{}/out/darkroom/*", root.display())]);
        let fs = TokioFs;

        // First half of `enforce_judged`: no ancestor exists yet.
        let effective = super::resolve_effective(&fs, &target).await;
        // The sibling task wins the scheduler here and creates the grant root.
        std::fs::create_dir_all(root.join("out/darkroom")).unwrap();
        // Second half: resolving the grant after that creation must still
        // compare equal to the already-resolved target.
        let verdict = super::judge_by(&fs, &boundary.write, &named, &effective).await;
        assert!(
            matches!(verdict, super::FsVerdict::Admitted),
            "parent creation cannot change path identity: effective={}",
            effective.display()
        );
    }

    #[tokio::test]
    async fn undeclared_boundary_creates_no_parent() {
        // No boundary in force (engine floor) → the helper is a no-op; each
        // writer keeps its own default (write gates on `create_dirs`, chart
        // uses the atomic seam · the un-declared corner, unchanged).
        let s = Scratch::new();
        let fs = TokioFs;
        let target = s.path("allowed/nope/y.txt");
        FsBoundary::unbounded()
            .ensure_write_parent(&fs, &target)
            .await;
        assert!(
            !std::path::Path::new(&s.path("allowed/nope")).exists(),
            "no boundary declared → nothing created"
        );
    }

    #[tokio::test]
    async fn traversal_out_of_boundary_is_blocked() {
        // `<root>/allowed/../secret.txt` resolves to `<root>/secret.txt`,
        // OUTSIDE the `allowed/**` boundary → NIKA-SEC-004 (both directions).
        let s = Scratch::new();
        let fs = TokioFs;
        let p = s.path("allowed/../secret.txt");
        let read = s.boundary().enforce(&fs, &p, FsAccess::Read).await;
        assert!(
            matches!(read, Err(ref f) if f.code == super::SEC_DENIED),
            "{read:?}"
        );
        // a WRITE traversal to a new file outside is blocked too.
        let pw = s.path("allowed/../TRAVERSED.txt");
        let write = s.boundary().enforce(&fs, &pw, FsAccess::Write).await;
        assert!(
            matches!(write, Err(ref f) if f.code == super::SEC_DENIED),
            "{write:?}"
        );
    }

    #[tokio::test]
    async fn the_denial_names_the_access_category() {
        // The boundary error names the ACCESS CATEGORY (read/write · the
        // `FsAccess::category` projection) so the author knows WHICH permit class
        // refused — not a generic « outside the boundary ».
        let s = Scratch::new();
        let fs = TokioFs;
        let read = s
            .boundary()
            .enforce(&fs, &s.path("allowed/../secret.txt"), FsAccess::Read)
            .await;
        assert!(
            matches!(&read, Err(f) if f.message.contains("read")),
            "the read denial names « read »: {read:?}"
        );
        let write = s
            .boundary()
            .enforce(&fs, &s.path("allowed/../X.txt"), FsAccess::Write)
            .await;
        assert!(
            matches!(&write, Err(f) if f.message.contains("write")),
            "the write denial names « write »: {write:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_escape_is_blocked() {
        // A symlink INSIDE the boundary pointing at the parent — reading
        // THROUGH it must resolve to the real (outside) target and refuse.
        let s = Scratch::new();
        let link = s.root.join("allowed/link");
        std::os::unix::fs::symlink(&s.root, &link).unwrap();
        let fs = TokioFs;
        let through = format!("{}/allowed/link/secret.txt", s.root.display());
        let got = s.boundary().enforce(&fs, &through, FsAccess::Read).await;
        assert!(
            matches!(got, Err(ref f) if f.code == super::SEC_DENIED),
            "a symlink that escapes the boundary must be refused: {got:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_exact_grant_swapped_to_a_symlink_is_refused() {
        // The measured 2026-08-08 hole (NEP-0009 on the builtin arm): the
        // grant's OWN literal is replaced by a symlink BETWEEN check and
        // run. The floor re-judged the path the task NAMED — and both
        // sides of the resolved-vs-resolved comparison followed the same
        // plant, so the swapped grant compared equal and was admitted.
        // The identity judgment holds the grant's FINAL component
        // lexical: the judged form cannot be redirected.
        let s = Scratch::new();
        let grant = s.path("allowed/swapped.txt");
        std::fs::write(&grant, b"honest").unwrap();
        let boundary = FsBoundary::declared(vec![grant.clone()], vec![]);
        let fs = TokioFs;
        // The honest tree admits — the instrument is qualified (the
        // grant works before the pivot).
        assert!(
            boundary.enforce(&fs, &grant, FsAccess::Read).await.is_ok(),
            "the honest grant admits"
        );
        // The pivot: the grant literal becomes a symlink OUT of the
        // judged tree.
        std::fs::remove_file(&grant).unwrap();
        std::os::unix::fs::symlink(s.root.join("secret.txt"), &grant).unwrap();
        let got = boundary.enforce(&fs, &grant, FsAccess::Read).await;
        assert!(
            matches!(got, Err(ref f) if f.code == super::SEC_DENIED),
            "a swapped exact grant refuses, never follows: {got:?}"
        );
        // NEP-0009 law 3 — the refusal names the judged prefix and the
        // resolved target, in the exec arm's `fs.path_mismatch` voice.
        let Err(f) = got else { panic!("refused above") };
        assert!(f.message.contains("fs.path_mismatch"), "{f:?}");
        assert!(f.message.contains("secret.txt"), "{f:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_exact_grant_symlink_is_refused_even_pointing_inside() {
        // NEP-0009 backwards-compat: a grant whose final component is a
        // symlink changes verdict EVEN when the target stays inside the
        // tree — divergence, not escape, is the trigger (the exec arm's
        // parity: « final-component symlink to a sibling refused »). The
        // author declares the effective path instead.
        let s = Scratch::new();
        let link = s.path("allowed/alias.txt");
        std::os::unix::fs::symlink(s.root.join("allowed/in.txt"), &link).unwrap();
        let boundary = FsBoundary::declared(vec![link.clone()], vec![]);
        let fs = TokioFs;
        let got = boundary.enforce(&fs, &link, FsAccess::Read).await;
        assert!(
            matches!(got, Err(ref f) if f.code == super::SEC_DENIED),
            "a symlinked grant literal refuses even pointing inside: {got:?}"
        );
        // …while the SAME target declared by its effective path admits.
        let direct = FsBoundary::declared(vec![s.path("allowed/in.txt")], vec![]);
        assert!(
            direct
                .enforce(&fs, &s.path("allowed/in.txt"), FsAccess::Read)
                .await
                .is_ok(),
            "the effective path declared directly admits"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_glob_root_swapped_to_a_symlink_is_refused() {
        // Platform parity (NEP-0009 law 4) on the GLOB arm: the exec
        // arm's `judge_identity` refuses a symlink at the glob's literal
        // ROOT (bwrap would mount the target); the builtin arm judged
        // the root fully-resolved and followed the plant. The identity
        // judgment holds the root's final component lexical, so the
        // swapped tree no longer confines anything.
        let s = Scratch::new();
        let fs = TokioFs;
        // The honest tree admits (instrument qualification).
        assert!(
            s.boundary()
                .enforce(&fs, &s.path("allowed/in.txt"), FsAccess::Read)
                .await
                .is_ok(),
            "the honest glob root admits"
        );
        // The pivot: the glob's root dir becomes a symlink to the parent
        // (which holds the out-of-boundary secret).
        std::fs::remove_dir_all(s.root.join("allowed")).unwrap();
        std::os::unix::fs::symlink(&s.root, s.root.join("allowed")).unwrap();
        let through = s.path("allowed/secret.txt");
        let got = s.boundary().enforce(&fs, &through, FsAccess::Read).await;
        assert!(
            matches!(got, Err(ref f) if f.code == super::SEC_DENIED),
            "a swapped glob root refuses: {got:?}"
        );
    }

    #[tokio::test]
    async fn legit_read_inside_boundary_is_allowed() {
        let s = Scratch::new();
        let fs = TokioFs;
        let p = s.path("allowed/in.txt");
        assert!(
            s.boundary().enforce(&fs, &p, FsAccess::Read).await.is_ok(),
            "an existing file inside the boundary reads"
        );
    }

    /// Every `*` of a grant segment is a wildcard at run, as it is at check.
    /// Measured on 0.125.2: `./*Part*/**` refused a folder named
    /// `1 - Part One (001-032)` (`NIKA-SEC-004`), only the first star being
    /// read.
    #[tokio::test]
    async fn a_grant_segment_with_several_stars_admits_the_folder_it_names() {
        let s = Scratch::new();
        let part = "1 - Part One (001-032)";
        std::fs::create_dir_all(s.root.join(part).join("c1")).unwrap();
        std::fs::write(s.root.join(part).join("c1/01.webp"), b"webp").unwrap();
        let boundary =
            FsBoundary::declared(vec![format!("{}/*Part*/**", s.root.display())], vec![]);
        let fs = TokioFs;
        for rel in [part.to_owned(), format!("{part}/c1/01.webp")] {
            assert!(
                boundary
                    .enforce(&fs, &s.path(&rel), FsAccess::Read)
                    .await
                    .is_ok(),
                "`*Part*/**` admits {rel}"
            );
        }
        let outside = boundary
            .enforce(&fs, &s.path("allowed/in.txt"), FsAccess::Read)
            .await;
        assert!(
            matches!(outside, Err(ref f) if f.code == super::SEC_DENIED),
            "a folder without `Part` stays outside: {outside:?}"
        );
    }

    /// A starred segment of a grant (`*.*`, `*`) is never the parent
    /// segment `..`. A grant that declares one level up (`../*.*/**`) names
    /// the dotted folders beside the working directory: the run resolves
    /// `../../x` two levels up and refuses it, and the check's predicate,
    /// where the second `..` meets the starred segment, answers the same.
    /// The paths are only resolved, never opened.
    #[tokio::test]
    async fn check_and_run_agree_that_a_starred_segment_is_not_the_parent_segment() {
        let fs = TokioFs;
        for grant in ["../*.*/**", "../*/**"] {
            let mut permits = nika_cap::Permits::new();
            permits.fs = Some(nika_cap::FsPermits::new(vec![grant.to_owned()], vec![]));
            let boundary = FsBoundary::declared(vec![grant.to_owned()], vec![]);
            for (path, admitted) in [
                ("../../x", false),
                ("../../v1.2/x", false),
                ("../v1.2/x", true),
            ] {
                let run = boundary.enforce(&fs, path, FsAccess::Read).await;
                assert_eq!(run.is_ok(), admitted, "run: `{grant}` and {path}: {run:?}");
                assert_eq!(
                    permits.allows_path(path, false),
                    admitted,
                    "check: `{grant}` and {path}"
                );
            }
        }
    }

    #[tokio::test]
    async fn legit_new_file_write_inside_boundary_is_allowed() {
        // The not-yet-existing write target must be ADMITTED when it lands
        // inside the boundary (the longest-existing-ancestor resolution).
        let s = Scratch::new();
        let fs = TokioFs;
        let p = s.path("allowed/sub/brand-new.txt");
        assert!(
            s.boundary().enforce(&fs, &p, FsAccess::Write).await.is_ok(),
            "a new file inside the boundary is writable"
        );
        // even one whose PARENT dir does not exist yet (create_dirs path).
        let deep = s.path("allowed/fresh-dir/deeper/new.txt");
        assert!(
            s.boundary()
                .enforce(&fs, &deep, FsAccess::Write)
                .await
                .is_ok(),
            "a new file under a not-yet-created dir inside the boundary is writable"
        );
    }

    #[tokio::test]
    async fn exact_file_write_permit_admits_its_own_not_yet_existing_file() {
        // `permits.fs.write: ["<root>/allowed/report.json"]` — an EXACT path
        // (no wildcard) for a file that does NOT exist yet (the common
        // nika:write-a-new-file case · and EXACTLY what `nika check
        // --infer-permits` emits). It MUST admit a write to that file.
        // Regression: the permit root was canonicalized whole, so a
        // not-yet-existing target failed closed → NIKA-SEC-004 — `nika check`
        // passed but `nika run` died on the tool's own inferred permit.
        let s = Scratch::new();
        let fs = TokioFs;
        let target = s.path("allowed/report.json"); // inside allowed/ · uncreated
        let boundary = FsBoundary::declared(vec![], vec![target.clone()]);
        assert!(
            boundary
                .enforce(&fs, &target, FsAccess::Write)
                .await
                .is_ok(),
            "an exact-file write permit must admit writing exactly that new file"
        );
        // The exact match is PRECISE — a sibling under allowed/ is NOT admitted
        // by a single-file permit (no accidental directory widening).
        let other = s.path("allowed/other.json");
        assert!(
            matches!(
                boundary.enforce(&fs, &other, FsAccess::Write).await,
                Err(ref f) if f.code == super::SEC_DENIED
            ),
            "an exact-file permit admits ONLY that file, not a sibling"
        );
    }

    #[tokio::test]
    async fn dotdot_that_stays_inside_is_allowed() {
        // `<root>/allowed/sub/../in.txt` resolves back to `<root>/allowed/
        // in.txt` — INSIDE the boundary, so it is admitted (a `..` is not
        // an escape unless it actually climbs out).
        let s = Scratch::new();
        let fs = TokioFs;
        let p = s.path("allowed/sub/../in.txt");
        assert!(
            s.boundary().enforce(&fs, &p, FsAccess::Read).await.is_ok(),
            "a `..` that stays inside the boundary is fine"
        );
    }

    #[tokio::test]
    async fn an_undeclared_boundary_enforces_nothing() {
        // The pre-permits floor: no boundary declared → any path passes
        // (the engine floor is the only gate · spec §permits).
        let s = Scratch::new();
        let fs = TokioFs;
        let outside = s.path("secret.txt");
        assert!(
            FsBoundary::unbounded()
                .enforce(&fs, &outside, FsAccess::Read)
                .await
                .is_ok(),
            "no boundary → nothing to enforce"
        );
    }

    #[tokio::test]
    async fn a_declared_boundary_with_empty_lists_denies_by_default() {
        // `permits: {}` (declared · no fs lists) → default-deny: even an
        // in-tree path is refused because nothing is granted.
        let s = Scratch::new();
        let fs = TokioFs;
        let inside = s.path("allowed/in.txt");
        let denied = FsBoundary::declared(vec![], vec![])
            .enforce(&fs, &inside, FsAccess::Read)
            .await;
        assert!(
            matches!(denied, Err(ref f) if f.code == super::SEC_DENIED),
            "{denied:?}"
        );
    }

    #[tokio::test]
    async fn a_nonexistent_boundary_root_grants_nothing() {
        // A glob whose literal root does not exist cannot confine anything
        // (fail-closed) — a path is refused rather than wrongly admitted.
        let s = Scratch::new();
        let fs = TokioFs;
        let glob = format!("{}/does-not-exist/**", s.root.display());
        let boundary = FsBoundary::declared(vec![glob], vec![]);
        let p = s.path("allowed/in.txt");
        let denied = boundary.enforce(&fs, &p, FsAccess::Read).await;
        assert!(
            matches!(denied, Err(ref f) if f.code == super::SEC_DENIED),
            "{denied:?}"
        );
    }

    #[tokio::test]
    async fn the_helper_resolves_existing_paths_through_canonicalize() {
        // Path::canonicalize on macOS resolves /tmp → /private/tmp: the
        // boundary root is canonicalized on BOTH sides, so the symlinked
        // temp root compares by its real location (no false escape).
        let s = Scratch::new();
        let fs = TokioFs;
        let resolved = super::resolve_effective(&fs, Path::new(&s.path("allowed/in.txt"))).await;
        assert!(
            resolved.is_absolute() && resolved.ends_with("allowed/in.txt"),
            "resolved to a real absolute path: {resolved:?}"
        );
    }
}

/// The fs boundary DIFFERENTIAL — the static checker and the runtime enforcer
/// decide the `permits.fs` boundary the same way on the CANONICAL glob forms.
///
/// `nika_cap::Permits::allows_path` (what `nika check`/`permits_fit` consults)
/// and this crate's `FsBoundary::enforce` (what refuses at effect time) once
/// read: « two independent implementations · they share no code, so a common
/// bug would have to be born twice ». They drifted instead, in the permissive
/// direction, and the differential below was scoped away from exactly the
/// forms that broke — so it ran green while `data/*.csv` granted `data/**` on
/// the published binary. Both now decide through the ONE predicate
/// `nika_cap::glob_admits`, the arrangement hosts have always had via
/// `nika_types::net::host_glob_matches`.
///
/// What this proptest guards now is the part that legitimately still differs:
/// the runtime resolves the permit root against the real filesystem before
/// matching. On a symlink-free `MockFs` (canonicalize is a no-op) that
/// resolution is the identity, so the two verdicts must agree exactly — over
/// every tail form, mid-pattern included.
///
/// The old scoping cited `crate::effect`'s « glob-pattern ⊆ permits-glob
/// inclusion is not soundly decidable ». That is a true statement about
/// containment between two PATTERNS. Both sides here match a CONCRETE path
/// against ONE pattern, which is ordinary glob matching and entirely
/// decidable — a correct theorem waived a proof obligation it did not govern,
/// and the fail-open lived in the gap.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod fs_boundary_differential {
    use nika_cap::{FsPermits, Permits};
    use nika_kernel_mock::MockFs;
    use proptest::prelude::*;

    use super::{FsAccess, FsBoundary};

    fn seg() -> impl Strategy<Value = String> {
        prop_oneof!["a", "b", "sub", "x"].prop_map(String::from)
    }

    /// A CANONICAL fs permit glob · `<segs>/**` (recursive) or a literal
    /// `<segs>` · never a mid-pattern `*` (the known non-decidable form).
    /// The glob TAIL. The generator used to emit `**` or nothing, which is
    /// why the fail-open survived it: `*`, `*.csv` and `*/x` were never
    /// generated, and those are the forms where the runtime discarded the
    /// pattern and admitted the whole subtree.
    fn tail() -> impl Strategy<Value = Option<String>> {
        prop_oneof![
            Just(None),                     // a literal path · no wildcard
            Just(Some("**".to_owned())),    // any descendant, any depth
            Just(Some("*".to_owned())),     // exactly one segment
            Just(Some("*.csv".to_owned())), // one segment, by extension
            Just(Some("*/x".to_owned())),   // MID-PATTERN · the excluded class
            Just(Some("*/**".to_owned())),  // one segment, then any depth
            Just(Some("*u*".to_owned())),   // two stars in one segment
            Just(Some("s*b*".to_owned())),  // two stars, the last one final
        ]
    }

    fn canon_glob() -> impl Strategy<Value = String> {
        (prop::collection::vec(seg(), 1..3), tail()).prop_map(|(segs, tail)| {
            let base = segs.join("/");
            tail.map_or(base.clone(), |t| format!("{base}/{t}"))
        })
    }

    fn glob_list() -> impl Strategy<Value = Vec<String>> {
        prop::collection::vec(canon_glob(), 0..3)
    }

    fn path() -> impl Strategy<Value = String> {
        prop::collection::vec(seg(), 1..4).prop_map(|s| s.join("/"))
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

        #[test]
        fn static_and_runtime_agree_on_canonical_fs_globs(
            read in glob_list(),
            write in glob_list(),
            p in path(),
            is_write in any::<bool>(),
        ) {
            // static side · nika-cap · the predicate `nika check` consults
            let mut permits = Permits::new();
            permits.fs = Some(FsPermits::new(read.clone(), write.clone()));
            let static_allows = permits.allows_path(&p, is_write);

            // runtime side · this crate · what refuses at effect time. MockFs
            // canonicalize is a no-op, so enforce folds lexically (symlink-free).
            let boundary = FsBoundary::declared(read, write);
            let access = if is_write { FsAccess::Write } else { FsAccess::Read };
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let runtime_allows = rt.block_on(boundary.enforce(&MockFs::new(), &p, access)).is_ok();

            prop_assert_eq!(static_allows, runtime_allows);
        }
    }
}

#[cfg(test)]
#[path = "permits/withheld_tests.rs"]
mod withheld_tests;
