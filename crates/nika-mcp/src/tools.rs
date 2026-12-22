// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The MCP tool catalog — Nika's STATIC, read-only surface exposed as Model
//! Context Protocol tools. Every tool here is PURE over its arguments — static
//! analysis (parse · check · code lookup · the in-memory repair ladder behind
//! `nika_check(fix: true)`, which hands the repaired text BACK and writes
//! nothing) or embedded pack data (schema · examples · templates · canon) —
//! zero effects, zero network, no workflow ever RUNS through MCP (running
//! needs the effect-permits boundary · out of scope for the read-only server
//! surface). That purity is what makes a tool safe to expose to any
//! connecting client (Cursor · Claude Desktop · …) and lets the whole server
//! be unit-tested as a function.
//!
//! Two tool families:
//! - **validate** (`nika_check` · `nika_explain`) — the repair oracle.
//! - **learn** (`nika_schema` · `nika_examples` · `nika_template` ·
//!   `nika_canon` · `nika_catalog` · `nika_tools`) — the authoring surface,
//!   so a wired agent follows the deterministic template→fill→check→repair
//!   protocol instead of guessing structure (the spec's §Writing-a-workflow
//!   path, reachable over MCP) and picks REAL providers/models/tools from
//!   the versioned projections instead of remembered ids.

use std::fmt::Write as _;

use serde_json::{Value, json};

/// The tool catalog (`tools/list`): name · description · `inputSchema`
/// (JSON Schema the client validates arguments against).
#[must_use]
pub(crate) fn catalog() -> Value {
    let mut all = validate_tools().as_array().cloned().unwrap_or_default();
    all.extend(learn_tools().as_array().cloned().unwrap_or_default());
    for tool in &mut all {
        let Some(obj) = tool.as_object_mut() else {
            continue;
        };
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        obj.insert("title".into(), json!(display_title(&name)));
        obj.insert("annotations".into(), read_only_annotations());
    }
    Value::Array(all)
}

/// The behaviour hints every tool in this oracle carries, stamped in ONE
/// place because they are true of ALL of them: each answers from the
/// binary's embedded canon (schema · examples · templates · catalogs) or
/// from a static audit of workflow text it was handed. Nothing mutates,
/// nothing spawns, nothing opens a socket — running a workflow is a
/// separate, explicit human act on the CLI.
///
/// Clients read these to decide whether to interrupt the human on every
/// call (MCP 2025-06-18 · tool annotations). Leaving them unset is what
/// made a read-only oracle feel as dangerous as a shell.
fn read_only_annotations() -> Value {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

/// The human-facing name a client shows beside the wire id. A tool with
/// no title falls back to its id, and the parity test below refuses it —
/// a tenth tool must name itself rather than inherit a blank.
fn display_title(name: &str) -> &'static str {
    match name {
        "nika_check" => "Audit a workflow",
        "nika_inspect" => "Project the workflow graph",
        "nika_explain" => "Explain an error code or hint",
        "nika_schema" => "The workflow JSON Schema",
        "nika_examples" => "Browse runnable examples",
        "nika_template" => "Fetch a template skeleton",
        "nika_canon" => "The spec canon",
        "nika_catalog" => "Providers and models",
        "nika_tools" => "The builtin catalog",
        _ => "",
    }
}

/// The VALIDATE half — audit and project a workflow before a token.
fn validate_tools() -> Value {
    json!([
        {
            "name": "nika_check",
            "description": "Statically audit a Nika workflow (schema · DAG · CEL · \
                            effects · permits · cost) BEFORE running it: the findings, or a \
                            clean verdict. With `fix: true`: the repairs of `nika check \
                            --fix`, applied in memory, and the repaired source to write back. \
                            It reads no file: child workflows and skills are not judged here, \
                            `nika check <file>` judges them.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "fix": {
                        "type": "boolean",
                        "default": false,
                        "description": "Apply the repairs of `nika check --fix` in memory, \
                                        then re-audit. The answer is JSON: `repairs`, \
                                        `applied`, `changed`, the repaired `workflow` (write \
                                        it back verbatim) and its `verdict`."
                    },
                    "native_strict": {
                        "type": "boolean",
                        "default": true,
                        "description": "Fail on native-first hints (an `exec` a builtin \
                                        covers), as the gate in front of `nika run` does. \
                                        Pass false for the advisory verdict."
                    },
                    "verbose": {
                        "type": "boolean",
                        "default": false,
                        "description": "Return the full report as JSON, clean or not \
                                        (`verdicts`, `judged`, `access_plan`, `hints`, \
                                        `next_actions`…). Without it, a refused file gets \
                                        each finding: its code, line, task, message and fix."
                    },
                    "workflow": {
                        "type": "string",
                        "description": "The *.nika workflow source."
                    }
                },
                "required": ["workflow"]
            }
        },
        {
            "name": "nika_inspect",
            "description": "Project a Nika workflow's DAG as the canonical \
                            graph document (graph_format: 3 — the same bytes \
                            `nika inspect --format json` prints and the LSP's \
                            nika/semanticDocument serves): wave-ordered nodes \
                            with verbs, models, permits, cost intervals; \
                            typed edges (value/observation from `with:` \
                            bindings · control from `after:` · recovery). \
                            Null graph + a one-word reason while the \
                            document has findings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflow": {
                        "type": "string",
                        "description": "The *.nika workflow source."
                    }
                },
                "required": ["workflow"]
            }
        },
        {
            "name": "nika_explain",
            "description": "Teach one Nika error code or hint identity — cause, category, and the fix form.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "code": {
                        "type": "string",
                        "description": "A code like `NIKA-VAR-001`, the bare `440`, or a hint kind `nika check` printed in [brackets] (`jq-as-map` · `native-first/006`)."
                    }
                },
                "required": ["code"]
            }
        },
    ])
}

/// The LEARN half — the embedded canon an agent reads.
fn learn_tools() -> Value {
    json!([
        {
            "name": "nika_schema",
            "description": "The shape of a workflow's fields. Call it when unsure how a \
                            field is written. Without arguments: every field, one line \
                            each. With `path`: that field's JSON Schema and the \
                            definitions it uses.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "A dotted path: `tasks.*.for_each`, \
                                        `tasks.*.infer.classify`, `permits.net`. `*` is any \
                                        task or any entry."
                    },
                    "full": full_switch("The whole JSON Schema")
                }
            }
        },
        {
            "name": "nika_examples",
            "description": "Browse the embedded runnable examples. Without `slug`: the \
                            JSONL metadata index (`slug` · `form` · `one_line` · `cost`). \
                            With `slug`: that example's full workflow source — read the \
                            canonical example instead of guessing a construct. With \
                            `builtin`: the examples that call one `nika:*` tool.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": {
                        "type": "string",
                        "description": "An example slug from the list (e.g. `pr-review-fanout`)."
                    },
                    "builtin": {
                        "type": "string",
                        "description": "A builtin name (`nika:jq` or bare `jq`) — one JSONL \
                                        row per example that calls it (`slug` · `builtin` · \
                                        `one_line` · `sites`). Read a precedent for a tool's \
                                        args instead of guessing them."
                    }
                }
            }
        },
        template_tool(),
        {
            "name": "nika_canon",
            "description": "The locked names and counts of the language: verbs, builtins, \
                            providers, extract modes, error codes. Call it before writing \
                            one from memory. Without arguments: each section and its \
                            entries, one line each. With `section`: that section.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "section": {
                        "type": "string",
                        "description": "A section from the list (`extract_modes`), or one \
                                        family of error codes (`NIKA-VAR`)."
                    },
                    "full": full_switch("The whole canon.yaml")
                }
            }
        },
        catalog_tool(),
        builtin_tool()
    ])
}

/// The `nika_template` tool: the skeletons, one of them, its filled lesson or
/// what not to write.
fn template_tool() -> Value {
    json!({
        "name": "nika_template",
        "description": "The canonical workflow skeletons (chain · gate-and-act · \
                        fanout · …). Without `name`: the list. With `name`: that \
                        skeleton's source. Fill value slots and check it. With \
                        `filled: true` and an exact name: the runnable lesson \
                        generated from that skeleton, when available. With \
                        `counterexample: true`: the same job written wrong, and the \
                        code check gives it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "A template name from the list (e.g. `chain`)."
                },
                "filled": {
                    "type": "boolean",
                    "description": "Return the paired filled lesson instead of the skeleton. Requires the exact name of a template that has one (e.g. `bounded-batch`, `snapshot-diff`)."
                },
                "counterexample": {
                    "type": "boolean",
                    "description": "Return what not to write for that template. Requires an exact name."
                }
            }
        }
    })
}

/// The `nika_tools` tool: the builtins, the calls for a need, or one page.
fn builtin_tool() -> Value {
    json!({
        "name": "nika_tools",
        "description": "The builtin tools a workflow calls with `invoke:`. Call it \
                        before writing an `exec:`, a script or a `nika:*` call. \
                        Without arguments: every builtin, one line each. With `need`: \
                        the calls that do a job. With `name`: the arguments, output \
                        and rules of one.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "need": {
                    "type": "string",
                    "description": "The job in plain words (`entries of a feed`, `hash a \
                                    file`)."
                },
                "name": {
                    "type": "string",
                    "description": "A builtin (`nika:fetch` or `fetch`), or a glob \
                                    (`nika:image_*`)."
                },
                "full": full_switch("Every contract (`tools_version: 1`)")
            }
        }
    })
}

/// The switch of the large answers: the whole document instead of the list. It states no size:
/// a figure typed here drifts from the answer (#2523).
fn full_switch(what: &str) -> Value {
    json!({ "type": "boolean", "description": format!("{what}: large, prefer one entry") })
}

/// The `nika_catalog` tool: the provider/model catalog, or the MCP server
/// shelf with `mcp: true`, narrowed by `query`.
fn catalog_tool() -> Value {
    json!({
        "name": "nika_catalog",
        "description": "The models a workflow can name, with their capabilities (vision · \
                        reasoning · json_mode), context windows and API-key variable NAMES \
                        (values never read). Call it before writing a `model:`. Without \
                        arguments: one line per provider. With `query`: the matching rows, \
                        as JSON. Pick a model ONLY from rows where `resolves` is true: \
                        `resolves: false` is a known vendor this binary has no adapter for, \
                        and `nika check` refuses its models. With `mcp: true`: the MCP \
                        servers instead, tool hubs (tag `tool-hub`) and vendors' own, each \
                        with its packages, hosted remotes, variable NAMES, `last_verified` \
                        date and `status`.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "A provider (`anthropic`), a model, a capability tag \
                                    (`vision`) or any text. With mcp: true, a server's id, \
                                    alias, title, category or tag. Case-insensitive."
                },
                "mcp": {
                    "type": "boolean",
                    "description": "The MCP server shelf instead of the providers."
                },
                "full": full_switch("Every row (`catalog_version: 1`)")
            }
        }
    })
}

/// Execute a tool by name. `Ok(text)` is the success content; `Err(text)` is a
/// tool-level error (surfaced as `isError: true`, NOT a protocol error). PURE.
pub(crate) fn execute(name: &str, args: &Value) -> Result<String, String> {
    match name {
        "nika_check" => check(args),
        "nika_inspect" => inspect(args),
        "nika_explain" => explain(args),
        "nika_schema" => crate::narrow::schema(args),
        "nika_examples" => crate::learn::examples(args),
        "nika_template" => crate::learn::template(args),
        "nika_canon" => crate::narrow::canon(args),
        "nika_catalog" => crate::narrow::catalog(args),
        "nika_tools" => crate::narrow::tools(args),
        other => Err(format!(
            "unknown tool `{other}` — nika exposes nika_check · nika_inspect · \
             nika_explain · nika_schema · nika_examples · nika_template · \
             nika_canon · nika_catalog · nika_tools"
        )),
    }
}

/// `nika_check` — parse + the static check ladder over the supplied YAML.
/// The verdict for a workflow that passed all TEN finding surfaces but
/// may still leave the native path. Split out of `check` to stay under
/// the house function cap. The risk grade rides every arm — the CLI card
/// shows it on every audited card (P0-6: « clean » alone never names the
/// rope a declared grant hands over). A clean file a run refuses is never
/// green: `ready` false marks it `⚠` and says `run ready ✖`, as the card's
/// layers line does.
fn native_first_verdict(
    native: &[&str],
    strict: bool,
    grade: nika_check::RiskGrade,
    ready: bool,
) -> Result<String, String> {
    let word = grade.as_str();
    let (mark, run) = if ready {
        ("✔", "")
    } else {
        ("⚠", " · run ready ✖")
    };
    if native.is_empty() {
        return Ok(format!(
            "{mark} clean{run} — audited before a single token was spent · risk {word}"
        ));
    }
    let rows = native
        .iter()
        .map(|advice| format!("  · {advice}"))
        .collect::<Vec<_>>()
        .join("\n");
    let n = native.len();
    if strict {
        return Err(format!(
            "✖ native-first — schema, DAG, effects and permits are clean, but {n} \
             call(s) leave the native path. Replace each with the builtin its hint \
             names; the exec ledger documents intent without clearing this. The gate \
             in front of `nika run` uses the same posture, so this file cannot be run \
             as written (risk {word}):\n{rows}"
        ));
    }
    Ok(format!(
        "{mark} clean (advisory){run} — audited before a single token was spent · risk {word}. \
         {n} native-first hint(s) are NOT enforced because native_strict=false; the same \
         file fails `nika check --native-strict` and the run gate:\n{rows}"
    ))
}

/// The `is_clean` mirror for the *expensive* paid-run pair.
/// `infer-as-law` and `digit-string-enum` burned the 2026-08-19 wave.
/// The rest of [`nika_check::PAID_RUN_KINDS`] still ride `.paid_ready`
/// (JSON) and the explain panel — they are not fail-set members
/// (`glob-readme` has no FS ·
/// `jq-as-map` is a style ratchet). This oracle is what an agent reads
/// before handing a file to a human. `ready` false keeps the advisory line
/// off green, as the headline is.
fn paid_ready_verdict(
    paid: &[&nika_check::Hint],
    strict: bool,
    grade: nika_check::RiskGrade,
    prefix: &str,
    ready: bool,
) -> Result<String, String> {
    let hard: Vec<&&nika_check::Hint> = paid
        .iter()
        .filter(|h| h.kind == "infer-as-law" || h.kind == "digit-string-enum")
        .collect();
    let word = grade.as_str();
    if hard.is_empty() {
        if paid.is_empty() {
            return Ok(prefix.to_owned());
        }
        let rows = paid
            .iter()
            .map(|h| format!("  · [{}] {}", h.kind, h.advice))
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(format!(
            "{prefix}\npaid_ready: false — {n} paid-run hint(s) remain \
             (risk {word}); they do not fail this oracle. Repair before \
             leaving `mock/`:\n{rows}",
            n = paid.len()
        ));
    }
    let rows = hard
        .iter()
        .map(|h| format!("  · [{}] {}", h.kind, h.advice))
        .collect::<Vec<_>>()
        .join("\n");
    let n = hard.len();
    if strict {
        return Err(format!(
            "✖ paid-ready — schema, DAG, effects and permits are clean, but {n} \
             paid-run hint(s) mean this file is not the one-way. Extract facts; \
             `nika:jq` / `nika:decide` is the law. Do not leave `mock/` \
             (risk {word}):\n{rows}"
        ));
    }
    let mark = if ready { "✔" } else { "⚠" };
    Ok(format!(
        "{prefix}\n{mark} clean (advisory) — paid_ready is false; {n} paid-run \
         hint(s) are NOT enforced because native_strict=false. The same file \
         fails this oracle by default (risk {word}):\n{rows}"
    ))
}

/// The AFFIRMATIVE contract, rendered on a GREEN check.
///
/// `permits` carries this in its own doc comment: consumers should
/// « render the positive contract on a green check instead of
/// reconstructing it from graph labels ». The CLI card does. This
/// oracle did not: it returned one line naming only the risk word,
/// while the report beside it held the wave plan, the cost ceiling, the
/// journey and the boundary in force. Measured 2026-08-20 — the JSON
/// key set is IDENTICAL clean and dirty, so nothing was ever gated;
/// the facts were computed and dropped at the render.
///
/// It matters here more than anywhere. This tool's own description says
/// it is what an agent consults BEFORE handing a file to a human, and a
/// green is exactly the moment that agent has something to report: what
/// the file touches, what it can spend, and whether it may leave mock.
/// « Valid » is not the question a reviewer is about to be asked.
///
/// A pure projection of the report — zero new scan, same source as the
/// JSON lane, so the two surfaces cannot drift.
fn affirmative_contract(
    report: &nika_check::CheckReport,
    wf: &nika_schema::raw::RawWorkflow,
) -> String {
    let tasks: usize = report.waves.iter().map(Vec::len).sum();
    let waves = report.waves.len();
    // `PermitsSource` is `#[non_exhaustive]`, so the arm exists. It fails
    // CLOSED on purpose: a source this build does not know must never
    // render as a declared boundary, because that sentence is the one a
    // reviewer trusts. Naming the variant beats inventing a reading.
    let boundary = match report.permits.source {
        nika_check::PermitsSource::Declared => {
            format!("permits {}", report.permits.glance())
        }
        nika_check::PermitsSource::Absent => "no permits declared (zero authority)".to_owned(),
        ref other => {
            return format!(
                "  boundary source `{other:?}` is newer than this renderer — \
                 read the JSON lane, do not trust this line"
            );
        }
    };
    let spend = if report.cost.has_unbounded {
        "est out UNBOUNDED (a local or unpriced model is never $0)".to_owned()
    } else {
        let figure = format!("est out ≤${:.4}", report.cost.bounded_total_usd);
        let mut clause = vec![figure];
        clause.extend(media_beside_estimate(&report.cost.media, wf));
        clause.join(" + ")
    };
    let journey = &report.data_journey;
    format!(
        "  {tasks} task(s) · {waves} wave(s) · {boundary} · {spend} ·          {} source(s) → {} destination(s) · {} model endpoint(s) · data {}",
        journey.sources.len(),
        journey.destinations.len(),
        journey.model_endpoints.len(),
        journey.classification.as_str(),
    )
}

/// The paid media calls the inference figure leaves out, named beside it and never in it: a
/// green whose only spend was a priced speech call read `est out ≤$0.0000`, as free (#1846).
/// The floored calls the launch floor counts carry the least they cost together (each call's
/// floor times the calls its task makes on the cheapest path, the figure `--max-cost-usd` is
/// held to), never printed as a zero when it is above one; a floored call only the run counts
/// (behind a `when:` gate, over an expression `for_each`, or a child's) is named apart; then
/// the metered and the unpriced ones. The `nika check` card counts them the same way.
fn media_beside_estimate(
    media: &[nika_check::MediaCost],
    wf: &nika_schema::raw::RawWorkflow,
) -> Vec<String> {
    let (mut calls, mut floor, mut run_counted) = (0_u64, 0.0_f64, 0_usize);
    for m in media {
        let Some(per_call) = m.usd_per_call else {
            continue;
        };
        let n = (wf.tasks.iter().map(|task| &task.value))
            .find(|task| task.id.value == m.task)
            .filter(|task| {
                matches!(&task.action, nika_schema::raw::RawAction::Invoke(invoke)
                    if invoke.tool().is_some_and(|tool| tool.value == m.tool))
            })
            .map_or(0, nika_check::analyzer::floor_calls);
        if n == 0 {
            run_counted += 1;
        } else {
            calls = calls.saturating_add(n);
            #[allow(clippy::cast_precision_loss)] // a task's call count
            let n = n as f64;
            floor += per_call * n;
        }
    }
    let metered = media.iter().filter(|m| m.metered()).count();
    let unpriced = media.iter().filter(|m| !m.priced).count();
    let mut beside = Vec::new();
    if calls > 0 {
        let shown = if floor > 0.0 && floor < 0.000_05 {
            "0.0001".to_owned()
        } else {
            format!("{floor:.4}")
        };
        beside.push(format!("{calls} paid media call(s) from ${shown}"));
    }
    if run_counted > 0 {
        beside.push(format!(
            "{run_counted} paid media call(s) only the run counts"
        ));
    }
    if metered > 0 {
        beside.push(format!("{metered} metered paid media call(s)"));
    }
    if unpriced > 0 {
        beside.push(format!("{unpriced} unpriced paid media call(s)"));
    }
    beside
}

/// The clean short-path — split out of `check` under the house function
/// cap (the `native_first_verdict` precedent). Still carries the catalog
/// cross-check: the ghost-model specimen IS clean (the provider
/// resolves), and a warning that only rode the dirty path would never
/// be seen. `layers` is the verdict's RUN READY: a clean file a run
/// refuses says so and names each blocker, as `nika check` does.
fn clean_verdict(
    native: &[&str],
    paid: &[&nika_check::Hint],
    strict: bool,
    grade: nika_check::RiskGrade,
    catalog_warnings: &[Value],
    layers: &nika_cli_host::display::check_render::VerdictLayers,
) -> Result<String, String> {
    let ready = runs(layers);
    let verdict = native_first_verdict(native, strict, grade, ready)?;
    let mut verdict = paid_ready_verdict(paid, strict, grade, &verdict, ready)?;
    if !ready {
        verdict.push_str(&run_blocker_rows(layers));
    }
    if catalog_warnings.is_empty() {
        return Ok(verdict);
    }
    let rows = catalog_warnings
        .iter()
        .filter_map(|w| w.get("why").and_then(Value::as_str))
        .map(|why| format!("  ⚠ {why}"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!("{verdict}\n{rows}"))
}

/// A run starts on the file: its RUN READY layer is not `✖` (unknown until
/// admission is not a refusal).
fn runs(layers: &nika_cli_host::display::check_render::VerdictLayers) -> bool {
    layers.run_ready() != Some(false)
}

/// A clean audit and whether a run starts on the file ([`runs`]): the fix
/// door words its headline from `run_ready`, never from the text.
pub(crate) struct CleanAudit {
    /// The clean answer, as the plain `nika_check` returns it.
    pub(crate) text: String,
    /// False when the RUN READY layer is `✖`.
    pub(crate) run_ready: bool,
}

/// What keeps a clean file from running, one row each: the blockers the
/// card's `run ready` layer names, or the ACCESS lines when access alone
/// refused.
fn run_blocker_rows(layers: &nika_cli_host::display::check_render::VerdictLayers) -> String {
    let why = if layers.blockers.is_empty() {
        &layers.access_lines
    } else {
        &layers.blockers
    };
    let mut rows = "\nrun ready ✖".to_owned();
    if !why.is_empty() {
        rows.push_str(" · blocked by:");
    }
    for line in why {
        let _ = write!(rows, "\n  · {line}");
    }
    rows
}

/// Derive the repair hand-offs from the report's serialized finding surface.
/// A sorted set gives stable order and one action per code even when several
/// findings share a class (for example both missing envelope fields).
fn finding_next_actions(payload: &serde_json::Map<String, Value>) -> Value {
    let codes = payload
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|finding| finding.get("code").and_then(Value::as_str))
        .collect::<std::collections::BTreeSet<_>>();
    Value::Array(
        codes
            .into_iter()
            .map(|code| Value::String(format!("nika_explain {code}")))
            .collect(),
    )
}

/// `nika_check` — the argument door. `fix: true` walks the in-memory
/// repair ladder first ([`crate::repair`]) and audits what it produced;
/// otherwise the plain audit. Strict is the DEFAULT here (unlike the CLI,
/// where the bare verb is the human's advisory read): this tool is the
/// agent-facing oracle, and an oracle laxer than the gate it feeds is
/// worse than none.
fn check(args: &Value) -> Result<String, String> {
    let yaml = args
        .get("workflow")
        .and_then(Value::as_str)
        .ok_or("missing `workflow` (the *.nika source)")?;
    let native_strict = args
        .get("native_strict")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let verbose = args
        .get("verbose")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if args.get("fix").and_then(Value::as_bool).unwrap_or(false) {
        return crate::repair::check_fix(yaml, native_strict, verbose);
    }
    audit_with(yaml, native_strict, verbose, verbose).map(|clean| clean.text)
}

/// The plain audit — the ONE facade (`nika_cli_host::oracle` · ADR-124):
/// the SAME judgment `nika check` renders, over the supplied YAML,
/// whether the text came from the caller or from the repair ladder
/// (`fix: true` is check plus a pen, never a different audit). Source
/// only: composition and skills are unjudged here, and the verdict
/// object says so (`judged`). A refused file is answered with its findings,
/// or with the full report when `verbose` asks for it.
pub(crate) fn audit(yaml: &str, native_strict: bool, verbose: bool) -> Result<CleanAudit, String> {
    audit_with(yaml, native_strict, false, verbose)
}

/// [`audit`], saying for a clean and for a dirty answer whether it carries the
/// verdict object (W3-F8 · the same keys on both).
fn audit_with(
    yaml: &str,
    native_strict: bool,
    clean_report: bool,
    dirty_report: bool,
) -> Result<CleanAudit, String> {
    let audit = nika_cli_host::oracle::audit_source(
        yaml,
        "-",
        None,
        None,
        nika_cli_host::oracle::AuditOptions::default(),
    )
    .map_err(|e| format!("PARSE ✗ {}", e.diagnostic()))?;
    let lanes = nika_cli_host::oracle::Lanes::new(native_strict, false);
    // The is_clean mirror law, applied to the native-first lane. `hints`
    // are NOT part of `clean`: a workflow whose real work sits in
    // `exec python3 helper.py` reads "✔ clean" here while `nika check
    // --native-strict` refuses it — an oracle laxer than the gate it
    // feeds is worse than none, so strict is the DEFAULT on this lane
    // (`native_strict` arrives resolved from the `check` dispatcher).
    let native: Vec<&str> = audit
        .report
        .hints
        .iter()
        .filter(|h| h.kind == "native-first")
        .map(|h| h.advice.as_str())
        .collect();
    let paid = nika_check::paid_blockers(&audit.report.hints);
    if audit.verdict.clean {
        let warnings =
            nika_cli_host::oracle::model_finding_rows(&audit.verdict.models.catalog_warnings);
        let verdict = clean_verdict(
            &native,
            &paid,
            native_strict,
            audit.verdict.grade,
            &warnings,
            &audit.verdict.layers,
        )?;
        let mut text = format!(
            "{verdict}\n{}",
            affirmative_contract(&audit.report, &audit.wf)
        );
        for row in nika_cli_host::display::check_render::chain_rows(&audit.report, &audit.wf) {
            let _ = write!(text, "\n  {row}");
        }
        // W3-F2 · this oracle reads no files: a composed workflow's clean
        // answer SAYS its children went unjudged, on the prose lane too.
        if !audit.verdict.judged.composition && !audit.verdict.children.is_empty() {
            let _ = write!(
                text,
                "\n⚠ composition unjudged · {} child reference(s): {} — this oracle reads no files: audit each child by its own source, and the parent on disk with `nika check`",
                audit.verdict.children.len(),
                audit.verdict.children.join(" · ")
            );
        }
        if clean_report {
            let obj = nika_cli_host::oracle::audit_json(
                &audit.wf,
                &audit.report,
                &audit.skills,
                &audit.verdict,
                lanes,
            )?;
            let detail = serde_json::to_string_pretty(&obj)
                .map_err(|e| format!("check report serialization failed: {e}"))?;
            let _ = write!(text, "\n{detail}");
        }
        return Ok(CleanAudit {
            text,
            run_ready: runs(&audit.verdict.layers),
        });
    }
    Err(dirty_payload(&audit, lanes, yaml, dirty_report))
}

/// The DIRTY render, out of `check` under the 100-line fn cap, as an `Err`
/// text, so the dispatcher flags `isError: true` and the harness repairs —
/// the CLI's exit-2-on-dirty, mirrored (the `is_clean` law). `full` returns
/// the whole structured report (the prior code dropped 9 finding classes);
/// without it, the rows of its `findings[]`, which name every reason the
/// verdict is not clean, and nothing else: an agent that repairs a file asks
/// several times, and the report is ten times the size of its findings (#2560).
fn dirty_payload(
    audit: &nika_cli_host::oracle::Audit,
    lanes: nika_cli_host::oracle::Lanes,
    yaml: &str,
    full: bool,
) -> String {
    let mut payload = match nika_cli_host::oracle::audit_json(
        &audit.wf,
        &audit.report,
        &audit.skills,
        &audit.verdict,
        lanes,
    ) {
        Ok(obj) => obj,
        Err(e) => return format!("check report serialization failed: {e}"),
    };
    if !full && let Some(findings) = finding_rows(&payload, &audit.wf, yaml) {
        return findings;
    }
    let next_actions = finding_next_actions(&payload);
    payload.insert("next_actions".to_owned(), next_actions);
    match serde_json::to_string_pretty(&payload) {
        Ok(detail) => {
            format!("✖ findings — the workflow is not clean · the full check report:\n{detail}")
        }
        Err(e) => format!("check report serialization failed: {e}"),
    }
}

/// The findings of a refused file, one paragraph each: the code, the line, the
/// task, then the message, which ends on the fix. The line is where the finding
/// points, else where its task opens; a finding that names no task takes the
/// one it points into. `None` when the report holds no row, so a refusal is
/// never answered without its reason.
fn finding_rows(
    payload: &serde_json::Map<String, Value>,
    wf: &nika_schema::raw::RawWorkflow,
    yaml: &str,
) -> Option<String> {
    let findings = payload.get("findings")?.as_array()?;
    if findings.is_empty() {
        return None;
    }
    let mut out = format!(
        "✖ findings — the workflow is not clean · {} to repair",
        findings.len()
    );
    for finding in findings {
        let text = |key: &str| finding.get(key).and_then(Value::as_str);
        // A row with no code carries its class.
        let _ = write!(out, "\n\n{}", text("code").or_else(|| text("kind"))?);
        let at = (finding.pointer("/span/start").and_then(Value::as_u64))
            .and_then(|start| u32::try_from(start).ok())
            .map(nika_schema::ByteOffset::new);
        let task = wf.tasks.iter().find(|task| match text("task") {
            Some(id) => task.value.id.value == id,
            None => at.is_some_and(|at| task.span.contains(at)),
        });
        let at = at.or_else(|| task.map(|task| task.span.start));
        if let Some(before) = at.and_then(|at| yaml.get(..at.as_usize())) {
            let line = 1 + before.matches('\n').count();
            let _ = write!(out, " · line {line}");
        }
        if let Some(id) = text("task").or_else(|| task.map(|task| task.value.id.value.as_str())) {
            let _ = write!(out, " · task `{id}`");
        }
        let _ = write!(out, "\n{}", text("message")?);
    }
    out.push_str(
        "\n\nnika_explain teaches a code. The full report (permits, access plan, cost, hints): \
         verbose: true",
    );
    Some(out)
}

/// `nika_inspect` — the canonical graph projection (`graph_format: 3`),
/// the SAME contract the LSP's `nika/semanticDocument` serves: the
/// projection verbatim when the ladder is clean, `{"graph": null,
/// "reason": …}` otherwise (`"findings"` — parse failures error like
/// every other tool). One projector, three protocols.
fn inspect(args: &Value) -> Result<String, String> {
    let yaml = args
        .get("workflow")
        .and_then(Value::as_str)
        .ok_or("missing `workflow` (the *.nika source)")?;
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .map_err(|e| format!("PARSE ✗ {}", e.diagnostic()))?;
    let report = nika_check::check(&wf);
    if report.is_clean() {
        serde_json::to_string_pretty(&nika_graph::project(&wf, &report))
            .map_err(|e| format!("projection serialization failed: {e}"))
    } else {
        Ok(serde_json::json!({ "graph": null, "reason": "findings" }).to_string())
    }
}

/// `nika_explain` — teach one error code (numeric registry or spec
/// code) or a hint identity `nika check` printed in `[brackets]`.
fn explain(args: &Value) -> Result<String, String> {
    let code = args
        .get("code")
        .and_then(Value::as_str)
        .ok_or("missing `code` (e.g. `NIKA-VAR-001`)")?;
    // Same slot as the CLI (#1038): a HINT row prints `jq-as-map` /
    // `native-first/006` where a finding prints `NIKA-PARSE-019`.
    // Resolve before wrapping `NIKA-`.
    // ADR-124 · one ladder, two doors: the host's four-rung explain
    // (a hint kind · the registry · the spec rows · the namespaces),
    // worded for THIS door — the fix an oracle-only agent can reach is
    // `nika_check` with `fix: true`, never a shell (#1270).
    let out = nika_cli_host::explain::run_for(
        code,
        nika_cli_host::Theme::new(false, true, false),
        nika_cli_host::explain::Door::Oracle,
    );
    if out.code == 0 {
        Ok(out.text)
    } else {
        Err(out.text)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
