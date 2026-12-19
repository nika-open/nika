// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
//! One settlement, every door (ADR-128 · the one-door gauntlet's first
//! row): for the same run, the journal's terminal frame, the `run_settled`
//! envelope on the machine stream, `trace outputs --json` and `trace ls
//! --json` say the same state, the same cause, the same tally, the same
//! spend qualifier and the same named failure — because none of them folds
//! the run: they all read the settlement the runtime built once.

use std::process::Command;

/// A run that succeeds with no model (jq only) — unmetered spend.
const OK: &str = "nika: settle-ok
permits: { tools: [\"nika:jq\"] }
tasks:
  a:
    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }
  b:
    with: { prev: \"${{ tasks.a.output }}\" }
    invoke: { tool: \"nika:jq\", args: { input: 2, expression: \".\" } }
";

/// A run whose second task fails (a read of a file that does not exist).
const FAIL: &str = "nika: settle-fail
permits: { fs: { read: [\"./missing.md\"] }, tools: [\"nika:jq\", \"nika:read\"] }
tasks:
  a:
    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }
  b:
    with: { prev: \"${{ tasks.a.output }}\" }
    invoke: { tool: \"nika:read\", args: { path: \"./missing.md\" } }
";

struct Rig {
    root: std::path::PathBuf,
}

impl Rig {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("nika-settle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for sub in ["home", "work"] {
            std::fs::create_dir_all(root.join(sub)).expect("rig dir");
        }
        std::fs::write(root.join("work").join("ok.nika"), OK).expect("workflow");
        std::fs::write(root.join("work").join("fail.nika"), FAIL).expect("workflow");
        Self { root }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_nika"));
        cmd.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.join("home"))
            .env("TERM", "dumb")
            .current_dir(self.root.join("work"));
        cmd
    }

    /// `nika run <file> --json`: every NDJSON line on stdout, parsed.
    fn run_json(&self, file: &str) -> (i32, Vec<serde_json::Value>) {
        let out = self
            .command(&["run", file, "--json", "--max-cost-usd", "0.01"])
            .output()
            .expect("the binary runs");
        let lines = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON ({e}): {l}")))
            .collect();
        (out.status.code().unwrap_or(-1), lines)
    }

    fn json(&self, args: &[&str]) -> serde_json::Value {
        let out = self.command(args).output().expect("the binary runs");
        let text = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
    }
}

/// The four doors' view of one run — the same shape, read from each.
#[derive(Debug, PartialEq)]
struct Verdict {
    status: String,
    cause: String,
    tasks: (u64, u64, u64),
    qualifier: String,
    error_code: Option<String>,
}

fn field<'a>(frame: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    // A journal frame keeps its fields as `[{key, value}]`; an envelope keeps
    // them flat — one accessor reads both.
    if let Some(fields) = frame.get("fields").and_then(|f| f.as_array()) {
        return fields
            .iter()
            .find(|kv| kv["key"] == key)
            .and_then(|kv| kv.get("value"));
    }
    frame.get(key)
}

fn from_terminal_frame(frame: &serde_json::Value) -> Verdict {
    let int = |k: &str| {
        field(frame, k)
            .and_then(serde_json::Value::as_i64)
            .and_then(|i| u64::try_from(i).ok())
            .unwrap_or(0)
    };
    let text = |k: &str| {
        field(frame, k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    Verdict {
        status: text("status"),
        cause: text("cause"),
        tasks: (int("tasks_total"), int("tasks_ok"), int("tasks_failed")),
        qualifier: text("cost_qualifier"),
        error_code: field(frame, "error_code").and_then(|v| v.as_str().map(str::to_owned)),
    }
}

fn from_settlement(doc: &serde_json::Value) -> Verdict {
    let int = |k: &str| doc["tasks"][k].as_u64().unwrap_or(0);
    Verdict {
        status: doc["status"].as_str().unwrap_or_default().to_owned(),
        cause: doc["cause"].as_str().unwrap_or_default().to_owned(),
        tasks: (int("total"), int("ok"), int("failed")),
        qualifier: doc["spend"]["qualifier"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        error_code: doc["error"]["code"].as_str().map(str::to_owned),
    }
}

fn agree(rig: &Rig, file: &str, expect: &Verdict) {
    let (_code, lines) = rig.run_json(file);
    let terminal = lines
        .iter()
        .find(|l| {
            matches!(
                l["kind"].as_str(),
                Some("workflow_completed" | "workflow_failed" | "workflow_cancelled")
            )
        })
        .expect("a terminal frame on the stream");
    let settled = lines
        .iter()
        .find(|l| l["kind"] == "run_settled")
        .expect("the run_settled envelope");
    let trace = settled["receipt"]["trace_path"]
        .as_str()
        .expect("the receipt names the trace")
        .to_owned();

    // Door 1 · the journal's terminal frame, as the stream carried it.
    assert_eq!(&from_terminal_frame(terminal), expect, "terminal frame");
    // Door 2 · the CLI's machine envelope.
    assert_eq!(&from_settlement(settled), expect, "run_settled");
    // Door 3 · the trace read back from disk through the one reader.
    let outputs = rig.json(&["trace", "outputs", &trace, "--json"]);
    assert_eq!(outputs["state"], expect.status, "trace outputs state");
    assert_eq!(
        &from_settlement(&outputs["settlement"]),
        expect,
        "trace outputs settlement"
    );
    // Door 4 · the store's listing speaks the same state word.
    let listing = rig.json(&["trace", "ls", "--json"]);
    let rows = listing
        .as_array()
        .cloned()
        .or_else(|| listing["traces"].as_array().cloned())
        .expect("trace ls --json lists traces");
    let mine = rows
        .iter()
        .find(|r| {
            r["path"]
                .as_str()
                .is_some_and(|p| p.ends_with(trace.rsplit('/').next().unwrap_or(&trace)))
        })
        .unwrap_or_else(|| panic!("the run's trace in the listing: {listing}"));
    assert_eq!(mine["state"], expect.status, "trace ls state");
}

#[test]
fn a_succeeded_run_settles_the_same_on_every_door() {
    let rig = Rig::new("ok");
    agree(
        &rig,
        "ok.nika",
        &Verdict {
            status: "succeeded".to_owned(),
            cause: "normal".to_owned(),
            tasks: (2, 2, 0),
            qualifier: "unmetered".to_owned(),
            error_code: None,
        },
    );
}

#[test]
fn a_failed_run_settles_the_same_on_every_door_and_names_its_failure() {
    let rig = Rig::new("fail");
    let (code, lines) = rig.run_json("fail.nika");
    assert_ne!(code, 0, "a failed run exits non-zero");
    let settled = lines
        .iter()
        .find(|l| l["kind"] == "run_settled")
        .expect("the run_settled envelope");
    let error_code = settled["error"]["code"]
        .as_str()
        .expect("the failure is named on the envelope")
        .to_owned();
    assert_eq!(settled["error"]["task"], "b", "the failing task is named");
    agree(
        &rig,
        "fail.nika",
        &Verdict {
            status: "failed".to_owned(),
            cause: "task_failed".to_owned(),
            tasks: (2, 1, 1),
            qualifier: "unmetered".to_owned(),
            error_code: Some(error_code),
        },
    );
}

/// The secret the fetch below sends, which its server writes back in a `Location`.
const TOKEN: &str = "tok-9f2c7e4a1b6d";

/// A loopback server whose `/a` redirects to `/b?seen=<the x-token it received>` and whose other
/// pages answer 418 with a body cut short.
fn echoing_server() -> std::net::SocketAddr {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let at = listener.local_addr().expect("addr");
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            let mut buf = [0_u8; 8192];
            let read = socket.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..read]).into_owned();
            let token = (head.lines())
                .find_map(|line| line.strip_prefix("x-token: "))
                .unwrap_or_default();
            let answer = if head.starts_with("GET /a ") {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: /b?seen={token}\r\nContent-Length: 0\r\n\
                     Connection: close\r\n\r\n"
                )
            } else {
                "HTTP/1.1 418 I'm a teapot\r\nContent-Length: 900\r\nConnection: close\r\n\r\ncut"
                    .to_owned()
            };
            let _ = socket.write_all(answer.as_bytes());
        }
    });
    at
}

/// #2387 · the last line of `nika run --json` says why a fetch failed without its trace: its class,
/// its status and its accepted set are the failed task's own details, as the trace holds them,
/// and nothing follows that line.
#[test]
fn a_failed_fetch_says_why_on_the_settlement_as_the_trace_does() {
    let rig = Rig::new("why");
    let at = echoing_server();
    let file = format!(
        "nika: why\npermits: {{ tools: [\"nika:fetch\"], net: {{ http: [\"127.0.0.1\"] }} }}\nsecrets:\n  tok: {{ source: env, key: NIKA_TOK, egress: [{{ to: \"nika:fetch\", host: \"127.0.0.1\" }}] }}\ntasks:\n  link:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"http://{at}/a\"\n        mode: raw\n        headers: {{ x-token: \"${{{{ secrets.tok }}}}\" }}\n        redirects: {{}}\n        response: {{ accept: [200] }}\n"
    );
    std::fs::write(rig.root.join("work/why.nika"), file).expect("workflow");
    let out = rig
        .command(&["run", "why.nika", "--json"])
        .env("NIKA_TOK", TOKEN)
        .output()
        .expect("the binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!stdout.contains(TOKEN), "the secret is masked: {stdout}");
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("one document a line"))
        .collect();
    let settled = lines.last().expect("a last line");
    assert_eq!(settled["kind"], "run_settled", "{stdout}");
    let error = &settled["error"];
    assert_eq!(
        (&error["code"], &error["task"]),
        (
            &serde_json::json!("NIKA-BUILTIN-FETCH-001"),
            &serde_json::json!("link")
        )
    );
    let details = &error["details"];
    assert_eq!(details["failure"], "status");
    assert_eq!(details["status_code"], 418);
    assert_eq!(details["accepted"], serde_json::json!([200]));

    // The trace's own record of the failed task says the same, and so does its settlement.
    let failed = lines
        .iter()
        .find(|line| line["kind"] == "task_failed")
        .expect("the failed task's frame");
    let outcome = field(failed, "outcome")
        .and_then(serde_json::Value::as_str)
        .expect("its outcome");
    let outcome: serde_json::Value = serde_json::from_str(outcome).expect("one document");
    assert_eq!(&outcome["payload"]["error"]["details"], details);
    let trace = settled["receipt"]["trace_path"]
        .as_str()
        .expect("the receipt names the trace");
    let outputs = rig.json(&["trace", "outputs", trace, "--json"]);
    assert_eq!(&outputs["settlement"]["error"]["details"], details);
}

/// A loopback server that redirects `/a` to `/a?seen=<the x-token it received, as `written`>`, and
/// every other page to itself: the chain loops on its second answer.
fn looping_server(written: fn(&str) -> String) -> std::net::SocketAddr {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let at = listener.local_addr().expect("addr");
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            let mut buf = [0_u8; 8192];
            let read = socket.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..read]).into_owned();
            let path = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
            let token = (head.lines())
                .find_map(|line| line.strip_prefix("x-token: "))
                .unwrap_or_default();
            let location = if path == "/a" {
                format!("/a?seen={}", written(token))
            } else {
                path
            };
            let answer = format!(
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            );
            let _ = socket.write_all(answer.as_bytes());
        }
    });
    at
}

/// A fetch whose server writes its secret back as `written`, in a chain that loops: every door
/// that shows the failed task's answers (its error's details on the settlement, its own frame and
/// its trace) shows the secret masked in each hop's URL and `Location`, and no door holds it as
/// written back.
fn every_door_masks_a_secret_written_back(name: &str, secret: &str, written: fn(&str) -> String) {
    let rig = Rig::new(name);
    let at = looping_server(written);
    let file = format!(
        "nika: loops\npermits: {{ tools: [\"nika:fetch\"], net: {{ http: [\"127.0.0.1\"] }} }}\nsecrets:\n  tok: {{ source: env, key: NIKA_TOK, egress: [{{ to: \"nika:fetch\", host: \"127.0.0.1\" }}] }}\ntasks:\n  link:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"http://{at}/a\"\n        mode: raw\n        headers: {{ x-token: \"${{{{ secrets.tok }}}}\" }}\n        redirects: {{}}\n"
    );
    std::fs::write(rig.root.join("work/loops.nika"), file).expect("workflow");
    let out = rig
        .command(&["run", "loops.nika", "--json"])
        .env("NIKA_TOK", secret)
        .output()
        .expect("the binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let echoed = written(secret);
    assert!(
        !stdout.contains(&echoed),
        "{echoed} on the stream: {stdout}"
    );
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("one document a line"))
        .collect();
    let settled = lines.last().expect("a last line");
    let details = &settled["error"]["details"];
    assert_eq!(details["failure"], "loop", "{stdout}");
    let base = format!("http://{at}");
    assert_eq!(
        details["redirects"]["hops"],
        serde_json::json!([
            {"url": format!("{base}/a"), "status_code": 302, "location": "/a?seen=***",
             "content_type": null, "elapsed_ms": details["redirects"]["hops"][0]["elapsed_ms"]},
            {"url": format!("{base}/a?seen=***"), "status_code": 302, "location": "/a?seen=***",
             "content_type": null, "elapsed_ms": details["redirects"]["hops"][1]["elapsed_ms"]},
        ])
    );
    let failed = (lines.iter())
        .find(|line| line["kind"] == "task_failed")
        .expect("the failed task's frame");
    let outcome = field(failed, "outcome")
        .and_then(serde_json::Value::as_str)
        .expect("its outcome");
    let outcome: serde_json::Value = serde_json::from_str(outcome).expect("one document");
    assert_eq!(&outcome["payload"]["error"]["details"], details);
    let trace = settled["receipt"]["trace_path"]
        .as_str()
        .expect("the receipt names the trace");
    let outputs = rig.json(&["trace", "outputs", trace, "--json"]);
    assert_eq!(&outputs["settlement"]["error"]["details"], details);
    let journal = std::fs::read_to_string(rig.root.join("work").join(trace)).expect("the trace");
    assert!(!journal.contains(&echoed), "{echoed} in the trace");
}

/// A secret a server writes back percent-encoded is masked on every door.
#[test]
fn a_secret_written_back_percent_encoded_is_masked_on_every_door() {
    every_door_masks_a_secret_written_back("percent", "pa ss 42 x", |token| {
        token.replace(' ', "%20")
    });
}

/// A secret a server writes back in another letter case is masked on every door.
#[test]
fn a_secret_written_back_in_another_case_is_masked_on_every_door() {
    every_door_masks_a_secret_written_back("case", "TOK-UPPER-77", str::to_ascii_lowercase);
}
