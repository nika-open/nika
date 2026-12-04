- **An MCP tool name is judged by one exact set, at Unicode 16.0.** Listing
  a server's tools, stdio or remote, at `nika mcp approve` and on every
  connect, refuses with `NIKA-MCP-002` an empty tool name, a name longer than
  128 code points (Unicode scalar values), and a name holding a code point
  of general category `Cc` or `Cf`, of the `White_Space` property or of the
  `Default_Ignorable_Code_Point` property at Unicode 16.0, and refuses no
  other name for its characters or its length: a letter of any script is a
  name's. The engine judges with its own Unicode
  16.0 tables (`nika_kernel_ai::text::refused_in_a_name`), never with the
  Unicode version of the Rust toolchain that built it. The characters the
  engine masks or drops when it shows received words
  (`nika_kernel_ai::text::invisible`, used by `nika doctor --seats`, the
  approve receipt and the one-line fold of a provider's or a harness's
  words) are now exactly `Cf` and `Default_Ignorable_Code_Point` at Unicode
  16.0. That adds U+034F, U+115F to U+1160, U+17B4 to U+17B5, U+180B to
  U+180D, U+180F, U+3164, U+FFA0, U+FFF0 to U+FFF8, U+E0080 to U+E00FF and
  U+E01F0 to U+E0FFF to the earlier list, and removes nothing. An approved
  server whose listing holds a name the set refuses now fails to connect
  with `NIKA-MCP-002` until the server renames that tool; its pins are not
  rewritten. New public item: `nika_kernel_ai::text::refused_in_a_name`.
