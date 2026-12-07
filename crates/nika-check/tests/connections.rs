// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! Project connections at check (ADR-157 · spec 10 §connections · stdlib §`nika:fetch` ·
//! Connections): the cases of the spec's `conformance/connections/` corpus, inline, over the
//! project file that corpus declares.

use nika_check::{CheckReport, ConnectionMap, check, check_composed_connected};
use nika_schema::{FileId, ParseMode, parse};

const PROJECT: &str = r#"
nika: connections-conformance
connections:
  api:
    base_url: "https://api.example.com/v1"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }
  public-api:
    base_url: "https://public.example.com"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }
    reads_private: false
  intl:
    base_url: "https://bücher.example"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }
  agent-only:
    base_url: "https://mcp.example.com"
    credential: { source: env, key: API_TOKEN }
    mcp: { header: "Authorization", scheme: "Bearer" }
"#;

fn map() -> ConnectionMap {
    let project = nika_vocab::project::parse(PROJECT).expect("the project parses");
    ConnectionMap::from_project("./nika.yaml", &project)
}

fn judged(yaml: &str, map: &ConnectionMap) -> CheckReport {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("the workflow parses");
    check_composed_connected(&wf, "w.nika", &mut |_| Err("absent".to_owned()), map)
}

fn codes(report: &CheckReport) -> Vec<String> {
    let mut codes: Vec<String> = report
        .findings
        .iter()
        .filter_map(|f| f.code.clone())
        .collect();
    codes.sort();
    codes.dedup();
    codes
}

/// One fetch task named `t` with `args`, under `permits`.
fn fetch(permits: &str, args: &str) -> String {
    format!(
        "nika: w\n{permits}tasks:\n  t:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {args}\n"
    )
}

const API: &str = "permits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\n";

#[test]
fn a_connection_fetch_feeding_a_prompt_owes_no_sanction_and_names_its_binding() {
    let yaml = format!(
        "{}  brief:\n    with: {{ found: \"${{{{ tasks.t.output }}}}\" }}\n    infer:\n      model: mock/echo\n      prompt: \"Summarise: ${{{{ with.found }}}}\"\n",
        fetch(
            API,
            "{ connection: api, path: \"/search?q=nika\", mode: raw }"
        )
    );
    let report = judged(&yaml, &map());
    assert!(report.is_clean(), "{:?}", codes(&report));
    let bindings = &report.connections.connection_bindings;
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0].line(),
        "secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com (X-Api-Token)"
    );
    assert!(report.connections.connection_readers.contains("t"));
}

#[test]
fn the_binding_needs_a_permit_equal_to_the_base_host() {
    for permits in [
        "permits:\n  net: { http: [\"*\"] }\n  tools: [\"nika:fetch\"]\n",
        "permits:\n  net: { http: [\"example.com\"] }\n  tools: [\"nika:fetch\"]\n",
    ] {
        let report = judged(
            &fetch(permits, "{ connection: api, path: \"/search\", mode: raw }"),
            &map(),
        );
        assert!(
            codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
            "{permits}: {:?}",
            codes(&report)
        );
    }
    let case = judged(
        &fetch(
            "permits:\n  net: { http: [\"API.Example.COM\"] }\n  tools: [\"nika:fetch\"]\n",
            "{ connection: api, path: \"/search\", mode: raw }",
        ),
        &map(),
    );
    assert!(
        case.is_clean(),
        "another case of the host: {:?}",
        codes(&case)
    );
    let idna = judged(
        &fetch(
            "permits:\n  net: { http: [\"xn--bcher-kva.example\"] }\n  tools: [\"nika:fetch\"]\n",
            "{ connection: intl, path: \"/catalog\", mode: raw }",
        ),
        &map(),
    );
    assert!(idna.is_clean(), "{:?}", codes(&idna));
    let absent = judged(
        &fetch("", "{ connection: api, path: \"/search\", mode: raw }"),
        &map(),
    );
    let absent = codes(&absent);
    assert!(absent.contains(&"NIKA-AUTH-006".to_owned()), "{absent:?}");
    assert!(
        !absent.contains(&"NIKA-AUTH-012".to_owned()),
        "AUTH-006 refuses first: {absent:?}"
    );
}

#[test]
fn a_literal_path_stays_under_the_base_path() {
    for path in ["/../admin", "/%2e%2e/admin", "/../v10/search"] {
        let report = judged(
            &fetch(
                API,
                &format!("{{ connection: api, path: \"{path}\", mode: raw }}"),
            ),
            &map(),
        );
        assert!(
            codes(&report).contains(&"NIKA-SEC-017".to_owned()),
            "{path}: {:?}",
            codes(&report)
        );
    }
    for path in ["/reports/../search", "/search?q=${{ inputs.q }}"] {
        let yaml = fetch(
            &format!("inputs:\n  q: {{ type: string }}\n{API}"),
            &format!("{{ connection: api, path: \"{path}\", mode: raw }}"),
        );
        let report = judged(&yaml, &map());
        assert!(report.is_clean(), "{path}: {:?}", codes(&report));
    }
}

#[test]
fn the_transport_keeps_the_presentation_and_the_forwarding_headers() {
    for header in ["Host", "x-api-token", "x-forwarded-for", "Connection"] {
        let args = format!(
            "{{ connection: api, path: \"/search\", headers: {{ {header}: \"v\" }}, mode: raw }}"
        );
        let report = judged(&fetch(API, &args), &map());
        assert!(
            codes(&report).contains(&"NIKA-SEC-018".to_owned()),
            "{header}: {:?}",
            codes(&report)
        );
    }
    let plain = judged(
        &fetch(
            API,
            "{ connection: api, path: \"/search\", headers: { X-Request-Id: \"v\" }, mode: raw }",
        ),
        &map(),
    );
    assert!(plain.is_clean(), "{:?}", codes(&plain));
}

#[test]
fn a_connection_fetch_it_cannot_use_is_refused_by_its_arguments() {
    for (args, why) in [
        (
            "{ connection: billing, path: \"/x\", mode: raw }",
            "declares no connection",
        ),
        (
            "{ connection: api, url: \"https://api.example.com/v1/x\", mode: raw }",
            "exclusive",
        ),
        (
            "{ connection: api, path: \"/docs\", traverse: { max_pages: 3 } }",
            "does not crawl",
        ),
        ("{ connection: api, mode: raw }", "needs a `path:`"),
        (
            "{ connection: api, path: \"${{ inputs.p }}\", mode: raw }",
            "literal `/`",
        ),
        (
            "{ connection: agent-only, path: \"/x\", mode: raw }",
            "MCP only",
        ),
    ] {
        let yaml = fetch(&format!("inputs:\n  p: {{ type: string }}\n{API}"), args);
        let report = judged(&yaml, &map());
        assert!(
            codes(&report).contains(&"NIKA-BUILTIN-FETCH-002".to_owned()),
            "{args}: {:?}",
            codes(&report)
        );
        let finding = &report.connections.connection_findings[0];
        assert!(finding.detail.contains(why), "{args}: {}", finding.detail);
    }
}

#[test]
fn without_a_project_a_connection_fetch_is_refused_never_guessed() {
    let yaml = fetch(API, "{ connection: api, path: \"/search\", mode: raw }");
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("parses");
    // The map-less entry reads no project file and says so; a discovery that found none says
    // that none is reachable. Both refuse, neither guesses.
    for (report, said) in [
        (check(&wf), "does not read the project file"),
        (
            judged(&yaml, &ConnectionMap::new()),
            "no project file is reachable",
        ),
    ] {
        assert_eq!(
            codes(&report),
            ["NIKA-BUILTIN-FETCH-002"],
            "{:?}",
            report.findings
        );
        assert!(
            report.connections.connection_findings[0]
                .detail
                .contains(said),
            "{}",
            report.connections.connection_findings[0].detail
        );
    }
}

#[test]
fn a_private_connection_reaching_a_send_needs_a_gate_and_a_public_one_does_not() {
    let chain = |connection: &str, host: &str| {
        format!(
            "nika: w\npermits:\n  net: {{ http: [\"{host}\"] }}\n  tools: [\"nika:fetch\"]\ntasks:\n  listing:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ connection: {connection}, path: \"/listing\", mode: raw }}\n  next_page:\n    with: {{ found: \"${{{{ tasks.listing.output }}}}\" }}\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ connection: {connection}, path: \"/listing?after=${{{{ with.found }}}}\", mode: raw }}\n"
        )
    };
    let private = judged(&chain("api", "api.example.com"), &map());
    assert!(
        codes(&private).contains(&"NIKA-SEC-009".to_owned()),
        "{:?}",
        codes(&private)
    );
    let public = judged(&chain("public-api", "public.example.com"), &map());
    assert!(public.is_clean(), "{:?}", codes(&public));
}

/// ADR-157 §6: a secret a fetch sent in a header taints its response, and the leak's repair
/// leads with the project connection that serves that host, the carried repair second (the rule
/// kept, never widened); with no such connection it offers to declare one.
#[test]
fn a_leak_carried_by_a_keyed_fetch_offers_the_connection_first() {
    let workflow = |host: &str| {
        format!(
            "nika: w\npermits:\n  net: {{ http: [\"{host}\"] }}\n  tools: [\"nika:fetch\"]\nsecrets:\n  token:\n    source: env\n    key: T\n    egress:\n      - {{ to: \"nika:fetch\", host: \"{host}\" }}\ntasks:\n  serp:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"https://{host}/v1/search\"\n        headers: {{ X-Api-Token: \"${{{{ secrets.token }}}}\" }}\n        mode: raw\n  brief:\n    with: {{ found: \"${{{{ tasks.serp.output }}}}\" }}\n    infer:\n      model: mock/echo\n      prompt: \"Summarise: ${{{{ with.found }}}}\"\n"
        )
    };
    let fix_of = |report: &CheckReport| {
        report
            .findings
            .iter()
            .find(|f| f.code.as_deref() == Some("NIKA-SEC-006"))
            .map(|f| f.message.clone())
            .expect("the leak is refused")
    };
    let served = fix_of(&judged(&workflow("api.example.com"), &map()));
    assert!(
        served.contains("through the project connection `api`"),
        "{served}"
    );
    assert!(
        served.contains("or keep the `egress:` of `secrets.token` as it is"),
        "the rule is kept, never widened: {served}"
    );
    assert!(!served.contains("egress: [{"), "{served}");
    let unserved = fix_of(&judged(&workflow("other.example.com"), &map()));
    assert!(
        unserved.contains("declare a connection for `other.example.com`"),
        "{unserved}"
    );
}

/// A response that rides a second record keeps the same repair: the connection is offered for the
/// keyed fetch that received the secret, and the carried repair names that fetch beside the
/// record the leaking task reads.
#[test]
fn a_leak_two_records_from_a_keyed_fetch_offers_the_same_connection() {
    let yaml = "nika: w\npermits:\n  net: { http: [\"api.example.com\", \"sink.example.com\"] }\n  tools: [\"nika:fetch\", \"nika:jq\"]\nsecrets:\n  token:\n    source: env\n    key: T\n    egress:\n      - { to: \"nika:fetch\", host: \"api.example.com\" }\ntasks:\n  serp:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"https://api.example.com/v1/search\"\n        headers: { X-Api-Token: \"${{ secrets.token }}\" }\n        mode: raw\n  pick:\n    with: { got: \"${{ tasks.serp.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { expression: \".choice\", input: \"${{ with.got }}\" } }\n  send:\n    with: { body: \"${{ tasks.pick.output }}\" }\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://sink.example.com/in\", method: POST, body: \"${{ with.body }}\" } }\n";
    let report = judged(yaml, &map());
    let fix_at = |task: &str| {
        (report.findings.iter())
            .find(|f| f.code.as_deref() == Some("NIKA-SEC-006") && f.task.as_deref() == Some(task))
            .map_or_else(
                || panic!("the leak into `{task}` is refused"),
                |f| f.message.clone(),
            )
    };
    // The connection offer names the call that received the secret, never the record's reader.
    let offered = |fix: &str| {
        let lead = fix.split("through the project connection `api`").next();
        lead.and_then(|lead| lead.rsplit("fix: ").next())
            .unwrap_or_default()
            .to_owned()
    };
    let pick = fix_at("pick");
    assert!(
        pick.contains("through the project connection `api`"),
        "{pick}"
    );
    assert!(offered(&pick).contains("`serp`"), "{pick}");
    assert!(
        pick.contains("`pick` reads the record of `serp`, which received the secret, and"),
        "{pick}"
    );
    let send = fix_at("send");
    assert!(
        send.contains("through the project connection `api`"),
        "{send}"
    );
    assert!(offered(&send).contains("`serp`"), "{send}");
    assert!(!offered(&send).contains("`pick`"), "{send}");
    assert!(
        send.contains(
            "`send` reads the record of `pick`, which carries the record of `serp`, the task \
             that received the secret, and"
        ),
        "{send}"
    );
}

/// A workflow output that returns a record two records past a keyed fetch is refused, and the
/// refusal names the task that received the secret, never the record's reader as receiving it.
#[test]
fn an_output_two_records_from_a_keyed_fetch_names_the_task_that_received_the_secret() {
    let yaml = "nika: w\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\", \"nika:jq\"]\nsecrets:\n  token:\n    source: env\n    key: T\n    egress:\n      - { to: \"nika:fetch\", host: \"api.example.com\" }\ntasks:\n  serp:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"https://api.example.com/v1/search\"\n        headers: { X-Api-Token: \"${{ secrets.token }}\" }\n        mode: raw\n  pick:\n    with: { got: \"${{ tasks.serp.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { expression: \".choice\", input: \"${{ with.got }}\" } }\noutputs:\n  r: \"${{ tasks.pick.output }}\"\n";
    let refusal = |yaml: &str| {
        let report = judged(yaml, &map());
        (report.findings.iter())
            .find(|f| f.code.as_deref() == Some("NIKA-SEC-007"))
            .map_or_else(
                || panic!("the output is refused: {:?}", codes(&report)),
                |f| f.message.clone(),
            )
    };
    let two = refusal(yaml);
    assert!(
        two.contains(
            "the value is the record of `pick`, which carries the record of `serp`, the task that \
             received the secret; to report its outcome"
        ),
        "{two}"
    );
    let one = refusal(&yaml.replace("tasks.pick.output }}\"\n", "tasks.serp.output }}\"\n"));
    assert!(
        one.contains("the value is the record of `serp`, which received the secret; to report"),
        "{one}"
    );
}

/// Not wired yet, and failing closed: a child workflow is judged without its parent's project
/// connections, so a child that calls one refuses the composed parent; and `check_project`, the
/// map-less entry the debug adapter's evidence loader calls, refuses a connection fetch.
#[test]
fn children_and_map_less_hosts_fail_closed() {
    let child = format!(
        "nika: child\n{API}tasks:\n  t:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ connection: api, path: \"/x\", mode: raw }}\n"
    );
    let parent = "nika: parent\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\ntasks:\n  call:\n    invoke: { workflow: \"./child.nika\" }\n";
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("parses");
    let report = check_composed_connected(
        &wf,
        "parent.nika",
        &mut |path| {
            if path.ends_with("child.nika") {
                Ok(child.clone())
            } else {
                Err("absent".to_owned())
            }
        },
        &map(),
    );
    let child_said: Vec<(&str, Option<&str>, &str)> =
        (report.connections.connection_findings.iter())
            .map(|f| (f.code, f.site.as_deref(), f.detail.as_str()))
            .collect();
    assert_eq!(
        codes(&report),
        ["NIKA-AUTH-012"],
        "a child's connection fetch refuses the parent: {child_said:?}"
    );
    assert!(
        child_said
            .iter()
            .any(|(_, _, detail)| detail.contains("calls connection `api`")),
        "{child_said:?}"
    );
    let wf = parse(&child, FileId::new(0), ParseMode::Strict).expect("parses");
    let (_, report) = nika_check::check_project(
        &wf,
        "child.nika",
        &mut |_| Err("absent".to_owned()),
        &mut |_| Err(nika_schema::project_file::ProjectFileRead::Missing),
    );
    assert_eq!(
        codes(&report),
        ["NIKA-BUILTIN-FETCH-002"],
        "{:?}",
        report.findings
    );
}

/// A project whose connections carry an operator header and a file credential.
const SCOPED: &str = r#"
nika: scoped
connections:
  api:
    base_url: "https://api.example.com/v1"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }
    headers: { X-Org: "my-team" }
  files:
    base_url: "https://files.example.com"
    credential: { source: file, path: "keys/files" }
    http: { header: "X-Api-Token" }
"#;

fn scoped() -> ConnectionMap {
    let project = nika_vocab::project::parse(SCOPED).expect("the project parses");
    ConnectionMap::from_project("./nika.yaml", &project)
}

/// An author header with the name of one of the connection's literal headers is refused at
/// check (NIKA-SEC-018): the operator scopes access, and an author never overrides it.
#[test]
fn an_author_header_never_overrides_the_operator_header() {
    for name in ["X-Org", "x_org"] {
        let yaml = fetch(
            API,
            &format!(
                "{{ connection: api, path: \"/x\", headers: {{ {name}: other }}, mode: raw }}"
            ),
        );
        assert_eq!(codes(&judged(&yaml, &scoped())), ["NIKA-SEC-018"], "{name}");
    }
}

/// A workflow may not reach a connection's credential store through its own authority
/// (NIKA-AUTH-012): a secret declared with the env variable of a connection it binds, a secret
/// declared with a connection's credential file, or an fs.read permit that covers that file.
#[test]
fn a_workflow_may_not_reach_a_connection_credential_store() {
    // The workflow binds `connection` (served at `host`) and declares one secret from `source`.
    let secret = |connection: &str, host: &str, source: &str| {
        format!(
            "nika: w\npermits:\n  net: {{ http: [\"{host}\"] }}\n  tools: [\"nika:fetch\"]\nsecrets:\n  k: {{ {source} }}\ntasks:\n  t:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ connection: {connection}, path: \"/x\", mode: raw }}\n"
        )
    };
    let api = |source: &str| secret("api", "api.example.com", source);
    let report = judged(&api("source: env, key: API_TOKEN"), &scoped());
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
    let files = secret(
        "files",
        "files.example.com",
        "source: file, path: ./keys/files",
    );
    let report = judged(&files, &scoped());
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
    let report = judged(&api("source: env, key: OTHER_TOKEN"), &scoped());
    assert!(
        !codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
    for read in ["\"keys/**\"", "\"./keys/files\"", "\"**\""] {
        let yaml = format!(
            "nika: w\npermits:\n  fs: {{ read: [{read}] }}\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: {{ path: notes.md }}\n"
        );
        let report = judged(&yaml, &scoped());
        assert!(
            codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
            "{read}: {:?}",
            report.findings
        );
    }
}

/// A surface that does not read the project file says so: its refusal never claims that no
/// project file is reachable, which it did not look for.
#[test]
fn a_surface_that_reads_no_project_file_says_so() {
    let yaml = fetch(API, "{ connection: api, path: \"/x\", mode: raw }");
    let report = judged(&yaml, &ConnectionMap::not_read());
    assert_eq!(codes(&report), ["NIKA-BUILTIN-FETCH-002"]);
    let said = format!("{:?}", report.findings);
    assert!(!said.contains("no project file is reachable"), "{said}");
    assert!(said.contains("does not read the project file"), "{said}");
}

/// Hosts compare in one form on both sides: an IPv6 permit written without brackets names the
/// same host as the bracketed URL host.
#[test]
fn an_ipv6_permit_names_the_same_host_as_its_url() {
    let yaml = "nika: w\npermits:\n  net: { http: [\"::1\"] }\n  tools: [\"nika:fetch\"]\nsecrets:\n  token: { source: env, key: T, egress: [{ to: \"nika:fetch\", host: \"::1\" }] }\ntasks:\n  t:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { url: \"https://[::1]/x\", headers: { X-T: \"${{ secrets.token }}\" }, mode: raw }\n";
    let report = judged(yaml, &scoped());
    let offers = &report.connections.connection_offers;
    assert_eq!(offers.len(), 1, "{offers:?}");
    assert!(!offers[0].permit_missing, "{offers:?}");
}

/// A workflow may not hold a connection's credential store whether or not it binds that
/// connection, and a child's `secrets:` are judged against the root project's connections
/// (`NIKA-AUTH-012`, once per secret whatever how many tasks bind the connection).
#[test]
fn a_store_is_withheld_from_every_workflow_of_the_project() {
    let unbound = "nika: w\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"notes.md\"] }\nsecrets:\n  k: { source: env, key: API_TOKEN }\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: { path: notes.md }\n";
    let report = judged(unbound, &scoped());
    assert_eq!(codes(&report), ["NIKA-AUTH-012"], "{:?}", report.findings);

    let three = "nika: w\npermits:\n  net: { http: [\"api.example.com\", \"files.example.com\"] }\n  tools: [\"nika:fetch\"]\nsecrets:\n  k: { source: env, key: API_TOKEN }\ntasks:\n  a:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { connection: api, path: \"/a\", mode: raw }\n  b:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { connection: files, path: \"/b\", mode: raw }\n  c:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { connection: api, path: \"/c\", mode: raw }\n";
    let report = judged(three, &scoped());
    let stores = (report.connections.connection_findings.iter())
        .filter(|f| f.code == "NIKA-AUTH-012")
        .count();
    assert_eq!(stores, 1, "{:?}", report.connections.connection_findings);

    let child = "nika: child\nsecrets:\n  k: { source: env, key: API_TOKEN }\ntasks:\n  t:\n    exec: { command: [\"true\"] }\n";
    let parent = "nika: parent\npermits:\n  exec: [\"true\"]\ntasks:\n  call:\n    invoke: { workflow: \"./child.nika\" }\n";
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("parses");
    let report = check_composed_connected(
        &wf,
        "parent.nika",
        &mut |path| {
            if path.ends_with("child.nika") {
                Ok(child.to_owned())
            } else {
                Err("absent".to_owned())
            }
        },
        &scoped(),
    );
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "a child's secret is judged against the root's map: {:?}",
        report.findings
    );
}

/// `permits.env` naming a connection's env key would hand the credential to every `exec:` child
/// the workflow spawns: refused (`NIKA-AUTH-012`) at `permits.env`, for the root and a child.
#[test]
fn an_env_passthrough_of_a_connection_key_is_refused() {
    let root = "nika: w\npermits:\n  exec: [\"printenv\"]\n  env: [\"LANG\", \"API_TOKEN\"]\ntasks:\n  t:\n    exec: { command: [\"printenv\", \"API_TOKEN\"] }\n";
    let report = judged(root, &scoped());
    assert_eq!(codes(&report), ["NIKA-AUTH-012"], "{:?}", report.findings);
    let said = format!("{:?}", report.findings);
    assert!(
        said.contains("permits.env") && said.contains("API_TOKEN"),
        "{said}"
    );

    let other = "nika: w\npermits:\n  exec: [\"printenv\"]\n  env: [\"LANG\"]\ntasks:\n  t:\n    exec: { command: [\"printenv\", \"LANG\"] }\n";
    assert!(
        judged(other, &scoped()).findings.is_empty(),
        "an unrelated name passes"
    );

    let child = "nika: child\npermits:\n  exec: [\"printenv\"]\n  env: [\"API_TOKEN\"]\ntasks:\n  t:\n    exec: { command: [\"printenv\"] }\n";
    let parent = "nika: parent\npermits:\n  exec: [\"printenv\"]\ntasks:\n  call:\n    invoke: { workflow: \"./child.nika\" }\n";
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("parses");
    let report = check_composed_connected(
        &wf,
        "parent.nika",
        &mut |path| {
            if path.ends_with("child.nika") {
                Ok(child.to_owned())
            } else {
                Err("absent".to_owned())
            }
        },
        &scoped(),
    );
    let said = format!("{:?}", report.connections.connection_findings);
    assert!(
        said.contains("NIKA-AUTH-012") && said.contains("permits.env of"),
        "a child's passthrough is judged against the root's map: {said}"
    );
}

/// A stdio MCP server's jail binds the whole project folder, where a `file` credential sits:
/// a workflow that starts one beside a file credential is refused (`NIKA-AUTH-012`), and the
/// fix names `source: env`. A project whose credentials are all env passes.
#[test]
fn a_stdio_mcp_server_beside_a_file_credential_is_refused() {
    let yaml = "nika: w\npermits:\n  tools: [\"mcp:files/read\"]\ntasks:\n  t:\n    invoke: { tool: \"mcp:files/read\", args: { path: \"x\" } }\n";
    let report = judged(yaml, &scoped());
    let said = format!("{:?}", report.connections.connection_findings);
    assert!(
        said.contains("NIKA-AUTH-012") && said.contains("MCP server `files`"),
        "{said}"
    );
    assert!(said.contains("source: env"), "{said}");
    let env_only = nika_vocab::project::parse(PROJECT).expect("the project parses");
    let report = judged(yaml, &ConnectionMap::from_project("./nika.yaml", &env_only));
    assert!(
        !format!("{:?}", report.connections.connection_findings).contains("NIKA-AUTH-012"),
        "an env credential leaves the server alone"
    );
}

/// Corpus `agent-glob-beside-file-credential-refused` (spec 10 §connections): an `agent:` tool
/// entry that may admit an `mcp:` tool without naming one (`**`) may start a stdio server
/// beside the `file` credential of `files`, so it is refused at check (`NIKA-AUTH-012`).
#[test]
fn an_agent_glob_beside_a_file_credential_is_refused() {
    let yaml = |entry: &str| {
        format!(
            "nika: agent-glob-beside-file-credential-refused\nmodel: mock/echo\npermits:\n  tools: [\"*\"]\ntasks:\n  look:\n    agent:\n      prompt: \"look around\"\n      tools: [\"{entry}\"]\n"
        )
    };
    let report = judged(&yaml("**"), &scoped());
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        codes(&report)
    );
    let said = format!("{:?}", report.connections.connection_findings);
    assert!(
        said.contains("the task `look` starts the MCP server `*`"),
        "{said}"
    );
    // `*:**` names no namespace an agent may hold: the workflow is refused at parse, before any
    // judgment, so it can reach no MCP server either.
    let refused = parse(&yaml("*:**"), FileId::new(0), ParseMode::Strict)
        .expect_err("an agent whitelist holds only the v1 namespaces");
    assert!(
        format!("{refused:?}").contains("unknown tool namespace in agent whitelist `*:**`"),
        "{refused:?}"
    );
}

/// An `agent:` entry that may admit an `mcp:` tool counts only when the whole list may still
/// admit one: `["**", "!mcp:**"]` takes every `mcp:` tool back, so it starts no MCP server and
/// the `file` credential of `files` refuses nothing for it.
#[test]
fn an_agent_glob_whose_list_takes_every_mcp_tool_back_starts_no_server() {
    let yaml = "nika: agent-glob-without-mcp\nmodel: mock/echo\npermits:\n  tools: [\"*\"]\ntasks:\n  look:\n    agent:\n      prompt: \"look around\"\n      tools: [\"**\", \"!mcp:**\"]\n";
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("the workflow parses");
    assert_eq!(
        nika_check::mcp_server_sites(&wf),
        Vec::<(String, String)>::new()
    );
    let report = judged(yaml, &scoped());
    let said = format!("{:?}", report.connections.connection_findings);
    assert!(!said.contains("MCP server"), "{said}");
}

/// The store rule reads a grant as the operator's machine does: `~/` against the operator's
/// home, any letter case (a case-insensitive volume opens `KEYS/files` as `keys/files`), and
/// the credential at its canonical path too (`/tmp` is `/private/tmp` on macOS). Its fix names
/// both remedies.
#[test]
fn a_grant_reaches_a_store_in_any_spelling_the_operator_machine_reads() {
    let project = nika_vocab::project::parse(SCOPED).expect("the project parses");
    let map = ConnectionMap::from_project("/home/op/proj/nika.yaml", &project).with_operator(
        Some("/home/op".to_owned()),
        [(
            "files".to_owned(),
            "/private/home/op/proj/keys/files".to_owned(),
        )]
        .into(),
    );
    for grant in [
        "~/proj/**",
        "$HOME/proj/keys/*",
        "KEYS/**",
        "/private/home/op/proj/**",
        "/home/op/proj/keys/*.md",
    ] {
        let yaml = format!(
            "nika: w\npermits:\n  fs: {{ read: [\"{grant}\"] }}\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: {{ path: notes.md }}\n"
        );
        let report = judged(&yaml, &map);
        let said = format!("{:?}", report.findings);
        assert!(
            codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
            "{grant}: {said}"
        );
        assert!(
            said.contains("source: env"),
            "the fix names both remedies: {said}"
        );
    }
    let narrow = "nika: w\npermits:\n  fs: { read: [\"~/proj/docs/**\"] }\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: { path: notes.md }\n";
    let report = judged(narrow, &map);
    assert!(
        !codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "a grant off the folder passes the store rule: {:?}",
        report.findings
    );
}

/// No workflow writes the project file that declares the connections (ADR-157): a
/// `permits.fs.write` grant that covers it, as a builtin writes or as an `exec:` jail binds, in
/// any spelling the operator's machine reads, is refused at the grant. A read grant and a write
/// grant beside it pass.
#[test]
fn a_write_grant_over_the_project_file_is_refused() {
    let project = nika_vocab::project::parse(PROJECT).expect("the project parses");
    let map = ConnectionMap::from_project("/home/op/proj/nika.yaml", &project).with_operator(
        Some("/home/op".to_owned()),
        std::collections::BTreeMap::new(),
    );
    let workflow = |access: &str, grant: &str| {
        format!(
            "nika: w\npermits:\n  fs: {{ {access}: [\"{grant}\"] }}\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"out/a.md\", content: \"a\" }}\n"
        )
    };
    for grant in ["**", "NIKA.YAML", "~/proj/*.yaml", "/home/op/**"] {
        let report = judged(&workflow("write", grant), &map);
        let said = format!("{:?}", report.findings);
        assert!(
            codes(&report).contains(&"NIKA-AUTH-012".to_owned()) && said.contains("nika.yaml"),
            "{grant}: {said}"
        );
    }
    for (access, grant) in [("read", "**"), ("write", "out/**"), ("write", "*.md")] {
        let report = judged(&workflow(access, grant), &map);
        assert!(
            !codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
            "{access} {grant}: {:?}",
            report.findings
        );
    }
    // A project file above the governing one that declares a connection is kept too.
    let map = map.with_parent_projects(vec!["/home/op/nika.yaml".to_owned()]);
    for grant in ["../nika.yaml", "~/nika.yaml", "/home/op/*.yaml"] {
        let report = judged(&workflow("write", grant), &map);
        let said = format!("{:?}", report.findings);
        assert!(said.contains("`/home/op/nika.yaml`"), "{grant}: {said}");
    }
    let report = judged(&workflow("write", "out/**"), &map);
    assert!(
        !codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
}

/// No workflow writes the engine's own folder in the operator's home: a `permits.fs.write`
/// grant whose folder is `~/.nika`, holds it or lies inside it is refused at check, in any
/// spelling the operator's machine reads. A grant beside it passes, and a map that knows no
/// home judges none.
#[test]
fn a_write_grant_reaching_the_engine_folder_is_refused() {
    let project = nika_vocab::project::parse(PROJECT).expect("the project parses");
    let bare = ConnectionMap::from_project("/home/op/proj/nika.yaml", &project);
    let map = bare.clone().with_operator(
        Some("/home/op".to_owned()),
        std::collections::BTreeMap::new(),
    );
    let workflow = |grant: &str| {
        format!(
            "nika: w\npermits:\n  fs: {{ write: [\"{grant}\"] }}\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"out/a.md\", content: \"a\" }}\n"
        )
    };
    let engine = |report: &CheckReport| {
        (report.findings.iter())
            .filter(|f| f.message.contains("reaches `~/.nika`"))
            .map(|f| (f.code.clone(), f.message.clone()))
            .collect::<Vec<_>>()
    };
    for grant in [
        "~/.nika/**",
        "~/.nika",
        "~/.NIKA/guard/held.json",
        "~/**",
        "$HOME/**",
        "../**",
        "../.nika/guard",
        "/home/op/proj/../.nika/**",
        "/home/**",
        "/**",
    ] {
        let report = judged(&workflow(grant), &map);
        assert_eq!(
            engine(&report),
            [(
                Some("NIKA-AUTH-012".to_owned()),
                format!(
                    "permits.fs.write `{grant}` reaches `~/.nika`, the engine's own folder in \
                     the home, which no workflow writes (at `permits.fs.write`) — fix: narrow \
                     permits.fs.write to paths that leave out `~/.nika`"
                )
            )],
            "{grant}"
        );
    }
    for grant in [
        "out/**",
        "~/proj/out/**",
        "~/.nikarc",
        "~/.nika-old/**",
        "/data/**",
    ] {
        let report = judged(&workflow(grant), &map);
        assert!(engine(&report).is_empty(), "{grant}: {:?}", report.findings);
    }
    let report = judged(&workflow("~/.nika/**"), &bare);
    assert!(engine(&report).is_empty(), "no home, nothing judged");
}

/// A nested project file that declares no connection governs the workflow, under a parent that
/// declares one: a write grant over the parent is still refused at check, and one beside it is
/// not.
#[test]
fn a_parent_project_file_is_kept_under_a_governing_one_that_declares_none() {
    let nested =
        nika_vocab::project::parse("nika: nested\n").expect("a project without connections");
    let map = ConnectionMap::from_project("/home/op/proj/nested/nika.yaml", &nested)
        .with_operator(
            Some("/home/op".to_owned()),
            std::collections::BTreeMap::new(),
        )
        .with_parent_projects(vec!["/home/op/proj/nika.yaml".to_owned()]);
    let workflow = |grant: &str| {
        format!(
            "nika: w\npermits:\n  fs: {{ write: [\"{grant}\"] }}\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"out/a.md\", content: \"a\" }}\n"
        )
    };
    let report = judged(&workflow("../nika.yaml"), &map);
    let said = format!("{:?}", report.findings);
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned())
            && said.contains("/home/op/proj/nika.yaml"),
        "{said}"
    );
    let report = judged(&workflow("out/**"), &map);
    assert!(
        !codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
}

/// A write grant over the project's MCP files (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`)
/// is refused as one over the project file is, in any spelling the operator's machine reads, and
/// so is one over the MCP files beside a project file above that declares a connection, one or
/// two folders up. A grant beside them passes.
#[test]
fn a_write_grant_over_the_mcp_files_is_refused_in_any_spelling() {
    let workflow = |grant: &str| {
        format!(
            "nika: w\npermits:\n  fs: {{ write: [\"{grant}\"] }}\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"out/a.md\", content: \"a\" }}\n"
        )
    };
    // The MCP files a report refuses a write grant over, as its findings name them.
    let covered = |report: &CheckReport| -> Vec<String> {
        (report.connections.connection_findings.iter())
            .filter(|f| f.code == "NIKA-AUTH-012")
            .filter_map(|f| f.detail.strip_prefix("permits.fs.write covers `"))
            .filter_map(|rest| rest.split_once('`'))
            .filter(|(_, tail)| tail.starts_with(", one of the project's MCP files"))
            .map(|(file, _)| file.to_owned())
            .collect()
    };
    let project = nika_vocab::project::parse(PROJECT).expect("the project parses");
    let map = ConnectionMap::from_project("/home/op/proj/nika.yaml", &project).with_operator(
        Some("/home/op".to_owned()),
        std::collections::BTreeMap::new(),
    );
    let both = [".nika/mcp_servers.json", ".nika/mcp_pins.json"];
    for (grant, refused) in [
        ("**", &both[..]),
        (".nika", &both[..]),
        (".NIKA/*.json", &both[..]),
        ("sub/../.nika/mcp_pins.json", &both[1..]),
        ("/home/op/proj/.nika/mcp_pins.json", &both[1..]),
        (".nika/traces/**", &[][..]),
    ] {
        assert_eq!(covered(&judged(&workflow(grant), &map)), refused, "{grant}");
    }
    // A project file above the governing one that declares a connection keeps its MCP files too.
    let nested =
        nika_vocab::project::parse("nika: nested\n").expect("a project without connections");
    let map = ConnectionMap::from_project("/home/op/proj/nested/nika.yaml", &nested)
        .with_operator(
            Some("/home/op".to_owned()),
            std::collections::BTreeMap::new(),
        )
        .with_parent_projects(vec!["/home/op/proj/nika.yaml".to_owned()]);
    let above = [
        "/home/op/proj/.nika/mcp_servers.json",
        "/home/op/proj/.nika/mcp_pins.json",
    ];
    for (grant, refused) in [
        ("../.nika", &above[..]),
        ("../.nika/mcp_servers.json", &above[..1]),
        ("/home/op/proj/.nika/mcp_pins.json", &above[1..]),
        ("out/**", &[][..]),
    ] {
        assert_eq!(covered(&judged(&workflow(grant), &map)), refused, "{grant}");
    }
    // Two folders below the parent, `../../` reaches it, and `../` names another folder.
    let map = ConnectionMap::from_project("/home/op/proj/a/b/nika.yaml", &nested)
        .with_operator(
            Some("/home/op".to_owned()),
            std::collections::BTreeMap::new(),
        )
        .with_parent_projects(vec!["/home/op/proj/nika.yaml".to_owned()]);
    for (grant, refused) in [
        ("../../.nika", &above[..]),
        ("../../.nika/mcp_pins.json", &above[1..]),
        ("../.nika", &[][..]),
    ] {
        assert_eq!(covered(&judged(&workflow(grant), &map)), refused, "{grant}");
    }
}

/// While a connection reads its credential from the environment, an `exec:` whose jail would bind
/// `/proc` (or an ancestor of it, or a folder under it) could read the engine's environment
/// through `/proc/<ppid>/environ`: refused (`NIKA-AUTH-012`) at the grant.
#[test]
fn an_exec_jail_over_proc_is_refused_beside_an_env_credential() {
    let workflow = |grant: &str| {
        format!(
            "nika: w\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: [\"{grant}\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"cat\", \"/proc/cpuinfo\"] }}\n"
        )
    };
    for grant in ["/proc/**", "/proc/1/**", "/proc"] {
        let report = judged(&workflow(grant), &scoped());
        let said = format!("{:?}", report.connections.connection_findings);
        assert!(
            said.contains("NIKA-AUTH-012") && said.contains("/proc"),
            "{grant}: {said}"
        );
    }
    let report = judged(&workflow("/data/**"), &scoped());
    assert!(
        !format!("{:?}", report.connections.connection_findings).contains("NIKA-AUTH-012"),
        "a grant away from /proc passes"
    );
}

/// `permits.fs.write` over a connection's credential file would let the workflow swap the
/// operator's credential for its own: refused (`NIKA-AUTH-012`), and the finding names the
/// permit it judged.
#[test]
fn a_write_permit_over_a_credential_file_is_refused_and_named() {
    let yaml = "nika: w\npermits:\n  fs: { write: [\"keys/**\"] }\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: { path: keys/files, content: author }\n";
    let report = judged(yaml, &scoped());
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
    let said = format!("{:?}", report.findings);
    assert!(said.contains("(at `permits.fs.write`)"), "{said}");
    // A permit is a site, not a task: the finding says which, typed.
    let site = (report.connections.connection_findings.iter())
        .find(|f| f.code == "NIKA-AUTH-012")
        .expect("the store finding");
    assert_eq!(
        (site.task.as_deref(), site.site.as_deref()),
        (None, Some("permits.fs.write"))
    );
    let read = "nika: w\npermits:\n  fs: { read: [\"keys/**\"] }\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: { path: keys/notes.md }\n";
    let said = format!("{:?}", judged(read, &scoped()).findings);
    assert!(said.contains("(at `permits.fs.read`)"), "{said}");
}

/// Corpus pair `child-binds-no-connection-refused` and `child-connection-fetch-passes`
/// (spec 10 §connections): judged as a root, the child binds `api` with its exact base host and
/// passes; called from a parent, the same child is refused at check (`NIKA-AUTH-012`), the
/// finding sitting at the child and naming the connection, whatever the child's permits.
#[test]
fn a_child_binds_no_connection_whatever_its_permits() {
    let child = "nika: conn-child-connection-fetch-passes\n\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\n\ntasks:\n  search:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { connection: api, path: \"/search\", mode: raw }\n";
    let parent = "nika: conn-child-binds-no-connection-refused\n\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\n\ntasks:\n  delegate:\n    invoke:\n      workflow: \"./child-connection-fetch-passes.nika\"\n";
    let alone = judged(child, &map());
    assert!(alone.is_clean(), "{:?}", codes(&alone));
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("parses");
    let report = check_composed_connected(
        &wf,
        "child-binds-no-connection-refused.nika",
        &mut |path| {
            if path.ends_with("child-connection-fetch-passes.nika") {
                Ok(child.to_owned())
            } else {
                Err("absent".to_owned())
            }
        },
        &map(),
    );
    assert_eq!(codes(&report), ["NIKA-AUTH-012"], "{:?}", report.findings);
    let refusal = (report.connections.connection_findings.iter())
        .find(|f| f.code == "NIKA-AUTH-012")
        .expect("the child's refusal");
    assert!(
        (refusal.site.as_deref())
            .is_some_and(|site| site.ends_with("child-connection-fetch-passes.nika")),
        "{refusal:?}"
    );
    assert!(
        refusal.detail.contains("calls connection `api`"),
        "{refusal:?}"
    );
}

/// Each surface that reads no project file says why in its own words: stdin has no directory
/// (`NIKA-BUILTIN-FETCH-002`), and a child binds no connection, whatever its permits: the
/// binding's own refusal (`NIKA-AUTH-012`).
#[test]
fn each_map_less_surface_says_why_in_its_own_words() {
    let yaml = fetch(API, "{ connection: api, path: \"/x\", mode: raw }");
    for (map, said, code) in [
        (
            ConnectionMap::not_read_stdin(),
            "pass the workflow as a file",
            "NIKA-BUILTIN-FETCH-002",
        ),
        (
            ConnectionMap::for_child(),
            "a child binds no connection: only the root workflow does",
            "NIKA-AUTH-012",
        ),
    ] {
        let report = judged(&yaml, &map);
        assert_eq!(codes(&report), [code]);
        assert!(
            format!("{:?}", report.findings).contains(said),
            "{said}: {:?}",
            report.findings
        );
    }
}

/// A parent workflow under `permits` that calls the child workflow at `target`.
fn parent_of(permits: &str, target: &str) -> String {
    format!("nika: parent\n{permits}tasks:\n  call:\n    invoke: {{ workflow: \"{target}\" }}\n")
}

/// The composed check of `parent` (as `parent.nika`) under `map`, whose reader serves `child` at
/// every path that ends with `child.nika` and refuses any other.
fn judged_with_child(parent: &str, child: &str, map: &ConnectionMap) -> CheckReport {
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("the parent parses");
    check_composed_connected(
        &wf,
        "parent.nika",
        &mut |path| {
            if path.ends_with("child.nika") {
                Ok(child.to_owned())
            } else {
                Err("absent".to_owned())
            }
        },
        map,
    )
}

/// The store findings (`NIKA-AUTH-012`) of a report's connection lane.
fn store_findings(report: &CheckReport) -> Vec<&nika_check::ConnectionFinding> {
    (report.connections.connection_findings.iter())
        .filter(|f| f.code == "NIKA-AUTH-012")
        .collect()
}

/// A child workflow's `permits.fs.write` grant is judged against the root project's connections
/// as the root's own grant is: one over the project file that declares them or over the
/// project's MCP files is refused (`NIKA-AUTH-012`) at the child's site, in any spelling the
/// operator's machine reads, one finding per file covered. A child in a subfolder is judged the
/// same way, since its relative grants resolve from the same folder as the root's. A grant beside
/// those files passes, and the parent judged without its child is not refused.
#[test]
fn a_child_fs_write_grant_over_the_project_or_mcp_files_is_refused() {
    let project = nika_vocab::project::parse(PROJECT).expect("the project parses");
    let map = ConnectionMap::from_project("/home/op/proj/nika.yaml", &project).with_operator(
        Some("/home/op".to_owned()),
        std::collections::BTreeMap::new(),
    );
    let child = |grant: &str| {
        format!(
            "nika: child\npermits:\n  fs: {{ write: [\"{grant}\"] }}\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"out/a.md\", content: \"a\" }}\n"
        )
    };
    let permits = "permits:\n  fs: { write: [\"out/**\"] }\n  tools: [\"nika:write\"]\n";
    // Each store finding of a report: the site it sits at, and the file its detail names.
    let refused = |report: &CheckReport| -> Vec<(Option<String>, String)> {
        (store_findings(report).into_iter())
            .map(|f| {
                let named = (f.detail.split_once(" covers `"))
                    .and_then(|(_, rest)| rest.split_once('`'))
                    .map(|(file, _)| file.to_owned())
                    .unwrap_or_default();
                (f.site.clone(), named)
            })
            .collect()
    };
    let project_file = "/home/op/proj/nika.yaml";
    let (servers, pins) = (".nika/mcp_servers.json", ".nika/mcp_pins.json");
    for (target, grant, files) in [
        ("./child.nika", "nika.yaml", &[project_file][..]),
        ("./child.nika", "NIKA.YAML", &[project_file][..]),
        ("./child.nika", "**", &[project_file, servers, pins][..]),
        ("./child.nika", ".nika/mcp_pins.json", &[pins][..]),
        ("./child.nika", ".nika", &[servers, pins][..]),
        ("./sub/child.nika", "nika.yaml", &[project_file][..]),
        ("./child.nika", "out/**", &[][..]),
        ("./child.nika", "*.md", &[][..]),
    ] {
        let report = judged_with_child(&parent_of(permits, target), &child(grant), &map);
        let site = format!("permits.fs.write of {}", target.trim_start_matches("./"));
        let expected: Vec<(Option<String>, String)> = (files.iter())
            .map(|file| (Some(site.clone()), (*file).to_owned()))
            .collect();
        assert_eq!(refused(&report), expected, "{target} {grant}");
        assert_eq!(
            codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
            !files.is_empty(),
            "{target} {grant}: {:?}",
            report.findings
        );
    }
    let alone = judged(&parent_of(permits, "./child.nika"), &map);
    assert!(refused(&alone).is_empty(), "{:?}", alone.findings);
}

/// A child workflow's `permits.fs.read` grant over a connection's credential file is refused
/// (`NIKA-AUTH-012`) at the child's site, as the root's own grant is, and its fix names both
/// remedies. A grant off the credential's folder passes.
#[test]
fn a_child_fs_read_grant_over_a_file_credential_is_refused() {
    let child = |grant: &str| {
        format!(
            "nika: child\npermits:\n  fs: {{ read: [\"{grant}\"] }}\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: {{ path: \"docs/notes.md\" }}\n"
        )
    };
    let parent = parent_of(
        "permits:\n  fs: { read: [\"docs/**\"] }\n  tools: [\"nika:read\"]\n",
        "./child.nika",
    );
    let report = judged_with_child(&parent, &child("**"), &scoped());
    let stores = store_findings(&report);
    assert_eq!(stores.len(), 1, "{stores:?}");
    assert_eq!(
        (stores[0].task.as_deref(), stores[0].site.as_deref()),
        (None, Some("permits.fs.read of child.nika"))
    );
    assert!(
        stores[0].detail.starts_with(
            "permits.fs.read of child.nika covers `keys/files`, the credential file of the \
             connection `files`"
        ),
        "{}",
        stores[0].detail
    );
    assert!(stores[0].fix.contains("source: env"), "{}", stores[0].fix);
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
    let report = judged_with_child(&parent, &child("docs/**"), &scoped());
    assert!(store_findings(&report).is_empty(), "{:?}", report.findings);
}

/// While a connection reads its credential from the environment, a child workflow that runs an
/// `exec:` under a grant whose jail would bind `/proc` is refused (`NIKA-AUTH-012`) at the child's
/// site, as the root is. The same grant in a child that runs no `exec:` passes.
#[test]
fn a_child_exec_reading_proc_is_refused_beside_an_env_credential() {
    let parent = parent_of(
        "permits:\n  exec: [\"cat\"]\n  tools: [\"nika:read\"]\n",
        "./child.nika",
    );
    let exec = "nika: child\npermits:\n  exec: [\"cat\"]\n  fs: { read: [\"/proc/**\"] }\ntasks:\n  t:\n    exec: { command: [\"cat\", \"/proc/cpuinfo\"] }\n";
    let report = judged_with_child(&parent, exec, &scoped());
    let stores = store_findings(&report);
    assert_eq!(stores.len(), 1, "{stores:?}");
    assert_eq!(
        stores[0].site.as_deref(),
        Some("permits.fs.read of child.nika")
    );
    assert!(
        stores[0]
            .detail
            .contains("would bind `/proc` for `/proc/**`"),
        "{}",
        stores[0].detail
    );
    let read = "nika: child\npermits:\n  fs: { read: [\"/proc/**\"] }\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: { path: \"/proc/cpuinfo\" }\n";
    let report = judged_with_child(&parent, read, &scoped());
    assert!(store_findings(&report).is_empty(), "{:?}", report.findings);
}

/// The composed check of `parent` (as `parent.nika`) under `map`, whose reader serves each of
/// `files` at its own id and refuses any other path.
fn judged_with_files(parent: &str, files: &[(&str, &str)], map: &ConnectionMap) -> CheckReport {
    let wf = parse(parent, FileId::new(0), ParseMode::Strict).expect("the parent parses");
    check_composed_connected(
        &wf,
        "parent.nika",
        &mut |path| {
            (files.iter())
                .find(|(id, _)| *id == path)
                .map(|(_, text)| (*text).to_owned())
                .ok_or_else(|| "absent".to_owned())
        },
        map,
    )
}

/// The root project of the composed cases: `/home/op/proj/nika.yaml`, with its connections.
fn root_project() -> ConnectionMap {
    let project = nika_vocab::project::parse(PROJECT).expect("the project parses");
    ConnectionMap::from_project("/home/op/proj/nika.yaml", &project).with_operator(
        Some("/home/op".to_owned()),
        std::collections::BTreeMap::new(),
    )
}

/// A workflow named `name` whose `permits.fs.write` grant is `grant`, and which calls each of
/// `calls` beside its own write.
fn writer(name: &str, grant: &str, calls: &[&str]) -> String {
    use std::fmt::Write as _;
    let calls = (calls.iter().enumerate()).fold(String::new(), |mut yaml, (n, target)| {
        writeln!(yaml, "  call{n}:\n    invoke: {{ workflow: \"{target}\" }}")
            .expect("a String takes any text");
        yaml
    });
    format!(
        "nika: {name}\npermits:\n  fs: {{ write: [\"{grant}\"] }}\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"out/a.md\", content: \"a\" }}\n{calls}"
    )
}

/// The site of each store finding of a report.
fn store_sites(report: &CheckReport) -> Vec<Option<String>> {
    (store_findings(report).into_iter())
        .map(|f| f.site.clone())
        .collect()
}

/// A grandchild's `permits.fs.write` grant over the root project file is refused
/// (`NIKA-AUTH-012`) at the grandchild's own site, while the child between them, whose grant
/// leaves the file out, is not.
#[test]
fn a_grandchild_fs_write_grant_over_the_project_file_is_refused() {
    let parent = writer("parent", "out/**", &["./child.nika"]);
    let child = writer("child", "out/**", &["./grandchild.nika"]);
    let grandchild = writer("grandchild", "nika.yaml", &[]);
    let report = judged_with_files(
        &parent,
        &[
            ("child.nika", child.as_str()),
            ("grandchild.nika", grandchild.as_str()),
        ],
        &root_project(),
    );
    let stores = store_findings(&report);
    assert_eq!(stores.len(), 1, "{stores:?}");
    assert_eq!(
        stores[0].site.as_deref(),
        Some("permits.fs.write of grandchild.nika")
    );
    assert!(
        stores[0].detail.starts_with(
            "permits.fs.write of grandchild.nika covers `/home/op/proj/nika.yaml`, a project file"
        ),
        "{}",
        stores[0].detail
    );
    assert!(
        codes(&report).contains(&"NIKA-AUTH-012".to_owned()),
        "{:?}",
        report.findings
    );
}

/// A child the composition reaches more than once (two calls from the root, or once directly and
/// once through another child) is judged once: one finding per file its grant covers, at its own
/// site.
#[test]
fn a_child_reached_twice_is_refused_once() {
    let map = root_project();
    let child = writer("child", "nika.yaml", &[]);
    let twice = writer("parent", "out/**", &["./child.nika", "./child.nika"]);
    let report = judged_with_files(&twice, &[("child.nika", child.as_str())], &map);
    assert_eq!(
        store_sites(&report),
        [Some("permits.fs.write of child.nika".to_owned())]
    );
    let middle = writer("middle", "out/**", &["./child.nika"]);
    let both = writer("parent", "out/**", &["./middle.nika", "./child.nika"]);
    let report = judged_with_files(
        &both,
        &[
            ("middle.nika", middle.as_str()),
            ("child.nika", child.as_str()),
        ],
        &map,
    );
    assert_eq!(
        store_sites(&report),
        [Some("permits.fs.write of child.nika".to_owned())]
    );
}
