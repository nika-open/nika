- **A run fails with `NIKA-1713` when its project or MCP state files
  changed while it ran.** As it starts, a run reads the project file
  (`nika.yaml`) in every folder up from each root it reads against (the
  workflow file's folder, the working directory, the project `nika serve`
  holds), the MCP state files (`.nika/mcp_servers.json`,
  `.nika/mcp_pins.json`) at each root and beside each project file found,
  and the project file and the MCP state files at the top of each folder
  its `permits.fs.write` grants bind. It reads them again at its terminal
  (its close, a pause, a budget stop or an operator's stop), once its MCP
  sessions have ended. A file created, removed, rewritten, replaced, given
  another hard link or no longer readable in between fails the run: its
  one terminal frame settles `failed` with cause `refused` and `NIKA-1713`
  instead of any other verdict, naming each file (from the run's root
  when it sits under it) and how it changed. `nika run` exits 3. A run
  whose terminal frame settled `NIKA-1713` does not resume: `--resume`
  exits 3 before any task runs or any file comes back from quarantine,
  and `nika explain` offers a new run. Within 16 MiB, a new modification
  time alone is no change, nor the same bytes saved again under the name;
  a larger file is also judged by its size and by when its status last
  changed. A name whose content could be read neither time, such as a
  link that names nothing, changes only when the link itself does.
  Review the change, then start a new run. `Runtime` gains
  `with_guarded_roots`; a child's change to a file the root run guards
  fails the root run.
