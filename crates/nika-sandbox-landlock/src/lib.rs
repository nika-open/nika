// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika-sandbox-landlock` — the Linux command sandbox (the `CommandSandbox`
//! seam · spec 01 §permits · ADR-095 Layer 6).
//!
//! Confines the `exec` verb's CHILD process by wrapping it in the `bwrap`
//! (bubblewrap) launcher with a mount + namespace jail generated from the
//! workflow's [`SandboxSpec`] (derived from `permits.fs` / `permits.net`). The
//! wrapper model (the same one Claude Code / Codex / Cursor use, and the exact
//! model the macOS sibling `nika-sandbox-seatbelt` uses) needs NO `unsafe` and
//! NO FFI — this crate only builds the launcher argv; the runner spawns the
//! result. (Landlock LSM hardening — the unprivileged in-kernel path-filter —
//! is the named follow-on; bwrap's namespaces are the shipping floor and share
//! this crate's spec-to-grant logic.)
//!
//! ## What the jail enforces (deny-default)
//!
//! - **Network** — the [`NetPolicy`] tri-state: `Deny` keeps the network
//!   namespace unshared (`--unshare-all` — loopback included, the stricter
//!   reading of the loopback-only floor: bwrap cannot bring `lo` up alone);
//!   `Allow` re-shares it (`--share-net`, the explicit escape hatch);
//!   `Allowlist` re-shares it too and the child gets the egress proxy's env
//!   contract (the Anthropic sandbox-runtime model — the proxy in
//!   `nika-exec-runner` serves exactly the declared `permits.net.http` set).
//!   HONEST LIMIT, stated loudly: bwrap cannot express a loopback-only
//!   fence, so on Linux the allowlist arm's OS floor is the env contract —
//!   an env-honoring client (curl · wget · node · python) is confined to
//!   the allowlist, while a client that strips its proxy env reaches
//!   anything (unlike macOS, where the Seatbelt port fence closes that).
//!   srt's own answer — `--unshare-net` + a socat bridge over a
//!   bind-mounted unix socket pair — is the named follow-on that brings
//!   Linux to the same strength.
//! - **Writes** — allowed ONLY under the declared `fs_write` prefixes that
//!   exist at spawn plus scratch (`--bind`). Everything else is read-only or
//!   absent. A write grant that names nothing yet cannot be bound (bwrap binds
//!   only an existing source, and a jailed command cannot create its own
//!   grant): it is left out and said on stderr with its remedy, never refused,
//!   because every exec receives every write grant of its workflow and another
//!   task may be the one that creates it. Each path of `fs_write_denied` that
//!   is an existing folder at or under a write bind, a write bind included,
//!   is bound over itself (`--bind`) after every write bind, shallowest
//!   first, so no later bind covers it and it can be neither renamed nor
//!   removed while its contents stay writable; then each existing file under
//!   a write bind is mounted read-only over it (`--ro-bind`), and a link to
//!   such a file where it points. A path that does not exist is left out:
//!   bwrap mounts only an existing source. Each path of `fs_write_file_only`
//!   at or under a write bind is held as the jail is built: an existing folder
//!   is bound over itself the same way, and an existing regular file is bound
//!   over itself read-write after every write bind, whatever the order of the
//!   grants, so it stays writable in place and, a mount point, it can be
//!   neither removed nor replaced. A link there, and a path that does not
//!   exist, are left out: a file the command creates there is a plain file.
//! - **Reads** — the system paths every binary + the dynamic linker need are
//!   bound read-only (`--ro-bind`, else nothing runs); the declared `fs_read`
//!   prefixes are added read-only; SENSITIVE user paths (`~/.ssh`, `~/.aws`,
//!   arbitrary `$HOME` files) are bound NOWHERE, so they are absent from the
//!   jail's mount namespace (deny-default · the strongest form of read-deny).
//! - **Programs** — a command starts only from a path the jail holds: the
//!   system folders or a declared grant. A refusal is one fixed sentence,
//!   chosen by the first launcher line on stderr: the launcher's report that
//!   it could not find the program (with where to install it), its report
//!   that the program is not executable, or that the task's stderr holds the
//!   line. No refusal copies a character of stderr.
//!
//! ## Coarseness (honest limits · identical to the sibling)
//!
//! `permits.fs` globs are gitignore-style; a bwrap `--bind` is a literal path.
//! This crate binds the glob's literal prefix — a COARSENING (the jail admits
//! at least the declared reach). The precise glob check is `permits_fit`'s
//! static job; the sandbox is the OS FLOOR (no network · no out-of-bounds
//! writes · no sensitive reads), path-prefix granularity, not per-file.
//!
//! ONE ASYMMETRY with the macOS sibling, stated loudly: an EXACT-file grant
//! binds exactly that file, so a `SQLite` database granted by its file path
//! CANNOT run WAL here — the `-wal`/`-shm`/`-journal` sidecars are
//! same-stem siblings created AT RUNTIME, and bwrap has no future-file bind
//! (a source that does not exist yet cannot be bound; binding the parent
//! directory would over-grant the whole tree). The same holds for any file a
//! jailed command must CREATE under an exact-file grant. The Seatbelt backend
//! expresses the family precisely as three exact-path `literal` filters; bwrap
//! cannot. The honest Linux contract: **a database grant names its directory**
//! (`/data/db-dir/**`), never the bare file.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;

use nika_kernel::command_sandbox::{
    CommandSandbox, CommandSandboxError, fold_sandbox_prefix, names_system_root,
    stderr_signals_confinement_denial,
};
use nika_kernel::process::{NetPolicy, SandboxSpec, ShellAdapterOutcome, ShellCommand};

/// The bubblewrap launcher. A fixed absolute path (not `$PATH`) so a hijacked
/// `PATH` cannot point the sandbox at an impostor launcher.
const LAUNCHER: &str = "/usr/bin/bwrap";

/// System trees every dynamically-linked binary needs bound read-only to even
/// start (the linker, shared libs, the shell). Absent trees are silently
/// skipped at wrap time (a minimal container may lack `/sbin`), so binding a
/// non-existent path is never an error.
const SYSTEM_RO_BINDS: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/etc/alternatives",
    "/etc/ld.so.cache",
];

/// The Linux command sandbox (`bwrap` + a generated namespace jail).
#[derive(Debug, Clone, Copy, Default)]
pub struct LandlockSandbox;

impl LandlockSandbox {
    /// Construct the Linux sandbox.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Whether the bwrap launcher is present (Linux + the binary exists).
    /// On any non-Linux target this is `false` (fail-closed).
    #[must_use]
    pub fn available() -> bool {
        available_given(cfg!(target_os = "linux"), Path::new(LAUNCHER).exists())
    }
}

impl CommandSandbox for LandlockSandbox {
    fn confine(
        &self,
        spec: &SandboxSpec,
        command: ShellCommand,
    ) -> Result<ShellCommand, CommandSandboxError> {
        if !Self::available() {
            return Err(CommandSandboxError::Unavailable {
                reason: format!("{LAUNCHER} not available on this host"),
            });
        }
        let jail = build_jail_args(spec)?;
        if let Some(line) = unbound_writes(spec) {
            // One line per spawn on the runner's stderr channel, never a refusal.
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        }
        Ok(wrap(command, jail))
    }

    fn backend(&self) -> &'static str {
        "landlock"
    }

    fn classify_outcome(&self, status: i32, stderr: &str) -> ShellAdapterOutcome {
        classify_terminal_outcome(status, stderr)
    }
}

/// Bubblewrap's wrapper-status table, kept pure so every host can verify the
/// Linux decision without pretending to execute a Linux jail locally.
/// Status 0 is always the inner process. Status 126 and a `bwrap:` line are
/// launcher refusals. An inner kernel EPERM/EACCES (#1068) is authority at
/// any other non-zero so `capture: structured` cannot swallow a jail deny.
/// A missing bind still surfaces as ENOENT (`No such file`); that class is
/// not distinguishable from an authored miss and stays process.
/// What a refusal says is [`refusal_reason`]'s.
fn classify_terminal_outcome(status: i32, stderr: &str) -> ShellAdapterOutcome {
    if status == 0 {
        return ShellAdapterOutcome::process();
    }
    let launcher_line = stderr
        .lines()
        .map(str::trim_start)
        .find(|line| line.starts_with("bwrap:"));
    if status == 126 || launcher_line.is_some() || stderr_signals_confinement_denial(stderr) {
        ShellAdapterOutcome::authority_refusal(refusal_reason(status, launcher_line))
    } else {
        ShellAdapterOutcome::process()
    }
}

/// The reason of a refusal: one fixed sentence, chosen by the first launcher line, trimmed at
/// the end, and copying no character of it:
/// - `bwrap: execvp <anything>: No such file or directory`: the launcher's report that it could
///   not find the command's program in the jail, what the jail holds ([`system_folders`] and
///   the declared grants) and where to install the program;
/// - `bwrap: execvp <anything>: Permission denied`: the launcher's report that the program is
///   not executable in the jail, and what to check;
/// - any other launcher line: that the task's stderr holds it.
///
/// With no launcher line, the reason is the first sentence alone.
fn refusal_reason(status: i32, launcher_line: Option<&str>) -> String {
    let refused = format!("landlock/bwrap refused the confined process (status {status})");
    let Some(line) = launcher_line.map(str::trim_end) else {
        return refused;
    };
    let execvp = line.strip_prefix("bwrap: execvp ");
    if execvp.is_some_and(|rest| rest.ends_with(": No such file or directory")) {
        format!(
            "{refused}: stderr carries the launcher's report that it could not find the \
             command's program in the jail, which holds the system folders ({}) and the paths \
             the workflow grants. If the program is installed elsewhere, install it under one \
             of them or grant its folder for reading in `permits.fs.read`.",
            system_folders()
        )
    } else if execvp.is_some_and(|rest| rest.ends_with(": Permission denied")) {
        format!(
            "{refused}: stderr carries the launcher's report that the command's program is not \
             executable in the jail; make it executable, or check that its folder is granted \
             for reading."
        )
    } else {
        format!("{refused}: stderr carries a line from the launcher; the task's stderr holds it.")
    }
}

/// The folders of [`SYSTEM_RO_BINDS`] a program can be installed under, as a refusal names
/// them: every entry not under `/etc`.
fn system_folders() -> String {
    (SYSTEM_RO_BINDS.iter().copied())
        .filter(|path| !Path::new(path).starts_with("/etc"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The availability DECISION, pure — Linux AND the launcher binary both
/// present, never either alone (fail-closed). Split from
/// [`LandlockSandbox::available`] so the truth table is testable on EVERY
/// platform (the same Gate-5 discipline as the macOS sibling).
fn available_given(is_linux: bool, launcher_exists: bool) -> bool {
    is_linux && launcher_exists
}

/// Build the bwrap jail argv (deny-default · see module doc) from the spec.
///
/// The base is a fully unshared namespace with a fresh `/proc` + `/tmp`, the
/// system trees bound read-only, network denied. Declared reads add `--ro-bind`,
/// declared writes add `--bind`; `$HOME` is never bound, so sensitive home files
/// are simply absent from the jail.
fn build_jail_args(spec: &SandboxSpec) -> Result<Vec<String>, CommandSandboxError> {
    // Fresh namespaces · deny-default. `--unshare-all` drops net/ipc/pid/uts/
    // cgroup/user; `--die-with-parent` ties the child's lifetime to the runner;
    // a minimal virtual filesystem gets a fresh proc + dev + a private tmp.
    let mut a: Vec<String> = [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();

    // System trees read-only (skip any that do not exist on this host).
    for tree in SYSTEM_RO_BINDS {
        if Path::new(tree).exists() {
            a.push("--ro-bind".to_owned());
            a.push((*tree).to_owned());
            a.push((*tree).to_owned());
        }
    }

    // Declared reads · read-only binds under the validated literal prefix.
    let mut readable = Vec::new();
    for glob in &spec.fs_read {
        let Some(prefix) = grant_subpath(glob)? else {
            continue; // a glob with no literal prefix is un-expressible as a bind
        };
        a.push("--ro-bind-try".to_owned());
        a.push(prefix.clone());
        a.push(prefix.clone());
        readable.push(prefix);
    }

    // Declared writes · read-write binds of what exists now, under the validated literal
    // prefix. A source that vanishes before the mount fails the launcher loudly (`--bind`,
    // never a skipping `--bind-try`); one absent already is said by `unbound_writes`.
    let mut writable = Vec::new();
    for glob in &spec.fs_write {
        let Some(prefix) = grant_subpath(glob)? else {
            continue;
        };
        if Path::new(&prefix).exists() {
            writable.push(prefix);
        }
    }

    // The write binds, between the folders above a hidden one that they hold: the read-only ones
    // before them, the writable ones after; the masks after every bind.
    let (mounts, masks) = write_mounts(&spec.fs_denied, &readable, &writable)?;
    a.extend(mounts);

    // The paths no write grant opens and the paths that take a regular file only, after every
    // write bind · each folder the jail holds is bound over itself, shallowest first, so it stays
    // where it is while its contents stay writable; then each file that takes a regular file
    // only is bound over itself read-write, so it stays writable and in place; then each denied
    // file is mounted read-only over it.
    let held = held_over(&spec.fs_write_denied, &spec.fs_write_file_only, &writable);
    for path in held.folders.into_iter().chain(held.writable_files) {
        a.extend(["--bind".to_owned(), path.clone(), path]);
    }
    for path in held.read_only_files {
        a.extend(["--ro-bind".to_owned(), path.clone(), path]);
    }

    a.extend(masks);

    // Network: `--unshare-all` already dropped the net namespace. The ALLOW
    // arms re-share it and bind the resolver config read-only — Allow (the
    // explicit escape hatch) and Allowlist, which shares the namespace so
    // the loopback egress proxy is reachable and serves the declared hosts
    // via the env contract (the srt model · bwrap cannot fence loopback-only
    // — the socat bridge is the named follow-on · module doc). Every other
    // arm — Deny and, by the #[non_exhaustive] law, any future variant —
    // fails CLOSED: the namespace stays unshared, no network physically.
    if matches!(spec.net, NetPolicy::Allow | NetPolicy::Allowlist(_)) {
        a.push("--share-net".to_owned());
        if Path::new("/etc/resolv.conf").exists() {
            a.push("--ro-bind".to_owned());
            a.push("/etc/resolv.conf".to_owned());
            a.push("/etc/resolv.conf".to_owned());
        }
    }

    Ok(a)
}

/// The [`SandboxSpec::fs_denied`] folders the jail hides, once each, shallowest first, at the path
/// each one has inside the jail: a bind's destination joined with the folder's place below the
/// bind's canonical source. A folder that does not exist, or lies outside every bind, is not in
/// the jail's view to begin with; one inside another hidden one is hidden with it.
///
/// # Errors
///
/// [`CommandSandboxError::Profile`] when a bind lies inside a denied folder: mounting it would
/// put that folder in reach, so the jail is refused rather than built without it.
fn masked_folders(denied: &[String], bound: &[String]) -> Result<Vec<String>, CommandSandboxError> {
    use std::path::PathBuf;
    // Each bind as the jail names it and as the host resolves it.
    let binds: Vec<(PathBuf, PathBuf)> = (bound.iter())
        .filter_map(|b| Some((PathBuf::from(b), std::fs::canonicalize(b).ok()?)))
        .collect();
    let folders: Vec<PathBuf> = (denied.iter())
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .filter(|folder| folder.is_dir())
        .collect();
    for (written, source) in &binds {
        if folders.iter().any(|folder| source.starts_with(folder)) {
            return Err(CommandSandboxError::Profile {
                reason: format!(
                    "the grant `{}` lies in a folder no jail reaches (the engine's own folder or \
                     a state folder)",
                    written.display()
                ),
            });
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for folder in &folders {
        for (written, source) in &binds {
            if let Ok(below) = folder.strip_prefix(source) {
                out.push(written.join(below));
            }
        }
    }
    out.sort();
    out.dedup();
    let mut kept: Vec<PathBuf> = Vec::new();
    for folder in out {
        if !kept.iter().any(|outer| folder.starts_with(outer)) {
            kept.push(folder);
        }
    }
    Ok((kept.into_iter())
        .map(|folder| folder.display().to_string())
        .collect())
}

/// The write binds and the mounts that keep the [`SandboxSpec::fs_denied`] folders out of the jail
/// (spec 10 §The state folder), as `(mounts, masks)`:
/// - `mounts`, after the read binds: each folder between a bind and a denied folder under it is
///   bound over itself, shallowest first, so it is a mountpoint a program cannot rename and the
///   denied folder stays where the next jail's listing looks for it. One under no write bind is
///   bound read-only before the write binds, so a write bind below it stays writable; then the
///   write binds; then each one under a write bind, bound read-write;
/// - `masks`, after every bind: each denied folder at or under a bind hidden behind an empty
///   read-only tmpfs. A mount that fails fails the launcher, so the program never runs with such
///   a folder reachable.
///
/// # Errors
///
/// As [`masked_folders`].
fn write_mounts(
    denied: &[String],
    readable: &[String],
    writable: &[String],
) -> Result<(Vec<String>, Vec<String>), CommandSandboxError> {
    let bound: Vec<String> = readable.iter().chain(writable).cloned().collect();
    let hidden = masked_folders(denied, &bound)?;
    let (mut mounts, mut held_open) = (Vec::new(), Vec::new());
    for folder in held_chain(&hidden, &bound) {
        if writable.iter().any(|w| Path::new(&folder).starts_with(w)) {
            held_open.extend(["--bind".to_owned(), folder.clone(), folder]);
        } else {
            mounts.extend(["--ro-bind".to_owned(), folder.clone(), folder]);
        }
    }
    for prefix in writable {
        mounts.extend(["--bind".to_owned(), prefix.clone(), prefix.clone()]);
    }
    mounts.extend(held_open);
    let mut masks = Vec::new();
    for folder in hidden {
        masks.push("--tmpfs".to_owned());
        masks.push(folder.clone());
        masks.push("--remount-ro".to_owned());
        masks.push(folder);
    }
    Ok((mounts, masks))
}

/// The folders between a bind and each of `masks` below it, once each, shallowest first: from the
/// deepest bind holding a mask, each folder on the way down to the mask, the mask itself left
/// out (its own mount holds it).
fn held_chain(masks: &[String], bound: &[String]) -> Vec<String> {
    use std::path::PathBuf;
    let mut out: Vec<PathBuf> = Vec::new();
    for mask in masks.iter().map(Path::new) {
        let bind = (bound.iter().map(Path::new))
            .filter(|bind| mask.starts_with(bind) && mask != *bind)
            .max_by_key(|bind| bind.components().count());
        let Some(below) = bind.and_then(|bind| Some((bind, mask.strip_prefix(bind).ok()?))) else {
            continue;
        };
        let (mut at, parts) = (
            below.0.to_path_buf(),
            below.1.components().collect::<Vec<_>>(),
        );
        for part in &parts[..parts.len().saturating_sub(1)] {
            at.push(part);
            out.push(at.clone());
        }
    }
    out.sort();
    out.dedup();
    (out.into_iter())
        .map(|folder| folder.display().to_string())
        .collect()
}

/// What [`held_over`] holds in place after every write bind, each path folded, once.
struct Held {
    /// The folders bound over themselves read-write, shallowest first.
    folders: Vec<String>,
    /// The regular files of [`SandboxSpec::fs_write_file_only`] bound over themselves
    /// read-write.
    writable_files: Vec<String>,
    /// The files of [`SandboxSpec::fs_write_denied`] mounted read-only over themselves.
    read_only_files: Vec<String>,
}

/// The [`SandboxSpec::fs_write_denied`] and [`SandboxSpec::fs_write_file_only`] entries the
/// jail holds ([`Held`]):
/// - each existing folder of either list at or under one of the `writable` binds, a write bind
///   included, bound over itself after every write bind (shallowest first) so no later bind
///   covers it and it can be neither renamed nor removed while its contents stay writable;
/// - each existing regular file of `file_only` at or under one of them, a write bind included,
///   bound over itself read-write after every write bind, so a wider write bind listed after
///   its own grant never covers it: it stays writable in place and can be neither removed nor
///   replaced;
/// - each existing file of `denied` at or under one of them, mounted read-only over itself; a
///   link to a file is held where it points, when that file is under a write bind too.
///
/// bwrap mounts only an existing source, so a path that does not exist is left out; one under
/// no write bind is read-only in the jail already; a link to a folder is left out, and so is a
/// link at a path of `file_only`. Each entry is read on disk here, when the jail is built.
fn held_over(denied: &[String], file_only: &[String], writable: &[String]) -> Held {
    let mut folders: Vec<String> = Vec::new();
    let mut writable_files: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for path in file_only
        .iter()
        .filter_map(|path| fold_sandbox_prefix(path.as_str()))
        .filter(|path| writable.iter().any(|bind| under(path, bind)))
    {
        // Never followed: a link stands for neither a folder nor a file here.
        let Ok(entry) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let kind = entry.file_type();
        let held = if kind.is_dir() {
            &mut folders
        } else if kind.is_file() {
            &mut writable_files
        } else {
            continue;
        };
        if !held.contains(&path) {
            held.push(path);
        }
    }
    for path in denied
        .iter()
        .filter_map(|path| fold_sandbox_prefix(path.as_str()))
        .filter(|path| writable.iter().any(|bind| under(path, bind)))
    {
        let Ok(entry) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let kind = entry.file_type();
        if kind.is_dir() {
            // A write bind too: a later write bind over a folder above it would cover it.
            if !folders.contains(&path) {
                folders.push(path);
            }
            continue;
        }
        let held = if kind.is_symlink() {
            linked_file_under(&path, writable)
        } else {
            kind.is_file().then_some(path)
        };
        if let Some(held) = held
            && !files.contains(&held)
        {
            files.push(held);
        }
    }
    // A folder bound after one inside it would cover that mount.
    folders.sort_by_key(|folder| folder.matches('/').count());
    Held {
        folders,
        writable_files,
        read_only_files: files,
    }
}

/// Whether `path` is `folder` or sits under it.
fn under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Where the link `path` points, when it is an existing file under one of the `writable` binds
/// (each resolved to compare): spelled under the bind it reached, as the jail sees it. A file
/// under no write bind is read-only in the jail already or not in it at all, and is never
/// mounted into it.
fn linked_file_under(path: &str, writable: &[String]) -> Option<String> {
    let target = std::fs::canonicalize(path).ok()?;
    if !target.is_file() {
        return None;
    }
    writable.iter().find_map(|bind| {
        let resolved = std::fs::canonicalize(bind).ok()?;
        let rest = target.strip_prefix(&resolved).ok()?;
        if rest.as_os_str().is_empty() {
            return Some(bind.clone());
        }
        Some(Path::new(bind).join(rest).to_string_lossy().into_owned())
    })
}

/// The one line naming the write grants the jail leaves unbound because they name nothing yet,
/// with the remedy; `None` when every write grant exists. bwrap binds only an existing source,
/// and a jailed command cannot create its own grant (its parent is not writable). Every exec
/// receives every write grant of its workflow, and a grant may serve another task (an engine
/// write, a later step), so an absent one is said, never refused and never silently dropped.
fn unbound_writes(spec: &SandboxSpec) -> Option<String> {
    let absent: Vec<String> = (spec.fs_write.iter())
        .filter_map(|glob| grant_subpath(glob).ok().flatten())
        .filter(|path| !Path::new(path).exists())
        .collect();
    (!absent.is_empty()).then(|| {
        format!(
            "nika sandbox: the Linux jail binds only paths that exist, so a jailed command cannot \
             create {}: {} · grant the folder instead, written `dir/` or `dir/**`, which is made \
             before the command starts under the run root, or make sure the path exists before \
             an exec writes into it",
            if absent.len() == 1 {
                "this write grant"
            } else {
                "these write grants"
            },
            absent.join(", ")
        )
    })
}

/// Wrap a command in `bwrap <jail args> -- <inner argv>`.
///
/// The inner invocation is reconstructed faithfully: the shell form becomes
/// `/bin/sh -c <line>` (jailed), the argv form runs the program directly.
/// `cwd` / `env` / `stdin` / `timeout` ride on the OUTER command so they apply
/// to the launcher and are inherited by the confined child. `pre_validated` is
/// set (the blocklist floor already ran on the ORIGINAL command; the wrapped
/// launcher argv must not be re-scanned).
fn wrap(command: ShellCommand, jail: Vec<String>) -> ShellCommand {
    let inner: Vec<String> = if command.shell {
        let line = if command.args.is_empty() {
            command.program.clone()
        } else {
            format!("{} {}", command.program, command.args.join(" "))
        };
        vec!["/bin/sh".to_owned(), "-c".to_owned(), line]
    } else {
        let mut v = Vec::with_capacity(1 + command.args.len());
        v.push(command.program.clone());
        v.extend(command.args.iter().cloned());
        v
    };

    let mut wrapped = ShellCommand::new(LAUNCHER);
    let mut args = Vec::with_capacity(jail.len() + 1 + inner.len());
    args.extend(jail);
    args.push("--".to_owned());
    args.extend(inner);
    wrapped.args = args;
    wrapped.shell = false;
    wrapped.cwd = command.cwd;
    wrapped.env = command.env;
    wrapped.env_passthrough = command.env_passthrough;
    wrapped.stdin = command.stdin;
    wrapped.timeout = command.timeout;
    wrapped.pre_validated = true; // the original already passed the floor; the launcher is benign
    wrapped.sandbox = None; // already confined
    wrapped
}

/// The grant subpath for a glob: its literal prefix, VALIDATED so the floor
/// holds even against a hostile or wrong permit (the sandbox's whole job). The
/// transform that turns a declared glob into a real OS grant must never be able
/// to express a whole-filesystem or system-root grant. (Identical soundness
/// contract to the macOS sibling's `grant_subpath` — the two backends validate
/// permits the same way.)
///
/// - `Ok(None)` — the glob has no literal prefix (`**/x` · `*`) — skipped.
/// - `Ok(Some(p))` — a safe absolute path.
/// - `Err(Profile)` — the prefix would over-grant or is non-canonical: root
///   `/`, a non-absolute / `~` / `$`-bearing path, a `..` traversal, or a bare
///   system-root directory (`/etc`, `/usr`, `/home`, … — a filename glob that
///   trims to one of these would bind the whole tree). Fail-closed: the caller
///   maps this to a refusal to spawn.
fn grant_subpath(glob: &str) -> Result<Option<String>, CommandSandboxError> {
    let prefix = literal_prefix(glob);
    if prefix.is_empty() {
        return Ok(None);
    }
    let refuse = |why: &str| {
        Err(CommandSandboxError::Profile {
            reason: format!("permits path {glob:?} cannot be confined: {why}"),
        })
    };
    if !prefix.starts_with('/') {
        // rejects relative (`./out`, `data/`), `~/…`, and `$VAR/…` — bwrap has
        // no shell expansion, so these would not match the canonical path.
        return refuse("a sandbox path must be absolute (canonicalize it first)");
    }
    if prefix.contains('\0') {
        return refuse("a NUL byte cannot be expressed in a bwrap bind argument");
    }
    // Fold to what the KERNEL will see before comparing. Trimming
    // trailing slashes is not a fixed point: `/root/./x*` trimmed to
    // `/root/.` and `//etc/passwd*` to `//etc`, neither of which is a
    // string in SYSTEM_ROOTS — and both of which the kernel resolves
    // straight back to the root, binding it read-write into the jail
    // (2026-08-02). One fold, shared with the seatbelt sibling, so the
    // two cannot drift apart on the answer.
    let Some(folded) = fold_sandbox_prefix(&prefix) else {
        return refuse("this path cannot be expressed as a stable bind");
    };
    if names_system_root(&folded, SYSTEM_ROOTS) {
        return refuse("a bare system-root directory would over-bind its whole tree");
    }
    Ok(Some(folded))
}

/// The literal directory prefix of a `permits.fs` entry — everything before
/// the first `*`, trimmed back to the last path separator so a directory
/// boundary is kept. `./output/**` -> `./output`; `/data/lo*` -> `/data`;
/// `/data/x.txt` -> `/data/x.txt`; `**/y` -> empty (no literal prefix).
///
/// `*` is the one wildcard character of an entry: the grant matcher
/// (`nika_cap::glob_admits`) reads `?` and `[`…`]` as literal characters, so
/// the prefix runs through them. `/data/[Group] Title/**` -> `/data/[Group]
/// Title`, the folder the entry names, never the folder above it.
/// (Byte-identical to the sibling's `literal_prefix`.)
fn literal_prefix(glob: &str) -> String {
    let cut = glob.find('*').unwrap_or(glob.len());
    let head = &glob[..cut];
    match head.rfind('/') {
        Some(slash) if cut < glob.len() => head[..slash].to_owned(),
        _ => head.to_owned(),
    }
}

/// Bare system-root directories a permit must NOT bind (binding the whole tree
/// would defeat the jail). A filename glob that trims to one of these
/// (`/etc/passwd*` -> `/etc`) is refused; the author must declare a more
/// specific subpath (`/etc/myapp/**`). The Linux root set (the macOS sibling
/// carries the Darwin equivalents).
const SYSTEM_ROOTS: &[&str] = &[
    "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/var", "/opt", "/root", "/home", "/dev",
    "/proc", "/sys", "/run", "/tmp", "/boot", "/srv", "/mnt", "/media",
];

#[cfg(test)]
mod tests {
    mod file_only;

    use super::*;

    mod refusal;

    fn apply(outcome: ShellAdapterOutcome) -> Result<(), nika_kernel::ShellError> {
        nika_kernel::ShellResult::new(126, r#"{"ok":true}"#, "", std::time::Duration::ZERO)
            .with_adapter_outcome(outcome)
            .into_process_result()
            .map(|_| ())
    }

    #[test]
    fn terminal_outcome_table_is_platform_independent_and_fail_closed() {
        assert!(matches!(
            apply(classify_terminal_outcome(126, r#"{"ok":true}"#)),
            Err(nika_kernel::ShellError::Blocked { .. })
        ));
        assert!(matches!(
            apply(classify_terminal_outcome(
                1,
                "bwrap: setting up uid map: Permission denied"
            )),
            Err(nika_kernel::ShellError::Blocked { .. })
        ));
        assert!(apply(classify_terminal_outcome(7, "business validation failed")).is_ok());
        assert!(
            matches!(
                apply(classify_terminal_outcome(
                    1,
                    "cat: secret/key.txt: Permission denied\n"
                )),
                Err(nika_kernel::ShellError::Blocked { .. })
            ),
            "#1068: inner cat EACCES at status 1 is confinement, not structured data"
        );
        assert!(
            apply(classify_terminal_outcome(
                1,
                "cat: secret/key.txt: No such file or directory\n"
            ))
            .is_ok(),
            "bwrap-absent-bind ENOENT is not classifiable as confinement from stderr"
        );
        assert!(
            apply(classify_terminal_outcome(0, "Permission denied")).is_ok(),
            "status 0 is the inner process even if stderr mentions EACCES"
        );
    }

    /// The availability truth table — all four rows, platform-free.
    /// Kills Gate 5's three survivors: `-> true` (row 4 fails), `-> false`
    /// (row 1 fails), `&& → ||` (rows 2+3 fail).
    #[test]
    fn available_given_is_the_and_of_both_facts() {
        assert!(available_given(true, true));
        assert!(
            !available_given(true, false),
            "Linux without bwrap is UNAVAILABLE"
        );
        assert!(
            !available_given(false, true),
            "a launcher path on non-Linux is UNAVAILABLE"
        );
        assert!(!available_given(false, false));
    }

    /// A glob with no literal prefix yields no bind (not an error).
    #[test]
    fn no_literal_prefix_is_skipped() {
        assert_eq!(grant_subpath("**/x").unwrap(), None);
        assert_eq!(grant_subpath("*").unwrap(), None);
    }

    /// A declared absolute subpath becomes a bind target.
    #[test]
    fn absolute_prefix_is_granted() {
        assert_eq!(
            grant_subpath("/data/project/**").unwrap(),
            Some("/data/project".to_owned())
        );
        assert_eq!(
            grant_subpath("/data/x.txt").unwrap(),
            Some("/data/x.txt".to_owned())
        );
    }

    /// The soundness refusals — a permit can never bind the whole tree.
    #[test]
    fn over_grant_is_refused() {
        for hostile in [
            "/",
            "//",
            "/etc",
            "/usr",
            "/home",
            "/etc/passwd*",
            "relative/x",
            "~/s",
            "$HOME/x",
            "/a/../..",
            // macOS ships a case-insensitive filesystem: `/ETC` and
            // `/etc` are the SAME inode, so an exact-match root check
            // let these through the guard that exists to stop them
            // (2026-08-02). Linux is case-sensitive, where refusing
            // these can only ever refuse a path that does not exist.
            "/ETC/passwd*",
            "/ROOT/x*",
            "/Root/./x*",
            "/HOME//x*",
            // The escape of 2026-08-02. Every one of these named a
            // system root and was GRANTED: the check trimmed trailing
            // slashes and compared text, while the kernel folds `.` and
            // collapses `//`. `/root/./x*` became a read-write bind of
            // the host's `/root` inside the jail.
            "/root/./x*",
            "//etc/passwd*",
            "/home/./x*",
            "/root/.//x*",
            "/./usr/x*",
            "///var///x*",
        ] {
            assert!(
                grant_subpath(hostile).is_err(),
                "{hostile:?} must be refused"
            );
        }
    }

    /// The list is the contract — every entry, not the three the doc
    /// comment happens to name as examples. The old test tried exactly
    /// the prose's `/etc`, `/usr`, `/home`, so deleting any other root
    /// from the const left every test green.
    #[test]
    fn every_system_root_is_refused_in_every_spelling() {
        for root in SYSTEM_ROOTS {
            for spelled in [
                (*root).to_owned(),
                format!("{root}/"),
                format!("/{root}"),
                format!("{root}/./x*"),
                format!("{root}//x*"),
                format!("{root}/.//."),
                root.to_uppercase(),
                format!("{}/x*", root.to_uppercase()),
            ] {
                assert!(
                    grant_subpath(&spelled).is_err(),
                    "{spelled:?} reaches system root {root:?} and must be refused"
                );
            }
        }
    }

    #[test]
    fn literal_prefix_trims_to_directory_boundary() {
        assert_eq!(literal_prefix("./output/**"), "./output");
        assert_eq!(literal_prefix("/data/lo*"), "/data");
        assert_eq!(literal_prefix("/data/x.txt"), "/data/x.txt");
        assert_eq!(literal_prefix("**/y"), "");
    }

    /// The prefix ends where the grant matcher sees a wildcard, at the first
    /// `*`. `?` and `[`…`]` are literal characters of a `permits.fs` entry,
    /// so a folder whose name holds one is bound by its own name, and an
    /// entry without a `*` is one exact path.
    #[test]
    fn literal_prefix_ends_at_the_first_star_and_nowhere_else() {
        assert_eq!(
            literal_prefix("/data/[Group] Title/**"),
            "/data/[Group] Title"
        );
        assert_eq!(literal_prefix("/data/what?/*.txt"), "/data/what?");
        assert_eq!(literal_prefix("/data/a[1].txt"), "/data/a[1].txt");
        assert_eq!(literal_prefix("/data/what?"), "/data/what?");
        assert_eq!(literal_prefix("/data/[x]*/y"), "/data");
        assert_eq!(literal_prefix("[x]/**"), "[x]");
    }

    /// A grant on a folder whose name holds `[`, `]` or `?` reaches the
    /// jail as a bind of that folder, never of the folder above it.
    #[test]
    fn a_grant_with_literal_brackets_is_bound_by_its_own_folder() {
        assert_eq!(
            grant_subpath("/data/project/[Group] Title/**").unwrap(),
            Some("/data/project/[Group] Title".to_owned())
        );
        assert_eq!(
            grant_subpath("/data/project/what?/**").unwrap(),
            Some("/data/project/what?".to_owned())
        );
        let mut spec = SandboxSpec::new();
        spec.fs_read = vec!["/data/project/[Group] Title/**".to_owned()];
        let args = build_jail_args(&spec).unwrap();
        let bound: Vec<&str> = args
            .windows(3)
            .filter(|w| w[0] == "--ro-bind-try")
            .map(|w| w[1].as_str())
            .collect();
        assert_eq!(bound, vec!["/data/project/[Group] Title"]);
        assert!(
            !args.iter().any(|a| a == "/data/project"),
            "the folder above is bound by no argument: {args:?}"
        );
    }

    /// The jail denies network by default and re-shares only on request.
    #[test]
    fn network_is_deny_default() {
        let base = build_jail_args(&SandboxSpec::new()).unwrap();
        assert!(
            base.iter().any(|a| a == "--unshare-all"),
            "base unshares everything"
        );
        assert!(
            !base.iter().any(|a| a == "--share-net"),
            "no network by default"
        );

        let mut net = SandboxSpec::new();
        net.net = NetPolicy::Allow;
        let with_net = build_jail_args(&net).unwrap();
        assert!(
            with_net.iter().any(|a| a == "--share-net"),
            "network re-shared on request"
        );
    }

    /// The allowlist arm rides the shared namespace + the proxy's env
    /// contract (the srt model — bwrap cannot fence loopback-only, so the
    /// env contract IS the Linux floor; the socat bridge is the named
    /// follow-on · module doc).
    #[test]
    fn allowlist_rides_the_shared_namespace_and_the_env_contract() {
        let mut spec = SandboxSpec::new();
        spec.net = NetPolicy::Allowlist(nika_kernel::process::EgressAllowlist::new(vec![
            "api.example.com".to_owned(),
        ]));
        let args = build_jail_args(&spec).unwrap();
        assert!(
            args.iter().any(|a| a == "--share-net"),
            "the allowlist arm shares the namespace so the loopback proxy is reachable"
        );
    }

    /// Spec 10 §The state folder: each denied folder that exists under a bind is hidden behind an
    /// empty read-only tmpfs after every bind; one that is absent, outside every bind, or inside
    /// another hidden one adds no mount.
    #[test]
    fn a_denied_folder_under_a_bind_is_masked_after_every_bind() {
        let s = Scratch::new("masks");
        let state = s.0.join(".nika/state");
        std::fs::create_dir_all(state.join("w")).unwrap();
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![format!("{}/**", s.0.display())];
        spec.fs_denied = vec![
            state.display().to_string(),
            state.join("w").display().to_string(),
            s.0.join("absent/.nika/state").display().to_string(),
            "/nonexistent-nika-outside/.nika".to_owned(),
        ];
        let args = build_jail_args(&spec).unwrap();
        let canon = state.display().to_string();
        let masks: Vec<&[String]> = args
            .windows(4)
            .filter(|w| w[0] == "--tmpfs" && w[1] != "/tmp")
            .collect();
        assert_eq!(masks.len(), 1, "one mask: {args:?}");
        assert_eq!(
            masks[0],
            [
                "--tmpfs".to_owned(),
                canon.clone(),
                "--remount-ro".to_owned(),
                canon.clone()
            ]
        );
        let mask_at = args
            .windows(2)
            .position(|w| w[0] == "--tmpfs" && w[1] == canon)
            .unwrap();
        let last_bind = args
            .windows(1)
            .rposition(|w| w[0] == "--bind" || w[0] == "--ro-bind" || w[0] == "--ro-bind-try")
            .unwrap();
        assert!(mask_at > last_bind, "the mask follows every bind: {args:?}");
    }

    /// Each folder between a bind and a hidden folder is bound over itself before the masks, in the
    /// mode of its bind, so a program can rename none of them and the next jail finds the hidden
    /// folder where it is recorded.
    #[test]
    fn each_folder_above_a_masked_one_is_held_in_place() {
        let s = Scratch::new("held-chain");
        let state = s.0.join("sub/inner/.nika/state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(s.0.join("ro/.nika/state")).unwrap();
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![format!("{}/sub/**", s.0.display())];
        spec.fs_read = vec![format!("{}/ro/**", s.0.display())];
        spec.fs_denied = vec![
            state.display().to_string(),
            s.0.join("ro/.nika/state").display().to_string(),
        ];
        let args = build_jail_args(&spec).unwrap();
        let at = |flag: &str, path: &std::path::Path| {
            let p = path.display().to_string();
            args.windows(3)
                .position(|w| w[0] == flag && w[1] == p && w[2] == p)
        };
        let inner = at("--bind", &s.0.join("sub/inner")).expect("inner held writable");
        let nika = at("--bind", &s.0.join("sub/inner/.nika")).expect(".nika held writable");
        let ro =
            at("--ro-bind", &s.0.join("ro/.nika")).expect("a read bind's .nika held read-only");
        assert!(inner < nika, "shallowest first: {args:?}");
        let sub = s.0.join("sub").display().to_string();
        let binds_of_sub = (args.windows(3))
            .filter(|w| w[0] == "--bind" && w[1] == sub && w[2] == sub)
            .count();
        assert_eq!(
            binds_of_sub, 1,
            "the grant's own bind, never bound again: {args:?}"
        );
        assert!(at("--bind", &state).is_none(), "the mask holds itself");
        let mask = args
            .windows(2)
            .position(|w| w[0] == "--tmpfs" && w[1] == state.display().to_string())
            .expect("masked");
        assert!(nika < mask && ro < mask, "held before the masks: {args:?}");
    }

    /// The jail's mounts in their order: the read binds, then each folder held read-only above a
    /// hidden one (a self-bind of a path a read bind already made visible), then the write binds,
    /// so one on a sibling branch below a held folder stays writable, then each folder held
    /// writable, then the paths no write grant opens, then the masks.
    #[test]
    fn the_held_folders_sit_between_the_binds_they_must_not_cover() {
        let s = Scratch::new("held-order");
        let home = s.0.join("home");
        for dir in [
            "code/app/keep",
            "code/other/.nika/state",
            "code/w/sub/.nika/state",
        ] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let mut spec = SandboxSpec::new();
        spec.fs_read = vec![format!("{}/**", home.display())];
        spec.fs_write = vec![
            format!("{}/code/app/**", home.display()),
            format!("{}/code/w/**", home.display()),
        ];
        spec.fs_write_denied = vec![home.join("code/app/keep").display().to_string()];
        spec.fs_denied = vec![
            home.join("code/other/.nika/state").display().to_string(),
            home.join("code/w/sub/.nika/state").display().to_string(),
        ];
        let args = build_jail_args(&spec).unwrap();
        let at = |flag: &str, rel: &str| {
            let p = if rel.is_empty() {
                home.clone()
            } else {
                home.join(rel)
            };
            let p = p.display().to_string();
            args.windows(3)
                .position(|w| w[0] == flag && w[1] == p && w[2] == p)
                .expect("every mount of the scenario is in the jail")
        };
        let read = at("--ro-bind-try", "");
        let held_shut = [
            at("--ro-bind", "code"),
            at("--ro-bind", "code/other"),
            at("--ro-bind", "code/other/.nika"),
        ];
        let writes = [at("--bind", "code/app"), at("--bind", "code/w")];
        let held_open = [at("--bind", "code/w/sub"), at("--bind", "code/w/sub/.nika")];
        let held_over = at("--bind", "code/app/keep");
        let mask = |rel: &str| {
            let p = home.join(rel).display().to_string();
            args.windows(2)
                .position(|w| w[0] == "--tmpfs" && w[1] == p)
                .expect("every mount of the scenario is in the jail")
        };
        let masks = [
            mask("code/other/.nika/state"),
            mask("code/w/sub/.nika/state"),
        ];
        let order = [
            vec![read],
            held_shut.to_vec(),
            writes.to_vec(),
            held_open.to_vec(),
            vec![held_over],
            masks.to_vec(),
        ];
        for pair in order.windows(2) {
            let (before, after) = (&pair[0], &pair[1]);
            assert!(
                before.iter().max() < after.iter().min(),
                "{before:?} before {after:?}: {args:?}"
            );
        }
        assert!(
            held_shut.windows(2).all(|w| w[0] < w[1]),
            "shallowest first: {args:?}"
        );
        assert!(held_open[0] < held_open[1], "shallowest first: {args:?}");
    }

    /// A bind inside a denied folder would put that folder in reach: the jail is refused.
    #[test]
    fn a_bind_inside_a_denied_folder_refuses_the_jail() {
        let s = Scratch::new("bind-inside");
        let engine = s.0.join("home/.nika");
        std::fs::create_dir_all(engine.join("guard")).unwrap();
        let mut spec = SandboxSpec::new();
        spec.fs_read = vec![format!("{}/guard/**", engine.display())];
        spec.fs_denied = vec![engine.display().to_string()];
        let refused = build_jail_args(&spec).expect_err("a bind inside a denied folder");
        assert!(
            matches!(refused, CommandSandboxError::Profile { .. }),
            "{refused:?}"
        );
    }

    /// A directory of this test process, created now and removed when it drops.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("nika-landlock-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A declared write that exists becomes a read-write bind (never a skipping `--bind-try`);
    /// a declared read a ro-bind.
    #[test]
    fn declared_paths_become_binds() {
        let out = Scratch::new("out");
        let mut spec = SandboxSpec::new();
        spec.fs_read = vec!["/data/in/**".to_owned()];
        spec.fs_write = vec![format!("{}/**", out.0.display())];
        let args = build_jail_args(&spec).unwrap();
        let joined = args.join(" ");
        assert!(
            joined.contains("--ro-bind-try /data/in /data/in"),
            "read is a ro-bind: {joined}"
        );
        assert!(
            joined.contains(&format!("--bind {0} {0}", out.0.display())),
            "write is a rw-bind: {joined}"
        );
        assert!(
            !joined.contains("--bind-try"),
            "a write grant is never skipped silently: {joined}"
        );
        assert_eq!(unbound_writes(&spec), None, "every write grant exists");
    }

    /// A write grant that names nothing yet is no refusal (every exec receives every write grant
    /// of its workflow, and another task may create it), is left out of the jail, and is said:
    /// one line per spawn names every absent path and the remedy.
    #[test]
    fn an_absent_write_grant_is_said_with_its_remedy_and_never_bound() {
        let dir = Scratch::new("absent");
        let file = dir.0.join("later.txt");
        let missing = dir.0.join("missing");
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![
            file.display().to_string(),
            format!("{}/**", missing.display()),
        ];
        let args = build_jail_args(&spec).expect("an absent write grant is no refusal");
        let named = |path: &std::path::Path| args.iter().any(|a| a == &path.display().to_string());
        assert!(!named(&file) && !named(&missing), "{args:?}");
        let line = unbound_writes(&spec).expect("the absent grants are said");
        assert_eq!(
            line,
            format!(
                "nika sandbox: the Linux jail binds only paths that exist, so a jailed command \
                 cannot create these write grants: {}, {} · grant the folder instead, written \
                 `dir/` or `dir/**`, which is made before the command starts under the run \
                 root, or make sure the path exists before an exec writes into it",
                file.display(),
                missing.display()
            ),
            "one line names every absent path and the remedy"
        );
        // Once it exists, the same grant is bound and no longer said.
        std::fs::write(&file, "").unwrap();
        let joined = build_jail_args(&spec).unwrap().join(" ");
        assert!(
            joined.contains(&format!("--bind {0} {0}", file.display())),
            "{joined}"
        );
        let line = unbound_writes(&spec).expect("the missing directory is still said");
        assert!(
            line.contains(&format!("this write grant: {} ·", missing.display())),
            "{line}"
        );
    }

    /// The folders a write grant names, made before the command starts (`out/`, the root of
    /// `deep/a/**`), are bound read-write, each over itself, and no longer said.
    #[test]
    fn a_folder_grant_made_before_the_command_starts_is_bound() {
        let dir = Scratch::new("made");
        let out = dir.0.join("out");
        let deep = dir.0.join("deep/a");
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![
            format!("{}/", out.display()),
            format!("{}/**", deep.display()),
        ];
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&deep).unwrap();
        let args = build_jail_args(&spec).expect("the made folders are bound");
        for folder in [&out, &deep] {
            let path = folder.display().to_string();
            assert!(
                args.windows(3)
                    .any(|w| w[0] == "--bind" && w[1] == path && w[2] == path),
                "{path} is bound read-write: {args:?}"
            );
        }
        assert_eq!(unbound_writes(&spec), None, "every made folder is bound");
    }

    /// A write grant's folder inside a wider write grant (`out/a` in `out`), denied as a held
    /// folder, is bound over itself after every write bind, whichever order the grants come in,
    /// so `out`'s bind never covers it.
    #[test]
    fn a_held_write_grant_folder_inside_a_wider_one_is_bound_after_it() {
        let dir = Scratch::new("held-inside");
        let out = dir.0.join("out");
        let inner = out.join("a");
        std::fs::create_dir_all(&inner).unwrap();
        let (out, inner) = (out.display().to_string(), inner.display().to_string());
        for (writes, binds) in [
            (
                [out.clone(), inner.clone()],
                [out.clone(), inner.clone(), inner.clone()],
            ),
            (
                [inner.clone(), out.clone()],
                [inner.clone(), out.clone(), inner.clone()],
            ),
        ] {
            let mut spec = SandboxSpec::new();
            spec.fs_write = writes.to_vec();
            spec.fs_write_denied = vec![inner.clone()];
            let args = build_jail_args(&spec).expect("the binds");
            let bound: Vec<&str> = (args.windows(3))
                .filter(|w| w[0] == "--bind" && w[1] == w[2] && w[1].starts_with(&out))
                .map(|w| w[1].as_str())
                .collect();
            assert_eq!(bound, binds, "{writes:?}");
        }
    }

    /// A denied file is mounted read-only over the write binds, after all of them and once, only
    /// when it exists under one: a missing path is left out, and one under no write bind needs
    /// no mount. A denied folder under a write bind is bound over itself, before the files.
    #[test]
    fn a_denied_file_is_mounted_read_only_only_when_it_exists_under_a_write_bind() {
        let project = Scratch::new("ro-project");
        let other = Scratch::new("ro-other");
        let spare = Scratch::new("ro-spare");
        let (root, elsewhere) = (project.0.display(), other.0.display());
        std::fs::create_dir_all(project.0.join(".nika")).unwrap();
        std::fs::write(project.0.join("nika.yaml"), "nika: p\n").unwrap();
        std::fs::write(project.0.join(".nika/mcp_servers.json"), "{}\n").unwrap();
        std::fs::write(other.0.join("nika.yaml"), "nika: q\n").unwrap();
        let mut spec = SandboxSpec::new();
        spec.fs_read = vec![format!("{elsewhere}/**")];
        spec.fs_write = vec![format!("{root}/**"), format!("{}/**", spare.0.display())];
        spec.fs_write_denied = vec![
            format!("{root}/nika.yaml"),
            format!("{root}/.nika"),
            format!("{root}/.nika/mcp_servers.json"),
            format!("{root}/.nika/mcp_pins.json"),
            format!("{root}/out/nika.yaml"),
            format!("{elsewhere}/nika.yaml"),
            format!("{root}/nika.yaml"),
        ];
        let args = build_jail_args(&spec).unwrap();
        let held: Vec<String> = args
            .windows(3)
            .filter(|w| denied_mount(w))
            .map(|w| {
                assert_eq!(w[1], w[2], "mounted over itself: {args:?}");
                w[1].clone()
            })
            .collect();
        assert_eq!(
            held,
            vec![
                format!("{root}/nika.yaml"),
                format!("{root}/.nika/mcp_servers.json"),
            ],
            "{args:?}"
        );
        assert_eq!(
            binds(&args),
            vec![
                root.to_string(),
                spare.0.display().to_string(),
                format!("{root}/.nika"),
            ],
            "{args:?}"
        );
        let last_bind = args.windows(3).rposition(|w| w[0] == "--bind");
        let first = args.windows(3).position(denied_mount);
        assert!(
            matches!((last_bind, first), (Some(bind), Some(first)) if bind < first),
            "the read-only mounts follow every bind: {args:?}"
        );
    }

    /// Each denied folder at or under a write bind is bound over itself after every write bind,
    /// shallowest first, whatever the order of the list, a write bind included; a missing
    /// folder and a link to a folder are not bound.
    #[cfg(unix)]
    #[test]
    fn denied_folders_are_bound_over_themselves_shallowest_first() {
        let outer = Scratch::new("ro-above");
        std::fs::create_dir_all(outer.0.join("proj/.nika")).unwrap();
        std::os::unix::fs::symlink(outer.0.join("proj"), outer.0.join("link")).unwrap();
        let top = outer.0.display();
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![format!("{top}/**")];
        spec.fs_write_denied = vec![
            format!("{top}/proj/.nika"),
            format!("{top}/proj"),
            format!("{top}/gone"),
            format!("{top}/link"),
            top.to_string(),
        ];
        let args = build_jail_args(&spec).unwrap();
        assert_eq!(
            binds(&args),
            vec![
                top.to_string(),
                top.to_string(),
                format!("{top}/proj"),
                format!("{top}/proj/.nika"),
            ],
            "{args:?}"
        );
    }

    /// A held folder that is a write bind itself is bound again after every write bind, so a
    /// write bind over a folder above it, listed later, never covers it.
    #[test]
    fn a_held_write_bind_is_bound_again_after_a_wider_write_bind() {
        let nested = Scratch::new("ro-nested");
        std::fs::create_dir_all(nested.0.join("a/b")).unwrap();
        let top = nested.0.display();
        for (writes, held, expected) in [
            (
                vec![format!("{top}/a/**"), format!("{top}/**")],
                vec![format!("{top}/a")],
                vec![format!("{top}/a"), top.to_string(), format!("{top}/a")],
            ),
            (
                vec![format!("{top}/a/b/**"), format!("{top}/**")],
                vec![format!("{top}/a/b"), format!("{top}/a")],
                vec![
                    format!("{top}/a/b"),
                    top.to_string(),
                    format!("{top}/a"),
                    format!("{top}/a/b"),
                ],
            ),
        ] {
            let mut spec = SandboxSpec::new();
            spec.fs_write = writes;
            spec.fs_write_denied = held;
            let args = build_jail_args(&spec).unwrap();
            assert_eq!(binds(&args), expected, "{args:?}");
        }
    }

    /// The source of each read-write bind, in order, each bound over itself.
    fn binds(args: &[String]) -> Vec<String> {
        args.windows(3)
            .filter(|w| w[0] == "--bind")
            .map(|w| {
                assert_eq!(w[1], w[2], "bound over itself: {args:?}");
                w[1].clone()
            })
            .collect()
    }

    /// A denied link to a file under a write bind is mounted where it points, spelled under
    /// that bind, over itself; a denied link to a file under no write bind is never mounted
    /// into the jail.
    #[cfg(unix)]
    #[test]
    fn a_denied_link_is_mounted_read_only_where_it_points() {
        use std::os::unix::fs::symlink;

        let project = Scratch::new("ro-link");
        let other = Scratch::new("ro-link-other");
        std::fs::create_dir_all(project.0.join(".nika")).unwrap();
        std::fs::write(project.0.join("real.yaml"), "nika: p\n").unwrap();
        std::fs::write(other.0.join("kept.json"), "{}\n").unwrap();
        symlink(project.0.join("real.yaml"), project.0.join("nika.yaml")).unwrap();
        symlink(
            other.0.join("kept.json"),
            project.0.join(".nika/mcp_servers.json"),
        )
        .unwrap();
        let root = project.0.display();
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![format!("{root}/**")];
        spec.fs_write_denied = vec![
            format!("{root}/nika.yaml"),
            format!("{root}/.nika/mcp_servers.json"),
        ];
        let args = build_jail_args(&spec).unwrap();
        let held: Vec<Vec<String>> = args
            .windows(3)
            .filter(|w| denied_mount(w))
            .map(<[String]>::to_vec)
            .collect();
        let target = format!("{root}/real.yaml");
        assert_eq!(
            held,
            vec![vec!["--ro-bind".to_owned(), target.clone(), target]],
            "{args:?}"
        );
    }

    /// Whether the argument triple `w` mounts a path read-only that is no system tree.
    fn denied_mount(w: &[String]) -> bool {
        w[0] == "--ro-bind" && !SYSTEM_RO_BINDS.contains(&w[1].as_str())
    }

    /// The wrap transform: argv form runs the program directly under bwrap.
    #[test]
    fn wrap_argv_runs_program_under_launcher() {
        let mut cmd = ShellCommand::new("/bin/echo");
        cmd.args = vec!["hi".to_owned()];
        let jail = build_jail_args(&SandboxSpec::new()).unwrap();
        let w = wrap(cmd, jail);
        assert_eq!(w.program, LAUNCHER);
        assert!(w.pre_validated, "the launcher argv must not be re-scanned");
        assert!(w.sandbox.is_none(), "already confined");
        // the inner program appears after the `--` separator
        let sep = w
            .args
            .iter()
            .position(|a| a == "--")
            .expect("a -- separator");
        assert_eq!(w.args[sep + 1], "/bin/echo");
        assert_eq!(w.args[sep + 2], "hi");
    }

    /// The shell form becomes `/bin/sh -c <line>` under the jail.
    #[test]
    fn wrap_shell_form_becomes_sh_c() {
        let mut cmd = ShellCommand::new("echo hi > f");
        cmd.shell = true;
        let w = wrap(cmd, build_jail_args(&SandboxSpec::new()).unwrap());
        let sep = w.args.iter().position(|a| a == "--").unwrap();
        assert_eq!(w.args[sep + 1], "/bin/sh");
        assert_eq!(w.args[sep + 2], "-c");
        assert_eq!(w.args[sep + 3], "echo hi > f");
    }

    #[test]
    fn backend_name_is_stable() {
        assert_eq!(LandlockSandbox::new().backend(), "landlock");
    }

    /// A path with an unescapable NUL is refused (the injection boundary).
    #[test]
    fn nul_in_path_is_refused() {
        assert!(grant_subpath("/data/\0evil").is_err());
    }
}
