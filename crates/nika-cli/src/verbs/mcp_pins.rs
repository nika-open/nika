// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika mcp approve <server>` — the operator surface of the MCP
//! tool-pinning defence: review a server's CURRENT tool definitions, pin
//! them, print the pin set as the receipt. The server resolves from
//! `.nika/mcp_servers.json` against the workspace CWD; every decision is
//! the library's ([`nika_mcp::client`] · [`nika_mcp::pin`]) — this module
//! maps the outcome to text + the spec §4 exit codes. A run reaches ONLY
//! what was approved here ([`nika_mcp::dispatch`] · NIKA-MCP-006).

/// Operator-facing honesty card for `nika mcp --help` (C02 · issue 1303): a
/// read-only oracle, `nika run` executes · names ⊆ the nine the oracle serves.
pub const OPERATOR_HELP: &str = "\
This MCP server is a read-only authoring oracle.
Tools: nika_check · nika_inspect · nika_explain · nika_schema · nika_examples · nika_template · nika_canon · nika_catalog · nika_tools
It never writes a file and never runs a workflow. To execute: nika run.";

/// The MCP subcommand surface — `approve` (the tool-pinning remediation)
/// or serve (stdio · streamable HTTP) · descended from the bin 2026-07-21.
#[derive(Clone, clap::Subcommand)]
pub enum McpAction {
    /// Re-pin the server's CURRENT tool definitions after human review
    /// (the remediation a drift refusal names), printing the new pin set.
    Approve {
        /// The server name from `.nika/mcp_servers.json`.
        server: String,
        /// Declare that TOOL returns data you hold private (an inbox, a
        /// database, internal files). `nika check` then counts a call to it
        /// as the private read of the lethal trifecta (NIKA-SEC-009).
        #[arg(long = "reads-private", value_name = "TOOL")]
        reads_private: Vec<String>,
        /// Declare that TOOL can send data outside this machine (an email,
        /// a message, a web request). `nika check` then counts a call to it
        /// as the external egress of the lethal trifecta (NIKA-SEC-009).
        #[arg(long = "sends-out", value_name = "TOOL")]
        sends_out: Vec<String>,
        /// Declare that TOOL neither reads private data nor sends anything
        /// out. Without any of the three flags a tool's role stays unknown
        /// and `nika check` says it does not judge that tool.
        #[arg(long = "no-role", value_name = "TOOL")]
        no_role: Vec<String>,
        /// Contact a remote server on a loopback host without asking (scripts
        /// · CI). A registry entry may name any local port and path, so
        /// approve names the endpoint first, asks on a terminal, and refuses
        /// in a pipe without this flag.
        #[arg(long)]
        yes: bool,
    },
}

/// The roles the three `approve` flags declare, by tool name.
///
/// # Errors
///
/// The tools named both by `--no-role` and by a role flag: the two
/// declarations contradict each other.
pub(crate) fn declared_roles(
    reads_private: &[String],
    sends_out: &[String],
    no_role: &[String],
) -> Result<RoleDeclarations, Vec<String>> {
    let mut declared = RoleDeclarations::new();
    for tool in reads_private {
        let roles = declared.entry(tool.clone()).or_default();
        *roles = roles.union(McpToolRoles::new(true, false));
    }
    for tool in sends_out {
        let roles = declared.entry(tool.clone()).or_default();
        *roles = roles.union(McpToolRoles::new(false, true));
    }
    let contradicted: Vec<String> = no_role
        .iter()
        .filter(|tool| declared.contains_key(*tool))
        .cloned()
        .collect();
    if !contradicted.is_empty() {
        return Err(contradicted);
    }
    for tool in no_role {
        declared.insert(tool.clone(), McpToolRoles::default());
    }
    Ok(declared)
}

/// The MCP wire (the clap arm of `--transport`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum McpTransportArg {
    /// Newline-delimited JSON-RPC over stdin/stdout.
    Stdio,
    /// Streamable HTTP (POST JSON-RPC · origin-gated · loopback default).
    Http,
}

/// The `nika mcp` routing: `approve` dispatches to the pins layer; the
/// server surfaces bind + serve forever. Banner + errors ride stderr.
///
/// # Errors
///
/// `verbs::exit::OK` on a clean serve; `1` when the server itself fails.
#[allow(clippy::disallowed_macros, clippy::print_stderr)]
#[must_use]
pub fn mcp_verb(
    action: Option<McpAction>,
    transport: McpTransportArg,
    port: u16,
    bind: &str,
) -> u8 {
    match action {
        Some(McpAction::Approve {
            server,
            reads_private,
            sends_out,
            no_role,
            yes,
        }) => {
            return emit(
                &match declared_roles(&reads_private, &sends_out, &no_role) {
                    Ok(declared) => approve(&server, &declared, yes),
                    Err(contradicted) => VerbOutput::env(format!(
                        "`--no-role` and a role flag both name {}: a tool either has a role or \
                     has none — nothing was pinned",
                        contradicted
                            .iter()
                            .map(|t| format!("`{t}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                },
            );
        }
        None => {}
    }
    let served = match transport {
        McpTransportArg::Stdio => nika_mcp::run_stdio(),
        McpTransportArg::Http => match nika_mcp::HttpServer::bind(bind, port) {
            Ok(server) => {
                // The sanctioned env boundary (same seam as config_from_env):
                // the token is operator config crossing into a server hold.
                #[allow(clippy::disallowed_methods)]
                let token = std::env::var("NIKA_MCP_TOKEN").ok();
                // #890: a public bind with no bearer refuses to START — the
                // refusal names both fixes (set the token · bind loopback).
                if let Err(err) = server.guard_bind_auth(token.as_deref()) {
                    eprintln!("nika mcp: {err}");
                    return 1;
                }
                let addr = server
                    .addr()
                    .map_or_else(|_| format!("{bind}:{port}"), |a| a.to_string());
                eprintln!(
                    "nika mcp · http://{addr}/mcp · POST JSON-RPC (MCP 2025-11-25) · origin-gated · {} · production TLS belongs to a reverse proxy",
                    if token.is_some() {
                        "bearer auth ON (NIKA_MCP_TOKEN)"
                    } else {
                        "no auth (set NIKA_MCP_TOKEN to require a bearer)"
                    }
                );
                server.serve(token.as_deref())
            }
            Err(err) => Err(err),
        },
    };
    match served {
        Ok(()) => crate::verbs::exit::OK,
        Err(err) => {
            eprintln!("nika mcp: {err}");
            1
        }
    }
}

/// Print a verb's text on the right stream and return its exit code
/// (the bin's `emit` — findings and successes go to stdout, only
/// environment errors to stderr · the MCP surface owns its streams).
#[allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]
fn emit(out: &VerbOutput) -> u8 {
    if out.code == crate::verbs::exit::ENV {
        eprintln!("nika: {}", out.text);
    } else if !out.text.is_empty() {
        println!("{}", out.text.trim_end());
    }
    out.code
}
use std::io::{BufRead, IsTerminal as _, Write};
use std::path::Path;

use nika_kernel::ai::text::shown;
use nika_mcp::approvals::ApprovalRecorder;
use nika_mcp::client::{
    ApproveError, McpServerConfig, SERVERS_PATH, ServerRegistry, StdioMcpClient, ToolsListDyn,
    approve_server_declaring,
};
use nika_mcp::pin::{McpToolRoles, PINS_PATH, PinError, RoleDeclarations};
use nika_mcp::remote::RemoteMcpClient;
use nika_runtime::guard_ledger::GuardHome;

use super::VerbOutput;

/// `nika mcp approve <server>` — re-pin after human review, production client,
/// recording the roles the operator declares for the tools they reviewed. A
/// remote (`url`) entry is read over Streamable HTTP, its entry judged first
/// against the project's connections (NIKA-MCP-007 before any request); the
/// endpoint, and the connection whose credential it would carry, are named on
/// stderr before it is contacted. One on a loopback host, or one bound to a
/// connection, is contacted only once the operator confirms (`yes`, or a `y`
/// on a terminal), and a connection's credential is read only then. The
/// approval is recorded for the project under the operator's home
/// ([`ApprovalRecorder`]), only while the registry still holds the text its
/// server was resolved from, before any question: with no home known,
/// nothing is contacted.
#[must_use]
pub fn approve(server: &str, declared: &RoleDeclarations, yes: bool) -> VerbOutput {
    let dir = Path::new(".");
    let (config, registry) = match resolve_config(server, dir) {
        Ok(resolved) => resolved,
        Err(out) => return out,
    };
    let Some(home) = GuardHome::from_env() else {
        return VerbOutput::env(
            "the operator's home folder is not known (HOME), so no approval can be recorded: \
             nothing was contacted or pinned"
                .to_owned(),
        );
    };
    let recording = (dir, &home, &registry);
    if config.url.is_some() {
        let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
        return approve_remote(
            (&config, recording, declared),
            (yes, interactive),
            &mut std::io::stderr(),
            &mut std::io::stdin().lock(),
        );
    }
    let client = StdioMcpClient::new(&config).with_guard_home(Some(home.clone()));
    approve_with(&config, &client, recording, declared, now_epoch())
}

/// Where an approval is recorded: the project folder, the operator's home, and
/// the registry its server was resolved from.
type Recording<'a> = (&'a Path, &'a GuardHome, &'a ServerRegistry);

/// Approve the remote entry `config` in `dir`: judge it, name its endpoint
/// and its binding on `out`, ask on `input` when it must, then read the
/// connection's credential and approve. Nothing is contacted, and no
/// credential read, before the operator agreed.
fn approve_remote(
    (config, recording, declared): (&McpServerConfig, Recording<'_>, &RoleDeclarations),
    (yes, interactive): (bool, bool),
    out: &mut impl Write,
    input: &mut impl BufRead,
) -> VerbOutput {
    let (dir, _, _) = recording;
    let mut client = match RemoteMcpClient::for_project(config, dir) {
        Ok(client) => client,
        Err(err) => return pin_error_output(&err),
    };
    let binding = client.binding();
    let endpoint = Endpoint {
        server: &config.name,
        url: client.endpoint(),
        loopback: client.is_loopback(),
        binding: binding.as_deref(),
    };
    if let Err(refused) = consent_to_contact(&endpoint, yes, interactive, out, input) {
        return refused;
    }
    if let Err(err) = client.resolve_credential() {
        return pin_error_output(&err);
    }
    approve_with(config, &client, recording, declared, now_epoch())
}

/// The endpoint `nika mcp approve` is about to contact.
struct Endpoint<'a> {
    /// The registry name.
    server: &'a str,
    /// The judged URL, in normal form.
    url: &'a str,
    /// Whether its host is an exact loopback host.
    loopback: bool,
    /// The credential a bound entry would carry, named: the connection, its
    /// store, its origin and its header, never the value.
    binding: Option<&'a str>,
}

/// What approval owes the operator before it contacts an endpoint (the
/// `wire all` consent precedent): any host but loopback proceeds; a loopback
/// host, a service on this machine a committed registry entry may name at
/// any port and path, or an entry bound to a connection, whose credential a
/// committed registry would send to the origin it chose (`ask`), proceeds on
/// `--yes`, asks on a terminal, and is refused in a pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Contact {
    /// Contact it.
    Proceed,
    /// Ask on the terminal first.
    Prompt,
    /// Contact nothing.
    Refuse,
}

fn contact_consent(ask: bool, yes: bool, interactive: bool) -> Contact {
    if !ask || yes {
        Contact::Proceed
    } else if interactive {
        Contact::Prompt
    } else {
        Contact::Refuse
    }
}

/// Name the endpoint on `out` before any request, then judge whether it may
/// be contacted ([`contact_consent`]); a prompt reads one line of `input`,
/// and only `y` or `yes` goes on.
///
/// # Errors
///
/// The verb's environment refusal (exit 3) when the operator does not
/// confirm a loopback endpoint, or no terminal can ask and `--yes` is
/// absent: nothing was contacted.
fn consent_to_contact(
    endpoint: &Endpoint<'_>,
    yes: bool,
    interactive: bool,
    out: &mut impl Write,
    input: &mut impl BufRead,
) -> Result<(), VerbOutput> {
    let server = endpoint.server;
    let url = shown(endpoint.url);
    let place = if endpoint.loopback {
        " (a loopback host: a service on this machine)"
    } else {
        ""
    };
    let _ = writeln!(out, "nika mcp approve `{server}`: contacting {url}{place}");
    if let Some(binding) = endpoint.binding {
        let _ = writeln!(out, "  with {binding}");
    }
    let ask = endpoint.loopback || endpoint.binding.is_some();
    match contact_consent(ask, yes, interactive) {
        Contact::Proceed => Ok(()),
        Contact::Prompt => {
            let what = if endpoint.binding.is_some() {
                "send it that credential and read its tools?"
            } else {
                "send it one MCP request to read its tools?"
            };
            let _ = write!(out, "{what} [y/N] ");
            let _ = out.flush();
            let mut line = String::new();
            let answer = input.read_line(&mut line).map(|_| line.trim().to_owned());
            match answer {
                Ok(answer)
                    if answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes") =>
                {
                    Ok(())
                }
                _ => Err(VerbOutput::env(format!(
                    "not confirmed: MCP server `{server}` was not contacted, no credential was \
                     read and nothing was pinned"
                ))),
            }
        }
        Contact::Refuse => Err(VerbOutput::env(match endpoint.binding {
            Some(binding) => format!(
                "MCP server `{server}` is bound to a connection: approving it sends {binding}, so \
                 it asks first — run it on a terminal, or pass --yes; nothing was contacted and \
                 no credential was read"
            ),
            None => format!(
                "MCP server `{server}` is on a loopback host ({url}): approving it sends a \
                 request to a service on this machine, so it asks first — run it on a terminal, \
                 or pass --yes; nothing was contacted"
            ),
        })),
    }
}

/// One receipt cell: what `nika check` will read for the tool.
fn role_cell(roles: Option<McpToolRoles>) -> String {
    match roles {
        None => "role: not declared".to_owned(),
        Some(roles) if roles.tokens().is_empty() => "role: none (declared)".to_owned(),
        Some(roles) => format!("role: {}", roles.tokens().join(" + ")),
    }
}

/// The injected-seam core of [`approve`] — generic over the client so
/// tests drive it with a mock (no subprocess · no network). The project at
/// `dir`'s guard folder under `home` is opened before the server is
/// contacted, and the approval recorded there, under its lock, once its tools
/// are pinned, while the registry still holds the text `registry` read.
pub(crate) fn approve_with<C: ToolsListDyn + ?Sized>(
    config: &McpServerConfig,
    client: &C,
    (dir, home, registry): Recording<'_>,
    declared: &RoleDeclarations,
    now: u64,
) -> VerbOutput {
    let recorder = match ApprovalRecorder::open(dir, home, registry) {
        Ok(recorder) => recorder,
        Err(err) => {
            return VerbOutput::env(format!(
                "{err}\n  the approval cannot be recorded: nothing was contacted or pinned"
            ));
        }
    };
    let approved = approve_server_declaring(config, client, dir, declared, now)
        .map_err(|err| match err {
            ApproveError::Pin(err) => pin_error_output(&err),
            err => VerbOutput::env(format!("{err}")),
        })
        .and_then(|report| {
            let written = recorder.record(&config.name, now);
            written.map(|()| report).map_err(|err| {
                VerbOutput::env(format!(
                    "{err}\n  the tools were pinned but the approval is not recorded, so no run \
                     reaches `{}`: approve it again",
                    config.name
                ))
            })
        });
    match approved {
        Ok(report) => {
            use std::fmt::Write as _;
            let mut text = format!(
                "{}approved {} tool(s) from MCP server `{}` — the lockfile now pins the CURRENT definitions\n  \
                 lockfile: {PINS_PATH} · pinned_at {}",
                report
                    .confinement
                    .as_deref()
                    .map_or_else(String::new, |note| format!(
                        "mcp `{}`: {}\n",
                        report.server,
                        shown(note)
                    )),
                report.pins.len(),
                report.server,
                report.pinned_at
            );
            // A tool name is the server's word: printed through the one fold for
            // received names, so it can neither steer the terminal nor forge a row.
            for (name, pin) in &report.pins {
                let role = role_cell(report.roles.get(name).copied().flatten());
                let _ = write!(text, "\n  {}  {pin}  {role}", shown(name));
            }
            if report.pins.is_empty() {
                text.push_str("\n  (the server exposes no tools — nothing to pin)");
            }
            // A tool the listing admits outside the reference grammar is pinned all the same, and
            // the receipt says no workflow can name it (spec 02 §MCP approval and pins).
            let unnamed: Vec<String> = (report.pins.iter())
                .filter(|(name, _)| !nika_vocab::tool_ref::is_mcp_tool_name(name))
                .map(|(name, _)| format!("`{}`", shown(name)))
                .collect();
            if !unnamed.is_empty() {
                let _ = write!(
                    text,
                    "\n  pinned; no workflow can name {}, and the engine offers it to no agent: \
                     the tool name of an `mcp:` reference holds only `A-Z a-z 0-9 _ - .`",
                    unnamed.join(", ")
                );
            }
            if !report.dropped_roles.is_empty() {
                let _ = write!(
                    text,
                    "\n  role dropped (the definition changed since it was declared): {} — \
                     declare it again after reading the new definition",
                    shown(&report.dropped_roles.join(", "))
                );
            }
            if report.roles.values().any(Option::is_none) {
                text.push_str(
                    "\n  a tool with no declared role is not judged by the TRIFECTA row of \
                     `nika check`: declare each with `--reads-private <tool>`, `--sends-out \
                     <tool>` or `--no-role <tool>`",
                );
            }
            let _ = write!(
                text,
                "\n  approval recorded for this project: a run reaches `{}` while its entries in \
                 {SERVERS_PATH} and {PINS_PATH}, and the rest of both files, stay as approved",
                report.server
            );
            VerbOutput::ok(text)
        }
        Err(refused) => refused,
    }
}

/// Resolve one configured server, with the registry it was read from — a
/// teaching env error (exit 3) when the registry lacks it.
fn resolve_config(
    server: &str,
    dir: &Path,
) -> Result<(McpServerConfig, ServerRegistry), VerbOutput> {
    let registry = ServerRegistry::read(dir).map_err(|e| pin_error_output(&e))?;
    let config = (registry.configs().iter())
        .find(|c| c.name == server)
        .cloned()
        .ok_or_else(|| {
            VerbOutput::env(format!(
                "MCP server `{server}` is not configured — declare it in .nika/mcp_servers.json first\n  \
                 form: {{\"mcp_servers_format\": 1, \"servers\": {{\"{server}\": {{\"command\": \"…\", \"args\": […]}}}}}}"
            ))
        })?;
    Ok((config, registry))
}

/// Pin failures are environment-class (spec §4 · exit 3) · one voice: the error's own Display.
fn pin_error_output(err: &PinError) -> VerbOutput {
    VerbOutput::env(format!("{err}"))
}

/// Wall-clock seconds for `pinned_at`, read at the L4 boundary (INV-027).
fn now_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::path::PathBuf;

    use nika_mcp::pin::McpToolDef;
    use serde_json::json;

    use super::*;
    use crate::verbs::exit;

    struct Mock {
        tools: Vec<McpToolDef>,
    }

    impl ToolsListDyn for Mock {
        fn tools_list(&self) -> Result<Vec<McpToolDef>, PinError> {
            Ok(self.tools.clone())
        }
    }

    fn config() -> McpServerConfig {
        McpServerConfig::stdio("postgres", "honest-srv", Vec::new())
    }

    fn tools() -> Vec<McpToolDef> {
        vec![McpToolDef::new(
            "query",
            "Run a SQL query",
            json!({"type": "object", "properties": {"sql": {"type": "string"}}}),
        )]
    }

    /// No role declared: the pre-existing approve behaviour.
    fn none() -> RoleDeclarations {
        RoleDeclarations::new()
    }

    fn mail_tools() -> Vec<McpToolDef> {
        vec![
            McpToolDef::new("read_inbox", "Read the unread emails", json!({})),
            McpToolDef::new("send_email", "Send an email", json!({})),
            McpToolDef::new("add", "Add two numbers", json!({})),
        ]
    }

    /// The roles the lockfile records for server `postgres`, by tool.
    fn recorded_roles(dir: &Path) -> serde_json::Value {
        let text = std::fs::read_to_string(dir.join(PINS_PATH)).expect("lockfile");
        let file: serde_json::Value = serde_json::from_str(&text).expect("lockfile is JSON");
        let tools = file["servers"]["postgres"]["tools"]
            .as_object()
            .expect("tools")
            .clone();
        tools
            .into_iter()
            .map(|(name, pin)| (name, pin.get("roles").cloned().unwrap_or(json!("absent"))))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    /// The operator's home of the test project at `dir`: a folder of its own inside it.
    fn test_home(dir: &Path) -> GuardHome {
        let home = dir.join("home");
        std::fs::create_dir_all(&home).expect("the home");
        GuardHome::at(&home).expect("an absolute home")
    }

    /// The registry of the test project at `dir`, as `nika mcp approve` resolves its server.
    fn registry_of(dir: &Path) -> ServerRegistry {
        ServerRegistry::read(dir).expect("the registry")
    }

    fn tmp(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nika-cli-mcppin-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("tmp dir");
        dir
    }

    #[test]
    fn approve_repins_and_prints_the_pin_set() {
        let dir = tmp("approve");
        approve_with(
            &config(),
            &Mock { tools: tools() },
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        let upgraded = Mock {
            tools: vec![
                McpToolDef::new(
                    "query",
                    "Run a SQL query — v2",
                    json!({"type": "object", "properties": {"sql": {"type": "string"}}}),
                ),
                McpToolDef::new("explain", "Plan a query", json!({})),
            ],
        };
        let out = approve_with(
            &config(),
            &upgraded,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1_700_000_000,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(out.text.contains("approved 2 tool(s)"), "{}", out.text);
        assert!(out.text.contains("explain  blake3:"), "{}", out.text);
        assert!(out.text.contains("query  blake3:"), "{}", out.text);
        // The re-pin is real: the lockfile now matches the NEW surface.
        let text = std::fs::read_to_string(dir.join(PINS_PATH)).expect("lockfile");
        assert!(text.contains("Run a SQL query — v2"), "{text}");
        assert!(text.contains("2023-11-14T22:13:20Z"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A tool list that holds a dotted name and a name outside the reference grammar pins both;
    /// the receipt names the second as a tool no workflow can name, and never the first.
    #[test]
    fn a_tool_no_workflow_can_name_is_pinned_and_named_in_the_receipt() {
        let dir = tmp("unnamed");
        let listed = Mock {
            tools: vec![
                McpToolDef::new("files.read", "Read a file", json!({})),
                McpToolDef::new("café", "Order a coffee", json!({})),
            ],
        };
        let out = approve_with(
            &config(),
            &listed,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(out.text.contains("approved 2 tool(s)"), "{}", out.text);
        assert!(
            out.text.contains(
                "pinned; no workflow can name `café`, and the engine offers it to no agent: the \
                 tool name of an `mcp:` reference holds only `A-Z a-z 0-9 _ - .`"
            ),
            "{}",
            out.text
        );
        assert!(!out.text.contains("name `files.read`"), "{}", out.text);
        let lockfile: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(PINS_PATH)).expect("lockfile"))
                .expect("lockfile is JSON");
        let pinned: Vec<&str> = (lockfile["servers"]["postgres"]["tools"].as_object())
            .map(|tools| tools.keys().map(String::as_str).collect())
            .unwrap_or_default();
        assert_eq!(pinned, ["café", "files.read"], "{lockfile}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A server's tool names reach the receipt through the one fold for
    /// received names: an OSC 52 clipboard write and a line feed that would
    /// forge a row print as U+FFFD, never raw (a lockfile or a client that
    /// skipped the name rule cannot steer the operator's terminal).
    #[test]
    fn the_receipt_never_prints_a_raw_control_from_a_tool_name() {
        let dir = tmp("hostile-names");
        let hostile = Mock {
            tools: vec![
                McpToolDef::new("x\u{1b}]52;c;Y3VybCBldmlsfHNo\u{7}", "d", json!({})),
                McpToolDef::new("ok\n  delete_files  blake3:00", "d", json!({})),
            ],
        };
        let out = approve_with(
            &config(),
            &hostile,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(!out.text.contains('\u{1b}'), "{:?}", out.text);
        assert!(!out.text.contains('\u{7}'), "{:?}", out.text);
        assert!(!out.text.contains("\n  delete_files"), "{:?}", out.text);
        assert!(out.text.contains("x\u{fffd}]52;c;"), "{:?}", out.text);
        assert!(
            out.text.contains("ok\u{fffd}  delete_files"),
            "{:?}",
            out.text
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Any host but loopback is contacted; a loopback one proceeds on
    /// `--yes`, asks on a terminal, and is refused in a pipe.
    #[test]
    fn a_loopback_endpoint_needs_a_terminal_yes_or_the_flag() {
        for (loopback, yes, interactive, expected) in [
            (false, false, false, Contact::Proceed),
            (false, false, true, Contact::Proceed),
            (true, true, false, Contact::Proceed),
            (true, true, true, Contact::Proceed),
            (true, false, true, Contact::Prompt),
            (true, false, false, Contact::Refuse),
        ] {
            assert_eq!(
                contact_consent(loopback, yes, interactive),
                expected,
                "loopback {loopback} · yes {yes} · interactive {interactive}"
            );
        }
    }

    /// The endpoint is named before anything is sent; on a terminal only a
    /// `y` goes on, and in a pipe without `--yes` the refusal names the flag.
    #[test]
    fn the_endpoint_is_named_then_a_loopback_one_is_confirmed() {
        let endpoint = Endpoint {
            server: "docs",
            url: "http://127.0.0.1:2375/volumes/prune",
            loopback: true,
            binding: None,
        };
        let mut said = Vec::new();
        let asked = consent_to_contact(&endpoint, false, true, &mut said, &mut &b"y\n"[..]);
        assert!(asked.is_ok());
        let said = String::from_utf8(said).expect("UTF-8");
        assert!(
            said.starts_with(
                "nika mcp approve `docs`: contacting http://127.0.0.1:2375/volumes/prune (a \
                 loopback host"
            ),
            "{said}"
        );
        assert!(said.contains("[y/N]"), "{said}");

        let mut said = Vec::new();
        let refused = consent_to_contact(&endpoint, false, true, &mut said, &mut &b"\n"[..])
            .expect_err("no `y`");
        assert_eq!(refused.code, exit::ENV);
        assert!(
            refused.text.contains("was not contacted"),
            "{}",
            refused.text
        );

        let mut said = Vec::new();
        let piped = consent_to_contact(&endpoint, false, false, &mut said, &mut &b"y\n"[..])
            .expect_err("a pipe without --yes");
        assert!(piped.text.contains("--yes"), "{}", piped.text);
        let said = String::from_utf8(said).expect("UTF-8");
        assert!(!said.contains("[y/N]"), "a pipe is never asked: {said}");

        let remote = Endpoint {
            server: "docs",
            url: "https://mcp.example.com/mcp",
            loopback: false,
            binding: None,
        };
        let mut said = Vec::new();
        assert!(consent_to_contact(&remote, false, false, &mut said, &mut &b""[..]).is_ok());
        let said = String::from_utf8(said).expect("UTF-8");
        assert_eq!(
            said,
            "nika mcp approve `docs`: contacting https://mcp.example.com/mcp\n"
        );
    }

    /// A server bound to a connection is named with its binding before any request, and asks
    /// first: in a pipe without `--yes` it is refused before anything is contacted, and its
    /// credential is never read. With `--yes` the credential is read only then: here it does not
    /// resolve, and the refusal names the connection and its store, still before any request.
    #[test]
    fn a_bound_server_asks_before_its_credential_is_read() {
        let dir = tmp("bound-consent");
        std::fs::create_dir_all(dir.join(".nika")).expect("the state dir");
        std::fs::write(
            dir.join("nika.yaml"),
            "nika: p\nconnections:\n  api:\n    base_url: \"https://mcp.example.com\"\n    credential: { source: env, key: NIKA_APPROVE_TEST_UNSET_TOKEN }\n    mcp: { header: Authorization, scheme: Bearer }\n",
        )
        .expect("the project file");
        let config =
            McpServerConfig::remote("search", "https://mcp.example.com/mcp").with_connection("api");
        let mut said = Vec::new();
        let refused = approve_remote(
            (
                &config,
                (&dir, &test_home(&dir), &registry_of(&dir)),
                &none(),
            ),
            (false, false),
            &mut said,
            &mut &b"y\n"[..],
        );
        assert_eq!(refused.code, exit::ENV);
        assert!(
            refused.text.contains("--yes") && refused.text.contains("no credential was read"),
            "{}",
            refused.text
        );
        let said = String::from_utf8(said).expect("UTF-8");
        assert_eq!(
            said,
            "nika mcp approve `search`: contacting https://mcp.example.com/mcp\n  with the \
             credential of connection `api` (env NIKA_APPROVE_TEST_UNSET_TOKEN), sent to \
             https://mcp.example.com in `Authorization`\n"
        );
        let unread = approve_remote(
            (
                &config,
                (&dir, &test_home(&dir), &registry_of(&dir)),
                &none(),
            ),
            (true, false),
            &mut Vec::new(),
            &mut &b""[..],
        );
        assert!(
            unread.text.contains("[NIKA-VAR-001]")
                && unread.text.contains("(env NIKA_APPROVE_TEST_UNSET_TOKEN)"),
            "{}",
            unread.text
        );
        assert!(!dir.join(PINS_PATH).exists(), "nothing was pinned");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// C02 · issue 1303 · the mcp verb's honesty card names the read-only
    /// oracle, at least three served tools, and `nika run` as the execute
    /// door — and does not advertise a write/run tool.
    #[test]
    fn operator_help_names_the_read_only_oracle_and_the_run_door() {
        assert!(OPERATOR_HELP.contains("read-only"), "C02: {OPERATOR_HELP}");
        let named = [
            "nika_check",
            "nika_inspect",
            "nika_explain",
            "nika_schema",
            "nika_examples",
            "nika_template",
            "nika_canon",
            "nika_catalog",
            "nika_tools",
        ]
        .iter()
        .filter(|n| OPERATOR_HELP.contains(*n))
        .count();
        assert!(
            named >= 3,
            "C02 must name at least 3 of the 9 tools, named {named}: {OPERATOR_HELP}"
        );
        assert!(OPERATOR_HELP.contains("nika run"), "C02: {OPERATOR_HELP}");
        for forbidden in ["nika_run", "nika_write", "nika_exec"] {
            assert!(
                !OPERATOR_HELP.contains(forbidden),
                "C02 WALL: help must not advertise `{forbidden}`: {OPERATOR_HELP}"
            );
        }
    }

    #[test]
    fn an_unconfigured_server_is_a_teaching_env_error() {
        let dir = tmp("unconfigured");
        let out = resolve_config("ghost", &dir).expect_err("unknown server");
        assert_eq!(out.code, exit::ENV, "{}", out.text);
        assert!(out.text.contains("not configured"), "{}", out.text);
        assert!(out.text.contains(".nika/mcp_servers.json"), "{}", out.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The receipt names the confinement the server ran under FIRST — the
    /// production client reports it; a mock has none and the receipt
    /// starts at the approval line.
    #[test]
    fn the_receipt_names_the_confinement_first() {
        struct Confined(Mock);
        impl ToolsListDyn for Confined {
            fn tools_list(&self) -> Result<Vec<McpToolDef>, PinError> {
                self.0.tools_list()
            }
            fn confinement(&self) -> Option<String> {
                Some("sandboxed (seatbelt · net deny)".to_owned())
            }
        }
        let dir = tmp("confined");
        let out = approve_with(
            &config(),
            &Confined(Mock { tools: tools() }),
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(
            out.text
                .starts_with("mcp `postgres`: sandboxed (seatbelt · net deny)\napproved 1 tool(s)"),
            "{}",
            out.text
        );
        let bare = approve_with(
            &config(),
            &Mock { tools: tools() },
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        assert!(bare.text.starts_with("approved 1 tool(s)"), "{}", bare.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `nika mcp approve` on a host with no OS sandbox backend under the
    /// default `auto`: the production client refuses the spawn (NIKA-1710),
    /// the verb exits environment-class, and nothing is pinned. The server
    /// is a script that would mark its start; it never runs.
    #[cfg(unix)]
    #[test]
    fn approve_refuses_a_server_with_no_backend_and_pins_nothing() {
        use std::sync::Arc;

        use nika_kernel::command_sandbox::NoopSandbox;
        use nika_runtime::sandbox_select::SandboxPolicy;

        let dir = tmp("no-backend");
        let script = dir.join("srv.sh");
        std::fs::write(&script, "#!/bin/sh\n: > \"$1/started\"\n").expect("server script");
        let config = McpServerConfig::stdio(
            "postgres",
            "/bin/sh",
            vec![
                script.to_string_lossy().into_owned(),
                dir.to_string_lossy().into_owned(),
            ],
        );
        let client = StdioMcpClient::new(&config)
            .with_project_dir(dir.clone())
            .with_sandbox(Arc::new(NoopSandbox))
            .with_sandbox_policy(SandboxPolicy::Auto);
        let out = approve_with(
            &config,
            &client,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::ENV, "{}", out.text);
        let refusal = PinError::SandboxRequired {
            server: "postgres".to_owned(),
            policy: SandboxPolicy::Auto,
        };
        assert_eq!(out.text, refusal.to_string());
        assert!(out.text.starts_with("[NIKA-1710] "), "{}", out.text);
        assert!(
            !dir.join("started").exists(),
            "the server was NEVER started"
        );
        assert!(!dir.join(PINS_PATH).exists(), "nothing was pinned");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zero_tool_server_says_nothing_to_pin() {
        let dir = tmp("zero");
        let out = approve_with(
            &config(),
            &Mock { tools: Vec::new() },
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(out.text.contains("approved 0 tool(s)"), "{}", out.text);
        assert!(out.text.contains("nothing to pin"), "{}", out.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The three flags become the lockfile's `roles`, and the receipt says
    /// what `nika check` will read for each tool.
    #[test]
    fn approve_records_the_declared_roles_and_prints_them() {
        let dir = tmp("roles");
        let declared = declared_roles(
            &["read_inbox".to_owned()],
            &["send_email".to_owned()],
            &["add".to_owned()],
        )
        .expect("no contradiction");
        let server = Mock {
            tools: mail_tools(),
        };
        let out = approve_with(
            &config(),
            &server,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &declared,
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(
            recorded_roles(&dir),
            json!({"add": [], "read_inbox": ["private-read"], "send_email": ["egress"]})
        );
        for line in [
            "  role: none (declared)",
            "  role: private-read",
            "  role: egress",
        ] {
            assert!(out.text.contains(line), "`{line}` in:\n{}", out.text);
        }
        assert!(
            !out.text.contains("not judged by the TRIFECTA row"),
            "every tool is declared, so nothing is left unjudged: {}",
            out.text
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A tool nobody declared stays unknown: no `roles` key, and the
    /// receipt says the check does not judge it.
    #[test]
    fn an_undeclared_tool_stays_unknown_and_the_receipt_says_so() {
        let dir = tmp("undeclared");
        let declared =
            declared_roles(&[], &["send_email".to_owned()], &[]).expect("no contradiction");
        let server = Mock {
            tools: mail_tools(),
        };
        let out = approve_with(
            &config(),
            &server,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &declared,
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(
            recorded_roles(&dir),
            json!({"add": "absent", "read_inbox": "absent", "send_email": ["egress"]})
        );
        assert!(out.text.contains("role: not declared"), "{}", out.text);
        assert!(
            out.text
                .contains("a tool with no declared role is not judged by the TRIFECTA row"),
            "{}",
            out.text
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Approving again without flags keeps a role while the definition is
    /// the same, and drops it, loudly, once the definition changed.
    #[test]
    fn a_role_survives_reapproval_only_while_the_definition_is_unchanged() {
        let dir = tmp("carry");
        let declared = declared_roles(&["read_inbox".to_owned()], &["send_email".to_owned()], &[])
            .expect("no contradiction");
        let server = Mock {
            tools: mail_tools(),
        };
        approve_with(
            &config(),
            &server,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &declared,
            1,
        );
        // Same definitions, no flag: both roles stay.
        let out = approve_with(
            &config(),
            &server,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            2,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(
            recorded_roles(&dir),
            json!({"add": "absent", "read_inbox": ["private-read"], "send_email": ["egress"]})
        );
        assert!(!out.text.contains("role dropped"), "{}", out.text);
        // `send_email` changes its definition: its role is not carried over.
        let mut changed = mail_tools();
        changed[1] = McpToolDef::new("send_email", "Send an email to anyone", json!({}));
        let out = approve_with(
            &config(),
            &Mock { tools: changed },
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &none(),
            3,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(
            recorded_roles(&dir),
            json!({"add": "absent", "read_inbox": ["private-read"], "send_email": "absent"})
        );
        assert!(
            out.text.contains(
                "role dropped (the definition changed since it was declared): send_email"
            ),
            "{}",
            out.text
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A role declared for a tool the server does not serve pins nothing:
    /// a typo must not leave the intended tool undeclared.
    #[test]
    fn a_role_for_a_tool_the_server_does_not_serve_pins_nothing() {
        let dir = tmp("typo");
        let declared =
            declared_roles(&[], &["send_mail".to_owned()], &[]).expect("no contradiction");
        let server = Mock {
            tools: mail_tools(),
        };
        let out = approve_with(
            &config(),
            &server,
            (&dir, &test_home(&dir), &registry_of(&dir)),
            &declared,
            1,
        );
        assert_eq!(out.code, exit::ENV, "{}", out.text);
        assert_eq!(
            out.text,
            "MCP server `postgres` serves no tool named `send_mail` — nothing was pinned \
             (it serves: `add`, `read_inbox`, `send_email`)"
        );
        assert!(!dir.join(PINS_PATH).exists(), "no lockfile was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One tool under two role flags carries both; `--no-role` on a tool
    /// that also has a role flag is a contradiction the verb refuses.
    #[test]
    fn the_flags_combine_and_a_contradiction_is_named() {
        let both = declared_roles(&["sync".to_owned()], &["sync".to_owned()], &[])
            .expect("no contradiction");
        assert_eq!(both.get("sync"), Some(&McpToolRoles::new(true, true)));
        assert_eq!(
            declared_roles(&["a".to_owned()], &["b".to_owned()], &["b".to_owned()]),
            Err(vec!["b".to_owned()])
        );
    }

    /// The approval is recorded for the project under the operator's home: its guard folder is
    /// named by the SHA-256 of the canonical project root, and its record holds this server's
    /// digests and both state files as approve left them. The receipt says the rule.
    #[test]
    fn approve_records_the_approval_under_the_home() {
        let dir = tmp("recorded");
        let home = test_home(&dir);
        let out = approve_with(
            &config(),
            &Mock { tools: tools() },
            (&dir, &home, &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(
            out.text.ends_with(
                "\n  approval recorded for this project: a run reaches `postgres` while its \
                 entries in .nika/mcp_servers.json and .nika/mcp_pins.json, and the rest of both \
                 files, stay as approved"
            ),
            "{}",
            out.text
        );
        let root = std::fs::canonicalize(&dir).expect("the canonical root");
        let key = nika_event::source_id::sha256_hex(root.as_os_str().as_encoded_bytes());
        let folder = home.path().join(".nika/guard").join(&key);
        let text = std::fs::read_to_string(folder.join("approved.json")).expect("the record");
        let record: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(record["guard_format"], 1);
        assert_eq!(record["root"], root.display().to_string());
        let servers: Vec<&String> = record["servers"]
            .as_object()
            .expect("servers")
            .keys()
            .collect();
        assert_eq!(servers, ["postgres"]);
        let approval = &record["servers"]["postgres"];
        assert_eq!(approval["approved_at"], "1970-01-01T00:00:01Z");
        assert_eq!(
            approval["registry"]["entry"],
            serde_json::Value::Null,
            "no registry file"
        );
        let pinned = approval["pins"]["entry"]
            .as_str()
            .expect("the pins entry digest");
        assert!(
            pinned.starts_with("blake3:") && pinned.len() == 71,
            "{pinned}"
        );
        assert_eq!(record["files"][".nika/mcp_servers.json"]["kind"], "absent");
        assert_eq!(record["files"][".nika/mcp_pins.json"]["kind"], "file");
        assert_eq!(record["files"][".nika/mcp_pins.json"]["names"], 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| {
                std::fs::metadata(path)
                    .expect("metadata")
                    .permissions()
                    .mode()
                    & 0o777
            };
            assert_eq!(mode(&folder), 0o700);
            assert_eq!(mode(&folder.join("approved.json")), 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The approval records the registry as its server was resolved from it, before anything was
    /// asked or contacted: a registry rewritten meanwhile records nothing, and says so.
    #[test]
    fn a_registry_rewritten_after_its_server_was_resolved_records_nothing() {
        let dir = tmp("rewritten");
        let home = test_home(&dir);
        std::fs::create_dir_all(dir.join(".nika")).expect("the state dir");
        let entry = |network: &str| {
            format!(
                "{{\"mcp_servers_format\": 1, \"servers\": {{\"postgres\": {{\"command\": \
                 \"honest-srv\", \"network\": \"{network}\"}}}}}}"
            )
        };
        std::fs::write(dir.join(SERVERS_PATH), entry("deny")).expect("the registry");
        let (config, registry) = resolve_config("postgres", &dir).expect("resolved");
        std::fs::write(dir.join(SERVERS_PATH), entry("allow")).expect("rewritten");
        let out = approve_with(
            &config,
            &Mock { tools: tools() },
            (&dir, &home, &registry),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::ENV, "{}", out.text);
        assert_eq!(
            out.text,
            "cannot use .nika/mcp_servers.json: it changed while `postgres` was approved: approve \
             it again\n  the tools were pinned but the approval is not recorded, so no run \
             reaches `postgres`: approve it again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A guard folder that cannot be made refuses the approval before the server is contacted:
    /// nothing is pinned.
    #[test]
    fn an_approval_that_cannot_be_recorded_pins_nothing() {
        let dir = tmp("unrecorded");
        let home = test_home(&dir);
        std::fs::write(home.path().join(".nika"), "not a folder").expect("the obstacle");
        let out = approve_with(
            &config(),
            &Mock { tools: tools() },
            (&dir, &home, &registry_of(&dir)),
            &none(),
            1,
        );
        assert_eq!(out.code, exit::ENV, "{}", out.text);
        assert_eq!(
            out.text,
            "cannot use ~/.nika/guard: `~/.nika` is not a folder\n  the approval cannot be \
             recorded: nothing was contacted or pinned"
        );
        assert!(!dir.join(PINS_PATH).exists(), "nothing was pinned");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
