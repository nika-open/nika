// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Network builtins (2) — fetch · notify (stdlib §Network).
//!
//! Both compose the injected kernel http seam — SSRF defense lives in the
//! L1 http effect (3-layer · s5), this layer never re-implements it.
//!
//! `nika:fetch` is web-CONTENT acquisition: the kernel http GET/POST,
//! then the `mode:` extraction (`nika-extract`) — `mode: jq`
//! composes THIS crate's one jq engine (`data::jq`), never a second one.

pub(crate) mod body;
mod challenge;
mod notify;
mod response;

pub(crate) use response::{masked, masked_value};

pub(crate) use challenge::names_a_challenge;

use bytes::Bytes;
use nika_cap::JqClock;
use nika_extract::{ExtractMode, ExtractOptions, web_link};
use nika_kernel::io::clock::ClockDyn;
use nika_kernel::io::fs::{FsMetaDyn, FsReadDyn};
use nika_kernel::io::http::{
    HttpError, HttpGetDyn, HttpMethod, HttpPostDyn, HttpRequest, RequestSecrets,
};

use nika_kernel::runtime::tool_executor::RequestFailure;

use crate::permits::FsBoundary;
use crate::{Args, BuiltinFailure, BuiltinOutcome, opt_str, req_str};

/// A connection argument the run cannot use (stdlib §`nika:fetch` · the arguments · ADR-157).
const FETCH_CONNECTION: &str = "NIKA-BUILTIN-FETCH-002";

/// The URL a connection fetch calls (ADR-157 · stdlib §fetch · Connections): its rendered
/// `path` resolved under the connection's base URL by the four steps the check applies
/// ([`nika_vocab::project::resolve_under`]), the headers the transport keeps refused again (a
/// template may have rendered one), and a call the run bound no connection for refused, never
/// guessed. `None` for a fetch that names no connection.
fn connection_url(
    args: &Args,
    connection: Option<&nika_kernel::http::CallConnection>,
) -> Result<Option<String>, BuiltinFailure> {
    if !args.contains_key("connection") {
        return Ok(None);
    }
    let Some(connection) = connection else {
        return Err(BuiltinFailure::new(
            FETCH_CONNECTION,
            "`connection:` names a connection this run did not bind · the run binds the \
             connections its project file declares",
        ));
    };
    if args.contains_key("url") || args.contains_key("traverse") {
        return Err(BuiltinFailure::new(
            FETCH_CONNECTION,
            "`connection:` takes a path, never a url, and does not crawl",
        ));
    }
    let path = req_str(args, "path", FETCH_CONNECTION)?;
    let base = url::Url::parse(connection.base_url()).map_err(|_| {
        BuiltinFailure::new(FETCH_CONNECTION, "the connection's base URL does not parse")
    })?;
    let resolved = nika_vocab::project::resolve_under(&base, path).map_err(|why| {
        BuiltinFailure::new(
            crate::permits::SEC_LEAVES,
            format!(
                "`path: {path}` — {why} · a credential is sent only to its connection's origin"
            ),
        )
    })?;
    kept_headers(args, connection)?;
    Ok(Some(resolved.to_string()))
}

/// SEC-018 at run: an author header the transport keeps ([`nika_vocab::project::is_kept_header`]),
/// the connection's presentation header, or a header the connection's operator already sets
/// (names compared in any case, `_` read as `-`): an author never overrides any of them.
fn kept_headers(
    args: &Args,
    connection: &nika_kernel::http::CallConnection,
) -> Result<(), BuiltinFailure> {
    let same = |a: &str, b: &str| {
        a.replace('_', "-")
            .eq_ignore_ascii_case(&b.replace('_', "-"))
    };
    let presented = connection.credential().header();
    let Some(headers) = args.get("headers").and_then(serde_json::Value::as_object) else {
        return Ok(());
    };
    for name in headers.keys() {
        let why = if nika_vocab::project::is_kept_header(name) || same(name, presented) {
            "is set by the transport on a connection request"
        } else if connection
            .headers()
            .keys()
            .any(|operator| same(name, operator))
        {
            "is set by the connection's operator · an author header never overrides it"
        } else {
            continue;
        };
        return Err(BuiltinFailure::new(
            crate::permits::SEC_KEPT_HEADER,
            format!("`headers.{name}` {why}"),
        ));
    }
    Ok(())
}

/// A host a security refusal names: « another origin, `host` », or « another origin » alone
/// when the transport withheld it (it held one of the run's secrets).
fn other_origin(host: &str) -> String {
    if host.is_empty() {
        "another origin".to_owned()
    } else {
        format!("another origin, `{host}`")
    }
}

/// The connection on the request: the credential the transport attaches per hop to its origin,
/// and the connection's literal headers, which the operator scoped and no author header
/// overrides: an author header of the same name, in any case and with `_` read as `-`, was
/// refused above (`NIKA-SEC-018`), and is dropped here too should one remain.
fn bind_connection(request: &mut HttpRequest, connection: &nika_kernel::http::CallConnection) {
    request.credential = Some(connection.credential().clone());
    let same = |a: &str, b: &str| {
        a.replace('_', "-")
            .eq_ignore_ascii_case(&b.replace('_', "-"))
    };
    for (name, value) in connection.headers() {
        request.headers.retain(|author, _| !same(author, name));
        request.headers.insert(name.clone(), value.clone());
    }
}

/// Map the net security-boundary errors to their spec-plane codes, shared by `fetch` + `notify`
/// (one definition · no drift between the surfaces): a declared `permits.net.http` escape and a
/// redirect that would resend a secret → `NIKA-SEC-004`, the always-on SSRF floor
/// (loopback/private/link-local/metadata) → `NIKA-SEC-005`, a connection's request off its origin
/// → `NIKA-SEC-017`, and a header the transport keeps on a connection request → `NIKA-SEC-018`.
/// All are `security_error` · non-transient · never fed back to an `agent:` model (a boundary is
/// not negotiation material). `None` for transport-plane errors — the caller maps those per its
/// own retry contract.
pub(crate) fn net_security_failure(e: &HttpError) -> Option<BuiltinFailure> {
    match e {
        HttpError::HostNotAllowed { host } => Some(BuiltinFailure::new(
            crate::permits::SEC_DENIED,
            format!("`{host}` resolves outside the declared net.http boundary"),
        )),
        HttpError::SsrfBlocked { url } => Some(BuiltinFailure::new(
            crate::permits::SEC_SSRF,
            match e.blocked_scheme() {
                Some(scheme) => format!(
                    "SSRF blocked · `{url}` is not an address this tool requests: its scheme is \
                     `{scheme}`, not `http` or `https`"
                ),
                None => {
                    format!("SSRF blocked · `{url}` resolves to a loopback/private/metadata target")
                }
            },
        )),
        HttpError::ConnectionLeftOrigin { host } => Some(BuiltinFailure::new(
            crate::permits::SEC_LEAVES,
            format!(
                "the connection's request would reach {} · refused before any contact; a \
                 credential is sent only to its connection's origin",
                other_origin(host)
            ),
        )),
        HttpError::ConnectionKeptHeader { header } => Some(BuiltinFailure::new(
            crate::permits::SEC_KEPT_HEADER,
            format!(
                "`{header}` is set by the transport on a connection request · refused before it was sent"
            ),
        )),
        HttpError::RedirectWouldCarrySecret { host, carrier } => Some(BuiltinFailure::new(
            crate::permits::SEC_DENIED,
            format!(
                "a redirect to {} would receive a secret in {carrier} · the hop was refused \
                 before any contact; a secret is sent only to the host the request names",
                // The 0.126.1 wording when the host is named: « another origin, `host`, ».
                if host.is_empty() {
                    other_origin(host)
                } else {
                    format!("{},", other_origin(host))
                }
            ),
        )),
        _ => None,
    }
}

/// [`net_security_failure`] knowing the URL written in the file — the one
/// `nika check` audited. When the refused host is a DIFFERENT one, the
/// boundary was crossed by a redirect hop the static audit cannot see
/// (#1582 · check green ≠ run): the message then names the audited host
/// and the exact grant, so the run explains the green check instead of
/// contradicting it. `fetch` + `notify` (the two file-named URLs) map
/// through this door; the traverse family keeps the plain mapper.
pub(crate) fn net_security_failure_for(e: &HttpError, requested: &str) -> Option<BuiltinFailure> {
    let mut failure = net_security_failure(e)?;
    if let HttpError::HostNotAllowed { host } = e
        && let Some(audited) = redirect_origin(requested, host)
    {
        failure.message = format!(
            "{refusal} · reached by a redirect from `{audited}` — `nika check` audits the \
             URL written in the file, a hop is judged here at run · to admit it add \
             `{host}` to permits.net.http",
            refusal = failure.message
        );
    }
    Some(failure)
}

/// The connect host of a parsed URL, normalized the way `permits.net.http`
/// is written — the SAME extraction as the transport (`nika-http`'s
/// `host_of`: bracket-free IPv6 · FQDN trailing dot stripped) and the static
/// checker, pinned by [`nika_types::net::HOST_EXTRACTION_VECTORS`] in this
/// crate's tests too, so the three readers of one host can never drift.
fn url_host(url: &url::Url) -> Option<String> {
    match url.host()? {
        url::Host::Domain(d) => Some(d.trim_end_matches('.').to_owned()),
        url::Host::Ipv4(a) => Some(a.to_string()),
        url::Host::Ipv6(a) => Some(a.to_string()),
    }
}

/// The host `nika check` audited (the one written in the file) when the
/// refused host is a DIFFERENT one — a declared boundary refuses a host the
/// file never named only through a redirect hop (#1582). Same extractor as
/// the transport's per-hop vet, so a spelling difference (case · FQDN dot ·
/// IPv6 brackets · `\@` userinfo) is never mistaken for a hop.
fn redirect_origin(requested: &str, refused: &str) -> Option<String> {
    let audited = url_host(&url::Url::parse(requested).ok()?)?;
    (audited != refused).then_some(audited)
}

/// The #1371 effect-safe retry verdict for one prepared request (spec 05
/// §the effect-safe retry law): a keyless effect-capable call (POST ·
/// PUT · DELETE · PATCH without an `idempotency-key` header) types EVERY
/// failure non-transient — the failure may be ambiguous (the server may
/// have committed the effect before the socket dropped or the 500 was
/// emitted) and a blind replay doubles it. ONE predicate, shared with
/// the static `NIKA-SEC-016` refusal (`nika_types::net`), judged over
/// the headers that ACTUALLY ride the wire — check ≡ run.
fn effect_safe_retry(method: &str, request: &HttpRequest) -> bool {
    nika_types::net::retry_is_effect_safe(method, request.headers.keys().map(String::as_str))
}

/// [`fetch_with_echo`] without the echo warning: the tests' entry.
#[cfg(test)]
pub(crate) async fn fetch_with_clock<
    H: HttpGetDyn + HttpPostDyn,
    F: FsReadDyn + FsMetaDyn,
    K: ClockDyn + Sync,
>(
    http: &H,
    fs: &F,
    boundary: &FsBoundary,
    args: &Args,
    jq_clock: JqClock,
    call: (
        Option<std::time::Duration>,
        &RequestSecrets,
        Option<&nika_kernel::http::CallConnection>,
        &K,
    ),
) -> BuiltinOutcome {
    fetch_with_echo(http, fs, boundary, args, jq_clock, call)
        .await
        .0
}

/// `nika:fetch` — HTTP request + content extraction (stdlib §fetch).
/// Without `response.accept`, non-2xx is failure. An explicit exact set
/// returns accepted responses as status/body observations and fails every
/// unlisted status. Failures have `transient: true` for 5xx/408/429, `false` for
/// other 4xx — normative) — with the #1371 effect-safe carve-out: a
/// keyless effect-capable method (POST · PUT · DELETE · PATCH without an
/// `idempotency-key` header) is `transient: false` on EVERY failure
/// (the failure may be ambiguous — the server may have committed — and
/// a blind retry replays the effect; spec 05 §the effect-safe retry
/// law). GET/HEAD and keyed calls keep the status table. The body is
/// decoded then run through the
/// `mode:` extraction (default `markdown` · extract-modes-v0.1.md).
///
/// CANCEL SAFETY: dropping this future stops an in-flight extraction.
/// A dropped `spawn_blocking` keeps its pool thread, so the extraction
/// asks as it goes whether its caller left (`nika_extract::while_wanted`)
/// and ends there; a `mode: jq` program is stopped by its own cancel. The
/// work is bounded besides: MEMORY by the L1 http 64 MiB body cap, TIME
/// by the extractor's budgets (nesting refused before any parse, then the
/// tree and its Markdown counted against the size of the page). A panic
/// inside the closure unwinds (workspace `panic = "unwind"`) to a
/// `JoinError` handled at the call site — it is never a process-wide
/// abort.
///
/// The echo scan's warning rides beside the outcome (ADR-157): a connection fetch's response and
/// extracted value are scanned for its credential before release ([`crate::net_echo`]); the
/// warning names the connection, the count and the forms.
///
/// `call` carries the task's deadline and the clock the run times the task's budget on: whether
/// the task's own `timeout:` ran out while the request was out is read on that clock (#2361).
pub(crate) async fn fetch_with_echo<
    H: HttpGetDyn + HttpPostDyn,
    F: FsReadDyn + FsMetaDyn,
    K: ClockDyn + Sync,
>(
    http: &H,
    fs: &F,
    boundary: &FsBoundary,
    args: &Args,
    jq_clock: JqClock,
    call: (
        Option<std::time::Duration>,
        &RequestSecrets,
        Option<&nika_kernel::http::CallConnection>,
        &K,
    ),
) -> (BuiltinOutcome, Option<String>) {
    let (deadline, secrets, connection, clock) = call;
    // A connection fetch calls the URL its path resolves to; the echo scan then reads the raw
    // response first (a status kept as data stays masked), and the extracted value last.
    let bound = match connection_url(args, connection) {
        Ok(bound) => bound,
        Err(refused) => return (Err(refused), None),
    };
    let url = match bound
        .as_deref()
        .map_or_else(|| req_str(args, "url", "NIKA-BUILTIN-FETCH-001"), Ok)
    {
        Ok(url) => url,
        Err(refused) => return (Err(refused), None),
    };
    let connection = connection.filter(|_| bound.is_some());
    let echo = crate::net_echo::Echo::for_call(args, connection);
    let call = FetchCall {
        url,
        deadline,
        secrets,
        connection,
        echo: echo.as_ref(),
        clock,
    };
    let (outcome, warning) = match fetch_value(http, fs, boundary, args, jq_clock, call).await {
        Ok(value) => match &echo {
            Some(echo) => echo.release(value),
            None => (Ok(value), None),
        },
        // A failure's text can carry the response too: it is scanned before the workflow reads it.
        Err(failure) => match &echo {
            Some(echo) => echo.release_failure(failure),
            None => (Err(failure), None),
        },
    };
    // The scan read the answers as received; the workflow reads them as shown.
    let outcome = outcome.map_err(|failure| response::masked_failure(failure, secrets));
    (outcome, warning)
}

/// One fetch as [`fetch_with_echo`] prepared it: its URL (the connection's resolved one, or
/// `url:`), the task's deadline, the run's secrets, the connection it is bound to, its scan, and
/// the clock the run times the task's budget on.
struct FetchCall<'a, K> {
    url: &'a str,
    deadline: Option<std::time::Duration>,
    secrets: &'a RequestSecrets,
    connection: Option<&'a nika_kernel::http::CallConnection>,
    echo: Option<&'a crate::net_echo::Echo>,
    clock: &'a K,
}

async fn fetch_value<H: HttpGetDyn + HttpPostDyn, F: FsReadDyn + FsMetaDyn, K: ClockDyn + Sync>(
    http: &H,
    fs: &F,
    boundary: &FsBoundary,
    args: &Args,
    jq_clock: JqClock,
    call: FetchCall<'_, K>,
) -> BuiltinOutcome {
    const C: &str = "NIKA-BUILTIN-FETCH-001";
    let FetchCall {
        url,
        deadline,
        secrets,
        connection,
        echo,
        clock,
    } = call;
    // The bounded-crawl family owns its arg surface and output shape.
    if args.contains_key("traverse") {
        return crate::net_traverse::traverse(http, url, args, (secrets, deadline)).await;
    }
    let response_policy = response::Policy::parse(args, C)?.with_secrets(secrets);
    let method = opt_str(args, "method", C)?.unwrap_or("GET").to_uppercase();
    let (mode, selector) = extraction_mode(args, C)?;

    // ONE method parse — routing + the wire request both derive from
    // the enum (no string re-match to desync).
    let http_method = parse_method(&method).map_err(|m| BuiltinFailure::new(C, m))?;
    let mut request =
        crate::net_payload::prepare_request(http_method, url, fs, boundary, args).await?;
    // The task's `timeout:` is the request's total deadline (stdlib §fetch:
    // honor the task-level timeout); without one the transport's default holds.
    if let Some(deadline) = deadline {
        request.timeout = Some(deadline);
    }
    request.secrets = secrets.clone();
    if let Some(connection) = connection {
        bind_connection(&mut request, connection);
    }
    response_policy.steer(&mut request);
    let retry_safe = effect_safe_retry(&method, &request);
    // Read on the injected clock the runtime times the task's budget on, which started before
    // this point: a request still out when the task's `timeout:` has run is the task timing out.
    let started = clock.now();
    // MUTATION (equivalent under the mock): GET/HEAD route to .get(), all else to .post(); a test
    // double serves both alike and the request carries its own method, so deleting this arm is
    // invisible in tests. Real transports differ (GET has no body); `request.method` IS pinned.
    let response = match http_method {
        HttpMethod::Get | HttpMethod::Head => http.get(request).await,
        _ => http.post(request).await,
    }
    .map_err(|e| {
        let elapsed = clock.now().saturating_duration_since(started);
        let failure = request_failure(C, &e, url, (retry_safe, deadline, elapsed));
        response_policy.stopped(failure, &e)
    })?;
    let response = response_policy.released(response, echo);
    judged(C, &response_policy, &response, (url, retry_safe))?;

    // Gather the extraction inputs (owned) BEFORE handing off, so the
    // CPU-heavy parse runs on the blocking pool — a 64 MiB HTML parse or
    // a heavy jq must not starve the async executor (the data::jq /
    // nika-ocr precedent). `Bytes` is Arc-backed: the clone is cheap.
    let landed = match response.final_url.as_str() {
        "" => url,
        landed => landed,
    };
    let plan = ExtractPlan {
        mode,
        body: response.body.clone(),
        content_type: response.headers.get("content-type").cloned(),
        link_header: (response.headers.get("link"))
            .map(|link| response::masked(secrets, link.clone())),
        link_base: (response::observation_url(landed))
            .map_or_else(String::new, |base| response::masked(secrets, base)),
        // Transport credentials authenticate the fetch, never its derived links.
        base_url: response::masked(secrets, crate::wire::redact_url(landed)),
        secrets: secrets.clone(),
        selector,
        jq: if mode == ExtractMode::Jq {
            Some(req_str(args, "jq", C)?.to_owned())
        } else {
            None
        },
        jq_clock,
    };
    let body = extracted(plan, C)
        .await
        .map_err(|failure| response_policy.after_answer(failure, &response, url))?;
    Ok(response_policy.finish(&response, url, body))
}

/// Run an extraction on the blocking pool for as long as this future is awaited. Dropping it closes
/// the helper process that evaluates a `mode: jq` program (a registered `nika_dataflow::jq`
/// isolation) and ends the reading of a page.
pub(crate) async fn while_read<T: Send + 'static>(
    code: &'static str,
    read: impl FnOnce() -> T + Send + 'static,
) -> Result<T, BuiltinFailure> {
    let cancel = nika_dataflow::jq::JqCancel::new();
    let _cancelled_on_drop = cancel.on_drop();
    tokio::task::spawn_blocking(move || {
        let left = cancel.clone();
        nika_extract::while_wanted(move || left.is_cancelled(), || cancel.scope(read))
    })
    .await
    .map_err(|e| {
        BuiltinFailure::new(code, format!("extraction task failed: {e}"))
            .with_failure(RequestFailure::Other)
    })
}

/// The body of an accepted answer, extracted on the blocking pool (split out of `fetch_value`
/// at the 100-line ratchet). Dropping this future ends the extraction ([`while_read`]). A body that
/// cannot be read in its mode is `extract`; a task that did not finish never judged the body,
/// so it is `other` (#2361).
async fn extracted(plan: ExtractPlan, code: &'static str) -> BuiltinOutcome {
    while_read(code, move || plan.run(code))
        .await
        .and_then(|result| {
            result.map_err(|failure| {
                if failure.code == code {
                    failure.with_failure(RequestFailure::Extract)
                } else {
                    failure
                }
            })
        })
}

/// Refuse an answer the call cannot read as its page, judged at its head, its body unread
/// (#2388): a status the response policy does not admit, or, with no `response:`, an answer the
/// default 2xx accepts whose headers name a bot challenge (#2459). A challenge rides either
/// refusal, and with `redirects:` the answers received ride it too. The message names the URL
/// that answered.
fn judged(
    code: &'static str,
    policy: &response::Policy,
    response: &nika_kernel::io::http::HttpResponse,
    (url, retry_safe): (&str, bool),
) -> Result<(), BuiltinFailure> {
    let named = challenge::named(&response.headers);
    // The message names the URL that answered: after redirects, not the one requested (#2381).
    let answered = match response.final_url.as_str() {
        "" => url,
        landed => landed,
    };
    let refused = if !policy.admits(response.status) {
        status_refusal(
            code,
            policy,
            response.status,
            (answered, retry_safe),
            named.as_ref(),
        )
    } else if let Some(named) = named.as_ref().filter(|_| policy.by_default()) {
        challenge::refusal(code, response.status, answered, named)
    } else {
        return Ok(());
    };
    Err(policy.after_answer(refused, response, url))
}

/// The refusal (`code`) of a status the response policy does not admit. `details.status_code`
/// carries the status (stdlib §fetch · normative): branching on 403 vs 429 must never mean parsing
/// the human message. An answer that names a bot challenge carries it, and is not transient
/// whatever the status table says of its status: the same request meets the same challenge.
fn status_refusal(
    code: &'static str,
    policy: &response::Policy,
    status: u16,
    (url, retry_safe): (&str, bool),
    named: Option<&nika_kernel::runtime::tool_executor::FetchChallenge>,
) -> BuiltinFailure {
    let mut details = serde_json::json!({ "status_code": status });
    if let Some(named) = named {
        details["challenge"] = challenge::details(named);
    }
    BuiltinFailure::new(
        code,
        format!(
            "HTTP {status} from {}{}{}",
            crate::wire::redact_url(url),
            named.map_or_else(String::new, |named| format!(
                ": a bot challenge ({})",
                challenge::said(named)
            )),
            policy.unlisted_redirect_hint(status)
        ),
    )
    .with_transient(retry_safe && is_transient_status(status) && named.is_none())
    .with_details(details)
    .with_failure(RequestFailure::Status)
}

/// Validate extraction pairings before any request, including resolved dynamic modes.
fn extraction_mode(
    args: &Args,
    code: &'static str,
) -> Result<(ExtractMode, Option<String>), BuiltinFailure> {
    // Vet extraction pairings before spending a request. This runtime
    // defense covers hand-built ToolCalls and templated modes.
    let mode = parse_mode(args, code)?;
    let selector = opt_str(args, "selector", code)?.map(str::to_owned);
    if selector.is_some() && mode != ExtractMode::Selector {
        return Err(BuiltinFailure::new(
            code,
            "`selector:` pairs with `mode: selector` only (extract-modes-v0.1.md §selector)",
        ));
    }
    if args.contains_key("jq") && mode != ExtractMode::Jq {
        return Err(BuiltinFailure::new(
            code,
            "`jq:` is «a jq expression · only with mode: jq» (builtins-v0.1.md §nika:fetch)",
        ));
    }
    // `mode: jq` reads its program from `jq:`: a templated mode that resolves to `jq` without
    // one is refused here, before the request is spent (#2361 review).
    if mode == ExtractMode::Jq {
        req_str(args, "jq", code)?;
    }

    Ok((mode, selector))
}

/// Resolve the `mode:` argument against the closed extract-mode set
/// (default `markdown` · extract-modes-v0.1.md). A templated value is
/// already CEL-resolved by the time the builtin runs — a non-canon
/// string here is a genuine error.
fn parse_mode(args: &Args, code: &'static str) -> Result<ExtractMode, BuiltinFailure> {
    match opt_str(args, "mode", code)? {
        None => Ok(ExtractMode::Markdown),
        Some(raw) => raw
            .parse::<ExtractMode>()
            .map_err(|e| BuiltinFailure::new(code, e.to_string())),
    }
}

/// The owned extraction inputs — runs on the blocking pool.
struct ExtractPlan {
    mode: ExtractMode,
    body: Bytes,
    content_type: Option<String>,
    /// The response `Link:` header (RFC 8288) — `mode: metadata` mines
    /// it for hreflang alternates.
    link_header: Option<String>,
    /// What a relative target of that header resolves against: the answer's route, without its
    /// userinfo, query or fragment, as the `links` of `response.headers: true` do.
    link_base: String,
    /// The run's secrets, masked again in each alternate once it is resolved.
    secrets: RequestSecrets,
    base_url: String,
    selector: Option<String>,
    jq: Option<String>,
    jq_clock: JqClock,
}

impl ExtractPlan {
    /// Decode per `mode` and run the extraction. `raw`/`jq` demand strict
    /// UTF-8 (raw is the spec's UTF-8 contract; jq input is JSON = UTF-8
    /// by RFC 8259); the HTML/feed/sitemap modes decode charset-aware
    /// from `Content-Type` (the web is not all UTF-8), and the page modes
    /// return a body served as other text as it is.
    fn run(self, code: &'static str) -> BuiltinOutcome {
        match self.mode {
            ExtractMode::Raw => Ok(serde_json::Value::String(decode_utf8_strict(
                &self.body, code,
            )?)),
            ExtractMode::Jq => {
                // The caller sets `jq` iff mode == Jq — reaching this arm
                // without it is an internal invariant break, not an empty
                // expression (a silent wrong answer · review lens 1 P1).
                let expression = self.jq.ok_or_else(|| {
                    BuiltinFailure::new(code, "internal: mode jq reached without a jq expression")
                })?;
                let text = decode_utf8_strict(&self.body, code)?;
                // RFC 8259 §8.1: a parser may ignore a leading byte order mark.
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                let input: serde_json::Value = serde_json::from_str(text).map_err(|e| {
                    BuiltinFailure::new(code, format!("response is not JSON (mode: jq): {e}"))
                })?;
                // Compose THE jq engine (data::jq · one data language · the
                // exactly-one-output law + ceiling live there, not here).
                let mut jq_args = serde_json::Map::new();
                jq_args.insert(
                    "expression".to_owned(),
                    serde_json::Value::String(expression),
                );
                jq_args.insert("input".to_owned(), input);
                // No value or several is the fetch's own failure (stdlib §extract modes · `jq`).
                // An error the program raises keeps the engine's code: a `retry.on_codes` that
                // polls a server names it (spec 08 · H19).
                crate::data::jq_with_clock(&jq_args, self.jq_clock).map_err(|mut failure| {
                    if crate::data::not_one_value(&failure) {
                        failure.code = code;
                    }
                    failure
                })
            }
            // feed gets RAW BYTES: feed-rs owns charset detection (XML
            // prolog + BOM) — pre-transcoding would leave a stale prolog
            // and mojibake non-ASCII (review lens 2 · P3-7). A charset only
            // the answer names is the one thing it cannot know.
            ExtractMode::Feed => nika_extract::feed_from_bytes(&body::feed_bytes(
                &self.body,
                self.content_type.as_deref(),
            ))
            .map_err(|e| BuiltinFailure::new(code, e.to_string())),
            // The page modes clean a page. A body served as other text (CSV,
            // plain text, JSON, XML) has none: read as HTML it lost its line
            // breaks and gained markdown escapes, and a CSV then parsed to no
            // rows. It comes back as served. A body that is no text (a PDF, an
            // image) has nothing to read at all, and is refused by name.
            ExtractMode::Markdown | ExtractMode::Article | ExtractMode::Text => {
                match body::reading(&self.body, self.content_type.as_deref()) {
                    Ok(body::Reading::Page) => self.document(code),
                    Ok(body::Reading::Text) => {
                        let text = decode_text(&self.body, self.content_type.as_deref());
                        Ok(serde_json::Value::String(text.into_owned()))
                    }
                    Err(what) => Err(BuiltinFailure::new(
                        code,
                        format!(
                            "the answer is {what}: `mode: {}` reads text · {}",
                            self.mode,
                            body::KEEPS_THE_ANSWER
                        ),
                    )),
                }
            }
            _ => self.document(code),
        }
    }

    /// The modes that parse a document, decoded by its declared charset.
    fn document(&self, code: &'static str) -> BuiltinOutcome {
        let mode = self.mode;
        let mut opts = ExtractOptions::new();
        opts.base_url = Some(&self.base_url);
        opts.selector = self.selector.as_deref();
        // Cow: a UTF-8 body (the web's majority) borrows — no
        // 64 MiB copy before the DOM build (review lens 3 P3).
        let text = decode_charset(&self.body, self.content_type.as_deref());
        // Extraction is deterministic (parse failures don't get
        // better on retry).
        let mut value = nika_extract::extract(&text, mode, &opts)
            .map_err(|e| BuiltinFailure::new(code, e.to_string()))?;
        // metadata gains the RFC 8288 hreflang alternates when the
        // response carried a Link header: they come first, then the ones
        // only the page's head announces.
        if mode == ExtractMode::Metadata
            && let Some(header) = self.link_header.as_deref()
            && let Some(object) = value.as_object_mut()
        {
            let mut alternates = (web_link::alternates(header, &self.link_base).into_iter())
                .map(|alternate| response::masked_value(alternate, &self.secrets))
                .collect::<Vec<_>>();
            if !alternates.is_empty() {
                let known: std::collections::BTreeSet<String> =
                    alternates.iter().map(ToString::to_string).collect();
                if let Some(serde_json::Value::Array(head)) = object.remove("alternates") {
                    let of_the_head =
                        |alternate: &serde_json::Value| !known.contains(&alternate.to_string());
                    alternates.extend(head.into_iter().filter(of_the_head));
                }
                object.insert(
                    "alternates".to_owned(),
                    serde_json::Value::Array(alternates),
                );
            }
        }
        Ok(value)
    }
}

#[cfg(test)]
pub(crate) async fn fetch<H: HttpGetDyn + HttpPostDyn, F: FsReadDyn + FsMetaDyn>(
    http: &H,
    fs: &F,
    boundary: &FsBoundary,
    args: &Args,
) -> BuiltinOutcome {
    fetch_with_clock(
        http,
        fs,
        boundary,
        args,
        JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
        (
            None,
            &RequestSecrets::default(),
            None,
            &nika_kernel_mock::MockClock::new(),
        ),
    )
    .await
}

/// Strict UTF-8 decode (`raw`/`jq`): a non-UTF-8 body is
/// `NIKA-BUILTIN-FETCH-001` (stdlib §fetch raw contract · binary is
/// file-mediated, not fetch's job).
fn decode_utf8_strict(body: &[u8], code: &'static str) -> Result<String, BuiltinFailure> {
    std::str::from_utf8(body).map(str::to_owned).map_err(|e| {
        BuiltinFailure::new(
            code,
            format!(
                "response body is not valid UTF-8 ({e}) — `mode: raw`/`jq` need text · {}",
                body::KEEPS_THE_ANSWER
            ),
        )
    })
}

/// Charset-aware decode for the extraction modes, in the WHATWG
/// encoding-sniffing precedence (HTML §13.2 · the order browsers use):
///
/// 1. **BOM** — a leading UTF-8/UTF-16 byte-order mark is MORE
///    authoritative than any header (WHATWG: "the BOM … is more
///    authoritative than anything else"). Without this a UTF-16 page
///    decodes as UTF-8-lossy → mojibake (the security-audit P3).
/// 2. **`Content-Type` charset** — the transport label.
/// 3. **`<meta charset>` prescan** of the first 1024 bytes — legacy
///    pages that declare their charset only in HTML (windows-1251 /
///    `Shift_JIS` / GBK …). Closes the prior "header-less → UTF-8" gap.
/// 4. **Nothing declared** — UTF-8, or windows-1252 when the bytes are
///    not UTF-8 ([`body::undeclared`], the standard's fallback).
///
/// Lossy by design — extraction is best-effort cleanup, a stray byte
/// must not sink the page (the strict path is `raw`/`jq` above). `Cow`:
/// clean UTF-8 (the web's majority) BORROWS — no copy.
pub(crate) fn decode_charset<'a>(
    body: &'a [u8],
    content_type: Option<&str>,
) -> std::borrow::Cow<'a, str> {
    let encoding = encoding_rs::Encoding::for_bom(body)
        .map(|(enc, _bom_len)| enc)
        .or_else(|| {
            content_type
                .and_then(charset_label)
                .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        })
        .or_else(|| meta_charset(body))
        .unwrap_or_else(|| body::undeclared(body));
    encoding.decode(body).0
}

/// A `Content-Type` serving text that is not a page: any `text/*` but
/// HTML, and the structured `application/` types (JSON, XML, CSV, YAML,
/// NDJSON, TOML and the `+json`/`+xml`/`+yaml` suffixes, never XHTML).
fn served_as_text(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let Some((kind, subtype)) = essence.split_once('/') else {
        return false;
    };
    match kind {
        "text" => subtype != "html",
        "application" => {
            subtype != "xhtml+xml"
                && (matches!(
                    subtype,
                    "json" | "xml" | "csv" | "ndjson" | "x-ndjson" | "yaml" | "x-yaml" | "toml"
                ) || ["+json", "+xml", "+yaml"]
                    .into_iter()
                    .any(|suffix| subtype.ends_with(suffix)))
        }
        _ => false,
    }
}

/// Decode a body the page modes return as served: the BOM or declared
/// charset first (as [`decode_charset`]), else UTF-8 when the bytes are
/// UTF-8, else windows-1252, the legacy default of spreadsheet exports
/// (WHATWG's fallback for Latin-script locales).
fn decode_text<'a>(body: &'a [u8], content_type: Option<&str>) -> std::borrow::Cow<'a, str> {
    let declared = encoding_rs::Encoding::for_bom(body).is_some()
        || content_type
            .and_then(charset_label)
            .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
            .is_some();
    if declared {
        return decode_charset(body, content_type);
    }
    match std::str::from_utf8(body) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) => encoding_rs::WINDOWS_1252.decode(body).0,
    }
}

/// Number of leading bytes scanned for a `<meta>` charset declaration —
/// the WHATWG prescan window (HTML §13.2 "prescan a byte stream").
const META_PRESCAN_LEN: usize = 1024;

/// Prescan the first [`META_PRESCAN_LEN`] bytes for an HTML-declared
/// charset: `<meta charset=…>` (HTML5) or `<meta http-equiv=…
/// content="…; charset=…">` (legacy). Returns the matched encoding, or
/// `None`. Byte-level + case-insensitive — runs before any decode, so
/// it must not assume the bytes are already UTF-8 (ASCII-subset match).
///
/// Anchored to `<meta` tags (per the WHATWG prescan): a `charset=`
/// substring living in a `<script>` string or a comment must NOT be
/// honored — only the charset declared inside an actual `<meta>` tag.
fn meta_charset(body: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let window = &body[..body.len().min(META_PRESCAN_LEN)];
    // Lowercased ASCII view (non-ASCII bytes map to themselves — we only
    // match ASCII tokens, so this is sound on un-decoded bytes).
    let lower: Vec<u8> = window.iter().map(u8::to_ascii_lowercase).collect();
    let mut i = 0;
    while i < lower.len() {
        // Step OVER comments wholesale (the WHATWG prescan does too) — a
        // `<meta charset=…>` living inside `<!-- … -->` is NOT a real
        // declaration and must not set the encoding.
        if lower[i..].starts_with(b"<!--") {
            i = match find_subslice(&lower[i + 4..], b"-->") {
                Some(rel) => i + 4 + rel + 3,
                None => lower.len(),
            };
            continue;
        }
        // A real `<meta>` tag: search ONLY its own bytes (to the closing
        // `>`) for a `charset` label.
        if lower[i..].starts_with(b"<meta") {
            let tag_start = i + b"<meta".len();
            let tag_end = lower[tag_start..]
                .iter()
                .position(|&b| b == b'>')
                .map_or(lower.len(), |p| tag_start + p);
            if let Some(enc) = charset_in_tag(&lower[tag_start..tag_end]) {
                return Some(enc);
            }
            i = tag_end;
            continue;
        }
        i += 1;
    }
    None
}

/// Extract a `charset` label from one `<meta …>` tag's bytes (already
/// lowercased, sans the `<meta`/`>` delimiters).
fn charset_in_tag(tag: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let rel = find_subslice(tag, b"charset")?;
    let after = rel + b"charset".len();
    // Skip `=` / whitespace / quotes between `charset` and the label.
    let mut k = after;
    while k < tag.len() && matches!(tag[k], b'=' | b' ' | b'\t' | b'"' | b'\'') {
        k += 1;
    }
    let start = k;
    while k < tag.len()
        && !matches!(
            tag[k],
            b'"' | b'\'' | b' ' | b'\t' | b';' | b'/' | b'\r' | b'\n'
        )
    {
        k += 1;
    }
    (start < k)
        .then(|| encoding_rs::Encoding::for_label(&tag[start..k]))
        .flatten()
}

/// First index of `needle` in `haystack` (tiny — no memchr dep needed
/// for a ≤1024-byte window scanned once).
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// Pull the `charset=` parameter out of a `Content-Type` (case-
/// insensitive key · quotes trimmed · quote-AWARE splitting: a `;`
/// inside a quoted param value must not cut the scan —
/// `title="a;charset=koi8-r"; charset=utf-8` is utf-8). `None` when
/// absent → [`decode_charset`] falls back to the `<meta>` prescan.
fn charset_label(content_type: &str) -> Option<&str> {
    split_params_quote_aware(content_type)
        .into_iter()
        .skip(1)
        .find_map(|param| {
            let (key, value) = param.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| value.trim().trim_matches('"').trim_matches('\''))
        })
}

/// The failure a fetch request that did not come back becomes (split out of `fetch_with_clock`
/// at the 100-line ratchet): `deadline` is the task's `timeout:`, `elapsed` how long the request
/// was out, on the run's clock.
fn request_failure(
    code: &'static str,
    e: &HttpError,
    url: &str,
    (retry_safe, deadline, elapsed): (bool, Option<std::time::Duration>, std::time::Duration),
) -> BuiltinFailure {
    // A security-boundary error (permits.net.http → SEC-004 · SSRF floor
    // → SEC-005) takes its spec-plane code, and says no `failure`.
    if let Some(security) = net_security_failure_for(e, url) {
        return security;
    }
    // The request ran out the task's own `timeout:`: the task times out (`NIKA-TIMEOUT-001`,
    // never retryable, no `failure`), whichever of the two timers fired first (#2361).
    if let (HttpError::Timeout { .. }, Some(deadline)) = (e, deadline)
        && elapsed >= deadline
    {
        return BuiltinFailure::new(
            nika_dataflow::record::TIMEOUT_CODE,
            format!(
                "task exceeded its timeout of {} ms while its request was out",
                deadline.as_millis()
            ),
        );
    }
    // #1371: a keyless effect-capable call never earns the
    // transport-transient classification (the ambiguous commit).
    let transient = retry_safe && transport_transient(e);
    BuiltinFailure::new(
        code,
        format!("request failed: {e}{}", timeout_hint(e, deadline)),
    )
    .with_transient(transient)
    .with_failure(failure_of(e))
}

/// A transport failure the same request may get past: a timeout, a refused or cut connection,
/// a failed lookup or handshake (each a `Connection` before #2361 told them apart).
pub(crate) const fn transport_transient(error: &HttpError) -> bool {
    matches!(
        error,
        HttpError::Timeout { .. }
            | HttpError::Connection { .. }
            | HttpError::Dns { .. }
            | HttpError::Tls { .. }
    )
}

/// Why a request that did not come back failed, by the transport error's type (stdlib
/// §`nika:fetch` · « Why a request failed »). An error the transport does not tell apart is
/// `other`, the broader class.
pub(crate) const fn failure_of(error: &HttpError) -> RequestFailure {
    match error {
        HttpError::Timeout { .. } => RequestFailure::Timeout,
        HttpError::Dns { .. } => RequestFailure::Dns,
        HttpError::Tls { .. } => RequestFailure::Tls,
        HttpError::Connection { .. } => RequestFailure::Connect,
        HttpError::TooLarge { .. } => RequestFailure::TooLarge,
        HttpError::RedirectLoop { .. } => RequestFailure::Loop,
        HttpError::TooManyRedirects { .. } => RequestFailure::Limit,
        _ => RequestFailure::Other,
    }
}

/// What a fetch that met a bound of the transport says next. Without a task `timeout:` the
/// transport's default bounded it, so the fix is named where it is written; with one, a bound
/// shorter than the task's fired first (the name lookup's), and the task's is not the fix.
fn timeout_hint(error: &HttpError, deadline: Option<std::time::Duration>) -> &'static str {
    match (error, deadline) {
        (HttpError::Timeout { .. }, None) => {
            " — set `timeout:` on the task, next to `invoke:`, to give the request longer"
        }
        _ => "",
    }
}

/// Split a header value on `;` OUTSIDE double quotes (RFC 9110
/// parameter syntax — quoted-string values may carry `;`).
fn split_params_quote_aware(value: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;
    for (i, ch) in value.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&value[start..]);
    parts
}

/// One method parse for the whole builtin (review lens 2 · P3-8 — the
/// string was matched three times with a silent `_ => Get` fallback a
/// future edit could desync into a GET downgrade).
fn parse_method(method: &str) -> Result<HttpMethod, String> {
    match method {
        "GET" => Ok(HttpMethod::Get),
        "HEAD" => Ok(HttpMethod::Head),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "DELETE" => Ok(HttpMethod::Delete),
        "PATCH" => Ok(HttpMethod::Patch),
        other => Err(format!("unsupported method `{other}`")),
    }
}

pub(super) fn build_request(
    method: HttpMethod,
    url: &str,
    args: &Args,
) -> Result<HttpRequest, String> {
    let mut request = HttpRequest::get(url);
    request.method = method;
    if let Some(headers) = args.get("headers").and_then(serde_json::Value::as_object) {
        for (key, value) in headers {
            // A non-string header value is LOUD (mirrors opt_str's
            // strictness three lines up the file — silent drops are the
            // anti-pattern this builtin exists to avoid).
            let Some(text) = value.as_str() else {
                return Err(format!("header `{key}:` must be a string"));
            };
            request.headers.insert(key.clone(), text.to_owned());
        }
    }
    if let Some(body) = args.get("body") {
        let bytes = match body {
            serde_json::Value::String(s) => s.clone().into_bytes(),
            other => {
                // A non-string body goes out as JSON ("objects auto-JSON"),
                // so it says so, as a `json=` client does: a receiver that
                // parses by content type read an untyped body as empty. The
                // author's own `content-type` header wins.
                let typed = request
                    .headers
                    .keys()
                    .any(|k| k.eq_ignore_ascii_case("content-type"));
                if !typed {
                    request
                        .headers
                        .insert("content-type".to_owned(), "application/json".to_owned());
                }
                serde_json::to_vec(other).map_err(|e| e.to_string())?
            }
        };
        request.body = Some(bytes.into());
    }
    Ok(request)
}

/// The spec's status→retryability table (stdlib §fetch · normative):
/// 5xx, 408 (request timeout) and 429 (rate limit) are transient.
/// Callers GATE this with the #1371 effect-safe law
/// (`nika_types::net::retry_is_effect_safe`): a keyless effect-capable
/// method is never transient, whatever the table says.
pub(crate) fn is_transient_status(status: u16) -> bool {
    matches!(status, 500..=599 | 408 | 429)
}

/// [`notify_with_secrets`] for a run that resolved no secret (the tests).
#[cfg(test)]
pub(crate) async fn notify<H: HttpPostDyn>(http: &H, args: &Args) -> BuiltinOutcome {
    notify_with_secrets(http, args, &RequestSecrets::default()).await
}

/// `nika:notify` — send an alert. `webhook` MUST work (POST the message);
/// other channels are feature-gated → `NIKA-BUILTIN-NOTIFY-001` when
/// unconfigured (stdlib §notify). A Slack or Discord webhook gets the
/// body its receiver reads ([`notify::Receiver`]), and a refused delivery
/// names the receiver's own answer. The run's `secrets` ride the request,
/// so a redirect to another origin drops a header that holds one and
/// refuses a hop that would resend one.
///
/// SECURITY: `target:` is workflow-controlled — callers MUST inject an
/// SSRF-guarding `H` (production = `ReqwestHttp` with
/// `SsrfMode::Enforce`); this layer never re-implements the guard.
pub(crate) async fn notify_with_secrets<H: HttpPostDyn>(
    http: &H,
    args: &Args,
    secrets: &RequestSecrets,
) -> BuiltinOutcome {
    const C1: &str = "NIKA-BUILTIN-NOTIFY-001";
    const C2: &str = "NIKA-BUILTIN-NOTIFY-002";
    let channel = opt_str(args, "channel", C1)?.unwrap_or("webhook");
    if channel != "webhook" {
        return Err(BuiltinFailure::new(
            C1,
            format!("channel `{channel}` is not configured (v0.1 engines MUST support `webhook`)"),
        ));
    }
    let target = req_str(args, "target", C1)?;
    let message = req_str(args, "message", C1)?;
    let severity = opt_str(args, "severity", C1)?.unwrap_or("info");

    let mut request = HttpRequest::post(target);
    request.secrets = secrets.clone();
    request
        .headers
        .insert("content-type".to_owned(), "application/json".to_owned());
    let payload = notify::Receiver::of(target).payload(message, severity, args.get("data"));
    let body = serde_json::to_vec(&payload)
        .map_err(|e| BuiltinFailure::new(C1, format!("payload serialization failed: {e}")))?;
    request.body = Some(body.into());

    let response = http.post(request).await.map_err(|e| {
        // The webhook `target:` rides the SAME net security boundary as
        // fetch (SEC-004 permits / SEC-005 SSRF · shared helper); anything
        // else is a delivery failure.
        net_security_failure_for(&e, target)
            .unwrap_or_else(|| BuiltinFailure::new(C2, format!("delivery failed: {e}")))
    })?;
    if (200..300).contains(&response.status) {
        return Ok(serde_json::Value::Null);
    }
    // The receiver's answer (`no_text`, a missing field) is the cause a
    // person or a repair loop acts on; `details.status_code` is the
    // machine field, as on fetch.
    let status = response.status;
    let message = match notify::answer(status, &response.body, target) {
        Some(said) => format!("webhook returned HTTP {status}; the receiver said: \"{said}\""),
        None => format!("webhook returned HTTP {status}"),
    };
    Err(BuiltinFailure::new(C2, message)
        .with_transient(is_transient_status(status))
        .with_details(serde_json::json!({ "status_code": status })))
}

#[cfg(test)]
#[path = "net_success_tests.rs"]
mod success_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod observation_tests;

#[cfg(test)]
mod secret_tests;

#[cfg(test)]
mod body_tests;

// `pub(crate)`: the dispatcher's own tests drive a fetch on its fake clock (`Ticking`).
#[cfg(test)]
pub(crate) mod failure_tests;

#[cfg(test)]
mod challenge_tests;
