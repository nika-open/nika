// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::disallowed_types)]

//! The preview under a budget: it executes nothing and exits 0, and it says
//! the verdict the real run's budget gate gives (#2412).
use std::net::TcpListener;
use std::process::{Command, Output};

/// An isolated room holding `budget.nika`, a priced infer whose floor is
/// above one millionth of a dollar, and the owned canary endpoint.
struct Room {
    dir: tempfile::TempDir,
    home: std::path::PathBuf,
    canary: TcpListener,
    endpoint: String,
}

impl Room {
    fn new() -> Self {
        let room = tempfile::tempdir().expect("isolated room");
        let home = room.path().join("home");
        std::fs::create_dir(&home).expect("home");
        let canary = TcpListener::bind("127.0.0.1:0").expect("owned endpoint");
        canary.set_nonblocking(true).expect("nonblocking canary");
        let endpoint = format!(
            "http://{}/v1/messages",
            canary.local_addr().expect("address")
        );
        std::fs::write(
            room.path().join("budget.nika"),
            "nika: budget-preview\nmodel: anthropic/claude-sonnet-5\ntasks:\n  say:\n    timeout: 2s\n    infer: { prompt: hi, max_tokens: 1000 }\n",
        )
        .expect("fixture");
        Self {
            dir: room,
            home,
            canary,
            endpoint,
        }
    }

    /// `canary_route` aims provider traffic at the owned canary. That override is an unpriced
    /// route: run cost admission refuses it before the budget floor, which judges only the
    /// provider's priced default route (no canary can observe it: the HTTP client ignores
    /// proxies).
    fn call(&self, args: &[&str], canary_route: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nika"));
        command
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("NIKA_KEYCHAIN", "off")
            // Synthetic readiness only; every door here stops before provider I/O.
            .env(
                "ANTHROPIC_API_KEY",
                "sk-ant-api03-budget-fixture-not-a-real-key",
            )
            .env("OPENAI_API_KEY", "sk-budget-fixture-not-a-real-key")
            .env("NO_COLOR", "1")
            .current_dir(self.dir.path());
        if canary_route {
            command.env("NIKA_ANTHROPIC_BASE_URL", &self.endpoint);
        }
        command.output().expect("isolated CLI")
    }

    fn assert_no_connection(&self, what: &str) {
        assert_eq!(
            self.canary.accept().expect_err(what).kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn dry_run_help_names_the_budget_verdict_that_the_real_run_gives() {
    let room = Room::new();
    let preview = room.call(
        &[
            "run",
            "budget.nika",
            "--dry-run",
            "--json",
            "--max-cost-usd",
            "0.000001",
        ],
        true,
    );
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let plan: serde_json::Value = serde_json::from_slice(&preview.stdout).expect("plan JSON");
    assert_eq!(plan["plan_version"], 1);
    // The canary route has no price either: the preview names the refusal the run makes below.
    assert_eq!(plan["budget"]["admitted"], false, "{plan}");
    assert!(
        (plan["budget"]["message"].as_str()).is_some_and(|why| why.contains("unknown-cost")),
        "{plan}"
    );
    room.assert_no_connection("preview made no connection");
    let unpriced = room.call(&["run", "budget.nika", "--max-cost-usd", "0.000001"], true);
    assert!(!unpriced.status.success(), "{unpriced:?}");
    assert!(
        String::from_utf8_lossy(&unpriced.stdout).contains("unknown-cost admission"),
        "{unpriced:?}"
    );
    room.assert_no_connection("refused run made no connection");
    let run = room.call(&["run", "budget.nika", "--max-cost-usd", "0.000001"], false);
    assert_eq!(run.status.code(), Some(2), "{run:?}");
    assert!(
        String::from_utf8_lossy(&run.stdout).contains("NIKA-1709"),
        "{run:?}"
    );
    let help = room.call(&["run", "--help"], true);
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout)
        .expect("help UTF-8")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        text.contains("says on a `budget:` line whether the real run's budget gate"),
        "{text}"
    );
}

/// #2412 · under a cap the preview still executes nothing and exits 0, and it
/// names the refusal the real run makes, in the run's own words (NIKA-1709),
/// or says the run is admitted. Without a cap it says nothing of a budget.
#[test]
fn the_dry_run_names_the_budget_verdict_of_the_real_run() {
    let room = Room::new();
    let real = room.call(
        &["run", "budget.nika", "--json", "--max-cost-usd", "0.000001"],
        false,
    );
    assert_eq!(real.status.code(), Some(2), "{real:?}");
    let refusal: serde_json::Value = serde_json::from_slice(&real.stdout).expect("one envelope");
    assert_eq!(refusal["error"]["code"], "NIKA-1709", "{refusal}");
    let why = refusal["error"]["message"].as_str().expect("message");

    let budget_line = |args: &[&str]| {
        let out = room.call(args, false);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let stdout = String::from_utf8(out.stdout).expect("utf8");
        assert!(stdout.contains("dry-run · plan only"), "{stdout}");
        stdout
            .lines()
            .find(|line| line.starts_with("budget:"))
            .map(str::to_owned)
    };
    let refused = budget_line(&[
        "run",
        "budget.nika",
        "--dry-run",
        "--max-cost-usd",
        "0.000001",
    ]);
    assert_eq!(
        refused.as_deref(),
        Some(format!("budget: a real run would be refused — {why}").as_str())
    );
    let admitted = budget_line(&["run", "budget.nika", "--dry-run", "--max-cost-usd", "100"]);
    assert_eq!(
        admitted.as_deref(),
        Some(
            "budget: admitted — at its declared limits the cheapest path of this workflow is \
             within the cap $100.00"
        )
    );
    assert_eq!(budget_line(&["run", "budget.nika", "--dry-run"]), None);

    let plan = |cap: Option<&str>| {
        let mut args = vec!["run", "budget.nika", "--dry-run", "--json"];
        args.extend(cap.map(|cap| ["--max-cost-usd", cap]).into_iter().flatten());
        let out = room.call(&args, false);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).expect("plan JSON")
    };
    assert_eq!(
        plan(Some("0.000001"))["budget"],
        serde_json::json!({
            "cap_usd": 0.000_001,
            "admitted": false,
            "code": "NIKA-1709",
            "message": why,
        })
    );
    assert_eq!(
        plan(Some("100"))["budget"],
        serde_json::json!({ "cap_usd": 100.0, "admitted": true })
    );
    assert!(plan(None).get("budget").is_none(), "no cap, no verdict");
    room.assert_no_connection("no preview reached a provider");
}

/// #2549 · a model with a list price and no admission tariff: the real run asks once for the
/// unknown price on a terminal and is refused without one, whatever the cap. The preview said
/// `admitted`, from the list price. It now names the unknown price, on both faces.
#[test]
fn the_dry_run_never_admits_a_price_the_run_does_not_know() {
    const MODEL: &str = "openai/gpt-6.2-astra-healthcare";
    let room = Room::new();
    std::fs::write(
        room.dir.path().join("tariff.nika"),
        format!(
            "nika: tariff-probe\nmodel: {MODEL}\ntasks:\n  say:\n    timeout: 2s\n    infer: {{ prompt: hi, max_tokens: 4000 }}\n"
        ),
    )
    .expect("fixture");
    let real = room.call(
        &["run", "tariff.nika", "--json", "--max-cost-usd", "0.50"],
        false,
    );
    assert_eq!(real.status.code(), Some(3), "{real:?}");
    let refusal: serde_json::Value = serde_json::from_slice(&real.stdout).expect("one envelope");
    let refused = refusal["error"]["message"].as_str().expect("message");
    assert!(
        refused.starts_with("price unknown:") && refused.contains(MODEL),
        "{refused}"
    );

    let human = room.call(
        &["run", "tariff.nika", "--dry-run", "--max-cost-usd", "0.50"],
        false,
    );
    assert_eq!(human.status.code(), Some(0), "{human:?}");
    let stdout = String::from_utf8(human.stdout).expect("utf8");
    let line = stdout
        .lines()
        .find(|line| line.starts_with("budget:"))
        .expect("a budget line under a cap");
    assert_eq!(
        line,
        format!(
            "budget: not admitted by the cap — price unknown: this version of nika has no exact \
             price for `{MODEL}`; a real run asks you once, in a terminal, and is refused where \
             nobody can answer"
        )
    );
    let budget = |cap: &str| {
        let args = [
            "run",
            "tariff.nika",
            "--dry-run",
            "--json",
            "--max-cost-usd",
            cap,
        ];
        let out = room.call(&args, false);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let plan: serde_json::Value = serde_json::from_slice(&out.stdout).expect("plan JSON");
        plan["budget"].clone()
    };
    let asked = budget("0.50");
    assert_eq!(asked["cap_usd"], 0.5, "{asked}");
    assert_eq!(asked["admitted"], false, "{asked}");
    assert_eq!(asked["code"], serde_json::Value::Null, "{asked}");
    assert_eq!(
        asked["message"].as_str(),
        line.strip_prefix("budget: not admitted by the cap — ")
    );
    // A cap of zero is refused even where someone could answer.
    let zero = budget("0");
    assert_eq!(zero["admitted"], false, "{zero}");
    assert!(
        zero["message"]
            .as_str()
            .is_some_and(|why| why.ends_with("a cap of $0 refuses an unknown price")),
        "{zero}"
    );
    room.assert_no_connection("no preview reached a provider");
}

/// #2549 · a list with nothing in it asks the model nothing, so an unknown price is no question:
/// the preview admits the run, and the run ends without a call.
#[test]
fn an_unknown_price_is_no_question_when_nothing_is_asked() {
    let room = Room::new();
    std::fs::write(
        room.dir.path().join("empty.nika"),
        "nika: empty-list\nmodel: openai/gpt-6.2-astra-healthcare\ninputs:\n  words: { type: { array: string }, default: [] }\npermits: {}\ntasks:\n  say:\n    timeout: 2s\n    for_each: { items: \"${{ inputs.words }}\" }\n    infer: { prompt: \"${{ item }}\", max_tokens: 4000 }\n",
    )
    .expect("fixture");
    let capped = ["run", "empty.nika", "--max-cost-usd", "0.50"];
    let preview = room.call(&[&capped[..], &["--dry-run", "--json"]].concat(), false);
    assert_eq!(preview.status.code(), Some(0), "{preview:?}");
    let plan: serde_json::Value = serde_json::from_slice(&preview.stdout).expect("plan JSON");
    assert_eq!(
        plan["budget"],
        serde_json::json!({ "cap_usd": 0.5, "admitted": true })
    );
    let run = room.call(&capped, false);
    assert_eq!(run.status.code(), Some(0), "{run:?}");
    room.assert_no_connection("nothing was asked");
}
