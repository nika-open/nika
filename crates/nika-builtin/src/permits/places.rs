// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The places a grant and a path name, read on the disk, and the sentence of a refusal.
//!
//! A path is judged where it really leads. A grant is judged by the place its words name: a grant
//! written relative to the project never follows a link below the project root, so a linked folder
//! on its way (a cloned repository can carry one) reaches nothing the grants do not name
//! themselves. An absolute grant keeps its linked folders, its author having written the whole
//! way; its last name stays as written in both cases (NEP-0009 law 1).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use nika_cap::{PathRefusal, Remedy, Standing};
use nika_kernel::io::fs::FsReadDyn;

use super::{
    AUTH_STATE, FsAccess, FsBoundary, FsVerdict, SEC_DENIED, judge_by, landing_of, lexical_only,
    literal_root,
};
use crate::BuiltinFailure;

/// What one file above a child run grants, its `permits.fs` alone.
#[derive(Debug, Clone)]
pub(super) struct CallerGrants {
    file: String,
    read: Vec<String>,
    write: Vec<String>,
}

/// One file's grants of one access: the run's own file, or one that called it.
struct Level<'a> {
    file: Option<&'a str>,
    globs: &'a [String],
}

/// One place judged by every file that governs the run.
pub(super) struct Judged {
    /// The place judged, links followed.
    pub(super) place: PathBuf,
    /// The verdict of the run's own file, else of the first file above it that refuses.
    pub(super) verdict: FsVerdict,
    /// The files that do not grant the place (`None`: the run's own file, which nothing named).
    lacking: Vec<Option<String>>,
    /// The place is a link's own name, which a write replaces: what the link leads to.
    replaces: Option<PathBuf>,
    /// The place is a folder the path makes and climbs out of.
    makes: bool,
}

impl FsBoundary {
    /// This boundary, the one of `lineage`'s own file, under every file that called it: a path is
    /// reached only where each of them grants the place it leads to as well.
    #[must_use]
    pub fn under(mut self, lineage: &nika_cap::Lineage) -> Self {
        self.file = Some(std::sync::Arc::from(lineage.own.file.as_str()));
        self.callers = (lineage.callers.iter())
            .map(|caller| {
                let fs = caller.permits.fs.clone();
                let (read, write) = fs.map(|fs| (fs.read, fs.write)).unwrap_or_default();
                CallerGrants {
                    file: caller.file.clone(),
                    read,
                    write,
                }
            })
            .collect();
        self
    }

    /// The files that govern the run for `access`, its own first.
    fn levels(&self, access: FsAccess) -> impl Iterator<Item = Level<'_>> {
        let own = Level {
            file: self.file.as_deref(),
            globs: self.globs(access),
        };
        let above = self.callers.iter().map(move |caller| Level {
            file: Some(&caller.file),
            globs: match access {
                FsAccess::Read => &caller.read,
                FsAccess::Write => &caller.write,
            },
        });
        std::iter::once(own).chain(above)
    }

    /// `path` judged by every file that governs the run, on each place the op touches: where the
    /// path leads; for a write to a link, the link's own name, which the write replaces (alone
    /// when nothing stands where that link leads); and for a write, each folder the path makes and
    /// climbs out of. A state folder's folders are made by its write, never by path.
    pub(super) async fn judge_places<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
    ) -> Judged {
        let Some(landing) = landing_of(fs, Path::new(path)).await else {
            return Judged::undecided(path);
        };
        if matches!(access, FsAccess::Read) {
            return self.judge_place(fs, path, access, landing.place).await;
        }
        let in_state = nika_cap::names_state_folder(path)
            || nika_cap::names_state_folder(&landing.place.to_string_lossy());
        let link = link_at(fs, path).await;
        let leads = landing.place.clone();
        let dangling = link.is_some() && matches!(look(&leads), Standing::Nothing);
        let mut judged = if let (Some(link), true) = (&link, dangling) {
            let mut judged = self.judge_place(fs, path, access, link.clone()).await;
            judged.replaces = Some(leads);
            judged
        } else {
            self.judge_place(fs, path, access, leads).await
        };
        if let Some(link) = link.filter(|_| !dangling && judged.admitted()) {
            let leads = judged.place;
            judged = self.judge_place(fs, path, access, link).await;
            judged.replaces = Some(leads);
        }
        if in_state || !judged.admitted() {
            return judged;
        }
        (self.judge_left(fs, landing.left).await).unwrap_or(judged)
    }

    /// The folder `folder` judged for a file a tool will name there by its bytes: refused when no
    /// grant of some file can hold one, or when a folder made on the way there is refused.
    pub(super) async fn judge_folder<F: FsReadDyn>(&self, fs: &F, folder: &str) -> Judged {
        let Some(landing) = landing_of(fs, Path::new(folder)).await else {
            return Judged::undecided(folder);
        };
        let place = landing.place;
        let mut lacking = Vec::new();
        for level in self.levels(FsAccess::Write) {
            let mut may_hold = false;
            for glob in level.globs {
                let (at, pattern) = grant_folder(fs, glob).await;
                may_hold |= at.is_some_and(|at| place == at || (pattern && place.starts_with(at)));
            }
            if !may_hold {
                lacking.push(level.file.map(str::to_owned));
            }
        }
        if !lacking.is_empty() {
            return Judged::outside(place, lacking);
        }
        let judged = self.judge_left(fs, landing.left).await;
        judged.unwrap_or_else(|| Judged::admitted_at(place))
    }

    /// The first folder of `left`, the ones a path makes and climbs out of, that lies in no folder
    /// a write grant of some file names: the folders on the way to a file are the grant's to make,
    /// and these are made the same way. No grant makes one in a state folder.
    async fn judge_left<F: FsReadDyn>(&self, fs: &F, left: Vec<PathBuf>) -> Option<Judged> {
        for made in left {
            let mut lacking = Vec::new();
            for level in self.levels(FsAccess::Write) {
                let mut held = false;
                for glob in level.globs {
                    let (folder, _) = grant_folder(fs, glob).await;
                    held |= folder.is_some_and(|folder| made.starts_with(folder));
                }
                if !held || nika_cap::names_state_folder(&made.to_string_lossy()) {
                    lacking.push(level.file.map(str::to_owned));
                }
            }
            if !lacking.is_empty() {
                let mut judged = Judged::outside(made, lacking);
                judged.makes = true;
                return Some(judged);
            }
        }
        None
    }

    async fn judge_place<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &str,
        access: FsAccess,
        place: PathBuf,
    ) -> Judged {
        let mut verdict = FsVerdict::Admitted;
        let mut lacking = Vec::new();
        for level in self.levels(access) {
            match judge_by(fs, level.globs, path, &place).await {
                FsVerdict::Admitted => {}
                refused => {
                    lacking.push(level.file.map(str::to_owned));
                    if matches!(verdict, FsVerdict::Admitted) {
                        verdict = refused;
                    }
                }
            }
        }
        Judged {
            place,
            verdict,
            lacking,
            replaces: None,
            makes: false,
        }
    }
}

impl Judged {
    fn admitted_at(place: PathBuf) -> Self {
        Self {
            place,
            verdict: FsVerdict::Admitted,
            lacking: Vec::new(),
            replaces: None,
            makes: false,
        }
    }

    /// A place the files of `lacking` do not grant.
    fn outside(place: PathBuf, lacking: Vec<Option<String>>) -> Self {
        Self {
            verdict: FsVerdict::Outside,
            lacking,
            ..Self::admitted_at(place)
        }
    }

    /// A path that lands nowhere anyone can say.
    fn undecided(path: &str) -> Self {
        Self {
            verdict: FsVerdict::Undecided,
            ..Self::admitted_at(lexical_only(Path::new(path)))
        }
    }

    fn admitted(&self) -> bool {
        matches!(self.verdict, FsVerdict::Admitted)
    }

    /// Record the decision in the run's journal, with the place judged.
    pub(super) fn witness(&self, path: &str, access: FsAccess) {
        crate::witness::record_decision(
            "fs",
            format!("{} {path}", access.category()),
            self.verdict.decision(),
            self.verdict.why(&self.place, access),
        );
    }

    /// `Ok` on an admission, else the coded refusal, in words a person can act on. `within` is the
    /// folder a walk or a tool found the path in: it is what the refusal offers, with all it
    /// holds, where the place lies in it.
    pub(super) async fn settle<F: FsReadDyn>(
        self,
        fs: &F,
        path: &str,
        access: FsAccess,
        within: Option<&str>,
    ) -> Result<(), BuiltinFailure> {
        let tag = match &self.verdict {
            FsVerdict::Admitted => return Ok(()),
            FsVerdict::Reserved { why } => {
                return Err(reserved(path, &self.place, access, why));
            }
            FsVerdict::Undecided => {
                let said = nika_cap::undecided_path(path);
                let said = format!("{said} (fs.path_mismatch)");
                return Err(BuiltinFailure::new(SEC_DENIED, said));
            }
            FsVerdict::Outside => "",
            // The journal's word for a grant whose own name leads elsewhere (NEP-0009 law 3).
            FsVerdict::Mismatch { .. } => " (fs.path_mismatch)",
        };
        let root = fs.canonicalize(Path::new(".")).await;
        let root = root.unwrap_or_else(|_| PathBuf::from("."));
        let mut folder = None;
        if let Some(within) = within.filter(|_| !self.makes && self.replaces.is_none())
            && let Some(landing) = landing_of(fs, Path::new(within)).await
            && self.place.starts_with(&landing.place)
        {
            folder = Some((within, landing.place));
        }
        let folder = folder.as_ref().map(|(words, place)| (*words, &**place));
        let said = self.sentence(&root, path, access.category(), folder);
        Err(BuiltinFailure::new(SEC_DENIED, format!("{said}{tag}")))
    }

    /// The refusal; `folder` is the words of the folder it offers and the place they lead to.
    fn sentence(
        &self,
        root: &Path,
        path: &str,
        list: &str,
        folder: Option<(&str, &Path)>,
    ) -> String {
        let lacking: Vec<Option<&str>> = self.lacking.iter().map(Option::as_deref).collect();
        let asked = Path::new(path);
        let (place, links) = if root.is_absolute() {
            let from = if asked.is_absolute() {
                Path::new("/")
            } else {
                root
            };
            (&*self.place, nika_cap::links_on(from, asked, &look))
        } else {
            // A file plane that names no folder of the host: the words are all there is.
            (asked, Vec::new())
        };
        let whole = folder.map(|(words, at)| {
            // With no link on the way, the folder is offered by its own words.
            let words = Path::new(words);
            if !root.is_absolute() {
                words.to_path_buf()
            } else if links.is_empty() && words.is_absolute() {
                lexical_only(words)
            } else {
                at.to_path_buf()
            }
        });
        PathRefusal {
            asked: path,
            root,
            // The engine's own folder is refused before any grant is read.
            home: None,
            place: whole.as_deref().unwrap_or(place),
            tail: if whole.is_some() { "**" } else { "" },
            links: &links,
            replaces: self.replaces.as_deref(),
            makes: self.makes,
            list,
            lacking: &lacking,
            remedy: Remedy::Add,
        }
        .said()
    }
}

/// The refusal of a state folder's own law (spec 10 §The state folder).
fn reserved(path: &str, place: &Path, access: FsAccess, why: &str) -> BuiltinFailure {
    let leads = if place.ends_with(lexical_only(Path::new(path))) {
        String::new()
    } else {
        format!("leads to `{}` · ", place.display())
    };
    BuiltinFailure::new(
        AUTH_STATE,
        format!(
            "`{path}` {leads}{why} · a {} grant that names a state folder admits nothing until \
             that folder is the project's own `.nika/state/<name>/`, real directories with no \
             symbolic link on the way",
            access.category(),
        ),
    )
}

/// The link a write to `path` replaces: the name in its real folder, when a link stands there.
async fn link_at<F: FsReadDyn>(fs: &F, path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    let name = path.file_name()?;
    let folder = (path.parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let place = landing_of(fs, folder).await?.place.join(name);
    let is_link = place.is_absolute() && matches!(look(&place), Standing::Link(_));
    is_link.then_some(place)
}

/// A grant's EFFECTIVE PATH IDENTITY (NEP-0009 law 1): the place its literal part names, its
/// LAST name always kept as written, so a link planted at that name makes the identity diverge
/// from the resolved path instead of redirecting it (resolved against resolved followed the
/// plant on both sides and compared equal, the 2026-08-08 hole). The folders before it:
///
/// - of a grant written relative to the project, are read below the canonical project root with
///   no link followed ([`nika_cap::named_place`]). The root itself may stand under a link;
/// - of an absolute grant, or one that climbs above the root, are canonicalized, a linked folder
///   on the way included.
///
/// A name that does not exist yet (law 5, the legal new write) names itself. On a file plane
/// that names no absolute root (a mock), the words are the identity, as nothing there is a link.
/// `None` when nothing says where the folders before the last name lead: the grant names no place
/// and admits nothing.
pub(super) async fn grant_identity<F: FsReadDyn>(fs: &F, root_lit: &str) -> Option<PathBuf> {
    let lit = Path::new(root_lit);
    let resolved = landing_of(fs, lit)
        .await
        .map(|landing| lexical_only(&landing.place));
    if lit.is_absolute() {
        if resolved.as_deref() == Some(&*nika_cap::system_alias_expanded(lit)) {
            return resolved; // no link on the way but the system's own (`/tmp` on macOS)
        }
    } else if let Ok(root) = fs.canonicalize(Path::new(".")).await
        && root.is_absolute()
    {
        let words = lexical_only(&root.join(lit));
        if resolved.as_ref() == Some(&words) {
            return resolved; // no link on the way: the usual grant, read once
        }
        if words.starts_with(&root) {
            return Some(lexical_only(
                &nika_cap::named_place(&root, lit, &look).place,
            ));
        }
    }
    let Some(name) = lit.file_name() else {
        return resolved; // a bare root · a `..` tail: no final component to redirect
    };
    // The folders before the name are followed, the name is kept. A bare name's empty parent is
    // the cwd, the same anchor `canonicalize` resolves against.
    let parent = lit
        .parent()
        .filter(|p| *p != lit && !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let folder = landing_of(fs, parent).await?.place;
    Some(lexical_only(&folder.join(name)))
}

/// The folder `glob` grants files in: the one before its wildcard, `true` as they may lie deeper
/// there, or the folder of the one file it names. `None` for a grant that names no place.
async fn grant_folder<F: FsReadDyn>(fs: &F, glob: &str) -> (Option<PathBuf>, bool) {
    let (root, pattern) = literal_root(glob);
    let named = grant_identity(fs, &root).await;
    if pattern.is_some() {
        return (named, true);
    }
    let folder = named.and_then(|named| named.parent().map(Path::to_path_buf));
    (folder, false)
}

/// What stands at `place` on the host, no content read.
pub(super) fn look(place: &Path) -> Standing {
    let found = std::fs::symlink_metadata(place); // seam-bypass-ok: a name's kind, no content
    match found {
        Ok(meta) if meta.file_type().is_symlink() => {
            let words = std::fs::read_link(place); // seam-bypass-ok: path identity only
            words.map_or(Standing::Closed, Standing::Link)
        }
        Ok(_) => {
            let real = std::fs::canonicalize(place); // seam-bypass-ok: path identity only
            Standing::Real(real.unwrap_or_else(|_| place.to_path_buf()))
        }
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Standing::Nothing,
            _ => Standing::Closed,
        },
    }
}
