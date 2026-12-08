# scripts/codex-seat/

The Codex seat's native `infer:` route (`codex exec`) runs with an empty-tools
profile: features disabled and configuration overridden before the turn
starts, and from codex-cli 0.174 the binary's own model catalog handed back
with its tool settings neutral. The profile is admitted only on the codex-cli
minors it was measured on. A newer minor is a new tool surface nobody
measured, so the seat refuses `infer:` on it before any prompt
(`crates/nika-harness/src/infer/tool_free.rs`).

This folder watches for that minor and measures it.

| File | Role |
|---|---|
| `minor-watch.sh` | Is the release npm tags `latest` a measured minor? Run daily by `.github/workflows/codex-seat-watch.yml`, which opens one issue per unmeasured minor. The issue carries the label `codex-seat-watch`, and the watch finds it by that label, open or closed: a minor is filed once, and closing its issue without admitting it is an answer the watch keeps. |
| `probe.py` | The offline measurement: what codex shows a model under the profile, and what its router answers to a tool call. |
| `../../crates/nika-harness/data/codex-tool-free-profile.json` | The profile both scripts read. A test in `tool_free.rs` pins it equal to the Rust constants. |

## When the watch opens an issue

Install the new codex-cli on a machine you control (`npm i -g @openai/codex@<version>`),
then take the steps in one new scratch folder:

```bash
OUT="$(mktemp -d)"
python3 -I scripts/codex-seat/probe.py --out "$OUT" features
python3 -I scripts/codex-seat/probe.py --out "$OUT" capture --label flags
python3 -I scripts/codex-seat/probe.py --out "$OUT" capture --catalog --label catalog
python3 -I scripts/codex-seat/probe.py --out "$OUT" router shell --catalog
python3 -I scripts/codex-seat/probe.py --out "$OUT" router exec-patch --catalog
```

No subscription and no model are used. A local stub plays the provider, the
proxy variables point at a listener that forwards nothing, and on macOS each
codex process runs under a sandbox that refuses every outbound connection
but to 127.0.0.1. Each receipt line ends with the attempts to leave it
caught. On codex-cli 0.174.0 the router leg's one attempt
(`CONNECT ab.chatgpt.com:443`) is caught there and forwarded nowhere.

What each step must show:

1. `features`: every disabled name is listed and reads `false`. A name codex
   no longer knows fails `--disable` outright: the profile must follow the
   rename. A name at the stage `removed` reading `true` does nothing, and the
   profile forgives only the ones measured (`removed_and_on` in
   `tool_free.rs`).
2. `capture`: the tools codex presents to the model. On 0.174.0 the flags
   alone left 8 (the code-mode `exec` and its nested tools, `wait` and a
   message tool) and `--catalog` left none. On 0.160 and 0.162 the flags
   alone left only the code-mode `exec`, which fails closed, and the inert
   `request_user_input_async`.
3. `router`: a tool call played as the model is answered « unsupported call »,
   and `file written by the call` reads `False`.

Then the subscription leg, by hand: `probe.py --out "$OUT" live --catalog`
prints the `codex exec` command and the prompt, and runs nothing. Running
that command yourself spends one turn of the signed-in account. It is
measured when the JSON stream holds no `command_execution` or `web_search`
item, no `error` item other than the code-mode notice of a flags-only minor
(`CODE_MODE_FAIL_CLOSED` in `tool_free.rs`), and the answer does not hold
the canary.

## Admit the minor

When every step holds, in one pull request:

- add the minor to `MEASURED` in `crates/nika-harness/src/infer/tool_free.rs`
  with its form (`Profile::Flags` or `Profile::FlagsAndCatalog`), and its
  measurement to the comment above it;
- add the same row to `measured` in `codex-tool-free-profile.json`;
- compare `catalog-keys.txt`, which `capture --catalog` writes under `$OUT`,
  with `MEASURED_KEYS` in `crates/nika-harness/src/infer/catalog.rs`: the
  seat refuses a catalog whose entries carry a key outside that list, so
  read what a new key does, then add it there with its date;
- update the test `only_a_measured_minor_is_admitted` in `tool_free.rs`;
- add a changelog fragment that names the minor.

When a step does not hold, the minor stays refused: open an issue with the
receipt, and change the profile before admitting it.
