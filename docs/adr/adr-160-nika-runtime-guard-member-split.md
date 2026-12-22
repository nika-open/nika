---
id: ADR-160
title: "nika-runtime member split: the run's tool connections and their guard ledger descend to nika-runtime-guard"
status: accepted
date: "2026-12-10"
phase: "pre-1.0 · engine gates"
deciders: ["@ThibautMelen"]
tags: ["architecture", "crates", "split", "size-cap", "runtime"]
affects_crates: ["nika-runtime", "nika-runtime-guard"]
affects_layers: ["L3"]
supersedes: []
superseded_by: []
related: ["ADR-127", "ADR-154", "ADR-110", "ADR-162"]
requires: ["ADR-110"]
---

# ADR-160: nika-runtime member split — nika-runtime-guard

## Context

On main `998f46ef2`, measured with the production-line counter (`scripts/ci/prod-loc.py`
through `scripts/ci/check-crate-size.sh`), `nika-runtime` stands at 24,272 production lines,
728 below the wall. ADR-154 sets one wall of 25,000 lines for every crate, with no exception,
and the runtime must keep room under it for the work it still owes. Moving code between files
inside the crate frees nothing: the counter reads every `src/` file of the crate.

ADR-154 asks that a split be decided for cohesion, with an ADR, inside the warning window, and
the descent law (ADR-110) says a size-cap split is one architectural unit in several workspace
members. ADR-127 drew the first member of this unit, `nika-runtime-laws`.

## Decision

The run's tool connections and their guard ledger descend to a new L3 member crate,
`nika-runtime-guard`, the third member of the `nika-runtime` unit:

- `connections`: the one discovery of a workflow's project connections (ADR-157), the
  credential stores a run withholds, the refusals a run meets before it resolves its held
  values, and the call each `nika:fetch` and each remote MCP server is bound with (ADR-158);
- `guard`: the project and MCP files a root run seals at its start and reads again at its end
  (`NIKA-1713`);
- `guard_ledger`: the guard folder each project keeps under `~/.nika/guard`, which holds what
  `nika mcp approve` recorded, the project files a refused run held, and the standing consent
  records and their key;
- `secret_resolver`: the `env` and `file` resolver the composition root injects.

The cohesion is "the run's tool connections and their guard ledger". The four modules form one
closed cluster: `guard` writes its seals as `guard_ledger`'s records and walks a run's roots as
`connections` walks them for the withheld stores, `guard_ledger` reads the sealed files and the
changes `guard` found, and `connections` judges write grants against `guard_ledger`'s home and
resolves an approval's credential through the resolver. None of them dispatches a task, folds a
definition or builds a `Runtime`. Their one error type, `RuntimeError`, already lives in
`nika-runtime-laws`.

The seam is the env-file secret resolver. Inside the runtime, `connections` read one item from
the composition root, `compose::EnvFileSecretResolver`, to resolve the credential
`nika mcp approve` sends. The resolver is a leaf: it reads only the secret seam, the secret
references and the file identity of an open handle. It moves with the cluster, which removes the
cluster's only edge into `compose`; `compose` stays in the runtime and re-imports the resolver
for the runtimes it builds.

`nika-runtime` keeps every historical path. `nika_runtime::connections` re-exports
`ConnectionMap`, `WithheldStores`, `discover_for`, `discover_for_workflow` and
`approve_connection`, and `nika_runtime::guard_ledger` re-exports `GuardHome`, `GuardFolder`,
`GuardLock`, `LedgerError`, `SealKind` and `SealRecord`, so the call sites in `nika-cli`,
`nika-cli-host`, `nika-dap`, `nika-execution`, `nika-mcp`, `nika-onboard` and
`nika-service-execution` do not change. The seams only the run calls (the refusals, the
credential resolution, the seal and the hold) are `pub` in the member and `pub(crate)`
re-imports in the runtime, so the runtime's public surface does not grow.

The modules' own tests move with them and run in the member; none of them needs the runtime.

## Alternatives rejected

- Raising the wall for `nika-runtime`: ADR-154 sets one ceiling for every crate and removed the
  last per-crate exception; a raise for one crate goes against it.
- Descending `admit` and `trust` instead: `admit` calls `trust`'s judgement, and `trust` reads
  the definition fold through `proof::ir` (the semantic IR hash), which is the resume
  projection's and stays in the runtime (ADR-127); moving them would drag that subsystem into
  the member or duplicate it.
- A file split inside the crate: it moves no production line out of the budget.

## Consequences

- `nika-runtime` measures 21,939 production lines after the move (2,333 freed, 3,061 below the
  wall); `nika-runtime-guard` measures 2,427.
- `nika-runtime-guard` is a member of the `nika-runtime` unit, not a new architectural unit: the
  same L3 row, `publish = false`, its public items re-exported by the runtime at their
  historical paths.
- The member depends on L0 to L2 crates and on `nika-runtime-laws` (a same-rank edge, as the
  runtime's own); it never depends on `nika-runtime`.
- A new `crates/nika-runtime-guard/public-api.txt` baseline joins the public-API floor;
  `crates/nika-runtime/public-api.txt` re-baselines, its moved items now re-exports.
- Making a crate-private seam `pub` in the member brings it under the lints that read exported
  items: each one gains its `#[must_use]` or its `# Errors` section, and nothing else of it
  changes.

## Security boundary

No trust boundary moves; the guard and its ledger are moved, not changed. The withheld
credential stores, the refusals before a run resolves its held values, the seal of the guarded
files, the hold a refused run writes and the judged open of a `file` secret keep their code and
their tests. The runtime calls them at the same points of a run, through the same re-exports.

## Rollback

Reverse the `git mv` of the four modules, drop the member from the workspace `members` and
`layers`, and from `nika-runtime`'s dependencies; the two re-export modules become module
declarations again, and the member's `pub` seams return to `pub(crate)`. One commit.
