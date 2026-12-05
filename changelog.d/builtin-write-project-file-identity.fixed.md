- **A builtin write refuses a project file under any name, in every
  project.** `nika:write` and `nika:edit` refuse, before any write, a
  file named `nika.yaml`, `.nika/mcp_servers.json` or
  `.nika/mcp_pins.json`, in any letter case and with trailing dots and
  spaces left out. The write then lands in its folder's canonical path,
  and the file it lands on is judged by its device and inode: against
  the project file of that folder and, in a `.nika` folder, its MCP
  files, in every project, and, while the project declares connections,
  against its project file, the MCP files beside it and its
  connections' credential files. A name that opens one of them is
  refused with `NIKA-AUTH-012` before the write, and a file such a write
  created is removed while its path still opens it.
