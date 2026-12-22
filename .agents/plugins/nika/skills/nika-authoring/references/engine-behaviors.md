# Engine behaviors to design around

Read this reference for the matching task; return to [the skill](../SKILL.md) for scope and completion.

Each was measured with `nika check`, and with runs where a run is named:
on 0.128.0, except « A workflow made of many `nika:jq` tasks », on 0.127.0,
and where a line names another release. None is a defect of your file.

## A secret's taint reaches every value of the call

A call that uses a secret (`nika:notify` to a webhook held in a secret, a
`nika:fetch` with the token in a header) returns values that all carry the
secret's taint: the output, the response and the status alike. Binding any
of them into a write's arguments is refused `NIKA-SEC-006`. To record that
the call happened, gate the downstream task with `when:` alone and keep the
tainted value out of its arguments (`after: { alert: success }` works too):

```yaml
nika: alert-then-record
secrets:
  team_hook:
    source: env
    key: TEAM_WEBHOOK_URL
    egress:
      - to: "nika:notify"
        host_from_self: true
permits:
  tools: ["nika:notify", "nika:write"]
  net:
    http: ["hooks.slack.com"]
  fs:
    write: ["./out/sent.txt"]
tasks:
  alert:
    invoke:
      tool: "nika:notify"
      args: { channel: webhook, target: "${{ secrets.team_hook }}", message: "Nightly report is ready" }
  record:
    with:
      sent: ${{ tasks.alert.status }}
    when: ${{ with.sent == 'success' }}
    invoke:
      tool: "nika:write"
      args: { path: "./out/sent.txt", content: "sent", create_dirs: true, overwrite: true }
```

Keep the secret's `egress:` narrow: one `to:` and, for `nika:fetch`, its host
(`egress: [{ to: "nika:fetch", host: "api.example.com" }]`). The finding's
own fix line says to keep the `egress:` as it is: adding `nika:write` to
`to:` would let the secret's flow reach the file. Never widen it just to
read a status.

## Expressions

`${{ }}` and `when:` speak `cel-subset/0.1` (spec 03 §Formal grammar).
Measured:

- Accepted: `==`, `!=`, `<`, `<=`, `>`, `>=`, `in` against a list, `&&`,
  `||`, `!`, parentheses, field access, indexing (`with.items[0]`),
  `size(x)` and `x.size()`, `has(x.field)`, `x.contains(s)`,
  `x.startsWith(s)`, `x.endsWith(s)`, a comparison with `null`, and the
  conditional `c ? a : b`.
- Roots in `when:`: `with.`, `inputs.`, `const.`. A `tasks.` reference there
  is `NIKA-VAR-021`: bind it with `with:` first.
- Refused at check, `NIKA-VAR-005`: arithmetic (`+`, `-`, `*`, string
  concatenation included), the macros `map()` and `all()`, `matches()` and
  every other method (`lowerAscii()`), a chained relation (`1 < with.n < 5`),
  a bare reference (`when: ${{ with.flag }}`: write `with.flag == true`).
- Refused at run, `NIKA-VAR-006`: `in` against a map (`'k' in with.obj`).
  Test a key with `has(with.obj.k)`.
- Quote a value that holds a conditional: unquoted, YAML reads `a ? b : c` as
  a mapping (`NIKA-PARSE-001`).

Arithmetic belongs to `nika:jq`: compute the number or the boolean there,
bind it with `with:`, compare it in `when:`. A time span is a duration
string (`timeout: "90s"`, `nika:date` `duration: "P1D"`), never a product.

## Field and tool limits

| Limit, as measured | Workaround |
|---|---|
| `nika:image_fx` `ops:` from `${{ }}` is refused `NIKA-BUILTIN-001` | write the op list literally in the task |
| YAML anchors and aliases (`&say`, `*say`) are refused `NIKA-PARSE-001` | repeat the block |
| `max_tokens:` from `${{ }}` is refused `NIKA-PARSE-019` | a literal number in the task |
| `infer.schema:` from `${{ const.x }}` is refused `NIKA-PARSE-019` | write the schema out in the task, and again in `nika:validate` when both use it |
| jq has no `\p{…}` class: `test("\\p{L}")` is refused `NIKA-VAR-005` | a code-point range: `test("[\\x{0590}-\\x{05FF}]")` works |
| jq `label` is a keyword: `def label: …` is refused `NIKA-VAR-005` | name the function otherwise; `.label` and `{label: .}` work |
| `nika:date` refuses a bare date (`base: "2026-11-24"`), `NIKA-BUILTIN-DATE-001`: at check on 0.128.0, at run on 0.125.0 | a full RFC 3339 timestamp (`2026-11-24T00:00:00Z`), or `op: parse` with `format: "%Y-%m-%d"` first |
| `nika:chart` `semantics:` knows one money grain, `usd`; `eur` is refused | convert with `nika:jq` and label the axis, or use `count` |
| `~` in `permits.fs` or a path is not the home folder: check is clean, `nika:glob` finds nothing (0.129.0) | write the whole path |
| a `nika:decide` receipt is one object | route a lane on `with.receipt.outcome` in `when:`; derive anything finer (a dimension, a list) with `nika:jq` first |

## A workflow made of many `nika:jq` tasks

Measured on 0.127.0, each with the shape that avoids it:

- **A `#` comment ends a folded program.** `expression: >-` joins its lines
  with spaces, so `# keep a` swallows the rest of the program and the check
  refuses it `NIKA-VAR-005` (« unexpected end of input »). Write a program
  that holds comments as a literal block, `expression: |`, which keeps its
  lines.
- **An object reaches the next task with its keys sorted.** `{zeta, alpha,
  mid}` built in one task reads `alpha, mid, zeta` in the next
  (`keys_unsorted`). Inside one program the order holds, so when the order
  of a written file matters, build the text in the task that sets the order
  (`… | tojson`) and pass the string on.
- **One program nests at most 256 levels**, as the check estimates them:
  each operator, keyword, path step, `,` and `;` counts, so a chain of 200
  `elif` branches is refused `NIKA-VAR-005`. Keep the rules as data and the
  program short: a table in `const:` passed in `input:`
  (`{ key: …, table: "${{ const.table }}" }`) and read by
  `.table[.key | tostring] // "none"` passes with 300 rows.
- **A skipped task reads `null`, and so does every task after it.** An output
  that reads one prints `null`, exit 0, and `--output json` does not say which
  `null` is a skip: read the statuses in `--json`, or gate the reader.
- **A task behind `after: { x: success }` is recorded `cancelled` when `x` is
  skipped**, though the terminal prints « skipped · x was skipped » (0.129.0).
  A failed `x` gives the same word, so on a quiet day a run report reads like
  a stopped run. Where the status is reported, bind the value instead
  (`with: { done: "${{ tasks.x.output }}" }`) and gate on it
  (`when: ${{ with.done != null }}`): the task then reads `skipped`.
- **A fan over an empty list skips its task** (« for_each · empty
  collection »), and its output reads `null`. A task that reads it binds it
  with `with:` and runs `when: ${{ with.<list> != null }}`, or reads it
  null-safe (`// []`). The check's `skipped-read` hint names a fan over it,
  not a `nika:jq` that maps it, which fails the run.
- **An output beside its task's error is not « whichever there is ».** A
  task that binds both `tasks.x.output` and `tasks.x.error` runs only when
  `x` was skipped: it is cancelled when `x` succeeds, and refused
  (`NIKA-DAG-006`) when `x` cannot skip. To read the answer or the error,
  give `x` a `group:` and bind `${{ group.<name> }}`: one record per member
  with its `status`, `output` and `error`. Under `on_error: { skip: true }`
  the run goes on, and the record keeps the error.

## Downloading images and other binary files

`nika:fetch` refuses a body that is not text: fetching an image in
`mode: raw` fails `NIKA-BUILTIN-FETCH-001` (« response body is not valid
UTF-8 »), measured. Binary is file-mediated: an `exec:` of `curl --fail
--location --output <path> <url>`, with `permits.exec: ["curl"]`, the host
in `net.http` and the path in `fs.write`, then the path feeds `nika:image_fx`,
`nika:image_compose` or `infer.vision`. Plain check admits it;
`--native-strict` flags it `native-first/001`, pointing at `nika:fetch`,
which cannot do it. That flag cannot clear on 0.128.0: say so in the
hand-over instead of looping. An MCP tool that returns image content also
works (measured on 0.125.0): its bytes flow into `nika:write` `content:`.

## A skipped write leaves the last run's file

`when:` skips a task; it does not undo what an earlier run wrote. An alert
written on Monday is still there on a quiet Tuesday, and a reader takes it
for today's. Two ways out:

- Always write the report, with no `when:`, and let its content say that
  nothing is new.
- Remove the stale artifact on the quiet branch with `nika:remove_file`,
  under the same `fs.write` bound. Order the removal after the skipped write
  (`after: { alert_file: skipped }`): two unordered tasks on one path are
  refused `NIKA-SEC-012`. Removing a missing file fails
  `NIKA-BUILTIN-REMOVE_FILE-002`; recover it for the quiet run that finds
  nothing to remove.

```yaml
nika: alert-file
inputs:
  alerts:
    type: { array: string }
    required: false
    default: []
permits:
  tools: ["nika:jq", "nika:write", "nika:remove_file"]
  fs:
    write: ["./out/alert.md"]
tasks:
  count:
    with:
      alerts: ${{ inputs.alerts }}
    invoke:
      tool: "nika:jq"
      args: { expression: "length", input: "${{ with.alerts }}" }
  alert_file:
    with:
      n: ${{ tasks.count.output }}
      alerts: ${{ inputs.alerts }}
    when: ${{ with.n > 0 }}
    invoke:
      tool: "nika:write"
      args: { path: "./out/alert.md", content: "alerts: ${{ with.alerts }}", create_dirs: true, overwrite: true }
  clear_alert:
    after: { alert_file: skipped }
    on_error:
      recover: "absent"
      on_codes: ["NIKA-BUILTIN-REMOVE_FILE-002"]
    invoke:
      tool: "nika:remove_file"
      args: { path: "./out/alert.md" }
```

Measured: a run with an alert writes the file, the next quiet run removes it,
and a third quiet run recovers the missing file. Without `clear_alert`, the
quiet run leaves Monday's alert in place.

## Rehearsing with mock

`--model mock/echo` answers without a model, measured: plain text comes back
as `mock(echo) · <the prompt>`; a typed answer takes the first `enum` value,
`0` for an integer, `false` for a boolean and `"mock"` for a string. So:

- List the safe value first in every enum (`enum: ["hold", "send"]`), so a
  rehearsal takes the conservative branch.
- Prove each law on hand-known fixtures with `nika:assert`
  (`13-extract-then-law`): the law's branches then run with no model.
- For a branch that needs a particular answer, rehearse a scratch copy where
  the `infer:` task becomes a `nika:jq` returning a fixture of the same shape;
  check it, run it, delete it. `nika test --case <name> --var <key>=<value>`
  pins each input-driven case in its own golden.
- Mock removes inference only: the file's tools, writes and fetches are real.

## Resume

`nika run <file> --resume <trace>` skips the tasks the trace settled. It gives
again every `--var` the first run was given: the trace keeps where each input
came from, never its value, and a resume that leaves one out is refused before
anything runs (exit 3), naming it. An input given again with another value
proceeds, and the tasks that read it run again. A trace
with no resume keys (measured on a run whose only task failed) says it
« carries no resume keys » and is « running everything live »: every task
runs again, effects included. A task whose value carries bytes (a `nika:read`
with `binary: true`, or any task that hands such an object on) runs again on a
resume, effects and cost included: the trace keeps the length and digest of
those bytes, and the resume says how many records « hold bytes by length and
digest ». Read those lines before resuming a run that wrote or sent something.

## An assert beside a write

When a model answer feeds a `nika:jq` or `nika:decide` law and the job
writes, check raises `unproven-law` until the law is proved on a hand-known
fixture with a `nika:assert` (`13-extract-then-law`). A red assert fails the
run, and a failed run moves each file a `nika:write` or `nika:edit` task
created into `.nika/quarantine/<run>/`; a file that existed before the run
stays in place, its prior bytes kept under `originals/`. So
`assert-quarantine` names, on each assert, the writers that can still write
while it fails, and the gate that clears each one:

- `after: { <assert>: success }` stops the writer before it writes, and
  `after: { <assert>: terminal }` keeps its file from a red run;
- a `nika:write` marked `keep_on_failure: true` keeps its file from a red
  run wherever it sits, before the assert included, while the file holds the
  bytes that write left: mark the files that explain a refusal (the rejects,
  the report) on paths no other task writes, never the outputs the refusal
  withholds, and never a file in the state folder;
- a writer that records the failure (it reads `tasks.<assert>.error`, or a
  task that does) is offered `after: { <assert>: failure }` only: a passing
  assert cancels it, so `success` would leave it nothing to run on.

A writer the assert waits for is not listed: one it reads, through `with:`
or a `group.<name>` read, or one it is ordered after with `after:`, directly
or through other tasks. When the assert gates every write it can stop, the
hint is silent: with the law proved and each write gated, the file reaches
zero hints. The hint is advice and blocks neither `clean` nor `paid_ready`.
