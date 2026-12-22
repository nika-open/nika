// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A key check a person asks for (« Test the key » in the Session, `nika doctor --ping` for every
//! present key): whether the provider accepts the key a run would send, on one free request that
//! runs no model. Nothing calls it on its own (no probe at startup, no retry): only an explicit
//! caller sends the one request.
//!
//! The request is a listing that authenticates the key, at the provider's own address and nowhere
//! else: Anthropic's model list with the `x-api-key` and `anthropic-version` headers, the model
//! list of `OpenAI`, xAI, `DeepSeek`, Mistral and Groq with a bearer key, `OpenRouter`'s key
//! endpoint (its model list is served to anyone) and Gemini's model list with its
//! `x-goog-api-key` header. An operator's `NIKA_<ID>_BASE_URL` may point at a proxy that lists to
//! anyone, so no key is judged there, whatever the provider. Listing consumes no token. No
//! redirect is followed, and the key rides that one header of that one request: it is never
//! logged, returned or kept, and a refusal's words are reduced as every provider error is, the
//! key withheld. Live gauntlet r02, 2026-10-16: « Test the key » on an invalid `OpenAI` key
//! answered « unknown », and the 401 came only with the first message.

use std::sync::Arc;
use std::time::Duration;

use nika_kernel::ai::provider::{ProviderError, ProviderHttpError};
use nika_kernel::http::{HttpGetDyn, HttpRequest};
use nika_kernel::secret::Secret;

use crate::registry::NoHttp;
use crate::{ProviderRegistry, ProvidersConfig};

/// How a key check sends the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyAuth {
    /// Anthropic's `x-api-key` and `anthropic-version` headers.
    Anthropic,
    /// `Authorization: Bearer <key>`.
    Bearer,
    /// Gemini's `x-goog-api-key` header.
    Goog,
}

/// What one key check observed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyCheck {
    /// The provider listed its models with the key (HTTP 200).
    Valid,
    /// The provider refused the key: HTTP 401 or 403 (a 400 of Gemini or xAI that names the key),
    /// in its own reduced words. One that names a missing scope or permission is
    /// [`KeyCheck::Unknown`].
    Refused {
        /// The HTTP status (401, 403, or that 400).
        status: u16,
        /// The provider's answer, reduced, the key withheld.
        said: String,
    },
    /// No HTTP answer came back (a connection, name, TLS or deadline failure).
    Unreachable {
        /// What the transport reported.
        why: String,
    },
    /// Nothing judges the key: no key is configured, its value holds a stray line break or space,
    /// an operator's base URL sets another address, this route has no free check here, the
    /// transport changed the endpoint, the key lacks the permission the listing needs, or another
    /// status answered.
    Unknown {
        /// Why the check could not judge the key.
        why: String,
    },
}

/// Check `provider`'s key from `config` (`nika_runtime::compose::config_from_env` for the
/// person's environment) with one bounded GET of its model list through `http`, within
/// `deadline`. A provider named above (or its alias, such as `claude`) is checked at its own
/// address only; any other route, an operator's base URL and a value no request should carry
/// answer [`KeyCheck::Unknown`], with the reason, without a request.
pub async fn check_key<H: HttpGetDyn>(
    http: &H,
    config: ProvidersConfig,
    provider: &str,
    deadline: Duration,
) -> KeyCheck {
    let id = crate::profile::canonical_provider(provider);
    let (endpoint, key, auth) = match target(config, id) {
        Ok(target) => target,
        Err(why) => {
            return KeyCheck::Unknown {
                why: format!("{why}; nothing was sent"),
            };
        }
    };
    match http.get(listing(&endpoint, &key, auth, deadline)).await {
        Ok(response) if response.final_url != endpoint => KeyCheck::Unknown {
            why: "the transport changed the endpoint; the key was not judged".to_owned(),
        },
        Ok(response) if response.status == 200 => KeyCheck::Valid,
        Ok(response) if refuses(id, response.status, &response.body) => refusal(
            response.status,
            &crate::wire::status_error(response.status, &response.body, None, Some(&key)),
        ),
        Ok(response) => KeyCheck::Unknown {
            why: format!(
                "the model list answered HTTP {}; the key was not judged",
                response.status
            ),
        },
        Err(error) => KeyCheck::Unreachable {
            why: error.to_string(),
        },
    }
}

/// The one request of a check: a GET of the listing, the key in the header its provider reads.
fn listing(endpoint: &str, key: &Secret, auth: KeyAuth, deadline: Duration) -> HttpRequest {
    let mut request = HttpRequest::get(endpoint);
    request.follow_redirects = false;
    request.timeout = Some(deadline);
    let (header, value) = match auth {
        KeyAuth::Anthropic => {
            request.headers.insert(
                "anthropic-version".to_owned(),
                crate::wire::anthropic::ANTHROPIC_VERSION.to_owned(),
            );
            ("x-api-key", key.expose().to_owned())
        }
        KeyAuth::Bearer => ("authorization", format!("Bearer {}", key.expose())),
        KeyAuth::Goog => ("x-goog-api-key", key.expose().to_owned()),
    };
    request.headers.insert(header.to_owned(), value);
    request
}

/// Whether the answer refuses the request for its key: a 401 or a 403, or the HTTP 400 that
/// Gemini (`API_KEY_INVALID`) and xAI give an incorrect key. xAI documents that status for « An
/// incorrect API key » (its page « Debugging errors », read 2026-12-22).
fn refuses(id: &str, status: u16, body: &[u8]) -> bool {
    let names_the_key = |words: &str| {
        let body = String::from_utf8_lossy(body).to_lowercase();
        status == 400 && body.contains(words)
    };
    match (id, status) {
        (_, 401 | 403) => true,
        ("gemini", _) => names_the_key("api_key_invalid"),
        ("xai", _) => names_the_key("incorrect api key"),
        _ => false,
    }
}

/// The refused key, or the known key that may not ask for this listing.
fn refusal(status: u16, error: &ProviderError) -> KeyCheck {
    if let ProviderError::HttpResponse { details } = error
        && lacks_a_permission(details)
    {
        return KeyCheck::Unknown {
            why: format!(
                "the provider knows the key, which lacks the permission this check needs \
                 (HTTP {status}); a model call may still work"
            ),
        };
    }
    KeyCheck::Refused {
        status,
        said: said(error),
    }
}

/// What a provider says of a key it knows and that is limited to other requests than the listing.
const LACKS: [&str; 7] = [
    "missing scope",
    "insufficient scope",
    "missing permission",
    "insufficient permission",
    "not have permission",
    "not have the required permission",
    "not have sufficient permission",
];

/// What a provider says of a key it no longer accepts: it outranks any word of permission.
const DEAD: [&str; 9] = [
    "invalid",
    "incorrect",
    "revoked",
    "expired",
    "suspended",
    "disabled",
    "deactivated",
    "leaked",
    "blocked",
];

/// Whether the provider's words say that the key lacks a scope or a permission for this listing: a
/// key limited to some routes may run a model it may not list. The words change this diagnostic
/// alone, and any other refusal stays one.
fn lacks_a_permission(details: &ProviderHttpError) -> bool {
    let Some(message) = details.message() else {
        return false;
    };
    let message = message.to_lowercase().replace('’', "'");
    let message = message.replace("n't ", " not ");
    let says = |words: &[&str]| words.iter().any(|word| message.contains(word));
    says(&LACKS) && !says(&DEAD)
}

/// Where a check of `provider`'s key goes, and with which key, or why no request judges it, for the
/// person who reads « not checked ». The one place that decides it, for every provider (`id`, its
/// canonical name).
fn target(config: ProvidersConfig, id: &str) -> Result<(String, Secret, KeyAuth), String> {
    let no_check = || format!("no free request judges a key of `{id}`");
    let registry = ProviderRegistry::new(Arc::new(NoHttp), config);
    let route = match registry.resolve(&format!("{id}/key-check")) {
        Ok(route) => route,
        Err(ProviderError::AuthFailed { .. }) => {
            return Err(format!("no key is configured for `{id}`"));
        }
        Err(_) => return Err(no_check()),
    };
    let Some(key) = &route.key else {
        return Err(no_check());
    };
    if let Some(stray) = stray_space(key.expose()) {
        return Err(format!("the key {stray}: set it again without it"));
    }
    let own = route.profile.base_url;
    if !same_address(&route.base_url, own) {
        let variable = format!("`NIKA_{}_BASE_URL` points to", id.to_uppercase());
        let origin = crate::route_origin(&route.base_url);
        return Err(if origin.is_some() && origin == crate::route_origin(own) {
            format!("{variable} another address at the provider, whose own is {own}")
        } else {
            // It may be a proxy that lists to anyone, so its answer would prove nothing of the key.
            format!(
                "{variable} {}, not to the provider, so no answer would judge the key",
                origin.as_deref().unwrap_or("another address"),
            )
        });
    }
    // The provider's own address, as the provider writes it.
    let config = ProvidersConfig::new().with_key(id, key.clone());
    ProviderRegistry::new(Arc::new(NoHttp), config)
        .key_check_target(id)
        .ok_or_else(no_check)
}

/// Whether two addresses are one, written differently: the case of the host, the default port, a
/// final `/`.
fn same_address(one: &str, other: &str) -> bool {
    let parsed = |address: &str| url::Url::parse(address.trim_end_matches('/')).ok();
    parsed(one).is_some_and(|one| parsed(other) == Some(one))
}

/// The line break or the space a key was copied with, in words that say nothing else of its value.
fn stray_space(key: &str) -> Option<&'static str> {
    let end = &key[key.trim_end().len()..];
    let breaks = ['\n', '\r'];
    if end.contains(breaks) {
        Some("ends with a line break")
    } else if !end.is_empty() {
        Some("ends with a space")
    } else if key.contains(breaks) {
        Some("holds a line break")
    } else if key.starts_with(char::is_whitespace) {
        Some("starts with a space")
    } else {
        None
    }
}

/// Whether [`check_key`] judges a key of `provider` on the endpoint a call just used: what a
/// refused call names `nika doctor --ping` for, and never for a key it could not judge.
pub(crate) fn has_free_check(provider: &str, base_url: &str) -> bool {
    let config = ProvidersConfig::new()
        .with_key(provider, Secret::new("any-key"))
        .with_base_url(provider, base_url);
    target(config, crate::profile::canonical_provider(provider)).is_ok()
}

/// What the provider said refusing a key: its own words and its error's kind, never the hint a
/// failed run prints for the command line (live gauntlet wave 6 r02, 2026-10-18: a key check
/// answered « NIKA-INFER-001 … `--access <seat>` » to a person picking a connection).
fn said(error: &ProviderError) -> String {
    let ProviderError::HttpResponse { details } = error else {
        return error.to_string();
    };
    match (details.message(), details.error_type().or(details.code())) {
        (Some(message), Some(kind)) => format!("{message} ({kind})"),
        (Some(message), None) => message.to_owned(),
        (None, Some(kind)) => kind.to_owned(),
        (None, None) => "the provider refused this key".to_owned(),
    }
}

#[cfg(test)]
mod tests;
