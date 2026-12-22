// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Sanitized provider HTTP failure metadata. Never stores a response body:
//! at most the provider's own message, reduced to one bounded line without secrets.

use crate::text::{WITHHELD, one_line};

/// Safe HTTP failure evidence, independent of usage or billing evidence.
///
/// Unknown provider identifiers are omitted: an identifier-shaped string can
/// still be a credential. Only the closed vocabulary below crosses this seam
/// for decisions. The provider's own message may ride beside it for the person
/// to read ([`ProviderHttpError::with_message`]); one reading only is made of it:
/// a spent key's spending limit becomes a spent quota, NIKA-330 and final, in
/// place of the authentication failure or rate limit its status alone reads.
/// This is an in-process diagnostic, not a serialized response contract.
#[derive(Debug)]
#[non_exhaustive]
pub struct ProviderHttpError {
    status: u16,
    code: Option<&'static str>,
    error_type: Option<&'static str>,
    // Boxed text, and the delay read on demand: the error stays no larger than it was before the
    // provider's message rode it, since every `Result` carrying it grows with it.
    retry_after: Option<Box<str>>,
    words: Option<Box<Words>>,
}

/// What rides the status for the person to read, in one box.
#[derive(Debug, Default)]
struct Words {
    message: Option<Box<str>>,
    key: Option<SentKey>,
}

/// The key a call sent, by what a person can act on: never its value.
#[derive(Debug)]
struct SentKey {
    from: Option<Box<str>>,
    checkable: bool,
}

impl ProviderHttpError {
    /// Retain recognized identifiers and Retry-After with bounded safe syntax.
    #[must_use]
    pub fn new(
        status: u16,
        code: Option<&str>,
        error_type: Option<&str>,
        retry_after: Option<&str>,
    ) -> Self {
        Self {
            status,
            code: code.and_then(safe_identifier),
            error_type: error_type.and_then(safe_identifier),
            retry_after: retry_after
                .and_then(safe_retry_after)
                .map(String::into_boxed_str),
            words: None,
        }
    }

    /// Attach the provider's own words about the failure, for the person to read.
    ///
    /// Every `withheld` value (the credential the call sent) and every
    /// credential-shaped word reads `[withheld]`, control and invisible formatting
    /// characters are removed, and one line remains: its first 400 characters, then
    /// its full length. Empty text attaches nothing. Transience and quota come from the status and
    /// the closed vocabulary, but for one reading of the words (#2367): a 402, 403
    /// or 429 whose words name a key, spending, credit or budget limit
    /// (`names_a_spending_limit`) takes the code `key_limit_reached`, a spent
    /// quota: NIKA-330, final, labelled « the key's spending limit is reached »,
    /// never an authentication failure. The reading can only end retries: a 429
    /// whose words mention a credit limit becomes final (it fails closed).
    #[must_use]
    pub fn with_message(mut self, message: &str, withheld: &[&str]) -> Self {
        if let Some(message) = readable(message, withheld) {
            self.words.get_or_insert_default().message = Some(message.into_boxed_str());
        }
        if matches!(self.status, 402 | 403 | 429)
            && self.message().is_some_and(names_a_spending_limit)
        {
            self.code = Some(KEY_LIMIT_REACHED);
        }
        self
    }

    /// Say that the call sent a key (#2568): a 401 or 403 then reads as the provider refusing
    /// that key, before anything else. `from` names the variable the key came from, never its
    /// value; `checkable` says that `nika doctor --ping` can judge this key, so the message
    /// names that command. The status, the code and every decision read from them are unchanged.
    #[must_use]
    pub fn with_key_sent(mut self, from: Option<&str>, checkable: bool) -> Self {
        self.words.get_or_insert_default().key = Some(SentKey {
            from: from.map(Box::from),
            checkable,
        });
        self
    }

    /// The provider's own words, as [`Self::with_message`] kept them.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.words.as_deref()?.message.as_deref()
    }

    /// The key this status refuses, when the call sent one: a 401 or a 403 that names no spent
    /// quota or limit (those keep their own label).
    fn refused_key(&self) -> Option<&SentKey> {
        if !matches!(self.status, 401 | 403) || self.is_quota_exhausted() {
            return None;
        }
        self.words.as_deref()?.key.as_ref()
    }

    /// HTTP response status (or the equivalent in-band provider status).
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Recognized provider error code, absent for unknown or malformed values.
    #[must_use]
    pub fn code(&self) -> Option<&'static str> {
        self.code
    }

    /// Recognized provider error type, absent for unknown or malformed values.
    #[must_use]
    pub fn error_type(&self) -> Option<&'static str> {
        self.error_type
    }

    /// Sanitized delay-seconds or IMF-fixdate header; no clock is consulted.
    #[must_use]
    pub fn retry_after(&self) -> Option<&str> {
        self.retry_after.as_deref()
    }

    /// Delay in milliseconds when Retry-After uses delay-seconds.
    /// Date-form headers remain available through `retry_after`.
    #[must_use]
    pub fn retry_after_ms(&self) -> Option<u64> {
        self.retry_after.as_deref().and_then(delay_ms)
    }

    /// An explicit quota/credit exhaustion signal, never inferred from prose but for the one
    /// reading [`Self::with_message`] makes: a key whose spending limit is reached.
    #[must_use]
    pub fn is_quota_exhausted(&self) -> bool {
        [self.code, self.error_type].into_iter().flatten().any(|s| {
            matches!(
                s,
                "insufficient_quota" | "credit_balance_exhausted" | KEY_LIMIT_REACHED
            )
        })
    }

    /// Whether waiting may help. Exhausted credit is always terminal.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        !self.is_quota_exhausted() && matches!(self.status, 429 | 500..=599)
    }

    /// The provider's documented code for a request over the model's context
    /// window, on a failure waiting cannot help; never inferred from prose.
    #[must_use]
    pub fn is_context_overflow(&self) -> bool {
        !self.is_transient()
            && [self.code, self.error_type]
                .into_iter()
                .flatten()
                .any(|s| s == "context_length_exceeded")
    }

    /// A 400 the provider filed as an invalid request: what a request over the
    /// window looks like on a wire without a documented overflow code.
    #[must_use]
    pub fn is_invalid_request(&self) -> bool {
        self.status == 400 && self.error_type == Some("invalid_request_error")
    }
}

impl SentKey {
    /// `the provider refused the key from <VARIABLE> (HTTP 401)`, then the command that checks the keys.
    fn refused(&self, status: u16, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the provider refused the key ")?;
        match &self.from {
            Some(variable) => write!(f, "from {variable}")?,
            None => write!(f, "this call sent")?,
        }
        // A 403 can refuse one route or model to a key that runs others.
        let scope = if status == 403 {
            " for this request"
        } else {
            ""
        };
        write!(f, "{scope} (HTTP {status})")?;
        if self.checkable {
            // The command checks every present key and probes the local servers: it says so.
            write!(
                f,
                ": `nika doctor --ping` checks every key without a model call, and the local servers"
            )?;
        }
        Ok(())
    }
}

impl std::fmt::Display for ProviderHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = if self.code == Some(KEY_LIMIT_REACHED) {
            "the key's spending limit is reached: raise the key's limit with the provider or use another key; automatic retry disabled"
        } else if self.code == Some("credit_balance_exhausted") {
            "provider quota exhausted (credit balance): top up the account or seat another model; automatic retry disabled"
        } else if self.is_quota_exhausted() {
            "provider quota exhausted; automatic retry disabled"
        } else {
            match self.status {
                401 | 403 => "authentication failed",
                404 => "provider endpoint or model not found",
                429 => "rate limited",
                _ => "provider API error",
            }
        };
        match self.refused_key() {
            Some(key) => key.refused(self.status, f)?,
            None => write!(f, "{label} (HTTP {})", self.status)?,
        }
        if let Some(code) = self.code {
            write!(f, "; code={code}")?;
        }
        if let Some(kind) = self.error_type {
            write!(f, "; type={kind}")?;
        }
        if let Some(delay) = &self.retry_after {
            write!(f, "; Retry-After={delay}")?;
        }
        if let Some(message) = self.message() {
            write!(f, "; the provider said: \"{message}\"")?;
        }
        write!(f, "; usage and billing unknown")?;
        if matches!(self.status, 401 | 403) && self.code != Some(KEY_LIMIT_REACHED) {
            write!(f, " — {}", super::auth_failure_help())?;
        }
        Ok(())
    }
}

/// The code a key whose spending limit is reached carries ([`names_a_spending_limit`]).
const KEY_LIMIT_REACHED: &str = "key_limit_reached";

/// What a provider says when the key's own spending limit is reached, lower-cased: `OpenRouter`
/// answers a key past its limit with a 403 « Key limit exceeded (total limit) … ». A rate limit
/// (« Rate limit exceeded ») and a usage window that comes back by itself are not among them.
const SPENDING_LIMIT_WORDS: [&str; 6] = [
    "key limit",
    "spend limit",
    "spending limit",
    "spending cap",
    "credit limit",
    "budget limit",
];

/// Whether the provider's words say the key's spending limit is reached.
fn names_a_spending_limit(message: &str) -> bool {
    let lower = message.to_lowercase();
    SPENDING_LIMIT_WORDS
        .iter()
        .any(|words| lower.contains(words))
}

/// Longest provider message kept, in characters: a quota notice with its links fits.
const MESSAGE_CHARS: usize = 400;

/// Prefixes that providers and platforms give their keys and tokens.
const KEY_PREFIXES: &str = "sk- sk_ rk_ xai- gsk_ hf_ nvapi- AIza ya29. ghp_ gho_ ghu_ ghs_ ghr_ \
                            github_pat_ glpat- xox AKIA ASIA eyJ npm_ SCW";

/// Words after which a value is a credential (`api_key=…`, `token: …`).
const CREDENTIAL_LABELS: &str = "key token secret password passwd pwd auth authorization signature \
                                 sig credential credentials";

/// The provider's words as one bounded line without secrets (see `with_message`).
fn readable(raw: &str, withheld: &[&str]) -> Option<String> {
    let text = one_line(&withhold(raw.to_owned(), withheld.iter().copied()));
    // An echo split by invisible characters meets its value only once they are gone.
    let lines: Vec<String> = withheld.iter().copied().map(one_line).collect();
    let text = without_credential_shapes(&withhold(text, lines.iter().map(String::as_str)));
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(MESSAGE_CHARS) {
        Some((cut, _)) => {
            let full = text.chars().count();
            format!("{}… ({full} characters in full)", text[..cut].trim_end())
        }
        None => text.to_owned(),
    })
}

/// Every occurrence of every non-empty value reads `[withheld]`.
fn withhold<'v>(mut text: String, values: impl IntoIterator<Item = &'v str>) -> String {
    for value in values {
        if !value.is_empty() && text.contains(value) {
            text = text.replace(value, WITHHELD);
        }
    }
    text
}

/// Every credential-shaped or credential-labelled word reads `[withheld]`; the rest is kept.
fn without_credential_shapes(line: &str) -> String {
    let mut shown = String::with_capacity(line.len());
    let mut previous = "";
    let mut rest = line;
    while let Some(start) = rest.find(word_char) {
        let (gap, tail) = rest.split_at(start);
        let end = tail.find(|c: char| !word_char(c)).unwrap_or(tail.len());
        let (word, after) = tail.split_at(end);
        let labelled = previous.eq_ignore_ascii_case("bearer")
            || (gap.contains([':', '=']) && names_a_credential(previous));
        shown.push_str(gap);
        shown.push_str(if labelled || credential_shaped(word) {
            WITHHELD
        } else {
            word
        });
        previous = word;
        rest = after;
    }
    shown.push_str(rest);
    shown
}

/// The characters keys, tokens and masked keys are written with.
fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '*' | '%')
}

/// `api_key`, `Authorization`, `x-amz-signature`…: a word naming a credential.
fn names_a_credential(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    (CREDENTIAL_LABELS.split_whitespace()).any(|label| word.ends_with(label))
}

/// A key or token by its shape: a known prefix, a run of 32 or more letters and
/// digits, a run of 16 or more mixing both, or a UUID. A shape filter, not a
/// general secret detector: the credential the call sent is withheld by value.
pub(crate) fn credential_shaped(word: &str) -> bool {
    let prefixed = (KEY_PREFIXES.split_whitespace()).any(|prefix| {
        word.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() >= 6)
    });
    let runs: Vec<&str> = (word.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|run| !run.is_empty())
        .collect();
    let random = runs.iter().any(|run| {
        let digits = run.bytes().any(|b| b.is_ascii_digit());
        let letters = run.bytes().any(|b| b.is_ascii_alphabetic());
        run.len() >= 32 || (run.len() >= 16 && digits && letters)
    });
    let uuid = runs.windows(5).any(|five| {
        (five.iter().zip([8, 4, 4, 4, 12]))
            .all(|(run, len)| run.len() == len && run.bytes().all(|b| b.is_ascii_hexdigit()))
    });
    prefixed || random || uuid
}

/// Return static vocabulary, never a substring of provider-controlled text.
fn safe_identifier(value: &str) -> Option<&'static str> {
    match value {
        "insufficient_quota" => Some("insufficient_quota"),
        "credit_balance_exhausted" => Some("credit_balance_exhausted"),
        "key_limit_reached" => Some(KEY_LIMIT_REACHED),
        "rate_limit_exceeded" => Some("rate_limit_exceeded"),
        "rate_limit_error" => Some("rate_limit_error"),
        "requests" => Some("requests"),
        "tokens" => Some("tokens"),
        "invalid_api_key" => Some("invalid_api_key"),
        "authentication_error" => Some("authentication_error"),
        "permission_error" => Some("permission_error"),
        "invalid_request_error" => Some("invalid_request_error"),
        // A request over the context window. Evidence (checked 2026-10-12): documented by
        // OpenRouter (`error.metadata.error_type`) and by OpenAI for Agents and Responses turn
        // errors; on Chat Completions an observed structured `error.code` (Microsoft's Azure
        // documentation quotes the body), never matched in prose.
        "context_length_exceeded" => Some("context_length_exceeded"),
        "not_found_error" => Some("not_found_error"),
        "model_not_found" => Some("model_not_found"),
        "api_error" => Some("api_error"),
        "server_error" => Some("server_error"),
        "overloaded_error" => Some("overloaded_error"),
        "RESOURCE_EXHAUSTED" => Some("RESOURCE_EXHAUSTED"),
        _ => None,
    }
}

/// Numeric seconds (including bounded fractional gateway values).
fn delay_ms(value: &str) -> Option<u64> {
    if value.len() > 32 || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let duration = std::time::Duration::try_from_secs_f64(value.parse().ok()?).ok()?;
    u64::try_from(duration.as_millis()).ok()
}

/// Permit only numeric seconds or the fixed RFC 9110 preferred date grammar.
fn safe_retry_after(value: &str) -> Option<String> {
    if value.len() > 32 {
        return None;
    }
    let value = value.trim();
    if delay_ms(value).is_some() || is_http_date(value) {
        Some(value.to_owned())
    } else {
        None
    }
}

/// Strict ASCII IMF-fixdate grammar, with bounded numeric calendar fields.
fn is_http_date(value: &str) -> bool {
    if value.len() != 29 || !value.is_ascii() {
        return false;
    }
    let number = |start, end, min, max| {
        let field = &value[start..end];
        field.bytes().all(|b| b.is_ascii_digit())
            && field.parse::<u32>().is_ok_and(|n| (min..=max).contains(&n))
    };
    matches!(
        &value[..3],
        "Mon" | "Tue" | "Wed" | "Thu" | "Fri" | "Sat" | "Sun"
    ) && &value[3..5] == ", "
        && number(5, 7, 1, 31)
        && &value[7..8] == " "
        && matches!(
            &value[8..11],
            "Jan"
                | "Feb"
                | "Mar"
                | "Apr"
                | "May"
                | "Jun"
                | "Jul"
                | "Aug"
                | "Sep"
                | "Oct"
                | "Nov"
                | "Dec"
        )
        && &value[11..12] == " "
        && number(12, 16, 1900, 9999)
        && &value[16..17] == " "
        && number(17, 19, 0, 23)
        && &value[19..20] == ":"
        && number(20, 22, 0, 59)
        && &value[22..23] == ":"
        && number(23, 25, 0, 59)
        && &value[25..] == " GMT"
}

#[cfg(test)]
mod tests;
