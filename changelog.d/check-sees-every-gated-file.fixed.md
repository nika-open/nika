- **`check` now sees every file the run gates.** The read of an
  `nika:image_fx` `input`, a `nika:chart` `data.path`, a
  `nika:image_generate` `image`, `mask` or `images[]` entry and a
  `nika:fetch` `multipart` file part is judged against `permits.fs.read`
  before the run, `--infer-permits` grants it, and the drift hint no longer
  asks to remove the grant it needs. The drift hint also counts a
  `prompt`/`system`/`schema` `{ file: }` as a use of its read grant and an
  agent's `images.save` path as a use of its write grant, and the
  `permits: {}` hint is no longer offered to a workflow that reads a
  project file.
