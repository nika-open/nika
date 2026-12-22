// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a route's session offers, read without a prompt.
//!
//! A run learns what its session offers on the way to its prompt and says so
//! only when it refuses. This module opens the session a run would open (the
//! registry adapter, its identity judged at `initialize`, the one-shot
//! completion profile proven for an `infer:` lane), selects the model the
//! caller names, for that session only, so the options that depend on the
//! model are the ones that model has, and reads three offers from the
//! complete configuration the session answered: the models it lists, the
//! values of its one reasoning option and the service tiers its measured
//! speed option carries. Then the session ends.
//!
//! Nothing else is set: no effort, no tier, no mode. This path holds no
//! `session/prompt`, so an offer costs the route no turn.
//!
//! An offer is one session's answer at one time. It grants nothing: a run
//! selects, reads back and refuses on its own session exactly as before,
//! whatever an offer said a moment earlier.

use std::time::Duration;

use nika_kernel::ai::harness::HarnessError;
use nika_kernel::ai::text as received;
use nika_types::access::ServiceTier;

use crate::authoring::acp::Completion;

/// How many values of one list an offer keeps ([`SessionOffer::models`],
/// [`EffortOffer::Offered::values`]). A session that lists more has the rest
/// counted, never carried.
pub const MAX_OFFERED_VALUES: usize = 64;

/// How long one kept value may be, in bytes. A longer one is counted as
/// omitted: a model or effort id is a short token, never a text. It is also
/// the longest [`token`] a reader carries.
pub const MAX_OFFERED_VALUE_BYTES: usize = 160;

/// The longest reason a reader shows ([`public_reason`]), in bytes.
pub const MAX_REASON_BYTES: usize = 240;

/// The session shape an offer is read on: the two shapes a workflow's tasks
/// run in on a harness route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum OfferProfile {
    /// The route's audited one-shot completion profile, which an `infer:`
    /// task runs under ([`crate::meet_acp_one_shot`]).
    Completion,
    /// The route's agent session, which an `agent:` task runs in.
    Agent,
}

impl OfferProfile {
    /// The `snake_case` wire form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::Agent => "agent",
        }
    }
}

/// What the session answered about the model the caller named.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelOffer {
    /// No model was named (`default`, or none): nothing was selected and the
    /// session's own model stands.
    SessionDefault {
        /// The model the session states it serves, when it states one.
        current: Option<String>,
    },
    /// The session lists the model, took the selection and reads it back.
    Confirmed {
        /// The model's native id, as the session reads it back.
        native: String,
    },
    /// Only the session's legacy model list names the model. A selection
    /// through that list answers no configuration, so nothing that depends
    /// on the model can be read and nothing was selected.
    LegacyList {
        /// The model's native id in the legacy list.
        native: String,
    },
    /// The session lists no such model. Nothing was selected.
    NotOffered,
    /// The session lists the model and answered the selection with another
    /// model, or with none.
    NotConfirmed {
        /// The model the session reported after the selection.
        reported: Option<String>,
    },
}

impl ModelOffer {
    /// Whether the configuration read after this answer describes the model
    /// the caller named (or the session's own, when none was named).
    #[must_use]
    pub const fn holds(&self) -> bool {
        matches!(self, Self::SessionDefault { .. } | Self::Confirmed { .. })
    }
}

/// The reasoning efforts the session lists for the model.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EffortOffer {
    /// The session's one reasoning option.
    Offered {
        /// The option's own id (codex-acp: `reasoning_effort`).
        option: String,
        /// Its values, verbatim, in advertised order, at most
        /// [`MAX_OFFERED_VALUES`]. A run accepts exactly these on
        /// `run.reasoning.effort`.
        values: Vec<String>,
        /// How many listed values were left out of `values`.
        omitted: usize,
        /// The value the session holds now: what a run that names no effort
        /// would keep on a session like this one.
        current: Option<String>,
    },
    /// The session lists no reasoning option for the model.
    NotOffered,
    /// The efforts were not read, and why: the model does not hold, two
    /// reasoning options are ambiguous, or the option is not a select.
    Unobserved {
        /// The reason, in the client's words.
        reason: String,
    },
}

/// The service tiers the session's measured speed option carries for the model.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ServiceTierOffer {
    /// The measured option is listed for the model.
    Offered {
        /// The option's own id (codex-acp: `fast-mode`).
        option: String,
        /// The language's words whose native value the option lists.
        tiers: Vec<ServiceTier>,
        /// The word the session holds now, when its native value is one of
        /// the two measured ones.
        current: Option<ServiceTier>,
    },
    /// The adapter and its release are measured and the session does not
    /// list the option for the model.
    NotOffered,
    /// The tiers were not read, and why: the model does not hold, no speed
    /// control is measured for this adapter or this release, or the option
    /// is advertised in another form.
    Unobserved {
        /// The reason, in the client's words.
        reason: String,
    },
}

/// What one session offered, read without a prompt (see the module doc).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionOffer {
    /// The adapter's own name on `initialize` (`agentInfo.name`).
    pub agent_name: Option<String>,
    /// The adapter's own release on `initialize` (`agentInfo.version`).
    pub agent_version: Option<String>,
    /// The model values the session lists, verbatim, in advertised order: its
    /// model option's choices, then its legacy list's ids, at most
    /// [`MAX_OFFERED_VALUES`].
    pub models: Vec<String>,
    /// How many listed models were left out of `models`.
    pub models_omitted: usize,
    /// The answer about the model the caller named.
    pub model: ModelOffer,
    /// The reasoning efforts listed for that model.
    pub effort: EffortOffer,
    /// The service tiers listed for that model.
    pub service_tier: ServiceTierOffer,
}

impl SessionOffer {
    /// Construct (INV-019): the three answers, with no adapter identity and
    /// no model list until [`Self::with_agent`] and [`Self::with_models`].
    #[must_use]
    pub const fn new(
        model: ModelOffer,
        effort: EffortOffer,
        service_tier: ServiceTierOffer,
    ) -> Self {
        Self {
            agent_name: None,
            agent_version: None,
            models: Vec::new(),
            models_omitted: 0,
            model,
            effort,
            service_tier,
        }
    }

    /// Record the adapter's own name and release.
    #[must_use]
    pub fn with_agent(mut self, name: Option<String>, version: Option<String>) -> Self {
        self.agent_name = name;
        self.agent_version = version;
        self
    }

    /// Record the models the session lists, bounded like every offered list.
    #[must_use]
    pub fn with_models(mut self, listed: Vec<String>) -> Self {
        let (models, omitted) = bounded(listed);
        self.models = models;
        self.models_omitted = omitted;
        self
    }
}

/// Keep at most [`MAX_OFFERED_VALUES`] values of at most
/// [`MAX_OFFERED_VALUE_BYTES`] bytes each, in order, and count the rest.
#[must_use]
pub fn bounded(listed: Vec<String>) -> (Vec<String>, usize) {
    let total = listed.len();
    let kept: Vec<String> = listed
        .into_iter()
        .filter(|value| !value.is_empty() && value.len() <= MAX_OFFERED_VALUE_BYTES)
        .take(MAX_OFFERED_VALUES)
        .collect();
    let omitted = total - kept.len();
    (kept, omitted)
}

/// A value an adapter listed (a model id, an effort, an option id, an
/// adapter name or release), carried only as a short graphic-ASCII token:
/// not empty, at most [`MAX_OFFERED_VALUE_BYTES`] bytes, no space, no
/// control and no character outside ASCII. Anything else is `None`, never
/// a text the adapter wrote. `nika serve` and `nika doctor --seats` both
/// carry an offer through this one judgment.
#[must_use]
pub fn token(value: &str) -> Option<String> {
    (!value.is_empty()
        && value.len() <= MAX_OFFERED_VALUE_BYTES
        && value.bytes().all(|byte| byte.is_ascii_graphic()))
    .then(|| value.to_owned())
}

/// The [`token`]s of `values`, in order, and how many were not carried on
/// top of the `already` the reading left out.
#[must_use]
pub fn tokens(values: &[String], already: usize) -> (Vec<String>, usize) {
    let kept: Vec<String> = values.iter().filter_map(|value| token(value)).collect();
    let omitted = already + (values.len() - kept.len());
    (kept, omitted)
}

/// A reason as a reader may see it: the engine's sentence without any path
/// in it, at most [`MAX_REASON_BYTES`] bytes. A harness names commands and
/// directories between quotes, so a word that is a path once its opening
/// quote or bracket is set aside is dropped, as is a bare one. The words
/// are joined by single spaces, so no line break or tab survives. Each other
/// control character (DEL, C1: a CSI) and each invisible one (a direction
/// override, a zero-width character, a tag) becomes U+FFFD, through the
/// kernel's one fold for received words ([`received::shown`]): JSON escapes
/// only C0, so a document that carries the reason, and a terminal that
/// prints it, receive none of them raw. The cut never splits a character.
#[must_use]
pub fn public_reason(raw: &str) -> String {
    let mut out = String::new();
    for word in raw.split_whitespace() {
        let bare = word.trim_start_matches(['`', '"', '\'', '(', '[', '<']);
        if bare.starts_with('/')
            || bare.starts_with("~/")
            || bare.starts_with("./")
            || bare.starts_with("../")
            || bare.contains(":\\")
        {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&received::shown(word));
        if out.len() >= MAX_REASON_BYTES {
            cut_on_char_boundary(&mut out, MAX_REASON_BYTES);
            break;
        }
    }
    out
}

/// Cut `text` to at most `max` bytes on a character boundary: a character the bound would
/// split is dropped whole, never halved. Shorter text is left as it is.
pub fn cut_on_char_boundary(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// Read what the route `seat` offers under `profile` for `model`, on a fresh
/// session that receives no prompt and is ended before this returns.
///
/// `seat` is a registry id (`codex`, `claude-code`); `model` is the model as
/// a workflow names it (`provider/name`), `None` or `default` for the
/// session's own. `timeout` bounds the whole reading, the adapter's start
/// included; when it passes, the session and its process group are ended.
///
/// # Errors
///
/// What a run on the same route meets before its prompt: the adapter cannot
/// be started, ends before it answers or is outside its pin
/// ([`HarnessError::Unavailable`]), its identity or the completion profile is
/// refused, or the session dies or does not answer in time, whichever step
/// was slow ([`HarnessError::Session`]). A model, an effort or a tier the
/// session does not list is never an error here: it is the answer
/// ([`ModelOffer`], [`EffortOffer`], [`ServiceTierOffer`]).
pub async fn session_offer(
    seat: &str,
    profile: OfferProfile,
    model: Option<&str>,
    timeout: Duration,
) -> Result<SessionOffer, HarnessError> {
    let harness = crate::seat_from_id(seat)
        .map_err(|reason| HarnessError::Unavailable { reason })?
        .ok_or_else(|| HarnessError::Unavailable {
            reason: format!("no registry row builds the `{seat}` ACP adapter"),
        })?;
    let harness = match profile {
        OfferProfile::Completion => harness.for_completion(Completion::Infer)?,
        OfferProfile::Agent => harness,
    };
    harness.offer(model, timeout).await
}

/// How long the reading of one session's offer may take, the adapter's start included: the
/// probe deadline, 30 seconds unless the machine sets `NIKA_HARNESS_PROBE_SECS` (#2486). The
/// callers of [`session_offer`] pass it as their `timeout`, so that one variable governs every
/// step before a prompt.
#[must_use]
pub fn reading_deadline() -> Duration {
    crate::probe::deadline()
}

/// The failure of a reading whose deadline passed. The adapter started and did not answer in
/// time: whichever step was slow (its `--version`, its profile listings, `initialize`, the
/// offer), it is unknown and transient like every probe past its deadline (#2486). The variable
/// that sets the wait is named when the wait is the one it sets.
pub(crate) fn unreported(adapter: &str, timeout: Duration) -> HarnessError {
    let remedy = if timeout == reading_deadline() {
        format!("; {}", crate::probe::DEADLINE_REMEDY)
    } else {
        String::new()
    };
    HarnessError::Session {
        reason: format!(
            "adapter `{adapter}`: the session did not report its offer in {}s; it was \
             ended{remedy}",
            timeout.as_secs_f32()
        ),
    }
}

/// How a reading that had a deadline ends. `outcome` is what the reading
/// returned, or `None` when its deadline fired first; `late` says the deadline
/// had passed when it returned.
///
/// The transport's idle bound arms on the reading's own allowance, a little
/// after the deadline. A late poll can observe that bound first, so an error
/// returned at or after the deadline ends as the deadline: which timer was
/// seen is the scheduler's choice, never the adapter's. An offer that was read
/// is kept, and an error returned in time is the adapter's own answer.
pub(crate) fn settle_reading(
    outcome: Option<Result<SessionOffer, HarnessError>>,
    late: bool,
    deadline_passed: impl FnOnce() -> HarnessError,
) -> Result<SessionOffer, HarnessError> {
    match outcome {
        Some(Ok(offer)) => Ok(offer),
        Some(Err(error)) if !late => Err(error),
        Some(Err(_)) | None => Err(deadline_passed()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_kept_in_order_up_to_the_bound_and_the_rest_is_counted() {
        let listed: Vec<String> = (0..MAX_OFFERED_VALUES + 3)
            .map(|n| format!("model-{n}"))
            .collect();
        let (kept, omitted) = bounded(listed);
        assert_eq!(kept.len(), MAX_OFFERED_VALUES);
        assert_eq!(kept.first().map(String::as_str), Some("model-0"));
        assert_eq!(kept.last().map(String::as_str), Some("model-63"));
        assert_eq!(omitted, 3);
    }

    #[test]
    fn an_empty_or_over_long_value_is_counted_and_never_carried() {
        let long = "m".repeat(MAX_OFFERED_VALUE_BYTES + 1);
        let exact = "m".repeat(MAX_OFFERED_VALUE_BYTES);
        let (kept, omitted) = bounded(vec![
            "gpt-5.5".to_owned(),
            String::new(),
            long,
            exact.clone(),
        ]);
        assert_eq!(kept, vec!["gpt-5.5".to_owned(), exact]);
        assert_eq!(omitted, 2);
    }

    #[test]
    fn a_token_is_short_graphic_ascii_and_nothing_else() {
        assert_eq!(
            token("gpt-6-astra[high]").as_deref(),
            Some("gpt-6-astra[high]")
        );
        assert_eq!(token(""), None);
        assert_eq!(token("two words"), None);
        assert_eq!(token("modèle"), None);
        for control in ['\u{1b}', '\u{7f}', '\u{9b}', '\u{202e}', '\u{200b}'] {
            assert_eq!(token(&format!("gpt{control}x")), None, "{control:?}");
        }
        let exact = "m".repeat(MAX_OFFERED_VALUE_BYTES);
        assert_eq!(token(&exact), Some(exact.clone()));
        assert_eq!(token(&format!("{exact}m")), None);
        assert_eq!(
            tokens(&["low".to_owned(), "a b".to_owned(), "high".to_owned()], 2),
            (vec!["low".to_owned(), "high".to_owned()], 3)
        );
    }

    #[test]
    fn a_public_reason_drops_paths_and_line_breaks_and_stops_at_its_bound() {
        assert_eq!(
            public_reason("cannot spawn `/opt/x/codex-acp`:\n  no such (~/file) here"),
            "cannot spawn no such here"
        );
        assert_eq!(public_reason("at C:\\Users\\x now"), "at now");
        let long = public_reason(&"word ".repeat(200));
        assert!(long.len() <= MAX_REASON_BYTES, "{}", long.len());
    }

    #[test]
    fn a_public_reason_never_cuts_inside_a_character() {
        // 239 ASCII bytes, then a three-byte character across the bound: the
        // cut drops it whole.
        let raw = format!("{}€ tail", "a".repeat(MAX_REASON_BYTES - 1));
        let reason = public_reason(&raw);
        assert_eq!(reason, "a".repeat(MAX_REASON_BYTES - 1));
        let wide = "€".repeat(4 * MAX_REASON_BYTES);
        let reason = public_reason(&wide);
        assert!(reason.len() <= MAX_REASON_BYTES, "{}", reason.len());
        assert!(reason.chars().all(|c| c == '€'));
    }

    #[test]
    fn a_public_reason_carries_no_control_or_invisible_character_raw() {
        // A CSI (U+009B), DEL, a right-to-left override and a zero-width
        // space, as an adapter's own error text may hold them.
        let reason = public_reason("seat\u{9b}2J failed\u{7f} at \u{202e}evil\u{200b}x now");
        assert_eq!(
            reason,
            "seat\u{fffd}2J failed\u{fffd} at \u{fffd}evil\u{fffd}x now"
        );
        // The fold is the one `nika doctor --seats` applies after, so the two
        // readings say the same words.
        assert_eq!(received::shown(&reason), reason);
        // Each replacement is wider than what it replaces, and the bound still
        // holds on a character boundary.
        let wide = public_reason(&"\u{7f}".repeat(4 * MAX_REASON_BYTES));
        assert!(wide.len() <= MAX_REASON_BYTES, "{}", wide.len());
        assert!(wide.chars().all(|c| c == '\u{fffd}'));
        assert_eq!(wide.len() % '\u{fffd}'.len_utf8(), 0);
    }

    #[test]
    fn only_a_default_or_a_confirmed_model_holds_for_what_is_read_after() {
        assert!(ModelOffer::SessionDefault { current: None }.holds());
        assert!(
            ModelOffer::Confirmed {
                native: "gpt-5.5".to_owned()
            }
            .holds()
        );
        assert!(!ModelOffer::NotOffered.holds());
        assert!(!ModelOffer::NotConfirmed { reported: None }.holds());
        assert!(
            !ModelOffer::LegacyList {
                native: "gpt-5.5".to_owned()
            }
            .holds()
        );
    }

    fn deadline_passed() -> HarnessError {
        HarnessError::Session {
            reason: "the session did not report its offer in 30s; it was ended".to_owned(),
        }
    }

    /// What the transport reports when the agent stays silent for its idle bound.
    fn idle_bound() -> HarnessError {
        HarnessError::Session {
            reason: "transport: the agent sent nothing for 30s (idle deadline)".to_owned(),
        }
    }

    fn an_offer() -> SessionOffer {
        SessionOffer::new(
            ModelOffer::SessionDefault { current: None },
            EffortOffer::Unobserved {
                reason: "not read".to_owned(),
            },
            ServiceTierOffer::Unobserved {
                reason: "not read".to_owned(),
            },
        )
    }

    #[test]
    fn a_reading_that_fails_at_or_after_its_deadline_ends_as_the_deadline() {
        // A late poll saw the transport's idle bound before the reading's own deadline (a CI
        // run did on 2026-11-10). A silent adapter reads the same whichever timer was seen.
        let settled = settle_reading(Some(Err(idle_bound())), true, deadline_passed);
        assert!(
            matches!(
                &settled,
                Err(HarnessError::Session { reason })
                    if reason == "the session did not report its offer in 30s; it was ended"
            ),
            "{settled:?}"
        );
    }

    #[test]
    fn a_reading_that_fails_before_its_deadline_keeps_its_own_error() {
        let settled = settle_reading(Some(Err(idle_bound())), false, deadline_passed);
        assert!(
            matches!(
                &settled,
                Err(HarnessError::Session { reason })
                    if reason == "transport: the agent sent nothing for 30s (idle deadline)"
            ),
            "{settled:?}"
        );
    }

    /// #2486 · past the reading's deadline an adapter is slow, not absent: transient. The remedy
    /// is named on the wait it governs, and a wait below one second is never printed as `0s`.
    #[test]
    fn a_reading_past_its_deadline_is_transient_and_names_the_wait_it_had() {
        let wait = reading_deadline();
        let words = format!(
            "adapter `codex`: the session did not report its offer in {}s; it was ended; \
             `NIKA_HARNESS_PROBE_SECS` sets this wait, up to 600 seconds",
            wait.as_secs()
        );
        let slow = unreported("codex", wait);
        assert!(slow.is_transient(), "{slow:?}");
        assert!(
            matches!(&slow, HarnessError::Session { reason } if *reason == words),
            "{slow:?}"
        );
        let short = unreported("codex", Duration::from_millis(600));
        assert!(
            matches!(&short, HarnessError::Session { reason } if reason
                == "adapter `codex`: the session did not report its offer in 0.6s; it was ended"),
            "{short:?}"
        );
    }

    #[test]
    fn a_reading_that_never_returned_ends_as_the_deadline() {
        let settled = settle_reading(None, true, deadline_passed);
        assert!(
            matches!(
                &settled,
                Err(HarnessError::Session { reason })
                    if reason == "the session did not report its offer in 30s; it was ended"
            ),
            "{settled:?}"
        );
    }

    #[test]
    fn an_offer_that_was_read_is_kept_however_late_its_poll() {
        for late in [false, true] {
            let settled = settle_reading(Some(Ok(an_offer())), late, deadline_passed);
            assert_eq!(settled.ok(), Some(an_offer()), "late: {late}");
        }
    }
}
