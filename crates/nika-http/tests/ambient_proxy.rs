//! The client never takes a proxy from the environment.
//!
//! A proxy resolves the target's name itself, so an ambient `HTTP_PROXY` would carry a request
//! past the resolver that vets every address. The parent test starts a server and a stand-in
//! proxy, then runs this binary again as a child with every proxy variable pointing at the
//! stand-in. The child's request must reach the server directly and the proxy must see no
//! connection. A child process is used because setting a variable in this process is `unsafe`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// The test runs its own binary again, and its two stand-in servers answer from plain threads while
// the parent waits on that child: neither the shell executor nor the runtime has a place here.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nika_http::{HttpConfig, ReqwestHttp, SsrfMode};
use nika_kernel::{HttpGet, HttpRequest};

/// The variable that tells the child where to fetch; absent, the child does nothing.
const TARGET: &str = "NIKA_HTTP_AMBIENT_PROXY_TARGET";

/// Answer every connection on `listener` with `body`, counting the connections.
fn answer_with(listener: TcpListener, body: &'static str) -> Arc<AtomicUsize> {
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            counter.fetch_add(1, Ordering::SeqCst);
            read_head(&mut stream);
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    seen
}

/// Read until the end of the request head, or until the peer stops sending.
fn read_head(stream: &mut TcpStream) {
    let mut head = Vec::new();
    let mut chunk = [0u8; 256];
    while let Ok(n) = stream.read(&mut chunk) {
        if n == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..n]);
        if head.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
}

#[test]
fn an_ambient_proxy_is_never_used() {
    let server = TcpListener::bind("127.0.0.1:0").expect("server binds");
    let proxy = TcpListener::bind("127.0.0.1:0").expect("proxy binds");
    let server_addr = server.local_addr().expect("server address");
    let proxy_url = format!("http://{}", proxy.local_addr().expect("proxy address"));
    let reached_server = answer_with(server, "direct");
    let reached_proxy = answer_with(proxy, "proxied");

    let mut child = Command::new(std::env::current_exe().expect("test executable"));
    child
        .args([
            "--exact",
            "child_fetches_under_an_ambient_proxy",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(TARGET, format!("http://{server_addr}/x"))
        .stdin(Stdio::null());
    for name in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        child.env(name, &proxy_url);
    }
    let out = child.output().expect("child runs");
    assert!(
        out.status.success(),
        "the child's fetch did not answer from the server: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        reached_proxy.load(Ordering::SeqCst),
        0,
        "the proxy was contacted"
    );
    assert_eq!(
        reached_server.load(Ordering::SeqCst),
        1,
        "the server was reached once"
    );
}

/// Run only by [`an_ambient_proxy_is_never_used`], with the proxy variables set.
#[tokio::test]
#[ignore = "a child of an_ambient_proxy_is_never_used; does nothing alone"]
async fn child_fetches_under_an_ambient_proxy() {
    let Ok(target) = std::env::var(TARGET) else {
        return;
    };
    let mut config = HttpConfig::new();
    config.ssrf = SsrfMode::Disabled;
    let client = ReqwestHttp::with_config(config).expect("client builds");
    let answer = client
        .get(HttpRequest::get(&target))
        .await
        .expect("the fetch answers");
    assert_eq!(answer.status, 200);
    assert_eq!(
        &answer.body[..],
        b"direct",
        "the answer came from the proxy"
    );
}
