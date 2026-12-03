# Seats and images

Read this reference for the matching task; return to [the skill](../SKILL.md) for scope and completion.

## Two ways to reach a model

By default the engine runs its own loop over an API or a local model:
`model: <provider>/<name>` and a key or a local server. `run.access` declares
another route for the whole run (spec 01 §run):

| Key | Values | Meaning |
|---|---|---|
| `run.access.via` | a kebab-case id | an agent application (`codex`, `claude-code`; `nika run --help` lists the seats under `--access`) or an API provider id (`openai`) |
| `run.access.protocol` | `acp` or `api` | `acp`: an Agent Client Protocol session with the application · `api`: the route's inference API |
| `run.access.fallback` | `none` | the only value, and the meaning of an omitted `fallback`: no other route, protocol or model replaces the declared one |

- Every value is a literal. One route serves every `infer:` and `agent:` task
  of the run; there is no task-level `access:`. A `--access` or `--model` on the
  command line that contradicts the file is refused, never preferred.
- Use `agent:` tasks on a seat. An ACP seat is not thereby fit for `infer:`
  (spec 02 §Subscription harness access).
- A seat is unpriced: its budget is the subscription's quota, never 0 USD.
  Check reports the task as unpriced; keep `max_tokens_total`.
- A seat runs its own loop. `max_turns` is sent to the `claude-code` seat as
  its session's turn limit and is refused on every other seat; `temperature` is
  refused on every seat. Check names such a task as a blocker and the run
  refuses it before anything is sent (`NIKA-465`): drop the field there.
- A seat widens effects. On a seat the application runs its own tools, and
  `permits:` does not bound what its mode lets it do without asking: check
  prints a `[harness]` hint naming them, and `nika explain harness` teaches
  the whole contract. Adding a seat route is therefore an effect-widening
  change: propose it in one line, never add it in silence.

## Seat images: `agent.images`

An `agent:` task on a seat can keep the images the application draws during
its turn (spec 02 §Harness images). This file is the specification's banner
example inside a complete envelope:

```yaml
nika: release-banner
inputs:
  product: { type: string, required: true }
run:
  access:
    via: codex
    protocol: acp
permits:
  tools: ["nika:image_fx"]
  fs:
    read: ["./out/release/**"]
    write: ["./out/release/**"]
tasks:
  banner:
    agent:
      prompt: "Draw a 16:9 release banner for ${{ inputs.product }}, no text"
      max_tokens_total: 20000
      images:
        save: "./out/release/banner.png"
  halftone:
    with:
      banner: ${{ tasks.banner.output.images[0].path }}
    invoke:
      tool: "nika:image_fx"
      args: { input: "${{ with.banner }}", out: "./out/release/banner-halftone.png", ops: [{ halftone: {} }] }
outputs:
  banner: ${{ tasks.banner.output.images }}
  note: ${{ tasks.banner.output.message }}
```

- **The value.** With `images:` set, `.output` is `{ message, images }`.
  `message` is what `.output` would be without it (the final message, or the
  object matching `schema:`). Each image is
  `{ index, path, sha256, size_bytes, mime_type, width, height }`, in delivery
  order; `path` is `null` without `save:`.
- **This session's bytes only.** An image counts when its bytes arrived on
  this task's own session. A path the application reports (its shared
  generated-images folder) is never opened, listed or saved.
- **The `-n` naming and the four-image limit.** The first image lands at the
  `save:` path, image *n* (2 to 4) at the path with `-n` before the extension
  (`banner.png`, `banner-2.png` … `banner-4.png`). A fifth image fails the task
  before any file is written.
- **The permits judgment.** Every one of the four paths is judged against
  `permits.fs.write` before any byte is written. An exact-file grant holds the
  first image only: check refuses it `NIKA-SEC-004`, naming `banner-2.png`.
  Grant the folder, or the four names `nika check --infer-permits` derives.
  With no `permits:` block a save of any form is `NIKA-AUTH-006`; under
  `permits: {}` it is `NIKA-SEC-004` (conformance `authority/050`, `051`,
  `055`, `056`).
- **Nothing received.** A task whose session delivered no image bytes fails
  `NIKA-AGENT-007`: the declared file is never left missing behind a success.
- **The next step reads the file.** A builtin that opens the saved image
  (`nika:image_fx`, `nika:image_compose`, `infer.vision`) needs its folder in
  `fs.read` too. Measured on 0.125.0: without that grant check stays clean,
  its drift hint even proposes to drop the read entry, and the run fails the
  fx step `NIKA-SEC-004`.

## `nika:image_generate` or seat images

| | `nika:image_generate` | `agent.images` on a seat |
|---|---|---|
| Who draws | a provider (`openai`, `gemini`, `xai`), a `local` server, or `mock` | the agent application's own image tool, during its turn |
| Control | `size`, `aspect_ratio`, `n` up to 10, `quality`, `format`, `mode: edit` with source images and a mask | the prompt; at most four saved images |
| Output | `.output.images[n].path`, a provenance manifest | `.output.images[n].path` with `save:` |
| Rehearsal | `provider: mock` writes a real PNG with no network | none under mock (below) |
| Reach for it when | the job needs exact sizes, variants, an edit of a given picture, or a run without a seat | the person already works in that application, or the image belongs to a larger agent turn (draw after reading the repository) |

Both expose `images[n].path`, so the steps after them do not change when the
source does. Choosing a seat is still the effect-widening change above.

### Which seat draws fastest

Measured on 3 December 2026 on `nika 0.126.1 (de53dacf1)`:

| Seat | Who draws | Model for the agent turn | One image (task time) | What comes back |
|---|---|---|---|---|
| `codex` | Codex's image tool (`gpt-image-2`) | `openai/gpt-6-luna`, effort `low` | 23 s to 34 s, four of four delivered | PNG bytes on the session, so `images.save` works |
| `antigravity` | the `image-generator` subagent, which calls `generate_image` | `gemini/gemini-4-hydrogen`, effort `low` | 42 s to 209 s over nine renders on `gemini-4-neon` | a JPEG path only (next section) |
| `claude-code` | nobody: Claude Code has no raster image tool | | | |

The agent turn around the render is overhead. Give it the fastest model the
seat offers, effort `low`, and a prompt that asks for exactly one tool call
and a one-sentence reply.

- **Model names.** `nika check` does not list a seat's models. The seat names
  them in its `session/new` answer, and the trace's `access_selection` records
  the one it confirmed. On Antigravity, a one-word turn took 4.5 s to 5.4 s on
  `gemini-4-hydrogen` and 11 s to 25 s on `gemini-4-neon`. A draw refused on
  quota took 14 s to 17 s on hydrogen and 38 s on neon.
- **Codex size.** Codex picks the size: 1536×1024 by default, and 1254×1254
  when the prompt asks for a square.
- **Two at once.** Two Codex images under `for_each` with `max_parallel: 2`
  took 65 s, against 23 s to 34 s for one alone. Both sessions ran at once,
  and the second image still did not come sooner. Running two in parallel
  saved no time in that run.

## What runs under `--model mock/echo`, and what needs the seat

Measured on 0.125.0 with `nika check` only (no run, no seat session; check
probes the seat's login command, it does not open a session):

- A file declaring `run.access: { via: codex, protocol: acp }` with
  `agent.images.save` passes check: exit 0, `clean`, `native_strict_clean`,
  `run ready ok` where the seat answered its login. The same holds for
  `via: claude-code`.
- `nika check --model mock/echo` on that file: exit 0 and `clean: true`, but
  `access ready` and `run_ready` are false: « model `mock/echo` is the
  isolated rehearsal backend and cannot run through a harness seat … (refusal,
  never a live substitute) ». Check therefore predicts that a mock run of a
  seat workflow is refused before inference.
- `nika check --access mock` on it: refused, « contradicts the workflow's
  `run.access.via: codex` … an explicit selection is never silently
  replaced ».
- `agent.images` with no seat (`model: mock/echo`, no `run.access`): exit 0,
  `clean: true`, `run_ready: false`: « no seat serves it here (the run refuses
  it) ».

Read `run_ready` in `nika check --json` (or the `layers` line), not only the
exit code: these refusals keep exit 0. A seat workflow has no mock rehearsal.
Rehearse around it: put the steps after the image in a workflow that takes the
image path as an input, and feed it an image from `nika:image_generate` with
`provider: mock` or a committed PNG. Everything else under `--model mock/echo`
stays real: tools, writes and fetches.

## Antigravity: the image comes back as a path

The `antigravity` seat (after v0.126.1: check that `nika run --help` lists it
among the seats) draws with Antigravity's own `image-generator` subagent. Its
ACP session carries no image bytes, so `agent.images` receives nothing and a
`save:` fails `NIKA-AGENT-007`. Measured on Antigravity CLI 1.5.22, nine live
renders, 3 December 2026:

- **Where the file lands.** `~/.gemini/antigravity-cli/brain/<session id>/`
  as `<name>_<epoch ms>.jpg`. The folder is the ACP session id, the parent
  session's even when the subagent drew. The bytes are JPEG whatever the
  prompt asks (nine of nine): 1024×1024 for 1:1, 1376×768 for 16:9,
  1200×896 for 4:3, 896×1200 for 3:4. The image builtins read PNG only, so
  `nika:image_fx` and `nika:image_compose` refuse a render
  (`NIKA-BUILTIN-IMAGE_FX-003`).
- **Model and effort.** `model: gemini/gemini-4-neon` and
  `run.reasoning.effort: low` are confirmed by the session. They govern the
  agent you prompt, not the `image-generator` subagent, which runs its own
  model.
- **Time.** 42 s to 209 s per `draw`, median 62 s; about 20 s of it is the
  two agent turns around the render. The render alone took from 11 s to
  168 s, and two concurrent sessions did not run faster than one.
- **Capacity errors.** `generate_image` answered `HTTP 503 … No capacity
  available` on 3 of 9 calls. The subagent never retries one, and the turn
  still ends `end_turn` with tokens counted, so the seat's no-token rule does
  not catch it: without a `schema:` the notice becomes the task's output.
- **Quota.** The image model has its own quota, which `agy usage` does not
  show. Once spent, `generate_image` answers `HTTP 429 RESOURCE_EXHAUSTED …
  Your quota will reset after 4h21m` (measured after about a dozen renders in
  one afternoon): retrying it in the session only burns minutes.
- **Retry.** A turn the seat did not run fails `NIKA-INFER-001` with
  `retry_offered: false`: a plain `retry:` does not replay it, and
  `retry.on_codes` must name it. A reply that still misses the `schema:` after
  its one repair prompt fails `NIKA-INFER-002`.

The recipe that delivered every render: the agent retries a capacity error
inside its session and returns the path or the generator's error under a
`schema:`; Nika refuses a file older than the run, then copies the bytes
itself. Permits take no `~` (measured `NIKA-SEC-004`), so write the home
folder out; replace `/Users/you`.

```yaml
nika: antigravity-image
inputs:
  prompt: { type: string, required: true }
model: gemini/gemini-4-neon
run:
  access: { via: antigravity, protocol: acp }
  reasoning: { effort: low }
permits:
  tools: ["nika:assert", "nika:date", "nika:jq", "nika:read", "nika:write"]
  fs:
    read: ["/Users/you/.gemini/antigravity-cli/brain/**"]
    write: ["./out/**"]
tasks:
  epoch:
    invoke: { tool: "nika:date", args: { op: now } }
  start:
    with: { now: "${{ tasks.epoch.output }}" }
    invoke: { tool: "nika:date", args: { op: format, input: "${{ with.now }}", format: "%s" } }
  draw:
    retry:
      max_attempts: 3
      backoff_strategy: exponential
      backoff_ms: 15000
      jitter: true
      on_codes: [NIKA-INFER-001, NIKA-INFER-002]
    agent:
      prompt: |
        Generate exactly one image with your image-generator subagent: ${{ inputs.prompt }}
        If the generator reports a capacity, overload or 503 error, wait about
        10 seconds and call it again: at most 3 generator calls in total.
        Stop at once on a quota or 429 error, and at any other error.
        Do not copy, convert or move the file, and run no command.
        Report only a path the image generator gave you in this turn.
        Final reply, one JSON object: {"image_path": "<absolute path>"} when an
        image was saved, {"error": "<the generator's last error>"} otherwise.
      max_tokens_total: 150000
      schema:
        oneOf:
          - type: object
            additionalProperties: false
            required: [image_path]
            properties:
              image_path:
                type: string
                pattern: "^/Users/you/\\.gemini/antigravity-cli/brain/[0-9a-f-]+/[A-Za-z0-9._-]+_[0-9]{13}\\.(jpg|jpeg|png|webp)$"
          - type: object
            additionalProperties: false
            required: [error]
            properties:
              error: { type: string, minLength: 1 }
  outcome:
    with: { d: "${{ tasks.draw.output }}", s: "${{ tasks.start.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { d: "${{ with.d }}", s: "${{ with.s }}" }
        expression: >-
          (.s | tonumber) as $start | .d as $d
          | if ($d | has("image_path")) then
              {ok: true, error: "", path: $d.image_path,
               fresh: (($d.image_path | capture("_(?<ms>[0-9]{13})\\.").ms | tonumber / 1000) >= $start - 5)}
            else {ok: false, error: $d.error, path: "", fresh: false} end
  delivered:
    with: { o: "${{ tasks.outcome.output }}" }
    invoke:
      tool: "nika:assert"
      args: { condition: "${{ with.o.ok && with.o.fresh }}", message: "no fresh image: ${{ with.o.error }}" }
  source:
    after: { delivered: success }
    with: { o: "${{ tasks.outcome.output }}" }
    invoke: { tool: "nika:read", args: { path: "${{ with.o.path }}", binary: true } }
  save:
    with: { src: "${{ tasks.source.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./out/image.jpg", content: "${{ with.src }}", create_dirs: true, overwrite: true }
outputs:
  image: ${{ tasks.save.output }}
```

- `nika:read` with `binary: true` returns `{bytes_base64, len}`, and
  `nika:write` decodes that value back to bytes. `nika:hash` does not: it
  hashes the JSON or the base64 text, never the file's bytes, so compare two
  copies by the hash of their base64 and do not call it the file's sha256.
- The filename check is what ties the path to this run: the brain folder holds
  every earlier session's renders, and the `fs.read` grant admits all of them.
- A refusal by the generator fails `delivered` at once with Antigravity's
  words; only `NIKA-INFER-001` and `NIKA-INFER-002` open a new session.
  Measured on an exhausted quota: the run failed `delivered` with the 429
  text verbatim and wrote no file.
- No mock rehearsal: rehearse the steps after `draw` on a committed JPEG.
