- **A `*` anywhere in a `permits.tools` entry is a glob.** Every
  `permits.tools` entry reads as spec 02 says: a `*`, wherever it sits,
  matches any characters except `/` and the namespace colon, and `**` matches
  any characters. `mcp:*/*` admits `mcp:files/read` and never `mcp:files/a/b`,
  and `mcp:f*s/read` admits `mcp:files/read`. An agent's `tools:` entry fits
  `permits.tools` when one grant admits every tool the entry may admit, read
  the same way.
