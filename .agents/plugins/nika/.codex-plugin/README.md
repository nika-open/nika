# The kit on Codex

Codex reads this plugin through the Agent Plugins manifest at the kit root
(`plugin.json`). That manifest names this folder's `hooks.json` in its
`com.openai` extension, the one place Codex takes a root manifest's hooks
from. `plugin.json` in this folder carries the same interface and hooks for
Codex releases that read it instead.

What Codex loads, once the plugin is added:

- the 5 skills and the 14 commands as skills (`skills/<command>/`, rendered
  from `commands/` by `scripts/render-hosts.py`; Codex loads no commands);
- the read-only Nika MCP oracle (`.mcp.json`);
- 7 hook commands: session context and status, the intent reading, the
  guard before a `nika run`, the check after a workflow edit (`apply_patch`
  included, through `scripts/host-hook.py`), the stop gate and the
  compaction notes. Codex asks you to trust a plugin's hooks once (`/hooks`).

Roles are not part of a Codex plugin: Codex reads them from its own home or
from a project. Install the five kit roles once:

```sh
mkdir -p "${CODEX_HOME:-$HOME/.codex}/agents"
cp agents/*.toml "${CODEX_HOME:-$HOME/.codex}/agents/"
```

or, for one project, into its `.codex/agents/`. A Codex role inherits the
session's sandbox and cannot narrow it; the reviewer and the scout say in
their first sentence that they write nothing.

To see what each installed host loads from this kit, without calling a
model: `scripts/host-proof.sh codex` (or `claude`, `antigravity`).
