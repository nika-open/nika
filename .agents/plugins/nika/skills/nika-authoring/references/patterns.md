# The Praxis pattern map: from an intent to the DAG that beats one prompt

Read this reference for the matching task; return to [the skill](../SKILL.md) for scope and completion.

A workflow earns its place when it does what one prompt cannot: independent work in one
parallel wave, several directions compared by a judge, laws a model cannot bend, a fallback,
memory between runs. Start from the nearest Praxis recipe, never from a blank file: copy its
folder, change the knobs its README names, run `nika check <file> --json --native-strict`. The
recipes live in the plugin's `recipes/<name>/` (in the engine repository,
`.agents/plugins/nika/recipes/`); each holds `workflow.nika`, its children, a `README.md` and a
`recipe.yaml` (intent, skeleton, waves, builtins, evidence). A claim marked *measured* was run.

Choose local defaults, declare them and show them: results go to `out/<workflow-name>/` (an `out`
input whose default is that folder, under a `permits.fs.write: ["./out/**"]` grant), with plain file
names and JSON or Markdown. The person overrides by saying so. Ask only what a default cannot decide
safely: an address outside the machine (a recipient, a host, an account), a write outside the project
folder, a paid route or an effect nobody asked for, or a value that changes the result itself.

## One question, or one call per item

Texts that fit together go in one question: ask for the few that matter, with exact quotes, and find
each again with `nika:jq`. *Measured* on 38 release notes (394,000 characters): one call per note,
46 calls and 175 s; one question, one call, the same main findings, every quote exact, three times.
A `for_each` over a model is for items that each need a verdict or a file, must not cost the others
when one is bad, are skipped once read, call a tool, or do not fit together. One question is unsteady
on small shares: when a count must hold, label each text and count with `nika:jq`.

## The first rule: independent steps share a wave

You never write « run these in parallel ». Two tasks with no `with:` or `after:` edge between
them run in the same wave; a `for_each` runs its items together. `nika check` prints the waves
(`PLAN 5 waves · 8 tasks · max parallelism 3`); read them before any knob. A wave of `nika:jq`
or `nika:assert` costs milliseconds; a *slow* wave holds a model call, a fetch or a child run.
Count slow waves on the critical path: a design with more waves than its data needs is a
defect (*measured* on a seat: two images drawn in one wave took 63 s, four took 59 s: the wave
costs its slowest item, not their sum). Each recipe states its waves and slow waves.

Before handing over, run `nika inspect <file>` and read its waves. A step waits for the data it
binds in `with:`; an `after:` that carries no data is a wave you added, kept only when an effect
must wait for another (memory written after the report, a cleanup). Add no step the request did
not ask for: no extra rewrite, judge, chart or gallery.

| Knob | What it does |
|---|---|
| no edge between two tasks | same wave, run together |
| `for_each: { items }` | one task per item, all in one wave |
| `max_parallel: 4` | at most 4 items at once; **absent means unbounded** |
| `max_items: 50` | a longer list fails before the first item (`NIKA-VAR-006`), never truncated; a list computed at run is priced at `max_items` × `max_tokens` before it starts (`NIKA-1709`), so set both to the job |
| `fail_fast: false` + `on_error: { recover: null }` | a failed item is `null`, the batch goes on |
| `min_interval: "1s"`, `deadline: "10m"` | least time between starts; the whole fan's time bound (`NIKA-TIMEOUT-001`, not retried) |
| `timeout: "90s"` | per attempt, per item |
| `group: <name>` + `with: { all: "${{ group.<name> }}" }` | fold parallel or alternative tasks; each member `{ id, status, output, error, duration_ms }` |
| `invoke: { workflow: ./lib/x.nika }` under `for_each` | one child run per item; a child keeps its own model (`--model` reaches the parent only) and its own `run.access` |
| `after: { t: success \| failure \| skipped \| terminal \| unwind }` | order without data: a failure route, an always-run step, cleanup |

## Failure design

- **Retry before anything else.** `retry: { max_attempts: 2, backoff_ms: 2000, on_codes: [...] }`.
  `NIKA-INFER-001` is a provider error (transient); `NIKA-INFER-002` a reply that missed the
  schema after the engine's own re-ask. `NIKA-INFER-004` (a thinking model spent `max_tokens`
  on its reasoning: raise it) and `NIKA-INFER-005` (cut at `max_tokens`) want a bigger ceiling,
  not a retry. `retry:` runs before `on_error:` sees the last error.
- **Recover a known failure into a value.** `on_error: { on_codes: [NIKA-BUILTIN-READ-001], recover: "[]" }`
  (a first run with no memory file); in a fan, `recover: null` and count the nulls in the join: fail
  when nothing usable is left, else write « 2 of 3 »: a green run over a hole reads as finished work.
- **Branch on a failure** (*measured*). `on_error: { skip: true }` keeps the error at
  `tasks.<id>.error`. A task that binds that error runs only when the task failed; when it
  succeeded the reader is cancelled, and so is every task that binds the reader's output, even
  with `after: terminal`. A `group:` fold runs whatever its members' states: fold the
  alternatives to pick the answer that exists.
- **A skipped task reads `null`** (a `when:` that closed, an empty folder or feed under a fan).
  Its readers still run: give each a `when: ${{ with.x != null }}` or a null-safe `// []`. Check's
  `skipped-read` hint names a fan over it, not a `nika:jq` that maps it.
- **A law after every model answer.** Compute the rule in `nika:jq` (each quote is in the
  source, each citation exists, every candidate was scored), then put two tasks in one wave:
  a `nika:assert` that fails the run when the law fails, and the write with the same law in its
  `when:`, so nothing is written. Do not order the write `after:` the assert: that wave carries
  no data. Check then prints `assert-quarantine` on the assert, since it does not read the
  write's `when:`; that hint is expected here. Check prints `unproven-law` on a `nika:jq` that reads a
  model's answer with no `nika:assert` after it. On the mock model a law usually refuses the
  stub answer (`mock` is in no source): that refusal is the law working.
- **Always write the report.** `after: { <assert>: terminal }` keeps the report even when the
  run fails, and its file is not moved to quarantine.

## Prompt craft that a check can see

- **Typed inputs.** A bound on an input is its type (`{ string: { min_len: 1, max_len: 8000 } }`,
  `{ integer: { min: 2, max: 4 } }`, an enum): `nika run` refuses a bad value before any task,
  so no task checks it. A list is bounded by the fan's own `max_items`.
- **Typed answers.** `returns:` with `{ enum: [...] }`, `{ integer: { min, max } }`,
  `{ string: { max_len } }`, `{ array: ... }`, plus a literal `max_tokens` (the check prices
  it) and `temperature: 0` to extract, classify or judge; 0.7 to 0.9 to vary drafts.
- **Name each bound value in the prompt:** one its text never names is not sent, and check is silent.
- **Rules in `system:`, the material in `prompt:`,** fenced between two rows of dashes so data
  never reads as an instruction. A long prompt lives in a project file:
  `system: { file: prompts/judge.md }` (also `prompt:` and `schema:`; a static path under the
  workflow's folder, read inside `permits.fs.read`, at most 64 KiB, `${{ }}` interpolated).
  A beat's run does not carry project files yet (`nika arm`: `NIKA-FILE-002`): keep them inline.
- **Evidence.** Ask for verbatim quotes with the file of each, look for each literally in that file
  with `nika:jq` (`($q | length > 0) and ($texts[.file] // "" | contains($q))`), and let a
  `nika:assert` fail the run; ask for `[n]` citations and check that each `n` was given.
- **A judge** sees anonymous labels, scores every candidate on every named criterion before
  choosing, is told that length is no merit, and its winner is summed in jq. A stronger model
  for the judge or the critic only: `infer: { model: <provider>/<name> }` on that task (a
  pinned model is called for real even under `--model mock/echo`).
- **Variants differ by direction,** not by luck: a list of distinct angles in `const:`, one per
  item, never N samples of one prompt.
- **Thinking.** `infer.thinking: { enabled: true }`; a model that thinks adaptively refuses
  `budget_tokens` (check says so): steer it with `run.reasoning: { effort }`.
- **On a seat** (`run.access: { via, protocol: acp }`), one turn does the rewrite and the tool
  call; a lean profile (`run.access.profile`), the fastest model, `max_tokens_total`.

## The families

**1 · One typed call** · `recipes/typed-call` · 4 tasks, 3 waves, 1 slow
`extract (returns) → grounded (jq) → admit_quotes (assert) + save (only when the law holds)`. Extraction,
classification, triage of one text. Wins on: a closed type, evidence checked against the source.
Pack: `04-schema-retry`, `13-extract-then-law`; skeleton `nika compile document-to-fields`.

**2 · Fan-out / fan-in** · `recipes/fan-out-map` · 4 tasks, 4 waves, 1 slow
`each ×N (one wave) → joined → some_answered → save (always)`. The same step for every item.
Wins on: N items in the time of one, failures named. Pack: `07-for-each-locales`,
`18-bounded-batch`; skeleton `fanout`.

**3 · Ensemble, then judge** · `recipes/ensemble-judge` · 8 tasks, 6 waves, 2 slow
`plan → draft ×N (distinct directions) → candidates → enough + judge → verdict → admit_verdict + save`.
« The best X ». Wins on: real alternatives, a scored choice, a lost draft named. Pack:
`23-parallel-review`, `model-bench`; skeleton `parallel-review`.

**4 · Gather in parallel, synthesise with citations** · `recipes/research-brief` · 10 tasks, 7 waves, 3 slow
`pages ×N (fetch) → readable → notes ×N (quotes) → grounded → enough + brief ([n]) → cited → admit_cites + save`.
Wins on: every fact traceable, a dead source named. *Measured*: 3 pages fetched in 0.9 s, one
wave. `permits.net.http` takes exact host names, no wildcard. For a corpus the model chooses,
an `agent:` loop: pack `deep-research-brief`.

**5 · Fallback across routes (and race)** · `recipes/fallback-route` · 6 tasks, 6 waves, 2 slow
`primary (retried, skip) → why_primary (only on failure) → fallback → picked (group fold)`.
Wins on: the job survives one route's outage and says which answered. A race has no construct:
both routes in one wave plus a preference fold, paying both. Across seats, one child workflow
per seat (one `run.access` per file): family 9. Pack: `12-failure-routing`.

**6 · Map-reduce over files** · `recipes/map-reduce-files` · 10 tasks, 7 waves, 1 slow
`files (glob) → texts ×N (read) → map ×N (typed) → rows (one jq reduce) → checked (validate) + chart → save`.
Wins on: a folder in the time of one file, a deterministic reduce, a validated artifact.
Pack: `25-aggregate-by-key`, `etl-quarantine`; skeleton `aggregate-by-key`.

**7 · Iterative refine with a stop rule** · `recipes/refine-loop` · 9 tasks, 8 waves, 2 to 6 slow
`draft → critique → revise (when score < bar) → critique → revise (when < bar) → critique → best`.
A DAG has no loop: rounds are written out, bounded by the file. Wins on: stops when good
enough, keeps the best-scored version, never the last by default. Unknown step count: an
`agent:` loop with `max_turns`, `max_tokens_total` and `nika:done` (pack `06-code-review`).

**8 · A monitor that reports only what is new** · `recipes/monitor-new` · 8 tasks, 5 waves, 2 slow
`feed + seen + stamp (one wave) → fresh → admit_feed + summary (when new) → report → save_state`.
An entry is known by the id its feed gives, else by its link, never by its place (`nika:json_diff`
compares lists by position). Memory lives in `.nika/state/<name>/` (`<name>` is the `nika:` name)
and the workflow stays **closed** ([« A fetching job that keeps state »](job-anatomy.md)): no gate,
no question. A fetching job needs a person at every run (`NIKA-SEC-009`) when it reads a private file
or keeps its memory elsewhere, `inputs:` or `localhost` beside a state folder included
(`NIKA-AUTH-013`): say so, never add the gate in silence. *Measured*: one entry added in front, 1 new;
nothing added, 0 new and no model call. Pack: `release-radar`, `price-watch`.

**9 · A series of images on agent seats** · `recipes/image-series` · 3 tasks, 3 waves, 1 slow
`draw ×N (child per image: seat A, else seat B when allowed) → images → some_delivered`.
One finished prompt per image, written with the workflow and drawn word for word; no rewrite,
judge or gallery unless asked. Wins on: one wave for every image, no metered API. *Measured*
live: four images in one 51 s wave; Antigravity drew one before its image quota ran out
(HTTP 429) and Codex drew three, landscape although 1:1 was asked. An image from an API instead: `nika:image_generate` (pack `og-images`).

**10 · Review with evidence** · `recipes/pr-review` · 7 tasks, 6 waves, 2 slow
`diff + about → review ×4 lenses (one wave, strong model) → grounded (jq) → referee → ranked`.
Each finding quotes a diff line; jq marks a quote the diff does not hold; a silent lens is named.
*Measured* on three public benchmark changes: 16 of 21 known defects against 14 for the same model
alone, in about twice its time; the same lenses on a fast model lost.

**11 · One source, many channels** · `recipes/repurpose` · 11 tasks, 10 waves, 3 slow
`article → source (jq) → leads → drafts ×(channels × angles) (one wave) → laws (jq) → every_channel → judge (as a set) → posts`.
*Measured* on two articles: a blind judge preferred it on one, one prompt on the other at a fifth of
the price. Try the prompt first.

**12 · A folder each week, one dated summary** · `recipes/folder-digest` · 6 tasks, 5 waves, 1 slow
`files (glob) + now → texts ×N (read) → week (jq) → summary (when a file was read) → save (always)`.
Wins on: an empty week has its own page, the date is the person's, an unreadable file is named.

**13 · A CSV with bad rows** · `recipes/csv-rejects` · 6 tasks, 5 waves, 0 slow
`text → records (jq) → rows (convert) → sorted (jq) → save_rows + save_refused`.
`nika:convert` stops at the first ragged row; here the good rows go on and each refused one keeps
its line and its reason. A quote never closed stops the run, with its line.

**14 · One document per group of rows** · `recipes/group-documents` · 6 tasks, 4 waves, 0 slow
`text + now → rows (convert) → documents (jq) → save ×N + recap`. Text computed from figures needs
no model. A new folder per run: in one used again, a document that should be gone stays.

## What wins, measured

Eight known requests were run for real on three model families, each against the same model
with one prompt, and judged blind by a model of another family in both orders. What held:

1. **Independent deep readings win.** Several angles on the strong model in one wave, then one
   arbiter (`recipes/pr-review`). The same work split across a fast model loses.
2. **A fast model plans or routes;** the reading that decides quality stays on the strong one.
3. **A judge helps only when candidates really differ:** give each its own lead idea, and judge
   the whole set at once, not piece by piece (`recipes/repurpose`).
4. **A deterministic law catches what readers miss,** but it never falls back in silence: a
   check that could not run (a re-read lost to a 429) is said in the result.
5. **For one coherent analysis, against an agent with code or the web,** a workflow wins on time only.
6. **Parallel sessions lose a series' coherence;** one shared brief written first, then given to
   every session, restores it and stays fast.
7. **A recurring job wins on time and cost** at equal correctness: memory in the state folder,
   and no model call when nothing is new.
8. **A cross-family verifier helps only when it can read the sources** it verifies.
9. **On the Codex seat, name the output language:** the seat applies the user's own global
   agent instructions. Keep a fan under about 16 concurrent seat sessions.
10. **Judge in both orders;** one order favours the candidate shown second.

## Time, services, programs

- **Scheduled jobs.** A beat in `nika.yaml`, written only when the person asks for the
  schedule: `arm: [{ workflow: workflows/x.nika, cadence: "TZ=UTC 0 8 * * *", plafond: 0.10,
  manqué: sauter }]`. Both `plafond:` (the ceiling per fire) and `manqué:` (`rattraper`,
  `rattraper-une-fois` or `sauter`: what a missed slot does) are required, with no default;
  `nika check nika.yaml` and `nika arm --json` read it, and
  arming is its own step ([project](project.md)). `${{ run.scheduled_for }}` is the slot a beat
  fired for (RFC 3339, UTC); `${{ run.missed }}` is `{ first, last, count }` under a catch-up
  policy, else `null`. `nika test <file> --at <instant>` places a test run at a slot.
- **An API with a key.** `connections:` in `nika.yaml` names the base URL and where the key
  lives (`credential: { source: env, key: API_TOKEN }`, `http: { header, scheme }`); a task
  calls `nika:fetch` with `connection: api` and `path: "/v1/..."`. The key never becomes a
  value of the workflow. A connection reads private data by default (`reads_private`).
- **A remote MCP server.** `.nika/mcp_servers.json` entry `{ "url": "https://.../mcp" }`, with
  `"connection": "<name>"` for its key; reached over Streamable HTTP; `nika mcp approve` pins it.
- **A program.** `exec: { command: [...], stdin: "${{ with.x }}", decode: json }` (or `text`,
  `jsonl`, `bytes`); `ok_exit:` names the exits that succeed. Fetched content never reaches an
  `exec:` (`NIKA-SEC-015`): transform it with a builtin.

## Builtins by phase

| Phase | Builtins |
|---|---|
| gather | `nika:fetch` (markdown, article, feed, sitemap, jq, links, raw…), `nika:read`, `nika:glob`, `nika:grep` |
| shape | `nika:jq` (the one data language), `nika:convert`, `nika:json_merge_patch`, `nika:date`, `nika:uuid`, `nika:hash` |
| judge | `nika:validate` (JSON Schema), `nika:assert` (stop on a false law), `nika:json_diff` (what changed in an object), `nika:decide` (scored decision) |
| act | `nika:write`, `nika:edit` (literal replace), `nika:remove_file` (one owned file; gate it), `nika:notify` (a send: propose it) |
| media | `nika:chart`, `nika:image_generate`, `nika:image_fx`, `nika:image_compose`, `nika:tts_generate` |
| run | `nika:log`, `nika:emit`, `nika:inspect` (cost and records for the run report), `nika:wait`, `nika:prompt` (the one human gate) |
| agent loops only | `nika:done` (finish), `nika:compose` (check a draft workflow) |

Argument contracts come from the binary: `nika catalog --tools --json`, the oracle's `nika_tools`,
or the language server's hover on a `tool:` value.
