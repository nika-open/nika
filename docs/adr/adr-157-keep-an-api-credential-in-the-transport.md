---
id: ADR-157
title: "Keep an API credential in the transport: project connections for nika:fetch"
status: accepted
date: "2026-12-03"
phase: ""
deciders: ["@ThibautMelen"]
tags: ["security", "secrets", "information-flow", "fetch", "http", "project", "connections", "trifecta"]
affects_crates: ["nika-vocab", "nika-schema", "nika-check", "nika-cap", "nika-builtin", "nika-http", "nika-kernel-core", "nika-runtime", "nika-runtime-laws", "nika-error", "nika-catalog", "nika-pack", "nika-exec-runner", "nika-sandbox-seatbelt", "nika-sandbox-landlock", "nika-mcp", "nika-service-execution", "nika-cli", "nika-cli-host"]
affects_layers: []
supersedes: []
superseded_by: []
related: ["ADR-092", "ADR-095", "ADR-158"]
requires: []
enables: []
amends: []
fci: []
inv: []
shadow_zones: []
nika_codes: ["NIKA-SEC-004", "NIKA-SEC-006", "NIKA-SEC-007", "NIKA-SEC-009", "NIKA-AUTH-012", "NIKA-1713", "NIKA-MCP-005", "NIKA-MCP-006"]
timeline: "v0.127"
follow_ups: ["ADR-158: a remote MCP server authenticates through a connection's `mcp` presentation", "a connection for a workflow run outside a project", "credentials carried in a query parameter", "OAuth connections that mint and refresh their own token"]
---

# ADR-157: Keep an API credential in the transport: project connections for nika:fetch

## Context

A workflow that calls an API with a key puts the key in a `nika:fetch` header:
`headers: { X-Api-Token: "${{ secrets.token }}" }`. The flow analysis then marks the
response as carrying the secret, by design:

- `crates/nika-check/src/flow.rs:785` carries the taint of an invoke's args into
  `tasks.<id>.output`.
- The spec says why (`spec/01-envelope.md` §egress): "Sanctioning the egress clears the
  **send**, not the **capture** … the provider saw the key; its response is not provably
  clean."

So the moment that response feeds an `infer:` prompt, a file write or `outputs:`, `nika check`
refuses with `NIKA-SEC-006` or `NIKA-SEC-007` (`crates/nika-check/src/findings.rs:379-415`). The
only repair offered is to sanction the secret toward that sink. Measured with nika 0.125.2 on 2
December 2026, a workflow that fetched with a key and summarised the response:

- was refused with `leak into infer (task brief)`;
- after adding `{ to: "infer" }`, check reported the secret as sanctioned toward the model
  provider.

The user is pushed to authorise their API key toward the model provider. That is worse than the
problem it hides, and every API that authenticates with a key meets it.

Three facts of the engine shape the answer:

- **The project file has a closed key set** (`crates/nika-vocab/src/project.rs:115`: `nika`,
  `ceiling`, `arm`, `traces`, `registry`). The nearest `nika.yaml` above the starting directory
  wins (`discover_reachable`, :590).
- **The transport follows redirects itself** and judges each hop
  (`crates/nika-http/src/lib.rs:362-440`), so a rule attached per hop is enforced where the
  request is actually sent.
- **The trifecta arms its private-data leg from what an effect reaches,** not from how it
  authenticates: an MCP tool arms it when the operator declared it a private read
  (`declared_private_read`, `crates/nika-cap/src/trifecta.rs:93-98`).

One service can also authenticate two ways: a vendor header for its REST API, and
`Authorization: Bearer` for its MCP endpoint.

## Decision

**A project declares connections in `nika.yaml`: a literal `https` base URL, one credential read
from the environment or a file, and how each transport presents it. A `nika:fetch` task names a
connection and a path. The transport adds the credential at the last moment, to requests on the
connection's origin only.** The credential is never a workflow value, so it has no edge in the
flow graph. The response is not secret-tainted; instead it is private data under the trifecta
(§3), untrusted input like any fetch, and it is scanned for the credential before the workflow
sees it (§5).

### 1. Declaration, in `nika.yaml`

```yaml
nika: research
connections:
  api:
    base_url: "https://api.example.com/v1"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }                       # value: the credential as is
    mcp:  { header: "Authorization", scheme: "Bearer" }   # value: "Bearer <credential>"
    headers: { X-Org: "my-team" }                         # literal, never a credential
    reads_private: true                                   # the default (§3)
    on_echo: mask                                         # the default (§5)
```

- **The name** is kebab-case and unique in the project.
- **`base_url`** is a literal `https` URL: no `${{ }}`, no userinfo, no query, no fragment. Its
  path, when present, is the prefix every request keeps (§2).
- **`credential`** uses the closed `source` set of `secrets:` (`env`, `file`). `vault` is refused
  until it resolves, as it is there. A `file` path is resolved from the project directory (the
  one that holds this `nika.yaml`), never from the current directory or the workflow's.
- **A presentation** is `http:`, `mcp:` or both. Each is `{ header, scheme? }`. The value sent is
  the credential, or `<scheme> <credential>`. A presentation header may not also appear in
  `headers:`.
- **`headers:`** holds literal values only. A `${{ }}` there is refused, and so are the headers
  of §2's forbidden list.
- **`reads_private`** (default `true`) and **`on_echo`** (`mask` or `fail`, default `mask`) are
  operator declarations. They exist only here, never in a workflow.
- **What gets committed.** The file names the variable or the file path, never the value. A
  project commits it like a workflow's `secrets:` block.

Why the project file:

- A credential belongs to whoever operates the project, not to the text an author or a model
  writes.
- One declaration serves every workflow of the project.
- `.nika/` is runtime state, not a reviewed source (`spec/01-envelope.md`, "Runtime directory").

### 2. Use, in a workflow

```yaml
permits:
  net: { http: ["api.example.com"] }
  tools: ["nika:fetch"]
tasks:
  search:
    invoke:
      tool: "nika:fetch"
      args: { connection: api, path: "/search?q=${{ inputs.q }}", mode: raw }
```

- `connection` and `url` are mutually exclusive. With `connection`, `path` is required and
  starts with `/`.
- **The resolved URL.** It is built in four steps, never with a relative join (`Url::join` with
  a path that starts with `/` drops the base path):
  1. concatenate the base URL, without its trailing `/`, and the path;
  2. parse the result with the WHATWG URL parser, which resolves `.` and `..` segments, `%2e`
     among them, but decodes no other percent-encoding: `..%2f` survives as written, which is
     harmless because the prefix is not a credential boundary (below);
  3. compare the parsed origin (scheme, host, port) with the base URL's, and refuse when they
     differ;
  4. check that the parsed path starts with the base path segment by segment: `/v1` is a prefix
     of `/v1/search`, not of `/v10/search` nor of `/v1/../admin`, which step 2 has resolved to
     `/admin`.

  A literal path is judged by `nika check`, a templated one at run, before any request.
- **The base path is not a credential boundary.** The credential is bound to the origin (§4). A
  same-origin redirect may leave the prefix, and the credential still rides it. The prefix keeps
  the author's requests where the operator pointed them; it does not fence the server.
- **`headers:`** may add headers. On a connection fetch, `nika check` refuses:
  - the connection's presentation header;
  - a header the connection's own `headers:` sets: the operator scopes access, and an author
    header never overrides it;
  - `Host`, `Forwarded`, `X-Forwarded` and every `X-Forwarded-*`, `X-Real-IP` and
    `True-Client-IP`, which would redirect the request or misstate where it comes from;
  - `Accept-Encoding` (amended by §11): an author's value would turn the client's own
    decompression off, and the echo scan would read compressed bytes;
  - the hop-by-hop headers: `Connection`, `Keep-Alive`, `Proxy-Connection`, `TE`, `Trailer`,
    `Transfer-Encoding` and `Upgrade`.

  Names compare without regard to case, with `_` read as `-`. The run judges the rule twice: the
  builtin refuses these headers on the rendered arguments, and the transport refuses the kept
  ones again on any request that carries a connection's credential, whatever produced it. One
  list serves all three judges (`nika_types::net::KEPT_CONNECTION_HEADERS`).

  A `${{ secrets.x }}` in `headers:` keeps today's rules unchanged: `egress:` decides its send,
  and the capture stays tainted.
- **No crawl.** `traverse` with `connection` is refused at check: the crawl prepares its own
  requests (`crates/nika-builtin/src/net.rs:138`), so it is out of this record's scope.
- **Nothing reads the credential.** There is no `${{ connections.* }}` namespace, and no field,
  output or error carries the credential.

### 3. What `nika check` proves, and what it does not

- **No flow edge.** The credential is not a value of the workflow. No taint source exists for
  it, so it cannot reach a sink, and there is nothing to sanction. A connection fetch raises
  neither `NIKA-SEC-006` nor `NIKA-SEC-007` for it.
- **Authority, declared and shown.**
  - A connection fetch requires a declared `permits.net.http` with an entry equal to the base
    host. A glob that merely matches it is not enough (a `*` would let any base host through),
    and an absent `permits:` block is not either: the workflow itself must name where the key
    goes. Otherwise check refuses.
  - Equal means equal after the normalisation the transport applies to a host (`host_of`: case,
    IDNA, a trailing dot; `crates/nika-http/src/lib.rs:231-237`).
  - The run's admission applies the same rule before the first request, because the per-hop
    guard matches globs (`crates/nika-http/src/lib.rs:261`). That guard is the spec's capability
    layer ③, so the run also refuses on every hop outside `permits.net.http` (`NIKA-SEC-004`),
    as today.
  - Check prints each binding the workflow uses, with the credential's source and the project
    file that declares it, so a nested project file cannot hide which variable is sent:
    `secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com (X-Api-Token)`, in the
    CONNECTIONS panel of `nika check`.
- **The private-data leg.**
  - A connection fetch arms the trifecta's leg ① by default, as `declared_private_read` does for
    an MCP tool. What a key unlocks (private issues, an account, a mailbox) is private data, even
    though the key itself never enters the flow.
  - It is also untrusted ingress (leg ②), like any `nika:fetch`
    (`crates/nika-cap/src/integrity.rs:158`).
  - So a connection fetch whose response feeds an agent that can send to another host completes
    the trifecta and needs a human gate (`NIKA-SEC-009`).
  - The operator disarms leg ① with `reads_private: false` on the connection, in `nika.yaml`
    only, for an API that serves public data.
  - This replaces the secret taint the response would otherwise carry. The spec's "the capture
    stays tainted" gives way to "the capture is private data" for a connection fetch, and the
    spec change says so.
- **What check does not prove:** that the server will not send the credential back, nor where a
  value derived from it goes (§5). Section 5 handles the first at run, as defence in depth, not
  as a proof.

### 4. Run: the transport adds the credential

- **Resolution.** At run start, Nika resolves only the connections the workflow names, through
  the run's secret resolver. A credential that does not resolve fails the task before its
  request, with a typed error that names the connection and the variable, never a value.
- **Where it sits.** The credential never enters `HttpRequest.headers`. It rides the request as a
  typed field (the origin, the header, the value held as a secret) that `nika-http` alone reads,
  at the lowest layer, per hop, as it builds the request it sends. A header map is printed and
  carried from layer to layer, and its rules are written for header names known in advance; a
  connection's header name is chosen by its operator, so the credential stays out of the map.
- **Attachment.** `nika-http` vets each hop's URL as today. When the hop's origin equals the
  connection's, it adds the presentation header and the literal headers; otherwise it adds
  neither.
- **Redirects.**
  - A redirect from a connection request to another origin is refused, with a typed error that
    never names the host (amended by §11): a redirect's host is the server's choice, so the error
    says "another origin". It is not followed without the credential: an authenticated API that
    sends the caller elsewhere is a misconfiguration or an attack, and following would silently
    change who answers.
  - A redirect on the same origin is followed, credential included, under the existing cap of 5
    hops, even when it leaves the base path (§2).
- **Where the credential never goes:**
  - never in the argv or environment of a child: the fetch runs in process, and `exec:` has no
    connection field;
  - never in a task's input record;
  - never in an event: the trace records the connection's name and the header's name.
- **Masking.** The credential joins the run's masker needles, so an accidental copy in an event
  or an output is masked as a secret is.

### 5. The response: scanned, masked, still untrusted

- **The real risk.** A server that echoes the credential (an error page, a debug dump, a request
  log) would hand it on to where the response flows: the model provider, through an `infer:` or
  `agent:` prompt, and the run's `outputs:` and files. The scan exists to stop that.
- **Where it scans.** Four places (amended by §11), each before the value is released:
  1. the raw response, body and headers, before any extraction;
  2. the extracted value, after `mode`, `selector` or `jq`, its object keys included, because an
     extraction can restore a credential the first scan could not see (`jq` with `@base64d`, an
     HTML entity decoded by the article mode);
  3. the body kept for a status listed in `response.accept`;
  4. the text of a failure, its message and details, before the failure reaches the workflow.
- **The forms it looks for:**
  - raw;
  - JSON-escaped, the masker's own second form (`crates/nika-runtime-laws/src/secret.rs:344`),
    and the other spellings JSON allows for the same string: `\/` for `/`, and `\uXXXX` for any
    character;
  - percent-encoded, by decoding the haystack (`%XX` of either hex case, with `+` read both as a
    space and as written), and percent-encoded twice (amended by §11);
  - HTML character references, numeric and named (amended by §11);
  - hex, lower and upper case;
  - base64, standard and URL-safe, padded and unpadded, at the three alignments a value can
    take inside a longer encoded string. This covers a Basic `user:token` and a dump that
    encodes the credential among other bytes. Each alignment is the credential encoded after 0,
    1 and 2 preceding bytes, keeping only the characters its neighbours do not change.
- **On a hit.**
  - Each hit is replaced with `***`.
  - The call's warning records the connection, the count and the forms, never the value, and
    the run line shows it. No separate event is emitted.
  - With `on_echo: fail`, the task fails instead.
- **The limit, said plainly.** This is defence in depth, not proof. A server can return the
  credential transformed beyond these forms; it already holds the credential, and the scan
  stops the ordinary accident.
- **Derived tokens leave untainted.** A token-exchange response (a session or access token
  minted from the credential) is a new value Nika does not know. It is neither scanned for nor
  masked, and it flows as data. A workflow that needs such a token declares it as a secret of
  its own, or waits for the OAuth connections named in the follow-ups.

### 6. `NIKA-SEC-006` once connections exist

The rule does not change. Its fix line does, when the leak's source is a secret sent in a
`nika:fetch` header:

- **When a project connection's origin matches** the fetch's literal host, the fix line puts
  `connection: <name>` with `path:` first, with the `permits.net.http` entry equal to its host
  when the workflow lacks one.
- **When none matches**, it puts "declare a connection for `<host>` in nika.yaml" first.
- **The second repair keeps the rule.** The leaked value is the record of the fetch that
  received the secret, and a repair never widens a secret's `egress:` rule: the line goes on with
  the repair the check already gives for such a record (read it only in a `when:` guard, or order
  the task after the fetch and pass a literal). It never proposes an `egress:` sanction toward
  the sink.
- **The message says why**, for example: `leak into infer (task brief) — secrets.token →
  tasks.search.output → with.body @ brief · fix: call `search` through the project connection
  `api` (`connection: api` with `path:`), so its response carries no secret · or keep the
  `egress:` of `secrets.token` as it is — `brief` reads the record of `search`, which received
  the secret, …`.
- A route field (a model, a working directory, a save path, a tool path) keeps its own repair.

### 7. MCP

This record defines the `mcp` presentation, and ADR-158 uses it. A remote MCP server entry in
`.nika/mcp_servers.json` names `connection: <name>`, and its URL's origin must equal the
connection's. Wiring the remote transport, its session and its discovery is ADR-158's decision.

### 8. Codes

The spec change allocates them. Proposed cases:

- an unknown connection, at check;
- an invalid declaration (base URL, source, header clash, a forbidden header), at check;
- a connection fetch whose `permits.net.http` has no entry equal to the base host, at check;
- a forbidden header on a connection fetch, and `traverse` with `connection`, at check;
- a path that leaves the base URL, at check when literal, at run otherwise;
- a credential that does not resolve, at run;
- a redirect off the connection's origin, at run;
- a masked echo, as a warning, and its `on_echo: fail` form.

### 9. Closed after review (3 December 2026)

The review of the first implementation found ways a workflow could reach or bend the
credential. Each is closed, and the spec says the same:

- **No namespace holds a credential.** The credentials ride a map of their own: the masker, a
  call's transport secrets and the connection binding read it, no expression does. A secret
  named under the `connection:` prefix is refused (`NIKA-PARSE-014`).
- **The workflow never reaches the store.** A secret declared with the store of any connection
  of the project, bound or not (amended by §11), and an `fs.read` that covers a connection's
  credential file, are refused (`NIKA-AUTH-012`). A `file` credential is a relative path with
  no `..`; the discovery checks that an existing file stays under the project directory through
  links, and the run checks again just before it reads the file, leaving the credential unbound
  when it leads out. A base URL names a domain, never an IP literal or `localhost`
  (`NIKA-PARSE-029`).
- **A value never becomes syntax.** Each value a template inserts into `path` is one
  percent-encoded segment; `.` and `..` are refused (`NIKA-SEC-017`).
- **The code names the broken rule.** A redirect off the origin is the connection's refusal
  (`NIKA-SEC-017`) whatever its URL carries, and a host that holds one of the run's secrets is
  never printed.
- **The echo scan decodes.** A partial percent or JSON encoding is found by decoding the text
  around each place the credential could sit.
- **Not wired, and failing closed alike.** A child workflow is checked and run without the
  project's connections, and a surface that never reads `nika.yaml` says so in its refusal.

### 10. Closed after the second review (3 December 2026)

- **File identity, not spelling.** Check compares spellings; the run compares the file itself
  (its canonical path and, on unix, its device and inode). A declared `file` secret that is a
  connection's credential file refuses the run before any secret resolves, and the file
  builtins refuse every read and write that reaches it, whatever `permits.fs` grants
  (`NIKA-AUTH-012`). While a connection reads the environment, `/proc/<pid>/environ` is refused
  the same way.
- **Every connection, every workflow.** The store rule covers every connection of the project,
  bound or not, a child judged against its root, and `permits.fs.write` as well as
  `permits.fs.read`.
- **Harness seats.** A seat reads files on its own and Nika confines nothing there: a run that
  binds a `file` credential and seats an `agent:` on a harness is refused at admission and
  blocked at check (`NIKA-AUTH-012`). An `env` credential is not affected: every seat spawn
  clears its environment and passes a fixed floor, refusing credential-shaped names. The rule
  refuses even when the seat and the bound credential are unrelated. Its limit (amended by
  §11): a seat runs as the user, unconfined. It can read any file the user can, the credential
  file of a connection the run does not bind included, and the engine's environment through
  `/proc/<ppid>/environ` or `ps eww`. The rule narrows that exposure; it does not close it.
- **Only checked tasks are bound.** A connection binds only for the tasks check listed with it.
  No input reaches this today (a single-expression `args:` is a parse error, a templated
  connection name a check refusal), so it is defence in depth.
- **The redirect host is never named** on a connection request, and the kept headers gain the
  other client-address headers, `Via` and the target and method overrides.
- **The echo scan decodes the whole response,** one view at a time (percent, double percent,
  JSON, both compositions, HTML references), with at most two views alive and a linear search.

### 11. Closed after the third review (3 December 2026)

- **Every path to a process environment.** While a connection reads its credential from the
  environment, any canonical path under `/proc/` whose last component is `environ` is refused,
  as a `file` secret and as a builtin read: `/proc/<pid>/environ`,
  `/proc/<pid>/task/<tid>/environ` and `/proc/thread-self/environ` among them.
- **No passthrough of a credential.** Check refuses with `NIKA-AUTH-012` a `permits.env` name
  equal to a connection's env key, in the root workflow and in its children. The run drops every
  withheld env key from an `exec:` command's passthrough. A harness seat gets a fixed floor and
  its adapter's passthrough list, with credential-shaped names refused, and a stdio MCP server
  gets the runner's floor only; neither receives a `permits.env` name.
- **Paths judged as the system reads them.** The check's store rule compares paths without
  regard to case, failing closed on a case-sensitive filesystem. It reads a `~/` or `$HOME/`
  grant with the operator's home, and judges the credential file by its canonical path and by
  that path's macOS alias without the `/private` prefix (`/private/tmp/…` is also `/tmp/…`).
- **The exec jail.** At run, an `exec:` whose OS jail would bind a credential file is refused
  before any spawn (`NIKA-AUTH-012`). The jail binds each fs grant's literal prefix; the run
  expands `~/`, resolves the prefix to its canonical path and compares it with the credential
  file in any letter case. While a connection reads its credential from the environment, an
  `exec:` whose jail prefix is `/proc`, an ancestor of it or a folder under it is refused too,
  at check and at run. This is a refusal before the spawn, not a deny of the credential path
  inside the seatbelt or bubblewrap sandbox; that deny is left to a later change.
- **The union of the project files.** The stores withheld are the union of the connection
  stores of every `nika.yaml` found walking up to the filesystem root from each root a surface
  uses: the workflow file's folder, the root the builtins and the exec jail resolve against
  (the working directory on the local surface), and the held root for serve. Each root is
  walked at its absolute and at its resolved (canonical) place. A nested project file does not
  hide its parent's stores. Binding still follows the governing project file only; withholding
  is the union. Every project file, the governing one found at admission and each one in the
  union, is read as a bounded regular file: at most 1 MiB, opened without blocking, so a FIFO
  swapped in under the name is refused and never waited on, and its type is judged again on
  the open handle. While any project file in the union exists but is not a regular file,
  holds more than 1 MiB, fails to read for any reason other than a denied permission, or does
  not parse, the stores are unknown and everything fails closed: the run is refused
  (`NIKA-AUTH-012`, naming the file), a room copies nothing and refuses, and the compose-time
  reads (prompt, system and schema files, and skills) are refused. An absent file declares
  nothing, and so does a file this process may not read (an exec sandbox over a nested run),
  since the workflow's builtins cannot reach it either. With no `nika.yaml` on any of those
  paths, nothing is withheld.
- **The surfaces.** The stores are withheld on the CLI with a file, stdin, serve, the
  scheduler, cost review, `nika test`, and the compile and onboarding rooms. A rehearsal room
  also refuses to copy in an observed file that is a credential store, by path and by file
  identity, so its text is never held in a receipt.
- **The open file is judged again.** Once a builtin has opened a file, under a declared
  `permits.fs` boundary or under none, by its plain read or by the contained read that walks
  held folders without following a link, and once the secret resolver has opened a declared
  `file` secret, the identity read from the open handle is compared again with the withheld
  stores.
  While the environment is withheld, any file a builtin read opens on procfs is refused too,
  judged on the open handle's filesystem type (`fstatfs`), so any procfs mount counts, a second
  one included, whatever name led there. A secret whose open lands on a credential file, or on
  procfs while the environment is withheld, refuses the run (`NIKA-AUTH-012`). This closes the
  window in which a parent directory is swapped between the judgment and the open, for
  credential files and for procfs alike. A volume that reports inode 0 tells no file identity:
  there a plain read is compared by canonical path only, and a contained read is refused while a
  credential store is withheld, since it cannot be judged on its open file.
- **Files read at compose time.** A prompt, system or schema `{ file: }` and a skill are judged
  by file identity at check: a hard link or another letter case that reaches a credential file is
  refused (`NIKA-AUTH-012`). A committed symbolic link was already refused (`NIKA-FILE-001`). A
  `vision:` file is read through `nika:read`, so the builtin guard covers it. A run does not
  carry project files yet (`NIKA-FILE-002`).
- **More kept headers.** `X-HTTP-Method`, `X-Method-Override`, `X-Original-Host` and `X-Host`
  join the target and method overrides, and `Accept-Encoding` joins the kept list: an author's
  value would turn the client's own decompression off, so the echo scan would read compressed
  bytes. The client never asks for zstd.
- **The echo scan covers more.** It also scans the keys of an extracted JSON object and the text
  of a failure (its message and details) before the failure reaches the workflow. A credential
  made only of hex digits is looked for in lower case and in upper case, not in a mix of cases;
  the decoded views are searched the same way. The forms are also searched in the JSON-decoded
  view itself, so a base64 echo written with `\/` escapes is found. The raw, hex and base64
  forms are also found when wrapped across lines, in the text and in its JSON-decoded view.
  Past 4 GiB it masks the whole text, failing closed; the 64 MiB body cap keeps a response far
  below that.
- **Harness seats keep their rule** (§10), with its limit now written down.
- **No stdio MCP server beside a `file` credential.** A stdio MCP server runs in a jail that
  binds the whole project folder, read and write, and a `file` credential always sits in that
  folder. So a workflow that starts one (an `invoke:` of `mcp:<server>/<tool>`, or an `agent:`
  tool entry under `mcp:`, globs included) while the project declares a `file` credential,
  bound by the workflow or not, is refused with `NIKA-AUTH-012`: at check, as a finding at the
  task whose fix names `source: env`, and at run start, before any server starts. The engine
  reaches only stdio MCP servers today, so every `mcp:` tool counts. A remote (http) server,
  once the engine reaches one, runs in no local jail with the project bound, and this rule will
  not apply to it.
- **The fix line names both remedies.** When a broad grant covers a `file` credential, the
  `NIKA-AUTH-012` fix line offers a narrower grant that leaves the credential's folder out, or
  `source: env`.
- **No run rewrites the project file that declares the connections.** Every project file that
  declares a connection, the governing one and each one in the union, is withheld from writing as
  the credential stores are from reading. At check, a `permits.fs.write` grant that covers the
  governing project file or one above it that declares a connection (discovery records those), as
  a builtin writes or as an `exec:` jail binds, is refused with `NIKA-AUTH-012` at the grant, one
  finding per file; its fix names a narrower grant. At run, a builtin write that reaches any of
  those files, by canonical path or by device and inode, is refused, and a run whose `exec:` jail
  would bind a folder holding one writable is refused before any spawn. While the project
  declares connections, a file builtin writes or creates no file named as a project file (any
  name discovery reads, in any letter case), existing or not. A read grant over them stays
  allowed. `nika check` prints the origin each connection reaches before the run. The name rule
  folds letter case, Unicode included. The non-blocking open of a project file uses the flag
  value of the targets Nika ships (Linux on x86_64 and aarch64, macOS) and of the other targets
  the code names; on any other target the file's type is still judged before and after the
  open, but a FIFO swapped in between would block the open there.

The project file and the MCP state files (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`), in
every project (amended on 6 December 2026):

- **Child grants are judged at check.** `nika check` judges each child workflow's `permits.fs`
  against the root project's connection files with the root's rules: a grant over a
  connection's credential file, a `permits.fs.write` grant over a project file that declares
  connections or over the project's MCP state files, and, while a connection reads the
  environment, the grant of a child that runs an `exec:` whose jail would bind `/proc` are
  refused (`NIKA-AUTH-012`) at `permits.fs.read of <child>` or `permits.fs.write of <child>`.
- **Builtin writes are judged by name and by node.** `nika:write` and `nika:edit` refuse, before
  any write, a file named `nika.yaml`, or `.nika/mcp_servers.json` or `.nika/mcp_pins.json`, in
  any letter case and with trailing dots and spaces left out. The write lands in its folder's
  canonical path, and a file that is, by device and inode, the project file of that folder, an
  MCP state file of a `.nika` folder or, while the project declares connections, a file
  withheld from writing or a connection's credential file is refused before the write; a file
  such a write created is removed while its path still opens it.
- **The jails hold them.** Whatever its write grants cover, an `exec:` task or a stdio MCP
  server is denied the run root's `nika.yaml`, its `.nika` folder and the MCP state files in it;
  an `exec:` task is denied the same entries at the top of each write grant and in each folder
  above the run root that a write grant covers. On macOS none of these files can be written,
  created, removed or renamed, and the `.nika` folder can be neither created, removed nor
  renamed. On Linux each of these files that exists when the task or server starts is
  read-only, and each of these folders that exists then stays in place.
- **A run reads them again at its terminal.** As it starts, a run reads the project file in
  every folder up from each root it reads against, the MCP state files at each root and beside
  each project file found, and the project file and the MCP state files at the top of each
  folder its write grants bind. It reads them again at its terminal (its close, a pause, a
  budget stop or an operator's stop), once its MCP sessions have ended. A file created, removed,
  rewritten, replaced, given another hard link or no longer readable in between fails the run
  with `NIKA-1713` (cause `refused`), and that run does not resume.
- **A server is reached only while its approval is on record.** `nika mcp approve <server>`
  records, owner-only under `~/.nika/guard/<SHA-256 of the canonical project root>/`, the
  server's entries in both MCP state files, the rest of both files and each file's node, and
  only while `.nika/mcp_servers.json` still holds the text it read before asking. A run reaches
  a server only while all of these still match; otherwise its call is refused with
  `NIKA-MCP-006` before any process starts or any request leaves. A change to the server's entry
  refuses that server; any other change refuses every server, as do a guard folder that cannot
  be read and a home that is not known.
- **A project file a refused run changed stays held.** When a run is refused with `NIKA-1713`
  and a project file it guards holds content at its terminal (created, rewritten, replaced or
  given another hard link), the run records it in the guard folder of the folder that holds it.
  While it holds that content, every run that guards it is refused with `NIKA-1713` before any
  event. Other content lifts the hold only in a plain file of its own: one name, no symbolic
  link. While the guard folder cannot be read, a run whose project file holds content is
  refused.
- **No workflow writes `~/.nika`.** A `permits.fs.write` grant whose folder is `~/.nika`, holds
  it or lies inside it is refused with `NIKA-AUTH-012`, by `nika check` as written and again at
  run, where the grant's folder is read at its canonical place and with its `..` folded, in any
  letter case, against each place of `~/.nika`: `~/.nika` itself and the folder a symbolic link
  there names. The engine follows that one link and none past it or below it. While the link
  names its folder through a further link, every write grant and every stdio MCP server is
  refused, and no guard record is read or written.
- **No stdio MCP server at or around `~/.nika`.** A stdio MCP server whose canonical project
  folder holds `~/.nika`, at either of its places, is it or lies inside it is not started
  (`NIKA-MCP-005`), whatever backend or waiver the sandbox policy finds.
- **One home.** A door (`nika run`, `nika serve`, the service driver) passes the operator's home
  once; the exec jail, `NIKA-AUTH-012`, `NIKA-MCP-005`, the approvals and the holds read that
  home. With no home known, no hold is kept and every MCP server is refused (`NIKA-MCP-006`).

Their limits:

- **A library runtime with no guard home keeps no ledger.** It reads no approval and keeps no
  hold; its MCP plane judges by the pins alone, its stdio connector judges no project folder
  against a home, and its `NIKA-AUTH-012` reads an absolute `HOME`.
- **The `~/.nika` rule follows only the links on `~/.nika`'s own path.** A link elsewhere is
  not followed by the rule.
- **A harness seat runs as the user, unconfined** (§10): none of these rules narrows it.

## Consequences

### Positive

- **An authenticated API needs no sanction toward the model.** Its response can feed a model, a
  file or `outputs:` under the trifecta's rules (below), and the key is never authorised toward
  the model provider.
- **The human sees every binding.** Check names each key, the origin it goes to and its header,
  and the workflow's own `permits:` must name that host.
- **The trifecta still sees the data.** A connection fetch is private data by default, so a
  chain from a private API to an external send keeps its human gate.
- **One declaration per API, per project,** shared by every workflow that calls it.
- **Redirect safety by construction.** The credential is attached per hop, to one origin, from a
  field no header map holds.
- **A server's echo of the credential** is masked and recorded, in the raw response and after
  extraction.
- **It serves any key-based API,** and its `mcp` presentation is ready for ADR-158.

### Negative

- **The language grows.** It gains a `nika.yaml` key, two `nika:fetch` arguments, a run warning
  and new codes, all through a spec change with conformance cases.
- **The trifecta's three legs meet on almost every connection workflow.** A connection fetch
  arms leg ① (private data, by default) and leg ② (untrusted ingress), and the connection forces
  a non-empty `permits.net.http`, which arms leg ③. So every task able to send out that the
  response reaches needs a human gate, including a second fetch on the same connection: search
  then details, or the next page. Same-connection fetches are not exempt, because one API can
  move private data into a public place. The operator removes the gate for an API that serves
  public data with `reads_private: false`. That is the intended default, but it is a gate a
  sanctioned secret header does not raise today.
- **A workflow run outside a project cannot use a connection** in this version. It keeps
  `secrets:` and `egress:`.
- **A scan costs time and memory.** It is linear in the response, which the body cap bounds
  (64 MiB), and it runs up to three times. Measured: at most two decoded views are alive at
  once, about 10 bytes of views per body byte, so about 640 MiB at the 64 MiB body cap.
- **The echo scan has known limits.** It does not find the credential in a body compressed with
  zstd (the client never asks for zstd, and an author's `Accept-Encoding` is refused on a
  connection request), in encodings stacked beyond the composed views, in HTML references
  combined with another view, nor in an HTML reference written without its `;`. Nor does it
  undo a wrapped credential with indentation, tabs or header folding, a line break inside the
  percent or HTML view, JSON escaped twice, hex in a mix of cases, or a reflected value served
  as a compressed file.
- **A transformed echo and a derived token are not caught.** The masking is a defence in depth
  and is described as one.
- **Check depends on the project file.** A workflow must find the same `nika.yaml` at check and
  at run: discovery starts from the workflow file's directory, not from the current directory.

- **A known limit, not fixed here.** On Linux, a process of the same user can read another
  process's environment through `/proc/<pid>/environ`. That holds for every env-sourced secret,
  not only a connection's: the run refuses every `environ` path under `/proc/` to its own
  builtins and `file` secrets, but a program the operator runs beside Nika is outside its reach.
- **Every read of a process environment is refused.** While a connection reads the
  environment, a workflow cannot read any `environ` path under `/proc/`, whatever process it
  names, and no `exec:` may have a jail prefix of `/proc`, of an ancestor of it (`/` included)
  or of a folder under it.
- **A `file` credential narrows the grants.** A project with a `file` credential makes every
  broad grant that covers the credential's folder fail check with `NIKA-AUTH-012`, since a
  grant cannot exclude a path. The remedies are a narrower grant that leaves the credential's
  folder out, or `source: env`; the fix line names both.
- **One token, one role.** A token cannot be both a connection's credential and an env
  passthrough or a declared secret. An operator who needs both uses two variables.
- **No stdio MCP server in a project with a `file` credential.** A workflow of such a project
  cannot start a stdio MCP server, even one unrelated to the connection; the remedy is
  `source: env`.
- **Volumes without inodes.** A volume that reports inode 0 is compared by canonical path only,
  so it raises no false refusal, and a hard link on such a volume is not recognised as the
  credential file.
- **A harness seat is not confined.** It runs as the user: it can read any file the user can,
  the credential file of a connection the run does not bind included, and the engine's
  environment through `/proc/<ppid>/environ` or `ps eww`. The seat rule of §10 narrows that
  exposure; it does not close it, and it also refuses a seat that has nothing to do with the
  bound credential.
- **The exec jail is judged before the spawn.** The run refuses an `exec:` whose OS jail would
  bind a credential file. The OS sandbox itself holds no deny for the credential path; that is
  left to a later change. The jail rule compares paths, so a hard link to a credential placed
  under a jail prefix is not caught by it.
- **Some opens are not judged again.** Writes through a held parent folder, the `data.path` of
  `nika:chart`, the raw reads of `nika:image_fx` and the compose-time reader are judged by path
  and by identity before the open, but not again on the opened file. A parent folder swapped
  between that judgment and the open could land them on a credential file or, while the
  environment is withheld, on procfs.
- **Serve captures without the stores.** On serve, the captured world's skills and child
  workflows are captured without the withheld stores being applied.
- **Folding case fails closed.** On a case-sensitive volume, the store rule refuses a grant that
  differs from the credential's path only in letter case, though that grant would not reach the
  file. A difference in Unicode normalization between two spellings fails closed too.
- **A sibling project's credential is not withheld.** A credential file in a folder outside
  every root's chain, such as a sibling project, is not withheld; only an operator-level list
  of credential paths could reach it.
- **Check judges the governing project file only.** `nika check` judges the stores of the
  governing project file. Stores that come only from the union are refused at run, which fails
  closed.
- **A parent's credential file blocks stdio MCP below it.** A parent project's `file`
  credential blocks a stdio MCP server in a nested project, even when the server's jail binds
  only the nested folder. This fails closed.

### Neutral

- `secrets:` and `egress:` keep their meaning for every other use, including a secret written by
  hand in a fetch header.
- The flow analysis (ADR-092) is unchanged: the credential simply never enters it.

## Evidence / Affected code

- `crates/nika-vocab/src/project.rs:115,144,590` · the project keys, `Project`, discovery.
- `crates/nika-schema/src/parser/envelope_values.rs:247,341` · `secrets:` and `egress:` parsing,
  which the credential reuses.
- `crates/nika-check/src/flow.rs:125,785,1159` · the taint source and the invoke effect.
- `crates/nika-check/src/declass.rs:41-60,494` · the three layers and the literal host.
- `crates/nika-check/src/findings.rs:379-415` · the `NIKA-SEC-006` and `NIKA-SEC-007` lines.
- `crates/nika-cap/src/trifecta.rs:86-102` and `crates/nika-cap/src/integrity.rs:158` · the
  legs, `declared_private_read`, ingress.
- `crates/nika-builtin/src/net.rs:127-141` and `crates/nika-builtin/src/defs.rs:354-375` · the
  fetch arguments and the crawl's early return.
- `crates/nika-http/src/lib.rs:231-261,362-440` · host normalisation, the declared boundary and
  the redirect loop.
- `crates/nika-runtime-laws/src/secret.rs:76,344` · the masker and its needles.
- `crates/nika-mcp/src/client.rs:61,570` · `.nika/mcp_servers.json` and the remote transport.

## Alternatives considered

1. **Lower `NIKA-SEC-006` to a warning.** Rejected: default-deny is the check's purpose, and the
   defect is the missing primitive, not the rule.
2. **A file under `.nika/`** (`connections.json`). Rejected: `.nika/` is runtime state, not a
   reviewed source.
3. **Connections in the workflow file.** Deferred. It would repeat one declaration in every
   workflow, and put the routing of a credential into text that authors and models write. It
   remains the candidate for a workflow run outside a project.
4. **Move the credential but keep the response secret-tainted.** Rejected: the user still meets
   the refusal this record exists to remove. Leg ① carries what the taint was protecting.
5. **Leave the response clean of any label.** Rejected: what a key unlocks is private, and a
   private API feeding an agent that sends out must keep its gate.
6. **Accept a glob in `permits.net.http` as the binding.** Rejected: the workflow must name the
   host its key goes to, so a reader sees it without resolving a pattern.
7. **Follow a redirect to another origin without the credential.** Rejected: it changes who
   answers without a word.
8. **A credential in a query parameter.** Rejected for now: URLs land in traces and logs.
9. **Hand the credential to `exec:` or to a stdio MCP server's environment.** Rejected: a child's
   environment is readable by the same user's other processes.

## Related

- ADR-092 · the static-analysis ladder and the flow analysis this record leaves unchanged.
- ADR-095 · the exec layers, which receive no connection.

## Notes

- **Status.** Accepted on 3 December 2026, after an independent engine review and an
  adversarial pass on the credential paths. The language part is a normative nika-spec change
  with its conformance cases; it merges with the engine change.
- **Scope.** A connection is the user's own key for an API they call. Nothing here is a hosted
  or managed service.
