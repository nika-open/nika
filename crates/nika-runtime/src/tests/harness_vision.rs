// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Reference images at run, end to end: an `agent:` task's `vision:` files read on
//! the REAL builtin plane (the production `BuiltinDispatcher` over a real project directory,
//! bounded by the workflow's own `permits.fs`), sent by the REAL ACP client to a scripted
//! peer (no host program, no adapter). The peer records every request, so "nothing was sent"
//! and "the first prompt only" are read from what it heard; the run's frames say what was
//! read (`permit_checked`) and what was sent (`agent_vision_sent`, never the bytes).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use nika_builtin::{BuiltinDispatcher, NoWorkflow, NonInteractive, NullEmitter};
use nika_event::{Event, EventKind};
use nika_fs::AnchoredFs;
use nika_kernel::ai::harness::{DynAgentBackend, HarnessError, HarnessEventStream, HarnessRequest};
use nika_kernel_mock::{MockClock, MockHttp, MockProvider, MockShell, MockToolDefinitionProvider};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};
use sha2::Digest as _;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, VecSink};

const MIB: usize = 1024 * 1024;

/// A PNG whose IHDR gives `width` × `height`, padded with `tag` to tell images apart.
fn png(width: u32, height: u32, tag: &str) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(tag.as_bytes());
    bytes
}

/// A JPEG whose bytes end before any frame header: its type is read, its size is not.
fn headless_jpeg(tag: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
    bytes.extend_from_slice(tag.as_bytes());
    bytes
}

/// A PNG of exactly `size` bytes.
fn png_of(size: usize) -> Vec<u8> {
    let mut bytes = png(8, 8, "");
    bytes.resize(size, 0);
    bytes
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A run's project directory on the real filesystem (canonical, so a grant and a path name
/// one identity), removed on drop.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("nika-agent-vision-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("project root");
        Self(root.canonicalize().expect("canonical root"))
    }

    fn file(&self, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, bytes).expect("seed file");
        path
    }

    fn link(&self, relative: &str, target: &Path) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::os::unix::fs::symlink(target, path).expect("seed link");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Reader = BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>;
type Writer = tokio::io::WriteHalf<tokio::io::DuplexStream>;

/// Every request the peer read: its method and its params.
type Heard = Arc<Mutex<Vec<(String, Value)>>>;

async fn send(w: &mut Writer, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("JSON");
    bytes.push(b'\n');
    let _ = w.write_all(&bytes).await;
    let _ = w.flush().await;
}

/// A seat that answers `initialize` with or without image prompts, then each prompt with the
/// next scripted reply (`done` when none is left); each session it opens has a new id.
#[derive(Clone)]
struct Seat {
    images: bool,
    replies: Arc<Mutex<VecDeque<String>>>,
    sessions: Arc<AtomicUsize>,
    heard: Heard,
}

impl Seat {
    fn new(images: bool, replies: &[&str]) -> Self {
        Self {
            images,
            replies: Arc::new(Mutex::new(
                replies.iter().map(|r| (*r).to_owned()).collect(),
            )),
            sessions: Arc::new(AtomicUsize::new(0)),
            heard: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

async fn peer(mut r: Reader, mut w: Writer, seat: Seat, session: String) {
    let config = json!([{"id":"model","name":"Model","category":"model","type":"select",
        "currentValue":"echo","options":[{"value":"echo","name":"Echo"}]}]);
    let mut line = String::new();
    loop {
        line.clear();
        if !matches!(r.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let request: Value = serde_json::from_str(&line).expect("JSON request");
        let Some(method) = request["method"].as_str().map(str::to_owned) else {
            continue;
        };
        (seat.heard.lock().expect("heard")).push((method.clone(), request["params"].clone()));
        let result = match method.as_str() {
            "initialize" if seat.images => json!({"protocolVersion":1,
                "agentInfo":{"name":"scripted-seat"},
                "agentCapabilities":{"promptCapabilities":{"image":true}}}),
            "initialize" => json!({"protocolVersion":1,"agentInfo":{"name":"scripted-seat"}}),
            "session/new" => json!({"sessionId":session,"configOptions":config}),
            "session/set_config_option" => json!({"configOptions":config}),
            "session/prompt" => {
                let reply = (seat.replies.lock().expect("replies").pop_front())
                    .unwrap_or_else(|| "done".to_owned());
                let chunk = json!({"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":reply}});
                let frame = json!({"jsonrpc":"2.0","method":"session/update",
                    "params":{"sessionId":session,"update":chunk}});
                send(&mut w, &frame).await;
                json!({"stopReason":"end_turn"})
            }
            _ => json!({}),
        };
        let answer = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        send(&mut w, &answer).await;
    }
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let (ours, theirs) = tokio::io::duplex(4 * MIB);
        let (client_read, client_write) = tokio::io::split(ours);
        let (peer_read, peer_write) = tokio::io::split(theirs);
        let session = format!("s-{}", self.sessions.fetch_add(1, Ordering::SeqCst) + 1);
        tokio::spawn(peer(
            BufReader::new(peer_read),
            peer_write,
            self.clone(),
            session,
        ));
        Box::pin(async move { Ok(nika_harness::drive(client_read, client_write, request)) })
    }
}

struct Ran {
    outcome: RunOutcome,
    events: Vec<Event>,
    heard: Vec<(String, Value)>,
    sessions: usize,
    api_calls: usize,
}

impl Ran {
    fn error(&self, task: &str) -> &crate::record::TaskErrorRecord {
        (self.outcome.records[task].error.as_ref()).expect("a failure record")
    }

    /// Every `permit_checked` fs frame's decision, in order.
    fn reads(&self) -> Vec<String> {
        (self.events.iter())
            .filter(|e| e.kind == EventKind::PermitChecked && e.str_field("plane") == Some("fs"))
            .map(|e| e.str_field("decision").unwrap_or_default().to_owned())
            .collect()
    }

    /// Every `agent_vision_sent` frame of `look`: its attempt, its iteration and its record.
    fn sent(&self) -> Vec<(i64, Option<i64>, Value)> {
        (self.events.iter())
            .filter(|e| {
                e.kind.as_str() == "agent_vision_sent" && e.str_field("task") == Some("look")
            })
            .map(|e| {
                let record = e.str_field("vision_image").expect("a vision_image record");
                (
                    e.int_field("attempt").expect("an attempt"),
                    e.int_field("iteration"),
                    serde_json::from_str(record).expect("a JSON record"),
                )
            })
            .collect()
    }

    /// The content blocks of every `session/prompt` the peer read, in order.
    fn prompts(&self) -> Vec<Vec<Value>> {
        (self.heard.iter())
            .filter(|(method, _)| method == "session/prompt")
            .map(|(_, params)| params["prompt"].as_array().cloned().unwrap_or_default())
            .collect()
    }

    fn heard(&self, method: &str) -> bool {
        self.heard.iter().any(|(m, _)| m == method)
    }
}

/// The image blocks of one prompt as `(mimeType, data)`.
fn images(blocks: &[Value]) -> Vec<(String, String)> {
    (blocks.iter())
        .filter(|b| b["type"] == "image")
        .map(|b| {
            (
                b["mimeType"].as_str().unwrap_or_default().to_owned(),
                b["data"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// Check `yaml` (it must be check-clean: the run is the judge here), then run it on the real
/// builtin plane rooted at `project`, on `seat` (or on the engine's own loop without one).
async fn run(project: &Project, yaml: &str, seat: Option<Seat>) -> Ran {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "the run judges this one: {report:?}");
    let plane = Arc::new(
        BuiltinDispatcher::new(
            Arc::new(AnchoredFs::new(project.0.clone())),
            Arc::new(MockHttp::new()),
            Arc::new(MockClock::new()),
            Arc::new(NullEmitter::default()),
            Arc::new(NonInteractive::default()),
            Arc::new(NoWorkflow::default()),
        )
        .with_fs_boundary(crate::compose::fs_boundary_of(&wf)),
    );
    let invoke = Arc::new(InvokeVerb::new(plane));
    let api = Arc::new(MockProvider::new("mock"));
    let mut runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::clone(&api),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(project.0.clone()),
    );
    let (heard, sessions) = match &seat {
        Some(seat) => (Arc::clone(&seat.heard), Arc::clone(&seat.sessions)),
        None => (Arc::default(), Arc::default()),
    };
    if let Some(seat) = seat {
        runtime = runtime
            .with_harness_backend(Arc::new(seat), "scripted-seat".into())
            .expect("seated");
    }
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles (a task failure is data)");
    let heard = heard.lock().expect("heard").clone();
    Ran {
        outcome,
        events: sink.into_events(),
        heard,
        sessions: sessions.load(Ordering::SeqCst),
        api_calls: api.captured_requests().len(),
    }
}

/// One agent task `look` under `permits`, its `task` lines before `agent:`, its `agent`
/// lines after the prompt, then its `vision:` entries.
fn look(permits: &str, task: &str, agent: &str, entries: &[String]) -> String {
    format!(
        "nika: agent-vision\nmodel: mock/echo\n{permits}tasks:\n  look:\n{task}    agent:\n      \
         prompt: \"Describe the attached images.\"\n{agent}      vision:\n{}",
        entries.concat()
    )
}

fn file(path: &str) -> String {
    format!("        - source: file\n          path: \"{path}\"\n")
}

fn grant(read: &[&str]) -> String {
    let read: Vec<String> = read.iter().map(|r| format!("\"{r}\"")).collect();
    format!("permits:\n  fs: {{ read: [{}] }}\n", read.join(", "))
}

/// The images go after the prompt's text, in list order, with the session's first prompt;
/// each read writes one `permit_checked` frame first; each image sent writes one
/// `agent_vision_sent` frame whose record names its path, digest, size, type and header size
/// (absent when the header cannot be read), never its bytes, before the task settles.
#[tokio::test]
async fn the_images_ride_the_first_prompt_and_each_writes_a_frame_without_its_bytes() {
    let project = Project::new("sent");
    let style = png(640, 480, "style");
    let plan = headless_jpeg("plan");
    project.file("refs/style.png", &style);
    project.file("refs/plan.jpg", &plan);
    project.file("refs/sub/keep.txt", b"");
    let entries = [file("./refs/style.png"), file("./refs/sub/../plan.jpg")];
    let ran = run(
        &project,
        &look(&grant(&["./refs/**"]), "", "", &entries),
        Some(Seat::new(true, &[])),
    )
    .await;
    let journal = serde_json::to_string(&ran.events).expect("the frames serialize");
    assert!(
        !journal.contains(&b64(&style)),
        "an image's bytes reached a frame"
    );
    assert!(
        !journal.contains(&b64(&plan)),
        "an image's bytes reached a frame"
    );
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    let prompts = ran.prompts();
    assert_eq!(prompts.len(), 1, "one turn");
    assert_eq!(prompts[0][0]["type"], "text", "the text comes first");
    assert_eq!(
        images(&prompts[0]),
        [
            ("image/png".to_owned(), b64(&style)),
            ("image/jpeg".to_owned(), b64(&plan))
        ],
        "the bytes read, unchanged, in list order"
    );
    assert_eq!(ran.reads(), ["allow", "allow"], "one frame per read");
    let sent = ran.sent();
    assert_eq!(sent.len(), 2, "one frame per image sent");
    let digest = |bytes: &[u8]| format!("{:x}", sha2::Sha256::digest(bytes));
    assert_eq!(
        sent[0],
        (
            1,
            None,
            json!({"schema":"nika/agent-vision-image@1","index":0,"path":"refs/style.png",
                "sha256":digest(&style),"size_bytes":style.len(),"mime_type":"image/png",
                "width":640,"height":480,"block":"image"})
        )
    );
    assert_eq!(
        sent[1].2,
        json!({"schema":"nika/agent-vision-image@1","index":1,"path":"refs/plan.jpg",
            "sha256":digest(&plan),"size_bytes":plan.len(),"mime_type":"image/jpeg",
            "block":"image"}),
        "a header that gives no size leaves width and height out"
    );
    let at = |pred: &dyn Fn(&Event) -> bool| ran.events.iter().position(pred);
    let last_read = (ran.events.iter())
        .rposition(|e| e.kind == EventKind::PermitChecked && e.str_field("plane") == Some("fs"));
    let first_sent = at(&|e| e.kind.as_str() == "agent_vision_sent");
    let settled =
        at(&|e| e.kind == EventKind::TaskCompleted && e.str_field("task") == Some("look"));
    assert!(
        last_read < first_sent && first_sent < settled,
        "read, then sent, then settled"
    );
}

/// A repair prompt on the same session carries no image; a `retry:` attempt opens its own
/// session, reads and judges every file again, sends them with its first prompt and writes
/// its own frames.
#[tokio::test]
async fn a_repair_prompt_sends_no_image_and_each_retry_attempt_reads_and_sends_again() {
    let project = Project::new("retry");
    let style = png(32, 32, "retry");
    project.file("refs/style.png", &style);
    let retry = "    retry: { max_attempts: 2, backoff_ms: 1, on_codes: [NIKA-INFER-002] }\n";
    let schema = "      schema: { type: object, required: [title], properties: { title: { \
                  type: string } } }\n";
    let missing = r#"{"note": "a boat"}"#;
    let ran = run(
        &project,
        &look(
            &grant(&["./refs/**"]),
            retry,
            schema,
            &[file("./refs/style.png")],
        ),
        Some(Seat::new(true, &[missing, missing, r#"{"title": "Boat"}"#])),
    )
    .await;
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    let prompts = ran.prompts();
    let counts: Vec<usize> = prompts.iter().map(|p| images(p).len()).collect();
    assert_eq!(
        counts,
        [1, 0, 1],
        "first prompt, repair prompt, the retry's first prompt"
    );
    assert_eq!(ran.sessions, 2, "each attempt opens its own session");
    assert_eq!(ran.reads(), ["allow", "allow"], "each attempt reads again");
    let attempts: Vec<i64> = ran.sent().iter().map(|(attempt, ..)| *attempt).collect();
    assert_eq!(attempts, [1, 2], "each attempt writes its own frame");
}

/// A seat whose `initialize` does not advertise image prompts refuses at `initialize`
/// (`NIKA-INFER-001`), after the reads: their `permit_checked` frames remain, no
/// `agent_vision_sent` frame is written, no session opens and no prompt goes out.
#[tokio::test]
async fn a_seat_without_image_prompts_refuses_infer_001_and_writes_no_vision_frame() {
    let project = Project::new("no-images");
    project.file("refs/style.png", &png(8, 8, "x"));
    let ran = run(
        &project,
        &look(&grant(&["./refs/**"]), "", "", &[file("./refs/style.png")]),
        Some(Seat::new(false, &[])),
    )
    .await;
    assert_eq!(ran.error("look").code, "NIKA-INFER-001");
    assert_eq!(ran.reads(), ["allow"]);
    assert!(
        ran.sent().is_empty(),
        "a refused attempt writes no vision frame"
    );
    assert!(!ran.heard("session/new"), "refused before the session");
    assert!(!ran.heard("session/prompt"), "nothing was sent");
}

/// On the engine's own loop there is no session to send images to: `NIKA-INFER-006`, not
/// transient, before any read and before any provider call.
#[tokio::test]
async fn the_engine_loop_refuses_vision_infer_006_before_any_read() {
    let project = Project::new("engine-loop");
    project.file("refs/style.png", &png(8, 8, "x"));
    let ran = run(
        &project,
        &look(&grant(&["./refs/**"]), "", "", &[file("./refs/style.png")]),
        None,
    )
    .await;
    let error = ran.error("look");
    assert_eq!(error.code, "NIKA-INFER-006");
    assert!(!error.transient, "never transient");
    assert!(
        error.message.contains("engine's own loop"),
        "{}",
        error.message
    );
    assert!(ran.reads().is_empty(), "no file was read");
    assert_eq!(ran.api_calls, 0, "no provider call");
}

/// On a seat, a `source: url` entry is refused before any file is read and before the
/// session opens: Nika never fetches the image, and the application would.
#[tokio::test]
async fn a_url_entry_on_a_seat_refuses_infer_006_before_any_read() {
    let project = Project::new("url");
    project.file("refs/style.png", &png(8, 8, "x"));
    let entries = [
        file("./refs/style.png"),
        "        - source: url\n          url: \"https://example.com/boat.png\"\n".to_owned(),
    ];
    let ran = run(
        &project,
        &look(&grant(&["./refs/**"]), "", "", &entries),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert_eq!(ran.error("look").code, "NIKA-INFER-006");
    assert!(ran.reads().is_empty(), "no file was read");
    assert_eq!(ran.sessions, 0, "no session opened");
}

/// A file past 6 MiB (judged by its size before its bytes are read), files past 8 MiB
/// together, or bytes of another type (whatever the extension) refuse `NIKA-INFER-006`, not
/// transient, before the session opens; the reads made keep their frames.
#[tokio::test]
async fn a_file_past_a_limit_or_of_another_type_refuses_infer_006_and_opens_no_session() {
    let project = Project::new("limits");
    project.file("refs/big.png", &png_of(6 * MIB + 1));
    project.file("refs/seven.png", &png_of(7 * MIB));
    project.file("refs/half-a.png", &png_of(9 * MIB / 2));
    project.file("refs/half-b.png", &png_of(9 * MIB / 2));
    project.file("refs/notes.png", b"plain text, named like an image");
    for (entries, reads, says) in [
        (vec![file("./refs/big.png")], 1, "6291457 bytes"),
        (vec![file("./refs/seven.png")], 1, "7340032 bytes"),
        (
            vec![file("./refs/half-a.png"), file("./refs/half-b.png")],
            2,
            "together",
        ),
        (
            vec![file("./refs/notes.png")],
            1,
            "not a PNG, JPEG, GIF or WebP",
        ),
    ] {
        let seat = Seat::new(true, &[]);
        let ran = run(
            &project,
            &look(&grant(&["./refs/**"]), "", "", &entries),
            Some(seat),
        )
        .await;
        let error = ran.error("look");
        assert_eq!(error.code, "NIKA-INFER-006", "{says}");
        assert!(!error.transient, "{says}");
        assert!(error.message.contains(says), "{}", error.message);
        assert_eq!(ran.reads().len(), reads, "{says}");
        assert!(ran.sent().is_empty(), "{says}");
        assert_eq!(ran.sessions, 0, "{says}: no session opened");
    }
}

/// An entry listed twice is read twice, sent twice, and counts twice toward the limits.
#[tokio::test]
async fn an_entry_listed_twice_is_read_twice_sent_twice_and_counted_twice() {
    let project = Project::new("twice");
    let style = png(8, 8, "twice");
    project.file("refs/style.png", &style);
    project.file("refs/half.png", &png_of(9 * MIB / 2));
    let twice = [file("./refs/style.png"), file("./refs/style.png")];
    let ran = run(
        &project,
        &look(&grant(&["./refs/**"]), "", "", &twice),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    assert_eq!(ran.reads().len(), 2);
    assert_eq!(images(&ran.prompts()[0]).len(), 2);
    let indexes: Vec<Value> = ran
        .sent()
        .iter()
        .map(|(.., r)| r["index"].clone())
        .collect();
    assert_eq!(indexes, [json!(0), json!(1)]);
    let twice = [file("./refs/half.png"), file("./refs/half.png")];
    let ran = run(
        &project,
        &look(&grant(&["./refs/**"]), "", "", &twice),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert_eq!(
        ran.error("look").code,
        "NIKA-INFER-006",
        "4.5 MiB twice is past 8 MiB"
    );
}

/// A symbolic link at any component on the way to a file the grant admits (the first
/// directory, one in the middle, the file's own name, one a `..` would step back across, or
/// one on the path of a file outside the project) refuses `NIKA-FILE-001` after the read's one
/// `permit_checked` frame and before any byte is read, even when it points inside the grant.
#[tokio::test]
async fn a_link_at_any_component_refuses_file_001_before_the_file_is_read() {
    let project = Project::new("links");
    let outside = Project::new("links-outside");
    let real = project.file("real/style.png", &png(8, 8, "real"));
    project.file("real/sub/keep.txt", b"");
    project.file("deep/keep.txt", b"");
    project.link("refs", &project.0.join("real"));
    project.link("named/style.png", &real);
    project.link("deep/mid", &project.0.join("real"));
    project.link("deep/hop", &project.0.join("real/sub"));
    outside.file("real/style.png", &png(8, 8, "away"));
    outside.link("alias", &outside.0.join("real"));
    let away = outside.0.join("alias/style.png");
    let away = away.to_string_lossy();
    let outside_grant = format!("{}/**", outside.0.display());
    let grant = grant(&[
        "./refs/**",
        "./named/**",
        "./real/**",
        "./deep/**",
        &outside_grant,
    ]);
    for path in [
        "./refs/style.png",
        "./deep/mid/style.png",
        "./named/style.png",
        "./deep/hop/../style.png",
        &*away,
    ] {
        let ran = run(
            &project,
            &look(&grant, "", "", &[file(path)]),
            Some(Seat::new(true, &[])),
        )
        .await;
        let error = ran.error("look");
        assert_eq!(error.code, "NIKA-FILE-001", "{path}: {}", error.message);
        assert!(!error.transient, "{path}");
        assert!(error.message.contains("symbolic link"), "{}", error.message);
        assert_eq!(
            ran.reads(),
            ["allow"],
            "{path}: judged once, then refused at the walk"
        );
        assert_eq!(ran.sessions, 0, "{path}: no session opened");
    }
}

/// The grant is judged first: a path outside `permits.fs.read` on its text (a link on its way
/// included) refuses `NIKA-SEC-004` with one deny frame and nothing opened; a path the text
/// admits whose link resolves outside refuses `NIKA-SEC-004` at the read's own canonical
/// judgment. Each names where the image would have gone, never `NIKA-FILE-001`.
#[tokio::test]
async fn a_path_outside_the_grant_refuses_sec_004_before_any_link_is_judged() {
    let project = Project::new("outside-grant");
    let away = Project::new("outside-grant-away");
    project.file("refs/style.png", &png(8, 8, "in"));
    project.link("alias", &project.0.join("refs"));
    let secret = away.file("secret.png", &png(8, 8, "away"));
    project.link("refs/out.png", &secret);
    let plain = grant(&["./refs/**"]);
    let by_text = format!("{plain}const:\n  dir: alias\n");
    for (permits, path, why) in [
        (
            by_text.as_str(),
            "./${{ const.dir }}/style.png",
            "outside by its text",
        ),
        (plain.as_str(), "./refs/out.png", "resolves outside"),
    ] {
        let ran = run(
            &project,
            &look(permits, "", "", &[file(path)]),
            Some(Seat::new(true, &[])),
        )
        .await;
        let error = ran.error("look");
        assert_eq!(error.code, "NIKA-SEC-004", "{why}: {}", error.message);
        assert!(!error.transient, "{why}");
        assert!(
            error.message.contains("reaches the seat's application"),
            "{why}: {}",
            error.message
        );
        assert_eq!(ran.reads(), ["deny"], "{why}: one deny frame");
        assert!(ran.sent().is_empty(), "{why}");
        assert_eq!(ran.sessions, 0, "{why}: no session opened");
    }
}

/// A FIFO the grant admits is opened without waiting for a writer and refused as no regular
/// file, with the read's own code, before the session opens: the run never hangs on it.
#[tokio::test]
async fn a_fifo_in_the_grant_is_refused_without_waiting() {
    use nika_kernel::process::{ShellCommand, ShellRunDyn as _};
    let project = Project::new("fifo");
    project.file("refs/keep.txt", b"");
    let pipe = project.0.join("refs/pipe.png");
    let made = nika_exec_runner::TokioShell::new()
        .run(ShellCommand::new("mkfifo").arg(pipe.to_string_lossy()))
        .await
        .expect("mkfifo runs");
    assert_eq!(made.status, 0, "the FIFO exists");
    let ran = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        run(
            &project,
            &look(&grant(&["./refs/**"]), "", "", &[file("./refs/pipe.png")]),
            Some(Seat::new(true, &[])),
        ),
    )
    .await
    .expect("the run settles without a writer on the FIFO");
    let error = ran.error("look");
    assert_eq!(error.code, "NIKA-BUILTIN-READ-002", "{}", error.message);
    assert!(error.message.contains("regular file"), "{}", error.message);
    assert_eq!(ran.reads(), ["allow"]);
    assert_eq!(ran.sessions, 0, "no session opened");
}

/// A file of exactly 6 MiB, and files of exactly 8 MiB together, are sent.
#[tokio::test]
async fn a_file_of_exactly_6_mib_and_files_of_exactly_8_mib_together_are_sent() {
    let project = Project::new("exact");
    project.file("refs/six.png", &png_of(6 * MIB));
    project.file("refs/two.png", &png_of(2 * MIB));
    let ran = run(
        &project,
        &look(
            &grant(&["./refs/**"]),
            "",
            "",
            &[file("./refs/six.png"), file("./refs/two.png")],
        ),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    assert_eq!(images(&ran.prompts()[0]).len(), 2);
    let sizes: Vec<Value> = (ran.sent().iter())
        .map(|(.., r)| r["size_bytes"].clone())
        .collect();
    assert_eq!(sizes, [json!(6 * MIB), json!(2 * MIB)]);
}

/// A GIF and a WebP ride a seat as their own types, with the size their headers give.
#[tokio::test]
async fn a_gif_and_a_webp_are_sent_with_their_type_and_size() {
    let project = Project::new("gif-webp");
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&300u16.to_le_bytes());
    gif.extend_from_slice(&200u16.to_le_bytes());
    gif.extend_from_slice(&[0xF7, 0, 0]);
    let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x10\0\0\0".to_vec();
    webp.extend_from_slice(&(4000u32 - 1).to_le_bytes()[..3]);
    webp.extend_from_slice(&(3000u32 - 1).to_le_bytes()[..3]);
    project.file("refs/moving.gif", &gif);
    project.file("refs/photo.webp", &webp);
    let ran = run(
        &project,
        &look(
            &grant(&["./refs/**"]),
            "",
            "",
            &[file("./refs/moving.gif"), file("./refs/photo.webp")],
        ),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    assert_eq!(
        images(&ran.prompts()[0]),
        [
            ("image/gif".to_owned(), b64(&gif)),
            ("image/webp".to_owned(), b64(&webp))
        ]
    );
    let frames: Vec<(Value, Value, Value)> = (ran.sent().iter())
        .map(|(.., r)| {
            (
                r["mime_type"].clone(),
                r["width"].clone(),
                r["height"].clone(),
            )
        })
        .collect();
    assert_eq!(
        frames,
        [
            (json!("image/gif"), json!(300), json!(200)),
            (json!("image/webp"), json!(4000), json!(3000))
        ]
    );
}

/// Under `for_each`, the limits apply to each item's task on its own: two items of 5 MiB each
/// both run, each in its own session, each frame naming its item.
#[tokio::test]
async fn the_limits_apply_to_each_for_each_item_on_its_own() {
    let project = Project::new("fan");
    project.file("refs/a.png", &png_of(5 * MIB));
    project.file("refs/b.png", &png_of(5 * MIB));
    let fan = "    for_each: { items: ['a', 'b'], max_parallel: 1 }\n";
    let ran = run(
        &project,
        &look(
            &grant(&["./refs/**"]),
            fan,
            "",
            &[file("./refs/${{ item }}.png")],
        ),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    assert_eq!(ran.sessions, 2);
    let paths: Vec<(Option<i64>, Value)> = ran
        .sent()
        .into_iter()
        .map(|(_, iteration, r)| (iteration, r["path"].clone()))
        .collect();
    assert_eq!(
        paths,
        [
            (Some(0), json!("refs/a.png")),
            (Some(1), json!("refs/b.png"))
        ]
    );
}

/// A record never names an absolute host path: a file inside the project by its path relative
/// to the project root (an absolute path included), any other file by its file name only.
#[tokio::test]
async fn a_record_path_is_project_relative_or_the_file_name_alone() {
    let project = Project::new("paths");
    let outside = Project::new("paths-outside");
    project.file("refs/style.png", &png(8, 8, "in"));
    let away = outside.file("shared/plan.png", &png(8, 8, "out"));
    let inside = project.0.join("refs/style.png");
    let (inside, away) = (inside.to_string_lossy(), away.to_string_lossy());
    let ran = run(
        &project,
        &look(
            &grant(&[&inside, &away]),
            "",
            "",
            &[file(&inside), file(&away)],
        ),
        Some(Seat::new(true, &[])),
    )
    .await;
    assert!(ran.outcome.ok, "{:?}", ran.outcome.records["look"]);
    let paths: Vec<Value> = ran.sent().iter().map(|(.., r)| r["path"].clone()).collect();
    assert_eq!(paths, [json!("refs/style.png"), json!("plan.png")]);
}
