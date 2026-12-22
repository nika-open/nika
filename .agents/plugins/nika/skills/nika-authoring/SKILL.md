---
name: nika-authoring
description: Author, check and repair Nika projects (.nika workflows, the nika.yaml project file and its beats, supporting files, child workflows) and static NIKA findings. Use migration for existing automation ports and debugging for run failures.
allowed-tools: Bash(${CLAUDE_PLUGIN_ROOT}/scripts/nika-facts.sh *), Bash(${CLAUDE_PLUGIN_ROOT}/scripts/nika-card.py *), Bash(${CLAUDE_PLUGIN_ROOT}/bin/nika-kit *)
---

# Authoring Nika workflows

A workflow is a graph of tasks in one file.

## The language in one example

```yaml
nika: digest
permits:                      # what is not listed is refused
  tools: ["nika:fetch", "nika:read", "nika:jq", "nika:write"]
  net: { http: ["blog.rust-lang.org", "github.com"] }
  fs: { read: ["./.nika/state/digest/seen.json"], write: ["./.nika/state/digest/seen.json", "./out/digest/new.json"] }
const:
  seen: ./.nika/state/digest/seen.json
  feeds: ["https://blog.rust-lang.org/feed.xml", "https://github.com/rust-lang/rust/releases.atom"]
tasks:                        # a map, one verb each
  news:                       # wave 1
    for_each: { items: "${{ const.feeds }}", max_parallel: 4 }
    on_error: { recover: { items: [], dead: true } }   # per item
    invoke: { tool: "nika:fetch", args: { url: "${{ item }}", mode: feed } }
  seen:                       # wave 1 too: no edge to news
    on_error: { recover: "[]", on_codes: [NIKA-BUILTIN-READ-001] }   # first run
    invoke: { tool: "nika:read", args: { path: "${{ const.seen }}" } }
  fresh:                      # wave 2: two edges
    with: { news: "${{ tasks.news.output }}", seen: "${{ tasks.seen.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { news: "${{ with.news }}", seen: "${{ with.seen }}" }
        expression: "(.seen | fromjson) as $old | [.news[].items[]] as $all | { new: [$all[] | select(.id as $i | $old | index($i) | not) | .link], ids: ($old + [$all[].id] | unique), dead: [.news[] | select(.dead)] | length }"
  report:
    with: { fresh: "${{ tasks.fresh.output }}" }
    invoke: { tool: "nika:write", args: { path: ./out/digest/new.json, content: "${{ with.fresh }}", overwrite: true, create_dirs: true } }
  remember:                   # only once the report is written
    with: { ids: "${{ tasks.fresh.output.ids }}" }
    after: { report: success }
    invoke: { tool: "nika:write", args: { path: "${{ const.seen }}", content: "${{ with.ids }}", overwrite: true, create_dirs: true } }
outputs: { new: "${{ tasks.fresh.output.new }}" }
```

- **Verbs**: `infer` (a model: `prompt`, `max_tokens`, `schema` or `classify`), `invoke` (a
  builtin, an `mcp:` tool, a child `workflow`), `agent` (a bounded loop), `exec` (a program).
- **Edges**: `with:` binds a value and makes the edge; `after: { a: success }` only orders. Two
  tasks share a wave unless one reads the other's value or waits for it with `after:`.
- **Fan-in**: several bindings, or `group: g` on each member and `${{ group.g }}` in the reader.
- **An empty folder or feed**: a `for_each` over it is skipped and reads `null`. Write `// []` in
  the reader and a `when:` on the model call.
- **Prompt**: the model sees only the values its text names; check is silent on a forgotten one.
- **One question or a fan**: texts that fit together go in one question, with each quote found again
  by `nika:jq`. A `for_each` over a model is for a verdict per item, a memory, or what does not fit.
- **Branch, failure**: `when: ${{ with.n > 0 }}`, `retry: { max_attempts: 3 }`, `on_error:`,
  `after: { a: failure }`.
- **Values**: `inputs:` from the caller, `const:` fixed in the file, `secrets:` from a declared
  store and sent only to an `egress:` sink. There is no `vars:`, `env:` or `config:`.
- **Boundary**: what `permits:` does not list is refused (`NIKA-SEC-004`); with no block at all any
  effect is `NIKA-AUTH-006`, so pure compute writes `permits: {}`. `nika check <file>
  --infer-permits` proposes the tightest. A value refused for where it came from crosses with
  `lift:` (`law: taint` or `law: data-as-code`), which grants no permit.
- **Memory**: when the job must remember what it saw, it keeps its state as above, in
  `./.nika/state/<its nika: name>/`, with no gate. The file must be closed, and
  `nika explain NIKA-AUTH-013` lists what that rules out (another read, `inputs:`, a program, an
  agent, a prompt, a builtin outside a short list). Never add a gate for state.
- **Model**: the one the person named wins. Otherwise choose it and say which: a signed-in
  application's seat whose own tools stay inside the permits, else a local model, else a paid key
  under a ceiling (`nika doctor` shows what is ready).

## Need, builtin, option

Names without their `nika:`. `nika explain nika:fetch` gives one in full.

<!-- needs: the binary's table -->
| Need | Call | Gives |
|---|---|---|
| a page as text | `fetch` mode: markdown (default) | string |
| an article, no menus | `fetch` mode: article | string |
| a page as plain text | `fetch` mode: text | string |
| one region of a page | `fetch` mode: selector, selector: "main" | HTML |
| fields of a JSON API | `fetch` mode: jq, jq: ".items" | the result |
| title and image of a link | `fetch` mode: metadata | {title, description, canonical, og} |
| links of a page | `fetch` mode: links | [url] |
| RSS or Atom entries | `fetch` mode: feed | {title, items: [{id, title, link, published?}]} |
| pages of a site | `fetch` mode: sitemap | [{loc, lastmod?}] |
| the body as served | `fetch` mode: raw | string |
| is it up, is it 404 | `fetch` response: {accept: [200, 404]} | {status_code, url, body} |
| response headers | `fetch` response: {accept: [200], headers: true} | + headers, links [{href, rel}] |
| where a link redirects | `fetch` redirects: {max: 5} | + hops [{url, status_code}] |
| crawl a site | `fetch` traverse: {max_pages: 10} | {pages: [{url, title, text}]} |
| post JSON, a form, a file | `fetch` method: POST, body: \| form: \| multipart: | the answer |
| an API with a stored key | `fetch` connection: crm, path: /deals | the answer |
| read a file | `read` path | string |
| write a file | `write` path, content, overwrite: true, create_dirs: true | the path |
| list files | `glob` pattern: "notes/**/*.md" | [path] |
| search in files | `grep` pattern, path | [{path, line, match}] |
| reshape, join, group, sort | `jq` input, expression | one value |
| CSV, YAML, TOML to JSON | `convert` input, from: csv, to: json | rows, or text |
| does a value fit a shape | `validate` data, schema | {valid, errors} |
| stop on a false condition | `assert` condition, message | true |
| what changed | `json_diff` before, after | [{op, path, value}] |
| a fingerprint | `hash` content, algo: sha256 | string |
| now, a window, a gap | `date` op: now \| add \| subtract \| format \| parse \| diff | string, or number |
| apply written rules | `decide` bundle, evidence | {outcome, dimensions} |
| ask the person | `prompt` message, mode: confirm \| input \| choice | true or false, or string |
| pause | `wait` duration: "30s" \| until: | null |
| a chart | `chart` data, chart: {type: bar, x, y}, out: c.svg | {path} |
| draw or edit an image | `image_generate` prompt, output_dir, mode: generate \| edit | {images: [{path}]} |
| resize or style a PNG | `image_fx` input, ops: [{resize: {width: 800}}], out | {path} |
| images on one sheet | `image_compose` inputs, layout: grid \| row \| column, out | {path} |
| text to speech | `tts_generate` text, output_dir | {audio: {path}} |
<!-- /needs -->

Also `edit`, `remove_file`, `json_merge_patch`, `uuid`, `log`, `emit`, `notify`, `inspect`, and for an
agent `done` and `compose`.

## What needs the person, and what never does

You decide, do and show: names, formats, `out/<workflow>/`, the model, repairs, rehearsals. Ask, in
one question, only before an effect outside the machine or one nobody asked for (a recipient, a
host), a write outside the project, spending past the ceiling they set or a paid model when none
is set, what cannot be undone, or publishing. A gate sits on such an effect, once, and only the
person answers it.

## The steps

1. Read what the project has: `nika list` lists candidates; it does not certify them, and
   `nika explain <file>` reads one. Then the closest example: `nika try --all`, then
   `nika try <name> --source`.
2. Draw the smallest graph that does the job asked, before any YAML: each task, the value it reads
   and from which task. A task the request does not need stays out.
   The shape for an intent, side by side, joins, failures: [patterns](references/patterns.md).
3. Check a value on the task that makes it (`schema:`, `returns:`) rather than with one more task.
   An effect that leaves the machine, and a write that replaces an existing file, wait for their
   check (`after: { <check>: success }`): a failed run moves a file it created to quarantine and
   leaves a replaced one with its new bytes.
4. `nika check <file> --native-strict` until clean; `--fix` applies the mechanical repairs. It
   prints the longest chain: cut each link that carries nothing, unless that order has a reason.
   `nika explain NIKA-XXXX` teaches a code. Never widen a grant to silence a finding.
5. Rehearse with `--model mock/echo` when nothing leaves the machine and no task pins a model, with
   `--dry-run` otherwise.
6. Hand over the file, its last check, what you chose and what you did not rehearse.

## When a step needs more

[Everything Nika can do](references/capabilities.md) ·
[patterns, « Approve once, then let it run »](references/job-anatomy.md) ·
[fields, common mistakes](references/language.md#common-mistakes) ·
[examples](references/workspace-and-examples.md) ·
[engine surprises](references/engine-behaviors.md) ·
[check, test, trace](references/validation-and-execution.md) ·
[paid models](references/paid-inference.md) · [routing](references/routing.md) ·
[project, beats](references/project.md) · [children](references/composition.md) ·
[identifiers, read-back](references/decisions-and-effects.md) ·
[seats, images](references/seats-and-images.md) · [programs](references/native-and-artifacts.md)

What this binary serves follows; else run `nika catalog --tools` and `nika catalog`, or ask the
oracle's `nika_tools` (`need:`).

!`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-facts.sh" || true`
