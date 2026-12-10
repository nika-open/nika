// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder law, judged through the real parser: the valid shapes of the spec's
//! fixtures name their folder and stay closed, each reserved entry and each closedness breach is
//! one `NIKA-AUTH-013` finding.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

fn parsed(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("the workflow parses")
}

fn details(yaml: &str) -> Vec<String> {
    let findings = scan(&parsed(yaml));
    assert!(
        findings
            .iter()
            .all(|f| f.code == StateFolderFinding::WIRE_CODE),
        "{findings:?}"
    );
    findings.into_iter().map(|f| f.detail).collect()
}

// ── The valid shapes of the spec's fixtures ──────────────────────────────

/// The closed page watch (fixture 074).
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

/// The closed page watch that also writes a report outside its folder (fixture 075).
const PAGE_WATCH_REPORT: &str = r#"nika: page-watch-report
const:
  page: "https://status.example.com/api/v2/summary.json"
permits:
  tools: ["nika:fetch", "nika:read", "nika:write"]
  net: { http: ["status.example.com"] }
  fs:
    read: ["./.nika/state/page-watch-report/**"]
    write: ["./.nika/state/page-watch-report/**", "./out/**"]
tasks:
  page:
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.page }}", mode: raw }
  keep:
    with: { body: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/page-watch-report/last.json", content: "${{ with.body }}" }
  report:
    with: { changes: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./out/changes.json", content: "${{ with.changes }}" }
"#;

/// The closed cursor post, the folder entry beside a glob under it (fixture 076).
const CURSOR_POST: &str = r#"nika: cursor-post
const:
  api: "https://api.example.com/v1/changes"
permits:
  tools: ["nika:fetch", "nika:read", "nika:write"]
  net: { http: ["api.example.com"] }
  fs:
    read: ["./.nika/state/cursor-post/", "./.nika/state/cursor-post/**"]
    write: ["./.nika/state/cursor-post/cursor.json"]
tasks:
  last:
    on_error:
      recover: "{}"
    invoke:
      tool: "nika:read"
      args: { path: "./.nika/state/cursor-post/cursor.json" }
  next:
    with: { cursor: "${{ tasks.last.output }}" }
    invoke:
      tool: "nika:fetch"
      args:
        url: "${{ const.api }}"
        method: POST
        headers: { content-type: "application/json" }
        body: "${{ with.cursor }}"
        mode: raw
  keep:
    with: { answer: "${{ tasks.next.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/cursor-post/cursor.json", content: "${{ with.answer }}" }
"#;

/// An edit on a literal path in the own folder (fixture 103).
const EDIT_OWN: &str = r#"nika: snapshot-edit-own
const:
  page: "https://status.example.com/api/v2/summary.json"
permits:
  tools: ["nika:fetch", "nika:write", "nika:edit"]
  net: { http: ["status.example.com"] }
  fs:
    read: ["./.nika/state/snapshot-edit-own/**"]
    write: ["./.nika/state/snapshot-edit-own/**"]
tasks:
  page:
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.page }}", mode: raw }
  keep:
    with: { body: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/snapshot-edit-own/last.json", content: "${{ with.body }}" }
  mark:
    after: { keep: success }
    invoke:
      tool: "nika:edit"
      args: { path: "./.nika/state/snapshot-edit-own/last.json", find: "a", replace: "b" }
"#;

/// The own folder spelled without `./` and without its last `/` (fixture 104).
const CURSOR_BARE: &str = r#"nika: cursor-bare
const:
  api: "https://api.example.com/v1/changes"
permits:
  tools: ["nika:fetch", "nika:read", "nika:write"]
  net: { http: ["api.example.com"] }
  fs:
    read: [".nika/state/cursor-bare", ".nika/state/cursor-bare/**"]
    write: [".nika/state/cursor-bare/**"]
tasks:
  last:
    on_error:
      recover: "{}"
    invoke:
      tool: "nika:read"
      args: { path: ".nika/state/cursor-bare/cursor.json" }
  next:
    with: { cursor: "${{ tasks.last.output }}" }
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.api }}", method: POST, body: "${{ with.cursor }}", mode: raw }
  keep:
    with: { answer: "${{ tasks.next.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: ".nika/state/cursor-bare/cursor.json", content: "${{ with.answer }}" }
"#;

/// A model looks at an image the provider fetches by URL (fixture 106).
const VISION_URL: &str = r#"nika: vision-url-watch
model: mock/echo
const:
  page: "https://status.example.com/api/v2/summary.json"
permits:
  tools: ["nika:fetch", "nika:write"]
  net: { http: ["status.example.com"] }
  fs: { write: ["./.nika/state/vision-url-watch/**"] }
tasks:
  page:
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.page }}", mode: raw }
  look:
    infer:
      prompt: "What does this status badge say?"
      max_tokens: 200
      vision:
        - { source: url, url: "https://status.example.com/badge.png" }
  keep:
    with: { body: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/vision-url-watch/last.json", content: "${{ with.body }}" }
"#;

#[test]
fn the_valid_shapes_name_their_folder_stay_closed_and_draw_nothing() {
    for (label, yaml) in [
        ("074", PAGE_WATCH),
        ("075", PAGE_WATCH_REPORT),
        ("076", CURSOR_POST),
        ("103", EDIT_OWN),
        ("104", CURSOR_BARE),
        ("106", VISION_URL),
    ] {
        let wf = parsed(yaml);
        assert!(names_own_state_folder(&wf), "{label} names its own folder");
        assert!(closed(&wf), "{label} is closed: {:?}", scan(&wf));
        assert!(scan(&wf).is_empty(), "{label}: {:?}", scan(&wf));
    }
}

// ── A closed snapshot, and every way to break it ─────────────────────────

/// A closed snapshot: it fetches a page, keeps it in its own folder, and pings a webhook whose
/// URL is a secret only that `nika:notify` leaf receives.
const SNAPSHOT: &str = r#"nika: snap
model: mock/echo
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
  tools: ["nika:fetch", "nika:read", "nika:write", "nika:notify"]
  net: { http: ["status.example.com", "hooks.example.com"] }
  fs:
    read: ["./.nika/state/snap/**"]
    write: ["./.nika/state/snap/**", "./out/**"]
tasks:
  page:
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ const.page }}", mode: raw }
  keep:
    with: { body: "${{ tasks.page.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./.nika/state/snap/last.json", content: "${{ with.body }}" }
  ping:
    after: { keep: success }
    invoke:
      tool: "nika:notify"
      args: { channel: webhook, target: "${{ secrets.hook }}", message: "kept", severity: info }
"#;

/// The snapshot with `extra` appended: more tasks, or a top-level block after `tasks:`.
fn snapshot_with(extra: &str) -> String {
    format!("{SNAPSHOT}{extra}")
}

/// The snapshot with one `net.http` entry added.
fn snapshot_granting_host(host: &str) -> String {
    SNAPSHOT.replace(
        r#""hooks.example.com"]"#,
        &format!(r#""hooks.example.com", "{host}"]"#),
    )
}

#[test]
fn the_snapshot_itself_is_closed() {
    let wf = parsed(SNAPSHOT);
    assert!(names_own_state_folder(&wf));
    assert!(closed(&wf), "{:?}", scan(&wf));
    assert!(scan(&wf).is_empty());
}

/// Each case breaks one condition, so it draws exactly the rows named, in that order.
fn assert_breaches(label: &str, yaml: &str, expected: &[&str]) {
    let wf = parsed(yaml);
    assert!(
        names_own_state_folder(&wf),
        "{label} still names its folder"
    );
    assert!(!closed(&wf), "{label} is not closed");
    let rows = details(yaml);
    assert_eq!(rows.len(), expected.len(), "{label}: {rows:?}");
    for (row, want) in rows.iter().zip(expected) {
        assert!(
            row.contains("names its state folder `./.nika/state/snap/` and is not closed"),
            "{label}: {row}"
        );
        assert!(row.contains(want), "{label}: `{want}` missing from {row}");
    }
}

#[test]
fn each_envelope_breach_is_one_row() {
    let cases: [(&str, String, &str); 6] = [
        (
            "a read outside the folder",
            SNAPSHOT.replace(
                r#"read: ["./.nika/state/snap/**"]"#,
                r#"read: ["./.nika/state/snap/**", "./notes/**"]"#,
            ),
            "`permits.fs.read` entry `./notes/**` lies outside its state folder",
        ),
        (
            "an input",
            SNAPSHOT.replace(
                "const:\n",
                "inputs:\n  url: { type: string, default: \"x\" }\nconst:\n",
            ),
            "it declares `inputs:`",
        ),
        (
            "an empty inputs block",
            SNAPSHOT.replace("const:\n", "inputs: {}\nconst:\n"),
            "it declares `inputs:`",
        ),
        (
            "an exec program grant",
            SNAPSHOT.replace("permits:\n", "permits:\n  exec: [\"git\"]\n"),
            "it holds an `exec:` grant",
        ),
        (
            "an exec grant of any program",
            SNAPSHOT.replace("permits:\n", "permits:\n  exec: true\n"),
            "it holds an `exec:` grant",
        ),
        (
            "an output that reads an error message",
            snapshot_with("outputs:\n  why: ${{ tasks.page.error.message }}\n"),
            "`outputs.why` reads a task's error other than its `.error.code` (`tasks.page.error.message`)",
        ),
    ];
    for (label, yaml, want) in &cases {
        assert_breaches(label, yaml, &[*want]);
    }
}

/// The tasks each case appends to the snapshot, and the row each draws.
const TASK_BREACHES: [(&str, &str, &str); 17] = [
    (
        "an exec task",
        "  run:\n    exec: { command: [\"echo\", \"x\"] }\n",
        "task `run` is an `exec:` task",
    ),
    (
        "an mcp tool",
        "  ask:\n    invoke: { tool: \"mcp:search/query\", args: { q: \"status\" } }\n",
        "task `ask` invokes the `mcp:` tool `mcp:search/query`, outside the closed list",
    ),
    (
        "an agent task",
        "  sum:\n    agent: { prompt: \"Summarize\", tools: [\"nika:jq\"] }\n",
        "task `sum` is an `agent:` task",
    ),
    (
        "a child workflow",
        "  child:\n    invoke: { workflow: \"./child.nika\" }\n",
        "task `child` calls a child workflow",
    ),
    (
        "a person's answer",
        "  ask:\n    invoke: { tool: \"nika:prompt\", args: { message: \"Keep?\" } }\n",
        "task `ask` invokes `nika:prompt` (an answer is a person's value)",
    ),
    (
        "a tool outside the list",
        "  cost:\n    invoke: { tool: \"nika:inspect\", args: { what: cost } }\n",
        "task `cost` invokes `nika:inspect`, outside the closed list",
    ),
    (
        "a secret in a fetch",
        "  probe:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://status.example.com/x\", headers: { x-api-key: \"${{ secrets.hook }}\" } } }\n",
        "task `probe` receives a secret",
    ),
    (
        "a read of the leaf",
        "  trace:\n    with: { answer: \"${{ tasks.ping.output }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.answer }}\" } }\n",
        "task `trace` reads the `nika:notify` leaf `ping`",
    ),
    (
        "a wait on the leaf",
        "  done:\n    after: { ping: failure }\n    invoke: { tool: \"nika:log\", args: { message: \"failed\" } }\n",
        "task `done` waits on the `nika:notify` leaf `ping`",
    ),
    (
        "a recovery from the leaf",
        "  trace:\n    on_error: { recover: \"${{ tasks.ping.status }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"done\" } }\n",
        "task `trace` recovers from the `nika:notify` leaf `ping`",
    ),
    (
        "an error message",
        "  why:\n    after: { page: failure }\n    with: { why: \"${{ tasks.page.error.message }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.why }}\" } }\n",
        "task `why` reads a task's error other than its `.error.code` (`tasks.page.error.message`)",
    ),
    (
        "a whole error",
        "  why:\n    after: { page: failure }\n    with: { why: \"${{ tasks.page.error }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.why }}\" } }\n",
        "(`tasks.page.error`)",
    ),
    (
        "a vision file",
        "  look:\n    infer:\n      prompt: \"What changed?\"\n      max_tokens: 200\n      vision:\n        - { source: file, path: \"./.nika/state/snap/shot.png\" }\n",
        "task `look` reads a file into a prompt",
    ),
    (
        "a prompt file",
        "  draft:\n    infer:\n      prompt: { file: \"./prompts/watch.md\" }\n      max_tokens: 200\n",
        "task `draft` reads a file into a prompt",
    ),
    (
        "a project connection",
        "  api:\n    invoke: { tool: \"nika:fetch\", args: { connection: api, path: \"/status\", mode: raw } }\n",
        "task `api` uses a project connection",
    ),
    (
        "an edit outside the folder",
        "  note:\n    invoke: { tool: \"nika:edit\", args: { path: \"./notes.md\", find: \"a\", replace: \"b\" } }\n",
        "task `note` edits a path outside its own state folder",
    ),
    (
        "a secret in a literal fan-out list",
        "  fan:\n    for_each: { items: [\"${{ secrets.hook }}\"] }\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://status.example.com/${{ item }}\" } }\n",
        "task `fan` receives a secret",
    ),
];

#[test]
fn each_task_breach_is_one_row() {
    for (label, task, want) in TASK_BREACHES {
        assert_breaches(label, &snapshot_with(task), &[want]);
    }
}

/// A task appended to the snapshot that reads `READ` after the page failed.
const READS_AFTER_FAILURE: &str = "  why:\n    after: { page: failure }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ READ }}\" } }\n";

#[test]
fn a_read_of_unknown_shape_counts_as_an_error_read() {
    let row = "task `why` reads a task's error other than its `.error.code`";
    for (read, want) in [
        ("tasks.page", "(the whole record `tasks.page`)"),
        (
            "(true ? tasks.page : tasks.page).error.message",
            "(a member or index of a computed value that holds a task's record, the whole \
             record `tasks.page`)",
        ),
        (
            "tasks.page.error[const.f].code",
            "(a field of `tasks.page` chosen by an index that is not a name)",
        ),
    ] {
        let task = READS_AFTER_FAILURE.replace("READ", read);
        let want = format!("{row} {want}");
        assert_breaches(read, &snapshot_with(&task), &[want.as_str()]);
    }
}

/// The snapshot whose `nika:notify` leaf `ping` joins the group `pings`.
fn snapshot_with_leaf_in_group(extra: &str) -> String {
    snapshot_with(extra).replace(
        "  ping:\n    after: { keep: success }\n",
        "  ping:\n    group: pings\n    after: { keep: success }\n",
    )
}

#[test]
fn a_group_read_of_the_notify_leaf_reads_the_leaf() {
    let probe = "  probe:\n    with: { all: \"${{ group.pings }}\" }\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://status.example.com/x\", method: POST, body: \"${{ with.all }}\" } }\n";
    let yaml = snapshot_with_leaf_in_group(probe);
    assert!(yaml.contains("group: pings"), "the leaf joins the group");
    assert_breaches(
        "a fetch that reads the leaf's group",
        &yaml,
        &[
            "task `probe` reads the `nika:notify` leaf `ping` that receives a secret",
            "task `probe` reads a task's error other than its `.error.code` (the group fold \
             `group.pings`)",
        ],
    );
    // A read that names no task by a literal may read the leaf too.
    let any = "  probe:\n    with: { s: \"${{ tasks[const.t].status }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.s }}\" } }\n";
    assert_breaches(
        "a task chosen by a computed index",
        &snapshot_with(any),
        &[
            "task `probe` reads the `nika:notify` leaf `ping`",
            "task `probe` reads a task's error other than its `.error.code` (`tasks` read whole",
        ],
    );
}

#[test]
fn one_members_status_through_a_group_of_other_tasks_stays_closed() {
    let yaml = snapshot_with(
        "  probe:\n    with: { s: \"${{ group.pages[0].status }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.s }}\" } }\n",
    )
    .replace(
        "  page:\n    invoke:\n",
        "  page:\n    group: pages\n    invoke:\n",
    );
    assert!(yaml.contains("group: pages"));
    let wf = parsed(&yaml);
    assert!(closed(&wf), "{:?}", scan(&wf));
}

#[test]
fn a_skill_breaks_the_agent_rule_and_the_file_rule() {
    let task = "  sum:\n    agent:\n      prompt: \"Summarize\"\n      tools: [\"nika:jq\"]\n      skills: [\"./.nika/state/snap/skills/s/SKILL.md\"]\n";
    assert_breaches(
        "a skill",
        &snapshot_with(task),
        &[
            "task `sum` is an `agent:` task",
            "task `sum` reads a file into a prompt",
        ],
    );
}

#[test]
fn a_write_that_may_not_overwrite_stays_in_the_folder() {
    let outside = |overwrite: &str| {
        snapshot_with(&format!(
            "  mark:\n    invoke: {{ tool: \"nika:write\", args: {{ path: \"./out/x.txt\", content: \"kept\", overwrite: {overwrite} }} }}\n"
        ))
    };
    // `yes` and a quoted `"true"` are strings, and a number is not `true`.
    for overwrite in ["false", "yes", "\"true\"", "1"] {
        assert_breaches(
            overwrite,
            &outside(overwrite),
            &["task `mark` writes outside its own state folder with an `overwrite:`"],
        );
    }
    // The parsed boolean decides: every spelling YAML 1.2 reads as `true` is the default.
    for overwrite in ["true", "True", "TRUE"] {
        assert!(closed(&parsed(&outside(overwrite))), "{overwrite}");
    }
    let inside = snapshot_with(
        "  lock:\n    invoke: { tool: \"nika:write\", args: { path: \"./.nika/state/snap/lock.txt\", content: \"kept\", overwrite: false } }\n",
    );
    assert!(closed(&parsed(&inside)), "{:?}", scan(&parsed(&inside)));
}

#[test]
fn a_loopback_host_is_one_row() {
    for host in [
        "127.0.0.1",
        "localhost",
        "::1",
        "api.localhost",
        "LocalHost.",
    ] {
        let want = format!("`net.http` entry `{host}` names a loopback host");
        assert_breaches(host, &snapshot_granting_host(host), &[want.as_str()]);
    }
    for host in ["localhost.example.com", "api.example.com", "10.0.0.1"] {
        let wf = parsed(&snapshot_granting_host(host));
        assert!(closed(&wf), "{host}: {:?}", scan(&wf));
    }
}

#[test]
fn what_a_closed_workflow_may_still_do() {
    for (label, extra) in [
        (
            "the error code",
            "  why:\n    after: { page: failure }\n    with: { code: \"${{ tasks.page.error.code }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.code }}\" } }\n",
        ),
        (
            "the error code by index",
            "  why:\n    after: { page: failure }\n    with: { code: \"${{ tasks.page.error['code'] }}\" }\n    invoke: { tool: \"nika:log\", args: { message: \"${{ with.code }}\" } }\n",
        ),
        (
            "the leaf read by the outputs",
            "outputs:\n  pinged: ${{ tasks.ping.status }}\n",
        ),
        (
            "a model through its API",
            "  sum:\n    with: { body: \"${{ tasks.page.output }}\" }\n    infer: { prompt: \"Summarize: ${{ with.body }}\", max_tokens: 200 }\n",
        ),
        (
            "an edit in its own folder",
            "  mark:\n    invoke: { tool: \"nika:edit\", args: { path: \"./.nika/state/snap/last.json\", find: \"a\", replace: \"b\" } }\n",
        ),
    ] {
        let wf = parsed(&snapshot_with(extra));
        assert!(closed(&wf), "{label}: {:?}", scan(&wf));
    }
    let no_exec = parsed(&SNAPSHOT.replace("permits:\n", "permits:\n  exec: false\n"));
    assert!(closed(&no_exec), "{:?}", scan(&no_exec));
}

#[test]
fn the_breaches_follow_the_order_of_the_conditions() {
    let yaml = SNAPSHOT
        .replace("const:\n", "inputs: {}\nconst:\n")
        .replace("permits:\n", "permits:\n  exec: true\n")
        .replace(
            r#"read: ["./.nika/state/snap/**"]"#,
            r#"read: ["./notes/**", "./.nika/state/snap/**"]"#,
        )
        .replace(r#""hooks.example.com"]"#, r#""hooks.example.com", "::1"]"#)
        + "  why:\n    with: { why: \"${{ tasks.page.error.message }}\" }\n    invoke: { tool: \"mcp:log/write\", args: { m: \"${{ with.why }}\" } }\n";
    assert_breaches(
        "every condition at once",
        &yaml,
        &[
            "`permits.fs.read` entry `./notes/**`",
            "it declares `inputs:`",
            "it holds an `exec:` grant",
            "task `why` invokes the `mcp:` tool `mcp:log/write`",
            "`net.http` entry `::1`",
            "task `why` reads a task's error",
        ],
    );
}

// ── Reserved entries ─────────────────────────────────────────────────────

/// A workflow named `snap` whose write grant is `ENTRY`, and which writes outside every state
/// folder.
const GRANT: &str = r#"nika: snap
permits:
  tools: ["nika:write"]
  fs: { write: ["ENTRY"] }
tasks:
  keep:
    invoke: { tool: "nika:write", args: { path: "./out/a.json", content: "x" } }
"#;

#[test]
fn every_entry_that_reaches_a_state_folder_but_the_own_entry_is_one_row() {
    for entry in [
        "./.nika/state/other/**",
        "./.nika/state/snap/../snap/**",
        "./.nika/state/./snap/**",
        "./.nika/state/snap//x.json",
        "./.nika/state/${{ const.me }}/**",
        "./.NIKA/State/snap/**",
        "./.nika/\u{17F}tate/snap/**",
        "./sub/.nika/state/snap/**",
        "./out/../.nika/state/snap/**",
        ".nika/state",
    ] {
        let yaml = GRANT.replace("ENTRY", entry);
        assert!(!names_own_state_folder(&parsed(&yaml)), "{entry}");
        let rows = details(&yaml);
        assert_eq!(rows.len(), 1, "{entry}: {rows:?}");
        let row = rows.first().map_or("", String::as_str);
        assert!(
            row.contains(&format!(
                "`permits.fs.write` entry `{entry}` reaches a `.nika/state` folder"
            )),
            "{entry}: {row}"
        );
    }
}

#[test]
fn a_reserved_read_entry_names_its_kind() {
    let yaml = GRANT.replace(
        r#"fs: { write: ["ENTRY"] }"#,
        r#"fs: { read: ["./.nika/state/page-watch/**"], write: ["./out/**"] }"#,
    );
    let rows = details(&yaml);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows.iter().all(|r| r.contains("`permits.fs.read` entry")));
}

#[test]
fn the_own_entry_and_a_wide_glob_reach_nothing_reserved() {
    for entry in [
        "./**",
        ".nika/**",
        "./.nika/traces/**",
        "./out/**",
        "./.nika/state/snap/**",
        ".nika/state/snap",
        "./.nika/state/snap/",
    ] {
        let yaml = GRANT.replace("ENTRY", entry);
        assert!(details(&yaml).is_empty(), "{entry}");
    }
    let both = GRANT.replace(
        "\"ENTRY\"",
        "\"./.nika/state/snap/**\", \"./.nika/state/other/**\"",
    );
    let rows = details(&both);
    assert_eq!(
        rows.len(),
        1,
        "the own entry stays, the other one is refused: {rows:?}"
    );
    assert!(closed(&parsed(&both)));
}

#[test]
fn a_workflow_without_a_folder_is_never_closed_in_this_sense() {
    let plain = parsed("nika: plain\ntasks:\n  a:\n    invoke: { tool: \"nika:uuid\" }\n");
    assert!(scan(&plain).is_empty());
    assert!(!names_own_state_folder(&plain));
    assert!(!closed(&plain));
    let wide = parsed(&GRANT.replace("ENTRY", "./**"));
    assert!(!names_own_state_folder(&wide));
    assert!(!closed(&wide));
}

#[test]
fn a_name_that_yaml_1_1_read_as_a_boolean_is_a_name() {
    let yaml = GRANT
        .replace("nika: snap", "nika: on")
        .replace("ENTRY", "./.nika/state/on/**");
    let wf = parsed(&yaml);
    assert!(names_own_state_folder(&wf));
    assert!(closed(&wf), "{:?}", scan(&wf));
}

#[test]
fn a_finding_points_where_the_row_says() {
    let wf = parsed(&SNAPSHOT.replace("const:\n", "inputs: {}\nconst:\n"));
    let findings = scan(&wf);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings.first().map(|f| f.span), wf.inputs_key);
    let task = parsed(&snapshot_with(
        "  run:\n    exec: { command: [\"echo\", \"x\"] }\n",
    ));
    let findings = scan(&task);
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings.first().and_then(|f| f.task.as_deref()),
        Some("run")
    );
}
