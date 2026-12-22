// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Retry (spec `05-errors.md` §retry): whether a failed attempt is retried
//! (eligibility, the attempt bound, the destructive veto, the charge of a
//! failed attempt) and the jitter stream each retry draws from. The backoff
//! arithmetic itself (the strategy ramps, full jitter and its derived
//! randomness) is pure and lives in [`nika_runtime_laws::retry`]: this
//! module decides, asks it how long, and waits on the clock until then or the
//! operator's Stop.

use std::time::Duration;

use nika_runtime_laws::retry::{delay_ms, rand_unit};
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask};
use nika_schema::types::OnError;

use crate::expr::Scope;
use crate::record::TaskErrorRecord;
use crate::task::FailedOutcome;

/// How often a backoff looks at the operator's Stop: a token holds no wake-up of its own.
const STOP_POLL: Duration = Duration::from_millis(50);

/// The jitter stream selector — fan-out iterations get DISTINCT
/// streams (anti-thundering-herd applies WITHIN a fan-out too ·
/// Brooker 2015: same-task iterations retrying the same upstream
/// must not synchronize) while staying replay-stable (the index
/// is part of the deterministic coordinates). Collision-free: task
/// ids are `snake_case` (checker law · CEL-safe) so `[` can never
/// appear in a real id — iteration `t[0]` can't collide with a task
/// NAMED `t[0]`.
pub(crate) fn jitter_key(task: &RawTask, scope: &Scope<'_>) -> String {
    match scope.index() {
        Some(i) => format!("{}[{i}]", task.id.value),
        None => task.id.value.clone(),
    }
}

/// `retry:` eligibility (spec 05 · transient-only unless `on_codes`).
///
/// `destructive` is the effect classifier's MCP arm (#1470 ·
/// [`destructive_mcp_target`]): a tool whose vendored manifest hint says
/// `destructiveHint` is NEVER transient — the failure may have landed the
/// effect, and a blind replay doubles it — so the transient door stays
/// shut for it. `on_codes:` is the author's explicit choice (the freeze
/// decision) and still fires; the `nika:fetch` twin of this law is the
/// dispatch veto (`retry_forbidden`), judged one seam earlier.
fn retry_eligible(task: &RawTask, error: &TaskErrorRecord, destructive: bool) -> bool {
    let Some(retry) = task.retry.as_ref() else {
        return false;
    };
    if retry.value.on_codes.is_empty() {
        error.transient && !destructive
    } else {
        retry.value.on_codes.iter().any(|c| c == &error.code)
    }
}

/// What a seat's limit makes of a retry's wait (#2458).
#[derive(Debug, PartialEq, Eq)]
enum LimitWait {
    /// No seat limit: the backoff as the strategy draws it.
    Plain,
    /// Wait at least this many milliseconds.
    AtLeast(u64),
    /// The limit lifts later than the longest wait the retry allows: no retry, for this reason.
    Beyond(String),
}

/// A seat failure on a limit the seat attributed (`details.access.limit`: `rate`, a rate limit,
/// or `quota`, a spent allowance) is never retried blind: the retry waits at least the declared
/// `backoff_ms` (full jitter never draws under it), and until the limit lifts when the seat
/// named when (`resets_at`, RFC 3339 in UTC). A limit that lifts later than `backoff_max_ms`
/// from now is not retried: the wait it needs is not one the retry allows. Every other failure
/// keeps its drawn backoff. `now_ms` is the clock seam's Unix time.
fn seat_limit_wait(
    error: &TaskErrorRecord,
    cfg: &nika_schema::types::RetryConfig,
    now_ms: i64,
) -> LimitWait {
    let Some(access) = (error.details.as_ref()).and_then(|details| details.get("access")) else {
        return LimitWait::Plain;
    };
    let kind = access.get("limit").and_then(serde_json::Value::as_str);
    if !matches!(kind, Some("rate" | "quota")) {
        return LimitWait::Plain;
    }
    let resets_at = access.get("resets_at").and_then(serde_json::Value::as_str);
    let Some((at, at_ms)) = resets_at.and_then(|at| utc_unix_ms(at).map(|ms| (at, ms))) else {
        return LimitWait::AtLeast(cfg.backoff_ms);
    };
    let wait = u64::try_from(at_ms.saturating_sub(now_ms)).unwrap_or(0);
    if wait > cfg.backoff_max_ms {
        return LimitWait::Beyond(format!(
            "not retried: the seat's limit lifts at {at}, later than the retry's longest wait \
             (backoff_max_ms {})",
            cfg.backoff_max_ms
        ));
    }
    LimitWait::AtLeast(cfg.backoff_ms.max(wait))
}

/// Unix milliseconds of an RFC 3339 instant in UTC as Nika writes a seat's reset
/// (`YYYY-MM-DDTHH:MM:SS`, an optional fraction, `Z`). `None` for any other form.
fn utc_unix_ms(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let (time, fraction) = time.split_once('.').unwrap_or((time, ""));
    let number = |part: &str, len: usize| -> Option<i64> {
        (part.len() == len && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let mut d = date.split('-');
    let (year, month, day) = (
        number(d.next()?, 4)?,
        number(d.next()?, 2)?,
        number(d.next()?, 2)?,
    );
    let mut t = time.split(':');
    let (hour, minute, second) = (
        number(t.next()?, 2)?,
        number(t.next()?, 2)?,
        number(t.next()?, 2)?,
    );
    if d.next().is_some()
        || t.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let millis = fraction
        .bytes()
        .chain(std::iter::repeat(b'0'))
        .take(3)
        .fold(0_i64, |ms, b| ms * 10 + i64::from(b - b'0'));
    // Days from the civil date (Howard Hinnant's algorithm), the epoch 1970-01-01.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1_000 + millis)
}

/// Does this task invoke an `mcp:<server>/<tool>` the catalog's vendored
/// manifest marks destructive? `false` for every other verb and target,
/// and for a tool with no vendored hint (no claim · never « safe »).
fn destructive_mcp_target(task: &RawTask) -> bool {
    let RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    let RawInvokeTarget::Tool(tool) = &invoke.target else {
        return false;
    };
    mcp_destructive_hint(&tool.value) == Some(true)
}

/// The catalog's vendored effect hint for one `mcp:<server>/<tool>`
/// reference (#1470): the server segment is looked up as a catalog id or
/// alias (a server the project named differently has no vendored hint —
/// no claim). `None` = unknown server, unknown tool, or a manifest that
/// annotated neither hint; the catalog's own rule is that absence never
/// reads as « safe », so `None` leaves today's law untouched.
pub(crate) fn mcp_destructive_hint(tool: &str) -> Option<bool> {
    let (server, name) = tool.strip_prefix("mcp:")?.split_once('/')?;
    let hints = nika_catalog::find_mcp_server(server)?
        .effect_hints
        .iter()
        .find(|h| h.tool == name)?;
    destructive_by_hints(hints.read_only, hints.destructive)
}

/// The MCP spec's reading of the two tool annotations: `readOnlyHint:
/// true` settles it (nothing to replay) · an explicit `destructiveHint`
/// speaks for itself · a tool declared NOT read-only with no destructive
/// hint is destructive by the spec's own default · neither annotated =
/// no claim.
pub(crate) fn destructive_by_hints(
    read_only: Option<bool>,
    destructive: Option<bool>,
) -> Option<bool> {
    match (read_only, destructive) {
        (Some(true), _) => Some(false),
        (_, Some(d)) => Some(d),
        (Some(false), None) => Some(true),
        (None, None) => None,
    }
}

/// `on_error.on_codes` filter (spec 05 · empty = applies to all).
/// `pub(crate)`: the ADR-099 pause rider consults it too (an authored
/// route for PROMPT-001 wins over the pause).
pub(crate) fn on_error_applies(on_error: &OnError, error: &TaskErrorRecord) -> bool {
    on_error.on_codes.is_empty() || on_error.on_codes.iter().any(|c| c.value == error.code)
}

impl<S, T, H, P, D, C> crate::Runtime<S, T, H, P, D, C>
where
    S: nika_kernel::process::ShellRunDyn + Sync,
    T: nika_kernel::tool_executor::ToolExecuteDyn,
    H: nika_kernel::http::HttpPostDyn + Send + Sync + 'static,
    P: nika_kernel::ai::provider::ProviderInferDyn + nika_kernel::ai::provider::ProviderMeta,
    D: nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn,
    C: nika_kernel::clock::ClockDyn + Sync,
{
    /// The attempt loop — `retry:` (transient-only · `on_codes` filter ·
    /// full-jitter backoff via the clock seam) racing the task's ONE
    /// `timeout:` budget (spec 03 · "including any retries and their
    /// backoff sleeps") · then `on_error:` (spec 05).
    /// One failed attempt's debit + retry decision (spec 05) — split out
    /// of `attempt_loop` for the 100-line fn ratchet · the retry it
    /// schedules (its delay, and the child run the failed attempt ran) when
    /// the policy admits one · else the error rides the `FailedOutcome`
    /// (BOXED · clippy `result_large_err` · unboxed at the one caller).
    // REASON: the retry decision reads the task + the dispatch + the
    // ledger + the spend fold + the attempt counters — the loop's own seam.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn failed_attempt_retry(
        &self,
        task: &RawTask,
        failed: crate::dispatch::FailedDispatch,
        ledger: &crate::ledger::RunLedger,
        failed_cost: &mut Option<f64>,
        failed_unpriced: &mut Option<nika_types::cost::UnpricedReason>,
        attempt: u32,
        max_attempts: u32,
        jitter_key: &str,
    ) -> Result<crate::task::RetryStamp, Box<FailedOutcome>> {
        // F-P6 · the binding evidence is lifted BEFORE the spend fold
        // consumes the dispatch (a divergence is never transient).
        let evidence = failed.evidence.clone();
        let access = failed.access.clone();
        let access_refused = failed.access_refused.clone();
        // the split of THIS attempt's burn, lifted with the rest.
        let usage = failed.usage.clone();
        // spec 14 law 8 · a failed child call's typed row, lifted before the
        // fold consumes the dispatch.
        let child = failed.child.clone();
        let retry_forbidden = failed.retry_forbidden;
        let operator_cancelled = failed.operator_cancelled;
        // Debits PER ATTEMPT — a retry storm is never invisible.
        let error = failed.debit_and_fold(ledger, failed_cost, failed_unpriced);
        // An effect replay veto wins over `on_codes`, after the attempt is debited.
        // A run a changed world stopped starts no attempt (spec 13 `world_changed`).
        let mut error = error;
        let delay = if retry_forbidden || operator_cancelled || self.world_stopped() {
            None
        } else {
            match self.retry_delay(task, &error, attempt, max_attempts, jitter_key) {
                Ok(delay) => delay,
                // A seat's limit that lifts past the longest wait the retry allows: the
                // failure stays final, and says why it was not retried (#2458).
                Err(beyond) => {
                    error.message.push_str("; ");
                    error.message.push_str(&beyond);
                    None
                }
            }
        };
        let Some(delay) = delay else {
            return Err(Box::new(
                FailedOutcome::new(error, *failed_cost, *failed_unpriced, evidence)
                    .with_operator_cancelled(operator_cancelled)
                    .with_access(access)
                    .with_access_refused(access_refused)
                    .with_usage(usage)
                    .with_child(child),
            ));
        };
        Ok(crate::task::RetryStamp {
            attempt,
            max_attempts,
            delay_ms: delay,
            child,
        })
    }

    /// The wait before a retry (spec 05): the whole delay, or until the operator's Stop reaches
    /// the run, whichever comes first (#2529). The attempt loop then reads the stop and withholds
    /// the attempt. The delay is polled first, so one that elapsed is never read as a stop, and a
    /// run nobody can stop waits it alone.
    pub(crate) async fn backoff(&self, delay: Duration) {
        if self.cancel.is_none() {
            return self.clock.sleep(delay).await;
        }
        let stopped = std::pin::pin!(async {
            while !self.stop_asked() {
                self.clock.sleep(STOP_POLL).await;
            }
        });
        let elapsed = std::pin::pin!(self.clock.sleep(delay));
        futures_util::future::select(elapsed, stopped).await;
    }

    /// The retry decision — `Ok(Some(delay_ms))` when attempts remain AND
    /// the policy admits the error (spec 05 · the config is present by
    /// construction past the gate) · `Ok(None)` = the failure is final ·
    /// `Err(why)` = final too: a seat's limit lifts past the longest wait
    /// the retry allows, which `why` says ([`seat_limit_wait`]).
    fn retry_delay(
        &self,
        task: &RawTask,
        error: &TaskErrorRecord,
        attempt: u32,
        max_attempts: u32,
        jitter_key: &str,
    ) -> Result<Option<u64>, String> {
        let eligible =
            attempt < max_attempts && retry_eligible(task, error, destructive_mcp_target(task));
        let Some(cfg) = task.retry.as_ref().filter(|_| eligible).map(|r| &r.value) else {
            return Ok(None);
        };
        let jittered = delay_ms(
            cfg,
            attempt,
            rand_unit(self.config.jitter_seed, jitter_key, attempt),
        );
        match seat_limit_wait(error, cfg, self.now_unix_ms()) {
            LimitWait::Plain => Ok(Some(jittered)),
            LimitWait::AtLeast(floor) => Ok(Some(jittered.max(floor))),
            LimitWait::Beyond(why) => Err(why),
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
#[allow(clippy::float_cmp)] // exact-sample determinism IS the assertion (pure fn · same inputs)
mod tests {
    use super::*;
    use nika_schema::types::{BackoffStrategy, RetryConfig};

    /// One parsed task under `probe:` (the retry law reads the raw task).
    fn task(body: &str) -> RawTask {
        let yaml = format!("nika: t\ntasks:\n  probe:\n{body}");
        let wf = nika_schema::parse(
            &yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        wf.tasks.into_iter().next().expect("one task").value
    }

    const MCP_INVOKE: &str =
        "    invoke:\n      tool: \"mcp:github/delete_repo\"\n      args: { name: x }\n";

    /// A seat task's failure record whose `details.access` is `access`.
    fn seat_failure(access: serde_json::Value) -> TaskErrorRecord {
        let mut details = serde_json::Map::new();
        details.insert("access".to_owned(), access);
        let mut error = TaskErrorRecord::new("NIKA-INFER-001", "the seat failed", true);
        error.details = Some(details);
        error
    }

    /// #2458 · a seat's rate limit or spent quota is never retried blind: the wait is at least
    /// `backoff_ms`, and until the limit lifts when the seat named when; a limit that lifts later
    /// than `backoff_max_ms` from now is not retried, and says why. Any other failure keeps the
    /// drawn backoff.
    #[test]
    fn a_seat_limit_waits_for_its_reset_or_is_not_retried() {
        let mut cfg = RetryConfig::new(2);
        cfg.backoff_ms = 3_000;
        cfg.backoff_max_ms = 60_000;
        let now = utc_unix_ms("2026-12-17T16:00:00Z").expect("an instant");
        let rate = |resets: Option<&str>| {
            let mut access = serde_json::json!({"class": "turn_failed", "category": "limit",
                "limit": "rate", "retry_offered": true});
            if let Some(at) = resets {
                access["resets_at"] = serde_json::json!(at);
            }
            seat_failure(access)
        };
        assert_eq!(
            seat_limit_wait(&rate(None), &cfg, now),
            LimitWait::AtLeast(3_000)
        );
        assert_eq!(
            seat_limit_wait(&rate(Some("2026-12-17T16:00:20.500Z")), &cfg, now),
            LimitWait::AtLeast(20_500)
        );
        assert_eq!(
            seat_limit_wait(&rate(Some("2026-12-17T16:00:01Z")), &cfg, now),
            LimitWait::AtLeast(3_000),
            "never under the declared backoff"
        );
        assert_eq!(
            seat_limit_wait(&rate(Some("2026-12-17T15:59:00Z")), &cfg, now),
            LimitWait::AtLeast(3_000),
            "a reset already past waits the backoff"
        );
        let LimitWait::Beyond(why) =
            seat_limit_wait(&rate(Some("2026-12-23T20:49:57Z")), &cfg, now)
        else {
            panic!("a week away is past the retry's longest wait");
        };
        assert_eq!(
            why,
            "not retried: the seat's limit lifts at 2026-12-23T20:49:57Z, later than the \
             retry's longest wait (backoff_max_ms 60000)"
        );
        let quota = seat_failure(serde_json::json!({"limit": "quota",
            "resets_at": "2026-12-17T16:00:30Z", "reset_zone": "UTC"}));
        assert_eq!(
            seat_limit_wait(&quota, &cfg, now),
            LimitWait::AtLeast(30_000)
        );
        // An unreadable reset waits the backoff; an unattributed limit and a failure with no
        // access details keep the drawn backoff.
        assert_eq!(
            seat_limit_wait(&rate(Some("Dec 17th 4 PM")), &cfg, now),
            LimitWait::AtLeast(3_000)
        );
        let unattributed = seat_failure(serde_json::json!({"limit": "unattributed"}));
        assert_eq!(seat_limit_wait(&unattributed, &cfg, now), LimitWait::Plain);
        let plain = TaskErrorRecord::new("NIKA-EXEC-001", "exit 1", true);
        assert_eq!(seat_limit_wait(&plain, &cfg, now), LimitWait::Plain);
    }

    /// The reset is read only in the form Nika writes it: RFC 3339, UTC, `Z`.
    #[test]
    fn a_utc_instant_reads_to_its_unix_milliseconds() {
        assert_eq!(utc_unix_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(utc_unix_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        assert_eq!(
            utc_unix_ms("2026-12-23T20:49:57.000Z"),
            Some(1_798_058_997_000)
        );
        assert_eq!(
            utc_unix_ms("2026-12-23T20:49:57.25Z"),
            Some(1_798_058_997_250)
        );
        for other in [
            "2026-12-23T20:49:57+01:00",
            "2026-12-23 20:49:57Z",
            "2026-13-01T00:00:00Z",
            "2026-12-23T24:00:00Z",
            "26-12-23T20:49:57Z",
            "",
        ] {
            assert_eq!(utc_unix_ms(other), None, "{other:?}");
        }
    }

    /// #1470 · the MCP spec's own defaults, spelled once: read-only wins,
    /// an explicit destructive hint speaks, not-read-only alone means
    /// destructive, and neither annotated makes no claim.
    #[test]
    fn hints_read_per_the_mcp_spec_defaults() {
        assert_eq!(destructive_by_hints(Some(true), None), Some(false));
        assert_eq!(destructive_by_hints(Some(true), Some(true)), Some(false));
        assert_eq!(destructive_by_hints(None, Some(true)), Some(true));
        assert_eq!(destructive_by_hints(Some(false), Some(false)), Some(false));
        assert_eq!(destructive_by_hints(Some(false), None), Some(true));
        assert_eq!(destructive_by_hints(None, None), None);
    }

    /// #1470 · a destructive tool is never transient: the plain `retry:`
    /// stays shut for it even on a transient failure, while `on_codes:`
    /// (the author's explicit choice) still fires — and a non-destructive
    /// target keeps today's transient law.
    #[test]
    fn a_destructive_mcp_tool_is_never_transient_but_on_codes_stays_explicit() {
        let transient = TaskErrorRecord::new("NIKA-MCP-002", "server went away", true);
        let plain = task(&format!("    retry: {{ max_attempts: 3 }}\n{MCP_INVOKE}"));
        assert!(retry_eligible(&plain, &transient, false));
        assert!(!retry_eligible(&plain, &transient, true));
        let explicit = task(&format!(
            "    retry: {{ max_attempts: 3, on_codes: [NIKA-MCP-002] }}\n{MCP_INVOKE}"
        ));
        assert!(retry_eligible(&explicit, &transient, true));
        let terminal = TaskErrorRecord::new("NIKA-MCP-003", "tool refused", false);
        assert!(!retry_eligible(&plain, &terminal, false));
    }

    /// The catalog lookup makes NO claim where it has no vendored hint: an
    /// unknown server, a malformed reference, a non-MCP tool, and a known
    /// server whose manifest is not vendored yet all read `None` — never a
    /// « safe » that widens the retry door.
    #[test]
    fn the_catalog_lookup_claims_nothing_without_a_vendored_hint() {
        assert_eq!(mcp_destructive_hint("mcp:no-such-server-xyz/delete"), None);
        assert_eq!(mcp_destructive_hint("mcp:github"), None);
        assert_eq!(mcp_destructive_hint("nika:fetch"), None);
        let known = nika_catalog::all_mcp_servers()
            .iter()
            .find(|s| s.effect_hints.is_empty())
            .expect("a catalog server without vendored hints");
        assert_eq!(
            mcp_destructive_hint(&format!("mcp:{}/anything", known.id)),
            None
        );
        // The raw-task arm follows the lookup: no hint → not destructive.
        assert!(!destructive_mcp_target(&task(MCP_INVOKE)));
        assert!(!destructive_mcp_target(&task(
            "    invoke:\n      tool: \"nika:fetch\"\n      args: { url: \"https://api.example.com\", method: POST }\n"
        )));
    }

    fn cfg(strategy: BackoffStrategy, jitter: bool) -> RetryConfig {
        let mut c = RetryConfig::new(5);
        c.backoff_ms = 1_000;
        c.backoff_max_ms = 60_000;
        c.backoff_strategy = strategy;
        c.jitter = jitter;
        c
    }

    #[test]
    fn ramps_match_the_spec_table() {
        // Spec 05 §backoff strategies · 1s base · no jitter.
        let fixed = cfg(BackoffStrategy::Fixed, false);
        assert_eq!(delay_ms(&fixed, 1, 0.0), 1_000);
        assert_eq!(delay_ms(&fixed, 4, 0.0), 1_000);

        let linear = cfg(BackoffStrategy::Linear, false);
        assert_eq!(delay_ms(&linear, 1, 0.0), 1_000);
        assert_eq!(delay_ms(&linear, 3, 0.0), 3_000);

        let exp = cfg(BackoffStrategy::Exponential, false);
        assert_eq!(delay_ms(&exp, 1, 0.0), 1_000);
        assert_eq!(delay_ms(&exp, 2, 0.0), 2_000);
        assert_eq!(delay_ms(&exp, 4, 0.0), 8_000);
    }

    #[test]
    fn cap_saturates_every_ramp() {
        // Bender et al. 2019 · the cap is load-bearing. MID-RANGE attempt
        // (not just the extreme) so a `min`→`max` mutant dies.
        let mut exp = cfg(BackoffStrategy::Exponential, false);
        exp.backoff_max_ms = 5_000;
        assert_eq!(delay_ms(&exp, 4, 0.0), 5_000, "8s ramp capped at 5s");
        assert_eq!(
            delay_ms(&exp, 80, 0.0),
            5_000,
            "2^79 saturates · no overflow"
        );
        let mut linear = cfg(BackoffStrategy::Linear, false);
        linear.backoff_max_ms = 2_500;
        assert_eq!(delay_ms(&linear, 3, 0.0), 2_500);
    }

    #[test]
    fn full_jitter_spans_zero_to_capped() {
        // Brooker 2015 · full jitter = uniform [0, capped).
        let exp = cfg(BackoffStrategy::Exponential, true);
        assert_eq!(delay_ms(&exp, 2, 0.0), 0, "rand 0 → floor");
        assert_eq!(delay_ms(&exp, 2, 0.5), 1_000, "rand .5 → half of 2s");
        assert!(delay_ms(&exp, 2, 0.999) < 2_000, "stays under the ramp");
    }

    #[test]
    fn zero_base_means_no_delay_and_inputs_clamp() {
        let mut c = cfg(BackoffStrategy::Exponential, true);
        c.backoff_ms = 0;
        assert_eq!(delay_ms(&c, 3, 0.7), 0);
        let exp = cfg(BackoffStrategy::Exponential, false);
        assert_eq!(delay_ms(&exp, 0, 0.0), 1_000, "attempt 0 treated as 1");
        let jittered = cfg(BackoffStrategy::Fixed, true);
        assert_eq!(delay_ms(&jittered, 1, 7.5), 1_000, "rand clamps to 1");
    }

    #[test]
    fn rand_unit_is_deterministic_and_stream_separated() {
        // Same coordinates → same sample, forever (replay law).
        assert_eq!(rand_unit(42, "probe", 1), rand_unit(42, "probe", 1));
        // Different task / attempt / seed → different streams.
        assert_ne!(rand_unit(42, "probe", 1), rand_unit(42, "probe", 2));
        assert_ne!(rand_unit(42, "probe", 1), rand_unit(42, "think", 1));
        assert_ne!(rand_unit(42, "probe", 1), rand_unit(43, "probe", 1));
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 512,
            ..proptest::test_runner::Config::default()
        })]

        /// The delay never exceeds the cap — any strategy · any attempt ·
        /// any sample (the saturation law).
        #[test]
        fn prop_delay_never_exceeds_cap(
            base in 0_u64..10_000,
            cap in 0_u64..100_000,
            attempt in 0_u32..200,
            r in 0.0_f64..1.0,
            strategy_pick in 0_u8..3,
            jitter in proptest::bool::ANY,
        ) {
            let mut c = RetryConfig::new(3);
            c.backoff_ms = base;
            c.backoff_max_ms = cap;
            c.backoff_strategy = match strategy_pick {
                0 => BackoffStrategy::Fixed,
                1 => BackoffStrategy::Linear,
                _ => BackoffStrategy::Exponential,
            };
            c.jitter = jitter;
            proptest::prop_assert!(delay_ms(&c, attempt, r) <= cap.max(base));
            // Tight law: with the cap honored the delay is ≤ cap whenever
            // cap bounds the ramp (base ≤ cap covers the spec defaults).
            if base <= cap {
                proptest::prop_assert!(delay_ms(&c, attempt, r) <= cap);
            }
        }

        /// rand_unit stays in [0, 1) for every coordinate.
        #[test]
        fn prop_rand_unit_in_range(seed in proptest::num::u64::ANY, attempt in 0_u32..1000) {
            let u = rand_unit(seed, "any-task", attempt);
            proptest::prop_assert!((0.0..1.0).contains(&u));
        }
    }
}
