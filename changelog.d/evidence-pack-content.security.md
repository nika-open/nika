- **A redacted evidence pack leaves out every field that can hold the run's
  text.** What a gate showed and what was answered there, the run's
  `outputs`, a failure's message and details, a fan-out's notes, a recovered
  task's error, a delegated seat's words, tool calls, images and session,
  the path, program or host a permit was judged on, the files a run read,
  wrote or moved aside, and a `when:` or a `because:` now ride as sha256
  placeholders, as `output` and `detail` already did. A field the exporting
  version does not know is redacted too, and `pack.json` names every
  redacted field in `redaction.fields`. When a failed run moved files aside,
  the seal's `covers` holds a placeholder for them: `seal.verifies` is the
  verdict the export took over the original. The names the workflow declares
  and `operator`, who answered a gate, stay readable; `VERIFY.md` lists both
  sides. A pack exported by an earlier version holds these fields: export it
  again. A pack asked for with `--full` still copies the journal byte for
  byte.
