---
id: ADR-158
title: "Reach a remote MCP server over Streamable HTTP, authenticated through a project connection"
status: accepted
date: "2026-12-04"
phase: ""
deciders: ["@ThibautMelen"]
tags: ["security", "mcp", "http", "streamable-http", "connections", "secrets", "trifecta", "pinning"]
affects_crates: ["nika-mcp", "nika-http", "nika-kernel-core", "nika-builtin", "nika-check", "nika-cap", "nika-runtime", "nika-verb-invoke", "nika-cli", "nika-error", "nika-pack"]
affects_layers: []
supersedes: []
superseded_by: []
related: ["ADR-080", "ADR-092", "ADR-157", "ADR-159"]
requires: ["ADR-157"]
enables: []
amends: []
fci: []
inv: []
shadow_zones: []
nika_codes: ["NIKA-MCP-001", "NIKA-MCP-002", "NIKA-MCP-003", "NIKA-MCP-006", "NIKA-MCP-007", "NIKA-SEC-004", "NIKA-SEC-005", "NIKA-SEC-017", "NIKA-SEC-018", "NIKA-SEC-019", "NIKA-AUTH-006", "NIKA-AUTH-012", "NIKA-VAR-001"]
timeline: "v0.127"
follow_ups: ["the sessionless MCP revision (2026-07-28) for the stdio and HTTP clients together", "OAuth connections that mint and refresh their own token", "parallel calls on one remote server session", "the stdio client's failure class once a request is sent", "negotiating down to an older handshake-era revision", "the price of an MCP call, which ADR-159 decides", "a remote MCP server for a workflow run outside a project"]
---

# ADR-158: Reach a remote MCP server over Streamable HTTP, authenticated through a project connection

## Context

Before this record, the engine reached MCP servers over stdio only. A registry entry could already
carry a `url`, and the engine refused it on purpose:

- `refuse_remote` in `crates/nika-mcp/src/client.rs` refused it at approve and connect, and the
  stdio spawn (`spawn` in `crates/nika-mcp/src/session/stdio.rs`) refused it too: the remote MCP
  transport was not wired.
- The registry already parses `url` (`McpServerConfig` in `crates/nika-mcp/src/client.rs`), and
  the pin identity already holds it (`ServerIdentity` in `crates/nika-mcp/src/pin/store.rs`).

Five facts of the engine shape the answer.

- **The MCP client is sync, hand-rolled and SDK-free.** The crate describes itself as "sovereign,
  hand-rolled, zero SDK" (`crates/nika-mcp/Cargo.toml`). tokio is a dev dependency only there
  (`deny.toml:121`), and reqwest has one production wrapper, nika-http (`deny.toml:140-143`). The
  stdio session runs std threads and bounds every wait (`StdioSession::await_reply` in
  `crates/nika-mcp/src/session/stdio.rs`).
- **The run plane has one law.** A call reaches only an approved tool, the live `tools/list` must
  match the pins, and one session per server is kept for the run (the module doc of
  `crates/nika-mcp/src/dispatch.rs`). Both the pin flow and the plane are generic over two seams,
  `McpSessionDyn` and `McpConnectDyn` (`crates/nika-mcp/src/session.rs`).
- **nika-http already enforces what a remote server needs.** It vets every hop (the SSRF floor,
  `permits.net.http`, no ambient proxy) and attaches a connection's credential per hop, to its
  origin only, from a typed field that no header map holds (`crates/nika-http/src/lib.rs:362-450,682-760`).
  It also streams a response under the body cap (`lib.rs:556`).
- **ADR-157 prepared this record.** It defined the `mcp` presentation of a connection and left the
  remote transport, its session and its discovery here (§7). Its rule against a stdio server beside
  a `file` credential states that it will not apply to a remote server (§11).
- **An MCP call's price comes from the catalog.** The cost cap reads an MCP call's catalog price,
  never a figure the server reports, and refuses an unpriced call under a cap.

Two facts of the protocol matter.

- **The protocol has two eras.** The current revision, 2026-07-28, has no `initialize` handshake,
  no `Mcp-Session-Id`, no GET stream and no resumption: each POST carries its protocol version in
  `_meta`. Revisions 2025-03-26 to 2025-11-25 keep the handshake and optional sessions. The engine
  speaks 2025-11-25 today, as a client (`CLIENT_PROTOCOL_VERSION` in
  `crates/nika-mcp/src/session.rs`) and as a server
  (`crates/nika-mcp/src/protocol.rs:28-36`).
- **Static keys are allowed.** The specification's OAuth 2.1 authorization is optional, and HTTP
  transports SHOULD use it. It also says "clients and servers MAY negotiate their own custom
  authentication and authorization strategies". A static key in a header is neither named nor
  forbidden. Two rules hold for any credential: it goes in every request, and never in the URL
  query.

## Decision

**A registry entry may name an `https` URL and, optionally, a project connection. The engine
reaches that server over the Streamable HTTP transport, speaking the handshake revisions it
already speaks over stdio. Every request goes through nika-http. The connection's credential rides
each request to the server's origin only, as ADR-157 attaches it, and the workflow's
`permits.net.http` bounds every request. Pinning, approval, roles and the run plane's law do not
change. A remote tool's result is untrusted input. It is scanned for the credential, and when a
connection authenticates the server, it is private data by default.**

### 1. Declaration, in `.nika/mcp_servers.json`

```json
{
  "mcp_servers_format": 1,
  "servers": {
    "search": { "url": "https://mcp.example.com/mcp", "connection": "api" },
    "docs":   { "url": "https://docs-mcp.example.org/mcp" }
  }
}
```

- **`url`** is a literal `https` URL whose host is a domain name, or plain `http` on an exact
  loopback host for local development, under the same carve-out as `nika:fetch`. Any other IP
  literal or `.localhost` name is refused, and so are userinfo, a query and a fragment: a key in a
  committed file or a trace is the leak this record avoids. A refused entry is `NIKA-MCP-007`,
  before any request.
- **`connection`** is optional. It names a connection of the project file the run discovers
  (ADR-157 §1, "Which project").
  - The connection must declare an `mcp` presentation (`{ header, scheme? }`).
  - The URL's origin must equal the connection's origin, after the host normalisation the
    transport applies. This is ADR-157 §7.
  - The URL's path does not have to keep the connection's base path. The base path is not a
    credential boundary (ADR-157 §2), and an MCP endpoint often sits beside a REST base path.
- **`command`, `args` and `network`** are refused on a `url` entry. `network` is already refused
  there (`validate_entry` in `crates/nika-mcp/src/client.rs`): a remote server has no child to
  confine.
- **The transport owns some headers.** A connection bound to a server may not set `Accept`,
  `Content-Type`, `MCP-Protocol-Version` or `Mcp-Session-Id` in its `headers:`
  (`NIKA-MCP-007`). ADR-157's kept headers apply as well.
- **The format stays 1.** The field is additive, and an older engine refuses every `url` entry
  anyway.
- **An entry without `connection`** reaches an unauthenticated server. Every rule below applies,
  except those about the credential.

### 2. Transport: Streamable HTTP, handshake era

- **Revisions.**
  - The client asks for 2025-11-25 and accepts only that answer. Any other revision a server
    answers with, 2024-11-05 (whose HTTP+SSE transport is deprecated) and 2025-06-18 included, is
    refused at initialize with `NIKA-MCP-001`, which names the revision asked and the one
    answered. One revision keeps one transport text to qualify; a server that negotiates down is
    a follow-up, should one be needed.
  - A server that speaks only 2026-07-28 rejects `initialize` with a 400 and the versions it
    supports. The engine refuses it with `NIKA-MCP-001` and names those versions.
  - The sessionless revision is a follow-up for both clients together, so the stdio and HTTP
    clients never speak different revisions.
- **Messages.**
  - Each JSON-RPC message is one POST to the URL, with
    `Accept: application/json, text/event-stream` and `Content-Type: application/json`.
  - The answer to a request is one JSON object or an SSE stream, and the client reads both.
  - A notification expects `202 Accepted`.
  - No JSON-RPC batch is sent.
- **Handshake.** `initialize`, then `notifications/initialized`, as over stdio. Every later request
  carries `MCP-Protocol-Version` with the negotiated revision.
- **Session.**
  - When `initialize` returns `Mcp-Session-Id`, the client checks that it holds 1 to 1024 visible
    ASCII characters, or refuses the server. It sends the id on every later request.
  - The id is never written to an event, the trace or an error.
  - A 404 to a request that carried the id means the session expired. During `tools/list` it is
    `NIKA-MCP-001`, transient, since listing has no effect. During a call, that request is never
    sent again: it fails with `NIKA-MCP-002`, not transient, since it may have been received. The
    next call opens a new session, which is a connect (`initialize`, `tools/list`, pin
    verification) before any call on it.
  - When the plane is dropped, the client sends `DELETE` with the id, at most once and for at
    most 2 s. A 405 is fine.
- **What the client never does.**
  - It opens no GET stream.
  - It does not resume a broken stream with `Last-Event-ID`.
  - It answers a `ping` a server sends on a stream. Any other server request gets `-32601`
    (method not found), at most 8 per call; past that the call fails. It declares no client
    capability (`capabilities: {}`), so a server has no reason to ask for sampling, elicitation
    or roots.
  - A `tools/call` result whose `resultType` is not `complete` stays a failed call
    (`CallOutcome::from_result` in `crates/nika-mcp/src/session/outcome.rs`).
- **SSE.**
  - The client parses SSE itself, per the SSE format: it joins `data:` lines, ignores comments
    and ignores `event`, `id` and `retry`.
  - One event holds at most 8 MiB, the stdio line ceiling (`crates/nika-mcp/src/lib.rs:97`).
  - Other messages before the awaited reply count against the same 8 MiB budget as on stdio.
- **Pagination.** `tools/list` follows `nextCursor` for up to 64 pages, on both transports. A
  repeated cursor is refused, for stdio servers too.
- **Redirects.**
  - No redirect is followed. A pin binds one URL, and a POST must reach that URL.
  - A 3xx is `NIKA-MCP-001` at initialize and `NIKA-MCP-002` on a call.
  - A redirect on the same origin says which path to write in `url`.
  - The connection's per-hop rule (`NIKA-SEC-017`) stays as a second wall, should redirects ever
    be followed: a hop off the connection's origin never carries the credential.
- **One physical POST per message.** The transport never sends a POST again, not even on a
  protocol NACK, as the provider client does (`provider_http` in
  `crates/nika-runtime/src/compose.rs`).

### 3. Where the code lives and how it runs

- **The same seams.** A remote session implements `McpSessionDyn`, and a remote connector
  implements `McpConnectDyn`. The plane's connector sends `command` entries to the stdio connector
  and `url` entries to the remote one. The pin flow, `nika mcp approve` and the plane's law stay as
  they are.
- **The same shape as stdio.**
  - Each remote server gets one I/O thread. It owns the HTTP client and a current-thread
    executor, and it feeds the same bounded reply wait: one deadline, one byte budget, one stop
    poll.
  - Dropping the session stops that thread. The executor never drops inside the run's async
    context.
- **The HTTP client is nika-http.**
  - The composition root builds a `ReqwestHttp` with the fetch plane's boundary and SSRF floor,
    single attempt and no redirects: `permits.net.http` on every hop, no ambient proxy, no retry.
    A session refuses an injected client that may retry or follow a redirect, since that could
    send a POST again.
  - It injects that client through the kernel `HttpPostDyn` seam, so tests drive the session with
    a scripted client.
  - reqwest stays behind nika-http.
- **One dependency-law change.** `nika-mcp` joins the tokio wrappers in `deny.toml` for that
  executor only, with the reason the `nika-models` and `nika-trace` entries already give: a
  current-thread executor parked around the nika-http seam (`deny.toml:108,122`). No SDK is added.

### 4. The credential

- **Resolution.**
  - At run start, the run resolves the credentials of the connections that check listed for
    remote servers. It uses the same resolver as a connection fetch (ADR-157 §4).
  - It installs them on the MCP plane once. A session reads its server's credential there,
    whether an `invoke:` task or an `agent:` loop makes the call.
  - A server that check did not list gets no credential.
  - A credential that does not resolve fails the call before any request (`NIKA-VAR-001`, as for
    a fetch). The error names the connection and its store, never a value.
- **Attachment.**
  - Every POST and the `DELETE` carry the credential as a `RequestCredential`
    (`crates/nika-kernel-core/src/io/http.rs:239`), never in the header map.
  - nika-http adds it on each hop whose origin equals the connection's (`lib.rs:383,739`).
  - The value sent is the credential, or `<scheme> <credential>` under the `mcp` presentation.
  - Sending the credential on every request is what the specification requires.
- **Where it never goes.** Never in an argv, an environment, an event, the trace, the pin
  lockfile or an error. The trace records the connection's name and the header's name. The
  credential joins the run's masker needles, as for a fetch.
- **Approval.** `nika mcp approve <server>` resolves the same credential from the project file,
  through the operator's resolver. Its receipt names the connection, its store and the header,
  never the value.
- **A refused credential.**
  - A 401 or 403, at initialize or on a call, is `NIKA-MCP-001`, never transient. It names the
    connection and its header, and the challenge's scheme, bounded.
  - The client does not follow a `WWW-Authenticate` challenge, because this record performs no
    OAuth flow. The error says the server asked for an authorization the engine does not perform,
    and it prints no URL taken from the challenge.

### 5. The response: scanned, masked, still untrusted

ADR-157 §5 applies to every text a remote server sends before the engine releases it:

- the text content of a `tools/call` result, and its `structuredContent` with its object keys;
- the message and data of a JSON-RPC error;
- any server text quoted in a failure;
- the tool definitions of `tools/list`, at approve and at every verification.

- **A hit in a result** becomes `***`. The call's warning names the connection, the count and the
  forms, never the value. Under `on_echo: fail`, the call fails (`NIKA-SEC-019`).
- **A hit in a tool definition** is refused whatever `on_echo` says, at approve and at connect.
  Nothing is pinned or called. A masked definition would be pinned, then differ from every later
  `tools/list`, and the lockfile is committed.
- **The scanner becomes one public function.** It is crate-private in nika-builtin today
  (`crates/nika-builtin/src/net_echo.rs:49`).
- **The limit stays the limit.** This is defence in depth, as ADR-157 says. A transformed echo or
  a derived token is not caught.

### 6. Authority, at check and at run

- **`permits.tools`** is unchanged: `mcp:<server>/<tool>`, globs included.
- **`permits.net.http`** must cover a remote server's host, as a fetch to that host would need.
  - With no `permits:` block there is no network (`net_boundary_of_permits` in
    `crates/nika-runtime/src/compose.rs`), so a remote call is refused
    as a fetch is.
  - With a connection, ADR-157 §3 applies: an entry equal to the host, where the bare `*` does
    not count (`NIKA-AUTH-012`).
  - Without a connection, the bare `*` counts, as for a fetch.
  - The run judges the same boundary on every hop (`NIKA-SEC-004`).
  - An `agent:` whose whitelist may reach a remote server is judged by the same rule, through the
    whitelist matcher.
- **The stdio rule beside a `file` credential** (ADR-157 §11) stops counting remote servers.
  - Check and run read the registry to tell the two kinds apart.
  - A glob that may reach a stdio server still counts, failing closed.
  - An unreadable registry counts every `mcp:` tool as stdio.
- **The order law** does not change. An `mcp:` tool is already a net-effecting task.
- **The trifecta.**
  - A remote tool is untrusted ingress, leg ②, as every fetch is.
  - It is external egress, leg ③, by construction: its arguments leave the machine.
  - Leg ① comes from the role the operator declared at approve. A tool on a server bound to a
    connection with no declared role fails safe: it counts on the private-read leg, as the
    connection's `reads_private` (default `true`) says. A declared role wins, the empty list
    included, because the operator reviewed that tool; declaring it is how the operator narrows
    the leg.
  - This replaces the secret taint, as in ADR-157: the credential has no flow edge.

### 7. Pins and approval

- `nika mcp approve <server>` reads `tools/list` over HTTP and writes the same pins, in the same
  lockfile format.
- The identity is the URL (`ServerIdentity` in `crates/nika-mcp/src/pin/store.rs`). The
  connection's name is not identity, just as `network`
  is not: it is the operator's local grant.
- Every connect verifies the live `tools/list`, so a credential that changes the served tools is
  drift (`NIKA-MCP-003`). A tool outside the pins is `NIKA-MCP-006`.
- The approve receipt names the remote endpoint and the binding in place of the sandbox note:
  `remote https://mcp.example.com/mcp · connection api (env API_TOKEN) · Authorization`.

### 8. Timeouts and limits

- **Deadlines.**
  - `initialize` and each `tools/list` page get 15 s per reply (`DEFAULT_TIMEOUT` in
    `crates/nika-mcp/src/session.rs`).
  - `tools/call` gets 120 s (`DEFAULT_CALL_TIMEOUT`, the same file), or the task's `timeout:` when
    that is shorter.
  - A connect, the handshake and every `tools/list` page together, gets 60 s, and a stopped run
    abandons a connect still under way.
  - The `DELETE` gets 2 s. A run ending several sessions starts closing them all, then waits for
    them together.
  - nika-http's idle-read guard is the call's deadline: a tool may compute in silence as long as
    a call may last. Each request's own deadline starts first, and it is the one that cancels the
    request at the server.
- **Sizes.** 8 MiB per message, 16 MiB per response (one 8 MiB message and as much again of other
  messages before it), for `nika mcp approve` and a run alike, 64 pages per `tools/list`.
- **Stopping a call.**
  - Stopped before it is written, a call is never sent (`CancelCtx::begin`).
  - Stopped in flight, the client closes the response stream and POSTs
    `notifications/cancelled` with the request id. Revision 2025-11-25 says a disconnection alone
    is not a cancellation.
  - The session is kept. A timeout is handled the same way.
- **Failure class.** Once a request has left, the call is never retried automatically: it may
  have had its effect.
  - A failure before any byte of the `tools/call` POST is sent (DNS, TLS, a refused connection,
    the handshake) may follow the transient rules.
  - A failure after the request is sent (a dropped stream, a 5xx, a timeout) is
    `NIKA-MCP-002`, not transient, so a `retry:` does not replay the call, and the stopped-call
    record says "sent, result unknown", as `stopped_calls` already does. Today a stdio pipe that
    dies mid-call is transient (`McpToolPlane::call_until` in `crates/nika-mcp/src/dispatch.rs`);
    bringing the stdio client to the same rule is
    a follow-up.
- **Concurrency.** One request in flight per server session, in a deterministic order, through
  the plane's slot, as on stdio. Calls to different servers run in parallel. Parallel requests on
  one session are a later option: they would give up the call order and run into the server's
  rate limits.

### 9. What check shows

- **The binding line** gains the server: `secret api (env API_TOKEN, ./nika.yaml) →
  https://mcp.example.com (Authorization) · mcp:search`. It extends `ConnectionBinding`
  (`crates/nika-vocab/src/project/connection_rules.rs`), and JOURNEY carries the same line.
- **JOURNEY** names each remote server a task reaches, its endpoint, and either its binding or
  "no credential".
- **COST** keeps a remote call "unpriced" until a price for its tool is sourced (ADR-159).
- **TRIFECTA** shows the legs of §6, with the role or connection default that armed leg ①.

### 10. The pricing seam

This record prices nothing. It fixes what a priced call can rely on.

- **One call.** One logical call is one `tools/call` request id, sent once: a call is never
  resent, not even after a session expires (§2).
- **The facts of each call.** The plane reports the server, the tool, whether the POST was
  written, and whether a result came back. A cost hold needs exactly those facts, as the paid-media
  hold does at dispatch (`crates/nika-runtime/src/dispatch.rs:1392`,
  `crates/nika-runtime/src/admit.rs:693-704`).
- **No price from the transport.** The remote transport reads no price and adds no
  price-bearing field to a result.
- **The server's own `cost_usd`.** It never reaches the run's ledger: an MCP call costs its
  catalog price, as ADR-159 decides (the registry's `catalog` binding and the sourced price
  rows).

### 11. Codes

Reused:

- `NIKA-MCP-001`: unreachable, transport, handshake or revision.
- `NIKA-MCP-002`: a tool failure.
- `NIKA-MCP-003`: drift.
- `NIKA-MCP-004`: the lockfile.
- `NIKA-MCP-006`: an unapproved tool.
- `NIKA-SEC-004`: a host outside `permits.net.http` at run.
- `NIKA-SEC-005`: the SSRF floor (a loopback, private, link-local or metadata address).
- `NIKA-SEC-018`: a header the transport keeps.
- `NIKA-SEC-017`: a hop off the connection's origin (the second wall; no redirect is followed).
- `NIKA-SEC-019`: an echo in a result or an error under `on_echo: fail`, and any hit in a tool
  definition, whatever `on_echo` says.
- `NIKA-AUTH-006` and `NIKA-AUTH-012`: the binding at check.
- `NIKA-VAR-001`: an unresolved credential.

New or amended, as the spec change (S1) records them:

- **`NIKA-MCP-007`, new** (security error, not retryable): a refused registry entry, judged
  before any request: its URL, its connection, a missing `mcp` presentation, an origin mismatch
  or a transport-owned header. Today a registry error rides `NIKA-MCP-004`, whose text speaks of
  the lockfile.
- **`NIKA-MCP-001`, amended:** it also covers a refused handshake (TLS, a 401 or 403, a 404 at
  initialize, the legacy transport, a redirect). A 401 or 403 names the authorization this engine
  does not perform.
- **`NIKA-SEC-019`, amended:** it also covers an MCP result, an MCP error text and a tool
  description that carries the credential.
- **`NIKA-MCP-006`** gets its canon row; the engine already mints it for an unapproved server or
  tool.

### 12. Out of scope

- OAuth: browser flows, discovery through protected resource metadata, client registration and
  token refresh. These are the OAuth connections named in ADR-157's follow-ups.
- The sessionless revision 2026-07-28: `server/discover`, per-request `_meta`, multi round-trip
  results, the `Mcp-Method`, `Mcp-Name` and `Mcp-Param-*` headers, and `subscriptions/listen`.
- The deprecated HTTP+SSE transport of 2024-11-05.
- Plain `http` off loopback, and IP literals.
- A credential carried in a query parameter.
- A remote server for a workflow run outside a project.
- Features of a particular vendor: meta-tools that front other tools, per-call price headers,
  routing policies and balance errors.
- Server mode. `nika mcp` serving over HTTP is not touched.
- Parallel calls on one server.

## Consequences

### Positive

- **A workflow reaches a hosted MCP server** with the same approval, pins, drift refusal and
  roles as a local one.
- **The key stays in the transport.** It is never a workflow value, an argv or an environment of
  a child. It is never sanctioned toward a model, and it never sits in a committed file.
- **Hosted servers no longer need a local shim** that would hold the key in its environment, and
  no longer need the stdio jail opened to the network.
- **The human sees where each key goes.** Check prints the binding line, and the workflow's own
  `permits.net.http` names the host.
- **One network law for every outbound request.** The SSRF floor, the declared hosts on every hop
  and the origin-bound credential come from the same code that serves `nika:fetch`.
- **A project with a `file` credential can use remote servers.** ADR-157 §11 refused every MCP
  server in such a project.
- **The stdio client gains `tools/list` pagination.**

### Negative

- **A dependency law moves.** `nika-mcp` joins the tokio wrappers for one executor, and each
  remote server costs one I/O thread for the run.
- **Servers that speak only the sessionless revision are refused** until the follow-up lands.
- **Servers that accept only OAuth tokens cannot be reached cleanly.** An operator can put a
  token in the environment, but nothing refreshes it.
- **The trifecta fires more often.** A remote tool arms legs ② and ③ by construction, and leg ①
  by default behind a connection: an undeclared tool on a connection-bound server counts as a
  private read. This fail-safe default costs some false refusals: a remote tool whose output
  reaches a sender needs a human gate, unless the operator declares the tool's role or sets
  `reads_private: false`.
- **Retries are narrower than on stdio.** A failed call that was already sent is not transient,
  so a plain `retry:` does not replay it.
- **Calls to one server session are serial.** A `for_each` over one remote tool runs one call at
  a time; calls to different servers still run in parallel.
- **No redirect is followed,** even the same-origin one that some servers send from `/mcp` to
  `/mcp/`. The operator writes the final path.
- **The echo scan costs time on every result and every `tools/list`.** It is linear and bounded
  by the size caps, as in ADR-157.
- **The protocol surface grows:** a registry field, new check findings, two or three new codes,
  and conformance cases.

### Neutral

- Stdio servers, their jail and their network arm are unchanged.
- The pin lockfile format and the registry format stay at 1.
- `secrets:` and `egress:` keep their meaning. A secret an author passes as a tool argument still
  needs its `egress:` toward that tool.
- The flow analysis (ADR-092) is unchanged: the credential never enters it.

## Evidence / Affected code

- `crates/nika-mcp/src/client.rs` (`SERVERS_PATH`, `McpServerConfig`, `load_server_configs`,
  `validate_entry`, `connect_verified`, `approve_server_declaring`, `admit_remote`) · the
  registry, its entry rules, the pin flow and the admission of a remote entry.
- `crates/nika-mcp/src/session.rs` (`CLIENT_PROTOCOL_VERSION`, `DEFAULT_TIMEOUT`,
  `DEFAULT_CALL_TIMEOUT`, `McpSessionDyn`, `McpConnectDyn`),
  `crates/nika-mcp/src/session/outcome.rs` (`CallOutcome::from_result`) and
  `crates/nika-mcp/src/session/stdio.rs`
  (`StdioSession::handshake`, `StdioSession::await_reply`, `StdioSession::request`, `spawn`) · the
  revision, the timeouts, the result mapping, the two seams, the handshake, the bounded wait, the
  cancel and the spawn refusal.
- `crates/nika-mcp/src/dispatch.rs` (the module doc, `McpToolPlane::call_until`,
  `McpToolPlane::open_verified`, `run_plane`, `map_outcome`) · the plane's law, the call, the
  verified connect, the composition hook and the result mapping.
- `crates/nika-mcp/src/pin/def.rs` (`McpToolDef`, `ListedRest`), `crates/nika-mcp/src/pin/error.rs`
  (`PinError`, `PinError::code`) and `crates/nika-mcp/src/pin/store.rs` (`ServerIdentity`) · what
  a pin covers, the codes, the identity.
- `crates/nika-mcp/src/remote.rs` (`vet_url`, `http_config`, `McpRunContext`), with
  `crates/nika-mcp/src/remote/session.rs` and `crates/nika-mcp/src/remote/wire.rs` · the remote
  entry's rules, the client a session sends through, the session and its exchange.
- `crates/nika-mcp/src/lib.rs:97` · the 8 MiB message ceiling.
- `crates/nika-mcp/src/protocol.rs:28-36` · the server side's revisions.
- `crates/nika-http/src/lib.rs:126,159,247,300,362-450,556,682-760` · the boundary, the config, the
  per-hop law, the stream and the connection credential.
- `crates/nika-kernel-core/src/io/http.rs:58-78,239,285,428` · `HttpRequest`, `RequestCredential`,
  `CallConnection`, `HttpStreamResponse`.
- `crates/nika-builtin/src/net_echo.rs:1-49` · the echo scan.
- `crates/nika-runtime-guard/src/connections.rs:79-113,119-158,362-383` · credential resolution,
  the fetch-only binding, the stdio rule beside a `file` credential.
- `crates/nika-runtime/src/compose.rs` (`net_boundary_of_permits`, `mcp_scope_of`,
  `provider_http`, `fetch_http`) · the net boundary, what a run lends its MCP plane, the provider
  client and the fetch client.
- `crates/nika-runtime/src/dispatch.rs:425-434,1386-1395` · the unresolved-credential failure
  and the media hold.
- `crates/nika-verb-invoke/src/mcp.rs` (`StoppedCallSlot::reported_cost_usd`, `McpRunScope`,
  `McpPlane::with_run_hooks`) and `crates/nika-verb-invoke/src/lib.rs` (`InvokeVerb::run`,
  `InvokeVerb::end_mcp_run`) · the reported cost, the run's hooks and the MCP route.
- `crates/nika-vocab/src/project/connection_rules.rs` (`ConnectionBinding`, `mcp_entry_kind`,
  `mcp_entry_url`, `mcp_binding_refusal`) · the binding line and the entry rules the check and the
  run share.
- `crates/nika-check/src/connections.rs` (`mcp_server_sites`, `lane`),
  `crates/nika-check/src/connections/mcp.rs` (`McpReach`, `scan`, `private_readers`),
  `crates/nika-check/src/tools.rs` (`scan_mcp_against_registry`, `parse_configured_servers`),
  `crates/nika-check/src/remote_mcp.rs` and `crates/nika-check/src/mcp_roles.rs` (the module doc,
  `read_declared`) · the server sites, a bound server's judgment, the registry reader, a remote
  server's host and the roles.
- `crates/nika-cap/src/trifecta.rs:97-102,192` · the declared legs.
- `crates/nika-cli/src/verbs/run/mod.rs:621` · where the run installs the plane.
- `deny.toml:80-122,140-143` · the tokio and reqwest wrappers.

## Alternatives considered

1. **The official Rust SDK (`rmcp` 3.12.1).** Rejected.
   - Its client is async-only.
   - It requires tokio, tokio-util, tracing and several other crates, even with a custom HTTP
     client.
   - It ships a new minor release about every week.
   - Its own worker owns sessions, reconnection and retries, and that would duplicate the plane's
     stop, byte-budget and pin laws.
   - Its custom-client trait receives the credential as a plain string.
   - Its crate contradicts the crate's stated zero-SDK discipline.
2. **The SDK with its own reqwest client.** Rejected. It would bypass nika-http's SSRF floor, the
   per-hop `permits.net.http` check and the origin-bound credential. Its reqwest line also differs
   from the engine's.
3. **Keep `nika-mcp` free of tokio.** Not chosen, and still open. nika-http could export a
   blocking worker thread, or the composition root could inject a synchronous closure built on
   the run's executor. Either keeps `deny.toml` as it is, at the price of a new thread API in an
   L1 crate, or of a root that must also serve `nika mcp approve`.
4. **Speak 2026-07-28 first and fall back to the handshake.** Deferred. It doubles the protocol
   matrix of a first transport, and the stdio client would still speak the older revision.
5. **Declare remote servers in `nika.yaml`, under their connection.** Rejected. ADR-157 §7 already
   placed them in the registry beside the reviewed pins, and the credential already lives in
   `nika.yaml`.
6. **A key in the URL query.** Rejected. The specification forbids access tokens there, and a URL
   lands in committed files and traces.
7. **Follow same-origin redirects, as `nika:fetch` does.** Rejected. A pin binds one URL, and a
   301, 302 or 303 turns a POST into a GET.
8. **A local stdio shim that forwards to the remote server.** Rejected. The shim holds the key in
   its environment or argv (ADR-157, alternative 9), and the stdio jail must open its network.

## Decisions taken

- **Revision.** The handshake era only, revision 2025-11-25. Any other revision a server answers
  is `NIKA-MCP-001` at initialize; the sessionless revision is a follow-up for both clients.
- **Dependency.** A current-thread runtime per remote session, parked in its worker thread, as
  `nika-models` does, with the matching `deny.toml` line.
- **Servers without a connection.** Allowed: `https`, the host in `permits.net.http` (a bare `*`
  admits it, as for a fetch), and exact loopback over `http` for local development. Only a
  connection-bound server needs the exact entry.
- **Redirects.** None is followed, same origin included; a 3xx is `NIKA-MCP-001` at initialize
  and `NIKA-MCP-002` on a call.
- **Codes.** `NIKA-MCP-007` is new; `NIKA-MCP-001`, `NIKA-MCP-002`, `NIKA-AUTH-012` and
  `NIKA-SEC-019` are amended; `NIKA-MCP-006` gets its canon row.
- **Cost.** A server's own `cost_usd` never reaches the ledger: an MCP call costs its catalog
  price, as ADR-159 decides.
- **Failure class.** A request that has left is never retried automatically; a failure after it
  is `NIKA-MCP-002`, not transient, recorded as "sent, result unknown". Only a failure before any
  byte is sent may be transient.
- **Leg ①.** Fail-safe: an undeclared tool on a connection-bound server counts on the
  private-data leg; declaring the tool narrows it (see Negative).
- **Concurrency.** Serial per server session, parallel across servers; parallel requests on one
  session are a later option.

## Related

- ADR-080 · the stdio sandbox. Its follow-up named an HTTP transport carve-out, and this record
  is that carve-out.
- ADR-092 · the flow analysis, which the credential never enters.
- ADR-157 · connections, the `mcp` presentation, the echo scan and the binding rule.
- ADR-159 · the price of an MCP call: the registry's `catalog` binding and the sourced rows.

## Notes

- **Status.** Proposed on 4 December 2026, accepted on 5 December 2026 once both the run with no
  connection and the run of a connection-bound server shipped. The language part (the registry
  field's rules, the approval and pin law, the codes and the trifecta legs) is a normative
  nika-spec change, merged before the engine change; the engine's tests own its check-side
  cases.
- **Implemented for a server with no connection.** §2, §3, §6, §7 and §8 hold for a remote
  server with no `connection`: `nika mcp approve` reads and pins it, and a run calls it under the
  workflow's `permits.net.http`, judged at check (`NIKA-SEC-004`, `--infer-permits`, the
  trifecta's egress leg) and on every request of the run, within the sizes of §8.
- **Implemented for a connection-bound server.** The check judges its entry (the URL rules and
  the connection rules of §1, `NIKA-MCP-007`), the exact grant of its host (§6,
  `NIKA-AUTH-012`), the private-read leg its tools arm (§6), the binding line, JOURNEY and the
  TRIFECTA row's source of leg ① (§9), and the rule beside a `file` credential stops counting a
  remote server, at check and at run. A run sends the credential the check bound on every
  request (§4), an unresolved one failing the call before any request (`NIKA-VAR-001`), and
  scans every text the server sends (§5). `nika mcp approve` names the binding before any
  request, asks on a terminal or needs `--yes`, and only then resolves the credential (§7).
- **Beside it.** A child workflow binds no connection, so one that reaches a bound server is
  refused at check (`NIKA-AUTH-012`). A workflow write grant over the project's MCP files
  (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`), beside a project file that declares a
  connection, is refused at check and withheld at run, as the project file is. The run also
  withholds them at its root.
- **Scope.** A connection is the operator's own key for a server they call. Nothing here is a
  hosted or managed service.
