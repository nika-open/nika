// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether a request's destination is already decided, and the one repair that names a host
//! grant.
//!
//! A `permits.net.http` grant lets a request reach a host. When the request carries a secret,
//! the grant lets that secret reach the host too, and where a secret may go is decided by the
//! person who owns it, in the secret's `egress:` rules (the owner declassifies · ADR-092). So
//! the destination of a request to a host is **already decided** when every secret the request
//! carries has an `egress:` rule that allows this tool and this host, and no other secret the
//! file uses reads its host from its own URL (`host_from_self`) without a rule that pins this
//! host: `permits.net.http` bounds that URL at run, so the grant would let it reach the host too.
//! A plain host grant is then correct advice. Otherwise the repair says where the secret would
//! go, gives the two narrow
//! ways (a destination the file already allows for that secret, or the secret out of the
//! request), and leaves the new destination to the owner of the secret: it is never phrased as
//! the fix, and nothing writes that host on the owner's behalf.
//!
//! Every site that names a host grant asks [`Destinations::undecided`] and renders its repair
//! with [`host_grant_repair`]. The secrets a request carries are the ones the flow analysis finds
//! reaching its effect, sanctioned or not, the facts the SECRETS laws judge: a value that reaches
//! the request (its URL, query, headers, body or a multipart part), through a `with:` alias, a
//! `for_each:` item, a task's record or a `group.<name>` fold, never a guard in `when:`.

use std::collections::BTreeMap;

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_schema::types::EgressRule;

use crate::flow::{FlowFacts, analyze_flow};

/// The flow facts of `wf` on its own, for a reader outside `check`: the analyzer's waves order
/// the sweeps when the file has an order, declaration order otherwise (the order decides how
/// fast the facts settle, never what they are).
pub(crate) fn facts_of(wf: &RawWorkflow) -> FlowFacts {
    let waves = crate::analyzer::analyze(wf)
        .map(|analyzed| analyzed.topo_waves)
        .unwrap_or_default();
    analyze_flow(wf, &waves)
}

/// The requests that carry a secret, and the rules that decide where each secret may go.
pub(crate) struct Destinations<'w> {
    /// Task id → its action and every secret its request carries.
    requests: BTreeMap<&'w str, (&'w RawAction, Vec<&'w str>)>,
    /// Secret name → its declared `egress:` rules.
    rules: BTreeMap<&'w str, &'w [EgressRule]>,
}

impl<'w> Destinations<'w> {
    /// Read the carried secrets from `flow`, computed over `wf`.
    pub(crate) fn of(wf: &'w RawWorkflow, flow: &FlowFacts) -> Self {
        let rules: BTreeMap<&str, &[EgressRule]> = wf
            .secrets
            .iter()
            .map(|(name, decl)| (name.value.as_str(), decl.value.egress.as_slice()))
            .collect();
        let mut requests = BTreeMap::new();
        for (idx, task) in wf.tasks.iter().enumerate() {
            let carried: Vec<&'w str> = flow
                .effect_taints(idx)
                .filter_map(|trace| rules.get_key_value(trace.secret.as_str()))
                .map(|(name, _)| *name)
                .collect();
            if !carried.is_empty() {
                requests.insert(task.value.id.value.as_str(), (&task.value.action, carried));
            }
        }
        Self { requests, rules }
    }

    /// The first secret `task`'s request carries whose `egress:` does not already allow this
    /// tool and the request's destination, else the secret whose URL a grant for this request
    /// would let reach its host ([`Self::widened_self_url`]). `None` when the destination is
    /// decided.
    pub(crate) fn undecided(&self, task: &str) -> Option<Undecided> {
        let (action, carried) = self.requests.get(task)?;
        let Some(secret) = carried.iter().copied().find(|secret| {
            let rules = self.rules.get(secret).copied().unwrap_or(&[]);
            !rules.iter().any(|rule| allows(rule, secret, action))
        }) else {
            return self.widened_self_url(action, carried);
        };
        let rules = self.rules.get(secret).copied().unwrap_or(&[]);
        let exec_pins = match action {
            RawAction::Exec(_) => rules
                .iter()
                .filter(|rule| rule.to == crate::declass::sink_id(action))
                .filter_map(|rule| rule.host.clone())
                .collect(),
            _ => Vec::new(),
        };
        Some(Undecided {
            secret: secret.to_owned(),
            elsewhere: rules.iter().any(|rule| reaches_hosts(&rule.to)),
            exec_pins,
            self_url: false,
        })
    }

    /// A secret the request does not carry, which a task of the file uses, with a rule that reads
    /// its host from the secret (`host_from_self`). `permits.net.http` bounds that URL at run, so
    /// a grant for this request lets it reach the request's host, unless a rule of that secret on
    /// the same sink pins the host the request's URL writes. A host the URL does not write (an
    /// `exec:` command, a URL built from `const:` or computed at run) is not compared, so it
    /// counts as reached.
    fn widened_self_url(&self, action: &RawAction, carried: &[&str]) -> Option<Undecided> {
        let host = crate::declass::literal_dest_host(action);
        let used = |name: &'w str| {
            self.requests
                .values()
                .any(|(_, secrets)| secrets.contains(&name))
        };
        let (secret, _) = self.rules.iter().find(|(name, rules)| {
            !carried.contains(name)
                && used(name)
                && rules.iter().filter(|rule| rule.host_from_self).any(|own| {
                    host.as_deref().is_none_or(|host| {
                        !rules.iter().any(|rule| {
                            rule.to == own.to
                                && rule
                                    .host
                                    .as_deref()
                                    .is_some_and(|pin| pin.eq_ignore_ascii_case(host))
                        })
                    })
                })
        })?;
        Some(Undecided {
            secret: (*secret).to_owned(),
            elsewhere: false,
            exec_pins: Vec::new(),
            self_url: true,
        })
    }
}

/// A secret a request carries whose destination no rule of it decides, or a secret whose URL a
/// grant for the request would let reach its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Undecided {
    /// The secret's name.
    pub(crate) secret: String,
    /// Whether a rule of the secret names a sink that reaches a host, so that the file already
    /// allows it a network destination; without one, the repair offers none.
    pub(crate) elsewhere: bool,
    /// The `host:` of every rule of the secret on `exec`, when the request is an `exec:` command.
    /// Check reads no host from a command, so none of them decides the destination; the repair
    /// says so when one names the host the request reaches.
    pub(crate) exec_pins: Vec<String>,
    /// Whether `secret` is not one the request carries but one whose rule reads its host from the
    /// secret (`host_from_self`): `permits.net.http` bounds that URL at run, so the grant would
    /// let it reach the request's host.
    pub(crate) self_url: bool,
}

#[cfg(test)]
impl Undecided {
    /// `secret`, whose rules allow it a network destination elsewhere when `elsewhere`.
    pub(crate) fn of(secret: &str, elsewhere: bool) -> Self {
        Self {
            secret: secret.to_owned(),
            elsewhere,
            exec_pins: Vec::new(),
            self_url: false,
        }
    }
}

/// Whether a rule's sink can address a host: a network builtin, or an agent (its tools reach the
/// net grant).
fn reaches_hosts(to: &str) -> bool {
    to == "agent"
        || matches!(
            nika_cap::builtin_effect(to, None),
            Some(nika_cap::BuiltinEffect::Net { .. })
        )
}

/// Whether `rule` of `secret` allows `action` to send it where it goes: the rule names this
/// sink, and its host clause admits the destination. A host-less rule admits every host;
/// `host_from_self` admits the destination that is the secret itself, with the shape the law
/// requires; a `host:` admits the host written literally in the request's URL, read as the
/// judge reads it ([`crate::declass::literal_dest_host`]): an `exec:` command and a URL built
/// from `const:` have none, as a URL computed at run has none.
fn allows(rule: &EgressRule, secret: &str, action: &RawAction) -> bool {
    if rule.to != crate::declass::sink_id(action) {
        return false;
    }
    if rule.host_from_self {
        return crate::declass::self_url_ok(secret, action);
    }
    match rule.host.as_deref() {
        None => true,
        Some(pinned) => crate::declass::literal_dest_host(action).as_deref() == Some(pinned),
    }
}

/// The shape of a repair that names a host grant, as each site words it when the destination
/// is decided.
#[derive(Debug, Clone, Copy)]
pub(crate) enum HostGrant<'a> {
    /// A literal host outside `permits.net.http`.
    Literal(&'a str),
    /// No `permits:` block: the tool grant, then the host of the literal URL.
    WithTool {
        /// The tool `permits.tools` must name.
        tool: &'a str,
        /// The literal URL's host, when it parses.
        host: Option<&'a str>,
    },
    /// A host computed at run under a `permits.net.http` that grants none; `host` is its
    /// authority when a literal prefix names it.
    Computed {
        /// The literal authority, when the URL's prefix closes it.
        host: Option<&'a str>,
    },
}

/// The tail of the grant idiom for a host, `add "<host>" to permits.net.http`.
const NET_GRANT: &str = " to permits.net.http";

/// The host a repair adds to `permits.net.http` when it is the grant idiom [`host_grant_repair`]
/// prints for a literal host, the one wording a repair loop applies by itself.
pub(crate) fn granted_host(fix: &str) -> Option<&str> {
    fix.strip_prefix("add \"")?
        .strip_suffix(NET_GRANT)?
        .strip_suffix('"')
}

/// The grant for a host computed at run, once its destination is decided.
const COMPUTED_HOST_GRANT: &str = "add the host to permits.net.http (a secret-borne webhook \
                                   still needs its host named: `egress:` sanctions the FLOW, \
                                   permits.net.http grants the CAPABILITY · spec 01-envelope §③)";

/// The one repair for a request `permits.net.http` does not let reach its host. Decided
/// (`undecided` is `None`): the grant, in the idiom a repair loop applies. Undecided: the
/// narrow wording of [`secret_host_repair`]; a tool grant the site also names stays plain.
pub(crate) fn host_grant_repair(
    task: &str,
    grant: HostGrant<'_>,
    undecided: Option<&Undecided>,
) -> String {
    match (grant, undecided) {
        (HostGrant::Literal(host), None) => format!("add \"{host}\"{NET_GRANT}"),
        (HostGrant::WithTool { tool, .. }, None) => {
            format!("add \"{tool}\" to permits.tools and the host to permits.net.http")
        }
        (HostGrant::Computed { .. }, None) => COMPUTED_HOST_GRANT.to_owned(),
        (HostGrant::Literal(host), Some(secret)) => secret_host_repair(task, secret, Some(host)),
        (HostGrant::WithTool { tool, host }, Some(secret)) => format!(
            "add \"{tool}\" to permits.tools; {}",
            secret_host_repair(task, secret, host)
        ),
        (HostGrant::Computed { host }, Some(secret)) => secret_host_repair(task, secret, host),
    }
}

/// Where the secret would go, the narrow ways first, and the new destination left to the
/// person who owns the secret, in second position and never as an instruction: it is not the
/// grant idiom (`add "<host>" to permits.net.http`), so no repair loop applies it. Another
/// destination is offered only when a rule of the secret allows it one on the network. `host` is
/// `None` for a host the request computes at run. When a rule of the secret on `exec` names that
/// host, the repair says why it decides nothing, in the words of the `exec:` leak's repair. For
/// a secret whose URL the grant would let reach the host (`self_url`), it says so, and leaves
/// that reach to the person who owns that secret.
pub(crate) fn secret_host_repair(task: &str, undecided: &Undecided, host: Option<&str>) -> String {
    let secret = &undecided.secret;
    let named_on_exec = host.is_some_and(|host| {
        undecided
            .exec_pins
            .iter()
            .any(|pin| pin.eq_ignore_ascii_case(host))
    });
    let why = if named_on_exec {
        format!(
            "which a rule of that secret on `exec` names, but check reads no host from an `exec:` \
             command, so the `host:` of a rule of `secrets.{secret}` on `exec` clears no request \
             `{task}` sends"
        )
    } else {
        "which no `egress:` rule of that secret allows".to_owned()
    };
    let elsewhere = if undecided.elsewhere {
        "send it to a destination the file already allows for that secret, or "
    } else {
        ""
    };
    let (to, that) = match host {
        Some(host) => (host.to_owned(), host.to_owned()),
        None => (
            "the host it computes at run".to_owned(),
            "that host".to_owned(),
        ),
    };
    if undecided.self_url {
        return format!(
            "`{task}` needs {to} in `permits.net.http`, which also bounds at run the URL in \
             `secrets.{secret}`, whose rule reads its host from the secret (`host_from_self`): \
             adding {that} there would let that URL reach it. Point `{task}` at a host \
             `permits.net.http` already admits, or restructure. Letting the URL in \
             `secrets.{secret}` reach {that} is a decision for the person who owns \
             `secrets.{secret}`"
        );
    }
    format!(
        "`{task}` would send `secrets.{secret}` to {to}, {why}: {elsewhere}take the secret out \
         of this request. Letting {that} receive `secrets.{secret}` is a decision for the person \
         who owns that secret"
    )
}

/// `a`, `a and b`, `a, b and c`: the hosts of a repair, in the order given.
pub(crate) fn listed(hosts: &[&str]) -> String {
    match hosts {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// The note `--infer-permits` prints for a host it leaves out: the same words, and that the host
/// was not written (`None`: a host computed at run, which no inference writes).
pub(crate) fn withheld_host_note(task: &str, undecided: &Undecided, host: Option<&str>) -> String {
    let repair = secret_host_repair(task, undecided, host);
    match host {
        Some(host) => format!("{repair}; `{host}` is not inferred"),
        None => format!("{repair}; no host is inferred for it"),
    }
}
