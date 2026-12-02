// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A native binary copy (`nika:read` with `binary: true` into `nika:write`)
//! through the real builtins: the journal records the bytes it moved by
//! length and digest, the live record keeps them for the write, and a resume
//! never serves a record that withholds them.

use base64::Engine as _;
use nika_kernel::fs::FsReadDyn as _;
use nika_kernel_mock::{MockClock, MockFs, MockHttp, MockProvider, MockShell};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use serde_json::json;

use super::*;
use crate::resume::{PriorSuccess, ResumePlan, fields};

type Builtins = nika_builtin::BuiltinDispatcher<
    MockFs,
    MockHttp,
    MockClock,
    nika_builtin::NullEmitter,
    nika_builtin::NonInteractive,
    nika_builtin::NoWorkflow,
>;

const SOURCE: &str = "./in/page.bin";
const COPY: &str = "./out/page.bin";

const WORKFLOW: &str = r#"nika: copy-bytes
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
  w:
    with: { b: "${{ tasks.r.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/page.bin", content: "${{ with.b }}", create_dirs: true } }
outputs:
  page: ${{ tasks.r.output }}
  written: ${{ tasks.w.output }}
"#;

/// `len` bytes that are no text, from `seed` (a linear congruential walk).
fn page(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state.to_le_bytes()[3]
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// What the journal carries in place of a binary read of `bytes`.
fn marker(bytes: &[u8]) -> Value {
    json!({
        "bytes_base64": null,
        "bytes_withheld": {"len": bytes.len(), "sha256": sha256_hex(bytes)},
        "len": bytes.len(),
    })
}

/// Run the copy over `fs`, serving `plan` when a resume hands one.
async fn run(fs: &MockFs, plan: Option<ResumePlan>) -> (RunOutcome, Vec<Event>) {
    run_yaml(WORKFLOW, fs, plan).await
}

/// Run `yaml` over `fs` through the real builtins.
async fn run_yaml(yaml: &str, fs: &MockFs, plan: Option<ResumePlan>) -> (RunOutcome, Vec<Event>) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture checks: {:?}", report.findings);
    let builtins = Arc::new(Builtins::new(
        Arc::new(fs.clone()),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(nika_builtin::NullEmitter::default()),
        Arc::new(nika_builtin::NonInteractive::default()),
        Arc::new(nika_builtin::NoWorkflow::default()),
    ));
    let invoke = Arc::new(InvokeVerb::new(Arc::clone(&builtins)));
    let mut runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(ProviderRegistry::without_http(ProvidersConfig::default())),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::clone(&builtins),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    if let Some(plan) = plan {
        runtime = runtime.with_resume_plan(plan);
    }
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    (outcome, sink.into_events())
}

/// The kinds of the frames naming `task`, in order.
fn kinds(events: &[Event], task: &str) -> Vec<EventKind> {
    (events.iter())
        .filter(|event| event.str_field("task") == Some(task))
        .map(|event| event.kind)
        .collect()
}

/// The one frame of `kind` naming `task`.
fn frame<'a>(events: &'a [Event], kind: EventKind, task: &str) -> &'a Event {
    let found: Vec<&Event> = (events.iter())
        .filter(|event| event.kind == kind && event.str_field("task") == Some(task))
        .collect();
    assert_eq!(found.len(), 1, "exactly one {kind:?} for {task}");
    found[0]
}

/// A field of `frame`, read as the JSON text it carries.
fn carried(frame: &Event, key: &str) -> Value {
    let text = frame
        .str_field(key)
        .unwrap_or_else(|| panic!("the frame carries `{key}`"));
    serde_json::from_str(text).expect("JSON text")
}

/// Every success a journal records with its identity, as a resume folds
/// them, with no judgment of what their output holds.
fn folded(events: &[Event]) -> ResumePlan {
    let mut plan = ResumePlan::new();
    for event in events {
        if !matches!(
            event.kind,
            EventKind::TaskCompleted | EventKind::TaskCacheHit
        ) {
            continue;
        }
        let (Some(task), Some(def), Some(input)) = (
            event.str_field("task"),
            event.str_field(fields::DEF_HASH),
            event.str_field(fields::INPUT_HASH),
        ) else {
            continue;
        };
        let prior = PriorSuccess::new(
            def.to_owned(),
            input.to_owned(),
            carried(event, fields::OUTPUT),
        );
        plan.insert(task.to_owned(), prior);
    }
    plan
}

async fn stored(fs: &MockFs, path: &str) -> Vec<u8> {
    fs.read(std::path::Path::new(path))
        .await
        .unwrap_or_else(|error| panic!("{path} is stored: {error}"))
        .to_vec()
}

/// The length of a run of a file's base64 text no frame may carry.
const RUN: usize = 24;

/// The frame fields that carry a [`RUN`]-long run of one of `encoded`.
fn holding(events: &[Event], encoded: &[&str]) -> Vec<String> {
    let runs: std::collections::BTreeSet<&[u8]> = (encoded.iter())
        .flat_map(|text| text.as_bytes().windows(RUN))
        .collect();
    let mut found = Vec::new();
    for event in events {
        for kv in &event.fields {
            if let FieldValue::String(text) = &kv.value
                && text.as_bytes().windows(RUN).any(|run| runs.contains(run))
            {
                found.push(format!("{:?}.{}", event.kind, kv.key));
            }
        }
    }
    found
}

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tokio::test]
async fn a_binary_copy_journals_its_bytes_by_length_and_digest_and_still_writes_them() {
    let bytes = page(3000, 7);
    let fs = MockFs::new().with_file(SOURCE, bytes.clone());
    let (outcome, events) = run(&fs, None).await;
    assert!(outcome.ok, "{events:?}");

    // The live record keeps the bytes, so the write of the same run copies them.
    let encoded = (outcome.records["r"].output["bytes_base64"].as_str())
        .expect("the record keeps the base64 text")
        .to_owned();
    let decoded = base64::engine::general_purpose::STANDARD.decode(&encoded);
    assert_eq!(decoded.expect("base64"), bytes);
    assert!(stored(&fs, COPY).await == bytes, "the copy is identical");
    assert_eq!(
        outcome.outputs["page"]["bytes_base64"],
        json!(encoded.as_str())
    );

    // The journal says that bytes moved and which: one projection, every copy.
    let read = frame(&events, EventKind::TaskCompleted, "r");
    assert_eq!(carried(read, fields::OUTPUT), marker(&bytes));
    assert_eq!(carried(read, "outcome")["payload"]["value"], marker(&bytes));
    let terminal = (events.iter())
        .find(|event| event.kind == EventKind::WorkflowCompleted)
        .expect("the run completes");
    assert_eq!(
        carried(terminal, "outputs"),
        json!({"page": marker(&bytes), "written": COPY})
    );
    assert_eq!(holding(&events, &[&encoded]), Vec::<String>::new());
}

/// The digest is the file's, whatever its length: the journal's measure
/// decodes exactly the text `nika:read` writes, with no padding, one `=`,
/// two, and for a file that holds nothing.
#[tokio::test]
async fn every_length_of_file_is_measured_as_the_bytes_it_holds() {
    for len in [0, 1, 2, 3, 4, 5, 6, 7, 1023, 1024, 1025] {
        let bytes = page(len, 99);
        let fs = MockFs::new().with_file(SOURCE, bytes.clone());
        let (outcome, events) = run(&fs, None).await;
        assert!(outcome.ok, "{len}: {events:?}");
        let read = frame(&events, EventKind::TaskCompleted, "r");
        assert_eq!(carried(read, fields::OUTPUT), marker(&bytes), "{len} bytes");
        assert!(stored(&fs, COPY).await == bytes, "{len} bytes are copied");
    }
}

#[tokio::test]
async fn a_resume_reads_the_bytes_again_and_serves_the_write() {
    let bytes = page(3000, 7);
    let fs = MockFs::new().with_file(SOURCE, bytes.clone());
    let (first, events) = run(&fs, None).await;
    assert!(first.ok, "{events:?}");
    let plan = folded(&events);
    assert!(plan.contains_key("r") && plan.contains_key("w"));

    // Unchanged source: the read runs again, and the same bytes give the
    // write the same input, so the journal still serves it.
    let (resumed, events) = run(&fs, Some(plan.clone())).await;
    assert!(resumed.ok, "{events:?}");
    let read = kinds(&events, "r");
    assert!(
        read.contains(&EventKind::TaskStarted)
            && read.contains(&EventKind::TaskCompleted)
            && !read.contains(&EventKind::TaskCacheHit),
        "a record that withholds bytes is never served: {read:?}"
    );
    let write = kinds(&events, "w");
    assert!(
        write.contains(&EventKind::TaskCacheHit) && !write.contains(&EventKind::TaskStarted),
        "the write is served: {write:?}"
    );
    assert_eq!(resumed.cache_hits, ["w"]);
    assert_eq!(resumed.records["r"].output, first.records["r"].output);

    // An edited source: the read hands other bytes over, so the write runs
    // again and the destination holds them.
    let edited = page(2000, 31);
    fs.seed(SOURCE, edited.clone());
    let (again, events) = run(&fs, Some(plan)).await;
    assert!(again.ok, "{events:?}");
    let write = kinds(&events, "w");
    assert!(
        write.contains(&EventKind::TaskStarted) && !write.contains(&EventKind::TaskCacheHit),
        "other bytes are another input: {write:?}"
    );
    assert!(again.cache_hits.is_empty());
    assert!(stored(&fs, COPY).await == edited, "the copy holds the edit");
}

/// The record of the read as an earlier engine journaled it: its bytes inline.
fn inline_read(first: &RunOutcome, events: &[Event]) -> ResumePlan {
    let read = frame(events, EventKind::TaskCompleted, "r");
    let inline = PriorSuccess::new(
        read.str_field(fields::DEF_HASH)
            .expect("stamped")
            .to_owned(),
        read.str_field(fields::INPUT_HASH)
            .expect("stamped")
            .to_owned(),
        first.records["r"].output.clone(),
    );
    ResumePlan::from([("r".to_owned(), inline)])
}

/// A journal written by an earlier engine holds the bytes inline: a resume
/// serves it as it always did, and the frame that says so withholds the
/// bytes it served.
#[tokio::test]
async fn cache_hit_withholds_inline_bytes() {
    let bytes = page(3000, 7);
    let fs = MockFs::new().with_file(SOURCE, bytes.clone());
    let (first, events) = run(&fs, None).await;
    assert!(first.ok, "{events:?}");
    let plan = inline_read(&first, &events);

    // The source changed since: a served read does not see it.
    let later = MockFs::new().with_file(SOURCE, page(2000, 31));
    let (resumed, events) = run(&later, Some(plan)).await;
    assert!(resumed.ok, "{events:?}");
    let read = kinds(&events, "r");
    assert!(
        read.contains(&EventKind::TaskCacheHit) && !read.contains(&EventKind::TaskStarted),
        "inline bytes are served as before: {read:?}"
    );
    assert!(
        stored(&later, COPY).await == bytes,
        "the write receives the bytes the journal served"
    );
    let hit = frame(&events, EventKind::TaskCacheHit, "r");
    assert_eq!(carried(hit, fields::OUTPUT), marker(&bytes));
    assert_eq!(carried(hit, "outcome")["payload"]["value"], marker(&bytes));
}

/// The journal of a resumed run withholds the bytes it served: the resume
/// after it reads the file again.
#[tokio::test]
async fn bytes_a_resume_served_are_read_again_by_the_next_one() {
    let bytes = page(3000, 7);
    let fs = MockFs::new().with_file(SOURCE, bytes.clone());
    let (first, events) = run(&fs, None).await;
    assert!(first.ok, "{events:?}");
    let (resumed, events) = run(&fs, Some(inline_read(&first, &events))).await;
    assert!(resumed.ok, "{events:?}");
    assert!(kinds(&events, "r").contains(&EventKind::TaskCacheHit));

    let next = folded(&events);
    assert!(crate::resume::withholds_bytes(&next["r"].output));
    let (third, events) = run(&fs, Some(next)).await;
    assert!(third.ok, "{events:?}");
    let read = kinds(&events, "r");
    assert!(
        read.contains(&EventKind::TaskStarted) && !read.contains(&EventKind::TaskCacheHit),
        "a served record that withholds bytes is read again: {read:?}"
    );
    assert_eq!(third.cache_hits, ["w"]);
}

/// A task hands `nika:write` what the journal carries in place of bytes, as
/// an engine that serves such a record on a resume would.
const MARKER_WRITE: &str = r#"nika: write-marker
permits:
  tools: ["nika:jq", "nika:write"]
  fs: { write: ["./out/**"] }
tasks:
  m:
    invoke:
      tool: "nika:jq"
      args: { input: 4, expression: "{bytes_base64: null, bytes_withheld: {len: .}, len: .}" }
  w:
    with: { b: "${{ tasks.m.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/page.bin", content: "${{ with.b }}", create_dirs: true } }
"#;

/// What the journal carries is not a file. `nika:write` refuses it and
/// writes nothing: a resume that served such a record could not leave a
/// wrong file behind.
#[tokio::test]
async fn a_write_refuses_what_the_journal_carries_in_place_of_bytes() {
    let fs = MockFs::new();
    let (outcome, events) = run_yaml(MARKER_WRITE, &fs, None).await;
    assert!(!outcome.ok, "{events:?}");
    assert_eq!(
        outcome.records["m"].output,
        json!({"bytes_base64": null, "bytes_withheld": {"len": 4}, "len": 4})
    );
    let error = (outcome.records["w"].error.as_ref()).expect("the write is refused");
    assert_eq!(error.code, "NIKA-BUILTIN-WRITE-001", "{}", error.message);
    assert!(error.message.contains("bytes_base64"), "{}", error.message);
    assert!(
        fs.read(std::path::Path::new(COPY)).await.is_err(),
        "nothing is written"
    );
}

/// A read per file, then a write per page it read: the items of the second
/// fan-out are the pages themselves. One page is torn on the way, so its
/// write is refused and the batch stops there.
const FAN: &str = r#"nika: copy-each
permits:
  tools: ["nika:read", "nika:jq", "nika:write"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
tasks:
  pages:
    for_each: { items: ["a.bin", "b.bin", "c.bin"], max_parallel: 1 }
    invoke: { tool: "nika:read", args: { path: "./in/${{ item }}", binary: true } }
  torn:
    with: { pages: "${{ tasks.pages.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.pages }}", expression: ".[1].bytes_base64 += \"!\"" } }
  copies:
    with: { pages: "${{ tasks.torn.output }}" }
    for_each: { items: "${{ with.pages }}", max_parallel: 1, fail_fast: true }
    invoke: { tool: "nika:write", args: { path: "./out/${{ index }}.bin", content: "${{ item }}", create_dirs: true } }
"#;

/// A fan-out's name for an item: its journaled text, cut at 80 characters.
fn named(item: &Value) -> String {
    let text = item.to_string();
    if text.chars().count() <= 80 {
        return text;
    }
    let mut cut: String = text.chars().take(79).collect();
    cut.push('…');
    cut
}

/// A fan-out names each item on its rows, on its note and in the error of
/// the item that failed. An item that carries bytes is named by what the
/// journal keeps of it: no frame holds a run of the file.
#[tokio::test]
async fn a_fan_out_over_bytes_names_its_items_by_length_and_digest() {
    let (a, b, c) = (page(3000, 1), page(3000, 2), page(3000, 3));
    let fs = MockFs::new()
        .with_file("./in/a.bin", a.clone())
        .with_file("./in/b.bin", b.clone())
        .with_file("./in/c.bin", c.clone());
    let (outcome, events) = run_yaml(FAN, &fs, None).await;
    assert!(!outcome.ok, "the torn page is refused: {events:?}");
    assert!(
        stored(&fs, "./out/0.bin").await == a,
        "the first page is copied"
    );

    let found = holding(&events, &[&encode(&a), &encode(&b), &encode(&c)]);
    assert_eq!(found, Vec::<String>::new(), "frames hold a run of a file");

    let torn = json!({"bytes_base64": null, "bytes_withheld": {}, "len": 3000});
    let terminal = (events.iter())
        .find(|event| {
            event.str_field("task") == Some("copies") && event.str_field("items").is_some()
        })
        .expect("the fan-out's terminal frame");
    let rows = carried(terminal, "items");
    let told: Vec<(&str, &str)> = (rows.as_array().expect("rows").iter())
        .map(|row| {
            (
                row["status"].as_str().expect("status"),
                row["item"].as_str().expect("item"),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("ok", named(&marker(&a)).as_str()),
            ("failed", torn.to_string().as_str()),
            ("never_started", named(&marker(&c)).as_str()),
        ]
    );
    let error = (outcome.records["copies"].error.as_ref()).expect("the batch failed");
    assert!(
        (error.message).starts_with(&format!("for_each item [1] {torn}: ")),
        "{}",
        error.message
    );
}

/// A task that fails on a value carrying bytes: `nika:jq` cannot read the
/// object a binary read returns as a string.
const EXPLODE: &str = r#"nika: explode-bytes
permits:
  tools: ["nika:read", "nika:jq"]
  fs: { read: ["./in/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
  first:
    with: { b: "${{ tasks.r.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.b }}", expression: "explode" } }
"#;

/// jq quotes the value it failed on, whole. The failure keeps the head and
/// the tail of that message and states its length: the frames of the failed
/// task hold no run of the file between the two.
#[tokio::test]
async fn a_task_that_fails_on_bytes_quotes_a_bounded_part_of_them() {
    let bytes = page(3000, 7);
    let fs = MockFs::new().with_file(SOURCE, bytes.clone());
    let (outcome, events) = run_yaml(EXPLODE, &fs, None).await;
    let error = (outcome.records["first"].error.as_ref()).expect("the task failed");
    assert_eq!(error.code, "NIKA-BUILTIN-JQ-001", "{}", error.message);
    let length = error.message.chars().count();
    assert!(
        error.message.contains(" characters in full)") && length < 400,
        "{length} characters: {}",
        error.message.chars().take(400).collect::<String>()
    );
    let encoded = encode(&bytes);
    let between = &encoded[200..encoded.len() - 40];
    assert_eq!(holding(&events, &[between]), Vec::<String>::new());
}

/// A binary read whose `extract:` binding fails on the value it read.
const EXTRACT: &str = r#"nika: extract-bytes
permits:
  tools: ["nika:read"]
  fs: { read: ["./in/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
    extract: { first: "explode" }
"#;

/// A binding runs the jq `nika:jq` runs, and its error keeps as much of the
/// value jq quotes: the head and the tail of the message, and its length.
#[tokio::test]
async fn a_binding_that_fails_on_bytes_quotes_a_bounded_part_of_them() {
    let bytes = page(3000, 7);
    let fs = MockFs::new().with_file(SOURCE, bytes.clone());
    let (outcome, events) = run_yaml(EXTRACT, &fs, None).await;
    let error = (outcome.records["r"].error.as_ref()).expect("the task failed");
    assert_eq!(error.code, "NIKA-VAR-004", "{:.300}", error.message);
    let encoded = encode(&bytes);
    let quoted = format!(r#"cannot use {{"bytes_base64":"{encoded}","len":3000}} as string"#);
    let expected = format!(
        "output binding `first` · jq runtime error: {}…{} ({} characters in full)",
        &quoted[..200],
        &quoted[quoted.len() - 40..],
        quoted.len()
    );
    assert!(
        error.message == expected,
        "{} characters, {} expected: {:.120}",
        error.message.chars().count(),
        expected.chars().count(),
        error.message
    );
    let between = &encoded[200..encoded.len() - 40];
    assert_eq!(holding(&events, &[between]), Vec::<String>::new());
}

/// A task builds a tagged object around a text, the next one writes it.
const TEXT_WRITE: &str = r#"nika: write-text
permits:
  tools: ["nika:jq", "nika:write"]
  fs: { write: ["./out/**"] }
tasks:
  m:
    invoke:
      tool: "nika:jq"
      args: { input: TEXT, expression: "{bytes_base64: ., len: 0}" }
  w:
    with: { b: "${{ tasks.m.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/page.bin", content: "${{ with.b }}", create_dirs: true } }
"#;

/// Every text of at most four characters over an alphabet that holds a
/// symbol with no unused bit set, two with some set, and the padding sign.
fn short_texts() -> Vec<String> {
    let mut texts = vec![String::new()];
    let mut last = texts.clone();
    for _ in 0..4 {
        last = (last.iter())
            .flat_map(|head| ['Q', 'R', 'f', '='].map(|sign| format!("{head}{sign}")))
            .collect();
        texts.extend(last.iter().cloned());
    }
    texts
}

/// The journal measures a text exactly when `nika:write` writes it, and as
/// the bytes it writes: a last symbol whose unused bits are set included.
#[tokio::test]
async fn the_journal_measures_the_bytes_a_write_writes() {
    let mut texts = short_texts();
    texts.extend(
        [
            "AP9oaQ==",
            "AP9oaR==",
            "QUI=QUI=",
            "QUI=AQID",
            "not base64!",
            " AQID",
            "AQID\n",
            "QUI-",
            "QUI_",
        ]
        .map(str::to_owned),
    );
    let (mut written, mut refused) = (Vec::new(), 0);
    for text in &texts {
        let yaml = TEXT_WRITE.replace("TEXT", &json!(text).to_string());
        let fs = MockFs::new();
        let (outcome, events) = run_yaml(&yaml, &fs, None).await;
        let made = frame(&events, EventKind::TaskCompleted, "m");
        let kept = carried(made, fields::OUTPUT)["bytes_withheld"].clone();
        if let Ok(bytes) = fs.read(std::path::Path::new(COPY)).await {
            assert!(outcome.ok, "{text:?}: {events:?}");
            let measure = json!({"len": bytes.len(), "sha256": sha256_hex(&bytes)});
            assert_eq!(kept, measure, "{text:?} is written as {bytes:?}");
            written.push(text.as_str());
        } else {
            assert!(!outcome.ok, "{text:?}: {events:?}");
            assert_eq!(kept, json!({}), "{text:?} is refused by the write");
            refused += 1;
        }
    }
    // Of the short texts: none, four symbols, three and `=`, two and `==`.
    assert_eq!(
        (written.len(), refused),
        (1 + 81 + 27 + 9 + 2, 84 + 139 + 7)
    );
    for unused_bits_set in ["QR==", "Qf==", "QQR=", "QQf=", "AP9oaR=="] {
        assert!(written.contains(&unused_bits_set), "{unused_bits_set}");
    }
}
