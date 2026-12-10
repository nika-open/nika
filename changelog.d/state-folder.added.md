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
    folder, is refused with `NIKA-AUTH-013`.
  - **`nika check` shows a STATE rung** for a workflow that names its state
    folder or holds a finding about one.
