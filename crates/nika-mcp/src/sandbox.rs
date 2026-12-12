// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The MCP spawn confinement — the SAME OS sandbox the `exec` verb rides
//! (spec 01 §permits · ADR-095 Layer 6), never a bespoke second sandbox.
//!
//! The threat model: a configured MCP server IS arbitrary code execution
//! with the operator's full privileges — the same class as the `exec`
//! verb's child, reached by a supply chain the operator vetted only at pin
//! time (the anti-rug-pull pins vet the tool DEFINITIONS, not the server
//! binary's behavior). So the spawn is confined by construction, through
//! the one `CommandSandbox` seam the exec path uses:
//!
//! - **Backend** — [`platform_sandbox`] delegates to the ONE selection
//!   (`nika_runtime::sandbox_select` · #888 — the exec composition root and
//!   this spawn path ride the same decision): Seatbelt on macOS, bwrap on
//!   Linux, the deliberate loud
//!   [`NoopSandbox`](nika_kernel::command_sandbox::NoopSandbox)
//!   elsewhere (named by the note on every connect — never silent).
//! - **Policy** — the ONE knob the exec composition reads (`NIKA_SANDBOX`
//!   · #889), judged before any process starts (`admit_spawn`). A server
//!   always runs inside a boundary, so it is judged as an `exec:` child
//!   under `permits:`: with no backend, `auto` (the default) and `require`
//!   refuse it (NIKA-1710) and only the explicit `off` waiver starts it
//!   unconfined, named on every connect; a mistyped knob refuses every
//!   spawn (NIKA-1711).
//! - **Filesystem** — [`McpServerConfig::sandbox_spec`] anchors the
//!   boundary at the project dir (the same boundary the exec sandbox
//!   computes for the run root): read + write confined to the project tree,
//!   so the server gets NO write outside it by default. It denies the
//!   project file, the `.nika` folder and the MCP state files in it: on
//!   macOS none of these files can be written, created, removed or renamed,
//!   and the `.nika` folder can be neither created, removed nor renamed; on
//!   Linux each of these files that exists when the server starts is
//!   read-only and an existing `.nika` folder stays in place. A project
//!   folder that holds the operator's `~/.nika`, at any of its places, or
//!   sits inside it starts no server (`refuse_home_root`, NIKA-MCP-005).
//! - **Network** — the registry's per-server `network` field maps onto the
//!   kernel's [`NetPolicy`] tri-state verbatim: ABSENT is
//!   [`NetPolicy::Deny`] (a local MCP server needs no network — fail-closed),
//!   `"allow"` is the explicit escape hatch, and `{ "allowlist": [hosts…] }`
//!   is the host-granular arm, enforced as the exec arm enforces it: the
//!   spawn starts a loopback egress proxy that serves exactly those hosts,
//!   the jail's outbound fence admits only its port, and the child gets
//!   the proxy env contract. A client that ignores the proxy env reaches
//!   nothing on macOS; on Linux the namespace is shared, so the proxy
//!   holds the boundary only for clients that use it (the exec posture).
//! - **Environment** — the child gets a SCRUBBED environment: the spawn
//!   site `env_clear`s every ambient value (provider API keys, session
//!   tokens, the dangerous-floor injection vectors) and re-admits
//!   ONLY the curated runner floor. MCP config values pass
//!   explicitly (argv), never via ambient env inheritance.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use nika_kernel::command_sandbox::CommandSandbox;
use nika_kernel::process::{NetPolicy, SandboxSpec};
use nika_runtime::guard_ledger::GuardHome;
use nika_runtime::sandbox_select::{SandboxPolicy, SandboxVerdict, mcp_server_verdict};

use crate::client::McpServerConfig;
use crate::pin::PinError;

/// The OS command sandbox for this platform — delegates to the ONE
/// selection every composition root rides
/// ([`nika_runtime::sandbox_select::select_command_sandbox`] · ADR-095
/// Layer 6 · #888 — the twin selector that used to live here retired):
/// macOS rides Seatbelt, Linux rides bubblewrap, anything else is the
/// deliberate [`NoopSandbox`](nika_kernel::command_sandbox::NoopSandbox) —
/// loud via the connect note ([`StdioMcpClient::sandbox_note`](crate::client::StdioMcpClient::sandbox_note)),
/// never the silent default. Kept as the crate's stable API spelling over
/// the shared decision (the record's `into_sandbox`, verbatim).
#[must_use]
pub fn platform_sandbox() -> Arc<dyn CommandSandbox> {
    nika_runtime::sandbox_select::select_command_sandbox().into_sandbox()
}

/// The policy gate of one spawn, BEFORE any process starts: the backend
/// confines the server, or the operator waived confinement
/// (`NIKA_SANDBOX=off`) on a host with none; otherwise the typed NIKA-1710
/// refusal ([`mcp_server_verdict`] · the exec composition's judge). The
/// `noop` id is the one unconfined backend (`SandboxDecision::is_confined`).
pub(crate) fn admit_spawn(
    server: &str,
    backend: &str,
    policy: SandboxPolicy,
) -> Result<(), PinError> {
    match mcp_server_verdict(policy, backend != "noop") {
        SandboxVerdict::Confined | SandboxVerdict::Waived => Ok(()),
        // A server always carries its boundary, so the permit-less
        // best-effort cell is never reached: refused if it ever were.
        SandboxVerdict::Refused | SandboxVerdict::PermitlessBestEffort => {
            Err(PinError::SandboxRequired {
                server: server.to_owned(),
                policy,
            })
        }
    }
}

/// The state folder of every project root the engine keeps a state record for, and the engine's
/// own folder: a stdio server's jail leaves each one out (spec 10 §The state folder). None
/// without a home.
///
/// # Errors
///
/// [`PinError::Sandbox`] when those roots cannot be listed whole: a root left out would be a
/// state folder left in reach, so no server starts.
pub(crate) fn recorded_state_folders(
    server: &str,
    home: Option<&GuardHome>,
) -> Result<Vec<String>, PinError> {
    let Some(home) = home else {
        return Ok(Vec::new());
    };
    let roots = home
        .state_write_roots()
        .map_err(|error| PinError::Sandbox {
            server: server.to_owned(),
            why: format!(
                "the state folders a jail leaves out cannot be listed: {} · fix the record, then \
             start it again",
                home.said(&error)
            ),
        })?;
    let mut out: Vec<String> = (roots.iter())
        .map(|root| root.join(".nika/state").display().to_string())
        .collect();
    out.push(home.engine_folder().display().to_string());
    Ok(out)
}

/// The connect's refusal of a server whose boundary would reach the engine's
/// own folder in the operator's `home` (NIKA-MCP-005), before any process
/// starts: a stdio server writes anywhere under its project folder, and no
/// server writes `~/.nika`. The canonical `project_dir` is refused when it
/// holds `~/.nika`, at any of its places ([`GuardHome::engine_places`]: the
/// home or a folder above it, the folder a link at `~/.nika` names or one
/// above that), is it, or sits inside it, compared in any letter case. A
/// `~/.nika` whose places cannot be told (a link that leads through a further
/// link) refuses every server. `None` (the home is not known) refuses nothing
/// here.
///
/// # Errors
///
/// [`PinError::Sandbox`] when the project folder reaches `~/.nika`, or the
/// places of `~/.nika` cannot be told.
pub(crate) fn refuse_home_root(
    server: &str,
    project_dir: &Path,
    home: Option<&GuardHome>,
) -> Result<(), PinError> {
    let Some(home) = home else {
        return Ok(());
    };
    let root = anchor(project_dir).to_lowercase();
    let root = Path::new(&root);
    let places = home.engine_places().map_err(|error| PinError::Sandbox {
        server: server.to_owned(),
        why: format!(
            "its project folder cannot be judged against `~/.nika`, the engine's own folder in \
             the home: {} · fix `~/.nika`, then start it again",
            home.said(&error)
        ),
    })?;
    let reaches = places.iter().any(|engine| {
        let engine = lexically_normalize(engine).to_lowercase();
        let engine = Path::new(&engine);
        engine.starts_with(root) || root.starts_with(engine)
    });
    if !reaches {
        return Ok(());
    }
    Err(PinError::Sandbox {
        server: server.to_owned(),
        why: "its project folder holds `~/.nika`, the engine's own folder in the home, or sits \
              inside it, so its boundary would reach a folder no server writes · start it from \
              a project folder that leaves `~/.nika` out"
            .to_owned(),
    })
}

/// The one-line sandbox mode note printed on every connect/verify —
/// `sandboxed (seatbelt · net deny)` style. The allowlist arm names its
/// enforcement: the declared hosts, through the loopback egress proxy the
/// spawn starts. A `noop` backend starts a server only under the explicit
/// `NIKA_SANDBOX=off` waiver ([`admit_spawn`]) and the note SCREAMS it,
/// naming the waiver — "unconfined" is always a visible decision, never an
/// accident.
pub(crate) fn sandbox_note(backend: &str, net: &NetPolicy) -> String {
    let net_text = match net {
        NetPolicy::Deny => "net deny".to_owned(),
        NetPolicy::Allow => "net allow".to_owned(),
        NetPolicy::Allowlist(list) => format!(
            "net allowlist ({} host(s) · through a loopback egress proxy)",
            list.hosts.len()
        ),
        // The #[non_exhaustive] law: a future arm fails CLOSED — the note
        // names the deny, never claims a grant the backend did not make.
        _ => "net deny (unrecognized arm — fail-closed)".to_owned(),
    };
    if backend == "noop" {
        format!(
            "UNSANDBOXED (no seatbelt/landlock on this host — the server runs unconfined under \
             the {}=off waiver · {net_text})",
            SandboxPolicy::ENV_VAR
        )
    } else {
        format!("sandboxed ({backend} · {net_text})")
    }
}

impl McpServerConfig {
    /// The OS-confinement boundary for this server, anchored at
    /// `project_dir` — the project boundary the exec sandbox computes for
    /// the run root: read + write confined to the project tree (NO write
    /// outside it by default), the project file, the `.nika` folder and the
    /// MCP state files in it denied (held per OS as the module doc says),
    /// network from the registry `network` field ([`NetPolicy::Deny`] unless
    /// the operator opted in — fail-closed).
    #[must_use]
    pub fn sandbox_spec(&self, project_dir: &Path) -> SandboxSpec {
        let mut spec = SandboxSpec::new();
        let root = anchor(project_dir);
        spec.fs_read = vec![format!("{root}/**")];
        spec.fs_write = vec![format!("{root}/**")];
        spec.fs_write_denied = nika_exec_runner::sandbox_spec::read_only_project_paths(&root);
        // The project's state folder stays out of the server's reach (spec 10 §The state folder);
        // a boundary that reaches the engine's own folder is refused before any spawn.
        spec.fs_denied = nika_exec_runner::sandbox_spec::denied_folders(Path::new(&root), None);
        spec.net = self.network.clone();
        spec
    }

    /// Whether this server runs over stdio with no network grant: its
    /// registry `network` arm is absent ([`NetPolicy::Deny`]). Spawned by a
    /// connector that jails it offline, such a server is the engine's
    /// **local** one (spec 02 §The cost of an MCP call); a server that can
    /// reach the network, an allowlist included, never is.
    pub(crate) fn stdio_without_network(&self) -> bool {
        self.command.is_some() && self.url.is_none() && matches!(self.network, NetPolicy::Deny)
    }
}

/// The confinement backends whose network deny leaves a server no network
/// at all, loopback included: bubblewrap's `--unshare-all` (the `landlock`
/// backend) drops the network namespace. The seatbelt is not one: its deny
/// keeps `localhost:*` reachable, so a server it confines could reach the
/// network through a local proxy or tunnel, and on macOS no server reads
/// local until a seatbelt mode with no loopback exists for MCP servers. A
/// backend not named here never jails offline, and neither does one injected
/// through `StdioConnector::with_sandbox`, whatever it calls itself: only the
/// engine's own selection is trusted to.
pub(crate) const OFFLINE_JAIL_BACKENDS: &[&str] = &["landlock"];

/// Anchor the boundary at an ABSOLUTE, canonical project path — the sandbox
/// launchers speak absolute subpaths only (their grant validation is
/// fail-closed on a relative grant). Canonicalization resolves the macOS
/// `/var` → `/private/var` aliasing so the grant matches the profile
/// preamble's view of scratch dirs; a not-yet-existing dir falls back to the
/// lexical absolutize (the same semantics the runtime's permits derivation
/// pins), and a relative dir with a vanished cwd degrades to the relative
/// form the launcher REFUSES — never a widened grant.
fn anchor(dir: &Path) -> String {
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(dir),
            Err(_) => return lexically_normalize(dir),
        }
    };
    let canonical = std::fs::canonicalize(&abs).unwrap_or(abs); // seam-bypass-ok: L4 spawn-site path math — canonicalizing the sandbox anchor (the load_server_configs precedent)
    lexically_normalize(&canonical)
}

/// Textual `.`/`..` fold (the `nika-cap` `fit::lexically_normalize`
/// semantics, restated here so this crate stays a leaf consumer — the same
/// restatement the runtime's derivation carries: no symlink walk, the jail's
/// own canonicalization owns the existing part).
fn lexically_normalize(path: &Path) -> String {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().into_owned()
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_methods
)] // disallowed_methods: tests read HOME/vars to build probe paths — no SecretStore in a test
mod tests {
    use nika_kernel::process::{DANGEROUS_ENV_VARS, RUNNER_FLOOR_ENV_VARS as PASSTHROUGH_ENV_VARS};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use nika_kernel::command_sandbox::{CommandSandboxError, NoopSandbox};
    use nika_kernel::process::{EgressAllowlist, ShellCommand};
    use nika_runtime::sandbox_select::{SandboxPolicy, SandboxRefusal, parse_policy_env};

    use super::*;
    use crate::client::{StdioMcpClient, ToolsListDyn};
    use crate::pin::PinError;
    use crate::session::{McpConnectDyn, StdioConnector};

    /// The shell's own bookkeeping vars — set by `sh` itself at startup,
    /// never inherited (carved out of the scrub assertion).
    const SH_OWN: &[&str] = &["PWD", "SHLVL", "_", "OLDPWD"];

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nika-mcp-sbx-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("tmp dir");
        dir
    }

    /// The mock MCP server: dumps its env + argv (the scrub/confinement
    /// witnesses), then speaks the handshake + one `tools/list` reply.
    const MOCK_SCRIPT: &str = r#"#!/bin/sh
# $1 = the dump dir (inside the project boundary).
printenv > "$1/env.txt"
printf '%s\n' "$@" > "$1/argv.txt"
read -r _init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"mock","version":"0.0.0"}}}'
read -r _notif
read -r _list
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}}'
"#;

    /// Write the mock server into `dir` and return the config spawning it.
    fn mock_server(dir: &Path) -> McpServerConfig {
        let script = dir.join("mock-mcp.sh");
        std::fs::write(&script, MOCK_SCRIPT).expect("write mock server");
        McpServerConfig::stdio(
            "mock",
            "/bin/sh",
            vec![
                script.to_string_lossy().into_owned(),
                dir.to_string_lossy().into_owned(),
            ],
        )
    }

    /// The confinement seam double: records the spec it was asked to enforce
    /// and marks the confined argv — proving WHICH command the spawn ran.
    #[derive(Default)]
    struct RecordingSandbox {
        spec: Mutex<Option<SandboxSpec>>,
    }

    impl CommandSandbox for RecordingSandbox {
        fn confine(
            &self,
            spec: &SandboxSpec,
            mut command: ShellCommand,
        ) -> Result<ShellCommand, CommandSandboxError> {
            *self.spec.lock().expect("lock") = Some(spec.clone());
            // Trailing position: a leading marker would be parsed as an
            // option by an interpreter command (`sh --marker …`).
            command.args.push("--sbx-confined".to_owned());
            Ok(command)
        }

        fn backend(&self) -> &'static str {
            "recording"
        }
    }

    /// A backend that always refuses — the fail-closed witness.
    struct RefusingSandbox;

    impl CommandSandbox for RefusingSandbox {
        fn confine(
            &self,
            _spec: &SandboxSpec,
            _command: ShellCommand,
        ) -> Result<ShellCommand, CommandSandboxError> {
            Err(CommandSandboxError::Unavailable {
                reason: "test: no mechanism on this host".to_owned(),
            })
        }

        fn backend(&self) -> &'static str {
            "refusing"
        }
    }

    /// A backend that only names itself: what a connector reads off it.
    struct Named(&'static str);

    impl CommandSandbox for Named {
        fn confine(
            &self,
            _spec: &SandboxSpec,
            command: ShellCommand,
        ) -> Result<ShellCommand, CommandSandboxError> {
            Ok(command)
        }

        fn backend(&self) -> &'static str {
            self.0
        }
    }

    /// Only a backend the engine selected whose network deny leaves no
    /// network at all jails a server offline (spec 02: a server that can
    /// reach the network is never local): bubblewrap (`landlock`), never the
    /// seatbelt, which keeps loopback, nor `noop` or a backend the engine
    /// does not know. An injected backend is never trusted, whatever it calls
    /// itself, and a mistyped policy, which starts no server, jails none.
    #[test]
    fn only_a_selected_backend_with_no_network_at_all_jails_offline() {
        let dir = tmp("offline-jail");
        for (backend, offline) in [
            ("landlock", true),
            ("seatbelt", false),
            ("noop", false),
            ("recording", false),
            ("unsupported", false),
        ] {
            let selected = StdioConnector::new(dir.clone())
                .with_selected_sandbox(Arc::new(Named(backend)))
                .with_sandbox_policy(SandboxPolicy::Auto);
            assert_eq!(selected.jails_offline(), offline, "{backend}");
            let injected = StdioConnector::new(dir.clone())
                .with_sandbox(Arc::new(Named(backend)))
                .with_sandbox_policy(SandboxPolicy::Auto);
            assert!(!injected.jails_offline(), "injected {backend}");
        }
        let mistyped = StdioConnector::new(dir.clone())
            .with_selected_sandbox(Arc::new(Named("landlock")))
            .with_policy_read(parse_policy_env(Some("requrie")));
        assert!(
            !mistyped.jails_offline(),
            "a mistyped policy starts nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The derivation matrix (the mission's spec-derivation test): deny is
    /// the default, `allow` is the opt-in, the allowlist arm carries the
    /// declared set verbatim with the proxy port RESERVED — and every arm
    /// anchors read + write at the project boundary.
    #[test]
    fn the_spec_derivation_matrix_per_server_config() {
        let root = Path::new("/data/proj");
        let cfg = McpServerConfig::stdio("a", "x", Vec::new());
        let spec = cfg.sandbox_spec(root);
        assert_eq!(spec.net, NetPolicy::Deny, "no network field = fail-closed");
        assert_eq!(spec.fs_read, vec!["/data/proj/**".to_owned()]);
        assert_eq!(spec.fs_write, vec!["/data/proj/**".to_owned()]);
        assert_eq!(
            spec.fs_write_denied,
            vec![
                "/data/proj/nika.yaml".to_owned(),
                "/data/proj/.nika".to_owned(),
                "/data/proj/.nika/mcp_servers.json".to_owned(),
                "/data/proj/.nika/mcp_pins.json".to_owned(),
            ],
            "the project file and the MCP state files stay read-only"
        );

        let cfg = cfg.with_network(NetPolicy::Allow);
        assert_eq!(cfg.sandbox_spec(root).net, NetPolicy::Allow, "the opt-in");

        let hosts = vec!["api.example.com".to_owned(), "*.github.com".to_owned()];
        let cfg = cfg.with_network(NetPolicy::Allowlist(EgressAllowlist::new(hosts.clone())));
        let spec = cfg.sandbox_spec(root);
        assert_eq!(
            spec.net,
            NetPolicy::Allowlist(EgressAllowlist::new(hosts)),
            "the declared set, verbatim"
        );
        let NetPolicy::Allowlist(list) = &spec.net else {
            panic!("allowlist arm");
        };
        assert!(
            list.proxy_port.is_none(),
            "the proxy port stays RESERVED until the egress proxy lands"
        );
    }

    #[test]
    fn a_relative_project_dir_anchors_at_the_cwd() {
        let cwd = std::env::current_dir().expect("cwd");
        let spec = McpServerConfig::stdio("a", "x", Vec::new()).sandbox_spec(Path::new("rel/proj"));
        let expected = lexically_normalize(&cwd.join("rel/proj"));
        assert_eq!(spec.fs_read, vec![format!("{expected}/**")]);
        assert_eq!(spec.fs_write, vec![format!("{expected}/**")]);
        assert_eq!(spec.fs_write_denied, project_files(&expected));
    }

    /// The paths under `root` a server never writes, restated from the
    /// contract.
    fn project_files(root: &str) -> Vec<String> {
        [
            "nika.yaml",
            ".nika",
            ".nika/mcp_servers.json",
            ".nika/mcp_pins.json",
        ]
        .iter()
        .map(|name| format!("{root}/{name}"))
        .collect()
    }

    /// The spawn goes through the seam with the DERIVED boundary, and the
    /// CONFINED command (not the original) is what actually runs.
    #[cfg(unix)]
    #[test]
    fn the_spawn_rides_the_confined_command_with_the_derived_spec() {
        let dir = tmp("seam");
        let cfg = mock_server(&dir);
        let rec = Arc::new(RecordingSandbox::default());
        let client = StdioMcpClient::new(&cfg)
            .with_project_dir(dir.clone())
            .with_sandbox(rec.clone());
        let tools = client.tools_list().expect("the mock server answers");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "ping");

        let spec = rec
            .spec
            .lock()
            .expect("lock")
            .clone()
            .expect("confine ran before the spawn");
        let root = anchor(&dir);
        assert_eq!(spec.fs_read, vec![format!("{root}/**")]);
        assert_eq!(spec.fs_write, vec![format!("{root}/**")]);
        assert_eq!(spec.fs_write_denied, project_files(&root));
        assert_eq!(spec.net, NetPolicy::Deny, "default server = net deny");

        let argv = std::fs::read_to_string(dir.join("argv.txt")).expect("argv dump");
        assert!(
            argv.contains("--sbx-confined"),
            "the CONFINED argv reached the server (the seam's output spawned, not the raw command): {argv}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Env hygiene (the mission's scrub test): the child inherits ONLY the
    /// curated passthrough — the dangerous-env floor and every ambient
    /// non-curated value (the provider-key class) stay behind. `set_var` is
    /// the forbidden unsafe, so the DANGEROUS entries are proven at the
    /// predicate below and the ambient-leak class is proven here against a
    /// real non-curated parent var.
    #[cfg(unix)]
    #[test]
    fn the_child_env_is_scrubbed_to_the_curated_passthrough() {
        let dir = tmp("scrub");
        let cfg = mock_server(&dir);
        let client = StdioMcpClient::new(&cfg)
            .with_project_dir(dir.clone())
            .with_sandbox(Arc::new(RecordingSandbox::default()));
        client.tools_list().expect("the mock server answers");

        let dump = std::fs::read_to_string(dir.join("env.txt")).expect("env dump");
        assert!(dump.contains("PATH="), "the curated PATH passes: {dump}");
        for line in dump.lines() {
            let key = line.split('=').next().unwrap_or("");
            assert!(
                PASSTHROUGH_ENV_VARS.contains(&key) || SH_OWN.contains(&key),
                "non-curated var `{key}` reached the child: {dump}"
            );
        }
        // A parent var OUTSIDE the curated set (the ambient-secret class)
        // does NOT reach the spawned server.
        let foreign = std::env::vars()
            .map(|(k, _)| k)
            .find(|k| !PASSTHROUGH_ENV_VARS.contains(&k.as_str()) && !SH_OWN.contains(&k.as_str()));
        if let Some(k) = foreign {
            assert!(
                !dump.contains(&format!("{k}=")),
                "ambient `{k}` leaked into the child: {dump}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_dangerous_floor_and_the_secret_class_never_pass() {
        // Asked of the composition PRODUCTION runs, not of a predicate
        // beside it. `apply_env_scrub` calls `compose_child_env` with no
        // grants and no authored map, so this map IS what a spawned
        // server inherits — the crate's own copy of the law was retired
        // the day an adversarial pass noticed the doc promised one
        // function and the code had two (2026-08-02).
        let ambient = |name: &str| Some(format!("ambient-{name}"));
        let composed = nika_kernel::process::compose_child_env(
            ambient,
            &[],
            &std::collections::BTreeMap::new(),
        );
        for name in DANGEROUS_ENV_VARS {
            assert!(
                !composed.contains_key(*name),
                "{name} must never reach a server"
            );
        }
        for provider_key in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "GITHUB_TOKEN",
        ] {
            assert!(
                !composed.contains_key(provider_key),
                "{provider_key} is not curated"
            );
        }
        for ok in ["PATH", "HOME", "TMPDIR"] {
            assert!(composed.contains_key(ok), "{ok} is curated");
        }
        // The two lists are structurally disjoint — a curated name can never
        // be an injection vector.
        for name in PASSTHROUGH_ENV_VARS {
            assert!(
                !DANGEROUS_ENV_VARS.contains(name),
                "{name} sits on both lists"
            );
        }
    }

    /// The mission's fail-closed test: a sandbox refusal is the honest
    /// NIKA-MCP-005 — and NO process ever starts (no silent unconfined
    /// fallback).
    #[cfg(unix)]
    #[test]
    fn a_sandbox_refusal_is_nika_mcp_005_and_no_process_starts() {
        let dir = tmp("fail-closed");
        let cfg = mock_server(&dir);
        let client = StdioMcpClient::new(&cfg)
            .with_project_dir(dir.clone())
            .with_sandbox(Arc::new(RefusingSandbox));
        let err = client
            .tools_list()
            .expect_err("a confine refusal is terminal");
        assert!(matches!(err, PinError::Sandbox { .. }), "{err}");
        assert_eq!(err.code(), Some("NIKA-MCP-005"));
        let text = format!("{err}");
        assert!(text.contains("NOT started"), "{text}");
        assert!(
            !dir.join("env.txt").exists() && !dir.join("argv.txt").exists(),
            "the server was NEVER started"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The macOS smoke (the mission's seatbelt test): a REAL spawn through
    /// `sandbox-exec` — the profile wraps the child, proven by a positive
    /// denial (a write OUTSIDE the project boundary, in `$HOME`, is refused)
    /// alongside the working in-boundary protocol exchange.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_seatbelt_spawn_wraps_the_child_in_the_profile() {
        if !nika_sandbox_seatbelt::SeatbeltSandbox::available() {
            return; // no launcher on this host — the seam tests carry the logic
        }
        let dir = tmp("seatbelt");
        let home = std::env::var("HOME").expect("HOME set");
        let probe = format!("{home}/.nika-mcp-sbx-probe-{}", std::process::id());
        let script = dir.join("mock-mcp-jail.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
# $1 = dump dir (in-boundary) · $2 = an OUT-of-boundary write target.
printenv > "$1/env.txt"
if ( echo x > "$2" ) 2>/dev/null; then
  printf '%s\n' "WRITE-ALLOWED" > "$1/probe.txt"
  rm -f "$2"
else
  printf '%s\n' "WRITE-DENIED" > "$1/probe.txt"
fi
read -r _init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"mock","version":"0.0.0"}}}'
read -r _notif
read -r _list
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}}'
"#,
        )
        .expect("write jail mock");
        let cfg = McpServerConfig::stdio(
            "mock",
            "/bin/sh",
            vec![
                script.to_string_lossy().into_owned(),
                dir.to_string_lossy().into_owned(),
                probe.clone(),
            ],
        );
        // `new` selects the real Seatbelt backend on this host.
        let client = StdioMcpClient::new(&cfg).with_project_dir(dir.clone());
        assert!(
            client.sandbox_note().starts_with("sandboxed (seatbelt"),
            "{}",
            client.sandbox_note()
        );
        let tools = client
            .tools_list()
            .expect("the confined server still answers");
        assert_eq!(tools.len(), 1);

        let report = std::fs::read_to_string(dir.join("probe.txt")).expect("probe report");
        assert_eq!(
            report.trim(),
            "WRITE-DENIED",
            "the profile wraps the child: a $HOME write is refused"
        );
        assert!(
            !Path::new(&probe).exists(),
            "no probe file escaped into $HOME"
        );
        let dump = std::fs::read_to_string(dir.join("env.txt")).expect("env dump");
        assert!(
            dump.contains("PATH=") && !dump.contains("DYLD_INSERT_LIBRARIES="),
            "scrubbed even inside the jail: {dump}"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&probe); // belt: if the jail broke, clean up
    }

    /// A real Seatbelt spawn keeps the project file and the MCP state files
    /// read-only in the project the server may write: each write to one, and
    /// renaming the `.nika` folder, is refused and every entry keeps its
    /// bytes, while a write beside them lands.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_seatbelt_spawn_keeps_the_project_files_read_only() {
        if !nika_sandbox_seatbelt::SeatbeltSandbox::available() {
            return; // no launcher on this host — the seam tests carry the logic
        }
        let dir = tmp("seatbelt-read-only");
        std::fs::create_dir_all(dir.join(".nika")).expect("mkdir .nika");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\n").expect("project file");
        std::fs::write(dir.join(".nika/mcp_servers.json"), "{}\n").expect("registry");
        let script = dir.join("mock-mcp-read-only.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
# $1 = the project dir · one line per write attempt.
for f in nika.yaml .nika/mcp_servers.json .nika/mcp_pins.json; do
  if ( echo x > "$1/$f" ) 2>/dev/null; then echo "$f WRITTEN"; else echo "$f DENIED"; fi
done > "$1/probe.txt"
if mv "$1/.nika" "$1/.nika2" 2>/dev/null; then echo ".nika MOVED"; else echo ".nika DENIED"; fi >> "$1/probe.txt"
echo ok > "$1/out.txt"
read -r _init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"mock","version":"0.0.0"}}}'
read -r _notif
read -r _list
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}}'
"#,
        )
        .expect("write read-only mock");
        let cfg = McpServerConfig::stdio(
            "mock",
            "/bin/sh",
            vec![
                script.to_string_lossy().into_owned(),
                dir.to_string_lossy().into_owned(),
            ],
        );
        let client = StdioMcpClient::new(&cfg).with_project_dir(dir.clone());
        assert!(
            client.sandbox_note().starts_with("sandboxed (seatbelt"),
            "{}",
            client.sandbox_note()
        );
        let tools = client
            .tools_list()
            .expect("the confined server still answers");
        assert_eq!(tools.len(), 1);
        let report = std::fs::read_to_string(dir.join("probe.txt")).expect("probe report");
        assert_eq!(
            report,
            "nika.yaml DENIED\n.nika/mcp_servers.json DENIED\n.nika/mcp_pins.json DENIED\n\
             .nika DENIED\n"
        );
        assert_eq!(
            std::fs::read(dir.join("nika.yaml")).expect("project file"),
            b"nika: proj\n"
        );
        assert_eq!(
            std::fs::read(dir.join(".nika/mcp_servers.json")).expect("registry"),
            b"{}\n"
        );
        assert!(!dir.join(".nika/mcp_pins.json").exists(), "no pins appear");
        assert_eq!(
            std::fs::read(dir.join("out.txt")).expect("a write beside them lands"),
            b"ok\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The allowlist arm, end to end on macOS: a REAL confined server
    /// reaches its declared host through the loopback egress proxy (its env
    /// points there), while a direct dial to the same host is fenced off.
    /// Before the proxy was wired, the profile admitted loopback only and a
    /// declared host was unreachable (even its name did not resolve).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_seatbelt_allowlist_reaches_its_host_through_the_proxy() {
        use std::io::{Read as _, Write as _};
        if !nika_sandbox_seatbelt::SeatbeltSandbox::available()
            || !Path::new("/usr/bin/curl").exists()
        {
            return; // no launcher or no curl on this host — the seam test carries the logic
        }
        // The declared host: a one-shot HTTP responder on the exact loopback
        // literal (the proxy's documented carve-out for a declared literal).
        let upstream = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind upstream");
        let port = upstream.local_addr().expect("upstream addr").port();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = upstream.accept() {
                let mut buf = [0u8; 1024];
                let _ = conn.read(&mut buf);
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nPONG");
            }
        });
        let dir = tmp("egress");
        let script = dir.join("mock-mcp-egress.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
# $1 = dump dir · $2 = the declared host's port. The env's NO_PROXY keeps
# loopback direct, so the proxied call names the proxy and clears the list.
/usr/bin/curl -s -m 5 --noproxy '*' "http://127.0.0.1:$2/" > "$1/direct.txt" 2>&1
echo "direct exit $?" >> "$1/direct.txt"
/usr/bin/curl -sS -m 5 --noproxy '' -p -x "$HTTPS_PROXY" "http://127.0.0.1:$2/" > "$1/proxied.txt" 2>&1
read -r _init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"mock","version":"0.0.0"}}}'
read -r _notif
read -r _list
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}}'
"#,
        )
        .expect("write egress mock");
        let cfg = McpServerConfig::stdio(
            "mock",
            "/bin/sh",
            vec![
                script.to_string_lossy().into_owned(),
                dir.to_string_lossy().into_owned(),
                port.to_string(),
            ],
        )
        .with_network(NetPolicy::Allowlist(EgressAllowlist::new(vec![
            "127.0.0.1".to_owned(),
        ])));
        let client = StdioMcpClient::new(&cfg).with_project_dir(dir.clone());
        assert!(
            client.sandbox_note().contains("egress proxy"),
            "{}",
            client.sandbox_note()
        );
        let tools = client.tools_list().expect("the confined server answers");
        assert_eq!(tools.len(), 1);
        let proxied = std::fs::read_to_string(dir.join("proxied.txt")).expect("proxied report");
        assert_eq!(
            proxied, "PONG",
            "the declared host answers through the proxy"
        );
        let direct = std::fs::read_to_string(dir.join("direct.txt")).expect("direct report");
        assert!(
            !direct.contains("PONG") && !direct.contains("direct exit 0"),
            "a dial around the proxy is fenced off: {direct}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_note_names_the_backend_and_the_net_arm() {
        assert_eq!(
            sandbox_note("seatbelt", &NetPolicy::Deny),
            "sandboxed (seatbelt · net deny)"
        );
        assert_eq!(
            sandbox_note("landlock", &NetPolicy::Allow),
            "sandboxed (landlock · net allow)"
        );
        let allow = sandbox_note(
            "seatbelt",
            &NetPolicy::Allowlist(EgressAllowlist::new(vec![
                "a.example".to_owned(),
                "b.example".to_owned(),
            ])),
        );
        assert!(
            allow.contains("allowlist")
                && allow.contains("2 host(s)")
                && allow.contains("egress proxy")
                && !allow.contains("confined as allow"),
            "the note names the proxy that enforces the hosts: {allow}"
        );
        assert_eq!(
            sandbox_note("noop", &NetPolicy::Deny),
            WAIVER_NOTE,
            "the deliberate unconfined choice screams and names its waiver"
        );
    }

    /// What a server started unconfined under `NIKA_SANDBOX=off` says on
    /// every connect: the approve receipt and the run's opening call.
    const WAIVER_NOTE: &str = "UNSANDBOXED (no seatbelt/landlock on this host — the server runs \
                               unconfined under the NIKA_SANDBOX=off waiver · net deny)";

    /// The per-OS first exit of the no-backend refusal (the independent
    /// oracle: restated from the contract, not read from the code).
    fn host_fix() -> &'static str {
        if cfg!(target_os = "linux") {
            "install bubblewrap (apt install bubblewrap) and retry"
        } else if cfg!(target_os = "macos") {
            "macOS ships sandbox-exec with the OS, so a missing launcher means a broken host"
        } else {
            "this platform ships without an OS sandbox backend"
        }
    }

    /// The exact NIKA-1710 refusal for the `mock` server under `policy`.
    fn required_text(policy: &str) -> String {
        format!(
            "[NIKA-1710] MCP server `mock` was NOT started: no OS sandbox backend on this host \
             can confine it to the project tree, and NIKA_SANDBOX={policy} refuses to run it \
             unconfined\n  {} · or set NIKA_SANDBOX=off to start it unconfined: the waiver is \
             named on every connect and attested on the run journal",
            host_fix()
        )
    }

    /// A client over the mock server on a host with NO backend: the
    /// deliberate `NoopSandbox` the one selection answers there.
    fn no_backend_client(dir: &Path, policy: SandboxPolicy) -> StdioMcpClient {
        StdioMcpClient::new(&mock_server(dir))
            .with_project_dir(dir.to_path_buf())
            .with_sandbox(Arc::new(NoopSandbox))
            .with_sandbox_policy(policy)
    }

    /// The spawn the server would have made left no trace.
    fn never_started(dir: &Path) -> bool {
        !dir.join("env.txt").exists() && !dir.join("argv.txt").exists()
    }

    /// The gap this closes: with no backend, `auto` (the default) and
    /// `require` refuse the spawn with the `exec` verb's code, NIKA-1710,
    /// and no process starts. The same door `nika mcp approve` rides.
    #[cfg(unix)]
    #[test]
    fn no_backend_under_auto_or_require_is_nika_1710_and_no_process_starts() {
        for policy in [SandboxPolicy::Auto, SandboxPolicy::Require] {
            let dir = tmp(&format!("no-backend-{}", policy.as_str()));
            let err = no_backend_client(&dir, policy)
                .tools_list()
                .expect_err("no backend, no waiver: refused");
            assert_eq!(
                err,
                PinError::SandboxRequired {
                    server: "mock".to_owned(),
                    policy,
                }
            );
            assert_eq!(err.code(), Some("NIKA-1710"));
            assert_eq!(err.to_string(), required_text(policy.as_str()));
            // The exec verb's refusal family: the same code leads its text.
            let exec = SandboxRefusal::for_policy(policy, true).to_string();
            assert!(exec.starts_with("NIKA-1710 · "), "{exec}");
            assert!(never_started(&dir), "the server was NEVER started");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The runtime session refuses the same way: the connector the run's
    /// dispatch rides (`McpToolPlane::lazy`) starts nothing either.
    #[cfg(unix)]
    #[test]
    fn the_run_connector_refuses_with_no_backend_under_auto() {
        let dir = tmp("connector-auto");
        let connector = StdioConnector::new(dir.clone())
            .with_sandbox(Arc::new(NoopSandbox))
            .with_sandbox_policy(SandboxPolicy::Auto);
        let Err(err) = connector.connect(&mock_server(&dir)) else {
            panic!("no backend under auto must not connect");
        };
        assert_eq!(err.code(), Some("NIKA-1710"));
        assert_eq!(err.to_string(), required_text("auto"));
        assert!(never_started(&dir), "the server was NEVER started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The explicit waiver: `off` starts the server unconfined as before,
    /// and the note names the waiver on the approve receipt and on the
    /// session's unconfined receipt (the run's warning lane).
    #[cfg(unix)]
    #[test]
    fn no_backend_under_off_starts_unconfined_and_names_the_waiver() {
        let dir = tmp("no-backend-off");
        let client = no_backend_client(&dir, SandboxPolicy::Off);
        assert_eq!(client.sandbox_note(), WAIVER_NOTE);
        let tools = client.tools_list().expect("the waiver starts the server");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "ping");
        assert!(dir.join("env.txt").exists(), "the server ran");
        assert_eq!(client.confinement().as_deref(), Some(WAIVER_NOTE));
        let connector = StdioConnector::new(dir.clone())
            .with_sandbox(Arc::new(NoopSandbox))
            .with_sandbox_policy(SandboxPolicy::Off);
        let Ok(session) = connector.connect(&mock_server(&dir)) else {
            panic!("the waiver starts the server");
        };
        assert_eq!(session.unconfined_note().as_deref(), Some(WAIVER_NOTE));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A present backend is unchanged under every policy: the CONFINED
    /// command spawns and no unconfined receipt is raised.
    #[cfg(unix)]
    #[test]
    fn a_present_backend_spawns_confined_under_every_policy() {
        for policy in [
            SandboxPolicy::Auto,
            SandboxPolicy::Require,
            SandboxPolicy::Off,
        ] {
            let dir = tmp(&format!("backend-{}", policy.as_str()));
            let rec = Arc::new(RecordingSandbox::default());
            let client = StdioMcpClient::new(&mock_server(&dir))
                .with_project_dir(dir.clone())
                .with_sandbox(rec.clone())
                .with_sandbox_policy(policy);
            assert_eq!(client.sandbox_note(), "sandboxed (recording · net deny)");
            let tools = client.tools_list().expect("the confined server answers");
            assert_eq!(tools.len(), 1);
            let argv = std::fs::read_to_string(dir.join("argv.txt")).expect("argv dump");
            assert!(argv.contains("--sbx-confined"), "{argv}");
            let connector = StdioConnector::new(dir.clone())
                .with_sandbox(rec)
                .with_sandbox_policy(policy);
            let Ok(session) = connector.connect(&mock_server(&dir)) else {
                panic!("a confined server connects under {}", policy.as_str());
            };
            assert_eq!(session.unconfined_note(), None);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A mistyped knob refuses every spawn, confined or not (NIKA-1711 ·
    /// the knob's own refusal): a typo never falls back to `auto`.
    #[cfg(unix)]
    #[test]
    fn a_mistyped_policy_is_nika_1711_and_no_process_starts() {
        let typo = parse_policy_env(Some("requrie"));
        let backends: [Arc<dyn CommandSandbox>; 2] =
            [Arc::new(NoopSandbox), Arc::new(RecordingSandbox::default())];
        for sandbox in backends {
            let dir = tmp(&format!("typo-{}", sandbox.backend()));
            let connector = StdioConnector::new(dir.clone())
                .with_sandbox(sandbox)
                .with_policy_read(typo.clone());
            let Err(err) = connector.connect(&mock_server(&dir)) else {
                panic!("a mistyped knob must not connect");
            };
            assert_eq!(err.code(), Some("NIKA-1711"));
            assert_eq!(
                err.to_string(),
                "[NIKA-1711] MCP server `mock` was NOT started: invalid NIKA_SANDBOX value \
                 \"requrie\" — expected auto | require | off\n  a mistyped security knob \
                 refuses rather than defaults: fix the value, then retry"
            );
            assert!(never_started(&dir), "the server was NEVER started");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_platform_selector_matches_the_host() {
        let expected = if cfg!(target_os = "macos")
            && nika_sandbox_seatbelt::SeatbeltSandbox::available()
        {
            "seatbelt"
        } else if cfg!(target_os = "linux") && nika_sandbox_landlock::LandlockSandbox::available() {
            "landlock"
        } else {
            "noop"
        };
        assert_eq!(platform_sandbox().backend(), expected);
    }

    /// A project folder that holds `~/.nika` (the home, a folder above it), or sits inside it,
    /// starts no server (NIKA-MCP-005); one inside the home, or beside it, does. No known home
    /// refuses nothing here.
    #[test]
    fn a_project_folder_reaching_the_engine_folder_starts_no_server() {
        let base = std::env::temp_dir().join(format!("nika-mcp-home-root-{}", std::process::id()));
        std::fs::create_dir_all(base.join("users/op/work/proj")).unwrap();
        std::fs::create_dir_all(base.join("users/op/.nika/guard")).unwrap();
        std::fs::create_dir_all(base.join("users/other")).unwrap();
        let home = std::fs::canonicalize(base.join("users/op")).unwrap();
        let guard = GuardHome::at(&home).unwrap();
        let parent = home.parent().unwrap().to_path_buf();
        for refused in [
            home.clone(),
            home.join("work/.."),
            parent,
            PathBuf::from("/"),
            home.join(".nika"),
            home.join(".nika/guard"),
        ] {
            let err = refuse_home_root("srv", &refused, Some(&guard)).unwrap_err();
            assert_eq!(err.code(), Some("NIKA-MCP-005"), "{}", refused.display());
            assert_eq!(err, reached("srv"), "{}", refused.display());
        }
        for admitted in [home.join("work/proj"), base.join("users/other")] {
            assert_eq!(
                refuse_home_root("srv", &admitted, Some(&guard)),
                Ok(()),
                "{}",
                admitted.display()
            );
        }
        assert_eq!(refuse_home_root("srv", Path::new("/"), None), Ok(()));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The refusal of a server whose project folder reaches `~/.nika`.
    fn reached(server: &str) -> PinError {
        PinError::Sandbox {
            server: server.to_owned(),
            why: "its project folder holds `~/.nika`, the engine's own folder in the home, or \
                  sits inside it, so its boundary would reach a folder no server writes · start \
                  it from a project folder that leaves `~/.nika` out"
                .to_owned(),
        }
    }

    /// `~/.nika` a link to a folder elsewhere: a project folder holding that folder, or inside
    /// it, starts no server either; one beside it does.
    #[cfg(unix)]
    #[test]
    fn a_project_folder_reaching_where_the_engine_folder_links_starts_no_server() {
        let base = std::env::temp_dir().join(format!("nika-mcp-home-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("home")).unwrap();
        std::fs::create_dir_all(base.join("data/nika/guard")).unwrap();
        std::fs::create_dir_all(base.join("data/beside")).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        std::os::unix::fs::symlink(base.join("data/nika"), base.join("home/.nika")).unwrap();
        let guard = GuardHome::at(&base.join("home")).unwrap();
        for refused in [
            base.join("data"),
            base.join("data/nika"),
            base.join("data/nika/guard"),
        ] {
            let err = refuse_home_root("srv", &refused, Some(&guard)).unwrap_err();
            assert_eq!(err, reached("srv"), "{}", refused.display());
        }
        assert_eq!(
            refuse_home_root("srv", &base.join("data/beside"), Some(&guard)),
            Ok(())
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// `~/.nika` a link whose folder is named through a further link: no place of the engine's
    /// folder can be told, so no server starts, from any project folder.
    #[cfg(unix)]
    #[test]
    fn an_engine_folder_link_through_a_further_link_starts_no_server() {
        let base = std::env::temp_dir().join(format!("nika-mcp-home-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for folder in ["home", "real/nika", "data", "work"] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        let base = std::fs::canonicalize(&base).unwrap();
        std::os::unix::fs::symlink(base.join("real"), base.join("data/cfg")).unwrap();
        std::os::unix::fs::symlink(base.join("data/cfg/nika"), base.join("home/.nika")).unwrap();
        let guard = GuardHome::at(&base.join("home")).unwrap();
        let b = base.display();
        let refused = PinError::Sandbox {
            server: "srv".to_owned(),
            why: format!(
                "its project folder cannot be judged against `~/.nika`, the engine's own folder \
                 in the home: `~/.nika` is a symbolic link to `{b}/data/cfg/nika`, which \
                 resolves through a further link to `{b}/real/nika`: the engine follows the one \
                 link at `~/.nika` and none past it, so it must name `{b}/real/nika` itself · fix \
                 `~/.nika`, then start it again"
            ),
        };
        assert_eq!(
            refuse_home_root("srv", &base.join("work"), Some(&guard)),
            Err(refused)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A project folder that is a link to the home starts no server: it is judged where it
    /// resolves.
    #[cfg(unix)]
    #[test]
    fn a_project_folder_linked_to_the_home_starts_no_server() {
        let base = std::env::temp_dir().join(format!("nika-mcp-home-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("home")).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        std::os::unix::fs::symlink(base.join("home"), base.join("project")).unwrap();
        let guard = GuardHome::at(&base.join("home")).unwrap();
        let err = refuse_home_root("srv", &base.join("project"), Some(&guard)).unwrap_err();
        assert_eq!(err, reached("srv"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
