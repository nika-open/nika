- **The guard ledger and the tool connections move into a member of the runtime unit; paths
  unchanged.** The discovery of a workflow's project connections, the credential stores a run
  withholds, the project and MCP files a root run guards, the ledger that records their
  approvals and holds, and the `env` and `file` secret resolver now live in
  `nika-runtime-guard`, a member of the `nika-runtime` unit (`publish = false`, ADR-160).
  `nika_runtime::connections::…` and `nika_runtime::guard_ledger::…` keep every public item as
  a re-export, and nothing a run does changes. `nika-runtime` keeps room under its
  25,000-line wall.
