// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Sanctioned secret egress — principled declassification (ADR-092).
//!
//! By default a `secrets.X` reaching an `exec`/`invoke` effect is a
//! BLOCKING [`SecretLeak`](super::secrets::SecretLeak): the engine masks
//! its own output but cannot follow a secret a subprocess or tool
//! re-emits. Legitimate workflows nonetheless MUST send a secret to a
//! sink — a webhook-URL secret to `nika:notify`, an API key to a
//! `nika:fetch`. This module decides whether such an egress was
//! **author-sanctioned**, so a sanctioned one is clean and an
//! unsanctioned one stays a leak (default-deny · statically checkable).
//!
//! ## The lineage
//!
//! Declassification is a studied discipline · this design composes its
//! four load-bearing principles ·
//!
//! - **Non-occlusion** (Sabelfeld & Sands · *Declassification: Dimensions
//!   and Principles* · CSFW 2005) · a declassification must not be a hole
//!   another value can hide inside. The `host_from_self` non-occlusion
//!   guard (§L2) refuses a sanction when a SECOND secret co-occurs in the
//!   same payload (« trusted URL + secret-in-body » laundering).
//! - **The Decentralized Label Model** (Myers & Liskov · SOSP 1997) · the
//!   OWNER of data declassifies it. The `egress:` clause therefore lives
//!   ON the secret it sanctions, co-located, never on the sink.
//! - **Robust declassification** (Zdancewic & Myers · CSFW 2001) · an
//!   attacker who controls data must not control WHAT is released. The
//!   `host:` clause sanctions only a STATIC-LITERAL destination (§L2) —
//!   a templated/`${{ }}`-derived host is injectable, so it does NOT
//!   sanction (it stays the runtime `NIKA-SEC-004` check).
//! - **The confidentiality / integrity split** (Microsoft FIDES · 2025 ·
//!   P-F confidentiality ∧ P-T integrity) and **per-value capabilities**
//!   (the `CaMeL` design · 2025) · confidentiality (who may receive · §L1)
//!   is orthogonal to capability (what the workflow may reach at all ·
//!   §L3 `permits.net`). Both must hold (AND-composed) —
//!   `permits` alone never sanctions an egress (the rejected non-occlusion
//!   hole), and an `egress` clause NARROWS, never widens, `permits`.
//!
//! ## The 3 layers (AND-composed)
//!
//! A secret→sink edge is sanctioned iff ALL three hold ·
//!
//! 1. **L1 confidentiality** · the sink's tool-id (or `exec`) matches a
//!    `to:` entry of THAT secret's `egress:` list. SPECIFIC by design —
//!    a clearance for `nika:fetch` never authorizes `exec`.
//! 2. **L2 integrity** · the matched rule's host clause holds statically ·
//!    a `host:` literal equals the sink's literal destination host; OR
//!    `host_from_self: true` AND the destination arg is exactly
//!    `${{ secrets.<this> }}` AND no other secret co-occurs in the
//!    payload. A sink with no host clause (`{ to }`) clears L2 trivially.
//! 3. **L3 capability** · when a `permits:` block is present AND the host
//!    is statically known, that host must ALSO be in `permits.net.http`
//!    (the intersection). `host_from_self` (host unknown statically)
//!    degrades to the runtime `permits` check.
//!
//! `infer`/`agent` ARE reached here (BUG#3): their `prompt:`/`system:` is a
//! provider-egress sink, sanctioned by a sink-only rule `{ to: "infer" }` /
//! `{ to: "agent" }` (no host clause · the provider endpoint is operator-
//! chosen, not a workflow-controlled URL · L2/L3 vacuous, the `to:` match is
//! the whole sanction · same shape as an `exec` egress). Only OUTPUT taint
//! keeps the carve-out (an infer/agent response is not a verbatim echo ·
//! flow.rs §4).

use nika_schema::raw::{RawAction, RawCommand, RawInvokeAction};
use nika_schema::types::{EgressRule, Permits};

use super::permits_fit::{
    BuiltinEffect, builtin_effect, literal_arg, raw_arg, templated_url_host, url_host,
};

/// Whether `command` writes a URL and its host as they are: a token that opens with `http://` or
/// `https://` and whose host check reads ([`super::permits_fit::exec_url_host`]). A host computed
/// at run, or a URL that a `const:` operand holds, is not written so: sent with `nika:fetch`, the
/// request would be refused on that host again.
fn literal_exec_url(command: &RawCommand) -> bool {
    let written = |tok: &str| {
        (tok.starts_with("http://") || tok.starts_with("https://"))
            && super::permits_fit::exec_url_host(tok).is_some()
    };
    match command {
        RawCommand::Argv(parts) => parts.iter().any(|part| written(&part.value)),
        RawCommand::Shell(line) => line.value.split_whitespace().any(written),
        _ => false,
    }
}

/// The set of `${{ secrets.X }}` islands referenced inside a string —
/// reused to enforce the `host_from_self` non-occlusion guard (no OTHER
/// secret may co-occur with the self-URL in the same payload).
use nika_schema::expression::{NamespaceRef, expr_refs, scan_templates};

/// Whether the secret named `secret` may flow into `action`'s effect — the
/// L1∧L2∧L3 declassification decision. `egress` is THAT secret's rule list
/// (empty = default-deny = never sanctioned). `permits` is the workflow's
/// declared boundary (`None` = no boundary declared → L3 is vacuous).
///
/// Returns `true` only when some rule sanctions the edge under all three
/// layers; `false` keeps it a leak.
#[must_use]
pub(super) fn is_sanctioned(
    secret: &str,
    egress: &[EgressRule],
    action: &RawAction,
    permits: Option<&Permits>,
) -> bool {
    let sink = sink_id(action);
    egress
        .iter()
        .filter(|rule| rule.to == sink) // L1 · the SPECIFIC sink
        .any(|rule| integrity_ok(secret, rule, action, permits))
}

/// WHY an unsanctioned edge refused — one reason per refused edge,
/// computed beside `is_sanctioned` so the finding's fix names the
/// LAYER that actually failed (the 2026-07-29 audit · run 4: every
/// refused edge used to teach « add `egress:` » even when the clause
/// was already declared, and the real missing layer — sink · host ·
/// capability — went unnamed).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub enum LeakReason {
    /// No `egress:` at all on the secret — the full sanction teach.
    NoEgress,
    /// Egress exists, but no rule names THIS sink (`to:`) — the author
    /// already declassified and must ADD the sink to the list.
    SinkNotCleared {
        /// The sink the `to:` list misses.
        sink: String,
    },
    /// A rule matches the sink but the sink's literal destination host
    /// is not the rule's (robust declassification — a host clears only
    /// itself).
    HostMismatch {
        /// The host a rule on this sink clears, the first in sorted order when several do (the
        /// fix names each).
        declared: String,
        /// The sink's actual literal destination.
        actual: String,
    },
    /// A rule matches sink + host, but the host is not in
    /// `permits.net.http` — the capability layer is the missing one
    /// (the egress narrows, never widens, permits).
    CapabilityMissing {
        /// The host the boundary refuses.
        host: String,
    },
    /// The destination is derived (`${{ }}`-built) — a sanction needs a
    /// static-literal destination, never an injectable one.
    DerivedDestination,
    /// A `host:` rule names `exec`: check reads no host from a command, so
    /// the rule clears no request the command sends.
    ExecDestination,
    /// A `host:` rule matches the sink, and the URL takes its host from
    /// `const:`: a rule's host is compared only with a host written in the
    /// URL itself.
    ConstDestination,
    /// A `host:` rule matches the sink, but the destination IS the secret
    /// (`${{ secrets.<this> }}`, nothing else): no literal can equal it, and
    /// `host_from_self: true` on that rule is the shape that admits it.
    HostOnSelfDestination,
    /// A `host_from_self` rule whose shape is broken: the destination is
    /// not exactly the lone secret, or another secret co-occurs in the
    /// payload (the non-occlusion guard).
    SelfShapeBroken,
    /// The secret reaches an `infer:`/`agent:` `model:`, or a media builtin's
    /// `args.model` (`nika:tts_generate` · `nika:image_generate`), the route
    /// the run sends as the provider and model it calls. A model name is never a
    /// secret, so no `egress:` rule clears it: the model belongs in the file,
    /// in `inputs:` or in `const:`.
    ModelRoute,
    /// The secret reaches an `exec:`'s `cwd:`, the directory the run spawns
    /// the program in. A directory is never a secret, so no `egress:` rule
    /// clears it: the directory belongs in the file, in `inputs:` or in
    /// `const:`.
    WorkingDirectory,
    /// The secret reaches an `agent:`'s `images.save:`, the path the run
    /// writes each image to and the output names. A path is never a secret,
    /// so no `egress:` rule clears it: the path belongs in the file, in
    /// `inputs:` or in `const:`.
    ImageSavePath,
    /// The secret reaches a builtin's path argument
    /// (`nika_cap::path_arguments`: `nika:read`/`nika:write` `path`, a media
    /// generator's `output_dir` and `filename_prefix`, each
    /// `nika:image_compose` `inputs[k]`, …), the file or directory the call
    /// reads or writes, which the trace, the output and a generated file name
    /// carry. A path is never a secret, so no `egress:` rule clears it: the
    /// path belongs in the file, in `inputs:` or in `const:`.
    ToolPath,
}

/// Compute the refusal reason for one refused edge — the caller asks
/// only on edges `is_sanctioned` already refused, so the analysis
/// reads the SAME rules with the SAME primitives (one seam, no drift).
/// Every rule of the secret on the sink is read, in whatever order they are
/// written: a rule that pins the destination makes the grant the one missing
/// layer, and only when none does is the host a mismatch.
pub(super) fn leak_reason(
    secret: &str,
    egress: &[EgressRule],
    action: &RawAction,
    permits: Option<&Permits>,
) -> LeakReason {
    debug_assert!(
        !is_sanctioned(secret, egress, action, permits),
        "leak_reason reached over a sanctioned edge"
    );
    if egress.is_empty() {
        return LeakReason::NoEgress;
    }
    let sink = sink_id(action).to_owned();
    let matching: Vec<&EgressRule> = egress.iter().filter(|rule| rule.to == sink).collect();
    if matching.is_empty() {
        return LeakReason::SinkNotCleared { sink };
    }
    // A host-less rule on the sink would have cleared the edge, so each rule here pins a host or
    // reads it from the secret (`host_from_self`).
    let mut pinned: Vec<&str> = matching
        .iter()
        .filter(|rule| !rule.host_from_self)
        .filter_map(|rule| rule.host.as_deref())
        .collect();
    pinned.sort_unstable();
    pinned.dedup();
    match (literal_dest_host(action), pinned.first()) {
        // A rule pins the destination: only `permits.net.http` refuses it.
        (Some(dest), Some(_)) if pinned.contains(&dest.as_str()) => {
            LeakReason::CapabilityMissing { host: dest }
        }
        (Some(dest), Some(first)) => LeakReason::HostMismatch {
            declared: (*first).to_owned(),
            actual: dest,
        },
        (None, Some(_)) if matches!(action, RawAction::Exec(_)) => LeakReason::ExecDestination,
        (None, Some(_)) if self_url_ok(secret, action) => LeakReason::HostOnSelfDestination,
        (None, Some(_)) if url_from_const(action) => LeakReason::ConstDestination,
        (None, Some(_)) => LeakReason::DerivedDestination,
        // Only `host_from_self` rules, and the destination is not the lone secret: the shape
        // is the broken layer (L2/L3 degrade to the runtime arm).
        (_, None) => LeakReason::SelfShapeBroken,
    }
}

/// What the repair of a refused edge reads beside its reason: the hosts the secret's rules on the
/// sink pin, the entries of `permits.net.http`, and the hosts the other repairs of the same report
/// add there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SinkHosts {
    /// The `host:` of every rule of the secret on this sink, in the order they are written.
    pub(crate) pinned: Vec<String>,
    /// The entries of `permits.net.http`; `None` when the file declares no `permits:` block.
    pub(crate) net: Option<Vec<String>>,
    /// The hosts the repairs of the same report grant in `permits.net.http`, in sorted order: a
    /// capability escape's grant idiom, and the host a rule clears where only the grant refuses
    /// it. Applied beside the self shape, each is a host the URL in the secret could reach.
    pub(crate) granted: Vec<String>,
    /// Whether the request is an `exec:` command that writes a URL and its host, as is, in one of
    /// its tokens ([`literal_exec_url`]): only such a command has a URL the repair can speak of
    /// sending with `nika:fetch`.
    pub(crate) exec_url: bool,
}

impl SinkHosts {
    /// Read the rules of `egress` on `action`'s sink, the network grant of `permits`, and whether
    /// an `exec:` command writes a URL.
    pub(crate) fn of(egress: &[EgressRule], action: &RawAction, permits: Option<&Permits>) -> Self {
        let sink = sink_id(action);
        Self {
            pinned: egress
                .iter()
                .filter(|rule| rule.to == sink)
                .filter_map(|rule| rule.host.clone())
                .collect(),
            net: permits.map(|p| p.net.as_ref().map(|n| n.http.clone()).unwrap_or_default()),
            granted: Vec::new(),
            exec_url: match action {
                RawAction::Exec(exec) => literal_exec_url(&exec.command),
                _ => false,
            },
        }
    }

    /// The entries of `permits.net.http`, and the hosts the same report grants there, that a URL
    /// held in the secret could reach and no rule on the sink pins: a wildcard always, a host no
    /// `host:` names. `None` when no `permits:` block bounds the URL at all. `host_from_self`
    /// keeps the owner's pin only when this is empty and the grant names a host.
    pub(crate) fn opened_by_self(&self) -> Option<Vec<&str>> {
        let net = self.net.as_ref()?;
        let mut opened: Vec<&str> = net
            .iter()
            .chain(self.granted.iter().filter(|host| !net.contains(host)))
            .filter(|entry| {
                entry.contains('*') || !self.pinned.iter().any(|p| p.eq_ignore_ascii_case(entry))
            })
            .map(String::as_str)
            .collect();
        opened.dedup();
        Some(opened)
    }

    /// Whether the self shape keeps the owner's pin, so the repair of a `host:` rule on a request
    /// whose destination is the secret itself teaches it: `permits.net.http` names a host, and no
    /// entry of it, nor any host the same report grants there, is opened ([`Self::opened_by_self`]).
    pub(crate) fn teaches_self(&self) -> bool {
        self.net.as_ref().is_some_and(|net| !net.is_empty())
            && self
                .opened_by_self()
                .is_some_and(|opened| opened.is_empty())
    }

    /// Whether `host` is one the same report grants, not an entry `permits.net.http` holds.
    pub(crate) fn only_granted(&self, host: &str) -> bool {
        self.net
            .as_ref()
            .is_some_and(|net| !net.iter().any(|entry| entry == host))
            && self.granted.iter().any(|granted| granted == host)
    }
}

/// The sink id of an effect-carrying action — the value an `egress.to:`
/// must equal. `exec` for shells, the tool id for an invoke, and `infer` /
/// `agent` for the provider-egress sink (BUG#3 · a prompt-only egress
/// sanctioned by `{ to: "infer" }` / `{ to: "agent" }`).
pub(super) fn sink_id(action: &RawAction) -> &str {
    match action {
        RawAction::Exec(_) => "exec",
        RawAction::Invoke(a) => match &a.target {
            nika_schema::raw::RawInvokeTarget::Tool(t) => t.value.as_str(),
            // A secret flowing into a child workflow's args is an egress
            // to THAT child — the rule names the target as written.
            nika_schema::raw::RawInvokeTarget::Workflow(w) => w.value.as_str(),
        },
        RawAction::Infer(_) => "infer",
        RawAction::Agent(_) => "agent",
        #[allow(
            clippy::unreachable,
            reason = "non_exhaustive future variant — enum and checker ship together; fail loud beats silently-wrong output"
        )]
        other => unreachable!("unknown action: {other:?}"),
    }
}

/// L2 (integrity) ∧ L3 (capability) for ONE matched rule.
///
/// - A rule with no host clause (`{ to }`) clears L2/L3 — the sink has no
///   statically-addressable host (e.g. `exec`, or a non-webhook notify).
/// - A `host:` literal must equal the sink's LITERAL destination host
///   (robust declass · a templated host does not sanction) AND, under a
///   `permits:` block, be in `permits.net.http` (L3 intersection).
/// - `host_from_self: true` sanctions only the direct-secret-URL shape
///   with the non-occlusion guard; L3 degrades to the runtime check.
fn integrity_ok(
    secret: &str,
    rule: &EgressRule,
    action: &RawAction,
    permits: Option<&Permits>,
) -> bool {
    if rule.host_from_self {
        return self_url_ok(secret, action);
    }
    let Some(host) = rule.host.as_deref() else {
        // No host clause · the sink carries no addressable host. L2/L3
        // vacuous — L1 (the `to:` match) is the whole sanction.
        return true;
    };
    // A host clause names a network sink. The action's LITERAL destination
    // host must equal it (robust declass · author-controlled, not derived).
    let Some(dest) = literal_dest_host(action) else {
        return false; // templated/derived destination → not sanctioned
    };
    if dest != host {
        return false; // the rule clears a different host
    }
    // L3 · under a declared boundary, the host must ALSO be permitted
    // (intersection · the egress narrows, never widens, permits.net).
    host_within_permits(permits, host)
}

/// L2 for `host_from_self` · the destination arg is EXACTLY
/// `${{ secrets.<this> }}` (not concatenated with other refs/literals) AND
/// no OTHER secret co-occurs anywhere in the effect payload (non-occlusion).
pub(super) fn self_url_ok(secret: &str, action: &RawAction) -> bool {
    let RawAction::Invoke(a) = action else {
        // `host_from_self` is a network-tool notion (the secret is a URL);
        // an exec « self-URL » is not a modeled shape → not sanctioned.
        return false;
    };
    let Some(BuiltinEffect::Net { url_arg }) = builtin_effect(a) else {
        return false; // not a classified net sink → no self-URL semantics
    };
    // (a) the destination arg is the secret DIRECTLY · exactly one ref,
    //     `secrets.<this>`, and nothing else (no concatenation).
    let Some(dest) = arg_raw(a, url_arg) else {
        return false;
    };
    if !is_exact_secret_ref(dest, secret) {
        return false;
    }
    // (b) NO other secret co-occurs in the whole effect payload — a second
    //     secret in the body would ride out under the trusted self-URL.
    !any_other_secret_in_payload(a, url_arg, secret)
}

/// The raw (un-resolved) string value of `args.<key>` — unlike
/// [`literal_arg`], this KEEPS a `${{ }}` value (the self-URL check needs
/// to see the island, not reject it as dynamic).
fn arg_raw<'a>(a: &'a RawInvokeAction, key: &str) -> Option<&'a str> {
    a.args.as_ref()?.value.get(key)?.as_str()
}

/// Whether `text` is EXACTLY one `${{ secrets.<secret> }}` island and
/// nothing else — the « direct secret » shape (no concatenation). Literal
/// text on either side (`${{ secrets.x }}/extra`) breaks the match.
fn is_exact_secret_ref(text: &str, secret: &str) -> bool {
    let Ok(islands) = scan_templates(text) else {
        return false;
    };
    // exactly one island, and nothing but whitespace outside its span.
    let [island] = islands.as_slice() else {
        return false;
    };
    if !text[..island.start].trim().is_empty() || !text[island.end..].trim().is_empty() {
        return false; // literal text outside the island → concatenation
    }
    let refs = expr_refs(&island.expr);
    matches!(
        refs.as_slice(),
        [NamespaceRef::Secrets(name)] if name == secret
    )
}

/// Whether any secret OTHER than `self_secret` is referenced anywhere in
/// the invoke payload EXCEPT the self-URL arg — the non-occlusion guard.
fn any_other_secret_in_payload(a: &RawInvokeAction, url_arg: &str, self_secret: &str) -> bool {
    let Some(args) = a.args.as_ref() else {
        return false;
    };
    let mut found = false;
    walk_other_secret(&args.value, url_arg, self_secret, true, &mut found);
    found
}

/// Recurse a JSON value collecting whether a non-self secret appears.
/// `at_top` marks the top-level object so the `url_arg` key (the self-URL)
/// is excluded exactly once.
fn walk_other_secret(
    value: &serde_json::Value,
    url_arg: &str,
    self_secret: &str,
    at_top: bool,
    found: &mut bool,
) {
    match value {
        serde_json::Value::String(s) => {
            if string_has_other_secret(s, self_secret) {
                *found = true;
            }
        }
        serde_json::Value::Array(items) => {
            for it in items {
                walk_other_secret(it, url_arg, self_secret, false, found);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                // skip the self-URL arg at the top level (its own secret is
                // the sanctioned one · only OTHER occurrences occlude)
                if at_top && k == url_arg {
                    continue;
                }
                walk_other_secret(v, url_arg, self_secret, false, found);
            }
        }
        _ => {}
    }
}

/// Whether a string references a secret other than `self_secret`.
fn string_has_other_secret(text: &str, self_secret: &str) -> bool {
    let Ok(islands) = scan_templates(text) else {
        return false;
    };
    islands
        .iter()
        .flat_map(|i| expr_refs(&i.expr))
        .any(|r| matches!(r, NamespaceRef::Secrets(name) if name != self_secret))
}

/// The LITERAL destination host of an effect, when it is a classified net
/// sink with a literal URL arg — reuses the permits-fit extraction so the
/// declass host check and the permits host check read the SAME signature.
/// `None` for a non-net sink OR a templated/derived destination.
pub(super) fn literal_dest_host(action: &RawAction) -> Option<String> {
    let RawAction::Invoke(a) = action else {
        return None; // host clauses are a network-tool notion
    };
    let BuiltinEffect::Net { url_arg } = builtin_effect(a)? else {
        return None;
    };
    // A literal URL names its host; so does a literal authority closed by
    // a delimiter before the template starts (`…/collect?k=${{ with.k }}`
    // · #1393): the value rides in the query, the host is the author's.
    literal_arg(a, url_arg)
        .as_deref()
        .and_then(url_host)
        .or_else(|| raw_arg(a, url_arg).and_then(templated_url_host))
}

/// Whether a net sink's URL is built from `const:` alone: every `${{ }}` island in it reads
/// `const.*` and nothing else, so its host is known before the run, yet not written in the URL.
fn url_from_const(action: &RawAction) -> bool {
    let RawAction::Invoke(a) = action else {
        return false;
    };
    let Some(BuiltinEffect::Net { url_arg }) = builtin_effect(a) else {
        return false;
    };
    let Some(Ok(islands)) = raw_arg(a, url_arg).map(scan_templates) else {
        return false;
    };
    !islands.is_empty()
        && islands.iter().all(|island| {
            let refs = expr_refs(&island.expr);
            !refs.is_empty() && refs.iter().all(|r| matches!(r, NamespaceRef::Const(_)))
        })
}

/// L3 · whether `host` is within the declared `permits.net.http` (or there
/// is no boundary to intersect). The egress narrows permits; it cannot
/// widen it, so a host absent from a declared `net` list is NOT sanctioned.
fn host_within_permits(permits: Option<&Permits>, host: &str) -> bool {
    // No boundary declared → L3 vacuous. Otherwise defer to the ONE canonical
    // host matcher (`Permits::allows_host` → `nika_types::net::host_glob_matches`,
    // case-insensitive) — the third local copy is gone, so nothing to drift
    // (spec §6 Step 4b · the divergence this crate extraction set out to remove).
    permits.is_none_or(|p| p.allows_host(host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    /// Parse a workflow and return (secret egress list, the one task's
    /// action, permits) for the named secret + task — the declass inputs.
    fn parts(
        yaml: &str,
        secret: &str,
        task: &str,
    ) -> (Vec<EgressRule>, RawAction, Option<Permits>) {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse");
        let egress = wf
            .secrets
            .iter()
            .find(|(n, _)| n.value == secret)
            .map(|(_, s)| s.value.egress.clone())
            .expect("secret");
        let action = wf
            .tasks
            .iter()
            .find(|t| t.value.id.value == task)
            .map(|t| t.value.action.clone())
            .expect("task");
        let permits = wf.permits.map(|p| p.value);
        (egress, action, permits)
    }

    fn sanctioned(yaml: &str, secret: &str, task: &str) -> bool {
        let (egress, action, permits) = parts(yaml, secret, task);
        is_sanctioned(secret, &egress, &action, permits.as_ref())
    }

    const HOOK: &str = "\
secrets:
  hook:
    source: env
    key: WEBHOOK
    egress:
      - to: \"nika:notify\"
        host_from_self: true
";

    #[test]
    fn empty_egress_never_sanctions() {
        let y = "nika: w\nsecrets:\n  k:\n    source: env\n    key: K\ntasks:\n  t:\n    invoke: { tool: \"nika:notify\", args: { channel: webhook, target: \"${{ secrets.k }}\", message: \"x\" } }\n";
        assert!(!sanctioned(y, "k", "t"), "default-deny");
    }

    #[test]
    fn self_url_direct_secret_is_sanctioned() {
        let y = format!(
            "nika: w\n{HOOK}tasks:\n  t:\n    invoke: {{ tool: \"nika:notify\", args: {{ channel: webhook, target: \"${{{{ secrets.hook }}}}\", message: \"hi\" }} }}\n"
        );
        assert!(sanctioned(&y, "hook", "t"));
    }

    #[test]
    fn self_url_concatenated_is_not_sanctioned() {
        // the secret is part of a larger string — not the direct URL.
        let y = format!(
            "nika: w\n{HOOK}tasks:\n  t:\n    invoke: {{ tool: \"nika:notify\", args: {{ channel: webhook, target: \"${{{{ secrets.hook }}}}/extra\", message: \"hi\" }} }}\n"
        );
        assert!(
            !sanctioned(&y, "hook", "t"),
            "concatenation breaks the self-URL"
        );
    }

    #[test]
    fn self_url_with_second_secret_in_body_is_occluded() {
        let y = "\
nika: w
secrets:
  hook:
    source: env
    key: WEBHOOK
    egress:
      - to: \"nika:notify\"
        host_from_self: true
  leaked:
    source: env
    key: OTHER
tasks:
  t:
    invoke:
      tool: \"nika:notify\"
      args:
        channel: webhook
        target: \"${{ secrets.hook }}\"
        message: \"token ${{ secrets.leaked }}\"
";
        assert!(!sanctioned(y, "hook", "t"), "non-occlusion guard fires");
    }

    #[test]
    fn cross_tool_laundering_is_not_sanctioned() {
        // egress cleared nika:fetch, but the secret is used in exec.
        let y = "\
nika: w
secrets:
  k:
    source: env
    key: K
    egress:
      - to: \"nika:fetch\"
        host: \"api.x.com\"
tasks:
  t:
    exec: { command: [\"curl\", \"-d\", \"${{ secrets.k }}\", \"api.x.com\"] }
";
        assert!(!sanctioned(y, "k", "t"), "fetch clearance ≠ exec clearance");
    }

    #[test]
    fn literal_host_match_is_sanctioned() {
        let y = "\
nika: w
secrets:
  k:
    source: env
    key: K
    egress:
      - to: \"nika:fetch\"
        host: \"api.stripe.com\"
tasks:
  t:
    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.stripe.com/v1/charges\" } }
";
        assert!(sanctioned(y, "k", "t"));
    }

    #[test]
    fn literal_host_mismatch_is_not_sanctioned() {
        let y = "\
nika: w
secrets:
  k:
    source: env
    key: K
    egress:
      - to: \"nika:fetch\"
        host: \"api.stripe.com\"
tasks:
  t:
    invoke: { tool: \"nika:fetch\", args: { url: \"https://evil.example.com/x\" } }
";
        assert!(!sanctioned(y, "k", "t"), "a cleared host ≠ every host");
    }

    #[test]
    fn derived_destination_with_host_clause_is_not_sanctioned() {
        // the url is templated — robust declass refuses (injectable).
        let y = "\
nika: w
const: { ep: \"api.stripe.com\" }
secrets:
  k:
    source: env
    key: K
    egress:
      - to: \"nika:fetch\"
        host: \"api.stripe.com\"
tasks:
  t:
    invoke: { tool: \"nika:fetch\", args: { url: \"https://${{ const.ep }}/v1/x\", headers: { Authorization: \"${{ secrets.k }}\" } } }
";
        assert!(
            !sanctioned(y, "k", "t"),
            "templated host is not author-fixed"
        );
    }

    #[test]
    fn permits_intersection_blocks_unlisted_host() {
        // egress cleared the host, but permits.net does NOT list it (L3).
        let y = "\
nika: w
permits:
  net: { http: [\"api.anthropic.com\"] }
  tools: [\"nika:fetch\"]
secrets:
  k:
    source: env
    key: K
    egress:
      - to: \"nika:fetch\"
        host: \"api.stripe.com\"
tasks:
  t:
    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.stripe.com/v1/x\", headers: { Authorization: \"${{ secrets.k }}\" } } }
";
        assert!(
            !sanctioned(y, "k", "t"),
            "egress narrows permits · it cannot widen them"
        );
    }

    #[test]
    fn permits_intersection_allows_listed_host() {
        let y = "\
nika: w
permits:
  net: { http: [\"api.stripe.com\"] }
  tools: [\"nika:fetch\"]
secrets:
  k:
    source: env
    key: K
    egress:
      - to: \"nika:fetch\"
        host: \"api.stripe.com\"
tasks:
  t:
    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.stripe.com/v1/x\", headers: { Authorization: \"${{ secrets.k }}\" } } }
";
        assert!(sanctioned(y, "k", "t"), "both layers agree on the host");
    }

    #[test]
    fn wrong_tool_id_does_not_match_l1() {
        // egress is for nika:notify but the sink is nika:fetch.
        let y = format!(
            "nika: w\n{HOOK}tasks:\n  t:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"${{{{ secrets.hook }}}}\" }} }}\n"
        );
        assert!(!sanctioned(&y, "hook", "t"), "L1 sink id must match");
    }

    #[test]
    fn host_within_permits_exact_subdomain_and_vacuous() {
        use nika_schema::types::NetPermits;
        let mut boundary = Permits::new();
        boundary.net = Some(NetPermits::new(vec![
            "api.x.com".into(),
            "*.github.com".into(),
        ]));
        let p = Some(&boundary);
        // Exact host in the allowlist is within; an unrelated host is not.
        assert!(host_within_permits(p, "api.x.com"), "exact host is within");
        assert!(
            !host_within_permits(p, "evil.com"),
            "a host absent from the net allowlist is NOT sanctioned"
        );
        // `*.suffix` matches a deeper subdomain AND the bare suffix.
        assert!(
            host_within_permits(p, "api.github.com"),
            "a subdomain is within via the `*.` wildcard"
        );
        assert!(
            host_within_permits(p, "github.com"),
            "the bare suffix is within via the `*.` wildcard"
        );
        // Suffix-attack: neither the suffix nor a subdomain → not within.
        assert!(
            !host_within_permits(p, "github.com.evil.com"),
            "an unrelated domain does not match the `*.` wildcard"
        );
        // Host comparison is case-insensitive (DNS is · the canonical matcher folds).
        assert!(
            host_within_permits(p, "API.GitHub.com"),
            "host match is case-insensitive"
        );
        // No declared net boundary → L3 vacuous (permits do not narrow the host).
        assert!(
            host_within_permits(None, "anything.example"),
            "no boundary declared → vacuously within"
        );
    }

    #[test]
    fn self_url_with_second_secret_nested_in_an_array_is_occluded() {
        // The non-occlusion guard must descend into JSON ARRAYS: a second
        // secret hidden inside an array-valued arg would ride out under the
        // trusted self-URL. Deleting the `Value::Array` walk arm lets it
        // through (wrongly sanctioned) — this asserts it stays a leak.
        let y = "\
nika: w
secrets:
  hook:
    source: env
    key: WEBHOOK
    egress:
      - to: \"nika:notify\"
        host_from_self: true
  leaked:
    source: env
    key: OTHER
tasks:
  t:
    invoke:
      tool: \"nika:notify\"
      args:
        channel: webhook
        target: \"${{ secrets.hook }}\"
        attachments:
          - \"token ${{ secrets.leaked }}\"
";
        assert!(
            !sanctioned(y, "hook", "t"),
            "a second secret nested in an array still occludes the self-URL"
        );
    }
}
