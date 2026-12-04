- **Project connections keep an API credential in the transport.**
  - **A connection.** A `nika.yaml` may declare `connections:`: a literal
    `https` base URL, the `env` or `file` store a credential is read from,
    and how HTTP and MCP present it. A `nika:fetch` names one with
    `connection:` and `path:`. The run resolves the credential at start,
    only for the tasks the check listed. `nika check`, `nika run` and
    `nika arm` find the project file the same way, from the workflow file's
    own directory up.
  - **The credential stays the operator's.** It is never a workflow value:
    no expression can name it (a secret under the `connection:` prefix is
    refused), and no workflow of the project declares its store, passes its
    env key through `permits.env`, or reads or writes its file. This is
    judged at check by spelling, with the operator's home and in any letter
    case, and at run by file identity, again on the file each read actually
    opened, under no `permits.fs` block too and at each symlink hop it
    follows; a prompt or skill file read at check is judged by identity too.
    The stores withheld are the union of those of every `nika.yaml` above
    each root a surface uses (the workflow file's folder, the folder the
    builtins and the exec jail resolve against, the root serve holds), so a
    nested project file does not hide its parent's; binding still follows
    the governing project file only. A project file above a root that exists
    but cannot be read, for any reason but a denied permission, or does not
    parse refuses the run (`NIKA-AUTH-012`). While a connection reads the
    environment, a read that opens a file on procfs is refused. A project
    file that declares a connection is never written by a run: a
    `permits.fs.write` grant or an `exec:` jail that would write it is
    refused (`NIKA-AUTH-012`), and while the project declares connections a
    file builtin writes or creates no file named as a project file, in any
    letter case. The stores are withheld on the CLI with a file, stdin,
    serve, the scheduler, cost review, `nika test`, and the compile and
    onboarding rooms, and a rehearsal room never copies in a credential
    store. An `exec:` whose jail binds a credential file, and a stdio MCP
    server or a harness seat beside a `file` credential, are refused. While
    a connection reads the environment, every process environment path is
    withheld, and an `exec:` whose jail prefix is `/proc`, an ancestor of it
    or a folder under it is refused.
  - **The transport.** It attaches the credential per hop, to the
    connection's origin only. A request that would leave that origin is
    refused before any contact, without naming the host. A value inserted
    into `path:` is one encoded segment. The headers the transport keeps
    (`Host`, the forwarding and client-address headers, `Via`, the target
    and method overrides, `Accept-Encoding`, the hop-by-hop headers) are
    refused, and an author header never overrides the connection's own.
  - **The echo scan and the check.** The response, its object keys and a
    failure's text are scanned for the credential (raw, JSON-escaped,
    percent-encoded, hex and base64, the raw, hex and base64 forms also
    when wrapped across lines, and partial encodings found by decoding the
    whole text) before the workflow sees it; each echo is masked, or
    refused under `on_echo: fail`.
    `nika check` binds each key to an equal `permits.net.http` entry, shows
    where every key goes, counts a connection fetch as private data for the
    lethal trifecta unless the operator declares `reads_private: false`,
    and offers a connection first when a secret sent in a fetch header
    taints its response. New codes: `NIKA-PARSE-029`, `NIKA-SEC-017`,
    `NIKA-SEC-018`, `NIKA-SEC-019`, `NIKA-AUTH-012` and
    `NIKA-BUILTIN-FETCH-002`.
  - **Known limit.** Three writers are not narrowed around the project
    file: a stdio MCP server's write grant over the project folder; an
    `exec:` jail over a folder below the project, which can create a new
    project file there or rewrite a nested one that declares nothing; and a
    harness seat, which is not confined. `nika check` prints the origin each
    connection reaches before the run.
