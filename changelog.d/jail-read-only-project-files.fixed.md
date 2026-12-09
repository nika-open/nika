- **Exec and MCP jails hold the project file and the MCP state files.**
  Whatever its write grants cover, an `exec:` task or a stdio MCP server is
  denied the run root's `nika.yaml`, its `.nika` folder and the MCP state
  files in it (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`); an `exec:`
  task is denied the same entries at the top of each write grant and in each
  folder above the run root that a write grant covers, and each folder between
  them and the grant stays in place. This holds for the files and folders that
  exist when the task or server starts. A run whose project or MCP state files
  changed while it ran fails with `NIKA-1713`.
