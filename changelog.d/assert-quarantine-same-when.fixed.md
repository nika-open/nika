- **The `assert-quarantine` hint leaves out a new file written under its
  assert's own `when:`.** A `nika:write` that only creates its file (only a
  literal `overwrite: false`), beside its check under the same expression over
  the same values, is the form with no extra wave: a failing check fails the
  run and the new file is moved to quarantine. The hint no longer asks for an
  `after:` that adds a wave there. It still names a write under any other
  condition, a `nika:edit`, and a write that may replace a file (one with no
  `overwrite:`, whose default is `true`), which a failed run leaves in place
  with its new bytes.
