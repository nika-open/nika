- **An MCP tool name outside `[A-Za-z0-9_.-]` is refused at parse.** The tool
  name of an `mcp:` reference holds only `A-Z a-z 0-9 _ - .`, the characters
  MCP recommends for a tool name, and no `/`. A dotted name is a name:
  `mcp:files/files.read` calls the tool `files.read`, and `mcp:files/*` or
  `mcp:files/files.*` in an `agent:` whitelist admits it. A reference such as
  `mcp:files/café`, `mcp:files/search~v2` or `mcp:files/a/b` is refused at
  parse, naming the reference and the set, where `nika check` passed it
  before: a `/` in the tool part, which the engine accepted, is now refused
  too. A server may still list such a tool, and `nika mcp approve` pins it
  and says that no workflow can name it and the engine offers it to no
  agent. An `agent:` offers such a tool to no model, even when its whitelist
  admits it, and the task's warning says so, one clause per tool: "tool
  `mcp:files/café` offered to no model: its name is outside the MCP
  tool-name set".
