// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Pure shape law for the single-fetch `redirects:` policy (stdlib §fetch · redirects): whether
//! the call follows a redirect, how many it follows, and that it reports every answer of its
//! chain. Static checking may defer an expression, but still judges every literal sibling.
//! Runtime parsing accepts only the complete resolved object.

use serde_json::Value;

/// The most redirects one fetch may follow, whatever its `redirects.max` says.
pub const MAX_FETCH_REDIRECTS: u8 = 20;

/// Every field a `nika:fetch redirects:` object takes: the shape is closed
/// on this list, and the published argument contract is tested against it.
pub const FETCH_REDIRECTS_FIELDS: &[&str] = &["follow", "max"];

/// A resolved `nika:fetch` `redirects:` policy. It grants no network permission: every hop is
/// judged by the same permits and SSRF floor as the first request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FetchRedirects {
    /// Whether a redirect is followed (`true` when absent). `false` makes the first answer the
    /// final one, a redirect included.
    pub follow: bool,
    /// How many redirects the call follows, `0..=`[`MAX_FETCH_REDIRECTS`]; `None` keeps the
    /// engine's limit.
    pub max: Option<u8>,
}

impl FetchRedirects {
    /// A policy: whether to follow, and how many redirects at most (INV-019).
    #[must_use]
    pub const fn new(follow: bool, max: Option<u8>) -> Self {
        Self { follow, max }
    }
}

/// Parse a resolved `nika:fetch redirects:` object.
///
/// # Errors
/// Returns a path-bearing shape finding for anything other than
/// `{ follow?: <bool>, max?: <integer 0..=20> }`, and for `max` beside `follow: false`.
pub fn fetch_redirects(value: &Value) -> Result<FetchRedirects, String> {
    policy(value, false)
}

/// Judge the same law statically without reading an expression as a value.
pub(crate) fn check(value: &Value) -> Result<(), String> {
    policy(value, true).map(|_| ())
}

fn deferred(value: &Value, static_check: bool) -> bool {
    static_check && value.as_str().is_some_and(|s| s.contains("${{"))
}

fn policy(value: &Value, static_check: bool) -> Result<FetchRedirects, String> {
    let mut policy = FetchRedirects {
        follow: true,
        max: None,
    };
    if deferred(value, static_check) {
        return Ok(policy);
    }
    let object = value
        .as_object()
        .ok_or("`redirects:` must be an object: `{ follow?: bool, max?: 0..=20 }`")?;
    if let Some(unknown) = object
        .keys()
        .find(|key| !FETCH_REDIRECTS_FIELDS.contains(&key.as_str()))
    {
        return Err(format!(
            "`redirects.{unknown}:` is not a redirects field — the shape is closed \
             (`follow`, `max`)"
        ));
    }
    let follow = object.get("follow");
    match follow {
        None => {}
        Some(value) if deferred(value, static_check) => {}
        Some(Value::Bool(follow)) => policy.follow = *follow,
        Some(_) => return Err("`redirects.follow:` must be a boolean".to_owned()),
    }
    match object.get("max") {
        None => {}
        Some(value) if deferred(value, static_check) => {}
        Some(value) => {
            let max = value
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| *n <= MAX_FETCH_REDIRECTS)
                .ok_or_else(|| {
                    format!("`redirects.max:` must be an integer 0..={MAX_FETCH_REDIRECTS}")
                })?;
            policy.max = Some(max);
        }
    }
    if object.contains_key("max") && matches!(follow, Some(Value::Bool(false))) {
        return Err(
            "`redirects.max:` bounds the redirects a call follows, and `follow: false` follows \
             none: drop one of them"
                .to_owned(),
        );
    }
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_resolved_policy_reads_follow_and_max() {
        assert_eq!(
            fetch_redirects(&json!({})),
            Ok(FetchRedirects {
                follow: true,
                max: None
            })
        );
        assert_eq!(
            fetch_redirects(&json!({"follow": false})),
            Ok(FetchRedirects {
                follow: false,
                max: None
            })
        );
        assert_eq!(
            fetch_redirects(&json!({"max": 0})),
            Ok(FetchRedirects {
                follow: true,
                max: Some(0)
            })
        );
        assert_eq!(
            fetch_redirects(&json!({"follow": true, "max": 20})),
            Ok(FetchRedirects {
                follow: true,
                max: Some(20)
            })
        );
    }

    #[test]
    fn a_malformed_policy_is_refused_never_coerced() {
        for value in [
            Value::Null,
            json!(true),
            json!([]),
            json!("follow"),
            json!({"follow": null}),
            json!({"follow": "false"}),
            json!({"max": -1}),
            json!({"max": 21}),
            json!({"max": 2.5}),
            json!({"max": "5"}),
            json!({"max": 256}),
            json!({"hops": true}),
            json!({"follow": false, "max": 3}),
            json!({"follow": false, "max": "${{ inputs.max }}"}),
            json!({"max": "${{ inputs.max }}"}),
            json!("${{ inputs.redirects }}"),
        ] {
            assert!(fetch_redirects(&value).is_err(), "{value}");
        }
    }

    #[test]
    fn static_expressions_do_not_hide_invalid_literal_siblings() {
        for value in [
            json!({"follow": "${{ inputs.follow }}", "max": 99}),
            json!({"follow": false, "max": "${{ inputs.max }}"}),
            json!({"max": "${{ inputs.max }}", "other": 1}),
        ] {
            assert!(check(&value).is_err(), "{value}");
        }
        for value in [
            json!("${{ inputs.redirects }}"),
            json!({"follow": "${{ inputs.follow }}"}),
            json!({"max": "${{ inputs.max }}"}),
            json!({"follow": true, "max": "${{ inputs.max }}"}),
        ] {
            assert_eq!(check(&value), Ok(()), "{value}");
        }
    }
}
