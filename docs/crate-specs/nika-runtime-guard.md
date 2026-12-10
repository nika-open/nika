# nika-runtime-guard — crate spec

| Field | Value |
|---|---|
| Status | **ADMITTED member** of the `nika-runtime` unit (ADR-160 · a size-cap member split on the ADR-127 recipe · ADR-110: one architectural unit in several workspace members). Never a new unit. |
| Layer | **L3 — runtime** (the same row as `nika-runtime`) · `publish = false` · its public items re-exported by the operator crate at every historical path. |
| Sub-tier | L3-guard — the run's tool connections and their guard ledger; nothing here dispatches a task, folds a definition or builds a `Runtime`. |
| Design | `connections` (the one discovery of a workflow's project connections · the credential stores a run withholds · the refusals before a run resolves its held values · the call each `nika:fetch` and each remote MCP server is bound with) · `guard` (the project and MCP files a root run seals at its start and reads again at its end · `NIKA-1713`) · `guard_ledger` (the guard folder under `~/.nika/guard`: approvals, holds, the standing consent records and their key) · `secret_resolver` (the `env` and `file` resolver the composition root injects). |
| LOC budget | ≤25k crate · ≤2500/file · ≤100/fn (ADR-154) — the descent leaves `nika-runtime` at 21 939 lines (3 061 below the wall) and this member at 2 427. |
| IMPL | live · `scripts/crate-metrics.sh nika-runtime-guard` |
| Crate version | tracks workspace · License `Apache-2.0` · Edition 2024 · Publish `false` |
| ADRs | **ADR-160 (this member)** · ADR-127 (the unit's first member split) · ADR-110 (the member-split precedent) · ADR-154 (the size wall) · ADR-157 / ADR-158 (the connections and the remote MCP plane) |
| Error range | the runtime's (`RuntimeError` lives in `nika-runtime-laws`; the refusals here speak in it) |
| Reference | `nika-runtime` at 24 272 of 25 000 production lines on main `998f46ef2` |

---

## What it must NOT own

The wave engine · dispatch · settle · recover · the pause and approval plane · the resume projection (the definition fold) · the boot trust judgement (`trust`) and the launch gates (`admit`) · the semantic IR (`proof::ir`) · the composition root (`compose`), which re-imports the resolver from here · the run's laws (`nika-runtime-laws`) — everything that executes, folds or composes stays in `nika-runtime`. This crate never depends on `nika-runtime`, and only `nika-runtime` depends on it: every other crate reaches a guard verdict, a ledger entry or a connection through `nika-runtime`'s re-exports and its admission path, never by depending on this member. `scripts/ci/check-unit-members.sh` (hygiene vector 53) keeps it so.

## The tests that admit it

- every historical path holds: `nika_runtime::connections::{ConnectionMap, WithheldStores, discover_for, discover_for_workflow, approve_connection}` and `nika_runtime::guard_ledger::{GuardHome, GuardFolder, GuardLock, LedgerError, SealKind, SealRecord}` compile and behave as before (the consumers' batteries: `nika-cli` · `nika-cli-host` · `nika-dap` · `nika-execution` · `nika-mcp` · `nika-onboard` · `nika-service-execution`);
- the moved modules' own tests run in the member (`cargo test -p nika-runtime-guard --lib`), `guard_ledger/tests.rs` included;
- `nika-runtime`'s battery and its integration tests (`guarded_files` · `connections_admission`) are unchanged;
- the crate-size vector is GREEN for both crates; the layering check refuses no edge (L3 → L0..L2, and the same-rank edge to `nika-runtime-laws`).

## Boundaries (the seams the operator crate reaches)

`connections::{resolve_credentials, call_connection, mcp_connections, encoded_path, fetch_connections, refuse_jail_reach, refuse_engine_folder_write, refuse_mcp_beside_file, refuse_unread_projects, refuse_store_secrets, resolve_secrets_withholding}` · `guard::{GuardedFiles, SealedFiles, Breach, write_mounts}` · `guard_ledger::{held_refusal, hold}` · `secret_resolver::EnvFileSecretResolver` — `pub` here, `pub(crate)` re-imports in `nika-runtime`, so the runtime's public surface does not grow.
