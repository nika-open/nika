- **A closed workflow can keep its own state between runs, in
  `.nika/state/<name>/`.**
  - **The folder is reserved.** A `.nika/state` folder is reserved at any
    depth of the project, in any letter case. Only a literal `permits.fs`
    entry naming the workflow's own folder reaches one:
    `./.nika/state/<name>/` or `.nika/state/<name>/`, or a path or glob
    under it, matched byte for byte. A wide glob such as `./**` never
    reaches into one, at check and at run. An entry that is the folder
    itself names that folder alone; a file in it is granted by a path or a
    glob under it. Any other grant that reaches a state folder is refused
    with `NIKA-AUTH-013`. At run, the own entry reaches the folder only when
    `.nika`, `.nika/state` and `<name>` are real directories under the
    project root, and a `nika:grep` or `nika:glob` walk from outside a
    state folder leaves it out.
  - **Only a closed workflow names its folder.** A workflow whose permits
    name its state folder is refused with `NIKA-AUTH-013` unless it is
    closed: every read entry names its own folder, it has no `inputs:` key,
    no project connection, no exec grant, no `mcp:` tool, no `agent:` task,
    no child workflow and no file read into a prompt, it invokes only the
    builtins spec 10 lists, only a leaf `nika:notify` receives a secret, no
    host is a loopback or `*.localhost` name, and no expression reads a
    task's whole record, a group, or a task's error beyond its
    `.error.code`. In a closed workflow, a read of its own state folder is
    not the private read of the lethal trifecta.
  - **A child workflow never names a state folder.** A call to a child
    workflow that names its own state folder, or holds a grant on any state
    folder, is refused with `NIKA-AUTH-013`, at check and, for a child
    resolved only at run, at admission, before any task of it runs.
  - **The engine keeps the digest of every file a closed run wrote** into a
    state folder, in its own folder. A read of a state folder, the one
    inside `nika:edit` included, is served only bytes that record holds,
    and a resumed run never writes a state folder; both are refused with
    `NIKA-AUTH-013`.
  - **A write into a state folder lands through its folder, held.** The
    folder is walked from the root refusing a link at every component, so
    a folder swapped for a link never redirects the write, and a link or a
    hard link at the file's name is replaced, never written through.
  - **A chart, an image or speech never lands in a state folder.**
    `nika:chart`, `nika:image_fx`, `nika:image_compose`,
    `nika:image_generate` and `nika:tts_generate` refuse such an output
    with `NIKA-AUTH-013` before any work.
  - **A program a run starts reaches no state folder the engine
    records.** The jail of an `exec:` task, a child workflow's included,
    and of a stdio MCP server leaves out the engine's own folder and the
    state folder of every project the engine keeps a record for. When
    those projects cannot be listed whole, no program starts.
  - **A path is judged whole at run.** In a project whose root is or lies
    in a state folder, every path under that root, the workflow's own
    folder included, is in that folder.
  - **In a workflow that names its state folder, an `infer:` runs through a
    model provider's API.** An `infer:` on an agent application's seat is
    refused with `NIKA-AUTH-013` before the seat starts.
  - **An `agent:` stops on a credential store or state folder refusal.** A
    tool call refused with `NIKA-AUTH-012` or `NIKA-AUTH-013` ends the loop
    as the other boundary refusals do, and is never fed back to the
    model.
  - **`nika check` shows a STATE rung** for a workflow that names its state
    folder or holds a finding about one.
