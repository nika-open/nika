- **`nika check` judges the files a media tool reads.** The `input` of `nika:image_fx`, the
  `data.path` of `nika:chart` and the `image`, `mask` and `images` of `nika:image_generate` are
  reads inside `permits.fs.read`, as the run already holds them: a literal path outside it is
  refused at check, `--infer-permits` grants it, and the drift advice no longer proposes to
  remove the read entry that covers it. A chart `data` given by a `${{ }}` binding may name a
  file at run, so the inferred boundary calls its read side partial and no read entry is
  proposed for removal.
