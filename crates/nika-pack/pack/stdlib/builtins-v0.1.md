# Stdlib v0.1 · Builtins

> **<!-- canon:builtins -->30<!-- /canon --> canonical builtins** shipped with Stdlib v0.1-compliant engines.
> Invoked via `invoke: { tool: "nika:<name>" }`. Plus the remaining media
> builtins deferred to stdlib v0.x (opt-in feature flag).
>
> **Consolidation (« less but better »)** · was 42 → 26 (D-N6) →
> **22**. Step 1 (42 → 26 · D-N6) · `nika:jq` is THE data language · 13 thin
> wrappers that jq subsumes were cut (incl. `json_merge` = jq's recursive `*` ·
> jaq source-verified 2026-05-27 · `obj_merge` impl + test corpus + corelang
> docs) · the validators merged · `task_status`/`orchestrate`/`locale_lookup`
> cut. Step 3 (22 → 23 · 2026-06-13) · `nika:compose` · the agent loop's
> self-verification intrinsic (ADR-093 · loop-only like `done`). Step 2
> (26 → 22 · ADR-086/087/088 Rams sweep 2026-05-27) · `convert`
> replaces `csv_to_json` (multi-format · from:/to:) · `wait` unifies
> `sleep`+`wait_until` (−1) · `inspect` unifies `cost`+`records`+`dag_info`+
> `threads` (−3). ZERO capability loss (jq ⊇ the cuts · jaq-verified · the
> collapses preserve every behavior via mode args). See §"What jq subsumes".
> Step 4 (23 → 24 · 2026-07-05) · `nika:image_generate` · the FIRST §Media
> graduate. Providers v1.1 (local-first per the sovereignty review
> 2026-07-05) · `local` (any OpenAI-images-compatible self-hosted server —
> LocalAI · Ollama · sd.cpp · SGLang · vLLM-Omni) · openai `gpt-image-2` ·
> gemini `gemini-3.1-flash-image` · xai `grok-imagine-image` · `mock` for
> offline runs · assets land on disk, never inline base64.
> Step 5 (24 → 25 · 2026-07-05) · `nika:tts_generate` · the SECOND
> Media-class graduate (stdlib §Audio) · sovereign-first — `local` (any
> OpenAI-speech-compatible server: LocalAI · Kokoro-FastAPI · Speaches ·
> openedai-speech) · openai `gpt-4o-mini-tts` · elevenlabs · `mock` (a
> real deterministic WAV · offline CI) · ONE audio file on disk, never
> inline bytes.

---

## Builtin categories

| Category | Count | Status |
|---|---|---|
| Core | 6 | Required for execution (log · emit · assert · prompt · done · wait) |
| File | the `category: file` rows of [`canon/builtins.yaml`](../canon/builtins.yaml) | I/O primitives (read · write · edit · remove_file · glob · grep) |
| Data | 8 | `jq` (THE data language) + 7 capabilities jq can't express (json_diff · validate · json_merge_patch · convert · uuid · date · hash) |
| Introspection | 2 | Self-awareness · `inspect` (runtime state · 4 views) · `compose` (static check of a drafted workflow · agent loops only) |
| Network | 2 | fetch (HTTP+extraction) · notify (alerts out) |
| Media | 5 | `chart` (§Media #4 · deterministic/attested · 2026-07-09) · `image_compose` (§Media #5 · deterministic composition · 2026-10-26) · `image_generate` (§Media · 2026-07-05) · `image_fx` (§Media #3 · deterministic ops chain · 2026-07-09) · `tts_generate` (§Audio · 2026-07-05) — the REST of the media class stays deferred to stdlib v0.x |
| **Total v0.1** | **<!-- canon:builtins -->30<!-- /canon -->** | |

A Stdlib v0.1-compliant engine MUST ship these <!-- canon:builtins -->30<!-- /canon -->.

---

## Core builtins (6)

### `nika:log`
```yaml
invoke: { tool: "nika:log", args: { level: info, message: "Processing ${{ inputs.user_id }}", data: { foo: "bar" } } }
```
Emit a log entry (`debug`/`info`/`warn`/`error`) to the workflow event stream (human-readable diagnostic).

Returns `null` · best-effort (no failure codes · a log that cannot land never fails the task).

### `nika:emit`
```yaml
invoke: { tool: "nika:emit", args: { event_type: custom.event, payload: { ... } } }
```
Emit a custom machine event (consumed by subscribers · journal).

> **Why this is not `log` with a different word (normative rationale · 2026-08-11).**
> The separation was stated as *"`log` = human diagnostic · `emit` = machine
> event"* — a claim about the intended READER, and a reader is a property of the
> consumer, not of the write. That reasoning would not have survived the
> collapse sweep that merged `sleep`+`wait_until` and four introspection
> builtins. **The load-bearing difference is the FAILURE MODE**, and it is
> structural: `nika:log` has **no failure codes at all** — a log that cannot
> land never fails its task — while `emit` **validates the event shape** and
> refuses `NIKA-BUILTIN-EMIT-001`. Collapsing them forces one of two
> regressions: either every diagnostic becomes failable (73 files in the
> measured corpus rely on it not being), or machine events lose their shape
> gate. Two builtins, two contracts, one event stream — **kept for what they
> promise on failure, not for who reads them.**

`event_type:` matches `^[a-z][a-z0-9_.-]*$` · `payload:` any JSON value. Returns `null`. Delivery is engine-side (journal · subscribers) · best-effort once shape-valid. Throws · `NIKA-BUILTIN-EMIT-001` (invalid event shape · `validation_error`).

### `nika:assert`
```yaml
with: { result: "${{ tasks.X.output }}" }      # the binding is the edge · the args read the local name
invoke: { tool: "nika:assert", args: { condition: "${{ with.result.count > 0 }}", message: "Expected non-empty result" } }
```
Fail the task if `condition` (a **CEL `${{ }}` boolean**) is false · else no-op. The **fail-fast guard** (distinct from `when:` which is the **skip-guard**). `condition:` uses the canonical `${{ }}` CEL surface, never a legacy `$task` syntax.

Returns `true` on pass. Throws · `NIKA-BUILTIN-ASSERT-001` (assertion failed · `tool_error` · `transient: false` · `message:` lands in the error message · retryable via `retry.on_codes`, the polling pattern's lever). A red last assert **quarantines** writes from that run (`out/` moves to `.nika/quarantine/<trace>/` in the reference engine — hint `assert-quarantine`). Keep the assert off the last wave if you need the artifacts from a red run.

### `nika:prompt`
```yaml
# confirm (default mode) — require an answer before deployment
invoke: { tool: "nika:prompt", args: { message: "Approve deploy to production?" } }
# input — collect a free-text value
invoke: { tool: "nika:prompt", args: { mode: input, message: "Paste the OTP:", default: "" } }
# choice — pick one of N (the candidates arrive through with:)
with: { a: "${{ tasks.a.output }}", b: "${{ tasks.b.output }}" }
invoke: { tool: "nika:prompt", args: { mode: choice, message: "Which title?", choices: ["${{ with.a }}", "${{ with.b }}"] } }
```
Interactive human-in-the-loop · blocks until answered. **`mode:` selects what
is collected** (default `confirm`) ·

| `mode` | Returns | Notes |
|---|---|---|
| `confirm` (default) | **boolean** | `true` = confirmed · `false` = refused. A refusal is a VALUE, never an error: gate downstream with `when:`. |
| `input` | **string** | the free text the human typed (may be empty). |
| `choice` | **string** | the chosen element of `choices:` (required · non-empty array). Returns the chosen value (not its index) so it binds directly. |

Non-interactive contract (normative · all modes) · when no human can answer
(CI · daemon) the engine MUST use `default:` when present · and MUST fail
`NIKA-BUILTIN-PROMPT-001` (`validation_error` · non-interactive without a
`default:`) when absent: never hang forever · never silently pick an answer.
`PROMPT-001` names only that unanswerable prompt, the one failure an engine
may turn into a durable pause awaiting an answer. Every configuration error
is a parse error (`NIKA-BUILTIN-PROMPT-002` · `validation_error`), judged
before anyone is asked, attended or not, and never a pause, since no answer
repairs it: a missing `message:`, an unknown `mode:`, an empty `choices:`, and
a `default:` the mode cannot use — a `choice` default that is not an element
of `choices:`, an `input` default that is not a string, a `confirm` default
that is neither a boolean nor a word a person answers a confirm with (`yes` ·
`y` · `no` · `n` · `true` · `false`, case-insensitive, read as that answer;
YAML 1.2 reads an unquoted `yes` as a string).

For a workflow that requires fresh human approval, omit `default:` from the
confirmation prompt and gate the effect on its answer. `default: false` is an
automatic refusal in a non-interactive run; it does not request an answer or
pause for a human. Keep an unattended refusal in the invocation instead of
changing the workflow's human gate; for example, the reference engine accepts
`nika run workflow.nika --answer approval=false` when the prompt task is named
`approval`. See the [human-gated shipping template](../templates/human-gated-ship.nika).

### `nika:done`
```yaml
agent:
  prompt: "Fix the failing test, then finish"
  tools: ["nika:read", "nika:done"]   # the model calls nika:done with { result: { status: "complete" } }
```
Mark the current `agent:` loop complete and exit · the loop-completion sentinel (**valid only inside an `agent:` tool whitelist** · error elsewhere).

### `nika:wait` · temporal wait (relative OR absolute)
```yaml
invoke:
  tool: "nika:wait"
  args:
    duration: "5s"                  # RELATIVE · Go-duration string ("500ms"/"30s"/"5m"/"1h30m")
    # OR, exactly one of the two (both is NIKA-BUILTIN-001) ·
    # until: "2026-05-23T09:00:00Z" # ABSOLUTE · ISO 8601 timestamp · MAY be CEL expression
    # timeout: "1h"                 # OPTIONAL · cap for absolute wait (until: only)
```
Temporal pause · ONE builtin · 2 modes (relative `duration:` XOR absolute `until:` · exactly-one-of validated at parse time).

Replaces · legacy `nika:sleep` (relative-only) + `nika:wait_until` (absolute-only · cut per ADR-087 Rams sweep · 2026-05-27). Same family · same trust class (PURE) · same temporal-control semantics · the unified surface preserves both behaviors via mode arg.

Throws · `NIKA-BUILTIN-WAIT-001` on absolute timeout · `-002` if the timestamp is in the past · `-003` if neither `duration:` nor `until:` set (or both set).

---

## File builtins

A file builtin's target (its `path`, or for `nika:glob` the folder its
`pattern` walks) is judged against `permits.fs` at check or at run as
[10 §The values check can judge](../spec/10-authority.md#the-values-check-can-judge-normative)
states, a whole `${{ item }}` over a `for_each` collection known before the
run included.

### `nika:read`
```yaml
invoke: { tool: "nika:read", args: { path: "./config.yaml" } }
```
Read a file · returns **string** content (text mode · the default).
`binary: true` (explicit · no content sniffing) returns **opaque bytes**
([04 §value rendering](../spec/04-variables.md) · they flow tool→tool ·
never into a string position). Throws · `NIKA-BUILTIN-READ-001` (file not
found, the code the state-file first-run pattern scopes its recovery to) ·
`-002` (IO failure · permission) · `-003` (text mode on non-UTF-8 content ·
use `binary: true`). All `tool_error` · `transient: false`.

### `nika:write`
```yaml
invoke: { tool: "nika:write", args: { path: "./out.md", content: "...", create_dirs: true, overwrite: true } }
```
Write a file · `path:` names a FILE, never a directory · returns the path. A binary `content` value (an opaque bytes output from an upstream tool · e.g. MCP image content) is written as-is · no `output_format` declaration needed (the value carries its own type). A directory is never the target: it is made by writing its first file inside it with `create_dirs: true`, never by an empty write at the directory's path.

`content:` strings are written verbatim. Numbers, booleans, arrays and ordinary objects are written as compact JSON, with no added newline. An object containing a `bytes_base64` key is treated as binary: that value must be a valid base64 string, it is decoded to bytes, and the other keys are ignored; an invalid value is refused with `NIKA-BUILTIN-WRITE-001`. The file extension does not select a serializer: an integer value `42` writes `42`, an object `{ "sum": 42 }` writes that object, and a string already containing JSON is not encoded a second time.

The reference engine serializes object keys in sorted order, including nested objects; field order in a constructed JSON object does not promise byte order in the file. A value computed as a floating-point number retains its float form (`3.0`, `100.0`, or `0.30000000000000004`): writing adds no decimal rounding or arithmetic exactness. A string built by the program retains its own byte order and number text.

A present null `content:` is refused with `NIKA-BUILTIN-WRITE-001`; pass the string `"null"` to write that literal text. In a checked workflow, an absent required `content:` argument is refused by `check` with `NIKA-BUILTIN-001`; a reference to a missing upstream value fails before the write with `NIKA-VAR-001`. A direct builtin call without `content:` is also refused with `NIKA-BUILTIN-WRITE-001`.

`overwrite:` defaults **true** · `create_dirs:` defaults **false** — and a false `create_dirs:` is ENFORCED, not ignored: a missing parent directory is refused loudly (a typo'd path surfaces rather than silently materializing a directory tree), so pass `create_dirs: true` to create the parent. **One carve-out, by decision (engine #433 option C): a declared `permits.fs.write` entry covering the target path IS the intent** — the boundary creates the parent tree before the builtin's gate, and the write lands without `create_dirs:` (measured on the reference engine: a literal grant `deep/dir/new.txt` and a glob grant `out/**` both materialize their tree · run green). The refusal keeps its teeth where no declared grant covers the path — and there the boundary itself speaks first: an uncovered write is `NIKA-SEC-004` before the parent gate can. A typo'd path under a *narrow* grant still surfaces (it falls outside the grant → SEC-004); the tree-scatter the enforcement exists to catch cannot hide inside a boundary the author drew. Throws · `NIKA-BUILTIN-WRITE-001` (IO failure, or a missing parent while `create_dirs: false` outside a covering grant · a directory-shaped `path:` — a trailing `/` is `write failed: path not found`, an existing directory is `filesystem I/O error: Is a directory` · a file in the way of `create_dirs:` — `create_dirs failed: path already exists`, the mark an earlier empty write at the directory's path leaves behind, which `nika:write` never removes; all three measured on the reference engine 0.118.7) · `-002` (`overwrite: false` and the path exists). Both `tool_error` · `transient: false`.

### `nika:edit`
```yaml
invoke: { tool: "nika:edit", args: { path: "./file.md", find: "old", replace: "new" } }
```
In-place find/replace · returns the modified path. `find:` is a **literal
string** (not a regex: use `nika:grep` to locate · jq to transform) ·
replaces **all occurrences** · `count:` (when set) caps replacements to the
first N. `count:` MUST be a non-negative integer — a present non-integer
(e.g. the string `"2"`) is a loud `-001` arg error, NEVER silently the
replace-all default (that silent fall-through would over-edit the file · the
intent-inversion footgun class). Throws ·
`NIKA-BUILTIN-EDIT-001` (`find:` matched nothing: an edit that edits
nothing is an authoring bug · `tool_error` · also a non-integer `count:`,
and an empty `find:`, refused before the file is read: it would match
between every character and write the replacement between every byte) ·
`-002` (IO failure).

### `nika:remove_file` · exact regular-file removal
```yaml
invoke: { tool: "nika:remove_file", args: { path: "./out/scratch.txt" } }
```
Remove ONE existing regular file named by `path:` · returns the requested
path string. The arguments are exactly `{ path: string }`: there is no
recursive, glob, force, missing-ok or destination option, no alias and no
`nika:delete`.

**Authority.** Removal is an external filesystem **write** effect. It needs
the callable's tool grant (`permits.tools`) AND a `permits.fs.write` bound
containing the exact resolved path. It needs no read grant: no content is
read, and no parent directory is created. A preceding copy (`nika:read` →
`nika:write`) needs its own independent read and write grants. Removal joins
the ordinary authority, taint, consent and composition laws exactly like
`nika:write`, and the same-path mutation law (`NIKA-SEC-012`): ordered
mutations of one path are permitted; an incomparable write/remove or
remove/remove pair on one path, or a `for_each` fan onto one constant path,
is refused. There is no global one-writer rule.

**Path shape** (judged on the RAW spelling, before any normalization). The
components are delimited by `/` and the target platform's main separator.
The path MUST be a non-empty string; it is not trimmed (a single-space file
name is a name). A trailing separator, a final `.` or `..` component, or a
root or platform prefix with no file name names a directory and is refused —
`out/.` is refused even though a pure path API normalizes the final dot
away. On POSIX a backslash is an ordinary file-name character, never
silently turned into a separator. `out/./note`, `out/part/../note`,
`out/...` and ` ` pass the shape rule; the boundary judges them next.
Wildcard-looking characters (`*` · `?` · `[`) are literal file-name
characters: one path names one target and is never expanded.

**Execution.** The engine validates, without following links, that an
existing **regular** entry sits at the resolved path. A missing entry, a
directory, a symlink (dangling or not), a FIFO or any other special entry
fails; there is no recursive removal, no content-opening probe and no
link-following metadata fallback. Confinement to the granted boundary is
descriptor-relative or carries an equivalent guarantee; a backend that cannot
provide it refuses. Success reports the requested path only after the backend
reports the removal. That returned path, or a permit allow, is not
independent proof of disk state. No atomic inode comparison is promised: the
leaf may change between validation and unlink, but a substituted symlink
never redirects the removal to its target.

**Not a transaction.** Copy-then-remove is two effects. A failed publication
prevents a dependent removal; a removal that fails after a successful
publication leaves a visible copy. There is no rollback, inode-preserving
rename, whole-batch atomicity or automatic cleanup, and a cancellation
without a settled backend result does not prove that nothing was removed.

| Condition | Code | Category · transient |
|---|---|---|
| invalid argument object, keys or types, or an invalid **literal** path shape | `NIKA-BUILTIN-001` | `validation_error` · false |
| invalid resolved args or path shape | `NIKA-BUILTIN-REMOVE_FILE-001` | `validation_error` · false |
| the permitted operation fails: absent or nonregular entry, unsupported backend, ordinary OS error | `NIKA-BUILTIN-REMOVE_FILE-002` | `tool_error` · false |
| tool grant or write boundary escaped | `NIKA-SEC-004` | `security_error` · false |
| the whole `permits:` block absent | `NIKA-AUTH-006` | `security_error` · false |
| a statically resolved untrusted value escapes | `NIKA-AUTH-008` | `security_error` · false |
| unordered shared mutation or constant-target fan | `NIKA-SEC-012` | `security_error` · false |

The static path-shape judgment covers literal paths only. The shape of a
templated path string is deferred whole to the judgment of its resolved
value, even when a trailing `/` or a final `/.` is visible in the template
(`REMOVE_FILE-001` then refuses it); deferral never means the path is safe
or runnable. A missing or non-string `path`, a non-object `args` and any
extra argument key stay static refusals, even beside a templated path.

An authority refusal is never reported as `REMOVE_FILE-002`.

### `nika:glob`
```yaml
invoke: { tool: "nika:glob", args: { pattern: "./src/**/*.rs", exclude: ["**/target/**"] } }
```
Glob match · returns array of paths · **sorted lexicographically**
(deterministic across engines · filesystems). A markdown glob
(`held/*.md`) also matches `README.md` in the same directory — pin
it (`exclude: "**/README.md"`) before a paid infer classifies the
table of contents (hint `glob-readme`). Throws ·
`NIKA-BUILTIN-GLOB-001` (invalid pattern · `validation_error`).

### `nika:grep`
```yaml
invoke: { tool: "nika:grep", args: { pattern: "TODO:", path: "./src", case_insensitive: false } }
```
Recursive grep · returns array of `{ path, line, match }` · `line` is the
1-based line **number** (integer) · `match` the matched line text · results
sorted by `(path, line)`. `pattern:` is a **Rust-regex-class** expression
(RE2-compatible · no backreferences · the portable subset). Throws ·
`NIKA-BUILTIN-GREP-001` (invalid pattern · `validation_error`).

The read grants cover both the directory being walked and the files read
inside it. A literal directory grant does not grant its children. For the
recursive example above, declare the root and the descendant glob:

```yaml
permits:
  tools: ["nika:grep"]
  fs: { read: ["./src", "./src/**"] }
```

For one level of files, `./src/*` covers those files while `./src` still
covers the walk root. The root grant alone does not authorize their
contents; a file read outside the declared boundary is a permission
refusal, not evidence that the pattern has no matches.

---

## Data builtins (8) · `jq` is THE data language

### `nika:jq` · the transform + extraction primitive
```yaml
with: { order: "${{ tasks.X.output }}" }
invoke: { tool: "nika:jq", args: { expression: ".items | map(.price) | add", input: "${{ with.order }}" } }
```
Run a jq expression. **The single data-transform-and-extraction language**: map · filter · select · group_by · reshape · string-interpolation `"\(.x)"` · `@base64`/`@base64d` encoders (the embedded jaq has NO `@csv`/`@tsv` — use `nika:convert to: csv`) · array `flatten` · `leaf_paths`/`getpath`/`setpath`. The same jq used in `extract:` bindings (see `04-variables.md`). **jq is also the law after an extract**: the model emits facts (`infer.schema:` as `type: integer` for numeric enums); this builtin (or `nika:decide`) names the level. Do not pay a second `infer:` to score. Teaching shape · `examples/13-extract-then-law.nika`. After `. as $c`, write `($c | map(...))` — a bare `map(` maps the current value (hint `jq-as-map`).

**`input` is any JSON value**: a single bound value (`input: "${{ with.order }}"`) OR a **constructed array for multi-input ops**. Recursive merge of two objects (this is exactly why `json_merge` is NOT a builtin · jaq's `*` does it) ·
```yaml
with: { base: "${{ tasks.base.output }}", overlay: "${{ tasks.overlay.output }}" }
invoke:
  tool: nika:jq
  args:
    input: ["${{ with.base }}", "${{ with.overlay }}"]
    expression: ".[0] * .[1]"      # recursive deep-merge · overlay wins
```
Same shape combines / zips N inputs · build the array, index inside jq.

**The arg is `expression:`**, exactly that name (not `query:` · not `expr:` ·
one name everywhere · the conformance oracle gates it). Throws ·
`NIKA-BUILTIN-JQ-001` (program error at runtime · `tool_error`). Compile
errors are caught statically (`NIKA-VAR-005`).

**Implementation** · reference engine uses `jaq` (Rust jq).

### `nika:json_diff`
```yaml
invoke: { tool: "nika:json_diff", args: { before: { ... }, after: { ... } } }
```
JSON diff · returns **RFC 6902** JSON Patch. (jq can't diff.) Throws · `NIKA-BUILTIN-JSON_DIFF-001` (non-JSON input · `validation_error`).

### `nika:validate` · schema validation (json OR yaml)
```yaml
invoke: { tool: "nika:validate", args: { data: { ... }, schema: { type: object, ... }, format: json } }
# format: json (default · validate a value) | yaml (parse a YAML string first, then validate)
```
Validate data against a **JSON Schema** · returns `{ valid: bool, errors: [...] }`. Invalid DATA is a **report, never a task failure** (gate on `.valid` downstream · or `nika:assert` it). Merges the former `json_verify` + `yaml_validate` (`format:` arg · one validator). `schema:` may be an object **or** a JSON/YAML string (a `nika:read` of a `.json` file is a string — the builtin parses it). Throws · `NIKA-BUILTIN-VALIDATE-001` (the `schema:` itself is not a valid JSON Schema · `validation_error`) · `-002` (`format: yaml` and the string does not parse as YAML).

### `nika:json_merge_patch`
```yaml
invoke: { tool: "nika:json_merge_patch", args: { target: { ... }, patch: { ... } } }
```
**RFC 7396** merge patch (`null` deletes a key) · the delete-on-null semantics jq's `*` recursive-merge does NOT provide (so this stays a genuine builtin). Plain recursive merge (no delete) is just `jq '.[0] * .[1]'` on a `[base, overlay]` input · no builtin needed. Throws · `NIKA-BUILTIN-JSON_MERGE_PATCH-001` (non-object target/patch · `validation_error`).

### `nika:convert` · universal multi-format conversion
```yaml
with: { data: "${{ tasks.A.output }}" }
invoke:
  tool: "nika:convert"
  args:
    input: "${{ with.data }}"          # the data to convert · string for text formats · structured for json/yaml/toml
    from: csv                          # REQUIRED · enum · json | yaml | toml | csv
    to: json                           # REQUIRED · enum · json | yaml | toml | csv
    has_header: true                   # OPTIONAL · CSV only · default true
    columns: [id, status, amount]      # OPTIONAL · CSV emit only · explicit header order
    formula_guard: false               # OPTIONAL · CSV emit only · default false (see below)
```
Universal format converter · 4 formats v0.1 (`json` · `yaml` · `toml` · `csv`) · 12 directions in scope (4×3 minus identity) · `from == to` is rejected (`NIKA-BUILTIN-CONVERT-001` · `validation_error` · an identity conversion is an authoring bug). Throws · `-002` (the input does not parse as `from:` · `tool_error`).

**CSV cells (normative)** · reading CSV yields every cell as a **string** (`"10"`, never `10`): convert before arithmetic or ordering, e.g. `map(.amount | tonumber) | add` in `nika:jq`, since `add` over strings concatenates and `max_by` over strings orders text. The field separator is counted on the first line outside double quotes: a semicolon (a European spreadsheet export, whose decimals take the comma) or a tab that outnumbers the comma is the separator, otherwise the comma (RFC 4180). Emitting CSV writes a JSON `null` as an empty cell, as an absent key already is, never the text `null`.

**`columns`** (CSV emit only) · an array of column names in the required order. JSON objects carry no key order: without `columns`, output keys are sorted alphabetically. Named columns come first (even for empty rows); any other keys follow sorted. To preserve a CSV header through filtering, pass its observed columns in their original order to the JSON→CSV conversion. Duplicate names retain their first position; a named column absent from every row is emitted with empty cells. A non-array or non-string member is a `NIKA-BUILTIN-CONVERT-001` error, never a silent fallback to the default order. `formula_guard` still applies to the emitted headers and cells.

**`formula_guard`** (CSV emit only · default `false`) · opt-in **CSV formula-injection guard** (CWE-1236). A spreadsheet (Excel · Sheets · LibreOffice) interprets a cell whose FIRST non-whitespace character is `=` `+` `-` `@` (or a leading `\t`/`\r` control char) as a **formula** — so `=HYPERLINK(…)` or `=cmd|…` in untrusted data executes when the file is opened. With `formula_guard: true`, such a cell (data OR header key) is prefixed with a single quote `'` — the OWASP mitigation those apps render as literal text. **Opt-in because it ALTERS data**: a legitimate negative number `-5` becomes the text `'-5`. Enable it when the CSV carries untrusted data AND is destined for a spreadsheet; leave it off (the default) for clean machine round-trips — matching the Rust/Python `csv` ecosystem, where the spreadsheet is the consumer's trust boundary. A non-boolean value is a loud `-001` arg error (never silently read as `false`).

Pattern · `fetch+extract` symmetry · single super-powerful builtin · `from`/`to` mode parameters · all bidirectional pairs canonical · no per-direction builtin slot.

Replaces · legacy `nika:csv_to_json` (cut per ADR-086 · D-2026-05-27 Rams sweep · the « less but better » builtin-by-builtin review that cut the canonical set to 22). The reverse direction (JSON→CSV) is ALSO covered here · `nika:convert` is the canonical multi-format builtin for BOTH directions (the embedded jaq has no `@csv`/`@tsv` filter, so there is no in-jq alternative — `nika:convert to: csv` is the one path).

Reference implementation · `serde_transcode` 1.1+ orchestrator (zero-allocation walk · serde-ecosystem canonical · 15M+ downloads · sfackler) + format-specific crates · `serde_json` (JSON · already nika dep) · `serde_yaml_bw` 2.5+ (YAML · modern + maintained 2026) · `toml` 1.1+ (TOML · spec 1.1.0 compliant) · `csv` 1.4+ (CSV · quoting-aware).

### `nika:uuid`
```yaml
invoke: { tool: "nika:uuid", args: { version: v7 } }   # v7 default (timestamped/sortable · RFC 9562) | v4 (random)
```
Generate a UUID. (Generators are not jq · jq is pure transform.) Returns the canonical lowercase-hyphenated string. No failure codes.

### `nika:decide`
```yaml
with: { snapshot: "${{ tasks.collect.output }}" }
invoke:
  tool: "nika:decide"
  args:
    bundle: "./decisions/pr-triage.bundle.json"   # path OR inline bundle object
    evidence: "${{ with.snapshot }}"              # the EvidenceSnapshot { t, evidence: [...] }
```
The deterministic decision kernel (spec [11-decision.md](../spec/11-decision.md)) · evaluates a portable **Decision Bundle** against an **EvidenceSnapshot** and returns the full Decision Receipt (outcome ∈ {recommend · defer · human_required · opted_out · overridden} · per-dimension term-by-term contributions · intervals · conflicts+witnesses · determination provenance). PURE compute — zero required effects (a `bundle:` path reads like any declared `fs.read`; an inline object needs no filesystem) · zero floats (fixed-point basis-points) · same inputs, same bytes, both evaluators (the stdlib-Python reference interpreter is the conformance oracle — byte-equal canonical JSON). **The LLM never decides**: `infer:` produces closed cited facts; this kernel applies the rubric. The lighter teaching shape (no bundle) is `nika:jq` after the extract — `examples/13-extract-then-law.nika`. Throws · `NIKA-DECIDE-001` (the bundle violates its own laws) · `NIKA-DECIDE-002` (the snapshot does not satisfy the evidence schema) · both `validation_error`, deterministic.

### `nika:date`
```yaml
invoke: { tool: "nika:date", args: { op: now } }
# op: now { tz } | add { base, duration } | subtract | format { input, format } | parse | diff { start, end, unit }
```
Timestamp arithmetic · op-discriminated single builtin · timezone-aware (IANA · default UTC) · ISO 8601 out. `format:`/`parse` use the **strftime** field grammar (`%Y-%m-%d` · the one cross-language constant). Every op returns a string EXCEPT `diff` (integer · in `unit:`). Throws · `NIKA-BUILTIN-DATE-001` (unparseable input / unknown op / bad tz · `validation_error`).

### `nika:hash`

> **Reference-engine availability at `a19cc8005bde95b3244a2e14f4420909efe763f6`:**
> digest calls accept `content`, `content_encoding`, `algo` (`sha384`
> included) and `encoding` (`sri` and `oci` included). The `op` argument,
> including explicit `op: hash`, and the `sign`/`verify` forms below are
> **spec-ahead of this engine pin**. Their normative contract is retained;
> the op examples do not announce implementation availability.

```yaml
with: { report: "${{ tasks.X.output }}" }
invoke: { tool: "nika:hash", args: { algo: blake3, content: "${{ with.report }}", encoding: hex } }

# The bytes of a file: a binary read, then its decoded bytes
with: { image: "${{ tasks.read_image.output }}" }      # nika:read · binary: true
invoke: { tool: "nika:hash", args: { algo: sha256, content: "${{ with.image }}", content_encoding: base64 } }
# → the digest `shasum -a 256` prints for the file

# A digest that names its algorithm
invoke: { tool: "nika:hash", args: { algo: sha384, content: "${{ with.bundle }}", encoding: sri } }   # sha384-…
invoke: { tool: "nika:hash", args: { algo: sha256, content: "${{ with.layer }}", encoding: oci } }    # sha256:…

# Normative op forms · spec-ahead at the engine pin named above
invoke: { tool: "nika:hash", args: { op: sign,   content: "${{ with.manifest }}", key: "${{ secrets.release_key }}" } }
invoke: { tool: "nika:hash", args: { op: verify, content: "${{ with.manifest }}", public_key: "${{ const.release_pub }}", signature: "${{ with.sig }}" } }
```
Content hashing · default **blake3** (fastest modern cryptographic hash · parallel · secure) · or `sha256`/`sha384`/`sha512`. md5/sha1 NOT supported (cryptographically broken · `NIKA-BUILTIN-HASH-001` `validation_error` on an unsupported algo). `encoding:` `hex` (default) | `base64` | `sri` | `oci`. Use cases · cache keys · content addressing · provenance. `content:` accepts a string **or** a structured value (an object/array is hashed as compact JSON — do not pre-pipe `| tojson`).

**Digest arguments (`op` omitted or `op: hash`).** `content` MUST be present and non-null. Strings are hashed verbatim; every other non-null JSON value (object, array, number or boolean) is hashed as compact JSON. An empty string, `0`, `false`, an empty object or array, and null members inside an object or array are valid content. `algo` and `encoding` use their defaults only when absent. When present, each MUST be a string in its listed closed set; null, another JSON type, an empty string or an unsupported value is a validation error (`NIKA-BUILTIN-HASH-001`). Statically known invalid literals MUST be refused before execution. A valid substitution expression whose result is not yet known is checked after resolution; it does not exempt other, independently decidable arguments from validation.

**Binary content (`content_encoding`, `op: hash` only).** Without `content_encoding`, nothing above changes: a digest a workflow already records keeps its value, and an object that happens to carry a `bytes_base64` member is still hashed as compact JSON. With it, the digest is computed over the **decoded bytes**, never over the text that carries them. The set is closed:

- `base64` · `content` MUST be a string in standard base64 (RFC 4648 §4: the `+` `/` alphabet, `=` padding, no whitespace, a length that is a multiple of 4), **or** the value a binary read returns (`nika:read` with `binary: true`): an object with exactly the two members `bytes_base64` (such a string) and `len` (an integer), whose `len` MUST equal the number of decoded bytes. A binary read hashed this way gives the digest `shasum -a 256` (or `b3sum`) prints for the file.
- `hex` · `content` MUST be a string of an even number of hexadecimal digits (`0-9`, `a-f`, `A-F`), with no prefix and no whitespace. This hashes bytes another digest printed, for a digest of digests.

An empty string decodes to zero bytes and is valid content. Any other value under `content_encoding` (another JSON type, a string that does not decode, an object of another shape, a `len` that disagrees with the bytes) is `NIKA-BUILTIN-HASH-001`, and so is a `content_encoding` value outside the set. A literal that is decidable before the run is refused before execution.

**Digests that name their algorithm (`encoding: sri | oci`, `op: hash` only).** A bare digest does not say how it was made; these two forms do, in the shapes other tools already read and compare:

- `sri` · the W3C Subresource Integrity form `<algo>-<base64 digest>` (standard alphabet, padded), as browsers, npm lockfiles and Nix read it. SRI defines `sha256`, `sha384` and `sha512` only, so `encoding: sri` with `blake3`, including the default `blake3` when `algo` is absent, is `NIKA-BUILTIN-HASH-001`.
- `oci` · the OCI image-spec digest form `<algo>:<lowercase hex digest>`, as container registries and OCI descriptors read it. OCI registers `sha256`, `sha512` and `blake3` (256-bit output), so `encoding: oci` with `sha384` is `NIKA-BUILTIN-HASH-001`.

A combination of `algo` and `encoding` decidable before the run is refused before execution.

**`op:` · `hash` (default) · `sign` · `verify` (normative · v0.1 surface).**
The engine already signs and verifies Ed25519 — the run seal is one Ed25519
signature over the journal, minted by `nika key init` and checked by the
evidence verifier. **The language could not reach any of it.** A capability
that ships and stays unreachable from the file is not a shipped capability,
so `op:` exposes it through the builtin that already owns the digest.

| Arg | Ops | Notes |
|---|---|---|
| `content` | all | required · the bytes under the operation |
| `algo` | `hash` | `blake3` (default) · `sha256` · `sha384` · `sha512` |
| `content_encoding` | `hash` | absent (default) · `base64` · `hex` — how `content` carries bytes |
| `encoding` | `hash` · `sign` | `hex` (default) · `base64` — the output encoding · `sri` · `oci` under `hash` only |
| `key` | `sign` | required · the Ed25519 private key · **MUST be a `${{ secrets.X }}` reference** |
| `public_key` | `verify` | required · the Ed25519 public key (a `const:`/`inputs:` value — a public key is not a secret) |
| `signature` | `verify` | required · the signature to check, in `encoding:` |

`sign` returns the signature string; `verify` returns a boolean and never
throws on a bad signature (a *false* verdict is data, not an error — a
workflow branches on it with `when:`). A malformed key, an unknown `op:`, or
a missing per-op required arg is `NIKA-BUILTIN-HASH-001` (`validation_error`).

**The key rides `secrets:` — that is a hard rule, not a convention.** A
private key reached from the ambient environment or an implicit on-disk
keyring would make `nika:hash` read state its declaration does not name,
which is exactly the pure-compute-that-is-not-pure defect the permits
boundary exists to refuse. Declaring the key under `secrets:` keeps it inside
the three-authority family, keeps it masked in logs, and keeps its reach
governed by `egress:` like any other secret.

**What this closes, and what it does NOT (bounded honestly).** It closes
**Ed25519** signing and verification — detached signatures over content the
workflow already holds: release manifests, provenance attestations,
inter-workflow handoffs, checkpoint verification. It does **not** close
RS256/JWT: that is RSA with a different key format, a different padding
scheme and a token envelope, none of which this surface has. A GitHub App
credential exchange is RS256 and stays out of reach — do not read this
section as authenticating anything that mints a JWT. `capability_classification`
for the builtin moves from `pure_internal` to secret-reading under `op: sign`;
the classification row in `canon/builtins.yaml` follows when the engine wires
the op (today the engine's `ARGS` gate declares `content · content_encoding ·
algo · encoding` only, so `op:` is spec-ahead-of-engine and this file says so rather than
implying a green that does not exist).

---

## Network builtins (2)

### `nika:fetch`
HTTP request + content extraction (reached via `invoke:` because fetching a URL is *calling a tool*, not a verb · see `02-verbs.md`).
```yaml
invoke: { tool: "nika:fetch", args: { url: "https://example.com/article", mode: article } }
```
| Arg | Notes |
|---|---|
| `url` | required unless `connection` is given · may use `${{ ... }}` |
| `connection` · `path` | a project [connection](../spec/01-envelope.md#the-projects-connections--connections-normative) and the path to call on it · exclusive with `url` · `path` is required with `connection`, starts with a literal `/` (a templated path too), may use `${{ ... }}` · see **Connections** below |
| `method` | `GET` (default) · `POST` · `PUT` · `DELETE` · `PATCH` · `HEAD` |
| `headers` · `body` | extra headers · body (objects auto-JSON: a non-string `body` is sent as JSON with `content-type: application/json` unless `headers` names a content type · a string body is sent as written) · auth rides `headers` (`x-api-key: "${{ secrets.KEY }}"` · masked) |
| `form` | `application/x-www-form-urlencoded` object of scalar fields (string · number · boolean — nesting refused · reshape with `nika:jq`) · body-bearing method required |
| `multipart` | `multipart/form-data` parts array · `{name, value}` text XOR `{name, path, filename?, content_type?}` file · every `path` rides the `permits.fs` READ boundary (`NIKA-SEC-004` on escape) · ≤64 parts · ≤32 MiB total · body-bearing method required |
| `mode` | extraction mode · see `extract-modes-v0.1.md` · default `markdown` (a body served as text, such as CSV or JSON, comes back as served · [extract-modes §a body served as text](./extract-modes-v0.1.md#the-canonical-modes)) |
| `jq` | a jq expression · only with `mode: jq` (structured JSON extraction · replaces the former JSONPath mode) |
| `traverse` | bounded same-origin crawl · `{ max_pages: 1..=25 (required), respect_robots?: bool (default true) }` · GET only · excludes `mode`/`selector`/`jq`/`body`/`form`/`multipart`/`headers`/`response`/`redirects` |
| `response` | optional closed object `{ accept: [200, 404], headers?: bool }` · `accept` is required: 1..=16 distinct integer final HTTP statuses in 200..=599 · no ranges, wildcards, strings, booleans or floats · `headers` (default `false`) adds each answer's headers and the links they announce · see **Response headers and links** below · excludes `traverse` |
| `redirects` | optional closed object `{ follow?: bool (default true), max?: 0..=20 }` · reports every answer of the redirect chain as `hops` · `max` with `follow: false` is refused · excludes `traverse` · see **Redirects as evidence** below |

**Payload exclusivity (normative)** · at most ONE of `body` · `form` ·
`multipart`; `form`/`multipart` require a body-bearing method (`POST` ·
`PUT` · `PATCH`) and OWN their `content-type` (a user-supplied
`content-type` header alongside them is a refused conflict).

**The data-as-code sink (normative pointer · NEP-0006)** · a fetch whose
resolved URL path names a code-bearing class (serialized-executable ·
script/interpreter · executable binary/module · the closed list in
`10-authority.md` §the data-as-code sink) is refused at check
(`NIKA-SEC-008`) and at run (`NIKA-SEC-004`) unless the task declares the
read inert (`lift: [{law: data-as-code, because: "…"}]` · the honest
door · it never lifts the host boundary or the SSRF floor).

**`traverse` semantics (normative)** · same-origin BFS from `url` ·
fragment-stripped dedup · per-page output is the fixed page digest
`{url, status, title, description, headings ≤16, links ≤30, images ≤24,
colors ≤20, text ≤4000}` · crawl output is `{url, page_count, pages[],
assets: {images ≤40, colors ≤30}}` · `robots.txt` honored by default
(RFC 9309 group semantics · `User-agent: *` `Disallow` prefixes · the
probe's outcome follows RFC 9309 §2.3.1: a 4xx is *unavailable* and
allow-all · a 5xx or a transport failure is *unreachable* and a COMPLETE
DISALLOW, refused loudly and transiently before a page is spent · rules
are per origin, so a root that lands on another origin re-reads that
origin's robots before any descendant is enqueued · a disallowed ROOT is
a loud failure · disallowed descendants are silently skipped) · the page
digest passes the same depth admission every HTML mode passes (a
depth-bomb root is a loud failure · a depth-bomb descendant is an honest
`{url, status, error}` entry) · discovery reads every link a page
carries (the `links ≤30` facet is a preview, never the frontier's bound)
· every hop rides
the engine's SSRF defense · a failing descendant page becomes an honest
`{url, status|error}` entry and the crawl continues · the effect
certificate bounds logical GET calls per invocation: `max_pages` with
literal `respect_robots: false`, otherwise `max_pages + 2` (the seed's
robots, then at most one probe of the landed root's different origin).
An unchanged origin needs only one robots probe, but a literal initial
URL and the same-origin link filter do not exclude a root redirect;
an unknown final origin therefore requires the two-probe bound. Dynamic
page bounds use the valid runtime maximum 25, hence at most 27 logical
GETs (25 with literal robots false); dynamic robots options reserve both
probes. Invalid resolved options still refuse before any GET. These are
logical calls, not a bound on physical transmissions, redirect hops or
transport retries; aggregate saturation is not a proven global bound.
`crawl`/`http`/`website` are intentions, not
tools — they all route HERE (no `nika:crawl`).

**Non-2xx is failure by default (normative)** · without `response`, a non-2xx response throws
`NIKA-BUILTIN-FETCH-001` (`category: network_error` · `transient: true` for
5xx/408/429 · `false` for other 4xx · `details.status_code` carries the
status) — **with the effect-safe carve-out (normative · issue #1371)**: a
keyless effect-capable method (`POST` · `PUT` · `DELETE` · `PATCH` without
an `idempotency-key` header) is `transient: false` on EVERY failure,
status-table and transport alike — the failure may be ambiguous (the
server may have committed before the socket dropped or the error was
emitted) and a blind retry replays the effect; a declared `retry:` on such
a call is the static `NIKA-SEC-016` refusal ([05 §the effect-safe retry
law](../spec/05-errors.md#the-effect-safe-retry-law-normative--issue-1371)).
`GET`/`HEAD` and keyed calls keep the status table.
To poll a pending resource · the jq-error pattern
([08 H19](../spec/08-out-of-scope.md)), not status-code inspection.
Redirects follow up to an engine cap (`redirects.max` sets it, at most 20) ·
the FINAL status decides.

**Status as data (normative)** · a present `response` opts into an exact
accepted-status set. Every listed status produces the same output shape,
including a 2xx only when explicitly listed:

```json
{"status_code":404,"url":"https://example.com/missing","body":"not found"}
```

`body` is the result of the existing `mode` extraction, with its existing
failure rules. `url` identifies the final response route after redirects,
serialized as an HTTP(S) URL without userinfo, query or fragment; it is
`null` when that identity is unavailable or invalid. An engine MUST NOT
substitute the requested URL for an unknown final destination. Without
`response.headers: true`, response headers are not emitted, except each hop's
`Location` and `Content-Type` under `redirects` (**Redirects as evidence**
below); with it, each answer carries its headers and links (**Response headers
and links** below). The presence of `response`, never the status
itself, determines this output shape. Without `response`, the extracted
body and existing diagnostics are unchanged.

An unlisted status remains `NIKA-BUILTIN-FETCH-001`, with the existing
effect-safe transient classification and `details.status_code`; an opted-in
call additionally reports `details.accepted`. Transport, permission, SSRF,
TLS, redirect-limit, body-limit and extraction failures do not become
successful observations. An extraction failure after a received response
also carries its known `details.status_code` and `details.accepted`; a
transport failure MUST NOT fabricate a status. A missing final URL alone
does not discard a known status or body.

An accepted status is a successful observation, never a skipped or
recovered failure, and does not trigger `retry:`. Successful sibling
outputs therefore remain durable in the absence of another unhandled
failure. An unaccepted status or other unhandled failure retains the
engine's existing failure and output-quarantine behavior. Declaring a
keyless effect-capable call's error status as data does not prove whether
the server committed its effect, and does not relax the effect-safe retry
law. Followed redirect statuses are intermediate responses; only the final
status is compared with `accept`.

Literal malformed policies refuse at check. Resolved policies, including
agent tool calls, are revalidated before any HTTP request. Dynamic values
are unknown at check, never permission: invalid literal siblings still
refuse. Unknown keys, a present null, empty or oversized sets, duplicates,
non-integers and out-of-range statuses are errors, never silently coerced,
deduplicated or ignored.

For a health probe, use `mode: raw` and `response: { accept: [200, 404] }`.
A downstream task binds the observed status through `with` before its `when`
condition reads it:

```yaml
with:
  observed_status: ${{ tasks.probe.output.status_code }}
when: ${{ with.observed_status == 404 }}
```

Its 404 follows the success edge; a failure edge is reserved for actual failures.
JSON extraction of an HTML error body still fails, and a HEAD or 204
response with an empty body remains an empty string under `mode: raw`.

**Redirects as evidence (normative)** · `redirects` makes the redirect chain an
observation: where a link leads, hop by hop. It grants no network permission, and every hop is
judged by the workflow's `permits.net.http` and the SSRF floor as the first request is.

- **The shape.** A present `redirects` opts into the `{status_code, url, body}` output shape the
  way `response` does, and adds `hops`: one entry per answer the chain received, in order, the
  final one last, each `{url, status_code, location, content_type, elapsed_ms}`. `url` is the URL
  that answer came from with its query string, without userinfo or fragment (where a redirect
  leads is often in its query). `location` and `content_type` are those headers as the server
  wrote them, `null` when absent; `location` is never resolved, the next hop's `url` is.
  `elapsed_ms` is the time from sending the request to the answer's head, `null` when the engine
  did not time it, never a made-up figure. Without `response`, the accepted set is the default
  2xx. Without `redirects`, the output is unchanged.
- **`follow: false`** makes the first answer the final one: a 3xx and its `Location` are read as
  data when `response.accept` lists its status, and an unlisted one is
  `NIKA-BUILTIN-FETCH-001` as any unlisted status is. **`max`** is how many redirects the call
  follows, `0..=20`; absent, the engine's cap holds. `max` beside a literal `follow: false` is
  refused: it bounds what that call never does.
- **A loop and a long chain are told apart.** A redirect to a URL the chain already requested
  (the fragment set aside, as a client never sends it) is a loop, and one past `max` is a long
  chain: both are refused before any contact and stay `NIKA-BUILTIN-FETCH-001`, not transient,
  each with its own message. With `redirects`, the error carries the answers received at
  `error.details.redirects`: `{stopped: "loop", first_hop: <index>, hops}` or
  `{stopped: "limit", max, hops}`. A refusal of the permits or the SSRF floor keeps its own
  code (`NIKA-SEC-004` · `NIKA-SEC-005` · `NIKA-SEC-017`) and carries no details.
- **A connection request** is masked as its response is: the echo scan reads every hop's
  `url`, `location` and `content_type`, and the hops of a stopped chain.

Literal malformed policies refuse at check; resolved ones, agent tool calls included, are judged
again before any request. Unknown keys, a present null, a `follow` that is not a boolean and a
`max` that is not an integer in `0..=20` are errors, never coerced.

**Why a request failed (normative)** · an engine MUST set `error.details.failure` on every
`NIKA-BUILTIN-FETCH-001` of `nika:fetch` that follows a request attempt: one word of the closed set
below, chosen from what the engine observed, never taken from what the server sent. A refusal of
the permits or the SSRF floor (`NIKA-SEC-004` · `NIKA-SEC-005` · `NIKA-SEC-017`), a resolved
policy refused before any request, and a task that settles `NIKA-TIMEOUT-001` carry no `failure`.
When the task's own `timeout:` expires, the task settles `NIKA-TIMEOUT-001`, whichever timer fires
first.

| `failure` | What failed |
|---|---|
| `status` | an answer was received and its status is not accepted (the default 2xx, or `response.accept`). The status is judged at the head: an unaccepted status is `status` whatever then happens to its body. `error.details.status_code` carries it |
| `timeout` | a bound the engine sets for the request itself elapsed before the whole answer arrived: during the name lookup, the connection, the handshake, the head or the body. It takes precedence over `dns`, `connect` and `tls` |
| `dns` | the host name leads to no address: its lookup fails or returns none, or the engine declines by its own rule to look it up (a reserved documentation name) |
| `connect` | no answer could be received: the connection was refused, reset, unreachable, or closed before the whole answer arrived, a body cut mid-stream included |
| `tls` | the TLS handshake failed: the certificate, its name, or the protocol |
| `too_large` | the body passed the engine's size cap |
| `loop` | the redirect chain went back to a URL it had requested. An engine MUST detect a loop with or without `redirects` |
| `limit` | the redirect chain went past `redirects.max`, or past the engine's cap when no `max` is given |
| `extract` | the whole answer was received and its status accepted, but its body could not be read in the asked `mode` |
| `other` | any other failure of the request |

A `traverse` root refused by its robots probe is `other`: `status` describes the page's own answer
only.

- `error.details.redirects` is present only with `redirects`, as **Redirects as evidence** says,
  for `loop` and `limit` alike.
- The code stays `NIKA-BUILTIN-FETCH-001`, so a `retry.on_codes` or a recovery that names it is
  unchanged. `transient` is never derived from `failure`: the status table for `status`, `false`
  for `loop` and `limit` with or without `redirects`, the existing rules elsewhere, and `false` on
  every failure under the effect-safe retry law.
- `status`, `loop`, `limit`, `too_large` and `extract` are the engine's own judgments and are never
  widened. The transport classes may be: `tls` to `connect`, for an engine that cannot tell a
  failed handshake from a failed connection, and `timeout`, `dns`, `connect` or `tls` to `other`,
  when the engine's HTTP stack does not say which. An engine never reports a class it did not
  observe.
- The set is closed for this version of the stdlib. A class added later is an addition to this
  table, announced in the changelog; a workflow that branches on `failure` keeps a default branch.

**Response headers and links (normative)** · `response.headers: true` makes what an answer says in
its headers an observation: its header fields, and the links its `Link` fields announce. It grants
no network permission and changes no request. `headers` is a boolean beside `accept`, which it
never replaces; absent, it is `false`.

- **The headers.** The final answer, the `{status_code, url, body}` object, also carries
  `headers`: a list of `{name, value}`, one entry per header field in the order received, the name
  lowercase. A repeated header stays as separate entries, never joined, its values in the order
  received; an engine whose HTTP stack keeps the values of one name together MAY list them at the
  place that name first appears. The value of a credential header reads `"[redacted]"`: an engine
  MUST redact `set-cookie`, `set-cookie2`, `authorization`, `proxy-authorization`,
  `www-authenticate`, `cookie` and `cookie2`, and MAY redact more credential headers. One answer
  keeps at most 64 entries and 16 KiB of names plus values as emitted; a header that would pass
  either bound is left out, and `headers_left_out` counts the headers left out, present only when
  it is more than 0.
- **The links.** It also carries `links`: the links its `Link` header fields announce
  ([RFC 8288](https://www.rfc-editor.org/rfc/rfc8288)), at most 64, in the order written, the
  links of several `Link` fields added up. Each is
  `{href, rel, anchor, type, hreflang, title, params}`. `href` and `anchor` are resolved against
  the answer's URL without its userinfo, query or fragment, so a credential the requested URL
  carried never reaches them, and are written as given when they cannot be resolved; `anchor` is
  `null` when absent. `rel` is the list of relation types, lowercase, in the order written
  (`rel="next linkset"` gives two), empty when the link has none. `type`, `hreflang` and `title`
  are strings, `null` when absent; a UTF-8 `title*` is decoded per
  [RFC 8187](https://www.rfc-editor.org/rfc/rfc8187) into `title` when there is no plain `title`.
  Parameter names are read in any case, and a parameter written twice keeps its first value;
  `params` is an object of the remaining parameters, names lowercase, values strings. A malformed
  link value is skipped, and the next one still read. The links are read from the headers the
  answer keeps: a `Link` field past the bound announces none.
- **The hops.** With `redirects`, every entry of `hops` carries the same `headers`,
  `headers_left_out` (when it is more than 0) and `links` for its own answer, the links resolved
  against that answer's URL. The hops of a stopped chain at `error.details.redirects` keep the
  shape **Redirects as evidence** gives them.
- **Without `headers: true`** nothing changes: no `headers`, `headers_left_out` or `links`, on the
  answer or on a hop.
- **A connection request** is masked as its response is: the echo scan reads the value of every
  header kept, and the links are read from the masked values.

Literal malformed policies refuse at check (`NIKA-BUILTIN`, `validation_error`); resolved ones,
agent tool calls included, are judged again before any request. A `headers` that is not a boolean,
a present null included, is an error, never coerced, and a templated `accept` does not hide it.
`headers` does not stand alone: `response` still requires `accept`, and every other key stays
refused.

**Connections (normative)** · a fetch that names `connection` calls the project's API with the
credential the project declares; the workflow never holds it.

- **The arguments.** `connection` with `url`, `connection` without `path`, a `path` that does not
  start with a literal `/`, `traverse` with `connection`, and a connection the project does not
  declare (or no project file reachable from the workflow file's directory) are refused at check
  with `NIKA-BUILTIN-FETCH-002`.
- **The resolved URL** is built in four steps, never by a relative join (which drops the base
  path for a path that starts with `/`): (1) concatenate the base URL, without its trailing `/`,
  and `path`; (2) parse the result with the WHATWG URL parser, whose host parser lowercases the
  host and maps IDNA to punycode, and which resolves `.` and `..` segments, `%2e` among them, and
  decodes no other percent-encoding (`..%2f` stays a name); (3) the parsed origin (scheme, host,
  port) MUST equal the base URL's; (4) the parsed path MUST start with the base path segment by
  segment (`/v1` is a prefix of `/v1/search`, not of `/v10/search`; a trailing `/` and a bare `/`
  add no segment). A literal `path` is judged at check, a templated one before the request; a
  path that fails either step is `NIKA-SEC-017`.
- **A value inserted into `path` is one segment.** Each value a `${{ }}` inserts is
  percent-encoded before step (1), every byte outside `A-Z a-z 0-9 - . _ ~` escaped (`/`, `?`,
  `#` and `%` among them), so a value never adds a segment, a query or a fragment and cannot
  forge another request inside the API; the literal parts of `path` stay as written. A value
  that is `.` or `..` would move the path, which no encoding prevents, and is refused before the
  request (`NIKA-SEC-017`).
- **The base path is not a credential boundary.** The credential is bound to the origin: a
  same-origin redirect may leave the prefix, and the credential still rides it.
- **Headers.** `headers:` may add headers, except the connection's presentation header, a header
  the connection's own `headers:` sets (the operator scopes access, and an author never overrides
  it), `Host`, `Forwarded`, `X-Forwarded` or any `X-Forwarded-*`, the client-address headers
  (`X-Real-IP`, `True-Client-IP`, `X-Client-IP`, `CF-Connecting-IP`, `Fastly-Client-IP`,
  `X-Cluster-Client-IP`), `Via`, the target and method overrides (`X-Original-URL`,
  `X-Rewrite-URL`, `X-Original-Host`, `X-Host`, `X-HTTP-Method-Override`, `X-HTTP-Method`,
  `X-Method-Override`), `Accept-Encoding` (an author's value would turn the client's own
  decompression off, and the echo scan would read compressed bytes) and the hop-by-hop headers
  (`Connection`, `Keep-Alive`, `Proxy-Connection`, `TE`, `Trailer`, `Transfer-Encoding`,
  `Upgrade`), header names compared case-insensitively with `_` read as `-`, the `X-Forwarded-`
  prefix included: refused at check, and refused again by the transport whatever a templated
  header map renders to (`NIKA-SEC-018`).
- **The credential is resolved at run start,** and only for the connections the workflow names;
  a `file` credential is judged again just before it is read, and stays unbound when the file
  then leads out of the project directory. A connection is bound only for the tasks check
  listed with it.
  A credential that does not resolve fails the task before its request; the error names the
  connection and the variable or file, never a value, with `NIKA-VAR-001`, the code a
  `${{ secrets.<name> }}` that does not resolve fails with.
- **The credential is added by the transport,** per hop, only when the hop's origin equals the
  connection's, with the connection's literal `headers:`. It never sits in the request's header
  map, an argument, a task record, an event or a child's environment; the engine masks it like a
  secret wherever it would appear.
- **Redirects.** A redirect to another origin is refused before any contact (`NIKA-SEC-017`: the
  request leaves its connection), whatever else the new URL carries. The error never names the
  host, since a redirect's host is the server's choice: it says "another origin". A
  same-origin redirect is followed, credential included, under the usual hop cap.
- **The echo scan.** Before a value is released to the workflow, the engine looks for the
  credential in the raw response (body and headers), in the value extracted by `mode`,
  `selector` or `jq`, and in a body kept for a status listed in `response.accept`. It looks for
  the credential raw; JSON-escaped (with `\/` and `\uXXXX` spellings); percent-encoded (a `+`
  read both as a space and as written); hex in either case; and base64, standard and URL-safe,
  padded or not, after 0, 1 and 2 preceding bytes (the three alignments a value takes inside a
  longer encoded string). A partial encoding is found by decoding the text, view by view over
  the whole of it: percent (a `+` read both ways), percent twice, JSON, percent of the
  JSON-decoded text and JSON of the percent-decoded one, and HTML character references (numeric
  and named); the hit masks the span it was decoded from. A credential made only of hex digits
  is looked for in lower case and in upper case, in the text and in each decoded view; a mix of
  cases is not found. The raw, hex and base64 forms are also found when wrapped across lines, in
  the text and in its JSON-decoded view. The scan also covers the keys of an extracted JSON
  object, and the text of a failure (its message and details) before the failure reaches the
  workflow. Each hit is replaced with `***` and recorded as a warning that names the connection,
  the count and the forms, never the value; with `on_echo: fail` the task fails instead
  (`NIKA-SEC-019`).
- **What the echo scan costs, and misses.** At most two decoded views are alive at once, about
  10 bytes of views per body byte, so about 640 MiB at the 64 MiB body cap. A text past 4 GiB,
  which the body cap keeps out of reach, is masked whole: the scan fails closed. It does not
  find a body compressed with zstd (the client never asks for zstd, and an author's
  `Accept-Encoding` is refused on a connection request), encodings stacked beyond the composed
  views, HTML references combined with another view, or an HTML reference written without its
  `;`. This is defence in depth: a server can return the credential transformed beyond these
  forms, and a token derived from it (a token exchange) is a new value the engine does not
  know.
- **The file builtins never reach the store.** A file builtin judges each path by file identity
  against the withheld credential stores (the union of every project file above the run's
  roots), whatever `permits.fs` grants, and judges again the identity read from the open handle
  once the file is open, under a declared `permits.fs` boundary or under none; a volume that
  reports inode 0 is compared by canonical path only. While a connection reads the environment,
  any canonical path under `/proc/` whose last component is `environ` is refused, and so is any
  file a read opens on procfs, judged on the open handle. Each refusal is `NIKA-AUTH-012`
  ([10 §connections](../spec/10-authority.md#connections-carry-private-data-normative)).

**Security (engine MUST)** · SSRF defense (reject private-net + cloud-metadata `169.254.169.254` unless configured) · honor task-level `timeout` · reject self-signed TLS by default.

### `nika:notify`
```yaml
with: { status: "${{ tasks.X.status }}", run: "${{ tasks.X.output }}" }
invoke: { tool: "nika:notify", args: { channel: webhook, target: "https://hooks.slack.com/...", message: "Done · ${{ with.status }}", severity: info, data: { run: "${{ with.run }}" } } }
```
Send notifications · `channel:` enum (`webhook`/`slack`/`email`/`discord`/`sms` · one builtin not 5). The 1.0 engine MUST support `webhook` · others MAY be feature-gated. `data:` (OPTIONAL · any JSON value) carries structured context alongside the human `message`: the webhook payload is `{ message, severity, data? }` (the key is absent when not given · receivers branch on machine fields, never parse the message). Returns `null` on accepted delivery. Throws · `NIKA-BUILTIN-NOTIFY-001` (channel unconfigured · `validation_error`) · `-002` (delivery failed · `network_error` · transient engine-assessed).

**Chat webhooks (normative · `webhook`)** · a chat service's incoming webhook reads its own text field and refuses the payload above (a Slack incoming webhook answers HTTP 400 `no_text`). The engine MUST shape the `webhook` body for the receivers it recognizes from `target:` and MUST keep `{ message, severity, data? }` for every other target:

| `target:` | Body |
|---|---|
| a Slack incoming webhook (host `hooks.slack.com` or `hooks.slack-gov.com`, path `/services/…`) | `{ text, mrkdwn: false }` |
| a Discord webhook (host `discord.com`, `discordapp.com` or their `canary.`/`ptb.` subdomains, path `/api/webhooks/{id}/{token}` or `/api/v{N}/webhooks/{id}/{token}`) | `{ content, allowed_mentions: { parse: [] } }` |
| any other target, including a Slack Workflow Builder trigger (`/triggers/…`) and Discord's `/slack` or `/github` adapters | `{ message, severity, data? }` |

The text a person reads is the `message`, prefixed `[<severity>] ` when `severity` is not `info`, then the `data:` context on its own line (a string as written, any other value as compact JSON). For Slack, `&` `<` `>` become `&amp;` `&lt;` `&gt;`. For Discord, every character that opens markdown, a masked link or a mention (`\` `*` `_` `~` `` ` `` `|` `[` `]` `<` `>`, and a line's opening `#` or `-`) is backslash-escaped outside a bare `http://`/`https://` URL, and `content` is bounded to 2,000 UTF-16 units, ending `…` when cut, without splitting an escape. A refused delivery (`-002`) names the receiver's answer as one bounded line, with control and invisible characters removed and every part of `target:` withheld (a webhook URL carries its credential in its path or query), and carries `details.status_code`.

**Injection defense (normative)** · the `webhook` payload is JSON-encoded, so the `message` cannot break its transport (serde escaping neutralizes `"`/newlines). A channel that renders the `message` into a DIFFERENT medium MUST neutralize that medium's injection surface when implemented · **email** MUST reject/strip CR/LF in any header-bound field (`target:`/subject) against RFC 5322 header injection · **slack**/**discord** MUST treat the `message` as text, never a trusted mrkdwn/mention control string · **sms** MUST bound length to the carrier segment limit. The `webhook target:` rides the same SSRF boundary as `nika:fetch` (private-network / cloud-metadata rejected). Same discipline as the `nika:fetch` SSRF requirement · an output channel that reaches an interpreter neutralizes that interpreter's control surface.

---

## Introspection builtins (2)

### `nika:compose` · self-check a drafted workflow (agent loops only)
```yaml
agent:
  prompt: "Draft a workflow, then check it before you finish."
  tools: ["nika:done", "nika:compose"]   # done first · mock/echo closes at turn one
```
The teaching shape is
[`examples/15-compose-self-check.nika`](../examples/15-compose-self-check.nika).
The agent loop's self-check intrinsic: the model passes a complete workflow
YAML draft and receives its in-memory static report as JSON. `valid` means
that parsing succeeded and Core conformance has no violations. The report
also carries counts of secret-flow findings and capability escapes, plus a
bounded termination/cost certificate summary; those counts do not become an
execution-admission verdict.

The intrinsic reads no child files and does not resolve the composition
graph. A draft that names a missing child can therefore have `valid: true`
here and still fail the file-aware `nika check`. Save the draft and check the
actual file and its children before presenting it as ready to run.

It **never executes** the draft or grants its effects. Even a valid draft
that declares filesystem writes performs no write during this self-check.
Deliver the draft with this limited report; running it remains a separate,
gated decision (« generation is not permission »).

Loop-served like `nika:done`: **valid only inside an `agent:` tool whitelist**
(a standalone `invoke: { tool: "nika:compose" }` is rejected · `NIKA-BUILTIN-COMPOSE-001`).
The model never sees it unless it is whitelisted (default-deny).

Args · `workflow_yaml` (string · required · the complete draft).

### `nika:inspect` · workflow introspection (4 views · view-discriminated)
```yaml
invoke:
  tool: "nika:inspect"
  args:
    view: cost                     # REQUIRED · enum · cost | records | dag_info | threads
```
Workflow introspection · 1 builtin · 4 `view:` enum modes (Rams collapse per ADR-088 · 2026-05-27) ·

- `view: cost` → `{ total_usd, by_task, by_provider }`. Running workflow cost.
- `view: records` → `{ tasks: [{ id, status, duration_ms, ... }] }`. Full execution record. (Per-task status is also read directly via the `${{ tasks.X.status }}` namespace, same shape.)
- `view: dag_info` → `{ nodes, edges, waves }`. DAG topology.
- `view: threads` → `{ active, queued, completed }`. Engine task-pool state · **advisory** · counts reflect the engine's concurrency model (impl-dependent · use for coarse adaptive-throttling · not a portable contract-precise number).

Replaces · 4 legacy introspection builtins (`nika:cost` · `nika:records` · `nika:dag_info` · `nika:threads`) collapsed per « less but better » Rams sweep · same trust class (PURE) · same query-own-workflow-state semantic family · the split into 4 separate builtins was historical (one-per-shape) not structural · the unified `view:` discriminator + per-shape `args:` is the canonical « one super-powerful builtin · multi-mode args » pattern (matches fetch+extract · jq · convert · wait).

Throws · `NIKA-BUILTIN-INSPECT-001` if `view:` value not in the canonical enum.

The reference engine injects a live cell at composition and writes it
as tasks settle. `available: true` once the DAG is seeded at run start.
The teaching shape is
[`examples/16-inspect-self.nika`](../examples/16-inspect-self.nika).
Probe any new builtin with `mock/echo` *before* wiring it after a paid
infer.

---

## Media builtins (5)


### `nika:chart` · deterministic chart artifacts (§Media graduate #4)

The task binds the rows produced by `metrics` before invoking the chart.
`period` values are Unix epoch milliseconds when their semantic is `timestamp`.

```yaml
with:
  metrics: "${{ tasks.metrics.output }}"
invoke:
  tool: "nika:chart"
  args:
    data: "${{ with.metrics }}"   # rows · array of flat objects (strings + numbers) · or { path: <json file> }
    semantics: { period: timestamp, cost: usd, provider: category }
    chart:
      type: line                          # bar | line | area_band | scatter | heatmap (closed)
      x: period                           # field names · y_lo/y_hi = area_band bounds · y2 = actual overlay
      y: cost                             # color = series split (heatmap: the value field)
      title: "Cost over time"
    out: report/cost-over-time.svg        # .svg REQUIRED — SVG is the attestation surface
    compile_to: vega_lite                 # optional · also writes the .vl.json sibling
```

Pure compute + permit-gated writes: `out:` rides `permits.fs.write`, and
with `compile_to: vega_lite` so does the second file written beside it, the
`.vl.json` (the `out:` path with every trailing `.svg` removed and
`.vl.json` added). Both are judged at check in the forms
[10 §The values check can judge](../spec/10-authority.md#the-values-check-can-judge-normative)
gives `out:`, and at run on their resolved paths before either file is
written. A `data.path` source rides `permits.fs.read`. No network, no
clock, no keys — identical `(spec, data)` produce **byte-identical SVG** on every
platform, re-runs are idempotent (hash-equal artifacts are never
rewritten), and `outputs:` carries the receipts: `path · sha256 ·
data_sha256 · width · height · bytes · wrote · warnings`.

The semantic map drives presentation (`usd` money grain · `duration_ms`
humanized · `tokens` k/M · `delta` ⇒ diverging palette anchored at 0 ·
`percent` · `timestamp` · `count` · `category` — closed set). Encoding
honesty is built in: bars always anchor zero · **predictions are dashed,
observations solid** (area_band) · decimation (LTTB) keeps extremes and
warns — the DATA hash still covers every row.

Errors are `NIKA-BUILTIN-CHART-001..008` (001 empty data · 002 unknown
field · 003 non-finite · 004 invalid spec/closed-enum · 005 domain
collapsed · 006 type mismatch · 007 too many points · 008 I/O).

### `nika:image_generate` · provider-backed image asset generation

```yaml
invoke:
  tool: "nika:image_generate"
  args:
    provider: mock                # mock (offline) | local (sovereign) | gemini | openai | xai — inferable from model: (local excepted)
    prompt: "OG hero — a monarch butterfly over a nebula, editorial photo"
    aspect_ratio: "16:9"
    output_dir: "./assets/og"
    filename_prefix: "launch-hero"
    metadata: { campaign: "spring", page_slug: "qr-menu" }
```

Text-to-image generation as an *asset pipeline*, not a blob pipe: images are
**saved to `output_dir:`** and the output carries `paths + dimensions +
sha256 (+ a provenance manifest)` — **image bytes NEVER ride workflow
outputs** (no base64 in `tasks.X.output`, logs, or traces · normative).

| Arg | Notes |
|---|---|
| `provider` | `local` · `openai` · `gemini` · `xai` · `mock` — optional when inferable from `model:` (`gpt-image*`→openai · `gemini-*`→gemini · `grok*`→xai · `mock*`→mock · `local` is NEVER inferred: its model names are server-specific) |
| `model` | per-provider default (reference engine 2026-07: `stablediffusion` for local — the LocalAI convention · SD-family servers also honor the `positive \| negative` split INSIDE `prompt:` (LocalAI pipe syntax) — no separate arg needed · `gpt-image-2` · `gemini-3.1-flash-image` · `grok-imagine-image` — the `-quality` tier is the model knob · `mock-image-1`) |
| `prompt` | **required** · the creative brief · may use `${{ … }}` |
| `mode` | `generate` (default · text→image) · `edit` (source image(s) + instruction → image · M2.2 · 2026-07-06) |
| `image` / `images` | mode:edit source · one path (`image:`) XOR many (`images:` · capped per provider: openai 16 · gemini 14 · xai 3) · **read + permit-gated** (`permits.fs.read` must cover them — the mirror of the save boundary) |
| `mask` | mode:edit optional pixel-mask path · openai/local only — a mask on an instruction-only provider (gemini/xai) is REFUSED loudly, never silently dropped (the output would be wrong outside the region) |
| `n` | 1..=10 variants (engines MAY satisfy n via sequential provider calls · documented per adapter) |
| `aspect_ratio` | closed set `1:1 · 16:9 · 9:16 · 4:3 · 3:4 · 3:2 · 2:3 · 21:9` |
| `size` | exact `WIDTHxHEIGHT` or `auto` · an exact size WINS over `aspect_ratio:` (with a warning) · providers that render size CLASSES fold it (loudly) |
| `quality` | `auto · low · medium · high · ultra` — folded per provider capability, never silently |
| `format` | `png` (default) · `jpeg` · `webp` — **magic bytes are the authority**: what actually landed decides mime/extension, a mismatch is a warning |
| `compression` | 0..=100 · jpeg/webp only |
| `background` | `auto · transparent · opaque` · transparent REQUIRES an alpha-capable format (png/webp) and a supporting provider/model |
| `seed` | best-effort (providers without seed support warn + drop) |
| `reference_images` | RESERVED (rejected loudly in v0.1 · media roadmap) |
| `provider_options` | vetted pass-through (unknown keys warn, never crash) · openai `{moderation, user}` · gemini `{thinking_level, image_size}` · xai `{user, resolution: 1k\|2k}` |
| `output_dir` | **required** · rides the declared `permits.fs` boundary (`NIKA-SEC-004` · gated per final path BEFORE any I/O) |
| `filename_prefix` | filename stem (else `metadata.page_slug`, else `image`) — sanitized `[a-z0-9._-]`, traversal-free by construction |
| `save` | `true` (v0.1 contract · `save: false` is RESERVED — rejected loudly) |
| `manifest` | write the provenance manifest JSON beside the assets (default `true`) |
| `metadata` | free provenance object (campaign · page_slug · locale · …) echoed into output + manifest |
| `timeout_ms` | per-request deadline · default 180000 (local: 300000 — CPU renders run minutes) · 1000..=600000 |
| `debug` | echo the sanitized raw provider response (base64 payloads STRIPPED · headers never included) |

**The engine's own call (normative)** · when the engine serves the image
tool of an `agent:` task's `images.draw`
([02 §Harness images](../spec/02-verbs.md#harness-images--images-normative)),
it calls this builtin itself, with an argument that only the engine gives.
Such a call names no `output_dir`, takes no `save` and no `manifest`,
writes no file and no manifest, and gives its references as the bytes the
engine already read, never as paths (`edit` mode when it has some). Its
value holds each image's bytes as base64 text beside its `mime_type`,
`size_bytes` and `sha256`, and no `path`, `filename`, `output_dir` or
`manifest_path`; `cost_usd` and its `cost_basis` read as above. That
value is the engine's alone: its base64 text never reaches a trace frame
(02 §Harness images). A call
that carries that argument and is not the engine's own (a workflow's
`invoke:`, a model's tool call) is refused as a call with invalid
arguments (`NIKA-BUILTIN-IMAGE_GENERATE-001`), before any request.

**Filenames (normative grammar)** ·
`{stem}-{provider}-{modelslug}-{index}-{sha8}.{ext}` · every component
sanitized to `[a-z0-9._-]` with no separators; name collisions probe
`-2..-99`; an IDENTICAL payload already on disk is an idempotent re-run
(no duplicate). The manifest lands beside the assets as
`{stem}-{provider}-{modelslug}-{batchsha8}.manifest.json`
(`manifest_version: 1` · resolved request echo · per-image
paths/dimensions/sha256 · usage · warnings · caller `metadata:` — and
NEVER a credential: keys live a composition layer away by construction).

**Output (normalized · every provider + mock)** · `{ provider, model, mode,
prompt, revised_prompt, provider_text, created_at, count, images: [{ index,
path, filename, mime_type, format, width, height, size_bytes, sha256,
provider, model, seed, variant_id, warnings, metadata }], usage:
{ input_tokens, output_tokens, total_tokens, thoughts_tokens }, cost_usd,
warnings, manifest_path, output_dir }` — absent usage axes are `null`,
never zero-that-looks-real. `cost_usd` is the render's spend, and a
non-null one rides with `cost_basis`, the origin of the figure: either the
provider's own exact report (`provider_reported` · xai bills
`cost_in_usd_ticks` in the response · 1 cent = 10⁸ ticks), or the
engine's dated price catalog applied to what the provider reported:
`catalog_rate_x_usage` (the model's catalog token rates × the usage the
responses reported, a response that reported none adding its images at
the catalog price per image) or `catalog_price_x_images` (the model's
catalog price per image × the images delivered, when no response reports
usage). The price per image is the catalog's for the requested size class
and quality; where the request leaves either open (`quality: auto`, a
size the catalog does not list), the highest the catalog lists for what it
could have rendered, never below. A catalog figure also carries
`cost_as_of`, the date its rates were read from the provider's public
price page (`YYYY-MM-DD`). When neither the provider's report nor the
catalog yields a figure (a model the catalog does not price, or one it
prices by tokens only whose response reports no usage), `cost_usd` is
`null` and both markers are absent — never an estimate dressed as truth,
never a zero — and a call to a paid provider enters the run's cost
ledger as unpriced.
The catalog itself is engine
data, not language surface (spend-honesty law ·
[07](../spec/07-conformance.md)). **Invoke-cost metering (normative)** · a
builtin meters its call when its own output contract has the top-level
numeric `cost_usd` ride a `cost_basis`: `provider_reported`, the exact
bill a provider the engine called with the operator's key returned, or a
catalog basis (`catalog_rate_x_usage` · `catalog_price_x_images` ·
`catalog_rate_x_characters`), the engine's dated rates applied to what
the call used. `nika:image_generate` and `nika:tts_generate` are those
builtins; engines SHOULD meter that `cost_usd` into the run's cost ledger
through the same honest-spend channel `infer:` rides. When such a
builtin's call to a paid provider returns a `null` `cost_usd`, the call
enters the ledger as unpriced, never as zero, as the keyless `system`
voice's does (`cost_unpriced: local_model`). A `cost_usd` any other tool
returns is data, never metered, whatever `cost_basis` rides beside it: a
builtin that passes on a figure from its input (`nika:jq`,
`nika:json_merge_patch`) prices nothing, and an `mcp:` tool's figure is
its server's word about itself
([02 §the cost of an MCP call](../spec/02-verbs.md#the-cost-of-an-mcp-call-normative)).
The engine's own price for an `mcp:` call rides its task's frame, never
the tool's output, with the catalog basis `catalog_price_x_calls`.

**Security (engine MUST)** · provider endpoints are ENGINE-FIXED constants
(never workflow data — the provider egress is engine transport, exactly like
`infer:`; `permits.net.http` does not govern it, `permits.tools` +
`permits.fs` DO; the `local` base URL is ENGINE CONFIG resolved at the
composition root — `NIKA_IMAGE_LOCAL_URL`, default LocalAI's
`http://localhost:8080` — still never workflow data) · decode validation is HEADER-ONLY (magic bytes + PNG
IHDR / JPEG SOF / WebP VP8-VP8L-VP8X dimensions · no pixel decode → no
decompression-bomb surface · declared-vs-actual mismatch is a warning, a
non-image payload is a hard error) · atomic writes (temp+rename) · API keys
are engine-configured (env/config at the composition root), never workflow
args, never logged, never echoed.

**Warnings (normative shape)** · every tolerated-but-lossy mapping lands a
stable `code: message` warning string (`size_conflict:` ·
`compression_ignored:` · `seed_unsupported:` · `quality_folded:` ·
`format_mismatch:` · `gemini_size_class:` · `xai_size_class:` ·
`aspect_remapped:` · `count_shortfall:` · `revised_prompt_clamped:` ·
`provider_option_unknown:` · `provider_text_clamped:` · …) in `warnings` — silent degradation is
non-conformant.

**`provider_text`/`revised_prompt` are captions, not payload channels
(normative)** · a provider's accompanying text MUST be bounded by the
engine (the reference engine clamps at 2 000 chars with a
`provider_text_clamped:` warning) — a multimodal response interleaving
megabytes of text (or base64-shaped junk) must never ride workflow
outputs, the manifest, or the `debug:` echo unbounded.

**Result URLs are never fetched (normative)** · engines request
`response_format: b64_json` on url-capable wires (openai-compat · xai) and
MUST refuse a url-only response with an actionable error — fetching a
provider-supplied result URL would reopen the SSRF/net-boundary surface
the const-endpoint design closed. The provenance manifest and output
carry `endpoint_host` (which server actually rendered the asset — load-
bearing for `local`, where the endpoint is configurable).

**Content credentials: detect-and-PRESERVE (normative)** · upstream
generators sign their returned bytes (OpenAI images and Google's media
models emit C2PA manifests as of mid-2026 · carriage: PNG `caBX` chunk ·
JPEG APP11 JUMBF · `WebP`/WAV RIFF `C2PA` · MP3 `ID3v2` GEOB
`application/c2pa`), and C2PA hard bindings hash the asset's byte
ranges — **any engine-side insert into a signed payload converts valid
credentials into « present but tampered », which is worse than
stripping them**. Engines MUST detect these signals before any in-file
write, MUST stand their own embed down when credentials are present,
and SHOULD surface presence as `content_credentials` in output +
manifest (values are DETECTION labels — an engine that has not
cryptographically validated the manifest must never say « verified »).
Provider-declared watermarking (e.g. `SynthID` — detectable only by the
vendor) MAY be surfaced as a `watermark_declared` manifest fact, marked
as declared, never as verified. Preserving machine-readable marks is
also the EU AI Act Article 50 robustness expectation (in force
2026-08-02).

**Provenance travels IN the file (PNG)** · engines SHOULD embed the
deterministic provenance core (tool · engine version · provider · model ·
clamped prompt · seed — no timestamp, so byte-determinism holds) as a
`nika` tEXt chunk in saved PNG renders — the ComfyUI/InvokeAI
interchange practice: a sidecar manifest answers « where does this come
from? » only until the file is copied without it. JPEG/WebP have no
equally-universal text container and are documented as manifest-only,
never silently faked.

Throws · `NIKA-BUILTIN-IMAGE_GENERATE-001` invalid arguments (incl. the v0.1
RESERVED options · `validation_error`) · `-002` provider unavailable
(missing credentials / image plane unwired · `validation_error`) · `-003`
provider request failed (`network_error` · `transient: true` for
5xx/408/429 + timeout/connection · `details.status_code`) · `-004` no
image / malformed response (`tool_error`) · `-005` content policy block
(moderation / safety finish reasons · `security_error` · never transient ·
`details {finish_reason? · moderation_details?}`) · `-006` save/manifest
write failed (`tool_error`) · `-007` image validation failed (magic
mismatch · dimension/byte bounds · `tool_error`). Plus the boundary
`NIKA-SEC-004` (an `output_dir:` outside `permits.fs.write`).

---

### `nika:image_fx` · deterministic artistic image effects

```yaml
invoke:
  tool: "nika:image_fx"
  args:
    input: out/hero-openai-gptimage2-0-a1b2c3d4.png   # source PNG (read-gated)
    out: out/hero-styled.png                          # artifact path (write-gated)
    seed: 42                                          # optional · default 0
    ops:                                              # ordered · single-key op maps
      - resize: { width: 320 }                        # linear-light · auto|nearest|bilinear
      - dither: { mode: floyd_steinberg, palette: gameboy }
      - grain: { intensity: 32 }
      - scanlines: { strength: 110, period: 4 }
      - vignette: { strength: 140 }
```

The §Media graduate #3 (the `image editing` deferred row) — the
DETERMINISTIC sibling of `image_generate`: pure pixel transform, NO
provider, NO network, NO clock. **Byte-identical output forever** for
identical `(input bytes, args)` — the artifact's sha256 joins the
hash-chained trace, re-render IS the tamper check, and the full recipe
(contract tag `image_fx/v1` · input sha256 · seed · ops) rides the artifact itself
as a PNG `nika` tEXt chunk (no timestamp — determinism holds).
Identical bytes already at `out:` = idempotent skip (`skipped_existing`).

| Arg | Contract |
|---|---|
| `input` | REQUIRED · source path · **PNG v1** (depth 8 · gray/RGB/RGBA · no Adam7) — non-PNG fails `-003` with the honest hint (produce PNG upstream via `image_generate format: png`) · read rides `permits.fs.read` · decoded-pixel budget gated from the header BEFORE any decompression (`-005`) |
| `out` | REQUIRED · artifact path · extension must match the pipeline (`.png` · `.txt`/`.ans` for ascii text/ansi emits) · write rides `permits.fs.write` |
| `ops` | REQUIRED · 1..=32 ordered single-key maps over the closed v1 vocabulary: `resize {width,height,filter}` · `crop {x,y,width,height}` · `levels {brightness,contrast}` · `grayscale` · `palette_map {palette}` · `dither {mode: bayer2\|bayer4\|bayer8\|blue_noise\|ign\|floyd_steinberg\|atkinson\|jjn, palette}` · `duotone {dark,light}` · `pixelate {block}` · `halftone {cell, angle: 0\|15\|45\|75}` · `grain {intensity}` · `vignette {strength}` · `chromatic_aberration {shift}` · `scanlines {strength,period}` · `glitch {line_shift,channel_shift,blocks}` · `ascii {cols, emit: png\|text\|ansi}` (ascii MUST be last — it changes the artifact type). Branching/fan-out is the WORKFLOW's job (`with:`/`after:` edges · `for_each`) — `ops` is a linear pipeline by design · unknown op parameters are rejected (`-001` — no silent style lies) |
| `palette` (in ops) | preset (`bw` · `gray4` · `gameboy` · `cga` · `okabe_ito`) or inline list of `#rrggbb` / `[r,g,b]` (2..=256 colors) · nearest-color mapping is perceptual (Oklab distance) |
| `seed` | stochastic-op seed (`grain` · `glitch`) · default 0 · **the seed IS the style** — same seed, same bytes |

Per-op defaults + acceptance ranges (NORMATIVE — for a byte-deterministic
builtin the defaults ARE the wire contract; a second engine choosing other
defaults emits different bytes for the same YAML) ·

| Op | Defaults | Ranges |
|---|---|---|
| `resize` | `filter: auto` | width/height 1..=16384 (≥1 required) |
| `crop` | `x: 0` · `y: 0` | width/height ≥1 · rect inside image |
| `levels` | `brightness: 0` · `contrast: 0` | brightness −255..=255 · contrast −128..=128 |
| `dither` | `mode: floyd_steinberg` · `palette: bw` | palette 2..=256 colors |
| `palette_map` | `palette: bw` | palette 2..=256 colors |
| `pixelate` | — | block 2..=256 |
| `halftone` | `cell: 8` · `angle: 45` | cell 3..=64 |
| `grain` | `intensity: 48` | 0..=128 |
| `vignette` | `strength: 160` | 0..=255 |
| `chromatic_aberration` | `shift: 4` | 1..=16 |
| `scanlines` | `strength: 96` · `period: 4` | strength 0..=255 · period 2..=64 |
| `glitch` | all 0 | line_shift ≤64 · channel_shift ≤16 · blocks ≤64 · ≥1 non-zero |
| `ascii` | `cols: 96` · `emit: png` | cols 2..=1024 |

Input caps (normative) · per-dimension ≤16384 · decoded pixels ≤2^26
(gated from the header BEFORE any decompression · `-005`).

Output · `{ input, input_sha256, path, sha256, size_bytes, width, height,
format, ops_applied, seed, skipped_existing }` — artifact bytes NEVER
ride outputs (the disk law, inherited verbatim). Text artifacts (ascii
`text`/`ansi` emits) report `width`/`height` `0` and `format` `txt`/`ans`.

Determinism contract (normative) · no wall-clock · no randomness beyond
the seeded stream · no float transcendentals · integer/fixed-point pixel
math · identical `(input, args)` MUST produce byte-identical artifacts
across platforms and releases within a stdlib major (the recipe carries
the stable contract tag `image_fx/v1`, never the engine build). An
engine that cannot honor this is not conformant (07-conformance §3).

Throws · `NIKA-BUILTIN-IMAGE_FX-001` invalid arguments (unknown op ·
out-of-range param · extension mismatch · `validation_error`) · `-002`
input read failed (`tool_error`) · `-003` unsupported input format
(non-PNG · exotic depth/interlace · `validation_error`) · `-004` decode
failed (structural corruption · CRC/Adler mismatch · `tool_error`) ·
`-005` decoded-pixel budget exceeded (`security_error` · never
transient) · `-006` artifact save failed (`tool_error`). Plus the
boundary `NIKA-SEC-004` (paths outside `permits.fs`).

---

### `nika:image_compose` · deterministic image composition (§Media graduate #5)

```yaml
invoke:
  tool: "nika:image_compose"
  args:
    inputs:                              # ordered · 1..=64 PNG paths (each read-gated)
      - out/fx/sunset-duotone.png
      - out/fx/sunset-gameboy.png
      - out/fx/harbour-duotone.png
      - out/fx/harbour-gameboy.png
    out: out/contact-sheet.png           # the artifact · .png (write-gated)
    layout: grid                         # grid (default) | row | column
    scale: fit                           # none (default) | fit | fill
    cell: { width: 256, height: 256 }    # fit · fill only · default: the largest input box
    gap: 6
    padding: 12
    background: "#10141c"
```

The §Media graduate #5 — several PNG images become ONE: a contact sheet
or grid, a side-by-side (`row`), a vertical stack (`column`). Like
`image_fx` it is pure pixel work: NO provider, NO network, NO clock, NO
keys, and **byte-identical output** for identical `(input bytes, args)` —
the artifact's sha256 joins the hash-chained trace, re-render IS the
tamper check, and the recipe (contract tag `image_compose/v1` · each
input's sha256 and size · the resolved layout) rides the artifact as a
PNG `nika` tEXt chunk. The recipe carries no timestamp and no path: the
same bytes composed from another folder are the same file. Identical
bytes already at `out:` = idempotent skip (`skipped_existing`).

| Arg | Contract |
|---|---|
| `inputs` | REQUIRED · an ordered list of 1..=64 source paths · each **PNG v1** (the `image_fx` input law: depth 8 · gray, gray+alpha, RGB or RGBA · no Adam7 — anything else `-003`) · each read rides `permits.fs.read` · placed row-major, `inputs[0]` first |
| `out` | REQUIRED · the artifact path · `.png` · the write rides `permits.fs.write` |
| `layout` | `grid` (default) · `row` (one row, left to right) · `column` (one column, top to bottom) |
| `columns` · `rows` | `grid` only (`-001` with `row` / `column`) · 1..=64 each · both absent: `columns` = ⌈√n⌉ and `rows` = ⌈n ÷ columns⌉ · one given: the other is ⌈n ÷ given⌉ · both given: `columns × rows` ≥ n (`-001` otherwise · trailing cells stay background) |
| `scale` | `none` (default · each image at its own size) · `fit` (scaled up or down, aspect kept, to the largest box inside its cell · letterboxed on `background`) · `fill` (scaled, aspect kept, to cover its cell, then center-cropped to it) |
| `cell` | `{ width, height }` · 1..=16384 each · `fit` / `fill` only (`-001` with `scale: none`) · default: the largest input box (the widest width × the tallest height) |
| `gap` · `padding` | pixels between cells · around the sheet · 0..=1024 each · default 0 |
| `background` | `#rrggbb` or `[r, g, b]` · default `#ffffff` · fills the canvas, the gaps, the letterboxes and the empty trailing cells |

Geometry (NORMATIVE — for a byte-deterministic builtin the arithmetic IS
the wire contract; `round(a ÷ b)` is `⌊(a + ⌊b ÷ 2⌋) ÷ b⌋`, never below 1) ·

- the placed size of a `w × h` input in a `cw × ch` cell: `none` → `w × h` ·
  `fit` → `round(w·ch ÷ h) × ch` when `w·ch ≤ h·cw`, else `cw × round(h·cw ÷ w)` ·
  `fill` → the cover box (`round(w·ch ÷ h) × ch` when `w·ch ≥ h·cw`, else
  `cw × round(h·cw ÷ w)`), cropped to `cw × ch` at `(⌊(sw − cw) ÷ 2⌋, ⌊(sh − ch) ÷ 2⌋)`;
- scaling is the `image_fx` `resize` op with `filter: auto` (linear light)
  to the placed box — the same bytes that op produces;
- tracks: with `fit` / `fill` every column is `cw` wide and every row `ch`
  high; with `none` a column is as wide as its widest image and a row as
  high as its tallest;
- each image is centered in its cell at `(⌊(track_w − pw) ÷ 2⌋, ⌊(track_h − ph) ÷ 2⌋)`;
- the canvas is `2·padding + Σ column widths + gap·(columns − 1)` by
  `2·padding + Σ row heights + gap·(rows − 1)`;
- an input's alpha is composited over `background` BEFORE any scaling,
  per channel `⌊(c·a + bg·(255 − a) + 127) ÷ 255⌋` in sRGB integers · the
  artifact is RGB8 (PNG color type 2).

Caps (normative · `-005`) · each input ≤ 16384 per side · the SUM of the
inputs' pixels ≤ 2^26 · each `fit` / `fill` scaled box (the placed size
above, before the `fill` crop) ≤ 16384 per side and ≤ 2^26 pixels · the
canvas ≤ 16384 per side and ≤ 2^26 pixels — all judged from the PNG
headers and the args BEFORE any decompression or canvas allocation. An
input carries exactly one IHDR, its first chunk (PNG-3): the size the caps
judged is the size decoded, and a second IHDR is `-004`. The input count
(1..=64) is an argument, `-001`.

Output · `{ path, sha256, size_bytes, width, height, format, layout,
columns, rows, scale, inputs: [{ path, sha256, width, height }],
skipped_existing }` — artifact bytes NEVER ride outputs (the disk law).

**Authority.** The tool grant, `permits.fs.read` for EVERY input and
`permits.fs.write` for `out:`, judged before anything runs in the forms
[10 §The values check can judge](../spec/10-authority.md#the-values-check-can-judge-normative)
gives: an input as a read when it is a literal or a whole bare const string,
and `out:` as a write in all three forms, a whole `${{ item }}` over a known
`for_each` collection included. A missing read grant is a check-time
`NIKA-SEC-004`, never a surprise at run, and a read grant an input uses is a
use, never `declared-but-unused` advice. Any other list, element or `out:`,
an input written `${{ item }}` included, defers to the run's boundary
(`NIKA-SEC-004` there).

Determinism contract (normative) · no wall-clock · no randomness ·
integer/fixed-point pixel math · identical `(input bytes, args)` MUST
produce byte-identical artifacts across platforms and releases within a
stdlib major (the recipe carries the stable contract tag
`image_compose/v1`, never the engine build). An engine that cannot honor
this is not conformant (07-conformance §3). Labels and JPEG input are not
part of v1.

Throws · `NIKA-BUILTIN-IMAGE_COMPOSE-001` invalid arguments (unknown key ·
out-of-range value · `columns`/`rows` outside `grid` · `cell` with
`scale: none` · a grid smaller than the list · `out:` not `.png` ·
`validation_error`) · `-002` an input read failed (`tool_error` · the
message names the index) · `-003` unsupported input format (non-PNG ·
palette · exotic depth/interlace · `validation_error`) · `-004` decode
failed (structural corruption · CRC/Adler mismatch · `tool_error`) ·
`-005` a cap exceeded (`security_error` · never transient) · `-006`
artifact save failed (`tool_error`) — `image_fx`'s ladder, code for code.
Plus the boundary `NIKA-SEC-004` (paths outside `permits.fs`).

---

### `nika:tts_generate` · provider-backed speech synthesis (§Audio)

```yaml
narrate:
    invoke:
      tool: "nika:tts_generate"
      args:
        provider: local              # sovereign first — or system · openai · elevenlabs · mock
        text: "Bienvenue — the launch is live."
        voice: "alloy"
        output_dir: "./assets/audio"
```

Teaching shape · [`17-tts-self`](../examples/17-tts-self.nika)
(`provider: mock` · a real WAV · offline). Real speech with no key and no
network · `provider: system` (the host's own synthesizer, below).

The image family's contract, applied to audio: ONE audio file lands under
`output_dir:` (permit-gated per final path BEFORE I/O · atomic write ·
content-hash-named `{stem}-{provider}-{model}-{sha8}.{ext}` so identical
re-runs are idempotent), the output carries `{ provider, model, voice,
created_at, endpoint_host, audio: { path, filename, format, mime_type,
size_bytes, sha256, duration_ms }, cost_usd, warnings, manifest_path,
output_dir }` (plus `cost_basis` and `cost_as_of` beside a non-null
`cost_usd`, as `image_generate` · `catalog_rate_x_characters`: the
engine's dated catalog rate per character × the characters the request
sent, the text as trimmed · a provider's own exact report stays
`provider_reported`; plus `cost_unpriced` when the engine knows why
`cost_usd` is null · `system`) — **audio bytes NEVER ride outputs**, and a
sidecar provenance manifest (`manifest: true` default) echoes the resolved
request.

| Arg | Contract |
|---|---|
| `provider` | REQUIRED-or-inferred · closed: `local` (any OpenAI-speech-compatible self-hosted server — LocalAI · Kokoro-FastAPI · Speaches · openedai-speech · ONE wire: `POST {base}/v1/audio/speech` → raw bytes · base URL is ENGINE CONFIG `NIKA_TTS_LOCAL_URL`, default `http://localhost:8080`, never workflow data · never inferred) · `system` (the host's own speech synthesizer · keyless · offline · see below · never inferred) · `openai` · `elevenlabs` · `mock` (a REAL deterministic WAV · zero network/keys). Inference: `eleven*` → elevenlabs · `gpt-*`/`tts-*` → openai · `mock*` → mock. |
| `model` | per-provider default (reference engine 2026-07: `tts-1` local convention · `gpt-4o-mini-tts` · `eleven_multilingual_v2` · `mock-tts-1`) · `system` has no model choice: the model is the synthesizer's program name (`say` · `espeak-ng`), and any other `model:` is `-001` |
| `text` | REQUIRED · non-empty · ≤4096 chars (the strictest documented wire cap, held portably — fan longer scripts out with `for_each`) |
| `voice` | provider voice id · defaults: `alloy` (openai/local) · Rachel's public id (elevenlabs — ids are path components, so engines MUST restrict them to the id alphabet) · `sine` (mock) · `default` (system · the host's default voice) — a `system` voice is a host voice name (letters, digits, space and `( ) - _ . + '` · ≤ 64 chars · never a leading `-`); a name the host does not have fails the call, never falls back to the default voice |
| `format` | `mp3 \| wav \| auto` (default auto = provider-native) — the saved EXTENSION follows the sniffed bytes (magic authority), never the ask; a lossy fold is a `format_mismatch:` warning · `system` renders WAV |
| `speed` | 0.25–4.0 (openai/local native · `system`: words per minute = round(175 × speed), 175 being both synthesizers' default rate) — warned-dropped (`speed_unsupported:`) where the wire has no knob |
| `output_dir` · `filename_prefix` · `metadata` · `manifest` | as `image_generate` (stem falls back to `metadata.page_slug`, then `speech`) |
| `timeout_ms` | default 120000 · local 300000 (CPU synthesis) · max 600000 |

**Validation (engine MUST)** · the payload is sniffed (WAV `RIFF…WAVE` ·
MP3 `ID3`/frame-sync) — a non-audio payload is a hard `-007`; WAV
`duration_ms` is exact header math over the bytes actually PRESENT: a
`data` chunk declaring more than the payload carries (a streamed WAV's
`0xFFFFFFFF` placeholder size) counts only the bytes present, so a
streamed narration never reports a 24-hour duration. MP3 duration is
honestly `null` (never a guess). Empty payloads are `-004`.

**The `system` provider (keyless · offline · engine-run).** The engine
starts the host's own synthesizer ITSELF, as part of the builtin: macOS
`/usr/bin/say` (16-bit PCM WAV · 22050 Hz · written to an engine scratch
file, never a workflow path), Linux `espeak-ng --stdout` found in an
absolute directory of the engine's `PATH` (never a relative entry). The
text rides the program's standard input, never its argument vector, and is
spoken as TEXT, never synthesizer markup: both programs read `[[` as the
start of markup (`say`'s embedded commands such as `[[volm 0]]` ·
`espeak-ng`'s phonemes), so the engine breaks every `[[` with a space
before the text reaches them. The audio is capped at 64 MiB (`-003` ·
never transient · measured before it is read). It is never the
workflow's `exec:`: no `permits.exec` is required or consulted, the program is fixed by the engine (never
workflow data), and the audio still lands under `output_dir:` through
`permits.fs.write` like every provider. A static checker names the
program the call will start; the journal records the start as the
builtin's own effect (a `permit_checked` frame · `plane: builtin` · spec
17), never as an `exec:` decision. On any other operating system, or
when the program is absent, the call fails `-002` naming what is missing
— never a silent fallback to another provider. A non-zero exit is `-003`
(never transient · the synthesizer's message is carried). Cost · local
compute is unpriced, never free: `cost_usd` is `null`, the output names
the reason (`cost_unpriced: local_model`), and the run reports the task
unpriced on its journal frame the same way · never a priced `0`.

**Security (engine MUST)** · endpoints are engine-fixed constants (the
`local` base URL is engine config at the composition root — the same
sanction as `image_generate` and `infer:`) · keys are engine-configured
(`OPENAI_API_KEY` · `ELEVENLABS_API_KEY` · `NIKA_TTS_LOCAL_API_KEY` or
the `NIKA_`-prefixed forms), never workflow args, never logged · a
verbose local server reflecting the Bearer into an error body MUST be
scrubbed (the image family's rule).

Throws · `NIKA-BUILTIN-TTS_GENERATE-001` invalid arguments
(`validation_error`) · `-002` provider unavailable (a missing key · an
unwired plane · no system synthesizer on this host · `validation_error`) ·
`-003` request failed (`network_error` · `transient: true` for
5xx/408/429 + timeout/connection) · `-004` empty audio (`tool_error`) ·
`-005` content policy (`security_error` · never transient) · `-006` save
failed (`tool_error`) · `-007` payload validation (`tool_error`) — the
image twin's category ladder, code for code.

## What jq subsumes (cut from v0.1)

These 13 former builtins are **expressible in `nika:jq`** (jaq-verified) · cut to
keep ONE data language (« no two ways to transform data »). Canonical recipes ·

| Former builtin | jq recipe |
|---|---|
| `nika:map` | `map(EXPR)` |
| `nika:filter` | `map(select(EXPR))` |
| `nika:group_by` | `group_by(.key)` |
| `nika:aggregate` | `map(.val) \| add` |
| `nika:enrich` | `. + { fetched_at: $now }` |
| `nika:chunk` | `[range(0; length; N) as $i \| .[$i:$i+N]]` |
| `nika:flatten` (object dot-path) | `[leaf_paths as $p \| {($p\|join(".")): getpath($p)}] \| add` |
| `nika:unflatten` | `reduce to_entries[] as $e (.; setpath($e.key/"."; $e.value))` |
| `nika:inject` (template) | `"Hello \(.name), age \(.age)"` (string interpolation) |
| `nika:base64_encode` / `_decode` | `@base64` / `@base64d` |
| `nika:json_to_csv` | `nika:convert to: csv` (NOT jq — the embedded jaq has no `@csv` filter) |
| `nika:json_merge` (recursive `*`) | `.[0] * .[1]` on a `[base, overlay]` input (jaq `obj_merge` · source-verified 2026-05-27) |

Also cut · `nika:task_status` (use `${{ tasks.X.status }}`) · `nika:orchestrate`
(use `for_each` for bounded fan-out · a sub-workflow call is the `invoke:
workflow:` tagged union per `14-composition.md` · never a builtin) ·
`nika:locale_lookup` (niche i18n → stdlib-extended).

---

## Media builtins · the REST stays DEFERRED (stdlib v0.x)

`image_generate` graduated 2026-07-05 · `tts_generate` same arc ·
`image_fx` graduated 2026-07-09 (the image *editing* row · §Media #3) ·
`chart` graduated 2026-07-09 (above · §Media #4) · `image_compose`
graduated 2026-10-26 (§Media #5 · the composition a workflow otherwise
borrowed from `exec`). The remaining media class
(pdf_extract · svg_render · phash · provenance ·
…) is NOT enumerated in v0.1 (feature-flag in the reference engine · MAY
graduate builtin-by-builtin per the 3-razor admission test). Deliberate
« less but better » (Rams 10).

---

## Cross-builtin invariants

A v0.1-compliant builtin · takes a single `args` object · returns a
JSON-serializable value · reports errors as typed `NIKA-BUILTIN-<NAME>-NNN` codes (4-segment · per-builtin sub-namespace · [05](../spec/05-errors.md)) ·
honors task-level `timeout` · respects engine security policies.

---

## Forward-compat

New builtins MAY enter stdlib v0.x. Builtin removal is never allowed within a
stdlib v0.x lifetime (removal requires a new stdlib major). The v0.1 → 22
consolidation (42 → 26 → 22 · then +`compose` → 23 · then +`image_generate`
→ 24 · the additive §Media graduation path) happened **pre-public** (0
external users · before the forever-clock).

---

🦋 *<!-- canon:builtins -->30<!-- /canon --> builtins canonical · jq = the data language · 5-layer Rams symmetry (fetch+extract · jq · convert · wait · inspect) · assets land on disk, never inline · clear forever.*
