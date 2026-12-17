- **Codex and Antigravity get the whole kit: the commands as skills, the roles, the hooks and the
  oracle.** Neither host loads commands from a plugin, so `scripts/render-hosts.py` renders each
  command as a skill of its name, and each role as a Codex TOML role (`.codex-plugin/agents/`,
  installed into the Codex home: a Codex plugin carries no roles); a test fails on a rendered
  file that no longer matches its source. Claude Code keeps running the command when a skill
  shares its name. Antigravity gets a manifest of its own (`.antigravity-plugin/plugin.json`),
  its MCP file and its hook file, whose payloads `scripts/host-hook.py` rewrites for the kit's
  scripts: every shell command reaches the guard, which refuses a red `nika run` there too, judged
  in the folder the command runs in with the workspace root as the project. A working folder that
  does not resolve, names different folders from the host's bases or lies outside the workspace is
  refused, as is any command with no workspace at all; the adapter never answers allow. Each hook
  command starts from the plugin root Antigravity names.
  `scripts/host-proof.sh` installs the kit into a home that exists for the run and asks each
  installed host what it loaded, with no model call. `nika init` also writes `GEMINI.md`, which
  imports `AGENTS.md`: Gemini CLI does not read `AGENTS.md` by default.
