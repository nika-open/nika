// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `JudgedFs` · the builtin arm's fd-pin, closing the enforce→open race
//! window NEP-0009 law 6 left declared (the builtin-side follow-on).
//!
//! The dispatch guard enforces the `permits.fs` boundary and THEN the op
//! opens the path. Between the two, a parallel task of the same run can
//! swap the judged file for a symlink: a plain `open(2)` follows it and
//! serves the swapped target through the in-process builtin no sandbox
//! sees (the parallel sibling of the sequenced 2026-08-08 pivot).
//! `JudgedFs` wraps the production fs for every builtin READ:
//!
//! 1. the named path is re-enforced at open time · the same coded
//!    `NIKA-SEC-004` judgment as the guard, so the window shrinks to the
//!    stretch between that judgment and the syscall;
//! 2. the open is the BACKEND's own pin ([`FsReadDyn::read_pinned`]) · the
//!    host backend opens the final component `O_NOFOLLOW` (the kernel
//!    refuses a symlinked name inside the open syscall itself, atomically),
//!    a rooted room refuses a symlink at any component, and a backend with
//!    no pin answers its typed `PinUnavailable` · no host path of the same
//!    name is ever opened behind the backend;
//! 3. on `SymlinkRefused` the path is canonicalized and the RESOLVED TARGET
//!    is re-judged, then read through the pin again · a pre-existing
//!    INSIDE-pointing symlink admitted under a glob grant is still served
//!    (the no-regression rule), a swapped one refuses coded. The loop is
//!    hard-bounded ([`MAX_HOPS`]): a symlink storm refuses instead of
//!    hanging, and an unresolvable path (a ↔ b) is the coded refusal.
//!
//! The WRITE lane needs no pin: the production write is temp-file +
//! rename, and `rename(2)` REPLACES a symlinked destination (it never
//! follows it) · the executed write is always the judged path's own inode
//! exchange, and nothing the destination NAME pointed to is ever opened.
//! The write lane is judged on the file it lands on instead: a project file,
//! under its own name or under another name the volume opens as one, is
//! never written. The write lands in its folder's canonical path, judged by
//! name and by device and inode before the write and after a write that
//! created the file ([`FsBoundary::judge_landing`]).
//!
//! Declared gaps. What a pin covers is the backend's statement: the host
//! backend's `O_NOFOLLOW` pins the FINAL component only · a swapped
//! ANCESTOR directory mid-path is still followed by the kernel; that
//! residual belongs to the exec arm's `--bind-fd` mount follow-on class.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use nika_kernel::io::fs::{
    BoundedRead, FileMetadata, FsError, FsListDyn, FsMetaDyn, FsReadDyn, FsWriteDyn,
};

use crate::BuiltinFailure;
use crate::permits::{FsAccess, FsBoundary, Landing, SEC_DENIED, StateRecord};
use crate::standing_reads::StandingReads;

/// The hard bound on the re-judge loop · a path that keeps resolving to a
/// symlink past this many hops is a storm: refuse, never hang.
const MAX_HOPS: u8 = 8;

/// The judged fs view one guarded op runs against: `inner` does the I/O,
/// `boundary` owns the judgment (always `permits.fs.read` · the pin guards
/// the READ lane; writes keep the atomic lane, judged beside the project
/// file of their folder).
pub(crate) struct JudgedFs<'a, F> {
    inner: &'a F,
    boundary: &'a FsBoundary,
    /// The run's reads under a standing consent record (or in witness of one): every read,
    /// existence probe and listing is checked against its inventory, on the bytes before any
    /// decoding. `None` outside such a run.
    standing: Option<&'a StandingReads>,
    /// The engine's record of closed runs' writes into state folders: every read of a state
    /// folder is served only the bytes it holds, a resumed run's write there is refused, and a
    /// closed run's write adds its bytes. `None` outside a run that carries one.
    state: Option<&'a StateRecord>,
}

impl<'a, F> JudgedFs<'a, F> {
    /// Wrap `inner` so every read is boundary-judged at open time and
    /// fd-pinned against the enforce→open swap (NEP-0009 law 6).
    pub(crate) fn new(inner: &'a F, boundary: &'a FsBoundary) -> Self {
        Self {
            inner,
            boundary,
            standing: None,
            state: None,
        }
    }

    /// The same view, its reads also checked against a standing consent record's inventory.
    pub(crate) fn with_standing(mut self, standing: Option<&'a StandingReads>) -> Self {
        self.standing = standing;
        self
    }

    /// The same view, its state folder reads and writes judged against the engine's record.
    pub(crate) fn with_state(mut self, state: Option<&'a StateRecord>) -> Self {
        self.state = state;
        self
    }

    /// A read's outcome: a failure is judged against the inventory first (a file the record
    /// holds that cannot be read is a difference), then returned as it was, or as the latch's
    /// refusal when the failure latched the run.
    fn unless_failed<T>(&self, path: &Path, read: Result<T, FsError>) -> Result<T, FsError> {
        read.map_err(|error| match self.standing.map(|s| s.check_failed(path)) {
            Some(Err(latched)) => latched,
            _ => error,
        })
    }

    /// The bytes a read hands the workflow, once checked against the inventory.
    fn checked(&self, path: &Path, bytes: Bytes) -> Result<Bytes, FsError> {
        if let Some(standing) = self.standing {
            standing.check_read(path, &bytes)?;
        }
        Ok(bytes)
    }

    /// Once the run is latched (a read found the world a standing consent record bound changed
    /// after its gate), every operation of the judged view refuses: no read is served, no
    /// probe answered, no write landed, whatever the call was doing.
    fn halted(&self) -> Result<(), FsError> {
        self.standing
            .map_or(Ok(()), StandingReads::refuse_if_halted)
    }

    /// A folder a listing or a walk could not open: a missing one is judged as absent (a folder
    /// the record holds that is gone is a difference); the error is returned as it was, or as the
    /// latch's refusal when it latched the run.
    fn missing_folder(&self, path: &Path, error: FsError) -> FsError {
        match (&error, self.standing) {
            (FsError::NotFound { .. }, Some(standing)) => {
                match standing.check_exists(path, false) {
                    Err(latched) => latched,
                    Ok(()) => error,
                }
            }
            _ => error,
        }
    }

    /// An existence probe's answer, checked against the inventory: a disagreement after a gate
    /// latches the run (the call is refused on its way out).
    fn probed(&self, path: &Path, exists: bool) -> Result<(), FsError> {
        self.standing
            .map_or(Ok(()), |standing| standing.check_exists(path, exists))
    }
}

impl<F: FsReadDyn> JudgedFs<'_, F> {
    /// The judged read. A DECLARED boundary is judged at open time and
    /// pinned. An UNDECLARED boundary judges no glob: when it withholds
    /// nothing, the read delegates verbatim (the pre-permits floor · this
    /// is also what keeps a virtual mock fs byte-identical, its paths
    /// having no real disk to open); when it withholds a credential store,
    /// the read is judged on the file it opened ([`Self::read_withheld`]).
    async fn read_bytes(&self, path: &Path) -> Result<Bytes, FsError> {
        self.halted()?;
        let read = if self.boundary.is_declared() {
            self.read_pinned(path).await.map_err(PinError::into_fs)
        } else {
            match self.read_withheld(path).await {
                Ok(Some(bytes)) => Ok(bytes),
                Ok(None) => self.inner.read(path).await,
                Err(e) => Err(e),
            }
        };
        let bytes = self.unless_failed(path, read)?;
        let bytes = self.checked(path, bytes)?;
        self.state_checked(path, bytes).await
    }

    /// The judged string read · same delegation law, then the pinned
    /// bytes decoded (non-UTF-8 stays the `InvalidData` class the ops
    /// already map, e.g. `NIKA-BUILTIN-READ-003`).
    async fn read_string(&self, path: &Path) -> Result<String, FsError> {
        self.halted()?;
        let read = if self.boundary.is_declared() {
            self.read_pinned(path).await.map_err(PinError::into_fs)
        } else {
            match self.read_withheld(path).await {
                Ok(Some(bytes)) => Ok(bytes),
                Ok(None) if self.standing.is_none() && self.state.is_none() => {
                    return self.inner.read_to_string(path).await;
                }
                // Under a record the bytes are checked before they are decoded.
                Ok(None) => self.inner.read(path).await,
                Err(e) => Err(e),
            }
        };
        let bytes = self.unless_failed(path, read)?;
        let bytes = self.checked(path, bytes)?;
        let bytes = self.state_checked(path, bytes).await?;
        String::from_utf8(bytes.to_vec()).map_err(|e| FsError::InvalidData {
            path: path.display().to_string(),
            reason: e.to_string(),
        })
    }

    /// The bytes a read hands the workflow, once the state folder record holds them.
    async fn state_checked(&self, path: &Path, bytes: Bytes) -> Result<Bytes, FsError> {
        if let Some(state) = self.state {
            state.check_read(self.inner, path, &bytes).await?;
        }
        Ok(bytes)
    }

    /// The read under an UNDECLARED boundary that withholds a credential
    /// store (ADR-157): the name is judged against the withheld stores, read
    /// through the backend's pin, and the file the pin OPENED is judged on
    /// its identity, so an ancestor swapped between the judgment and the
    /// open cannot land the read on a credential file. A symlinked name is
    /// still followed, its target judged the same way. `Ok(None)` when the
    /// boundary withholds nothing, or when the backend has no pin (a virtual
    /// backend has no disk to swap): the caller then reads as before.
    async fn read_withheld(&self, path: &Path) -> Result<Option<Bytes>, FsError> {
        if !self.boundary.withholds() {
            return Ok(None);
        }
        match self.read_pinned(path).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(PinError::Fs(FsError::PinUnavailable { .. })) => Ok(None),
            Err(other) => Err(other.into_fs()),
        }
    }

    /// The pinned read: re-judge at open time, then the backend's own pin
    /// with the bounded resolve-and-re-judge loop.
    async fn read_pinned(&self, path: &Path) -> Result<Bytes, PinError> {
        // 1 · the at-open re-judgment · the same helper, the same coded
        // refusal as the dispatch guard — UNWITNESSED: the guard already
        // journaled this op's decision (one fs frame per op).
        self.boundary
            .enforce_unwitnessed(self.inner, &path.to_string_lossy(), FsAccess::Read)
            .await
            .map_err(PinError::Denied)?;
        let mut current = path.to_path_buf();
        let mut hops = 0u8;
        loop {
            match self.inner.read_pinned_identified(&current).await {
                Ok((bytes, identity)) => {
                    // The open is judged again on the handle: an ancestor swapped between the
                    // judgment and the open cannot land the read on a credential file.
                    self.boundary
                        .refuse_opened(&current, identity)
                        .map_err(PinError::Denied)?;
                    return Ok(bytes);
                }
                Err(FsError::SymlinkRefused { .. }) => {
                    if hops == MAX_HOPS {
                        return Err(PinError::Denied(storm_refusal(path)));
                    }
                    hops += 1;
                    // 3 · the final component is a symlink AT OPEN TIME:
                    // resolve it and re-judge the TARGET, never the name.
                    let resolved =
                        self.inner
                            .canonicalize(&current)
                            .await
                            .map_err(|ce| match ce {
                                // A dangling link keeps today's file-not-found
                                // verdict · nothing is ever opened on this arm.
                                FsError::NotFound { .. } => PinError::Fs(ce),
                                // A loop (a ↔ b) cannot canonicalize: fail
                                // closed, coded.
                                other => PinError::Denied(loop_refusal(&current, &other)),
                            })?;
                    self.boundary
                        .enforce_unwitnessed(
                            self.inner,
                            &resolved.to_string_lossy(),
                            FsAccess::Read,
                        )
                        .await
                        .map_err(PinError::Denied)?;
                    current = resolved;
                }
                Err(e) => return Err(PinError::Fs(e)),
            }
        }
    }
}

/// A refusal the judged view carried inside an `Io` error, back under its own code: the
/// boundary's `NIKA-SEC-004`, a withheld credential store's `NIKA-AUTH-012`, the state folder
/// record's `NIKA-AUTH-013`, or a standing consent record's world changed (`NIKA-SEC-010`).
/// Every other error stays the op's to map.
pub(crate) fn judged_refusal(error: &FsError) -> Option<BuiltinFailure> {
    if let Some(changed) = crate::standing_reads::world_changed_refusal(error) {
        return Some(changed);
    }
    let FsError::Io { reason } = error else {
        return None;
    };
    [
        SEC_DENIED,
        crate::permits::AUTH_STORE,
        crate::permits::AUTH_STATE,
    ]
    .into_iter()
    .find_map(|code| {
        let message = reason.strip_prefix(code)?.strip_prefix(" · ")?;
        Some(BuiltinFailure::new(code, message))
    })
}

/// The pin's own coded refusal for the path that cannot be resolved at
/// open time (a ↔ b loop · an unreadable component): the exec arm's
/// `fs.path_mismatch` voice (NEP-0009 law 3), the `NIKA-SEC-004` class
/// exactly as `permits.rs` · fail-closed, the cause carried verbatim.
fn loop_refusal(named: &Path, cause: &FsError) -> BuiltinFailure {
    BuiltinFailure::new(
        SEC_DENIED,
        format!(
            "fs.path_mismatch · `{}` cannot be resolved at open time ({cause}) · \
             the open keeps meeting a symlink and the resolve failed · refused \
             (NEP-0009 law 6)",
            named.display()
        ),
    )
}

/// The coded refusal for the hop-bound storm: the path kept redirecting
/// past [`MAX_HOPS`] re-opens.
fn storm_refusal(named: &Path) -> BuiltinFailure {
    BuiltinFailure::new(
        SEC_DENIED,
        format!(
            "fs.path_mismatch · `{}` keeps redirecting past {MAX_HOPS} hops · \
             a symlink storm at open time · refused (NEP-0009 law 6)",
            named.display()
        ),
    )
}

/// The pin's two failure planes. The fs-trait channel carries only
/// [`FsError`], and the op downstream owns the mapping of the ORDINARY
/// kinds (`NotFound` → its `NIKA-BUILTIN-READ-001` &c) · so the CODED
/// boundary refusal flattens into [`FsError::Io`] with its full
/// `<code> · <message>` voice preserved in the reason text. The
/// attestation survives (law 3); the bare-code wire shape stays with the
/// guard's early refusal, which is exactly where a non-raced swap lands.
enum PinError {
    /// The coded `NIKA-SEC-004` refusal (what `enforce` or the pin made).
    Denied(BuiltinFailure),
    /// An ordinary fs error · the op's own code mapping owns it.
    Fs(FsError),
}

impl PinError {
    fn into_fs(self) -> FsError {
        match self {
            Self::Denied(f) => FsError::Io {
                reason: format!("{} · {}", f.code, f.message),
            },
            Self::Fs(e) => e,
        }
    }
}

impl<F: FsReadDyn + FsWriteDyn> JudgedFs<'_, F> {
    /// The judged regular removal (builtins-v0.1.md `§nika:remove_file`): the
    /// WRITE boundary re-judged at removal time, UNWITNESSED (the dispatch
    /// guard witnessed this op's one decision), then the backend's own
    /// regular-only removal, never the raw `remove_file`.
    ///
    /// Two layers so a late refusal keeps its kind: the OUTER error is the
    /// authority refusal itself (`NIKA-SEC-004`, never flattened into an
    /// `FsError` the caller would report as the tool's own failure), the
    /// INNER result is the permitted operation's outcome.
    pub(crate) async fn remove_regular(
        &self,
        path: &Path,
    ) -> Result<Result<(), FsError>, BuiltinFailure> {
        self.boundary
            .enforce_unwitnessed(self.inner, &path.to_string_lossy(), FsAccess::Write)
            .await?;
        // A resumed run removes nothing in a state folder, as it writes nothing there.
        if let Err(refused) = self.state_write(path).await {
            return Err(judged_refusal(&refused).unwrap_or_else(|| {
                BuiltinFailure::new(crate::permits::AUTH_STATE, refused.to_string())
            }));
        }
        if let Err(halted) = self.halted() {
            return Ok(Err(halted));
        }
        Ok(self.inner.remove_regular_file(path).await)
    }
}

impl<F: FsReadDyn> FsReadDyn for JudgedFs<'_, F> {
    async fn read(&self, path: &Path) -> Result<Bytes, FsError> {
        self.read_bytes(path).await
    }

    async fn read_to_string(&self, path: &Path) -> Result<String, FsError> {
        self.read_string(path).await
    }

    async fn exists(&self, path: &Path) -> bool {
        if self.halted().is_err() {
            return false;
        }
        let exists = self.inner.exists(path).await;
        // A disagreement after a gate latches the run; the dispatcher refuses the call.
        let _ = self.probed(path, exists);
        exists
    }

    /// Resolution is the engine's own (the boundary's judgment, the walk's report of the folders
    /// it left out): it hands the workflow no file, so it is not judged against a standing
    /// consent record; a latched run still refuses it.
    async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
        self.halted()?;
        self.inner.canonicalize(path).await
    }

    /// The contained read: the same at-open re-judgment as every judged read, then the
    /// backend's own contained walk, which refuses a link at any component rather than
    /// resolving it, so there is no resolve-and-re-judge loop. The withheld credential stores
    /// are judged whether or not a boundary is declared (ADR-157): by name before the walk, then
    /// on the identity of the file the walk OPENED, so a name swapped between the two (a hard
    /// link renamed in, a parent folder swapped) or a handle on procfs while the environment is
    /// withheld is refused, and its bytes never come back.
    async fn read_contained(&self, path: &Path, limit: u64) -> Result<BoundedRead, FsError> {
        self.halted()?;
        let contained = self.read_contained_judged(path, limit).await;
        // Every refusal and failure of the bounded read is judged against the record first.
        let read = self.unless_failed(path, contained)?;
        if let Some(standing) = self.standing {
            match &read {
                BoundedRead::Whole(bytes) => standing.check_read(path, bytes)?,
                BoundedRead::Over { len } => standing.check_over(path, *len)?,
                // A form a later kernel adds is not judged by this build: fail closed.
                _ => standing.unknown_read(path)?,
            }
        }
        if let (Some(state), BoundedRead::Whole(bytes)) = (self.state, &read) {
            state.check_read(self.inner, path, bytes).await?;
        }
        Ok(read)
    }
}

impl<F: FsReadDyn> JudgedFs<'_, F> {
    /// `path` as named, its `.` and `..` folded, under the canonical project root when relative,
    /// with the walk's own macOS aliases expanded: never the place its folders resolve to, so the
    /// held walk meets a link on the way. A root that cannot be resolved refuses the write.
    async fn named_place(&self, path: &Path) -> Result<std::path::PathBuf, FsError> {
        let folded = crate::permits::lexical_only(path);
        let named = if folded.is_absolute() {
            folded
        } else {
            let root = self.inner.canonicalize(Path::new(".")).await;
            let root = root.map_err(|error| {
                state_refusal(&format!(
                    "the project root cannot be resolved ({error}): no state folder is written"
                ))
            })?;
            root.join(folded)
        };
        Ok(alias_expanded(named))
    }

    /// Before a write: a resumed run never writes a state folder.
    pub(crate) async fn state_write(&self, path: &Path) -> Result<(), FsError> {
        match self.state {
            Some(state) => state.check_write(self.inner, path).await,
            None => Ok(()),
        }
    }

    /// The bounded read's own judgments: the at-open re-judgment, the backend's contained walk,
    /// then the withheld stores judged on the identity of the file the walk opened.
    async fn read_contained_judged(&self, path: &Path, limit: u64) -> Result<BoundedRead, FsError> {
        let refused = |denied| PinError::Denied(denied).into_fs();
        (self.boundary)
            .enforce_unwitnessed(self.inner, &path.to_string_lossy(), FsAccess::Read)
            .await
            .map_err(refused)?;
        let (read, identity) = self.inner.read_contained_identified(path, limit).await?;
        self.boundary
            .refuse_unidentified(path, identity)
            .map_err(refused)?;
        self.boundary
            .refuse_opened(path, identity)
            .map_err(refused)?;
        Ok(read)
    }
}

/// The judged view's carrier of an `NIKA-AUTH-013` refusal: `judged_refusal` reads it back under
/// its code.
fn state_refusal(message: &str) -> FsError {
    FsError::Io {
        reason: format!("{} · {message}", crate::permits::AUTH_STATE),
    }
}

/// `path` with macOS's inherited `/var`, `/tmp` and `/etc` aliases expanded to their fixed
/// `/private/*` targets, as the held walk expands them; unchanged elsewhere.
fn alias_expanded(path: std::path::PathBuf) -> std::path::PathBuf {
    if cfg!(target_os = "macos") {
        for alias in ["/var", "/tmp", "/etc"] {
            if path.starts_with(alias) {
                return Path::new("/private").join(path.strip_prefix("/").unwrap_or(&path));
            }
        }
    }
    path
}

impl<F: FsReadDyn + FsWriteDyn + FsMetaDyn> JudgedFs<'_, F> {
    /// Before a write: the coded refusal (flattened as every judged refusal
    /// is) when `path` is a project file under any name; otherwise where the
    /// write lands.
    async fn before_write(&self, path: &Path) -> Result<Landing, FsError> {
        (self.boundary)
            .judge_landing(self.inner, path)
            .await
            .map_err(|denied| PinError::Denied(denied).into_fs())
    }

    /// Land `contents` at `target`, the canonical place the judgment found for `path`. A file of a
    /// state folder lands there only when `path` as named ([`Self::named_place`]) is that place,
    /// with no link and no `..` after one on the way (`NIKA-AUTH-013` otherwise), and through a
    /// descriptor held on its folder, opened without following a link: a folder swapped for a
    /// link, before or after the judgment, never redirects the write, and a link at the name is
    /// replaced. `exclusive` creates only where absent.
    async fn land(
        &self,
        path: &Path,
        target: &Path,
        contents: &[u8],
        exclusive: bool,
    ) -> Result<(), FsError> {
        if crate::permits::in_state_folder(self.inner, &path.to_string_lossy()).await {
            let named = self.named_place(path).await?;
            if crate::permits::lexical_only(&named) != crate::permits::lexical_only(target) {
                return Err(state_refusal(&format!(
                    "`{}` lands at `{}`, which is not where its path names it: a state folder's \
                     file is written only where its path names it, with no link, no `..` after \
                     one and no other letter case on the way",
                    path.display(),
                    target.display()
                )));
            }
            let name = named.file_name().and_then(|name| name.to_str());
            let (Some(folder), Some(name)) = (named.parent(), name) else {
                return Err(FsError::InvalidData {
                    path: named.display().to_string(),
                    reason: "a state folder's file names no folder and entry".to_owned(),
                });
            };
            return self
                .inner
                .write_in_folder(folder, name, contents, exclusive)
                .await;
        }
        if exclusive {
            self.inner.write_new(target, contents).await
        } else {
            self.inner.write(target, contents).await
        }
    }

    /// After a write landed: a closed run's bytes join the state folder record.
    async fn state_landed(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        match self.state {
            Some(state) => state.landed(self.inner, path, contents).await,
            None => Ok(()),
        }
    }

    /// After the write landed: the coded refusal when it created a file no
    /// workflow writes (removed first, while still the file judged).
    async fn after_write(&self, path: &Path, landing: &Landing) -> Result<(), FsError> {
        (self.boundary)
            .judge_landed(self.inner, path, landing)
            .await
            .map_err(|denied| PinError::Denied(denied).into_fs())
    }
}

impl<F: FsReadDyn + FsWriteDyn + FsMetaDyn> FsWriteDyn for JudgedFs<'_, F> {
    /// The atomic temp+rename lane replaces (never follows) a symlinked
    /// destination, so no pin is needed. The write lands in its folder's
    /// canonical path, and the file it lands on is judged beside the project
    /// file of that folder, before the write and after a write that created
    /// it; an error of the write names the path as written.
    async fn write(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        self.halted()?;
        self.state_write(path).await?;
        let landing = self.before_write(path).await?;
        (self.land(path, &landing.target, contents, false).await)
            .map_err(|error| landing.spelled(error, path))?;
        self.after_write(path, &landing).await?;
        self.state_landed(path, contents).await
    }

    /// The exclusive write, judged as `write` is.
    async fn write_new(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        self.halted()?;
        self.state_write(path).await?;
        let landing = self.before_write(path).await?;
        (self.land(path, &landing.target, contents, true).await)
            .map_err(|error| landing.spelled(error, path))?;
        self.after_write(path, &landing).await?;
        self.state_landed(path, contents).await
    }

    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        self.halted()?;
        // A resumed run makes no folder in a state folder, as it writes no file there.
        self.state_write(path).await?;
        self.inner.create_dir_all(path).await
    }

    async fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        self.halted()?;
        self.state_write(path).await?;
        self.inner.remove_file(path).await
    }

    /// Forwarded VERBATIM so a wrapped backend's regular-only removal is
    /// reached, never the refusing default. The callable goes through
    /// [`JudgedFs::remove_regular`], which re-judges the write boundary first.
    async fn remove_regular_file(&self, path: &Path) -> Result<(), FsError> {
        self.halted()?;
        self.state_write(path).await?;
        self.inner.remove_regular_file(path).await
    }
}

impl<F: FsMetaDyn> FsMetaDyn for JudgedFs<'_, F> {
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError> {
        self.halted()?;
        let found = self.inner.metadata(path).await;
        match &found {
            Ok(_) => self.probed(path, true)?,
            Err(FsError::NotFound { .. }) => self.probed(path, false)?,
            Err(_) => {}
        }
        found
    }
}

impl<F: FsListDyn> FsListDyn for JudgedFs<'_, F> {
    async fn list_dir(&self, path: &Path) -> Result<Vec<PathBuf>, FsError> {
        self.halted()?;
        let entries = match self.inner.list_dir(path).await {
            Ok(entries) => entries,
            Err(error) => return Err(self.missing_folder(path, error)),
        };
        if let Some(standing) = self.standing {
            standing.check_listing(path, &entries)?;
        }
        Ok(entries)
    }

    async fn glob(&self, root: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError> {
        self.halted()?;
        let matches = match self.inner.glob(root, pattern).await {
            Ok(matches) => matches,
            Err(error) => return Err(self.missing_folder(root, error)),
        };
        if let Some(standing) = self.standing {
            standing.check_glob(root, pattern, &matches)?;
        }
        Ok(matches)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use bytes::Bytes;
    use nika_fs::{EffectLedger, OwnedDir, RoomLimits, RootedFs, TokioFs};
    use nika_kernel::io::fs::{FsError, FsReadDyn};
    use nika_kernel_mock::MockFs;

    use super::*;
    use crate::permits::SEC_DENIED;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// A unique scratch dir (parallel-safe) holding an `allowed/` subtree
    /// the boundary admits and an `oob/` sibling with the secret · the
    /// permits.rs `fs_security_tests` fixture shape, with the outside tree
    /// named for what it is.
    struct Scratch {
        root: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("nika-judged-{}-{n}", std::process::id()));
            // Created exclusively and owned from here: only a root this test made is removed.
            std::fs::create_dir(&root).expect("HARNESS_INVALID: the scratch root is not ours");
            let scratch = Self { root };
            std::fs::create_dir_all(scratch.root.join("allowed")).unwrap();
            std::fs::create_dir_all(scratch.root.join("oob")).unwrap();
            std::fs::write(scratch.root.join("allowed/real.txt"), b"inside-bytes").unwrap();
            std::fs::write(scratch.root.join("oob/secret.txt"), b"secret-bytes").unwrap();
            scratch
        }

        /// `<root>/allowed/**` · the declared READ boundary glob.
        fn boundary(&self) -> FsBoundary {
            FsBoundary::declared(vec![format!("{}/allowed/**", self.root.display())], vec![])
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

    #[tokio::test]
    async fn an_honest_regular_file_read_is_served() {
        // The control: a plain file under the declared boundary reads,
        // byte-exact, both read forms.
        let s = Scratch::new();
        let fs = TokioFs;
        let boundary = s.boundary();
        let judged = JudgedFs::new(&fs, &boundary);
        let bytes = judged.read(&s.root.join("allowed/real.txt")).await.unwrap();
        assert_eq!(&bytes[..], b"inside-bytes");
        let text = judged
            .read_to_string(&s.root.join("allowed/real.txt"))
            .await
            .unwrap();
        assert_eq!(text, "inside-bytes");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_backend_pin_never_serves_a_symlink_target() {
        // THE primitive, now the backend's: the host pin refuses a symlinked
        // final component typed, inside the open · the target's bytes never
        // come back.
        let s = Scratch::new();
        let link = s.root.join("allowed/link.txt");
        std::os::unix::fs::symlink(s.root.join("allowed/real.txt"), &link).unwrap();
        // Control: an honest file reads whole through the same pin.
        let honest = TokioFs
            .read_pinned(&s.root.join("allowed/real.txt"))
            .await
            .unwrap();
        assert_eq!(&honest[..], b"inside-bytes");
        let err = TokioFs
            .read_pinned(&link)
            .await
            .expect_err("a symlinked final component must never be followed");
        assert!(
            matches!(err, FsError::SymlinkRefused { .. }),
            "the typed refusal: {err:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_inside_pointing_symlink_under_a_glob_grant_is_served() {
        // The no-regression rule: a PRE-EXISTING symlink whose target
        // stays inside the boundary is admitted under the glob grant ·
        // the ELOOP arm resolves it, re-judges the TARGET (inside), and
        // serves the resolved path pinned.
        let s = Scratch::new();
        let link = s.root.join("allowed/link.txt");
        std::os::unix::fs::symlink(s.root.join("allowed/real.txt"), &link).unwrap();
        let fs = TokioFs;
        let boundary = s.boundary();
        let judged = JudgedFs::new(&fs, &boundary);
        let bytes = judged.read(&link).await.unwrap();
        assert_eq!(&bytes[..], b"inside-bytes", "the inside link is served");
        let text = judged.read_to_string(&link).await.unwrap();
        assert_eq!(text, "inside-bytes");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_outside_pointing_symlink_is_refused_coded() {
        // `./allowed/leak.txt` → `./oob/secret.txt`: the at-open judgment
        // refuses with the `NIKA-SEC-004` class · zero secret bytes.
        let s = Scratch::new();
        let link = s.root.join("allowed/leak.txt");
        std::os::unix::fs::symlink(s.root.join("oob/secret.txt"), &link).unwrap();
        let fs = TokioFs;
        let boundary = s.boundary();
        let judged = JudgedFs::new(&fs, &boundary);
        let err = judged.read(&link).await.expect_err("the escape refuses");
        let text = err.to_string();
        assert!(text.contains(SEC_DENIED), "the coded class: {text}");
        assert!(
            !text.contains("secret-bytes"),
            "zero secret bytes surface: {text}"
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn a_symlink_loop_is_a_bounded_coded_refusal() {
        // a ↔ b: the path never resolves · the refusal is coded and the
        // call RETURNS (the test completing is the no-hang proof).
        let s = Scratch::new();
        let a = s.root.join("allowed/a");
        let b = s.root.join("allowed/b");
        std::os::unix::fs::symlink(&b, &a).unwrap();
        std::os::unix::fs::symlink(&a, &b).unwrap();
        let fs = TokioFs;
        let boundary = s.boundary();
        let judged = JudgedFs::new(&fs, &boundary);
        let err = judged.read(&a).await.expect_err("a loop refuses");
        let text = err.to_string();
        assert!(
            text.contains(SEC_DENIED) && text.contains("fs.path_mismatch"),
            "the bounded coded refusal: {text}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_exact_grant_swapped_to_a_symlink_before_the_read_is_refused_coded() {
        // The 2026-08-08 pivot shape at the WRAPPER plane: the grant
        // `./allowed.txt` admitted while a real file, then swapped to a
        // symlink to the outside secret before the read · the at-open
        // re-judgment holds the grant's final component lexical, so the
        // divergence refuses coded.
        let s = Scratch::new();
        let grant = s.root.join("allowed.txt");
        std::fs::write(&grant, b"honest").unwrap();
        let boundary = FsBoundary::declared(vec![s.path("allowed.txt")], vec![]);
        let fs = TokioFs;
        // Instrument qualification: the honest grant reads.
        let honest = JudgedFs::new(&fs, &boundary).read(&grant).await.unwrap();
        assert_eq!(&honest[..], b"honest");
        // The pivot.
        std::fs::remove_file(&grant).unwrap();
        std::os::unix::fs::symlink(s.root.join("oob/secret.txt"), &grant).unwrap();
        let err = JudgedFs::new(&fs, &boundary)
            .read(&grant)
            .await
            .expect_err("the swapped grant refuses");
        let text = err.to_string();
        assert!(
            text.contains(SEC_DENIED) && text.contains("fs.path_mismatch"),
            "the coded mismatch refusal: {text}"
        );
        assert!(
            !text.contains("secret-bytes"),
            "zero secret bytes surface: {text}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_undeclared_boundary_delegates_and_follows_the_link() {
        // The pre-permits floor: no boundary declared · nothing is judged,
        // nothing is pinned, the read follows (today's exact behavior, and
        // what the unbounded grep test asserts one plane up).
        let s = Scratch::new();
        let link = s.root.join("allowed/leak.txt");
        std::os::unix::fs::symlink(s.root.join("oob/secret.txt"), &link).unwrap();
        let fs = TokioFs;
        let floor = FsBoundary::unbounded();
        let judged = JudgedFs::new(&fs, &floor);
        let bytes = judged.read(&link).await.unwrap();
        assert_eq!(&bytes[..], b"secret-bytes", "the floor follows the link");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_dangling_symlink_keeps_the_file_not_found_verdict() {
        // A link whose target does not exist: nothing is opened after the
        // failed resolve, and the verdict stays today's file-not-found
        // (never a coded refusal for a benign dangling link).
        let s = Scratch::new();
        let link = s.root.join("allowed/dangling.txt");
        std::os::unix::fs::symlink(s.root.join("allowed/gone.txt"), &link).unwrap();
        let fs = TokioFs;
        let boundary = s.boundary();
        let judged = JudgedFs::new(&fs, &boundary);
        let err = judged.read(&link).await.expect_err("dangling is not found");
        assert!(
            matches!(err, FsError::NotFound { .. }),
            "the pre-pin verdict preserved: {err:?}"
        );
    }

    #[tokio::test]
    async fn an_undeclared_boundary_serves_a_virtual_fs_verbatim() {
        // The contract the mock-backed dispatch tests rely on: with no
        // boundary in force the wrapper is a pure delegate, so a virtual
        // fs (no real disk behind its paths) reads byte-identically.
        let fs = MockFs::new().with_file("virtual.txt", "mock-bytes");
        let floor = FsBoundary::unbounded();
        let judged = JudgedFs::new(&fs, &floor);
        let bytes = judged.read(Path::new("virtual.txt")).await.unwrap();
        assert_eq!(&bytes[..], b"mock-bytes");
        let text = judged
            .read_to_string(Path::new("virtual.txt"))
            .await
            .unwrap();
        assert_eq!(text, "mock-bytes");
    }

    /// A unique disposable directory holding `files`, removed on drop.
    struct Disposable(PathBuf);

    impl Disposable {
        fn new(files: &[(&str, &str)]) -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("nika-pin-{}-{n}", std::process::id()));
            // Created exclusively and owned from here: only a root this test made is removed.
            std::fs::create_dir(&root).expect("HARNESS_INVALID: the disposable root is not ours");
            let disposable = Self(root);
            for (rel, body) in files {
                let path = disposable.0.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, body).unwrap();
            }
            disposable
        }

        fn join(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }

        fn room(&self) -> RootedFs {
            RootedFs::new(
                OwnedDir::open(&self.0).unwrap(),
                EffectLedger::new(RoomLimits::new(1 << 20, 64)),
            )
        }
    }

    impl Drop for Disposable {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A virtual backend: no real disk behind its paths, and no pin.
    struct VirtualFs;

    impl FsReadDyn for VirtualFs {
        async fn read(&self, _: &Path) -> Result<Bytes, FsError> {
            Ok(Bytes::from_static(b"virtual-bytes"))
        }

        async fn read_to_string(&self, _: &Path) -> Result<String, FsError> {
            Ok("virtual-bytes".to_owned())
        }

        async fn exists(&self, _: &Path) -> bool {
            true
        }

        async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
            Ok(path.to_path_buf())
        }
    }

    /// A backend whose open lands on another file than the name judged (an ancestor swapped
    /// between the judgment and the open): it hands back the identity of the file it opened.
    struct OpensElsewhere(Option<(u64, u64)>);

    impl FsReadDyn for OpensElsewhere {
        async fn read(&self, _: &Path) -> Result<Bytes, FsError> {
            Ok(Bytes::from_static(b"operator-key"))
        }

        async fn read_to_string(&self, _: &Path) -> Result<String, FsError> {
            Ok("operator-key".to_owned())
        }

        async fn exists(&self, _: &Path) -> bool {
            true
        }

        async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
            Ok(path.to_path_buf())
        }

        async fn read_pinned_identified(
            &self,
            _: &Path,
        ) -> Result<(Bytes, Option<(u64, u64)>), FsError> {
            Ok((Bytes::from_static(b"operator-key"), self.0))
        }

        async fn read_contained_identified(
            &self,
            _: &Path,
            _: u64,
        ) -> Result<(BoundedRead, Option<(u64, u64)>), FsError> {
            let read = BoundedRead::Whole(Bytes::from_static(b"operator-key"));
            Ok((read, self.0))
        }
    }

    /// ADR-157 · a read judged clean whose OPEN lands on a withheld credential file is refused
    /// on the identity of the open handle, and its bytes never come back; an open that lands on
    /// any other file reads as before.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_open_that_lands_on_a_withheld_file_is_refused() {
        let scratch = Scratch::new();
        let credential = crate::permits::WithheldFile::of(&scratch.root.join("oob/secret.txt"));
        let identity = credential.identity();
        assert!(
            identity.is_some(),
            "a unix volume gives the credential an identity"
        );
        let boundary = scratch.boundary().withholding(vec![credential], false);
        let judged = scratch.root.join("allowed/real.txt");
        let refused = JudgedFs::new(&OpensElsewhere(identity), &boundary)
            .read(&judged)
            .await;
        assert!(
            matches!(&refused, Err(FsError::Io { reason }) if reason.contains("NIKA-AUTH-012")),
            "{refused:?}"
        );
        let elsewhere = JudgedFs::new(&OpensElsewhere(Some((1, 1))), &boundary)
            .read(&judged)
            .await;
        assert!(elsewhere.is_ok(), "{elsewhere:?}");
    }

    /// ADR-157 · the same open under an UNDECLARED boundary: no glob is judged, but a withheld
    /// credential file still is, on the identity of the open handle, for both read forms.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_undeclared_read_that_lands_on_a_withheld_file_is_refused() {
        let scratch = Scratch::new();
        let credential = crate::permits::WithheldFile::of(&scratch.root.join("oob/secret.txt"));
        let identity = credential.identity();
        assert!(
            identity.is_some(),
            "a unix volume gives the credential an identity"
        );
        let boundary = FsBoundary::unbounded().withholding(vec![credential], false);
        assert!(!boundary.is_declared());
        let judged = scratch.root.join("allowed/real.txt");
        let lands = OpensElsewhere(identity);
        let refused = JudgedFs::new(&lands, &boundary).read(&judged).await;
        assert!(
            matches!(&refused, Err(FsError::Io { reason }) if reason.contains("NIKA-AUTH-012")),
            "{refused:?}"
        );
        let refused = JudgedFs::new(&lands, &boundary)
            .read_to_string(&judged)
            .await;
        assert!(
            matches!(&refused, Err(FsError::Io { reason }) if reason.contains("NIKA-AUTH-012")),
            "{refused:?}"
        );
        let elsewhere = JudgedFs::new(&OpensElsewhere(Some((1, 1))), &boundary)
            .read(&judged)
            .await;
        assert!(
            matches!(&elsewhere, Ok(bytes) if &bytes[..] == b"operator-key"),
            "{elsewhere:?}"
        );
    }

    /// A virtual backend has no pin and no disk to swap: under an undeclared boundary that
    /// withholds a file, its read is served as before.
    #[tokio::test]
    async fn an_undeclared_read_over_a_backend_without_a_pin_still_reads() {
        let scratch = Scratch::new();
        let credential = crate::permits::WithheldFile::of(&scratch.root.join("oob/secret.txt"));
        let boundary = FsBoundary::unbounded().withholding(vec![credential], true);
        let judged = JudgedFs::new(&VirtualFs, &boundary);
        let bytes = judged.read(Path::new("/nika-virtual-room/data.txt")).await;
        assert!(
            matches!(&bytes, Ok(served) if &served[..] == b"virtual-bytes"),
            "{bytes:?}"
        );
        let text = judged
            .read_to_string(Path::new("/nika-virtual-room/data.txt"))
            .await;
        assert!(
            matches!(&text, Ok(served) if served == "virtual-bytes"),
            "{text:?}"
        );
    }

    #[tokio::test]
    async fn a_backend_without_a_pin_refuses_a_declared_read_typed() {
        let fs = VirtualFs;
        let boundary = FsBoundary::declared(vec!["/nika-virtual-room/**".to_owned()], vec![]);
        let refused = JudgedFs::new(&fs, &boundary)
            .read(Path::new("/nika-virtual-room/data.txt"))
            .await;
        assert!(
            matches!(refused, Err(FsError::PinUnavailable { .. })),
            "the judge never opens a host path behind the backend: {refused:?}"
        );
    }

    #[tokio::test]
    async fn a_declared_read_over_the_room_serves_the_room_bytes() {
        let scratch = Disposable::new(&[("data/sales.csv", "a,1\n")]);
        let room = scratch.room();
        let boundary = FsBoundary::declared(vec!["./data/**".to_owned()], vec![]);
        let bytes = JudgedFs::new(&room, &boundary)
            .read(Path::new("./data/sales.csv"))
            .await;
        assert!(
            matches!(&bytes, Ok(served) if &served[..] == b"a,1\n"),
            "{bytes:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlinked_component_inside_the_room_is_a_coded_refusal() {
        let scratch = Disposable::new(&[("data/real.txt", "inside")]);
        let outside = Disposable::new(&[("secret.txt", "secret-bytes")]);
        std::os::unix::fs::symlink(&outside.0, scratch.join("data/linkdir")).unwrap();
        let room = scratch.room();
        let boundary = FsBoundary::declared(vec!["./data/**".to_owned()], vec![]);
        let refused = JudgedFs::new(&room, &boundary)
            .read(Path::new("./data/linkdir/secret.txt"))
            .await;
        let text = format!("{refused:?}");
        assert!(refused.is_err() && text.contains(SEC_DENIED), "{text}");
        assert!(!text.contains("secret-bytes"), "{text}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_host_pin_still_follows_an_inside_ancestor_symlink_as_stated() {
        let scratch = Disposable::new(&[("allowed/real/a.txt", "through-the-ancestor")]);
        std::os::unix::fs::symlink(
            scratch.join("allowed/real"),
            scratch.join("allowed/linkdir"),
        )
        .unwrap();
        let boundary =
            FsBoundary::declared(vec![format!("{}/allowed/**", scratch.0.display())], vec![]);
        let bytes = JudgedFs::new(&TokioFs, &boundary)
            .read(&scratch.join("allowed/linkdir/a.txt"))
            .await
            .unwrap();
        assert_eq!(&bytes[..], b"through-the-ancestor");
    }

    /// The contained read is judged as every judged read is, then walked without following
    /// any link: the same inside ancestor link the pinned read follows is refused, and a path
    /// outside the boundary is denied before anything is opened.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_contained_read_refuses_an_inside_ancestor_link_and_judges_first() {
        use nika_kernel::io::fs::BoundedRead;
        let scratch = Disposable::new(&[("allowed/real/a.txt", "through-the-ancestor")]);
        std::os::unix::fs::symlink(
            scratch.join("allowed/real"),
            scratch.join("allowed/linkdir"),
        )
        .unwrap();
        let boundary =
            FsBoundary::declared(vec![format!("{}/allowed/**", scratch.0.display())], vec![]);
        let judged = JudgedFs::new(&TokioFs, &boundary);
        let read = judged
            .read_contained(&scratch.join("allowed/real/a.txt"), 64)
            .await;
        assert!(
            matches!(&read, Ok(BoundedRead::Whole(bytes)) if &bytes[..] == b"through-the-ancestor"),
            "{read:?}"
        );
        let read = judged
            .read_contained(&scratch.join("allowed/linkdir/a.txt"), 64)
            .await;
        assert!(
            matches!(&read, Err(FsError::SymlinkRefused { path }) if path.ends_with("allowed/linkdir")),
            "{read:?}"
        );
        let read = judged
            .read_contained(&scratch.join("outside.txt"), 64)
            .await;
        let text = format!("{read:?}");
        assert!(read.is_err() && text.contains(SEC_DENIED), "{text}");
    }

    /// ADR-157 · the contained read is judged on the open handle as every judged read is,
    /// declared boundary or not: a walk whose open lands on a withheld credential file (a hard
    /// link renamed onto the judged name under the read) is refused, and so is one that lands on
    /// procfs, whatever mount it is, while the environment is withheld; neither hands its bytes
    /// back. An open that lands on any other file reads as before.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_contained_read_is_judged_on_the_file_it_opened() {
        let scratch = Scratch::new();
        let credential = crate::permits::WithheldFile::of(&scratch.root.join("oob/secret.txt"));
        let identity = credential.identity();
        assert!(
            identity.is_some(),
            "a unix volume gives the credential an identity"
        );
        let judged = scratch.root.join("allowed/real.txt");
        let procfs = Some((nika_kernel::fs::PROCFS_DEVICE, 5));
        for boundary in [
            scratch
                .boundary()
                .withholding(vec![credential.clone()], true),
            FsBoundary::unbounded().withholding(vec![credential.clone()], true),
        ] {
            for lands in [identity, procfs] {
                let read = JudgedFs::new(&OpensElsewhere(lands), &boundary)
                    .read_contained(&judged, 64)
                    .await;
                let said = format!("{read:?}");
                assert!(
                    said.contains("NIKA-AUTH-012") && !said.contains("operator-key"),
                    "{lands:?}: {said}"
                );
            }
            let elsewhere = JudgedFs::new(&OpensElsewhere(Some((1, 1))), &boundary)
                .read_contained(&judged, 64)
                .await;
            assert!(
                matches!(&elsewhere, Ok(BoundedRead::Whole(bytes)) if &bytes[..] == b"operator-key"),
                "{elsewhere:?}"
            );
            // A backend that cannot say which file it opened fails closed while a store is
            // withheld.
            let unidentified = JudgedFs::new(&OpensElsewhere(None), &boundary)
                .read_contained(&judged, 64)
                .await;
            let said = format!("{unidentified:?}");
            assert!(
                said.contains("NIKA-AUTH-012") && said.contains("cannot be judged"),
                "{said}"
            );
        }
        // End to end, `nika:read` with a contained read reports the store's own code.
        let boundary = FsBoundary::unbounded().withholding(vec![credential.clone()], true);
        let args = (serde_json::json!({
            "path": judged.display().to_string(), "binary": true,
            crate::file::CONTAINED_READ_ARG: 64,
        }))
        .as_object()
        .cloned()
        .expect("an object literal");
        let failure =
            crate::file::read(&JudgedFs::new(&OpensElsewhere(identity), &boundary), &args)
                .await
                .expect_err("refused");
        assert_eq!(failure.code, "NIKA-AUTH-012", "{}", failure.message);
        // With nothing withheld, the same backend reads.
        let open = FsBoundary::unbounded();
        let read = JudgedFs::new(&OpensElsewhere(None), &open)
            .read_contained(&judged, 64)
            .await;
        assert!(matches!(&read, Ok(BoundedRead::Whole(_))), "{read:?}");
    }

    /// The host backend hands back the identity of the file its contained walk opened: the
    /// device and inode the file reports, so the judgment above compares real handles.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_host_contained_read_reports_the_opened_file() {
        use std::os::unix::fs::MetadataExt as _;
        let scratch = Disposable::new(&[("allowed/a.txt", "bytes")]);
        let path = scratch.join("allowed/a.txt");
        let meta = std::fs::metadata(&path).expect("metadata");
        let (read, identity) = TokioFs
            .read_contained_identified(&path, 64)
            .await
            .expect("read");
        assert!(matches!(read, BoundedRead::Whole(ref bytes) if &bytes[..] == b"bytes"));
        assert_eq!(identity, Some((meta.dev(), meta.ino())));
    }
}
