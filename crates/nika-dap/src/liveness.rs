// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The writer's liveness — a lease beside the journal (ADR-129 · #1442).
//!
//! A journal with no terminal frame is either a run in flight or the
//! remains of a writer that died. The two used to read the same
//! (`running`, forever): the store folded frames, and a dead process
//! writes no frame. The run that writes a journal now holds
//! `<trace>.lock` — owner-only, carrying `{"pid","host"}` and, where the
//! platform proves one, the running kernel's `"boot"` identity — under an
//! exclusive advisory lock for its lifetime; the kernel releases the lock
//! when the process ends, however it ends. A reader never guesses: it
//! asks the lock. Held → alive. Free → dead. No lease, or a lease from
//! another host → unknown, said as such.
//!
//! A lease is this machine's when it names this host's name or, on macOS,
//! this kernel's boot. The name alone is not enough there: macOS renames a
//! host that has no fixed name when it changes networks, and every lease
//! written before the rename would read `unknown` (#2061). Linux keeps the
//! name alone for this lease: containers on one kernel share its boot id
//! but can reach one project through separate mounts, whose locks never
//! meet, and a lock that cannot meet its holder would read `dead` (the
//! cost journal's lease, whose verdict harms nothing, takes the boot on
//! Linux too).
//!
//! Run state ≠ evidence state: a dead writer proves the EVIDENCE is
//! incomplete, never that the run failed (the run's own settlement is the
//! terminal frame, and there is none).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// What the lease says about the journal's writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Liveness {
    /// The writer holds the lease: a run in flight.
    Alive {
        /// The writer's process id, as it recorded it.
        pid: u32,
    },
    /// The lease is this machine's and nobody holds it: the writer died
    /// (killed · crashed · the machine went down).
    Dead {
        /// The process id the writer recorded before it died.
        pid: u32,
    },
    /// No lease (an older engine's journal · a disabled lease) or a lease
    /// this machine cannot judge: this reader cannot say.
    Unknown,
}

impl Liveness {
    /// The word (`alive` · `dead` · `unknown`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alive { .. } => "alive",
            Self::Dead { .. } => "dead",
            Self::Unknown => "unknown",
        }
    }

    /// The recorded pid, when the lease named one.
    #[must_use]
    pub const fn pid(self) -> Option<u32> {
        match self {
            Self::Alive { pid } | Self::Dead { pid } => Some(pid),
            Self::Unknown => None,
        }
    }
}

/// The lease a writer holds for its journal's lifetime — dropping it
/// releases the lock (the file stays as the record of who wrote).
#[derive(Debug)]
pub struct Lease {
    #[cfg(unix)]
    _lock: nix::fcntl::Flock<std::fs::File>,
    #[cfg(not(unix))]
    _lock: (),
}

/// `<trace>.lock` — the lease's path beside its journal.
#[must_use]
pub fn lease_path(trace: &Path) -> PathBuf {
    let mut name = trace.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

/// This host's name, as the lease records it (a lease is judged on the
/// host that holds it — a copied journal reads `unknown`).
#[must_use]
pub fn host_name() -> String {
    #[cfg(unix)]
    {
        nix::unistd::gethostname()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
    #[cfg(not(unix))]
    {
        String::new()
    }
}

/// Where Linux names its running kernel's boot. Every container on one
/// kernel reads the same value, whatever its hostname.
#[cfg(target_os = "linux")]
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

/// This kernel's boot identity, when the platform proves one; `None`
/// otherwise, and `None` never matches anything. Linux reads its boot id
/// file (`boot_id_from`); macOS reads `kern.bootsessionuuid`, which it
/// draws anew at every boot and keeps whatever the network does to the
/// host's name. Other platforms prove none. Read once per process: a boot
/// identity cannot change under a running process.
pub(crate) fn boot_id() -> Option<String> {
    static BOOT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    BOOT.get_or_init(read_boot_id).clone()
}

fn read_boot_id() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        boot_id_from(Path::new(BOOT_ID))
    }
    #[cfg(target_os = "macos")]
    {
        use sysctl::Sysctl as _;
        let value = sysctl::Ctl::new("kern.bootsessionuuid")
            .and_then(|ctl| ctl.value_string())
            .ok()?;
        // The kernel spells it in uppercase; the lease keeps one spelling.
        boot_id_text(&value.to_ascii_lowercase())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// Read a boot identity: a bounded read of exactly one lowercase UUID
/// (`8-4-4-4-12` hex digits), optionally followed by one newline. A missing,
/// unreadable, empty or malformed value is `None`, never a guess.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn boot_id_from(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path) // seam-bypass-ok: the kernel's own identity file, read once per lease record; no project path
        .ok()?
        .take(64)
        .read_to_end(&mut bytes)
        .ok()?;
    boot_id_text(std::str::from_utf8(&bytes).ok()?)
}

/// Exactly one lowercase UUID, optionally followed by one newline; anything
/// else is `None`.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn boot_id_text(text: &str) -> Option<String> {
    let id = text.strip_suffix('\n').unwrap_or(text);
    let exact = id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
        });
    exact.then(|| id.to_owned())
}

/// Take the lease for `trace`: create `<trace>.lock` (owner-only) with
/// this process's pid, its host's name and, where the platform proves
/// one, its kernel's boot identity, and hold it exclusively. Fails when the
/// lease cannot be created or is already held (two writers on one journal
/// — never legitimate).
///
/// # Errors
/// The fs error, or `WouldBlock` when another process holds the lease.
pub fn hold(trace: &Path) -> std::io::Result<Lease> {
    let path = lease_path(trace);
    // Open WITHOUT truncating: a second writer that cannot take the lease
    // must never wipe the holder's record (the lock is taken first, the
    // record written after).
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(&path)?;
    #[cfg(unix)]
    {
        use nix::fcntl::{Flock, FlockArg};
        use std::io::Write as _;
        let lock = match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
            Ok(lock) => lock,
            Err((_, errno)) => return Err(std::io::Error::from_raw_os_error(errno as i32)),
        };
        let mut record = format!(
            "{{\"pid\":{},\"host\":{}",
            std::process::id(),
            json_string(&host_name())
        );
        if let Some(boot) = boot_id() {
            let _ = write!(record, ",\"boot\":{}", json_string(&boot));
        }
        record.push_str("}\n");
        // The record rides the locked file: a reader that can open it sees
        // the pid; only the kernel's lock says whether the pid is alive.
        lock.set_len(0)?;
        let mut writer = &*lock;
        writer.write_all(record.as_bytes())?;
        writer.flush()?;
        Ok(Lease { _lock: lock })
    }
    #[cfg(not(unix))]
    {
        use std::io::Write as _;
        let mut file = file;
        file.set_len(0)?;
        let record = format!("{{\"pid\":{},\"host\":\"\"}}\n", std::process::id());
        file.write_all(record.as_bytes())?;
        Ok(Lease { _lock: () })
    }
}

/// A lease record's byte cap (a pid, a host name and a boot identity; more
/// reads `unknown`).
pub(crate) const LEASE_CAP: u64 = 4096;

/// Ask the lease: is the writer of `trace` alive on this machine? One
/// descriptor (no symlink, nothing created) gives the record and the lock;
/// a lease this machine cannot judge (`is_local`), and anything else,
/// reads `unknown`, never `dead`.
#[must_use]
pub fn probe(trace: &Path) -> Liveness {
    let path = lease_path(trace);
    let Ok(Some(mut file)) = crate::anchor::open_owned(&path) else {
        return Liveness::Unknown;
    };
    let capped = nika_fs::read_capped(&mut file, LEASE_CAP)
        .ok()
        .filter(|c| !c.over);
    let Some(text) = capped.and_then(|c| String::from_utf8(c.bytes.to_vec()).ok()) else {
        return Liveness::Unknown;
    };
    let record = parse_record(&text);
    let Some(pid) = record.pid else {
        return Liveness::Unknown;
    };
    // The boot judges a trace lease on macOS only (see the module head):
    // on Linux a lock that two mounts keep apart would read `dead`.
    let boot = if cfg!(target_os = "macos") {
        boot_id()
    } else {
        None
    };
    if !is_local(&record, &host_name(), boot.as_deref()) {
        return Liveness::Unknown;
    }
    #[cfg(unix)]
    {
        use nix::fcntl::{Flock, FlockArg};
        match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
            // Nobody holds it: the kernel released the writer's lock when
            // the writer died. Our probe lock drops here.
            Ok(_held) => Liveness::Dead { pid },
            // EWOULDBLOCK (EAGAIN on every platform this crate builds for):
            // the writer holds it.
            Err((_, nix::errno::Errno::EWOULDBLOCK)) => Liveness::Alive { pid },
            Err(_) => Liveness::Unknown,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, file);
        Liveness::Unknown
    }
}

/// Remove the lease beside a journal that is being removed (best effort:
/// a missing lease is not an error).
pub fn remove_lease(trace: &Path) {
    let _ = std::fs::remove_file(lease_path(trace));
}

/// What a lease record names.
#[derive(Debug, PartialEq, Eq)]
struct Record {
    pid: Option<u32>,
    host: Option<String>,
    boot: Option<String>,
}

/// Whether this machine can judge a lease: it names this host's nonempty
/// name (the historical rule, kept for every lease written before boot
/// identities) or the boot this reader judges by. Its lock then lives in
/// this kernel's table. An empty name or an absent boot identity, on
/// either side, never matches.
fn is_local(record: &Record, host: &str, boot: Option<&str>) -> bool {
    let same_host = !host.is_empty() && record.host.as_deref() == Some(host);
    let same_boot = boot.is_some_and(|boot| record.boot.as_deref() == Some(boot));
    same_host || same_boot
}

/// The lease record's fields, read without a JSON dependency (the record is
/// this module's own: one number and two strings).
fn parse_record(text: &str) -> Record {
    let pid = text
        .split("\"pid\":")
        .nth(1)
        .and_then(|rest| rest.split([',', '}']).next())
        .and_then(|s| s.trim().parse::<u32>().ok());
    Record {
        pid,
        host: string_field(text, "host"),
        boot: string_field(text, "boot"),
    }
}

/// The string scalar `"<key>":"…"` of a record this module wrote.
fn string_field(text: &str, key: &str) -> Option<String> {
    text.split(&format!("\"{key}\":\"")).nth(1).map(|rest| {
        // The scalar ends at the first unescaped quote; `\\"` and `\\\\`
        // are the two escapes the writer emits.
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                '"' => break,
                c => out.push(c),
            }
        }
        out
    })
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nika-liveness-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("run.ndjson")
    }

    /// A held lease reads alive; a dropped lease reads dead; no lease
    /// reads unknown; a lease from another host reads unknown.
    #[cfg(unix)]
    #[test]
    fn the_lease_tells_alive_from_dead_and_never_guesses() {
        let trace = scratch("ladder");
        assert_eq!(probe(&trace), Liveness::Unknown, "no lease → unknown");
        let lease = hold(&trace).expect("the lease is taken");
        assert_eq!(
            probe(&trace),
            Liveness::Alive {
                pid: std::process::id()
            }
        );
        assert!(
            hold(&trace).is_err(),
            "a second writer never takes a held lease"
        );
        drop(lease);
        assert_eq!(
            probe(&trace),
            Liveness::Dead {
                pid: std::process::id()
            },
            "released → the writer is gone"
        );
        std::fs::write(
            lease_path(&trace),
            "{\"pid\":7,\"host\":\"another-host\"}\n",
        )
        .expect("a foreign lease");
        assert_eq!(probe(&trace), Liveness::Unknown, "another host → unknown");
        remove_lease(&trace);
        assert_eq!(probe(&trace), Liveness::Unknown);
    }

    /// C3 · N2 · a boot identity is exactly one lowercase UUID, bounded; any
    /// other content (empty, uppercase, short, trailing text, oversized,
    /// missing) is no identity at all.
    #[test]
    fn a_boot_identity_is_one_exact_uuid_or_none() {
        let path = scratch("boot").with_file_name("boot_id");
        let id = "6f1d2c1e-8a47-4f0e-9b1a-2e5b7c9d0a13";
        for (content, expected) in [
            (format!("{id}\n"), Some(id)),
            (id.to_owned(), Some(id)),
            (String::new(), None),
            (format!("{}\n", id.to_uppercase()), None),
            (format!("{}\n", &id[..35]), None),
            (format!("{id}\nextra\n"), None),
            (format!("{id} \n"), None),
            (format!("{id}{}", "0".repeat(64)), None),
        ] {
            std::fs::write(&path, &content).unwrap();
            assert_eq!(boot_id_from(&path).as_deref(), expected, "{content:?}");
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(boot_id_from(&path), None, "missing");
    }

    /// Linux and macOS: the running kernel names its boot, in one spelling.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_kernel_names_its_boot() {
        let boot = boot_id().expect("a boot identity");
        assert_eq!(boot_id_text(&boot).as_deref(), Some(boot.as_str()));
        assert_eq!(read_boot_id(), Some(boot), "the same for the whole boot");
    }

    /// The lease record is one JSON object naming the pid, the host and,
    /// where the platform proves one, the boot.
    #[cfg(unix)]
    #[test]
    fn the_lease_records_its_pid_host_and_boot() {
        let trace = scratch("record");
        let _lease = hold(&trace).expect("the lease is taken");
        let written = std::fs::read_to_string(lease_path(&trace)).expect("the record");
        let mut want = serde_json::json!({"pid": std::process::id(), "host": host_name()});
        if let Some(boot) = boot_id() {
            want["boot"] = serde_json::Value::String(boot);
        }
        let read: serde_json::Value = serde_json::from_str(&written).expect("one JSON object");
        assert_eq!(read, want);
        assert!(written.ends_with("}\n"), "{written:?}");
    }

    /// #2061 · the host is renamed while its writer runs (macOS does it when
    /// the network changes): the lease still names this kernel's boot, so a
    /// live writer still reads alive and a dead one dead. A lease naming
    /// neither this host nor this boot still reads unknown.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_renamed_host_still_judges_the_leases_of_its_own_boot() {
        let boot = boot_id().expect("a boot identity");
        let trace = scratch("renamed");
        let lease = hold(&trace).expect("the lease is taken");
        let before = format!(
            "{{\"pid\":7,\"host\":\"the-name-before\",\"boot\":{}}}\n",
            json_string(&boot)
        );
        std::fs::write(lease_path(&trace), &before).expect("the record before the rename");
        assert_eq!(probe(&trace), Liveness::Alive { pid: 7 }, "held → alive");
        drop(lease);
        assert_eq!(probe(&trace), Liveness::Dead { pid: 7 }, "released → dead");
        let elsewhere = "{\"pid\":7,\"host\":\"the-name-before\",\
                         \"boot\":\"00000000-0000-4000-8000-000000000000\"}\n";
        std::fs::write(lease_path(&trace), elsewhere).expect("another machine's record");
        assert_eq!(probe(&trace), Liveness::Unknown, "another boot and host");
        remove_lease(&trace);
    }

    /// Linux judges a trace lease by its host alone: a lease from another
    /// host on this kernel (another container) reads unknown, even held.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_never_judges_a_trace_lease_by_its_boot_alone() {
        let boot = boot_id().expect("a boot identity");
        let trace = scratch("container");
        let lease = hold(&trace).expect("the lease is taken");
        let sibling = format!(
            "{{\"pid\":7,\"host\":\"a-sibling-container\",\"boot\":{}}}\n",
            json_string(&boot)
        );
        std::fs::write(lease_path(&trace), &sibling).expect("a sibling's record");
        assert_eq!(probe(&trace), Liveness::Unknown, "held, another host");
        drop(lease);
        assert_eq!(probe(&trace), Liveness::Unknown, "free, another host");
        remove_lease(&trace);
    }

    /// A lease is local by its host or its boot; a missing boot on either
    /// side never matches.
    #[test]
    fn a_lease_is_local_by_its_host_or_its_boot() {
        let record = |host: &str, boot: Option<&str>| Record {
            pid: Some(1),
            host: Some(host.to_owned()),
            boot: boot.map(str::to_owned),
        };
        let boot = "6f1d2c1e-8a47-4f0e-9b1a-2e5b7c9d0a13";
        let other = "00000000-0000-4000-8000-000000000000";
        assert!(is_local(&record("here", None), "here", None));
        assert!(is_local(&record("here", Some(other)), "here", Some(boot)));
        assert!(is_local(&record("before", Some(boot)), "here", Some(boot)));
        assert!(!is_local(
            &record("before", Some(other)),
            "here",
            Some(boot)
        ));
        assert!(!is_local(&record("before", None), "here", Some(boot)));
        assert!(!is_local(&record("before", Some(boot)), "here", None));
        assert!(!is_local(&record("", None), "", None), "an empty name");
    }

    #[test]
    fn the_record_roundtrips_its_scalars() {
        let text = format!("{{\"pid\":42,\"host\":{}}}\n", json_string("a\"b"));
        let read = parse_record(&text);
        assert_eq!(
            (read.pid, read.host.as_deref(), read.boot),
            (Some(42), Some("a\"b"), None)
        );
        let boot = "6f1d2c1e-8a47-4f0e-9b1a-2e5b7c9d0a13";
        let text = format!(
            "{{\"pid\":42,\"host\":{},\"boot\":{}}}\n",
            json_string("a \"boot\":\"x"),
            json_string(boot)
        );
        let read = parse_record(&text);
        assert_eq!(read.host.as_deref(), Some("a \"boot\":\"x"));
        assert_eq!(
            read.boot.as_deref(),
            Some(boot),
            "a host never spells a boot"
        );
        assert_eq!(
            parse_record("garbage"),
            Record {
                pid: None,
                host: None,
                boot: None
            }
        );
        assert_eq!(Liveness::Dead { pid: 1 }.pid(), Some(1));
        assert_eq!(Liveness::Unknown.as_str(), "unknown");
    }
}
