# Praxis recipes: intent → recipe (copy the nearest, adapt its knobs, `nika check --json --native-strict`)

**Watching something over time?** Keep its memory in `.nika/state/<name>/` (`<name>` = the `nika:` name), with no `inputs:` key: no confirmation gate, no question at any run. Memory in `out/` or elsewhere makes check demand a gate. Copy `monitor-new`.

**Fewest waves.** A step waits only for data it reads (`with:`). Add `after:` only when an effect must wait for another (memory after the report). Before handing over, run `nika inspect <file>`: a wave that reads nothing from the wave before it is one too many. Add no step the request did not ask for.

| Intent | Recipe in recipes/ |
|---|---|
| only what is new since last time | monitor-new |
| a folder each week, one dated summary | folder-digest |
| fields from one text | typed-call |
| same model step for every item | fan-out-map |
| one document per group of rows, no model | group-documents |
| best of N versions | ensemble-judge |
| review a pull request, with evidence | pr-review |
| one article into posts per channel | repurpose |
| answer from sources, cited | research-brief |
| survive a model outage | fallback-route |
| every file of a folder, as rows | map-reduce-files |
| a CSV with bad rows | csv-rejects |
| improve until good enough | refine-loop |
| images on agent seats | image-series |

Knobs: `for_each {items, max_parallel (absent = unbounded), max_items, fail_fast: false, deadline}` (for a computed list, `max_items` × `max_tokens` is the cost judged before a run), `on_error {recover | skip, on_codes}`, `retry {max_attempts, on_codes}`, `group:` fold, `when:`, `after: terminal`, `returns:` + `max_tokens`. Output default: `out/<name>/`. Detail: the Praxis pattern map, skills/nika-authoring/references/patterns.md.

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
- nika:json_diff · what changed in an object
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
