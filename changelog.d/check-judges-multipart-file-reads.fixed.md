- **`check` judges the file a `nika:fetch` multipart part sends.** The
  part's `path` is judged against `permits.fs.read` before the run, and
  `--infer-permits` grants it. The drift hint counts it as a use of the
  grant that covers it, and names no read grant for removal when the
  `multipart:` list is a `${{ }}` template or holds a part that is not an
  object. The drift hint also counts a `prompt`/`system`/`schema`
  `{ file: }` as a use of its read grant, and the `permits: {}` hint is no
  longer offered to a workflow that reads a project file.
