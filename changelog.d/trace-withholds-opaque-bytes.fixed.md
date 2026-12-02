- **The trace records the bytes a workflow moves by length and digest.** A
  value that holds opaque bytes (an object whose `bytes_base64` is a string,
  as `nika:read` with `binary: true` returns) was journaled whole, twice, on
  its task's terminal frame, and a frame over 1 MiB moved it beside the
  journal under `<trace>.values/`: a 512 KiB copy left 1.4 MiB under
  `.nika/`, and its trace now weighs what the trace of a 16-byte copy
  weighs, to the digits of a length. Every such object, at any depth of a
  success value and whatever produced it, now reaches the journal as the
  same object with `bytes_base64: null` and `bytes_withheld: {len, sha256}`:
  the length and the sha256 of the bytes `nika:write` would write from that
  text (`{}` when the write would refuse it). This holds for `output` and
  the outcome's `value` on `task_completed` and `task_cache_hit`, for the
  `outputs` of the terminal frame, for the name a `for_each` gives each item
  (on its `items` rows, in its notes and in the error of an item that
  failed), and for the same frames on `--json`: none of them holds the
  bytes, and nothing is kept beside the journal for them. An error message
  is text, not a recorded value: a jq runtime error quotes the value it
  failed on, and one over 240 characters now keeps its first 200 and its
  last 40 and states its length, at both places a run evaluates jq, the
  `nika:jq` tool and a task's `extract:` bindings. Until now a binding that
  failed on the value of a binary read journaled the whole text of the file
  on its failure frames, and beside the journal past 1 MiB. The run keeps
  the bytes: a later task of the same run reads them, and the result the run
  returns through `outputs:` carries them on stdout (`--output json`, the
  `run_settled` line of `--json`) and in the result `nika serve` stores for
  a job (`state.json` under `.nika/serve/jobs/`). A failed run still moves
  the files its settled writes created under `.nika/quarantine/`, and a gate
  journals the values its question shows as it shows them (`values`, each of
  at most 1,024 bytes of compact JSON). A task whose value carries bytes, at
  any depth, runs again on a resume, with its effects and its cost: a read,
  and also a child workflow, a tool call or a model call that hands such an
  object on. The resume says how many records that concerns
  (`record(s) hold bytes by length and digest`, and that their tasks run
  again), also when it serves nothing else, and a task that reads those
  bytes is still served from the journal while its inputs are unchanged. So
  a resume fails at the read when the source file was deleted or moved since
  the first run, where the earlier engine served the recorded copy. A
  journal written before this change, with its bytes inline, resumes as
  before, and `nika trace reproduce` reads the same bytes as reproduced
  whichever way each journal holds them; a marker that states no digest
  (`bytes_withheld: {}`) reproduces nothing, another such marker included.
  `nika trace flow` sizes an edge by the recorded text plus the bytes it
  withholds. `trace_format` is unchanged. An earlier engine resumes a
  journal written by this one only under `--resume-compat`; it then serves
  the marker as the task's value, and a `nika:write` of it refuses
  `bytes_base64: null` rather than write a wrong file.
