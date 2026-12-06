// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's own tool server for one attempt of an agent task that declares `images.draw:`
//! (spec 02 §Harness images, `draw:`): one MCP server, `nika`, serving one tool, `draw_image`,
//! over Streamable HTTP on the loopback interface, on a port the system picks, behind a bearer
//! drawn fresh for each attempt from the system's generator and compared in constant time. It
//! runs on a thread of its own, on a runtime of its own whose IO and time drivers are on, so it
//! serves whatever runtime its caller runs on, and nothing of its start can fail but as a typed
//! error.
//!
//! Each request is one `POST` read under a 30 s deadline and a size bound. A request whose
//! `Host` or `Origin` is not this loopback port, or that lacks the bearer, is refused before its
//! body is read as JSON. A call's arguments are read under the tool's strict input schema, its
//! references judged as session paths of the session directory (spec 17 §Session paths) on a
//! session read thread (`client/walk.rs`); the call then reaches the engine as a `DrawCall`,
//! and its answer goes back as MCP content: the image and one line of text, or a tool error
//! that states the rule. No deadline runs while the engine draws: the engine bounds the call
//! itself. The server answers one request per connection.
//!
//! Dropping the session's calls stops the server, its accept loop, every connection and its
//! thread with it.
//! The bearer appears in no rendering, error or answer.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_core::Stream;
use nika_kernel::ai::harness::{
    DRAW_MAX_REFERENCES, DRAW_SERVER_PREFIX, DRAW_TOOL, DrawAnswer, DrawCall, DrawReply,
    DrawRequest, EngineToolServer, EngineToolSession, HarnessError, HarnessToolMount,
    ImageReference, ImageReferences,
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::client::walk::{Reach, Walked};

#[cfg(test)]
mod tests;

/// How long a request may take to arrive whole, and its answer to leave.
const IO_DEADLINE: Duration = Duration::from_secs(30);
/// How long a request's line and headers may take to arrive: a connection that sends no head
/// in time is answered `408` and frees its place among the [`MAX_CONNECTIONS`].
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
/// How long, once a connection is answered, the bytes its client still sends are read and
/// dropped: a request refused from its head leaves its body unread, and closing over unread
/// bytes resets the connection before the client reads the answer.
const DRAIN_DEADLINE: Duration = Duration::from_secs(2);
/// The most bytes of a request's line and headers.
const MAX_HEAD_BYTES: usize = 16 * 1024;
/// The most bytes of a request's body: a prompt and eight references fit many times over.
const MAX_BODY_BYTES: usize = 256 * 1024;
/// The most connections the server serves at once; a further one waits in the listener's
/// backlog until one of them ends.
const MAX_CONNECTIONS: usize = 8;
/// The protocol versions the server speaks, newest first; another asked is answered with the
/// newest.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// The edge range of a `size`, the builtin's.
const SIZE_EDGES: std::ops::RangeInclusive<u32> = 16..=8192;

/// The tool error of a call whose arguments the strict schema refuses.
const BAD_ARGUMENTS: &str = "draw_image takes `prompt` (a non-empty string), optional `size` \
     (WIDTHxHEIGHT, each edge 16 to 8192, or auto) and optional `references` (1 to 8 paths), \
     and nothing else; nothing was drawn";
/// The tool error of a call the engine did not answer: its attempt ended.
const NOT_SERVED: &str = "the call was not served: the task's attempt ended; nothing was drawn";

/// The server [`EngineToolServer`] opens: one per attempt, on loopback.
#[derive(Debug, Clone, Copy, Default)]
pub struct DrawServer;

impl DrawServer {
    /// Construct (INV-019).
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl EngineToolServer for DrawServer {
    fn open(&self, session_dir: &Path) -> Result<EngineToolSession, HarnessError> {
        let failed = |rule: &str| HarnessError::Session {
            reason: format!("the engine's image tool server could not start: {rule}"),
        };
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .map_err(|_| failed("no loopback port could be bound"))?;
        let port = (listener.local_addr())
            .map_err(|_| failed("the loopback port could not be read"))?
            .port();
        let bearer = mint();
        // The server's own runtime, its IO and time drivers on: the port is registered with a
        // reactor the server owns, whatever runtime the caller runs on, if any, so no runtime
        // the caller lacks can fail it. Dropped, it never waits (`Owned`).
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|_| failed("its runtime could not start"))?;
        let registered = {
            let _entered = runtime.enter();
            TcpListener::from_std(listener)
        };
        let runtime = Owned(Some(runtime));
        let listener = registered.map_err(|_| failed("the loopback port could not be served"))?;
        let (calls, received) = mpsc::channel(1);
        let (stop, stopped) = oneshot::channel();
        let served = Arc::new(Served {
            bearer: bearer.clone(),
            port,
            root: session_dir.to_path_buf(),
            stalled: AtomicBool::new(false),
            calls,
        });
        std::thread::Builder::new()
            .name("nika-draw-server".to_owned())
            .spawn(move || serve(&runtime, listener, served, stopped))
            .map_err(|_| failed("its thread could not start"))?;
        let url = format!("http://127.0.0.1:{port}/mcp");
        let mount = HarnessToolMount::new(server_name(), vec![DRAW_TOOL.to_owned()], url, bearer);
        let calls = Calls {
            received,
            _stop: stop,
        };
        Ok(EngineToolSession::new(mount, Box::pin(calls)))
    }
}

/// What every connection of one server reads: its bearer, its port, the session directory its
/// calls' references are judged against, whether a walk judging them did not answer in time,
/// and the lane its calls reach the engine on.
struct Served {
    bearer: String,
    port: u16,
    root: PathBuf,
    stalled: AtomicBool,
    calls: mpsc::Sender<DrawCall>,
}

/// The calls of one server; dropping them stops the server: its stop lane closes.
struct Calls {
    received: mpsc::Receiver<DrawCall>,
    _stop: oneshot::Sender<()>,
}

impl Stream for Calls {
    type Item = DrawCall;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<DrawCall>> {
        self.received.poll_recv(cx)
    }
}

/// The server's runtime. Dropping it shuts it down without waiting: an `open` that fails drops
/// it on the caller's thread, which may be inside an async context, where a waiting drop is
/// refused.
struct Owned(Option<tokio::runtime::Runtime>);

impl Drop for Owned {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

/// The server's thread: its accept loop until the session's calls are dropped (`stopped`
/// closes), then the runtime and every connection it holds end with it.
fn serve(
    runtime: &Owned,
    listener: TcpListener,
    served: Arc<Served>,
    stopped: oneshot::Receiver<()>,
) {
    if let Some(runtime) = &runtime.0 {
        runtime.block_on(async move {
            tokio::select! {
                () = accept_loop(listener, served) => {}
                _ = stopped => {}
            }
        });
    }
}

/// The attempt's server name: [`DRAW_SERVER_PREFIX`] and 16 lowercase hexadecimal digits from
/// a version 4 UUID of its own, never from the bearer. Only ASCII letters, digits and `_`, so
/// Claude Code names the tool `mcp__<name>__draw_image` with the name as it is.
fn server_name() -> String {
    let drawn = uuid::Uuid::new_v4().simple().to_string();
    format!("{DRAW_SERVER_PREFIX}{}", &drawn[..16])
}

/// The attempt's bearer: two version 4 UUIDs from the system's generator, 244 random bits, as
/// 64 hexadecimal digits.
fn mint() -> String {
    let (one, two) = (uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    format!("{one}{two}")
}

/// Accept connections until the server stops, each served on its own task, all owned here, at
/// most [`MAX_CONNECTIONS`] at once: the next is accepted once one of them has ended.
async fn accept_loop(listener: TcpListener, served: Arc<Served>) {
    let open = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        let Ok(permit) = Arc::clone(&open).acquire_owned().await else {
            return;
        };
        while connections.try_join_next().is_some() {}
        match listener.accept().await {
            Ok((stream, _)) => {
                let served = Arc::clone(&served);
                connections.spawn(async move {
                    // Held until the connection ends.
                    let _permit = permit;
                    connection(stream, served).await;
                });
            }
            // Out of descriptors, or a connection reset before it was taken: a beat, again.
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// One request read, answered, and the connection closed.
async fn connection(mut stream: TcpStream, served: Arc<Served>) {
    let read = read_request(&mut stream, &served);
    let answer = match tokio::time::timeout(IO_DEADLINE, read).await {
        Ok(Ok(request)) => answer(request, &served).await,
        Ok(Err(status)) => Reply::status(status),
        Err(_) => Reply::status(408),
    };
    let written = answer.bytes();
    let _ = tokio::time::timeout(IO_DEADLINE, async {
        let _ = stream.write_all(&written).await;
        let _ = stream.shutdown().await;
    })
    .await;
    // The answer is decided and sent: what the client still sends is read and dropped, at most
    // a body's bound and for a short while, so the close does not reset the answer.
    let _ = tokio::time::timeout(DRAIN_DEADLINE, drain(&mut stream)).await;
}

/// Read and drop what `stream` still brings until its client closes, [`MAX_BODY_BYTES`] at
/// most in all: no byte read here is parsed, kept or judged.
async fn drain(stream: &mut TcpStream) {
    let mut left = MAX_BODY_BYTES;
    let mut chunk = [0u8; 4096];
    while left > 0 {
        let room = left.min(chunk.len());
        match stream.read(&mut chunk[..room]).await {
            Ok(0) | Err(_) => return,
            Ok(read) => left = left.saturating_sub(read),
        }
    }
}

/// One request as read: its method, its target, the headers this server reads, its body. No
/// `Debug`: its `authorization` holds the bearer.
#[derive(Default)]
struct Request {
    method: String,
    target: String,
    host: Option<String>,
    origin: Option<String>,
    authorization: Option<String>,
    body: Vec<u8>,
}

/// The request on `stream`, or the status that refuses it: past a bound, malformed, or cut,
/// or refused from its head alone ([`refused`]) before any byte of its body is read.
async fn read_request(stream: &mut TcpStream, served: &Served) -> Result<Request, u16> {
    let mut buffer = Vec::with_capacity(4096);
    let head = read_head(stream, &mut buffer);
    let head_end = tokio::time::timeout(HEAD_DEADLINE, head)
        .await
        .map_err(|_| 408_u16)??;
    let head = std::str::from_utf8(&buffer[..head_end]).map_err(|_| 400_u16)?;
    let mut request = parse_head(head).ok_or(400_u16)?;
    if let Some(status) = refused(&request, served) {
        return Err(status);
    }
    let length = content_length(head)?;
    if length > MAX_BODY_BYTES {
        return Err(413);
    }
    let mut body = buffer[head_end + 4..].to_vec();
    while body.len() < length {
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).await.map_err(|_| 400_u16)?;
        if read == 0 {
            return Err(400);
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    request.body = body;
    Ok(request)
}

/// `stream` read into `buffer` until the request's head ends: where it ends, or the status
/// that refuses it (past the head's bound, or cut).
async fn read_head(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> Result<usize, u16> {
    loop {
        if let Some(at) = find(buffer, b"\r\n\r\n") {
            return Ok(at);
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Err(431);
        }
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).await.map_err(|_| 400_u16)?;
        if read == 0 {
            return Err(400);
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

/// Where `needle` starts in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The request line and the headers this server reads.
fn parse_head(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut line = lines.next()?.split(' ');
    let mut request = Request {
        method: line.next()?.to_owned(),
        target: line.next()?.to_owned(),
        ..Request::default()
    };
    for header in lines {
        let (name, value) = header.split_once(':')?;
        let value = Some(value.trim().to_owned());
        match name.trim().to_ascii_lowercase().as_str() {
            "host" => request.host = value,
            "origin" => request.origin = value,
            "authorization" => request.authorization = value,
            _ => {}
        }
    }
    Some(request)
}

/// The body's length: `0` without the header; chunked bodies are refused (411).
fn content_length(head: &str) -> Result<usize, u16> {
    let mut length = None;
    for header in head.split("\r\n").skip(1) {
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = Some(value.trim().parse().map_err(|_| 400_u16)?),
            "transfer-encoding" => return Err(411),
            _ => {}
        }
    }
    Ok(length.unwrap_or(0))
}

/// One HTTP answer: its status and, for a JSON-RPC answer, its body.
#[derive(Debug)]
struct Reply {
    status: u16,
    body: Option<Value>,
}

impl Reply {
    fn status(status: u16) -> Self {
        Self { status, body: None }
    }

    fn json(body: Value) -> Self {
        Self {
            status: 200,
            body: Some(body),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let reason = match self.status {
            200 => "OK",
            202 => "Accepted",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            408 => "Request Timeout",
            411 => "Length Required",
            413 => "Payload Too Large",
            431 => "Request Header Fields Too Large",
            _ => "Error",
        };
        let body = self.body.as_ref().map(Value::to_string).unwrap_or_default();
        let mut head = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.status,
            body.len()
        );
        if self.body.is_some() {
            head.push_str("Content-Type: application/json\r\n");
        }
        if self.status == 405 {
            head.push_str("Allow: POST\r\n");
        }
        if self.status == 401 {
            head.push_str("WWW-Authenticate: Bearer\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(body.as_bytes());
        bytes
    }
}

/// The status that refuses `request` from its head alone, before its body is read: the
/// endpoint, the host and origin, the bearer, then the method.
fn refused(request: &Request, served: &Served) -> Option<u16> {
    let path = request.target.split('?').next().unwrap_or_default();
    if path != "/mcp" {
        return Some(404);
    }
    if !loopback_named(request.host.as_deref(), served.port, false)
        || !loopback_named(request.origin.as_deref(), served.port, true)
    {
        return Some(403);
    }
    if !bearer_matches(request.authorization.as_deref(), &served.bearer) {
        return Some(401);
    }
    (request.method != "POST").then_some(405)
}

/// The answer to one request whose head passed the gates ([`refused`]): the JSON-RPC message.
async fn answer(request: Request, served: &Served) -> Reply {
    let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
        return Reply::json(rpc_error(&Value::Null, -32700, "the body is not JSON"));
    };
    let Some(id) = message.get("id").cloned() else {
        // A notification, or a response to nothing this server asked: accepted, unanswered.
        return Reply::status(202);
    };
    let method = message.get("method").and_then(Value::as_str);
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        Some("initialize") => initialized(&params),
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools": [tool()]}),
        Some("tools/call") => match call(&params, served).await {
            Ok(result) => result,
            Err(message) => return Reply::json(rpc_error(&id, -32602, message)),
        },
        _ => return Reply::json(rpc_error(&id, -32601, "the server serves no such method")),
    };
    Reply::json(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Whether `named`, a `Host` (`origin: false`) or an `Origin` (`origin: true`), names this
/// loopback port; an absent `Origin` is a client that is no browser, and passes.
fn loopback_named(named: Option<&str>, port: u16, origin: bool) -> bool {
    let Some(named) = named else {
        return origin;
    };
    let named = if origin {
        match named.strip_prefix("http://") {
            Some(rest) => rest,
            None => return false,
        }
    } else {
        named
    };
    ["127.0.0.1", "localhost"]
        .iter()
        .any(|host| named == format!("{host}:{port}"))
}

/// Whether `header` carries `bearer`, compared in constant time over its bytes (a length that
/// differs is no secret).
fn bearer_matches(header: Option<&str>, bearer: &str) -> bool {
    let Some(sent) = header.and_then(|header| header.strip_prefix("Bearer ")) else {
        return false;
    };
    bool::from(sent.as_bytes().ct_eq(bearer.as_bytes()))
}

/// A JSON-RPC error answer.
fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The `initialize` result: the version asked when the server speaks it, else its newest.
fn initialized(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|known| Some(**known) == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "nika", "version": env!("CARGO_PKG_VERSION")},
    })
}

/// The one tool, its input schema strict: `prompt` required, `size` and `references` optional,
/// nothing else.
fn tool() -> Value {
    json!({
        "name": DRAW_TOOL,
        "description": "Draw one image with the image model the task declares. The image comes \
            back in the result and becomes one of the task's images.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "minLength": 1,
                    "description": "What to draw."},
                "size": {"type": "string", "pattern": "^(auto|[0-9]{2,4}x[0-9]{2,4})$",
                    "description": "WIDTHxHEIGHT, each edge 16 to 8192, or auto."},
                "references": {"type": "array", "minItems": 1,
                    "maxItems": DRAW_MAX_REFERENCES,
                    "items": {"type": "string", "minLength": 1},
                    "description": "Reference images, as paths in the session directory."},
            },
            "required": ["prompt"],
            "additionalProperties": false,
        },
    })
}

/// A `tools/call`: the tool named, its arguments read under the strict schema, its references
/// judged, then the engine's answer. `Err` is a protocol error: another tool.
async fn call(params: &Value, served: &Served) -> Result<Value, &'static str> {
    if params.get("name").and_then(Value::as_str) != Some(DRAW_TOOL) {
        return Err("the server serves one tool, draw_image");
    }
    let arguments = params.get("arguments").unwrap_or(&Value::Null);
    let Some(read) = Arguments::read(arguments) else {
        return Ok(tool_error(BAD_ARGUMENTS));
    };
    let references = match read.references {
        None => None,
        Some(named) => Some(judged(served, named).await),
    };
    let (sender, receiver) = oneshot::channel();
    let reply = DrawReply::new(Box::new(move |answer| {
        let _ = sender.send(answer);
    }));
    let request = DrawRequest::new(read.prompt, read.size, references);
    if served
        .calls
        .send(DrawCall::new(request, reply))
        .await
        .is_err()
    {
        return Ok(tool_error(NOT_SERVED));
    }
    Ok(match receiver.await {
        Ok(DrawAnswer::Image {
            bytes,
            mime_type,
            text,
        }) => json!({"content": [
            {"type": "image", "data": STANDARD.encode(bytes), "mimeType": mime_type},
            {"type": "text", "text": text},
        ], "isError": false}),
        Ok(DrawAnswer::Refused { text }) => tool_error(&text),
        // A lane dropped unanswered, or an answer this server does not know: no image.
        Ok(_) | Err(_) => tool_error(NOT_SERVED),
    })
}

/// A tool error: one line of text stating the rule.
fn tool_error(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": true})
}

/// A call's arguments under the tool's strict input schema.
#[derive(Debug, PartialEq, Eq)]
struct Arguments {
    prompt: String,
    size: Option<String>,
    references: Option<Vec<String>>,
}

impl Arguments {
    /// The arguments `value` gives, or `None` when the schema refuses them: another key, an
    /// empty prompt, a size of another form or edge, a list of no reference or more than eight,
    /// or an entry that is not a non-empty string. `size: auto` reads as no size.
    fn read(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        if object
            .keys()
            .any(|key| !matches!(key.as_str(), "prompt" | "size" | "references"))
        {
            return None;
        }
        let prompt = object.get("prompt")?.as_str()?;
        if prompt.trim().is_empty() {
            return None;
        }
        let size = match object.get("size") {
            None => None,
            Some(size) => match sized(size.as_str()?)? {
                Size::Auto => None,
                Size::Exact(size) => Some(size),
            },
        };
        let references = match object.get("references") {
            None => None,
            Some(list) => {
                let list = list.as_array()?;
                if list.is_empty() || list.len() > DRAW_MAX_REFERENCES {
                    return None;
                }
                let named: Option<Vec<String>> = (list.iter())
                    .map(|entry| entry.as_str().filter(|path| !path.is_empty()))
                    .map(|path| path.map(str::to_owned))
                    .collect();
                Some(named?)
            }
        };
        Some(Self {
            prompt: prompt.to_owned(),
            size,
            references,
        })
    }
}

/// A `size` the schema takes.
enum Size {
    /// `auto`: the builtin's default.
    Auto,
    /// `WIDTHxHEIGHT`, each edge in range.
    Exact(String),
}

/// The `size` the schema reads in `size`, or `None` for one it refuses.
fn sized(size: &str) -> Option<Size> {
    if size == "auto" {
        return Some(Size::Auto);
    }
    let (width, height) = size.split_once('x')?;
    let edge = |text: &str| {
        (text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse::<u32>().ok())
            .flatten()
            .filter(|edge| SIZE_EDGES.contains(edge))
    };
    edge(width)?;
    edge(height)?;
    Some(Size::Exact(size.to_owned()))
}

/// The references a call names, judged as session paths of the session directory on a read
/// thread of their own within the I/O deadline, as every read of a session is
/// (`client/walk.rs`: one walk of named paths, under that kind's bound), never on the runtime's
/// blocking pool: a reference longer than 1,024 bytes is counted unjudged. A walk that does not
/// answer in time, or any after one of this server's did not, counts every reference outside.
async fn judged(served: &Served, named: Vec<String>) -> ImageReferences {
    let count = named.len();
    let root = served.root.clone();
    let judge = move || {
        let mut unjudged = 0_u64;
        let mut judged = Vec::with_capacity(named.len());
        for reference in &named {
            if reference.len() > ImageReferences::MAX_NAMED_BYTES {
                unjudged = unjudged.saturating_add(1);
            } else {
                judged.push(crate::client::image_requests::session_path(
                    &root, reference,
                ));
            }
        }
        ImageReferences::from_judged(judged).with_unjudged(unjudged)
    };
    if !served.stalled.load(Ordering::Acquire) {
        let mut walks = crate::client::walk::Walks::new(IO_DEADLINE);
        match walks.run(Reach::Named, judge).await {
            Walked::Done(judged) => return judged,
            Walked::Late => served.stalled.store(true, Ordering::Release),
            Walked::Failed | Walked::Skipped(_) => {}
        }
    }
    ImageReferences::from_judged(std::iter::repeat_n(ImageReference::Outside, count))
}
