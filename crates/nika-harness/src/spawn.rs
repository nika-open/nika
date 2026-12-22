// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The confined spawn (B3.2 · spec §4) — the adapter process is engine
//! INFRASTRUCTURE, strictly bounded: pinned binary identity · version
//! handshake + declared command-shape proof BEFORE any session ·
//! controlled argv · composed env · no shell · kill-on-drop.
//!
//! **The ONE deliberate difference from the `nika-mcp` spawn
//! discipline (A-3):** no env scrub of the harness's own auth store.
//! The harness MUST reach its own credentials (its config files under
//! `$HOME` · its keychain); scrubbing its environment would break the
//! whole legitimacy model. What never crosses is NIKA'S side of the
//! boundary: the child env is COMPOSED (the runner floor ∪ the
//! adapter's declared passthrough, over a parent whose missing account
//! variable takes the other one, or else the process's account when the
//! system names it), and no credential-shaped variable
//! of the parent (`*_API_KEY` · `*_TOKEN` · `*_SECRET` · `NIKA_*`)
//! ever rides the floor — [`compose_env`] is pure and the negative
//! test pins it.

use std::collections::BTreeMap;
use std::process::Stdio;

use nika_kernel::ai::harness::{AgentBackendDyn, HarnessError, HarnessEventStream, HarnessRequest};
use nika_types::access::ProfileBinding;
use tokio::io::AsyncReadExt;

use crate::authoring::acp::{Deadline, Door, OneShot, Opened};

/// Combined stdout + stderr retained by an identity probe. Public version and
/// help surfaces are tiny; anything larger is ambiguity or a hostile wrapper.
const PROBE_OUTPUT_LIMIT: usize = 64 * 1024;

/// Combined stdout + stderr retained by a rendering of Codex's model catalog: the one codex-cli
/// 0.178.0 ships is about one mebibyte, and the `codex exec` profile reads it under the same
/// bound (`crate::infer`).
const CATALOG_OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

struct ProbeOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[derive(Debug)]
enum ProbeReadError {
    Io(std::io::Error),
    Overflow,
}

async fn read_probe_streams(
    mut stdout: tokio::process::ChildStdout,
    mut stderr: tokio::process::ChildStderr,
    limit: usize,
) -> Result<(Vec<u8>, Vec<u8>), ProbeReadError> {
    let mut stdout_bytes = Vec::new();
    let mut stderr_bytes = Vec::new();
    let mut stdout_open = true;
    let mut stderr_open = true;
    let mut retained = 0_usize;
    let mut stdout_chunk = [0_u8; 4096];
    let mut stderr_chunk = [0_u8; 4096];
    while stdout_open || stderr_open {
        tokio::select! {
            read = stdout.read(&mut stdout_chunk), if stdout_open => {
                let count = read.map_err(ProbeReadError::Io)?;
                if count == 0 {
                    stdout_open = false;
                } else {
                    retain_probe_chunk(&mut stdout_bytes, &stdout_chunk[..count], &mut retained, limit)?;
                }
            }
            read = stderr.read(&mut stderr_chunk), if stderr_open => {
                let count = read.map_err(ProbeReadError::Io)?;
                if count == 0 {
                    stderr_open = false;
                } else {
                    retain_probe_chunk(&mut stderr_bytes, &stderr_chunk[..count], &mut retained, limit)?;
                }
            }
        }
    }
    Ok((stdout_bytes, stderr_bytes))
}

/// Write `bytes` to the new file `path`, readable and writable by its owner alone (0600): it
/// must not exist yet.
fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

fn retain_probe_chunk(
    destination: &mut Vec<u8>,
    chunk: &[u8],
    retained: &mut usize,
    limit: usize,
) -> Result<(), ProbeReadError> {
    if chunk.len() > limit.saturating_sub(*retained) {
        return Err(ProbeReadError::Overflow);
    }
    destination.extend_from_slice(chunk);
    *retained += chunk.len();
    Ok(())
}

async fn stop_probe(child: &mut tokio::process::Child) {
    let group = child.id();
    let _ = child.start_kill();
    let _ = child.wait().await;
    kill_probe_group(group);
}

/// End a probe's whole process group (the child was spawned as its own
/// group leader): an npm wrapper (`node …/bin/codex-acp`) forks the real
/// adapter binary as a grandchild, and killing the wrapper alone left
/// that grandchild alive — measured 2026-09-22: ~1.7 orphaned
/// `codex-acp` per second under a doctor-polling editor extension, the
/// process table full within the hour. `None` (no pid) or a group already
/// gone is nothing to do.
pub(crate) fn kill_probe_group(group: Option<u32>) {
    let Some(pid) = group.and_then(|g| i32::try_from(g).ok()) else {
        return;
    };
    if let Some(pid) = rustix::process::Pid::from_raw(pid) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

fn take_probe_pipes(
    child: &mut tokio::process::Child,
    adapter_id: &str,
    purpose: &str,
) -> Result<(tokio::process::ChildStdout, tokio::process::ChildStderr), HarnessError> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| HarnessError::Unavailable {
            reason: format!("adapter `{adapter_id}`: {purpose} has no stdout pipe"),
        })?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| HarnessError::Unavailable {
            reason: format!("adapter `{adapter_id}`: {purpose} has no stderr pipe"),
        })?;
    Ok((stdout, stderr))
}

/// The env floor a spawned adapter always receives — the variables a
/// CLI needs to run at all, none of them a secret channel.
const ENV_FLOOR: [&str; 8] = [
    "HOME", "PATH", "TERM", "LANG", "LC_ALL", "USER", "LOGNAME", "TMPDIR",
];

/// The account variables a CLI may read to find its own sign-in (#2139): Claude Code looks its
/// login up under the account name, so with neither set a signed-in seat reads signed out.
const ACCOUNT_NAMES: [&str; 2] = ["USER", "LOGNAME"];

/// What the Claude Code programs may read beside the floor: their relocatable config home, and
/// the machine's proxy and certificate bundle. A session opened without the settings files no
/// longer gets those two from a settings `env` block, and behind a corporate proxy the program
/// cannot reach its service without them. No credential and no cloud provider switch: a seat
/// runs on Claude Code's own sign-in, and [`compose_env`] refuses a credential-shaped name
/// whatever a list says.
pub(crate) const CLAUDE_PASSTHROUGH: [&str; 8] = [
    "CLAUDE_CONFIG_DIR",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "no_proxy",
    "NODE_EXTRA_CA_CERTS",
];

/// Credential-shaped NAME fragments — a suffix list is not enough:
/// the single most common cloud family (`AWS_SECRET_ACCESS_KEY` ·
/// `AWS_ACCESS_KEY_ID`) ends in neither `_API_KEY` nor `_SECRET`, and
/// the refuter proved it crossed. The predicate is now SUBSTRING-based
/// over the vocabulary that names authority, plus the explicit
/// ambient-authority handles no pattern would catch.
const CREDENTIAL_FRAGMENTS: [&str; 8] = [
    "SECRET",
    "TOKEN",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    // Bare `KEY` on purpose (review 2026-08-06): the qualified list
    // (`API_KEY` · `ACCESS_KEY` · `PRIVATE_KEY`) is the same
    // incomplete-vocabulary class the AWS refutation already cost us —
    // a provider that ships `<NAME>_KEY` would have walked through.
    "KEY",
    "AUTH",
    "PASSPHRASE",
];

/// Ambient-authority handles: not static secrets, but LIVE authority a
/// child could wield (an agent socket · a connection string that
/// commonly embeds a password).
const AMBIENT_AUTHORITY: [&str; 4] = [
    "SSH_AUTH_SOCK",
    "GPG_AGENT_INFO",
    "DATABASE_URL",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

/// A parent variable whose NAME carries authority never rides the floor
/// or a passthrough — nika's own keys above all (A-3: the harness owns
/// ITS auth; nika's never crosses). Deliberately over-broad: a false
/// positive costs a harness one env var it can ask for by another name;
/// a false negative hands a child a live credential.
fn credential_shaped(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    name.starts_with("NIKA_")
        || AMBIENT_AUTHORITY.contains(&upper.as_str())
        || CREDENTIAL_FRAGMENTS.iter().any(|f| upper.contains(f))
}

/// Compose the child environment — PURE (the negative test's whole
/// surface): `floor ∩ parent` ∪ `passthrough ∩ parent`, with the
/// credential-shape ban applied to BOTH lists (a passthrough row
/// naming a key var is a config mistake, refused silently-safe by
/// exclusion — the doctor surface teaches it at probe time).
#[must_use]
pub fn compose_env(
    parent: &BTreeMap<String, String>,
    passthrough: &[String],
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for name in ENV_FLOOR {
        if let Some(v) = parent.get(name) {
            env.insert(name.to_owned(), v.clone());
        }
    }
    for name in passthrough {
        if credential_shaped(name) {
            continue;
        }
        if let Some(v) = parent.get(name) {
            env.insert(name.clone(), v.clone());
        }
    }
    env.retain(|k, _| !credential_shaped(k));
    env
}

/// This process's environment as the parent of what a seat starts: an account variable it
/// lacks (or holds empty) takes the other one's value, or else the name of the account the
/// process runs as, so a host that starts `nika` with a minimal environment (a supervisor, a
/// test harness, an app that passes only what it means to) still gives its seats the account
/// their sign-in is filed under. The system's user database is read only when neither is set.
#[must_use]
pub(crate) fn process_parent() -> BTreeMap<String, String> {
    with_account(std::env::vars().collect(), account_name)
}

/// `parent` with each account variable it lacks or holds empty set to the account it names
/// already (`USER` first, then `LOGNAME`), or else to what `account` answers, asked only then;
/// a variable that holds a name keeps it, and with no name at all nothing is added. PURE but
/// for `account`.
pub(crate) fn with_account(
    mut parent: BTreeMap<String, String>,
    account: impl FnOnce() -> Option<String>,
) -> BTreeMap<String, String> {
    let named = ACCOUNT_NAMES
        .iter()
        .find_map(|name| parent.get(*name).filter(|value| !value.is_empty()).cloned());
    let Some(name) = named.or_else(account).filter(|name| !name.is_empty()) else {
        return parent;
    };
    for key in ACCOUNT_NAMES {
        let slot = parent.entry(key.to_owned()).or_default();
        if slot.is_empty() {
            slot.clone_from(&name);
        }
    }
    parent
}

/// The name of the account this process runs as (its effective user), when the system's user
/// database knows it.
fn account_name() -> Option<String> {
    nix::unistd::User::from_uid(nix::unistd::geteuid())
        .ok()
        .flatten()
        .map(|user| user.name)
}

/// The variable every program a seat starts finds set: a `nika` run from a seat's shell knows
/// that an agent started it, whatever the host sets of its own.
pub const SEAT_MARKER: &str = "NIKA_SEAT";

/// One adapter-specific command-shape proof. Version equality is not
/// enough when two unrelated packages install the same binary name and
/// version line (the legacy `kimi-cli` / Kimi Code collision).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandShapeProbe {
    args: Vec<String>,
    marker: String,
}

/// One configured harness adapter — the pinned identity of a binary
/// this machine may drive (`#[non_exhaustive]` · registry rows arrive
/// at B6 with the probe surface).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessAdapter {
    /// The adapter id — unique, and NEVER equal to an access-class
    /// wire string (`--access harness` must stay unambiguous · R-5d).
    pub id: String,
    /// The binary to spawn (absolute path or `$PATH` name) — `argv[0]`,
    /// never a shell line.
    pub command: String,
    /// The session-mode argv (e.g. `["--experimental-acp"]`).
    pub args: Vec<String>,
    /// The `agentInfo.name` values this adapter answers in its initialize self-report,
    /// measured (an npm adapter answers its scoped package name, Kimi answers `Kimi Code
    /// CLI`). The id itself is always accepted; the match ignores case. Empty = the id only.
    pub identities: Vec<String>,
    /// Extra parent env vars the adapter may read (beyond the floor) —
    /// credential-shaped names are refused by composition.
    pub passthrough_env: Vec<String>,
    /// The accepted `--version` range (spec §4). `None` = unpinned,
    /// which is honest for a locally-built adapter under development
    /// and refused by the B6 registry for shipped rows.
    pub version_pin: Option<crate::probe::VersionPin>,
    /// The argv that makes the ADAPTER print ITS version. Defaults to
    /// `["--version"]`, which is right when `command` IS the adapter —
    /// and WRONG for every wrapper shape (`npx codex-acp`, `node
    /// dist/index.js`, `python -m …`): there the bare flag probes the
    /// WRAPPER (the gauntlet caught `python3 --version` being judged
    /// against a codex pin). A wrapper row overrides this.
    pub version_args: Vec<String>,
    /// The npm-wrapper class (B6 · codex-acp · claude-agent-acp): these
    /// adapters have NO version flag at all (codex-acp rejects it,
    /// claude-agent-acp prints nothing), and the pin rides the exact
    /// package spec in the argv — so the probe is the wire itself:
    /// spawn the session argv, send `initialize`, judge the agent's
    /// self-report (`agentInfo.name` + `agentInfo.version` · the
    /// protocol version). When set, this supersedes `version_args`.
    pub probe_via_handshake: bool,
    /// An additional command-shape proof for colliding binary names.
    /// Kept crate-private: registry rows own this evidence; local-dev
    /// declarations remain honest without inventing a vendor dialect.
    pub(crate) command_shape_probe: Option<CommandShapeProbe>,
    /// Where the application keeps the images of one session, below the home its process runs
    /// with (`/`-separated plain components; the session's id is the next one): a task that
    /// declares `images:` reads it after its turns (spec 02 §Harness images ·
    /// `crate::session_folder`). Kept crate-private: only a registry row names one, measured,
    /// and only for a folder that holds the files of one session.
    pub(crate) session_image_folder: Option<&'static str>,
}

impl HarnessAdapter {
    /// Construct (INV-019). Refuses an id that collides with the
    /// access-class vocabulary — the R-5d ambiguity is unrepresentable.
    ///
    /// # Errors
    ///
    /// The id equals an [`nika_kernel::ai::harness`]-era class token
    /// (`local` · `api` · `harness` · `oauth` · `mock`).
    pub fn new(id: impl Into<String>, command: impl Into<String>) -> Result<Self, HarnessError> {
        let id = id.into();
        if nika_types::access::AccessClass::ALL
            .iter()
            .any(|c| c.as_str() == id)
        {
            return Err(HarnessError::Unavailable {
                reason: format!(
                    "adapter id `{id}` collides with an access-class token — \
                     `--access {id}` would be ambiguous (R-5d)"
                ),
            });
        }
        Ok(Self {
            id,
            command: command.into(),
            args: Vec::new(),
            identities: Vec::new(),
            passthrough_env: Vec::new(),
            version_pin: None,
            version_args: vec!["--version".to_owned()],
            probe_via_handshake: false,
            command_shape_probe: None,
            session_image_folder: None,
        })
    }

    /// Set the session-mode argv.
    #[must_use]
    pub fn with_args(mut self, args: Vec<String>) -> Self {
        self.args = args;
        self
    }

    /// Declare extra env passthrough (credential-shaped names never
    /// compose — see [`compose_env`]).
    #[must_use]
    pub fn with_passthrough_env(mut self, vars: Vec<String>) -> Self {
        self.passthrough_env = vars;
        self
    }

    /// Declare the `agentInfo.name` values this adapter answers (measured, never
    /// guessed): the handshake judge accepts the id, any of these, the name with its
    /// npm scope stripped, or the command's own basename — and refuses every other name.
    #[must_use]
    pub fn with_identities(mut self, names: Vec<String>) -> Self {
        self.identities = names;
        self
    }

    /// Whether an initialize `agentInfo.name` names this adapter.
    #[must_use]
    pub fn answers_as(&self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        if same(name, &self.id) || self.identities.iter().any(|i| same(i, name)) {
            return true;
        }
        let unscoped = name.rsplit('/').next().unwrap_or(name);
        let basename = std::path::Path::new(&self.command)
            .file_name()
            .and_then(|c| c.to_str())
            .unwrap_or(self.command.as_str());
        same(unscoped, &self.id) || same(unscoped, basename)
    }

    /// Pin the accepted `--version` range — the probe then runs BEFORE
    /// every session (spec §4).
    #[must_use]
    pub fn with_version_pin(mut self, pin: crate::probe::VersionPin) -> Self {
        self.version_pin = Some(pin);
        self
    }

    /// Override the version argv for a WRAPPER command (the bare
    /// `--version` would probe the wrapper, not the adapter).
    #[must_use]
    pub fn with_version_args(mut self, args: Vec<String>) -> Self {
        self.version_args = args;
        self
    }

    /// The npm-wrapper class's probe (B6): the version is judged from
    /// the agent's OWN initialize answer (`agentInfo`), not a flag —
    /// these adapters have no working version flag, and their pin rides
    /// the exact package spec in the argv.
    #[must_use]
    pub fn with_handshake_probe(mut self) -> Self {
        self.probe_via_handshake = true;
        self
    }

    /// Require a successful help surface carrying a stable protocol marker.
    #[must_use]
    pub(crate) fn with_command_shape_probe(
        mut self,
        args: Vec<String>,
        marker: impl Into<String>,
    ) -> Self {
        self.command_shape_probe = Some(CommandShapeProbe {
            args,
            marker: marker.into(),
        });
        self
    }

    /// Name the folder, below the application's home, that holds one folder per session, each
    /// named by the session's id (see [`Self::session_image_folder`]).
    #[must_use]
    pub(crate) fn with_session_image_folder(mut self, below_home: &'static str) -> Self {
        self.session_image_folder = Some(below_home);
        self
    }
}

/// A spawned, session-ready harness — `AgentBackend` over the
/// adapter's stdio. Serial by construction: `run_agent` consumes ONE
/// spawn per call (the self-queue lives at the verb seam · B4).
#[derive(Debug, Clone)]
pub struct SpawnedHarness {
    adapter: HarnessAdapter,
    /// The audited one-shot completion profile this seat serves, if any:
    /// isolated scratch cwd, admitted identity, strict options, judged beats.
    completion: Option<crate::authoring::acp::OneShot>,
    /// Whether a host program may start (`NIKA_HARNESS_HOSTS`, read at construction).
    hosts: crate::hosts::Hosts,
    /// What this seat's first good proof established, shared by its clones (NIK-385).
    proven: Proven,
    /// The home the adapter runs with, set by a test that reads its session folder from a
    /// home of its own; `None` keeps the composed environment's `HOME`.
    home: Option<std::path::PathBuf>,
}

/// The environment a proven profile runs with, as `(name, value)` pairs.
type ProvenEnv = Vec<(String, String)>;

/// The first good proof of a seat (its identity probes and, under the Codex completion
/// profile, the environment that carries the proven profile), kept for every later session
/// of the same seat. The seat lives as long as its run (one per composed runtime, one per
/// `infer:` verb for an ACP one-shot), so a run probes an adapter once: on a loaded machine
/// each probe is a chance to miss the deadline. A failed or unanswered proof is never kept,
/// and the next session proves again. Under the Codex profile the proof is kept with the
/// configuration it was proven against ([`ConfigStamp`]): a session that finds another Codex
/// home or a configuration file changed since proves again, so an MCP server defined during
/// the run is disabled like the others.
///
/// One proof runs at a time per seat: sessions that start together wait for the one in
/// flight and reuse what it kept, or prove in turn when it failed or was cancelled (the
/// lock is released with the proving future).
///
/// [`ConfigStamp`]: crate::authoring::acp::codex::ConfigStamp
#[derive(Clone, Default)]
struct Proven(std::sync::Arc<std::panic::AssertUnwindSafe<tokio::sync::Mutex<Option<Kept>>>>);
// Unwind safety holds: the kept proof's one write is a whole assignment after the probes, so
// a panic while proving leaves the earlier value (or none), never a half-kept proof.

/// One kept proof and what it was proven against (`None` outside the Codex profile).
struct Kept {
    against: Option<crate::authoring::acp::codex::ConfigStamp>,
    env: ProvenEnv,
    /// The private directories holding the model catalogs the proofs of this seat handed over,
    /// each kept while the seat lives: a session started under an earlier proof still reads
    /// its own.
    catalogs: Vec<std::sync::Arc<tempfile::TempDir>>,
}

impl Kept {
    /// The kept environment, when it was proven against the configuration `now` reads.
    fn serves(&self, now: Option<&crate::authoring::acp::codex::ConfigStamp>) -> Option<ProvenEnv> {
        (self.against.as_ref() == now).then(|| self.env.clone())
    }
}

impl std::fmt::Debug for Proven {
    // The kept environment carries the profile's configuration: only whether one is kept
    // (`None` while a proof is in flight).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kept = self.0.try_lock().ok().map(|kept| kept.is_some());
        f.debug_tuple("Proven").field(&kept).finish()
    }
}

impl SpawnedHarness {
    /// The host switch where a program of this adapter would start: with hosts off, a host
    /// program is absent, refused as a missing binary is, and nothing starts.
    fn admit(&self, program: &str) -> Result<(), HarnessError> {
        let refused = |refusal: String| HarnessError::Unavailable {
            reason: format!("adapter `{}`: {refusal}", self.adapter.id),
        };
        self.hosts
            .admit(std::path::Path::new(program))
            .map_err(refused)
    }

    async fn run_bounded_probe(
        &self,
        args: &[String],
        purpose: &str,
    ) -> Result<ProbeOutput, HarnessError> {
        let command = self.adapter.command.clone();
        self.run_bounded(&command, args, purpose).await
    }

    /// [`Self::run_bounded_probe`] for another program of the same adapter (the codex its
    /// ACP package bundles), under the same composed environment and bounds.
    async fn run_bounded(
        &self,
        command: &str,
        args: &[String],
        purpose: &str,
    ) -> Result<ProbeOutput, HarnessError> {
        self.run_bounded_within(command, args, purpose, PROBE_OUTPUT_LIMIT)
            .await
    }

    /// [`Self::run_bounded`] retaining at most `limit` bytes of its combined output.
    async fn run_bounded_within(
        &self,
        command: &str,
        args: &[String],
        purpose: &str,
        limit: usize,
    ) -> Result<ProbeOutput, HarnessError> {
        self.admit(command)?;
        let parent = process_parent();
        let env = compose_env(&parent, &self.adapter.passthrough_env);
        let command_line = format!("{command} {}", args.join(" "));
        let mut child = tokio::process::Command::new(command)
            .args(args)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0)
            .spawn()
            .map_err(|error| HarnessError::Unavailable {
                reason: format!(
                    "adapter `{}`: cannot start {purpose} `{command_line}`: {error}",
                    self.adapter.id
                ),
            })?;
        let group = child.id();
        let (stdout, stderr) = take_probe_pipes(&mut child, &self.adapter.id, purpose)?;
        let deadline = tokio::time::Instant::now() + crate::probe::deadline();
        let captured =
            tokio::time::timeout_at(deadline, read_probe_streams(stdout, stderr, limit)).await;
        let (stdout, stderr) = match captured {
            // Started but silent past the deadline: unknown and transient (a loaded machine),
            // never the absent binary the spawn failure above is.
            Err(_) => {
                stop_probe(&mut child).await;
                return Err(crate::probe::unanswered(&format!(
                    "adapter `{}`: {purpose} `{command_line}`",
                    self.adapter.id
                )));
            }
            Ok(Err(ProbeReadError::Overflow)) => {
                stop_probe(&mut child).await;
                return Err(HarnessError::Unavailable {
                    reason: format!(
                        "adapter `{}`: {purpose} output exceeded the {limit}-byte \
                         combined stdout/stderr limit; child terminated",
                        self.adapter.id
                    ),
                });
            }
            Ok(Err(ProbeReadError::Io(error))) => {
                stop_probe(&mut child).await;
                return Err(HarnessError::Unavailable {
                    reason: format!(
                        "adapter `{}`: cannot read {purpose} `{command_line}`: {error}",
                        self.adapter.id
                    ),
                });
            }
            Ok(Ok(captured)) => captured,
        };
        let status = match tokio::time::timeout_at(deadline, child.wait()).await {
            Ok(Ok(status)) => {
                // The wrapper exited on its own: its process group goes too, which holds what it
                // forked unless a process moved itself to a group of its own.
                kill_probe_group(group);
                status
            }
            Ok(Err(error)) => {
                kill_probe_group(group);
                return Err(HarnessError::Unavailable {
                    reason: format!(
                        "adapter `{}`: cannot wait for {purpose} `{command_line}`: {error}",
                        self.adapter.id
                    ),
                });
            }
            Err(_) => {
                stop_probe(&mut child).await;
                return Err(HarnessError::Session {
                    reason: format!(
                        "adapter `{}`: {purpose} `{command_line}` did not exit in {}s; {}",
                        self.adapter.id,
                        crate::probe::deadline().as_secs(),
                        crate::probe::DEADLINE_REMEDY
                    ),
                });
            }
        };
        Ok(ProbeOutput {
            status,
            stdout,
            stderr,
        })
    }

    /// Construct (INV-019). `NIKA_HARNESS_HOSTS=off` read here keeps every host program of
    /// this seat absent: its probes and sessions refuse as for a missing binary.
    #[must_use]
    pub fn new(adapter: HarnessAdapter) -> Self {
        Self {
            adapter,
            completion: None,
            hosts: crate::hosts::Hosts::from_env(),
            proven: Proven::default(),
            home: None,
        }
    }

    /// The same seat under its own home: its adapter runs with `HOME` set to `home`, and its
    /// session folder is read there.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_home(mut self, home: &std::path::Path) -> Self {
        self.home = Some(home.to_path_buf());
        self
    }

    /// The same seat under an explicit host switch: a test that starts its own stub under a
    /// host's name, or that proves the switch starts nothing, says so here.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_hosts(mut self, hosts: crate::hosts::Hosts) -> Self {
        self.hosts = hosts;
        self
    }

    /// Serve one audited one-shot `role` under this adapter's completion profile.
    ///
    /// # Errors
    /// The adapter has no audited completion profile.
    pub(crate) fn for_completion(
        mut self,
        role: crate::authoring::acp::Completion,
    ) -> Result<Self, HarnessError> {
        let profile =
            crate::authoring::acp::Profile::for_seat(&self.adapter.id).ok_or_else(|| {
                HarnessError::Refused {
                    reason: format!(
                        "{} has no audited completion profile for adapter `{}`; no fallback",
                        role.label(),
                        self.adapter.id
                    ),
                }
            })?;
        self.completion = Some(OneShot { role, profile });
        // Another profile proves other facts: nothing an earlier proof kept carries over.
        self.proven = Proven::default();
        Ok(self)
    }

    /// Whether this row runs codex-acp, whatever session kind it serves and whatever id it was
    /// declared under: the row is the Codex profile's, its program is named `codex-acp`, or a
    /// name it declares its adapter reports is one a codex-acp release reports.
    fn codex_seat(&self) -> bool {
        use crate::authoring::acp::{Profile, codex};
        Profile::for_seat(&self.adapter.id) == Some(Profile::Codex)
            || codex::runs_codex_acp(&self.adapter.command)
            || (self.adapter.identities.iter()).any(|name| codex::reports_as_codex_acp(name))
    }

    /// The Codex seat's project configuration ([`codex::project_config`]), judged on `cwd`
    /// with the environment `env` the session's process is about to receive: a session whose
    /// directory, or a parent up to the repository root, holds a `.codex` entry is refused with
    /// the entry named, since codex-acp trusts the session's directory and Codex would apply
    /// it. Another seat passes.
    ///
    /// [`codex::project_config`]: crate::authoring::acp::codex::project_config
    fn project_preflight(
        &self,
        cwd: &std::path::Path,
        env: &BTreeMap<String, String>,
    ) -> Result<(), HarnessError> {
        if !self.codex_seat() {
            return Ok(());
        }
        crate::authoring::acp::codex::project_config(cwd, env)
            .map_err(|reason| HarnessError::Refused { reason })
    }

    /// The environment a session's adapter starts with, from the parent environment `parent`:
    /// the composed floor and passthrough ([`compose_env`]), then what every session of this
    /// seat carries (on the Codex seat, prompt suggestions off:
    /// [`codex::SUGGESTIONS_ENV`]), then the proven profile's `profile_env`, and [`SEAT_MARKER`].
    ///
    /// [`codex::SUGGESTIONS_ENV`]: crate::authoring::acp::codex::SUGGESTIONS_ENV
    fn session_env(
        &self,
        parent: &BTreeMap<String, String>,
        profile_env: &[(String, String)],
    ) -> BTreeMap<String, String> {
        let mut env = compose_env(parent, &self.adapter.passthrough_env);
        if self.codex_seat() {
            let (name, value) = crate::authoring::acp::codex::SUGGESTIONS_ENV;
            env.insert(name.to_owned(), value.to_owned());
        }
        env.extend(profile_env.iter().cloned());
        if let Some(home) = &self.home {
            env.insert("HOME".to_owned(), home.to_string_lossy().into_owned());
        }
        // Last, so that no row and no profile takes it back.
        env.insert(SEAT_MARKER.to_owned(), "1".to_owned());
        env
    }

    /// Where this row's application keeps a session's images, under the `HOME` its process is
    /// given, when the row names such a folder and that environment holds a home.
    fn session_folder(
        &self,
        profile_env: &[(String, String)],
    ) -> Option<crate::session_folder::SessionFolder> {
        let below_home = self.adapter.session_image_folder?;
        let parent = process_parent();
        let home = self.session_env(&parent, profile_env).remove("HOME")?;
        Some(crate::session_folder::SessionFolder {
            seat: self.adapter.id.clone(),
            home: std::path::PathBuf::from(home),
            below_home,
        })
    }

    /// Spawn the adapter child — piped stdio · composed env ·
    /// kill-on-drop (a harness never outlives the task that asked) ·
    /// rooted at `cwd`, the session root (`session/new.cwd`). Every session of every kind
    /// starts here, so the Codex seat's project configuration is judged here, on the very
    /// directory and environment the process receives, with nothing awaited in between
    /// ([`Self::project_preflight`]). On Unix the child leads its own process group, whatever
    /// the session serves: what holds it ([`SessionGroup`]) ends the group with the session,
    /// however the session ends. The group holds what the adapter starts (an npm wrapper's
    /// adapter, an app-server, the MCP servers it runs) unless a process moved itself to a group
    /// of its own.
    fn spawn_child(
        &self,
        cwd: &std::path::Path,
        profile_env: &[(String, String)],
        named: Option<&NamedProfile>,
    ) -> Result<tokio::process::Child, HarnessError> {
        let parent = process_parent();
        let env = self.session_env(&parent, profile_env);
        self.project_preflight(cwd, &env)?;
        self.admit(&self.adapter.command)?;
        let mut cmd = tokio::process::Command::new(&self.adapter.command);
        // The process starts in the SAME root the wire names (NIK-266): an
        // adapter, or a tool it spawns, that resolves a path against its OS
        // cwd lands in the session root, never in the engine's own launch or
        // service directory. This places the process; it confines nothing —
        // what the session may reach is the mode and the permission bridge.
        cmd.args(&self.adapter.args)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .current_dir(cwd);
        // A named profile runs for the whole process (spec 01 §run): its launch option and the
        // name follow the session argv as two arguments of their own, after a judge that
        // admits only a kebab-case name ([`Self::named_profile`]), so a name is never read as
        // an option of its own.
        if let Some(named) = named {
            cmd.arg(named.option).arg(&named.name);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.spawn().map_err(|e| HarnessError::Unavailable {
            reason: format!(
                "adapter `{}`: cannot spawn `{}`: {e}",
                self.adapter.id, self.adapter.command
            ),
        })
    }
}

impl SpawnedHarness {
    /// Run `<command> --version` and judge it against the adapter's pin
    /// (spec §4 · identity BEFORE dialect). `Ok(None)` when the adapter
    /// declares no pin.
    ///
    /// # Errors
    ///
    /// The binary cannot spawn, prints no version, or sits outside the
    /// pin — every case an [`HarnessError::Unavailable`] naming the
    /// adapter. A probe that started and did not answer inside the probe
    /// deadline (`NIKA_HARNESS_PROBE_SECS`) is the transient [`HarnessError::Session`].
    pub async fn probe_version(&self) -> Result<Option<(u32, u32)>, HarnessError> {
        self.probe_seen().await.map(|(version, _)| version)
    }

    /// [`Self::probe_version`], and whether an `infer:` over ACP is admitted on the adapter that
    /// answered ([`crate::way_out::admits_infer`]), read from the same `initialize` answer: the
    /// pin keeps a minor, that admission reads the exact release.
    pub(crate) async fn probe_seen(&self) -> Result<(Option<(u32, u32)>, bool), HarnessError> {
        if self.adapter.probe_via_handshake {
            let initialize = self.probe_handshake().await?;
            let seen = self.adapter.judge_handshake(&initialize)?;
            self.probe_command_shape().await?;
            let infer = crate::way_out::admits_infer(&self.adapter.id, &initialize);
            return Ok((seen, infer));
        }
        let Some(pin) = &self.adapter.version_pin else {
            self.probe_command_shape().await?;
            return Ok((None, false));
        };
        let out = self
            .run_bounded_probe(&self.adapter.version_args, "version probe")
            .await?;
        // Some CLIs print their version on stderr — judge both, in
        // stdout-first order (never a guess about which one it is).
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let seen = crate::probe::judge_version(&self.adapter.id, &text, pin)?;
        self.probe_command_shape().await?;
        Ok((Some(seen), false))
    }

    /// The Codex completion profile, proven on the exact codex the adapter will run before
    /// any session opens: the codex-cli minor it is (a measured one, which decides the form of
    /// the profile, `codex::MEASURED`), the MCP servers the configuration defines (plugins off),
    /// then the whole profile read back — every tool feature off, no MCP server enabled, or, for
    /// a conversation, exactly `nika`'s (its name and server) and Codex's approval route to
    /// Nika on — and, on a minor whose profile carries one, the model catalog handed back with
    /// its tool settings neutral and read back in effect. Returns the child environment
    /// carrying it (`CODEX_CONFIG`) and pinning that binary (`CODEX_PATH`), and the private
    /// directory holding the catalog, which must outlive every session that runs with it.
    pub(crate) async fn codex_profile_env(
        &self,
        nika: Option<(&str, serde_json::Value)>,
    ) -> Result<
        (
            Vec<(String, String)>,
            Option<std::sync::Arc<tempfile::TempDir>>,
        ),
        HarnessError,
    > {
        use crate::authoring::acp::codex;
        // The bundled codex is found from the adapter's own name: an absent host has none.
        self.admit(&self.adapter.command)?;
        let parent = process_parent();
        let env = compose_env(&parent, &self.adapter.passthrough_env);
        let binary = codex::bundled_codex(&self.adapter.command, &env)
            .map_err(|reason| HarnessError::Unavailable { reason })?;
        let binary = binary.to_string_lossy().into_owned();
        let not_effective = |reason: String| HarnessError::Refused {
            reason: format!(
                "the Codex ACP profile is not effective: {reason}; no session was \
                 opened; no fallback"
            ),
        };
        let listing = |overrides: &[String], tail: &[&str]| -> Vec<String> {
            overrides
                .iter()
                .flat_map(|o| ["-c".to_owned(), o.clone()])
                .chain(tail.iter().map(|word| (*word).to_owned()))
                .collect()
        };
        let form = self.codex_form(&binary).await?;
        let plugins_off = ["features.plugins=false".to_owned()];
        let defined = self
            .run_bounded(
                &binary,
                &listing(&plugins_off, &["mcp", "list", "--json"]),
                "codex mcp list",
            )
            .await?;
        if !defined.status.success() {
            return Err(not_effective(format!(
                "codex mcp list exited {}",
                defined.status
            )));
        }
        let defined = codex::defined_servers(&defined.stdout).map_err(not_effective)?;
        let mut config = match &nika {
            Some((name, server)) => (codex::conversation_config(&defined, name, server.clone()))
                .map_err(not_effective)?,
            None => codex::config(&defined),
        };
        let overrides = codex::overrides(&config);
        let features = self
            .run_bounded(
                &binary,
                &listing(&overrides, &["features", "list"]),
                "codex features list",
            )
            .await?;
        let kept: &[&str] = if nika.is_some() {
            &[codex::APPROVAL_FEATURE]
        } else {
            &[]
        };
        let listed = String::from_utf8_lossy(&features.stdout);
        crate::infer::tool_free::judge_features_keeping_on(&listed, kept, form)
            .map_err(|refused| not_effective(refused.to_string()))?;
        let servers = self
            .run_bounded(
                &binary,
                &listing(&overrides, &["mcp", "list", "--json"]),
                "codex mcp list",
            )
            .await?;
        match nika {
            Some((name, _)) => codex::judge_conversation(&servers.stdout, name),
            None => codex::judge_servers(&servers.stdout),
        }
        .map_err(not_effective)?;
        let catalog = match form {
            crate::infer::tool_free::Profile::Flags => None,
            crate::infer::tool_free::Profile::FlagsAndCatalog => {
                Some(self.hand_codex_catalog(&binary, &mut config).await?)
            }
        };
        Ok((
            vec![
                ("CODEX_CONFIG".to_owned(), config.to_string()),
                ("CODEX_PATH".to_owned(), binary),
            ],
            catalog,
        ))
    }

    /// The form the Codex ACP profile takes on the codex `binary` (`codex::MEASURED`): the one
    /// its `--version` minor was measured with.
    ///
    /// # Errors
    /// The probe failed, or the minor is not one a measured codex-acp release bundles: refused.
    async fn codex_form(
        &self,
        binary: &str,
    ) -> Result<crate::infer::tool_free::Profile, HarnessError> {
        use crate::authoring::acp::codex;
        let version = self
            .run_bounded(binary, &["--version".to_owned()], "codex --version")
            .await?;
        let printed = String::from_utf8_lossy(&version.stdout);
        let seen = printed.lines().find_map(crate::probe::parse_version);
        seen.and_then(codex::form_on)
            .ok_or_else(|| HarnessError::Refused {
                reason: format!(
                    "the Codex ACP profile is not effective: the codex it bundles is {}, and the \
                     profile was measured on codex-cli {} only (install a measured codex-acp \
                     release); no session was opened; no fallback",
                    seen.map_or_else(
                        || "of no version it printed".to_owned(),
                        |(major, minor)| format!("codex-cli {major}.{minor}")
                    ),
                    codex::measured_minors()
                ),
            })
    }

    /// The catalog half of the Codex ACP profile (`crate::infer::catalog`, the same judges the
    /// `codex exec` profile reads): the catalog `binary` ships, rendered under `config`, handed
    /// back with every model's tool settings neutral in a private directory, named in `config`
    /// as `model_catalog_json`, then rendered again under the whole `config` and judged in
    /// effect. Returns the directory, which holds the file.
    async fn hand_codex_catalog(
        &self,
        binary: &str,
        config: &mut serde_json::Value,
    ) -> Result<std::sync::Arc<tempfile::TempDir>, HarnessError> {
        use crate::authoring::acp::codex;
        let not_effective = |reason: String| HarnessError::Refused {
            reason: format!(
                "the Codex ACP profile is not effective: {reason}; no session was \
                 opened; no fallback"
            ),
        };
        let render = |config: &serde_json::Value, tail: &[&str]| -> Vec<String> {
            (codex::overrides(config).into_iter())
                .flat_map(|o| ["-c".to_owned(), o])
                .chain(tail.iter().map(|word| (*word).to_owned()))
                .collect()
        };
        let rendered = |output: ProbeOutput, what: &str| {
            if !output.status.success() {
                return Err(not_effective(format!("`{what}` exited {}", output.status)));
            }
            String::from_utf8(output.stdout)
                .map_err(|_| not_effective(format!("`{what}` did not answer UTF-8")))
        };
        let shipped = self
            .run_bounded_within(
                binary,
                &render(config, &["debug", "models", "--bundled"]),
                "codex debug models --bundled",
                CATALOG_OUTPUT_LIMIT,
            )
            .await?;
        let shipped = rendered(shipped, "codex debug models --bundled")?;
        let (bytes, slugs) = crate::infer::catalog::neutral(&shipped)
            .map_err(|refused| not_effective(refused.to_string()))?;
        let dir = crate::scratch::private("nika-codex-acp-", None)
            .map_err(|e| not_effective(format!("the catalog's directory: {e}")))?;
        let path = dir.path().join("model-catalog.json");
        write_private_file(&path, &bytes)
            .map_err(|e| not_effective(format!("the catalog file: {e}")))?;
        let named = path
            .to_str()
            .ok_or_else(|| not_effective("the catalog file's path is not UTF-8".to_owned()))?;
        if let Some(fields) = config.as_object_mut() {
            fields.insert("model_catalog_json".to_owned(), named.into());
        }
        let effective = self
            .run_bounded_within(
                binary,
                &render(config, &["debug", "models"]),
                "codex debug models",
                CATALOG_OUTPUT_LIMIT,
            )
            .await?;
        let effective = rendered(effective, "codex debug models")?;
        crate::infer::catalog::judge(&effective, &slugs)
            .map_err(|refused| not_effective(refused.to_string()))?;
        Ok(std::sync::Arc::new(dir))
    }

    /// Prove a registry-declared command shape after identity/version.
    /// Output is inspected only for a public help marker and is never
    /// copied into an error, log, or doctor row.
    async fn probe_command_shape(&self) -> Result<(), HarnessError> {
        let Some(probe) = &self.adapter.command_shape_probe else {
            return Ok(());
        };
        let out = self
            .run_bounded_probe(&probe.args, "command shape probe")
            .await?;
        if !out.status.success() {
            return Err(HarnessError::Unavailable {
                reason: format!(
                    "adapter `{}`: command shape `{} {}` was rejected ({})",
                    self.adapter.id,
                    self.adapter.command,
                    probe.args.join(" "),
                    out.status
                ),
            });
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stdout.contains(&probe.marker) || stderr.contains(&probe.marker) {
            return Ok(());
        }
        Err(HarnessError::Unavailable {
            reason: format!(
                "adapter `{}`: command shape `{} {}` did not identify `{}` support — \
                 refusing an ambiguous binary",
                self.adapter.id,
                self.adapter.command,
                probe.args.join(" "),
                probe.marker
            ),
        })
    }

    /// The npm-wrapper class's probe (B6): spawn the SESSION argv, send
    /// `initialize`, and judge the agent's self-report — `agentInfo.name`
    /// must be this adapter's id (identity, not assumption) and
    /// `agentInfo.version` must sit inside the pin when the row declares
    /// one. Deadlined like every probe ([`crate::probe::deadline`]: a cold npx resolve fits;
    /// a silent agent is unanswered and transient, never a hang and never an absent adapter).
    /// The child
    /// is killed before any `session/new` — an initialize answer is free of side effects by
    /// construction.
    async fn probe_handshake(&self) -> Result<serde_json::Value, HarnessError> {
        // Not a session: the probe starts in Nika's own directory, sends `initialize` alone and
        // ends the process, and codex-acp trusts a directory only at `session/new`. So the
        // Codex seat's project configuration is not judged here; every session's spawn judges
        // it (`spawn_child`), and a probe works the same from a configured project.
        self.admit(&self.adapter.command)?;
        let parent = process_parent();
        let env = compose_env(&parent, &self.adapter.passthrough_env);
        let mut cmd = tokio::process::Command::new(&self.adapter.command);
        cmd.args(&self.adapter.args)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0);
        let handshake = tokio::time::timeout(crate::probe::deadline(), handshake::roundtrip(cmd));
        let mut answered = handshake.await.map_err(|_| {
            crate::probe::unanswered(&format!(
                "adapter `{}`: the initialize handshake",
                self.adapter.id
            ))
        })??;
        Ok((answered.get_mut("result")).map_or(serde_json::Value::Null, serde_json::Value::take))
    }

    /// The judge a session's own `initialize` answer meets when this row's identity is that
    /// answer ([`HarnessAdapter::probe_via_handshake`]): the session argv is then spawned
    /// once, never a second time to ask the same question (`crate::client::StartJudge`).
    pub(crate) fn start_judge(&self) -> crate::client::StartJudge {
        let adapter = self.adapter.clone();
        crate::client::StartJudge::new(self.adapter.id.clone(), move |initialize| {
            adapter.judge_handshake(initialize).map(|_| ())
        })
    }

    /// What every session of this row is opened with: the row's id, and the judgment of its
    /// `initialize` answer when the row's identity is that answer ([`Self::start_judge`]). A
    /// row proven before the spawn is named all the same, so a reading keyed on the seat
    /// holds whatever the adapter says of itself.
    pub(crate) fn session_start(&self) -> crate::client::StartJudge {
        if self.adapter.probe_via_handshake {
            self.start_judge()
        } else {
            crate::client::StartJudge::launched(self.adapter.id.clone())
        }
    }

    /// The named profile `request` asks for, judged before any process of this seat starts,
    /// probes included (spec 01 §run · a named profile, the application's own). The seat's
    /// measured binding applies the name as a launch option, so the process runs it from its
    /// first frame ([`ProfileBinding`]). A name that is not kebab-case, a one-shot completion
    /// profile (its launch is the audited one) or a seat with no binding refuses here: the
    /// application's default never runs in its place. No profile asked, nothing launched.
    pub(crate) fn named_profile(
        &self,
        request: &HarnessRequest,
    ) -> Result<Option<NamedProfile>, HarnessError> {
        let Some(name) = request.requested_profile.as_deref() else {
            return Ok(None);
        };
        let seat = &self.adapter.id;
        if !nika_types::access::is_profile_name(name) {
            return Err(HarnessError::Selection {
                reason: format!(
                    "`run.access.profile` must name a profile in lowercase kebab-case that \
                     starts with a letter; the seat `{seat}` was not started"
                ),
                selection: None,
            });
        }
        if self.completion.is_some() {
            return Err(HarnessError::Selection {
                reason: format!(
                    "a one-shot completion on the seat `{seat}` runs its own audited launch, so \
                     `run.access.profile: {name}` cannot be applied to it; run the task as \
                     `agent:` (the seat was not started)"
                ),
                selection: None,
            });
        }
        let Some(binding) = ProfileBinding::for_seat(seat) else {
            return Err(HarnessError::Selection {
                reason: format!(
                    "the seat `{seat}` runs no named profile, so `run.access.profile: {name}` \
                     cannot be honored; a named profile runs on {} (the seat was not started)",
                    ProfileBinding::seats().join(" · ")
                ),
                selection: None,
            });
        };
        Ok(Some(NamedProfile {
            option: binding.launch_option,
            name: name.to_owned(),
        }))
    }
}

/// A named profile admitted for one launch: the seat's own launch option and the name that
/// follows it ([`SpawnedHarness::named_profile`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedProfile {
    /// The launch option of the application's ACP server (`--agent`).
    pub(crate) option: &'static str,
    /// The profile name, kebab-case, verbatim.
    pub(crate) name: String,
}

/// A call whose deadline passed before its adapter started: nothing was spawned.
fn deadline_passed() -> HarnessError {
    HarnessError::Session {
        reason: "the call deadline passed before the adapter started; nothing was spawned"
            .to_owned(),
    }
}

impl SpawnedHarness {
    /// Open one session stream and return it with the transport bound it was given. Each frame
    /// read and each write is bounded by [`crate::IDLE_TIMEOUT_SECS`], or, for a `call` (its
    /// deadline and its progress), by the call's own allowance, which its deadline re-arms. That
    /// deadline is read before the probes and again before the spawn, so a deadline spent by the
    /// identity probes and the profile proof spawns nothing, probe included.
    async fn open_stream(
        &self,
        request: HarnessRequest,
        call: Option<(Deadline, crate::authoring::acp::Progress)>,
    ) -> Result<(HarnessEventStream, std::time::Duration), HarnessError> {
        let spent = || (call.as_ref()).is_some_and(|(deadline, marks)| deadline.expired(marks));
        if spent() {
            return Err(deadline_passed());
        }
        let named = self.named_profile(&request)?;
        let (start, profile_env) = self
            .prove_against(self.config_stamp(), call.as_ref())
            .await?;
        if spent() {
            return Err(deadline_passed());
        }
        let generic = std::time::Duration::from_secs(crate::IDLE_TIMEOUT_SECS);
        let idle = (call.as_ref()).map_or(generic, |(deadline, _)| deadline.allowance());
        let mut child = self.spawn_child(&request.cwd, &profile_env, named.as_ref())?;
        let (stdout, stdin) = take_session_pipes(&mut child)?;
        // The child rides INSIDE the stream: dropping the stream, once the session completed or
        // at any point before, ends the child and its whole group — the cancel-safety
        // contract.
        let (completion, marks) = (self.completion, call.map(|(_, marks)| marks));
        let meta = self.session_meta();
        let folder = self.session_folder(&profile_env);
        let start = start.map(|start| {
            start
                .with_session_folder(folder)
                .with_named_profile(named.map(|named| (named.option, named.name)))
        });
        let session = crate::client::drive_profile(
            stdout, stdin, request, idle, completion, marks, meta, start,
        );
        Ok((hold_child(session, child), idle))
    }

    /// What is proven before any session of this seat is spawned, for a run and for an offer
    /// alike. Identity before dialect (spec §4): a version outside the pin refuses with the
    /// version named, never as a protocol confusion three frames into a session. A row whose
    /// identity IS its `initialize` self-report is judged on the session's own first answer,
    /// before `session/new`: one process, where a standalone probe spawned the same argv a
    /// first time only to ask and be killed; the judge is returned for that session. Every
    /// other row keeps its version probe. Then the Codex completion profile, proven on the
    /// exact binary: the environment that carries it is returned.
    ///
    /// The first good proof is kept for the seat's later sessions ([`Proven`]), under the
    /// Codex profile while its configuration is unchanged; a handshake row's identity is
    /// still judged on each session's own `initialize`.
    async fn prove(
        &self,
    ) -> Result<(Option<crate::client::StartJudge>, Vec<(String, String)>), HarnessError> {
        self.prove_against(self.config_stamp(), None).await
    }

    /// What the Codex profile's proof is proven against now: the configuration the adapter's
    /// environment resolves. `None` outside the Codex profile.
    fn config_stamp(&self) -> Option<crate::authoring::acp::codex::ConfigStamp> {
        let codex = (self.completion)
            .is_some_and(|one_shot| one_shot.profile == crate::authoring::acp::Profile::Codex);
        codex.then(|| {
            let parent = process_parent();
            let env = compose_env(&parent, &self.adapter.passthrough_env);
            crate::authoring::acp::codex::config_stamp(&env)
        })
    }

    /// [`Self::prove`] against the configuration stamp `now`, read before any probe: a
    /// configuration written while the proof runs is proven again by the next session. The
    /// seat's proof is held for the whole proof ([`Proven`]): one proof at a time. A `call`
    /// whose deadline passed while it waited for another session's proof, which kept nothing,
    /// runs no proof of its own: it spawns nothing, probe included.
    async fn prove_against(
        &self,
        now: Option<crate::authoring::acp::codex::ConfigStamp>,
        call: Option<&(Deadline, crate::authoring::acp::Progress)>,
    ) -> Result<(Option<crate::client::StartJudge>, Vec<(String, String)>), HarnessError> {
        let start = Some(self.session_start());
        let mut kept = self.proven.0.lock().await;
        if let Some(profile_env) = kept.as_ref().and_then(|kept| kept.serves(now.as_ref())) {
            return Ok((start, profile_env));
        }
        if call.is_some_and(|(deadline, marks)| deadline.expired(marks)) {
            return Err(deadline_passed());
        }
        if self.adapter.probe_via_handshake {
            self.probe_command_shape().await?;
        } else {
            self.probe_version().await?;
        }
        let (profile_env, catalog) = match self.completion {
            Some(one_shot) if one_shot.profile == crate::authoring::acp::Profile::Codex => {
                self.codex_profile_env(None).await?
            }
            _ => (Vec::new(), None),
        };
        let mut catalogs = kept.take().map(|kept| kept.catalogs).unwrap_or_default();
        catalogs.extend(catalog);
        *kept = Some(Kept {
            against: now,
            env: profile_env.clone(),
            catalogs,
        });
        Ok((start, profile_env))
    }

    /// Read what a session of this seat offers for `model`, without a prompt
    /// ([`crate::session_offer`]): the same proofs, spawn, `initialize` judgment and
    /// `session/new` options as a run, in a fresh scratch directory the session is rooted at
    /// and that is removed with it. `timeout` bounds the whole reading. The adapter leads its
    /// own process group, ended when this returns or is dropped, whichever profile it serves.
    ///
    /// # Errors
    ///
    /// As [`crate::session_offer`].
    pub(crate) async fn offer(
        &self,
        model: Option<&str>,
        timeout: std::time::Duration,
    ) -> Result<crate::SessionOffer, HarnessError> {
        let scratch = crate::scratch::private("nika-offer-", None).map_err(|error| {
            HarnessError::Unavailable {
                reason: format!("a session offer cannot create its scratch directory: {error}"),
            }
        })?;
        let deadline = tokio::time::Instant::now() + timeout;
        let reading = self.offer_in(scratch.path(), model, timeout);
        let outcome = tokio::time::timeout_at(deadline, reading).await.ok();
        let late = tokio::time::Instant::now() >= deadline;
        crate::offer::settle_reading(outcome, late, || {
            crate::offer::unreported(&self.adapter.id, timeout)
        })
    }

    async fn offer_in(
        &self,
        cwd: &std::path::Path,
        model: Option<&str>,
        timeout: std::time::Duration,
    ) -> Result<crate::SessionOffer, HarnessError> {
        let (start, profile_env) = self.prove().await?;
        let mut child = self.spawn_child(cwd, &profile_env, None)?;
        let (stdout, stdin) = take_session_pipes(&mut child)?;
        // Held until the offer is read or this future is dropped: the group goes with it.
        let _session = SessionGroup::of(child);
        let mut request = HarnessRequest::new(String::new(), cwd);
        if let Some(model) = model {
            request = request.with_requested_model(model);
        }
        let idle = timeout.min(std::time::Duration::from_secs(crate::IDLE_TIMEOUT_SECS));
        let (completion, meta) = (self.completion, self.session_meta());
        crate::client::read_offer(stdout, stdin, request, idle, completion, meta, start).await
    }

    /// The options this seat's sessions send with `session/new`: a one-shot's audited profile, or
    /// an agent session's own (a Claude Code session shows its thinking, whatever the role).
    pub(crate) fn session_meta(&self) -> Option<serde_json::Value> {
        match self.completion {
            Some(one_shot) => one_shot.session_meta(),
            None => crate::authoring::acp::agent_meta(&self.adapter.id),
        }
    }
}

// The Send variant is what the house consumes (the `ProviderInferDyn`
// precedent: every impl site writes the `*Dyn` form, and the kernel's
// blanket erasure builds `Arc<dyn DynAgentBackend>` from it).
impl AgentBackendDyn for SpawnedHarness {
    async fn run_agent(&self, request: HarnessRequest) -> Result<HarnessEventStream, HarnessError> {
        Ok(self.open_stream(request, None).await?.0)
    }
}

/// An authoring completion opens its stream inside the call's own deadline.
impl Door for SpawnedHarness {
    fn one_shot(&self) -> Option<OneShot> {
        self.completion
    }

    fn open(
        &self,
        request: HarnessRequest,
        deadline: Deadline,
        progress: crate::authoring::acp::Progress,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Opened, HarnessError>> + Send + '_>> {
        Box::pin(async move {
            let opened = self.open_stream(request, Some((deadline, progress)));
            let (stream, allowance) = opened.await?;
            Ok(Opened { stream, allowance })
        })
    }
}

/// The two pipes a session speaks over, taken from its freshly spawned child.
fn take_session_pipes(
    child: &mut tokio::process::Child,
) -> Result<(tokio::process::ChildStdout, tokio::process::ChildStdin), HarnessError> {
    let stdout = child.stdout.take().ok_or_else(|| HarnessError::Session {
        reason: "the child's stdout was not piped".to_owned(),
    })?;
    let stdin = child.stdin.take().ok_or_else(|| HarnessError::Session {
        reason: "the child's stdin was not piped".to_owned(),
    })?;
    Ok((stdout, stdin))
}

/// A session child that leads its own process group, ended with this value: the direct
/// child by `kill_on_drop`, and the rest of its process group by the group kill. The group
/// holds what the adapter starts unless a process moved itself to a group of its own. Every
/// session holds its child in one, so the group ends on completion, on an error, on a drop and
/// while a panic unwinds.
pub(crate) struct SessionGroup {
    _child: tokio::process::Child,
    #[cfg(unix)]
    group: Option<u32>,
}

impl SessionGroup {
    pub(crate) fn of(child: tokio::process::Child) -> Self {
        Self {
            #[cfg(unix)]
            group: child.id(),
            _child: child,
        }
    }
}

impl Drop for SessionGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        kill_probe_group(self.group);
    }
}

/// The session's stream with the child's lifetime tied to it — the child
/// handle parks inside a wrapper stream so its group ends when the session's last beat was
/// read, or when the consumer lets go before that.
fn hold_child(inner: HarnessEventStream, child: tokio::process::Child) -> HarnessEventStream {
    Box::pin(ChildStream {
        inner,
        session: Some(SessionGroup::of(child)),
    })
}

struct ChildStream {
    inner: HarnessEventStream,
    /// `None` once the session's stream ended: its group was ended then.
    session: Option<SessionGroup>,
}

impl futures_core::Stream for ChildStream {
    type Item = <HarnessEventStream as futures_core::Stream>::Item;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let next = self.inner.as_mut().poll_next(cx);
        if matches!(next, std::task::Poll::Ready(None)) {
            // The driver ended (its close, if any, was answered or timed out): nothing more
            // is read from the session, so its process group ends now, even if the consumer
            // keeps the stream. The group holds what the adapter starts, unless a process
            // moved itself to a group of its own.
            self.session = None;
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent_with_secrets() -> BTreeMap<String, String> {
        [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("TERM", "xterm"),
            ("NIKA_MISTRAL_API_KEY", "sk-nika-never"),
            ("MISTRAL_API_KEY", "sk-raw-never"),
            ("GITHUB_TOKEN", "ghp-never"),
            ("DEPLOY_SECRET", "never"),
            ("NIKA_TRACE_KEEP", "10"),
            ("NO_COLOR", "1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
    }

    #[test]
    fn the_floor_crosses_and_no_credential_shape_ever_does() {
        let env = compose_env(&parent_with_secrets(), &[]);
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(env.get("HOME").map(String::as_str), Some("/home/u"));
        // The negative half — nika's keys, raw provider keys, tokens,
        // secrets, and EVERY NIKA_* var stay on nika's side (A-3).
        for banned in [
            "NIKA_MISTRAL_API_KEY",
            "MISTRAL_API_KEY",
            "GITHUB_TOKEN",
            "DEPLOY_SECRET",
            "NIKA_TRACE_KEEP",
        ] {
            assert!(!env.contains_key(banned), "{banned} must never cross");
        }
        // Non-floor, non-passthrough plain vars do not cross either.
        assert!(!env.contains_key("NO_COLOR"));
    }

    /// #2139 · a parent with no account variable gives a seat the account its sign-in is filed
    /// under; one variable set fills the other; both set keep theirs and the user database is
    /// never asked; with no name anywhere nothing is added.
    #[test]
    fn a_parent_with_no_account_variable_takes_the_process_account() {
        // The parent's own account variables, what the user database answers, the pair the
        // child receives, and whether the database was asked.
        type Case = (
            &'static [(&'static str, &'static str)],
            Option<&'static str>,
            (Option<String>, Option<String>),
            bool,
        );
        let minimal = parent_with_secrets();
        let with = |pairs: &[(&str, &str)], account: Option<&str>| {
            let mut parent = minimal.clone();
            for (name, value) in pairs {
                parent.insert((*name).to_owned(), (*value).to_owned());
            }
            let asked = std::cell::Cell::new(false);
            let env = compose_env(
                &with_account(parent, || {
                    asked.set(true);
                    account.map(str::to_owned)
                }),
                &[],
            );
            (
                env.get("USER").cloned(),
                env.get("LOGNAME").cloned(),
                asked.get(),
            )
        };
        let both = |name: &str| (Some(name.to_owned()), Some(name.to_owned()));
        let cases: [Case; 7] = [
            (&[], Some("ada"), both("ada"), true),
            (&[("USER", "grace")], Some("ada"), both("grace"), false),
            (&[("LOGNAME", "grace")], Some("ada"), both("grace"), false),
            (
                &[("USER", "grace"), ("LOGNAME", "lin")],
                Some("ada"),
                (Some("grace".to_owned()), Some("lin".to_owned())),
                false,
            ),
            (&[("USER", "")], Some("ada"), both("ada"), true),
            (&[], None, (None, None), true),
            (&[], Some(""), (None, None), true),
        ];
        for (row, (pairs, account, (user, logname), asked)) in cases.into_iter().enumerate() {
            assert_eq!(with(pairs, account), (user, logname, asked), "case {row}");
        }
    }

    #[test]
    fn the_refuters_counterexamples_never_cross() {
        // The suffix heuristic let these through (refuted 2026-08-06):
        // AWS's canonical pair ends in `_KEY`/`_KEY_ID`, GCP's in
        // `_CREDENTIALS`, and the ambient handles match no pattern.
        let parent: BTreeMap<String, String> = [
            ("AWS_SECRET_ACCESS_KEY", "AKIA-never"),
            ("AWS_ACCESS_KEY_ID", "AKIA-id-never"),
            ("GOOGLE_APPLICATION_CREDENTIALS", "/path/to/sa.json"),
            ("DATABASE_URL", "postgres://u:p@h/db"),
            ("SSH_AUTH_SOCK", "/tmp/agent.sock"),
            ("ANTHROPIC_AUTH_TOKEN", "sk-never"),
            ("MY_PASSWORD", "hunter2"),
            ("SERVICE_PRIVATE_KEY", "-----BEGIN"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        // Even DECLARED as passthrough (the config-mistake path), none
        // may cross.
        let declared: Vec<String> = parent.keys().cloned().collect();
        let env = compose_env(&parent, &declared);
        assert!(
            env.is_empty(),
            "every authority-shaped name must stay on nika's side, got {env:?}"
        );
    }

    #[test]
    fn passthrough_crosses_plain_vars_and_refuses_credential_shapes() {
        let env = compose_env(
            &parent_with_secrets(),
            &[
                "NO_COLOR".to_owned(),
                "MISTRAL_API_KEY".to_owned(), // a config mistake — refused
                "ABSENT_VAR".to_owned(),      // absent in parent — skipped
            ],
        );
        assert_eq!(env.get("NO_COLOR").map(String::as_str), Some("1"));
        assert!(!env.contains_key("MISTRAL_API_KEY"));
        assert!(!env.contains_key("ABSENT_VAR"));
    }

    #[test]
    fn the_claude_row_gets_its_home_and_the_network_plumbing_and_nothing_else() {
        let parent: BTreeMap<String, String> = [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("CLAUDE_CONFIG_DIR", "/tmp/relocated-claude"),
            ("HTTPS_PROXY", "http://proxy.example:8080"),
            ("HTTP_PROXY", "http://proxy.example:8081"),
            ("NO_PROXY", "localhost,.example.com"),
            ("https_proxy", "http://proxy.example:8082"),
            ("http_proxy", "http://proxy.example:8083"),
            ("no_proxy", "localhost"),
            ("NODE_EXTRA_CA_CERTS", "/etc/ssl/corp-ca.pem"),
            // A provider switch, a route and a model choice stay on Nika's side: the seat
            // runs on Claude Code's own sign-in and on the model the session reports.
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("CLAUDE_CODE_USE_VERTEX", "1"),
            ("ANTHROPIC_BASE_URL", "https://gateway.example"),
            ("ANTHROPIC_MODEL", "opus"),
            ("AWS_PROFILE", "work"),
            ("ANTHROPIC_API_KEY", "sk-never"),
            ("CLAUDE_CODE_CLIENT_KEY", "/etc/ssl/client-key.pem"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let rows = crate::registry_with(&|_| None).expect("registry");
        let passthrough = |id: &str| {
            rows.iter()
                .find(|row| row.adapter.id == id)
                .map(|row| row.adapter.passthrough_env.clone())
                .expect("a shipped row")
        };
        let claude = passthrough("claude-code");
        assert_eq!(claude, CLAUDE_PASSTHROUGH.map(str::to_owned));
        let env = compose_env(&parent, &claude);
        let crossed: Vec<(&str, &str)> =
            env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            crossed,
            [
                ("CLAUDE_CONFIG_DIR", "/tmp/relocated-claude"),
                ("HOME", "/home/u"),
                ("HTTPS_PROXY", "http://proxy.example:8080"),
                ("HTTP_PROXY", "http://proxy.example:8081"),
                ("NODE_EXTRA_CA_CERTS", "/etc/ssl/corp-ca.pem"),
                ("NO_PROXY", "localhost,.example.com"),
                ("PATH", "/usr/bin"),
                ("http_proxy", "http://proxy.example:8083"),
                ("https_proxy", "http://proxy.example:8082"),
                ("no_proxy", "localhost"),
            ]
        );
        // The one-shot profile of the same program reads the same list, and no other row
        // gained a name: the Codex row still passes its home alone.
        assert_eq!(
            crate::oneshot::Cli::Claude.passthrough(),
            CLAUDE_PASSTHROUGH
        );
        assert_eq!(passthrough("codex"), ["CODEX_HOME".to_owned()]);
        let codex = compose_env(&parent, &passthrough("codex"));
        assert_eq!(
            codex.keys().map(String::as_str).collect::<Vec<_>>(),
            ["HOME", "PATH"]
        );
    }

    #[test]
    fn kimi_code_home_crosses_and_kimi_api_key_never_does() {
        let parent: BTreeMap<String, String> = [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("KIMI_CODE_HOME", "/tmp/relocated-kimi"),
            ("KIMI_API_KEY", "sk-never"),
            ("MOONSHOT_API_KEY", "sk-never-too"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let env = compose_env(
            &parent,
            &[
                "KIMI_CODE_HOME".to_owned(),
                "KIMI_API_KEY".to_owned(), // config mistake — refused
            ],
        );
        assert_eq!(
            env.get("KIMI_CODE_HOME").map(String::as_str),
            Some("/tmp/relocated-kimi")
        );
        assert!(!env.contains_key("KIMI_API_KEY"));
        assert!(!env.contains_key("MOONSHOT_API_KEY"));
    }

    #[tokio::test]
    async fn kimi_code_shape_probe_rejects_legacy_flag_cli_and_accepts_subcommand_cli() {
        let dir = std::env::temp_dir().join(format!("nika-kimi-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let script = dir.join("fake-kimi.py");
        std::fs::write(
            &script,
            r#"import sys
mode, args = sys.argv[1], sys.argv[2:]
if args == ["--version"]:
    print("0.37.2")
elif mode == "legacy" and args == ["--acp"]:
    sys.exit(0)
elif mode == "real" and args == ["acp", "--help"]:
    print("Run kimi-code as an Agent Client Protocol (ACP) server over stdio.")
elif mode == "ambiguous" and args == ["acp", "--help"]:
    print("Usage: kimi [OPTIONS] [PROMPT]")
else:
    print("unknown command", file=sys.stderr)
    sys.exit(2)
"#,
        )
        .expect("script");
        let path = script.to_string_lossy().into_owned();

        let legacy_flag = tokio::process::Command::new("python3")
            .args([&path, "legacy", "--acp"])
            .status()
            .await
            .expect("legacy fixture runs");
        assert!(
            legacy_flag.success(),
            "the fixture really supports `kimi --acp`"
        );

        let adapter = |mode: &str| {
            HarnessAdapter::new("kimi-code", "python3")
                .expect("id is no class token")
                .with_args(vec![path.clone(), mode.to_owned(), "acp".to_owned()])
                .with_version_args(vec![path.clone(), mode.to_owned(), "--version".to_owned()])
                .with_version_pin(crate::probe::VersionPin::new((0, 37), 0))
                .with_command_shape_probe(
                    vec![
                        path.clone(),
                        mode.to_owned(),
                        "acp".to_owned(),
                        "--help".to_owned(),
                    ],
                    "Agent Client Protocol",
                )
        };

        let seen = SpawnedHarness::new(adapter("real"))
            .probe_version()
            .await
            .expect("the Kimi Code subcommand shape is accepted");
        assert_eq!(seen, Some((0, 37)));

        let ambiguous = SpawnedHarness::new(adapter("ambiguous"))
            .probe_version()
            .await
            .expect_err("a successful generic help page proves no ACP dialect");
        assert!(
            ambiguous.to_string().contains("did not identify"),
            "{ambiguous}"
        );

        let err = SpawnedHarness::new(adapter("legacy"))
            .probe_version()
            .await
            .expect_err("legacy kimi-cli has only the flag, never the subcommand");
        let msg = err.to_string();
        assert!(msg.contains("kimi-code"), "{msg}");
        assert!(msg.contains("command shape"), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_capture_never_retains_past_its_combined_limit() {
        let mut bytes = Vec::new();
        let mut retained = 0;
        let exact = vec![b'x'; PROBE_OUTPUT_LIMIT];
        retain_probe_chunk(&mut bytes, &exact, &mut retained, PROBE_OUTPUT_LIMIT)
            .expect("the exact cap fits");
        let error = retain_probe_chunk(&mut bytes, b"x", &mut retained, PROBE_OUTPUT_LIMIT);
        assert!(matches!(error, Err(ProbeReadError::Overflow)));
        assert_eq!(bytes.len(), PROBE_OUTPUT_LIMIT);
        assert_eq!(retained, PROBE_OUTPUT_LIMIT);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kimi_shape_probe_caps_infinite_output_and_reaps_the_child() {
        let dir =
            std::env::temp_dir().join(format!("nika-kimi-oversize-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("fixture directory");
        let script = dir.join("infinite-kimi.py");
        let pid_file = dir.join("pid");
        std::fs::write(
            &script,
            r#"import os, sys
pid_file, args = sys.argv[1], sys.argv[2:]
if args == ["--version"]:
    print("0.37.2")
elif args == ["acp", "--help"]:
    with open(pid_file, "w") as handle:
        handle.write(str(os.getpid()))
    while True:
        os.write(sys.stdout.fileno(), b"x" * 4096)
        os.write(sys.stderr.fileno(), b"y" * 4096)
else:
    sys.exit(2)
"#,
        )
        .expect("fixture script");
        let script = script.to_string_lossy().into_owned();
        let pid_file_arg = pid_file.to_string_lossy().into_owned();
        let adapter = HarnessAdapter::new("kimi-code", "python3")
            .expect("id is no class token")
            .with_version_args(vec![
                script.clone(),
                pid_file_arg.clone(),
                "--version".to_owned(),
            ])
            .with_version_pin(crate::probe::VersionPin::new((0, 37), 0))
            .with_command_shape_probe(
                vec![script, pid_file_arg, "acp".to_owned(), "--help".to_owned()],
                "Agent Client Protocol",
            );

        let error = SpawnedHarness::new(adapter)
            .probe_version()
            .await
            .expect_err("infinite public help must refuse at the byte cap");
        let message = error.to_string();
        assert!(message.contains("output exceeded"), "{message}");
        assert!(
            message.contains(&format!("{PROBE_OUTPUT_LIMIT}-byte")),
            "{message}"
        );
        let pid = std::fs::read_to_string(&pid_file).expect("fixture published its pid");
        let alive = tokio::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .expect("the process liveness probe runs");
        assert!(!alive.success(), "the overflowing probe child was reaped");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_adapter_id_never_shadows_a_class_token() {
        for token in ["local", "api", "harness", "oauth", "mock"] {
            let err = HarnessAdapter::new(token, "/bin/true")
                .expect_err("a class-token id must refuse (R-5d)");
            assert!(err.to_string().contains(token), "{err}");
        }
        let ok = HarnessAdapter::new("codex-acp", "codex-acp").expect("a real id constructs");
        assert_eq!(ok.id, "codex-acp");
    }

    #[test]
    fn an_absent_binary_is_unavailable_with_the_adapter_named() {
        let adapter =
            HarnessAdapter::new("ghost", "/nonexistent/ghost-bin-2026").expect("id is fine");
        let spawned = SpawnedHarness::new(adapter);
        let err =
            (spawned.spawn_child(&std::env::temp_dir(), &[], None)).expect_err("no such binary");
        let HarnessError::Unavailable { reason } = &err else {
            panic!("an absent binary is Unavailable, got {err:?}");
        };
        assert!(reason.contains("ghost"), "{reason}");
    }

    /// The handshake probe (the npm-wrapper class): a fake agent answers
    /// initialize with its `agentInfo` self-report — judged by name AND
    /// version, never trusted from the argv alone.
    fn handshake_agent(
        dir: &std::path::Path,
        id: &str,
        reports: &str,
        version: &str,
    ) -> HarnessAdapter {
        // The answered name may carry a scope or spaces; the script's file name never does.
        let slug: String = reports
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let script = dir.join(format!("agent-{slug}.py"));
        std::fs::write(
            &script,
            format!(
                r#"import json, sys
line = sys.stdin.readline()
req = json.loads(line)
assert req["method"] == "initialize"
print(json.dumps({{"jsonrpc":"2.0","id":req["id"],"result":{{"protocolVersion":1,"agentInfo":{{"name":"{reports}","version":"{version}"}}}}}}))
sys.stdout.flush()
"#
            ),
        )
        .expect("script");
        let path = script.to_string_lossy().into_owned();
        HarnessAdapter::new(id, "python3")
            .expect("id is fine")
            .with_args(vec![path])
            .with_handshake_probe()
            .with_version_pin(crate::probe::VersionPin::new((0, 16), 0))
    }

    /// An npm-style wrapper forks the real adapter as a grandchild and
    /// answers initialize itself: after the probe, the grandchild is gone
    /// too (the whole process group ends with the probe) — measured
    /// 2026-09-22 as ~1.7 orphaned `codex-acp` per second before this.
    #[tokio::test]
    async fn a_probe_takes_the_wrappers_grandchild_with_it() {
        let dir = std::env::temp_dir().join(format!("nika-hs-group-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let pid_file = dir.join("grandchild.pid");
        let script = dir.join("wrapper.py");
        std::fs::write(
            &script,
            format!(
                r#"import json, subprocess, sys
kid = subprocess.Popen(["sleep", "600"])
open({pid_file:?}, "w").write(str(kid.pid))
line = sys.stdin.readline()
req = json.loads(line)
print(json.dumps({{"jsonrpc":"2.0","id":req["id"],"result":{{"protocolVersion":1,"agentInfo":{{"name":"codex-acp","version":"0.16.2"}}}}}}))
sys.stdout.flush()
kid.wait()
"#,
                pid_file = pid_file.to_string_lossy()
            ),
        )
        .expect("script");
        let adapter = HarnessAdapter::new("codex-acp", "python3")
            .expect("id is fine")
            .with_args(vec![script.to_string_lossy().into_owned()])
            .with_handshake_probe()
            .with_version_pin(crate::probe::VersionPin::new((0, 16), 0));
        let seen = SpawnedHarness::new(adapter)
            .probe_version()
            .await
            .expect("the wrapper answers");
        assert_eq!(seen, Some((0, 16)));
        let pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("the wrapper wrote its grandchild's pid")
            .trim()
            .parse()
            .expect("a pid");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let grandchild = rustix::process::Pid::from_raw(pid).expect("a positive pid");
        assert!(
            rustix::process::test_kill_process(grandchild).is_err(),
            "the grandchild `sleep 600` (pid {pid}) outlived the probe"
        );
    }

    #[tokio::test]
    async fn the_handshake_probe_judges_the_agents_own_report() {
        let dir = std::env::temp_dir().join(format!("nika-hs-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        // In-pin + right name → detected with the version read.
        let ok = SpawnedHarness::new(handshake_agent(&dir, "codex-acp", "codex-acp", "0.16.2"));
        assert_eq!(ok.probe_version().await.expect("in pin"), Some((0, 16)));
        // Out-of-pin → refused with both sides named.
        let old = SpawnedHarness::new(handshake_agent(&dir, "codex-acp", "codex-acp", "0.9.0"));
        let err = old.probe_version().await.expect_err("below the floor");
        assert!(err.to_string().contains("0.9"), "{err}");
        // A DIFFERENT name answering → not the adapter it claims to be.
        let impostor = SpawnedHarness::new(handshake_agent(
            &dir,
            "claude-agent-acp",
            "qwen-code",
            "0.21.0",
        ));
        let err = impostor
            .probe_version()
            .await
            .expect_err("the impostor refuses");
        assert!(err.to_string().contains("qwen-code"), "{err}");
        // The npm adapter answers its SCOPED package name: that IS the adapter (measured
        // 2026-09-22: `@zed-industries/claude-agent-acp@0.23.1` had refused every session).
        let scoped = SpawnedHarness::new(handshake_agent(
            &dir,
            "claude-agent-acp",
            "@agentclientprotocol/claude-agent-acp",
            "0.81.0",
        ));
        assert_eq!(
            scoped
                .probe_version()
                .await
                .expect("the scoped name is the adapter"),
            Some((0, 81))
        );
        // A declared identity that shares nothing with the id (Kimi answers `Kimi Code CLI`).
        let declared = SpawnedHarness::new(
            handshake_agent(&dir, "kimi-code", "Kimi Code CLI", "2.0.2")
                .with_identities(vec!["Kimi Code CLI".to_owned()])
                .with_version_pin(crate::probe::VersionPin::new((2, 0), 2)),
        );
        assert_eq!(
            declared.probe_version().await.expect("a declared identity"),
            Some((2, 0))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_answered_name_is_judged_by_id_identity_scope_or_command_never_by_guess() {
        let row = HarnessAdapter::new("claude-code", "claude-agent-acp")
            .expect("row")
            .with_identities(vec!["Claude Agent".to_owned()]);
        assert!(row.answers_as("claude-code"));
        assert!(row.answers_as("claude-agent-acp"));
        assert!(row.answers_as("@agentclientprotocol/claude-agent-acp"));
        assert!(row.answers_as("@zed-industries/claude-agent-acp"));
        assert!(row.answers_as("claude agent"), "case never decides");
        assert!(!row.answers_as("qwen-code"));
        assert!(!row.answers_as("@agentclientprotocol/codex-acp"));
        assert!(!row.answers_as(""));
        let pathed = HarnessAdapter::new("codex", "/opt/bin/codex-acp").expect("row");
        assert!(pathed.answers_as("@agentclientprotocol/codex-acp"));
        assert!(pathed.answers_as("codex-acp"));
        assert!(
            pathed.answers_as("Codex"),
            "a title equal to the id, whatever the case, is the adapter"
        );
        assert!(
            !pathed.answers_as("Codex CLI"),
            "a title beyond the id needs a declaration"
        );
        let kimi = HarnessAdapter::new("kimi-code", "kimi")
            .expect("row")
            .with_identities(vec!["Kimi Code CLI".to_owned()]);
        assert!(kimi.answers_as("Kimi Code CLI"));
        assert!(
            kimi.answers_as("kimi"),
            "the command's own basename is an identity (an npm bin answers its bin name)"
        );
        assert!(
            !kimi.answers_as("kimi-legacy"),
            "a name beyond the row needs a declaration"
        );
    }
}

/// A persistent conversation on the spawned adapter (`crate::conversation`).
mod conversation;

/// The `initialize` handshake of a wrapper-class adapter: the standalone probe's transport
/// and the judgment a session's own first answer meets.
mod handshake;

#[cfg(test)]
mod completion_tests;

/// A session offer read from a spawned adapter: no prompt, and its process group ended.
#[cfg(test)]
mod offer_tests;

#[cfg(test)]
#[cfg(unix)]
mod codex_profile_tests;

#[cfg(test)]
#[cfg(unix)]
mod hosts_tests;

/// The Codex seat's project configuration preflight and its sessions' environment.
#[cfg(test)]
#[cfg(unix)]
mod codex_seat_tests;

/// The probe deadline: unanswered is transient, unstartable is final.
#[cfg(test)]
#[cfg(unix)]
mod deadline_tests;

/// Every session's process group, ended however the session ends.
#[cfg(test)]
#[cfg(unix)]
mod session_group_tests;

/// The Antigravity row's session folder, read after the turns of a task that declares `images:`.
#[cfg(test)]
#[cfg(unix)]
mod antigravity_folder_tests;
/// The Antigravity row's image requests, and the image read from its folder that names one.
#[cfg(test)]
#[cfg(unix)]
mod antigravity_request_tests;
/// The Antigravity row started as a process: its sessions know the row they run.
#[cfg(test)]
#[cfg(unix)]
mod antigravity_seat_tests;
/// A named profile on a real process: the Antigravity row's `--agent` launch, and every
/// refusal before any process of the seat starts.
#[cfg(test)]
#[cfg(unix)]
mod named_profile_tests;
