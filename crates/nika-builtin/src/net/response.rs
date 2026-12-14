// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Single-fetch output policy. A named status is observed data; transport
//! and extraction failures keep their existing failure and retry laws.
//! `redirects:` adds every answer of the redirect chain (`hops`).

use nika_cap::FetchRedirects;
use nika_kernel::io::http::{HttpError, HttpRequest, HttpResponse, RedirectHop};
use nika_kernel::runtime::tool_executor::StoppedRedirect;
use serde_json::Value;

use crate::{Args, BuiltinFailure};

pub(super) struct Policy {
    accepted: Option<Vec<u16>>,
    redirects: Option<FetchRedirects>,
}

impl Policy {
    pub(super) fn parse(args: &Args, code: &'static str) -> Result<Self, BuiltinFailure> {
        let accepted = args
            .get("response")
            .map(nika_cap::fetch_response_statuses)
            .transpose()
            .map_err(|finding| BuiltinFailure::new(code, finding))?;
        let redirects = args
            .get("redirects")
            .map(nika_cap::fetch_redirects)
            .transpose()
            .map_err(|finding| BuiltinFailure::new(code, finding))?;
        Ok(Self {
            accepted,
            redirects,
        })
    }

    /// The response as the extraction reads it: the hops the output does not show dropped
    /// first, so a credential a server echoed into a `Location` the workflow never reads is
    /// neither counted nor refused, then a connection's echo scan.
    pub(super) fn released(
        &self,
        mut response: HttpResponse,
        echo: Option<&crate::net_echo::Echo>,
    ) -> HttpResponse {
        if self.redirects.is_none() {
            response.hops.clear();
        }
        crate::net_echo::Echo::mask_maybe(echo, response)
    }

    /// The request follows the call's `redirects:` (whether, and how many), when it names one.
    pub(super) fn steer(&self, request: &mut HttpRequest) {
        if let Some(redirects) = self.redirects {
            request.follow_redirects = redirects.follow;
            request.max_redirects = redirects.max;
        }
    }

    /// A chain the transport stopped (a loop, or past its limit) keeps its answers on the
    /// failure, when the call asked for them with `redirects:`.
    pub(super) fn stopped(&self, failure: BuiltinFailure, error: &HttpError) -> BuiltinFailure {
        if self.redirects.is_none() {
            return failure;
        }
        let stopped = match error {
            HttpError::RedirectLoop { first, hops } => StoppedRedirect::Loop {
                first: *first,
                hops: hops.clone(),
            },
            HttpError::TooManyRedirects { max, hops } => StoppedRedirect::Limit {
                max: *max,
                hops: hops.clone(),
            },
            _ => return failure,
        };
        failure.with_redirect(stopped)
    }

    /// What a redirect refused as an unlisted status says next, under `follow: false`.
    pub(super) fn unlisted_redirect_hint(&self, status: u16) -> &'static str {
        let unfollowed = self.redirects.is_some_and(|redirects| !redirects.follow);
        if unfollowed && matches!(status, 301 | 302 | 303 | 307 | 308) {
            " — with `redirects: { follow: false }` a redirect is data only when \
             `response.accept` lists its status"
        } else {
            ""
        }
    }

    pub(super) fn admits(&self, status: u16) -> bool {
        self.accepted
            .as_ref()
            .map_or_else(|| (200..300).contains(&status), |set| set.contains(&status))
    }

    pub(super) fn finish(self, response: &HttpResponse, requested: &str, body: Value) -> Value {
        if self.accepted.is_none() && self.redirects.is_none() {
            return body;
        }
        let mut observed = serde_json::json!({
            "status_code": response.status,
            "url": observation_url(&response.final_url),
            "body": body,
        });
        if self.redirects.is_some() {
            observed["hops"] = Value::Array(
                hops(response, requested)
                    .iter()
                    .map(RedirectHop::to_value)
                    .collect(),
            );
        }
        observed
    }

    /// Preserve existing diagnostics while retaining the known status
    /// when extraction fails. The default fetch failure stays byte-identical.
    pub(super) fn annotate(&self, mut failure: BuiltinFailure, status: u16) -> BuiltinFailure {
        let Some(accepted) = &self.accepted else {
            return failure;
        };
        let mut details = match failure.details.take() {
            Some(Value::Object(map)) => map,
            Some(cause) => serde_json::Map::from_iter([("cause".to_owned(), cause)]),
            None => serde_json::Map::new(),
        };
        details.insert("status_code".to_owned(), status.into());
        details.insert("accepted".to_owned(), serde_json::json!(accepted));
        failure.with_details(Value::Object(details))
    }
}

/// Every answer of the chain, the final one last. A transport that records none (a test double)
/// gives the final answer alone, untimed: never a made-up time.
fn hops(response: &HttpResponse, requested: &str) -> Vec<RedirectHop> {
    if !response.hops.is_empty() {
        return response.hops.clone();
    }
    let url = if response.final_url.is_empty() {
        requested
    } else {
        &response.final_url
    };
    vec![
        RedirectHop::new(url, response.status)
            .with_location(response.headers.get("location").cloned())
            .with_content_type(response.headers.get("content-type").cloned()),
    ]
}

/// A final route identity, never a credential-bearing URL. No fallback
/// to the authored URL: an unreported redirect destination is unknown.
fn observation_url(raw: &str) -> Option<String> {
    let mut url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_route_strips_credentials_query_and_fragment() {
        assert_eq!(
            observation_url("https://user:pass@EXAMPLE.test/login?api_key=hidden#private")
                .expect("URL"),
            "https://example.test/login"
        );
        for missing in [
            "",
            "not a URL",
            "data:text/plain,secret",
            "file:///private/file",
        ] {
            assert_eq!(observation_url(missing), None);
        }
    }
}
