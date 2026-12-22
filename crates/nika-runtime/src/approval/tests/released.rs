// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an answer releases beside the question it was given to: the constants and inputs the
//! gated tasks read, the outputs already settled that they read, and the permits they can use.
//! Each fixture stops a run at its gate, changes one of them, and resumes it.

use serde_json::json;

use super::binding::{
    Leg, answer_yes, assert_bound, assert_refused, pause_at_the_gate, pause_field, said_yes,
    written,
};
use super::*;

/// A confirm gate over a write whose path is a constant and whose text is an input. The question
/// names neither.
const VALUES_WF: &str = r#"nika: bound-values
const:
  target: "./out/approved.txt"
  unread: "one"
inputs:
  text: { type: string, required: false, default: "the approved note" }
permits:
  fs: { write: ["./out/approved.txt", "./out/other.txt"] }
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "Write the approved note?" }
  write_note:
    with: { go: "${{ tasks.approve.output }}" }
    when: "${{ with.go == true }}"
    invoke:
      tool: "nika:write"
      args: { path: "${{ const.target }}", content: "${{ inputs.text }}" }
"#;

/// `yaml` with `from` replaced by `to`, which must be there.
fn edited(yaml: &str, from: &str, to: &str) -> String {
    assert!(yaml.contains(from), "the fixture holds `{from}`");
    yaml.replace(from, to)
}

/// The refusal's sentence.
fn refusal_of(leg: &Leg) -> String {
    let error = leg.0.records["approve"].error.as_ref();
    error.expect("the typed refusal").message.clone()
}

/// The first leg of `yaml`, paused at `approve`, then `after` resumed with `approve=true`.
async fn paused_then_edited(yaml: &str, after: &str) -> (VecSink, Leg) {
    let first = pause_at_the_gate(yaml, vec![], Composed::default()).await;
    let resumed = answer_yes(
        after,
        &first,
        paused_from(&first),
        written(),
        Composed::default(),
    )
    .await;
    (first, resumed)
}

/// A constant a gated task reads decides what the answer writes: edited while the run waits, it
/// is another write than the one the answer was given to.
#[tokio::test]
async fn an_answer_never_binds_a_constant_edited_after_the_question() {
    let after = edited(
        VALUES_WF,
        "target: \"./out/approved.txt\"",
        "target: \"./out/other.txt\"",
    );
    let (first, resumed) = paused_then_edited(VALUES_WF, &after).await;
    assert_refused(&first, &resumed, "approval.content_mismatch", "write_note");
    assert!(
        refusal_of(&resumed).contains("`const.target`"),
        "the refusal names what changed: {}",
        refusal_of(&resumed)
    );
}

/// An input a gated task reads is bound like a constant.
#[tokio::test]
async fn an_answer_never_binds_an_input_given_another_value_after_the_question() {
    let after = edited(
        VALUES_WF,
        "\"the approved note\"",
        "\"another text entirely\"",
    );
    let (first, resumed) = paused_then_edited(VALUES_WF, &after).await;
    assert_refused(&first, &resumed, "approval.content_mismatch", "write_note");
    assert!(refusal_of(&resumed).contains("`inputs.text`"));
}

/// The file's `permits:` is what the answer lets the gated tasks reach: a write permit added while
/// the run waits is authority nobody was asked about, since the path of the write is a constant.
/// One that no gated task can use, or another order of the same list, is no change.
#[tokio::test]
async fn an_answer_never_binds_permits_a_gated_task_gained_after_the_question() {
    let after = edited(
        VALUES_WF,
        "\"./out/other.txt\"]",
        "\"./out/other.txt\", \"./out/added.txt\"]",
    );
    let (first, resumed) = paused_then_edited(VALUES_WF, &after).await;
    assert_refused(&first, &resumed, "approval.content_mismatch", "write_note");
    assert!(refusal_of(&resumed).contains("the permits task `write_note` uses have changed"));

    let fs = "fs: { write: [\"./out/approved.txt\", \"./out/other.txt\"] }";
    for same in [
        "fs: { write: [\"./out/other.txt\", \"./out/approved.txt\"] }",
        "fs: { write: [\"./out/approved.txt\", \"./out/other.txt\"], read: [\"./in/**\"] }\n  \
         exec: [\"git\"]",
    ] {
        let (first, resumed) = paused_then_edited(VALUES_WF, &edited(VALUES_WF, fs, same)).await;
        assert!(resumed.0.ok, "{same}: {:?}", resumed.0.records["approve"]);
        assert_bound(&first, &resumed);
    }
}

/// Unchanged, every value binds the answer; so does an edit to a constant no gated task reads.
#[tokio::test]
async fn an_answer_binds_over_unchanged_values_and_an_unread_constant() {
    for after in [
        VALUES_WF.to_owned(),
        edited(VALUES_WF, "unread: \"one\"", "unread: \"two\""),
    ] {
        let (first, resumed) = paused_then_edited(VALUES_WF, &after).await;
        assert!(resumed.0.ok, "the run completes");
        assert_bound(&first, &resumed);
        assert_eq!(resumed.2[1].input["path"], json!("./out/approved.txt"));
        assert_eq!(resumed.2[1].input["content"], json!("the approved note"));
    }
}

/// `draft` writes the text `write_note` sends; the question does not show it. `order` places the
/// gate after the draft or beside it.
fn drafted(word: &str, order: &str) -> String {
    format!(
        r#"nika: bound-upstream
permits:
  exec: ["echo"]
  fs: {{ write: ["./out/approved.txt"] }}
  tools: ["nika:prompt", "nika:write"]
tasks:
  draft:
    exec: {{ command: ["echo", "{word}"] }}
  approve:
{order}    invoke:
      tool: "nika:prompt"
      args: {{ mode: "confirm", message: "Write the draft?" }}
  write_note:
    with: {{ go: "${{{{ tasks.approve.output }}}}", text: "${{{{ tasks.draft.output }}}}" }}
    when: "${{{{ with.go == true }}}}"
    invoke:
      tool: "nika:write"
      args: {{ path: "./out/approved.txt", content: "${{{{ with.text }}}}" }}
"#
    )
}

/// An output already settled when the gate asked is part of what the answer releases, whether
/// its task runs in a wave before the gate or beside it: another output is another write.
#[tokio::test]
async fn an_answer_never_binds_a_settled_output_that_changed_after_the_question() {
    for order in ["    after: { draft: success }\n", ""] {
        let asked = drafted("one", order);
        let first = pause_at_the_gate(&asked, vec!["one\n"], Composed::default()).await;
        let resumed = answer_yes(
            &drafted("two", order),
            &first,
            paused_from(&first),
            (vec!["two\n"], written().1),
            Composed::default(),
        )
        .await;
        assert_refused(&first, &resumed, "approval.content_mismatch", "write_note");
        assert!(refusal_of(&resumed).contains("task `draft` was edited"));

        let honest = answer_yes(
            &asked,
            &first,
            paused_from(&first),
            written(),
            Composed::default(),
        )
        .await;
        assert!(honest.0.ok, "the unedited run completes");
        assert_eq!(honest.0.cache_hits, ["draft"]);
        assert_bound(&first, &honest);
        assert_eq!(honest.2[1].input["content"], json!("one"));
    }
}

/// A gate that decides itself (`default:`) over the same write, in a run whose last task fails:
/// its journal holds the decision and no pause.
const DECIDED_WF: &str = r#"nika: decided-values
const:
  target: "./out/approved.txt"
permits:
  fs: { write: ["./out/approved.txt", "./out/other.txt"] }
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "Write the approved note?", default: true }
  write_note:
    with: { go: "${{ tasks.approve.output }}" }
    when: "${{ with.go == true }}"
    invoke:
      tool: "nika:write"
      args: { path: "${{ const.target }}", content: "the approved note" }
"#;

/// The leg that decides `approve` and whose write fails, then `after` resumed over its journal.
async fn decided_then_edited(after: &str) -> (VecSink, Leg) {
    let seams = |plan, tool| Seams {
        shell: vec![],
        tool,
        pause: true,
        plan,
        answers: BTreeMap::new(),
        paused: None,
    };
    let failed = ToolResult::error("tc", "the disk is full");
    let (outcome, first, _) = run_composed(
        DECIDED_WF,
        seams(None, vec![said_yes(), failed]),
        Composed::default(),
    )
    .await;
    assert!(!outcome.ok, "the write failed");
    let resumed = run_composed(
        after,
        seams(Some(plan_from(&first)), written().1),
        Composed::default(),
    )
    .await;
    (first, resumed)
}

/// A decision the journal holds is bound like a paused answer: over another constant or other
/// permits it is not served, and the gate decides again, over the values as they are now. Here
/// its `default:` decides: the same policy, attested once more.
#[tokio::test]
async fn a_journaled_decision_never_carries_over_to_a_value_changed_after_it() {
    for (from, to, named) in [
        (
            "target: \"./out/approved.txt\"",
            "target: \"./out/other.txt\"",
            "const.target",
        ),
        (
            "\"./out/other.txt\"]",
            "\"./out/other.txt\", \"./out/added.txt\"]",
            "tasks.write_note.permits",
        ),
    ] {
        let (first, (outcome, sink, calls)) =
            decided_then_edited(&edited(DECIDED_WF, from, to)).await;
        assert!(outcome.ok, "{named}: {outcome:?}");
        assert!(outcome.cache_hits.is_empty(), "the gate is not served");
        let decided = |sink: &VecSink| {
            let of_the_gate = |e: &&nika_event::Event| str_field(e, "task") == Some("approve");
            let mut frames = (sink.events().iter()).filter(of_the_gate);
            let done = frames.find(|e| e.kind == EventKind::TaskCompleted);
            let released =
                done.and_then(|e| str_field(e, crate::resume::fields::APPROVAL_RELEASED));
            serde_json::from_str::<Value>(released.expect("the gate's record")).expect("JSON")
        };
        assert_ne!(
            decided(&first)["covers"][named],
            decided(&sink)["covers"][named]
        );
        let ds = super::decisions(&sink);
        assert_eq!((ds.len(), ds[0].source.as_str()), (1, "policy"));
        let names: Vec<&str> = calls.iter().map(|call| call.name.as_str()).collect();
        assert_eq!(names, ["nika:prompt", "nika:write"]);
    }
    let (_, resumed) = decided_then_edited(DECIDED_WF).await;
    assert!(resumed.0.ok, "over the same file the decision is served");
    assert_eq!(resumed.0.cache_hits, ["approve"]);
}

/// A confirm gate over a program whose output is read one line, one value.
const DECODED_WF: &str = r#"nika: bound-decode
permits:
  exec: ["echo"]
  tools: ["nika:prompt"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "List the recipients?" }
  list:
    with: { go: "${{ tasks.approve.output }}" }
    when: "${{ with.go == true }}"
    exec: { command: ["echo", "[1,2,3]"], decode: jsonl }
"#;

/// The way an output is read decides what the tasks after it are given: another `decode:` is
/// another task than the one the answer was given to, and the same file keeps its answer. The
/// question's own hash does not name the field: it is the one an earlier version journaled, so a
/// run that version paused on such a file is asked again, never told its file was edited.
#[tokio::test]
async fn an_answer_never_binds_an_output_read_another_way() {
    let after = edited(DECODED_WF, "decode: jsonl", "decode: json");
    let first = pause_at_the_gate(DECODED_WF, vec![], Composed::default()).await;
    let answered = async |yaml: &str, paused| {
        let printed = (vec!["[1,2,3]\n"], vec![said_yes()]);
        answer_yes(yaml, &first, paused, printed, Composed::default()).await
    };
    let kept = answered(DECODED_WF, paused_from(&first)).await;
    assert!(kept.0.ok, "the file the answer was given to runs");
    assert_eq!(kept.0.records["list"].output, json!([[1, 2, 3]]));

    let resumed = answered(&after, paused_from(&first)).await;
    assert_refused(&first, &resumed, "approval.content_mismatch", "list");
    assert!(
        refusal_of(&resumed).contains("task `list` was edited"),
        "{}",
        refusal_of(&resumed)
    );

    let other = pause_at_the_gate(&after, vec![], Composed::default()).await;
    let hash = |sink| pause_field(sink, "approval_shown_hash").to_owned();
    assert_eq!(hash(&first), hash(&other));
}

/// The names a pause frame says the answer covers, and the ones it says it does not.
fn named(sink: &VecSink) -> (Vec<String>, Vec<String>) {
    let released: Value =
        serde_json::from_str(pause_field(sink, "approval_released")).expect("compact JSON");
    let covers = released["covers"].as_object().expect("covers");
    assert!(
        (covers.values()).all(|digest| digest.as_str().is_some_and(|hex| hex.len() == 64)),
        "one digest a name: {covers:?}"
    );
    let not_covered = released["not_covered"].as_array().expect("not covered");
    let not_covered = not_covered.iter().filter_map(Value::as_str);
    (
        covers.keys().cloned().collect(),
        not_covered.map(str::to_owned).collect(),
    )
}

/// The pause frame says what the answer covers, name by name and by digest, and what it does
/// not: an output not settled when the gate asked.
#[tokio::test]
async fn the_pause_says_what_the_answer_covers_and_what_it_does_not() {
    const WAITING_WF: &str = r#"nika: bound-names
const:
  target: "./out/approved.txt"
permits:
  exec: ["echo"]
  fs: { write: ["./out/approved.txt"] }
  tools: ["nika:prompt", "nika:write"]
tasks:
  first:
    exec: { command: ["echo", "one"] }
  second:
    after: { first: success }
    exec: { command: ["echo", "two"] }
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "Write?" }
  write_note:
    with:
      go: "${{ tasks.approve.output }}"
      one: "${{ tasks.first.output }}"
      two: "${{ tasks.second.output }}"
    when: "${{ with.go == true }}"
    invoke:
      tool: "nika:write"
      args: { path: "${{ const.target }}", content: "${{ with.one }} ${{ with.two }}" }
"#;
    let first = pause_at_the_gate(WAITING_WF, vec!["one\n"], Composed::default()).await;
    let (covers, not_covered) = named(&first);
    assert_eq!(
        covers,
        [
            "const.target",
            "question",
            "tasks.first",
            "tasks.first.output",
            "tasks.second",
            "tasks.second.permits",
            "tasks.write_note",
            "tasks.write_note.permits",
        ],
        "a task that has not settled is known by its definition and what it can use"
    );
    assert_eq!(not_covered, ["tasks.second.output"]);
}

/// A read counts wherever a gated task writes it: its `with:`, its `when:`, its fan-out list and
/// its recovery. A name no gated task reads is not one the answer releases.
#[test]
fn every_template_of_a_gated_task_is_read() {
    use crate::approval::released::Read::{Const, Input, Output};
    const READS_WF: &str = r#"nika: every-read
inputs:
  open: { type: boolean, default: true }
const:
  hosts: ["a", "b"]
  unread: "elsewhere"
permits:
  exec: ["echo"]
  tools: ["nika:prompt"]
tasks:
  spare:
    exec: { command: ["echo", "spare"] }
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "Send?" }
  send:
    with: { go: "${{ tasks.approve.output }}" }
    when: "${{ with.go == true && inputs.open }}"
    for_each: { items: "${{ const.hosts }}" }
    exec: { command: ["echo", "sent"] }
    on_error: { recover: "${{ tasks.spare.output }}" }
"#;
    let book = opened(READS_WF, "00000000-0000-0000-0000-000000000001");
    let (wf, ctx) = (parsed(READS_WF), bare_ctx(&parsed(READS_WF)));
    let gated = book.closure_for("approve").gated;
    assert_eq!(gated.iter().map(|g| &g.task).collect::<Vec<_>>(), ["send"]);
    let send = (wf.tasks.iter()).find(|task| task.value.id.value == "send");
    let send = &send.expect("the gated task").value;
    let reads = crate::approval::released::reads_of(send, &wf, &ctx);
    let expected = [
        Const("hosts".to_owned()),
        Input("open".to_owned()),
        Output("approve".to_owned()),
        Output("spare".to_owned()),
    ];
    assert_eq!(reads.into_iter().collect::<Vec<_>>(), expected);
}

/// The gated task calls an API with a token, and posts what an earlier task printed.
const SECRET_WF: &str = r#"nika: bound-secret
secrets:
  token:
    source: env
    key: "DEPLOY_TOKEN"
    egress: [{ to: "nika:fetch", host: "api.example.com" }]
permits:
  exec: ["echo"]
  net: { http: ["api.example.com"] }
  tools: ["nika:prompt", "nika:fetch"]
tasks:
  draft:
    exec: { command: ["echo", "one"] }
  approve:
    after: { draft: success }
    invoke:
      tool: "nika:prompt"
      args: { mode: "confirm", message: "Post it?" }
  post:
    with: { go: "${{ tasks.approve.output }}", text: "${{ tasks.draft.output }}" }
    when: "${{ with.go == true }}"
    invoke:
      tool: "nika:fetch"
      args:
        url: "https://api.example.com/notes"
        method: "POST"
        headers: { Authorization: "Bearer ${{ secrets.token }}" }
        body: "${{ with.text }}"
"#;

/// A secret is bound by the name and the place the file declares, never by its value nor by a
/// digest of it: the frame says the value is not covered, and neither is an output that carries
/// it. A token renewed while the run waits binds; one read from elsewhere is another secret.
#[tokio::test]
async fn a_secret_is_bound_by_name_and_never_by_its_value() {
    const FIRST: &str = "tok-7f3a9c";
    const RENEWED: &str = "tok-0b6e11";
    let holds = |value| Composed {
        secret: Some(value),
        ..Composed::default()
    };
    // The draft prints the token: its output carries a secret.
    let first = pause_at_the_gate(SECRET_WF, vec!["tok-7f3a9c"], holds(FIRST)).await;
    let (covers, not_covered) = named(&first);
    assert_eq!(
        covers,
        [
            "question",
            "secrets.token",
            "tasks.draft",
            "tasks.draft.permits",
            "tasks.post",
            "tasks.post.permits"
        ]
    );
    assert_eq!(not_covered, ["secrets.token.value", "tasks.draft.output"]);
    let journal = format!("{:?}", first.events());
    assert!(!journal.contains(FIRST), "the value is never journaled");
    for digested in [json!(FIRST), json!([FIRST]), json!({ "output": FIRST })] {
        let digest = crate::resume::jcs_blake3_hex(&digested).expect("canonical");
        assert!(!journal.contains(&digest), "nor a digest of it");
    }

    let first = pause_at_the_gate(SECRET_WF, vec!["one\n"], holds(FIRST)).await;
    let resumed = |yaml: String, value| {
        let paused = paused_from(&first);
        let first = &first;
        async move { answer_yes(&yaml, first, paused, written(), holds(value)).await }
    };
    let renewed = resumed(SECRET_WF.to_owned(), RENEWED).await;
    assert!(renewed.0.ok, "a renewed token is the same secret");
    let moved = edited(SECRET_WF, "\"DEPLOY_TOKEN\"", "\"OTHER_TOKEN\"");
    let moved = resumed(moved, FIRST).await;
    assert_refused(&first, &moved, "approval.content_mismatch", "post");
    assert!(refusal_of(&moved).contains("`secrets.token`"));
}
