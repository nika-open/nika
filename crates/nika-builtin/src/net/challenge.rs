// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A bot challenge (stdlib §`nika:fetch` · « Why a request failed », `challenge`, #2459): an
//! answer's headers name it, never its status. Without `response:`, an answer the default 2xx
//! accepts whose headers name one is not the page; a refused status whose answer names one is
//! not transient, since the same request meets the same challenge.

use std::collections::BTreeMap;

use nika_kernel::runtime::tool_executor::{FetchChallenge, RequestFailure};

use crate::BuiltinFailure;

/// The headers that name a bot challenge, in the order one is looked for, each with the members
/// of its value that name one.
const CHALLENGE_HEADERS: [(&str, &[&str]); 2] = [
    ("x-amzn-waf-action", &["challenge", "captcha"]),
    ("cf-mitigated", &["challenge"]),
];

/// The bot challenge an answer's `headers` name (their names lowercase, as every transport
/// reports them): the first header of the list with a member of its value (the value split on
/// commas, each member trimmed, compared without case) that names one, with that member, both in
/// lowercase. `None` when no header names one.
pub(super) fn named(headers: &BTreeMap<String, String>) -> Option<FetchChallenge> {
    CHALLENGE_HEADERS.iter().find_map(|(header, members)| {
        let value = headers.get(*header)?;
        value.split(',').map(str::trim).find_map(|member| {
            (members.iter())
                .find(|named| member.eq_ignore_ascii_case(named))
                .map(|named| FetchChallenge::new(*header, *named))
        })
    })
}

/// Whether `header` named a challenge with `value`, as [`named`] reports one: the allowlist a
/// challenge passes before it crosses into the task's error.
pub(crate) fn names_a_challenge(header: &str, value: &str) -> bool {
    (CHALLENGE_HEADERS.iter()).any(|(named, members)| *named == header && members.contains(&value))
}

/// The challenge as the failure's `details` carry it.
pub(super) fn details(challenge: &FetchChallenge) -> serde_json::Value {
    serde_json::json!({ "header": challenge.header, "value": challenge.value })
}

/// What the failure's message says of the challenge: the header and the member that named it.
pub(super) fn said(challenge: &FetchChallenge) -> String {
    format!("`{}: {}`", challenge.header, challenge.value)
}

/// The refusal (`code`) of an answer the default 2xx accepted whose headers name `challenge`: it
/// is not the page, whatever its body, and it is not transient.
pub(super) fn refusal(
    code: &'static str,
    status: u16,
    url: &str,
    challenge: &FetchChallenge,
) -> BuiltinFailure {
    BuiltinFailure::new(
        code,
        format!(
            "HTTP {status} from {} is a bot challenge ({}), not the page",
            crate::wire::redact_url(url),
            said(challenge)
        ),
    )
    .with_transient(false)
    .with_details(serde_json::json!({ "status_code": status, "challenge": details(challenge) }))
    .with_failure(RequestFailure::Challenge)
}
