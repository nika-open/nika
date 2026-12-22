// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stdio pair against scripted `/bin/sh` servers: replies, stops,
//! cancels, late replies, the stderr tail, paging and the egress proxy.

use super::*;

#[test]
fn the_stderr_tail_is_bounded_and_keeps_the_end() {
    let tail: StderrTail = Arc::new(Mutex::new(VecDeque::new()));
    let mut noise = vec![b'a'; STDERR_TAIL_BYTES * 3];
    noise.extend_from_slice(b"\nnpm ERR! last words\n");
    drain_tail(noise.as_slice(), &tail);
    let mut buf = tail.lock().unwrap();
    assert_eq!(
        buf.len(),
        STDERR_TAIL_BYTES,
        "the ring holds exactly the cap"
    );
    let text = String::from_utf8_lossy(buf.make_contiguous()).into_owned();
    assert!(text.ends_with("npm ERR! last words\n"), "{text}");
}

/// A server's stdout that writes `line` over and over.
struct Flood {
    line: &'static [u8],
    at: usize,
}

impl Read for Flood {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        for byte in buf.iter_mut() {
            *byte = self.line[self.at];
            self.at = (self.at + 1) % self.line.len();
        }
        Ok(buf.len())
    }
}

/// Everything `pump_lines` holds of `bytes` of `line` nothing waited for: what the lines cost,
/// and how the reading ended.
fn held_of(line: &'static [u8], bytes: u64) -> (u64, Line) {
    let (tx, rx) = mpsc::channel();
    let held = Arc::new(AtomicU64::new(0));
    let ahead = Ahead {
        rx,
        held: Arc::clone(&held),
    };
    pump_lines(Flood { line, at: 0 }.take(bytes), &tx, &held);
    let mut cost = 0;
    loop {
        match ahead.next(Duration::ZERO).expect("a line or the end") {
            Line::Text(text) => cost += line_cost(&text),
            end => {
                assert_eq!(
                    held.load(Ordering::SeqCst),
                    0,
                    "what a wait read makes room again"
                );
                return (cost, end);
            }
        }
    }
}

/// What a server writes while no request waits is held within a bound, empty lines included:
/// past it the reading stops, and the next wait reads why. A server under it is read to its end.
#[test]
fn lines_no_request_waits_for_are_held_within_a_bound() {
    const NOTE: &[u8] = b"{\"jsonrpc\":\"2.0\",\"method\":\"x\"}\n";
    for (line, bytes) in [(&b"\n"[..], 4 << 20), (NOTE, 64 << 20)] {
        let (cost, end) = held_of(line, bytes);
        assert!(
            cost <= MAX_AHEAD_BYTES && cost + 1024 > MAX_AHEAD_BYTES,
            "{cost}"
        );
        let Line::Failed(why) = end else {
            panic!("the whole flood was held");
        };
        assert_eq!(
            why,
            "the server wrote more than 67108864 bytes that no request waited for"
        );
    }
    let (_, end) = held_of(NOTE, NOTE.len() as u64 * 10_000);
    assert!(matches!(end, Line::Eof), "an ordinary server is read whole");
}

/// A confinement that runs the command as given: the session's own
/// mechanics are under test here, not the sandbox.
struct AsGiven;

impl CommandSandbox for AsGiven {
    fn confine(
        &self,
        _spec: &nika_kernel::process::SandboxSpec,
        command: ShellCommand,
    ) -> Result<ShellCommand, nika_kernel::command_sandbox::CommandSandboxError> {
        Ok(command)
    }

    fn backend(&self) -> &'static str {
        "as-given"
    }
}

/// The handshake every scripted server speaks before its own lines.
const HANDSHAKE: &str = r#"#!/bin/sh
read -r _init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"scripted","version":"0"}}}'
read -r _initialized
"#;

fn tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nika-mcp-session-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

/// A stdio server scripted in `dir`: the handshake, then `body` (`$1` is
/// `dir`).
fn scripted(dir: &Path, body: &str) -> McpServerConfig {
    let script = dir.join("scripted-mcp.sh");
    std::fs::write(&script, [HANDSHAKE, body].concat()).expect("write the scripted server");
    McpServerConfig::stdio(
        "scripted",
        "/bin/sh",
        vec![
            script.to_string_lossy().into_owned(),
            dir.to_string_lossy().into_owned(),
        ],
    )
}

fn open(config: &McpServerConfig, dir: &Path, call_timeout: Duration) -> StdioSession {
    let sandbox: Arc<dyn CommandSandbox> = Arc::new(AsGiven);
    let policy = SandboxPolicy::Auto;
    StdioSession::open(
        config,
        &sandbox,
        policy,
        dir,
        Duration::from_secs(10),
        call_timeout,
    )
    .expect("the scripted server opens")
}

/// A server that logs forty lines before it answers is
/// answered. The wait is bounded by one deadline and by the bytes it
/// skips, never by a count of sixteen messages.
#[cfg(unix)]
#[test]
fn forty_notifications_before_the_reply_are_skipped_not_fatal() {
    let dir = tmp("chatty");
    let config = scripted(
        &dir,
        r#"read -r _call
i=0
while [ "$i" -lt 40 ]; do
  printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/message","params":{"level":"info","data":"working"}}'
  i=$((i + 1))
done
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"done"}]}}'
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(10));
    let outcome = session
        .tools_call("work", &json!({}))
        .expect("the reply after forty notifications");
    assert_eq!(outcome, CallOutcome::new("done", None, false));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// A call that times out is cancelled before the pipe closes:
/// the server reads `notifications/cancelled` carrying the call's id, so it
/// can stop acting on it.
#[cfg(unix)]
#[test]
fn a_timed_out_call_is_cancelled_before_the_pipe_closes() {
    let dir = tmp("cancelled");
    let config = scripted(
        &dir,
        r#"read -r _call
read -r cancel
printf '%s\n' "$cancel" > "$1/after-call.txt"
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(1));
    let refused = session
        .tools_call("slow", &json!({}))
        .expect_err("the call times out");
    assert!(
        refused.to_string().contains("no reply within 1s"),
        "{refused}"
    );
    let cancel = recorded(&dir.join("after-call.txt"));
    // Only now does the pipe close (the session kills its server).
    drop(session);
    assert_eq!(cancel["method"], "notifications/cancelled");
    assert_eq!(cancel["params"]["requestId"], 2);
    assert_eq!(cancel["params"]["reason"], "no reply within 1s");
    let _ = std::fs::remove_dir_all(dir);
}

/// The run stops waiting for a call in flight (its awaiting
/// future was dropped). The session tells the server to cancel it and
/// answers at once instead of holding the pipe to the 60 s call timeout,
/// and the pipe stays open: the next call on the same server is
/// answered.
#[cfg(unix)]
#[test]
fn a_stopped_call_is_cancelled_and_the_pipe_kept() {
    let dir = tmp("stopped");
    let config = scripted(
        &dir,
        r#"read -r _call
read -r cancel
printf '%s\n' "$cancel" > "$1/after-call.txt"
read -r _next
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"next"}]}}'
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(60));
    let stop = CancelCtx::new();
    let started = Instant::now();
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        session.tools_call_until("slow", &json!({}), &stop)
    })
    .expect("a stopped call is an outcome, the pipe still healthy");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "answered at the stop, not at the call timeout"
    );
    assert!(outcome.is_error);
    assert_eq!(outcome.stopped, Some(StopOutcome::Unknown), "it was sent");
    assert!(
        outcome
            .content
            .contains("the run stopped waiting for `slow`"),
        "{}",
        outcome.content
    );
    let cancel = recorded(&dir.join("after-call.txt"));
    assert_eq!(cancel["method"], "notifications/cancelled");
    assert_eq!(cancel["params"]["requestId"], 2);
    assert_eq!(cancel["params"]["reason"], "the run stopped waiting for it");
    let next = session
        .tools_call("next", &json!({}))
        .expect("the same pipe answers the next call");
    assert_eq!(next, CallOutcome::new("next", None, false));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// The operator's Stop reaches a call in flight through the child
/// context the run gave it: the server is told to cancel, the stop came
/// from the run's context, and the pipe stays for the next call.
#[cfg(unix)]
#[test]
fn an_operator_stop_cancels_an_inflight_mcp_call() {
    let dir = tmp("operator");
    let config = scripted(
        &dir,
        r#"read -r _call
read -r cancel
printf '%s\n' "$cancel" > "$1/after-call.txt"
read -r _next
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"next"}]}}'
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(60));
    let run = CancelCtx::new();
    let stop = run.child();
    let started = Instant::now();
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            run.cancel();
        });
        session.tools_call_until("slow", &json!({}), &stop)
    })
    .expect("a stopped call is an outcome, the pipe still healthy");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "answered at the operator's stop, not at the call timeout"
    );
    assert_eq!(outcome.stopped, Some(StopOutcome::Unknown));
    let cancel = recorded(&dir.join("after-call.txt"));
    assert_eq!(cancel["method"], "notifications/cancelled");
    assert_eq!(cancel["params"]["requestId"], 2);
    let next = session
        .tools_call("next", &json!({}))
        .expect("the same pipe answers the next call");
    assert_eq!(next, CallOutcome::new("next", None, false));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// A call the run stopped waiting for before it was written is never
/// sent: the first line the server reads after the handshake is the next
/// call, which takes the id the stopped one never used.
#[cfg(unix)]
#[test]
fn a_call_stopped_before_it_is_written_is_never_sent() {
    let dir = tmp("unsent");
    let config = scripted(
        &dir,
        r#"read -r first
printf '%s\n' "$first" > "$1/first-call.txt"
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"next"}]}}'
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(10));
    let stop = CancelCtx::new();
    stop.cancel();
    let outcome = session
        .tools_call_until("slow", &json!({}), &stop)
        .expect("a call stopped before it was written is an outcome");
    assert!(outcome.is_error);
    assert_eq!(outcome.stopped, Some(StopOutcome::NotSent));
    assert!(!stop.cancel_begun(), "the call never began");
    let next = session
        .tools_call("next", &json!({}))
        .expect("the untouched pipe answers the next call");
    assert_eq!(next, CallOutcome::new("next", None, false));
    let first = recorded(&dir.join("first-call.txt"));
    assert_eq!(
        first["params"]["name"], "next",
        "the stopped call never left"
    );
    assert_eq!(first["id"], 2);
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// The late reply to a call the run stopped waiting for is neither
/// taken for the next call's reply nor counted against the bytes the
/// next wait may skip: an 8.3 MB late reply then a 100 kB notification
/// cross the 8 MiB budget together, and the next call is still answered.
#[cfg(unix)]
#[test]
fn the_late_reply_of_a_stopped_call_is_neither_taken_nor_counted() {
    let dir = tmp("late");
    let config = scripted(
        &dir,
        r#"read -r _call
read -r _cancel
read -r _next
printf '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"'
/usr/bin/head -c 8300000 /dev/zero | /usr/bin/tr '\0' a
printf '"}]}}\n'
printf '{"jsonrpc":"2.0","method":"notifications/message","params":{"level":"info","data":"'
/usr/bin/head -c 100000 /dev/zero | /usr/bin/tr '\0' b
printf '"}}\n'
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"next"}]}}'
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(60));
    let stop = CancelCtx::new();
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        session.tools_call_until("slow", &json!({}), &stop)
    })
    .expect("a stopped call is an outcome");
    assert_eq!(outcome.stopped, Some(StopOutcome::Unknown));
    let next = session
        .tools_call("next", &json!({}))
        .expect("the next call is answered, its budget untouched by the late reply");
    assert_eq!(next, CallOutcome::new("next", None, false));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// A message carrying a `method` is the server's own request, even when
/// its id equals the call's: the call waits for its real reply.
#[cfg(unix)]
#[test]
fn a_server_request_reusing_the_call_id_is_not_its_reply() {
    let dir = tmp("ping");
    let config = scripted(
        &dir,
        r#"read -r _call
printf '%s\n' '{"jsonrpc":"2.0","id":2,"method":"ping"}'
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"real"}]}}'
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(10));
    let outcome = session
        .tools_call("work", &json!({}))
        .expect("the real reply");
    assert_eq!(outcome, CallOutcome::new("real", None, false));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// A stopped call whose cancel cannot be written (the server closed its
/// input) leaves no pipe worth keeping: the session answers a transport
/// failure, so its caller drops it and the next call reconnects.
#[cfg(unix)]
#[test]
fn a_stopped_call_whose_cancel_cannot_be_written_is_a_dead_session() {
    let dir = tmp("deaf");
    let config = scripted(
        &dir,
        r"read -r _call
exec 0<&-
exec sleep 30
",
    );
    let mut session = open(&config, &dir, Duration::from_secs(60));
    let stop = CancelCtx::new();
    let refused = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        session.tools_call_until("slow", &json!({}), &stop)
    })
    .expect_err("a pipe that cannot take the cancel is not kept");
    assert!(
        refused.to_string().contains("cannot write to the server"),
        "{refused}"
    );
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// The stdio client pages too: the scripted server answers the first
/// `tools/list` with a cursor, records the second request, and the
/// session returns both pages' tools.
#[cfg(unix)]
#[test]
fn a_stdio_listing_follows_the_next_cursor() {
    let dir = tmp("paged");
    let config = scripted(
        &dir,
        r#"read -r _first
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"alpha"}],"nextCursor":"c-2"}}'
read -r second
printf '%s\n' "$second" > "$1/second-list.txt"
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"beta"}]}}'
exec sleep 30
"#,
    );
    let mut session = open(&config, &dir, Duration::from_secs(10));
    let tools = session.tools_list().expect("two pages");
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta"]);
    let second = recorded(&dir.join("second-list.txt"));
    assert_eq!(second["method"], "tools/list");
    assert_eq!(second["params"], json!({"cursor": "c-2"}));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// The one JSON line a scripted server wrote to `record`, once it is
/// there (bounded at five seconds).
fn recorded(record: &Path) -> Value {
    let mut seen = String::new();
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(record)
            && !text.trim().is_empty()
        {
            seen = text;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    serde_json::from_str(seen.trim()).expect("one JSON line, written within five seconds")
}

/// A network allowlist starts the server's loopback egress proxy and
/// scopes the jail's fence to its port (without it the macOS profile
/// admits loopback only: the server cannot even resolve a host);
/// `deny` and `allow` start nothing and keep their arm.
#[test]
fn an_allowlist_starts_the_egress_proxy_and_scopes_the_fence() {
    let allowlist = nika_kernel::process::EgressAllowlist::new(vec!["api.example.com".to_owned()]);
    let config = McpServerConfig::stdio("probe", "probe-server", Vec::new())
        .with_network(NetPolicy::Allowlist(allowlist));
    let mut spec = config.sandbox_spec(Path::new("/tmp/project"));
    let proxy = start_egress(&config, &mut spec.net)
        .expect("the proxy starts on loopback")
        .expect("an allowlist starts a proxy");
    let NetPolicy::Allowlist(scoped) = &spec.net else {
        panic!("the arm stays an allowlist: {:?}", spec.net);
    };
    assert_eq!(
        scoped.proxy_port,
        Some(proxy.port()),
        "the fence names the proxy's port"
    );
    std::net::TcpStream::connect(("127.0.0.1", proxy.port())).expect("the proxy listens");
    let env = proxy_env(proxy.port());
    assert!(
        env.iter().any(|(name, value)| *name == "HTTPS_PROXY"
            && *value == format!("http://127.0.0.1:{}", proxy.port())),
        "the child is pointed at the proxy: {env:?}"
    );
    for net in [NetPolicy::Deny, NetPolicy::Allow] {
        let config =
            McpServerConfig::stdio("probe", "probe-server", Vec::new()).with_network(net.clone());
        let mut spec = config.sandbox_spec(Path::new("/tmp/project"));
        assert!(
            start_egress(&config, &mut spec.net)
                .expect("no proxy to start")
                .is_none()
        );
        assert_eq!(spec.net, net, "the arm is untouched");
    }
}

/// A server that wrote more than the tail keeps is told from an ellipsis on, right before the
/// first whole character kept, wherever the cut stands; a shorter text is told whole.
#[test]
fn a_cut_stderr_tail_is_told_from_an_ellipsis_on() {
    let told_of = |stderr: &str| {
        let tail: StderrTail = Arc::new(Mutex::new(VecDeque::new()));
        drain_tail(stderr.as_bytes(), &tail);
        told(tail.lock().unwrap().make_contiguous())
    };
    assert_eq!(told_of(" \n\n"), None);
    assert_eq!(told_of("one\n\n  two\n").as_deref(), Some("one ⏎ two"));
    // One, four, two and one bytes.
    let word = "k\u{1f511}\u{e9}z";
    for kept in 0..=word.len() {
        let after = "~".repeat(STDERR_TAIL_BYTES - kept);
        let end = &word[word.ceil_char_boundary(word.len() - kept)..];
        let told = told_of(&["~", word, &after].concat()).expect("the server wrote");
        let begins: String = told.chars().take(12).collect();
        assert!(told == format!("…{end}{after}"), "{kept}: {begins}");
    }
}
