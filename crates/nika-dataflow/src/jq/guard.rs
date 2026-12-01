// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stack one jq evaluation runs on, and the stop when a program spends it.
//!
//! jaq evaluates a program by recursion and has no limit of its own. A definition that calls
//! itself without end (`def f: 1 + f; f`), a closure that does, or a recursion as deep as its
//! input runs until the thread's stack ends, and the process ends with it: no error, no trace,
//! and every other run of that process lost. [`nika_cap::jq_program_bound`] cannot see it: it
//! judges the program's text, and these programs are short.
//!
//! [`guarded`] runs one evaluation on a stack segment of its own, [`EVAL_STACK_BYTES`] on the
//! calling thread (`stacker::grow`: a guard-paged mapping, unmapped on return; nothing is
//! spawned). The depth a program may reach is then the same on the main thread, on a 2 MiB
//! worker and in a test. jaq reads its lookup table at the entry of every term it runs (`run`,
//! `paths`, `update` and each native call), through the data kind the filter was compiled over.
//! [`Guarded`] is that kind: its [`HasLut::lut`] looks at the stack left first and, under
//! [`RED_ZONE`], unwinds to the guard with a payload private to this module. The unwind calls no
//! panic hook and prints nothing; `guarded` catches it on the segment and returns
//! [`JqEvalBound::TooDeep`]. Any other panic is resumed untouched.
//!
//! What holds this together:
//!
//! - A [`GuardedLut`] is built only by a [`Segment`], and a `Segment` exists only inside
//!   `guarded`, borrowed for the call: no evaluation over `Guarded` runs off a segment, and
//!   nothing lazy leaves one.
//! - The stack left is always known on a segment `stacker` switched to. Where it is not known
//!   (a target `stacker` cannot switch stacks on, whose thread reports no limit), no evaluation
//!   starts ([`JqEvalBound::Unmeasured`]), and a check that cannot read the stack stops the
//!   evaluation: the guard fails closed.
//! - Everything an evaluation built is dropped on the segment. Two tests measure the drop of a
//!   lazy chain a generator that recurses builds, and fail if a later jaq makes either cost
//!   more. Stopped at the red zone, the chain is dropped during the unwind a level at a time,
//!   deepest first: jaq advances every call to an enclosing definition that is not a tail call
//!   from a frame that owns that level's iterators (its `Stack::next`). Built down to just above
//!   the red zone and then dropped from its top, it takes less stack to drop than it took to
//!   build.
//! - The crate must unwind: built with `panic = "abort"` the stop would end the process, so
//!   that build does not compile.
//!
//! What it checks is the stack left at the entry of each term, and nothing else. A recursion
//! that enters no term is not seen: over a deep VALUE, namely `..` and `.. |= f` on deeply
//! nested input, the JSON reader behind `fromjson`, and printing, comparing or dropping such a
//! value; and in the drop of what an evaluation built, beyond the chains the tests above
//! measure. Nor does it bound the time and the memory an evaluation takes.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use jaq_core::data::HasLut;
use jaq_core::{Ctx, DataT, Lut, Vars};
use jaq_json::Val;
use nika_cap::JqEvalBound;

#[cfg(panic = "abort")]
compile_error!(
    "nika-dataflow stops a jq evaluation that spends its stack by unwinding to its guard: built \
     with panic = \"abort\", that stop would end the process it exists to keep alive"
);

/// The stack one jq evaluation is given, in bytes. Twice the main thread's usual 8 MiB and eight
/// times a runtime worker's 2 MiB, so no program that ran before the guard is stopped by it;
/// mapped for the call and committed only as far as the evaluation reaches. The deepest program
/// [`nika_cap::jq_program_bound`] admits compiles and runs in 369 KiB of it in a release build
/// and about seven times that unoptimized.
const EVAL_STACK_BYTES: usize = 16 * 1024 * 1024;

/// The stack an evaluation must have left when it enters a term. It pays for what runs between
/// two checks (one term's own frames and the native it calls, none of which recurses on the
/// program) and for the unwind that follows a stop, each with room to spare in an unoptimized
/// build.
const RED_ZONE: usize = 1024 * 1024;

/// The data kind of a filter that runs under the guard: JSON values, and a lookup table whose
/// every read checks the stack left. Compile a filter over it (`jaq_core::Compiler` infers it
/// from the context [`Segment::ctx`] builds) and jaq's own natives follow.
#[non_exhaustive]
pub struct Guarded(());

impl DataT for Guarded {
    type V<'a> = Val;
    type Data<'a> = GuardedLut<'a>;
}

/// The lookup table of a filter compiled over [`Guarded`], as its evaluation holds it. Public
/// because it is the data of a public kind, and named by no path outside this module: only a
/// [`Segment`] builds one.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct GuardedLut<'a>(&'a Lut<Guarded>);

impl<'a> HasLut<'a, Guarded> for GuardedLut<'a> {
    #[inline]
    fn lut(&self) -> &'a Lut<Guarded> {
        if spent(stacker::remaining_stack()) {
            stop();
        }
        self.0
    }
}

/// Whether an evaluation with `left` bytes of stack must stop: under the red zone, or with a
/// stack nothing can measure.
const fn spent(left: Option<usize>) -> bool {
    match left {
        Some(left) => left < RED_ZONE,
        None => true,
    }
}

/// What the guard unwinds with. No other code can name it, so nothing else can raise it and the
/// guard answers for nothing else.
struct Stopped;

/// Unwind to the guard. `resume_unwind` calls no panic hook: the stop prints nothing.
#[cold]
#[inline(never)]
fn stop() -> ! {
    resume_unwind(Box::new(Stopped))
}

/// The stack segment one evaluation runs on. [`guarded`] lends it for the call; what it builds
/// borrows it and cannot outlive it.
#[non_exhaustive]
pub struct Segment(());

impl Segment {
    /// The context a filter compiled over [`Guarded`] runs in on this segment, with `vars` bound
    /// as the compiler's global variables.
    #[must_use]
    pub fn ctx<'a>(&'a self, lut: &'a Lut<Guarded>, vars: Vars<Val>) -> Ctx<'a, Guarded> {
        Ctx::new(GuardedLut(lut), vars)
    }
}

/// Run `work` on a stack segment of its own on this thread, and stop it when an evaluation in
/// it spends that stack. `work` compiles, runs and renders: whatever it builds from the program
/// is dropped before the segment is released, and only its result leaves.
///
/// `work` runs behind `AssertUnwindSafe`: a stop unwinds through it, so it must own what it
/// changes. The engine's evaluators borrow their program and input shared and own the rest.
///
/// # Errors
///
/// [`JqEvalBound::TooDeep`] when an evaluation inside `work` entered a term with less than the
/// red zone of stack left; [`JqEvalBound::Unmeasured`], before `work` runs, when the stack left
/// cannot be measured on this segment.
///
/// # Panics
///
/// A panic of `work` that is not the guard's own stop is resumed on the caller's stack, as it
/// was raised. `stacker` panics when the segment cannot be mapped.
pub fn guarded<R>(work: impl FnOnce(&Segment) -> R) -> Result<R, JqEvalBound> {
    let ended = stacker::grow(EVAL_STACK_BYTES, || {
        if stacker::remaining_stack().is_none() {
            return Ok(Err(JqEvalBound::Unmeasured));
        }
        catch_unwind(AssertUnwindSafe(|| work(&Segment(())))).map(Ok)
    });
    match ended {
        Ok(outcome) => outcome,
        Err(payload) if payload.is::<Stopped>() => Err(JqEvalBound::TooDeep {
            stack_bytes: EVAL_STACK_BYTES,
        }),
        Err(payload) => resume_unwind(payload),
    }
}

#[cfg(test)]
mod tests;
