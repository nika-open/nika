// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! The run's resolved secrets ride every tool call it dispatches, in the forms its masker knows
//! (each value raw and JSON-escaped), from an `invoke:` task and from an `agent:` task's tool loop
//! alike. `nika:fetch` reads them on a redirect to another origin: a header that carries one is
//! dropped there, and a hop that would resend one is refused.

use std::collections::BTreeMap;
use std::sync::Arc;

use nika_check::check;
use nika_kernel::tool_executor::ToolResult;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{
    DeterministicStamper, Runtime, RuntimeConfig, SecretResolveError, VecSink,
    WorkflowSecretResolver,
};
use nika_schema::types::SecretRef;
use nika_schema::{FileId, ParseMode, parse};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;

/// The resolved value: a quote makes its JSON-escaped form differ from it.
const VALUE: &str = "sk-\"quoted\"-0123456789";

struct MapSecrets(BTreeMap<String, String>);

impl WorkflowSecretResolver for MapSecrets {
    fn resolve(&self, name: &str, _reference: &SecretRef) -> Result<String, SecretResolveError> {
        self.0.get(name).cloned().ok_or_else(|| SecretResolveError {
            name: name.to_owned(),
            reason: "absent".to_owned(),
        })
    }
}

/// A fetch that sends the secret in a header, run over a recording tool executor: the call it
/// receives carries the run's secrets, raw and JSON-escaped, and nothing else.
#[tokio::test]
async fn a_dispatched_fetch_carries_the_run_secrets() {
    let yaml = r#"
nika: secret-call
permits:
  net: { http: ["api.example.test"] }
  tools: ["nika:fetch"]
secrets:
  token:
    source: env
    key: MY_TOKEN
    egress:
      - { to: "nika:fetch", host: "api.example.test" }
tasks:
  call_it:
    invoke:
      tool: "nika:fetch"
      args:
        url: "https://api.example.test/v1"
        headers: { X-Service-Token: "${{ secrets.token }}" }
"#;
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = check(&wf);
    assert!(
        report.is_clean(),
        "fixture passes the static ladder: {report:?}"
    );
    let executor = Arc::new(MockToolExecutor::new().enqueue_ok(ToolResult::success("t", "ok")));
    let invoke = Arc::new(InvokeVerb::new(Arc::clone(&executor)));
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_secret_resolver(Arc::new(MapSecrets(BTreeMap::from([(
        "token".to_owned(),
        VALUE.to_owned(),
    )]))));
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run completes");
    assert!(outcome.ok, "{:?}", outcome.records);
    let calls = executor.captured_calls();
    assert_eq!(calls.len(), 1, "the fetch was dispatched once");
    let forms: Vec<&str> = calls[0].secrets().values().collect();
    assert_eq!(forms, [VALUE, "sk-\\\"quoted\\\"-0123456789"]);
}

/// Serve `response` on a loopback port and record the head of every request it receives.
async fn serve(response: String) -> (std::net::SocketAddr, Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let addr = listener.local_addr().expect("its address");
    let heads: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&heads);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            log.lock()
                .expect("the log")
                .push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
            let _ = sock.write_all(response.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    (addr, heads)
}

/// A model that asks for one `nika:fetch` of `url` with `token` in a header of its choosing, then
/// ends its turn.
fn model_that_fetches(url: &str, token: &str) -> MockProvider {
    use nika_kernel::{ContentBlock, InferResponse, StopReason, TokenUsage};
    let fetch = ContentBlock::ToolUse {
        id: "call-1".to_owned(),
        name: "nika:fetch".to_owned(),
        input: serde_json::json!({
            "url": url,
            "headers": { "X-Service-Token": token },
            "mode": "raw",
        }),
    };
    MockProvider::new("mock")
        .enqueue_response(InferResponse::new(
            vec![fetch],
            TokenUsage::default(),
            StopReason::ToolUse,
        ))
        .enqueue_response(InferResponse::new(
            vec![ContentBlock::Text {
                text: "done".to_owned(),
            }],
            TokenUsage::default(),
            StopReason::EndTurn,
        ))
}

/// An `agent:` task whose model asks for a `nika:fetch` with the secret it was handed in a header
/// of the author's choosing, over the real builtins and the real transport: the API answers 302
/// toward another origin, and the header does not reach it.
#[tokio::test]
async fn an_agent_fetch_drops_the_secret_header_on_a_redirect_to_another_origin() {
    const TOKEN: &str = "agent-s3cret-0123456789";
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
    let (target, at_target) = serve(ok.to_owned()).await;
    let (start, at_start) = serve(format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{target}/final\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    ))
    .await;

    let yaml = r#"
nika: secret-agent
permits:
  net: { http: ["127.0.0.1"] }
  tools: ["nika:fetch"]
secrets:
  token:
    source: env
    key: MY_TOKEN
    egress:
      - { to: "agent" }
tasks:
  look:
    agent:
      prompt: "Call the API with the token ${{ secrets.token }}."
      tools: ["nika:fetch"]
      max_turns: 2
"#;
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = check(&wf);
    assert!(
        report.is_clean(),
        "fixture passes the static ladder: {report:?}"
    );

    let mut config = nika_http::HttpConfig::new();
    config.ssrf = nika_http::SsrfMode::Disabled;
    config.net = nika_http::NetBoundary::Declared(vec!["*".to_owned()]);
    let http = nika_http::ReqwestHttp::with_config(config).expect("client builds");
    let dispatcher = Arc::new(nika_builtin::BuiltinDispatcher::new(
        Arc::new(nika_kernel_mock::MockFs::new()),
        Arc::new(http),
        Arc::new(MockClock::new()),
        Arc::new(nika_builtin::NullEmitter::default()),
        Arc::new(nika_builtin::NonInteractive::default()),
        Arc::new(nika_builtin::NoWorkflow::default()),
    ));
    let model = model_that_fetches(&format!("http://{start}/start"), TOKEN);
    let invoke = Arc::new(InvokeVerb::new(Arc::clone(&dispatcher)));
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(Arc::new(model), invoke, dispatcher, "mock/echo"),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_secret_resolver(Arc::new(MapSecrets(BTreeMap::from([(
        "token".to_owned(),
        TOKEN.to_owned(),
    )]))));
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run completes");
    assert!(outcome.ok, "{:?}", outcome.records);

    let at_start = at_start.lock().expect("the log");
    assert_eq!(at_start.len(), 1, "the named host is reached once");
    assert!(
        at_start[0].contains(&format!("x-service-token: {TOKEN}")),
        "the header reaches the host the request names: {}",
        at_start[0]
    );
    let at_target = at_target.lock().expect("the log");
    assert_eq!(at_target.len(), 1, "the redirect is followed once");
    assert!(
        !at_target[0].contains("x-service-token") && !at_target[0].contains(TOKEN),
        "the secret header reached the other origin: {}",
        at_target[0]
    );
}
