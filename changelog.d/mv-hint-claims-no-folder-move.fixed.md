- **The `native-first/002` hint no longer says the builtins cover a folder
  move.** On `mv ./old dir ./new dir` it said `nika:read`/`nika:write`
  « cover it », and no builtin moves or renames a directory. For `mv` it
  now names the file case the builtins cover (`nika:read` with
  `binary: true`, then `nika:write`, then `nika:remove_file`) and says a
  folder rename stays an `exec:`; `cp` says the same of a directory copy.
  The other file-plumbing programs keep their advice.
