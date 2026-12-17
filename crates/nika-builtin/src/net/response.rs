// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Single-fetch output policy. A named status is observed data; transport
//! and extraction failures keep their existing failure and retry laws.
//! `redirects:` adds every answer of the redirect chain (`hops`); `response.headers: true` adds
//! the response headers of the final answer and of each hop (#2331).

use nika_cap::FetchRedirects;
use nika_kernel::io::http::{AcceptedStatuses, HttpError, HttpRequest, HttpResponse, RedirectHop};
use nika_kernel::runtime::tool_executor::StoppedRedirect;
use serde_json::Value;

use crate::{Args, BuiltinFailure};

pub(super) struct Policy {
    accepted: AcceptedStatuses,
    redirects: Option<FetchRedirects>,
    headers: bool,
}

impl Policy {
    pub(super) fn parse(args: &Args, code: &'static str) -> Result<Self, BuiltinFailure> {
        let accepted = args
            .get("response")
            .map(nika_cap::fetch_response_statuses)
            .transpose()
            .map_err(|finding| BuiltinFailure::new(code, finding))?
            .map_or(AcceptedStatuses::Success, AcceptedStatuses::Listed);
        let redirects = args
            .get("redirects")
            .map(nika_cap::fetch_redirects)
            .transpose()
            .map_err(|finding| BuiltinFailure::new(code, finding))?;
        let headers = args
            .get("response")
            .map(nika_cap::fetch_response_headers)
            .transpose()
            .map_err(|finding| BuiltinFailure::new(code, finding))?
            .unwrap_or(false);
        Ok(Self {
            accepted,
            redirects,
            headers,
        })
    }

    /// The response as the extraction reads it: the hops and hop headers the output does not
    /// show dropped first, so a credential a server echoed into a `Location` or a header the
    /// workflow never reads is neither counted nor refused, then a connection's echo scan.
    pub(super) fn released(
        &self,
        mut response: HttpResponse,
        echo: Option<&crate::net_echo::Echo>,
    ) -> HttpResponse {
        if self.redirects.is_none() {
            // The final answer's own headers stay when the call asked for them.
            let last = self.headers.then(|| response.hops.pop()).flatten();
            response.hops.clear();
            response.hops.extend(last);
        }
        if !self.headers {
            // Without `headers: true` a hop's headers change nothing (#2331).
            unheard(&mut response.hops);
        }
        crate::net_echo::Echo::mask_maybe(echo, response)
    }

    /// The request accepts the statuses this policy does, so the transport judges the status at
    /// the answer's head (#2388), and follows the call's `redirects:` (whether, and how many), when
    /// it names one.
    pub(super) fn steer(&self, request: &mut HttpRequest) {
        request.accepted = Some(self.accepted.clone());
        if let Some(redirects) = self.redirects {
            request.follow_redirects = redirects.follow;
            request.max_redirects = redirects.max;
        }
    }

    /// A chain the transport stopped (a loop, or past its limit) keeps its answers on the
    /// failure, when the call asked for them with `redirects:`. Their headers go: the hops of a
    /// stopped chain keep the shape of the redirect evidence, which shows none, so a header can
    /// neither reach the failure nor trip a connection's echo scan.
    pub(super) fn stopped(&self, failure: BuiltinFailure, error: &HttpError) -> BuiltinFailure {
        if self.redirects.is_none() {
            return failure;
        }
        let kept = |hops: &[RedirectHop]| {
            let mut hops = hops.to_vec();
            unheard(&mut hops);
            hops
        };
        let stopped = match error {
            HttpError::RedirectLoop { first, hops } => StoppedRedirect::Loop {
                first: *first,
                hops: kept(hops),
            },
            HttpError::TooManyRedirects { max, hops } => StoppedRedirect::Limit {
                max: *max,
                hops: kept(hops),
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
        self.accepted.admits(status)
    }

    pub(super) fn finish(self, response: &HttpResponse, requested: &str, body: Value) -> Value {
        if self.accepted == AcceptedStatuses::Success && self.redirects.is_none() {
            return body;
        }
        let mut observed = serde_json::json!({
            "status_code": response.status,
            "url": observation_url(&response.final_url),
            "body": body,
        });
        let chain = hops(response, requested);
        if self.headers
            && let Some(last) = chain.last()
        {
            observed["headers"] = last.headers_value();
            if last.headers_left_out > 0 {
                observed["headers_left_out"] = last.headers_left_out.into();
            }
            observed["links"] = links_value(last);
        }
        if self.redirects.is_some() {
            observed["hops"] = Value::Array(chain.iter().map(|hop| self.hop_value(hop)).collect());
        }
        observed
    }

    /// One hop as the output shows it: its headers too when the call asked for them.
    fn hop_value(&self, hop: &RedirectHop) -> Value {
        let mut value = hop.to_value();
        if self.headers {
            value["headers"] = hop.headers_value();
            if hop.headers_left_out > 0 {
                value["headers_left_out"] = hop.headers_left_out.into();
            }
            value["links"] = links_value(hop);
        }
        value
    }

    /// Preserve existing diagnostics while retaining the known status
    /// when extraction fails. The default fetch failure stays byte-identical.
    pub(super) fn annotate(&self, mut failure: BuiltinFailure, status: u16) -> BuiltinFailure {
        let AcceptedStatuses::Listed(accepted) = &self.accepted else {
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

/// The RFC 8288 links an answer's `Link` headers announce. A relative reference is resolved
/// against the answer's URL as the final route shows it (no userinfo, query or fragment), so a
/// credential the requested URL carried never reaches a resolved `href` or `anchor`.
fn links_value(hop: &RedirectHop) -> Value {
    let base = observation_url(&hop.url).unwrap_or_default();
    Value::Array(
        super::web_link::links_of(&hop.headers, &base)
            .iter()
            .map(super::web_link::WebLink::to_value)
            .collect(),
    )
}

/// The hops' headers dropped, and their count of headers left out with them.
fn unheard(hops: &mut [RedirectHop]) {
    for hop in hops {
        hop.headers.clear();
        hop.headers_left_out = 0;
    }
}

/// Every answer of the chain, the final one last. A transport that records none (a test double)
/// gives the final answer alone, untimed and without headers: never a made-up time, and never
/// headers in an order or a grouping the transport did not report.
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
pub(super) fn observation_url(raw: &str) -> Option<String> {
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

    #[test]
    fn a_resolved_link_carries_no_credential_of_the_requested_url() {
        let hop = RedirectHop::new(
            "https://user:pass@example.test/a/page?api_key=hidden#private",
            200,
        )
        .with_headers([(
            "Link".to_owned(),
            r#"<#top>; rel="first", </next>; rel="next", <other>; rel="alternate", <>; rel="self""#
                .to_owned(),
        )]);
        let links = links_value(&hop);
        let hrefs: Vec<&str> = links
            .as_array()
            .expect("a list")
            .iter()
            .filter_map(|link| link["href"].as_str())
            .collect();
        assert_eq!(
            hrefs,
            [
                "https://example.test/a/page#top",
                "https://example.test/next",
                "https://example.test/a/other",
                "https://example.test/a/page",
            ]
        );
        let text = links.to_string();
        for leaked in ["user", "pass", "api_key", "hidden", "private"] {
            assert!(!text.contains(leaked), "{leaked} leaked into {text}");
        }
    }
}
