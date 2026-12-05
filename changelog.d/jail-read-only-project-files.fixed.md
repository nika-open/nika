- **The project file and the MCP state files are read-only in every
  jail.** Whatever its write grants cover, an `exec:` task or a stdio MCP
  server cannot write the run root's `nika.yaml` or the MCP state files in
  its `.nika` folder (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`). An
  `exec:` task cannot write those files at the top of a write grant either,
  nor beside a folder above the run root that a write grant covers. On
  macOS each of these entries, and the `.nika` folder, can be neither
  created, removed nor renamed, and a write grant above the run root
  leaves the run root in place. On Linux, each of these files that exists
  when the task or server starts is mounted read-only.
