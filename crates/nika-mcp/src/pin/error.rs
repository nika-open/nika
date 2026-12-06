// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The pin family's refusals (`NIKA-MCP-*`): their codes, their transience
//! and their words.

use std::path::PathBuf;

use nika_kernel::ai::text::shown;
use nika_runtime::sandbox_select::{SandboxPolicy, SandboxPolicyParseError};
use serde_json::Value;

use super::ServerDrift;

/// Pinning failures — the `NIKA-MCP` wire family (spec 05 §families), same
/// string-code posture as `nika_registry_client::RegistryError`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PinError {
    /// The server could not be reached or answered no usable reply
    /// (NIKA-MCP-001 · not configured / not reachable).
    Transport {
        /// The configured server name.
        server: String,
        /// What failed (spawn · write · timeout · EOF mid-handshake).
        why: String,
    },
    /// The server answered, but the `tools/list` payload is not vettable
    /// (NIKA-MCP-002 · the tool surface failed).
    Malformed {
        /// The configured server name.
        server: String,
        /// What shape was expected.
        why: String,
    },
    /// The served tool definitions differ from the approved pins
    /// (NIKA-MCP-003 · the rug-pull refusal · fail closed).
    Drift(ServerDrift),
    /// The pin lockfile exists but cannot be trusted (NIKA-MCP-004 · never
    /// a silent re-TOFU — a rewritten lockfile is itself the tamper signal).
    Corrupt {
        /// The lockfile path.
        path: PathBuf,
        /// What failed (parse · format version · entry/pin mismatch).
        why: String,
    },
    /// The server has no usable transport configured yet (NIKA-MCP-001 ·
    /// it cannot be pinned this way).
    Unsupported {
        /// The configured server name.
        server: String,
        /// What is missing.
        why: String,
    },
    /// The OS sandbox refused the spawn (NIKA-MCP-005 · fail closed — a
    /// server that cannot be confined is NEVER run unconfined as a fallback;
    /// no process was started).
    Sandbox {
        /// The configured server name.
        server: String,
        /// What the sandbox refused (an unavailable mechanism · an
        /// un-expressible profile).
        why: String,
    },
    /// The sandbox policy refused to start the server (NIKA-1710 · the
    /// `exec` verb's refusal family): no OS sandbox backend on this host,
    /// and `NIKA_SANDBOX` is `auto` (the default) or `require`. A server
    /// always runs inside a boundary (the project tree · its `network`
    /// arm), so it is judged as an `exec:` child under `permits:`. No
    /// process was started; `NIKA_SANDBOX=off` is the explicit waiver.
    SandboxRequired {
        /// The configured server name.
        server: String,
        /// The policy the spawn was judged under.
        policy: SandboxPolicy,
    },
    /// `NIKA_SANDBOX` holds anything but `auto | require | off`
    /// (NIKA-1711 · the knob's own refusal): a mistyped security knob
    /// starts no server, confined or not, and never falls back to `auto`.
    SandboxPolicyInvalid {
        /// The configured server name.
        server: String,
        /// The parse failure (it carries the value as written).
        error: SandboxPolicyParseError,
    },
    /// Local I/O on the lockfile failed (environment class — no spec code,
    /// the same posture as the registry client's `Env`).
    Io {
        /// The file touched.
        path: PathBuf,
        /// The OS error.
        why: String,
    },
    /// A run named a tool the operator never approved (NIKA-MCP-006 · the
    /// approved-only law of the runtime dispatch): the server has no pins
    /// at all, or the named tool is outside its pinned set. Refused BEFORE
    /// any spawn — `nika mcp approve <server>` is the remediation.
    Unapproved {
        /// The configured server name.
        server: String,
        /// The tool the run named.
        tool: String,
        /// The tool names currently pinned for the server (empty = never
        /// approved).
        pinned: Vec<String>,
    },
    /// A run named a tool of a server whose approval is not on record for
    /// this project as its files are now (NIKA-MCP-006 · the approved-only
    /// law): no approval was recorded, or its entry in
    /// `.nika/mcp_servers.json` or `.nika/mcp_pins.json`, or anything in
    /// either file outside the server entries, changed since. Refused BEFORE
    /// any spawn or request — `nika mcp approve <server>` records it again.
    #[non_exhaustive]
    Unrecorded {
        /// The configured server name.
        server: String,
        /// The tool the run named.
        tool: String,
        /// Why the approval does not hold.
        why: String,
    },
    /// A remote server's registry entry is refused before any request
    /// (NIKA-MCP-007 · spec 02 §Remote MCP servers): its `url` breaks the
    /// URL rules, the catalog entry it binds for its price is not one the
    /// engine's catalog holds or has remote URLs that do not include its
    /// `url` (ADR-159), or the connection it names is missing, has no `mcp`
    /// presentation, sets a header the MCP transport owns, or sits on
    /// another origin. `why` never quotes the URL as written: a refused one
    /// may carry userinfo or a query.
    #[non_exhaustive]
    Refused {
        /// The configured server name.
        server: String,
        /// Which rule the entry breaks.
        why: String,
    },
    /// A remote server answered `401` or `403` (NIKA-MCP-001, never
    /// transient): it refused the credential the connection sent, or asks
    /// for an authorization this engine does not perform. No URL its answer
    /// names is followed, requested or printed.
    #[non_exhaustive]
    Unauthorized {
        /// The configured server name.
        server: String,
        /// The HTTP status it answered.
        status: u16,
        /// The authentication scheme its `WWW-Authenticate` challenge names
        /// (`Bearer`, `Basic`…), when that is a token: never its parameters,
        /// a URL among them.
        scheme: Option<String>,
        /// The connection whose credential the request carried, and the
        /// header it rode; `None` for a server bound to no connection.
        sent: Option<(String, String)>,
    },
    /// The credential of the connection a remote server is bound to did not
    /// resolve (NIKA-VAR-001, never transient · ADR-158 §4): the call fails
    /// before any request. `why` names the connection and its store, never a
    /// value.
    #[non_exhaustive]
    Unresolved {
        /// The configured server name.
        server: String,
        /// Which connection did not resolve, and from which store.
        why: String,
    },
    /// A remote server bound to a connection sent its credential back
    /// (NIKA-SEC-019, never transient · ADR-158 §5): in a tool definition or
    /// in what it says about itself, refused whatever `on_echo` says (nothing
    /// is pinned or called), or in a call's answer under `on_echo: fail`.
    /// `why` names the connection, the count and the forms, never the value.
    #[non_exhaustive]
    Echoed {
        /// The configured server name.
        server: String,
        /// Where the credential came back, and how often.
        why: String,
    },
    /// A remote `tools/call` failed after its request left the machine
    /// (NIKA-MCP-002, never transient): the server may have acted on it, so
    /// the call is never sent again and its result is unknown.
    #[non_exhaustive]
    CallFailed {
        /// The configured server name.
        server: String,
        /// What failed once the request was sent.
        why: String,
    },
    /// A remote server could not be reached, or a request did not complete
    /// before it was sent (NIKA-MCP-001, transient · spec 02 §Remote MCP
    /// servers): a name that does not resolve, a refused connection, a TLS
    /// failure, a server error at the handshake, or a call the session's I/O
    /// thread never took. Its hint names the entry's `url`, where a stdio
    /// failure's names its command.
    #[non_exhaustive]
    RemoteTransport {
        /// The configured server name.
        server: String,
        /// What failed.
        why: String,
    },
    /// A run does not reach this server (NIKA-MCP-001, never transient): a
    /// remote server bound to a connection the check that admitted the run
    /// did not bind, or any remote server of a plane no run lent a network
    /// boundary. Nothing is sent to it.
    #[non_exhaustive]
    RunUnsupported {
        /// The configured server name.
        server: String,
        /// Why a run does not reach it.
        why: String,
    },
    /// A remote server answered the handshake in a way this client never
    /// accepts (NIKA-MCP-001, never transient · ADR-158 §2): another protocol
    /// revision, a refusal of `initialize` with `400`, `404` or `405` (a
    /// server at another revision, or one that offers only the deprecated
    /// HTTP+SSE transport), a redirect, or a session id this client refuses.
    /// The same request gets the same answer, so a `retry:` never sends it
    /// again.
    #[non_exhaustive]
    RemoteIncompatible {
        /// The configured server name.
        server: String,
        /// What the server answered.
        why: String,
    },
    /// The network boundary refused a remote request before it was sent, as
    /// it refuses a fetch to that host, under the fetch's own code: the SSRF
    /// floor (NIKA-SEC-005), a host outside the declared boundary or a
    /// redirect that would resend a secret (NIKA-SEC-004), a connection's
    /// request off its origin (NIKA-SEC-017), a header the transport keeps
    /// (NIKA-SEC-018). A security refusal: never transient.
    #[non_exhaustive]
    NetRefused {
        /// The configured server name.
        server: String,
        /// The fetch's code for the same refusal.
        code: &'static str,
        /// What the boundary refused.
        why: String,
    },
}

impl PinError {
    /// The contract-allocated wire code, when this refusal has one.
    #[must_use]
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Transport { .. }
            | Self::RemoteTransport { .. }
            | Self::RemoteIncompatible { .. }
            | Self::RunUnsupported { .. }
            | Self::Unsupported { .. }
            | Self::Unauthorized { .. } => Some("NIKA-MCP-001"),
            Self::NetRefused { code, .. } => Some(*code),
            Self::Unresolved { .. } => Some("NIKA-VAR-001"),
            Self::Echoed { .. } => Some("NIKA-SEC-019"),
            Self::Malformed { .. } | Self::CallFailed { .. } => Some("NIKA-MCP-002"),
            Self::Drift(_) => Some("NIKA-MCP-003"),
            Self::Corrupt { .. } => Some("NIKA-MCP-004"),
            Self::Sandbox { .. } => Some("NIKA-MCP-005"),
            Self::SandboxRequired { .. } => Some("NIKA-1710"),
            Self::SandboxPolicyInvalid { .. } => Some("NIKA-1711"),
            Self::Unapproved { .. } | Self::Unrecorded { .. } => Some("NIKA-MCP-006"),
            Self::Refused { .. } => Some("NIKA-MCP-007"),
            Self::Io { .. } => None,
        }
    }

    /// Whether a `retry:` may send a call that failed this way again. Only a
    /// transport failure is: the stdio client's dead pipe (its class is
    /// unchanged), and a remote request that did not complete before it left
    /// the machine. A remote call that failed once its request was sent
    /// ([`Self::CallFailed`]), a handshake answer this client never accepts
    /// ([`Self::RemoteIncompatible`]), an authorization refusal
    /// ([`Self::Unauthorized`]), a network-boundary refusal
    /// ([`Self::NetRefused`]) and every other refusal are not (ADR-158 §8).
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Transport { .. } | Self::RemoteTransport { .. })
    }
}

impl std::fmt::Display for PinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport { server, why } => write!(
                f,
                "[NIKA-MCP-001] MCP server `{server}` is not reachable: {why}\n  \
                 check the entry in .nika/mcp_servers.json (command · args), then retry"
            ),
            Self::Malformed { server, why } => write!(
                f,
                "[NIKA-MCP-002] MCP server `{server}` answered in a shape this engine cannot vet: {why}\n  \
                 an unvettable answer is refused, never skipped"
            ),
            Self::Drift(drift) => write!(f, "[NIKA-MCP-003] {drift}"),
            Self::Corrupt { path, why } => write!(
                f,
                "[NIKA-MCP-004] the MCP pin lockfile cannot be trusted: {why}\n  \
                 file: {}\n  \
                 it was NOT rewritten and nothing was re-pinned — a corrupt or hand-edited lockfile is itself a tamper signal.\n  \
                 to re-enroll, delete that file deliberately,\n  \
                 then re-approve every server: nika mcp approve <server>",
                path.display()
            ),
            Self::Unsupported { server, why } => write!(
                f,
                "[NIKA-MCP-001] MCP server `{server}` cannot be pinned: {why}"
            ),
            Self::Sandbox { server, why } => write!(
                f,
                "[NIKA-MCP-005] MCP server `{server}` could not be confined by the OS sandbox: {why}\n  \
                 the server was NOT started — running an MCP server unconfined is never the fallback.\n  \
                 check that the platform sandbox is present (sandbox-exec on macOS · bwrap on Linux) \
                 and that the project path can be confined, then retry"
            ),
            Self::SandboxRequired { server, policy } => write!(
                f,
                "[NIKA-1710] MCP server `{server}` was NOT started: no OS sandbox backend on this \
                 host can confine it to the project tree, and NIKA_SANDBOX={} refuses to run it \
                 unconfined\n  {} · or set NIKA_SANDBOX=off to start it unconfined: the waiver \
                 is named on every connect and attested on the run journal",
                policy.as_str(),
                host_sandbox_fix()
            ),
            Self::SandboxPolicyInvalid { server, error } => write!(
                f,
                "[NIKA-1711] MCP server `{server}` was NOT started: invalid {} value {:?} — \
                 expected auto | require | off\n  a mistyped security knob refuses rather than \
                 defaults: fix the value, then retry",
                SandboxPolicy::ENV_VAR,
                error.0
            ),
            Self::Io { path, why } => {
                write!(f, "cannot use {}: {why}", path.display())
            }
            Self::Unapproved {
                server,
                tool,
                pinned,
            } if pinned.is_empty() => write!(
                f,
                "[NIKA-MCP-006] MCP server `{server}` is declared but not approved — no tool definition is pinned, so `{}` cannot run\n  \
                 review its tools and approve them: nika mcp approve {server}",
                shown(tool)
            ),
            Self::Unapproved {
                server,
                tool,
                pinned,
            } => write!(
                f,
                "[NIKA-MCP-006] MCP tool `{}` is not in the approved pin set of server `{server}` (pinned: {})\n  \
                 if the server now serves it, review and re-pin: nika mcp approve {server}",
                shown(tool),
                shown(&pinned.join(" · "))
            ),
            Self::Unrecorded { server, tool, why } => write!(
                f,
                "[NIKA-MCP-006] MCP server `{server}` is not approved for this project as its \
                 files are now ({why}), so `{}` cannot run\n  review the server and approve it \
                 again: nika mcp approve {server}",
                shown(tool)
            ),
            // A remote server's refusals: written by their own words, above.
            Self::Refused { .. }
            | Self::Unauthorized { .. }
            | Self::Unresolved { .. }
            | Self::Echoed { .. }
            | Self::CallFailed { .. }
            | Self::RemoteTransport { .. }
            | Self::RemoteIncompatible { .. }
            | Self::RunUnsupported { .. }
            | Self::NetRefused { .. } => self.remote_words().map_or(Ok(()), |words| words.write(f)),
        }
    }
}

impl PinError {
    /// A remote server's refusal, borrowed for its words; `None` for any other.
    fn remote_words(&self) -> Option<RemoteWords<'_>> {
        Some(match self {
            Self::Refused { server, why } => RemoteWords::Refused { server, why },
            Self::Unauthorized {
                server,
                status,
                scheme,
                sent,
            } => RemoteWords::Unauthorized {
                server,
                status: *status,
                scheme: scheme.as_deref(),
                sent: (sent.as_ref()).map(|(name, header)| (name.as_str(), header.as_str())),
            },
            Self::Unresolved { server, why } => RemoteWords::Unresolved { server, why },
            Self::Echoed { server, why } => RemoteWords::Echoed { server, why },
            Self::CallFailed { server, why } => RemoteWords::CallFailed { server, why },
            Self::RemoteTransport { server, why } => RemoteWords::Transport { server, why },
            Self::RemoteIncompatible { server, why } => RemoteWords::Incompatible { server, why },
            Self::RunUnsupported { server, why } => RemoteWords::NotRun { server, why },
            Self::NetRefused { server, code, why } => RemoteWords::NetRefused { server, code, why },
            _ => return None,
        })
    }
}

impl std::error::Error for PinError {}

/// A remote server's refusal, borrowed for its words (ADR-158): apart so
/// that the one `Display` stays short, and matched whole, so a refusal is
/// never written empty.
enum RemoteWords<'a> {
    /// [`PinError::Refused`].
    Refused { server: &'a str, why: &'a str },
    /// [`PinError::Unauthorized`].
    Unauthorized {
        server: &'a str,
        status: u16,
        scheme: Option<&'a str>,
        sent: Option<(&'a str, &'a str)>,
    },
    /// [`PinError::Unresolved`].
    Unresolved { server: &'a str, why: &'a str },
    /// [`PinError::Echoed`].
    Echoed { server: &'a str, why: &'a str },
    /// [`PinError::CallFailed`].
    CallFailed { server: &'a str, why: &'a str },
    /// [`PinError::RemoteTransport`].
    Transport { server: &'a str, why: &'a str },
    /// [`PinError::RemoteIncompatible`].
    Incompatible { server: &'a str, why: &'a str },
    /// [`PinError::RunUnsupported`].
    NotRun { server: &'a str, why: &'a str },
    /// [`PinError::NetRefused`].
    NetRefused {
        server: &'a str,
        code: &'a str,
        why: &'a str,
    },
}

impl RemoteWords<'_> {
    fn write(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused { server, why } => write!(
                f,
                "[NIKA-MCP-007] MCP server `{server}` is refused before any request: {why}\n  \
                 fix its entry in .nika/mcp_servers.json, or its connection in nika.yaml: an https \
                 URL on a domain name (plain http only on an exact loopback host) with no userinfo, \
                 query or fragment · a credential reaches a server only through a connection · a \
                 `catalog` names an entry whose remote URLs include the `url`"
            ),
            Self::Unauthorized {
                server,
                status,
                scheme,
                sent,
            } => {
                let scheme = scheme.map_or_else(
                    || "its challenge names no scheme".to_owned(),
                    |scheme| {
                        format!(
                            "scheme {}",
                            crate::session::bounded(&Value::String(scheme.to_owned()))
                        )
                    },
                );
                match sent {
                    Some((connection, header)) => write!(
                        f,
                        "[NIKA-MCP-001] MCP server `{server}` answered HTTP {status} to the \
                         credential of connection `{connection}`, sent in `{header}` ({scheme}; \
                         no OAuth flow is run, and no URL its answer names is followed)\n  \
                         check the connection's credential and its `mcp` presentation (header, \
                         scheme) in nika.yaml; nothing was retried"
                    ),
                    None => write!(
                        f,
                        "[NIKA-MCP-001] MCP server `{server}` answered HTTP {status}: it asks for \
                         an authorization this engine does not perform ({scheme}; no OAuth flow is \
                         run, and no URL its answer names is followed)\n  \
                         a server that takes a key is reached through a project connection with \
                         an `mcp` presentation; nothing was retried"
                    ),
                }
            }
            Self::Unresolved { server, why } => write!(
                f,
                "[NIKA-VAR-001] MCP server `{server}` was not called: {why}\n  \
                 nothing was sent: a server bound to a connection is never reached without its \
                 credential"
            ),
            Self::Echoed { server, why } => write!(
                f,
                "[NIKA-SEC-019] MCP server `{server}` sent its connection's credential back: \
                 {why}\n  \
                 the value was never shown; a definition that carries it is never pinned or \
                 called, and a call's answer that carries it fails under `on_echo: fail`"
            ),
            Self::CallFailed { server, why } => write!(
                f,
                "[NIKA-MCP-002] the call to MCP server `{server}` failed after its request was \
                 sent: {why}\n  \
                 the server may have acted on it, so it is not sent again: what became of it is \
                 unknown"
            ),
            Self::Transport { server, why } => write!(
                f,
                "[NIKA-MCP-001] MCP server `{server}` is not reachable: {why}\n  \
                 check the entry's `url` in .nika/mcp_servers.json: an MCP server must answer \
                 there over Streamable HTTP, at protocol revision 2025-11-25"
            ),
            Self::Incompatible { server, why } => write!(
                f,
                "[NIKA-MCP-001] MCP server `{server}` answered in a way this client never \
                 accepts: {why}\n  \
                 check the entry's `url` in .nika/mcp_servers.json: an MCP server must answer \
                 there over Streamable HTTP, at protocol revision 2025-11-25; the same request \
                 gets the same answer, so nothing was retried"
            ),
            Self::NotRun { server, why } => write!(
                f,
                "[NIKA-MCP-001] MCP server `{server}` is not reached by this run: {why}\n  \
                 a run reaches a remote server under the workflow's `permits.net.http`, and a \
                 server bound to a connection with the credential the check bound; nothing was \
                 sent"
            ),
            Self::NetRefused { server, code, why } => write!(
                f,
                "[{code}] MCP server `{server}` was refused before any request: {why}\n  \
                 the network boundary judges a remote MCP server as it judges a fetch to that \
                 host; nothing was sent"
            ),
        }
    }
}

/// The per-OS way to give this host an OS sandbox backend — the first exit
/// the NIKA-1710 spawn refusal names (the `exec` composition's refusal
/// names the same three hosts).
fn host_sandbox_fix() -> &'static str {
    if cfg!(target_os = "linux") {
        "install bubblewrap (apt install bubblewrap) and retry"
    } else if cfg!(target_os = "macos") {
        "macOS ships sandbox-exec with the OS, so a missing launcher means a broken host"
    } else {
        "this platform ships without an OS sandbox backend"
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::pin::PINS_PATH;

    /// One refusal of each `PinError` variant, for the code and explain checks below.
    fn every_refusal() -> Vec<PinError> {
        let server = || "abench".to_owned();
        let why = || "measured".to_owned();
        vec![
            PinError::Transport {
                server: server(),
                why: why(),
            },
            PinError::Malformed {
                server: server(),
                why: why(),
            },
            PinError::Drift(ServerDrift {
                server: server(),
                changed: Vec::new(),
                added: vec!["gmail_find_email".to_owned()],
                removed: Vec::new(),
            }),
            PinError::Corrupt {
                path: PathBuf::from(PINS_PATH),
                why: why(),
            },
            PinError::Unsupported {
                server: server(),
                why: why(),
            },
            PinError::Sandbox {
                server: server(),
                why: why(),
            },
            PinError::SandboxRequired {
                server: server(),
                policy: SandboxPolicy::Auto,
            },
            PinError::SandboxPolicyInvalid {
                server: server(),
                error: SandboxPolicyParseError("requrie".to_owned()),
            },
            PinError::Io {
                path: PathBuf::from(PINS_PATH),
                why: why(),
            },
            PinError::Unapproved {
                server: server(),
                tool: "gmail_find_email".to_owned(),
                pinned: Vec::new(),
            },
            PinError::Unrecorded {
                server: server(),
                tool: "gmail_find_email".to_owned(),
                why: why(),
            },
            PinError::Refused {
                server: server(),
                why: why(),
            },
            PinError::Unauthorized {
                server: server(),
                status: 401,
                scheme: Some("Bearer".to_owned()),
                sent: Some(("api".to_owned(), "Authorization".to_owned())),
            },
            PinError::Unresolved {
                server: server(),
                why: why(),
            },
            PinError::Echoed {
                server: server(),
                why: why(),
            },
            PinError::CallFailed {
                server: server(),
                why: why(),
            },
            PinError::RemoteTransport {
                server: server(),
                why: why(),
            },
            PinError::RemoteIncompatible {
                server: server(),
                why: why(),
            },
            PinError::RunUnsupported {
                server: server(),
                why: why(),
            },
            PinError::NetRefused {
                server: server(),
                code: "NIKA-SEC-005",
                why: why(),
            },
        ]
    }

    /// NIK-254 · every code a pin refusal prints is one `nika explain` answers, through the
    /// oracle's door too: the run's refusal sends the user there (`fix: nika explain <code>`).
    #[test]
    fn every_pin_refusal_code_is_explained() {
        let refusals = every_refusal();
        // No wildcard: a new variant fails to compile here until it joins the list above.
        let kinds: BTreeSet<&str> = (refusals.iter())
            .map(|refusal| match refusal {
                PinError::Transport { .. } => "transport",
                PinError::Malformed { .. } => "malformed",
                PinError::Drift(_) => "drift",
                PinError::Corrupt { .. } => "corrupt",
                PinError::Unsupported { .. } => "unsupported",
                PinError::Sandbox { .. } => "sandbox",
                PinError::SandboxRequired { .. } => "sandbox-required",
                PinError::SandboxPolicyInvalid { .. } => "sandbox-policy-invalid",
                PinError::Io { .. } => "io",
                PinError::Unapproved { .. } => "unapproved",
                PinError::Unrecorded { .. } => "unrecorded",
                PinError::Refused { .. } => "refused",
                PinError::Unauthorized { .. } => "unauthorized",
                PinError::CallFailed { .. } => "call-failed",
                PinError::RemoteTransport { .. } => "remote-transport",
                PinError::RemoteIncompatible { .. } => "remote-incompatible",
                PinError::RunUnsupported { .. } => "run-unsupported",
                PinError::NetRefused { .. } => "net-refused",
                PinError::Unresolved { .. } => "unresolved",
                PinError::Echoed { .. } => "echoed",
            })
            .collect();
        assert_eq!(kinds.len(), refusals.len(), "one refusal per variant");
        let codes: BTreeSet<&str> = refusals.iter().filter_map(PinError::code).collect();
        // The pin family's seven, the `exec` verb's sandbox-policy pair
        // (NIKA-1710 · NIKA-1711) the spawn refuses with, a fetch's security
        // code for a network-boundary refusal (NIKA-SEC-005 here), and a
        // connection's two: an unresolved credential (NIKA-VAR-001) and its
        // echo (NIKA-SEC-019).
        assert_eq!(
            codes.len(),
            12,
            "NIKA-MCP-001..007 · NIKA-1710/1711 · NIKA-SEC-005 · NIKA-VAR-001 · NIKA-SEC-019: \
             {codes:?}"
        );
        // Only a transport failure may be retried, stdio or remote before its
        // request left: a remote call that failed after it was sent, a
        // handshake answer the client never accepts, an authorization refusal
        // and a network-boundary refusal never are.
        let transient: Vec<&str> = (refusals.iter())
            .filter(|refusal| refusal.is_transient())
            .filter_map(PinError::code)
            .collect();
        assert_eq!(
            transient,
            ["NIKA-MCP-001", "NIKA-MCP-001"],
            "the two transport failures alone"
        );
        for code in codes {
            let out = nika_cli_host::explain::run_for(
                code,
                nika_cli_host::Theme::new(false, true, false),
                nika_cli_host::explain::Door::Oracle,
            );
            assert_eq!(out.code, 0, "{code}:\n{}", out.text);
            assert!(out.text.starts_with(code), "{code}:\n{}", out.text);
        }
    }
}
