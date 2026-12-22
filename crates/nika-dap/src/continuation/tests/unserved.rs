// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a resume does with a finished task the journal cannot serve: done when nothing left to
//! run reads its value, run again when that repeats nothing outside the engine or when it is a
//! program whose output holds a secret, refused before any task starts otherwise.

use std::sync::Arc;

use nika_runtime::resume::fields;

use super::*;

/// `page` and `publish` are programs, `shape` computes. `note`, `sum` and `tail` read them, one
/// each.
const PUBLISH: &str = r#"nika: publish-page
permits:
  exec: ["cat", "publish.sh"]
  tools: ["nika:jq"]
tasks:
  page:
    exec: { command: ["cat", "page.txt"] }
  shape:
    invoke: { tool: "nika:jq", args: { input: [1], expression: "length" } }
  note:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.page }}", expression: "length" } }
  sum:
    with: { shape: "${{ tasks.shape.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.shape }}", expression: "length" } }
  publish:
    after: { page: success }
    exec: { command: ["publish.sh"] }
  tail:
    with: { sent: "${{ tasks.publish.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.sent }}", expression: "length" } }
"#;

/// What a resume of `events` over [`PUBLISH`] answers, holding at most `most` bytes, once
/// `spoil` has touched the folder of values kept beside the journal.
fn resumed(
    events: &[Event],
    most: u64,
    from: Option<&str>,
    spoil: impl Fn(&Path),
) -> (Result<Continuation, ResumeRefusal>, Vec<ResumeNotice>) {
    resumed_over(PUBLISH, events, most, from, spoil)
}

/// [`resumed`], over the workflow `source`.
fn resumed_over(
    source: &str,
    events: &[Event],
    most: u64,
    from: Option<&str>,
    spoil: impl Fn(&Path),
) -> (Result<Continuation, ResumeRefusal>, Vec<ResumeNotice>) {
    let dir = tempfile::tempdir().expect("dir");
    let wf = parsed(source);
    let name = &wf.workflow.as_ref().expect("a named workflow").value;
    let path = journal(
        dir.path(),
        &[&[boot(name, source, ENGINE)], events].concat(),
    );
    spoil(&crate::spill::values_dir(&path));
    let label = path.display().to_string();
    let ask = ResumeAsk::new(&path, &label, &wf, source, ENGINE).from_task(from);
    let raw = std::fs::read_to_string(&path).expect("the journal reads");
    let mut said = Vec::new();
    let result = continue_within(&ask, &raw, &mut |notice| said.push(notice), most);
    (result, said)
}

fn refused(result: Result<Continuation, ResumeRefusal>) -> (RefusedWhy, Option<String>, String) {
    match result {
        Err(ResumeRefusal::Unserved {
            why,
            from,
            message,
            others,
            ..
        }) => (why, from, format!("{message}{others}")),
        other => panic!("a refusal was due: {other:?}"),
    }
}

/// A value of 1.5 MB, which a journal keeps beside its line.
fn large() -> serde_json::Value {
    serde_json::Value::String("a page of a file ".repeat(90_000))
}

/// Every task that returned the same large value shares one copy of it: a bound under two
/// copies plans them all.
#[test]
fn tasks_that_returned_one_large_value_share_it() {
    let value = large();
    let size = u64::try_from(value.to_string().len()).expect("size");
    let events: Vec<Event> = (["page", "shape", "note", "publish"].iter())
        .map(|task| completed(task, &value))
        .collect();
    let (result, said) = resumed(&events, size + 1, None, |_| {});
    let plan = result.expect("it proceeds").plan;
    assert_eq!(plan.len(), 4);
    let page = &plan["page"].output;
    assert!(plan.values().all(|prior| Arc::ptr_eq(page, &prior.output)));
    assert_eq!(**page, value);
    assert!(said.is_empty(), "{said:?}");
}

/// A bound one byte short refuses, whatever the task does, and says nothing runs again.
#[test]
fn a_value_past_what_a_resume_holds_refuses_and_names_its_task() {
    let value = large();
    let size = u64::try_from(value.to_string().len()).expect("size");
    let small = serde_json::json!("small");
    let events = [
        completed("page", &small),
        completed("shape", &value),
        completed("publish", &small),
    ];
    let (result, said) = resumed(&events, size - 1, None, |_| {});
    let (why, from, message) = refused(result);
    assert_eq!(why, RefusedWhy::ValueTooLarge);
    assert_eq!(from.as_deref(), Some("shape"));
    assert!(
        message.starts_with(
            "nothing ran: task `shape` finished and its result cannot be served: its `output` is \
             1.4 MiB, and a resume holds at most "
        ),
        "{message}"
    );
    assert!(said.is_empty(), "{said:?}");
}

/// Each way a journal has nothing to serve for a finished effect refuses, and only for one.
#[test]
fn a_finished_effect_the_journal_cannot_serve_refuses() {
    type Spoil<'a> = &'a dyn Fn(&Path);
    let value = large();
    let withheld = serde_json::json!({"bytes_base64": null, "bytes_withheld": {"len": 4}});
    let small = serde_json::json!("small");
    let gone = |dir: &Path| std::fs::remove_dir_all(dir).expect("removed");
    let kept = |_: &Path| {};
    let mut unreadable = completed("page", &small);
    for field in &mut unreadable.fields {
        if field.key == fields::OUTPUT {
            field.value = text("{");
        }
    }
    let cases: [(&str, Event, Spoil<'_>); 4] = [
        ("keeps no result for it", without_a_key("page"), &kept),
        ("missing or altered", completed("page", &value), &gone),
        ("length and digest", completed("page", &withheld), &kept),
        ("does not read back", unreadable, &kept),
    ];
    for (words, page, spoil) in cases {
        let events = [page, completed("publish", &small)];
        let (why, from, message) = refused(resumed(&events, u64::MAX, None, spoil).0);
        assert_eq!(why, RefusedWhy::EffectNotServed, "{message}");
        assert_eq!(from.as_deref(), Some("page"), "{message}");
        assert!(
            message.starts_with("nothing ran: task `page` finished") && message.contains(words),
            "{message}"
        );
        // The person's own `--from` runs it again, with what reads it.
        let (result, _) = resumed(&events, u64::MAX, Some("page"), spoil);
        let plan = result.expect("asked for").plan;
        assert!(plan.values().all(|prior| prior.reruns), "{words}");
        assert_eq!(
            plan.keys().collect::<Vec<_>>(),
            ["page", "publish"],
            "{words}"
        );
    }
}

/// A task that only computes runs again as before, and is said.
#[test]
fn a_task_that_computes_runs_again_when_it_cannot_be_served() {
    let small = serde_json::json!("small");
    let events = [
        completed("page", &small),
        without_a_key("shape"),
        completed("publish", &small),
    ];
    let (result, said) = resumed(&events, u64::MAX, None, |_| {});
    let plan = result.expect("it proceeds").plan;
    assert_eq!(plan.keys().collect::<Vec<_>>(), ["page", "publish"]);
    assert_eq!(said, [ResumeNotice::Keyless { count: 1 }]);
}

/// What `events` leave done without its value: the tasks, with what the notice says of them.
fn done(source: &str, events: &[Event]) -> (Vec<String>, String) {
    let (result, said) = resumed_over(source, events, u64::MAX, None, |_| {});
    let plan = result
        .unwrap_or_else(|refusal| panic!("{source}\n{refusal:?}"))
        .plan;
    let done = (plan.into_iter()).filter(|(_, prior)| !prior.value_kept);
    let note = (said.into_iter()).find_map(|notice| match notice {
        ResumeNotice::DoneWithoutItsValue { note } => Some(note),
        _ => None,
    });
    (
        done.map(|(task, _)| task).collect(),
        note.unwrap_or_default(),
    )
}

/// A journaled success of `task` whose output showed the secret: no key, and the mask.
fn masked(task: &str) -> Event {
    let outcome =
        r#"{"cause":"normal","class":"success","payload":{"attempts":1,"value":"in ***"}}"#;
    without_a_key(task).with_field(KeyValue::new("outcome", text(outcome)))
}

/// A finished task nothing left to run reads is done, whatever it does and whatever the reason
/// its value is not there: the plan settles it on what its record shows, and one line names it.
#[test]
fn a_finished_task_nothing_left_reads_is_done() {
    let small = serde_json::json!("small");
    // `note` finished too: it reads `page` and does not run. `--from` runs `tail`, which reads
    // `publish`: that one refuses, and nothing is said of `page`.
    let events = [
        masked("page"),
        completed("note", &small),
        without_a_key("publish"),
    ];
    let (result, said) = resumed(&events, u64::MAX, Some("tail"), |_| {});
    let refusal = refused(result);
    assert_eq!(
        refusal.1.as_deref(),
        Some("publish"),
        "`tail` reads it: {refusal:?}"
    );
    assert!(said.is_empty(), "{said:?}");

    let events = [masked("page"), completed("note", &small)];
    let (result, said) = resumed(&events, u64::MAX, None, |_| {});
    let plan = result.expect("it proceeds").plan;
    assert_eq!(plan.keys().collect::<Vec<_>>(), ["note", "page"]);
    assert!(plan["note"].value_kept && !plan["page"].value_kept);
    assert_eq!(*plan["page"].output, serde_json::json!("in ***"));
    let note = "`page` is done and does not run again: its value was not kept, and nothing left \
                to run reads it (--from <task> runs one again, with every task after it)";
    let note = note.to_owned();
    assert_eq!(said, [ResumeNotice::DoneWithoutItsValue { note }]);

    // Nor do bytes a program returned, which the journal holds by length and digest: the
    // program is not a read, so nothing it did is done again.
    let withheld = serde_json::json!({"bytes_base64": null, "bytes_withheld": {"len": 4}});
    let events = [completed("page", &withheld), completed("note", &small)];
    let (result, said) = resumed(&events, u64::MAX, None, |_| {});
    let plan = result.expect("it proceeds").plan;
    assert_eq!(
        *plan["page"].output,
        serde_json::Value::Null,
        "no value is shown"
    );
    assert!(
        matches!(&said[..], [ResumeNotice::DoneWithoutItsValue { .. }]),
        "{said:?}"
    );

    // A value past what a resume holds, or gone, is no reason to stop either.
    let events = [completed("page", &large()), completed("note", &small)];
    for most in [8, u64::MAX] {
        let gone = |dir: &Path| {
            if most == u64::MAX {
                std::fs::remove_dir_all(dir).expect("removed");
            }
        };
        let (result, said) = resumed(&events, most, None, gone);
        assert!(!result.expect("it proceeds").plan["page"].value_kept);
        assert!(
            matches!(said.last(), Some(ResumeNotice::DoneWithoutItsValue { .. })),
            "{said:?}"
        );
    }
}

/// A program whose output holds a secret runs again when something left reads it, named; what
/// finished after it is still served. A program with no mask in its record stays refused.
#[test]
fn a_program_whose_output_holds_a_secret_runs_again_for_its_reader() {
    let small = serde_json::json!("small");
    let events = [masked("page"), completed("publish", &small)];
    let (result, said) = resumed(&events, u64::MAX, None, |_| {});
    let plan = result.expect("it proceeds").plan;
    assert_eq!(plan.keys().collect::<Vec<_>>(), ["publish"], "it is served");
    let note = "`page` runs again: its output holds a secret and is not kept".to_owned();
    assert_eq!(said, [ResumeNotice::SecretRunsAgain { note }]);
}

/// Any other effect whose value something left reads refuses, a mask in its record or not, and
/// the refusal names the finished effects each way out repeats.
#[test]
fn a_send_whose_value_is_read_refuses_and_names_what_its_ways_out_repeat() {
    const SEND: &str = r#"nika: send
permits:
  exec: ["publish.sh"]
  tools: ["nika:write", "nika:jq"]
  fs: { write: ["./out/**"] }
tasks:
  before:
    exec: { command: ["publish.sh"] }
  send:
    after: { before: success }
    invoke: { tool: "nika:write", args: { path: "./out/a", content: "a" } }
  publish:
    after: { send: success }
    exec: { command: ["publish.sh"] }
  tail:
    with: { sent: "${{ tasks.send.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.sent }}", expression: "length" } }
"#;
    let small = serde_json::json!("small");
    let events = [
        completed("before", &small),
        masked("send"),
        completed("publish", &small),
    ];
    let (result, said) = resumed_over(SEND, &events, u64::MAX, None, |_| {});
    let Err(ResumeRefusal::Unserved {
        why,
        from,
        from_repeats,
        repeats,
        ..
    }) = result
    else {
        panic!("a refusal was due: {result:?}");
    };
    assert_eq!(
        (why, from.as_deref()),
        (RefusedWhy::EffectNotServed, Some("send"))
    );
    assert_eq!(from_repeats, "`send`, `publish`", "`before` is served");
    assert_eq!(repeats, "`before`, `send`, `publish`");
    assert!(said.is_empty(), "{said:?}");
}

/// What reads a value, and what only waits for its task: a finished `page` with no key, no mask,
/// and each thing a workflow can leave to run after it.
#[test]
fn only_what_reads_the_value_holds_a_resume_back() {
    let head =
        "nika: reads\npermits:\n  exec: [\"cat\"]\n  tools: [\"nika:jq\", \"nika:prompt\"]\n";
    let page = "tasks:\n  page:\n    exec: { command: [\"cat\", \"a\"] }\n";
    let last = "    invoke: { tool: \"nika:jq\", args: { input: [1], expression: \"length\" } }\n";
    let value = "    with: { page: \"${{ tasks.page.output }}\" }\n";
    let gate = "    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"send ${{ with.page }}?\" } }\n";
    let recover = "    on_error: { recover: \"${{ tasks.page.output }}\" }\n";
    let small = serde_json::json!("small");
    // The tasks after `page`, those that finished, and whether `page` holds the resume back.
    let cases: [(String, &[&str], bool); 9] = [
        (
            format!("  left:\n    after: {{ page: success }}\n{last}"),
            &[],
            false,
        ),
        (
            format!("  left:\n    with: {{ s: \"${{{{ tasks.page.status }}}}\" }}\n{last}"),
            &[],
            false,
        ),
        (format!("  left:\n{value}{last}"), &[], true),
        (format!("  left:\n{value}{last}"), &["left"], false),
        (format!("  left:\n{last}{recover}"), &[], true),
        (
            format!("  clean:\n    after: {{ page: unwind }}\n{value}{last}"),
            &[],
            false,
        ),
        (format!("  gate:\n{value}{gate}"), &["gate"], true),
        (
            format!("  left:\n{last}outputs:\n  page: \"${{{{ tasks.page.output }}}}\"\n"),
            &["left"],
            true,
        ),
        (
            format!("  left:\n{last}outputs:\n  page: \"${{{{ tasks.page.status }}}}\"\n"),
            &["left"],
            false,
        ),
    ];
    for (tasks, finished, held) in cases {
        let source = format!("{head}{page}{tasks}");
        let mut events = vec![without_a_key("page")];
        events.extend(finished.iter().map(|task| completed(task, &small)));
        if held {
            let (result, _) = resumed_over(&source, &events, u64::MAX, None, |_| {});
            assert_eq!(refused(result).0, RefusedWhy::EffectNotServed, "{source}");
            // The person's own `--from` runs it again, whoever reads it.
            let (result, _) = resumed_over(&source, &events, u64::MAX, Some("page"), |_| {});
            assert!(result.expect("asked for").plan["page"].reruns, "{source}");
        } else {
            let (tasks, note) = done(&source, &events);
            assert_eq!(tasks, ["page"], "{source}");
            assert!(note.starts_with("`page` is done"), "{note}");
        }
    }
}

/// A gate the journal cannot serve asks again: it is never done, and what it shows is read.
#[test]
fn a_gate_with_no_record_to_serve_asks_again() {
    const ASKS: &str = r#"nika: asks
permits:
  exec: ["cat"]
  tools: ["nika:prompt"]
tasks:
  page:
    exec: { command: ["cat", "a"] }
  gate:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:prompt", args: { mode: confirm, message: "send ${{ with.page }}?" } }
"#;
    let events = [masked("page"), without_a_key("gate")];
    let (result, said) = resumed_over(ASKS, &events, u64::MAX, None, |_| {});
    assert!(result.expect("it proceeds").plan.is_empty());
    let note = "`page` runs again: its output holds a secret and is not kept".to_owned();
    assert!(
        said.contains(&ResumeNotice::SecretRunsAgain { note }),
        "{said:?}"
    );
}

/// A fan-out of sends that settled failed, one row recovered, whose frame does not hold what the
/// other rows returned: the rows were sent, so the resume does not send them again.
#[test]
fn a_failed_fan_out_that_sent_its_rows_is_not_sent_again() {
    const FAN: &str = r#"nika: fan
permits: { exec: ["publish.sh"] }
tasks:
  fan:
    for_each: { items: [1, 2] }
    exec: { command: ["publish.sh"] }
    on_error: { recover: "none" }
"#;
    let items =
        r#"[{"index":0,"item":"1","status":"ok"},{"index":1,"item":"2","status":"recovered"}]"#;
    let mut failed = completed("fan", &serde_json::Value::Null)
        .with_field(KeyValue::new("items", text(items)))
        .with_field(KeyValue::new(
            fields::RECOVERED_FROM,
            text(r#"{"code":"NIKA-EXEC-001","message":"boom","transient":false}"#),
        ));
    failed.kind = EventKind::TaskFailed;
    let (why, from, message) = refused(resumed_over(FAN, &[failed], u64::MAX, None, |_| {}).0);
    assert_eq!(why, RefusedWhy::EffectNotServed, "{message}");
    assert_eq!(from.as_deref(), Some("fan"));
}

/// A finished task the journal names without its record: one with an effect refuses, one that
/// computes runs again and is named.
#[test]
fn a_finished_task_named_without_its_record_is_never_forgotten() {
    let named = |tasks: &str| {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(3),
            EventKind::WorkflowPaused,
        )
        .with_field(KeyValue::new("task", text("note")))
        .with_field(KeyValue::new(fields::CARRIED_TASKS, text(tasks)))
    };
    let page = completed("page", &serde_json::json!("small"));
    let events = [page.clone(), named(r#"["page","publish"]"#)];
    let (why, from, message) = refused(resumed(&events, u64::MAX, None, |_| {}).0);
    assert_eq!(why, RefusedWhy::EffectNotServed, "{message}");
    assert_eq!(from.as_deref(), Some("publish"));
    assert!(
        message.starts_with("nothing ran: task `publish` finished"),
        "{message}"
    );
    // The person's own `--from` runs it again: its notice names it, once. `page` is served.
    let (result, said) = resumed(&events, u64::MAX, Some("publish"), |_| {});
    let asked = result.expect("asked for");
    let from_named: Vec<_> = (said.iter())
        .filter_map(|notice| match notice {
            ResumeNotice::FinishedRunAgain { tasks, .. } => Some(tasks.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(from_named, [["publish"]]);
    assert!(asked.again.is_empty(), "{:?}", asked.again);
    assert_eq!(*asked.plan["page"].output, serde_json::json!("small"));

    let events = [page, named(r#"["shape"]"#)];
    let (result, _) = resumed(&events, u64::MAX, None, |_| {});
    assert_eq!(result.expect("it proceeds").again, ["shape"]);
}

/// Every refused task is named, and `--from` is offered only for one that covers them all.
#[test]
fn the_other_refused_tasks_are_named() {
    let events = [without_a_key("page"), without_a_key("publish")];
    let (_, from, message) = refused(resumed(&events, u64::MAX, None, |_| {}).0);
    assert_eq!(from.as_deref(), Some("page"), "`publish` comes after it");
    assert!(
        message.contains(" · nor can those of `publish`"),
        "{message}"
    );
    // Asking for the later one leaves the first to refuse.
    let (_, from, message) = refused(resumed(&events, u64::MAX, Some("publish"), |_| {}).0);
    assert_eq!(from.as_deref(), Some("page"));
    assert!(!message.contains("nor can those of"), "{message}");
}

/// A record with no key after one that serves the task takes nothing from the plan.
#[test]
fn an_earlier_record_still_serves_the_task() {
    let small = serde_json::json!("small");
    let events = [completed("page", &small), without_a_key("page")];
    let (result, said) = resumed(&events, u64::MAX, None, |_| {});
    assert!(result.expect("it proceeds").plan["page"].value_kept);
    assert!(said.is_empty(), "`page` does not run: {said:?}");
}
