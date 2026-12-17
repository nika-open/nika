// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An agent turn whose seat reports a call that made an image, over a scripted duplex peer
//! opened as the spawner opens a row (spec 17 §Harness image requests): the route's recognizer
//! alone decides, its text is the seat's own report, judged against the prompts sent, and its
//! record follows its call's row. Every other call keeps its row alone, never its input.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::pin::Pin;

use futures_core::Stream;
use nika_kernel::ai::harness::{
    HarnessError, HarnessEvent, HarnessImage, HarnessImageRequest, HarnessRequest, HarnessToolCall,
    ImageRequestRecognizer, ToolCallStatus,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::ImageRequests;

type PeerReader = BufReader<ReadHalf<DuplexStream>>;
type PeerWriter = WriteHalf<DuplexStream>;

const SESSION: &str = "s-image-requests";

/// The task's prompt.
const PROMPT: &str = "Draw a red paper boat on a calm sea";

/// A planted value in the raw input of a call no recognizer reads, which no beat may hold.
const PLANTED: &str = "planted-brief-3e9b17c4";

async fn read(peer: &mut PeerReader) -> Value {
    let mut line = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(5), peer.read_line(&mut line))
        .await
        .expect("the client speaks within the deadline")
        .expect("read the client");
    serde_json::from_str(&line).expect("the client writes JSON lines")
}

async fn write(peer: &mut PeerWriter, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("JSON");
    bytes.push(b'\n');
    let _ = peer.write_all(&bytes).await;
    let _ = peer.flush().await;
}

fn update(fields: &Value) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update",
        "params":{"sessionId":SESSION,"update":fields}})
}

/// A `tool_call` creation with `fields`.
fn created(fields: Value) -> Value {
    let mut call = json!({"sessionUpdate":"tool_call"});
    merge(&mut call, fields);
    update(&call)
}

/// A `tool_call_update` with `fields`.
fn changed(fields: Value) -> Value {
    let mut call = json!({"sessionUpdate":"tool_call_update"});
    merge(&mut call, fields);
    update(&call)
}

fn merge(into: &mut Value, fields: Value) {
    if let (Some(into), Value::Object(fields)) = (into.as_object_mut(), fields) {
        into.extend(fields);
    }
}

/// Antigravity's call to its image subagent, as measured on 1.5.22, giving it `brief`.
fn subagent(id: &str, type_name: &str, brief: &str) -> Value {
    created(
        json!({"toolCallId":id,"name":"invoke_subagent","args":{},"status":"in_progress",
        "kind":"other","title":"Run invoke_subagent",
        "rawInput":{"Prompt":brief,"Role":"Image Generator","TypeName":type_name}}),
    )
}

/// Antigravity's own call `id` to its image tool, as measured on 1.5.24 in a session opened with
/// an agent profile, giving it `prompt` and the reference images `paths`.
fn generate_image(id: &str, prompt: &str, paths: &[&str]) -> Value {
    created(
        json!({"toolCallId":id,"status":"in_progress","kind":"other","title":"Run generate_image",
        "rawInput":{"AspectRatio":"1:1","ImageName":"red-paper-boat","ImagePaths":paths,
        "Prompt":prompt}}),
    )
}

/// The end of a call `id`, with no raw value.
fn completed(id: &str) -> Value {
    changed(json!({"toolCallId":id,"status":"completed"}))
}

/// codex-acp's image call `id` as it starts (its source: `rawInput {id}`).
fn codex_image_started(id: &str) -> Value {
    created(
        json!({"toolCallId":id,"title":"Image generation","kind":"other",
        "status":"in_progress","rawInput":{"id":id}}),
    )
}

/// codex-acp's image call `id` as it ends, with `raw_output`: a path-only image.
fn codex_image_ended(id: &str, raw_output: &Value) -> Value {
    changed(json!({"toolCallId":id,"status":"completed","rawOutput":raw_output}))
}

/// What the stream showed the engine.
struct Played {
    /// Every beat's name, in order.
    order: Vec<&'static str>,
    calls: Vec<HarnessToolCall>,
    requests: Vec<HarnessImageRequest>,
    images: Vec<HarnessImage>,
    /// Every beat, as debug text: what a consumer could ever read.
    seen: String,
    outcome: Result<(), HarnessError>,
}

/// One session on the row `seat` launched (none: a session no spawner opened): each turn's
/// frames after its prompt, then the prompt answered `end_turn` with its counts. A second turn
/// is the follow-up `repair` asks.
async fn play(seat: Option<&str>, turns: Vec<Vec<Value>>, repair: Option<&str>) -> Played {
    let (ours, theirs) = tokio::io::duplex(1024 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (peer_read, mut w) = tokio::io::split(theirs);
    let peer = tokio::spawn(async move {
        let mut r = BufReader::new(peer_read);
        let init = read(&mut r).await;
        let identity = json!({"protocolVersion":1,"agentCapabilities":{}});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":init["id"],"result":identity}),
        )
        .await;
        let new = read(&mut r).await;
        assert_eq!(new["method"], "session/new");
        let opened = json!({"sessionId": SESSION});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":new["id"],"result":opened}),
        )
        .await;
        for frames in turns {
            let prompt = read(&mut r).await;
            assert_eq!(prompt["method"], "session/prompt");
            for frame in &frames {
                write(&mut w, frame).await;
            }
            let ended = json!({"jsonrpc":"2.0","id":prompt["id"],"result":{
                "stopReason":"end_turn","usage":{"inputTokens":12,"outputTokens":3,
                "cachedReadTokens":0,"cachedWriteTokens":0,"thoughtTokens":0,
                "totalTokens":15}}});
            write(&mut w, &ended).await;
        }
    });
    let mut request = HarnessRequest::new(PROMPT, "/tmp");
    if repair.is_some() {
        request = request.with_follow_up();
    }
    let mut stream = crate::client::drive_profile(
        client_read,
        client_write,
        request,
        std::time::Duration::from_secs(crate::IDLE_TIMEOUT_SECS),
        None,
        None,
        None,
        seat.map(crate::client::StartJudge::launched),
    );
    let mut repair = repair.map(str::to_owned);
    let mut played = Played {
        order: Vec::new(),
        calls: Vec::new(),
        requests: Vec::new(),
        images: Vec::new(),
        seen: String::new(),
        outcome: Ok(()),
    };
    loop {
        let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
        if let Some(Ok(beat)) = &next {
            writeln!(played.seen, "{beat:?}").expect("a String takes the beat");
        }
        match next {
            Some(Ok(HarnessEvent::ToolCallObserved { call })) => {
                played.order.push("call");
                played.calls.push(*call);
            }
            Some(Ok(HarnessEvent::ImageRequestObserved { request })) => {
                played.order.push("request");
                played.requests.push(*request);
            }
            Some(Ok(HarnessEvent::ImageActivityObserved { .. })) => played.order.push("activity"),
            Some(Ok(HarnessEvent::ImageObserved { image })) => {
                played.order.push("image");
                played.images.push(*image);
            }
            Some(Ok(HarnessEvent::TurnEnded { follow_up, .. })) => {
                played.order.push("turn_ended");
                if let Some(prompt) = repair.take() {
                    follow_up.prompt(prompt);
                }
            }
            Some(Ok(HarnessEvent::TurnFailed { .. })) => played.order.push("turn_failed"),
            Some(Ok(HarnessEvent::Completed { .. })) => played.order.push("completed"),
            Some(Ok(_)) => {}
            Some(Err(error)) => {
                played.outcome = Err(error);
                break;
            }
            None => break,
        }
    }
    peer.await.expect("the scripted peer");
    played
}

/// The record the spec fixes for a request, field by field, for a text that starts at no line of
/// the prompt sent (never verbatim, its matched prefix 0) and a recognizer that reads no
/// references.
fn record(
    id: &str,
    recognizer: &str,
    role: &str,
    prompt: Option<&str>,
    in_sent_prompt: bool,
    status: &str,
) -> Value {
    json!({"schema":"nika/harness-image-request-observation@2","source":"harness_reported",
        "tool_call_id":id,"recognizer":recognizer,"prompt_role":role,
        "prompt":prompt.unwrap_or_default(),"prompt_bytes":prompt.map(str::len),
        "prompt_cut":false,"in_sent_prompt":in_sent_prompt,"status":status,
        "verbatim":false,"matched_prefix_bytes":prompt.map(|_| 0),"references":null,
        "references_more":null,"references_outside":null})
}

/// On the `codex` route, the call titled `Image generation` is an image request: its record,
/// right after its row, keeps the prompt as the image service rewrote it (`revisedPrompt` of
/// the call's end), which is not part of the prompt sent. The image the call returned names the
/// same call. Without the recognizer the turn sends no `request` beat at all.
#[tokio::test]
async fn a_codex_image_call_yields_its_revised_prompt_right_after_its_row() {
    let revised = "A red paper boat floating on a calm turquoise sea,\nflat illustration";
    let command = created(json!({"toolCallId":"cmd-1","kind":"execute","title":"ls",
        "status":"completed","rawInput":{"command":"ls"}}));
    let output = json!({"status":"completed","revisedPrompt":revised,
        "savedPath":"/outside/project/ig_1.png"});
    let turn = vec![
        command,
        codex_image_started("ig_1"),
        codex_image_ended("ig_1", &output),
    ];
    let played = play(Some("codex"), vec![turn], None).await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    assert_eq!(
        played.order,
        ["call", "activity", "image", "call", "request", "completed"]
    );
    let [request] = played.requests.as_slice() else {
        panic!("one request");
    };
    assert_eq!(
        request.record(),
        record(
            "ig_1",
            "codex.image_generation",
            "revised_prompt",
            Some(revised),
            false,
            "completed"
        )
    );
    assert_eq!(
        request.recognizer(),
        ImageRequestRecognizer::CodexImageGeneration
    );
    assert_eq!(played.calls[1].tool_call_id(), request.tool_call_id());
    assert_eq!(played.images[0].tool_call_id, request.tool_call_id());
}

/// On the `antigravity` route, the call whose raw input names `TypeName: "image-generator"` is
/// an image request: its record keeps the brief (`rawInput.Prompt`), which here is part of the
/// prompt sent, right after its row and at the call's last status.
#[tokio::test]
async fn an_antigravity_image_subagent_call_yields_its_brief() {
    let brief = "a red paper boat on a calm sea";
    let turn = vec![
        subagent("call_9f2", "image-generator", brief),
        completed("call_9f2"),
    ];
    let played = play(Some("antigravity"), vec![turn], None).await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    assert_eq!(played.order, ["call", "request", "completed"]);
    let [request] = played.requests.as_slice() else {
        panic!("one request");
    };
    assert_eq!(
        request.record(),
        record(
            "call_9f2",
            "antigravity.image_subagent",
            "subagent_brief",
            Some(brief),
            true,
            "completed"
        )
    );
    assert_eq!(played.calls[0].raw_input_bytes().map(|n| n > 0), Some(true));
}

/// On the `antigravity` route, the call titled `Run generate_image` is an image request with no
/// `TypeName`: its record keeps the prompt the seat's agent gave its image tool, role
/// `tool_prompt`, here the prompt sent whole on its line (verbatim, matched to its last byte),
/// and the references its raw input lists, the one outside the session directory counted, never
/// written.
#[tokio::test]
async fn an_antigravity_generate_image_call_yields_its_prompt_and_references() {
    let turn = vec![
        generate_image("call_524", PROMPT, &["/elsewhere/ref.png"]),
        completed("call_524"),
    ];
    let played = play(Some("antigravity"), vec![turn], None).await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    assert_eq!(played.order, ["call", "request", "completed"]);
    let [request] = played.requests.as_slice() else {
        panic!("one request");
    };
    let record = request.record();
    assert_eq!(
        (
            &record["recognizer"],
            &record["prompt_role"],
            &record["prompt"]
        ),
        (
            &json!("antigravity.generate_image"),
            &json!("tool_prompt"),
            &json!(PROMPT)
        )
    );
    assert_eq!(
        (
            &record["in_sent_prompt"],
            &record["verbatim"],
            &record["matched_prefix_bytes"]
        ),
        (&json!(true), &json!(true), &json!(PROMPT.len()))
    );
    assert_eq!(
        (
            &record["references"],
            &record["references_more"],
            &record["references_outside"]
        ),
        (&json!([]), &json!(0), &json!(1))
    );
    assert!(
        !played.seen.contains("elsewhere"),
        "an outside path is never written"
    );
}

/// The references of a `Run generate_image` call, judged against the session directory: a path
/// in it, taken lexically, is listed relative to it, a folder and a file it holds being no link;
/// one that leaves it, names it, is empty or
/// is no string is counted outside, and so is one that reaches a symbolic link below it, even
/// through a component a later `..` drops (the image tool resolves through it).
#[cfg(unix)]
#[test]
fn references_are_judged_against_the_session_directory_lexically() {
    let session = tempfile::tempdir().expect("a session directory");
    let root = session.path();
    std::fs::create_dir_all(root.join("refs")).expect("a folder");
    std::fs::write(root.join("refs/boat.png"), "an image").expect("a file");
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    std::os::unix::fs::symlink(elsewhere.path(), root.join("style")).expect("a link");
    let at = |rest: &str| format!("{}/{rest}", root.display());
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a name");
    let paths = json!([
        at("refs/boat.png"),
        "refs//waves/./crest.png",
        at("refs/../refs/sea.png"),
        at("style/boat.png"),
        "style/../refs/sea.png",
        at("refs/../../escape.png"),
        at(&format!("../{name}/rope.png")),
        "/elsewhere/ref.png",
        "",
        root.display().to_string(),
        "./refs/./a.png/",
        7
    ]);
    let request = judged(root, &paths);
    let references = request.references().expect("a list was reported");
    assert_eq!(
        references.listed(),
        [
            "refs/boat.png",
            "refs/waves/crest.png",
            "refs/sea.png",
            "refs/a.png"
        ]
    );
    assert_eq!((references.more(), references.outside()), (0, 8));

    let mut unlisted = ImageRequests::new(Some("antigravity"));
    unlisted.open_in(root);
    let drawn = call("g", "Run generate_image", "completed");
    unlisted.note(&drawn, &json!({"rawInput":{"Prompt":"a boat"}}));
    let request = unlisted.take(&drawn).expect("a request").judged_now();
    assert_eq!(
        request.references(),
        None,
        "no ImagePaths list: not reported"
    );
    assert_eq!(request.record()["references"], Value::Null);
}

/// A read below the session directory that fails but for the path's absence counts the
/// reference outside: a component that is a file, not a directory, and a folder whose
/// permission refuses the read. An absent path is no link, and stays listed.
#[cfg(unix)]
#[test]
fn a_failed_read_below_the_session_directory_counts_outside() {
    use std::os::unix::fs::PermissionsExt as _;
    let session = tempfile::tempdir().expect("a session directory");
    let root = session.path();
    std::fs::write(root.join("note.txt"), "a file").expect("a file");
    std::fs::create_dir(root.join("shut")).expect("a folder");
    let paths = json!(["note.txt/boat.png", "missing/boat.png", "shut/boat.png"]);
    let open = judged(root, &paths);
    let open = open.references().expect("a list");
    assert_eq!(open.listed(), ["missing/boat.png", "shut/boat.png"]);
    assert_eq!(open.outside(), 1, "a file is not a directory");

    let mode = |bits| std::fs::Permissions::from_mode(bits);
    std::fs::set_permissions(root.join("shut"), mode(0o000)).expect("shut");
    let refused = std::fs::symlink_metadata(root.join("shut/boat.png"))
        .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied);
    let shut = judged(root, &paths);
    std::fs::set_permissions(root.join("shut"), mode(0o755)).expect("open again");
    let shut = shut.references().expect("a list");
    if refused {
        assert_eq!(shut.listed(), ["missing/boat.png"]);
        assert_eq!(shut.outside(), 2, "a refused read counts outside");
    } else {
        // A user the permission does not bind (root) reads the folder: nothing was refused.
        assert_eq!(shut.listed(), ["missing/boat.png", "shut/boat.png"]);
    }
}

/// The request a `Run generate_image` call naming `paths` makes in a session opened in `root`.
fn judged(root: &std::path::Path, paths: &Value) -> HarnessImageRequest {
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(root);
    let drawn = call("g", "Run generate_image", "completed");
    requests.note(
        &drawn,
        &json!({"rawInput":{"Prompt":"a boat","ImagePaths":paths}}),
    );
    requests.take(&drawn).expect("a request").judged_now()
}

/// Only the first 64 references a call names are judged, except one longer than 1,024 bytes as
/// named: any other is counted with those left out, never outside, and never read, so a link it
/// reaches makes no difference. Past the bound here: one through a link, one outside, one no
/// string. A reference over 512 bytes as named is listed when its judged form holds 512 or less.
#[cfg(unix)]
#[test]
fn only_the_references_the_bound_names_are_judged() {
    let session = tempfile::tempdir().expect("a session directory");
    let root = session.path();
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    std::os::unix::fs::symlink(elsewhere.path(), root.join("style")).expect("a link");
    let mut paths: Vec<Value> = (0..63).map(|n| json!(format!("r/{n}.png"))).collect();
    paths.extend([
        json!("style/a.png"),
        json!("style/b.png"),
        json!("/elsewhere/c.png"),
        json!(7),
    ]);
    let request = judged(root, &Value::Array(paths));
    let references = request.references().expect("a list");
    assert_eq!(references.listed().len(), 16);
    assert_eq!((references.more(), references.outside()), (47 + 3, 1));

    let long = format!("{}b.png", "a/../".repeat(205));
    let under = format!("{}b.png", "a/../".repeat(203));
    // Two components, each under a file name's 255 bytes: a longer one fails its read.
    let wide = format!(
        "{}{}/{}.png",
        "x/../".repeat(120),
        "c".repeat(200),
        "d".repeat(200)
    );
    assert_eq!((long.len(), under.len(), wide.len()), (1030, 1020, 1005));
    let request = judged(root, &json!([long, under, wide, "style/../d.png"]));
    let references = request.references().expect("a list");
    let kept = format!("{}/{}.png", "c".repeat(200), "d".repeat(200));
    assert_eq!(references.listed(), ["b.png", kept.as_str()]);
    assert_eq!((references.more(), references.outside()), (1, 1));
}

/// The session directory is taken lexically, `.` and `..` in it included, and only an absolute
/// one is a root: under a relative one, every reference counts outside. An empty `ImagePaths`
/// list is reported as none, and a value that is not a list as not reported.
#[test]
fn the_session_directory_is_absolute_and_taken_lexically() {
    let session = tempfile::tempdir().expect("a session directory");
    let root = session.path();
    std::fs::create_dir(root.join("sub")).expect("a folder");
    let named = json!([format!("{}/a.png", root.display()), "b.png", "sub/c.png"]);
    let request = judged(&root.join("./sub/.."), &named);
    let references = request.references().expect("a list");
    assert_eq!(references.listed(), ["a.png", "b.png", "sub/c.png"]);
    assert_eq!((references.more(), references.outside()), (0, 0));

    let request = judged(
        std::path::Path::new("../project"),
        &json!(["a.png", "/abs/a.png"]),
    );
    let references = request.references().expect("a list");
    assert!(references.listed().is_empty());
    assert_eq!(
        references.outside(),
        2,
        "a relative session directory is no root"
    );

    let record = judged(root, &json!([])).record();
    let triple = (
        &record["references"],
        &record["references_more"],
        &record["references_outside"],
    );
    assert_eq!(triple, (&json!([]), &json!(0), &json!(0)), "an empty list");
    let record = judged(root, &json!("a.png")).record();
    assert_eq!(
        record["references"],
        Value::Null,
        "not a list: not reported"
    );
    assert_eq!(record["references_outside"], Value::Null);
}

/// On the `antigravity` route the title decides the recognizer and the last raw input the text:
/// a call retitled `Run generate_image` is read by that recognizer alone, and back the other way
/// the subagent's recognizer reads no references.
#[cfg(unix)]
#[test]
fn a_retitled_call_is_read_by_the_recognizer_its_title_names() {
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(std::path::Path::new("/nika-retitle-test/project"));
    let brief = json!({"rawInput":{"Prompt":"a brief","TypeName":"image-generator"}});
    let tool = json!({"rawInput":{"Prompt":"a boat","ImagePaths":["refs/a.png"]}});

    let mut drawn = call("r", "Run invoke_subagent", "in_progress");
    requests.note(&drawn, &brief);
    drawn.set_title("Run generate_image");
    requests.note(&drawn, &tool);
    let request = requests.take(&drawn).expect("a request").judged_now();
    let generate_image = ImageRequestRecognizer::AntigravityGenerateImage;
    assert_eq!(request.recognizer(), generate_image);
    assert_eq!(request.prompt(), Some("a boat"));
    let listed = request
        .references()
        .map(|references| references.listed().to_vec());
    assert_eq!(listed, Some(vec!["refs/a.png".to_owned()]));

    let mut back = call("s", "Run generate_image", "in_progress");
    requests.note(&back, &tool);
    back.set_title("Run invoke_subagent");
    requests.note(&back, &brief);
    let request = requests.take(&back).expect("a request").judged_now();
    let subagent = ImageRequestRecognizer::AntigravityImageSubagent;
    assert_eq!(request.recognizer(), subagent);
    assert_eq!(request.prompt(), Some("a brief"));
    assert_eq!(
        request.references(),
        None,
        "the subagent's recognizer reads none"
    );
}

/// A report that carries a title alone changes nothing kept, and a raw input reported under
/// another title is kept all the same: the title decides the image tool's match when the call is
/// sent, and the last raw input its text. Titled `Run generate_image` then retitled away, a call
/// naming no subagent has no request; retitled away with its raw input reported again, then
/// back by a title alone, it has its text and references; a subagent's call retitled to the
/// image tool keeps its brief, and reports no references, since its raw input listed none.
#[cfg(unix)]
#[test]
fn a_title_alone_moves_the_match_and_the_last_raw_input_stays() {
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(std::path::Path::new("/nika-retitle-test/project"));
    let tool = json!({"rawInput":{"Prompt":"a boat","ImagePaths":["refs/a.png"]}});
    let titled = |title: &str| json!({ "title": title });
    let generate_image = ImageRequestRecognizer::AntigravityGenerateImage;

    let mut away = call("a", "Run generate_image", "in_progress");
    requests.note(&away, &tool);
    away.set_title("Generated image");
    requests.note(&away, &titled("Generated image"));
    assert!(
        requests.take(&away).is_none(),
        "retitled away, no subagent named"
    );

    let mut back = call("b", "Run generate_image", "in_progress");
    requests.note(&back, &tool);
    back.set_title("Generated image");
    let mut away_with_input = tool.clone();
    merge(&mut away_with_input, titled("Generated image"));
    requests.note(&back, &away_with_input);
    back.set_title("Run generate_image");
    requests.note(&back, &titled("Run generate_image"));
    let request = requests.take(&back).expect("a request").judged_now();
    assert_eq!(request.recognizer(), generate_image);
    assert_eq!(request.prompt(), Some("a boat"));
    let listed = request
        .references()
        .map(|references| references.listed().len());
    assert_eq!(listed, Some(1), "its references back");

    let mut toward = call("c", "Run invoke_subagent", "in_progress");
    let brief = json!({"rawInput":{"Prompt":"a brief","TypeName":"image-generator"}});
    requests.note(&toward, &brief);
    toward.set_title("Run generate_image");
    requests.note(&toward, &titled("Run generate_image"));
    let request = requests.take(&toward).expect("a request").judged_now();
    assert_eq!(request.recognizer(), generate_image);
    assert_eq!(request.prompt(), Some("a brief"));
    assert_eq!(
        request.references(),
        None,
        "its raw input listed no ImagePaths"
    );
}

/// On `codex` too the title decides and the last raw output the text: an output a call reports
/// before it is titled `Image generation` is kept, and read once the title names the tool.
#[test]
fn a_codex_raw_output_before_its_title_is_kept() {
    let mut requests = ImageRequests::new(Some("codex"));
    let mut drawn = call("ig", "Running", "in_progress");
    requests.note(&drawn, &json!({"rawOutput":{"revisedPrompt":"a boat"}}));
    drawn.set_title("Image generation");
    requests.note(&drawn, &json!({"title":"Image generation"}));
    let request = requests.take(&drawn).expect("a request").judged_now();
    let codex = ImageRequestRecognizer::CodexImageGeneration;
    assert_eq!(request.recognizer(), codex);
    assert_eq!(request.prompt(), Some("a boat"));
}

/// codex-acp 2.16.1 under the AIR tool call contract sends no `rawOutput`: the revised prompt
/// opens its content's text (measured live on 2026-12-17) and is read from there. A text that
/// does not open with those words, or a content with none, keeps nothing.
#[test]
fn a_codex_2_image_call_yields_its_revised_prompt_from_its_content() {
    let mut requests = ImageRequests::new(Some("codex"));
    let drawn = call("exec-im", "Image generation", "completed");
    let content = json!({"content":[
        {"type":"content","content":{"type":"text","text":"Revised prompt: a flat red circle"}},
        {"type":"content","content":{"type":"image","data":"AAAA","mimeType":"image/png"}}]});
    requests.note(&drawn, &content);
    let request = requests.take(&drawn).expect("a request").judged_now();
    assert_eq!(
        request.recognizer(),
        ImageRequestRecognizer::CodexImageGeneration
    );
    assert_eq!(request.prompt(), Some("a flat red circle"));
    let mut other = ImageRequests::new(Some("codex"));
    let quiet = call("exec-q", "Image generation", "completed");
    other.note(
        &quiet,
        &json!({"content":[
        {"type":"content","content":{"type":"text","text":"a flat red circle"}}]}),
    );
    let request = other
        .take(&quiet)
        .expect("a request by its title")
        .judged_now();
    assert_eq!(request.prompt(), None);
    // Another route never reads it.
    let mut agy = ImageRequests::new(Some("antigravity"));
    let ran = call("a1", "Run generate_image", "completed");
    agy.note(&ran, &content);
    let request = agy.take(&ran).expect("a request").judged_now();
    assert_eq!(request.prompt(), None);
}

/// A name longer than 1,024 bytes takes its slot among the first 64 without widening them:
/// after it and 63 ordinary names, the 65th, through a link, is past the bound, never read and
/// counted with those left out, so nothing counts outside.
#[cfg(unix)]
#[test]
fn a_long_name_takes_its_slot_and_the_bound_stays_64() {
    let session = tempfile::tempdir().expect("a session directory");
    let root = session.path();
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    std::os::unix::fs::symlink(elsewhere.path(), root.join("style")).expect("a link");
    let mut paths = vec![json!("n".repeat(1025))];
    paths.extend((0..63).map(|n| json!(format!("r/{n}.png"))));
    paths.push(json!("style/a.png"));
    let request = judged(root, &Value::Array(paths));
    let references = request.references().expect("a list");
    assert_eq!(references.listed().len(), 16);
    assert_eq!((references.more(), references.outside()), (1 + 47 + 1, 0));
}

/// References that are not walked: each one to judge counts outside, none is listed, and those
/// left out as named stay left out.
#[test]
fn references_not_walked_count_outside_and_keep_those_left_out() {
    let named = json!({"ImagePaths":["a.png", 3, "b.png", "n".repeat(1025)]});
    let unread = super::Named::of(&named).expect("a list").unread();
    assert_eq!(unread.listed(), [] as [String; 0]);
    assert_eq!((unread.more(), unread.outside()), (1, 3));
}

/// The session's reads, its idle deadline `idle`.
#[cfg(unix)]
fn walks(idle: std::time::Duration) -> crate::client::walk::Walks {
    crate::client::walk::Walks::new(idle)
}

/// A request of `requests` taken as the call `id` made it, its raw input `tool`.
#[cfg(unix)]
fn taken(requests: &mut ImageRequests, id: &str, tool: &Value) -> super::Taken {
    let made = call(id, "Run generate_image", "completed");
    requests.note(&made, tool);
    requests.take(&made).expect("a request")
}

/// A walk of the session's references that does not answer in time counts them outside; no
/// other walk is started then: the references of each later request count outside at once, so
/// a session waits one idle deadline at most, whatever the number of requests.
#[cfg(unix)]
#[tokio::test]
async fn after_a_late_walk_the_session_walks_no_more() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut walks = walks(std::time::Duration::from_millis(20));
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(std::path::Path::new("/nika-stall-test/project"));
    let tool = json!({"rawInput":{"Prompt":"a boat","ImagePaths":["refs/a.png", 4]}});

    let (release, wait) = std::sync::mpsc::channel::<()>();
    let walk = move |named: &super::Named, root: Option<&std::path::Path>| {
        let _ = wait.recv();
        named.judge(root)
    };
    let first = taken(&mut requests, "first", &tool);
    let request = first.walked_by(&mut walks, walk).await;
    let references = request.references().expect("a list");
    assert_eq!(references.listed(), [] as [String; 0]);
    assert_eq!((references.more(), references.outside()), (0, 2));

    let started = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&started);
    let walk = move |named: &super::Named, root: Option<&std::path::Path>| {
        seen.store(true, Ordering::SeqCst);
        named.judge(root)
    };
    let second = taken(&mut requests, "second", &tool);
    let request = second.walked_by(&mut walks, walk).await;
    assert!(!started.load(Ordering::SeqCst), "no walk started");
    let references = request.references().expect("a list");
    assert_eq!(references.listed(), [] as [String; 0]);
    assert_eq!((references.more(), references.outside()), (0, 2));
    drop(release);
}

/// A folder read of the session that does not answer in time leaves its walks of references:
/// the next request's walk starts and judges.
#[cfg(unix)]
#[tokio::test]
async fn a_late_folder_read_leaves_the_walks_of_references() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::client::walk::{Reach, Walked};

    let mut walks = walks(std::time::Duration::from_millis(20));
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let late = walks.run(Reach::Folder, move || wait.recv().is_ok()).await;
    assert_eq!(late, Walked::Late);
    walks.set_idle(std::time::Duration::from_secs(30));

    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(std::path::Path::new("/nika-stall-test/project"));
    let tool = json!({"rawInput":{"Prompt":"a boat","ImagePaths":["refs/a.png", 4]}});
    let started = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&started);
    let walk = move |named: &super::Named, root: Option<&std::path::Path>| {
        seen.store(true, Ordering::SeqCst);
        named.judge(root)
    };
    let first = taken(&mut requests, "first", &tool);
    let request = first.walked_by(&mut walks, walk).await;
    assert!(started.load(Ordering::SeqCst), "the walk started");
    let references = request.references().expect("a list");
    assert_eq!(references.listed(), ["refs/a.png"]);
    assert_eq!((references.more(), references.outside()), (0, 1));
    drop(release);
}

/// A walk whose thread ends without answering counts the references outside, as a read that
/// failed, and does not stop the session's walks: the next request's walk starts and judges.
#[cfg(unix)]
#[tokio::test]
async fn a_walk_that_ends_without_answering_does_not_stop_the_next() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use nika_kernel::ai::harness::ImageReferences;

    let mut walks = walks(std::time::Duration::from_secs(30));
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(std::path::Path::new("/nika-stall-test/project"));
    let tool = json!({"rawInput":{"Prompt":"a boat","ImagePaths":["refs/a.png", 4]}});

    let walk = |_: &super::Named, _: Option<&std::path::Path>| -> ImageReferences {
        std::panic::resume_unwind(Box::new("no answer"))
    };
    let first = taken(&mut requests, "first", &tool);
    let request = first.walked_by(&mut walks, walk).await;
    let references = request.references().expect("a list");
    assert_eq!(references.listed(), [] as [String; 0]);
    assert_eq!((references.more(), references.outside()), (0, 2));

    let started = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&started);
    let walk = move |named: &super::Named, root: Option<&std::path::Path>| {
        seen.store(true, Ordering::SeqCst);
        named.judge(root)
    };
    let second = taken(&mut requests, "second", &tool);
    let request = second.walked_by(&mut walks, walk).await;
    assert!(started.load(Ordering::SeqCst), "the next walk started");
    let references = request.references().expect("a list");
    assert_eq!(references.listed(), ["refs/a.png"]);
    assert_eq!((references.more(), references.outside()), (0, 1));
}

/// A name of exactly 1,024 bytes is judged: read below the session directory, where a name
/// that long cannot exist, it counts outside; one byte more and it is left out, never read.
#[cfg(unix)]
#[test]
fn a_name_of_exactly_the_bound_is_judged() {
    let session = tempfile::tempdir().expect("a session directory");
    let at_bound = judged(session.path(), &json!(["n".repeat(1024)]));
    let references = at_bound.references().expect("a list");
    assert_eq!((references.more(), references.outside()), (0, 1));
    let past = judged(session.path(), &json!(["n".repeat(1025)]));
    let references = past.references().expect("a list");
    assert_eq!((references.more(), references.outside()), (1, 0));
}

/// The inputs fixtures 037 and 038 of the pinned spec record in their `provenance.json`
/// (`conformance/tests/runtime/trace/`), replayed through the engine's own judgements: the
/// records give the values those fixtures hold. Their session directory holds nothing on the
/// machine; where it does, the references are not compared.
#[cfg(unix)]
#[test]
fn the_spec_fixture_inputs_give_the_records_the_fixtures_hold() {
    let root = std::path::Path::new("/work/project");
    let tool_prompt = "A small red paper boat on calm blue water, soft morning light, in the \
                       style of the reference images.";
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(root);
    requests.sent(
        "Draw one image.\nA small red paper boat on calm blue water, soft morning light.\nUse \
         the attached images as the style reference.\n",
    );
    let drawn = call("fixture-generate-image", "Run generate_image", "completed");
    let paths = [
        "/work/project/style/boat.png",
        "/work/project/style/../refs/sea.png",
        "/srv/shared/palette.png",
        "refs//waves/./crest.png",
        "/work/project/../project/rope.png",
    ];
    let input = json!({"AspectRatio":"1:1","ImageName":"red-paper-boat","ImagePaths":paths,
        "Prompt":tool_prompt});
    requests.note(&drawn, &json!({ "rawInput": input }));
    let record = requests
        .take(&drawn)
        .expect("a request")
        .judged_now()
        .record();
    let judgements = |record: &Value| {
        [
            "in_sent_prompt",
            "verbatim",
            "matched_prefix_bytes",
            "prompt_bytes",
        ]
        .map(|key| record[key].clone())
    };
    let held = [json!(false), json!(false), json!(61), json!(100)];
    assert_eq!(judgements(&record), held, "037");
    if !root.exists() {
        let references = json!(["style/boat.png", "refs/sea.png", "refs/waves/crest.png"]);
        assert_eq!(record["references"], references, "037");
        let counts = (&record["references_more"], &record["references_outside"]);
        assert_eq!(counts, (&json!(0), &json!(2)), "037");
    }

    let brief = "A small red paper boat on calm blue water, soft morning light.";
    let mut requests = ImageRequests::new(Some("antigravity"));
    requests.open_in(root);
    requests.sent(
        "Draw one image.\nA small red paper boat on calm blue water, soft morning light.  \nNo \
         text in the image.\n",
    );
    let briefed = call("fixture-subagent", "Run invoke_subagent", "completed");
    let input = json!({"Prompt":brief,"TypeName":"image-generator"});
    requests.note(&briefed, &json!({ "rawInput": input }));
    let record = requests
        .take(&briefed)
        .expect("a request")
        .judged_now()
        .record();
    let held = [json!(true), json!(true), json!(62), json!(62)];
    assert_eq!(judgements(&record), held, "038");
    assert_eq!(record["references"], Value::Null, "038");
}

/// `in_sent_prompt` is whether the whole text, as the seat reported it, is one contiguous part
/// of a prompt sent on the session: a brief the agent rewrote is not; one taken from the
/// prompt is; one taken from the follow-up prompt of the second turn is too, the prompts of
/// both turns counting. A change of case is a change.
#[tokio::test]
async fn in_sent_prompt_is_judged_against_every_prompt_sent() {
    let first = vec![
        subagent(
            "rewritten",
            "image-generator",
            "A red paper boat, watercolor",
        ),
        completed("rewritten"),
        subagent("taken", "image-generator", "red paper boat"),
        completed("taken"),
        subagent("cased", "image-generator", "Red paper boat"),
        completed("cased"),
    ];
    let second = vec![
        subagent("repaired", "image-generator", "at night"),
        completed("repaired"),
    ];
    let played = play(
        Some("antigravity"),
        vec![first, second],
        Some("Draw it again at night"),
    )
    .await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    let judged: Vec<(&str, bool)> = (played.requests.iter())
        .map(|request| (request.tool_call_id(), request.in_sent_prompt()))
        .collect();
    assert_eq!(
        judged,
        [
            ("rewritten", false),
            ("taken", true),
            ("cased", false),
            ("repaired", true)
        ]
    );
}

/// Every other call keeps its row alone: another subagent, a command, and on another route
/// (or with no route: a session no spawner opened) the very call a recognizer reads elsewhere.
/// No beat is a request, the rows keep the sizes of their raw inputs, and no beat holds the
/// text of their inputs.
#[tokio::test]
async fn every_other_call_keeps_its_row_alone_and_never_its_input() {
    let other_calls = || {
        vec![
            subagent("research", "browser-agent", PLANTED),
            completed("research"),
            created(json!({"toolCallId":"cmd","kind":"execute","title":"echo",
                "status":"completed","rawInput":{"command":format!("echo {PLANTED}")}})),
        ]
    };
    let image_subagent = || {
        vec![
            subagent("drawn", "image-generator", PLANTED),
            completed("drawn"),
        ]
    };
    for (seat, turn, rows) in [
        (Some("antigravity"), other_calls(), 2),
        (Some("codex"), image_subagent(), 1),
        (Some("gemini-cli"), image_subagent(), 1),
        (None, image_subagent(), 1),
    ] {
        let played = play(seat, vec![turn], None).await;
        assert!(played.outcome.is_ok(), "{seat:?}: {:?}", played.outcome);
        assert!(played.requests.is_empty(), "{seat:?}: no request");
        assert_eq!(played.calls.len(), rows, "{seat:?}: every row is sent");
        assert!(
            (played.calls.iter()).all(|call| call.raw_input_bytes().is_some_and(|n| n > 0)),
            "{seat:?}: each row keeps its input's size"
        );
        assert!(
            !played.seen.contains(PLANTED),
            "{seat:?}: an input's text reached a beat"
        );
    }
}

/// The call's last report decides: a Codex image call whose end reports no rewritten prompt
/// has a record with no text (empty, its size `null`, not in a sent prompt); an Antigravity
/// call whose later raw input names another subagent is no request any more.
#[tokio::test]
async fn the_last_report_of_a_call_decides_its_request() {
    let output = json!({"status":"completed","savedPath":"/outside/ig_2.png"});
    let codex = vec![
        codex_image_started("ig_2"),
        codex_image_ended("ig_2", &output),
    ];
    let played = play(Some("codex"), vec![codex], None).await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    let [request] = played.requests.as_slice() else {
        panic!("one request");
    };
    assert_eq!(
        request.record(),
        record(
            "ig_2",
            "codex.image_generation",
            "revised_prompt",
            None,
            false,
            "completed"
        )
    );

    let antigravity = vec![
        subagent("turned", "image-generator", "a boat"),
        changed(json!({"toolCallId":"turned","status":"completed",
            "rawInput":{"Prompt":"a boat","TypeName":"browser-agent"}})),
    ];
    let played = play(Some("antigravity"), vec![antigravity], None).await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    assert_eq!(played.order, ["call", "completed"]);
}

/// A call still open when the turn ends is sent then, at its last status: its request follows
/// it there, before the turn's end.
#[tokio::test]
async fn an_open_image_call_sends_its_request_at_the_turn_end() {
    let turn = vec![subagent("open", "image-generator", "a red paper boat")];
    let played = play(Some("antigravity"), vec![turn], None).await;
    assert!(played.outcome.is_ok(), "{:?}", played.outcome);
    assert_eq!(played.order, ["call", "request", "completed"]);
    assert_eq!(played.requests[0].status(), ToolCallStatus::InProgress);
    assert_eq!(played.requests[0].record()["status"], "in_progress");
}

/// A call `id` at `status`, titled `title`.
fn call(id: &str, title: &str, status: &str) -> HarnessToolCall {
    let mut call = HarnessToolCall::new(id);
    call.set_title(title);
    call.set_status(status);
    call
}

/// The join an image read from the session folder takes: the id of the session's request when
/// it sent exactly one, counted by id; none when it sent none or two.
#[test]
fn only_one_request_sent_names_the_session_request() {
    let image = json!({"rawInput":{"Prompt":"a boat","TypeName":"image-generator"}});
    let mut requests = ImageRequests::new(Some("antigravity"));
    assert_eq!(requests.only(), None, "none sent");
    let first = call("one", "Run invoke_subagent", "completed");
    requests.note(&first, &image);
    assert_eq!(requests.only(), None, "noted, not yet sent");
    assert!(requests.take(&first).is_some());
    assert_eq!(requests.only(), Some("one"));
    assert!(requests.take(&first).is_none(), "taken once");
    let second = call("two", "Run invoke_subagent", "completed");
    requests.note(&second, &image);
    assert!(requests.take(&second).is_some());
    assert_eq!(requests.only(), None, "two sent");
}

/// Past the attempt's budget of request text, a request keeps its size, its judgement and its
/// status, and records the marker alone, cut: eight requests of a whole 32 KiB fit in 256 KiB,
/// the ninth does not.
#[test]
fn past_the_attempt_budget_a_request_records_its_size_alone() {
    let brief = "b".repeat(HarnessImageRequest::MAX_PROMPT_BYTES);
    let image = json!({"rawInput":{"Prompt":brief,"TypeName":"image-generator"}});
    let mut requests = ImageRequests::new(Some("antigravity"));
    let fit = HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES / HarnessImageRequest::MAX_PROMPT_BYTES;
    for n in 0..=fit {
        let drawn = call(&format!("c{n}"), "Run invoke_subagent", "completed");
        requests.note(&drawn, &image);
        let request = requests.take(&drawn).expect("a request").judged_now();
        assert_eq!(request.prompt_bytes(), Some(32_768), "call {n}");
        if n < fit {
            assert_eq!(request.prompt(), Some(brief.as_str()), "call {n} fits");
            assert!(!request.prompt_cut(), "call {n}");
        } else {
            assert_eq!(request.prompt(), Some("…"), "call {n} is past the budget");
            assert!(request.prompt_cut(), "call {n}");
            assert_eq!(request.record()["status"], "completed");
        }
    }
}

/// A session with no recognizer keeps no prompt and reads no call; on the `codex` route a
/// call is read only while it is titled `Image generation`.
#[test]
fn a_recognizer_is_bound_to_its_route() {
    let image = json!({"rawInput":{"Prompt":"a boat","TypeName":"image-generator"}});
    for seat in [None, Some("gemini-cli"), Some("claude-code")] {
        let mut requests = ImageRequests::new(seat);
        assert!(!requests.recognizes());
        requests.sent(PROMPT);
        assert!(requests.sent.is_empty(), "{seat:?} kept a prompt");
        let drawn = call("drawn", "Run invoke_subagent", "completed");
        requests.note(&drawn, &image);
        assert!(requests.take(&drawn).is_none(), "{seat:?} read a call");
    }
    let mut codex = ImageRequests::new(Some("codex"));
    let mut renamed = call("ig", "Image generation", "in_progress");
    codex.note(&renamed, &json!({}));
    renamed.set_title("Image generation (retry)");
    codex.note(&renamed, &json!({"rawOutput":{"revisedPrompt":"a boat"}}));
    assert!(codex.take(&renamed).is_none(), "no longer titled so");
}
