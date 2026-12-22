// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The key checks against a scripted transport: no network, no key of this machine.
use super::super::{ImageProbe, ModelsProbe, PricingProbe, Probe, RegistryCoverage, TtsProbe};
use super::*;
use nika_kernel::http::{HttpError, HttpRequest, HttpResponse};
use nika_kernel::secret::Secret;
use nika_providers::probe::{AccessClass, ExecutionLocus, ProviderReadiness};
use std::sync::{Arc, Mutex};

/// Answers by host: a status, or a request that never ends for a host it was not given.
#[derive(Clone, Default)]
struct Vendors {
    answers: Vec<(&'static str, u16)>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl HttpGetDyn for Vendors {
    async fn get(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        let url = request.url.clone();
        self.asked.lock().expect("asked").push(url.clone());
        let Some((_, status)) = self.answers.iter().find(|(host, _)| url.contains(host)) else {
            return std::future::pending().await;
        };
        Ok(HttpResponse::new(
            *status,
            std::collections::BTreeMap::new(),
            bytes::Bytes::from_static(b"{}"),
            url,
        ))
    }
}

fn row(id: &str, var: &str) -> ProviderProbe {
    let readiness = ProviderReadiness::new(
        true,
        true,
        None,
        None,
        false,
        ExecutionLocus::Cloud,
        AccessClass::Api,
    );
    let mut row = ProviderProbe::new(
        id,
        true,
        true,
        var,
        true,
        readiness,
        format!("https://api.{id}.example/v1"),
    );
    row.key_vars = vec![var.to_owned()];
    row
}

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

/// Every key is asked once and all of them together: a provider that never answers costs its own
/// deadline and nobody else's answer, and one nothing judges is asked nothing.
#[tokio::test]
async fn every_key_is_asked_once_together_and_within_its_deadline() {
    const NAMES: [&str; 5] = ["openai", "mistral", "groq", "deepseek", "huggingface"];
    let http = Vendors {
        answers: vec![("api.openai.com", 200), ("api.mistral.ai", 401)],
        ..Vendors::default()
    };
    let keys = NAMES.iter().fold(ProvidersConfig::new(), |keys, id| {
        keys.with_key(*id, Secret::new("sk-doctor-keys-fixture"))
    });
    let deadline = Duration::from_millis(400);
    let started = std::time::Instant::now();
    let checks = ask(&http, &keys, ids(&NAMES), deadline).await;
    // Two silent providers in sequence would take twice the deadline.
    assert!(started.elapsed() < deadline * 2, "{:?}", started.elapsed());
    assert_eq!(checks.of("openai"), Some(&KeyCheck::Valid));
    assert!(matches!(
        checks.of("mistral"),
        Some(KeyCheck::Refused { status: 401, .. })
    ));
    for silent in ["groq", "deepseek"] {
        assert_eq!(
            checks.of(silent),
            Some(&KeyCheck::Unreachable {
                why: "no answer within 0.4 s".to_owned()
            })
        );
    }
    assert_eq!(
        checks.of("huggingface"),
        Some(&KeyCheck::Unknown {
            why: "no free request judges a key of `huggingface`; nothing was sent".to_owned()
        })
    );
    assert_eq!(checks.of("xai"), None, "no key, no check");
    let mut asked = http.asked.lock().expect("asked").clone();
    asked.sort();
    assert_eq!(
        asked,
        [
            "https://api.deepseek.com/v1/models",
            "https://api.groq.com/openai/v1/models",
            "https://api.mistral.ai/v1/models",
            "https://api.openai.com/v1/models",
        ],
        "one request per key that has a check"
    );
}

fn refusal(status: u16) -> KeyCheck {
    KeyCheck::Refused {
        status,
        said: "Incorrect API key provided: sk-doct…ture".to_owned(),
    }
}

fn silence() -> KeyCheck {
    KeyCheck::Unreachable {
        why: "no answer within 5 s".to_owned(),
    }
}

/// What a person reads for each answer, the variable named every time.
#[test]
fn each_answer_has_its_row() {
    let p = row("openai", "OPENAI_API_KEY");
    let shown = |check: &KeyCheck| finding(&p, check, super::super::provider_finding(&p));
    let cases = [
        (
            KeyCheck::Valid,
            Level::Ok,
            "openai — api · recognized · configured (key accepted) · key from OPENAI_API_KEY",
            None,
        ),
        (
            refusal(401),
            Level::Warn,
            "openai — api · recognized · key refused (401) · key from OPENAI_API_KEY",
            Some("export OPENAI_API_KEY=…  # a live key"),
        ),
        (
            refusal(403),
            Level::Warn,
            "openai — api · recognized · key refused (403) · key from OPENAI_API_KEY · a key \
             limited to some routes may still run a model",
            Some("export OPENAI_API_KEY=…  # a key this route accepts"),
        ),
        (
            silence(),
            Level::Unknown,
            "openai — api · recognized · configured (key present · not checked: no answer within \
             5 s) · key from OPENAI_API_KEY",
            None,
        ),
    ];
    for (check, level, detail, fix) in cases {
        let row = shown(&check);
        assert_eq!((row.level, row.detail.as_str()), (level, detail));
        assert_eq!(row.fix.as_deref(), fix);
        assert_eq!(
            super::super::exit_code(std::slice::from_ref(&row)),
            0,
            "never exit 3"
        );
        assert!(
            !super::super::calm_foldable(&row),
            "a checked key keeps its row: {}",
            row.detail
        );
        assert!(!row.detail.contains("sk-doct"), "{}", row.detail);
    }
}

/// The provider's answer outranks what the key looks like; without one, a value that cannot be a
/// key keeps its own row and fix.
#[test]
fn an_answer_outranks_what_the_key_looks_like() {
    let p = row("openai", "OPENAI_API_KEY");
    let implausible =
        || super::super::provider_finding_auth(&p, nika_providers::KeyAuth::Implausible);
    let accepted = finding(&p, &KeyCheck::Valid, implausible());
    assert!(accepted.level == Level::Ok && accepted.detail.contains("(key accepted)"));
    let silent = finding(&p, &silence(), implausible());
    assert_eq!(silent.level, Level::Warn);
    assert!(
        silent
            .detail
            .ends_with("implausible (not a live key) · not checked: no answer within 5 s"),
        "{}",
        silent.detail
    );
    assert_eq!(silent.fix, implausible().fix);
}

/// The machine field names the variable and the result, never the key nor the provider's words,
/// and an offline report is returned byte for byte.
#[test]
fn the_machine_field_is_written_by_ping_alone() {
    let rows = [
        row("openai", "NIKA_OPENAI_API_KEY"),
        row("groq", "GROQ_API_KEY"),
        row("mistral", "MISTRAL_API_KEY"),
    ];
    let checks = KeyChecks(vec![
        ("openai".to_owned(), refusal(401)),
        ("groq".to_owned(), silence()),
        ("mistral".to_owned(), KeyCheck::Valid),
    ]);
    let raw = "{ \"summary\": 1 }".to_owned();
    assert_eq!(json(raw.clone(), None, &rows), raw);
    let shown = json(raw, Some(&checks), &rows);
    assert!(!shown.contains("sk-doct"), "{shown}");
    let value: serde_json::Value = serde_json::from_str(&shown).expect("JSON");
    assert_eq!(value["summary"], 1);
    assert_eq!(
        value["key_checks"],
        serde_json::json!([
            {"provider": "openai", "key_from": "NIKA_OPENAI_API_KEY",
             "endpoint": "https://api.openai.example:443", "result": "refused",
             "http_status": 401, "reason": null},
            {"provider": "groq", "key_from": "GROQ_API_KEY",
             "endpoint": "https://api.groq.example:443", "result": "not_checked",
             "http_status": null, "reason": "no answer within 5 s"},
            {"provider": "mistral", "key_from": "MISTRAL_API_KEY",
             "endpoint": "https://api.mistral.example:443", "result": "accepted",
             "http_status": null, "reason": null},
        ])
    );
}

/// An operator's address is asked nothing, Anthropic's as every other's: a 200 from a server that
/// accepts anything never reads `key accepted`. The row and the machine field name the address, by
/// its origin alone, also when it is this machine's own.
#[tokio::test]
async fn an_operator_address_is_named_and_never_read_as_accepted() {
    let http = Vendors {
        answers: vec![("127.0.0.1", 200)],
        ..Vendors::default()
    };
    for (id, var, path) in [
        ("anthropic", "ANTHROPIC_API_KEY", "/v1/messages"),
        ("openai", "OPENAI_API_KEY", "/v1/chat/completions"),
    ] {
        let url = format!("http://127.0.0.1:4010{path}?token=in-the-query");
        let config = ProvidersConfig::new()
            .with_key(id, Secret::new("sk-doctor-keys-fixture"))
            .with_base_url(id, url.as_str());
        let checks = ask(&http, &config, ids(&[id]), DEADLINE).await;
        let mut p = row(id, var);
        p.endpoint = url;
        p.readiness.execution_locus = ExecutionLocus::Loopback;
        let check = checks.of(id).expect("a present key has its answer");
        let shown = finding(&p, check, super::super::provider_finding(&p));
        let why = format!(
            "`NIKA_{}_BASE_URL` points to http://127.0.0.1:4010, not to the provider, so no \
             answer would judge the key; nothing was sent",
            id.to_uppercase()
        );
        assert_eq!(
            (shown.level, shown.detail),
            (
                Level::Unknown,
                format!(
                    "{id} — api · recognized · configured (key present · not checked: {why}) · \
                     key from {var}"
                )
            )
        );
        let value: serde_json::Value =
            serde_json::from_str(&json("{}".to_owned(), Some(&checks), &[p])).expect("JSON");
        assert_eq!(
            value["key_checks"],
            serde_json::json!([{
                "provider": id, "key_from": var, "endpoint": "http://127.0.0.1:4010",
                "result": "not_checked", "http_status": null, "reason": why,
            }])
        );
    }
    assert!(http.asked.lock().expect("asked").is_empty(), "nothing sent");
}

/// The whole report with its checks: each row carries its provider's answer in place of « not
/// validated », and the command that asks is no longer offered; without them it is, once, and
/// both sentences that offer it say both of its jobs.
#[test]
fn a_report_carries_the_answers_and_an_offline_one_offers_the_check() {
    let probe = report_probe();
    let checks = KeyChecks(vec![
        ("openai".to_owned(), refusal(401)),
        ("mistral".to_owned(), KeyCheck::Valid),
    ]);
    let rows = |checks: Option<&KeyChecks>| {
        let mut out = Vec::new();
        super::super::provider_findings(&probe, checks, &mut out);
        out
    };
    let pinged = rows(Some(&checks));
    let said = |id: &str| {
        pinged
            .iter()
            .find(|f| f.label == "provider" && f.detail.starts_with(&format!("{id} — ")))
            .expect("one row per provider")
    };
    assert!(said("mistral").detail.contains("configured (key accepted)"));
    assert!(said("openai").detail.contains("key refused (401)"));
    let offers = |rows: &[Finding]| -> Vec<String> {
        let fixes = rows.iter().filter(|f| f.label == "provider");
        let fixes = fixes.filter_map(|f| f.fix.clone());
        fixes.filter(|fix| fix.contains("--ping")).collect()
    };
    assert_eq!(offers(&pinged), Vec::<String>::new());
    let offline = rows(None);
    assert_eq!(offers(&offline).len(), 1, "{offline:?}");
    let named: Vec<&String> = (offline.iter())
        .filter_map(|f| f.fix.as_ref().filter(|fix| fix.contains("--ping")))
        .collect();
    assert_eq!(named.len(), 2, "the local row and the first key: {named:?}");
    for fix in named {
        assert!(
            fix.contains("whether it accepts its key") && fix.contains("the local servers"),
            "{fix}"
        );
    }
}

/// A machine with a local server and two present keys.
fn report_probe() -> Probe {
    let mut local = row("ollama", "");
    local.requires_key = false;
    local.key_present = false;
    local.readiness.execution_locus = ExecutionLocus::Loopback;
    Probe {
        models: ModelsProbe::default(),
        version: "0.0.0-test".to_owned(),
        config_path: None,
        providers: vec![
            local,
            row("openai", "OPENAI_API_KEY"),
            row("mistral", "MISTRAL_API_KEY"),
        ],
        census: nika_providers::census::AccessCensus::default(),
        clients: vec![],
        kits: vec![],
        clients_registry: RegistryCoverage::default(),
        image: ImageProbe::default(),
        tts: TtsProbe::default(),
        local_pings: Vec::new(),
        pricing: PricingProbe::default(),
        retention: crate::retention::RetentionConfig::default(),
        retention_notes: vec![],
        recorded_runs: 0,
        tracked_traces: None,
    }
}
