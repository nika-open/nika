// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A task's attempts are boxed where its attempt loop creates them, so the loop's future, and a
//! fan-out item's future that holds it, carry a pointer to the attempts and never a dispatch
//! future. While they were inline, two resident tests of `nika-serve` that fan `infer:` items
//! out overflowed the 2 MiB thread that polls a job: in `server::provider_gate::resident_tests`,
//! `three_fanned_out_jobs_share_the_provider_slots` and
//! `a_cancelled_job_leaves_the_line_and_the_others_finish` (`race_budget` says why the copies
//! add up).
//!
//! This test measures sizes, not stack use. The sizes are read from the futures' types on the
//! production runtime's spelling: no future is built or polled. Each is compared with one
//! dispatch future, a relative yardstick. A passing run in the test profile reads, in bytes:
//! dispatch 13040, attempt loop 1352, fan-out iteration 3016. With the attempts inline, the
//! attempt loop was 41248 and the iteration 82816.

use std::collections::BTreeMap;

use nika_kernel::tool_executor::ToolRunStart;
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use nika_schema::types::Permits;

use super::IterationLocals;
use crate::agent_events::BufferingObserver;
use crate::bags::ValueBags;
use crate::compose::ProdRuntime;
use crate::contract::TaskContract;
use crate::dispatch::DispatchCtx;
use crate::expr::Scope;
use crate::integrity::ValueTaint;
use crate::ledger::RunLedger;
use crate::record::TaskRecord;
use crate::witness::PermitWitness;

type Types = BTreeMap<String, nika_types::types::NikaType>;

/// What `Runtime::dispatch` takes.
type Dispatch<'a> = (
    &'a ProdRuntime,
    &'a RawAction,
    &'a Scope<'a>,
    &'a ValueTaint<'a>,
    &'a BufferingObserver,
    DispatchCtx<'a>,
    Option<&'a TaskContract<'a>>,
);

/// What `attempt_loop` takes.
type AttemptLoop<'a> = (
    &'a ProdRuntime,
    (&'a RawTask, &'a RawWorkflow),
    &'a Scope<'a>,
    &'a Types,
    &'a RunLedger,
    &'a PermitWitness,
    ToolRunStart,
);

/// What `run_iteration` takes.
type Iteration<'a> = (
    &'a ProdRuntime,
    (&'a RawTask, &'a RawWorkflow),
    &'a BTreeMap<String, TaskRecord>,
    ValueBags<'a>,
    IterationLocals<'a>,
    (Option<&'a Permits>, &'a Types),
    &'a RunLedger,
    ToolRunStart,
);

/// The size of the future `make` returns, from its type alone: `make` is never called.
fn future_size<A, F: Future>(_make: impl FnOnce(A) -> F) -> usize {
    std::mem::size_of::<F>()
}

/// The sizes of a dispatch future, of an attempt loop's and of a fan-out iteration's.
fn sizes() -> [usize; 3] {
    let dispatch = future_size(|args: Dispatch<'static>| {
        let (rt, action, scope, taint, buffer, ctx, contract) = args;
        rt.dispatch(action, scope, taint, buffer, ctx, contract)
    });
    let attempt_loop = future_size(|args: AttemptLoop<'static>| {
        let (rt, task, scope, types, ledger, witness, start) = args;
        rt.attempt_loop(task, scope, types, ledger, witness, start)
    });
    let iteration = future_size(|args: Iteration<'static>| {
        let (rt, (task, wf), records, bags, locals, (permits, types), ledger, start) = args;
        rt.run_iteration(
            task, wf, records, bags, locals, permits, types, ledger, start,
        )
    });
    [dispatch, attempt_loop, iteration]
}

#[test]
fn a_task_attempt_loop_holds_no_dispatch_future() {
    let [dispatch, attempt_loop, iteration] = sizes();
    assert!(
        attempt_loop < dispatch,
        "the attempt loop's future ({attempt_loop} bytes) holds its attempts: one dispatch \
         future alone is {dispatch} bytes"
    );
    assert!(
        iteration < dispatch,
        "a fan-out iteration's future ({iteration} bytes) holds a dispatch future \
         ({dispatch} bytes)"
    );
}
