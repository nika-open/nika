# nika-mcp — crate spec

| Field | Value |
|---|---|
| Status | **WIP → ADMISSION** (Phase B announce-ladder · `nika mcp` v0.1 IN-BINARY · D-2026-06-10-N6 launch floor · ADR-003 12 gates). In `workspace.metadata.diamond.wip` until this admission lands. |
| Layer | **L4 — interface** (operator/agent surface) · gated on L0 only (pure static analysis over `nika-schema` + `nika-error` + `nika-pack`) · **sync · stdio** |
| Sub-tier | L4-surface — the **agent surface**. A hand-rolled MCP server that exposes Nika's STATIC, read-only tools (9 · `nika_check` · `nika_inspect` · `nika_explain` · `nika_schema` · `nika_examples` · `nika_template` · `nika_canon` · `nika_catalog` · `nika_tools`) to any connecting client (Cursor · Claude Desktop · Zed · an agent) over newline-delimited JSON-RPC 2.0 on stdio. Reachable the day `nika --help` lists `mcp`. |
| Design | ONE crate, **zero SDK**. The transport is hand-rolled newline-delimited JSON-RPC 2.0 over stdio (`serde_json` the only wire dep) — the same « talk the protocol directly » discipline Diamond uses for provider wire formats. The protocol dispatch (`handle`) is a **PURE function**; the server half is split into `protocol` (the pure dispatcher · version negotiation · batch) + `tools` (the pure static-analysis catalog) + `lib` (the stdio I/O pump). Running a workflow is **NOT** exposed — that needs the effect-permits boundary, so the MCP surface is read-only by construction (`nika run` stays the gated, audited effectful path). The **client half** (§6) is `client` (the registry + the pin flow) · `session` (one confined stdio server · handshake · bounded `tools/list` / `tools/call`) · `pin` (the approved-definitions lockfile) · `dispatch` (the runtime plane a run rides · approved tools only) · `sandbox` (the confinement the spawn rides). |
| LOC budget | ≤15k crate · ≤1500/file · ≤100/fn (Diamond caps) · the server half ≈540 src (lib · protocol · tools) · the client half split at the file cap 2026-09-13 (`client` 1139 → `client` + `session`) |
| Crate version | tracks workspace · License `Apache-2.0` · Edition 2024 · Publish `false` (Foundation crate · ADR-017) |
| ADRs | ADR-003 (12-gate admission) · **ADR-080 (MCP stdio · CVE · sandbox)** · D-2026-06-10-N6 (launch-surface-complete · MCP at announce) |
| Error range | **none user-facing** — protocol errors travel IN-BAND as JSON-RPC error replies (`-32601` method not found · `-32602` invalid params · `-32700` parse error · all JSON-RPC 2.0 standard). The crate's own `McpError` is an internal `thiserror` enum for a **dead transport** only (a broken stdio pipe) · NOT a `NIKA-XXXX` range (transport failures never reach the workflow author). A TOOL failure is a successful reply with `isError: true` (the model SEES it · MCP law). |
| Reference | `crates/nika-cli/src/verbs/check.rs` (the check ladder `nika_check` reuses) · `crates/nika-error/src/codes.rs` + `crates/nika-pack` (the registries `nika_explain` reads) · the MCP spec lifecycle (version negotiation MUST) |

---

## 1. Purpose

`nika-mcp` is the **agent bridge** for the engine. It turns Nika's static
guarantees into Model Context Protocol tools so any MCP client — Cursor, Claude
Desktop, Zed, or a bare agent loop — can **audit a workflow before running it**
and **learn an error code**, without a network round-trip to a hosted service
(alignment Rule 1 · the binary is self-contained · sovereign).

The server surface is **read-only by construction**. Two tools are PURE static
analysis, and the learning tools below:

- **`nika_check`** — statically audit a `*.nika` (schema · DAG · CEL ·
  effects · permits · cost) and return a clean verdict, or each finding with
  its code, line, task, message and fix. `verbose: true` returns the full
  check report. Auditable before a token is spent.
- **`nika_inspect`** — project the DAG as the canonical `graph_format: 3`
  document (`nika-graph::project` VERBATIM — byte-equal with `nika inspect
  --format json` and the LSP's `nika/semanticDocument.graph`, both
  law-pinned). Findings → `{"graph": null, "reason": "findings"}` — never a
  projection of an unproven DAG. An agent SEES the graph before editing it.
- **`nika_explain`** — teach one error code (cause · category · fix form), from
  the numeric crate registry, the embedded spec-code canon, or the MCP pin
  family (`NIKA-MCP-003` to `006`) the engine answers until the canon lists it.
  A builtin's name (`nika:fetch`) teaches that builtin.
- **`nika_tools` · `nika_schema` · `nika_canon` · `nika_catalog`** — the four
  large answers, in three sizes (`narrow`): a bare call is a plain-text list,
  one line per entry; `name` or `need`, `path`, `section`, `query` answer one
  entry; `full: true` is the whole document, the bytes the CLI's `--json`
  prints. The list is never JSON or YAML, so a client that parses a bare
  answer stops on it instead of reading a shorter catalog as complete. A miss
  is an error that names what was asked and how to list what exists.
  `need` ranks `nika_builtin::needs_json`, the table the authoring skill
  prints (a test keeps the two equal).

Running a workflow is deliberately **not** exposed (it needs the effect-permits
boundary); `nika run` stays the gated, audited effectful path.

## 2. Public API

- `run_stdio() -> Result<(), McpError>` — serve MCP over stdio until EOF (the
  client disconnects). The thin wiring wrapper.
- `run<R: BufRead, W: Write>(reader, writer)` (crate-private) — the transport
  pump over arbitrary byte streams. Unit-tested with in-memory buffers.
- `dispatch(&Value) -> Option<Value>` — dispatch one incoming message OR a
  JSON-RPC 2.0 batch (an array · the 2024/2025-03 revs).
- `handle(&Value) -> Option<Value>` — the PURE single-message dispatcher
  (`Some(reply)` for a request, `None` for a notification).
- `McpError` — `#[non_exhaustive]` transport-failure enum (one variant ·
  `Transport(std::io::Error)`).

## 3. Protocol surface

- **JSON-RPC 2.0** over newline-delimited stdio (one compact message per line ·
  no embedded newlines · the MCP stdio framing).
- **Methods**: `initialize` · `tools/list` · `tools/call` · `ping` · everything
  else → `-32601`.
- **Version negotiation** (spec lifecycle MUST): `initialize` ECHOES the
  client's requested `protocolVersion` when it is one of `SUPPORTED`
  (`2025-11-25` · `2025-06-18` · `2025-03-26` · `2024-11-05`), else answers
  `2025-11-25`, the latest handshake revision, and lets the client decide.
  `2026-07-28` is never answered: that revision has no `initialize` at all
  (`server/discover`, a per-request `_meta.protocolVersion`, `resultType` and
  list cache hints replace it) and neither half implements its MUSTs. A client
  of that revision may still open with `tools/list`, which the stateless
  dispatcher answers as every earlier revision does.
- **Client half** (`session.rs`): requests `2025-11-25`. A `tools/call`
  result whose `resultType` is not `complete` (`input_required` · `task`) is a
  failed call, never an empty success. A reply wait is bounded by one deadline
  and by the bytes it skips (the 8 MiB line ceiling), not by a message count.
  What a stdio server writes while nothing waits for it is held up to 64 MiB,
  a cost per line included; past that its pipe is closed and the next wait
  fails with the reason;
  a request that times out is cancelled (`notifications/cancelled` with its
  id) before the pipe closes, except `initialize`.
- **Batch**: an array of messages returns an array of the non-empty replies, or
  `None` when every member was a notification (JSON-RPC 2.0 §6).
- A malformed line is answered with a `-32700` parse error rather than killing
  the session; a notification (no `id`) yields no reply.

## 4. Security

Read-only by construction — every tool is pure static analysis over its
arguments (parse · check · code lookup) · zero effects · zero network · no
workflow ever RUNS through MCP. That purity is the structural guarantee that
makes a tool safe to expose to any connecting client (ADR-080 · MCP stdio CVE
sandbox). The effectful `run` path is gated behind `permits:` and lives in
`nika-cli`/`nika-runtime`, never here.

## 4bis. The conversation tool server (2026-10-09)

`conversation` serves a session's own tools to the ACP agent that leads its conversation. The
tools are the session's (`nika_session_change::tools::SessionTools`, contract
`nika/author-tools@1`): this crate exposes and relays them, never interprets one, and holds no
authority of its own (lateral L4→L4 edge to `nika-session-change`, which never depends back).

- `dispatch` (crate-private, pure over the trait): `initialize` (version negotiation as the
  oracle's, `serverInfo.name` = `SERVER_NAME` = `nika`, capabilities `tools` only), `tools/list`
  (each `ToolDef` as `{name, description, inputSchema, annotations.readOnlyHint}`), `tools/call`
  and `ping`; a notification gets no reply, a batch `-32600`. A call naming a tool the session does
  not list answers `isError: true` and never reaches the session; a listed call is handed over as
  a `ToolCall` (arguments as sent, `meta` = the tool-use id Claude Code names in
  `_meta["claudecode/toolUseId"]`), and its `ToolReply` returns as one text block, a failure as
  `isError: true`, a turn-ending reply as plain text.
- `ToolServer` — the Streamable HTTP transport of §3 under its own law: bound to `127.0.0.1` on
  an ephemeral port, its bearer minted for this conversation alone (256 bits from the OS via
  `getrandom`, never in a debug rendering) and always required, the same origin gate, body bounds,
  deadlines and connection cap, one request per connection. `serve` is blocking (the caller runs
  it on a thread of its own) and serves until its `Closer` closes it, explicitly or when dropped,
  returning once the connections in hand are answered. Connections are served side by side under
  the HTTP door's bounds (below), and the session receives one call at a time: a call holds the
  next call, not the next request, for as long as its tool runs. `url`, `bearer` and
  `tool_names` are what the caller hands the harness (`nika_harness::conversation::ToolOffer`).
- **The HTTP door's bounds**, shared by `nika mcp --http` (`HttpServer::serve`) and `ToolServer`
  through one serving loop: each connection runs on a scoped thread of its own, at most eight at
  once, the next waiting in the listener's backlog; a request has 30 s in all to arrive, one
  deadline across every read of its head and body (`408` past it), and its response 30 s to
  leave, so a slow client holds one connection for a bounded time. A failed
  accept is skipped; one on the server's side (descriptors exhausted) pauses the loop for 100 ms
  first, while one the client caused is retried at once.
- `bridge(url, bearer, input, output)` — a stdio MCP session relayed to that server line by line,
  each message posted with the bearer; loopback endpoints only. It is library-only: no CLI starts
  it yet (`nika mcp --session` belongs to the CLI owner).

## 6. The client half — registry · pins · runtime dispatch

The crate also speaks MCP as a **client**, for the servers a workflow
invokes (`invoke: { tool: "mcp:<server>/<tool>" }`). The operator guide is
`docs/ops/mcp-servers.md`; the contract:

- **`client`** — the registry `.nika/mcp_servers.json` (`mcp_servers_format: 1`
  · `servers.<name>.{command, args, network}` · strict, teaching parse) and
  the pin flow over the `ToolsListDyn` seam: `approve_server` (the operator
  re-pin · `nika mcp approve <server>`), `approve_server_declaring` (the
  same re-pin with the roles the operator declares for the tools they
  reviewed · `ApproveError::UnknownTool` when a declared name is not
  served, nothing written) and `connect_verified` (TOFU enroll ·
  verify · drift refusal). `StdioMcpClient` is the one-shot production
  `tools/list` (open a session, ask, drop).
- **`session`** — `StdioSession`: spawn CONFINED (the exec verb's
  `CommandSandbox` · fs = the project tree · net = the entry's arm · env =
  the runner floor), handshake, bounded request/reply, SIGKILL on drop
  (INV-011). Before any process starts, `StdioConnector` judges the spawn
  under the exec verb's `NIKA_SANDBOX` policy (read once, parsed by
  `nika_runtime::sandbox_select`, judged by `mcp_server_verdict`): with no
  backend, `auto` and `require` refuse (`NIKA-1710`), `off` starts the
  server unconfined and its note names the waiver; a mistyped knob refuses
  every spawn (`NIKA-1711`). The child's **stderr tail** (4 KiB) and the
  confinement note ride every transport failure (#1376 · a launcher dying
  under the sandbox reads its own cause). Two seams: `McpConnectDyn` (entry → session) and
  `McpSessionDyn` (`tools_list` · `tools_call` → `CallOutcome` = text
  blocks · `structuredContent` · `isError` · `tools_call_until`, the same
  call watching a stop, `CallOutcome::stopped` when the run stopped it).
- **`pin`** — `.nika/mcp_pins.json` (`mcp_pins_format: 1`): one blake3 pin
  per tool over `{name, description, inputSchema}` + the snapshot, keyed by
  the server's identity (command + args · re-pointing is drift). A
  hand-edited lockfile is `NIKA-MCP-004`, never re-anchored. Each tool may
  carry `roles` (`nika_check::mcp_roles::McpToolRoles` · `private-read` ·
  `egress` · `[]` for a declared-inert tool · absent = never declared):
  what the OPERATOR says the tool does, outside the pin hash, which vets
  what the SERVER says. A re-pin keeps a tool's role only while its pin and
  the server identity are unchanged. The check reads the roles from the
  lockfile (`nika-check` · `mcp_roles`); this crate only records them.
- **`dispatch`** — `McpToolPlane`, the runtime plane (#1575), handed to the
  invoke verb as `nika_runtime::McpPlane` via `dispatch::run_plane`. The law
  is **approved tools only**, judged before each effect: server in the
  registry (else `NotFound` → `NIKA-INVOKE-001`) → tool in the approved pin
  set (else `NIKA-MCP-006`, no spawn) → live `tools/list` matches the pins
  (else `NIKA-MCP-003`, session dropped) → `tools/call` (an MCP `isError` is
  `NIKA-MCP-002` · a dead pipe is `NIKA-MCP-001` transient, the session is
  reopened on the next call). One session per server per run; a remote
  entry reaches its server through what the run lent the plane (§6bis); the
  registry + lockfile are read once, lazily, and a refusal of either names
  the file relative to the project. `tool_defs()` offers the
  approved definitions (from the lockfile · no spawn) under their
  `mcp:<server>/<tool>` names to the agent universe.
- **Stopping a call** (2026-10-12) — `McpToolPlane::call_until` watches the
  call's `CancelCtx` (`run_plane` hands the invoke seam
  `McpPlane::stoppable`; the operator's Stop reaches it as a child context,
  a task `timeout:` by dropping the attempt). A call stopped before it is
  written is never sent: `CancelCtx::begin` gates the `tools/call` write. One
  in flight gets `notifications/cancelled` and its session stays open; its
  late reply is dropped without counting against the next wait's byte budget
  (the session remembers 64 stopped ids), and a stopped call whose cancel
  cannot be written leaves a dead session the plane drops. A reply that
  already arrived wins over a stop (the stop is read only after an idle
  50 ms slice), and a server request reusing the call's id is never taken
  for its reply. The call fails `NIKA-CANCEL-001`, never transient, with
  `details.stopped_call` = `{tool, call_id, outcome: unknown | not_sent}`;
  a session opening when the stop arrives finishes its handshake first.

Codes: `NIKA-MCP-001` (not reachable · not configured) and `NIKA-MCP-002`
(the tool call failed) are the spec's; `003` drift · `004` corrupt lockfile
· `005` sandbox refusal · `006` unapproved are the pin family's own, each
naming its remedy in the text. A spawn the sandbox policy refuses carries
the exec verb's own codes, `NIKA-1710` (no backend) and `NIKA-1711` (a
mistyped knob). A stopped call fails the spec's `NIKA-CANCEL-001`.

The plane reads what each call costs, with no spawn (`McpToolPlane::reading`
· spec 02 §The cost of an MCP call · 2026-12-04). A stdio entry with no
`network` grant, spawned by a connector whose jail leaves it no network at
all (`McpConnectDyn::jails_offline`), reads local: the backend must be the
engine's own selection (one injected through `StdioConnector::with_sandbox`
is never trusted, whatever it calls itself) and in the allow-list
`sandbox::OFFLINE_JAIL_BACKENDS`, today bubblewrap (`--unshare-all`) only,
since the macOS seatbelt keeps loopback under its deny. Any other server reads its price from the catalog table
(`nika_catalog::MCP_TOOL_PRICES`, in nano-USD per call, keyed by the catalog
entry the registry's `catalog` field binds the server to · ADR-159): a
non-zero row reads priced, a declared free one declared free, and a row
`nika_catalog::mcp_price_row_refusal` refuses is never read. A remote server
reads a price only while its entry's remote URLs include its URL, and a row
for one remote URL prices a call to it alone. The table ships empty, so a
bound server reads unpriced too. A remote server reads unpriced as
`McpReading::UnpricedRemote`, so that a refusal under a cap advises a binding
whose remotes include its URL, never a local run. A bad ref or an unknown
server reads unread (unknown server), an unreadable registry or lockfile
unread (unreadable).

- **`catalog_binding`** · the registry's additive `catalog` field (either
  kind of entry, by id or alias) is not identity: the approval of the
  server's whole entry holds it, so a changed binding refuses that server
  (`NIKA-MCP-006`) until it is approved again. A remote entry's binding is
  judged before any request (`NIKA-MCP-007`) at approval, by the approve
  client and on every connect of a run: the entry must be one the engine's
  catalog holds, its remote URLs including the server's URL in normal form
  (`nika_vocab::project::mcp_catalog_refusal`, which the check applies too).
  A `catalog` that is not a string refuses the registry (`NIKA-MCP-004`).

---

## 6bis. Remote servers (ADR-158)

- **`remote`** · a registry entry may name a server by `url`. Before any request it is checked
  (`NIKA-MCP-007`): `https`, or plain `http` on an exact loopback host; no other IP literal, no
  name under `.localhost`, no userinfo, query or fragment; a bound `catalog` entry must be one
  the engine's catalog holds whose remote URLs include the URL; a named `connection` must exist in
  the project, declare an `mcp` presentation, share the URL's origin and set none of the headers
  the MCP transport owns. `nika mcp approve` prints the endpoint before contacting it, and asks
  on a terminal (or needs `--yes`) when its host is loopback.
- **`remote::session` · `remote::wire`** · the Streamable HTTP client at protocol revision
  2025-11-25 only (any other answer, a `400`, `404` or `405` at initialize, the legacy HTTP+SSE
  transport, a redirect at initialize or a refused session id is `NIKA-MCP-001` and never
  transient: the same request gets the same answer; an unreachable server or a server error at
  the handshake stays transient). A 401 or 403, at initialize or on a call (an answer to a server request
  included), is `NIKA-MCP-001` and never transient. A refusal of the network boundary (the SSRF
  floor, the declared hosts, a connection's rules) carries the fetch's own code (`NIKA-SEC-004`,
  `005`, `017`, `018`) and is never transient. One session owns one I/O thread with a
  current-thread runtime and an injected client behind the kernel `HttpPostDyn` seam (approve
  builds a nika-http client bounded to the entry's host: SSRF floor, no redirects, no protocol
  retries, at most 16 MiB per answer), and runs one request at a time. A reply is JSON or an SSE stream (`sse`, bounded);
  a reply to a notification, an answer or the `DELETE` is read for its status only. A server
  `ping` is answered, every other server request gets `-32601`, at most 8 per call. Any other
  failure after a call's request has left is `NIKA-MCP-002` and never transient; a call the
  session's I/O thread never took was not sent and stays `NIKA-MCP-001`, transient. A call's
  JSON-RPC error reaches the model, the events and the trace cut at 1024 characters, every
  control and invisible character shown as U+FFFD. The session id goes only to the URL that
  issued it, never to an event, a trace line or an error; the session sends `DELETE` once when
  dropped.
- **Pins** · `nika mcp approve` reads a server's `tools/list` over HTTP, paged by `nextCursor`
  (stdio too: at most 64 pages, 16 MiB and 1024 tools a listing, each entry checked as its page
  arrives, a repeated cursor refused, all `NIKA-MCP-002`). A tool name holds 1 to 128 code
  points (Unicode scalar values), none of them `Cc`, `White_Space`, `Cf` or
  `Default_Ignorable_Code_Point` at Unicode 16.0, judged by `nika_kernel_ai::text::refused_in_a_name`
  on every listing; the engine refuses no other name for its characters or its length; a name read
  back from a lockfile is printed through the kernel's one fold for received names. A remote
  server's identity is its URL in normal form, and its tools pin their full definition (name,
  title, description, input and output schemas, annotations); a stdio server's pins and
  lockfile entries are unchanged.
- **Run** · a plane serves one run at a time. Each run lends it its declared `permits.net.http` when
  it starts (`McpPlane::with_run_hooks` · `McpRunScope`; a later run's scope replaces it, and the
  end of the run withdraws it), and each remote session builds its own nika-http client from it (a
  client's pooled connections are driven by the executor that opened them, so a shared client would
  leave one session waiting on another's idle connection): the SSRF floor, that boundary on every
  request (a host outside it is `NIKA-SEC-004` before any request, a loopback host not declared
  exactly is `NIKA-SEC-005`), one attempt per request, no redirect followed, at most 16 MiB per
  answer, an idle guard as long as a call's deadline. A plane lent no run refuses a remote server
  before any request (`PinError::RunUnsupported`, as for a connection-bound server). One session per
  server per run, opened on the first call; every connect verifies the served tools against the pins
  first, within 60 s for the handshake and the whole listing, and a stopped call abandons a connect
  under way (its session ends on a thread of its own); a remote connect that fails keeps its class
  (an unreachable server may be retried, another revision never), while a stdio connect that fails
  is never retried. Calls to one server wait their turn on its session, a `for_each` fan-out
  included. A session the server ended fails that call (`NIKA-MCP-002`, never transient) and the
  next call opens a new one. The run ends each session it opened, at its end and after a stop, a
  failure or a refusal, all together, each with one `DELETE` bounded at 2 s, on a worker thread
  started only when the run opened a session; a session a call still holds is waited for at most 3
  s, then left to that call; a plane dropped with sessions left hands them to a blocking thread of
  the executor. `connect_verified`, which pins on first contact, refuses a remote server: only `nika
  mcp approve` pins one. Under a cost cap a remote call no price is held for is sent
  and counts outside the total, until MCP prices ship.
- **Check** · `nika-check` reads each entry's `url`. A call that reaches a remote server (an
  `invoke:` of one of its tools, an `agent:` whose whitelist may admit one) is a
  `permits.net.http` effect on its host, judged as a literal fetch to that host is
  (`NIKA-SEC-004`, `NIKA-AUTH-006` with no `permits:` block, `NIKA-SEC-005` on the floor);
  `nika check --infer-permits` grants the host (never a host the SSRF floor refuses, a loopback
  one included: a note says so); the trifecta counts every remote tool as egress whatever role
  was declared for it, and as untrusted ingress, as every MCP tool. A server bound to a
  connection is judged by the connection lane (its entry, the exact grant of its host, its
  binding, the private-read leg its tools arm).
- **A connection's credential** · a run lends the plane the call of each server its check bound
  (`McpRunScope::connections`, by server). The connector sends a bound entry only that call,
  judged before any request (the connection the entry names, its origin, none of the transport's
  headers); an unresolved credential is `NIKA-VAR-001`. Every POST and the `DELETE` carry it in
  `HttpRequest::credential`, beside the connection's literal headers. Every text the server
  sends passes `nika_builtin::ConnectionEcho` before anything reads it (header values, a JSON
  body, each SSE event, a refusal's body): an echo in `initialize` or `tools/list` refuses the
  session whatever `on_echo` says, one in a call's answer is masked with the call's warning
  (`CallOutcome::warning`, then `ToolResult::warning`), or refused under `on_echo: fail`
  (`NIKA-SEC-019`). A `401`/`403` names the connection and its header. A session id of 8
  characters or more becomes `***` in every server text, as written and with `\"`, `\\` and
  `\/`, longest first, after the credential's echo scan. `RemoteMcpClient` names the binding
  before any request (`binding`) and resolves the credential only when asked
  (`resolve_credential`), after the operator's consent.

## 5. The 12 gates (readiness map)

| Gate | Status |
|---|---|
| 1 SPEC | ✅ this file + ADR-080 |
| 2 TDD | ✅ RED→GREEN per module — `protocol` (initialize · negotiation · batch · notification-silence · all JSON-RPC codes) · `tools` (catalog · check clean/findings/non-conformance · explain known/unknown/bare-normalize · unknown-tool) · `lib` (the in-memory pump: reply · blank-skip · notification-silent · `-32700`) |
| 3 IMPL | ✅ pure dispatcher + pure tool catalog + the stdio pump · **0 `.unwrap()`/`.expect()` in `src/`** (`?` + `unwrap_or`/`ok_or`) |
| 4 CLIPPY 0 | ✅ `cargo clippy -p nika-mcp --all-targets -- -D warnings` = 0 |
| 5 MUTATION ≥90 | ✅ **24/25 caught (96%)** · `cargo-mutants -p nika-mcp`. **Documented exemption** (the 1 miss): the `run_stdio` wiring wrapper (`run(stdin.lock(), stdout.lock())`) cannot be driven by a lib test (it binds the real stdio handles); its pump logic is extracted into the generic `run<R, W>` which IS mutation-covered (the in-memory pump + flush tests), and the wrapper is exercised by the Gate-9 canary E2E. |
| 6 PROPTEST | ✅ `proptest` on the JSON-RPC dispatcher (untrusted client input): for ANY method/id a request yields a well-formed reply (id echoed · exactly one of result/error · never a panic); for ANY method a no-id message is silent. |
| 7 BENCH | ➖ N/A — a thin stdio pump over pure dispatch · no hot path (exemption per ADR-003 « if applicable »). |
| 8 DOC 0 | ✅ `RUSTDOCFLAGS="-D warnings" cargo doc -p nika-mcp --no-deps` = 0 |
| 9 CANARY E2E | ✅ a real `nika mcp` stdio session: `initialize` (handshake + serverInfo) → `tools/list` (2 tools w/ inputSchema) → `tools/call nika_explain` + `nika_check` (round-trip) → unknown-tool (`isError:true`) → bogus method (`-32601`) → clean EOF exit (no hang). |
| 10 GOLDEN PARITY | ➖ N/A — greenfield · no legacy MCP server to match (exemption per ADR-003 « where applicable »). |
| 11 REVIEW SWARM | ✅ 3 parallel reviewers — **spn-nika** (conventions · PASS) · **feature-dev** (protocol correctness) · **spn-refuter** (adversarial). Convergent findings RESOLVED: `-32600` Invalid Request for an absent/non-string `method` (was `-32601`) + an empty `[]` batch (JSON-RPC 2.0 §4/§6 · a strict client branches on the code) · the load-bearing stdio **flush barrier** is now asserted (a `Vec` writer's flush is a no-op · a counting writer witnesses it) · `dispatch`/`handle` tightened to `pub(crate)`. The **read-only guarantee was UPHELD** (the refuter confirmed the parse/check path is effect-free, DoS-capped). |
| 12 ATOMIC COMMIT | ⏳ this admission commit removes `nika-mcp` from `workspace.metadata.diamond.wip`. |
