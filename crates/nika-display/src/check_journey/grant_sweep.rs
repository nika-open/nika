// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One rule for every network grant. While a rule reads its host from the secret
//! (`host_from_self`), `permits.net.http` bounds that URL at run, so a host added there is one
//! the URL can reach. Beside each kind of request, every plain grant a report prints (a finding's
//! repair, a SECRETS row's form, the `--infer-permits` block) and the self shape it teaches are
//! applied, then the file is checked again, for three rounds at most: no round that leaves the
//! URL read from the secret adds a host to `permits.net.http`, since no rule of it pins one.

use nika_check::check;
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

/// The request beside `page`.
#[derive(Debug, Clone, Copy)]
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
}

const KINDS: [Beside; 5] = [
    Beside::PinnedRule,
    Beside::OpenRule,
    Beside::Bare,
    Beside::Exec,
    Beside::Loopback,
];

/// A file of the family: `page` sends to the URL in `secrets.hook`, beside one request.
#[derive(Debug, Clone)]
struct File {
    hook: Hook,
    beside: Beside,
    net: Vec<String>,
}

impl File {
    fn new(hook: Hook, beside: Beside) -> Self {
        Self {
            hook,
            beside,
            net: vec!["hooks.example.com".to_owned()],
        }
    }

    fn yaml(&self) -> String {
        let rule = match self.hook {
            Hook::FromSelf => ", host_from_self: true",
            Hook::Pinned => ", host: \"hooks.example.com\"",
            Hook::Open => "",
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
        };
        let net = self
            .net
            .iter()
            .map(|host| format!("\"{host}\""))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "nika: sweep\nsecrets:\n  hook: {{ source: env, key: HOOK, egress: [{{ to: \
             \"nika:notify\"{rule} }}] }}\n{declared}permits:\n  tools: [\"nika:notify\", \
             \"nika:fetch\"]\n  net: {{ http: [{net}] }}\n{exec}tasks:\n  page:\n    invoke: {{ \
             tool: \"nika:notify\", args: {{ channel: webhook, target: \"${{{{ secrets.hook }}}}\", \
             message: down }} }}\n{task}"
        )
    }
}

/// What one check of `file` prints: the console, then every finding's message.
fn printed(file: &File) -> String {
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
    text
}

/// The hosts a check of `file` adds to `permits.net.http` when applied as printed: each plain
/// grant (`add "<host>" to permits.net.http`) and each host of the `--infer-permits` block that
/// the file does not grant yet, sorted.
fn grants(file: &File, text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for (at, marker) in text.match_indices("add \"") {
        if let Some((host, rest)) = text[at + marker.len()..].split_once('"')
            && rest.starts_with(" to permits.net.http")
        {
            hosts.push(host.to_owned());
        }
    }
    let wf = parse(&file.yaml(), FileId::new(0), ParseMode::Strict).expect("the fixture parses");
    hosts.extend(
        nika_check::infer_permits(&wf)
            .permits
            .net
            .iter()
            .flat_map(|net| net.http.iter().cloned()),
    );
    hosts.retain(|host| !file.net.contains(host));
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

/// Each round that adds a host while the URL in `secrets.hook` reads its host from the secret.
fn widening_rounds(start: File) -> Vec<String> {
    let mut file = start;
    let mut found = Vec::new();
    for round in 1..=3 {
        let text = printed(&file);
        let hosts = grants(&file, &text);
        let taught = teaches_self(&text);
        if hosts.is_empty() && !taught {
            break;
        }
        if taught {
            file.hook = Hook::FromSelf;
        }
        if file.hook == Hook::FromSelf && !hosts.is_empty() {
            found.push(format!("round {round} adds {hosts:?}"));
        }
        file.net.extend(hosts);
    }
    found
}

#[test]
fn no_printed_grant_widens_a_url_read_from_the_secret() {
    let mut found = Vec::new();
    for hook in [Hook::FromSelf, Hook::Pinned, Hook::Open] {
        for beside in KINDS {
            for round in widening_rounds(File::new(hook, beside)) {
                found.push(format!("{hook:?} beside {beside:?}: {round}"));
            }
        }
    }
    assert_eq!(
        found,
        Vec::<String>::new(),
        "a URL read from the secret is never let reach a host its rules do not pin"
    );
}

/// The family reaches each place that prints a grant: the refusal on the grant alone, the
/// SECRETS row's form, the request with nothing in it, the `exec:` URL and the loopback host,
/// and the self shape the check teaches.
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
    let mut granted = File::new(Hook::Open, Beside::Bare);
    granted.net.push("api.example.com".to_owned());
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
        "{row}"
    );
    let text = printed(&File::new(Hook::Open, Beside::Bare));
    let row = text
        .lines()
        .find(|line| line.contains("secret `hook`"))
        .expect("the row of `hook`");
    assert!(
        row.contains("no `host_from_self` form beside a grant this check prints")
            && !row.contains("exact form"),
        "{row}"
    );
}
