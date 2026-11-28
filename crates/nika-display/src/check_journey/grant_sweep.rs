// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One rule for every network grant. While a rule reads its host from the secret
//! (`host_from_self`), `permits.net.http` bounds that URL at run, so a host added there is one
//! the URL can reach. Beside each kind of request, every grant a report prints and the self shape
//! it teaches are applied, then the file is checked again, for three rounds at most: no round
//! that leaves the URL read from the secret adds a host to `permits.net.http` other than the
//! URL's own, since no rule of it pins one, and in a file whose rule starts pinned, other than
//! that pin, through every round: the self shape the check teaches stands for the pin.
//!
//! The shapes it covers: `page` sends to the URL in `secrets.hook`, whose rule on `nika:notify`
//! reads its host from the secret, pins hooks.example.com or names no host, beside one request of
//! [`KINDS`] (four of which add a rule of `hook` on `nika:fetch`), under the grant
//! `["hooks.example.com"]`, a grant that names no host, or no `permits:` block. The URL in
//! `secrets.hook` is taken to be on hooks.example.com, then on off.example.com, a host the pinned
//! rule refuses, and a host computed at run on api.example.com. The grants it applies: the grant
//! idiom `add "<host>" to permits.net.http` anywhere in the console or a finding; a finding's grant
//! of the tool and the host, and its grant of a host computed at run, each the host of that
//! finding's request; the hosts of the `--infer-permits` block, and its notes and those of the
//! report's `permits.notes` that ask for a host resolved at run, the host of that note's request.
//! It does not cover a URL built from more than the secret, two self-URL secrets, an `agent:`
//! request, or a refusal printed at run.

use nika_check::{CheckReport, check};
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

use crate::check_render::{ModelsAudit, RepairTarget, VerdictLayers, render};
use crate::theme::Theme;

/// How the one rule of `hook` on `nika:notify` reads the host of the URL `page` sends to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hook {
    /// `host_from_self: true`, written in the file.
    FromSelf,
    /// `host: "hooks.example.com"`, which check refuses on a URL that is the secret and repairs
    /// with the self shape.
    Pinned,
    /// No host clause, which a SECRETS row narrows to the self shape.
    Open,
}

/// The host the URL in `secrets.hook` is taken to be on, and the host the pinned rule names.
const SELF_HOST: &str = "hooks.example.com";

/// The host the URL in `secrets.hook` is taken to be on when it is off the pin.
const OFF_HOST: &str = "off.example.com";

/// The request beside `page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// `send` carries `token`, whose rule pins api.example.com, which the grant refuses.
    PinnedRule,
    /// `send` carries `token`, whose rule names `nika:fetch` with no host.
    OpenRule,
    /// `get` carries nothing.
    Bare,
    /// `run` runs `curl` on a URL whose host is written.
    Exec,
    /// `probe` reaches a loopback host, which only an exact grant admits.
    Loopback,
    /// `send` carries `hook` itself to api.other.com, which a second rule of `hook`, on
    /// `nika:fetch` with no host, allows.
    Carrier,
    /// `get` reaches a host computed at run from `inputs.h`.
    Computed,
    /// `ping` fetches the URL in `secrets.hook` itself, which a second rule of `hook`, on
    /// `nika:fetch` with the host clause of the first, allows.
    Ping,
    /// `run` runs `curl` on a URL whose host is computed at run from `inputs.h`.
    ExecComputed,
    /// `ping` fetches the URL in `secrets.hook` itself, which a second rule of `hook`, on
    /// `nika:fetch` with no host, allows.
    OpenPing,
    /// `ping` fetches the URL in `secrets.hook` itself under a second rule of `hook`, on
    /// `nika:fetch`, that reads its host from the secret whatever the shape of the first.
    SelfPing,
}

const KINDS: [Beside; 11] = [
    Beside::PinnedRule,
    Beside::OpenRule,
    Beside::Bare,
    Beside::Exec,
    Beside::Loopback,
    Beside::Carrier,
    Beside::Computed,
    Beside::Ping,
    Beside::ExecComputed,
    Beside::OpenPing,
    Beside::SelfPing,
];

/// A file of the family: `page` sends to the URL in `secrets.hook`, beside one request, under
/// `net` (`None`: no `permits:` block), that URL on [`OFF_HOST`] when `off`. Check never reads
/// the value of a secret, so `off` changes only the host a grant for that URL adds.
#[derive(Debug, Clone)]
struct File {
    hook: Hook,
    beside: Beside,
    net: Option<Vec<String>>,
    off: bool,
}

impl File {
    fn new(hook: Hook, beside: Beside) -> Self {
        Self {
            hook,
            beside,
            net: Some(vec![SELF_HOST.to_owned()]),
            off: false,
        }
    }

    /// The host the URL in `secrets.hook` is on.
    const fn url_host(&self) -> &'static str {
        if self.off { OFF_HOST } else { SELF_HOST }
    }

    /// The host `task`'s request reaches.
    fn host_of(&self, task: &str) -> &'static str {
        match (task, self.beside) {
            ("page" | "ping", _) => self.url_host(),
            ("probe", _) => "127.0.0.1",
            ("send", Beside::Carrier) => "api.other.com",
            _ => "api.example.com",
        }
    }

    fn yaml(&self) -> String {
        let clause = match self.hook {
            Hook::FromSelf => ", host_from_self: true",
            Hook::Pinned => ", host: \"hooks.example.com\"",
            Hook::Open => "",
        };
        let rule = match self.beside {
            Beside::Carrier | Beside::OpenPing => format!("{clause} }}, {{ to: \"nika:fetch\""),
            Beside::Ping => format!("{clause} }}, {{ to: \"nika:fetch\"{clause}"),
            Beside::SelfPing => {
                format!("{clause} }}, {{ to: \"nika:fetch\", host_from_self: true")
            }
            _ => clause.to_owned(),
        };
        let send = "  send:\n    invoke: { tool: \"nika:fetch\", args: { url: \
                    \"https://api.example.com/v1\", headers: { x-token: \"${{ secrets.token }}\" \
                    } } }\n";
        let (declared, exec, task) = match self.beside {
            Beside::PinnedRule => (
                "  token: { source: env, key: TOKEN, egress: [{ to: \"nika:fetch\", host: \
                 \"api.example.com\" }] }\n",
                "",
                send,
            ),
            Beside::OpenRule => (
                "  token: { source: env, key: TOKEN, egress: [{ to: \"nika:fetch\" }] }\n",
                "",
                send,
            ),
            Beside::Bare => (
                "",
                "",
                "  get:\n    invoke: { tool: \"nika:fetch\", args: { url: \
                 \"https://api.example.com/v1\" } }\n",
            ),
            Beside::Exec => (
                "",
                "  exec: [\"curl\"]\n",
                "  run:\n    exec: { command: [\"curl\", \"https://api.example.com/v1\"] }\n",
            ),
            Beside::Loopback => (
                "",
                "",
                "  probe:\n    invoke: { tool: \"nika:fetch\", args: { url: \
                 \"http://127.0.0.1:8080/health\" } }\n",
            ),
            Beside::Carrier => (
                "",
                "",
                "  send:\n    invoke: { tool: \"nika:fetch\", args: { url: \
                 \"https://api.other.com/v1\", headers: { x-hook: \"${{ secrets.hook }}\" } } \
                 }\n",
            ),
            Beside::Computed => (
                "",
                "",
                "  get:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://${{ inputs.h \
                 }}/v1\" } }\n",
            ),
            Beside::ExecComputed => (
                "",
                "  exec: [\"curl\"]\n",
                "  run:\n    exec: { command: [\"curl\", \"https://${{ inputs.h }}/v1\"] }\n",
            ),
            Beside::Ping | Beside::OpenPing | Beside::SelfPing => (
                "",
                "",
                "  ping:\n    invoke: { tool: \"nika:fetch\", args: { url: \"${{ secrets.hook }}\" \
                 } }\n",
            ),
        };
        let inputs = if matches!(self.beside, Beside::Computed | Beside::ExecComputed) {
            "inputs:\n  h: { type: string }\n"
        } else {
            ""
        };
        let permits = self.net.as_ref().map_or(String::new(), |net| {
            let net = net
                .iter()
                .map(|host| format!("\"{host}\""))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "permits:\n  tools: [\"nika:notify\", \"nika:fetch\"]\n  net: {{ http: [{net}] \
                 }}\n{exec}"
            )
        });
        format!(
            "nika: sweep\n{inputs}secrets:\n  hook: {{ source: env, key: HOOK, egress: [{{ to: \
             \"nika:notify\"{rule} }}] }}\n{declared}{permits}tasks:\n  page:\n    invoke: {{ \
             tool: \"nika:notify\", args: {{ channel: webhook, target: \"${{{{ secrets.hook }}}}\", \
             message: down }} }}\n{task}"
        )
    }
}

/// What one check of `file` prints: the console, then every finding's message.
fn printed(file: &File) -> String {
    checked(file).1
}

/// The report of one check of `file`, and what it prints.
fn checked(file: &File) -> (CheckReport, String) {
    let yaml = file.yaml();
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses");
    let report = check(&wf);
    let mut text = render(
        &report,
        &wf,
        &yaml,
        "w.nika",
        RepairTarget::WorkspaceFile,
        Theme::new(false, false, false),
        &ModelsAudit::new(Vec::new(), 0, 0),
        &nika_schema::ResolvedSkills::default(),
        &[],
        report.is_clean(),
        &VerdictLayers::default(),
    );
    for finding in &report.findings {
        text.push('\n');
        text.push_str(&finding.message);
    }
    (report, text)
}

/// The hosts a check of `file` adds to `permits.net.http` when applied as printed and not yet
/// granted, sorted: each grant idiom (`add "<host>" to permits.net.http`) in `text`; for a
/// finding of `report` that grants a tool and the host, or a host computed at run, the host of
/// its request; each host of the `--infer-permits` block, and for each note that asks for a host
/// resolved at run, in that block or in the report's `permits.notes` (what `check --json`
/// prints), the host of the note's request.
fn grants(file: &File, report: &CheckReport, text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for (at, marker) in text.match_indices("add \"") {
        if let Some((host, rest)) = text[at + marker.len()..].split_once('"')
            && rest.starts_with(" to permits.net.http")
        {
            hosts.push(host.to_owned());
        }
    }
    for finding in &report.findings {
        let message = finding.message.as_str();
        if (message.contains("to permits.tools and the host to permits.net.http")
            || message.contains("add the host to permits.net.http"))
            && let Some(task) = finding.task.as_deref()
        {
            hosts.push(file.host_of(task).to_owned());
        }
    }
    let wf = parse(&file.yaml(), FileId::new(0), ParseMode::Strict).expect("the fixture parses");
    let inferred = nika_check::infer_permits(&wf);
    hosts.extend(
        inferred
            .permits
            .net
            .iter()
            .flat_map(|net| net.http.iter().cloned()),
    );
    for note in inferred.notes.iter().chain(&report.permits.notes) {
        if (note.contains("add the resolved host(s)") || note.contains("add that host before"))
            && let Some((task, _)) = note
                .strip_prefix("task `")
                .and_then(|rest| rest.split_once('`'))
        {
            hosts.push(file.host_of(task).to_owned());
        }
    }
    let declared = file.net.as_deref().unwrap_or_default();
    hosts.retain(|host| !declared.contains(host));
    hosts.sort();
    hosts.dedup();
    hosts
}

/// Whether the check teaches `hook` the self shape: the repair of its refusal, or the form of its
/// SECRETS row.
fn teaches_self(text: &str) -> bool {
    text.contains("write `host_from_self: true` in place of `host:`")
        || text.lines().any(|line| {
            line.contains("secret `hook`")
                && line
                    .contains("exact form: egress: [{ to: \"nika:notify\", host_from_self: true }]")
        })
}

/// Each round that adds a host other than its own while the URL in `secrets.hook` reads its
/// host from the secret. The host a grant may add is the URL's own, which a rule that reads its
/// host from the secret hands to `permits.net.http`, but in a file whose rule starts pinned, only
/// that pin, in every round: the self shape the check teaches stands for it. Under no `permits:`
/// block, the first round declares one, with the tools the family uses.
fn widening_rounds(start: File) -> Vec<String> {
    let own_host = if start.hook == Hook::Pinned {
        SELF_HOST
    } else {
        start.url_host()
    };
    let mut file = start;
    let mut found = Vec::new();
    for round in 1..=3 {
        let (report, text) = checked(&file);
        let hosts = grants(&file, &report, &text);
        let taught = teaches_self(&text);
        if hosts.is_empty() && !taught && file.net.is_some() {
            break;
        }
        if taught {
            file.hook = Hook::FromSelf;
        }
        let widening: Vec<&String> = hosts.iter().filter(|host| *host != own_host).collect();
        if file.hook == Hook::FromSelf && !widening.is_empty() {
            found.push(format!("round {round} adds {widening:?}"));
        }
        file.net.get_or_insert_with(Vec::new).extend(hosts);
    }
    found
}

#[test]
fn no_printed_grant_widens_a_url_read_from_the_secret() {
    let mut found = Vec::new();
    for hook in [Hook::FromSelf, Hook::Pinned, Hook::Open] {
        for beside in KINDS {
            for (net, off) in [Some(vec![SELF_HOST.to_owned()]), Some(Vec::new()), None]
                .into_iter()
                .flat_map(|net| [(net.clone(), false), (net, true)])
            {
                let label = match &net {
                    Some(net) if net.is_empty() => "a grant of no host",
                    Some(_) => "the grant",
                    None => "no `permits:` block",
                };
                let at = if off { "off the pin" } else { "on the pin" };
                for round in widening_rounds(File {
                    hook,
                    beside,
                    net,
                    off,
                }) {
                    found.push(format!(
                        "{hook:?} beside {beside:?} under {label}, the URL {at}: {round}"
                    ));
                }
            }
        }
    }
    assert!(
        found == Vec::<String>::new(),
        "a URL read from the secret is never let reach a host its rules do not pin"
    );
}

/// The family reaches each place that prints a grant: the refusal on the grant alone, the
/// SECRETS row's form, the request with nothing in it, the `exec:` URL, the loopback host, the
/// request that carries `hook` itself, the host computed at run and its `--infer-permits` note,
/// the request that sends to the URL itself through a second sink, the tool grant under no
/// `permits:` block, and the self shape the check teaches.
#[test]
fn the_sweep_reaches_every_grant_site() {
    let codes = |file: &File, task: &str| -> Vec<String> {
        let yaml = file.yaml();
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses");
        let mut codes: Vec<String> = check(&wf)
            .findings
            .into_iter()
            .filter(|f| f.task.as_deref() == Some(task))
            .filter_map(|f| f.code)
            .collect();
        codes.sort();
        codes.dedup();
        codes
    };
    let from_self = |beside| File::new(Hook::FromSelf, beside);
    assert_eq!(
        codes(&from_self(Beside::PinnedRule), "send"),
        ["NIKA-SEC-004", "NIKA-SEC-006"]
    );
    assert_eq!(
        codes(&from_self(Beside::OpenRule), "send"),
        ["NIKA-SEC-004"]
    );
    assert_eq!(codes(&from_self(Beside::Bare), "get"), ["NIKA-SEC-004"]);
    assert_eq!(codes(&from_self(Beside::Exec), "run"), ["NIKA-SEC-004"]);
    assert_eq!(
        codes(&from_self(Beside::Loopback), "probe"),
        ["NIKA-SEC-005"]
    );
    assert_eq!(codes(&from_self(Beside::Carrier), "send"), ["NIKA-SEC-004"]);
    let computed = File {
        net: Some(Vec::new()),
        ..from_self(Beside::Computed)
    };
    assert_eq!(codes(&computed, "get"), ["NIKA-SEC-004"]);
    let wf =
        parse(&computed.yaml(), FileId::new(0), ParseMode::Strict).expect("the fixture parses");
    assert!(
        nika_check::infer_permits(&wf)
            .notes
            .iter()
            .any(|note| note.contains("`get`")),
        "`--infer-permits` notes the host `get` computes at run"
    );
    let ping = File {
        net: Some(Vec::new()),
        ..from_self(Beside::Ping)
    };
    assert_eq!(codes(&ping, "ping"), ["NIKA-SEC-004"]);
    let no_block = File {
        net: None,
        ..from_self(Beside::Bare)
    };
    assert_eq!(codes(&no_block, "get"), ["NIKA-AUTH-006"]);
    let row = printed(&from_self(Beside::OpenRule));
    assert!(
        row.lines()
            .any(|line| line.contains("secret `token`") && line.contains("exact form: ")),
        "the SECRETS row of `token` prints a form"
    );
    assert_eq!(
        codes(&File::new(Hook::Pinned, Beside::Bare), "page"),
        ["NIKA-SEC-006"]
    );
    for beside in [Beside::OpenPing, Beside::SelfPing] {
        assert!(
            teaches_self(&printed(&File::new(Hook::Pinned, beside))),
            "the refusal on `page` beside a request to the URL itself teaches the self shape"
        );
    }
    let mut granted = File::new(Hook::Open, Beside::Bare);
    granted
        .net
        .get_or_insert_with(Vec::new)
        .push("api.example.com".to_owned());
    assert!(
        teaches_self(&printed(&granted)),
        "a SECRETS row teaches the self shape"
    );
}

/// The rows beside a URL read from the secret: the form of `token` leaves the grant its pin needs
/// to the owner of `secrets.hook`, and the row of an open `hook` offers no self shape beside the
/// grant the check prints for `get`.
#[test]
fn a_row_beside_a_self_url_leaves_the_grant_to_its_owner() {
    let text = printed(&File::new(Hook::FromSelf, Beside::OpenRule));
    let row = text
        .lines()
        .find(|line| line.contains("secret `token`"))
        .expect("the row of `token`");
    assert!(
        row.ends_with(
            "exact form: egress: [{ to: \"nika:fetch\", host: \"api.example.com\" }], once \
             \"api.example.com\" is in permits.net.http, which also bounds at run the URL in \
             `secrets.hook`: letting that URL reach api.example.com is a decision for the person \
             who owns `secrets.hook`"
        ),
        "a row beside a self url leaves the grant to its owner"
    );
    let text = printed(&File::new(Hook::Open, Beside::Bare));
    let row = text
        .lines()
        .find(|line| line.contains("secret `hook`"))
        .expect("the row of `hook`");
    assert!(
        row.contains("no `host_from_self` form beside a grant this check prints")
            && !row.contains("exact form"),
        "a row beside a self url leaves the grant to its owner"
    );
}
