# Nika: intent → recipe (copy the nearest, adapt its knobs, `nika check --json --native-strict`)

Independent steps share a wave: no `with:`/`after:` edge = run together. Fewest slow waves (model, fetch, child) wins.

| Intent | Recipe in recipes/ |
|---|---|
| fields from one text | typed-call |
| same step for every item | fan-out-map |
| best of N versions | ensemble-judge |
| answer from sources, cited | research-brief |
| survive a model outage | fallback-route |
| every file of a folder | map-reduce-files |
| improve until good enough | refine-loop |
| only what is new, scheduled | monitor-new (.nika/state/<name>/, no gate) |
| images on agent seats | image-series |

Knobs: `for_each {items, max_parallel (absent = unbounded), max_items, fail_fast: false, deadline}`, `on_error {recover | skip, on_codes}`, `retry {max_attempts, on_codes}`, `group:` fold, `when:`, `after: terminal`, `returns:` + `max_tokens`. Output default: `out/<name>/`. Detail: skills/nika-authoring/references/patterns.md.

Builtins (args: `nika catalog --tools --json`):
- nika:fetch · web page, feed, API, crawl
- nika:read · one file
- nika:glob · paths matching a pattern
- nika:grep · regex search in files
- nika:write · write a file
- nika:edit · literal replace in a file
- nika:remove_file · delete one file
- nika:jq · reshape, join, reduce
- nika:convert · json·yaml·toml·csv
- nika:validate · JSON Schema check
- nika:assert · stop when a law is false
- nika:json_diff · what changed
- nika:json_merge_patch · apply overrides
- nika:hash · fingerprint, dedupe key
- nika:date · now, windows, diffs
- nika:uuid · fresh id
- nika:decide · scored decision
- nika:prompt · the one human gate
- nika:notify · send a message
- nika:wait · pause
- nika:log · line for the person
- nika:emit · machine event
- nika:inspect · run cost and records
- nika:chart · SVG chart from rows
- nika:image_generate · images from an API
- nika:image_fx · deterministic effects
- nika:image_compose · contact sheet, grid
- nika:tts_generate · speech audio
- nika:done · end an agent loop
- nika:compose · agent checks a draft
