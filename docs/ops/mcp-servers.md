# MCP servers — the registry, the approve step, the confinement

A workflow reaches an MCP tool as `invoke: { tool: "mcp:<server>/<tool>" }`.
The tool part holds only `A-Z a-z 0-9 _ - .`, the characters MCP recommends
for a tool name, and no `/`: `mcp:files/files.read` names the tool
`files.read`. A server may list a tool named outside that set: `nika mcp
approve` pins it, no workflow can name it, and the engine offers it to no
agent (the task's warning names each one left out).
Three things must be true before that task runs, in this order:

1. the server is **declared** in `.nika/mcp_servers.json`;
2. its tools are **approved** — `nika mcp approve <server>` pinned them in
   `.nika/mcp_pins.json`;
3. the live server still serves **exactly** what was approved.

`nika check` judges (1). The run judges (2) and (3) before any `tools/call`,
and every refusal names its remedy.

## 1 · Declare — `.nika/mcp_servers.json`

```json
{
  "mcp_servers_format": 1,
  "servers": {
    "owned":  { "command": "python3", "args": ["mcp/server.py"] },
    "github": { "command": "./node_modules/.bin/gh-mcp", "network": "allow" },
    "web":    { "command": "./bin/web-mcp", "network": { "allowlist": ["api.example.com"] } },
    "search": { "url": "https://mcp.exa.ai/mcp", "catalog": "exa" }
  }
}
```

- `mcp_servers_format` is `1`. Server names are `[a-z][a-z0-9-]*`.
- Exactly one transport per entry: `command` (+ `args`) for stdio, or `url`
  for a remote server reached over MCP Streamable HTTP (ADR-158): an `https`
  URL on a domain name, or plain `http` on an exact loopback host, with no
  userinfo, query or fragment. A remote server needs its host in the
  workflow's `permits.net.http`, as a fetch to that host does: `nika check`
  says so (`NIKA-SEC-004`), and `nika check --infer-permits` writes the
  grant.
- `network` is the child's egress arm: **absent = deny** (fail-closed),
  `"allow"` is the explicit escape hatch, `{ "allowlist": [...] }` admits
  exactly those hosts through a loopback egress proxy the spawn starts. The
  child receives `HTTPS_PROXY` and its siblings; the macOS jail admits only
  the proxy's port, so a client that ignores the proxy env reaches nothing,
  and neither does a dial to another local port. On Linux the network
  namespace is shared and the proxy only holds clients that use it. A server
  that needs a local service beside its hosts takes `"allow"`. A refused
  host prints ``nika:egress REFUSED host:port (not in the `web` MCP
  server's network allowlist)`` on stderr.
- `catalog` binds the server to the entry of the engine's MCP catalog whose
  price its calls read (ADR-159), by id or alias, on either kind of entry. A
  price binds to that entry, never to the server's name in this file or in a
  workflow. The binding is not pinned: changing it changes the server's
  entry, so a run refuses that server (`NIKA-MCP-006`) until `nika mcp
  approve <server>` records it again. A remote server's binding must name an
  entry the catalog holds whose remote URLs include its `url`, compared in
  normal form, or the server is refused before any request (`NIKA-MCP-007`,
  at check and at run): a paid server never reads as a free one. A `catalog`
  that is not a string refuses the file (`NIKA-MCP-004`). The engine ships no
  MCP price yet, so a bound server reads unpriced too.
- A workflow naming `mcp:<server>/…` whose server is not in this file fails
  `nika check` with `NIKA-INVOKE-001` (the C04 verdict), before any run.

## 2 · Approve — `nika mcp approve <server>`

```sh
nika mcp approve owned
# mcp `owned`: sandboxed (seatbelt · net deny)
# approved 1 tool(s) from MCP server `owned` — the lockfile now pins the CURRENT definitions
#   lockfile: .nika/mcp_pins.json · pinned_at 2026-09-13T19:11:44Z
#   ping  blake3:3992d6…
```

The command spawns the server once, reads its `tools/list`, prints every
tool name with its pin, and writes `.nika/mcp_pins.json` — one pin per tool
over `{name, description, inputSchema}`, snapshot included. **Review the
pinned definitions in the lockfile** (the description is what a model
reads · the schema is what it may send): the pin set is what a run trusts
from now on. Commit the lockfile with the
project; never hand-edit it (a pin that no longer matches its snapshot is
`NIKA-MCP-004`, refused, and nothing is re-pinned).

A remote server (a registry entry with `url`, ADR-158) is approved the same
way, over MCP Streamable HTTP: the command first prints the endpoint it will
contact. On a loopback host it asks for confirmation on a terminal; in a
script, pass `--yes`, or it refuses. Its pins cover each tool's full
definition (`name`, `title`, `description`, `inputSchema`, `outputSchema`,
`annotations`) under the server's URL. A server bound to a connection is
refused for now; a server with no connection is called by a run (§3).

Re-run `approve` after a deliberate server upgrade — a changed or added
tool is otherwise a drift refusal at run.

### Declare what each tool does

An MCP tool reads and sends **on its server**. `permits:` cannot see it: a
tool that reads your inbox uses no `fs.read`, and a tool that sends an email
uses no `net.http`. So the lethal-trifecta row of `nika check`
(`NIKA-SEC-009`) cannot tell, from the workflow alone, that an MCP tool is
a private read or an egress. You tell it, once, in the review you are
already doing:

```sh
nika mcp approve mail --reads-private read_inbox --sends-out send_email --no-role add
# approved 3 tool(s) from MCP server `mail` — the lockfile now pins the CURRENT definitions
#   lockfile: .nika/mcp_pins.json · pinned_at 2026-11-23T10:02:11Z
#   add  blake3:9c1f…  role: none (declared)
#   read_inbox  blake3:41aa…  role: private-read
#   send_email  blake3:d07b…  role: egress
```

| Flag | Declares | The check then counts a call to it as |
|---|---|---|
| `--reads-private <tool>` | the tool returns data you hold private (an inbox, a database, internal files) | the private read of the trifecta |
| `--sends-out <tool>` | the tool can send data outside this machine (an email, a message, a web request) | the external egress of the trifecta |
| `--no-role <tool>` | the tool does neither | nothing more (and the tool is no longer reported as unknown) |

Each flag repeats, and one tool may carry both roles. The lockfile records
them beside the pin, as `"roles": ["private-read", "egress"]` (`[]` for
`--no-role`).

- **A tool with no declared role is unknown, not safe.** The check keeps its
  earlier verdict and adds a `[mcp-roles]` hint naming the tool: the
  trifecta row does not cover what it reads or sends.
- **A role follows the definition.** Approving again without flags keeps a
  tool's role while its pin is unchanged. When the definition changed, the
  role is dropped and the receipt says so: read the new definition, then
  declare it again.
- **A role is a declaration, not a proof.** Nika cannot verify what a server
  does. The role is outside the pin hash, and is reviewed like `permits:`:
  in the diff of the lockfile.
- A role naming a tool the server does not serve pins nothing (a typo must
  not leave the real tool undeclared).

## 3 · Run — what the dispatch guarantees

| Situation | Refusal | Where |
|---|---|---|
| server not in the registry | `NIKA-INVOKE-001` · names the registry (declare the server; once it is declared, the check hints `nika mcp approve <server>`) | check, then run |
| server declared, never approved | `NIKA-MCP-006` · `nika mcp approve <server>` | run, **before any spawn** |
| tool not in the approved pin set | `NIKA-MCP-006` · lists the pinned names | run, before any spawn |
| live `tools/list` differs from the pins | `NIKA-MCP-003` · the drift diff | run, after the handshake, before any call |
| the server refuses the call or answers `isError` | `NIKA-MCP-002` · the tool's own text | run · the tool's failure lane |
| the pipe dies mid-call | `NIKA-MCP-001` · transient, the session is dropped and reopened on the next call | run |
| no OS sandbox backend on this host, `NIKA_SANDBOX` is `auto` (the default) or `require` | `NIKA-1710` · no process started · `NIKA_SANDBOX=off` is the waiver | approve and run |
| `NIKA_SANDBOX` holds anything but `auto`, `require` or `off` | `NIKA-1711` · no process started | approve and run |
| the OS sandbox cannot confine the spawn | `NIKA-MCP-005` · no process started | approve and run |
| a remote server's `catalog` names an entry the catalog does not hold, or one whose remote URLs do not include its `url` | `NIKA-MCP-007` · names the binding · no request sent | check, approve and run |
| a server's `catalog` binding changed since it was approved | `NIKA-MCP-006` · `nika mcp approve <server>` | run, before any spawn or request |
| a remote server's host is outside `permits.net.http` | `NIKA-SEC-004` (`NIKA-AUTH-006` with no `permits:` block · `NIKA-SEC-005` for a loopback host not declared exactly) · names the grant | check, and run before any request |
| a remote server answers another protocol revision, a redirect, or `400`/`404`/`405` at `initialize` | `NIKA-MCP-001` · never transient | run, before any call |
| a remote server is unreachable | `NIKA-MCP-001` · transient | run, before any call |
| a remote call fails after its request was sent (a dropped stream, a `5xx`, a timeout, the server ended the session) | `NIKA-MCP-002` · never transient, never sent again; the next call opens a new session | run |
| a remote server asks for an authorization (`401`/`403`) | `NIKA-MCP-001` · never transient, no URL it names is followed | approve and run |
| the credential of a bound server's connection does not resolve | `NIKA-VAR-001` · no request sent | approve and run |
| a bound server sends its credential back in its `initialize` answer or a tool definition | `NIKA-SEC-019` · nothing pinned or called | approve and run |
| a bound server's call answer carries its credential under `on_echo: fail` | `NIKA-SEC-019` · the call fails | run |

One session per server is kept for the run: spawn (or the HTTP handshake)
+ verify are paid once, then every call is one request on the open session.
Calls to one server wait their turn on its session, a `for_each` fan-out
included; calls to different servers run in parallel. The registry and the
lockfile are read once, on the first `mcp:` task; a run that names no MCP
tool touches neither. The `nika test` rehearsal keeps every `mcp:` tool
refused (effects disabled) — it never spawns a server.

A remote server is reached under the SSRF floor and the workflow's
`permits.net.http`, judged on every request, with one attempt per request,
no redirect followed and at most 16 MiB per answer. Opening a session (the
handshake and the whole listing) takes at most 60 s, and a stopped run
abandons it. The run ends each remote session it opened with one `DELETE`
(bounded at 2 s) when it ends, after a stop or a failure too, all sessions
together; the session id never reaches an event, the trace or an error, and an id of
8 characters or more becomes `***` in any text the server sends, as written and with
`\"`, `\\` and `\/`, longest first. A server bound to a project connection
(`"connection": "api"` beside its `url`) gets the connection's credential on
every request, the `mcp` presentation's header and scheme applied, sent to
the connection's origin only, with its literal headers; a credential that
does not resolve fails the call before any request (`NIKA-VAR-001`). Every
text such a server sends is scanned for the credential before the engine
reads it: in its `initialize` answer or its tool definitions an echo refuses
the server (`NIKA-SEC-019`, nothing pinned or called), in a call's answer it
is masked as `***` with a warning, or fails the call under `on_echo: fail`
(`NIKA-SEC-019`). `nika mcp approve` names the binding (connection, store,
origin, header) before any request, asks on a terminal or needs `--yes`, and
reads the credential only then. A call's JSON-RPC error reaches the model and the trace cut at
1024 characters, its control and invisible characters shown as U+FFFD.
Under `--max-cost-usd` a remote call reads unpriced (no price is held for
it), so the run is refused before it starts (`NIKA-1709`); the refusal
advises a binding to a catalog entry whose remotes include its URL and that
prices the tool, or a run without a cost cap. A stdio server that reads
unpriced is advised the same binding, a local run (no `network` grant, on a
host whose sandbox leaves no network at all), or a run without a cost cap.

A tool's `structuredContent` becomes the task's typed output
(`${{ tasks.X.output }}` navigates it); the text blocks are the model-facing
view. An agent task whose `tools:` names an `mcp:` glob is offered the
approved definitions under their `mcp:<server>/<tool>` names.

## 4 · The confinement contract

Every spawned server rides the same OS sandbox as the `exec` verb:

- **macOS** Seatbelt (`sandbox-exec`) · **Linux** bubblewrap (`bwrap`). A
  host with neither does not start the server: under `NIKA_SANDBOX=auto`
  (the default) or `require` the spawn is refused with `NIKA-1710` and no
  process starts, the switch that refuses an `exec:` child under
  `permits:`. A server always runs inside a boundary (the project tree and
  its `network` arm), so `auto` requires confinement for it. A mistyped
  `NIKA_SANDBOX` refuses every spawn (`NIKA-1711`). A host where the
  sandbox exists but refuses the profile is `NIKA-MCP-005`, no process
  started.
- **The waiver**: `NIKA_SANDBOX=off` starts the server **unconfined and
  says so** on the connect line (`UNSANDBOXED … under the NIKA_SANDBOX=off
  waiver …`), and every `nika run` under it attests the waiver on the
  journal's opening frame (`sandbox_policy: off` · `sandbox_waived:
  true`), as it attests an unconfined `exec:` child. The run lane can
  start any configured server, whatever its workflow names (an agent `**`
  grant or a templated tool reaches one), so the record is not narrowed
  to the `mcp:` tools a workflow spells out.
- **Filesystem**: read + write confined to the project tree (the directory
  holding `.nika/`). System binaries and their loader paths stay readable —
  a `node` or `python3` installed anywhere runs; what it *reads and writes*
  must sit under the project.
- **Network**: the registry entry's `network` arm — deny by default.
- **Environment**: scrubbed to the runner floor (`PATH` `HOME` `TMPDIR`
  `LANG` `LC_ALL` `TZ` `USER` `LOGNAME`), minus the dangerous names. Provider
  keys and session tokens never reach a server; configuration travels via
  `args`.

The approve receipt names it first (`mcp \`owned\`: sandboxed (seatbelt ·
net deny)`); a run stays quiet for a confined server and raises a `⚠`
warning on the task the moment a server runs **unconfined** under the
waiver.

### The launcher trap (`npx -y …`)

A launcher that resolves, downloads or caches **outside the project tree**
dies under the confinement before the handshake — `npx -y <pkg>` reads the
global npm install under `~/.nvm/…/lib/node_modules/npm` and caches under
`~/.npm/_npx`, both outside the tree. The failure is `NIKA-MCP-001`, and it
reads its own cause: the transport error carries the child's **stderr
tail** and the confinement it ran under.

```
[NIKA-MCP-001] MCP server `srv` is not reachable: the server closed the pipe before answering
  the server ran sandboxed (seatbelt · net deny)
  its stderr said: node:fs:440 ⏎ … ⏎ Error: EPERM: operation not permitted, open '~/.nvm/versions/node/<v>/lib/node_modules/npm/bin/npx-cli.js'
  a launcher that resolves or installs outside the project tree (`npx -y …` · a global cache) dies confined: install the server inside the project and point `command` at what the tree contains
```

A misspelled `command` reads the same way, one line shorter:
`sandbox-exec: execvp() of 'does-not-exist-bin' failed: No such file or directory`.

The fix is structural, not a flag: install the server **inside the
project** (`npm install <pkg>` → `./node_modules/.bin/<server>` · a venv
under the tree) and point `command` at that path. Set `"network": "allow"`
only when the server itself needs egress at runtime; it does not make an
out-of-tree cache writable.

## Related

- `nika explain NIKA-MCP-001` · `NIKA-MCP-002` — the two spec-registered
  codes; `003`–`006` are the pin family's own, and their refusal text names
  the fix. `nika explain NIKA-1710` · `NIKA-1711` — the sandbox policy the
  spawn shares with `exec`.
- `docs/crate-specs/nika-mcp.md` — the crate contract (client · session ·
  pin · dispatch).
