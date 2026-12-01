// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The provider timeout hint and the lesson of `NIKA-INFER-001` cite one
//! number of seconds for two bounds: the total a buffered call gets when its
//! task states no `timeout:`, and the time the provider transport keeps a
//! connection that delivers nothing. The first is declared in the wire layer
//! (`nika-providers`), the second where each provider client is built (the
//! ceiling of `compose`, and the copy the session's own client keeps). Both
//! texts are true only while the three agree, so this test holds them to one
//! value through the real parse, check and run chain.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_invoke::InvokeVerb;

use crate::compose::PROVIDER_TRANSPORT_CEILING;
use crate::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, TaskStatus, VecSink};

/// A provider that never answers: every post ends as the transport's timeout
/// does, reporting the total the request asked for.
#[derive(Default)]
struct SilentHttp {
    asked: Mutex<Vec<Option<Duration>>>,
}

impl HttpPostDyn for SilentHttp {
    async fn post(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.asked.lock().expect("test mutex").push(request.timeout);
        let total = request.timeout.unwrap_or_default();
        Err(HttpError::Timeout {
            duration_ms: u64::try_from(total.as_millis()).unwrap_or(u64::MAX),
        })
    }

    async fn send_streaming(&self, _request: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        Err(HttpError::Unsupported {
            reason: "streaming not exercised here".to_owned(),
        })
    }
}

/// A speaking loopback stub so the local liveness gate passes: a live or
/// dead ollama on the host never decides this test.
#[allow(clippy::disallowed_methods)] // test seam, the probe's own worker pattern
fn spawn_stub_server() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            use std::io::Write as _;
            let _ = stream.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n");
        }
    });
    port
}

/// One `infer:` task on a provider that never answers: the run's outcome and
/// the total each request asked for.
async fn run_silent(yaml: &str) -> (RunOutcome, Vec<Option<Duration>>) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture passes the ladder: {report:?}");
    let http = Arc::new(SilentHttp::default());
    let registry = Arc::new(ProviderRegistry::new(
        Arc::clone(&http),
        ProvidersConfig::new().with_base_url(
            "ollama",
            format!("http://127.0.0.1:{}", spawn_stub_server()),
        ),
    ));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        nika_verb_infer::InferVerb::new(registry, "ollama/llama3.2"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run completes (a workflow failure is data)");
    let asked = http.asked.lock().expect("test mutex").clone();
    (outcome, asked)
}

/// The seconds of the `PROVIDER_TRANSPORT_CEILING` a source file declares.
fn declared_ceiling(source: &str) -> u64 {
    let (_, declaration) = source
        .split_once("const PROVIDER_TRANSPORT_CEILING")
        .expect("the file declares the ceiling");
    let (_, seconds) = declaration
        .split_once("from_secs(")
        .expect("the ceiling is a number of seconds");
    let (seconds, _) = seconds.split_once(')').expect("a closed call");
    seconds.parse().expect("an integer number of seconds")
}

#[tokio::test]
async fn the_seconds_the_timeout_hint_cites_are_the_default_and_the_ceiling() {
    let ceiling = PROVIDER_TRANSPORT_CEILING;
    let cited = format!("{}s", ceiling.as_secs());

    // The wire layer's buffered default, read where it takes effect: the total
    // a task without `timeout:` asks of the transport is the ceiling.
    let (outcome, asked) = run_silent(
        "nika: w\nmodel: ollama/llama3.2\ntasks:\n  ask:\n    infer: { prompt: \"hello\" }\n",
    )
    .await;
    assert_eq!(
        asked,
        [Some(ceiling)],
        "one request, given the wire layer's default: the transport ceiling"
    );

    // The hint the timed-out call prints cites that number for both bounds.
    assert!(!outcome.ok, "a call that never answers fails its task");
    let record = &outcome.records["ask"];
    assert_eq!(record.status, TaskStatus::Failure);
    let error = record
        .error
        .as_ref()
        .expect("the failure carries its record");
    assert_eq!(error.code, "NIKA-INFER-001");
    for bound in [
        format!("the {cited} a buffered call is given"),
        format!("A connection that delivers nothing for {cited} is closed"),
        format!("a timeout: above {cited} changes nothing"),
    ] {
        assert!(
            error.message.contains(&bound),
            "the hint misses `{bound}`: {}",
            error.message
        );
    }

    // The lesson of the code cites the same number for both bounds.
    let lesson = nika_error::codes::spec_contract_help("NIKA-INFER-001").expect("a lesson");
    let lesson = lesson.split_whitespace().collect::<Vec<_>>().join(" ");
    for bound in [
        format!("when the task states none, {cited}, local or cloud"),
        format!("A connection that delivers nothing for {cited} is closed"),
        format!("a `timeout:` above {cited} changes nothing"),
    ] {
        assert!(
            lesson.contains(&bound),
            "the lesson misses `{bound}`: {lesson}"
        );
    }

    // The session builds its own provider client and keeps a copy of the
    // ceiling: the same number, read from its declaration (the crate sits
    // above this one, so its constant cannot be named here).
    let copy = include_str!("../../../nika-session-intelligence/src/reasoner.rs");
    assert_eq!(
        declared_ceiling(copy),
        ceiling.as_secs(),
        "the session's copy of the provider transport ceiling drifted"
    );
    assert_eq!(
        declared_ceiling(include_str!("../compose.rs")),
        ceiling.as_secs(),
        "the declaration reader reads this crate's own ceiling"
    );
}

/// A task that states a `timeout:` is given that total, shorter or longer
/// than the ceiling, and the hint still names both cases: which one applied
/// is not known to the call that timed out.
#[tokio::test]
async fn a_stated_timeout_is_the_total_the_hint_reports() {
    for (stated, seconds) in [("7m", 420_u64), ("15m", 900)] {
        let (outcome, asked) = run_silent(&format!(
            "nika: w\nmodel: ollama/llama3.2\ntasks:\n  ask:\n    timeout: \"{stated}\"\n    \
             infer: {{ prompt: \"hello\" }}\n"
        ))
        .await;
        assert_eq!(asked, [Some(Duration::from_secs(seconds))], "{stated}");
        let error = outcome.records["ask"]
            .error
            .as_ref()
            .expect("the failure carries its record");
        assert!(
            error.message.contains(&format!("{}ms", seconds * 1000))
                && error
                    .message
                    .contains("that is the total this call was given"),
            "{stated}: {}",
            error.message
        );
    }
}
