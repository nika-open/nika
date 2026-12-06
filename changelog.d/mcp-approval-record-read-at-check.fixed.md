- **`nika check` and the compile door read the MCP approval record a run reads.**
  A server whose tool the project's pins approve, but whose approval is not on
  record for the project, gets an `mcp-pins` hint at check and is held at
  compile, with `nika mcp approve <server>` as the repair, as a run refuses it
  (`NIKA-MCP-006`). New public items: `nika_mcp::approvals::unrecorded`,
  `nika_check::Hint::mcp_pins`.
