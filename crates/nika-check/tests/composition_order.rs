// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! NIKA-SEC-015 across the composition wall: a child workflow call
//! stands for its closure (spec 14), so it is a net-effecting task when the
//! closure reaches the network and a shell when the closure holds an `exec:`.
//! A closure that breaks the order law by itself is refused at its call, and a
//! child the check cannot resolve is both ends (fail-closed). All sources come
//! from the injected reader of the public composed-check door: no filesystem,
//! no network, no effect.

use nika_check::{CheckReport, check, check_composed};
use nika_schema::{ParseMode, parse, source::FileId};

const PARENT: &str = "parent.nika";

/// A child that runs its argument through a shell.
const CHILD_SHELL: &str = r#"nika: shell
permits: { exec: ["echo"] }
inputs:
  body: { type: string, required: true }
tasks:
  act:
    exec: { command: ["echo", "${{ inputs.body }}"] }
"#;

/// A child that fetches a page and returns it.
const CHILD_FETCHER: &str = r#"nika: fetcher
permits: { tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  page:
    invoke: { tool: "nika:fetch", args: { url: "https://example.com/data" } }
outputs:
  text: { value: "${{ tasks.page.output }}", type: string }
"#;

/// A child that fetches a page and runs it through a shell itself.
const CHILD_FETCH_SHELL: &str = r#"nika: fetch-shell
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  page:
    invoke: { tool: "nika:fetch", args: { url: "https://example.com/data" } }
  act:
    with: { body: "${{ tasks.page.output }}" }
    exec: { command: ["echo", "${{ with.body }}"] }
"#;

/// A child that brings nothing in and runs nothing: a model summary.
const CHILD_PURE: &str = r#"nika: pure
model: mock/echo
permits: {}
inputs:
  body: { type: string, required: true }
tasks:
  brief:
    infer: { prompt: "two sentences on ${{ inputs.body }}", max_tokens: 64 }
"#;

/// A fetch whose page the call at `{target}` receives (the spec's
/// `deep/composition/018`).
const PARENT_FETCH_THEN_CALL: &str = r#"nika: parent
permits:
  exec: ["echo"]
  tools: ["nika:fetch"]
  net: { http: ["example.com"] }
tasks:
  fetch_page:
    invoke: { tool: "nika:fetch", args: { url: "https://example.com/data" } }
  run_child:
    with: { body: "${{ tasks.fetch_page.output }}" }
    invoke: { workflow: "{target}", args: { body: "${{ with.body }}" } }
"#;

fn parsed(source: &str) -> nika_schema::raw::RawWorkflow {
    parse(source, FileId::new(0), ParseMode::Strict).expect("the fixture parses")
}

/// The composed check over `parent`, its files served from `files`.
fn composed(parent: &str, files: &[(&str, &str)]) -> CheckReport {
    check_composed(&parsed(parent), PARENT, &mut |path| {
        files
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, text)| (*text).to_owned())
            .ok_or_else(|| format!("No such file or directory: {path}"))
    })
}

/// Every order refusal as `(source, sink)`, in report order.
fn routes(report: &CheckReport) -> Vec<(&str, &str)> {
    report
        .order_findings
        .iter()
        .map(|f| (f.source.as_str(), f.sink.as_str()))
        .collect()
}

/// The one coded row of the unified list, on `task`.
fn coded_row_on(report: &CheckReport, task: &str) {
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.code.as_deref() == Some("NIKA-SEC-015")
                && f.kind == "order"
                && f.task.as_deref() == Some(task)),
        "{:?}",
        report.findings
    );
    assert!(!report.is_clean(), "an unconditional law refuses the file");
}

#[test]
fn a_child_shell_downstream_of_a_fetch_is_refused() {
    let report = composed(
        &PARENT_FETCH_THEN_CALL.replace("{target}", "./shell.nika"),
        &[("shell.nika", CHILD_SHELL)],
    );
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert_eq!(routes(&report), [("fetch_page", "run_child")]);
    let detail = &report.order_findings[0].detail;
    assert!(detail.contains("`fetch_page` → `run_child`"), "{detail}");
    assert!(
        detail.contains("`./shell.nika` · task `act` is an `exec:`"),
        "the call is named through the child task behind it: {detail}"
    );
    coded_row_on(&report, "run_child");
}

#[test]
fn a_shell_downstream_of_a_fetching_child_is_refused() {
    let parent = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  run_child:
    invoke: { workflow: "./fetcher.nika" }
    returns: { object: { text: string } }
  act:
    with: { page: "${{ tasks.run_child.output.text }}" }
    exec: { command: ["echo", "${{ with.page }}"] }
"#;
    let report = composed(parent, &[("fetcher.nika", CHILD_FETCHER)]);
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert_eq!(routes(&report), [("run_child", "act")]);
    let detail = &report.order_findings[0].detail;
    assert!(detail.contains("`run_child` → `act`"), "{detail}");
    assert!(
        detail.contains("task `page` invokes `nika:fetch`"),
        "the source call is named through its fetch: {detail}"
    );
    coded_row_on(&report, "act");
}

#[test]
fn a_child_whose_own_shell_follows_its_fetch_refuses_the_call() {
    let parent = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  run_child:
    invoke: { workflow: "./fetch-shell.nika" }
"#;
    let report = composed(parent, &[("fetch-shell.nika", CHILD_FETCH_SHELL)]);
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert_eq!(routes(&report), [("run_child", "run_child")]);
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("task `act` runs a shell downstream of the network task `page`"),
        "the child's own route is the witness: {detail}"
    );
    coded_row_on(&report, "run_child");
}

#[test]
fn an_unresolvable_child_downstream_of_a_fetch_is_refused() {
    let report = composed(
        &PARENT_FETCH_THEN_CALL.replace("{target}", "./missing.nika"),
        &[],
    );
    assert!(
        report.composition.iter().any(|f| f.code == "NIKA-COMP-001"),
        "{:?}",
        report.composition
    );
    let found = routes(&report);
    assert!(
        found.contains(&("fetch_page", "run_child")),
        "the unread child may run a shell (fail-closed): {found:?}"
    );
    assert!(
        found.contains(&("run_child", "run_child")),
        "and may break the law by itself (fail-closed): {found:?}"
    );
    coded_row_on(&report, "run_child");
}

/// No false positive: a child that runs no shell is no sink, and a child
/// that reaches no network is no source.
#[test]
fn a_child_with_neither_end_is_clean() {
    let report = composed(
        &PARENT_FETCH_THEN_CALL.replace("{target}", "./pure.nika"),
        &[("pure.nika", CHILD_PURE)],
    );
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert!(
        report.order_findings.is_empty(),
        "{:?}",
        report.order_findings
    );

    // A fetching child whose page no shell receives, and a shell child that
    // nothing fetched reaches.
    let parent = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  run_child:
    invoke: { workflow: "./fetcher.nika" }
  act:
    exec: { command: ["echo", "independent"] }
  shell:
    invoke: { workflow: "./shell.nika", args: { body: "authored" } }
"#;
    let report = composed(
        parent,
        &[("fetcher.nika", CHILD_FETCHER), ("shell.nika", CHILD_SHELL)],
    );
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert!(
        report.order_findings.is_empty(),
        "{:?}",
        report.order_findings
    );
}

/// The reader-less check stays blind to children: one task's own bytes say
/// nothing of its child, so plain `check` makes no claim about the call.
#[test]
fn the_reader_less_check_stays_blind_to_children() {
    let parent = PARENT_FETCH_THEN_CALL.replace("{target}", "./shell.nika");
    let report = check(&parsed(&parent));
    assert!(report.composed_calls.is_empty());
    assert!(
        report.order_findings.is_empty(),
        "{:?}",
        report.order_findings
    );
}

/// The words follow what the check knows: a child it resolved RUNS a shell,
/// a child it cannot resolve MAY run one (fail-closed), and only that one
/// says so.
#[test]
fn only_an_unresolvable_child_may_run_a_shell() {
    let report = composed(
        &PARENT_FETCH_THEN_CALL.replace("{target}", "./missing.nika"),
        &[],
    );
    for f in &report.order_findings {
        assert!(
            f.detail.contains("may run a shell") && f.detail.contains("cannot resolve"),
            "an unresolved child is a guess, worded as one: {}",
            f.detail
        );
        assert!(
            !f.detail.contains("calls a workflow that runs a shell"),
            "{}",
            f.detail
        );
        assert!(
            !f.detail.contains("shells on content"),
            "the opening claim is a guess too: {}",
            f.detail
        );
    }
    assert_eq!(
        report.order_findings.len(),
        2,
        "{:?}",
        report.order_findings
    );
    let route = report
        .order_findings
        .iter()
        .find(|f| f.source == "fetch_page")
        .expect("the route into the call");
    assert!(
        route
            .detail
            .starts_with("the order law · `run_child` may shell on content `fetch_page` fetched"),
        "{}",
        route.detail
    );

    let report = composed(
        &PARENT_FETCH_THEN_CALL.replace("{target}", "./shell.nika"),
        &[("shell.nika", CHILD_SHELL)],
    );
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("calls a workflow that runs a shell"),
        "{detail}"
    );
    assert!(
        !detail.contains("may run a shell"),
        "a resolved child is no guess: {detail}"
    );

    let parent = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  run_child:
    invoke: { workflow: "./fetch-shell.nika" }
"#;
    let report = composed(parent, &[("fetch-shell.nika", CHILD_FETCH_SHELL)]);
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("runs a shell downstream of the network by itself")
            && !detail.contains("may run a shell"),
        "{detail}"
    );
}

/// A call the check cannot resolve, as the SOURCE of a route: the opening
/// says the content is what it may have fetched, never what it fetched,
/// and the repair names what the call returns, not a fetched value.
#[test]
fn an_unresolvable_source_may_fetch() {
    let parent = r#"nika: parent
permits: { exec: ["echo"] }
tasks:
  run_child:
    invoke: { workflow: "./missing.nika" }
  act:
    with: { page: "${{ tasks.run_child.output }}" }
    exec: { command: ["echo", "${{ with.page }}"] }
"#;
    let report = composed(parent, &[]);
    let route = report
        .order_findings
        .iter()
        .find(|f| f.source == "run_child" && f.sink == "act")
        .expect("the route out of the call");
    assert!(
        route
            .detail
            .starts_with("the order law · `act` shells on content `run_child` may have fetched"),
        "{}",
        route.detail
    );
    assert!(
        !route.detail.contains("`run_child` fetched"),
        "{}",
        route.detail
    );
    assert!(
        route
            .detail
            .contains("cut the route so what `run_child` returns never reaches `act`")
            && !route.detail.contains("the fetched value"),
        "the repair names no fetch the check never saw: {}",
        route.detail
    );
}

/// A child that breaks the law by itself AND calls a workflow the check
/// cannot resolve: the refusal names the violation the check knows, never
/// the guess.
#[test]
fn a_known_violation_outranks_an_unresolved_grandchild() {
    let child = r#"nika: fetch-shell-ghost
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  ghost:
    invoke: { workflow: "./missing.nika" }
  page:
    invoke: { tool: "nika:fetch", args: { url: "https://example.com/data" } }
  act:
    with: { body: "${{ tasks.page.output }}" }
    exec: { command: ["echo", "${{ with.body }}"] }
"#;
    let parent = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  run_child:
    invoke: { workflow: "./fetch-shell-ghost.nika" }
"#;
    let report = composed(parent, &[("fetch-shell-ghost.nika", child)]);
    assert_eq!(routes(&report), [("run_child", "run_child")]);
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("calls a workflow that runs a shell downstream of the network by itself")
            && detail.contains("task `act` runs a shell downstream of the network task `page`"),
        "the known route is the witness: {detail}"
    );
    assert!(
        !detail.contains("may run a shell") && !detail.contains("cannot resolve"),
        "a resolved child's own violation is no guess: {detail}"
    );
    coded_row_on(&report, "run_child");
}

/// A child that runs a shell AND calls a workflow the check cannot resolve
/// first: the call's shell is the one the check knows.
#[test]
fn a_known_shell_outranks_an_unresolved_grandchild() {
    let child = r#"nika: ghost-shell
permits: { exec: ["echo"] }
inputs:
  body: { type: string, required: true }
tasks:
  ghost:
    invoke: { workflow: "./missing.nika" }
  act:
    exec: { command: ["echo", "${{ inputs.body }}"] }
"#;
    let report = composed(
        &PARENT_FETCH_THEN_CALL.replace("{target}", "./ghost-shell.nika"),
        &[("ghost-shell.nika", child)],
    );
    let route = report
        .order_findings
        .iter()
        .find(|f| f.source == "fetch_page" && f.sink == "run_child")
        .expect("the route into the call");
    assert!(
        route
            .detail
            .starts_with("the order law · `run_child` shells on content `fetch_page` fetched")
            && route.detail.contains(
                "`run_child` calls a workflow that runs a shell: `./ghost-shell.nika` · task \
                 `act` is an `exec:`"
            ),
        "{}",
        route.detail
    );
    assert!(
        !route.detail.contains("may run a shell") && !route.detail.contains("may shell"),
        "{}",
        route.detail
    );
}

/// A child whose task graph does not analyse (here its only task waits on
/// itself) reads and parses, yet nothing of its closure can be derived: it
/// is unresolved, so the call is both ends (spec 10's one list; the spec's
/// `deep/composition/020`).
#[test]
fn a_child_whose_graph_does_not_analyse_is_refused_at_its_call() {
    let bad = r#"nika: bad
model: mock/echo
tasks:
  brief:
    after: { brief: success }
    infer: { prompt: "Two sentences on the release." }
"#;
    let parent = r#"nika: parent
permits: {}
tasks:
  run_child:
    invoke: { workflow: "./bad.nika" }
"#;
    let report = composed(parent, &[("bad.nika", bad)]);
    assert_eq!(routes(&report), [("run_child", "run_child")]);
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("does not analyze") && detail.contains("may run a shell"),
        "{detail}"
    );
    assert!(
        detail.contains("its own `nika check` refuses it with NIKA-"),
        "the child's own finding is named: {detail}"
    );
    coded_row_on(&report, "run_child");
}

/// #2333 · a child refused by its own check for a cause far from the order
/// law (a `nika:jq` program too deep) is named by that cause at its call.
#[test]
fn a_child_refused_by_its_own_check_is_named_by_its_finding() {
    use std::fmt::Write as _;
    let branches = (1..200).fold(String::new(), |mut out, i| {
        let _ = write!(out, " elif . == {i} then \"v{i}\"");
        out
    });
    let deep = format!(
        "nika: deep\npermits: {{ tools: [\"nika:jq\"] }}\ntasks:\n  pick:\n    invoke:\n      tool: \"nika:jq\"\n      args:\n        input: 1\n        expression: 'if . == 0 then \"v0\"{branches} else \"other\" end'\n"
    );
    let parent = r#"nika: parent
permits: {}
tasks:
  run_child:
    invoke: { workflow: "./deep.nika" }
"#;
    let report = composed(parent, &[("deep.nika", &deep)]);
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("its own `nika check` refuses it with NIKA-VAR-005"),
        "the depth refusal is named at the call: {detail}"
    );
}

/// A `for_each:` call stands for its closure on every item: a sink when the
/// child runs a shell, a source when the child reaches the network.
#[test]
fn a_for_each_call_stands_for_its_closure() {
    let sink = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  fetch_page:
    invoke: { tool: "nika:fetch", args: { url: "https://example.com/data" } }
  run_child:
    after: { fetch_page: success }
    for_each: { items: ["one", "two"] }
    invoke: { workflow: "./shell.nika", args: { body: "${{ item }}" } }
"#;
    let report = composed(sink, &[("shell.nika", CHILD_SHELL)]);
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert_eq!(routes(&report), [("fetch_page", "run_child")]);

    let source = r#"nika: parent
permits: { exec: ["echo"], tools: ["nika:fetch"], net: { http: ["example.com"] } }
tasks:
  run_child:
    for_each: { items: ["one", "two"] }
    invoke: { workflow: "./fetcher.nika" }
  act:
    after: { run_child: success }
    exec: { command: ["echo", "done"] }
"#;
    let report = composed(source, &[("fetcher.nika", CHILD_FETCHER)]);
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert_eq!(routes(&report), [("run_child", "act")]);
}

/// An `mcp:` tool inside the child makes the call a net-effecting task (the
/// spec's `deep/composition/019`): its effects are its server's.
#[test]
fn an_mcp_tool_inside_a_child_makes_the_call_a_source() {
    let searcher = r#"nika: searcher
permits: { tools: ["mcp:search/query"] }
tasks:
  search:
    invoke: { tool: "mcp:search/query", args: { q: "nika release notes" } }
outputs:
  hits: { value: "${{ tasks.search.output }}", type: string }
"#;
    let parent = r#"nika: parent
permits: { exec: ["echo"], tools: ["mcp:search/query"] }
tasks:
  run_child:
    invoke: { workflow: "./searcher.nika" }
    returns: { object: { hits: string } }
  act:
    with: { hits: "${{ tasks.run_child.output.hits }}" }
    exec: { command: ["echo", "${{ with.hits }}"] }
"#;
    let report = composed(parent, &[("searcher.nika", searcher)]);
    assert!(report.composition.is_empty(), "{:?}", report.composition);
    assert_eq!(routes(&report), [("run_child", "act")]);
    let detail = &report.order_findings[0].detail;
    assert!(
        detail.contains("`./searcher.nika` · task `search`"),
        "{detail}"
    );
    coded_row_on(&report, "act");
}
