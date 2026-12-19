// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The folders a run's write grants name, made just before a command starts.
//!
//! A write grant names a folder when its spelling says so:
//!
//! - the literal root of a pattern: `out/**` and `out/*.json` name `out`,
//!   `out/sub/**` names `out/sub`;
//! - a grant written with a trailing `/`, or whose last component is `.` or
//!   `..`: `out/` and `out/.` name `out`, `a/b/..` names `a`;
//! - a grant that holds another write grant inside it: `out` beside
//!   `out/report.json`.
//!
//! A bare grant on its own (`out`, `report.json`) does not say whether it
//! names a file or a folder, and nothing is made for it.
//!
//! Each such folder strictly under the run root that does not stand yet is
//! made, so the jail holds it from the first run on a fresh clone: a Linux
//! jail binds only what exists, and a macOS jail keeps a write grant's folder
//! where it is. A folder that stands is left as it is.
//!
//! What is not made is said, with its reason: a folder spelled at or under a
//! project path (`nika.yaml`, `.nika`) or a state folder, a folder above which
//! a link stands, every folder when the run root is not an absolute path or
//! cannot be opened. Nothing is made outside the run root.
//!
//! The walk opens the run root once, then holds each folder it reaches by a
//! descriptor opened without following a link, and opens or makes the next one
//! relative to it: no path is resolved again between two steps, and every check
//! reads relative to a held folder. Each folder reached or made is compared, by
//! device and inode, with the project names of its parent and with each state
//! folder under the run root, each as its own entry and as the place it
//! resolves to: a spelling the volume reads as one of them, in
//! another case or another Unicode form, refuses the command, and a folder just
//! made under such a spelling is removed again. A link at the folder itself, a
//! file or any other entry on the way refuses the command, and nothing is
//! replaced; so does an error that leaves unknown whether a name is one no
//! write reaches. Every folder made is said, whatever comes after it, under the
//! path where it stands once the walk ends.

use std::path::Path;

use nika_kernel::process::SandboxSpec;

use super::{
    file_and_folder_mounts, folder_intent, holds_inside, lexically_normalize, push_once,
    read_only_project_paths, strip_folder,
};

/// A folder a write grant names that is not made: where the walk from the run
/// root stopped, and what stands there or what kept the folder from being
/// made.
#[derive(Debug)]
pub struct FolderRefusal {
    /// The path the walk stopped at: the folder itself or a folder above it,
    /// under the run root.
    pub path: String,
    /// What stands at `path` (`a symbolic link`, `a file`, `an entry that is
    /// not a folder`, the same folder as a name no write reaches), or what kept
    /// it from being read, judged or made (`not made: …`), worded to follow
    /// "`path` is".
    pub found: String,
}

/// What making the folders a write grant names did.
#[derive(Debug)]
#[non_exhaustive]
pub struct MadeFolders {
    /// Each folder made, parents first, named where it stands once the walk
    /// ends: made whatever comes after it.
    pub made: Vec<String>,
    /// Each folder not made, with why: `a link on the way`, `a path no write
    /// reaches`, or `the run root is not read: …` (the run root then).
    pub not_made: Vec<(String, String)>,
    /// What stopped the making, if anything: the command is not to start.
    pub refused: Option<FolderRefusal>,
}

/// Make each folder the write grants of `spec` name under `root` that does
/// not stand yet, just before a command starts under `spec`. A grant names a
/// folder by its spelling: the literal root of a pattern (`out/**`), a
/// trailing `/`, `.` or `..` (`out/`), or a grant that holds another write
/// grant (`out` beside `out/report.json`); a bare grant on its own names
/// none. Nothing is made outside `root`, at or under a project path or a
/// state folder, or through a link, and what is not made is said. `root` is
/// the run root the grants were spelled from. A few system calls per folder,
/// on the calling thread. Linux and macOS only: elsewhere nothing is made.
#[must_use]
pub fn make_write_folders(root: &Path, spec: &SandboxSpec) -> MadeFolders {
    let mut done = MadeFolders {
        made: Vec::new(),
        not_made: Vec::new(),
        refused: None,
    };
    if !root.is_absolute() {
        if names_a_folder(&spec.fs_write) {
            let why = "the run root is not an absolute path".to_owned();
            done.not_made.push((root.display().to_string(), why));
        }
        return done;
    }
    let base = lexically_normalize(root);
    let base = base.trim_end_matches('/');
    let mut walks = Vec::new();
    for folder in folder_grants(root, spec) {
        if kept_out(base, &folder, &spec.fs_denied) {
            done.not_made
                .push((folder, "a path no write reaches".to_owned()));
        } else if let Some(rest) = strip_folder(&folder, base) {
            let rest = rest.to_owned();
            walks.push((folder, rest));
        }
    }
    if !walks.is_empty() {
        held::make_all(root, base, &walks, &spec.fs_denied, &mut done);
    }
    done
}

/// The folders the write grants of `spec` name strictly under `root`, each
/// once, in the order of the grants, at or under a project path or a state
/// folder left out. Nothing is read on disk.
#[cfg(test)]
pub(crate) fn named_folders(root: &Path, spec: &SandboxSpec) -> Vec<String> {
    let base = lexically_normalize(root);
    let base = base.trim_end_matches('/');
    (folder_grants(root, spec).into_iter())
        .filter(|folder| !kept_out(base, folder, &spec.fs_denied))
        .collect()
}

/// Whether one of `writes` names a folder by its spelling: a pattern, a
/// trailing `/`, `.` or `..`, or a grant that holds another one.
fn names_a_folder(writes: &[String]) -> bool {
    writes.iter().any(|grant| {
        let folder = format!("{}/", grant.trim_end_matches('/'));
        grant.contains('*')
            || folder_intent(grant)
            || writes.iter().any(|other| other.starts_with(&folder))
    })
}

/// The folders the write grants of `spec` name strictly under `root`, each
/// once, in the order of the grants.
fn folder_grants(root: &Path, spec: &SandboxSpec) -> Vec<String> {
    let root = lexically_normalize(root);
    let root = root.trim_end_matches('/');
    if !root.starts_with('/') {
        return Vec::new();
    }
    let (_, folders) = file_and_folder_mounts(&spec.fs_write);
    let mut named = Vec::new();
    for folder in folders {
        push_once(&mut named, folder);
    }
    named.retain(|folder| holds_inside(root, folder));
    named
}

/// Whether `folder` is spelled at or under a state folder of `denied`, or at
/// or under a project path of the run root `root` or of a folder between it
/// and `folder`, byte for byte: another spelling of one of them is judged by
/// the walk, on the volume.
fn kept_out(root: &str, folder: &str, denied: &[String]) -> bool {
    let at_or_under = |path: &str, top: &str| {
        path.strip_prefix(top)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let project = (Path::new(folder).ancestors())
        .map(|above| above.to_string_lossy().into_owned())
        .take_while(|above| at_or_under(above, root))
        .any(|above| {
            (read_only_project_paths(&above).iter()).any(|path| at_or_under(folder, path))
        });
    project || (denied.iter()).any(|path| at_or_under(folder, path.trim_end_matches('/')))
}

/// Where the walk stands in a test hook: a folder just made, or a folder just
/// held.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkPoint {
    /// `mkdirat` made the folder; it is not opened yet.
    Made,
    /// The folder is held; the next step has not begun.
    Held,
}

/// Test only: what runs at a point of the walk.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
type WalkHook = Box<dyn FnMut(WalkPoint, &Path)>;

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
thread_local! {
    static WALK_HOOK: std::cell::RefCell<Option<WalkHook>> =
        const { std::cell::RefCell::new(None) };
}

/// Test only: run `hook` at each point of the walk.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) fn set_walk_hook(hook: Option<WalkHook>) {
    WALK_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
fn at_walk_point(point: WalkPoint, path: &Path) {
    WALK_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().as_mut() {
            hook(point, path);
        }
    });
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod held {
    use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
    use std::path::{Path, PathBuf};

    use rustix::fs::{
        AtFlags, CWD, FileType, Mode, OFlags, Stat, fstat, mkdirat, openat, statat, unlinkat,
    };
    use rustix::io::Errno;

    use super::{FolderRefusal, MadeFolders, read_only_project_paths, strip_folder};

    /// A folder opened to be held: read-only, never through a link.
    const FOLDER: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    // A test hook point, or nothing outside tests.
    #[cfg(test)]
    use super::{WalkPoint, at_walk_point};

    #[cfg(not(test))]
    #[derive(Clone, Copy)]
    enum WalkPoint {
        Made,
        Held,
    }

    #[cfg(not(test))]
    fn at_walk_point(_point: WalkPoint, _path: &Path) {}

    /// What the walk compares each folder it holds with: the project names
    /// every parent keeps out of reach, and each state folder under the run
    /// root that stands, as its own entry and as what it resolves to.
    struct Denied {
        names: Vec<String>,
        folders: Vec<(String, Stat)>,
    }

    /// One step of the walk: the folder held, the folder left behind a link,
    /// or the refusal.
    enum Step {
        Held(OwnedFd),
        BehindLink,
        Refused(FolderRefusal),
    }

    /// The folders made so far: where the walk made each one, and its
    /// descriptor once held, to name where it stands when the walk ends.
    type Made = Vec<(PathBuf, Option<OwnedFd>)>;

    /// Walk each `(folder, rest)` from the run root `root` (spelled `base`):
    /// `rest` is the folder past the run root.
    pub(super) fn make_all(
        root: &Path,
        base: &str,
        walks: &[(String, String)],
        state_folders: &[String],
        done: &mut MadeFolders,
    ) {
        let opened = openat(
            CWD,
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        );
        let root_fd = match opened {
            Ok(fd) => fd,
            Err(error) => {
                let why = format!("the run root is not read: {error}");
                done.not_made.push((base.to_owned(), why));
                return;
            }
        };
        let denied = match read_denied(root_fd.as_fd(), base, state_folders) {
            Ok(denied) => denied,
            Err(refusal) => {
                done.refused = Some(refusal);
                return;
            }
        };
        let mut made: Made = Vec::new();
        for (folder, rest) in walks {
            match walk(root_fd.as_fd(), base, rest, &denied, &mut made) {
                Some(Step::BehindLink) => {
                    done.not_made
                        .push((folder.clone(), "a link on the way".to_owned()));
                }
                Some(Step::Refused(refusal)) => {
                    done.refused = Some(refusal);
                    break;
                }
                Some(Step::Held(_)) | None => {}
            }
        }
        done.made = (made.into_iter())
            .map(|(path, fd)| {
                (fd.as_ref().and_then(where_now)).unwrap_or_else(|| path.display().to_string())
            })
            .collect();
    }

    /// The project names, and the state folders under the run root read
    /// relative to the held run root `root`: each one as its own entry, its
    /// last link not followed, and as the place it resolves to. A state folder
    /// that does not stand, or whose link resolves nowhere, adds what it has;
    /// an error that leaves it unknown refuses.
    fn read_denied(
        root: BorrowedFd<'_>,
        base: &str,
        state_folders: &[String],
    ) -> Result<Denied, FolderRefusal> {
        let mut denied = Denied {
            names: project_names(),
            folders: Vec::new(),
        };
        for state in state_folders {
            let Some(rest) = strip_folder(state, base) else {
                continue;
            };
            let rest = rest.trim_matches('/');
            if rest.is_empty() {
                continue;
            }
            for flags in [AtFlags::SYMLINK_NOFOLLOW, AtFlags::empty()] {
                match statat(root, rest, flags) {
                    Ok(stat) => denied.folders.push((state.clone(), stat)),
                    Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => {}
                    Err(error) => return Err(not_judged(state, error)),
                }
            }
        }
        Ok(denied)
    }

    /// The names no write reaches in any folder: each project path that is a
    /// direct child (`nika.yaml`, `.nika`).
    fn project_names() -> Vec<String> {
        (read_only_project_paths("").into_iter())
            .filter_map(|path| {
                let name = path.strip_prefix('/')?;
                (!name.contains('/')).then(|| name.to_owned())
            })
            .collect()
    }

    /// Walk `rest` from the held run root: `None` when the folder is reached,
    /// otherwise the step that stopped the walk.
    fn walk(
        root: BorrowedFd<'_>,
        base: &str,
        rest: &str,
        denied: &Denied,
        made: &mut Made,
    ) -> Option<Step> {
        let names: Vec<&str> = rest.split('/').filter(|name| !name.is_empty()).collect();
        let mut held: Option<OwnedFd> = None;
        let mut path = PathBuf::from(base);
        for (at, name) in names.iter().enumerate() {
            let dir = held.as_ref().map_or(root, AsFd::as_fd);
            path.push(name);
            match step(dir, name, &path, at + 1 == names.len(), denied, made) {
                Step::Held(fd) => held = Some(fd),
                stopped => return Some(stopped),
            }
            at_walk_point(WalkPoint::Held, &path);
        }
        None
    }

    /// Open, or make then open, the folder `name` in the held folder `dir`,
    /// never through a link, then judge it against the names no write
    /// reaches. `last`: `name` is the folder the grant names itself. A folder
    /// made here is in `made` from the moment `mkdirat` makes it.
    fn step(
        dir: BorrowedFd<'_>,
        name: &str,
        path: &Path,
        last: bool,
        denied: &Denied,
        made: &mut Made,
    ) -> Step {
        let mut fresh = false;
        let fd = match openat(dir, name, FOLDER, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => {
                match mkdirat(dir, name, Mode::RWXU | Mode::RWXG | Mode::RWXO) {
                    Ok(()) => {
                        fresh = true;
                        made.push((path.to_path_buf(), None));
                        at_walk_point(WalkPoint::Made, path);
                    }
                    Err(Errno::EXIST) => {}
                    Err(error) => return refused(path, format!("not made: {error}")),
                }
                match openat(dir, name, FOLDER, Mode::empty()) {
                    Ok(fd) => fd,
                    Err(error) => return standing(dir, name, path, last, error),
                }
            }
            Err(error) => return standing(dir, name, path, last, error),
        };
        match denied_as(dir, &fd, denied) {
            Ok(None) => {
                if fresh && let Some(entry) = made.last_mut() {
                    entry.1 = fd.try_clone().ok();
                }
                Step::Held(fd)
            }
            Ok(Some(denied_name)) => {
                let same = format!("the same folder as `{denied_name}`, which no write reaches");
                if !fresh {
                    return refused(path, same);
                }
                match unlinkat(dir, name, AtFlags::REMOVEDIR) {
                    Ok(()) => {
                        made.pop();
                        refused(
                            path,
                            format!("{same}; the folder made under this name is removed"),
                        )
                    }
                    Err(error) => refused(
                        path,
                        format!("{same}; the folder made under this name is not removed: {error}"),
                    ),
                }
            }
            Err(error) => refused(path, format!("not judged: {error}")),
        }
    }

    /// The name no write reaches that the folder `fd`, held in `dir`, is the
    /// same entry as: a project name of `dir` or a state folder, each as its own
    /// entry and as the place it resolves to. An error that leaves it unknown is
    /// returned, never taken as "not denied".
    fn denied_as(
        dir: BorrowedFd<'_>,
        fd: &OwnedFd,
        denied: &Denied,
    ) -> rustix::io::Result<Option<String>> {
        let held = fstat(fd)?;
        let same = |other: &Stat| other.st_dev == held.st_dev && other.st_ino == held.st_ino;
        for name in &denied.names {
            // The entry itself, then the place it resolves to: a linked `.nika` is
            // denied where it points too. A link that resolves nowhere stays denied
            // by its own entry.
            for flags in [AtFlags::SYMLINK_NOFOLLOW, AtFlags::empty()] {
                match statat(dir, name.as_str(), flags) {
                    Ok(stat) if same(&stat) => return Ok(Some(name.clone())),
                    Ok(_) | Err(Errno::NOENT) => {}
                    Err(Errno::NOTDIR | Errno::LOOP) if flags.is_empty() => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok((denied.folders.iter())
            .find(|(_, stat)| same(stat))
            .map(|(path, _)| path.clone()))
    }

    /// The step at `name` in `dir` that `openat` refused with `error`, by
    /// what stands there: a link above the folder leaves it behind, a link at
    /// the folder itself, a file or another entry refuses.
    fn standing(dir: BorrowedFd<'_>, name: &str, path: &Path, last: bool, error: Errno) -> Step {
        match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => match FileType::from_raw_mode(stat.st_mode) {
                FileType::Symlink if !last => Step::BehindLink,
                FileType::Symlink => refused(path, "a symbolic link".to_owned()),
                FileType::RegularFile => refused(path, "a file".to_owned()),
                FileType::Directory => refused(path, format!("not read: {error}")),
                _ => refused(path, "an entry that is not a folder".to_owned()),
            },
            Err(error) => refused(path, format!("not read: {error}")),
        }
    }

    /// Where the folder `fd` stands now, as the system names it: `None` when
    /// the system cannot say, or says it was removed.
    fn where_now(fd: &OwnedFd) -> Option<String> {
        #[cfg(target_os = "macos")]
        let named = rustix::fs::getpath(fd).ok()?.into_string().ok()?;
        #[cfg(target_os = "linux")]
        let named = {
            use std::os::fd::AsRawFd as _;
            let link = format!("/proc/self/fd/{}", fd.as_raw_fd());
            rustix::fs::readlink(link.as_str(), Vec::new())
                .ok()?
                .into_string()
                .ok()?
        };
        (!named.ends_with(" (deleted)")).then_some(named)
    }

    fn not_judged(state: &str, error: Errno) -> FolderRefusal {
        FolderRefusal {
            path: state.to_owned(),
            found: format!("not judged: {error}"),
        }
    }

    fn refused(path: &Path, found: String) -> Step {
        Step::Refused(FolderRefusal {
            path: path.display().to_string(),
            found,
        })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod held {
    use std::path::Path;

    use super::MadeFolders;

    /// No held-descriptor walk on this platform: nothing is made.
    pub(super) fn make_all(
        _root: &Path,
        _base: &str,
        _walks: &[(String, String)],
        _state_folders: &[String],
        _done: &mut MadeFolders,
    ) {
    }
}
