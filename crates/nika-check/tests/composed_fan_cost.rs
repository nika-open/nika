// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! #2259 · a `for_each` over a child workflow whose items come from a task
//! output: the fan's `max_items` bounds the calls, and a child that cannot
//! spend costs nothing however many times it runs.

use nika_check::{CheckReport, check_composed};
use nika_schema::{ParseMode, parse, source::FileId};

const FREE_CHILD: &str = r#"nika: free-child
permits: { tools: ["nika:jq"] }
inputs:
  n: { type: integer, default: 1 }
tasks:
  double:
    invoke: { tool: "nika:jq", args: { input: { n: "${{ inputs.n }}" }, expression: ".n * 2" } }
outputs:
  value: { value: "${{ tasks.double.output }}" }
"#;

const PAID_CHILD: &str = r#"nika: paid-child
model: anthropic/claude-sonnet-4-6
inputs:
  n: { type: integer, default: 1 }
tasks:
  brief:
    infer: { prompt: "say ${{ inputs.n }}", max_tokens: 100 }
"#;

fn parent(cap: &str) -> String {
    format!(
        r#"nika: parent
permits: {{ tools: ["nika:jq"] }}
tasks:
  listed:
    invoke: {{ tool: "nika:jq", args: {{ input: [1, 2, 3], expression: "." }} }}
  calls:
    for_each:
      items: ${{{{ with.numbers }}}}
      max_parallel: 2{cap}
    with:
      numbers: ${{{{ tasks.listed.output }}}}
      n: ${{{{ item }}}}
    invoke:
      workflow: "./child.nika"
      args: {{ n: "${{{{ with.n }}}}" }}
"#
    )
}

fn composed(parent: &str, child: &str) -> CheckReport {
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("the parent parses");
    check_composed(&wf, "parent.nika", &mut |path| {
        path.ends_with("child.nika")
            .then(|| child.to_owned())
            .ok_or_else(|| format!("No such file or directory: {path}"))
    })
}

#[test]
fn a_free_child_costs_nothing_however_many_times_it_runs() {
    for cap in ["", "\n      max_items: 50"] {
        let report = composed(&parent(cap), FREE_CHILD);
        let cost = &report.cost;
        assert!(!cost.has_unbounded, "a $0 child is bounded at $0 ({cap:?})");
        assert!(cost.bounded_total_usd <= 0.0);
    }
}

#[test]
fn max_items_bounds_the_calls_of_a_paid_child() {
    let unbounded = composed(&parent(""), PAID_CHILD);
    assert!(
        unbounded.cost.has_unbounded,
        "an unknown count of a paid child is unbounded"
    );
    let capped = composed(&parent("\n      max_items: 50"), PAID_CHILD);
    let cost = &capped.cost;
    assert!(!cost.has_unbounded, "max_items: 50 bounds the calls");
    let one = composed(&parent("\n      max_items: 1"), PAID_CHILD);
    let single = one.cost.bounded_total_usd;
    assert!(single > 0.0, "a paid child is priced");
    assert!(
        (cost.bounded_total_usd - 50.0 * single).abs() < 1e-9,
        "fifty calls cost fifty times one: {} vs {single}",
        cost.bounded_total_usd
    );
}
