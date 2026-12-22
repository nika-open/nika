// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The guard held on its own: what a segment reports, what stops an evaluation and what does
//! not, what a stop leaves behind, and that no evaluator of the workspace runs without it. A
//! test whose program would end the process if the guard failed runs in a child.

use std::io::Write as _;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicUsize, Ordering};

use jaq_core::load::{Arena, File, Loader};
use jaq_core::native::Fun;
use jaq_core::{Compiler, ValX};
use jaq_json::read;
use serde_json::{Value, json};

use super::super::child::{self, THREAD_STACKS, deep_shapes, on_thread};
use super::*;

/// Compile `program` under the guard, with jaq's own definitions and natives and the `extra`
/// ones, and hand what it emits over `input`, value by value as `consume` asks, to `consume`.
/// What `consume` leaves untaken is dropped from its top, on the segment, when it returns.
/// Returns what `consume` returns, or why the program did not compile, or the guard's stop.
fn outputs<R>(
    program: &str,
    input: &Value,
    extra: Vec<Fun<Guarded>>,
    consume: impl FnOnce(&mut dyn Iterator<Item = Result<Value, String>>) -> R,
) -> Result<Result<R, String>, JqEvalBound> {
    guarded(|segment| {
        let defs = jaq_core::defs()
            .chain(jaq_std::defs())
            .chain(jaq_json::defs());
        let funs = jaq_core::funs()
            .chain(jaq_std::funs())
            .chain(jaq_json::funs())
            .chain(extra);
        let arena = Arena::default();
        let file = File {
            code: program,
            path: (),
        };
        let modules = Loader::new(defs)
            .load(&arena, file)
            .map_err(|_| "the program does not load".to_owned())?;
        let filter = Compiler::default()
            .with_funs(funs)
            .compile(modules)
            .map_err(|_| "the program does not compile".to_owned())?;
        let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        let val = read::parse_single(&bytes).map_err(|e| format!("{e:?}"))?;
        let ctx = segment.ctx(&filter.lut, Vars::new([]));
        let mut emitted = filter.id.run((ctx, val)).map(|out| match out {
            Ok(value) => serde_json::from_str(&value.to_string()).map_err(|e| e.to_string()),
            Err(exception) => Err(format!("{exception:?}")),
        });
        Ok(consume(&mut emitted))
    })
}

/// Every value `program` emits over `input` under the guard: the values, or why jaq failed, or
/// the guard's stop.
fn evaluate(
    program: &str,
    input: &Value,
    extra: Vec<Fun<Guarded>>,
) -> Result<Result<Vec<Value>, String>, JqEvalBound> {
    outputs(program, input, extra, |emitted| emitted.collect()).map(|all| match all {
        Ok(values) => values,
        Err(why) => Err(why),
    })
}

/// The stack left where this is called, as `stacker` reads it.
fn left() -> usize {
    stacker::remaining_stack().expect("the stack left is known here")
}

const TOO_DEEP: JqEvalBound = JqEvalBound::TooDeep {
    stack_bytes: EVAL_STACK_BYTES,
};

/// The two numbers the guard stands on, and the rule that reads them: sixteen mebibytes of
/// stack, one of them kept back, and a stack nothing can measure counts as spent.
#[test]
fn an_evaluation_has_sixteen_mebibytes_and_stops_inside_the_last_one() {
    assert_eq!(EVAL_STACK_BYTES, 16_777_216);
    assert_eq!(RED_ZONE, 1_048_576);
    assert!(!spent(Some(EVAL_STACK_BYTES)));
    assert!(!spent(Some(RED_ZONE)));
    assert!(spent(Some(RED_ZONE - 1)));
    assert!(spent(Some(0)));
    assert!(spent(None), "an unmeasured stack stops the evaluation");
    assert!(
        TOO_DEEP.to_string().contains("the 16 MiB of stack"),
        "the refusal names the stack the guard gives: {TOO_DEEP}"
    );
}

/// On a segment the stack left is known, and it is the segment's: nearly all sixteen mebibytes
/// at its base, whatever the calling thread has. Without this the guard would refuse every
/// evaluation here (it fails closed), so the test runs wherever the engine is built.
#[test]
fn a_segment_reports_the_stack_it_has_left() {
    for stack in THREAD_STACKS {
        let reported = on_thread(stack, || guarded(|_| stacker::remaining_stack()));
        let Ok(Some(left)) = reported else {
            panic!("on a {stack}-byte thread the segment reported {reported:?}");
        };
        if cfg!(unix) {
            assert!(
                left <= EVAL_STACK_BYTES && left > EVAL_STACK_BYTES - 256 * 1024,
                "on a {stack}-byte thread the segment has {left} bytes left at its base"
            );
        }
    }
}

/// Ordinary programs run under the guard as they ran without it: jaq's definitions and its
/// natives (the JSON ones included) follow the guarded data kind, a recursion that reaches its
/// base case returns, and a jaq error stays a jaq error.
#[test]
fn ordinary_programs_run_under_the_guard() {
    for (program, input, emits) in [
        (".a | map(. + 1)", json!({"a": [1, 2]}), vec![json!([2, 3])]),
        (".[]", json!([1, 2]), vec![json!(1), json!(2)]),
        ("split(\",\") | length", json!("a,b,c"), vec![json!(3)]),
        ("tojson | fromjson | add", json!([1, 2, 3]), vec![json!(6)]),
        ("[paths] | length", json!({"a": {"b": 1}}), vec![json!(2)]),
        (".a |= . + 1", json!({"a": 1}), vec![json!({"a": 2})]),
        (
            "def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down",
            json!(100),
            vec![json!(100)],
        ),
    ] {
        assert_eq!(
            evaluate(program, &input, vec![]),
            Ok(Ok(emits)),
            "{program}"
        );
    }
    let failed = evaluate(".a.b", &json!({"a": 1}), vec![]);
    assert!(matches!(failed, Ok(Err(_))), "{failed:?}");
}

/// Each deep shape is stopped with the typed bound, on a thread of each size: the segment sets
/// the depth, not the caller. The thread survives the stop, measures its own stack again and
/// runs the next evaluation.
#[test]
fn each_deep_shape_is_stopped_on_a_thread_of_any_size() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::each_deep_shape_is_stopped_on_a_thread_of_any_size"
        ));
        return;
    }
    for stack in THREAD_STACKS {
        on_thread(stack, move || {
            let before = left();
            for (shape, program, input) in deep_shapes() {
                assert_eq!(nika_cap::jq_program_bound(program), Ok(()), "{shape}");
                assert_eq!(
                    evaluate(program, &input, vec![]),
                    Err(TOO_DEEP),
                    "{shape} on a {stack}-byte thread"
                );
                assert_eq!(
                    evaluate(". + 1", &json!(1), vec![]),
                    Ok(Ok(vec![json!(2)])),
                    "after {shape} on a {stack}-byte thread"
                );
            }
            let after = left();
            assert!(
                before.abs_diff(after) < 4096 && after < 2 * stack,
                "the {stack}-byte thread reads its own stack again: {before} then {after}"
            );
        });
    }
}

/// How often the panic hook ran in this process.
static HOOKED: AtomicUsize = AtomicUsize::new(0);

/// A stop is not a panic anyone hears of: it runs no panic hook, so nothing is printed and no
/// crash reporter is told. The hook is live: a real panic right after runs it once.
#[test]
fn a_stop_runs_no_panic_hook() {
    if !child::is_child() {
        child::passes(concat!(module_path!(), "::a_stop_runs_no_panic_hook"));
        return;
    }
    std::panic::set_hook(Box::new(|_| {
        HOOKED.fetch_add(1, Ordering::SeqCst);
    }));
    for (shape, program, input) in deep_shapes() {
        assert_eq!(evaluate(program, &input, vec![]), Err(TOO_DEEP), "{shape}");
    }
    assert_eq!(
        HOOKED.load(Ordering::SeqCst),
        0,
        "a stop ran the panic hook"
    );
    let real = catch_unwind(|| panic!("a real panic"));
    assert!(real.is_err());
    assert_eq!(HOOKED.load(Ordering::SeqCst), 1, "the hook was live");
}

/// A panic that is not the guard's.
#[derive(Debug, PartialEq, Eq)]
struct Foreign(u8);

/// The guard answers for its own stop and nothing else: another panic leaves it as it was
/// raised, payload and all, and the caller's stack is measured again afterwards.
#[test]
fn a_panic_that_is_not_the_guards_is_resumed_as_it_was_raised() {
    let before = left();
    let caught = catch_unwind(|| guarded(|_| -> u8 { resume_unwind(Box::new(Foreign(7))) }));
    let payload = caught.expect_err("the panic leaves the guard");
    assert_eq!(payload.downcast_ref::<Foreign>(), Some(&Foreign(7)));
    assert!(before.abs_diff(left()) < 4096, "the caller's stack is back");
}

/// A guard inside a guard has a whole segment of its own, and the outer one measures its stack
/// again when the inner one returns.
#[test]
fn a_guard_inside_a_guard_has_a_segment_of_its_own() {
    let nested = guarded(|_| {
        let outer = left();
        let inner = guarded(|_| left());
        (outer, inner, left())
    });
    let Ok((outer, Ok(inner), after)) = nested else {
        panic!("{nested:?}");
    };
    assert!(inner > EVAL_STACK_BYTES - 256 * 1024, "{inner}");
    assert!(outer.abs_diff(after) < 4096, "{outer} then {after}");
}

/// What each probe saw, in order: whether it was yielding (`true`) or being dropped, and the
/// stack left at that moment.
static SEEN: std::sync::Mutex<Vec<(bool, usize)>> = std::sync::Mutex::new(Vec::new());

fn saw(yielding: bool) {
    if let Ok(mut seen) = SEEN.lock() {
        seen.push((yielding, left()));
    }
}

/// An iterator that yields its input once and does not say how many values it holds, so jaq
/// cannot run it ahead of time: a recursion through it builds a chain of iterators as deep as
/// it goes, each level holding its probe until the chain is dropped.
struct Probe<'a, V>(Option<V>, PhantomData<&'a ()>);

impl<'a, V> Iterator for Probe<'a, V> {
    type Item = ValX<'a, V>;

    fn next(&mut self) -> Option<Self::Item> {
        saw(true);
        self.0.take().map(Ok)
    }
}

impl<V> Drop for Probe<'_, V> {
    fn drop(&mut self) {
        saw(false);
    }
}

/// The native `probe`: its input, through a [`Probe`].
fn probe() -> Fun<Guarded> {
    jaq_core::native::run(("probe", jaq_core::native::v(0), |cv| {
        Box::new(Probe(Some(cv.1), PhantomData))
    }))
}

/// A stop inside a recursion that builds a lazy chain (a generator that recurses) drops that
/// chain during the unwind, a level at a time and deepest first, where each level was built:
/// jaq advances every call to an enclosing definition that is not a tail call from a frame that
/// owns that level's iterators (`jaq_core`'s `Stack::next`), so the unwind passes one such frame
/// a level and nothing is left to drop from the top in one recursion as deep as the chain.
/// Measured here: every probe is dropped once, on the segment, after the last one yielded; each
/// is dropped with at least as much stack left as the one before it; and none is dropped deeper
/// than the evaluation went by more than a small part of the red zone.
#[test]
fn a_stop_drops_a_lazy_chain_a_level_at_a_time_during_the_unwind() {
    if !child::is_child() {
        let said = child::passes(concat!(
            module_path!(),
            "::a_stop_drops_a_lazy_chain_a_level_at_a_time_during_the_unwind"
        ));
        let mut out = std::io::stderr().lock();
        for line in said.lines().filter(|line| line.starts_with("jq guard · ")) {
            writeln!(out, "{line}").expect("stderr takes a line");
        }
        return;
    }
    let thread = THREAD_STACKS[0];
    let stopped = on_thread(thread, || {
        evaluate(
            "def each: (probe | each) + 1; each",
            &json!(null),
            vec![probe()],
        )
    });
    assert_eq!(stopped, Err(TOO_DEEP));
    let seen = SEEN.lock().expect("the record").clone();
    let yields: Vec<usize> = seen.iter().filter(|s| s.0).map(|s| s.1).collect();
    let drops: Vec<usize> = seen.iter().filter(|s| !s.0).map(|s| s.1).collect();
    let last_yield = seen.iter().rposition(|s| s.0).expect("a probe yielded");
    let first_drop = seen.iter().position(|s| !s.0).expect("a probe was dropped");
    let low = |lefts: &[usize]| lefts.iter().copied().min().unwrap_or(0);
    let (run_first, run_low) = (yields[0], low(&yields));
    let (drop_first, drop_low, drop_last) = (drops[0], low(&drops), drops[drops.len() - 1]);
    writeln!(
        std::io::stderr().lock(),
        "jq guard · a stop {} levels deep · the evaluation went from {run_first} bytes of stack \
         left down to {run_low} ({} a level) · {} drops, all after the last yield, from \
         {drop_first} left (the lowest: {drop_low}) up to {drop_last}",
        yields.len(),
        (run_first - run_low) / yields.len(),
        drops.len(),
    )
    .expect("stderr takes a line");
    assert!(yields.len() >= 100, "the chain was deep: {}", yields.len());
    assert_eq!(drops.len(), yields.len(), "every probe is dropped, once");
    assert!(
        last_yield < first_drop,
        "nothing is dropped before the stop"
    );
    assert!(
        run_low < 2 * RED_ZONE,
        "the evaluation went down to the red zone: {run_low}"
    );
    assert!(
        drop_low > thread,
        "every probe was dropped on the segment: {drop_low} bytes left, the thread has {thread}"
    );
    assert!(
        drops.windows(2).all(|pair| pair[0] <= pair[1]),
        "the unwind drops the deepest level first and each next one higher: a drop that went \
         down instead is a chain dropped from its top, as deep as it was built"
    );
    assert!(
        drop_last > EVAL_STACK_BYTES - RED_ZONE,
        "the last level is dropped near the segment's base: {drop_last}"
    );
    assert!(
        drop_low + RED_ZONE / 16 > run_low,
        "no drop goes deeper than the evaluation went by more than a sixteenth of the red \
         zone: {drop_low} against {run_low}"
    );
}

/// How far above the red zone the recursion of the next test ends by itself: room for the
/// terms of its last level, so that no check trips.
const ABOVE: usize = 64 * 1024;

/// The native `deep`: whether the stack left is within [`ABOVE`] of the red zone.
fn deep() -> Fun<Guarded> {
    jaq_core::native::run(("deep", jaq_core::native::v(0), |_| {
        Box::new(std::iter::once(Ok(Val::from(left() < RED_ZONE + ABOVE))))
    }))
}

/// A lazy chain that ends by itself just above the red zone, so that no check trips, and is
/// then dropped from its top: the consumer takes the first value and lets go of the rest, and
/// jaq's own drop goes down the chain in one recursion, where no check runs.
/// Measured here, in a child: the chain is as deep as the stack lets a recursion go,
/// the first value arrives, every level is dropped once, from the top down, and the drop takes
/// less stack than building the chain took. With a later jaq whose drop of such a chain costs
/// more than building it, this test fails or its child ends, here and not in a running engine.
#[test]
fn a_chain_built_to_just_above_the_red_zone_is_dropped_from_its_top() {
    if !child::is_child() {
        let said = child::passes(concat!(
            module_path!(),
            "::a_chain_built_to_just_above_the_red_zone_is_dropped_from_its_top"
        ));
        let mut out = std::io::stderr().lock();
        for line in said.lines().filter(|line| line.starts_with("jq guard · ")) {
            writeln!(out, "{line}").expect("stderr takes a line");
        }
        return;
    }
    let thread = THREAD_STACKS[0];
    let taken = on_thread(thread, || {
        outputs(
            "def each: if deep then 0 else (probe | each) + 1 end; each",
            &json!(null),
            vec![probe(), deep()],
            |emitted| (emitted.next(), left()),
        )
    });
    let (first, top) = taken
        .expect("no check trips")
        .expect("the program compiles");
    let seen = SEEN.lock().expect("the record").clone();
    let yields: Vec<usize> = seen.iter().filter(|s| s.0).map(|s| s.1).collect();
    let drops: Vec<usize> = seen.iter().filter(|s| !s.0).map(|s| s.1).collect();
    let last_yield = seen.iter().rposition(|s| s.0).expect("a probe yielded");
    let first_drop = seen.iter().position(|s| !s.0).expect("a probe was dropped");
    let low = |lefts: &[usize]| lefts.iter().copied().min().unwrap_or(0);
    let (run_first, run_low) = (yields[0], low(&yields));
    let (drop_first, drop_low) = (drops[0], low(&drops));
    writeln!(
        std::io::stderr().lock(),
        "jq guard · a chain {} levels deep, untripped · built from {run_first} bytes of stack \
         left down to {run_low} ({} a level) · dropped from its top at {top}: {} drops from \
         {drop_first} left down to {drop_low} ({} a level)",
        yields.len(),
        (run_first - run_low) / yields.len(),
        drops.len(),
        (drop_first - drop_low) / drops.len(),
    )
    .expect("stderr takes a line");
    assert_eq!(
        first,
        Some(Ok(json!(yields.len()))),
        "the first value arrives: the chain's depth"
    );
    assert!(yields.len() >= 100, "the chain was deep: {}", yields.len());
    assert!(
        (RED_ZONE..RED_ZONE + 2 * ABOVE).contains(&run_low),
        "the chain ended just above the red zone: {run_low}"
    );
    assert_eq!(drops.len(), yields.len(), "every level is dropped, once");
    assert!(
        last_yield < first_drop,
        "nothing is dropped before the consumer lets go"
    );
    assert!(
        top > EVAL_STACK_BYTES - RED_ZONE / 4 && drop_first > EVAL_STACK_BYTES - RED_ZONE,
        "the consumer lets go at the segment's base: {top}, first drop at {drop_first}"
    );
    assert!(
        drops.windows(2).all(|pair| pair[0] >= pair[1]),
        "the chain is dropped from its top down, in one recursion"
    );
    assert!(
        drop_low > thread,
        "every level was dropped on the segment: {drop_low} bytes left, the thread has {thread}"
    );
    assert!(
        drop_first - drop_low < run_first - run_low,
        "dropping the chain takes less stack than building it took: {} against {}",
        drop_first - drop_low,
        run_first - run_low
    );
}

/// The files under `dir` and below it whose name ends in `.rs`.
fn rust_sources(dir: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            into.push(path);
        }
    }
}

/// Whether `text` holds `word` as a whole identifier, not as a part of a longer one.
fn names(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(part)
            && !text[at + word.len()..].chars().next().is_some_and(part)
    })
}

/// No evaluator of the workspace runs a filter over jaq's unguarded data kind, or over a data
/// kind of its own. The three that evaluate a program each run it under `guarded`; the sources
/// that still name the unguarded kind are known and none of them runs a program a workflow
/// wrote: the checker only compiles, the others are test modules. Only the guard implements
/// jaq's data-kind trait and its lookup trait, beside one test module that measures its cost.
/// The three install `nika_dataflow::jq::natives` and read and write through the depth bound.
/// A new evaluator, one of the three moved back, or a second data kind fails here: run it under
/// `nika_dataflow::jq::guarded`, or add its file below with the reason it is safe.
#[test]
fn no_evaluator_of_the_workspace_runs_outside_the_guard() {
    let unguarded = concat!("Just", "Lut");
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory");
    let mut sources = Vec::new();
    for member in std::fs::read_dir(crates).expect("the crates").flatten() {
        rust_sources(&member.path().join("src"), &mut sources);
    }
    assert!(
        sources.len() > 500,
        "the workspace was read: {}",
        sources.len()
    );
    let relative = |path: &std::path::Path| {
        path.strip_prefix(crates)
            .expect("under the crates directory")
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut naming: Vec<String> = sources
        .iter()
        .filter(|path| std::fs::read_to_string(path).is_ok_and(|text| text.contains(unguarded)))
        .map(|path| relative(path))
        .collect();
    naming.sort();
    assert_eq!(
        naming,
        [
            // A test module: the census of the natives the builtin compiles with.
            "nika-builtin/src/data/tests_columns.rs",
            // The static checker compiles a program and never runs it.
            "nika-check-analyzer/src/jq_lint.rs",
            // A test module: the sketch's own example, a literal program of the suite.
            "nika-compile-cognition/src/cognition/sketch.rs",
            // A test module: what the guard costs, measured against the unguarded kind on a
            // program the measurement wrote.
            "nika-dataflow/src/jq/tests_cost.rs",
        ],
        "a source names jaq's unguarded data kind: evaluate under nika_dataflow::jq::guarded"
    );
    // Nor does a source bring a data kind of its own: a filter compiled over one would run with
    // no check at all, whatever its lookup table is called.
    let kind_traits = [concat!("Data", "T"), concat!("Has", "Lut")];
    let mut kinds: Vec<String> = sources
        .iter()
        .filter(|path| {
            std::fs::read_to_string(path)
                .is_ok_and(|text| kind_traits.iter().any(|name| names(&text, name)))
        })
        .map(|path| relative(path))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            // The guard: the one data kind an evaluator compiles a filter over.
            "nika-dataflow/src/jq/guard.rs",
            // A test module: a counting kind that measures what the guard's check costs.
            "nika-dataflow/src/jq/tests_cost.rs",
        ],
        "a source names jaq's data-kind trait or its lookup trait: only the guard implements \
         them, compile the filter over nika_dataflow::jq::Guarded"
    );
    for evaluator in [
        "nika-dataflow/src/jq.rs",
        "nika-builtin/src/data.rs",
        "nika-compile-cognition/src/cognition/transform/engine.rs",
    ] {
        let text = std::fs::read_to_string(crates.join(evaluator)).expect("the evaluator's source");
        assert!(
            text.contains("guarded(|segment|")
                && (text.contains("segment.ctx(") || text.contains("segment.ctx_within(")),
            "{evaluator} evaluates under the guard"
        );
        // And with the engine's natives, its JSON held to the depth serde reads: `fromjson`
        // bounded, the input measured, the output and an error's message written by the bound.
        assert!(
            text.contains("natives()")
                && !text.contains("jaq_json::funs()")
                && text.contains("check_input(&bytes)")
                && text.contains("render(&value)")
                && text.contains("render_error(&error)"),
            "{evaluator} installs nika_dataflow::jq::natives and reads and writes through the \
             depth bound"
        );
    }
}
