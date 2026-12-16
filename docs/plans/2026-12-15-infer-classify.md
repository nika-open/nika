# `infer:` + `classify:` — where each piece lives

Design note for the engine side of spec 02 §Classification (nika-spec 3202c03e ·
issue #2370). It states where the runtime decision provider lives so the layering of
`docs/architecture/crate-layer-registry.md` holds, and where a model's interface comes from.

## The problem

The engine already speaks the TypeSafe System One wire form, for the compile-time decision
seat: `nika-compile-seats::decide::system_one` (L4) writes the request body and reads its reply;
`nika-cli-host-typesafe` (L4) owns the one transport. A runtime `infer:` is executed by
`nika-verb-infer` (L2) through the provider registry of `nika-providers` (L1.5). An L2 or L1.5
crate cannot depend on an L4 crate, so the runtime cannot reach the wire form where it sits.

## Decision

| Piece | Crate (layer) | Why there |
|---|---|---|
| A model's interface, `generative` or `decision` | `nika-catalog` (L0) | The catalog already carries the model rows and their rates; `nika-check` (L0) and the verb both read it |
| The choice a decision model is asked | `nika-kernel-ai` (L0.5): `ResponseFormat::Choice(ChoiceFormat)` | An additive variant of a `#[non_exhaustive]` request enum; the answer comes back as the response's JSON text, so `InferResponse` is unchanged |
| The transport-free System One form | `nika-providers::system_one` (L1.5) | Moved down from `nika-compile-seats`: the refusal by closed reason, the usage and the reading of one answer; the compile seat re-exports them at their historical paths and reads its answers through them |
| The `typesafe` provider | `nika-providers` (L1.5): `WireFormat::SystemOne`, `wire/system_one.rs` | One more wire family riding the kernel http seam like the others, so a test lends a stub transport and no byte leaves |
| `mock/decision` | `nika-providers` mock wire | The decision model every engine knows, answering `ResponseFormat::Choice` offline |
| The classification law at run | `nika-verb-infer` (L2) | Picks the lane by the model's interface, judges rendered options, validates the answer and the floor |
| Rendering, the trace frame | `nika-runtime` (L3), `nika-event` (L0) | Where the other `infer:` fields render and the additive frames are written |
| Parse, check, explain | `nika-schema`, `nika-check`, `nika-error` (L0) | Where every other `infer:` field is judged |

What moves is small and has no dependency of its own: `Refusal`, `refusal()`, `Usage` and the
reading of one answer by id. The batch composition (the state questions share, binding replies
by id, halving after a capacity refusal) stays in `nika-compile-seats`: it is the compiler's way
of asking many questions at once, and a runtime task asks one. `nika-cli-host-typesafe` keeps
its client and its `TYPESAFE_API_KEY` reading for the compile seat; the runtime provider reads
the same variable through the registry's key ladder, and neither prints it.

## A model's interface

`[[providers.models]]` rows of `llm-providers.toml` gain an optional `interface` key (schema
`nika/llm-providers@1.3`), `generative` or `decision`, absent meaning `generative`.
`nika_catalog::model_interface("<provider>/<name>")` answers in this order:

1. a row whose id or wire is the name: its interface;
2. a model the catalog does not list, under a provider whose listed rows all share one
   interface: that interface (`typesafe/jev-1.15.0` is a decision model);
3. anything else: `generative` (`mock` lists `echo` and `decision`, so `mock/other` is
   generative).

The rows: `typesafe` with `jev-1.14.0` and `jev-1.13.0` (decision, a 64k-token request limit,
input $0.042 per million tokens, output free) and `mock/decision`.

## How each interface is asked

- A **decision model** gets `ResponseFormat::Choice` with the task's options in code-point
  order and whether `none` is offered. The System One wire sends one choice question: the
  instructions are `system:` when set, else a fixed sentence asking which option fits the input;
  the state is `{ "input": <prompt> }`; the criteria are the task's options, then `none` with
  the criterion « none of the other options fits » (the API has no « none » of its own). Its
  reported numbers fill `probabilities` and `confidence`; a number it does not report stays
  `null`.
- A **generative model** gets the closed JSON Schema of spec 02 through the lane `schema:` uses,
  and the criteria in the user message after the prompt, one line per offered key
  (`- <key>: <criterion>`). It answers `choice` alone; both numbers are `null`.

## Out of scope here

The batch exchange stays the compile seat's. No vendor option (the long-context mode) becomes a
workflow key.
