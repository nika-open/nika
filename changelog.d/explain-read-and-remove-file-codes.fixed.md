- **`nika explain` teaches the `nika:read` and `nika:remove_file` codes.**
  `NIKA-BUILTIN-REMOVE_FILE-002` printed the same namespace text as a number
  no builtin emits, so an author could not tell which code meant « file not
  found » without a probe. `READ-002` (the path could not be read and is not
  missing: a directory among the causes, and a refusal the open itself
  meets, which carries `NIKA-SEC-004` in its message), `READ-003` (text mode
  got no UTF-8 text: `binary: true` for a binary file), `REMOVE_FILE-001`
  (the arguments or the path shape, before any effect) and `REMOVE_FILE-002`
  (the removal failed, a missing file included) now each name their causes
  and an exit. Reading a folder's files names the grants it needs:
  `nika:glob` in `permits.tools`, and in `permits.fs.read` the smallest pair
  that works, `["<the folder>", "<the folder>/*"]`, with `<the folder>/**`
  for files deeper in the tree. Letting a missing file pass names the
  `on_codes:` filter and what else it recovers. A code without a lesson says
  that `nika explain` holds none for it and that the runtime message names
  the cause.
