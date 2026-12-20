// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A failure that served nothing changes route only as a retry starts, by value.

use nika_types::access::{RouteLeft, RouteLeftAt};

use super::unless_stopped;

/// Once the run stopped (a cancel, a changed world, a tripped cost cap), no route takes the
/// place of another, whatever the failure served; a replay veto keeps the task on a route whose
/// request went out, while a route refused before anything was sent on it still hands over.
#[test]
fn a_route_changes_only_while_a_retry_could_start() {
    let session = Some((RouteLeft::NotOffered, RouteLeftAt::Session));
    let first = Some((RouteLeft::Quota, RouteLeftAt::FirstRequest));
    for served in [session, first] {
        assert_eq!(unless_stopped(served, (false, false)), served, "{served:?}");
        assert_eq!(unless_stopped(served, (true, false)), None, "{served:?}");
        assert_eq!(unless_stopped(served, (true, true)), None, "{served:?}");
    }
    assert_eq!(
        unless_stopped(session, (false, true)),
        session,
        "refuses again"
    );
    assert_eq!(
        unless_stopped(first, (false, true)),
        None,
        "an effect may have happened"
    );
    assert_eq!(unless_stopped(None, (false, false)), None);
}
