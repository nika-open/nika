// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The JOURNEY rung of `nika check` — the data voyage made readable
//! (P0-18 · CORE-18): class + counts, the named secret flows, and one
//! dim disclosure row per external endpoint (locus · retention ·
//! training in the provider's own sourced words). Split from
//! `check_render.rs` at the 1500-line file wall — same seams, no
//! behavior change.

use std::fmt::Write as _;

use nika_check::{CheckReport, DataJourney, EndpointLocus, ModelEndpoint};

use crate::check_render::mark;
use crate::theme::{Role, Theme};

/// The SECRETS headline names observed flows without re-judging consent.
/// Findings own that verdict; JOURNEY owns the complete visible projection.
pub(crate) fn declared_egress_summary(report: &CheckReport) -> String {
    let declared_flows = report
        .data_journey
        .secrets_used
        .iter()
        .map(|secret| secret.flows_to.len() + secret.routes.len())
        .sum::<usize>();
    if declared_flows == 0 {
        if report.data_journey.secrets_used.is_empty() {
            "no declared secret reaches an effect · model echo untracked".to_owned()
        } else {
            // flows_to names external destinations, not every local effect.
            // An exec sanction must never turn into a claim of no effect.
            format!(
                "declared secrets used · {} declared · model echo untracked",
                crate::vocab::count(report.data_journey.consents.len(), "egress rule")
            )
        }
    } else {
        format!(
            "{} shown in JOURNEY · consent findings above · model echo untracked",
            crate::vocab::count(declared_flows, "declared-secret flow")
        )
    }
}

/// One sanctioned flow, named: `(secret, destination, pinned)`. A
/// secret with a leak finding is not sanctioned — its rows are the
/// findings'. Destinations are the journey's (a host · a provider id ·
/// an MCP tool id); `pinned` is whether an `egress:` rule of that secret
/// carries this destination as its `host:` clause.
fn sanctioned_flows(report: &CheckReport) -> Vec<(String, String, bool)> {
    let leaking: std::collections::BTreeSet<&str> = report
        .secret_leaks
        .iter()
        .map(|l| l.secret.as_str())
        .collect();
    let j = &report.data_journey;
    let mut out = Vec::new();
    for s in &j.secrets_used {
        if leaking.contains(s.name.as_str()) {
            continue;
        }
        for dest in &s.flows_to {
            let pinned = j
                .consents
                .iter()
                .any(|c| c.secret == s.name && c.host.as_deref() == Some(dest.as_str()));
            out.push((s.name.clone(), dest.clone(), pinned));
        }
    }
    out
}

/// The count the audited line carries (#1393 — the one line an operator
/// reads before running must say a secret leaves).
pub(crate) fn sanctioned_flow_count(report: &CheckReport) -> usize {
    sanctioned_flows(report).len()
}

/// The SECRETS rung: the leak findings' rows when there are any; else,
/// when a declared secret reaches an external destination by SANCTION,
/// the warn posture with one named row per flow (#1393 — the sanction is
/// stated, never erased: the repair `check` prints for the unsanctioned
/// form used to turn an exfiltration into « no declared secret reaches an
/// effect »); else the narrowed green sentence.
pub(crate) fn secrets_rung(out: &mut String, report: &CheckReport, t: Theme) {
    let leak_rows: Vec<String> = report
        .findings
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                "secret_leak" | "secret_egress" | "literal_credential"
            )
        })
        // The wire code rides the row like every other lane's: without it
        // `nika explain` has nothing to be pointed at (wave 3 · personas 02
        // and 07 both hit a SECRETS refusal with no code on the screen).
        .map(|f| match f.code.as_deref() {
            Some(code) => format!("[{code}] {}", f.message),
            None => f.message.clone(),
        })
        .collect();
    let flows = sanctioned_flows(report);
    if !leak_rows.is_empty() || flows.is_empty() || !report.conformance.is_empty() {
        crate::check_render::section_or_skip(
            out,
            report,
            t,
            "SECRETS",
            &declared_egress_summary(report),
            leak_rows,
        );
        return;
    }
    let warn = t.paint(Role::Warn, if t.ascii { "!" } else { "⚠" });
    let label = t.paint(Role::Strong, "SECRETS ");
    let _ = writeln!(
        out,
        " {warn} {label} {}",
        t.paint(
            Role::Dim,
            &format!(
                "{} by declaration · review consent before the run · model echo untracked",
                crate::vocab::count(flows.len(), "sanctioned secret flow")
            )
        )
    );
    let hosts: std::collections::BTreeSet<&str> = report
        .data_journey
        .destinations
        .iter()
        .filter(|d| d.kind == "net.http")
        .map(|d| d.target.as_str())
        .collect();
    for (name, dest, pinned) in &flows {
        // Each sink once, in the file's order: a sink pinned to one host
        // and left open beside it is one sink.
        let mut clauses: Vec<&str> = Vec::new();
        for c in report
            .data_journey
            .consents
            .iter()
            .filter(|c| &c.secret == name)
        {
            if !clauses.contains(&c.to.as_str()) {
                clauses.push(&c.to);
            }
        }
        let via = clauses.join(" · ");
        let tail = if hosts.contains(dest.as_str()) {
            host_clause(report, name, dest, &via, *pinned)
        } else {
            format!("egress.to {via}")
        };
        let derived = (report.data_journey.secrets_used.iter())
            .any(|s| &s.name == name && s.derived_to.contains(dest));
        let what = if derived { Sent::Result } else { Sent::Secret }.what(name);
        let _ = writeln!(out, " {warn} {label} sanctioned · {what} → {dest} · {tail}");
    }
}

/// The tail of a sanctioned flow whose rule pins no `host:` literal. The form
/// it offers is one the SECRETS lane accepts on this secret's sinks
/// (`SecretUse::pins`), and it only narrows the rule: a `host:` pin when the
/// destination is that literal host, `host_from_self` when the destination IS
/// the secret, and not beside a grant the same check prints, which would add
/// a host that URL can reach ([`prints_net_grant`]). A URL whose host is not
/// written in it (a `${{ }}` value, `const:` included) has no pin to offer:
/// the judge compares a `host:` only with a host written in the URL. An agent
/// has no URL: it chooses its hosts at run among `permits.net.http`, and the
/// row says so. The form replaces the secret's whole `egress:` list, so it is
/// printed only when that list is one rule and one task reaches one pinnable
/// destination: with a second rule or a second task, one rule cannot hold
/// every flow.
fn unpinned_tail(report: &CheckReport, name: &str, dest: &str, via: &str) -> String {
    let journey = &report.data_journey;
    // The URL is the secret only when every rule of the secret on a sink that reaches hosts reads
    // its host from it: beside a rule with no host, a send elsewhere is cleared by that rule.
    let mut on_hosts = journey
        .consents
        .iter()
        .filter(|c| c.secret == name && reaches_hosts(&c.to))
        .peekable();
    let self_bound = on_hosts.peek().is_some() && on_hosts.all(|c| c.host_from_self);
    if self_bound {
        return format!(
            "egress.to {via} · host_from_self (the URL is the secret) · permits.net.http bounds it at run"
        );
    }
    let used = journey.secrets_used.iter().find(|s| s.name == name);
    let pins: &[String] = used.map_or(&[], |s| s.pins.as_slice());
    let rules = journey.consents.iter().filter(|c| c.secret == name).count();
    if !pins.is_empty()
        && (rules != 1 || pins.len() != 1 || used.is_some_and(|s| s.tasks.len() != 1))
    {
        return format!(
            "egress.to {via} pins no host (any host the tool reaches) · `{name}` has more than one \
             rule or more than one task, so no single form replaces its `egress:` list"
        );
    }
    let literal = format!("host: \"{dest}\"");
    let pin = if pins.contains(&literal) {
        Some(literal)
    } else {
        let own = pins.iter().find(|p| p.starts_with("host_from_self"));
        // The self shape bounds the URL by `permits.net.http`: beside a grant the same check
        // prints, that grant would add a host the URL in the secret can reach.
        let sends = used.map_or(&[][..], |s| s.tasks.as_slice());
        if own.is_some() && prints_net_grant(report, sends) {
            return format!(
                "egress.to {via} pins no host (any host the tool reaches) · no `host_from_self` form beside a grant this check prints: the host it adds to permits.net.http would be one the URL in the secret can reach"
            );
        }
        own.cloned()
    };
    // Only a sink that reaches hosts decides whose hosts these are: a rule on `exec` or `outputs`
    // beside the rule on `agent` names no host the row could speak of.
    let agent = via.split(" · ").filter(|to| *to == "agent").count();
    let on_hosts = via.split(" · ").filter(|to| reaches_hosts(to)).count();
    match pin {
        Some(pin) => format!(
            "egress.to {via} pins no host (any host the tool reaches) · {}",
            exact_form(report, name, via, &pin, dest)
        ),
        // An agent has no URL: it chooses its hosts at run among the grant.
        None if agent > 0 && agent == on_hosts => format!(
            "egress.to {via} pins no host (any host the agent reaches) · the agent chooses its hosts at run among permits.net.http, so no `host:` can pin them · permits.net.http bounds them"
        ),
        None if agent > 0 => format!(
            "egress.to {via} pins no host (any host the tool reaches) · an agent chooses its hosts at run among permits.net.http, and a URL whose host is not written in it (a `${{{{ }}}}` value, `const:` included) has none, so no `host:` can pin it · permits.net.http bounds it"
        ),
        None => format!(
            "egress.to {via} pins no host (any host the tool reaches) · the URL's host is not written in the URL itself (a `${{{{ }}}}` value, `const:` included), so no `host:` can pin it · permits.net.http bounds it"
        ),
    }
}

/// What the `egress:` rules of `name` say about `dest`, a host of the net
/// grant. They pin it; or they pin no host, which clears any host the tool
/// reaches, and the row offers a narrower form where one rule can hold every
/// flow ([`unpinned_tail`]); or they pin other hosts,
/// which the row names (« pins no host » would contradict the file), each
/// under the sink of its rule when the rules name more than one, and says
/// when a rule beside them pins none, with the form that pins `dest` when
/// that one rule holds every flow of the secret ([`holds_every_flow`]). A
/// rule whose sink addresses no host is no pin.
fn host_clause(report: &CheckReport, name: &str, dest: &str, via: &str, pinned: bool) -> String {
    if pinned {
        return format!("egress.to {via} · host pinned");
    }
    let consents = &report.data_journey.consents;
    let exact = exact_form(report, name, via, &format!("host: \"{dest}\""), dest);
    // Only a rule whose sink can address a host says anything about one.
    let rules = || {
        consents
            .iter()
            .filter(|c| c.secret == name && reaches_hosts(&c.to))
    };
    // Each pinned host under the sink of its rule: a pin on one sink says
    // nothing about a send through another.
    let mut pinned_by: std::collections::BTreeMap<&str, std::collections::BTreeSet<&str>> =
        std::collections::BTreeMap::new();
    for c in rules() {
        if let Some(host) = c.host.as_deref() {
            pinned_by.entry(c.to.as_str()).or_default().insert(host);
        }
    }
    let hosts =
        |set: &std::collections::BTreeSet<&str>| set.iter().copied().collect::<Vec<_>>().join(", ");
    let pins = match pinned_by.first_key_value() {
        None => return unpinned_tail(report, name, dest, via),
        Some((to, set)) if pinned_by.len() == 1 && *to == via => hosts(set),
        Some(_) => pinned_by
            .iter()
            .map(|(to, set)| format!("{} on {to}", hosts(set)))
            .collect::<Vec<_>>()
            .join("; "),
    };
    if rules().any(|c| c.host.is_none()) {
        let clause = format!(
            "egress.to {via} pins {pins}, not {dest}, and a rule with no host clears any host the tool reaches"
        );
        // The form replaces the whole list: beside another flow, it would drop the rule that
        // flow needs, and the check would refuse the file it printed.
        if holds_every_flow(report, name, dest, via) {
            format!("{clause} · {exact}")
        } else {
            clause
        }
    } else {
        format!("egress.to {via} pins {pins}, not {dest}")
    }
}

/// The form `egress: [{ to: <via>, <pin> }]`. A rule with no host skips `permits.net.http`, and a
/// rule that pins a host is judged against it: when a declared `permits.net.http` does not admit
/// `dest`, the form says the grant comes first. It is worded as the plain grant only when a
/// repair of the same check is that grant, so that applied it raises nothing the file did not
/// already have. Otherwise the check leaves the grant to someone: while a rule reads its host from
/// the secret (`host_from_self`), `permits.net.http` bounds that URL at run, and the form names
/// each URL the grant would let reach `dest` and leaves that to its owner
/// ([`self_urls_reaching`]).
fn exact_form(report: &CheckReport, name: &str, via: &str, pin: &str, dest: &str) -> String {
    let form = format!("exact form: egress: [{{ to: \"{via}\", {pin} }}]");
    match &report.permits.declared {
        Some(permits) if pin.starts_with("host:") && !permits.allows_host(dest) => {
            let grant = format!("add \"{dest}\" to permits.net.http");
            if report
                .capability_escapes
                .iter()
                .any(|e| e.fix.as_deref() == Some(grant.as_str()))
            {
                return format!("{form}, once you {grant}");
            }
            let named: Vec<String> = self_urls_reaching(report, name, dest)
                .iter()
                .map(|other| format!("`secrets.{other}`"))
                .collect();
            match named.as_slice() {
                [] => format!(
                    "{form}, once \"{dest}\" is in permits.net.http, a grant the repair of the request leaves to the person who decides it"
                ),
                [one] => format!(
                    "{form}, once \"{dest}\" is in permits.net.http, which also bounds at run the URL in {one}: letting that URL reach {dest} is a decision for the person who owns {one}"
                ),
                [head @ .., last] => format!(
                    "{form}, once \"{dest}\" is in permits.net.http, which also bounds at run the URLs in {} and {last}: letting those URLs reach {dest} is a decision for the people who own those secrets",
                    head.join(", ")
                ),
            }
        }
        _ => form,
    }
}

/// Whether the check asks for a host in `permits.net.http`: a repair that is a plain grant of a
/// host, written or computed, alone or after a tool grant, or a note of the inference that asks
/// for a host resolved at run, of a task other than the ones in `sends`: a task that sends to
/// the URL in the secret asks for that URL's own host.
fn prints_net_grant(report: &CheckReport, sends: &[String]) -> bool {
    report.capability_escapes.iter().any(|e| {
        e.fix.as_deref().is_some_and(|fix| {
            (fix.starts_with("add \"") && fix.ends_with("\" to permits.net.http"))
                || fix.contains("the host to permits.net.http")
        })
    }) || report.permits.notes.iter().any(|note| {
        (note.contains("add the resolved host(s)") || note.contains("add that host before running"))
            && note
                .strip_prefix("task `")
                .and_then(|rest| rest.split_once('`'))
                .is_none_or(|(task, _)| !sends.iter().any(|own| own == task))
    })
}

/// The secrets other than `name` whose rule reads the host of their URL from the secret
/// (`host_from_self`) on a sink that reaches hosts, that a task sends, and that no rule on that
/// sink pins `dest` for, by name: `permits.net.http` bounds each of those URLs at run, so a grant
/// of `dest` would let it reach `dest`.
fn self_urls_reaching<'r>(report: &'r CheckReport, name: &str, dest: &str) -> Vec<&'r str> {
    let journey = &report.data_journey;
    let mut names: Vec<&str> = journey
        .consents
        .iter()
        .filter(|own| own.secret != name && own.host_from_self && reaches_hosts(&own.to))
        .filter(|own| {
            journey
                .secrets_used
                .iter()
                .any(|s| s.name == own.secret && !s.tasks.is_empty())
        })
        .filter(|own| {
            !journey.consents.iter().any(|c| {
                c.secret == own.secret
                    && c.to == own.to
                    && c.host
                        .as_deref()
                        .is_some_and(|host| host.eq_ignore_ascii_case(dest))
            })
        })
        .map(|own| own.secret.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Whether the one rule `{ to: <via>, host: <dest> }` holds every flow of `name`: the rules
/// name one sink, one task uses the secret, and the one destination that task can pin is
/// `dest`. Only then does the form that replaces the `egress:` list keep every send it allows.
fn holds_every_flow(report: &CheckReport, name: &str, dest: &str, via: &str) -> bool {
    let literal = format!("host: \"{dest}\"");
    !via.contains(" · ")
        && report.data_journey.secrets_used.iter().any(|s| {
            s.name == name
                && s.tasks.len() == 1
                && matches!(s.pins.as_slice(), [only] if *only == literal)
        })
}

/// Whether a rule's sink can address a host: a network builtin, or an
/// agent (its tools reach the net grant). `exec`, `outputs` and the other
/// sinks carry no host, so a rule naming one pins nothing about a host.
fn reaches_hosts(to: &str) -> bool {
    to == "agent"
        || matches!(
            nika_cap::builtin_effect(to, None),
            Some(nika_cap::BuiltinEffect::Net { .. })
        )
}

/// Where the task data of a call to `endpoint` goes, in the words of the JOURNEY rung: a cloud
/// provider with its sourced retention and training (`unknown` stays the word), the seat the call
/// goes through, this machine, or unknown. A surface that names a model before a file exists
/// prints this sentence, so it says what `nika check` then says of the file. The terms of a seat
/// are said unknown here: the few a dated source states are the rung's own rows.
///
/// « Stays on this machine » is said of one thing only: a local provider at its own address, with
/// a model its name does not place in that provider's cloud. `moved` is the address
/// (`localhost:4000`, empty when it cannot be read) a run dials when the person put their own
/// endpoint in the provider's place: a server on this machine may send the data on, so where it
/// ends is not known. `nika check` reads the file alone, which names no such address.
#[must_use]
pub fn journey_words(endpoint: &ModelEndpoint, moved: Option<&str>) -> String {
    if let Some(seat) = &endpoint.seat {
        return format!(
            "{} · {} · its terms: unknown",
            seat.label(),
            seat_path(endpoint.locus == EndpointLocus::Local)
        );
    }
    let provider = &endpoint.provider;
    match (moved, endpoint.locus) {
        (Some(""), _) => format!(
            "your own endpoint for {provider} · whether task data leaves this machine is not known here"
        ),
        (Some(address), _) if this_machine(address) => format!(
            "your own endpoint for {provider} at {address} on this machine · where that server sends task data is not known here"
        ),
        (Some(address), _) => {
            format!("your own endpoint for {provider} at {address} · task data leaves this machine")
        }
        (None, EndpointLocus::Local) => {
            format!("local endpoint {provider} · task data stays on this machine")
        }
        (None, EndpointLocus::Cloud) => {
            let retention = endpoint.retention.as_deref().unwrap_or("unknown");
            let trains = endpoint.trains.as_deref().unwrap_or("unknown");
            format!(
                "cloud endpoint {provider} · task data leaves this machine · retention {retention} · training {trains}"
            )
        }
        // A local provider's model whose name marks that provider's cloud.
        (None, _) if endpoint.recognized => format!(
            "endpoint {provider} · the name of {} marks a model its cloud runs · where task data ends is not known here",
            endpoint.model
        ),
        (None, _) => {
            format!("endpoint {provider} · whether task data leaves this machine is unknown")
        }
    }
}

/// Whether a run can send data off this machine, read from the journey: a model endpoint not said
/// local, a seat (an application of its own, whatever its model), a host that is not this machine,
/// or an MCP tool. A program a task starts is not
/// judged: the check names it.
#[must_use]
pub fn journey_leaves(journey: &DataJourney) -> bool {
    (journey.model_endpoints.iter()).any(|e| e.seat.is_none() && e.locus != EndpointLocus::Local)
        || !journey.seats.is_empty()
        || (journey.destinations.iter())
            .any(|d| d.kind == "mcp.tool" || (d.kind == "net.http" && !this_machine(&d.target)))
}

/// Whether `address` (a host, with or without its port) is a loopback literal.
fn this_machine(address: &str) -> bool {
    let host = match address.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        _ => address,
    };
    nika_types::net::is_exact_loopback_literal(host)
}

/// How task data moves through a seat: on to a third party, or to a model on this machine.
const fn seat_path(local_models: bool) -> &'static str {
    if local_models {
        "task data goes through the seat to a local model"
    } else {
        "task data leaves this machine through the seat"
    }
}

/// One row per seat the file declares: task data goes through it, under its own terms, which are
/// unknown unless a dated source states them for a model a task names. The row says the data
/// leaves this machine, unless every task names a local model; the seat receives it either way.
/// Then one row per model such a source covers.
fn seat_rows(j: &DataJourney) -> Vec<(String, bool)> {
    let mut rows = Vec::new();
    for seat in &j.seats {
        // A dated source may state the terms of some of its models only: the rest stay unknown.
        let terms = match (seat.terms.is_empty(), seat.terms_unknown_for.is_empty()) {
            (true, _) => "its terms: unknown",
            (false, true) => "its terms: below",
            (false, false) => "its terms: unknown, except the models below",
        };
        let path = seat_path(seat.local_models);
        rows.push((
            format!(
                "{} · {} · {path} · {terms}",
                seat.seat.label(),
                crate::vocab::count(seat.tasks.len(), "task"),
            ),
            true,
        ));
        // The same words a run prints before its first prompt: one sentence, built by the row.
        let Some(id) = seat.seat.id.as_deref() else {
            continue;
        };
        let row = nika_types::access::HarnessRuntime::lookup(id);
        for known in &seat.terms {
            if let Some(terms) = row.and_then(|row| row.free_model_terms) {
                rows.push((terms.sentence(id, &known.model), true));
            }
        }
    }
    rows
}

/// JOURNEY rung (P0-18 · audit UX 2026-07-30) — the data voyage made
/// visible BEFORE the run: the derived class and the counts, then one ⚠
/// row per secret reaching an external destination, NAMED. Advisory by
/// design — the blocking refusal of an UNSANCTIONED flow lives in the
/// SECRETS lane (the IFC leak finding); a sanctioned flow still has to
/// be SEEN, so the row asks the operator to review consent before the
/// run. A secret in a task's model route ([`nika_check::SecretUse::routes`])
/// is refused whatever its consent, so its row names the remedy instead.
/// Each remote MCP server a task reaches gets its own row: its endpoint and
/// the credential it receives, or `no credential` (ADR-158 §9).
/// Names and classes only — never a value (law 13).
pub(crate) fn journey_rung(out: &mut String, report: &CheckReport, t: Theme) {
    let j = &report.data_journey;
    let flows = named_flows(j);
    let mut summary = format!(
        "{} · {} · {} · {}",
        j.classification.as_str(),
        crate::vocab::count(j.sources.len(), "source"),
        crate::vocab::count(j.destinations.len(), "destination"),
        crate::vocab::count(j.model_endpoints.len(), "model endpoint"),
    );
    // A declared seat is where model calls leave the machine: counted only when there is one,
    // so a journey without a seat keeps its line.
    if !j.seats.is_empty() {
        let _ = write!(summary, " · {}", crate::vocab::count(j.seats.len(), "seat"));
    }
    // The local→cloud flip must be READABLE, not a JSON-only fact
    // (gauntlet 08-01, Aïcha: the --plain line was byte-identical for
    // mock and mistral while the machine lane knew locus, retention
    // and training). One dim row per distinct CLOUD provider, its
    // sourced facts beside it — an unknown stays the word `unknown`.
    // Each row with whether it is in order: a refused connection is not.
    let mut rows: Vec<(String, bool)> = Vec::new();
    // A call that goes through a seat is the seat's row, never its API provider's terms.
    // A model a local provider's own cloud runs has its row too: it is not a local call.
    for e in &j.model_endpoints {
        if e.locus == EndpointLocus::Local || !e.recognized || e.seat.is_some() {
            continue;
        }
        let row = journey_words(e, None);
        if !rows.iter().any(|(known, _)| *known == row) {
            rows.push((row, true));
        }
    }
    rows.extend(seat_rows(j));
    // Then one row per remote MCP server a task reaches (ADR-158 §9).
    rows.extend(remote_mcp_rows(report));
    if flows.is_empty() {
        let _ = writeln!(
            out,
            " {} {} {}",
            mark(t, true),
            t.paint(Role::Strong, "JOURNEY"),
            t.paint(
                Role::Dim,
                &format!("{summary} · no secret reaches an external destination")
            )
        );
        for (row, ok) in &rows {
            let _ = writeln!(
                out,
                " {} {} {}",
                mark(t, *ok),
                t.paint(Role::Strong, "JOURNEY"),
                t.paint(Role::Dim, row)
            );
        }
        return;
    }
    // A flow exists: the headline takes the warn posture (the audit
    // completed, the voyage carries a receipt obligation), and every
    // (secret, destination) pair gets its own named row.
    let _ = writeln!(
        out,
        " {} {} {}",
        t.paint(Role::Warn, if t.ascii { "!" } else { "⚠" }),
        t.paint(Role::Strong, "JOURNEY"),
        t.paint(Role::Dim, &summary)
    );
    for (name, dest, sent) in flows {
        // No consent clears a secret in a route (the SECRETS refusal says
        // so): the row names the remedy, never a consent to review.
        let next = if sent == Sent::Route {
            "no egress rule clears a route: name the model, or read it from `inputs:` or `const:`"
        } else {
            "review consent before the run"
        };
        let _ = writeln!(
            out,
            " {} {} {} flows to {dest} · {next}",
            t.paint(Role::Warn, if t.ascii { "!" } else { "⚠" }),
            t.paint(Role::Strong, "JOURNEY"),
            sent.what(name),
        );
    }
    for (row, ok) in &rows {
        let _ = writeln!(
            out,
            " {} {} {}",
            mark(t, *ok),
            t.paint(Role::Strong, "JOURNEY"),
            t.paint(Role::Dim, row)
        );
    }
}

/// One JOURNEY row per remote MCP server a task reaches (ADR-158 §9): its endpoint, then the
/// binding the human reads before the run, or `no credential` for a server bound to no
/// connection. A server whose entry the lane refused says which part, its `url`, its `catalog`
/// binding or its connection, marked as refused; CONNECTIONS names why. A refused `url` names no
/// endpoint.
fn remote_mcp_rows(report: &CheckReport) -> Vec<(String, bool)> {
    let lane = &report.connections;
    (lane.mcp_reaches.iter())
        .map(|reach| {
            let head = format!(
                "task `{}` reaches MCP server `{}`",
                reach.task, reach.server
            );
            if reach.url_refusal.is_some() {
                return (
                    format!("{head} · its `url` is refused (see CONNECTIONS)"),
                    false,
                );
            }
            if reach.catalog_refusal.is_some() {
                return (
                    format!(
                        "{head} at {} · its `catalog` binding is refused (see CONNECTIONS)",
                        reach.endpoint
                    ),
                    false,
                );
            }
            let binding = (lane.connection_bindings.iter()).find(|binding| {
                binding.task == reach.task
                    && binding.server.as_deref() == Some(reach.server.as_str())
            });
            let (credential, ok) = match (binding, &reach.connection) {
                (Some(binding), _) => (binding.line(), true),
                (None, Some(name)) => (
                    format!("connection `{name}` is refused (see CONNECTIONS)"),
                    false,
                ),
                (None, None) => ("no credential".to_owned(), true),
            };
            (format!("{head} at {} · {credential}", reach.endpoint), ok)
        })
        .collect()
}

/// What a JOURNEY row says goes to its destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Sent {
    /// The secret: a task names it in what it sends.
    Secret,
    /// A result obtained with the secret, which only another task's record
    /// brings ([`nika_check::SecretUse::derived_to`]).
    Result,
    /// The model route of a task whose `model:` the secret reaches.
    Route,
}

impl Sent {
    /// The subject of the row.
    fn what(self, name: &str) -> String {
        match self {
            Self::Result => format!("a result obtained with secret `{name}`"),
            Self::Secret | Self::Route => format!("secret `{name}`"),
        }
    }
}

/// Every `(secret, destination, what)` the JOURNEY rung names: each
/// external destination of a secret, and the model route of each task whose
/// `model:` it reaches, in name order within the secret.
fn named_flows(j: &DataJourney) -> Vec<(&str, String, Sent)> {
    let mut flows = Vec::new();
    for s in &j.secrets_used {
        let mut rows: Vec<(String, Sent)> = (s.flows_to.iter())
            .map(|d| {
                let sent = if s.derived_to.contains(d) {
                    Sent::Result
                } else {
                    Sent::Secret
                };
                (d.clone(), sent)
            })
            .collect();
        rows.extend(
            s.routes
                .iter()
                .map(|task| (format!("the model route of `{task}`"), Sent::Route)),
        );
        rows.sort();
        flows.extend(rows.into_iter().map(|(d, sent)| (s.name.as_str(), d, sent)));
    }
    flows
}

#[cfg(test)]
mod grant_sweep;
#[cfg(test)]
mod tests;
