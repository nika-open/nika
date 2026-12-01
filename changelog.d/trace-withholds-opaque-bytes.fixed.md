- **The trace records the bytes a workflow moves by length and digest, never
  the bytes.** A value that holds opaque bytes (an object whose
  `bytes_base64` is a string, as `nika:read` with `binary: true` returns)
  was journaled whole, twice, on its task's terminal frame, and a frame over
  1 MiB moved it beside the journal under `<trace>.values/`: a 512 KiB copy
  left 1.4 MiB under `.nika/`, and its trace now weighs what the trace of a
  16-byte copy weighs, to the digits of a length. Every such object, at any
  depth of a success value and whatever produced it, now reaches the journal
  as the same object with `bytes_base64: null` and
  `bytes_withheld: {len, sha256}`, the length and the sha256 of the decoded
  bytes (`{}` when the text is not base64). This holds for `output` and the
  outcome's `value` on `task_completed` and `task_cache_hit`, for the
  `outputs` of the terminal frame, and for the same frames on `--json`. The
  run keeps the bytes: a later task of the same run reads them, and the
  run's result returns them. A resume never serves a record that withholds
  bytes: that task runs again, counted in the "record(s) without a usable
  resume key" notice, and a task that reads its bytes is still served from
  the journal while its inputs are unchanged. A journal written before this
  change, with its bytes inline, resumes as before. `trace_format` is
  unchanged. An earlier engine resumes a journal written by this one only
  under `--resume-compat`; it then serves the marker as the task's value,
  and a `nika:write` of it refuses `bytes_base64: null` rather than write a
  wrong file.
