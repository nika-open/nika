// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run's tool connections and their guard ledger (ADR-160 · a size-cap member split, as
//! ADR-127 drew the first): the one discovery of a workflow's project connections and the
//! credential stores a run withholds (`connections`), the project and MCP files a run starts
//! with and reads again at its end (`guard`), what those files are approved or held as outside
//! the project (`guard_ledger`), the engine's record of closed runs' writes into state folders
//! (`state_writes`), and the `env` and `file` secret resolver the composition root injects
//! (`secret_resolver`). `nika-runtime` re-exports every public item at its historical
//! path; this crate is a member of the `nika-runtime` unit, never a new architectural unit.

#![forbid(unsafe_code)]

pub mod connections;
pub mod guard;
pub mod guard_ledger;
pub mod secret_resolver;
pub mod state_writes;

// The moved modules name the run's error and the secret seam by their crate-root paths, as they
// did inside `nika-runtime`; these re-imports keep those paths whole.
pub(crate) use nika_runtime_laws::errors::RuntimeError;
pub(crate) use nika_secret::{SecretResolveError, WorkflowSecretResolver};
