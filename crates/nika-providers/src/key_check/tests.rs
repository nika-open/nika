// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The key check against a scripted listing endpoint: no network, no live provider.
use super::*;
use nika_kernel::http::{HttpError, HttpMethod, HttpResponse};
use nika_kernel::secret::Secret;
use std::{collections::BTreeMap, sync::Mutex};

const KEY: &str = "sk-ant-key-check-fixture-0000000000";
const DEADLINE: Duration = Duration::from_secs(5);

/// A listing endpoint answering one scripted status and body (none: a transport failure),
/// from `moved` when it reports another final endpoint; it records every request.
struct Listing {
    sent: Mutex<Vec<HttpRequest>>,
    answer: Option<(u16, String)>,
    moved: Option<&'static str>,
}

impl Listing {
    fn new(answer: Option<(u16, &str)>) -> Self {
        Self {
            sent: Mutex::new(Vec::new()),
            answer: answer.map(|(status, body)| (status, body.to_owned())),
            moved: None,
        }
    }

    fn sent(&self) -> Vec<HttpRequest> {
        self.sent.lock().expect("requests").clone()
    }
}

impl HttpGetDyn for Listing {
    async fn get(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        let url = self
            .moved
            .map_or_else(|| request.url.clone(), str::to_owned);
        self.sent.lock().expect("requests").push(request);
        match &self.answer {
            Some((status, body)) => Ok(HttpResponse::new(
                *status,
                BTreeMap::new(),
                body.clone().into_bytes().into(),
                url,
            )),
            None => Err(HttpError::Connection {
                reason: "connection refused".to_owned(),
            }),
        }
    }
}

fn anthropic(base: Option<&str>) -> ProvidersConfig {
    let config = ProvidersConfig::new().with_key("anthropic", Secret::new(KEY));
    match base {
        Some(base) => config.with_base_url("anthropic", base),
        None => config,
    }
}

/// An Anthropic key is checked with one bodyless GET of the Models API on Anthropic's own
/// endpoint, the key in `x-api-key` beside the API version, no redirect, the caller's deadline:
/// a 200 is a valid key.
#[tokio::test]
async fn an_anthropic_key_check_lists_models_once_with_its_own_headers() {
    let body = r#"{"data":[{"id":"claude-sonnet-5-5","type":"model"}],"has_more":false}"#;
    let wire = Listing::new(Some((200, body)));
    let got = check_key(&wire, anthropic(None), "anthropic", DEADLINE).await;
    assert_eq!(got, KeyCheck::Valid);
    let sent = wire.sent();
    assert_eq!(sent.len(), 1, "one request, never re-sent");
    assert_eq!(sent[0].url, "https://api.anthropic.com/v1/models");
    assert_eq!(sent[0].method, HttpMethod::Get);
    assert_eq!(
        sent[0].headers.get("x-api-key").map(String::as_str),
        Some(KEY)
    );
    assert_eq!(
        sent[0].headers.get("anthropic-version").map(String::as_str),
        Some("2023-06-01")
    );
    assert_eq!(sent[0].headers.len(), 2, "no other header");
    assert!(sent[0].body.is_none() && !sent[0].follow_redirects);
    assert_eq!(sent[0].timeout, Some(DEADLINE));
}

/// A provider's alias is checked as the provider: `claude` at Anthropic's own address.
#[tokio::test]
async fn an_alias_is_checked_as_its_provider() {
    let wire = Listing::new(Some((200, "{}")));
    assert_eq!(
        check_key(&wire, anthropic(None), "claude", DEADLINE).await,
        KeyCheck::Valid
    );
    assert_eq!(wire.sent()[0].url, "https://api.anthropic.com/v1/models");
}

/// A 401 or a 403 refuses the key, in the provider's reduced words with the key withheld.
#[tokio::test]
async fn a_refused_key_is_named_without_the_key() {
    for status in [401, 403] {
        let body = format!(
            r#"{{"type":"error","error":{{"type":"authentication_error","message":"invalid x-api-key {KEY}"}}}}"#
        );
        let wire = Listing::new(Some((status, &body)));
        let KeyCheck::Refused { status: got, said } =
            check_key(&wire, anthropic(None), "anthropic", DEADLINE).await
        else {
            panic!("{status} refuses the key");
        };
        assert_eq!(got, status);
        assert!(!said.contains(KEY), "the key is withheld: {said}");
        assert!(said.contains("authentication_error"), "{said}");
        // The provider's words only, never a failed run's command-line hint (wave 6 r02).
        assert!(
            said.starts_with("invalid x-api-key")
                && !said.contains("NIKA-")
                && !said.contains("--"),
            "{said}"
        );
    }
}

/// No answer is unreachable; another status or a moved endpoint judges nothing; no key, a
/// keyless route or a wire without a free check sends nothing.
#[tokio::test]
async fn what_the_check_cannot_judge_is_said_apart() {
    let silent = Listing::new(None);
    assert!(matches!(
        check_key(&silent, anthropic(None), "anthropic", DEADLINE).await,
        KeyCheck::Unreachable { .. }
    ));
    let failing = Listing::new(Some((500, "{}")));
    assert!(matches!(
        check_key(&failing, anthropic(None), "anthropic", DEADLINE).await,
        KeyCheck::Unknown { .. }
    ));
    let mut moved = Listing::new(Some((200, "{}")));
    moved.moved = Some("https://elsewhere.example/v1/models");
    assert!(matches!(
        check_key(&moved, anthropic(None), "anthropic", DEADLINE).await,
        KeyCheck::Unknown { .. }
    ));
    for (config, provider) in [
        (ProvidersConfig::new(), "anthropic"),
        (ProvidersConfig::new(), "ollama"),
        (ProvidersConfig::new(), "openai"),
        (ProvidersConfig::new(), "no-such-provider"),
    ] {
        let wire = Listing::new(Some((200, "{}")));
        assert!(
            matches!(
                check_key(&wire, config, provider, DEADLINE).await,
                KeyCheck::Unknown { .. }
            ),
            "{provider}"
        );
        assert!(wire.sent().is_empty(), "{provider}: nothing was sent");
    }
}

/// A check that sends nothing says which of its three reasons holds, for the person who reads
/// « not checked » (#2568): no key, an endpoint of their own, a provider no free request judges.
#[tokio::test]
async fn a_key_that_is_not_checked_says_why() {
    let key = |id: &str| ProvidersConfig::new().with_key(id, Secret::new("sk-fixture"));
    for (config, provider, reason) in [
        (
            ProvidersConfig::new(),
            "claude",
            "no key is configured for `anthropic`; nothing was sent",
        ),
        (
            key("openai").with_base_url("openai", "https://proxy.example/v1/chat/completions"),
            "openai",
            "`NIKA_OPENAI_BASE_URL` points to https://proxy.example:443, not to the provider, so \
             no answer would judge the key; nothing was sent",
        ),
        (
            key("scaleway"),
            "scaleway",
            "no free request judges a key of `scaleway`; nothing was sent",
        ),
    ] {
        let wire = Listing::new(Some((200, "{}")));
        assert_eq!(
            check_key(&wire, config, provider, DEADLINE).await,
            KeyCheck::Unknown {
                why: reason.to_owned()
            }
        );
        assert!(wire.sent().is_empty(), "{provider}: nothing was sent");
    }
}

/// A refused call points at the check only where the check would judge that key: at the provider's
/// own address, Anthropic's as every other's.
#[test]
fn a_free_check_is_named_only_where_one_exists() {
    let openai = "https://api.openai.com/v1/chat/completions";
    let anthropic = "https://api.anthropic.com/v1/messages";
    let scaleway = "https://api.scaleway.ai/v1/chat/completions";
    for (provider, base, named) in [
        ("openai", openai, true),
        ("openai", "https://proxy.example/v1/chat/completions", false),
        ("anthropic", anthropic, true),
        ("anthropic", "https://proxy.example/v1/messages", false),
        ("scaleway", scaleway, false),
    ] {
        assert_eq!(has_free_check(provider, base), named, "{provider} {base}");
    }
}

/// On their own endpoints, a provider whose listing authenticates the key is judged by one GET
/// of it: the model list with a bearer key (`OpenAI`, xAI, `DeepSeek`, Mistral, Groq),
/// `OpenRouter`'s key endpoint (its model list is served to anyone) and Gemini's model list with
/// its own header (live gauntlet r02, 2026-10-16: an invalid `OpenAI` key read « unknown »).
#[tokio::test]
async fn a_provider_listing_that_authenticates_judges_its_key() {
    for (provider, url, header, value) in [
        (
            "openai",
            "https://api.openai.com/v1/models",
            "authorization",
            "Bearer sk-fixture",
        ),
        (
            "xai",
            "https://api.x.ai/v1/models",
            "authorization",
            "Bearer sk-fixture",
        ),
        (
            "deepseek",
            "https://api.deepseek.com/v1/models",
            "authorization",
            "Bearer sk-fixture",
        ),
        (
            "openrouter",
            "https://openrouter.ai/api/v1/key",
            "authorization",
            "Bearer sk-fixture",
        ),
        (
            "gemini",
            "https://generativelanguage.googleapis.com/v1beta/models",
            "x-goog-api-key",
            "sk-fixture",
        ),
    ] {
        let wire = Listing::new(Some((200, r#"{"data":[]}"#)));
        let config = ProvidersConfig::new().with_key(provider, Secret::new("sk-fixture"));
        assert_eq!(
            check_key(&wire, config, provider, DEADLINE).await,
            KeyCheck::Valid,
            "{provider}"
        );
        let sent = wire.sent();
        assert_eq!(sent.len(), 1, "{provider}: one request");
        assert_eq!(sent[0].url, url, "{provider}");
        assert_eq!(sent[0].headers.get(header).map(String::as_str), Some(value));
        assert_eq!(sent[0].headers.len(), 1, "{provider}: no other header");
        let refused = Listing::new(Some((401, r#"{"error":{"message":"Incorrect API key"}}"#)));
        let config = ProvidersConfig::new().with_key(provider, Secret::new("sk-fixture"));
        assert!(
            matches!(
                check_key(&refused, config, provider, DEADLINE).await,
                KeyCheck::Refused { status: 401, .. }
            ),
            "{provider}"
        );
    }
    // Gemini refuses an invalid key with HTTP 400 `API_KEY_INVALID`.
    let invalid = r#"{"error":{"code":400,"status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}"#;
    let wire = Listing::new(Some((400, invalid)));
    let config = ProvidersConfig::new().with_key("gemini", Secret::new("sk-fixture"));
    assert!(matches!(
        check_key(&wire, config, "gemini", DEADLINE).await,
        KeyCheck::Refused { status: 400, .. }
    ));
}

/// An operator's address is not judged, for Anthropic as for every other provider: a proxy or a
/// server of this machine may list to anyone, so its 200 would prove no key. Nothing is sent, the
/// address is named by its origin alone, and the provider's own address written out is still its own.
#[tokio::test]
async fn an_operator_endpoint_is_not_judged() {
    let openai = "/v1/chat/completions";
    for (provider, path) in [
        ("anthropic", "/v1/messages"),
        ("deepseek", openai),
        ("openrouter", openai),
        ("openai", openai),
        ("gemini", "/v1beta"),
    ] {
        for origin in ["http://127.0.0.1:4010", "https://proxy.example:8443"] {
            let wire = Listing::new(Some((200, r#"{"object":"list","data":[]}"#)));
            let config = ProvidersConfig::new()
                .with_key(provider, Secret::new("sk-fixture"))
                .with_base_url(provider, format!("{origin}{path}?token=in-the-query"));
            let var = format!("NIKA_{}_BASE_URL", provider.to_uppercase());
            assert_eq!(
                check_key(&wire, config, provider, DEADLINE).await,
                KeyCheck::Unknown {
                    why: format!(
                        "`{var}` points to {origin}, not to the provider, so no answer would \
                         judge the key; nothing was sent"
                    )
                }
            );
            assert!(wire.sent().is_empty(), "{provider}: nothing was sent");
        }
    }
    let wire = Listing::new(Some((200, "{}")));
    let own = anthropic(Some("https://api.anthropic.com/v1/messages"));
    assert_eq!(
        check_key(&wire, own, "anthropic", DEADLINE).await,
        KeyCheck::Valid
    );
}

/// A provider that says which scope or permission the key lacks knows the key: a limited key may
/// run a model it may not list. The key is not judged, and never called refused.
#[tokio::test]
async fn a_key_without_the_permission_to_list_is_not_refused() {
    for (provider, status, message) in [
        (
            "openai",
            401,
            "You have insufficient permissions for this operation. Missing scopes: api.model.read.",
        ),
        (
            "openai",
            403,
            "You have insufficient permissions for this operation. Missing scopes: api.model.read.",
        ),
        (
            "anthropic",
            403,
            "Your API key does not have permission to use the specified resource.",
        ),
        (
            "gemini",
            403,
            "Your API key doesn't have the required permissions.",
        ),
    ] {
        let body = serde_json::json!({ "error": { "message": message } }).to_string();
        let wire = Listing::new(Some((status, &body)));
        let config = ProvidersConfig::new().with_key(provider, Secret::new("sk-fixture"));
        assert_eq!(
            check_key(&wire, config, provider, DEADLINE).await,
            KeyCheck::Unknown {
                why: format!(
                    "the provider knows the key, which lacks the permission this check needs \
                     (HTTP {status}); a model call may still work"
                )
            },
            "{provider}"
        );
        assert_eq!(wire.sent().len(), 1, "{provider}: one request");
    }
}

/// Every other 401 or 403 stays a refused key, a dead key whose message speaks of permission too.
#[tokio::test]
async fn any_other_refusal_stays_a_refused_key() {
    for (provider, status, message) in [
        ("openai", 401, "Incorrect API key provided: sk-fix***ture."),
        ("openai", 401, "Unauthorized"),
        ("openai", 401, ""),
        (
            "openai",
            401,
            "This API key has been revoked and does not have permission to call this API.",
        ),
        (
            "gemini",
            403,
            "Your API key was reported as leaked. Please use another API key.",
        ),
        (
            "gemini",
            403,
            "Permission denied: Consumer has been suspended.",
        ),
        ("anthropic", 403, "Request not allowed"),
    ] {
        let body = serde_json::json!({ "error": { "message": message } }).to_string();
        let wire = Listing::new(Some((status, &body)));
        let config = ProvidersConfig::new().with_key(provider, Secret::new("sk-fixture"));
        let got = check_key(&wire, config, provider, DEADLINE).await;
        assert!(
            matches!(got, KeyCheck::Refused { status: said, .. } if said == status),
            "{provider} {status} `{message}`: {got:?}"
        );
    }
}

/// xAI answers an incorrect key with HTTP 400: that answer of xAI's refuses the key. Another 400
/// of xAI's, and the same words from another provider, judge no key.
#[tokio::test]
async fn xais_400_for_an_incorrect_key_is_a_refused_key() {
    let incorrect = r#"{"code":"Client specified an invalid argument","error":"Incorrect API key provided: sk***re."}"#;
    let argument = r#"{"code":"Client specified an invalid argument","error":"limit is invalid"}"#;
    for (provider, body, refused) in [
        ("xai", incorrect, true),
        ("xai", argument, false),
        ("openai", incorrect, false),
        ("anthropic", incorrect, false),
        ("gemini", incorrect, false),
    ] {
        let wire = Listing::new(Some((400, body)));
        let config = ProvidersConfig::new().with_key(provider, Secret::new("sk-fixture"));
        let got = check_key(&wire, config, provider, DEADLINE).await;
        if refused {
            assert!(
                matches!(&got, KeyCheck::Refused { status: 400, said }
                    if said == "Incorrect API key provided: sk***re."),
                "{provider}: {got:?}"
            );
        } else {
            assert_eq!(
                got,
                KeyCheck::Unknown {
                    why: "the model list answered HTTP 400; the key was not judged".to_owned()
                },
                "{provider}"
            );
        }
    }
}

/// The provider's own address written differently is the provider's: the key is judged there, on
/// the listing as the provider writes it. Another address on its host is said to be one.
#[tokio::test]
async fn the_providers_own_address_written_differently_is_its_own() {
    let mut own = 0;
    for profile in crate::profile::seed() {
        let config = || ProvidersConfig::new().with_key(profile.id, Secret::new("sk-fixture"));
        let wire = Listing::new(Some((200, "{}")));
        if !profile.requires_key
            || check_key(&wire, config(), profile.id, DEADLINE).await != KeyCheck::Valid
        {
            continue;
        }
        own += 1;
        let listing = wire.sent()[0].url.clone();
        let base = profile.base_url;
        let rest = base.strip_prefix("https://").expect("https");
        let (host, path) = rest.split_once('/').expect("a path");
        for written in [
            format!("{base}/"),
            format!("HTTPS://{}/{path}", host.to_uppercase()),
            format!("https://{host}:443/{path}"),
        ] {
            let wire = Listing::new(Some((200, "{}")));
            let moved = config().with_base_url(profile.id, written.as_str());
            assert_eq!(
                check_key(&wire, moved, profile.id, DEADLINE).await,
                KeyCheck::Valid,
                "{written}"
            );
            assert_eq!(wire.sent().len(), 1, "{written}");
            assert_eq!(wire.sent()[0].url, listing, "{written}");
        }
        for other in [format!("https://{host}"), format!("{base}?via=proxy")] {
            let wire = Listing::new(Some((200, "{}")));
            let moved = config().with_base_url(profile.id, other.as_str());
            let variable = format!("NIKA_{}_BASE_URL", profile.id.to_uppercase());
            assert_eq!(
                check_key(&wire, moved, profile.id, DEADLINE).await,
                KeyCheck::Unknown {
                    why: format!(
                        "`{variable}` points to another address at the provider, whose own is \
                         {base}; nothing was sent"
                    )
                },
                "{other}"
            );
            assert!(wire.sent().is_empty(), "{other}: nothing was sent");
        }
        for elsewhere in [
            format!("https://{host}@proxy.example/{path}"),
            format!("https://proxy.example/{host}/{path}"),
            format!("https://{host}.proxy.example/{path}"),
            format!("http://{host}/{path}"),
            format!("https://{host}:8443/{path}"),
        ] {
            let wire = Listing::new(Some((200, "{}")));
            let moved = config().with_base_url(profile.id, elsewhere.as_str());
            let got = check_key(&wire, moved, profile.id, DEADLINE).await;
            assert!(
                matches!(&got, KeyCheck::Unknown { why } if why.contains("not to the provider")),
                "{elsewhere}: {got:?}"
            );
            assert!(wire.sent().is_empty(), "{elsewhere}: nothing was sent");
        }
    }
    assert_eq!(own, 8, "the providers whose key a listing judges");
}

/// A key copied with a line break or a space is said to hold one, and is not sent: no request can
/// carry a line break, and the transport's own words named none. Neither the key nor its length
/// shows, whatever the provider and its address.
#[tokio::test]
async fn a_key_with_a_stray_line_break_or_space_says_exactly_that() {
    const TEXT: &str = "sk-stray-fixture-0000000000";
    for (value, says) in [
        (format!("{TEXT}\n"), "ends with a line break"),
        (format!("{TEXT}\r\n"), "ends with a line break"),
        (format!("{TEXT} \n"), "ends with a line break"),
        (format!("{TEXT} "), "ends with a space"),
        (format!("sk-stray\n{TEXT}"), "holds a line break"),
        (format!(" {TEXT}"), "starts with a space"),
    ] {
        for (provider, base) in [
            ("anthropic", None),
            ("openai", Some("http://127.0.0.1:4010/v1/chat/completions")),
            ("scaleway", None),
        ] {
            let wire = Listing::new(Some((200, "{}")));
            let mut config = ProvidersConfig::new().with_key(provider, Secret::new(value.as_str()));
            if let Some(base) = base {
                config = config.with_base_url(provider, base);
            }
            assert_eq!(
                check_key(&wire, config, provider, DEADLINE).await,
                KeyCheck::Unknown {
                    why: format!("the key {says}: set it again without it; nothing was sent")
                },
                "{provider}"
            );
            assert!(wire.sent().is_empty(), "{provider}: nothing was sent");
        }
    }
}
