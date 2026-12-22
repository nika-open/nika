// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where a file grant and a path really lead, and what a refusal says about it.
//!
//! A grant is words in a file; a link on the disk can make those words reach another place. The
//! walks here read a path name by name and report the links they meet, so the two enforcement
//! arms (the file builtins and the exec jail) and the check answer alike. This crate reads no
//! disk: each caller says what stands at a place ([`Standing`]).
//!
//! One function says where a path lands ([`landing`]), for a file that stands and for one a tool
//! will make: a tool makes the folders its path names and lacks, and a link that led nowhere
//! before leads somewhere after. A path it cannot follow to its end is refused, never guessed.
//!
//! The rule for a grant written relative to the project: a link below the project root is never
//! followed on the grant's behalf ([`named_place`]). The words name a place in the project, and a
//! folder on the way that is a link leads somewhere those words do not say. A grant written as an
//! absolute path keeps its linked folders: its author wrote the whole way, and `/tmp` is a link on
//! macOS.
//!
//! A refusal always says the same thing in the same order ([`crate::PathRefusal`]): what was
//! asked, the link on the way and where it leads, the file that does not grant it, and what to do.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::Permits;

/// What one workflow file grants, and the name a person knows the file by.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FileGrants {
    /// The file, as a person names it (`child.nika`).
    pub file: String,
    /// Its own `permits:` block; the empty boundary when it declares none.
    pub permits: Permits,
}

impl FileGrants {
    /// What `file` grants.
    #[must_use]
    pub fn new(file: impl Into<String>, permits: Permits) -> Self {
        Self {
            file: file.into(),
            permits,
        }
    }
}

/// Where a called run stands in a composition: its own file, and each file that called it, the
/// root's first. A path is reached only where its own file and every one of these grant the place
/// it leads to.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Lineage {
    /// The run's own file.
    pub own: FileGrants,
    /// The files above it.
    pub callers: Vec<FileGrants>,
}

impl Lineage {
    /// The place of `own` under `callers`.
    #[must_use]
    pub fn new(own: FileGrants, callers: Vec<FileGrants>) -> Self {
        Self { own, callers }
    }
}

/// What a caller found at one place of the disk, whose folder is a real one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Standing {
    /// A link, and the words it holds, followed by nobody yet.
    Link(PathBuf),
    /// Anything else, by the name the volume keeps for it (a volume may fold letter case).
    Real(PathBuf),
    /// Nothing.
    Nothing,
    /// A name nobody may look at: its folder lets this user see nothing in it.
    Closed,
}

/// Where a path lands once each folder it names and lacks is made ([`landing`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Landing {
    /// The place, every link followed.
    pub place: PathBuf,
    /// The folders the path makes and climbs out of (`new` in `./new/../a.txt`): a write to it
    /// makes them, although the file lands elsewhere. A folder on the way to one of them, or to
    /// the place, is not listed.
    pub left: Vec<PathBuf>,
}

impl Landing {
    /// A path that stands at `place`, and makes nothing on its way.
    #[must_use]
    pub fn at(place: PathBuf) -> Self {
        Self {
            place,
            left: Vec::new(),
        }
    }
}

/// The links one path is followed through before it is said to turn in a circle, as Linux counts
/// them; macOS stops earlier.
const MAX_LINKS: usize = 40;

/// Where `path`, read from the real folder `from`, lands once each folder it names and lacks is
/// made, as the system walks it: a link is followed by its own words where it stands, whether it
/// leads somewhere yet or not, so a `..` after it climbs from where it leads; a `..` after a
/// missing folder climbs back out of the folder the path makes there.
///
/// `None` when nothing says where: the links on the way turn in a circle, or a `..` climbs from a
/// name nobody may look at. A caller refuses that path.
#[must_use]
pub fn landing(from: &Path, path: &Path, look: &dyn Fn(&Path) -> Standing) -> Option<Landing> {
    let mut place = from.to_path_buf();
    let mut left: Vec<PathBuf> = Vec::new();
    let mut links = 0;
    // How many of the last names of `place` stand nowhere, and whether the first of them is one
    // nobody may look at.
    let (mut missing, mut closed) = (0_usize, false);
    let mut ahead: Vec<OsString> = Vec::new();
    push_names(&mut ahead, path);
    while let Some(name) = ahead.pop() {
        if name == "." {
            continue;
        }
        if name == ".." {
            if closed {
                return None;
            }
            if missing > 0 {
                missing -= 1;
                if !left.iter().any(|made| made.starts_with(&place)) {
                    left.push(place.clone());
                }
            }
            place.pop();
            continue;
        }
        place.push(&name);
        if place.parent().is_none() {
            continue; // the root of the disk
        }
        if missing > 0 {
            missing += 1;
            continue; // nothing stands below a folder that does not
        }
        match look(&place) {
            Standing::Real(real) => place = real,
            Standing::Link(words) => {
                links += 1;
                if links > MAX_LINKS {
                    return None;
                }
                place.pop();
                push_names(&mut ahead, &words);
            }
            Standing::Nothing => missing = 1,
            Standing::Closed => (missing, closed) = (1, true),
        }
    }
    left.retain(|made| !place.starts_with(made));
    Some(Landing { place, left })
}

/// The names of `path` on top of `ahead`, the first one last.
fn push_names(ahead: &mut Vec<OsString>, path: &Path) {
    let names = path.components().rev();
    ahead.extend(names.map(|part| part.as_os_str().to_os_string()));
}

/// Where the link `at`, which holds `words`, leads; the link itself when nothing says.
fn led(at: &Path, words: &Path, look: &dyn Fn(&Path) -> Standing) -> PathBuf {
    let folder = at.parent().unwrap_or(at);
    landing(folder, words, look).map_or_else(|| at.to_path_buf(), |landing| landing.place)
}

/// A link met on the way of a path: where it stands and where it leads.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PathLink {
    /// The link itself.
    pub at: PathBuf,
    /// Where it leads, every link followed, once the folders its words lack are made; the link
    /// itself when nothing says where.
    pub leads: PathBuf,
}

/// The place some words name below a root, no link followed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NamedPlace {
    /// The place the words name.
    pub place: PathBuf,
    /// The first link on the way, when there is one: the words then name no real place.
    pub link: Option<PathLink>,
}

/// The place `relative` names below `root`, following no link. `root` is the project root with
/// its own links already followed, so a project that stands under a link names its files as any
/// other does. Each name is read as the volume keeps it, so another letter case on a volume that
/// folds it stays the same place; past the first link the words are kept as written.
#[must_use]
pub fn named_place(root: &Path, relative: &Path, look: &dyn Fn(&Path) -> Standing) -> NamedPlace {
    let mut place = root.to_path_buf();
    let mut link: Option<PathLink> = None;
    for part in relative.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                place.pop();
            }
            name => {
                place.push(name.as_os_str());
                if link.is_some() {
                    continue;
                }
                match look(&place) {
                    Standing::Link(words) => {
                        link = Some(PathLink {
                            leads: led(&place, &words, look),
                            at: place.clone(),
                        });
                    }
                    // Another folder means the place changed between the two reads: the words win.
                    Standing::Real(real) if real.parent() == place.parent() => place = real,
                    Standing::Real(_) | Standing::Nothing | Standing::Closed => {}
                }
            }
        }
    }
    NamedPlace { place, link }
}

/// Each link on the way of `path` read from `from`, in order, each one followed: the last one
/// decides where the path ends. The links macOS itself keeps in the root of the disk
/// ([`system_alias_expanded`]) are no news and are not reported; any other link there is.
#[must_use]
pub fn links_on(from: &Path, path: &Path, look: &dyn Fn(&Path) -> Standing) -> Vec<PathLink> {
    let mut place = from.to_path_buf();
    let mut links = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                place.pop();
            }
            name => {
                place.push(name.as_os_str());
                match look(&place) {
                    Standing::Link(words) => {
                        let leads = led(&place, &words, look);
                        if system_alias_expanded(&place) == place {
                            links.push(PathLink {
                                at: place,
                                leads: leads.clone(),
                            });
                        }
                        place = leads;
                    }
                    Standing::Real(real) => place = real,
                    Standing::Nothing | Standing::Closed => {}
                }
            }
        }
    }
    links
}

/// `path` with macOS's own `/var`, `/tmp` and `/etc` links expanded to the `/private` folders
/// they always lead to; unchanged elsewhere.
#[must_use]
pub fn system_alias_expanded(path: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        for alias in ["/var", "/tmp", "/etc"] {
            if path.starts_with(alias)
                && let Ok(rest) = path.strip_prefix("/")
            {
                return Path::new("/private").join(rest);
            }
        }
    }
    path.to_path_buf()
}

/// `place` as a grant spells it: `./…` when it lies below `root`, its whole path otherwise.
#[must_use]
pub fn grant_spelling(root: &Path, place: &Path) -> String {
    match place.strip_prefix(root) {
        Ok(rest) if rest.as_os_str().is_empty() => "./".to_owned(),
        Ok(rest) if root.is_absolute() => format!("./{}", rest.display()),
        _ => place.display().to_string(),
    }
}

impl Permits {
    /// Whether these file grants hold `path`, for a judge that reads no disk: the words decide
    /// between two spellings of one kind. `None` when only the disk says, a grant of another kind
    /// (an absolute path beside one relative to the project, the home folder, a folder above the
    /// project, `/tmp` beside `/private/tmp`) being able to name the same place.
    #[must_use]
    pub fn names_hold(&self, path: &str, write: bool) -> Option<bool> {
        if self.allows_path(path, write) {
            return Some(true);
        }
        let globs =
            (self.fs.as_ref()).map_or(&[][..], |fs| if write { &fs.write } else { &fs.read });
        let asked = Anchor::of(path);
        let short = |name: &str| system_alias_folded(name).to_owned();
        let may_hold = (globs.iter())
            .filter(|glob| crate::state_folder_admits(glob, path))
            .any(|glob| {
                Anchor::of(glob) != asked
                    || asked == Anchor::Home
                    || crate::glob_admits(&short(glob), &short(path))
            });
        (!may_hold).then_some(false)
    }
}

/// The folder the words of a grant or a path start from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Anchor {
    /// The project root.
    Project,
    /// The folder this many levels above the project root.
    Above(usize),
    /// The root of the disk.
    Disk,
    /// The home folder of the person who runs it.
    Home,
}

impl Anchor {
    fn of(words: &str) -> Self {
        if words.starts_with('/') {
            return Self::Disk;
        }
        if !crate::path_leaves_workspace(words) {
            return Self::Project;
        }
        let folded = crate::lexically_normalize(words);
        let above = folded.split('/').filter(|name| *name == "..").count();
        if above == 0 {
            Self::Home
        } else {
            Self::Above(above)
        }
    }
}

/// `name` without the `/private` macOS keeps `/tmp`, `/var` and `/etc` under.
fn system_alias_folded(name: &str) -> &str {
    let folded = name.strip_prefix("/private").unwrap_or(name);
    let known = ["/tmp", "/var", "/etc"].iter().any(|alias| {
        (folded.strip_prefix(alias)).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    if known { folded } else { name }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A disk where `links` are the only links, every other place standing under its own name.
    fn disk(links: &[(&str, &str)]) -> impl Fn(&Path) -> Standing {
        let links: BTreeMap<PathBuf, PathBuf> = links
            .iter()
            .map(|(at, leads)| (PathBuf::from(at), PathBuf::from(leads)))
            .collect();
        move |place: &Path| match links.get(place) {
            Some(leads) => Standing::Link(leads.clone()),
            None => Standing::Real(place.to_path_buf()),
        }
    }

    #[test]
    fn the_names_settle_two_spellings_of_one_kind_and_leave_the_rest_to_the_disk() {
        let holds = |globs: &[&str], path: &str| {
            let mut permits = Permits::new();
            let read = globs.iter().map(|glob| (*glob).to_owned()).collect();
            permits.fs = Some(crate::FsPermits::new(read, Vec::new()));
            assert_eq!(
                permits.names_hold(path, true),
                Some(false),
                "no write grant"
            );
            permits.names_hold(path, false)
        };
        for (globs, path, said) in [
            (&["./data/**"][..], "./data/x", Some(true)),
            (&["./data/**"], "./other/x", Some(false)),
            (&["/srv/**"], "/srv/x", Some(true)),
            (&["/srv/**"], "/etc/x", Some(false)),
            (&["../a/**"], "../b/x", Some(false)),
            (&[], "/srv/x", Some(false)),
            // Another kind of spelling may name the same place.
            (&["/srv/**"], "./data/x", None),
            (&["./data/**"], "/srv/data/x", None),
            (&["~/data/**"], "/home/me/data/x", None),
            (&["../../b/**"], "../x", None),
            (&["/private/tmp/**"], "/tmp/x", None),
            (&["/private/tmpfile/**"], "/tmpfile/x", Some(false)),
            // A state folder is reached by a grant that spells one, whatever the kind.
            (&["/srv/**"], "./.nika/state/w/x", Some(false)),
        ] {
            assert_eq!(holds(globs, path), said, "{globs:?} for {path}");
        }
    }

    #[test]
    fn a_name_below_the_root_is_kept_when_a_folder_on_the_way_is_a_link() {
        let look = disk(&[("/p/box/app", "/away/app")]);
        let named = named_place(Path::new("/p"), Path::new("./box/app/config.json"), &look);
        assert_eq!(named.place, Path::new("/p/box/app/config.json"));
        let link = named.link.as_ref().map(|link| (&*link.at, &*link.leads));
        assert_eq!(
            link,
            Some((Path::new("/p/box/app"), Path::new("/away/app")))
        );
    }

    #[test]
    fn a_name_with_no_link_on_the_way_is_its_own_place() {
        let look = disk(&[]);
        let named = named_place(Path::new("/p"), Path::new("./a/../b//c.txt"), &look);
        assert_eq!(named.place, Path::new("/p/b/c.txt"));
        assert_eq!(named.link, None);
    }

    #[test]
    fn a_name_is_read_as_the_volume_keeps_it() {
        // A volume that folds letter case keeps `Box` for the words `box`.
        let look = |place: &Path| {
            if place == Path::new("/p/box") {
                Standing::Real(PathBuf::from("/p/Box"))
            } else {
                Standing::Nothing
            }
        };
        let named = named_place(Path::new("/p"), Path::new("box/new.txt"), &look);
        assert_eq!(named.place, Path::new("/p/Box/new.txt"));
        // An answer from another folder is a place that moved between two reads.
        let moved = |_: &Path| Standing::Real(PathBuf::from("/away/box"));
        let named = named_place(Path::new("/p"), Path::new("box"), &moved);
        assert_eq!(named.place, Path::new("/p/box"));
    }

    /// A disk where `real` folders and `links` stand, and nothing else.
    fn sparse(real: &[&str], links: &[(&str, &str)]) -> impl Fn(&Path) -> Standing {
        let real: Vec<PathBuf> = real.iter().map(PathBuf::from).collect();
        let links = disk(links);
        move |place: &Path| match links(place) {
            Standing::Real(place) if !real.contains(&place) => Standing::Nothing,
            standing => standing,
        }
    }

    /// The place and the folders left behind, or `None`.
    fn lands(path: &str, look: &dyn Fn(&Path) -> Standing) -> Option<(String, Vec<String>)> {
        let landing = landing(Path::new("/p"), Path::new(path), look)?;
        let left = landing.left.iter().map(|made| made.display().to_string());
        Some((landing.place.display().to_string(), left.collect()))
    }

    #[test]
    fn a_path_lands_where_it_leads_once_its_folders_are_made() {
        let look = sparse(
            &["/p", "/p/box", "/away", "/away/app"],
            &[
                ("/p/box/app", "/away/app"),
                ("/p/box/l", "m/../app"),
                ("/p/box/far", "./n/o/../.././l"),
                ("/p/box/ahead", "later/on"),
            ],
        );
        for (path, place, left) in [
            ("./box/x", "/p/box/x", &[][..]),
            ("./box/./app/x", "/away/app/x", &[]),
            ("./box/app/../x", "/away/x", &[]),
            ("box/new/deep/x", "/p/box/new/deep/x", &[]),
            // The folder the path makes and leaves, the deepest of a chain only.
            ("./new/../x", "/p/x", &["/p/new"]),
            ("./new/deep/../../x", "/p/x", &["/p/new/deep"]),
            ("./new/a/../b/../../x", "/p/x", &["/p/new/a", "/p/new/b"]),
            // One that is on the way to the place is no folder left behind.
            ("./new/../new/x", "/p/new/x", &[]),
            // A link that leads somewhere only once its own words are made.
            ("./box/m/../l/x", "/away/app/x", &["/p/box/m"]),
            ("./box/l/x", "/away/app/x", &["/p/box/m"]),
            ("./box/far/x", "/away/app/x", &["/p/box/n/o", "/p/box/m"]),
            ("./box/ahead/x", "/p/box/later/on/x", &[]),
            // Out and back.
            ("./box/app/new/../../../p/x", "/p/x", &["/away/app/new"]),
            ("/p/box/app/x", "/away/app/x", &[]),
            ("../../..", "/", &[]),
        ] {
            let left = left.iter().map(|made| (*made).to_owned()).collect();
            assert_eq!(lands(path, &look), Some((place.to_owned(), left)), "{path}");
        }
    }

    #[test]
    fn a_path_nothing_decides_lands_nowhere() {
        let circle = sparse(
            &["/p"],
            &[("/p/a", "b"), ("/p/b", "./a"), ("/p/self", "self/x")],
        );
        for path in ["a", "./a/x", "m/../b", "self", "a/../x"] {
            assert_eq!(lands(path, &circle), None, "{path}");
        }
        // As many links as a system follows, then one more.
        let chain = |place: &Path| {
            let name = place.file_name().and_then(|name| name.to_str());
            let name = name.unwrap_or_default();
            match name.parse::<usize>() {
                Ok(0) => Standing::Nothing,
                Ok(at) => Standing::Link(PathBuf::from((at - 1).to_string())),
                Err(_) => Standing::Real(place.to_path_buf()),
            }
        };
        assert_eq!(lands("40/x", &chain), Some(("/p/0/x".to_owned(), vec![])));
        assert_eq!(lands("41/x", &chain), None);
        // Behind a folder nobody may look into, the names are all there is; a climb from one of
        // them leads where nobody can say.
        let closed = |place: &Path| {
            if place.starts_with("/p/closed/") && place != Path::new("/p/closed") {
                Standing::Closed
            } else {
                Standing::Real(place.to_path_buf())
            }
        };
        let kept = Some(("/p/closed/a/b".to_owned(), vec![]));
        assert_eq!(lands("closed/a/b", &closed), kept);
        for path in ["closed/a/..", "closed/a/b/../c"] {
            assert_eq!(lands(path, &closed), None, "{path}");
        }
    }

    /// A link that leads nowhere yet is reported with the place it will lead to.
    #[test]
    fn a_link_is_reported_where_it_will_lead() {
        let look = sparse(
            &["/p", "/p/box", "/away", "/away/app"],
            &[("/p/box/app", "/away/app"), ("/p/box/l", "m/../app")],
        );
        let links = links_on(Path::new("/p"), Path::new("./box/m/../l/x"), &look);
        let said: Vec<(&Path, &Path)> = (links.iter())
            .map(|link| (&*link.at, &*link.leads))
            .collect();
        assert_eq!(said, [(Path::new("/p/box/l"), Path::new("/away/app"))]);
        let named = named_place(Path::new("/p"), Path::new("box/l/x"), &look);
        assert_eq!(named.place, Path::new("/p/box/l/x"));
        let leads = named.link.map(|link| link.leads);
        assert_eq!(leads.as_deref(), Some(Path::new("/away/app")));
    }

    #[test]
    fn each_link_on_the_way_is_followed_and_the_last_one_decides() {
        let look = disk(&[
            ("/tmp", "/private/tmp"),
            ("/lib", "usr/lib"),
            ("/private/tmp/p/a", "/private/tmp/p/b"),
            ("/private/tmp/p/b/c", "/away"),
        ]);
        let on = |path: &str| -> Vec<(PathBuf, PathBuf)> {
            (links_on(Path::new("/"), Path::new(path), &look).into_iter())
                .map(|link| (link.at, link.leads))
                .collect()
        };
        // A link macOS keeps in the root of the disk is no news there; any other one is.
        let on_the_way = |links: &[(&str, &str)]| -> Vec<(PathBuf, PathBuf)> {
            let system = [("/tmp", "/private/tmp")];
            let system = system.iter().filter(|_| !cfg!(target_os = "macos"));
            (system.chain(links))
                .map(|(at, leads)| (PathBuf::from(at), PathBuf::from(leads)))
                .collect()
        };
        let both = [
            ("/private/tmp/p/a", "/private/tmp/p/b"),
            ("/private/tmp/p/b/c", "/away"),
        ];
        assert_eq!(on("/tmp/p/a/c/x"), on_the_way(&both));
        // A `..` after a link climbs from where the link leads.
        assert_eq!(on("/tmp/p/a/../b/c"), on_the_way(&both));
        assert_eq!(on("/tmp/p/x"), on_the_way(&[]));
        assert_eq!(on("/lib/x"), [("/lib".into(), "/usr/lib".into())]);
    }

    #[test]
    fn a_place_is_spelled_as_a_grant_writes_it() {
        assert_eq!(
            grant_spelling(Path::new("/p"), Path::new("/p/data/v.json")),
            "./data/v.json"
        );
        assert_eq!(
            grant_spelling(Path::new("/p"), Path::new("/away/v.json")),
            "/away/v.json"
        );
    }
}
