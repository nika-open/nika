# Seats and images

Read this reference for the matching task; return to [the skill](../SKILL.md) for scope and completion.

## Two ways to reach a model

By default the engine runs its own loop over an API or a local model:
`model: <provider>/<name>` and a key or a local server. `run.access` declares
another route for every model task of the run, and a task may declare its own
beside its `model:` (spec 01 §run):

| Key | Values | Meaning |
|---|---|---|
| `run.access.via` | a kebab-case id | an agent application (`codex`, `claude-code`; `nika run --help` lists the seats under `--access`) or an API provider id (`openai`) |
| `run.access.protocol` | `acp` or `api` | `acp`: an Agent Client Protocol session with the application · `api`: the route's inference API |
| `run.access.fallback` | `none`, or a list of 1 to 4 alternatives | `none` (also an omitted `fallback`): no other route, protocol or model replaces the declared one · a list: the routes that take its place, in order, only when the route before served nothing |

- A `fallback:` list names whole routes, each `{ via, protocol, service_tier,
  profile, model, reasoning }` with literal values, all of the selection's
  protocol (a list needs `via:` and `protocol:` beside it): an API never
  stands in for a seat, nor the reverse. An alternative's `model:` defaults to
  the task's, its `reasoning:` to no effort. The next route runs only when the
  one before served nothing (at launch: no adapter or sign-in, an unknown route
  id, or a protocol, profile, model, tier or effort the route does not offer;
  a session that refused the selection before its prompt; an API's first
  request refused as
  a billing refusal, a spent quota, a rate limit, a refused key or an unserved
  model), never
  after a timeout, a lost session or any output, so the same work is never
  paid twice. `nika check` judges each alternative as the selection, and the
  task's terminal frame records `routes_tried`:

  ```yaml
  run:
    access:
      via: codex
      protocol: acp
      fallback:
        - { via: claude-code, protocol: acp, model: anthropic/claude-sonnet-4-6 }
  ```

- An `infer:` or `agent:` task takes `access:` and `reasoning:` beside its
  `model:`, in the same shapes. A task's `access:` replaces the run's whole (a
  key it leaves out is absent, never read from the run's), and a task with its
  own `access:` and no `reasoning:` asks for no effort. So one file can have a
  task on `codex` and another on `claude-code`:

  ```yaml
  run:
    access: { via: codex, protocol: acp }
  tasks:
    write:
      agent: { prompt: "Write the brief" }             # the run's route
    review:
      agent:
        prompt: "Review the brief"
        access: { via: claude-code, protocol: acp }    # this task's own
  ```

  The two keys go beside the `model:` of an `infer:` or `agent:`, never at the
  task's own level and never under `exec:` or `invoke:`.
- Every value is a literal, with one exception: `via:` may be exactly one
  `${{ inputs.<name> }}` whose input declares a closed choice of route ids and
  always has a value (`required: true`, or a `default:`), with `protocol:` or
  `profile:` in the same block. The caller picks among the routes the file
  names; check judges each of them. A `--access` or `--model` on the command
  line that contradicts a selection serving a task is refused, never preferred.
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
- **This session's images only.** An image counts when its bytes arrived on
  this task's own session or, on `antigravity`, when Nika read it from that
  session's own folder (below). A path the application reports (Codex's
  shared generated-images folder) is never opened, listed or saved.
- **The `-n` naming and the four-image limit.** The first image lands at the
  `save:` path, image *n* (2 to 4) at the path with `-n` before the extension
  (`banner.png`, `banner-2.png` … `banner-4.png`). A fifth image fails the task
  `NIKA-AGENT-007` before any file is written, on every seat. Without `save:`
  there is no such count.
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
| `antigravity` | the `image-generator` subagent, which calls `generate_image` | `gemini/gemini-4-hydrogen`, effort `low` | 42 s to 209 s over nine renders on `gemini-4-neon` | no bytes on the session: a JPEG in the session's folder, which Nika reads for `images.save` with a `.jpg` path (next section) |
| `claude-code` | nobody: Claude Code has no raster image tool | | | |

The agent turn around the render is overhead. Give it the fastest model the
seat offers, effort `low`, and a prompt that asks for exactly one tool call
and a one-sentence reply. On `antigravity`, a lean agent
([below](#a-lean-agent-on-antigravity)) calls `generate_image` itself with
no subagent: on 0.128.0 with Antigravity 1.5.32, 13 draws took 13 s to 25 s
each and read about 3,700 input tokens, where the default agent reads 72,000
to 96,000.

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

## Antigravity: Nika reads the image from the session's folder

The `antigravity` seat draws with Antigravity's own `image-generator`
subagent. Its ACP session carries no image bytes: Antigravity writes the file
in a folder that holds that session's files alone. For a task that declares
`images:`, Nika takes the image from there once the turn has ended (0.127.0
and later), so `agent.images.save` works with a `.jpg` path (spec 02 §Harness
images). A check that says a seat of this page « names neither an access class
nor a known agentic CLI » comes from an older binary, the first `nika` on
`PATH` for the editor's hook and the oracle: read `nika --version`, update it,
leave the file alone. Nika accepts a PNG, JPEG or WebP; measured on
Antigravity CLI 1.5.22, nine live renders, 3 December 2026:

- **Where the file lands.** `~/.gemini/antigravity-cli/brain/<session id>/`
  as `<name>_<epoch ms>.jpg`. The folder is the ACP session id, the parent
  session's even when the subagent drew. The bytes are JPEG whatever the
  prompt asks (nine of nine), so declare a `.jpg` path: a JPEG under `.png`
  fails `NIKA-INFER-006` before any write, and the bytes are never
  converted. Sizes: 1024×1024 for 1:1, 1376×768 for 16:9, 1200×896 for 4:3,
  896×1200 for 3:4. The image builtins read PNG only, so `nika:image_fx` and
  `nika:image_compose` refuse a render (`NIKA-BUILTIN-IMAGE_FX-003`).
- **Model and effort.** `model: gemini/gemini-4-neon` and
  `run.reasoning.effort: low` are confirmed by the session. They govern the
  agent you prompt, not the `image-generator` subagent, which runs its own
  model.
- **Time.** 42 s to 209 s per `draw`, median 62 s; about 20 s of it is the
  two agent turns around the render. The render alone took from 11 s to
  168 s, and two concurrent sessions did not run faster than one.
- **Tokens.** The seat reports the cached context it reads as input tokens,
  so a draw reports far more input than its prompt holds: the recipe's
  `max_tokens_total` is 200,000.
- **Capacity errors.** `generate_image` answered `HTTP 503 … No capacity
  available` on 3 of 9 calls. The subagent never retries one, and the turn
  still ends `end_turn` with tokens counted, so the seat's no-token rule does
  not catch it: no image is written, and a `save:` fails `NIKA-AGENT-007`.
- **Quota.** The image model has its own quota, which `agy usage` does not
  show. Once spent, `generate_image` answers `HTTP 429 RESOURCE_EXHAUSTED …
  Your quota will reset after 4h21m` (measured after about a dozen renders in
  one afternoon): retrying it in the session only burns minutes.
- **Retry.** A turn the seat did not run fails `NIKA-INFER-001` with
  `retry_offered: false`: a plain `retry:` does not replay it, and
  `retry.on_codes` must name it.

The recipe: the agent retries a capacity error inside its session, and Nika
reads the image from the session's folder after the turn and writes it at
the `save:` path. The folder read needs no `fs.read` grant and consults
none; the save writes inside `permits.fs.write`. Checked clean under
`--native-strict`.

```yaml
nika: antigravity-image
inputs:
  prompt: { type: string, required: true }
model: gemini/gemini-4-neon
run:
  access: { via: antigravity, protocol: acp }
  reasoning: { effort: low }
permits:
  fs:
    write: ["./out/**"]
tasks:
  draw:
    retry:
      max_attempts: 3
      backoff_strategy: exponential
      backoff_ms: 15000
      jitter: true
      on_codes: [NIKA-INFER-001]
    agent:
      prompt: |
        Generate exactly one image with your image-generator subagent: ${{ inputs.prompt }}
        If the generator reports a capacity, overload or 503 error, wait about
        10 seconds and call it again: at most 3 generator calls in total.
        Stop at once on a quota or 429 error, and at any other error.
        Do not copy, convert or move the file, and run no command.
        Reply in one sentence: the image you made, or the generator's last error.
      max_tokens_total: 200000
      images:
        save: "./out/image.jpg"
outputs:
  image: ${{ tasks.draw.output.images[0] }}
  note: ${{ tasks.draw.output.message }}
```

- Only a file new in the folder since just before the prompt, whole and at
  most 6 MiB, is an image. The read fails closed: a turn that did not run, a
  session id that is not one plain path component, a folder behind a
  symbolic link (a `.gemini` kept as a dotfiles link included) or one of
  more than 512 entries reads nothing, and a `save:` then fails
  `NIKA-AGENT-007` with the reason. The usage guide's « Images on the
  Antigravity seat » states the whole rule.
- Each attempt journals one `agent_image_folder_read` frame before its
  images: whether the folder was read or why not, and its counts.
- A refusal by the generator leaves no new file: the save fails
  `NIKA-AGENT-007` and nothing is written. Only `NIKA-INFER-001` opens a new
  session.
- No mock rehearsal: rehearse the steps after `draw` on a committed JPEG.

## A lean agent on Antigravity

`run.access.profile: <name>` runs an Antigravity custom agent in place of the
default one (`agy acp --agent <name>`), and it is the largest saving on this
seat. Antigravity reads the definition from the project's
`.agents/agents/<file>.md` and matches the `name:` of its header, not the
file name. Nika never writes one. Two header keys make the agent lean; they
are measured, not documented by Antigravity:

- `tools:` lists the only tools the agent may call: `[generate_image]` to
  draw, `[]` for text only.
- `excludeDefaultComponents: true` leaves the default agent's components out
  of the session.

Measured on 0.128.0 (input tokens per turn):

| Turn | Default agent | Lean agent |
|---|---|---|
| One draw | 72,000 to 96,000 (Antigravity 1.5.29, the same order on 1.5.24) | about 3,700 under `draw` (1.5.29; 13 draws on 1.5.32: 3,682 to 5,376) |
| Judging one image | | about 2,500 under `director` (1.5.29; 13 turns on 1.5.32: 2,497 to 2,541) |
| Writing prompts, no image | | about 1,350 under `director` (4 turns on 1.5.32) |

Not measured: either key alone.

The drawing agent, `.agents/agents/draw.md`:

```markdown
---
name: draw
description: Draws one image with generate_image and reports in one sentence.
tools: [generate_image]
excludeDefaultComponents: true
---
You draw images. For each request, call generate_image exactly once. Its prompt is the request's
image description copied character for character: every line, the same words, capitals and
punctuation, nothing reworded, shortened or put before it. After it, add the sentence "No text."
unless the description asks for writing in the image. Set the aspect ratio in the tool's own
aspect-ratio setting, not in the prompt.

If generate_image reports a capacity, overload or 503 error, call it again, at most 3 calls in
total. Stop at once on a quota or 429 error, or on any other error.

Your final reply is one short sentence: "Image generated." when an image was saved, or the
generator's last error, verbatim.
```

The text-only agent for prompt writing and judging, `.agents/agents/director.md`:

```markdown
---
name: director
description: Art director. Turns an image request into strong generation prompts and critiques renders. Never calls a tool.
tools: []
excludeDefaultComponents: true
---
You are a senior art director and prompt engineer for text-to-image models.

You do two jobs, and each request says which one:

- Rewrite an image request into prompts a generation model renders well: keep every concrete
  detail the person gave (subject, count, colours, words to show, setting), then add what the
  model needs and the request left open (composition and camera, light, palette, materials and
  texture, mood, rendering style). You never change the subject and never add text to the image
  unless the request asks for it.
- Critique one rendered image against its brief: look at the attached image itself, judge it
  honestly, and name concrete defects (missing or wrong elements, anatomy, artifacts, unwanted
  text, distortions) rather than general praise.

You never call a tool, never open, write or move a file, and never run a command. When the
request gives a JSON schema, your final message is one JSON value that satisfies it, with nothing
before or after it.
```

The draw workflow, with the folder read and the `.jpg` path of the recipe
above:

```yaml
nika: antigravity-lean-draw
inputs:
  prompt: { type: string, required: true }
model: gemini/gemini-4-hydrogen
run:
  access: { via: antigravity, protocol: acp, profile: draw }
  reasoning: { effort: low }
  clock: system
permits:
  fs:
    write: ["./out/**"]
tasks:
  draw:
    timeout: "3m"
    retry:
      max_attempts: 2
      backoff_ms: 5000
      on_codes: [NIKA-INFER-001]
    agent:
      prompt: ${{ inputs.prompt }}
      max_tokens_total: 60000
      images:
        save: "./out/image.jpg"
outputs:
  image: ${{ tasks.draw.output.images[0] }}
  note: ${{ tasks.draw.output.message }}
```

- One profile per workflow: `run.access` holds one. A run that drafts with
  `director` and draws with `draw` puts the draws in a child workflow.
- A wrong header fails silently. A misspelled `name:`, a key Antigravity does
  not read, or a file outside `.agents/agents/` runs the default agent and
  the run succeeds at twenty times the tokens; `nika check` hints only when
  the project defines no agent of that name. After the first run, read
  `tokens_in` on the task's `task_completed` frame in the trace.
- `max_tokens_total: 60000` leaves a lean draw room to spare. A draw under
  the default agent counts 72,000 to 96,000, which is why the default-agent
  recipe above keeps 200,000.
- `tools:` narrows what the agent asks for, never what Nika allows:
  `permits:` and the task's `tools:` still bound the session.
