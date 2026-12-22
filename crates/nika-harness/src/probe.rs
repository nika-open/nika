// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The adapter IDENTITY probe (spec §4 · the promise B3.2 owed) — the
//! binary's version and any registry-declared command shape are judged
//! BEFORE a session, never discovered mid-run.
//!
//! Why before: an adapter outside its pin range speaks a dialect this
//! client did not read. Learning that at `initialize` wastes a spawn
//! and reports a protocol confusion where the truth is a VERSION
//! mismatch. The probe runs `<command> --version`, parses the first
//! semver-ish token out of whatever the CLI prints, and judges it
//! against the adapter's declared range. A row whose binary name can
//! collide then proves its exact subcommand through a bounded public
//! help surface; version equality alone cannot admit it.
//!
//! What the probe is NOT: a credential read, a network call, or a
//! session. It spawns the same confined child shape the session does
//! (composed env · no shell · bounded output). Auth-store probes read
//! path metadata plus a zero-read readability handle, never credential contents.

use nika_kernel::ai::harness::HarnessError;

use crate::hosts::Hosts;
use crate::registry::{AdapterRow, AuthProbe, DirectoryAuthProbe};
use crate::spawn::{SpawnedHarness, compose_env};

/// One adapter's probe row (P3 B6 · the doctor surface's facts) —
/// presence and exit codes only, never a credential read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdapterProbeRow {
    /// The adapter id (registry row).
    pub id: String,
    /// The version the probe read, inside the pin (None = binary
    /// absent or outside the pin — `note` names which).
    pub version: Option<(u32, u32)>,
    /// Whether an `infer:` over ACP is admitted on the exact release that answered
    /// ([`AdapterProbeRow::way_out`]).
    pub(crate) infer_over_acp: bool,
    /// The auth surface's verdict: `Some(true)` a configured auth witness
    /// exists, `Some(false)` the surface says none, `None` the surface itself
    /// is unreadable here. Token validity is judged by the harness session.
    pub authenticated: Option<bool>,
    /// The install pointer (the registry row's package line).
    pub package: String,
    /// What the probe saw when detection failed (the adapter's own
    /// words) — empty on a clean detection.
    pub note: String,
    /// Whether the product CLI (`claude` · `codex` · `gemini`) is on PATH.
    /// Distinct from [`Self::version`]: Claude Code can be installed
    /// while the ACP speaker `claude-agent-acp` is not.
    pub product_present: bool,
    /// What the seat's own login command answered, for a command-auth row: a
    /// check that did not answer in time is unknown, never signed out
    /// ([`LoginCheck`]). `None` for a home-file row.
    pub login: Option<LoginCheck>,
    /// The host switch was off ([`crate::HOSTS_ENV`]): the adapter was not looked for, so an
    /// absent version or product says nothing about this machine.
    pub hosts_off: bool,
}

/// How long a seat's own login command may take before its answer is unknown.
/// Valid checks were measured at 12 s and 25.8 s, beyond the former 10 s, which
/// read a signed-in seat as signed out.
const LOGIN_CHECK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// The probe deadline when [`DEADLINE_ENV`] does not set one.
pub(crate) const DEFAULT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// The machine's own probe deadline, in whole seconds from 1 to [`MAX_DEADLINE_SECS`]. A
/// deadline is a fact of the machine (its load), not of a project or a workflow: it changes
/// no check verdict and no workflow's meaning, and every entry (a run, a session, the
/// language server) reads it without a flag to thread. A value outside the range is ignored.
pub(crate) const DEADLINE_ENV: &str = "NIKA_HARNESS_PROBE_SECS";

/// The longest probe deadline [`DEADLINE_ENV`] may set: ten minutes.
const MAX_DEADLINE_SECS: u64 = 600;

/// How long an identity or profile probe of a seat may take before its answer is unknown: a
/// `--version`, a command-shape help page, the Codex profile listings, a direct one-shot's
/// attestation and the `initialize` handshake share it. On a loaded machine (load 27 to 41 on
/// 12 cores) the Codex listing answered in 1.4 to 3.8 s and sometimes past the former 10 s.
/// A probe that misses it is unanswered, never absent: [`HarnessError::Session`], the
/// transient class the idle deadline already speaks, so a task's plain `retry:` replays it; a
/// binary that cannot start stays [`HarnessError::Unavailable`]. [`DEFAULT_DEADLINE`] unless
/// [`DEADLINE_ENV`] sets it; read once per process.
pub(crate) fn deadline() -> std::time::Duration {
    static DEADLINE: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *DEADLINE.get_or_init(|| {
        #[allow(clippy::disallowed_methods)] // the deadline's own boundary, as the host switch's
        let set = std::env::var(DEADLINE_ENV).ok();
        deadline_from(set.as_deref())
    })
}

/// The deadline [`DEADLINE_ENV`]'s value sets: whole seconds from 1 to [`MAX_DEADLINE_SECS`],
/// or [`DEFAULT_DEADLINE`] for an unset, malformed or out-of-range value.
pub(crate) fn deadline_from(set: Option<&str>) -> std::time::Duration {
    set.and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|secs| (1..=MAX_DEADLINE_SECS).contains(secs))
        .map_or(DEFAULT_DEADLINE, std::time::Duration::from_secs)
}

/// What a failure that names the probe deadline says after it: the variable that sets this
/// wait, the one remedy of a machine that is only slow (#2507). A test holds it to
/// [`DEADLINE_ENV`] and [`MAX_DEADLINE_SECS`].
pub(crate) const DEADLINE_REMEDY: &str =
    "`NIKA_HARNESS_PROBE_SECS` sets this wait, up to 600 seconds";

/// The failure a probe that did not answer inside [`deadline`] leaves (`what` names the probe
/// and the adapter): unknown and transient, never « not installed ».
pub(crate) fn unanswered(what: &str) -> HarnessError {
    HarnessError::Session {
        reason: format!(
            "{what} did not answer in {}s; {DEADLINE_REMEDY}",
            deadline().as_secs()
        ),
    }
}

/// What a seat's own login command answered, read from its exit code alone
/// (never a credential read). Only an answer is a verdict: a check that did
/// not answer in time, or could not run here, leaves the sign-in unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoginCheck {
    /// It exited 0: signed in.
    SignedIn,
    /// It exited with another code: signed out.
    SignedOut,
    /// It did not answer within `within`: unknown, never signed out.
    Unanswered {
        /// The deadline it was given.
        within: std::time::Duration,
    },
    /// It could not run here (an absent binary, a refused spawn): unknown.
    Unreadable,
    /// It exited with another code from an environment that names no account (`USER` and
    /// `LOGNAME` unset or empty, and none the system gives for this process): a seat that files
    /// its sign-in under the account name could not look it up, so the code says nothing.
    Unnamed,
}

impl LoginCheck {
    /// The verdict: `Some(true)` signed in, `Some(false)` signed out, `None`
    /// unknown.
    #[must_use]
    pub const fn signed_in(self) -> Option<bool> {
        match self {
            Self::SignedIn => Some(true),
            Self::SignedOut => Some(false),
            Self::Unanswered { .. } | Self::Unreadable | Self::Unnamed => None,
        }
    }

    /// Nika's words for an unknown sign-in (`the login check did not answer
    /// within 30 s`); `None` for an answer.
    #[must_use]
    pub fn unknown_words(self) -> Option<String> {
        match self {
            Self::Unanswered { within } => Some(format!(
                "the login check did not answer within {} s",
                within.as_secs()
            )),
            Self::Unreadable => Some("the login check could not run here".to_owned()),
            Self::Unnamed => {
                Some("USER is not set and the system names no account for this process".to_owned())
            }
            Self::SignedIn | Self::SignedOut => None,
        }
    }
}

impl AdapterProbeRow {
    /// Whether the adapter can serve a session NOW (detected AND inside
    /// the pin, with its command-shape proof satisfied when declared).
    /// Auth stays a separate column — a harness without auth is
    /// detected-but-refusing, a truth the row keeps distinct.
    #[must_use]
    pub fn usable(&self) -> bool {
        self.version.is_some()
    }

    /// Whether the adapter is installed and answered, but with a release outside its pin: it
    /// is there, only not measured by this nika. Both version paths (`--version` and the
    /// handshake) word that case the same way in [`Self::note`], so this reads it there; an
    /// adapter that is absent or printed no version is not outside the pin.
    #[must_use]
    pub fn outside_pin(&self) -> bool {
        self.version.is_none() && self.note.contains("is outside the pin")
    }
}

/// Probe every registry row (B6) — version BEFORE dialect (spec §4),
/// then the auth surface. Rows the kill-switch removed never probe.
/// Each probe is deadlined (a hung wrapper is a `None`, never a hang);
/// the rows probe CONCURRENTLY (cold npx resolves must not add).
pub async fn probe_adapters(rows: Vec<AdapterRow>) -> Vec<AdapterProbeRow> {
    let mut set = tokio::task::JoinSet::new();
    for (idx, row) in rows.into_iter().enumerate() {
        set.spawn(async move { (idx, probe_one(row).await) });
    }
    let mut out = Vec::new();
    while let Some(done) = set.join_next().await {
        if let Ok(done) = done {
            out.push(done);
        }
    }
    // The join order is scheduling — the report's order is the
    // REGISTRY's (G-3), so two runs never disagree.
    out.sort_by_key(|(idx, _)| *idx);
    out.into_iter().map(|(_, row)| row).collect()
}

/// Admission facts for `--access` (PATH + the auth surface). Never
/// handshake-spawns — compose and `nika check` must not start five ACP
/// speakers. Doctor still uses [`probe_adapters_sync`] for versions.
/// A Command-auth row (codex · claude-code) is `configured` only when
/// the seat's OWN login/identity command answered 0 at admission —
/// « installed » was the old witness, and a merely installed seat was
/// ranked above a ready key (measured on 0.118.7); the command runs
/// only when the product binary is present, bounded like every probe,
/// its exit code is the whole verdict (never a credential read).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PresenceFact {
    /// Product token (`claude-code`).
    pub id: String,
    /// Provider ids this row serves.
    pub serves: Vec<String>,
    /// Product CLI on PATH (`claude`).
    pub product_present: bool,
    /// ACP speaker on PATH (`claude-agent-acp`).
    pub acp_present: bool,
    /// [`AuthProbe::HomeFile`] witness, or the login command's exit
    /// code for Command auth — SIGNED IN, never merely installed. A row the host switch
    /// hides is `false` without its home being read: it was not looked for. A
    /// [`AuthProbe::NoAccount`] row needs no sign-in: it is `true` once its product is present.
    pub configured: bool,
    /// What the login command answered, when one ran (a Command-auth row whose
    /// product is present): `configured` is true only for
    /// [`LoginCheck::SignedIn`], and an unanswered check stays unknown here,
    /// never signed out.
    pub login: Option<LoginCheck>,
}

/// Presence + sign-in probe for every registry row (sync by design —
/// the census, `check`, the run gate and the serve worker all call
/// it). The login command of a present product runs through the SAME
/// `probe_auth` the doctor uses — one probe, two callers, so doctor
/// and admission can never disagree on « signed in ».
#[must_use]
pub fn presence_facts(rows: Vec<AdapterRow>) -> Vec<PresenceFact> {
    presence_facts_within(rows, LOGIN_CHECK_DEADLINE)
}

/// [`presence_facts`] for a caller that cannot wait: every login command is asked at once and
/// stopped after `within`. One that did not answer leaves [`LoginCheck::Unanswered`], which the
/// caller states as not checked, never as signed out.
#[must_use]
pub fn presence_facts_within(
    rows: Vec<AdapterRow>,
    within: std::time::Duration,
) -> Vec<PresenceFact> {
    presence_facts_with(rows, &|surface, passthrough| {
        login_check_sync(surface, passthrough, within)
    })
}

/// [`presence_facts`] over an INJECTED login probe — the pure half
/// tests drive. `probe` is consulted for a Command-auth row ONLY when
/// its product binary is present; a home-file row never spawns.
pub(crate) fn presence_facts_with(
    rows: Vec<AdapterRow>,
    probe: &(dyn Fn(&AuthProbe, &[String]) -> LoginCheck + Sync),
) -> Vec<PresenceFact> {
    #[allow(clippy::disallowed_methods)] // PATH walk · presence only
    let path = std::env::var_os("PATH");
    presence_facts_under(rows, probe, Hosts::from_env(), path.as_deref(), &|row| {
        probe_auth_home_sync(&row.auth, row.directory_auth)
    })
}

/// [`presence_facts_with`] with the host switch, the `PATH` and the home-file reader injected.
/// A row whose product the switch keeps absent ([`crate::hosts`]) is not looked for at all: its
/// home file is not read either, so a sign-in file in a person's home never turns an absent
/// host into a detected seat, and no test reports the seats its developer's home is signed in
/// to.
fn presence_facts_under(
    rows: Vec<AdapterRow>,
    probe: &(dyn Fn(&AuthProbe, &[String]) -> LoginCheck + Sync),
    hosts: Hosts,
    path: Option<&std::ffi::OsStr>,
    home_file: &dyn Fn(&AdapterRow) -> Option<bool>,
) -> Vec<PresenceFact> {
    let presence: Vec<(bool, bool)> = rows
        .iter()
        .map(|row| {
            let (detect, acp) = host_bins(row);
            (binary_in(path, detect, hosts), binary_in(path, acp, hosts))
        })
        .collect();
    // The login commands of the present products answer CONCURRENTLY
    // (each is bounded; two seats must not cost two waits).
    let logins: Vec<Option<LoginCheck>> = std::thread::scope(|scope| {
        let handles: Vec<_> = rows
            .iter()
            .zip(&presence)
            .map(|(row, &(product_present, _))| {
                scope.spawn(move || match row.auth {
                    AuthProbe::Command { .. } if product_present => {
                        Some(probe(&row.auth, &row.adapter.passthrough_env))
                    }
                    AuthProbe::Command { .. } | AuthProbe::HomeFile(_) | AuthProbe::NoAccount => {
                        None
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or(Some(LoginCheck::Unreadable)))
            .collect()
    });
    rows.into_iter()
        .zip(presence)
        .zip(logins)
        .map(|((row, (product_present, acp_present)), login)| {
            let configured = match row.auth {
                AuthProbe::HomeFile(_) => {
                    !product_hidden(&row, hosts) && home_file(&row).unwrap_or(false)
                }
                // An unknown sign-in (no answer in time · the command itself
                // failed to run) does not admit the seat: fail closed, while
                // `login` keeps it unknown, never signed out.
                AuthProbe::Command { .. } => login == Some(LoginCheck::SignedIn),
                // Nothing to sign in to: the installed product is the readiness (the host
                // switch already keeps a hidden product absent).
                AuthProbe::NoAccount => product_present,
            };
            PresenceFact {
                id: row.adapter.id.clone(),
                serves: row.serves.iter().map(|s| (*s).to_owned()).collect(),
                product_present,
                acp_present,
                configured,
                login,
            }
        })
        .collect()
}

/// The product and ACP program names of a row: the shipped runtime's, else the adapter's own.
fn host_bins(row: &AdapterRow) -> (&str, &str) {
    let rt = nika_types::access::HarnessRuntime::lookup(&row.adapter.id);
    let own = row.adapter.command.as_str();
    (
        rt.map_or(own, |r| r.detect_bin),
        rt.map_or(own, |r| r.acp_bin),
    )
}

/// Whether the host switch keeps this row's product absent ([`crate::hosts`]). The switch knows
/// a host by its program name, so a row that names none (a test's own stub) is never hidden.
fn product_hidden(row: &AdapterRow, hosts: Hosts) -> bool {
    hosts.admit(std::path::Path::new(host_bins(row).0)).is_err()
}

/// The login/identity probe for a sync caller — [`login_check`] on a
/// one-shot current-thread runtime hosted by a scoped thread, so the
/// census can run inside an async context (the serve worker) without
/// a runtime-in-runtime panic. A home-file surface runs no command.
fn login_check_sync(
    surface: &AuthProbe,
    passthrough: &[String],
    within: std::time::Duration,
) -> LoginCheck {
    let AuthProbe::Command { command, args } = surface else {
        return LoginCheck::Unreadable;
    };
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let Ok(rt) = rt else {
                    return LoginCheck::Unreadable;
                };
                rt.block_on(login_of(command, args, passthrough, within))
            })
            .join()
            .unwrap_or(LoginCheck::Unreadable)
    })
}

fn probe_auth_home_sync(
    surface: &AuthProbe,
    directory_auth: Option<DirectoryAuthProbe>,
) -> Option<bool> {
    #[allow(clippy::disallowed_methods)] // sanctioned env boundary ($HOME presence)
    let home = std::env::var_os("HOME");
    #[allow(clippy::disallowed_methods)] // sanctioned adapter-home boundary
    let override_home = directory_auth.and_then(|probe| std::env::var_os(probe.override_env));
    match surface {
        AuthProbe::Command { .. } | AuthProbe::NoAccount => None,
        AuthProbe::HomeFile(rel) => {
            if let Some(probe) = directory_auth {
                let path = match override_home.as_deref() {
                    Some(root) => std::path::Path::new(root).join(probe.override_relative),
                    None => match home.as_deref() {
                        Some(root) => std::path::Path::new(root).join(rel),
                        None => return Some(false),
                    },
                };
                return Some(provider_credential_directory_ready(
                    &path,
                    probe.credential_files,
                ));
            }
            Some(std::path::Path::new(home.as_deref()?).join(rel).exists())
        }
    }
}

/// The sync façade (the doctor surface is sync by design) — the
/// probes' async lives inside nika-harness, behind a one-shot runtime.
#[must_use]
pub fn probe_adapters_sync(rows: Vec<AdapterRow>) -> Vec<AdapterProbeRow> {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return rows
            .into_iter()
            .map(|row| AdapterProbeRow {
                id: row.adapter.id.clone(),
                version: None,
                infer_over_acp: false,
                authenticated: None,
                package: row.package.to_owned(),
                note: "could not start the probe runtime".to_owned(),
                product_present: false,
                login: None,
                hosts_off: crate::hosts_switched_off(),
            })
            .collect();
    };
    rt.block_on(probe_adapters(rows))
}

async fn probe_one(row: AdapterRow) -> AdapterProbeRow {
    let harness = SpawnedHarness::new(row.adapter.clone());
    let ((version, infer_over_acp), note) = match harness.probe_seen().await {
        Ok(seen) => (seen, String::new()),
        Err(e) => ((None, false), e.to_string()),
    };
    let passthrough = &row.adapter.passthrough_env;
    let login = match row.auth {
        AuthProbe::Command { command, args } => {
            Some(login_of(command, args, passthrough, LOGIN_CHECK_DEADLINE).await)
        }
        AuthProbe::HomeFile(_) | AuthProbe::NoAccount => None,
    };
    let authenticated = match login {
        Some(login) => login.signed_in(),
        // A row the switch hides is not looked for: its home file is not read either, and
        // its sign-in stays unknown, never signed out.
        None if product_hidden(&row, Hosts::from_env()) => None,
        None => probe_auth(&row.auth, row.directory_auth, passthrough).await,
    };
    let detect = host_bins(&row).0;
    AdapterProbeRow {
        id: row.adapter.id.clone(),
        version,
        infer_over_acp,
        authenticated,
        package: row.package.to_owned(),
        note,
        product_present: binary_on_path(detect),
        login,
        hosts_off: crate::hosts_switched_off(),
    }
}

pub(crate) fn binary_on_path(name: &str) -> bool {
    #[allow(clippy::disallowed_methods)] // PATH walk · presence only
    let path = std::env::var_os("PATH");
    binary_in(path.as_deref(), name, Hosts::from_env())
}

/// Whether `name` is a file in a directory of `path`. A host program is never found while the
/// host switch is off ([`crate::hosts`]); the row says so ([`AdapterProbeRow::hosts_off`]).
fn binary_in(path: Option<&std::ffi::OsStr>, name: &str, hosts: Hosts) -> bool {
    hosts.admit(std::path::Path::new(name)).is_ok()
        && path.is_some_and(|path| std::env::split_paths(path).any(|dir| dir.join(name).is_file()))
}

/// The auth surface probe — an exit code or a presence bit, bounded
/// like every spawn (a hung status command is `None`, not a hang).
async fn probe_auth(
    surface: &AuthProbe,
    directory_auth: Option<DirectoryAuthProbe>,
    passthrough: &[String],
) -> Option<bool> {
    #[allow(clippy::disallowed_methods)] // the sanctioned env boundary ($HOME presence)
    let home = std::env::var_os("HOME");
    #[allow(clippy::disallowed_methods)] // sanctioned adapter-home boundary
    let override_home = directory_auth.and_then(|probe| std::env::var_os(probe.override_env));
    probe_auth_with(
        home.as_deref(),
        override_home.as_deref(),
        surface,
        directory_auth,
        passthrough,
    )
    .await
}

/// [`probe_auth`] with the home dir injected — the pure half tests
/// drive (writing `$HOME` would need `unsafe` under Rust 2024).
async fn probe_auth_with(
    home: Option<&std::ffi::OsStr>,
    override_home: Option<&std::ffi::OsStr>,
    surface: &AuthProbe,
    directory_auth: Option<DirectoryAuthProbe>,
    passthrough: &[String],
) -> Option<bool> {
    match surface {
        AuthProbe::HomeFile(rel) => {
            if let Some(probe) = directory_auth {
                let path = match override_home {
                    Some(root) => std::path::Path::new(root).join(probe.override_relative),
                    None => match home {
                        Some(root) => std::path::Path::new(root).join(rel),
                        None => return Some(false),
                    },
                };
                return Some(provider_credential_directory_ready(
                    &path,
                    probe.credential_files,
                ));
            }
            Some(std::path::Path::new(home?).join(rel).exists())
        }
        AuthProbe::Command { command, args } => {
            login_of(command, args, passthrough, LOGIN_CHECK_DEADLINE)
                .await
                .signed_in()
        }
        // No account is needed, so none is missing.
        AuthProbe::NoAccount => Some(true),
    }
}

/// The login command's answer under this process's environment, composed as the ACP spawn's.
async fn login_of(
    command: &str,
    args: &[&str],
    passthrough: &[String],
    within: std::time::Duration,
) -> LoginCheck {
    let parent = crate::spawn::process_parent();
    let hosts = Hosts::from_env();
    login_check(command, args, &parent, passthrough, within, hosts).await
}

/// One login command run within `deadline`, its exit code the whole verdict: a check that
/// does not answer in time is killed and stays unknown, never signed out. The command uses the
/// same declared account roots and credential filter as the ACP spawn; the injected parent keeps
/// process tests isolated. A host's login command does not start while the host switch is off
/// ([`crate::hosts`]): it reads as a command that could not run, never as signed out. A failing
/// code from an environment that names no account is unknown too ([`LoginCheck::Unnamed`]):
/// a zero still reads signed in.
async fn login_check(
    command: &str,
    args: &[&str],
    parent: &std::collections::BTreeMap<String, String>,
    passthrough: &[String],
    deadline: std::time::Duration,
    hosts: Hosts,
) -> LoginCheck {
    if hosts.admit(std::path::Path::new(command)).is_err() {
        return LoginCheck::Unreadable;
    }
    let env = compose_env(parent, passthrough);
    let named = ["USER", "LOGNAME"]
        .iter()
        .any(|key| env.get(*key).is_some_and(|value| !value.is_empty()));
    let child = tokio::process::Command::new(command)
        .args(args)
        .env_clear()
        .envs(&env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    match tokio::time::timeout(deadline, child).await {
        Err(_) => LoginCheck::Unanswered { within: deadline },
        Ok(Err(_)) => LoginCheck::Unreadable,
        Ok(Ok(status)) if status.success() => LoginCheck::SignedIn,
        Ok(Ok(_)) if !named => LoginCheck::Unnamed,
        Ok(Ok(_)) => LoginCheck::SignedOut,
    }
}

/// Metadata-only proof that a provider credential is present. Kimi Code stores
/// provider seats as top-level `credentials/<name>.json`; the `mcp/` subtree is
/// a distinct authority and must not make the model seat look authenticated.
/// Every ambiguity fails closed without reading a credential byte.
fn provider_credential_directory_ready(path: &std::path::Path, credential_files: &[&str]) -> bool {
    provider_credential_directory_ready_with(path, credential_files, |_| {})
}

fn provider_credential_directory_ready_with(
    path: &std::path::Path,
    credential_files: &[&str],
    mut after_open: impl FnMut(&std::path::Path),
) -> bool {
    let Some(path_witnesses) = path_component_witnesses(path) else {
        return false;
    };
    for file_name in credential_files {
        let entry_path = path.join(file_name);
        let metadata = match std::fs::symlink_metadata(&entry_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return false,
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() == 0 {
            continue;
        }
        let Some(opened) = open_witnessed_file(&entry_path, &metadata) else {
            continue;
        };
        if !pathname_names_open_file(&entry_path, &opened) {
            continue;
        }
        after_open(&entry_path);
        if !path_witnesses_unchanged(&path_witnesses)
            || !pathname_names_open_file(&entry_path, &opened)
        {
            continue;
        }
        return true;
    }
    false
}

fn path_component_witnesses(
    path: &std::path::Path,
) -> Option<Vec<(std::path::PathBuf, std::fs::Metadata)>> {
    if !path.is_absolute() {
        return None;
    }
    let mut cursor = std::path::PathBuf::new();
    let mut witnesses = Vec::new();
    for component in path.components() {
        if matches!(
            component,
            std::path::Component::CurDir | std::path::Component::ParentDir
        ) {
            return None;
        }
        cursor.push(component.as_os_str());
        let Ok(metadata) = std::fs::symlink_metadata(&cursor) else {
            return None;
        };
        if metadata.file_type().is_symlink() {
            return None;
        }
        witnesses.push((cursor.clone(), metadata));
    }
    Some(witnesses)
}

fn path_witnesses_unchanged(witnesses: &[(std::path::PathBuf, std::fs::Metadata)]) -> bool {
    witnesses.iter().all(|(path, witnessed)| {
        let Ok(current) = std::fs::symlink_metadata(path) else {
            return false;
        };
        !current.file_type().is_symlink() && same_file_identity(witnessed, &current)
    })
}

/// Open only to let the OS apply UID/ACL readability, then retain the handle
/// through every pathname witness. No credential byte is ever read.
fn open_witnessed_file(
    path: &std::path::Path,
    witnessed: &std::fs::Metadata,
) -> Option<std::fs::File> {
    let Ok(file) = std::fs::File::open(path) else {
        return None;
    };
    let Ok(opened) = file.metadata() else {
        return None;
    };
    (opened.is_file() && opened.len() > 0 && same_file_identity(witnessed, &opened)).then_some(file)
}

/// Re-lstat the live pathname and prove that it still names the held handle.
/// This runs once immediately after open and again after directory witnesses,
/// closing the entry-swap seam without reading credential contents.
fn pathname_names_open_file(path: &std::path::Path, opened: &std::fs::File) -> bool {
    let Ok(handle_metadata) = opened.metadata() else {
        return false;
    };
    let Ok(current) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !current.file_type().is_symlink()
        && current.is_file()
        && current.len() > 0
        && same_file_identity(&handle_metadata, &current)
}

#[cfg(unix)]
fn same_file_identity(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(windows)]
fn same_file_identity(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    match (
        left.volume_serial_number(),
        left.file_index(),
        right.volume_serial_number(),
        right.file_index(),
    ) {
        (Some(left_volume), Some(left_index), Some(right_volume), Some(right_index)) => {
            left_volume == right_volume && left_index == right_index
        }
        _ => false,
    }
}

#[cfg(not(any(unix, windows)))]
fn same_file_identity(_left: &std::fs::Metadata, _right: &std::fs::Metadata) -> bool {
    false
}

/// The inclusive version range an adapter is pinned to — the
/// schema-diff gate's binary-side twin (spec §2).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct VersionPin {
    /// Lowest accepted `(major, minor)`.
    pub min: (u32, u32),
    /// Highest accepted MAJOR — a new major means a new dialect until
    /// this client is taught otherwise.
    pub max_major: u32,
}

impl VersionPin {
    /// Construct (INV-019).
    #[must_use]
    pub const fn new(min: (u32, u32), max_major: u32) -> Self {
        Self { min, max_major }
    }

    /// Whether `(major, minor)` sits inside the pin.
    #[must_use]
    pub const fn accepts(&self, major: u32, minor: u32) -> bool {
        if major > self.max_major {
            return false;
        }
        if major < self.min.0 {
            return false;
        }
        !(major == self.min.0 && minor < self.min.1)
    }
}

/// Parse the first `MAJOR.MINOR[.PATCH]` token out of a `--version`
/// line. Harness CLIs print prose around it (`codex-acp 1.4.0
/// (build …)` · `gemini-cli version 0.9.1`), so the parse is
/// scan-for-the-first-triple, never a whole-line format assumption.
#[must_use]
pub fn parse_version(line: &str) -> Option<(u32, u32)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // A digit run must not begin mid-token (`v1.2` is fine, `x1.2`
        // is a name, `1.2` after a dot is a continuation).
        if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'v') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let major: u32 = line.get(start..i)?.parse().ok()?;
        if bytes.get(i) != Some(&b'.') {
            continue;
        }
        i += 1;
        let mstart = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == mstart {
            continue;
        }
        let minor: u32 = line.get(mstart..i)?.parse().ok()?;
        return Some((major, minor));
    }
    None
}

/// Judge a probe's raw output against a pin — the pure half (the
/// spawn half lives in [`crate::spawn`], so THIS is what tests drive).
///
/// # Errors
///
/// [`HarnessError::Unavailable`] when nothing parses (the binary is
/// not the adapter we think) or when the version sits outside the pin.
pub fn judge_version(
    adapter_id: &str,
    output: &str,
    pin: &VersionPin,
) -> Result<(u32, u32), HarnessError> {
    let Some((major, minor)) = output.lines().find_map(parse_version) else {
        return Err(HarnessError::Unavailable {
            reason: format!(
                "adapter `{adapter_id}`: `--version` printed no version \
                 ({:?}) — this binary is not the adapter it claims to be",
                crate::quote::quoted_first_line(output)
            ),
        });
    };
    if pin.accepts(major, minor) {
        return Ok((major, minor));
    }
    Err(HarnessError::Unavailable {
        reason: format!(
            "adapter `{adapter_id}`: version {major}.{minor} is outside the \
             pin (>= {}.{} · major <= {}) — a version this client has not \
             read speaks a dialect it cannot judge",
            pin.min.0, pin.min.1, pin.max_major
        ),
    })
}

/// What an ACP adapter whose `initialize` reports a release outside its pin is told beyond the
/// pin itself: on the seat `adapter_id` with a measured boundary, the adapter release that
/// boundary was measured on, to install; nothing on another seat. Only the handshake judgment
/// says it: a `--version` probe may read a native program, not the adapter the row measured.
pub(crate) fn outside_the_pin(adapter_id: &str) -> String {
    nika_types::access::HarnessBoundary::for_seat(adapter_id).map_or_else(String::new, |row| {
        format!(
            "; install the release its boundary was measured on, {}",
            to_install(&row)
        )
    })
}

/// What the advice outside the pin names for `row`: its one scoped package name (the maintained
/// package, as its `agentInfo.name` reports it) at the newest release the row was measured on,
/// such as `@agentclientprotocol/codex-acp 1.13.1`. A row with no scoped name, or more than one,
/// or no release, is named by its `measured_on` text: the choice never rests on an order.
fn to_install(row: &nika_types::access::HarnessBoundary) -> String {
    let mut scoped = row.agents.iter().filter(|name| name.starts_with('@'));
    let package = match (scoped.next(), scoped.next()) {
        (Some(package), None) => Some(package),
        _ => None,
    };
    match (package, row.releases.iter().max()) {
        (Some(package), Some(release)) => format!("{package} {release}"),
        _ => row.measured_on.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NIK-385 · one probe deadline for every probe: 30 s unless the machine sets whole
    /// seconds from 1 to 600 in `NIKA_HARNESS_PROBE_SECS`; any other value keeps the default.
    #[test]
    fn the_probe_deadline_is_thirty_seconds_unless_the_machine_sets_it() {
        let secs = |set: Option<&str>| deadline_from(set).as_secs();
        assert_eq!(DEADLINE_ENV, "NIKA_HARNESS_PROBE_SECS");
        assert_eq!(secs(None), 30);
        assert_eq!(secs(Some("90")), 90);
        assert_eq!(secs(Some(" 45 ")), 45);
        assert_eq!((secs(Some("1")), secs(Some("600"))), (1, 600));
        for ignored in ["0", "601", "-5", "1.5", "30s", ""] {
            assert_eq!(secs(Some(ignored)), 30, "{ignored:?}");
        }
    }

    /// #2507 · an unanswered probe names its remedy, in the words of the variable and of the
    /// longest wait it may set, and stays the transient class a task's `retry:` replays.
    #[test]
    fn an_unanswered_probe_names_the_variable_that_sets_its_wait() {
        assert_eq!(
            DEADLINE_REMEDY,
            format!("`{DEADLINE_ENV}` sets this wait, up to {MAX_DEADLINE_SECS} seconds")
        );
        let HarnessError::Session { reason } = unanswered("adapter `codex`: codex mcp list") else {
            panic!("an unanswered probe is a transient session failure")
        };
        assert_eq!(
            reason,
            format!(
                "adapter `codex`: codex mcp list did not answer in {}s; {DEADLINE_REMEDY}",
                deadline().as_secs()
            )
        );
    }

    /// A Command-auth row is configured ONLY by its login command's
    /// answer (the S18 shape of 0.118.7: an installed codex was a
    /// « ready » seat and outranked a ready key): the probe is consulted
    /// exactly once per PRESENT product, never for an absent one, and an
    /// unanswered surface does not admit the seat while its login stays
    /// unknown. Revert `login == Some(LoginCheck::SignedIn)` to
    /// `product_present` and the second row flips.
    #[test]
    fn a_command_auth_row_is_configured_only_by_its_login_answer() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let row = |id: &str, bin: &'static str| crate::registry::AdapterRow {
            adapter: crate::HarnessAdapter::new(id, bin).expect("fine"),
            serves: &["mock"],
            auth: crate::registry::AuthProbe::Command {
                command: bin,
                args: &[],
            },
            directory_auth: None,
            package: "test-only",
        };
        let asked = AtomicUsize::new(0);
        let asked_ref = &asked;
        let says = |verdict: LoginCheck| {
            move |_: &AuthProbe, _: &[String]| {
                asked_ref.fetch_add(1, Ordering::SeqCst);
                verdict
            }
        };
        // `true` is on PATH: the product is present, the probe decides.
        let yes = presence_facts_with(vec![row("seat-yes", "true")], &says(LoginCheck::SignedIn));
        assert!(yes[0].product_present && yes[0].configured, "{yes:?}");
        let no = presence_facts_with(vec![row("seat-no", "true")], &says(LoginCheck::SignedOut));
        assert!(no[0].product_present && !no[0].configured, "{no:?}");
        let unanswered = LoginCheck::Unanswered {
            within: LOGIN_CHECK_DEADLINE,
        };
        let mute = presence_facts_with(vec![row("seat-mute", "true")], &says(unanswered));
        assert!(!mute[0].configured, "no answer does not admit: {mute:?}");
        assert_eq!(mute[0].login, Some(unanswered), "it stays unknown");
        assert_eq!(
            asked.load(Ordering::SeqCst),
            3,
            "one probe per present product"
        );
        // An absent product never spawns its login command.
        let absent = presence_facts_with(
            vec![row("seat-absent", "nika-no-such-binary-anywhere")],
            &says(LoginCheck::SignedIn),
        );
        assert!(
            !absent[0].product_present && !absent[0].configured,
            "{absent:?}"
        );
        assert_eq!(
            asked.load(Ordering::SeqCst),
            3,
            "an absent product is never asked"
        );
    }

    #[tokio::test]
    async fn selected_account_roots_reach_auth_commands_without_credentials() {
        use std::collections::BTreeMap;
        let parent = BTreeMap::from([
            ("CODEX_HOME".to_owned(), "/fixture/codex-account".to_owned()),
            (
                "CLAUDE_CONFIG_DIR".to_owned(),
                "/fixture/claude-account".to_owned(),
            ),
            ("OPENAI_API_KEY".to_owned(), "fixture-not-a-key".to_owned()),
            (
                "CLAUDE_CODE_OAUTH_TOKEN".to_owned(),
                "fixture-not-a-token".to_owned(),
            ),
        ]);
        for (id, script) in [
            (
                "codex",
                "test \"$CODEX_HOME\" = /fixture/codex-account && test -z \"${CLAUDE_CONFIG_DIR+x}\" && test -z \"${OPENAI_API_KEY+x}\" && test -z \"${CLAUDE_CODE_OAUTH_TOKEN+x}\"",
            ),
            (
                "claude-code",
                "test \"$CLAUDE_CONFIG_DIR\" = /fixture/claude-account && test -z \"${CODEX_HOME+x}\" && test -z \"${OPENAI_API_KEY+x}\" && test -z \"${CLAUDE_CODE_OAUTH_TOKEN+x}\"",
            ),
        ] {
            let row = crate::registry_with(&|_| None)
                .expect("registry")
                .into_iter()
                .find(|row| row.adapter.id == id)
                .expect("seat");
            let passthrough = &row.adapter.passthrough_env;
            let args = ["-c", script];
            assert_eq!(
                login_check(
                    "/bin/sh",
                    &args,
                    &parent,
                    passthrough,
                    LOGIN_CHECK_DEADLINE,
                    Hosts::Off
                )
                .await,
                LoginCheck::SignedIn,
                "{id} must select its own account, without keys or the other seat root"
            );
        }
    }

    /// #2139 · a login command run from a parent with no account variable finds the account
    /// the process runs as under both names. #2224 · from a parent that names no account, a
    /// failing code is unknown in Nika's words while a zero still reads signed in; a parent that
    /// names one keeps a failing code signed out.
    #[tokio::test]
    async fn a_login_check_from_a_parent_with_no_account_variable_sees_the_account() {
        use std::collections::BTreeMap;
        let minimal = BTreeMap::from([
            ("HOME".to_owned(), "/fixture/home".to_owned()),
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ]);
        let check = |parent: BTreeMap<String, String>, script: &'static str| async move {
            login_check(
                "/bin/sh",
                &["-c", script],
                &parent,
                &[],
                LOGIN_CHECK_DEADLINE,
                Hosts::Off,
            )
            .await
        };
        let wants_ada = "test \"$USER\" = ada && test \"$LOGNAME\" = ada";
        let filled = crate::spawn::with_account(minimal.clone(), || Some("ada".to_owned()));
        assert_eq!(check(filled.clone(), wants_ada).await, LoginCheck::SignedIn);
        assert_eq!(check(filled, "exit 1").await, LoginCheck::SignedOut);
        let bare = check(minimal.clone(), wants_ada).await;
        assert_eq!(bare, LoginCheck::Unnamed);
        assert_eq!(bare.signed_in(), None, "unknown, never signed out");
        assert_eq!(
            bare.unknown_words().as_deref(),
            Some("USER is not set and the system names no account for this process")
        );
        let mut blank = minimal.clone();
        blank.insert("USER".to_owned(), String::new());
        assert_eq!(check(blank, "exit 1").await, LoginCheck::Unnamed);
        assert_eq!(check(minimal, "exit 0").await, LoginCheck::SignedIn);
    }

    /// The real sync probe reads the exit code like the async one —
    /// `true` is signed in, `false` is not, an absent binary is mute.
    #[test]
    fn the_sync_login_probe_reads_the_exit_code() {
        let yes = AuthProbe::Command {
            command: "true",
            args: &[],
        };
        let no = AuthProbe::Command {
            command: "false",
            args: &[],
        };
        let absent = AuthProbe::Command {
            command: "nika-no-such-binary-anywhere",
            args: &[],
        };
        assert_eq!(
            login_check_sync(&yes, &[], LOGIN_CHECK_DEADLINE),
            LoginCheck::SignedIn
        );
        assert_eq!(
            login_check_sync(&no, &[], LOGIN_CHECK_DEADLINE),
            LoginCheck::SignedOut
        );
        assert_eq!(
            login_check_sync(&absent, &[], LOGIN_CHECK_DEADLINE),
            LoginCheck::Unreadable
        );
    }

    /// A caller that cannot wait gives its own bound: a command that has not answered by then is
    /// stopped and unknown, never signed out.
    #[test]
    fn a_login_command_is_stopped_at_the_bound_its_caller_gives() {
        let mute = AuthProbe::Command {
            command: "sleep",
            args: &["30"],
        };
        let within = std::time::Duration::from_millis(100);
        let started = std::time::Instant::now();
        let said = login_check_sync(&mute, &[], within);
        assert_eq!(said, LoginCheck::Unanswered { within });
        assert_eq!(said.signed_in(), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    /// A login command's exit code is its whole verdict inside its deadline, at real time on
    /// scaled deadlines: a slow 0 is signed in, a failing code signed out, an absent binary
    /// unreadable, and a command that does not answer in time is killed and stays unknown, never
    /// signed out, in Nika's words. The deadline is 30 s: valid checks were measured at 12 s and
    /// 25.8 s, beyond the former 10 s.
    #[tokio::test]
    async fn a_login_check_that_does_not_answer_in_time_is_unknown_never_signed_out() {
        let parent = std::collections::BTreeMap::from([("USER".to_owned(), "ada".to_owned())]);
        let check = |script: &'static str, deadline: std::time::Duration| {
            let parent = &parent;
            async move {
                login_check(
                    "/bin/sh",
                    &["-c", script],
                    parent,
                    &[],
                    deadline,
                    Hosts::Off,
                )
                .await
            }
        };
        let second = std::time::Duration::from_secs(5);
        let slow = check("sleep 0.3; exit 0", second).await;
        assert_eq!(
            slow,
            LoginCheck::SignedIn,
            "a slow answer inside the deadline"
        );
        let failed = check("exit 1", second).await;
        assert_eq!(failed, LoginCheck::SignedOut);
        let started = std::time::Instant::now();
        let within = std::time::Duration::from_millis(200);
        let hung = check("exec sleep 5", within).await;
        assert_eq!(hung, LoginCheck::Unanswered { within });
        assert!(
            started.elapsed() < second,
            "cut at its deadline, not awaited"
        );
        assert_eq!(hung.signed_in(), None, "unknown, never signed out");
        let absent = login_check(
            "/nonexistent/nika-login",
            &[],
            &parent,
            &[],
            second,
            Hosts::Off,
        )
        .await;
        assert_eq!(absent, LoginCheck::Unreadable);
        assert_eq!(LOGIN_CHECK_DEADLINE, std::time::Duration::from_secs(30));
        let production = LoginCheck::Unanswered {
            within: LOGIN_CHECK_DEADLINE,
        };
        let words = production.unknown_words();
        assert_eq!(
            words.as_deref(),
            Some("the login check did not answer within 30 s")
        );
        assert_eq!(LoginCheck::SignedOut.unknown_words(), None);
    }

    /// A fake `codex` on a temporary PATH, which writes a marker when it runs: with hosts off,
    /// presence does not find it and its login check reads as a command that could not run,
    /// never as signed out, and the marker is never written. With hosts started, the same PATH
    /// finds it and the same check runs it: the witness that it would have started.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_fake_codex_on_the_path_never_starts_while_hosts_are_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let codex = dir.path().join("codex");
        crate::fake_program::executable(&codex, "#!/bin/sh\n: > \"$0.started\"\nexit 0\n");
        let marker = codex.with_extension("started");
        let path = dir.path().as_os_str();
        let parent = std::collections::BTreeMap::from([(
            "PATH".to_owned(),
            dir.path().to_string_lossy().into_owned(),
        )]);
        let deadline = std::time::Duration::from_secs(5);
        let args = ["login", "status"];
        assert!(!binary_in(Some(path), "codex", Hosts::Off), "absent");
        let off = login_check("codex", &args, &parent, &[], deadline, Hosts::Off).await;
        assert_eq!(off, LoginCheck::Unreadable);
        assert_eq!(off.signed_in(), None, "unknown, never signed out");
        assert!(!marker.exists(), "no host started under the switch");
        assert!(binary_in(Some(path), "codex", Hosts::Start), "found");
        let on = login_check("codex", &args, &parent, &[], deadline, Hosts::Start).await;
        assert_eq!(on, LoginCheck::SignedIn);
        assert!(marker.exists(), "the same fake runs when hosts start");
    }

    #[test]
    fn the_parse_finds_the_triple_inside_real_cli_prose() {
        assert_eq!(
            parse_version("codex-acp 1.4.0 (build 2026-07)"),
            Some((1, 4))
        );
        assert_eq!(parse_version("gemini-cli version 0.9.1"), Some((0, 9)));
        assert_eq!(parse_version("v2.11.3"), Some((2, 11)));
        assert_eq!(parse_version("qwen-code 12.0"), Some((12, 0)));
        // Measured 2026-08-22: `kimi --version` / `kimi -V` print a
        // bare triple, no prose.
        assert_eq!(parse_version("0.37.2"), Some((0, 37)));
        // Prose without a version parses to nothing — never a guess.
        assert_eq!(parse_version("no version here"), None);
        assert_eq!(parse_version(""), None);
        // A bare integer is not a version (no minor).
        assert_eq!(parse_version("build 12345"), None);
    }

    #[test]
    fn the_parse_never_starts_a_run_mid_token() {
        // The scan's boundary law (mutation-killers for the guard +
        // increments): a digit run glued to a LETTER is a name and is
        // skipped — but a DOT is a clean separator, so the run right
        // after it is a fair candidate.
        assert_eq!(parse_version("x1.2"), None, "mid-token, no continuation");
        assert_eq!(
            parse_version("abc9.9.9"),
            Some((9, 9)),
            "the first run is glued (skipped) · the tail after the dot parses"
        );
        assert_eq!(
            parse_version("v1.2"),
            Some((1, 2)),
            "the v prefix is conventional"
        );
        // The FIRST parseable triple wins, later ones never consulted.
        assert_eq!(parse_version("junk 1.2 then 9.9"), Some((1, 2)));
        // A dot with no minor digits is not a version — scan continues.
        assert_eq!(parse_version("v1. then 2.3"), Some((2, 3)));
        // A triple glued to prose after the minor still parses at its start.
        assert_eq!(parse_version("tool 3.7-beta"), Some((3, 7)));
    }

    #[test]
    fn the_probe_row_usable_flag_reads_the_version() {
        let row = |version: Option<(u32, u32)>| AdapterProbeRow {
            id: "x".to_owned(),
            version,
            infer_over_acp: false,
            authenticated: None,
            package: "p".to_owned(),
            note: String::new(),
            product_present: false,
            login: None,
            hosts_off: false,
        };
        assert!(row(Some((1, 0))).usable());
        assert!(
            !row(None).usable(),
            "no version = not usable (never an assumption)"
        );
    }

    /// Both version paths word a release outside the pin so that the row tells it apart from
    /// an absent adapter or one that printed no version.
    #[test]
    fn a_release_outside_the_pin_is_told_apart_from_an_absent_adapter() {
        let reason = |error: HarnessError| match error {
            HarnessError::Unavailable { reason } => reason,
            other => panic!("an unavailable adapter, got {other:?}"),
        };
        let pin = VersionPin::new((1, 18), 2);
        let by_flag = reason(judge_version("opencode", "opencode 3.0.0", &pin).expect_err("3.0"));
        let unparsed = reason(judge_version("opencode", "no number", &pin).expect_err("none"));
        let registry = crate::registry::registry_with(&|_| None).expect("the static table");
        let codex = registry.iter().find(|row| row.adapter.id == "codex");
        let init = serde_json::json!({"protocolVersion": 1,
            "agentInfo": {"name": "@agentclientprotocol/codex-acp", "version": "9.0.0"}});
        let by_handshake =
            reason((codex.expect("codex ships").adapter.judge_handshake(&init)).expect_err("9.0"));
        let row = |version: Option<(u32, u32)>, note: &str| AdapterProbeRow {
            id: "x".to_owned(),
            version,
            infer_over_acp: false,
            authenticated: None,
            package: "p".to_owned(),
            note: note.to_owned(),
            product_present: true,
            login: None,
            hosts_off: false,
        };
        assert!(row(None, &by_flag).outside_pin(), "{by_flag}");
        assert!(row(None, &by_handshake).outside_pin(), "{by_handshake}");
        assert!(!row(None, &unparsed).outside_pin(), "{unparsed}");
        assert!(!row(None, "").outside_pin(), "an absent adapter");
        assert!(
            !row(Some((1, 18)), &by_flag).outside_pin(),
            "a version read is inside"
        );
    }

    #[test]
    fn the_env_registry_wrapper_delegates_and_reads_the_switch() {
        // NIKA_HARNESS_DISABLE is unset in this process → the full table.
        let rows = crate::registry().expect("the live env loads");
        assert_eq!(rows.len(), 9, "registry() reads the real env boundary");
    }

    /// The sync façade is FOR sync callers (doctor) — so the test is
    /// sync too (a `block_on` inside a tokio test's runtime is the
    /// "runtime within a runtime" panic by design).
    #[test]
    fn the_sync_facade_probes_for_real() {
        let mk = |id: &str| crate::registry::AdapterRow {
            adapter: crate::HarnessAdapter::new(id, "false")
                .expect("fine")
                .with_version_pin(VersionPin::new((1, 0), 1)),
            serves: &["mock"],
            auth: crate::registry::AuthProbe::HomeFile(".definitely-absent-nika-test"),
            directory_auth: None,
            package: "test-only",
        };
        let out = probe_adapters_sync(vec![mk("sync-a"), mk("sync-b")]);
        assert_eq!(out.len(), 2, "the façade probes, never an empty vec");
        assert!(out.iter().all(|r| r.version.is_none()));
    }

    #[test]
    fn presence_facts_emit_every_shipped_row_without_a_runtime() {
        let rows = crate::registry_with(&|_| None).expect("static table");
        let facts = presence_facts(rows);
        let ids: Vec<&str> = facts.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "gemini-cli",
                "qwen-code",
                "kimi-code",
                "opencode",
                "codex",
                "copilot",
                "grok-build",
                "claude-code",
                "antigravity"
            ]
        );
        for fact in &facts {
            assert!(
                nika_types::access::HarnessRuntime::lookup(&fact.id).is_some(),
                "{}",
                fact.id
            );
        }
    }

    #[test]
    fn the_pin_is_inclusive_at_the_floor_and_caps_the_major() {
        let pin = VersionPin::new((1, 2), 2);
        assert!(pin.accepts(1, 2), "the floor itself is accepted");
        assert!(pin.accepts(1, 9));
        assert!(pin.accepts(2, 0), "a same-major-cap version rides");
        assert!(!pin.accepts(1, 1), "below the floor minor");
        assert!(!pin.accepts(0, 9), "below the floor major");
        assert!(!pin.accepts(3, 0), "past the major cap — a new dialect");
    }

    #[test]
    fn an_unparseable_probe_names_the_adapter_and_what_it_saw() {
        let err = judge_version(
            "codex-acp",
            "bash: codex-acp: not found\n",
            &VersionPin::new((1, 0), 1),
        )
        .expect_err("no version parses");
        let msg = err.to_string();
        assert!(msg.contains("codex-acp"), "{msg}");
        assert!(msg.contains("not the adapter it claims"), "{msg}");
    }

    #[test]
    fn an_out_of_pin_version_refuses_with_both_sides_named() {
        let err = judge_version("codex-acp", "codex-acp 3.0.0", &VersionPin::new((1, 0), 2))
            .expect_err("major past the cap");
        let msg = err.to_string();
        assert!(msg.contains("3.0"), "{msg}");
        assert!(msg.contains("major <= 2"), "{msg}");
    }

    /// The advice names a row's one scoped package (the maintained one) and its newest measured
    /// release; a row that names no scoped package, or more than one, is named by its
    /// `measured_on` text. Every row names at most one, so the choice never rests on an order.
    #[test]
    fn the_advice_names_the_maintained_package_of_each_row() {
        use nika_types::access::HarnessBoundary;
        for row in HarnessBoundary::MEASURED {
            let scoped = row
                .agents
                .iter()
                .filter(|name| name.starts_with('@'))
                .count();
            assert!(scoped <= 1, "{}: {scoped} scoped names", row.seat);
        }
        let names: Vec<(&str, String)> = HarnessBoundary::MEASURED
            .into_iter()
            .map(|row| (row.seat, to_install(&row)))
            .collect();
        assert_eq!(
            names,
            [
                ("gemini-cli", "gemini-cli 0.62.0".to_owned()),
                ("codex", "@agentclientprotocol/codex-acp 2.16.1".to_owned()),
                ("codex", "@agentclientprotocol/codex-acp 1.13.1".to_owned()),
                (
                    "claude-code",
                    "@agentclientprotocol/claude-agent-acp 0.118.1".to_owned()
                ),
                (
                    "claude-code",
                    "@agentclientprotocol/claude-agent-acp 0.119.0".to_owned()
                ),
                (
                    "claude-code",
                    "@agentclientprotocol/claude-agent-acp 0.81.1".to_owned()
                ),
            ]
        );
    }

    /// An adapter release outside its pin is refused at the handshake with the range once and,
    /// on a seat with a measured boundary, the maintained package and the release to install;
    /// a seat without one keeps the refusal it had. A release inside the pin that its row was
    /// not measured on is admitted (it is carried, not refused).
    #[test]
    fn a_handshake_outside_the_pin_names_the_range_and_the_measured_release() {
        let registry = crate::registry::registry_with(&|_| None).expect("the static table");
        let row = |id: &str| {
            let found = registry.iter().find(|row| row.adapter.id == id);
            found.expect("a shipped row").adapter.clone()
        };
        let answer = |name: &str, version: &str| {
            serde_json::json!({"protocolVersion": 1,
                "agentInfo": {"name": name, "version": version}})
        };
        let codex = row("codex");
        let claude = row("claude-code");
        let refused =
            |adapter: &crate::spawn::HarnessAdapter, init: serde_json::Value| match adapter
                .judge_handshake(&init)
            {
                Err(HarnessError::Unavailable { reason }) => reason,
                other => panic!("an unavailable adapter, got {other:?}"),
            };
        assert_eq!(
            refused(&codex, answer("@agentclientprotocol/codex-acp", "3.0.0")),
            "adapter `codex`: handshake version 3.0 is outside the pin (>= 0.16 · major <= \
             2); install the release its boundary was measured on, \
             @agentclientprotocol/codex-acp 2.16.1"
        );
        assert_eq!(
            refused(
                &claude,
                answer("@agentclientprotocol/claude-agent-acp", "1.0.0")
            ),
            "adapter `claude-code`: handshake version 1.0 is outside the pin (>= 0.23 · major \
             <= 0); install the release its boundary was measured on, \
             @agentclientprotocol/claude-agent-acp 0.118.1"
        );
        // A seat with no measured boundary is told what it was told before.
        assert_eq!(
            refused(&row("opencode"), answer("OpenCode", "3.0.0")),
            "adapter `opencode`: handshake version 3.0 is outside the pin (>= 1.18 · major <= 2)"
        );
        // Inside the pin, a release the row was not measured on is admitted: carried.
        let claude_now = answer("@agentclientprotocol/claude-agent-acp", "0.112.0");
        assert_eq!(
            claude.judge_handshake(&claude_now).ok(),
            Some(Some((0, 112)))
        );
        let codex_older = answer("@agentclientprotocol/codex-acp", "1.12.0");
        assert_eq!(
            codex.judge_handshake(&codex_older).ok(),
            Some(Some((1, 12)))
        );
        // Both measured majors are inside the pin, the 2.x line from its first release.
        for (version, seen) in [("1.13.1", (1, 13)), ("2.16.1", (2, 16)), ("2.0.0", (2, 0))] {
            let init = answer("@agentclientprotocol/codex-acp", version);
            assert_eq!(
                codex.judge_handshake(&init).ok(),
                Some(Some(seen)),
                "{version}"
            );
        }
    }

    #[test]
    fn a_probe_inside_the_pin_returns_what_it_read() {
        let seen = judge_version(
            "gemini-cli",
            "gemini-cli version 0.9.1\nextra prose\n",
            &VersionPin::new((0, 8), 0),
        )
        .expect("inside the pin");
        assert_eq!(seen, (0, 9));
    }

    #[test]
    fn kimi_code_pin_accepts_the_measured_line_and_refuses_below_the_floor() {
        // Kimi Code CLI 2.0.2 (the Node rewrite, measured 2026-09-22) is inside the pin;
        // the archived Python CLI (0.37.2, 2026-08-22) is below its floor; a new major refuses.
        let pin = VersionPin::new((2, 0), 2);
        let seen = judge_version("kimi-code", "2.0.2\n", &pin).expect("measured line");
        assert_eq!(seen, (2, 0));
        let err = judge_version("kimi-code", "0.37.2\n", &pin).expect_err("below the floor");
        let msg = err.to_string();
        assert!(msg.contains("kimi-code"), "{msg}");
        assert!(msg.contains("0.37"), "{msg}");
        let major = judge_version("kimi-code", "3.0.0\n", &pin).expect_err("new major");
        assert!(major.to_string().contains("major <= 2"), "{major}");
        // Grok Build prints `grok 1.0.40 (eb1a2256660d) [stable]` (measured 2026-09-22).
        let grok = VersionPin::new((1, 0), 1);
        assert_eq!(
            judge_version("grok-build", "grok 1.0.40 (eb1a2256660d) [stable]\n", &grok)
                .expect("measured line"),
            (1, 0)
        );
    }

    #[test]
    fn the_version_rides_the_first_line_that_carries_one() {
        // A CLI that greets before versioning: the probe scans lines,
        // it does not assume line 1 (a real-world shape).
        let seen = judge_version(
            "noisy",
            "warning: config file missing\nnoisy 4.2.0\n",
            &VersionPin::new((4, 0), 4),
        )
        .expect("second line carries it");
        assert_eq!(seen, (4, 2));
    }

    #[tokio::test]
    async fn the_auth_probe_reads_exit_codes_and_presence_bits() {
        // Command: the exit code IS the verdict.
        let yes = AuthProbe::Command {
            command: "true",
            args: &[],
        };
        let no = AuthProbe::Command {
            command: "false",
            args: &[],
        };
        assert_eq!(probe_auth(&yes, None, &[]).await, Some(true));
        assert_eq!(probe_auth(&no, None, &[]).await, Some(false));
        // An absent binary is unreadable, never a guess.
        let absent = AuthProbe::Command {
            command: "nika-no-such-binary- anywhere",
            args: &[],
        };
        assert_eq!(probe_auth(&absent, None, &[]).await, None);

        // HomeFile: presence against the INJECTED home.
        let dir = std::env::temp_dir().join(format!("nika-auth-probe-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".gemini")).expect("dir");
        std::fs::write(dir.join(".gemini/google_accounts.json"), b"{}").expect("file");
        let home = dir.as_os_str();
        let present = AuthProbe::HomeFile(".gemini/google_accounts.json");
        let missing = AuthProbe::HomeFile(".qwen");
        assert_eq!(
            probe_auth_with(Some(home), None, &present, None, &[]).await,
            Some(true)
        );
        assert_eq!(
            probe_auth_with(Some(home), None, &missing, None, &[]).await,
            Some(false)
        );
        // No home at all: unreadable, never a guess.
        assert_eq!(probe_auth_with(None, None, &present, None, &[]).await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn kimi_auth_uses_its_override_and_detects_provider() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("the test temp root canonicalizes")
            .join(format!("nika-kimi-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let default_credentials = home.join(".kimi-code/credentials");
        std::fs::create_dir_all(&default_credentials).expect("default credentials dir");

        let rows = crate::registry_with(&|_| None).expect("registry loads");
        let row = rows
            .iter()
            .find(|row| row.adapter.id == "kimi-code")
            .expect("kimi row");
        let policy = row.directory_auth.expect("secure directory policy");

        assert_eq!(
            probe_auth_with(Some(home.as_os_str()), None, &row.auth, Some(policy), &[]).await,
            Some(false),
            "an empty default store is not authentication"
        );
        std::fs::write(
            default_credentials.join("kimi-code.json"),
            b"opaque-fixture",
        )
        .expect("opaque fixture");
        assert_eq!(
            probe_auth_with(Some(home.as_os_str()), None, &row.auth, Some(policy), &[]).await,
            Some(true),
            "a non-empty top-level provider JSON is the metadata-only proxy"
        );

        let relocated = root.join("relocated");
        std::fs::create_dir_all(&relocated).expect("relocated root");
        assert_eq!(
            probe_auth_with(
                Some(home.as_os_str()),
                Some(relocated.as_os_str()),
                &row.auth,
                Some(policy),
                &[],
            )
            .await,
            Some(false),
            "KIMI_CODE_HOME wins even when the default store is populated"
        );
        let relocated_credentials = relocated.join("credentials");
        std::fs::create_dir_all(&relocated_credentials).expect("relocated credentials");
        assert_eq!(
            probe_auth_with(
                Some(home.as_os_str()),
                Some(relocated.as_os_str()),
                &row.auth,
                Some(policy),
                &[],
            )
            .await,
            Some(false),
            "an empty relocated store is not authentication"
        );
        std::fs::write(
            relocated_credentials.join("kimi-code.json"),
            b"opaque-fixture",
        )
        .expect("opaque relocated fixture");
        assert_eq!(
            probe_auth_with(
                Some(home.as_os_str()),
                Some(relocated.as_os_str()),
                &row.auth,
                Some(policy),
                &[],
            )
            .await,
            Some(true)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn kimi_auth_refuses_relative_or_symlinked_override() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("the test temp root canonicalizes")
            .join(format!("nika-kimi-auth-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let relocated = root.join("relocated");
        std::fs::create_dir_all(relocated.join("credentials")).expect("relocated credentials");
        let rows = crate::registry_with(&|_| None).expect("registry loads");
        let row = rows
            .iter()
            .find(|row| row.adapter.id == "kimi-code")
            .expect("kimi row");
        let policy = row.directory_auth.expect("secure directory policy");

        assert_eq!(
            probe_auth_with(
                Some(home.as_os_str()),
                Some(std::ffi::OsStr::new("relative-kimi-home")),
                &row.auth,
                Some(policy),
                &[],
            )
            .await,
            Some(false),
            "a relative override is ambiguous"
        );

        #[cfg(unix)]
        {
            let linked = root.join("linked");
            std::os::unix::fs::symlink(&relocated, &linked).expect("symlink fixture");
            assert_eq!(
                probe_auth_with(
                    Some(home.as_os_str()),
                    Some(linked.as_os_str()),
                    &row.auth,
                    Some(policy),
                    &[],
                )
                .await,
                Some(false),
                "a symlinked credentials root fails closed"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn kimi_auth_refuses_noise_mcp_only_and_unreadable_credentials() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("the test temp root canonicalizes")
            .join(format!("nika-kimi-auth-shape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let credentials = root.join("credentials");
        std::fs::create_dir_all(credentials.join("mcp")).expect("credential directories");
        std::fs::write(credentials.join(".DS_Store"), b"finder metadata").expect("metadata");
        std::fs::write(credentials.join("README"), b"not a credential").expect("prose");
        std::fs::write(credentials.join("mcp/server.json"), b"opaque-mcp-fixture")
            .expect("mcp fixture");
        std::fs::write(
            credentials.join("unrelated-provider.json"),
            b"opaque-unrelated-fixture",
        )
        .expect("unrelated provider fixture");

        let rows = crate::registry_with(&|_| None).expect("registry loads");
        let row = rows
            .iter()
            .find(|row| row.adapter.id == "kimi-code")
            .expect("kimi row");
        let policy = row.directory_auth.expect("secure directory policy");
        let probe = || probe_auth_with(None, Some(root.as_os_str()), &row.auth, Some(policy), &[]);
        assert_eq!(
            probe().await,
            Some(false),
            "filesystem noise, MCP-only, and unrelated providers do not witness the managed seat"
        );

        let credential = credentials.join("kimi-code.json");
        std::fs::write(&credential, b"opaque-provider-fixture").expect("provider fixture");
        assert_eq!(probe().await, Some(true));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            std::fs::set_permissions(&credential, std::fs::Permissions::from_mode(0o000))
                .expect("make credential unreadable");
            assert_eq!(
                probe().await,
                Some(false),
                "an unreadable provider credential fails closed"
            );
            std::fs::set_permissions(&credential, std::fs::Permissions::from_mode(0o600))
                .expect("restore fixture permissions");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn kimi_auth_readability_refuses_a_path_swap_to_a_symlink() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("the test temp root canonicalizes")
            .join(format!("nika-kimi-auth-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("fixture directory");
        let candidate = root.join("account.json");
        let replacement = root.join("other.json");
        std::fs::write(&candidate, b"original-provider-fixture").expect("candidate fixture");
        std::fs::write(&replacement, b"replacement-fixture").expect("replacement fixture");
        let witnessed = std::fs::symlink_metadata(&candidate).expect("lstat witness");

        std::fs::remove_file(&candidate).expect("swap candidate");
        std::os::unix::fs::symlink(&replacement, &candidate).expect("symlink replacement");
        assert!(
            open_witnessed_file(&candidate, &witnessed).is_none(),
            "opening a swapped pathname must not validate a different inode"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn kimi_auth_refuses_an_entry_swap_after_open_before_return() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("the test temp root canonicalizes")
            .join(format!(
                "nika-kimi-auth-post-open-race-{}",
                std::process::id()
            ));
        let _ = std::fs::remove_dir_all(&root);
        let credentials = root.join("credentials");
        let replacement = root.join("replacement.json");
        std::fs::create_dir_all(&credentials).expect("credential directory");
        std::fs::write(
            credentials.join("kimi-code.json"),
            b"original-provider-fixture",
        )
        .expect("provider fixture");
        std::fs::write(&replacement, b"replacement-provider-fixture").expect("replacement fixture");

        let ready =
            provider_credential_directory_ready_with(&credentials, &["kimi-code.json"], |entry| {
                std::fs::remove_file(entry).expect("remove opened pathname");
                std::os::unix::fs::symlink(&replacement, entry)
                    .expect("replace opened pathname with symlink");
            });
        assert!(
            !ready,
            "the final pathname witness must reject a swap after File::open"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn kimi_auth_refuses_a_credentials_directory_swap() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("the test temp root canonicalizes")
            .join(format!("nika-kimi-auth-dir-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let credentials = root.join("credentials");
        let original = root.join("credentials-original");
        let replacement = root.join("credentials-replacement");
        std::fs::create_dir_all(&credentials).expect("credential directory");
        std::fs::create_dir_all(&replacement).expect("replacement directory");
        std::fs::write(replacement.join("kimi-code.json"), b"replacement-fixture")
            .expect("replacement fixture");
        let witnesses = path_component_witnesses(&credentials).expect("component witnesses");

        std::fs::rename(&credentials, &original).expect("move witnessed directory");
        std::os::unix::fs::symlink(&replacement, &credentials).expect("replace with symlink");
        assert!(
            !path_witnesses_unchanged(&witnesses),
            "a replaced credentials component must not survive its identity witness"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn probe_one_reports_the_version_and_the_auth_together() {
        let dir = std::env::temp_dir().join(format!("nika-probe-one-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let script = dir.join("fake.py");
        std::fs::write(&script, "print('fake-harness 1.4.0')\n").expect("script");
        let path = script.to_string_lossy().into_owned();
        let row = crate::registry::AdapterRow {
            adapter: crate::HarnessAdapter::new("fake-harness", "python3")
                .expect("id is no class token")
                .with_args(vec![path.clone()])
                .with_version_args(vec![path])
                .with_version_pin(VersionPin::new((1, 0), 1)),
            serves: &["mock"],
            auth: AuthProbe::Command {
                command: "true",
                args: &[],
            },
            directory_auth: None,
            package: "test-only",
        };
        let probed = probe_one(row).await;
        assert_eq!(probed.version, Some((1, 4)));
        assert_eq!(probed.authenticated, Some(true));
        assert!(probed.note.is_empty(), "{:?}", probed.note);
        assert!(probed.usable());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn probe_adapters_keeps_the_registry_order_not_the_join_order() {
        let mk = |id: &str| crate::registry::AdapterRow {
            adapter: crate::HarnessAdapter::new(id, "false")
                .expect("fine")
                .with_version_pin(VersionPin::new((1, 0), 1)),
            serves: &["mock"],
            auth: AuthProbe::HomeFile(".definitely-absent-nika-test"),
            directory_auth: None,
            package: "test-only",
        };
        let rows = vec![mk("zzz-first"), mk("aaa-second")];
        let out = probe_adapters(rows).await;
        let ids: Vec<&str> = out.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            ["zzz-first", "aaa-second"],
            "registry order, not alphabetical"
        );
        assert!(
            out.iter().all(|r| r.version.is_none()),
            "`false` prints no version"
        );
        assert_eq!(
            out.iter().map(|r| r.authenticated).collect::<Vec<_>>(),
            vec![Some(false), Some(false)]
        );
    }

    /// The shipped rows a home file signs in.
    fn home_file_rows() -> Vec<AdapterRow> {
        let rows: Vec<AdapterRow> = crate::registry_with(&|_| None)
            .expect("registry loads")
            .into_iter()
            .filter(|row| matches!(row.auth, AuthProbe::HomeFile(_)))
            .collect();
        assert!(rows.len() >= 2, "rows signed in by a home file: {rows:?}");
        rows
    }

    /// While the host switch is off, a shipped row is not looked for at all: the sign-in file
    /// a person's home holds is not read, so it never makes an absent host a detected seat and
    /// no result depends on the machine the test runs on. With the switch on, the same file
    /// signs the row in. A row that names no host program is never hidden.
    #[test]
    fn a_home_file_does_not_sign_in_a_row_the_host_switch_hides() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let read = AtomicUsize::new(0);
        let present = |_: &AdapterRow| {
            read.fetch_add(1, Ordering::SeqCst);
            Some(true)
        };
        let never = |_: &AuthProbe, _: &[String]| LoginCheck::Unreadable;

        let off = presence_facts_under(home_file_rows(), &never, Hosts::Off, None, &present);
        for fact in &off {
            assert!(
                !fact.configured && !fact.product_present && !fact.acp_present,
                "{fact:?}"
            );
        }
        assert_eq!(
            read.load(Ordering::SeqCst),
            0,
            "a hidden row's home is not read"
        );

        let on = presence_facts_under(home_file_rows(), &never, Hosts::Start, None, &present);
        assert_eq!(on.len(), off.len());
        for fact in &on {
            assert!(fact.configured && !fact.product_present, "{fact:?}");
        }
        assert_eq!(read.load(Ordering::SeqCst), on.len(), "one read per row");

        let stub = crate::registry::AdapterRow {
            adapter: crate::HarnessAdapter::new("stub-seat", "false").expect("fine"),
            serves: &["mock"],
            auth: AuthProbe::HomeFile(".any"),
            directory_auth: None,
            package: "test-only",
        };
        assert!(
            !product_hidden(&stub, Hosts::Off),
            "`false` is no host program"
        );
        let kept = presence_facts_under(vec![stub], &never, Hosts::Off, None, &present);
        assert!(kept[0].configured, "{kept:?}");
    }

    /// A seat that needs no account is ready once its product is on `PATH`: no home file is
    /// read and no login command runs. A product the host switch hides stays absent, so it is
    /// not ready either.
    #[test]
    fn a_seat_that_needs_no_account_is_ready_once_installed() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let read = AtomicUsize::new(0);
        let home = |_: &AdapterRow| {
            read.fetch_add(1, Ordering::SeqCst);
            Some(true)
        };
        let ran = AtomicUsize::new(0);
        let login = |_: &AuthProbe, _: &[String]| {
            ran.fetch_add(1, Ordering::SeqCst);
            LoginCheck::Unreadable
        };
        let rows = || -> Vec<AdapterRow> {
            crate::registry_with(&|_| None)
                .expect("registry loads")
                .into_iter()
                .filter(|row| row.auth == AuthProbe::NoAccount)
                .collect()
        };
        let ids: Vec<String> = rows().into_iter().map(|row| row.adapter.id).collect();
        assert_eq!(ids, ["opencode"]);
        let dir = std::env::temp_dir().join(format!("nika-no-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = Some(dir.as_os_str());

        let absent = presence_facts_under(rows(), &login, Hosts::Start, path, &home);
        assert!(
            !absent[0].configured && !absent[0].product_present,
            "{absent:?}"
        );
        std::fs::write(dir.join("opencode"), "").expect("the product");
        let installed = presence_facts_under(rows(), &login, Hosts::Start, path, &home);
        assert!(
            installed[0].configured && installed[0].product_present,
            "{installed:?}"
        );
        assert_eq!(installed[0].login, None, "no login command answered");
        let hidden = presence_facts_under(rows(), &login, Hosts::Off, path, &home);
        assert!(!hidden[0].configured, "{hidden:?}");

        assert_eq!(read.load(Ordering::SeqCst), 0, "no home file is read");
        assert_eq!(ran.load(Ordering::SeqCst), 0, "no login command runs");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The doctor's probe leaves the sign-in of a hidden row unknown: its home file is not
    /// read, and unknown is never signed out. Under Cargo the switch is off
    /// (`.cargo/config.toml`). A live run turns it on and starts real hosts: this test starts
    /// none, so it pins nothing there.
    #[tokio::test]
    async fn the_probe_leaves_the_sign_in_of_a_row_the_host_switch_hides_unknown() {
        if !crate::hosts_switched_off() {
            return;
        }
        for row in home_file_rows() {
            let id = row.adapter.id.clone();
            let probed = probe_one(row).await;
            assert_eq!(
                probed.authenticated, None,
                "{id}: not read, never signed out"
            );
            assert!(
                probed.hosts_off && !probed.product_present && probed.version.is_none(),
                "{id}: {probed:?}"
            );
        }
    }
}
