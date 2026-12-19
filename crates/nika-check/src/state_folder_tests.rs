// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder law through the whole check (spec 10 §The state folder · `NIKA-AUTH-013`):
//! the report lane, the verdict, the unified findings and the spec codes; the trifecta
//! exception for a closed workflow, which holds there and nowhere else; and the refusal of a
//! call to a child that names its folder.

use nika_schema::error::SpecCategory;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::raw::RawWorkflow;
use nika_schema::source::FileId;

use crate::CheckReport;

fn parsed(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("the workflow parses")
}

fn has_security_code(report: &CheckReport, code: &str) -> bool {
    (report.extra_conformance_codes().iter())
        .any(|c| c.to_string() == code && c.category == SpecCategory::SecurityError)
}

/// The closed page watch (fixture 074): read as if the state folder law were absent, the fetched
/// page reaching `keep` and `ping` ungated is the lethal trifecta.
const PAGE_WATCH: &str = r#"nika: page-watch
const:
  page: "https://status.example.com/api/v2/summary.json"
secrets:
  hook:
    source: env
    key: WATCH_WEBHOOK_URL
    egress:
      - to: "nika:notify"
        host_from_self: true
permits:
  tools: ["nika:fetch", "nika:read", "nika:jq", "nika:json_diff", "nika:write", "nika:notify"]
  net: { http: ["status.example.com", "hooks.example.com"] }
  fs:
    read: ["./.nika/state/page-watch/**"]
    write: ["./.nika/state/page-watch/**"]
tasks:
  page:
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.page }}", mode: raw }
  last:
    on_error:
      recover: "{}"
    invoke:
      tool: "nika:read"
      args: { path: "./.nika/state/page-watch/last.json" }
  parsed:
    with:
      old: ${{ tasks.last.output }}
      new: ${{ tasks.page.output }}
    invoke:
      tool: "nika:jq"
      args:
        input: { old: "${{ with.old }}", new: "${{ with.new }}" }
        expression: "{ old: (.old | fromjson), new: (.new | fromjson) }"
  diff:
    with:
      old: ${{ tasks.parsed.output.old }}
      new: ${{ tasks.parsed.output.new }}
    invoke:
      tool: "nika:json_diff"
      args: { before: "${{ with.old }}", after: "${{ with.new }}" }
  keep:
    after: { diff: success }
    with: { body: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/page-watch/last.json", content: "${{ with.body }}" }
  ping:
    with: { changes: "${{ tasks.diff.output }}" }
    when: ${{ size(with.changes) > 0 }}
    invoke:
      tool: "nika:notify"
      args:
        channel: webhook
        target: "${{ secrets.hook }}"
        message: "The status page changed: ${{ with.changes }}"
        severity: info
"#;

#[test]
fn a_closed_workflow_reads_its_own_folder_as_no_private_read() {
    let report = crate::check(&parsed(PAGE_WATCH));
    assert!(
        report.state_folder_findings.is_empty(),
        "{:?}",
        report.state_folder_findings
    );
    assert!(
        report.trifecta_findings.is_empty(),
        "in a closed workflow its own state-folder read is not the private-read leg: {:?}",
        report.trifecta_findings
    );
    assert!(
        !(report.findings.iter()).any(|f| f.kind == "state_folder" || f.kind == "trifecta"),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_workflow_that_is_not_closed_keeps_both_refusals() {
    // A read outside the folder (fixture 077): not closed, so naming the folder is refused, and
    // every read is a private read again.
    let yaml = PAGE_WATCH.replace(
        r#"read: ["./.nika/state/page-watch/**"]"#,
        r#"read: ["./.nika/state/page-watch/**", "./notes/**"]"#,
    );
    let report = crate::check(&parsed(&yaml));
    assert!(!report.is_clean());
    assert_eq!(
        report.state_folder_findings.len(),
        1,
        "{:?}",
        report.state_folder_findings
    );
    assert!(
        !report.trifecta_findings.is_empty(),
        "everywhere else the laws read as if the section were absent"
    );
    let row = (report.findings.iter())
        .find(|f| f.kind == "state_folder")
        .expect("the unified row");
    assert_eq!(row.code.as_deref(), Some("NIKA-AUTH-013"));
    assert_eq!(row.gate, "STATE");
    assert!(row.span.is_some(), "the row points at the grant");
    assert!(has_security_code(&report, "NIKA-AUTH-013"));
    assert!(has_security_code(&report, "NIKA-SEC-009"));
}

#[test]
fn the_own_folder_of_another_workflow_counts_as_a_private_read() {
    // The exception is the closed workflow's own folder: another workflow's folder is refused,
    // and the trifecta still reads it.
    let yaml = PAGE_WATCH.replace("nika: page-watch\n", "nika: page-watch-two\n");
    let report = crate::check(&parsed(&yaml));
    assert!(
        (report.state_folder_findings.iter())
            .any(|f| f.detail.contains("reaches a `.nika/state` folder")),
        "{:?}",
        report.state_folder_findings
    );
    assert!(!report.trifecta_findings.is_empty());
}

/// A parent with a wide write grant (fixture 105): `./**` never reaches a state folder.
const PARENT: &str = r#"nika: watch-parent
permits:
  tools: ["nika:fetch", "nika:write"]
  net: { http: ["status.example.com"] }
  fs: { write: ["./**"] }
tasks:
  watch:
    invoke:
      workflow: "./child.nika"
"#;

/// A closed child that names its state folder, valid on its own.
const CLOSED_CHILD: &str = r#"nika: watch-child
const:
  page: "https://status.example.com/api/v2/summary.json"
permits:
  tools: ["nika:fetch", "nika:write"]
  net: { http: ["status.example.com"] }
  fs: { write: ["./.nika/state/watch-child/**"] }
tasks:
  page:
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.page }}", mode: raw }
  keep:
    with: { body: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/watch-child/last.json", content: "${{ with.body }}" }
"#;

/// A pure-compute child that names no state folder.
const PLAIN_CHILD: &str = r#"nika: plain-child
permits:
  tools: ["nika:uuid"]
tasks:
  stamp:
    invoke:
      tool: "nika:uuid"
"#;

/// A middle workflow that only calls the child.
const MIDDLE: &str = r#"nika: middle
tasks:
  call:
    invoke:
      workflow: "./child.nika"
"#;

fn composed(parent: &str, files: &[(&str, &'static str)]) -> CheckReport {
    crate::check_composed(&parsed(parent), "parent.nika", &mut |path| {
        (files.iter())
            .find(|(name, _)| *name == path)
            .map(|(_, text)| (*text).to_owned())
            .ok_or_else(|| format!("no file at {path}"))
    })
}

#[test]
fn a_call_to_a_child_that_names_its_folder_is_refused() {
    let report = composed(PARENT, &[("child.nika", CLOSED_CHILD)]);
    let codes: Vec<&str> = report.composition.iter().map(|f| f.code).collect();
    assert_eq!(
        codes,
        ["NIKA-AUTH-013"],
        "the call stops at the refusal: {:?}",
        report.composition
    );
    assert!(!report.is_clean());
    assert!(has_security_code(&report, "NIKA-AUTH-013"));
    let row = (report.findings.iter())
        .find(|f| f.kind == "composition")
        .expect("the unified row");
    assert_eq!(row.code.as_deref(), Some("NIKA-AUTH-013"));
}

#[test]
fn a_call_that_reaches_such_a_child_further_down_is_refused() {
    let parent = PARENT.replace("./child.nika", "./middle.nika");
    let report = composed(
        &parent,
        &[("middle.nika", MIDDLE), ("child.nika", CLOSED_CHILD)],
    );
    assert!(
        (report.composition.iter()).any(|f| f.code == "NIKA-AUTH-013" && f.task == "watch"),
        "{:?}",
        report.composition
    );
}

#[test]
fn a_call_to_a_child_that_names_no_folder_is_not_refused_for_it() {
    let report = composed(PARENT, &[("child.nika", PLAIN_CHILD)]);
    assert!(
        report.composition.iter().all(|f| f.code != "NIKA-AUTH-013"),
        "{:?}",
        report.composition
    );
}

/// A child that names no folder of its own and writes another workflow's folder: its own check
/// refuses that grant, which the parent's `./**` contains.
const OTHER_FOLDER_CHILD: &str = r#"nika: other-child
permits:
  tools: ["nika:write"]
  fs: { write: ["./.nika/state/other/**"] }
tasks:
  keep:
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/other/last.json", content: "x" }
"#;

#[test]
fn a_call_to_a_child_that_holds_another_workflows_folder_is_refused() {
    let child = parsed(OTHER_FOLDER_CHILD);
    assert!(!crate::analyzer::state_folder::names_own_state_folder(
        &child
    ));
    assert!(
        !crate::analyzer::state_folder::scan(&child).is_empty(),
        "on its own, the child is refused"
    );
    let report = composed(PARENT, &[("child.nika", OTHER_FOLDER_CHILD)]);
    let codes: Vec<&str> = report.composition.iter().map(|f| f.code).collect();
    assert_eq!(
        codes,
        ["NIKA-AUTH-013"],
        "the call stops at the refusal: {:?}",
        report.composition
    );
    let detail = report.composition.first().map_or("", |f| f.detail.as_str());
    assert!(
        detail.contains("`other-child` holds a grant that reaches a `.nika/state` folder")
            && detail.contains("`./.nika/state/other/**`"),
        "{detail}"
    );
    assert!(!report.is_clean());
    assert!(has_security_code(&report, "NIKA-AUTH-013"));
}

/// The page watch keeping its memory in one file outside its state folder: every file it may
/// read is one it writes.
fn memory_watch() -> String {
    PAGE_WATCH
        .replace(
            r#"read: ["./.nika/state/page-watch/**"]"#,
            r#"read: ["./state/last.json"]"#,
        )
        .replace(
            r#"write: ["./.nika/state/page-watch/**"]"#,
            r#"write: ["./state/last.json"]"#,
        )
        .replace("./.nika/state/page-watch/last.json", "./state/last.json")
}

/// Whether the `NIKA-SEC-009` refusals propose the state folder before the gate: all of them,
/// or none, which mentions no state folder at all. The workflow must be refused.
fn proposes_the_state_folder(yaml: &str) -> bool {
    let report = crate::check(&parsed(yaml));
    let refusals = &report.trifecta_findings;
    assert!(!refusals.is_empty(), "the fixture is a trifecta: {yaml}");
    let first = |detail: &str| {
        let folder = detail.find("./.nika/state/page-watch/");
        folder.is_some() && folder < detail.find("a blocking `invoke: nika:prompt`")
    };
    let every = refusals.iter().all(|v| first(&v.detail));
    let none = !refusals.iter().any(|v| v.detail.contains(".nika/state"));
    assert!(every || none, "{refusals:?}");
    every
}

/// A workflow that could be closed and keeps one file of memory is told its own state folder
/// first, by its name, and where the binary says what closed means.
#[test]
fn a_workflow_that_could_be_closed_is_told_its_state_folder_first() {
    let yaml = memory_watch();
    assert!(proposes_the_state_folder(&yaml));
    let report = crate::check(&parsed(&yaml));
    let detail = &report.trifecta_findings[0].detail;
    assert!(
        detail.contains("(`./state/last.json`) is what it writes"),
        "{detail}"
    );
    assert!(detail.contains("nika explain NIKA-AUTH-013"), "{detail}");
}

/// The state folder is proposed to no workflow that could not be closed, nor for a person's
/// folder: there the refusal names the gate alone.
#[test]
fn a_workflow_that_cannot_be_closed_is_told_the_gate_alone() {
    let yaml = memory_watch();
    let with_task = |task: &str, tool: Option<&str>| {
        let added = yaml.replacen("tasks:\n", &format!("tasks:\n{task}"), 1);
        match tool {
            Some(tool) => {
                added.replace(r#""nika:notify"]"#, &format!(r#""nika:notify", "{tool}"]"#))
            }
            None => added,
        }
    };
    let cases = [
        (
            "inputs:",
            yaml.replacen(
                "tasks:\n",
                "inputs:\n  since: { type: string, default: \"x\" }\ntasks:\n",
                1,
            ),
        ),
        (
            "a prompt",
            with_task(
                "  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { message: \"go?\", \
                 mode: confirm, default: true }\n",
                Some("nika:prompt"),
            ),
        ),
        (
            "an agent",
            with_task(
                "  think:\n    agent: { prompt: \"go\", tools: [\"nika:read\"], max_turns: 2 }\n",
                None,
            ),
        ),
        (
            "a builtin outside the closed list",
            with_task(
                "  stamp:\n    invoke:\n      tool: \"nika:hash\"\n      args: { content: \"x\" }\n",
                Some("nika:hash"),
            ),
        ),
        (
            "a person's folder",
            yaml.replace(r#"["./state/last.json"]"#, r#"["./notes/**"]"#)
                .replace("./state/last.json", "./notes/last.json"),
        ),
    ];
    for (case, workflow) in cases {
        assert!(!proposes_the_state_folder(&workflow), "{case}");
    }
}
