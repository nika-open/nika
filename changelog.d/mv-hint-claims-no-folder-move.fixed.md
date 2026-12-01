- **The `native-first/002` hint no longer says the builtins cover a folder
  move.** On `mv ./old dir ./new dir` it said `nika:read`/`nika:write`
  « cover it », and no builtin moves or renames a directory. For `mv` it
  now names the file case the builtins cover (`nika:read` with
  `binary: true`, then `nika:write`, then `nika:remove_file`) and says a
  folder rename stays an `exec:`; `cp` says the same of a directory copy.
  Both say how that `exec:` is written (its paths as literals, and in a
  `command:` argv each may be one whole `${{ const.name }}`: `nika check`
  refuses any other templated operand when `permits.fs` grants no host
  read) and that it still fails under `--native-strict`.
  `nika explain native-first/002` no longer gives
  `nika:read`/`nika:write`/`nika:glob` as the answer for a folder. The
  other file-plumbing programs keep their advice.
