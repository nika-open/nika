- **A run fails with `NIKA-1713` when its project or MCP state files
  changed while it ran.** As it starts, a run reads the project file
  (`nika.yaml`) in every folder up from each root it reads against (the
  workflow file's folder, the working directory, the project `nika serve`
  holds), the MCP state files (`.nika/mcp_servers.json`,
  `.nika/mcp_pins.json`) at each root and beside each project file found,
  and the project file and the MCP state files at the top of each folder
  its `permits.fs.write` grants bind. It reads them again at its terminal
  (its close, a pause, the budget stop or the operator's stop), once its
  MCP sessions have ended. A file created, removed, rewritten, replaced or
  given another hard link in between fails the run: its one terminal frame
  settles `failed` with cause `refused` and `NIKA-1713` instead of any
  other verdict, naming each file (from the run's root when it sits under
  it) and how it changed, and a paused run so refused cannot resume.
  `nika run` exits 3. A new modification time alone is no change, nor the
  same bytes saved again under the name. Review the change, then run
  again. `Runtime` gains `with_guarded_roots`; a child's change to a file
  the root run guards fails the root run.
