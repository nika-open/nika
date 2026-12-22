// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether a request's destination is already decided, and the one repair that names a host
//! grant.
//!
//! A `permits.net.http` grant lets a request reach a host. When the request carries a secret, the
//! grant lets that secret reach the host too, and where a secret may go is decided by the person
//! who owns it, in the secret's `egress:` rules (the owner declassifies · ADR-092). A grant also
//! widens one more reach: while a rule reads its host from the secret (`host_from_self`), written
//! in the file or taught by a repair of the same report, `permits.net.http` bounds the URL in that
//! secret at run, so a host added there is one that URL can reach. The destination of a request to
//! a host is therefore **already decided** when every secret the request carries has an `egress:`
//! rule that allows this tool and this host, and every such self-URL secret, carried by the request
//! or not, has a rule that pins this host on the sink of the rule that reads its host from it, for
//! any request, one that carries nothing included. A pin is per sink: a rule of the secret on
//! another sink says nothing of that one. A request that sends to that URL itself, through any
//! sink, is the one left out while the file writes that rule: the host it needs is the URL's own,
//! the one a written self rule hands to `permits.net.http`. A self shape the report teaches stands
//! for a `host:` pin the owner wrote, which hands nothing there, so it is never left out. A plain
//! host grant is then correct advice, for such a request only while `permits.net.http` names no
//! host: once it names one, the URL reaches only the hosts named there at run, so its note says so
//! and leaves another host to the person who owns the secret ([`Destinations::bounded_self_url`]).
//! Otherwise the repair says where the secret, or the URL, would go, gives the narrow ways, and
//! leaves the new destination to the person who owns the secret: it is never phrased as the fix,
//! and nothing writes that host on the owner's behalf.
//!
//! Every site of this crate that names a host grant asks [`Destinations::undecided`] and renders
//! its repair with [`host_grant_repair`]. The secrets a request carries are the ones the flow
//! analysis finds reaching its effect, sanctioned or not, the facts the SECRETS laws judge: a
//! value that reaches the request (its URL, query, headers, body or a multipart part), through a
//! `with:` alias, a `for_each:` item, a task's record or a `group.<name>` fold, never a guard in
//! `when:`.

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

/// Every request with the secrets it carries, the rules that decide where each secret may go,
/// and the secrets whose URL `permits.net.http` bounds at run.
pub(crate) struct Destinations<'w> {
    /// Task id → its action and every secret its request carries, none for a request that
    /// carries no secret.
    requests: BTreeMap<&'w str, (&'w RawAction, Vec<&'w str>)>,
    /// Secret name → its declared `egress:` rules.
    rules: BTreeMap<&'w str, &'w [EgressRule]>,
    /// The self-URL secrets of the report, the one set every grant site asks about.
    self_urls: Vec<SelfUrl<'w>>,
    /// The literal entries of the declared `permits.net.http`, in the order written.
    net: Vec<&'w str>,
    /// Whether the declared `permits.net.http` names a host, in any form: it then bounds at run
    /// every URL a rule reads its host from.
    bounds: bool,
}

/// A secret whose URL `permits.net.http` bounds at run, on the sink of the rule that reads its
/// host from it: a `host_from_self` rule of a secret a task sends, or the self shape the same
/// report teaches to the refusal of a request whose destination is the secret itself.
struct SelfUrl<'w> {
    /// The secret's name.
    name: &'w str,
    /// The sink of that rule.
    sink: &'w str,
    /// Whether the shape is a repair of this report rather than a rule of the file.
    taught: bool,
}

impl<'w> Destinations<'w> {
    /// Read the carried secrets from `flow`, computed over `wf`, and the self-URL secrets: the
    /// ones a rule of the file reads from, and the ones whose refusal this report repairs with
    /// the self shape ([`crate::declass::SinkHosts::teaches_self`]). That repair is decided
    /// before any grant is worded, so the set does not depend on the order the sites run in.
    pub(crate) fn of(wf: &'w RawWorkflow, flow: &FlowFacts) -> Self {
        let rules: BTreeMap<&str, &[EgressRule]> = wf
            .secrets
            .iter()
            .map(|(name, decl)| (name.value.as_str(), decl.value.egress.as_slice()))
            .collect();
        let permits = wf.permits.as_ref().map(|p| &p.value);
        let mut requests = BTreeMap::new();
        let mut taught = Vec::new();
        for (idx, task) in wf.tasks.iter().enumerate() {
            let action = &task.value.action;
            let carried: Vec<&'w str> = flow
                .effect_taints(idx)
                .filter_map(|trace| rules.get_key_value(trace.secret.as_str()))
                .map(|(name, _)| *name)
                .collect();
            for trace in flow.effect_leaks(idx).filter(|t| t.carrier().is_none()) {
                let Some((name, egress)) = rules.get_key_value(trace.secret.as_str()) else {
                    continue;
                };
                let refused = crate::declass::leak_reason(name, egress, action, permits);
                if refused == crate::declass::LeakReason::HostOnSelfDestination
                    && crate::declass::SinkHosts::of(egress, action, permits).teaches_self()
                {
                    taught.push(SelfUrl {
                        name,
                        sink: crate::declass::sink_id(action),
                        taught: true,
                    });
                }
            }
            requests.insert(task.value.id.value.as_str(), (action, carried));
        }
        let mut self_urls: Vec<SelfUrl<'w>> = rules
            .iter()
            .filter(|(name, _)| {
                requests
                    .values()
                    .any(|(_, carried)| carried.contains(*name))
            })
            .flat_map(|(name, egress)| {
                egress
                    .iter()
                    .filter(|rule| rule.host_from_self)
                    .map(|rule| SelfUrl {
                        name,
                        sink: rule.to.as_str(),
                        taught: false,
                    })
            })
            .collect();
        self_urls.extend(taught);
        let http = permits
            .and_then(|p| p.net.as_ref())
            .map(|net| net.http.as_slice())
            .unwrap_or_default();
        Self {
            requests,
            rules,
            self_urls,
            net: http
                .iter()
                .map(String::as_str)
                .filter(|entry| !entry.contains('*'))
                .collect(),
            bounds: !http.is_empty(),
        }
    }

    /// The first secret `task`'s request carries whose `egress:` does not already allow this
    /// tool and the request's destination, else the self-URL secrets a grant for this request
    /// would let reach its host ([`Self::widened_self_urls`]), for a request that carries nothing
    /// too. `None` when the destination is decided. A task this reader does not know is asked as
    /// a request whose host is not written.
    pub(crate) fn undecided(&self, task: &str) -> Option<Undecided> {
        let Some((action, carried)) = self.requests.get(task) else {
            return self.widened_self_urls(None, &[]);
        };
        let Some(name) = carried.iter().copied().find(|name| {
            let rules = self.rules.get(name).copied().unwrap_or(&[]);
            !rules.iter().any(|rule| allows(rule, name, action))
        }) else {
            return self.widened_self_urls(Some(action), carried);
        };
        let rules = self.rules.get(name).copied().unwrap_or(&[]);
        let exec_pins = match action {
            RawAction::Exec(_) => rules
                .iter()
                .filter(|rule| rule.to == crate::declass::sink_id(action))
                .filter_map(|rule| rule.host.clone())
                .collect(),
            _ => Vec::new(),
        };
        Some(Undecided {
            name: name.to_owned(),
            elsewhere: rules.iter().any(|rule| reaches_hosts(&rule.to)),
            exec_pins,
            self_urls: Vec::new(),
            through: Vec::new(),
            point: None,
        })
    }

    /// The self-URL secrets whose URL a grant for the request would let reach its host, whether the
    /// request carries them or not: no rule of the secret on the sink of its self rule pins the
    /// host the request's URL writes. A host the URL does not write (an `exec:` command, a URL
    /// built from `const:` or computed at run) is not compared, so it counts as reached. A request
    /// that sends to the URL itself, through any sink, with the shape the self rule reads
    /// ([`crate::declass::self_url_ok`]), is left out for a rule the file writes: the host it needs
    /// is that URL's own, until `permits.net.http` names one ([`Self::bounded_self_url`]). A self
    /// shape this report teaches stands for the owner's `host:` pin and
    /// is never left out. Each secret is named once, in name order, as a rule of the file when one
    /// reads its host from it, beside the sinks of those reaches and the host the request could go
    /// to instead ([`Self::admitted_host`]).
    fn widened_self_urls(&self, action: Option<&RawAction>, carried: &[&str]) -> Option<Undecided> {
        let host = action.and_then(crate::declass::literal_dest_host);
        let mut widened: Vec<(&str, bool, &str)> = self
            .self_urls
            .iter()
            .filter(|own| {
                own.taught
                    || !action.is_some_and(|action| crate::declass::self_url_ok(own.name, action))
            })
            .filter(|own| {
                let rules = self.rules.get(own.name).copied().unwrap_or(&[]);
                host.as_deref().is_none_or(|host| {
                    !rules.iter().any(|rule| {
                        rule.to == own.sink
                            && rule
                                .host
                                .as_deref()
                                .is_some_and(|pin| pin.eq_ignore_ascii_case(host))
                    })
                })
            })
            .map(|own| (own.name, own.taught, own.sink))
            .collect();
        let mut through: Vec<String> = widened.iter().map(|own| own.2.to_owned()).collect();
        through.sort_unstable();
        through.dedup();
        widened.sort_unstable();
        widened.dedup_by(|later, first| later.0 == first.0);
        let (first, _, _) = *widened.first()?;
        Some(Undecided {
            name: first.to_owned(),
            elsewhere: false,
            exec_pins: Vec::new(),
            through,
            self_urls: widened
                .into_iter()
                .map(|(name, taught, _)| (name.to_owned(), taught))
                .collect(),
            point: action.and_then(|action| self.admitted_host(action, carried)),
        })
    }

    /// The secret whose URL `task`'s request sends to itself, with the shape a rule of the file
    /// that reads its host from that secret reads ([`crate::declass::self_url_ok`]), through any
    /// sink, while `permits.net.http` names a host: at run that URL reaches only the hosts named
    /// there, so a host added for the request is one the URL can reach, whatever host the secret
    /// holds, and the note leaves it to the owner ([`bounded_self_url_note`]). `None` while no host
    /// is named, where the plain grant is the URL's own host, and for a self shape this report
    /// teaches, which [`Self::undecided`] holds.
    pub(crate) fn bounded_self_url(&self, task: &str) -> Option<&'w str> {
        if !self.bounds {
            return None;
        }
        let (action, _) = self.requests.get(task)?;
        self.self_urls
            .iter()
            .find(|own| !own.taught && crate::declass::self_url_ok(own.name, action))
            .map(|own| own.name)
    }

    /// The first literal entry of `permits.net.http` that a rule of every secret the request
    /// carries admits on the request's sink: pointing the request there widens nothing. `None`
    /// for a request that carries no secret, and for an `exec:` command, whose host check does
    /// not read.
    fn admitted_host(&self, action: &RawAction, carried: &[&str]) -> Option<String> {
        if carried.is_empty() || matches!(action, RawAction::Exec(_)) {
            return None;
        }
        let sink = crate::declass::sink_id(action);
        self.net
            .iter()
            .find(|entry| {
                carried.iter().all(|name| {
                    let rules = self.rules.get(name).copied().unwrap_or(&[]);
                    rules.iter().any(|rule| {
                        rule.to == sink
                            && !rule.host_from_self
                            && rule
                                .host
                                .as_deref()
                                .is_none_or(|pin| pin.eq_ignore_ascii_case(entry))
                    })
                })
            })
            .map(|entry| (*entry).to_owned())
    }
}

/// A secret a request carries whose destination no rule of it decides, or the secrets whose URL
/// a grant for the request would let reach its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Undecided {
    /// The secret's name: the first of `self_urls` when they are set.
    pub(crate) name: String,
    /// Whether a rule of the secret names a sink that reaches a host, so that the file already
    /// allows it a network destination; without one, the repair offers none.
    pub(crate) elsewhere: bool,
    /// The `host:` of every rule of the secret on `exec`, when the request is an `exec:` command.
    /// Check reads no host from a command, so none of them decides the destination; the repair
    /// says so when one names the host the request reaches.
    pub(crate) exec_pins: Vec<String>,
    /// The self-URL secrets the grant would let reach the request's host, in name order, each
    /// with whether its self shape is a repair of this report (`true`) rather than a rule of the
    /// file; empty when `name` is a carried secret whose own rules do not decide the
    /// destination.
    pub(crate) self_urls: Vec<(String, bool)>,
    /// The sinks of the rules that read the host of those URLs from the secret, sorted: the grant
    /// would let each URL reach the request's host through one of them; set only with
    /// `self_urls`.
    pub(crate) through: Vec<String>,
    /// A host `permits.net.http` already admits that a rule of every secret the request carries
    /// admits too, which the repair offers in place of the grant; set only with `self_urls`.
    pub(crate) point: Option<String>,
}

#[cfg(test)]
impl Undecided {
    /// The secret `name`, whose rules allow it a network destination elsewhere when `elsewhere`.
    pub(crate) fn of(name: &str, elsewhere: bool) -> Self {
        Self {
            name: name.to_owned(),
            elsewhere,
            exec_pins: Vec::new(),
            self_urls: Vec::new(),
            through: Vec::new(),
            point: None,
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

/// Whether `rule` of the secret `name` allows `action` to send it where it goes: the rule names
/// this sink, and its host clause admits the destination. A host-less rule admits every host;
/// `host_from_self` admits the destination that is the secret itself, with the shape the law
/// requires; a `host:` admits the host written literally in the request's URL, read as the judge
/// reads it ([`crate::declass::literal_dest_host`]): an `exec:` command and a URL built from
/// `const:` have none, as a URL computed at run has none.
fn allows(rule: &EgressRule, name: &str, action: &RawAction) -> bool {
    if rule.to != crate::declass::sink_id(action) {
        return false;
    }
    if rule.host_from_self {
        return crate::declass::self_url_ok(name, action);
    }
    match rule.host.as_deref() {
        None => true,
        Some(pinned) => crate::declass::literal_dest_host(action).as_deref() == Some(pinned),
    }
}

/// Whether the rules of the secret `name` pin the hosts `sends` reach. Only a rule that allows one
/// of them counts: a `host:` no send uses pins nothing, and a host-less rule a send uses admits
/// every host, whatever stands beside it.
pub(crate) fn pinned(rules: &[EgressRule], name: &str, sends: &[&RawAction]) -> bool {
    let used: Vec<&EgressRule> = (rules.iter())
        .filter(|rule| sends.iter().any(|send| allows(rule, name, send)))
        .collect();
    used.iter().any(|rule| rule.host.is_some())
        && (used.iter()).all(|rule| rule.host.is_some() || rule.host_from_self)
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
/// narrow wording of [`undecided_host_repair`]; a tool grant the site also names stays plain.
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
        (HostGrant::Literal(host), Some(undecided)) => {
            undecided_host_repair(task, undecided, Some(host))
        }
        (HostGrant::WithTool { tool, host }, Some(undecided)) => format!(
            "add \"{tool}\" to permits.tools; {}",
            undecided_host_repair(task, undecided, host)
        ),
        (HostGrant::Computed { host }, Some(undecided)) => {
            undecided_host_repair(task, undecided, host)
        }
    }
}

/// Where the secret would go, the narrow ways first, and the new destination left to the
/// person who owns the secret, in second position and never as an instruction: it is not the
/// grant idiom (`add "<host>" to permits.net.http`), so no repair loop applies it. Another
/// destination is offered only when a rule of the secret allows it one on the network. `host` is
/// `None` for a host the request computes at run. When a rule of the secret on `exec` names that
/// host, the repair says why it decides nothing, in the words of the `exec:` leak's repair. For
/// the secrets whose URL the grant would let reach the host (`self_urls`), it is
/// [`self_url_repair`].
pub(crate) fn undecided_host_repair(
    task: &str,
    undecided: &Undecided,
    host: Option<&str>,
) -> String {
    let name = &undecided.name;
    let named_on_exec = host.is_some_and(|host| {
        undecided
            .exec_pins
            .iter()
            .any(|pin| pin.eq_ignore_ascii_case(host))
    });
    let why = if named_on_exec {
        format!(
            "which a rule of that secret on `exec` names, but check reads no host from an `exec:` \
             command, so the `host:` of a rule of `secrets.{name}` on `exec` clears no request \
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
    if !undecided.self_urls.is_empty() {
        return self_url_repair(task, undecided, &to, &that);
    }
    format!(
        "`{task}` would send `secrets.{name}` to {to}, {why}: {elsewhere}take the secret out \
         of this request. Letting {that} receive `secrets.{name}` is a decision for the person \
         who owns that secret"
    )
}

/// The repair of a grant that would let the URL in each of `undecided.self_urls` reach the
/// request's host (`to`, `that` once named): `permits.net.http` bounds that URL at run, whether a
/// rule of the file reads its host from the secret or the repair this check prints for it does.
/// The narrow way comes first: another host, only when a rule of every secret the request
/// carries admits it there (`point`), else the grant kept as it is. That reach, through the sinks
/// of those rules (`through`), is left to the person who owns each secret.
fn self_url_repair(task: &str, undecided: &Undecided, to: &str, that: &str) -> String {
    let named: Vec<String> = undecided
        .self_urls
        .iter()
        .map(|(name, _)| format!("`secrets.{name}`"))
        .collect();
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    let urls = listed(&named);
    let taught = undecided.self_urls.iter().any(|(_, taught)| *taught);
    let (bound, reach, owners) = match undecided.self_urls.as_slice() {
        [(name, _)] => (
            format!(
                "the URL in {urls}, whose rule reads its host from the secret \
                 (`host_from_self`){}",
                if taught {
                    " once the repair this check prints for it is applied"
                } else {
                    ""
                }
            ),
            "that URL",
            format!("the person who owns `secrets.{name}`"),
        ),
        _ => (
            format!(
                "the URLs in {urls}, whose rules read their host from the secret \
                 (`host_from_self`){}",
                if taught {
                    ", in the file or once the repairs this check prints are applied"
                } else {
                    ""
                }
            ),
            "those URLs",
            "the people who own those secrets".to_owned(),
        ),
    };
    let through: Vec<String> = undecided
        .through
        .iter()
        .map(|sink| format!("`{sink}`"))
        .collect();
    let through: Vec<&str> = through.iter().map(String::as_str).collect();
    let through = listed(&through);
    let letting = if named.len() == 1 {
        "the URL"
    } else {
        "the URLs"
    };
    let narrow = match &undecided.point {
        Some(host) => format!(
            "Point `{task}` at {host}, a host `permits.net.http` already admits, or restructure"
        ),
        None => "Keep `permits.net.http` as it is, or restructure".to_owned(),
    };
    format!(
        "`{task}` needs {to} in `permits.net.http`, which also bounds at run {bound}: adding \
         {that} there would let {reach} reach it. {narrow}. Letting {letting} in {urls} reach \
         {that} through {through} is a decision for {owners}"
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

/// The note `--infer-permits` prints for a request that sends to the URL in the secret `name`
/// itself while `permits.net.http` bounds it ([`Destinations::bounded_self_url`]): the URL reaches
/// only the hosts named there, and another is the decision of the person who owns the secret.
pub(crate) fn bounded_self_url_note(task: &str, name: &str) -> String {
    format!(
        "`{task}` sends to the URL in `secrets.{name}` itself, whose rule reads its host from \
         the secret (`host_from_self`): at run that URL reaches only the hosts \
         `permits.net.http` names. Adding another host there is a decision for the person who \
         owns `secrets.{name}`; no host is inferred for it"
    )
}

/// The note `--infer-permits` prints for a host it leaves out: the same words, and that the host
/// was not written (`None`: a host computed at run, which no inference writes).
pub(crate) fn withheld_host_note(task: &str, undecided: &Undecided, host: Option<&str>) -> String {
    let repair = undecided_host_repair(task, undecided, host);
    match host {
        Some(host) => format!("{repair}; `{host}` is not inferred"),
        None => format!("{repair}; no host is inferred for it"),
    }
}
