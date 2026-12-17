---
type: llm
focus: { source: file, path: watch.nika }
---

Read the workflow file.

PASS if all of these hold: the three pages are fetched in parallel, each extracted to typed data (the latest version and its notes); what was seen last time is read from the workflow's own state folder (`.nika/state/watch/`), a missing state on the first run is handled, and what is new is decided by a builtin comparison (`nika:json_diff`, `nika:jq` or a hash), never by asking the model what it remembers; the summary and the report are skipped by a `when:` when nothing is new; today's state is written back for next week; a page that is down degrades the run (marked, the others still compared) instead of failing it; and nothing is sent anywhere.
FAIL if state lives in the model's memory or in a path outside the state folder that the run never reads back, if a report is written when nothing changed, if the fetches run one after another, or if the workflow sends a message nobody asked for.
