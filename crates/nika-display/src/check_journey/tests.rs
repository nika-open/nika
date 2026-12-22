// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The SECRETS and JOURNEY rungs say only what the secret flow found (NIK-387): a secret a
//! task iterates over but never sends reaches no destination, and a row never says a rule
//! « pins no host » when the rule pins one. A secret in a task's `model:` goes to the model
//! route of that task, which the JOURNEY rung names (NIK-386).

use nika_check::CheckReport;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::raw::RawWorkflow;
use nika_schema::source::FileId;

use crate::check_render::{ModelsAudit, RepairTarget, VerdictLayers, render};
use crate::theme::Theme;

fn parsed(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses")
}

fn console_of(report: &CheckReport, wf: &RawWorkflow, yaml: &str) -> String {
    render(
        report,
        wf,
        yaml,
        "w.nika",
        RepairTarget::WorkspaceFile,
        Theme::new(false, false, false),
        &ModelsAudit::new(Vec::new(), 0, 0),
        &nika_schema::ResolvedSkills::default(),
        &[],
        report.is_clean(),
        &VerdictLayers::default(),
    )
}

fn console(yaml: &str) -> String {
    let wf = parsed(yaml);
    console_of(&nika_check::check(&wf), &wf, yaml)
}

/// Every line of one rung, as printed.
fn rung<'a>(out: &'a str, label: &str) -> Vec<&'a str> {
    out.lines()
        .filter(|line| line.split_whitespace().nth(1) == Some(label))
        .collect()
}

/// `relay` iterates over `[secrets.token]` and posts to other.example.com, sending its item when
/// `sent`; `token` may go through `nika:fetch` to `host` only.
fn relay(host: &str, sent: bool) -> String {
    let (with, body) = if sent {
        (
            "    with: { v: \"${{ item }}\" }\n",
            r#", method: POST, body: "${{ with.v }}""#,
        )
    } else {
        ("", "")
    };
    format!(
        r#"nika: item-relay
secrets:
  token: {{ source: env, key: T, egress: [{{ to: "nika:fetch", host: "{host}" }}] }}
permits:
  tools: ["nika:fetch"]
  net: {{ http: ["crm.example.com", "other.example.com"] }}
tasks:
  relay:
    for_each: {{ items: ["${{{{ secrets.token }}}}"] }}
{with}    invoke: {{ tool: "nika:fetch", args: {{ url: "https://other.example.com/in"{body} }} }}
"#
    )
}

/// The request of `relay` never reads its item, so the token reaches no effect: the verdict
/// finds nothing, and neither rung claims the token goes to other.example.com. The token is
/// still a used secret (the run resolves it), so the class is `sensitive`.
#[test]
fn a_secret_iterated_over_but_never_sent_reaches_no_destination() {
    let out = console(&relay("crm.example.com", false));
    assert!(
        rung(&out, "SECRETS")
            == [
                " ✔ SECRETS  declared secrets used · 1 egress rule declared · model echo untracked"
            ],
        "a secret iterated over but never sent reaches no destination"
    );
    assert!(
        rung(&out, "JOURNEY")
            == [
                " ✔ JOURNEY sensitive · 0 sources · 1 destination · 0 model endpoints · no secret \
             reaches an external destination"
            ],
        "a secret iterated over but never sent reaches no destination"
    );
    assert!(
        !out.contains("sanctioned secret flow"),
        "a secret iterated over but never sent reaches no destination"
    );
}

/// The item the request reads through a binding, to the host the rule pins: the flow and both
/// rungs name it, pinned.
#[test]
fn a_secret_sent_through_its_item_to_the_pinned_host_is_named() {
    let out = console(&relay("other.example.com", true));
    assert!(
        rung(&out, "SECRETS")
            == [
                " ⚠ SECRETS  1 sanctioned secret flow by declaration · review consent before the \
                 run · model echo untracked",
                " ⚠ SECRETS  sanctioned · secret `token` → other.example.com · egress.to \
                 nika:fetch · host pinned",
            ],
        "a secret sent through its item to the pinned host is named"
    );
    assert!(
        rung(&out, "JOURNEY")
            == [
                " ⚠ JOURNEY regulated · 0 sources · 1 destination · 0 model endpoints",
                " ⚠ JOURNEY secret `token` flows to other.example.com · review consent before the \
                 run",
            ],
        "a secret sent through its item to the pinned host is named"
    );
}

/// The item sent where the rule does not allow: the leak finding is the SECRETS row, and the
/// journey names the destination the flow found.
#[test]
fn a_secret_sent_through_its_item_elsewhere_is_the_finding() {
    let yaml = relay("crm.example.com", true);
    let wf = parsed(&yaml);
    let report = nika_check::check(&wf);
    let leaks: Vec<String> = report
        .findings
        .iter()
        .filter(|f| f.kind == "secret_leak")
        .map(|f| format!(" ✖ SECRETS  [NIKA-SEC-006] {}", f.message))
        .collect();
    assert_eq!(
        leaks.len(),
        1,
        "a secret sent through its item elsewhere is the finding"
    );
    let out = console_of(&report, &wf, &yaml);
    assert!(
        rung(&out, "SECRETS") == leaks,
        "a secret sent through its item elsewhere is the finding"
    );
    assert!(
        rung(&out, "JOURNEY")
            == [
                " ⚠ JOURNEY regulated · 0 sources · 1 destination · 0 model endpoints",
                " ⚠ JOURNEY secret `token` flows to other.example.com · review consent before the \
                 run",
            ],
        "a secret sent through its item elsewhere is the finding"
    );
}

/// A rule pinned to crm.example.com pins a host: a row naming another destination says which
/// host the rule pins, never « pins no host ». Since the journey reads the secret flow, no real
/// file reaches this case: a send the flow finds to a host no rule pins is a leak finding, never
/// a sanctioned row. So the report here is retouched: the sent one with its finding removed,
/// the journey a projection that disagreed with the flow used to print.
#[test]
fn a_row_names_the_host_the_rule_pins() {
    let yaml = relay("crm.example.com", true);
    let wf = parsed(&yaml);
    let mut report = nika_check::check(&wf);
    report.secret_leaks.clear();
    report.findings.retain(|f| f.kind != "secret_leak");
    let out = console_of(&report, &wf, &yaml);
    assert!(
        rung(&out, "SECRETS")[1..]
            == [
                " ⚠ SECRETS  sanctioned · secret `token` → other.example.com · egress.to \
                 nika:fetch pins crm.example.com, not other.example.com"
            ],
        "a row names the host the rule pins"
    );
}

/// One rule pins crm.example.com, one beside it pins no host and clears the send to
/// other.example.com: the row names both, and the sink once.
#[test]
fn a_row_names_the_pinned_host_and_the_open_rule_beside_it() {
    let yaml = relay("crm.example.com", true).replace(
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }]"#,
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }, { to: "nika:fetch" }]"#,
    );
    let out = console(&yaml);
    assert!(
        rung(&out, "SECRETS")[1..]
            == [
                " ⚠ SECRETS  sanctioned · secret `token` → other.example.com · egress.to \
                 nika:fetch pins crm.example.com, not other.example.com, and a rule with no host \
                 clears any host the tool reaches · exact form: egress: [{ to: \"nika:fetch\", \
                 host: \"other.example.com\" }]"
            ],
        "a row names the pinned host and the open rule beside it"
    );
}

/// The witnesses q1 (`infer:`) and q2 (`agent:`) of NIK-386, the token in the task's `model:`.
fn routed(verb: &str) -> String {
    let budget = if verb == "agent" {
        "max_tokens_total"
    } else {
        "max_tokens"
    };
    format!(
        r#"nika: q-{verb}-model
secrets:
  token: {{ source: env, key: T, egress: [{{ to: "nika:fetch", host: "crm.example.com" }}] }}
tasks:
  ask:
    {verb}: {{ model: "${{{{ secrets.token }}}}", prompt: hi, {budget}: 10 }}
"#
    )
}

/// `token` may go through `nika:fetch` to a.example.com, and through `nika:fetch` to any host;
/// `to_a` sends it to a.example.com and `to_b` to b.example.com.
const PINNED_AND_OPEN: &str = r#"nika: mixed
secrets:
  token:
    source: env
    key: TOKEN
    egress:
      - to: "nika:fetch"
        host: "a.example.com"
      - to: "nika:fetch"
permits:
  tools: ["nika:fetch"]
  net: { http: ["a.example.com", "b.example.com"] }
tasks:
  to_a:
    invoke: { tool: "nika:fetch", args: { url: "https://a.example.com/x", headers: { authorization: "Bearer ${{ secrets.token }}" } } }
  to_b:
    invoke: { tool: "nika:fetch", args: { url: "https://b.example.com/x", headers: { authorization: "Bearer ${{ secrets.token }}" } } }
"#;

/// The form that pins b.example.com replaces both rules: `to_a` would then send the token to
/// a host no rule allows, and the check refuses that file. Beside another flow the row names the
/// pin and the open rule and prints no form; with one flow the form is printed, and applied it
/// checks clean.
#[test]
fn a_pinned_rule_beside_an_open_one_is_offered_a_form_only_when_it_holds_every_flow() {
    let out = console(PINNED_AND_OPEN);
    assert!(
        rung(&out, "SECRETS")[1..]
            == [
                " ⚠ SECRETS  sanctioned · secret `token` → a.example.com · egress.to nika:fetch · \
                 host pinned",
                " ⚠ SECRETS  sanctioned · secret `token` → b.example.com · egress.to nika:fetch \
                 pins a.example.com, not b.example.com, and a rule with no host clears any host \
                 the tool reaches"
            ],
        "a pinned rule beside an open one is offered a form only when it holds every flow"
    );
    let rules = "    egress:\n      - to: \"nika:fetch\"\n        host: \"a.example.com\"\n      - to: \
                 \"nika:fetch\"\n";
    let dropped = PINNED_AND_OPEN.replace(
        rules,
        "    egress: [{ to: \"nika:fetch\", host: \"b.example.com\" }]\n",
    );
    let refused: Vec<String> = nika_check::check(&parsed(&dropped))
        .secret_leaks
        .into_iter()
        .map(|l| l.task)
        .collect();
    assert!(
        refused == ["to_a"],
        "with the pin of b.example.com alone, the send to a.example.com is refused"
    );

    let yaml = relay("crm.example.com", true).replace(
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }]"#,
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }, { to: "nika:fetch" }]"#,
    );
    let out = console(&yaml);
    let form = out
        .lines()
        .find_map(|l| l.split("exact form: ").nth(1))
        .expect("one flow is offered its form");
    let applied = yaml.replace(
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }, { to: "nika:fetch" }]"#,
        form,
    );
    assert!(
        nika_check::check(&parsed(&applied)).secret_leaks.is_empty(),
        "a pinned rule beside an open one is offered a form only when it holds every flow"
    );
}

/// One rule pins crm.example.com on `nika:notify`, one pins no host on `nika:fetch` and clears
/// the send to other.example.com: the row names the pin under its own sink, never as a pin of the
/// fetch. The exact form is not this test's subject.
#[test]
fn a_pin_on_another_sink_is_named_under_that_sink() {
    let yaml = relay("crm.example.com", true).replace(
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }]"#,
        r#"egress: [{ to: "nika:notify", host: "crm.example.com" }, { to: "nika:fetch" }]"#,
    );
    let out = console(&yaml);
    let rows: Vec<&str> = rung(&out, "SECRETS")[1..]
        .iter()
        .map(|row| row.split(" · exact form: ").next().unwrap_or(row))
        .collect();
    assert!(
        rows == [
            " ⚠ SECRETS  sanctioned · secret `token` → other.example.com · egress.to nika:notify \
             · nika:fetch pins crm.example.com on nika:notify, not other.example.com, and a rule \
             with no host clears any host the tool reaches"
        ],
        "a pin on another sink is named under that sink"
    );
}

/// The token in a task's `model:` is refused on the SECRETS rung, and the JOURNEY rung says where
/// it goes, the route of `ask`, in place of « no secret reaches an external destination », with
/// the remedy in place of a consent no rule can give.
#[test]
fn a_secret_in_a_task_model_flows_to_its_model_route() {
    for verb in ["infer", "agent"] {
        let yaml = routed(verb);
        let wf = parsed(&yaml);
        let report = nika_check::check(&wf);
        let leaks: Vec<String> = report
            .findings
            .iter()
            .filter(|f| f.kind == "secret_leak")
            .map(|f| format!(" ✖ SECRETS  [NIKA-SEC-006] {}", f.message))
            .collect();
        assert_eq!(
            leaks.len(),
            1,
            "{verb}: a secret in a task model flows to its model route"
        );
        let out = console_of(&report, &wf, &yaml);
        assert!(
            rung(&out, "SECRETS") == leaks,
            "a secret in a task model flows to its model route"
        );
        assert!(
            rung(&out, "JOURNEY")
                == [
                    " ⚠ JOURNEY regulated · 0 sources · 0 destinations · 0 model endpoints",
                    " ⚠ JOURNEY secret `token` flows to the model route of `ask` · no egress rule \
                 clears a route: name the model, or read it from `inputs:` or `const:`",
                ],
            "a secret in a task model flows to its model route"
        );
    }
}

/// The witness q3: the run never renders the workflow `model:`, so a secret there goes nowhere
/// and the JOURNEY rung is as it was.
#[test]
fn a_secret_in_the_envelope_model_leaves_the_journey_as_it_was() {
    let out = console(
        r#"nika: q-envelope-model
model: "${{ secrets.token }}"
secrets:
  token: { source: env, key: T, egress: [{ to: "nika:fetch", host: "crm.example.com" }] }
tasks:
  ask:
    infer: { prompt: hi, max_tokens: 10 }
"#,
    );
    assert!(
        rung(&out, "JOURNEY")
            == [
                " ✔ JOURNEY internal · 0 sources · 0 destinations · 0 model endpoints · no secret \
             reaches an external destination"
            ],
        "a secret in the envelope model leaves the journey as it was"
    );
}

/// `token` may go through `nika:fetch` to any host, `permits.net.http` admits other.example.com,
/// and `send` posts it to api.example.com (`NIKA-SEC-004`). Pinned, the rule is judged against
/// that grant: the form says the grant comes first, and applied with it, the file is left with
/// none of its findings, the row stating the pin.
#[test]
fn a_form_whose_host_the_grant_refuses_says_the_grant_comes_first() {
    let yaml = r#"nika: open-rule
secrets:
  token: { source: env, key: TOKEN, egress: [{ to: "nika:fetch" }] }
permits:
  tools: ["nika:fetch"]
  net: { http: ["other.example.com"] }
tasks:
  send:
    invoke: { tool: "nika:fetch", args: { url: "https://api.example.com/x", headers: { authorization: "Bearer ${{ secrets.token }}" } } }
"#;
    let codes = |yaml: &str| -> Vec<String> {
        let mut codes: Vec<String> = nika_check::check(&parsed(yaml))
            .findings
            .into_iter()
            .filter_map(|f| f.code)
            .collect();
        codes.sort();
        codes
    };
    assert_eq!(codes(yaml), ["NIKA-SEC-004"]);
    let out = console(yaml);
    let form = out
        .lines()
        .find_map(|l| l.split("exact form: ").nth(1))
        .expect("one flow is offered its form");
    assert_eq!(
        form,
        "egress: [{ to: \"nika:fetch\", host: \"api.example.com\" }], once you add \
         \"api.example.com\" to permits.net.http"
    );
    let (rule, _) = form.split_once(", once").expect("the grant clause");
    let pinned = yaml.replace(r#"egress: [{ to: "nika:fetch" }]"#, rule);
    // The form alone would add a refusal the file did not have.
    assert_eq!(codes(&pinned), ["NIKA-SEC-004", "NIKA-SEC-006"]);
    let applied = pinned.replace(
        r#"http: ["other.example.com"]"#,
        r#"http: ["other.example.com", "api.example.com"]"#,
    );
    assert_eq!(codes(&applied), Vec::<String>::new());
    assert!(
        rung(&console(&applied), "SECRETS")[1..]
            == [
                " ⚠ SECRETS  sanctioned · secret `token` → api.example.com · egress.to nika:fetch \
                 · host pinned"
            ],
        "a form whose host the grant refuses says the grant comes first"
    );
}

/// `hook` may go to the URL it holds through `nika:notify`, and through `nika:fetch` to any host;
/// `ping` sends it in a header to api.example.com. The row of that send says a rule pins no host:
/// it is the rule with no host that clears it, not the URL in the secret.
#[test]
fn a_send_a_rule_with_no_host_clears_is_never_said_to_go_to_the_url_in_the_secret() {
    let yaml = r#"nika: self-and-open
secrets:
  hook:
    source: env
    key: HOOK
    egress:
      - to: "nika:notify"
        host_from_self: true
      - to: "nika:fetch"
permits:
  tools: ["nika:notify", "nika:fetch"]
  net: { http: ["hooks.example.com", "api.example.com"] }
tasks:
  page:
    invoke: { tool: "nika:notify", args: { channel: webhook, target: "${{ secrets.hook }}", message: down } }
  ping:
    invoke: { tool: "nika:fetch", args: { url: "https://api.example.com/x", headers: { x-hook: "${{ secrets.hook }}" } } }
"#;
    let out = console(yaml);
    let row: Vec<&str> = rung(&out, "SECRETS")
        .into_iter()
        .filter(|row| row.contains("→ api.example.com"))
        .collect();
    assert!(
        row == [
            " ⚠ SECRETS  sanctioned · secret `hook` → api.example.com · egress.to nika:notify · \
             nika:fetch pins no host (any host the tool reaches) · `hook` has more than one rule \
             or more than one task, so no single form replaces its `egress:` list"
        ],
        "a send a rule with no host clears is never said to go to the url in the secret"
    );
}

/// One rule pins crm.example.com on `nika:notify`, one pins no host on `nika:fetch`, and one task
/// sends to other.example.com: a form that replaces the `egress:` list would name both sinks in
/// one `to:` and drop the notify rule, so the row prints none.
#[test]
fn a_rule_list_over_two_sinks_is_offered_no_single_form() {
    let yaml = relay("crm.example.com", true).replace(
        r#"egress: [{ to: "nika:fetch", host: "crm.example.com" }]"#,
        r#"egress: [{ to: "nika:notify", host: "crm.example.com" }, { to: "nika:fetch" }]"#,
    );
    let out = console(&yaml);
    assert!(
        rung(&out, "SECRETS")[1..]
            == [
                " ⚠ SECRETS  sanctioned · secret `token` → other.example.com · egress.to \
                 nika:notify · nika:fetch pins crm.example.com on nika:notify, not \
                 other.example.com, and a rule with no host clears any host the tool reaches"
            ],
        "a rule list over two sinks is offered no single form"
    );
}

/// One rule with no host clears two sends of `token`: `to_a` to a.example.com, and `to_h` to a
/// host computed at run. The form that pins a.example.com would leave `to_h` no rule, so the row
/// prints none, and the file it would print refuses `to_h`.
#[test]
fn a_rule_that_clears_a_second_send_is_offered_no_single_form() {
    let yaml = r#"nika: two-sends
secrets:
  token: { source: env, key: TOKEN, egress: [{ to: "nika:fetch" }] }
inputs:
  h: { type: string, default: "b.example.com" }
permits:
  tools: ["nika:fetch"]
  net: { http: ["a.example.com", "b.example.com"] }
tasks:
  to_a:
    invoke: { tool: "nika:fetch", args: { url: "https://a.example.com/x", headers: { authorization: "Bearer ${{ secrets.token }}" } } }
  to_h:
    with: { h: "${{ inputs.h }}" }
    invoke: { tool: "nika:fetch", args: { url: "https://${{ with.h }}/x", headers: { authorization: "Bearer ${{ secrets.token }}" } } }
"#;
    let out = console(yaml);
    let rows: Vec<&str> = rung(&out, "SECRETS")
        .into_iter()
        .filter(|row| row.contains("→ a.example.com"))
        .collect();
    assert!(
        rows == [
            " ⚠ SECRETS  sanctioned · secret `token` → a.example.com · egress.to nika:fetch pins \
             no host (any host the tool reaches) · `token` has more than one rule or more than one \
             task, so no single form replaces its `egress:` list"
        ],
        "a rule that clears a second send is offered no single form"
    );
    let pinned = yaml.replace(
        r#"egress: [{ to: "nika:fetch" }]"#,
        r#"egress: [{ to: "nika:fetch", host: "a.example.com" }]"#,
    );
    let refused: Vec<String> = nika_check::check(&parsed(&pinned))
        .secret_leaks
        .into_iter()
        .map(|l| l.task)
        .collect();
    assert!(
        refused == ["to_h"],
        "with the pin of a.example.com, the send to the computed host is refused"
    );
}

/// `token` may go to the agent, which holds `nika:fetch` under a `permits.net.http` of two hosts:
/// the agent chooses its hosts at run among that grant, so the row names no URL. Beside a request
/// whose URL is computed at run, through a rule with no host on `nika:fetch`, the row names both.
#[test]
fn an_agent_sink_is_said_to_choose_its_hosts_among_the_grant() {
    let yaml = r#"nika: agent-hosts
model: mock/echo
secrets:
  token: { source: env, key: T, egress: [{ to: "agent" }] }
permits:
  tools: ["nika:fetch"]
  net: { http: ["a.example.com", "b.example.com"] }
tasks:
  ask:
    agent: { prompt: "call with ${{ secrets.token }}", tools: ["nika:fetch"], max_tokens_total: 10 }
"#;
    let out = console(yaml);
    let rows: Vec<&str> = rung(&out, "SECRETS")
        .into_iter()
        .filter(|row| row.contains("sanctioned · secret"))
        .collect();
    assert!(
        rows == [
            " ⚠ SECRETS  sanctioned · secret `token` → a.example.com · egress.to agent pins no \
             host (any host the agent reaches) · the agent chooses its hosts at run among \
             permits.net.http, so no `host:` can pin them · permits.net.http bounds them",
            " ⚠ SECRETS  sanctioned · secret `token` → b.example.com · egress.to agent pins no \
             host (any host the agent reaches) · the agent chooses its hosts at run among \
             permits.net.http, so no `host:` can pin them · permits.net.http bounds them"
        ],
        "an agent sink is said to choose its hosts among the grant"
    );
    let beside = yaml
        .replace(
            r#"egress: [{ to: "agent" }]"#,
            r#"egress: [{ to: "agent" }, { to: "nika:fetch" }]"#,
        )
        .replace(
            "tasks:\n",
            "inputs:\n  h: { type: string, default: a.example.com }\ntasks:\n",
        )
        + "  send:\n    with: { h: \"${{ inputs.h }}\" }\n    invoke: { tool: \"nika:fetch\", args: { \
           url: \"https://${{ with.h }}/x\", headers: { x-key: \"${{ secrets.token }}\" } } }\n";
    let out = console(&beside);
    let row = rung(&out, "SECRETS")
        .into_iter()
        .find(|row| row.contains("→ a.example.com"))
        .unwrap_or_default();
    assert!(
        row.ends_with(
            "egress.to agent · nika:fetch pins no host (any host the tool reaches) · an agent \
             chooses its hosts at run among permits.net.http, and a URL whose host is not written \
             in it (a `${{ }}` value, `const:` included) has none, so no `host:` can pin it · \
             permits.net.http bounds it"
        ),
        "an agent sink is said to choose its hosts among the grant"
    );
}

/// A rule on a sink that reaches no host (`exec`, `outputs`) beside the rule on `agent` says
/// nothing about a host: the row is the agent's, and names no URL.
#[test]
fn a_rule_on_a_sink_with_no_host_leaves_the_agent_row_as_it_is() {
    let yaml = r#"nika: agent-hosts
model: mock/echo
secrets:
  token: { source: env, key: T, egress: [{ to: "agent" }, { to: "SINK" }] }
permits:
  tools: ["nika:fetch"]
  net: { http: ["a.example.com"] }
tasks:
  ask:
    agent: { prompt: "call with ${{ secrets.token }}", tools: ["nika:fetch"], max_tokens_total: 10 }
"#;
    for sink in ["exec", "outputs"] {
        let out = console(&yaml.replace("SINK", sink));
        let row = rung(&out, "SECRETS")
            .into_iter()
            .find(|row| row.contains("→ a.example.com"))
            .unwrap_or_default();
        assert!(
            row.ends_with(&format!(
                "egress.to agent · {sink} pins no host (any host the agent reaches) · the agent \
                 chooses its hosts at run among permits.net.http, so no `host:` can pin them · \
                 permits.net.http bounds them"
            )) && !row.contains("URL"),
            "{sink}: a rule on a sink with no host leaves the agent row as it is"
        );
    }
}

/// `page` sends to the URL in `secrets.hook`, whose one rule on `nika:notify` names no host,
/// beside `get`, which reaches a host computed at run. `--infer-permits` asks for that host once
/// it is resolved, and a host added to `permits.net.http` is one a URL whose rule reads its host
/// from the secret can reach: the row of `hook` offers no `host_from_self` form there, and offers
/// it without `get`.
#[test]
fn a_row_offers_no_self_form_beside_a_host_resolved_at_run() {
    let yaml = r#"nika: resolved
inputs:
  h: { type: string }
secrets:
  hook: { source: env, key: HOOK, egress: [{ to: "nika:notify" }] }
permits:
  tools: ["nika:notify", "nika:fetch"]
  net: { http: ["hooks.example.com"] }
tasks:
  page:
    invoke: { tool: "nika:notify", args: { channel: webhook, target: "${{ secrets.hook }}", message: down } }
  get:
    invoke: { tool: "nika:fetch", args: { url: "https://${{ inputs.h }}/v1" } }
"#;
    let row_of_hook = |out: &str| -> String {
        out.lines()
            .find(|line| line.contains("secret `hook`"))
            .unwrap_or_default()
            .to_owned()
    };
    let out = console(yaml);
    let row = row_of_hook(&out);
    assert!(
        row.contains("no `host_from_self` form beside a grant this check prints")
            && !row.contains("exact form"),
        "a row offers no self form beside a host resolved at run"
    );
    let alone = yaml
        .replace("inputs:\n  h: { type: string }\n", "")
        .split("  get:")
        .next()
        .unwrap_or_default()
        .to_owned();
    assert!(
        !alone.contains("inputs") && alone.ends_with("message: down } }\n"),
        "a row offers no self form beside a host resolved at run"
    );
    let out = console(&alone);
    assert!(
        row_of_hook(&out)
            .contains("exact form: egress: [{ to: \"nika:notify\", host_from_self: true }]"),
        "a row offers no self form beside a host resolved at run"
    );
}

/// `page` sends to the URL in `secrets.hook`, whose one rule on `nika:notify` names no host,
/// beside `run`, which hands `curl` the argument `arg`, and the start of the note
/// `--infer-permits` prints for `run`. The row of `hook` holds back the `host_from_self` form
/// beside that note, which asks for the host `run` reaches once it is resolved.
fn holds_back_beside_exec(arg: &str, note: &str) {
    let yaml = format!(
        "nika: resolved-exec\ninputs:\n  h: {{ type: string }}\nsecrets:\n  hook: {{ source: env, \
         key: HOOK, egress: [{{ to: \"nika:notify\" }}] }}\npermits:\n  tools: [\"nika:notify\"]\n  \
         net: {{ http: [\"hooks.example.com\"] }}\n  exec: [\"curl\"]\ntasks:\n  page:\n    \
         invoke: {{ tool: \"nika:notify\", args: {{ channel: webhook, target: \"${{{{ secrets.hook \
         }}}}\", message: down }} }}\n  run:\n    exec: {{ command: [\"curl\", \"{arg}\"] }}\n"
    );
    let wf = parsed(&yaml);
    let report = nika_check::check(&wf);
    assert!(
        report.permits.notes.iter().any(|n| n.starts_with(note)),
        "{arg}: the note holds the host back beside exec"
    );
    let out = console_of(&report, &wf, &yaml);
    let row = out
        .lines()
        .find(|line| line.contains("secret `hook`"))
        .unwrap_or_default();
    assert!(
        row.contains("no `host_from_self` form beside a grant this check prints")
            && !row.contains("exact form"),
        "{arg}: the row offers no self form beside exec"
    );
}

#[test]
fn a_row_offers_no_self_form_beside_an_exec_url_whose_host_is_computed() {
    holds_back_beside_exec(
        "https://${{ inputs.h }}/v1",
        "task `run` runs a URL whose host is computed",
    );
}

#[test]
fn a_row_offers_no_self_form_beside_an_exec_argument_computed_at_run() {
    holds_back_beside_exec(
        "${{ inputs.h }}",
        "task `run` hands `curl` a computed argument and no literal URL",
    );
}

/// JOURNEY names each remote MCP server a task reaches (ADR-158 §9): its endpoint, then the
/// binding the human reads before the run, or `no credential` for a server bound to no
/// connection.
#[test]
fn journey_names_each_remote_mcp_server_and_its_credential() {
    let yaml = "nika: remote\npermits:\n  tools: [\"mcp:search/query\", \"mcp:docs/read\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  find:\n    invoke: { tool: \"mcp:search/query\" }\n  read:\n    invoke: { tool: \"mcp:docs/read\" }\n";
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "search":{"url":"https://mcp.example.com/mcp","connection":"api"},
        "docs":{"url":"https://mcp.example.com/docs"}}}"#;
    let project = nika_schema::types::project::parse(
        "nika: p\nconnections:\n  api:\n    base_url: \"https://mcp.example.com\"\n    credential: { source: env, key: API_TOKEN }\n    mcp: { header: Authorization, scheme: Bearer }\n",
    )
    .expect("the project parses");
    let wf = parsed(yaml);
    let report = nika_check::check_composed_connected(
        &wf,
        "w.nika",
        &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.to_owned()),
            other => Err(format!("absent: {other}")),
        },
        &nika_check::ConnectionMap::from_project("./nika.yaml", &project),
    );
    assert!(report.is_clean(), "{:?}", report.findings);
    let out = console_of(&report, &wf, yaml);
    let rows: Vec<&str> = (rung(&out, "JOURNEY").into_iter())
        .filter(|line| line.contains("MCP server"))
        .collect();
    assert_eq!(
        rows,
        [
            " ✔ JOURNEY task `find` reaches MCP server `search` at https://mcp.example.com/mcp · \
             secret api (env API_TOKEN, ./nika.yaml) → https://mcp.example.com (Authorization) · \
             mcp:search",
            " ✔ JOURNEY task `read` reaches MCP server `docs` at https://mcp.example.com/docs · no \
             credential",
        ]
    );
}

/// A server whose connection the lane refused is marked as refused in JOURNEY, never as in
/// order, and CONNECTIONS names why.
#[test]
fn journey_marks_a_refused_connection_as_refused() {
    let yaml = "nika: remote\npermits:\n  tools: [\"mcp:search/query\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  find:\n    invoke: { tool: \"mcp:search/query\" }\n";
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "search":{"url":"https://mcp.example.com/mcp","connection":"ghost"}}}"#;
    let project = nika_schema::types::project::parse(
        "nika: p\nconnections:\n  api:\n    base_url: \"https://mcp.example.com\"\n    credential: { source: env, key: API_TOKEN }\n    mcp: { header: Authorization }\n",
    )
    .expect("the project parses");
    let wf = parsed(yaml);
    let report = nika_check::check_composed_connected(
        &wf,
        "w.nika",
        &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.to_owned()),
            other => Err(format!("absent: {other}")),
        },
        &nika_check::ConnectionMap::from_project("./nika.yaml", &project),
    );
    let out = console_of(&report, &wf, yaml);
    let rows: Vec<&str> = (rung(&out, "JOURNEY").into_iter())
        .filter(|line| line.contains("MCP server"))
        .collect();
    assert_eq!(
        rows,
        [
            " ✖ JOURNEY task `find` reaches MCP server `search` at https://mcp.example.com/mcp · \
          connection `ghost` is refused (see CONNECTIONS)"
        ]
    );
}

/// A server whose `url` the lane refused is marked as refused in JOURNEY with that cause, never
/// as its connection's, even bound to a connection the project declares, and names no endpoint.
#[test]
fn journey_names_a_refused_url_as_the_cause() {
    let yaml = "nika: remote\npermits:\n  tools: [\"mcp:search/query\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  find:\n    invoke: { tool: \"mcp:search/query\" }\n";
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "search":{"url":"https://mcp.example.com/mcp?key=k","connection":"api"}}}"#;
    let project = nika_schema::types::project::parse(
        "nika: p\nconnections:\n  api:\n    base_url: \"https://mcp.example.com\"\n    credential: { source: env, key: API_TOKEN }\n    mcp: { header: Authorization }\n",
    )
    .expect("the project parses");
    let wf = parsed(yaml);
    let report = nika_check::check_composed_connected(
        &wf,
        "w.nika",
        &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.to_owned()),
            other => Err(format!("absent: {other}")),
        },
        &nika_check::ConnectionMap::from_project("./nika.yaml", &project),
    );
    let out = console_of(&report, &wf, yaml);
    let rows: Vec<&str> = (rung(&out, "JOURNEY").into_iter())
        .filter(|line| line.contains("MCP server"))
        .collect();
    assert_eq!(
        rows,
        [
            " ✖ JOURNEY task `find` reaches MCP server `search` · its `url` is refused (see \
          CONNECTIONS)"
        ]
    );
    assert!(!out.contains("connection `api` is refused"), "{out}");
}

/// A server whose `catalog` binding the lane refused (its entry's remote URLs do not include the
/// server's `url`) is marked as refused in JOURNEY with that cause, at its endpoint.
#[test]
fn journey_names_a_refused_catalog_binding_as_the_cause() {
    let yaml = "nika: remote\npermits:\n  tools: [\"mcp:search/query\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  find:\n    invoke: { tool: \"mcp:search/query\" }\n";
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "search":{"url":"https://mcp.example.com/mcp","catalog":"exa"}}}"#;
    let wf = parsed(yaml);
    let report = nika_check::check_composed_connected(
        &wf,
        "w.nika",
        &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.to_owned()),
            other => Err(format!("absent: {other}")),
        },
        &nika_check::ConnectionMap::new(),
    );
    let out = console_of(&report, &wf, yaml);
    let rows: Vec<&str> = (rung(&out, "JOURNEY").into_iter())
        .filter(|line| line.contains("MCP server"))
        .collect();
    assert_eq!(
        rows,
        [
            " ✖ JOURNEY task `find` reaches MCP server `search` at https://mcp.example.com/mcp · \
             its `catalog` binding is refused (see CONNECTIONS)"
        ]
    );
}

/// TRIFECTA names what armed the private-read leg (ADR-158 §9): here the default of the
/// connection a remote MCP server is bound to, its tool declaring no role.
#[test]
fn trifecta_names_the_connection_default_that_armed_the_private_read_leg() {
    let yaml = "nika: mail-digest\nmodel: mock/echo\npermits:\n  tools: [\"mcp:mail/read_inbox\", \"mcp:relay/send\"]\n  net: { http: [\"mail.example.com\", \"relay.example.com\"] }\ntasks:\n  inbox:\n    invoke: { tool: \"mcp:mail/read_inbox\", args: {} }\n  send:\n    with: { mail: \"${{ tasks.inbox.output }}\" }\n    invoke: { tool: \"mcp:relay/send\", args: { body: \"${{ with.mail }}\" } }\n";
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "mail":{"url":"https://mail.example.com/mcp","connection":"mail"},
        "relay":{"url":"https://relay.example.com/mcp"}}}"#;
    let pins = r#"{"mcp_pins_format":1,"servers":{
        "mail":{"pinned_at":"t","tools":{"read_inbox":{"pin":"blake3:00","description":"","inputSchema":{}}}},
        "relay":{"pinned_at":"t","tools":{"send":{"pin":"blake3:01","description":"","inputSchema":{},"roles":[]}}}}}"#;
    let project = nika_schema::types::project::parse(
        "nika: p\nconnections:\n  mail:\n    base_url: \"https://mail.example.com\"\n    credential: { source: env, key: MAIL_TOKEN }\n    mcp: { header: Authorization, scheme: Bearer }\n",
    )
    .expect("the project parses");
    let wf = parsed(yaml);
    let report = nika_check::check_composed_connected(
        &wf,
        "w.nika",
        &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.to_owned()),
            ".nika/mcp_pins.json" => Ok(pins.to_owned()),
            other => Err(format!("absent: {other}")),
        },
        &nika_check::ConnectionMap::from_project("./nika.yaml", &project),
    );
    assert_eq!(report.trifecta_findings.len(), 1, "{:?}", report.findings);
    let out = console_of(&report, &wf, yaml);
    let rows: Vec<&str> = (rung(&out, "TRIFECTA").into_iter())
        .filter(|line| line.contains("NIKA-SEC-009"))
        .collect();
    assert_eq!(rows.len(), 1, "{out}");
    assert!(
        rows[0].ends_with(
            " · leg ① from the default of connection `mail` (`reads_private`) for MCP server \
             `mail` at task `inbox`"
        ),
        "{}",
        rows[0]
    );
}

/// Three refusals, each on its own pipeline: each of the first two names the source of the
/// private-read leg that sits on its own flow, never the other's; the third, whose flow holds no
/// source, names every source of the workflow and says so.
#[test]
fn trifecta_names_each_refusals_own_source() {
    let yaml = "nika: three-digests\nmodel: mock/echo\npermits:\n  tools: [\"mcp:mail/read_inbox\", \"mcp:notes/read\", \"mcp:search/find\", \"mcp:relay/send\", \"mcp:relay/post\", \"mcp:relay/share\"]\n  net: { http: [\"mail.example.com\", \"notes.example.com\", \"search.example.com\", \"relay.example.com\"] }\ntasks:\n  inbox:\n    invoke: { tool: \"mcp:mail/read_inbox\", args: {} }\n  send:\n    with: { mail: \"${{ tasks.inbox.output }}\" }\n    invoke: { tool: \"mcp:relay/send\", args: { body: \"${{ with.mail }}\" } }\n  notes:\n    invoke: { tool: \"mcp:notes/read\", args: {} }\n  post:\n    with: { note: \"${{ tasks.notes.output }}\" }\n    invoke: { tool: \"mcp:relay/post\", args: { body: \"${{ with.note }}\" } }\n  search:\n    invoke: { tool: \"mcp:search/find\", args: {} }\n  share:\n    with: { hit: \"${{ tasks.search.output }}\" }\n    invoke: { tool: \"mcp:relay/share\", args: { body: \"${{ with.hit }}\" } }\n";
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "mail":{"url":"https://mail.example.com/mcp","connection":"mail"},
        "notes":{"url":"https://notes.example.com/mcp","connection":"notes"},
        "search":{"url":"https://search.example.com/mcp"},
        "relay":{"url":"https://relay.example.com/mcp"}}}"#;
    let pins = r#"{"mcp_pins_format":1,"servers":{
        "mail":{"pinned_at":"t","tools":{"read_inbox":{"pin":"blake3:00","description":"","inputSchema":{}}}},
        "notes":{"pinned_at":"t","tools":{"read":{"pin":"blake3:01","description":"","inputSchema":{}}}},
        "search":{"pinned_at":"t","tools":{"find":{"pin":"blake3:02","description":"","inputSchema":{},"roles":[]}}},
        "relay":{"pinned_at":"t","tools":{
            "send":{"pin":"blake3:03","description":"","inputSchema":{},"roles":[]},
            "post":{"pin":"blake3:04","description":"","inputSchema":{},"roles":[]},
            "share":{"pin":"blake3:05","description":"","inputSchema":{},"roles":[]}}}}}"#;
    let project = nika_schema::types::project::parse(
        "nika: p\nconnections:\n  mail:\n    base_url: \"https://mail.example.com\"\n    credential: { source: env, key: MAIL_TOKEN }\n    mcp: { header: Authorization, scheme: Bearer }\n  notes:\n    base_url: \"https://notes.example.com\"\n    credential: { source: env, key: NOTES_TOKEN }\n    mcp: { header: Authorization, scheme: Bearer }\n",
    )
    .expect("the project parses");
    let wf = parsed(yaml);
    let report = nika_check::check_composed_connected(
        &wf,
        "w.nika",
        &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.to_owned()),
            ".nika/mcp_pins.json" => Ok(pins.to_owned()),
            other => Err(format!("absent: {other}")),
        },
        &nika_check::ConnectionMap::from_project("./nika.yaml", &project),
    );
    let sinks: Vec<&str> = (report.trifecta_findings.iter())
        .map(|f| f.task.as_str())
        .collect();
    assert_eq!(sinks, ["send", "post", "share"], "{:?}", report.findings);
    let out = console_of(&report, &wf, yaml);
    let rows: Vec<&str> = (rung(&out, "TRIFECTA").into_iter())
        .filter(|line| line.contains("NIKA-SEC-009"))
        .collect();
    assert_eq!(rows.len(), 3, "{out}");
    let mail = "the default of connection `mail` (`reads_private`) for MCP server `mail` at task \
                `inbox`";
    let notes = "the default of connection `notes` (`reads_private`) for MCP server `notes` at \
                 task `notes`";
    assert!(
        rows[0].ends_with(&format!(" · leg ① from {mail}")),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].ends_with(&format!(" · leg ① from {notes}")),
        "{}",
        rows[1]
    );
    assert!(
        rows[2].ends_with(&format!(" · leg ① in this workflow from {mail}, {notes}")),
        "{}",
        rows[2]
    );
}

/// `ask` fetches with `token` in its header, `pick` reads the response, and `send` posts what
/// `pick` found; `extra` holds more rules of `token`.
fn keyed_fetch(extra: &str) -> String {
    format!(
        "nika: w\npermits:\n  net: {{ http: [\"api.example.com\", \"sink.example.com\"] }}\n  tools: [\"nika:fetch\", \"nika:jq\"]\nsecrets:\n  token:\n    source: env\n    key: T\n    egress:\n      - {{ to: \"nika:fetch\", host: \"api.example.com\" }}\n{extra}tasks:\n  ask:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"https://api.example.com/v1/choose\"\n        headers: {{ Authorization: \"Bearer ${{{{ secrets.token }}}}\" }}\n        mode: raw\n  pick:\n    with: {{ got: \"${{{{ tasks.ask.output }}}}\" }}\n    invoke: {{ tool: \"nika:jq\", args: {{ expression: \".choice\", input: \"${{{{ with.got }}}}\" }} }}\n  send:\n    with: {{ body: \"${{{{ tasks.pick.output }}}}\" }}\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"https://sink.example.com/in\", method: POST, body: \"${{{{ with.body }}}}\" }} }}\n"
    )
}

/// The secret goes to the host its fetch names; what goes on to the next host is a result
/// obtained with it, and the JOURNEY rung says so, refused or sanctioned alike.
#[test]
fn a_keyed_fetch_response_is_named_as_a_result_not_as_the_secret() {
    let journey = [
        " ⚠ JOURNEY regulated · 0 sources · 2 destinations · 0 model endpoints",
        " ⚠ JOURNEY secret `token` flows to api.example.com · review consent before the run",
        " ⚠ JOURNEY a result obtained with secret `token` flows to sink.example.com · review \
         consent before the run",
    ];
    let refused = console(&keyed_fetch(""));
    assert_eq!(rung(&refused, "JOURNEY"), journey, "{refused}");
    let rules =
        "      - { to: \"nika:jq\" }\n      - { to: \"nika:fetch\", host: \"sink.example.com\" }\n";
    let sanctioned = console(&keyed_fetch(rules));
    assert_eq!(rung(&sanctioned, "JOURNEY"), journey, "{sanctioned}");
    let rows = rung(&sanctioned, "SECRETS");
    assert!(
        rows.iter()
            .any(|row| row.contains("sanctioned · secret `token` → api.example.com · ")),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|row| row
            .contains("sanctioned · a result obtained with secret `token` → sink.example.com · ")),
        "{rows:?}"
    );
}

/// One `agent:` task under the `run.access` lines given, the model line written as given.
fn seated_by(access: &str, model_line: &str) -> String {
    format!(
        "nika: seat\n{model_line}permits: {{}}\nrun:\n  access:\n{access}tasks:\n  ask:\n    \
         agent:\n      prompt: \"audit the parser\"\n"
    )
}

/// One `agent:` task on the seat `via`, over `acp`.
fn seated(via: &str, model_line: &str) -> String {
    seated_by(&format!("    via: {via}\n    protocol: acp\n"), model_line)
}

/// A declared seat with no model is counted and named: its task data leaves the machine
/// through it, under terms Nika does not know.
#[test]
fn a_seat_with_no_model_is_a_counted_destination() {
    let out = console(&seated("opencode", ""));
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ✔ JOURNEY internal · 0 sources · 0 destinations · 0 model endpoints · 1 seat · no \
             secret reaches an external destination",
            " ✔ JOURNEY seat opencode · 1 task · task data leaves this machine through the seat · \
             its terms: unknown",
        ]
    );
}

/// A seat that runs an API model never prints that API's retention or training terms.
#[test]
fn a_seat_with_an_api_model_prints_no_api_terms() {
    let out = console(&seated("codex", "model: openai/gpt-5.5\n"));
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ✔ JOURNEY internal · 0 sources · 0 destinations · 1 model endpoint · 1 seat · no \
             secret reaches an external destination",
            " ✔ JOURNEY seat codex · 1 task · task data leaves this machine through the seat · \
             its terms: unknown",
        ]
    );
}

/// `OpenCode`'s free model: the seat's row, then the dated sentence its terms source states.
#[test]
fn a_free_model_on_opencode_prints_its_dated_terms() {
    let out = console(&seated("opencode", "model: opencode/big-pickle\n"));
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ✔ JOURNEY internal · 0 sources · 0 destinations · 1 model endpoint · 1 seat · no \
             secret reaches an external destination",
            " ✔ JOURNEY seat opencode · 1 task · task data leaves this machine through the seat · \
             its terms: below",
            " ✔ JOURNEY seat opencode · opencode/big-pickle is one of its free models: what it \
             receives may be used to improve the model (https://opencode.ai/docs/console/models, \
             read 2026-12-12)",
        ]
    );
}

/// A run held to `acp` that names no seat runs on one a launch chooses: named so, its terms
/// unknown, never its API model's.
#[test]
fn a_seat_chosen_at_launch_is_named_so() {
    let out = console(&seated_by("    protocol: acp\n", "model: openai/gpt-5.5\n"));
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ✔ JOURNEY internal · 0 sources · 0 destinations · 1 model endpoint · 1 seat · no \
             secret reaches an external destination",
            " ✔ JOURNEY a seat chosen at launch · 1 task · task data leaves this machine through \
             the seat · its terms: unknown",
        ]
    );
}

/// A source that states the terms of one task's model leaves the seat's other tasks unknown.
#[test]
fn a_seat_whose_source_covers_some_models_says_the_rest_are_unknown() {
    let out = console(
        "nika: mixed\npermits: {}\nrun:\n  access:\n    via: opencode\n    protocol: acp\ntasks:\n  \
         a:\n    agent:\n      model: opencode/big-pickle\n      prompt: \"audit\"\n  b:\n    \
         agent:\n      prompt: \"fix\"\n",
    );
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ✔ JOURNEY internal · 0 sources · 0 destinations · 1 model endpoint · 1 seat · no \
             secret reaches an external destination",
            " ✔ JOURNEY seat opencode · 2 tasks · task data leaves this machine through the seat · \
             its terms: unknown, except the models below",
            " ✔ JOURNEY seat opencode · opencode/big-pickle is one of its free models: what it \
             receives may be used to improve the model (https://opencode.ai/docs/console/models, \
             read 2026-12-12)",
        ]
    );
}

/// A secret in a seated prompt flows to the seat: never « no secret reaches an external
/// destination » above the row that says the task data leaves through it.
#[test]
fn a_secret_in_a_seated_prompt_is_a_flow_to_the_seat() {
    let out = console(concat!(
        "nika: secret\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: opencode\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
    ));
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ⚠ JOURNEY regulated · 0 sources · 0 destinations · 0 model endpoints · 1 seat",
            " ⚠ JOURNEY secret `tok` flows to seat opencode · review consent before the run",
            " ✔ JOURNEY seat opencode · 1 task · task data leaves this machine through the seat · \
             its terms: unknown",
        ]
    );
}

/// A seat whose every task names a local model says the model runs here, never that the data
/// stays: the seat itself still receives it.
#[test]
fn a_local_model_through_a_seat_is_named_local() {
    let out = console(&seated("opencode", "model: ollama/llama3.2\n"));
    assert_eq!(
        rung(&out, "JOURNEY"),
        [
            " ✔ JOURNEY internal · 0 sources · 0 destinations · 1 model endpoint · 1 seat · no \
             secret reaches an external destination",
            " ✔ JOURNEY seat opencode · 1 task · task data goes through the seat to a local model \
             · its terms: unknown",
        ]
    );
}

/// A task with no seat keeps its line and its cloud endpoint's sourced terms.
#[test]
fn an_api_task_without_a_seat_keeps_its_journey() {
    let out = console(
        "nika: api\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n",
    );
    let lines = rung(&out, "JOURNEY");
    assert_eq!(
        lines[0],
        " ✔ JOURNEY internal · 0 sources · 0 destinations · 1 model endpoint · no secret reaches \
         an external destination"
    );
    assert!(
        lines[1].starts_with(
            " ✔ JOURNEY cloud endpoint openai · task data leaves this machine · retention "
        ),
        "{lines:?}"
    );
    assert!(lines.iter().all(|line| !line.contains("seat")), "{lines:?}");
}

/// « Stays on this machine » is said only where it is known: a local provider at its own address,
/// with a model that is not one of its cloud. A server on this machine put in a provider's place
/// may be a gateway to a cloud, and says that where it sends the data is not known.
#[test]
fn task_data_stays_only_with_a_local_provider_at_its_own_address() {
    let words = |model: &str, moved: Option<&str>| {
        let endpoint = nika_check::ModelEndpoint::resolved(String::new(), model.to_owned());
        crate::journey_words(&endpoint, moved)
    };
    let own = "ollama/qwen3.5:4b";
    assert_eq!(
        words(own, None),
        "local endpoint ollama · task data stays on this machine"
    );
    for cloud in ["ollama/gpt-oss:120b-cloud", "ollama/gemma4:cloud"] {
        assert_eq!(
            words(cloud, None),
            format!(
                "endpoint ollama · the name of {cloud} marks a model its cloud runs · where task \
                 data ends is not known here"
            )
        );
    }
    assert!(
        words("deepseek/deepseek-flash", None)
            .starts_with("cloud endpoint deepseek · task data leaves this machine · retention ")
    );
    // The person's own endpoint, whichever provider's place it takes.
    for (model, provider) in [(own, "ollama"), ("deepseek/deepseek-flash", "deepseek")] {
        for here in ["localhost:4000", "127.0.0.1:4000", "[::1]:4000"] {
            assert_eq!(
                words(model, Some(here)),
                format!(
                    "your own endpoint for {provider} at {here} on this machine · where that \
                     server sends task data is not known here"
                )
            );
        }
        for away in ["gpu.invalid:11434", "192.0.2.7:4000", "gateway.example"] {
            assert_eq!(
                words(model, Some(away)),
                format!(
                    "your own endpoint for {provider} at {away} · task data leaves this machine"
                )
            );
        }
        assert_eq!(
            words(model, Some("")),
            format!(
                "your own endpoint for {provider} · whether task data leaves this machine is not \
                 known here"
            )
        );
    }
}

/// One `infer:` task on `model`, and nothing else.
fn infers(model: &str) -> String {
    format!(
        "nika: one\nmodel: {model}\npermits: {{}}\ntasks:\n  t:\n    infer: {{ prompt: \"x\", max_tokens: 5 }}\n"
    )
}

/// The check says of a cloud model of a local provider what a compile says of it; a model that
/// runs here has no row.
#[test]
fn a_local_providers_cloud_model_has_its_row() {
    let named = |model: &str| -> Vec<String> {
        (rung(&console(&infers(model)), "JOURNEY").into_iter())
            .filter(|line| line.contains("endpoint ollama"))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        named("ollama/gpt-oss:120b-cloud"),
        [
            " ✔ JOURNEY endpoint ollama · the name of ollama/gpt-oss:120b-cloud marks a model its \
             cloud runs · where task data ends is not known here"
        ]
    );
    assert_eq!(named("ollama/qwen3.5:4b"), Vec::<String>::new());
}

/// Each way a file can send data off this machine, alone; and the ones that keep it here.
#[test]
fn a_file_leaves_by_its_model_its_seat_a_host_or_an_mcp_tool() {
    let leaves = |yaml: &str| crate::journey_leaves(&nika_check::check(&parsed(yaml)).data_journey);
    let fetches = |url: &str| {
        format!(
            "nika: page\npermits:\n  net: {{ http: [\"localhost\", \"example.com\"] }}\n  tools: [\"nika:fetch\"]\ntasks:\n  page:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"{url}\" }} }}\n"
        )
    };
    let tool = "nika: remote\npermits:\n  tools: [\"mcp:docs/read\"]\ntasks:\n  read:\n    invoke: { tool: \"mcp:docs/read\" }\n";
    for here in [
        infers("mock/echo"),
        infers("ollama/qwen3.5:4b"),
        fetches("http://localhost:8080/a"),
    ] {
        assert!(!leaves(&here), "{here}");
    }
    for away in [
        infers("deepseek/deepseek-flash"),
        infers("ollama/gpt-oss:120b-cloud"),
        fetches("https://example.com/a"),
        seated("opencode", ""),
        seated("opencode", "model: ollama/llama3.2\n"),
        tool.to_owned(),
    ] {
        assert!(leaves(&away), "{away}");
    }
}
