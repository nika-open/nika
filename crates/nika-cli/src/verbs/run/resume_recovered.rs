// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A recovered task on resume (spec 17 §a recovered task on resume): legs
//! run through the runtime, each resumed from the plan the real fold reads
//! from the journal of the leg before it.

#[path = "resume_recovered/tests.rs"]
mod tests;
