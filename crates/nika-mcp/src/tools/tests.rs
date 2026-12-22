// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

/// Every tool the oracle serves declares its behaviour, and names
/// itself. The hints are what a client reads to stop interrupting a
/// human on a read-only call; a blank title is a tool that never
/// introduced itself. Found 2026-07-28: all nine served NONE, so a
/// pure-read oracle felt exactly as dangerous as a shell.
#[test]
fn every_served_tool_declares_read_only_behaviour_and_a_title() {
    let catalog = catalog();
    let tools = catalog.as_array().expect("the catalog is an array");
    assert!(!tools.is_empty(), "the oracle serves no tools at all");
    for tool in tools {
        let name = tool["name"].as_str().expect("every tool has a name");
        assert!(
            !tool["title"].as_str().unwrap_or_default().is_empty(),
            "{name} serves no display title — add it to display_title()"
        );
        let hints = &tool["annotations"];
        assert_eq!(hints["readOnlyHint"], json!(true), "{name} readOnlyHint");
        assert_eq!(hints["destructiveHint"], json!(false), "{name} destructive");
        assert_eq!(hints["idempotentHint"], json!(true), "{name} idempotent");
        assert_eq!(hints["openWorldHint"], json!(false), "{name} openWorld");
    }
}

/// `nika_inspect` serves the projection VERBATIM — byte-equal with
/// `nika_graph::project` on the same source (one projector, three
/// protocols: this pin is the MCP leg of the LSP's parity law).
#[test]
fn inspect_serves_the_canonical_projection_verbatim() {
    let yaml = "nika: w\npermits: { exec: [\"true\"] }\ntasks:\n  a:\n    exec: { command: [\"true\"] }\n  b:\n    after:\n      a: success\n    exec: { command: [\"true\"] }\n";
    let out = inspect(&serde_json::json!({ "workflow": yaml })).expect("clean");
    let got: Value = serde_json::from_str(&out).expect("json");
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("parses");
    let report = nika_check::check(&wf);
    let expected = serde_json::to_value(nika_graph::project(&wf, &report)).expect("serializes");
    assert_eq!(got, expected);
    assert_eq!(got["graph_format"], 3, "in-payload version");
}

/// Findings → null graph + the one-word reason (the LSP contract,
/// MCP leg) — never a projection of an unproven DAG.
#[test]
fn inspect_refuses_findings_with_a_reason() {
    let yaml = "nika: w\ntasks:\n  a:\n    after:\n      b: success\n    exec: { command: [\"true\"] }\n  b:\n    after:\n      a: success\n    exec: { command: [\"true\"] }\n";
    let out = inspect(&serde_json::json!({ "workflow": yaml })).expect("answers");
    let got: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(got["graph"], Value::Null);
    assert_eq!(got["reason"], "findings");
}

/// A jq program past the bound is a finding on this lane too: `nika_inspect` and `nika_check`
/// answer, the server keeps serving.
#[test]
fn a_jq_program_past_its_bound_is_answered_not_fatal() {
    let parens = "(".repeat(60_000);
    let commas = "1,".repeat(30_000) + "1";
    for expression in [
        "-".repeat(100_000) + "1",
        "try ".repeat(1_000) + "1",
        format!("\"\\(]\"{parens}"),
        format!("\"\\(^\"{parens}"),
        format!("\"\\(if)\"{parens}"),
        format!("{{a: label $x | {commas}}}"),
        format!("{{a: def f: {commas}; f}}"),
    ] {
        let yaml = format!(
            "nika: w\ntasks:\n  t:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: 1, \
             expression: '{expression}' }} }}\n"
        );
        let out = inspect(&serde_json::json!({ "workflow": yaml })).expect("answers");
        let got: Value = serde_json::from_str(&out).expect("json");
        assert_eq!(got["reason"], "findings");
        let checked =
            execute("nika_check", &json!({ "workflow": yaml })).expect_err("the findings answer");
        assert!(
            checked.contains("NIKA-VAR-005") && checked.contains("jq program refused"),
            "a jq program past its bound is answered not fatal"
        );
    }
}

/// #320 repro 3, closed: a hallucinated model over the MCP lane was
/// the LAST surface still auditing green — the rung now reds it with
/// the same payload keys the CLI --json lane carries.
#[test]
fn check_reds_a_bare_model_id_with_the_shared_rung() {
    let yaml = "nika: m\ntasks:\n  think:\n    infer: { prompt: hi, max_tokens: 10, model: \"gpt-5-turbo\" }\n";
    let err = check(&serde_json::json!({ "workflow": yaml, "verbose": true })).expect_err("dirty");
    assert!(
        err.contains("\"models_resolve\": false"),
        "check reds a bare model id with the shared rung"
    );
    assert!(
        err.contains("gpt-5-turbo") && err.contains("bare model id"),
        "check reds a bare model id with the shared rung"
    );
    assert!(
        err.contains("\"code\": \"NIKA-PROVIDER\""),
        "the prefix half stamps the FORM law"
    );
}

#[test]
fn check_reds_a_cataloged_but_unresolvable_provider() {
    let yaml = "nika: m\ntasks:\n  think:\n    infer: { prompt: hi, max_tokens: 10, model: \"azure/gpt-4o\" }\n";
    let err = check(&serde_json::json!({ "workflow": yaml })).expect_err("dirty");
    assert!(
        err.contains("`azure` does not resolve") || err.contains("provider `azure`"),
        "check reds a cataloged but unresolvable provider"
    );
    assert!(
        !err.contains("NIKA-PROVIDER"),
        "azure class stays engine-local"
    );
}

#[test]
fn check_stays_clean_when_every_model_resolves() {
    let yaml = "nika: m\ntasks:\n  think:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n";
    let ok = check(&serde_json::json!({ "workflow": yaml })).expect("clean");
    assert!(
        ok.contains("clean"),
        "check stays clean when every model resolves"
    );
}

#[test]
fn catalog_lists_the_validate_and_learn_tools() {
    let c = catalog();
    let names: Vec<&str> = c
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(
        names,
        [
            "nika_check",
            "nika_inspect",
            "nika_explain",
            "nika_schema",
            "nika_examples",
            "nika_template",
            "nika_canon",
            "nika_catalog",
            "nika_tools"
        ]
    );
    // Each tool carries a JSON-Schema inputSchema (the client validates args).
    for t in c.as_array().expect("array") {
        assert_eq!(t["inputSchema"]["type"], "object");
    }
}

/// #1184 · the tool an agent OBEYS must teach the filter, not just
/// carry the field. A description that says « pick REAL model ids
/// from here » over a list where a fifth of the rows cannot be
/// reached is an instruction to author a workflow that will not run.
#[test]
fn the_catalog_tool_tells_an_agent_to_filter_on_resolves() {
    let c = catalog();
    let entry = c
        .as_array()
        .expect("array")
        .iter()
        .find(|t| t["name"] == "nika_catalog")
        .expect("nika_catalog is advertised");
    let text = entry["description"].as_str().expect("a description");
    assert!(
        text.contains("`resolves`"),
        "the description must name the field it wants filtered: {text}",
    );
    assert!(
        text.contains("resolves` is true"),
        "the description must state the DIRECTION of the filter: {text}",
    );
}

/// #1184 · the payload itself. Marks come from the wire layer or
/// they come from nowhere — a projection where every row reads
/// `false` is `catalog_export()` with the chain dropped.
#[test]
fn the_catalog_payload_marks_what_this_binary_can_resolve() {
    let out = execute("nika_catalog", &json!({ "full": true })).expect("nika_catalog runs");
    let value: Value = serde_json::from_str(&out).expect("nika_catalog emits JSON");
    let providers = value["providers"].as_array().expect("providers");
    let resolving: Vec<&str> = providers
        .iter()
        .filter(|p| p["resolves"] == Value::Bool(true))
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert!(
        !resolving.is_empty(),
        "zero resolving rows means the chain was dropped",
    );
    assert!(
        resolving.len() < providers.len(),
        "this build seats fewer vendors than the catalog carries — \
         a payload marking every row runnable is not measuring",
    );
    for id in &resolving {
        assert!(
            nika_providers::CANONICAL_IDS.contains(id),
            "`{id}` is marked resolving but no adapter carries it",
        );
    }
    for id in nika_providers::CANONICAL_IDS {
        if providers.iter().any(|p| p["id"] == id) {
            assert!(resolving.contains(&id), "`{id}` resolves but is unmarked");
        }
    }
}

/// `mcp: true` serves the MCP server shelf: the same payload as
/// `nika catalog --mcp --json`, tool hubs marked, env vars by name only.
#[test]
fn the_catalog_tool_serves_the_mcp_shelf_on_request() {
    let out =
        execute("nika_catalog", &json!({ "mcp": true, "full": true })).expect("nika_catalog runs");
    let value: Value = serde_json::from_str(&out).expect("the shelf is JSON");
    assert_eq!(value["catalog_version"], 1);
    assert!(
        value.get("providers").is_none(),
        "the shelf is its own envelope"
    );
    let servers = value["mcp_servers"].as_array().expect("mcp_servers");
    assert_eq!(servers.len(), nika_catalog::all_mcp_servers().len());
    let expected = serde_json::to_value(nika_catalog::mcp_export::mcp_shelf_export())
        .expect("the shelf serializes");
    assert_eq!(value, expected, "one builder for the CLI and the oracle");
    let hubs: Vec<&str> = servers
        .iter()
        .filter(|s| {
            s["tags"]
                .as_array()
                .is_some_and(|t| t.contains(&json!("tool-hub")))
        })
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert!(hubs.contains(&"treg"), "treg is a marked hub: {hubs:?}");

    let providers = execute("nika_catalog", &json!({ "mcp": false, "full": true })).expect("runs");
    let value: Value = serde_json::from_str(&providers).expect("JSON");
    assert!(
        value["providers"].is_array(),
        "`mcp: false` keeps the provider catalog"
    );

    let err = execute("nika_catalog", &json!({ "mcp": "yes" })).expect_err("a string is refused");
    assert!(
        err.contains("`mcp` must be a boolean"),
        "the catalog tool serves the mcp shelf on request"
    );
}

/// The shelf leaves compact, and `query` narrows it to the matching
/// servers in shelf order; an empty query is no query.
#[test]
fn the_mcp_shelf_is_compact_and_narrowed_by_a_query() {
    let full = execute("nika_catalog", &json!({ "mcp": true, "full": true })).expect("runs");
    assert!(!full.contains('\n'), "compact JSON, one line");
    let all: Value = serde_json::from_str(&full).expect("JSON");
    let every = all["mcp_servers"].as_array().expect("servers").len();

    let out = execute("nika_catalog", &json!({ "mcp": true, "query": "TOOL-HUB" })).expect("runs");
    let value: Value = serde_json::from_str(&out).expect("JSON");
    assert_eq!(value["catalog_version"], 1);
    let hubs = value["mcp_servers"].as_array().expect("servers");
    assert!(
        !hubs.is_empty() && hubs.len() < every,
        "{} of {every}",
        hubs.len()
    );
    for s in hubs {
        let tagged = s["tags"]
            .as_array()
            .is_some_and(|t| t.contains(&json!("tool-hub")));
        let named = ["id", "title", "category"].iter().any(|k| {
            s[*k]
                .as_str()
                .is_some_and(|v| v.to_ascii_lowercase().contains("tool-hub"))
        });
        assert!(tagged || named, "{s}");
    }

    let blank = execute("nika_catalog", &json!({ "mcp": true, "query": "  " })).expect("runs");
    let bare = execute("nika_catalog", &json!({ "mcp": true })).expect("runs");
    assert_eq!(blank, bare, "a blank query asks nothing");

    let err = execute("nika_catalog", &json!({ "mcp": true, "query": 3 })).expect_err("refused");
    assert!(
        err.contains("`query` must be a string"),
        "the mcp shelf is compact and narrowed by a query"
    );
}

/// The advertised schema names the `mcp` switch, so a client can find it.
#[test]
fn the_catalog_tool_advertises_its_mcp_switch() {
    let c = catalog();
    let entry = c
        .as_array()
        .expect("array")
        .iter()
        .find(|t| t["name"] == "nika_catalog")
        .expect("nika_catalog is advertised");
    assert_eq!(entry["inputSchema"]["properties"]["mcp"]["type"], "boolean");
    let text = entry["description"].as_str().expect("a description");
    assert!(
        text.contains("mcp: true") && text.contains("tool-hub"),
        "{text}"
    );
}

#[test]
fn catalog_and_tools_payloads_are_the_versioned_wire_json() {
    let out = execute("nika_catalog", &json!({ "full": true })).expect("nika_catalog runs");
    let value: Value = serde_json::from_str(&out).expect("nika_catalog emits JSON");
    assert_eq!(value["catalog_version"], 1, "the locked v1 wire marker");
    assert!(
        !value["providers"].as_array().expect("providers").is_empty(),
        "the embedded catalog is never empty",
    );

    let out = execute("nika_tools", &json!({ "full": true })).expect("nika_tools runs");
    let value: Value = serde_json::from_str(&out).expect("nika_tools emits JSON");
    assert_eq!(value["tools_version"], 1, "the locked v1 wire marker");
    assert!(
        !value["tools"].as_array().expect("tools").is_empty(),
        "the embedded builtin set is never empty",
    );
}

/// A GREEN answer carries the affirmative contract, not just the
/// word « clean ».
///
/// The oracle used to return one line naming only the risk grade,
/// while the report beside it held the wave plan, the boundary in
/// force, the cost ceiling and the journey. Measured 2026-08-20: the
/// JSON key set is identical clean and dirty, so nothing was gated —
/// the facts were computed and dropped at the render. This tool's own
/// description says an agent consults it before handing a file to a
/// human, and a green is precisely when that agent has something to
/// report.
///
/// Asserts the FACTS, never the sentence: a pin that quotes its own
/// prose passes on a reword into nonsense.
#[test]
fn a_green_answer_carries_the_affirmative_contract() {
    let wf = "nika: t\nmodel: mock/echo\npermits:\n  fs:\n    write: [\"./out.md\"]\n  tools: [nika:write]\ntasks:\n  a:\n    invoke:\n      tool: nika:write\n      args: { path: \"./out.md\", content: \"x\" }\n";
    let out = execute("nika_check", &json!({ "workflow": wf })).expect("ran");
    assert!(out.contains("clean"), "still a green verdict");
    for fact in [
        "task(s)",
        "wave(s)",
        "permits tools:nika:write write:./out.md",
        "est out",
        "destination(s)",
        "data ",
    ] {
        assert!(out.contains(fact), "a green names `{fact}`");
    }

    // A file with NO boundary must say so in the same breath, because
    // absent is zero authority and « clean » alone hides it.
    let bare =
        "nika: t\ntasks:\n  a:\n    invoke:\n      tool: nika:log\n      args: { message: hi }\n";
    let out = execute("nika_check", &json!({ "workflow": bare }));
    if let Ok(text) = out {
        assert!(
            text.contains("no permits declared"),
            "an absent boundary is named on the green line · {text}"
        );
    }
}

/// #1846 · a green whose only spend is a priced speech call read `est out ≤$0.0000`, as free.
/// The contract names the call and the least it costs (never a zero for a floor above it),
/// then a metered and an unpriced call, each beside the inference figure. The floor counts
/// calls as the launch gate does: a literal fan-out multiplies its call, and a gated or
/// expression-counted call is named apart, never floored.
#[test]
fn the_contract_names_paid_media_beside_the_estimate() {
    let contract = |yaml: &str| {
        let wf = nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(
            report.conformance.is_empty(),
            "the contract names paid media beside the estimate"
        );
        let line = affirmative_contract(&report, &wf);
        (report, line)
    };
    let (speech, line) = contract(
        "nika: speak\npermits:\n  tools: [\"nika:tts_generate\"]\n  fs: { write: [\"./out/**\"] }\ntasks:\n  say:\n    invoke: { tool: \"nika:tts_generate\", args: { model: tts-1, text: hi, output_dir: ./out } }\n",
    );
    let floor = speech.cost.media[0].usd_per_call.expect("tts-1 is floored");
    assert!(
        floor > 0.0 && floor < 0.000_05,
        "four decimals would print this floor as zero: {floor}"
    );
    assert!(
        line.contains("est out ≤$0.0000 + 1 paid media call(s) from $0.0001 ·"),
        "the contract names paid media beside the estimate"
    );
    let (_, line) = contract(
        "nika: mixed\npermits:\n  tools: [\"nika:image_generate\", \"nika:tts_generate\"]\n  fs: { write: [\"./out/**\"] }\ntasks:\n  flare:\n    invoke: { tool: \"nika:image_generate\", args: { model: gpt-image-2.5-flare, prompt: a star, output_dir: ./out } }\n  say:\n    invoke: { tool: \"nika:tts_generate\", args: { model: gpt-4o-mini-tts, text: hi, output_dir: ./out } }\n",
    );
    assert!(
        line.contains(
            "est out ≤$0.0000 + 1 metered paid media call(s) + 1 unpriced paid media call(s) ·"
        ),
        "the contract names paid media beside the estimate"
    );
    let say = "invoke: { tool: \"nika:tts_generate\", args: { model: tts-1, text: \"hello there, \
               this sentence is long enough to price\", output_dir: ./out } }";
    let (fan, line) = contract(&format!(
        "nika: fan\ninputs:\n  go: {{ type: bool }}\npermits:\n  tools: \
         [\"nika:tts_generate\"]\n  fs: {{ write: [\"./out/**\"] }}\ntasks:\n  three:\n    \
         for_each: {{ items: [a, b, c] }}\n    {say}\n  maybe:\n    when: \"${{{{ inputs.go == true \
         }}}}\"\n    {say}\n"
    ));
    let one = fan.cost.media[0].usd_per_call.expect("tts-1 is floored");
    assert!(
        line.contains(&format!(
            "est out ≤$0.0000 + 3 paid media call(s) from ${:.4} + 1 paid media call(s) only the \
             run counts ·",
            3.0 * one
        )),
        "the contract names paid media beside the estimate"
    );
}

#[test]
fn check_a_clean_workflow_is_ok() {
    let wf = "nika: t\npermits: { exec: [\"echo\"] }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n";
    let out = execute("nika_check", &json!({ "workflow": wf })).expect("ran");
    assert!(out.contains("clean"), "check a clean workflow is ok");
}

/// The workflow that leaves the native path: every one of the TEN
/// finding surfaces is clean, and it still must not read as green.
///
/// This is the false green the operator met in Cursor. An agent
/// consults THIS oracle before handing a file over; it used to get a
/// bare "✔ clean" that named nothing, while the identical file
/// failed `nika check --native-strict` in the shell and was refused
/// by the hook in front of `nika run`. The `is_clean` mirror law — a
/// check that fails the shell must not read as success over MCP —
/// is what this pins. (The fixture declares its `net.http`: post-D1
/// the exec URL is a net USE — undeclared it would be a PERMITS
/// escape, and this test row is about the hint gate, not the escape.)
const LEAVES_THE_NATIVE_PATH: &str = "nika: t\npermits: { exec: [\"curl\"], net: { http: [\"acme.test\"] } }\ntasks:\n  grab:\n    exec: { command: [\"curl\", \"-s\", \"https://acme.test\"] }\n";

#[test]
fn check_is_strict_about_paid_ready_by_default() {
    let wf = "nika: t\nmodel: mock/echo\ntasks:\n  judge:\n    infer:\n      prompt: |\n        Read the note and assign a belt.\n      max_tokens: 32\noutputs:\n  r: ${{ tasks.judge.output }}\n";
    let err = execute("nika_check", &json!({ "workflow": wf }))
        .expect_err("an infer that names the law is not a green by default");
    assert!(
        err.contains("paid-ready"),
        "check is strict about paid ready by default"
    );
    assert!(
        err.contains("infer-as-law"),
        "check is strict about paid ready by default"
    );
    assert!(
        err.contains("13-extract-then-law"),
        "the refusal must name the one-way"
    );
}

#[test]
fn check_is_strict_about_the_native_path_by_default() {
    let err = execute("nika_check", &json!({ "workflow": LEAVES_THE_NATIVE_PATH }))
        .expect_err("an exec a builtin covers is not a green by default");
    assert!(
        err.contains("native-first"),
        "check is strict about the native path by default"
    );
    assert!(
        err.contains("nika:fetch"),
        "the refusal must name the builtin that replaces it"
    );
}

#[test]
fn advisory_mode_still_names_what_it_did_not_enforce() {
    // Opting out must not hand back the SAME sentence a genuinely
    // clean workflow gets — that would just relocate the false
    // green behind a flag.
    let out = execute(
        "nika_check",
        &json!({ "workflow": LEAVES_THE_NATIVE_PATH, "native_strict": false }),
    )
    .expect("advisory mode returns a verdict");
    assert!(
        out.contains("advisory"),
        "advisory mode still names what it did not enforce"
    );
    assert!(
        out.contains("native-first"),
        "advisory mode still names what it did not enforce"
    );
    assert!(
        out.contains("--native-strict"),
        "advisory mode must say which posture WOULD refuse it"
    );
}

#[test]
fn the_strict_flag_is_declared_on_the_tool_that_honours_it() {
    let listed = catalog();
    let tools = listed.as_array().expect("a tool array");
    let check_tool = tools
        .iter()
        .find(|t| t["name"] == "nika_check")
        .expect("nika_check is served");
    let strict = &check_tool["inputSchema"]["properties"]["native_strict"];
    assert_eq!(
        strict["default"],
        json!(true),
        "the agent-facing oracle defaults to the posture its run gate uses"
    );
}

#[test]
fn check_a_broken_workflow_is_an_error_carrying_the_findings() {
    // A dangling `after:` edge — a DAG finding the ladder catches.
    // Dirty is an `Err` (→ isError:true) so a wired agent's repair
    // loop triggers, mirroring the CLI's exit-2-on-dirty; each finding
    // rides the text so the model repairs from it.
    let wf =
        "nika: t\ntasks:\n  a:\n    after:\n      ghost: success\n    exec: { command: [\"x\"] }\n";
    let err = execute("nika_check", &json!({ "workflow": wf })).expect_err("dirty is an error");
    assert!(
        err.contains("findings") && err.contains("NIKA-"),
        "check a broken workflow is an error carrying the findings"
    );
}

/// #2560 · a refused file is answered with what its repair needs: each finding's code, line,
/// task, message and fix, then how to ask for the rest. One finding stays under 2,000
/// characters, the longest message of the ladder (the trifecta's) included. `verbose: true` is
/// the whole report.
#[test]
fn a_refused_file_is_answered_with_its_findings_and_no_more() {
    let unread = "nika: t\ntasks:\n  first:\n    invoke: { tool: \"nika:jq\", args: { input: 1, \
                  expression: \".\" } }\n\n  second:\n    with: { x: \"${{ tasks.frist.output }}\" }\n    \
                  invoke: { tool: \"nika:jq\", args: { input: \"${{ with.x }}\", expression: \".\" } }\n";
    let trifecta = "nika: digest\npermits:\n  tools: [\"nika:fetch\", \"nika:read\", \"nika:notify\"]\n  \
                    net: { http: [example.com, hooks.example.com] }\n  fs: { read: [./private/**] \
                    }\ntasks:\n  page:\n    invoke: { tool: \"nika:fetch\", args: { url: \
                    \"https://example.com\" } }\n  notes:\n    invoke: { tool: \"nika:read\", args: { \
                    path: ./private/notes.md } }\n  send:\n    with: { page: \"${{ tasks.page.output \
                    }}\", notes: \"${{ tasks.notes.output }}\" }\n    invoke: { tool: \"nika:notify\", \
                    args: { channel: webhook, target: \"https://hooks.example.com/x\", message: \"${{ \
                    with.page }} ${{ with.notes }}\" } }\n";
    for (wf, code, line, task) in [
        (unread, "NIKA-DAG-002", 7, "second"),
        (trifecta, "NIKA-SEC-009", 11, "send"),
    ] {
        let (full, payload) = dirty_payload(wf);
        let findings = payload["findings"].as_array().expect("findings[]");
        assert_eq!(findings.len(), 1, "one finding: {findings:?}");
        assert_eq!(findings[0]["code"], code);
        let terse = execute("nika_check", &json!({ "workflow": wf })).expect_err("refused");
        let mut lines = terse.lines();
        assert_eq!(
            lines.next(),
            Some("✖ findings — the workflow is not clean · 1 to repair")
        );
        assert_eq!(lines.next(), Some(""));
        assert_eq!(
            lines.next(),
            Some(format!("{code} · line {line} · task `{task}`").as_str()),
            "{terse}"
        );
        // The message is the report's own, whole, and it ends on the fix.
        assert!(
            terse.contains(findings[0]["message"].as_str().expect("a message")),
            "{terse}"
        );
        assert!(
            (lines.last()).is_some_and(|last| last.ends_with("verbose: true")),
            "{terse}"
        );
        assert!(terse.chars().count() < 2_000, "{}", terse.chars().count());
        assert!(
            terse.len() * 3 < full.len(),
            "{} of {}",
            terse.len(),
            full.len()
        );
    }
    // Several findings each keep their own row.
    let two = unread.replace(
        "tasks.frist.output }}",
        "tasks.frist.output }} ${{ tasks.thrid.output }}",
    );
    let terse = execute("nika_check", &json!({ "workflow": two })).expect_err("refused");
    assert!(terse.contains("not clean · 2 to repair\n"), "{terse}");
    assert_eq!(
        terse
            .matches("\n\nNIKA-DAG-002 · line 7 · task `second`\n")
            .count(),
        2,
        "{terse}"
    );
}

/// The full report of a refused file, which `verbose` asks for.
fn dirty_payload(workflow: &str) -> (String, Value) {
    let error = execute(
        "nika_check",
        &json!({ "workflow": workflow, "verbose": true }),
    )
    .expect_err("fixture is dirty");
    let json_start = error.find('{').expect("the full report rides the error");
    let payload = serde_json::from_str(&error[json_start..]).expect("valid report JSON");
    (error, payload)
}

#[test]
fn empty_source_names_its_deduplicated_explain_action_exactly() {
    let (_, payload) = dirty_payload("");
    assert_eq!(
        payload["next_actions"],
        json!(["nika_explain NIKA-PARSE-002"]),
        "empty source names its deduplicated explain action exactly"
    );
    // Two PARSE-002 rows (missing `nika` · missing `tasks`) share one
    // next action. The row `message` also carries the diagnostic
    // hand-off (`· → nika explain …`); do not count that phrase in
    // the serialized report — `next_actions` is the dedup clock.
    let findings = payload["findings"].as_array().expect("findings[]");
    assert_eq!(
        findings.len(),
        2,
        "empty source refuses both envelope fields"
    );
    assert!(
        findings
            .iter()
            .all(|f| f["gate"] == "PARSE" && f["kind"] == "parse"),
        "PARSE codes must not wear the CONFORM ladder"
    );
    assert_eq!(
        payload["next_actions"].as_array().map(Vec::len),
        Some(1),
        "duplicate findings must not duplicate the next action"
    );
}

#[test]
fn dirty_actions_match_the_distinct_serialized_codes_one_for_one() {
    let wf = "nika: t\ntasks:\n  a:\n    after: { ghost: success }\n    exec: { command: [\"x\"] }\n  b:\n    with:\n      x: ${{ tasks.ghost.output }}\n      y: ${{ tasks.ghost.output }}\n    exec: { command: [\"x\"] }\n";
    let (_, payload) = dirty_payload(wf);
    let mut codes = payload["findings"]
        .as_array()
        .expect("aggregated findings")
        .iter()
        .filter_map(|finding| finding["code"].as_str())
        .collect::<Vec<_>>();
    let finding_count = codes.len();
    codes.sort_unstable();
    codes.dedup();
    let expected = codes
        .iter()
        .map(|code| format!("nika_explain {code}"))
        .collect::<Vec<_>>();

    assert!(codes.len() >= 2, "fixture must carry multiple codes");
    assert!(
        finding_count > codes.len(),
        "fixture must carry a duplicate code"
    );
    assert_eq!(
        payload["next_actions"],
        json!(expected),
        "dirty actions match the distinct serialized codes one for one"
    );
}

#[test]
fn check_missing_arg_is_a_tool_error() {
    let error = execute("nika_check", &json!({})).expect_err("workflow source is required");
    assert_eq!(error, "missing `workflow` (the *.nika source)");
    assert!(
        !error.contains("nika explain"),
        "no source means no code: {error}"
    );
}

#[test]
fn check_surfaces_non_conformance_findings_too() {
    // A schema whose `required` key is absent from `properties` COMPILES
    // (legal JSON Schema · no PARSE-019) but is a satisfiability smell →
    // it lands in `schema_lints`, NOT `conformance`. The old code rendered
    // only `conformance` → an empty "✖ findings" body for this whole class
    // (the P1). Both renders must surface it.
    let wf = "nika: t\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  a:\n    infer:\n      prompt: x\n      max_tokens: 10\n      schema: { type: object, properties: { a: { type: string } }, required: [b] }\n";
    let (out, _) = dirty_payload(wf);
    assert!(out.contains("findings"), "flags not-clean");
    assert!(
        out.contains("schema_lints") && out.contains('b'),
        "the non-conformance finding (required `b` not in properties) is rendered, not dropped"
    );
    let terse = execute("nika_check", &json!({ "workflow": wf })).expect_err("dirty is an error");
    assert!(
        terse.contains("\nschema_lint · line 4 · task `a`\n") && terse.contains("`b`"),
        "{terse}"
    );
}

/// The thinking laws ride the same `model_findings` rail as the resolver
/// refusals (the CLI twin's fold at `check/mod.rs` — pinned negative).
#[test]
fn check_surfaces_the_thinking_laws_like_the_cli_twin() {
    let wf = "nika: t\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  a:\n    infer:\n      prompt: x\n      max_tokens: 10\n      thinking: { enabled: true, budget_tokens: 10 }\n";
    let (out, _) = dirty_payload(wf);
    assert!(
        out.contains("model_findings") && out.contains("budget_tokens"),
        "the thinking finding rides model_findings, CLI-shaped"
    );
}
/// the risk grade on EVERY audited card — a bare « ✔ clean » that
/// never names the rope is the false-green shape this oracle exists to
/// kill (a declared effect is Supervised, and the agent reading this
/// verdict must see it).
#[test]
fn the_clean_verdict_names_the_risk_grade() {
    let wf = "nika: t\npermits: { exec: [\"echo\"] }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n";
    let out = execute("nika_check", &json!({ "workflow": wf })).expect("ran");
    assert!(
        out.contains("clean"),
        "the clean verdict names the risk grade"
    );
    assert!(
        out.contains("risk supervised"),
        "the grade rides the clean verdict"
    );
}

/// The file as this oracle judges it: no reader, no base, the default options.
fn oracle_audit(wf: &str) -> nika_cli_host::oracle::Audit {
    nika_cli_host::oracle::audit_source(
        wf,
        "-",
        None,
        None,
        nika_cli_host::oracle::AuditOptions::default(),
    )
    .expect("the fixture parses")
}

/// A clean file that a run still refuses never reads green. The headline says `run ready ✖`
/// the way the `nika check` card's layers line does, and the body names every blocker that
/// layer names: here the project file this door cannot read and a run does not carry.
#[test]
fn a_clean_file_a_run_refuses_reads_run_ready_and_names_its_blockers() {
    let wf = "nika: w\nmodel: mock/echo\npermits:\n  fs: { read: [\"docs/**\"] }\ntasks:\n  t:\n    infer:\n      prompt: { file: docs/a.md }\n      max_tokens: 5\n";
    let audit = oracle_audit(wf);
    assert!(audit.verdict.clean, "the fixture is clean");
    assert_eq!(audit.verdict.layers.run_ready(), Some(false));
    let blockers = &audit.verdict.layers.blockers;
    assert!(
        blockers
            .iter()
            .any(|b| b.starts_with("project files: not read on this door")),
        "{blockers:?}"
    );
    let out = execute("nika_check", &json!({ "workflow": wf })).expect("clean stays an Ok answer");
    let head = out.lines().next().unwrap_or_default();
    assert!(
        head.starts_with("⚠ clean · run ready ✖ — audited before a single token was spent · risk "),
        "{out}"
    );
    assert!(!out.contains("✔ clean"), "{out}");
    assert!(out.contains("\nrun ready ✖ · blocked by:"), "{out}");
    for blocker in blockers {
        assert!(
            out.contains(&format!("\n  · {blocker}")),
            "{blocker}\n{out}"
        );
    }
}

/// A clean file a run admits keeps the green headline and no `run ready` row.
#[test]
fn a_clean_run_ready_file_keeps_the_green_headline() {
    let wf = "nika: t\npermits: { exec: [\"echo\"] }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n";
    let audit = oracle_audit(wf);
    assert!(audit.verdict.clean, "the fixture is clean");
    assert_eq!(audit.verdict.layers.run_ready(), Some(true));
    let out = execute("nika_check", &json!({ "workflow": wf })).expect("clean");
    assert!(
        out.starts_with("✔ clean — audited before a single token was spent · risk supervised"),
        "{out}"
    );
    assert!(!out.contains("run ready ✖"), "{out}");
}

/// The advisory paid-run line under a file a run refuses is not green either: neither line of
/// the answer reads `✔ clean`, and the blockers still follow.
#[test]
fn the_advisory_line_of_a_file_a_run_refuses_is_not_green() {
    let wf = "nika: t\nmodel: mock/echo\npermits:\n  fs: { read: [\"docs/**\"] }\ntasks:\n  judge:\n    infer:\n      prompt: |\n        Read the note and assign a belt.\n      system: { file: docs/a.md }\n      max_tokens: 32\noutputs:\n  r: ${{ tasks.judge.output }}\n";
    assert_eq!(oracle_audit(wf).verdict.layers.run_ready(), Some(false));
    let out = execute(
        "nika_check",
        &json!({ "workflow": wf, "native_strict": false }),
    )
    .expect("advisory mode returns a verdict");
    assert!(
        out.starts_with("⚠ clean · run ready ✖ — ")
            && out.contains("\n⚠ clean (advisory) — paid_ready is false; ")
            && out.contains("\nrun ready ✖ · blocked by:")
            && !out.contains("✔ clean"),
        "{out}"
    );
}

/// The dirty lane IS the machine contract (a model repairs from this
/// JSON) — it must carry the same `risk_grade` key the CLI `--json`
/// verdict stamps (lowercase, like `check --json`), or the two machine
/// lanes disagree about the one verdict.
#[test]
fn the_findings_payload_carries_the_risk_grade_like_the_cli_json_lane() {
    // A dangling `after:` edge — dirty, no grants, nothing uncapped.
    let wf =
        "nika: t\ntasks:\n  a:\n    after:\n      ghost: success\n    exec: { command: [\"x\"] }\n";
    let (_, payload) = dirty_payload(wf);
    assert_eq!(
        payload["risk_grade"],
        json!("low"),
        "lowercase, like the CLI lane"
    );
}

/// The field tracks the REPORT, it is not a stamped constant: an
/// agent loop without `max_tokens_total` (the audit's P0-6 fixture)
/// grades Unbounded even behind a findings verdict.
#[test]
fn the_findings_payloads_grade_reflects_the_report() {
    let wf = "nika: t\nmodel: anthropic/claude-sonnet-4-6\npermits: { tools: [\"nika:read\"] }\ntasks:\n  a:\n    agent: { prompt: go, tools: [\"nika:read\"], max_turns: 100 }\n    after: { ghost: success }\n";
    let (_, payload) = dirty_payload(wf);
    assert_eq!(
        payload["risk_grade"],
        json!("unbounded"),
        "max_turns bounds turns, never tokens"
    );
}

#[test]
fn explain_a_known_code_teaches_it() {
    let out = execute("nika_explain", &json!({ "code": "NIKA-VAR-001" })).expect("ran");
    assert!(!out.is_empty());
    let bare = execute("nika_explain", &json!({ "code": "VAR-001" })).expect("ran");
    assert!(out == bare, "the bare form normalizes to the same code");
}

#[test]
fn explain_mirrors_the_complete_value_and_exec_finding_lessons() {
    for (source, code) in [
        (
            "nika: teaching\nvars: {x: hi}\ntasks: {}\n",
            "NIKA-VALUES-001",
        ),
        (
            "nika: teaching\ntasks:\n  say:\n    exec: ls -la\n",
            "NIKA-PARSE-019",
        ),
        (
            "nika: teaching\ntasks:\n  say:\n    exec: {command: 'ls -la'}\n",
            "NIKA-PARSE-019",
        ),
    ] {
        let refusal = nika_schema::parse(
            source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect_err("fixture is refused");
        let lesson = match &refusal {
            nika_schema::SchemaError::Validation { message, .. } => message.clone(),
            _ => refusal.to_string(),
        };
        let message = execute("nika_check", &json!({ "workflow": source }))
            .expect_err("parse refusal is the actual MCP error");
        let cli_words = message.replace("`nika_check` with `fix: true`", "`nika check --fix`");
        assert!(cli_words.contains(&lesson), "{message}");
        let explained = execute("nika_explain", &json!({"code": code})).expect("explained");
        let oracle_words = lesson.replace("`nika check --fix`", "`nika_check` with `fix: true`");
        assert!(explained.contains(&oracle_words), "{explained}");
        assert!(!explained.contains("`nika check --fix`"), "{explained}");
    }
}

#[test]
fn explain_an_unknown_code_is_a_tool_error() {
    assert!(execute("nika_explain", &json!({ "code": "NIKA-GHOST-999" })).is_err());
}

#[test]
fn explain_a_printed_hint_kind_teaches_like_the_cli() {
    let out = execute("nika_explain", &json!({ "code": "jq-as-map" })).expect("hint kind");
    assert!(
        out.contains("jq-as-map · hint"),
        "explain a printed hint kind teaches like the cli"
    );
    assert!(
        out.contains("($name | map"),
        "explain a printed hint kind teaches like the cli"
    );
    let numbered = execute("nika_explain", &json!({ "code": "native-first/006" })).expect("006");
    assert!(numbered.contains("nika:wait"), "{numbered}");
}

/// One voice with the CLI (gauntlet 2026-07-12): a failed run's
/// per-builtin / per-provider code must TEACH over MCP too — the
/// agent debugging a trace calls this tool, not the terminal.
/// PROMPT-001 carries the full contract lesson (first-run gate ·
/// 2026-07-31): the agent reads the same exits the CLI teaches.
#[test]
fn explain_teaches_the_runtime_namespaces_like_the_cli() {
    let b = execute(
        "nika_explain",
        &json!({ "code": "NIKA-BUILTIN-PROMPT-001" }),
    )
    .expect("builtin namespace teaches");
    assert!(b.contains("the `nika:prompt` contract") && b.contains("on_codes"));
    assert!(
        b.contains("--answer <task>=<value>") && b.contains("`default:`"),
        "the contract lesson rides MCP too: {b}"
    );
    // A builtin WITHOUT a contract entry keeps the namespace voice.
    let generic = execute("nika_explain", &json!({ "code": "NIKA-BUILTIN-FETCH-001" }))
        .expect("namespace teaches");
    assert!(
        generic.contains("per-builtin runtime diagnostic"),
        "{generic}"
    );
    let p = execute("nika_explain", &json!({ "code": "NIKA-PROVIDER-007" }))
        .expect("provider namespace teaches");
    assert!(p.contains("provider-adapter"));
}

#[test]
fn explain_teaches_jq_value_input_through_the_shared_lesson() {
    let out = execute("nika_explain", &json!({ "code": "NIKA-BUILTIN-JQ-001" }))
        .expect("jq contract teaches");
    assert!(
        out.contains("Strings are valid input and stay strings"),
        "explain teaches jq value input through the shared lesson"
    );
    assert!(
        out.contains("expression: fromjson"),
        "explain teaches jq value input through the shared lesson"
    );
    assert!(
        out.contains("specific cause"),
        "explain teaches jq value input through the shared lesson"
    );
}

#[test]
fn unknown_tool_is_an_error() {
    assert!(execute("nika_nonexistent", &json!({})).is_err());
}

// ── the LEARNING surface (agents can learn, not just validate) ──────

#[test]
fn catalog_lists_the_learning_tools_too() {
    let c = catalog();
    let names: Vec<&str> = c
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    for expected in [
        "nika_check",
        "nika_inspect",
        "nika_explain",
        "nika_schema",
        "nika_examples",
        "nika_template",
        "nika_canon",
    ] {
        assert!(names.contains(&expected), "{expected} missing: {names:?}");
    }
}

#[test]
fn schema_returns_the_embedded_json_schema() {
    let out = execute("nika_schema", &json!({ "full": true })).expect("ran");
    // The real schema: parses as JSON and declares the canonical $id.
    let v: Value = serde_json::from_str(&out).expect("valid JSON");
    assert_eq!(
        v["$id"], "https://nika.sh/spec/v1/workflow.schema.json",
        "the canonical $id travels with the schema"
    );
}

#[test]
fn examples_without_slug_returns_a_metadata_derived_index() {
    let out = execute("nika_examples", &json!({})).expect("ran");
    let slugs = nika_pack::example_slugs();
    let rows: Vec<Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).expect("each index row is JSON"))
        .collect();
    assert_eq!(rows.len(), slugs.len(), "one row per embedded example");
    assert!(!rows.is_empty(), "the pack ships examples");

    for (row, slug) in rows.iter().zip(&slugs) {
        let body = nika_pack::example(slug).expect("a listed slug resolves");
        let meta = nika_pack::meta(slug, body);
        assert_eq!(row["slug"], slug.as_str(), "slug derives from the pack");
        assert_eq!(row["form"], json!(meta.verbs), "form derives from verbs");
        assert_eq!(
            row["one_line"], meta.title,
            "one line derives from the header"
        );
        assert_eq!(
            row["cost"],
            json!({ "tasks": meta.tasks }),
            "cost derives from the task count"
        );
        assert_eq!(
            row.as_object().expect("row object").len(),
            4,
            "the index contract is exactly slug · form · one_line · cost"
        );
    }
}

#[test]
fn examples_with_slug_returns_the_source() {
    let slug = nika_pack::example_slugs()
        .first()
        .cloned()
        .expect("pack has examples");
    let out = execute("nika_examples", &json!({ "slug": slug })).expect("ran");
    assert!(
        out.contains("nika: hello"),
        "a real workflow source (nine-key identity)"
    );
}

#[test]
fn examples_with_unknown_slug_is_a_tool_error_naming_the_list() {
    let err =
        execute("nika_examples", &json!({ "slug": "no-such-example" })).expect_err("unknown slug");
    assert!(
        err.contains("unknown example"),
        "examples with unknown slug is a tool error naming the list"
    );
}

/// RAMS-11: the oracle walks the CLI's routing door on plain words —
/// the read-only gallery query routes through the shared discovery owner, and
/// the interpretation is SAID in a leading YAML comment.
#[test]
fn examples_route_plain_words_through_the_one_door() {
    let out =
        execute("nika_examples", &json!({ "slug": "chase unpaid invoices" })).expect("routes");
    assert!(
        out.starts_with("# routed: `chase unpaid invoices` → example `invoice-chaser`"),
        "the routing is said"
    );
    assert!(out.contains("nika: "), "the body follows");
}

/// RAMS-11, the honest floor: plain words below the confidence bar
/// clarify with the closest names — never a silent guess.
#[test]
fn examples_clarify_below_the_bar_instead_of_guessing() {
    let err = execute("nika_examples", &json!({ "slug": "do stuff with things" }))
        .expect_err("vague words clarify");
    assert!(
        err.contains("doesn't route confidently"),
        "examples clarify below the bar instead of guessing"
    );
    assert!(err.contains("·"), "names candidates");
}

/// The slug/name is a KEY into the compile-time embedded pack
/// (`nika_pack` · `include_dir!`), never a filesystem path — so path
/// traversal, absolute paths, null bytes and injection are structurally
/// impossible to turn into a read, not merely defended. This guards that
/// invariant: any refactor that makes `example()`/`template()` touch the
/// fs from the argument fails here. (Backed by the 2026-07-03 adversarial
/// MCP e2e: 10/10 abusive slugs → clean errors, 0 leaks.)
#[test]
fn examples_and_templates_reject_adversarial_keys_as_plain_lookups() {
    let evil = [
        "../../../etc/passwd",
        "/etc/passwd",
        "%2e%2e%2f",
        "01-hello/../../secret",
        "inject\n\rion",
        "01-hello\0x",
    ];
    for key in evil {
        let e = execute("nika_examples", &json!({ "slug": key }))
            .expect_err("adversarial slug must be an unknown-key error");
        assert!(
            e.contains("unknown example") && !e.contains("root:"),
            "traversal leaked or crashed for {key:?}: {e}"
        );
        let t = execute("nika_template", &json!({ "name": key }))
            .expect_err("adversarial template name must be an unknown-key error");
        assert!(t.contains("unknown template"), "for {key:?}: {t}");
    }
}

#[test]
fn template_without_name_lists_the_skeletons() {
    let out = execute("nika_template", &json!({})).expect("ran");
    assert!(out.contains("chain"), "the chain skeleton is listed");
}

#[test]
fn template_with_name_returns_the_skeleton() {
    let out = execute("nika_template", &json!({ "name": "chain" })).expect("ran");
    assert!(
        out.contains("nika: ") && out.contains("SLOT"),
        "a fillable skeleton with SLOT markers"
    );
}

#[test]
fn canon_returns_the_ssot() {
    let out = execute("nika_canon", &json!({ "full": true })).expect("ran");
    assert!(
        out.contains("verbs") && out.contains("builtins"),
        "the canon SSOT covers verbs + builtins"
    );
}

/// W3-F2 · this oracle reads no files: a composed workflow's CLEAN
/// answer says its children went unjudged, and names them.
#[test]
fn a_composed_workflows_clean_answer_names_its_unjudged_children() {
    let parent = "nika: parent\ntasks:\n  child:\n    invoke: { workflow: ./child.nika }\n";
    let ok = execute(
        "nika_check",
        &json!({ "workflow": parent, "native_strict": false }),
    )
    .unwrap_or_else(|_| panic!("the composed workflow is clean on the source"));
    assert!(
        ok.contains("✔ clean"),
        "a composed workflows clean answer names its unjudged children"
    );
    assert!(
        ok.contains("composition unjudged") && ok.contains("./child.nika"),
        "the clean answer names what it did not read"
    );
    let verbose = execute(
        "nika_check",
        &json!({ "workflow": parent, "native_strict": false, "verbose": true }),
    )
    .expect("clean");
    let start = verbose
        .find('{')
        .expect("the object rides the verbose answer");
    let obj: Value = serde_json::from_str(&verbose[start..]).expect("valid JSON");
    assert_eq!(
        obj["judged"]["composition"], false,
        "a composed workflows clean answer names its unjudged children"
    );
    assert_eq!(
        obj["judged"]["children"],
        json!(["./child.nika"]),
        "a composed workflows clean answer names its unjudged children"
    );
}

/// W3-F8 · `verbose: true` returns the verdict object on a clean answer
/// — the same keys a dirty answer carries; without it the answer stays
/// the prose line.
#[test]
fn verbose_returns_the_verdict_object_on_a_clean_answer() {
    let yaml = "nika: m\ntasks:\n  think:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n";
    let terse = execute("nika_check", &json!({ "workflow": yaml })).expect("clean");
    assert!(!terse.contains("\"verdicts\""), "terse by default");
    let verbose =
        execute("nika_check", &json!({ "workflow": yaml, "verbose": true })).expect("clean");
    let start = verbose.find('{').expect("object");
    let obj: Value = serde_json::from_str(&verbose[start..]).expect("valid JSON");
    assert_eq!(
        obj["clean"], true,
        "verbose returns the verdict object on a clean answer"
    );
    assert_eq!(
        obj["verdicts"]["valid"], true,
        "verbose returns the verdict object on a clean answer"
    );
    assert!(
        obj.get("risk_grade").is_some() && obj.get("judged").is_some(),
        "verbose returns the verdict object on a clean answer"
    );
}

/// W3-F7 · the oracle's next actions name the door an agent without a
/// shell can open.
#[test]
fn next_actions_name_the_oracles_own_door() {
    let (_, payload) = dirty_payload("nika: w\ntasks:\n  t:\n    exec: { command: [\"true\"] }\n");
    let actions = payload["next_actions"].as_array().expect("actions");
    assert!(
        !actions.is_empty(),
        "next actions name the oracles own door"
    );
    assert!(
        actions
            .iter()
            .all(|a| a.as_str().is_some_and(|s| s.starts_with("nika_explain "))),
        "{actions:?}"
    );
}
