- **`nika explain` teaches the `nika:read` and `nika:remove_file` codes.**
  `NIKA-BUILTIN-REMOVE_FILE-002` printed the same namespace text as a
  number no builtin emits, so an author could not tell which code meant
  « file not found » without a probe. `READ-002` (the path is there and
  could not be read, a directory among the causes), `READ-003` (text mode
  on bytes that are not UTF-8: `binary: true`), `REMOVE_FILE-001` (the
  arguments or the path shape, before any effect) and `REMOVE_FILE-002`
  (the removal failed, a missing file included) now each name their
  cause, and a code without a lesson says that `nika explain` holds none
  for it and that the runtime message names the cause.
