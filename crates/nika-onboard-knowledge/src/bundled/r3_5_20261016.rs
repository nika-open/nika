// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The retained r3.5 payload (`knowledge-0.123.0-r3.5-foundry-20261016`, profile r2, `policy-r2`),
//! current before the r3.6 release, which holds almost all of its bytes: it is kept as what
//! differs from it (see `delta`). Records pinned to it reopen its exact bytes, checked against its
//! own manifest; new authoring never selects them.

use std::collections::BTreeMap;

const DELTA: &str =
    include_str!("../../assets/knowledge-release-0.123.0-r3.5-foundry-20261016/delta.json");

pub(super) const SNAPSHOT_SHA256: &str =
    "b9406fa6606b4c9656f72e9fe5d5898dc3842b7cf13804ad9a9f053a2568b004";

/// Every file of the release, by its path relative to the payload root (`/`-separated).
pub(super) fn files() -> BTreeMap<String, Vec<u8>> {
    super::delta::rebuild(DELTA, super::current::files())
}
