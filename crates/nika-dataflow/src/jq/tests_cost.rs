// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What one binding evaluation costs, and what the guard adds to it, measured on request.
//! Nothing here asserts a duration: a loaded machine would fail it. Run it in a release build
//! and read what it prints:
//!
//! ```text
//! cargo test --release -p nika-dataflow --lib jq::tests_cost -- --ignored --nocapture
//! ```

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use jaq_core::data::{HasLut, JustLut};
use jaq_core::load::{Arena, File, Loader};
use jaq_core::{Compiler, Ctx, DataT, Filter, Lut, Vars};
use jaq_json::Val;
use nika_cap::JqClock;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::{Guarded, eval_binding, guarded};

/// The evaluations timed in one round, and the rounds whose medians are compared.
const PER_ROUND: usize = 400;
const ROUNDS: usize = 9;

/// The middle value of `sorted`, which is sorted.
fn middle(sorted: &[u128]) -> u128 {
    sorted.get(sorted.len() / 2).copied().unwrap_or_default()
}

/// The median duration of one evaluation of `program` on `input`, in nanoseconds: the median of
/// each round's median, and the fastest round's median beside it.
fn cost(program: &str, input: &Value, per_round: usize) -> (u128, u128) {
    let clock = JqClock::at(Timestamp::from_unix_ns(1_700_000_000_125_000_000));
    let once = || {
        let started = Instant::now();
        let value = eval_binding("cost", program, input, clock);
        let spent = started.elapsed().as_nanos();
        assert!(value.is_ok(), "{program}: {value:?}");
        spent
    };
    for _ in 0..per_round / 4 {
        once();
    }
    let mut medians: Vec<u128> = (0..ROUNDS)
        .map(|_| {
            let mut round: Vec<u128> = (0..per_round).map(|_| once()).collect();
            round.sort_unstable();
            middle(&round)
        })
        .collect();
    medians.sort_unstable();
    (
        middle(&medians),
        medians.first().copied().unwrap_or_default(),
    )
}

/// One evaluation as the engine runs it (the program compiled, run and rendered each time), on
/// five programs: the smallest, a small transform, an ordinary reshaping of a thousand rows, a
/// round trip of those rows through `tojson` and `fromjson`, and one that enters several hundred
/// thousand terms.
#[test]
#[ignore = "a measurement, not a law: run it in a release build and read what it prints"]
fn what_one_binding_evaluation_costs() {
    let hundred: Vec<u32> = (0..100).collect();
    let rows: Vec<Value> = (0..1_000_u32)
        .map(|n| json!({ "id": n, "qty": n % 7, "price": 3 + n % 11 }))
        .collect();
    let cases = [
        ("identity", ".", json!(1), PER_ROUND),
        ("map", ".a | map(. + 1)", json!({ "a": hundred }), PER_ROUND),
        (
            "rows",
            ".rows | map(select(.qty > 1) | {id, total: (.qty * .price)}) | sort_by(.total) | .[0:10]",
            json!({ "rows": rows }),
            PER_ROUND / 4,
        ),
        (
            "fromjson",
            "tojson | fromjson | .rows | length",
            json!({ "rows": rows }),
            PER_ROUND / 4,
        ),
        (
            "terms",
            "[range(100000) | . + 1] | add",
            json!(null),
            PER_ROUND / 40,
        ),
    ];
    let mut out = std::io::stderr().lock();
    for (name, program, input, per_round) in cases {
        let (median, fastest) = cost(program, &input, per_round);
        writeln!(
            out,
            "jq cost · {name} · median {median} ns · fastest round {fastest} ns · \
             {ROUNDS} rounds of {per_round}"
        )
        .expect("stderr takes a line");
    }
}

/// `program` compiled over the data kind `D`, with jaq's own definitions and natives.
fn compiled<D>(program: &str) -> Filter<D>
where
    D: for<'a> DataT<V<'a> = Val>,
{
    let defs = jaq_core::defs()
        .chain(jaq_std::defs())
        .chain(jaq_json::defs());
    let funs = jaq_core::funs()
        .chain(jaq_std::funs())
        .chain(jaq_json::funs());
    let arena = Arena::default();
    let file = File {
        code: program,
        path: (),
    };
    let Ok(modules) = Loader::new(defs).load(&arena, file) else {
        panic!("{program} loads");
    };
    let Ok(filter) = Compiler::default().with_funs(funs).compile(modules) else {
        panic!("{program} compiles");
    };
    filter
}

/// How many times jaq read its lookup table, which is how many times the guard would check.
static READS: AtomicU64 = AtomicU64::new(0);

/// A data kind that counts each read of the lookup table and checks nothing.
struct Counted(());

impl DataT for Counted {
    type V<'a> = Val;
    type Data<'a> = CountedLut<'a>;
}

#[derive(Clone, Copy)]
struct CountedLut<'a>(&'a Lut<Counted>);

impl<'a> HasLut<'a, Counted> for CountedLut<'a> {
    fn lut(&self) -> &'a Lut<Counted> {
        READS.fetch_add(1, Ordering::Relaxed);
        self.0
    }
}

/// The median of `rounds` timings of `work`, in nanoseconds.
fn median_ns(rounds: usize, mut work: impl FnMut()) -> u128 {
    let mut spent: Vec<u128> = (0..rounds)
        .map(|_| {
            let started = Instant::now();
            work();
            started.elapsed().as_nanos()
        })
        .collect();
    spent.sort_unstable();
    middle(&spent)
}

/// What the guard adds, in its two parts. The segment: one `guarded` call that evaluates
/// nothing, which is what every evaluation pays once. The check: one program that enters a few
/// million terms, compiled once over the guarded kind and once over jaq's unguarded one, each
/// run on a segment in turn; the difference, over the number of times jaq read its lookup
/// table, is what one check costs.
#[test]
#[ignore = "a measurement, not a law: run it in a release build and read what it prints"]
fn what_the_guard_costs() {
    let mut out = std::io::stderr().lock();
    let empty = median_ns(20_001, || {
        assert_eq!(guarded(|_| ()), Ok(()));
    });
    writeln!(
        out,
        "jq cost · the segment alone · median {empty} ns for one empty `guarded` call"
    )
    .expect("stderr takes a line");

    let program = "[range(1000000) | . + 1] | add";
    let (with_guard, unguarded, counted) = (
        compiled::<Guarded>(program),
        compiled::<JustLut<Val>>(program),
        compiled::<Counted>(program),
    );
    let ctx = Ctx::<Counted>::new(CountedLut(&counted.lut), Vars::new([]));
    assert_eq!(counted.id.run((ctx, Val::Null)).count(), 1);
    let reads = READS.load(Ordering::Relaxed);
    let (mut guarded_ns, mut unguarded_ns) = (Vec::new(), Vec::new());
    for _ in 0..15 {
        unguarded_ns.push(median_ns(1, || {
            let ran = guarded(|_| {
                let ctx = Ctx::<JustLut<Val>>::new(&unguarded.lut, Vars::new([]));
                unguarded.id.run((ctx, Val::Null)).count()
            });
            assert_eq!(ran, Ok(1));
        }));
        guarded_ns.push(median_ns(1, || {
            let ran = guarded(|segment| {
                let ctx = segment.ctx(&with_guard.lut, Vars::new([]));
                with_guard.id.run((ctx, Val::Null)).count()
            });
            assert_eq!(ran, Ok(1));
        }));
    }
    guarded_ns.sort_unstable();
    unguarded_ns.sort_unstable();
    let (checked, plain) = (middle(&guarded_ns), middle(&unguarded_ns));
    let a_check = checked.saturating_sub(plain) * 1_000 / u128::from(reads.max(1));
    writeln!(
        out,
        "jq cost · the check · `{program}` reads its lookup table {reads} times · median \
         {plain} ns unguarded, {checked} ns guarded, 15 runs each in turn · {a_check} ps a check"
    )
    .expect("stderr takes a line");
}
