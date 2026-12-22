# map-reduce-files

**Intent.** Extract typed rows from every file of a folder at once, reduce them, chart them and report, with the failures named.

**Shape.** `files → texts ×N (read) → readable → map ×N (typed) → rows → some_ok + checked + chart → admit_rows + save (only when valid)`: 10 tasks in 7 waves, 1 of them slow (a model call, a fetch or a child run). Two fans do the work: every file read at once (milliseconds), every text mapped at once into typed rows (the one slow wave); a failed file becomes `null` and is named. The reduce is one `nika:jq` program, the chart is byte-identical for the same rows, and the rows are checked against a JSON Schema in the same wave as the chart.

**Change.** `pattern` and `permits.fs.read`; the extraction (`returns:`, `system:`); the reduce in `rows`; `max_items` and `max_tokens` to the size of the job (their product is the cost judged before the run); `model:`.

**Limits.** a map step too big for one task becomes a child workflow under the same `for_each`; `--model` does not reach a child.

**Evidence.** `nika check --json --native-strict` clean. Rehearsal: passes end to end on the three sample notes in in/ (11 tasks, a chart and a report written). Measured: no live run yet.
