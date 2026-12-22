---
id: ADR-162
title: "nika-cli member split: the guard descends to nika-cli-guard"
status: accepted
date: "2026-12-22"
phase: "pre-1.0 · maintenance"
deciders: ["@ThibautMelen"]
tags: ["architecture", "crates", "split", "size-cap", "guard"]
affects_crates: ["nika-cli", "nika-cli-guard"]
affects_layers: ["L4"]
supersedes: []
superseded_by: []
related: ["ADR-110", "ADR-154", "ADR-160"]
requires: ["ADR-110"]
---

# ADR-162: nika-cli member split — nika-cli-guard

## Context

ADR-154 sets one wall of 25,000 production lines for every crate, with no exception. On main
`4b086627b` `nika-cli` holds 24,243 of them, by the gate's own counter
(`scripts/ci/check-crate-size.sh`). The guard's reader then grew to follow the shell further, from
3,977 lines to 6,672, which takes the crate to 26,938: 1,938 over the wall. Moving code between files
of the crate frees nothing, since the counter reads every `src/` file.

## Decision

By the member-split law (D-2026-07-09-N1 · ADR-110: one architectural unit in several workspace
members), `nika guard` descends whole to a new L4 member crate, `nika-cli-guard`.

- **What moves:** `verbs/guard.rs` and the modules under it, with their tests: the reading of a
  shell line, the judgement of the run it starts, the hook payload and the answer in each dialect.
- **What stays:** the `guard` command and its flags in the binary, the end-to-end suite
  `crates/nika-cli/tests/guard_e2e.rs`, and the plugin's hook script. `nika-cli` re-exports the
  member as `verbs::guard`, so no call site changes.

The guard is one cluster: its modules call each other, and only `run` is called from outside. What it
used of the CLI already lives in `nika-cli-host` and `nika-display`, so the edges are
`nika-cli → nika-cli-guard → nika-cli-host`, never back. The member is internal: `publish = false`, one
public function, no promise to a caller outside the unit. `scripts/ci/check-unit-members.sh` refuses
any other crate that names it.

## Alternatives rejected

- Raising the wall, or exempting `nika-cli`: ADR-154 removed the last exception.
- Moving the guard into `nika-cli-host`: it holds 21,543 lines, so the guard would put it over.
- Moving only the reader there: 2,244 lines, which leaves `nika-cli` 306 lines of room.

## Consequences

- `nika-cli` measures 20,267 production lines, 4,733 under the wall; `nika-cli-guard` measures 6,682.
- `crates/nika-cli-guard/public-api.txt` joins the public-API floor; in `nika-cli`'s the guard becomes a
  re-export.
- The guard's tests run in the member: `cargo test -p nika-cli-guard`.

## Security boundary

None moves. The move itself changes nothing the guard answers. The growth of its reader, which made the
move necessary, does: the changelog fragments of the same release describe it. ADR-110 kept `nika guard`
in `nika-cli`; it stays in that unit.

## Rollback

Move the files back under `verbs/`, drop the member from the workspace `members`, `layers` and the two
tables of the gates, and turn the re-export into a module again. One commit.
