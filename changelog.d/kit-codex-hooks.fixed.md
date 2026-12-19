- **The plugin's hooks run on Codex again, and the edit check sees `apply_patch`.** Codex 0.178
  reads a plugin through its root Agent Plugins manifest when it declares that schema, and takes
  that manifest's hooks only from its `com.openai` extension, so the kit's Codex manifest and its
  hooks were never read: a plugin added to Codex loaded the five skills and the MCP oracle, and
  no hook. The root manifest now names `.codex-plugin/hooks.json` there, with the same interface.
  Codex gets seven hook commands: session context and status, the intent reading, the guard
  before a `nika run`, the stop gate, the compaction notes and the check after a workflow edit.
  Codex edits files with `apply_patch`, whose payload carries the patch and no file path, so
  `scripts/host-hook.py` checks each workflow or `nika.yaml` the patch adds, updates or moves to.
