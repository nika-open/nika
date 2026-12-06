- **A Session check reads the MCP approval record a run reads.** A workflow's
  facts and a change preview give the same `mcp-pins` hint as `nika check` for a
  server whose tool the project's pins hold but whose approval is not on record,
  read at the session's project root, and a workflow's facts read the project's
  files at that root, not the process's working directory. New public items:
  `nika_cli_host::oracle::{ApprovalLookup, install_approval_lookup,
  approval_hints}`, `AuditOptions::{project_root, with_project_root}`.
