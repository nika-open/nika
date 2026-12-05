// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A scripted Streamable HTTP server on a loopback port, for the remote
//! client's tests: it records every request it receives, then answers it
//! through the test's script, one thread per connection and
//! `Connection: close` on every answer, or, in keep-alive mode, several
//! requests per connection as a pooled client sends them. Nothing but
//! `127.0.0.1` is reached.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long a streamed answer waits for the client's answer to a request
/// of the server.
const AWAIT_ANSWER: Duration = Duration::from_secs(5);

/// One request the server received.
#[derive(Debug, Clone)]
pub(super) struct Seen {
    /// The HTTP method.
    pub(super) method: String,
    /// The request target.
    pub(super) path: String,
    /// The headers, by lowercased name.
    pub(super) headers: BTreeMap<String, String>,
    /// The body as JSON; `null` when empty or not JSON.
    pub(super) body: Value,
}

impl Seen {
    /// The JSON-RPC method of the body, when it carries one.
    pub(super) fn rpc_method(&self) -> Option<&str> {
        self.body.get("method").and_then(Value::as_str)
    }

    /// One header, by lowercased name.
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// Whether the body is the client's answer to a request of the server.
    pub(super) fn is_answer(&self) -> bool {
        self.body.get("method").is_none()
            && (self.body.get("result").is_some() || self.body.get("error").is_some())
    }
}

/// One step of a streamed answer.
pub(super) enum Part {
    /// One SSE event carrying this message.
    Event(Value),
    /// Bytes written as they are (comments, priming events, broken SSE).
    Raw(String),
    /// Wait until the client answered the server's request of this id.
    AwaitAnswer(Value),
    /// Wait this long.
    Pause(Duration),
}

/// How the server answers one request.
pub(super) enum Reply {
    /// A whole answer, its length declared.
    Whole {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    },
    /// `200` with `text/event-stream`, written part by part, then closed.
    Stream { parts: Vec<Part> },
    /// This status with a chunked body that never ends: chunks are written
    /// until the client closes the connection, or for [`ENDLESS_FOR`].
    Endless { status: u16 },
}

/// How long an endless body is written when the client never closes.
const ENDLESS_FOR: Duration = Duration::from_secs(30);

/// What a test answers each request with.
type Script = dyn Fn(&Seen) -> Reply + Send + Sync;

/// The running server; dropping it stops its accept loop.
pub(super) struct TestServer {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
    closed: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl TestServer {
    /// Listen on an ephemeral loopback port and answer through `script`,
    /// closing each connection after its answer.
    pub(super) fn start(script: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Self {
        Self::listen(script, false)
    }

    /// [`Self::start`], keeping each connection open after a whole answer
    /// (HTTP/1.1 keep-alive): a client then reuses it for its next request.
    pub(super) fn start_keep_alive(
        script: impl Fn(&Seen) -> Reply + Send + Sync + 'static,
    ) -> Self {
        Self::listen(script, true)
    }

    fn listen(script: impl Fn(&Seen) -> Reply + Send + Sync + 'static, keep_alive: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let addr = listener.local_addr().expect("its address");
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let closed = Arc::new(AtomicBool::new(false));
        let script: Arc<Script> = Arc::new(script);
        let (log, stop) = (Arc::clone(&seen), Arc::clone(&closed));
        let accept = std::thread::Builder::new()
            .name("mcp-test-server".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (script, log) = (Arc::clone(&script), Arc::clone(&log));
                    let _ = std::thread::Builder::new()
                        .name("mcp-test-connection".to_owned())
                        .spawn(move || serve_one(stream, script.as_ref(), &log, keep_alive));
                }
            })
            .expect("the accept thread");
        Self {
            addr,
            seen,
            closed,
            accept: Some(accept),
        }
    }

    /// The URL of `path` on this server.
    pub(super) fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// Every request received so far, in order.
    pub(super) fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The JSON-RPC messages received with `method`, in order.
    pub(super) fn rpc(&self, method: &str) -> Vec<Seen> {
        (self.seen().into_iter())
            .filter(|seen| seen.rpc_method() == Some(method))
            .collect()
    }

    /// The client's answers to the server's requests, in order.
    pub(super) fn answers(&self) -> Vec<Seen> {
        (self.seen().into_iter()).filter(Seen::is_answer).collect()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect(self.addr);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

/// Read each request of a connection, record it, answer it: one request,
/// or, under `keep_alive`, every request until the client closes it or a
/// streamed answer ends it.
fn serve_one(mut stream: TcpStream, script: &Script, log: &Mutex<Vec<Seen>>, keep_alive: bool) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    while let Some(seen) = read_request(&stream) {
        log.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(seen.clone());
        let reply = script(&seen);
        if !matches!(write_reply(&mut stream, reply, log, keep_alive), Ok(true)) {
            return;
        }
    }
}

/// One HTTP/1.1 request: its head, then the body its `Content-Length` sizes.
fn read_request(stream: &TcpStream) -> Option<Seen> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let method = words.next()?.to_owned();
    let path = words.next()?.to_owned();
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':')?;
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = (headers.get("content-length"))
        .and_then(|length| length.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Seen {
        method,
        path,
        headers,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    })
}

/// Write `reply`, then close the connection, unless `keep_alive` keeps it
/// open after a whole answer: `Ok(true)` when it stays open.
fn write_reply(
    stream: &mut TcpStream,
    reply: Reply,
    log: &Mutex<Vec<Seen>>,
    keep_alive: bool,
) -> std::io::Result<bool> {
    match reply {
        Reply::Whole {
            status,
            headers,
            body,
        } => {
            let close = if keep_alive {
                ""
            } else {
                "Connection: close\r\n"
            };
            let mut head = format!(
                "HTTP/1.1 {status} Scripted\r\nContent-Length: {}\r\n{close}",
                body.len()
            );
            for (name, value) in headers {
                let _ = write!(head, "{name}: {value}\r\n");
            }
            head.push_str("\r\n");
            stream.write_all(head.as_bytes())?;
            stream.write_all(body.as_bytes())?;
            if keep_alive {
                stream.flush()?;
                return Ok(true);
            }
        }
        Reply::Stream { parts } => {
            stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            )?;
            stream.flush()?;
            for part in parts {
                match part {
                    Part::Event(message) => {
                        stream.write_all(format!("data: {message}\n\n").as_bytes())?;
                    }
                    Part::Raw(text) => stream.write_all(text.as_bytes())?,
                    Part::AwaitAnswer(id) => await_answer(log, &id),
                    Part::Pause(pause) => std::thread::sleep(pause),
                }
                stream.flush()?;
            }
        }
        Reply::Endless { status } => {
            stream.write_all(
                format!(
                    "HTTP/1.1 {status} Scripted\r\nContent-Type: application/json\r\n\
                     Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )?;
            let chunk = format!("1000\r\n{}\r\n", " ".repeat(0x1000));
            let started = Instant::now();
            while started.elapsed() < ENDLESS_FOR {
                stream.write_all(chunk.as_bytes())?;
                stream.flush()?;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    stream.flush()?;
    stream.shutdown(std::net::Shutdown::Both)?;
    Ok(false)
}

/// Wait until the log holds the client's answer to request `id`, at most
/// [`AWAIT_ANSWER`].
fn await_answer(log: &Mutex<Vec<Seen>>, id: &Value) {
    let started = Instant::now();
    while started.elapsed() < AWAIT_ANSWER {
        let answered = (log.lock().unwrap_or_else(PoisonError::into_inner).iter())
            .any(|seen| seen.is_answer() && seen.body.get("id") == Some(id));
        if answered {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A whole JSON answer.
pub(super) fn json_reply(status: u16, body: &Value) -> Reply {
    Reply::Whole {
        status,
        headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
        body: body.to_string(),
    }
}

/// A bodiless answer with `headers`.
pub(super) fn status(status: u16, headers: &[(&str, &str)]) -> Reply {
    Reply::Whole {
        status,
        headers: (headers.iter())
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        body: String::new(),
    }
}

/// `202 Accepted`: what a notification or an answer gets.
pub(super) fn accepted() -> Reply {
    status(202, &[])
}

/// The JSON-RPC response to `seen` carrying `result`.
pub(super) fn rpc_result(seen: &Seen, result: Value) -> Value {
    let mut reply = json!({ "jsonrpc": "2.0", "id": seen.body["id"].clone() });
    reply["result"] = result;
    reply
}

/// An `initialize` result at protocol revision `version`.
pub(super) fn initialize_result(version: &str) -> Value {
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "scripted", "version": "0" },
        "instructions": "a scripted server",
    })
}

/// What every scripted server answers alike: `initialize` at 2025-11-25
/// (with `session` as its `Mcp-Session-Id` when given), `202` to a
/// notification or to an answer of the client, `200` to a `DELETE`. `None`
/// leaves the request to the test.
pub(super) fn handshake(seen: &Seen, session: Option<&str>) -> Option<Reply> {
    if seen.method == "DELETE" {
        return Some(status(200, &[]));
    }
    if seen.is_answer() {
        return Some(accepted());
    }
    match seen.rpc_method() {
        Some("initialize") => {
            let mut reply = json_reply(200, &rpc_result(seen, initialize_result("2025-11-25")));
            if let (Some(id), Reply::Whole { headers, .. }) = (session, &mut reply) {
                headers.push(("Mcp-Session-Id".to_owned(), id.to_owned()));
            }
            Some(reply)
        }
        Some(method) if method.starts_with("notifications/") => Some(accepted()),
        _ => None,
    }
}
