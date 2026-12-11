// SPDX-License-Identifier: Apache-2.0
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
//! dispatch future, a relative yardstick, and with a fixed ceiling of its own. On 11 December
//! 2026, in the test profile on aarch64 macOS, a run reads, in bytes: dispatch 15200, attempt
//! loop 1400, fan-out iteration 3144, the whole run 5104, with or without `access-harness`.
//! With the attempts inline, the attempt loop was 41248 and the iteration 82816.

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
use crate::{EventSink, Stamper};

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

/// What `Runtime::run` takes.
type Run<'a> = (
    &'a ProdRuntime,
    &'a RawWorkflow,
    &'a nika_check::CheckReport,
    &'a mut dyn Stamper,
    &'a mut dyn EventSink,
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

/// The size of a whole run's future, the one a host polls on its own thread.
fn run_size() -> usize {
    future_size(|args: Run<'static>| {
        let (rt, wf, report, stamper, sink) = args;
        rt.run(wf, report, stamper, sink)
    })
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

/// Each future stays under a fixed ceiling, in bytes, in the test profile: a growth that would
/// bring a thread's stack closer to its end is a decision a reviewer makes, never a slip. Each
/// ceiling is the size measured on 11 December 2026 (module doc), rounded up to the next KiB,
/// plus 2 KiB for the targets the measurement did not run on (`x86_64` Linux lays some futures
/// out differently). A ceiling moves only with the measurement that justifies it, written here.
#[test]
fn each_future_stays_under_its_ceiling() {
    const DISPATCH: usize = 17 * 1024; // 15200 measured
    const ATTEMPT_LOOP: usize = 4 * 1024; // 1400 measured
    const ITERATION: usize = 6 * 1024; // 3144 measured
    const RUN: usize = 7 * 1024; // 5104 measured
    let [dispatch, attempt_loop, iteration] = sizes();
    let run = run_size();
    for (name, size, ceiling) in [
        ("dispatch", dispatch, DISPATCH),
        ("attempt loop", attempt_loop, ATTEMPT_LOOP),
        ("fan-out iteration", iteration, ITERATION),
        ("run", run, RUN),
    ] {
        assert!(
            size <= ceiling,
            "the {name} future is {size} bytes, over its ceiling of {ceiling}"
        );
    }
}
