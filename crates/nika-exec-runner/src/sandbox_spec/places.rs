// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where the grants of a jail lead on the disk, and the boundary a called workflow runs under.
//!
//! A jail opens the places its grants lead to, so each grant is judged by its place, as a file
//! builtin judges a path ([`nika_cap::named_place`]): a grant whose words name one place and
//! whose links lead to another opens nothing of its own. It stands only where another grant names
//! the place it leads to; a program is then given no more than the grants say. In a called
//! workflow, its own file and each file above it must grant that place: what a program gets is
//! what all of them grant.
//!
//! Two grants never stand, whatever is granted beside them, for a program could not use them: a
//! write grant with a link on its way (its folder is made and written through real folders only),
//! and a grant of one file whose name is a link (the macOS profile lists the file itself). Their
//! refusal says what to write instead.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use nika_cap::{FileGrants, Lineage, PathRefusal, Remedy, Standing, resolved_glob_contains};
use nika_schema::types::{FsPermits, Permits};

use super::{
    PathMismatch, absolutize, home_anchored, landing_of, lexically_normalize,
    read_only_project_paths, resolve_effective,
};

/// One access of a boundary: which list of `permits.fs` it reads.
#[derive(Clone, Copy)]
enum Access {
    Read,
    Write,
}

impl Access {
    fn globs(self, permits: &Permits) -> &[String] {
        permits.fs.as_ref().map_or(&[], |fs| match self {
            Self::Read => &fs.read,
            Self::Write => &fs.write,
        })
    }

    fn word(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// One grant read on the disk.
struct Reach {
    /// As its file spells it.
    written: String,
    /// As a jail lists it: absolute, no link followed.
    listed: String,
    /// The listed names before the first wildcard, and the pattern after them.
    literal: PathBuf,
    tail: String,
    /// The place the literal names name.
    named: PathBuf,
    /// The place they lead to, every link followed; their words when `undecided`.
    leads: PathBuf,
    /// Nothing says where they lead ([`nika_cap::landing`]): this names no place, so as a grant it
    /// holds nothing, and as a path it is refused.
    undecided: bool,
    /// The folders the path makes and climbs out of.
    left: Vec<PathBuf>,
    /// This place is a link's own name, which a write replaces: what that link leads to.
    replaces: Option<PathBuf>,
    /// This place is a folder a path makes and climbs out of.
    makes: bool,
}

impl Reach {
    /// `None` for a spelling no jail lists as an absolute path (`~user`): the launchers refuse it.
    fn read(root: &Path, glob: &str, home: Option<&str>) -> Option<Self> {
        let listed = absolutize(root, glob, home);
        if !listed.starts_with('/') {
            return None;
        }
        let mut reach = Self::of(glob, listed);
        // A last name that is a link to nothing opens nothing: the grant names that link, and no
        // folder is made through it ([`super::make_write_folders`]). The caller judges the grants
        // again once the folders are made: where the link leads somewhere by then, the grant is
        // judged there.
        if !reach.undecided
            && let Some(link) = reach.own_link()
            && std::fs::canonicalize(&link).is_err()
        // seam-bypass-ok: judge the LIVE fs
        {
            reach.leads = link;
        }
        reach.named = match words_below(root, glob, &reach.literal) {
            Some(words) => nika_cap::named_place(&resolve_effective(root), &words, &look).place,
            None => named_whole(&reach.literal, &reach.leads),
        };
        Some(reach)
    }

    /// `written`, listed as `listed`, with the place its words lead to.
    fn of(written: &str, listed: String) -> Self {
        let (literal, tail) = split_glob(&listed);
        let landing = landing_of(&literal);
        let undecided = landing.is_none();
        let (leads, left) = match landing {
            Some(landing) => (landing.place, landing.left),
            None => (PathBuf::from(lexically_normalize(&literal)), Vec::new()),
        };
        Self {
            written: written.to_owned(),
            listed,
            literal,
            tail,
            named: leads.clone(),
            leads,
            undecided,
            left,
            replaces: None,
            makes: false,
        }
    }

    /// The path a file tool is asked for, its names kept: a `..` after a link climbs from where
    /// that link leads, as the system follows it. `None` for a path from a home folder.
    fn asked(root: &Path, path: &str) -> Option<Self> {
        if home_anchored(path) {
            return None;
        }
        Some(Self::of(
            path,
            root.join(path).to_string_lossy().into_owned(),
        ))
    }

    /// The places a file tool touches when it opens this path, as the run judges them: where it
    /// leads; for a write to a link, the link's own name, which the write replaces (alone when
    /// nothing stands where that link leads); and for a write, each folder the path makes and
    /// climbs out of. A state folder's folders are made by its write, never by path.
    fn touched(self, written: bool) -> Vec<Self> {
        if !written {
            return vec![self];
        }
        let in_state = nika_cap::names_state_folder(&self.written)
            || nika_cap::names_state_folder(&self.leads.to_string_lossy());
        let made: Vec<Self> = (self.left.iter())
            .filter(|_| !in_state)
            .map(|made| Self {
                makes: true,
                ..self.at(made.clone())
            })
            .collect();
        let mut touched = Vec::new();
        match self.replaced_link() {
            None => touched.push(self),
            Some(link) => {
                let link = Self {
                    replaces: Some(self.leads.clone()),
                    ..self.at(link)
                };
                if !matches!(look(&self.leads), Standing::Nothing) {
                    touched.push(self);
                }
                touched.push(link);
            }
        }
        touched.extend(made);
        touched
    }

    /// The link a write to this path replaces, by its own name; `None` where none stands there.
    fn replaced_link(&self) -> Option<PathBuf> {
        self.own_link().filter(|_| self.tail.is_empty())
    }

    /// The link that stands at the last literal name, by its own name; `None` for anything else.
    fn own_link(&self) -> Option<PathBuf> {
        let name = resolve_effective(self.literal.parent()?).join(self.literal.file_name()?);
        matches!(look(&name), Standing::Link(_)).then_some(name)
    }

    /// This path, judged at `place`.
    fn at(&self, place: PathBuf) -> Self {
        Self {
            written: self.written.clone(),
            listed: self.listed.clone(),
            literal: self.literal.clone(),
            tail: String::new(),
            named: place.clone(),
            leads: place,
            undecided: false,
            left: Vec::new(),
            replaces: None,
            makes: false,
        }
    }

    /// Whether the words name the place the grant leads to.
    fn holds(&self) -> bool {
        !self.undecided && self.named == self.leads
    }

    /// Whether its words go through a link, the system's own apart (`/tmp` on macOS).
    fn strays(&self) -> bool {
        self.leads != nika_cap::system_alias_expanded(&self.literal)
    }

    /// Whether this grant, by its own words, holds every place `other` leads to.
    fn covers(&self, other: &Self) -> bool {
        self.holds()
            && (self.listed == other.listed
                || pattern_holds(
                    (&self.leads, self.tail.as_str()),
                    (&other.leads, other.tail.as_str()),
                ))
    }

    /// Whether a program can never use this grant as it is written, for a link on its way (see
    /// the module doc).
    fn is_unusable(&self, access: Access) -> bool {
        let its_name_is_a_link =
            || self.tail.is_empty() && matches!(look(&self.literal), Standing::Link(_));
        !self.holds() && (matches!(access, Access::Write) || its_name_is_a_link())
    }

    /// Whether a program finds the way `other` writes under this grant: it holds those names, and
    /// no link is on its own way, so the links below it stand for the program to follow.
    fn shows(&self, root: &Path, other: &Self) -> bool {
        let straight = words_below(root, &self.written, &self.literal).is_some() || !self.strays();
        straight && self.holds() && self.lists(other)
    }

    /// Whether a file tool opens the place `asked` leads to under this grant. The tool judges it by
    /// the place the grant names, its last name as written. A walk (a pattern) is judged file by
    /// file, so a grant that holds part of the folder is enough to leave it to the run. A state
    /// folder is opened only by a grant that spells one, and so is a path that names one. A folder
    /// the path makes and climbs out of lies in the folder of the grant, as the folders on the way
    /// to a file do.
    fn may_open(&self, asked: &Self) -> bool {
        if self.undecided {
            return false;
        }
        let place = asked.leads.to_string_lossy();
        if asked.makes {
            let folder = if self.tail.is_empty() {
                self.named.parent()
            } else {
                Some(self.named.as_path())
            };
            return !nika_cap::names_state_folder(&place)
                && folder.is_some_and(|folder| asked.leads.starts_with(folder));
        }
        let admits = |path: &str| nika_cap::state_folder_admits(&self.written, path);
        if !admits(&asked.written) || !admits(&place) {
            return false;
        }
        if asked.tail.is_empty() {
            return pattern_holds((&self.named, self.tail.as_str()), (&asked.leads, ""));
        }
        asked.leads.starts_with(&self.named) || self.named.starts_with(&asked.leads)
    }

    /// Whether every name `other` lists is a name this one lists, whatever the disk holds.
    fn lists(&self, other: &Self) -> bool {
        let plain = |reach: &Self| {
            let folded = PathBuf::from(lexically_normalize(&reach.literal));
            nika_cap::system_alias_expanded(&folded)
        };
        pattern_holds(
            (&plain(self), self.tail.as_str()),
            (&plain(other), other.tail.as_str()),
        )
    }
}

/// Whether the pattern `wide` holds every path of `narrow`, each a folder and the pattern below
/// it. The folders are compared name by name, so a `*` in the name of one is no wildcard.
fn pattern_holds(wide: (&Path, &str), narrow: (&Path, &str)) -> bool {
    let Some(between) = (narrow.0.strip_prefix(wide.0).ok())
        .and_then(Path::to_str)
        .filter(|between| !between.contains('*'))
    else {
        return false;
    };
    let below = below(Path::new(between), narrow.1);
    if wide.1.is_empty() {
        return below.as_os_str().is_empty();
    }
    resolved_glob_contains(&format!("/{}", wide.1), &format!("/{}", below.display()))
}

/// The glob of the pattern `tail` in `folder`; the folder itself, no slash added, for no pattern.
fn below(folder: &Path, tail: &str) -> PathBuf {
    if tail.is_empty() {
        folder.to_path_buf()
    } else {
        folder.join(tail)
    }
}

/// An absolute glob as the names before its first wildcard and the pattern after them (empty when
/// it names one path).
fn split_glob(glob: &str) -> (PathBuf, String) {
    let parts: Vec<Component<'_>> = Path::new(glob).components().collect();
    let starred = |part: &Component<'_>| part.as_os_str().to_string_lossy().contains('*');
    let cut = parts.iter().position(starred).unwrap_or(parts.len());
    let tail: PathBuf = parts[cut..].iter().collect();
    (
        parts[..cut].iter().collect(),
        tail.to_string_lossy().into_owned(),
    )
}

/// The names below `root` of `literal`, the listed form of `glob`, when `glob` is written
/// relative to the root and stays in it. `None` for a grant written whole, from the home folder
/// or through a folder above the root: its author named the way there.
fn words_below(root: &Path, glob: &str, literal: &Path) -> Option<PathBuf> {
    if glob.starts_with('/') || home_anchored(glob) {
        return None;
    }
    let root = PathBuf::from(lexically_normalize(root));
    literal.strip_prefix(root).ok().map(Path::to_path_buf)
}

/// The grants of `access` in `permits`, read on the disk.
fn reaches(permits: &Permits, access: Access, root: &Path, home: Option<&str>) -> Vec<Reach> {
    (access.globs(permits).iter())
        .filter_map(|glob| Reach::read(root, glob, home))
        .collect()
}

/// Every grant of `permits` can be used by a program and leads to a place each file grants: the
/// run's own, and each one above it.
///
/// `Err` when one does not: the jail is refused whole, never derived without it. Each such grant
/// is said, so one round of changes is enough; the paths of the error are the first one's.
pub(super) fn judge_places(
    permits: &Permits,
    root: &Path,
    home: Option<&str>,
    lineage: Option<&Lineage>,
) -> Result<(), Box<PathMismatch>> {
    let mut refused: Vec<PathMismatch> = Vec::new();
    for access in [Access::Read, Access::Write] {
        let grants = reaches(permits, access, root, home);
        if grants.is_empty() {
            continue;
        }
        // Each file that governs the run, by its name, its own first (`None`: nothing called it).
        let files: Vec<(Option<&str>, Vec<Reach>)> = match lineage {
            None => vec![(None, reaches(permits, access, root, home))],
            Some(lineage) => (std::iter::once(&lineage.own).chain(&lineage.callers))
                .map(|file| {
                    let list = reaches(&file.permits, access, root, home);
                    (Some(file.file.as_str()), list)
                })
                .collect(),
        };
        for grant in &grants {
            let refusal = |said: String| PathMismatch {
                grant: grant.literal.display().to_string(),
                resolved: grant.leads.display().to_string(),
                access: access.word(),
                said,
            };
            if grant.undecided {
                refused.push(refusal(nika_cap::undecided_path(&grant.written)));
                continue;
            }
            let lacking: Vec<Option<&str>> = (files.iter())
                .filter(|(_, list)| !list.iter().any(|wide| wide.covers(grant)))
                .map(|(file, _)| *file)
                .collect();
            // The files whose own entry names the way through the link, each as it writes it.
            let mut holders = Vec::new();
            if grant.is_unusable(access) {
                for (file, list) in &files {
                    let same = |own: &&Reach| own.listed == grant.listed && !own.holds();
                    let entries = list.iter().filter(same);
                    holders.extend(entries.map(|own| (*file, own.written.as_str())));
                }
            }
            if !lacking.is_empty() || !holders.is_empty() {
                let remedy = if holders.is_empty() {
                    Remedy::Add
                } else {
                    Remedy::Replace {
                        files: &holders,
                        by_its_place: !stays_readable(grant, (permits, lineage), root, home),
                    }
                };
                let base = (root, home);
                refused.push(refusal(program_refusal(
                    grant, access, base, &lacking, remedy,
                )));
            }
        }
    }
    said_together(refused)
}

/// `refused` as one refusal: the sentence of the only one as it is, those of several numbered.
fn said_together(refused: Vec<PathMismatch>) -> Result<(), Box<PathMismatch>> {
    let mut said: Vec<String> = Vec::new();
    for one in &refused {
        if !said.contains(&one.said) {
            said.push(one.said.clone());
        }
    }
    let Some(first) = refused.into_iter().next() else {
        return Ok(());
    };
    if said.len() > 1 {
        let numbered = said.iter().enumerate();
        said = numbered
            .map(|(at, said)| format!("({}) {said}", at + 1))
            .collect();
    }
    let said = said.join(" · ");
    Err(Box::new(PathMismatch { said, ..first }))
}

/// Whether a program still finds the way `grant` writes once that entry is replaced: each file
/// holds those names in another entry of its `permits.fs.read`, the list a check compares the
/// words of a command with.
fn stays_readable(
    grant: &Reach,
    (permits, lineage): (&Permits, Option<&Lineage>),
    root: &Path,
    home: Option<&str>,
) -> bool {
    let shows = |permits: &Permits| {
        (reaches(permits, Access::Read, root, home).iter())
            .any(|other| other.listed != grant.listed && other.shows(root, grant))
    };
    match lineage {
        None => shows(permits),
        Some(lineage) => {
            (std::iter::once(&lineage.own).chain(&lineage.callers)).all(|file| shows(&file.permits))
        }
    }
}

/// The refusal of a grant of a program: the files that lack its place, and what `remedy` says of
/// it, unless no line opens that place.
fn program_refusal(
    grant: &Reach,
    access: Access,
    (root, home): (&Path, Option<&str>),
    lacking: &[Option<&str>],
    remedy: Remedy<'_>,
) -> String {
    let place = grant.leads.to_string_lossy();
    let read_only = || read_only_project_paths(&resolve_effective(root).to_string_lossy());
    let remedy = if nika_cap::names_state_folder(&place) {
        Remedy::Closed("no line opens it: a program never reads or writes a `.nika/state` folder")
    } else if matches!(access, Access::Write) && read_only().iter().any(|kept| **kept == *place) {
        Remedy::Closed("no line opens it: a program never writes the project's own Nika files")
    } else {
        remedy
    };
    sentence(grant, access, (root, home), lacking, remedy)
}

/// A refusal in the words every file refusal uses ([`PathRefusal`]). `lacking` is the files that
/// do not grant the place.
fn sentence(
    grant: &Reach,
    access: Access,
    (root, home): (&Path, Option<&str>),
    lacking: &[Option<&str>],
    remedy: Remedy<'_>,
) -> String {
    let base = resolve_effective(root);
    let home = home.map(|home| resolve_effective(Path::new(home)));
    let links = match words_below(root, &grant.written, &grant.literal) {
        Some(words) => nika_cap::links_on(&base, &words, &look),
        None => nika_cap::links_on(Path::new("/"), &grant.literal, &look),
    };
    PathRefusal {
        asked: &grant.written,
        root: &base,
        home: home.as_deref(),
        place: &grant.leads,
        tail: &grant.tail,
        links: &links,
        replaces: grant.replaces.as_deref(),
        makes: grant.makes,
        list: &format!("permits.fs.{}", access.word()),
        lacking,
        remedy,
    }
    .said()
}

/// The place a grant written as an absolute path names: its folders with their links followed,
/// its last name as written (NEP-0009 law 1). `leads` when no link but the system's own is on the
/// way (`/tmp` on macOS).
fn named_whole(literal: &Path, leads: &Path) -> PathBuf {
    if leads == nika_cap::system_alias_expanded(literal) {
        return leads.to_path_buf();
    }
    match (literal.parent(), literal.file_name()) {
        // Parent resolved (ancestor symlinks absorbed), final name lexical.
        (Some(parent), Some(name)) if parent != literal => resolve_effective(parent).join(name),
        // A bare root (`/` · `/**`) has no final component to redirect.
        _ => leads.to_path_buf(),
    }
}

/// What stands at `place` on the host, no content read.
pub(super) fn look(place: &Path) -> Standing {
    let found = std::fs::symlink_metadata(place); // seam-bypass-ok: judge the LIVE fs
    match found {
        Ok(meta) if meta.file_type().is_symlink() => {
            let words = std::fs::read_link(place); // seam-bypass-ok: judge the LIVE fs
            words.map_or(Standing::Closed, Standing::Link)
        }
        Ok(_) => {
            let real = std::fs::canonicalize(place); // seam-bypass-ok: judge the LIVE fs
            Standing::Real(real.unwrap_or_else(|_| place.to_path_buf()))
        }
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Standing::Nothing,
            _ => Standing::Closed,
        },
    }
}

/// What a run says of `path`, which a file tool of `lineage`'s own file opens, when a file does not
/// grant a place it touches; `None` when each of them does, or when no name says where it is.
/// The answer the tool gives at run, for a door that reads the disk before one.
#[must_use]
pub fn refused_place(
    lineage: &Lineage,
    (path, written): (&str, bool),
    root: &Path,
    home: Option<&str>,
) -> Option<String> {
    let access = if written { Access::Write } else { Access::Read };
    let asked = Reach::asked(root, path)?;
    if asked.undecided {
        return Some(nika_cap::undecided_path(path));
    }
    let files: Vec<(&str, Vec<Reach>)> = (std::iter::once(&lineage.own).chain(&lineage.callers))
        .map(|file| {
            let grants = reaches(&file.permits, access, root, home);
            (file.file.as_str(), grants)
        })
        .collect();
    asked.touched(written).iter().find_map(|place| {
        let lacking: Vec<Option<&str>> = (files.iter())
            .filter(|(_, grants)| !grants.iter().any(|grant| grant.may_open(place)))
            .map(|(file, _)| Some(*file))
            .collect();
        (!lacking.is_empty()).then(|| sentence(place, access, (root, home), &lacking, Remedy::Add))
    })
}

/// The file grants of `permits`, as written, that the path a file tool opens needs on this disk
/// although it does not spell them: those that open a place it touches, where no grant that holds
/// the path by its words opens that place. Without them the run refuses the path.
#[must_use]
pub fn grants_on_disk(
    permits: &Permits,
    (path, written): (&str, bool),
    root: &Path,
    home: Option<&str>,
) -> Vec<String> {
    let access = if written { Access::Write } else { Access::Read };
    let Some(asked) = Reach::asked(root, path).filter(|asked| !asked.undecided) else {
        return Vec::new();
    };
    let grants = reaches(permits, access, root, home);
    let by_its_words = |grant: &&Reach| nika_cap::glob_admits(&grant.written, path);
    let mut needed = Vec::new();
    for place in &asked.touched(written) {
        let opens: Vec<&Reach> = grants
            .iter()
            .filter(|grant| grant.may_open(place))
            .collect();
        if !opens.iter().any(by_its_words) {
            needed.extend(opens.iter().map(|grant| grant.written.clone()));
        }
    }
    needed
}

/// The file grants of `caller` that hold a grant of `met`, the boundary a file below it runs its
/// programs under ([`boundary_under`]), by its names or by the place it leads to.
#[must_use]
pub fn grants_held_by(
    caller: &Permits,
    met: &Permits,
    root: &Path,
    home: Option<&str>,
) -> FsPermits {
    let held = |access: Access| -> Vec<String> {
        let met = reaches(met, access, root, home);
        (reaches(caller, access, root, home).into_iter())
            .filter(|wide| {
                met.iter()
                    .any(|grant| wide.lists(grant) || wide.covers(grant))
            })
            .map(|wide| wide.written)
            .collect()
    };
    FsPermits::new(held(Access::Read), held(Access::Write))
}

/// The boundary a called workflow runs under: `own`, its file's own block, met with each of
/// `callers`. The other axes meet as names do ([`Permits::intersect`]); a file grant is kept when
/// each file above holds the names it lists or the places it leads to, whatever the spelling, so
/// a parent that grants a whole folder by its absolute path holds one file of it. Every kept
/// grant is judged on the disk again where it is used, against every file.
#[must_use]
pub fn boundary_under(
    own: &Permits,
    callers: &[FileGrants],
    root: &Path,
    home: Option<&str>,
) -> Permits {
    callers.iter().fold(own.clone(), |held, caller| {
        let mut met = held.intersect(&caller.permits);
        if let Some(fs) = met.fs.as_mut() {
            for access in [Access::Read, Access::Write] {
                let list = match access {
                    Access::Read => &mut fs.read,
                    Access::Write => &mut fs.write,
                };
                let held = reaches(&held, access, root, home);
                let caller = reaches(&caller.permits, access, root, home);
                keep_contained(list, access, (&held, &caller), root);
            }
        }
        met
    })
}

/// Add to `list` each grant of one side the other side holds, the narrower of the two. A grant of
/// the caller is spelled as the called file spells its own, so its paths read the same; a write
/// grant whose absolute words go through a link is spelled by its place, which a program can use.
fn keep_contained(
    list: &mut Vec<String>,
    access: Access,
    (held, caller): (&[Reach], &[Reach]),
    root: &Path,
) {
    let base = PathBuf::from(lexically_normalize(root));
    let relative = |reach: &Reach| words_below(root, &reach.written, &reach.literal).is_some();
    let holds = |wide: &Reach, narrow: &Reach| wide.lists(narrow) || wide.covers(narrow);
    let mut keep = |glob: String| {
        if !list.contains(&glob) {
            list.push(glob);
        }
    };
    for grant in held {
        if caller.iter().any(|wide| holds(wide, grant)) {
            keep(grant.written.clone());
        }
    }
    for grant in caller {
        // The caller grants that very place by its name: the entry with a link on its way adds
        // nothing, and a program could not use it.
        if !grant.holds() && caller.iter().any(|named| named.covers(grant)) {
            continue;
        }
        let strays = matches!(access, Access::Write) && !relative(grant) && grant.strays();
        if let Some(wide) = (held.iter()).find(|wide| strays && wide.covers(grant)) {
            let place = below(&grant.leads, &grant.tail);
            let inside = place.strip_prefix(resolve_effective(root)).ok();
            keep(match inside.filter(|_| relative(wide)) {
                Some(inside) => format!("./{}", inside.display()),
                None => place.display().to_string(),
            });
            continue;
        }
        let Some(wide) = held.iter().find(|wide| holds(wide, grant)) else {
            continue;
        };
        if held.iter().any(|own| own.listed == grant.listed) {
            continue; // the called file spells this very grant itself
        }
        let inside = Path::new(&grant.listed).strip_prefix(&base).ok();
        keep(match (relative(wide), relative(grant), inside) {
            (true, false, Some(inside)) => format!("./{}", inside.display()),
            (false, true, _) => grant.listed.clone(),
            _ => grant.written.clone(),
        });
    }
}
