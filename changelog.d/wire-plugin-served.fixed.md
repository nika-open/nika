- **`nika wire detected` leaves a host its nika plugin already serves.**
  Claude Code and Codex start the MCP server the nika plugin declares
  with no line in the file `nika wire` writes. Reading that file alone,
  `nika wire detected` planned a second declaration of the same server
  and `nika doctor` reported the host as not wired. Both now read the
  host's own record of the plugin: with the plugin installed and enabled
  and no `nika` entry in the host's file, the host is current, and the
  line names the file where the plugin declares the server. `nika wire
  claude` and `nika wire codex` still write the entry when asked, and say
  that the plugin already serves it.
