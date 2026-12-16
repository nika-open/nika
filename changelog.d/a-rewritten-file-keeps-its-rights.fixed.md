- **A rewritten file keeps its permission bits.** `nika:write`, `nika:edit`
  and the builtins that save an image, a chart or a sound replace an existing
  file with one that keeps its permission bits, where its group can be kept.
  A new file still gets the bits the process umask leaves.
