// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Every SECRETS repair, judged on its whole text. The match over the leak
//! reasons has no wildcard arm: a new reason does not compile until its
//! repair is written and judged here.

use super::{SecretLeak, carried_fix, leak_fix};
use crate::declass::{LeakReason, SinkHosts};

/// What would widen a secret's reach if an author or a repair loop applied
/// it: the grant idiom, a new `egress:` sink, a new `host:` rule, a
/// `host_from_self` that lets the URL in the secret reach what the network
/// grant admits. The grant idiom widens nothing when every rule it needs is
/// already declared: the one reason that prints it, a host the rule clears
/// and `permits.net.http` refuses, is judged on its own below; so is the self
/// shape under a grant that names only the pinned host.
const WIDENINGS: [&str; 4] = [
    "add \"",
    "to: \"",
    "host: \"",
    "write `host_from_self: true`",
];

/// The rule of `secrets.token` on the sink pins crm.example.com, and `permits.net.http` admits
/// other.example.com.
fn hosts() -> SinkHosts {
    SinkHosts {
        pinned: vec!["crm.example.com".to_owned()],
        net: Some(vec!["other.example.com".to_owned()]),
        granted: Vec::new(),
        exec_url: true,
    }
}

fn leak(reason: LeakReason) -> SecretLeak {
    SecretLeak {
        task: "push".to_owned(),
        secret: "token".to_owned(),
        // A path argument's leak names its field (`invoke.args.path`).
        sink: if matches!(reason, LeakReason::ToolPath) {
            "invoke.args.path"
        } else {
            "invoke"
        },
        sink_id: "nika:fetch".to_owned(),
        trace: "secrets.token → with.t → push".to_owned(),
        reason,
        carrier: None,
        origin: None,
        undecided: None,
        hosts: hosts(),
    }
}

/// The repair each reason prints for task `push` and `secrets.token`.
fn judged(reason: &LeakReason) -> &'static str {
    match reason {
        LeakReason::NoEgress => {
            "fix: `secrets.token` declares no `egress:`, so it may reach no effect — remove the \
             reference from `push`, or restructure; clearing a sink is a decision made on the \
             secret itself (`nika explain NIKA-SEC-006`)"
        }
        LeakReason::SinkNotCleared { .. } => {
            "fix: keep the `egress:` of `secrets.token` as it is — it does not clear \
             `nika:write`; remove the reference from `push`, or restructure so the secret \
             reaches only the sinks it is cleared for"
        }
        LeakReason::HostMismatch { .. } => {
            "fix: `push` sends to other.example.com, but the rules of `secrets.token` on \
             `nika:fetch` clear crm.example.com — point `push` at crm.example.com, or restructure"
        }
        LeakReason::CapabilityMissing { .. } => "fix: add \"crm.example.com\" to permits.net.http",
        LeakReason::DerivedDestination => {
            "fix: the destination is derived (`${{ }}`-built), so the rule's `host:` cannot \
             match it — write the cleared host literally in the URL, or restructure"
        }
        LeakReason::ExecDestination => {
            "fix: check reads no host from an `exec:` command, so the `host:` of a rule of \
             `secrets.token` on `exec` clears no request `push` sends — keep the rule as it is \
             and take the secret out of `push`, or restructure. Sending the request with \
             `nika:fetch` to its URL needs `nika:fetch` in `permits.tools` and a rule of that \
             secret on `nika:fetch` in place of the one on `exec`: moving `secrets.token` to \
             that sink is a decision for the person who owns it"
        }
        LeakReason::ConstDestination => {
            "fix: the URL of `push` takes its host from `const:`, and a rule's `host:` is \
             compared only with a host written in the URL — write the URL literally in `push`, \
             or restructure"
        }
        LeakReason::HostOnSelfDestination => {
            "fix: the destination is `secrets.token` itself, so no `host:` literal can match \
             it, and `host_from_self` on that rule would let the URL in the secret reach \
             other.example.com, which no rule of that secret pins: keep the rule as it is and \
             take the secret out of `push`, or restructure. Letting the URL in `secrets.token` \
             reach other.example.com is a decision for the person who owns `secrets.token`"
        }
        LeakReason::SelfShapeBroken => {
            "fix: `host_from_self` needs the destination to be exactly `${{ secrets.token }}` \
             with no other secret in the payload (the non-occlusion guard)"
        }
        LeakReason::ModelRoute => {
            "fix: a model is a route, not a secret, and no `egress:` rule clears \
             `secrets.token` in `model:` — name the model there, or read it from `inputs:` or \
             `const:` (`model: \"${{ inputs.model }}\"`)"
        }
        LeakReason::WorkingDirectory => {
            "fix: a working directory is a path, not a secret, and no `egress:` rule clears \
             `secrets.token` in `cwd:` — name the directory there, or read it from `inputs:` or \
             `const:` (`cwd: \"${{ inputs.dir }}\"`)"
        }
        LeakReason::ImageSavePath => {
            "fix: an image's path is a path, not a secret, and no `egress:` rule clears \
             `secrets.token` in `images.save:` — name the path there, or read it from `inputs:` \
             or `const:` (`save: \"./out/${{ inputs.name }}.png\"`)"
        }
        LeakReason::ToolPath => {
            "fix: a path is a route, not a secret, and no `egress:` rule clears `secrets.token` \
             in `args.path:` — name the path there, or read it from `inputs:` or `const:`"
        }
    }
}

#[test]
fn every_leak_reason_repairs_without_widening_the_secret() {
    for reason in [
        LeakReason::NoEgress,
        LeakReason::SinkNotCleared {
            sink: "nika:write".to_owned(),
        },
        LeakReason::HostMismatch {
            declared: "crm.example.com".to_owned(),
            actual: "other.example.com".to_owned(),
        },
        LeakReason::CapabilityMissing {
            host: "crm.example.com".to_owned(),
        },
        LeakReason::DerivedDestination,
        LeakReason::ExecDestination,
        LeakReason::ConstDestination,
        LeakReason::HostOnSelfDestination,
        LeakReason::SelfShapeBroken,
        LeakReason::ModelRoute,
        LeakReason::WorkingDirectory,
        LeakReason::ImageSavePath,
        LeakReason::ToolPath,
    ] {
        let text = leak_fix(&leak(reason.clone()), &crate::ConnectionLane::default());
        assert!(
            text == judged(&reason),
            "{reason:?}: the repair is the judged one"
        );
        if matches!(reason, LeakReason::CapabilityMissing { .. }) {
            // The rule already clears crm.example.com for this tool: granting
            // that host is the decided destination, not a new one.
            continue;
        }
        for widening in WIDENINGS {
            assert!(
                !text.contains(widening),
                "{reason:?} · {widening}: the repair names no widening"
            );
        }
    }
}

#[test]
fn a_host_grant_comes_after_the_narrow_ways_and_names_no_instruction() {
    // `token` is cleared for crm.example.com, and the same request carries
    // `other`, which no rule lets go there: the grant would send `other`.
    let mut both = leak(LeakReason::CapabilityMissing {
        host: "crm.example.com".to_owned(),
    });
    both.undecided = Some(crate::destination::Undecided::of("other", true));
    let text = leak_fix(&both, &crate::ConnectionLane::default());
    assert!(
        text == "fix: `push` would send `secrets.other` to crm.example.com, which no `egress:` \
                 rule of that secret allows: send it to a destination the file already allows \
                 for that secret, or take the secret out of this request. Letting \
                 crm.example.com receive `secrets.other` is a decision for the person who owns \
                 that secret",
        "a request carrying a second secret no rule clears gets the narrow repair"
    );
    for widening in WIDENINGS {
        assert!(
            !text.contains(widening),
            "the narrow repair names no `{widening}`"
        );
    }
    let narrow = text.find("take the secret out of this request");
    let grant = text.find("is a decision for the person who owns that secret");
    assert!(
        narrow.is_some() && grant.is_some() && narrow < grant,
        "the narrow ways come before the grant"
    );
    let grant_sentence = text.rsplit(". ").next().unwrap_or_default();
    assert!(
        grant_sentence.starts_with("Letting "),
        "the last sentence leaves the grant to the owner"
    );
}

#[test]
fn a_carried_secret_keeps_its_rule_whatever_the_reason() {
    let mut carried = leak(LeakReason::CapabilityMissing {
        host: "crm.example.com".to_owned(),
    });
    carried.carrier = Some("login".to_owned());
    let text = leak_fix(&carried, &crate::ConnectionLane::default());
    assert!(
        text == carried_fix("push", "token", "login", None),
        "a carried secret is told to keep its rule"
    );
    assert!(
        text.starts_with(
            "fix: keep the `egress:` of `secrets.token` as it is — `push` reads the record of \
             `login`, which received the secret"
        ),
        "the repair names the record that carried the secret"
    );
    for widening in WIDENINGS {
        assert!(
            !text.contains(widening),
            "{widening}: the repair of a carried secret names no widening"
        );
    }
}

/// A secret that rode two records is named at both: the record the task reads, and the task
/// that received the secret, which the record it reads never did.
#[test]
fn a_secret_carried_through_two_records_names_the_task_that_received_it() {
    let mut carried = leak(LeakReason::CapabilityMissing {
        host: "crm.example.com".to_owned(),
    });
    carried.carrier = Some("pick".to_owned());
    carried.origin = Some("login".to_owned());
    let text = leak_fix(&carried, &crate::ConnectionLane::default());
    assert_eq!(
        text,
        "fix: keep the `egress:` of `secrets.token` as it is — `push` reads the record of \
         `pick`, which carries the record of `login`, the task that received the secret, and \
         every field of that record (`.status` too) carries it. Bind it in `with:` and test it \
         only in `when:` (a guard is not an argument), or order `push` with \
         `after: { pick: success }` and pass a literal; otherwise restructure so `push` does \
         not read `pick`"
    );
    carried.origin = Some("pick".to_owned());
    assert_eq!(
        leak_fix(&carried, &crate::ConnectionLane::default()),
        carried_fix("push", "token", "pick", None),
        "one record: the task read is the one that received the secret"
    );
}

/// A secret in a route is refused whatever its `egress:`, however it got there: the route's
/// repair wins over the repair for a record that carried the secret.
#[test]
fn a_route_keeps_its_repair_when_a_record_carried_the_secret() {
    for reason in [
        LeakReason::ModelRoute,
        LeakReason::WorkingDirectory,
        LeakReason::ImageSavePath,
        LeakReason::ToolPath,
    ] {
        let mut carried = leak(reason.clone());
        carried.carrier = Some("login".to_owned());
        assert!(
            leak_fix(&carried, &crate::ConnectionLane::default()) == judged(&reason),
            "{reason:?}: the route keeps its repair"
        );
    }
}

/// The self shape lets the URL in the secret reach what `permits.net.http` admits: it is taught
/// only when that grant names the pinned host and nothing else, and otherwise the repair names
/// what it would open.
#[test]
fn the_self_shape_is_taught_only_when_the_network_grant_is_the_pin() {
    let mut pinned = leak(LeakReason::HostOnSelfDestination);
    pinned.hosts.net = Some(vec!["CRM.example.com".to_owned()]);
    assert!(
        leak_fix(&pinned, &crate::ConnectionLane::default())
            == "fix: the destination is `secrets.token` itself, so no `host:` literal can match it \
                — on that rule, write `host_from_self: true` in place of `host:` and keep the host \
                in `permits.net.http`, which bounds the URL at run: a host added there later is \
                one the URL in the secret can reach",
        "the self shape is taught when the grant is the pin"
    );
    for (net, reach) in [
        (
            Some(vec!["crm.example.com", "*.example.com"]),
            "*.example.com",
        ),
        (
            Some(vec!["a.example.com", "b.example.com"]),
            "a.example.com and b.example.com",
        ),
        (
            Some(vec![]),
            "whatever host `permits.net.http` comes to admit (it admits none)",
        ),
        (None, "any host (the file declares no `permits:` block)"),
    ] {
        let mut wider = leak(LeakReason::HostOnSelfDestination);
        wider.hosts.net = net.map(|n| n.into_iter().map(str::to_owned).collect());
        let text = leak_fix(&wider, &crate::ConnectionLane::default());
        assert!(
            text.contains(&format!("reach {reach}, which no rule"))
                && text.ends_with("is a decision for the person who owns `secrets.token`"),
            "{reach}: the repair names the reach and leaves it to the owner"
        );
        for widening in WIDENINGS {
            assert!(
                !text.contains(widening),
                "{reach} · {widening}: the repair names no widening"
            );
        }
    }
    // The grant names only the pin, and another repair of the same report grants a second host:
    // applied together, the self shape would open it.
    let mut beside = pinned.clone();
    beside.hosts.granted = vec!["api.example.com".to_owned()];
    let text = leak_fix(&beside, &crate::ConnectionLane::default());
    assert!(
        text.contains(
            "reach api.example.com once the grants this check prints are added to \
             `permits.net.http`, which no rule"
        ) && text.ends_with("is a decision for the person who owns `secrets.token`"),
        "a grant beside the pin is named and left to the owner"
    );
    for widening in WIDENINGS {
        assert!(
            !text.contains(widening),
            "{widening}: the repair beside the pin names no widening"
        );
    }
}

/// The host a repair grants is read back from the one idiom the grant prints, and from nothing
/// else.
#[test]
fn the_granted_host_is_read_from_the_grant_idiom_only() {
    use crate::destination::{HostGrant, granted_host, host_grant_repair};
    let plain = host_grant_repair("push", HostGrant::Literal("api.example.com"), None);
    assert!(
        granted_host(&plain) == Some("api.example.com"),
        "the plain grant idiom names its host"
    );
    for other in [
        "add \"nika:fetch\" to permits.tools",
        "add \"nika:fetch\" to permits.tools and the host to permits.net.http",
        "add the host to permits.net.http",
        "add \"api.example.com\" to permits.net.http, or restructure",
    ] {
        assert_eq!(granted_host(other), None, "{other}");
    }
}
