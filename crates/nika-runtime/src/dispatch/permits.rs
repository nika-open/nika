// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tools capability gates (spec 01 §permits · NIKA-SEC-004) — split
//! out of `dispatch.rs` under the ADR-023 1,500-LOC ceiling: same
//! predicates, same posture, one predicate shared with the static
//! `permits_fit` scan so check≡run cannot drift.

use super::Dispatched;
use crate::witness::PermitWitness;
use nika_cap::ToolGrant;
use nika_schema::types::Permits;

/// The tools capability boundary (spec 01 §permits · NIKA-SEC-004): once a
/// workflow declares `permits`, every tool the body names — an `invoke:`
/// target or an `agent:` universe entry — must fit `permits.tools`. The
/// verdict is [`nika_schema::types::Permits::allows_tool`] itself — the
/// ONE predicate the
/// static `permits_fit` scan and the e-diff parity battery already pin —
/// so an omitted `tools:` under a declared block is DEFAULT-DENY and
/// check≡run cannot drift. A `!` line of the list denies its tools, a pure
/// builtin included. F-O8 « absent = zero authority »: `None`
/// permits = every tool refused (the check-time twin is NIKA-AUTH-006).
/// A `workflow:` call never reaches
/// here — spec 14's containment law (NIKA-COMP-002) owns it.
pub(super) fn check_tool_permits(
    permits: Option<&nika_schema::types::Permits>,
    note: &str,
    tool: &str,
    args: Option<&serde_json::Value>,
    witness: &PermitWitness,
) -> Option<Dispatched> {
    let held = permits.and_then(|granted| granted.tool_grants(&[tool]).pop());
    check_tool_grant(held, note, tool, args, witness)
}

/// [`check_tool_permits`] for `tool`, a tool id or an entry of an agent's
/// `tools:`, of which the declared block says `held` (`None`: no block).
fn check_tool_grant(
    held: Option<ToolGrant<'_>>,
    note: &str,
    tool: &str,
    args: Option<&serde_json::Value>,
    witness: &PermitWitness,
) -> Option<Dispatched> {
    // Before the exemption below: a pure builtin needs no grant, and the
    // author may deny it all the same (spec 01 §permits).
    if let Some(ToolGrant::Denied(line)) = held {
        witness.record(
            "tool",
            tool,
            "deny",
            format!("denied by the permits.tools line `{line}`"),
        );
        return Some(Dispatched::security_err(
            note,
            format!("tool {tool:?} is denied by the `permits.tools` line `{line}`"),
        ));
    }
    // NEP-0003 law 1 as corrected 2026-08-11 (spec 01 §permits: « under
    // ANY form of the block »), bounded by KR-01: the exemption holds
    // only for a call proven pure at the resolved level. A templated
    // effect slot is unproven: under the ABSENT block it still defers
    // to the builtin's empty-boundary backstop (the arm below ·
    // pre-existing), but under a DECLARED block the tools veto is the
    // boundary — never the builtin's own fs enforcement, which the
    // workflow's fs.read could otherwise satisfy (KR-01).
    if nika_cap::is_pure_internal_call_proven(tool, args) {
        witness.record(
            "tool",
            tool,
            "allow",
            "pure-internal exemption (NEP-0003 law 1 · any block form)",
        );
        return None;
    }
    let Some(held) = held else {
        // F-O8 · absent = zero authority: every tool effect refused —
        // EXCEPT a pure-internal CALL (NEP-0003 law 1 · mirrors the
        // check-time exemption · check≡run: pure compute RUNS under the
        // legal zero, effects refuse).
        //
        // The exemption reads the CALL, not just the tool name (2026-08-02).
        // `nika:decide` is in the class and also carries an fs effect when
        // its `bundle:` is a literal path; the name-only question let
        // `nika:decide { bundle: "/etc/passwd" }` through here with a
        // witness reading "allow · pure-internal exemption", while the
        // same read via `nika:read` was refused. `args` are the RAW,
        // unrendered ones on purpose: the gate still runs before any
        // template is touched, and a templated path yields no static
        // effect, so it defers to NIKA-SEC-004 exactly as before.
        if nika_cap::is_pure_internal_call(tool, args) {
            witness.record(
                "tool",
                tool,
                "allow",
                "pure-internal exemption (NEP-0003 law 1)",
            );
            return None;
        }
        witness.record(
            "tool",
            tool,
            "deny",
            "absent permits: = zero authority (NEP-0003)",
        );
        return Some(Dispatched::security_err(
            note,
            format!(
                "tool {tool:?} refused: no `permits:` block declared · zero \
                 authority (F-O8) — declare `permits:` to grant it \
                 (`nika check --infer-permits` writes the tightest block)"
            ),
        ));
    };
    // An agent's whitelist entry may be a glob: it fits only inside one
    // grant. A tool id reads as it does with `allows_tool`.
    if held == ToolGrant::Granted {
        witness.record("tool", tool, "allow", "permits.tools covers the id");
        return None;
    }
    witness.record("tool", tool, "deny", "not in the permits.tools allowlist");
    Some(Dispatched::security_err(
        note,
        format!("tool {tool:?} is not in the `permits.tools` allowlist"),
    ))
}

/// The data-as-code sink's RUN twin (NEP-0006 law 3 · LAW-AUTH-0327 ·
/// the dynamic case the static classifier defers): the RESOLVED
/// `nika:fetch` URL path is classified against the ONE closed list
/// (`nika_cap::code_bearing_path_class` · the same predicate the check
/// twin and the reference oracle read), honoring the task's declared
/// `inert:` door. Refusal = `NIKA-SEC-004` (one runtime refusal voice ·
/// the detail names the class and both repairs).
pub(super) fn check_fetch_sink(
    inert: Option<&str>,
    note: &str,
    tool: &str,
    args: &serde_json::Value,
    witness: &PermitWitness,
) -> Option<Dispatched> {
    if tool != "nika:fetch" {
        return None;
    }
    if let Some(because) = inert {
        witness.record(
            "sink",
            tool,
            "allow",
            format!("inert door declared · {because}"),
        );
        return None;
    }
    let url = args.get("url")?.as_str()?;
    let path = url::Url::parse(url).ok().map(|u| u.path().to_owned())?;
    let Some((class, ext)) = nika_cap::code_bearing_path_class(&path) else {
        witness.record(
            "sink",
            path,
            "allow",
            "no code-bearing class on the URL path",
        );
        return None;
    };
    witness.record(
        "sink",
        format!("{class} · {ext}"),
        "deny",
        "code-bearing fetch with no inert door (NEP-0006 law 1)",
    );
    Some(Dispatched::security_err(
        note,
        format!(
            "fetch of a code-bearing artifact refused ({class} class · `{ext}`) · {url} is a \
             program, not data: the read hides an execution sink (NEP-0006) · model the \
             acquisition as the exec it feeds (exec: + a program permit) · or declare the read \
             inert on the task (inert: \"<because>\")"
        ),
    ))
}

/// The agent half of the tools boundary: every positive entry of the declared
/// `tools:` universe must fit `permits.tools` — exclusions demand no authority,
/// and a tool one of them denies is not asked for.
/// One refusal ends the task (the runtime half of the static `permits_fit` scan).
pub(super) fn check_agent_tools_permits(
    permits: Option<&nika_schema::types::Permits>,
    tools: &[nika_schema::Spanned<String>],
    witness: &PermitWitness,
) -> Option<Dispatched> {
    let asked: Vec<&str> = tools.iter().map(|tool| tool.value.as_str()).collect();
    // No args at GRANT time — an agent's universe entry is a name.
    // `None` args means a tool whose effect is arg-conditional (decide)
    // stays exempt here; its actual CALLS route through
    // `dispatch_invoke`, which passes the real args to this same gate.
    let held = permits.map(|granted| granted.tool_grants(&asked));
    (asked.iter().enumerate())
        .filter(|(_, tool)| !tool.starts_with('!'))
        .find_map(|(at, tool)| {
            let held = held.as_ref().and_then(|held| held.get(at).copied());
            check_tool_grant(held, "agent · ?", tool, None, witness)
        })
}

/// The exec capability boundary (spec 01 §permits · NIKA-SEC-004): once a
/// workflow declares `permits`, the exec sink enforces it. Returns `Some(error)`
/// when the command is refused, `None` when permitted. F-O8 « absent = zero
/// authority »: NO `permits:` block = every exec refused before spawn (the
/// check-time twin is NIKA-AUTH-006 · the blocklist floor stays on top,
/// independent; operator policy is nika-policy's job, s8).
///
/// A program allowlist (`Programs`) governs `argv[0]` of the ARRAY form (the
/// unambiguous program); the SHELL form is REFUSED under an allowlist because a
/// pipeline can launch any program, so a single leading token cannot verify it
/// (use the array form). This is STRICTER than the static `nika check` for
/// shell-under-allowlist — the safe direction.
pub(super) fn check_exec_permits(
    permits: Option<&nika_schema::types::Permits>,
    note: &str,
    program: &str,
    is_argv: bool,
    witness: &PermitWitness,
) -> Option<Dispatched> {
    use nika_schema::types::ExecPermit;
    let Some(permits) = permits else {
        // F-O8 · absent = zero authority: refuse before spawn (zero process).
        witness.record(
            "exec",
            program,
            "deny",
            "absent permits: = zero authority (NEP-0003)",
        );
        return Some(Dispatched::security_err(
            note,
            "no `permits:` block declared · zero authority (F-O8) — \
             declare `permits:` to grant exec (`nika check --infer-permits` \
             writes the tightest block)",
        ));
    };
    match &permits.exec {
        // Omitted or `false` → this workflow runs zero processes.
        None | Some(ExecPermit::No) => {
            witness.record(
                "exec",
                program,
                "deny",
                "exec is not permitted by the boundary",
            );
            Some(Dispatched::security_err(
                note,
                "exec is not permitted by the workflow `permits` boundary",
            ))
        }
        // `true` → any process (still blocklist-gated at the floor).
        Some(ExecPermit::Any) => {
            witness.record(
                "exec",
                program,
                "allow",
                "exec: true (blocklist floor stays on top)",
            );
            None
        }
        // A program allowlist → ARRAY form only (argv[0] must be listed); the
        // SHELL form cannot be verified (a pipeline can launch any program), so
        // it is refused — use the array form.
        Some(ExecPermit::Programs(allowed)) => {
            if !is_argv {
                witness.record(
                    "exec",
                    program,
                    "deny",
                    "shell form under a program allowlist is unverifiable",
                );
                return Some(Dispatched::security_err(
                    note,
                    "a shell-string command cannot be verified against a \
                     `permits.exec` program allowlist (a pipeline can launch \
                     any program) — use the array form",
                ));
            }
            if !allowed.iter().any(|p| p == program) {
                witness.record("exec", program, "deny", "not in the permits.exec allowlist");
                return Some(Dispatched::security_err(
                    note,
                    format!("program {program:?} is not in the `permits.exec` allowlist"),
                ));
            }
            witness.record("exec", program, "allow", "permits.exec lists the program");
            None
        }
        // #[non_exhaustive] · a future permit form fails CLOSED.
        Some(_) => {
            witness.record("exec", program, "deny", "unknown permit form fails closed");
            Some(Dispatched::security_err(
                note,
                "exec permit form not understood by this engine version",
            ))
        }
    }
}

/// NEP-0005 · the declared `permits.env:` passthrough for the spawn
/// site, witnessed (NEP-0007): the passed names ARE the exercised
/// authority — one `env` frame per spawn, allow-side by construction
/// (an undeclared name never reaches the composition). A connection's env key never passes
/// (ADR-157): the spawned process would hold the credential, so it is dropped and witnessed.
pub(super) fn env_passthrough_witnessed(
    permits: Option<&Permits>,
    witness: &PermitWitness,
    withheld: &crate::connections::WithheldStores,
) -> Vec<String> {
    let (names, dropped): (Vec<String>, Vec<String>) = permits
        .map(|p| p.env_passthrough().to_vec())
        .unwrap_or_default()
        .into_iter()
        .partition(|name| !withheld.withholds_env(name));
    if !dropped.is_empty() {
        witness.record(
            "env",
            dropped.join(","),
            "deny",
            "a project connection's credential (ADR-157)",
        );
    }
    witness.record(
        "env",
        names.join(","),
        "allow",
        "composed floor ∪ declared passthrough (NEP-0005)",
    );
    names
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A connection's env key never rides an `exec:` passthrough, whatever `permits.env` lists:
    /// the spawned process would hold the credential (ADR-157). Other names still pass.
    #[test]
    fn an_exec_passthrough_drops_a_connection_key() {
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: API_TOKEN }\n    http: { header: \"X-T\" }\n";
        let stores = crate::connections::WithheldStores::of(
            &crate::connections::ConnectionMap::from_project(
                "./nika.yaml",
                &nika_vocab::project::parse(project).expect("project"),
            ),
        );
        let mut permits = Permits::default();
        permits.env = Some(vec!["LANG".to_owned(), "API_TOKEN".to_owned()]);
        let passed = env_passthrough_witnessed(Some(&permits), &PermitWitness::new(), &stores);
        assert_eq!(passed, ["LANG"]);
        let open = crate::connections::WithheldStores::default();
        let passed = env_passthrough_witnessed(Some(&permits), &PermitWitness::new(), &open);
        assert_eq!(passed, ["LANG", "API_TOKEN"]);
    }

    #[test]
    fn agent_exclusions_do_not_demand_runtime_authority() {
        let empty = Permits::default();
        let mut granted = Permits::default();
        granted.tools = Some(vec!["nika:*".to_owned()]);
        for (boundary, names, allowed) in [
            (None, vec!["!nika:done"], true),
            (Some(&empty), vec!["!nika:read"], true),
            (Some(&granted), vec!["nika:*", "!nika:done"], true),
            (Some(&granted), vec!["!nika:done", "nika:done"], true),
            (Some(&empty), vec!["!nika:done", "nika:write"], false),
        ] {
            let tools: Vec<_> = names
                .iter()
                .map(|name| {
                    nika_schema::Spanned::new((*name).to_owned(), nika_schema::Span::default())
                })
                .collect();
            let witness = PermitWitness::new();
            assert_eq!(
                check_agent_tools_permits(boundary, &tools, &witness).is_none(),
                allowed,
                "{names:?}"
            );
            assert!(
                witness
                    .take()
                    .iter()
                    .all(|entry| !entry.gate.starts_with('!'))
            );
        }
    }

    /// An agent whitelist glob fits `permits.tools` only inside one grant
    /// (the check twin is `nika-check::permits_fit`'s `agent_globs`).
    #[test]
    fn an_agent_glob_fits_only_inside_a_grant() {
        let mut granted = Permits::default();
        granted.tools = Some(vec!["nika:*".to_owned(), "mcp:browser/*".to_owned()]);
        for (name, allowed) in [
            ("nika:read", true),
            ("nika:*", true),
            ("nika:**", false),
            ("nika:connectome/*", false),
            ("mcp:browser/*", true),
            ("mcp:browser/**", false),
            ("mcp:**", false),
            ("nika:f*", true),
            ("nika:**l", false),
        ] {
            let tools = vec![nika_schema::Spanned::new(
                name.to_owned(),
                nika_schema::Span::default(),
            )];
            let witness = PermitWitness::new();
            assert_eq!(
                check_agent_tools_permits(Some(&granted), &tools, &witness).is_none(),
                allowed,
                "{name}"
            );
        }
        let mut narrow = Permits::default();
        narrow.tools = Some(vec!["nika:f*".to_owned()]);
        let tools = vec![nika_schema::Spanned::new(
            "nika:f*".to_owned(),
            nika_schema::Span::default(),
        )];
        assert!(
            check_agent_tools_permits(Some(&narrow), &tools, &PermitWitness::new()).is_none(),
            "a whitelist `nika:f*` admits what the grant `nika:f*` admits"
        );
        let mut starred = Permits::default();
        starred.tools = Some(vec!["mcp:*/*".to_owned()]);
        for (name, allowed) in [
            ("mcp:files/*", true),
            ("mcp:*/read", true),
            ("mcp:files/read", true),
            ("mcp:files/**", false),
        ] {
            let tools = vec![nika_schema::Spanned::new(
                name.to_owned(),
                nika_schema::Span::default(),
            )];
            assert_eq!(
                check_agent_tools_permits(Some(&starred), &tools, &PermitWitness::new()).is_none(),
                allowed,
                "{name}"
            );
        }
    }

    fn granting(lines: &[&str]) -> Permits {
        let mut permits = Permits::default();
        permits.tools = Some(lines.iter().map(|line| (*line).to_owned()).collect());
        permits
    }

    /// The run half of the ordered reading of `permits.tools`: a `!` line denies, the last line
    /// that matches decides, and the refusal and its witness name the line.
    #[test]
    fn a_denied_tool_is_refused_at_run() {
        for (lines, tool, denied) in [
            (
                &["nika:*", "!nika:write"][..],
                "nika:write",
                Some("!nika:write"),
            ),
            (
                &["mcp:files/*", "!mcp:files/delete"],
                "mcp:files/delete",
                Some("!mcp:files/delete"),
            ),
            (&["*", "!*"], "nika:write", Some("!*")),
            (&["nika:*", "!nika:hash"], "nika:hash", Some("!nika:hash")),
            (&["!nika:*"], "nika:hash", Some("!nika:*")),
            (&["!nika:write", "nika:*"], "nika:write", None),
            (&["nika:*", "!nika:*", "nika:write"], "nika:write", None),
            (
                &["mcp:files/*", "!mcp:files/delete"],
                "mcp:files/read",
                None,
            ),
            (&["!nika:read"], "nika:hash", None),
        ] {
            let witness = PermitWitness::new();
            let refused = check_tool_permits(Some(&granting(lines)), "n", tool, None, &witness);
            let decided = witness.take();
            assert_eq!(decided.len(), 1, "{lines:?} · {tool}: {decided:?}");
            let Some(line) = denied else {
                assert!(refused.is_none(), "{lines:?} admits {tool}");
                assert_eq!(decided[0].decision, "allow");
                continue;
            };
            let refused = refused.expect("a denied tool");
            let Err(error) = &refused.result else {
                panic!("{lines:?} denies {tool}");
            };
            let said = &error.record.message;
            assert_eq!(error.record.code, "NIKA-SEC-004");
            assert!(said.contains(&format!("`{line}`")), "{said}");
            assert_eq!(decided[0].decision, "deny");
            assert!(decided[0].why.contains(line), "{decided:?}");
        }
    }

    /// The run half of an agent's list against the denials: every tool its list admits is asked.
    #[test]
    fn an_agent_list_meets_the_denials_at_run() {
        for (lines, names, allowed) in [
            (&["nika:*", "!nika:write"][..], &["nika:*"][..], false),
            (&["nika:*", "!nika:write"], &["nika:*", "!nika:write"], true),
            (
                &["nika:*", "!nika:write"],
                &["!nika:write", "nika:*"],
                false,
            ),
            (&["nika:*", "!nika:write"], &["nika:read"], true),
            (&["nika:*", "!nika:hash"], &["nika:hash"], false),
            (&["!nika:write"], &["nika:hash"], true),
            (&["mcp:*/*", "!mcp:files/*"], &["mcp:files/read"], false),
        ] {
            let tools: Vec<_> = names
                .iter()
                .map(|name| {
                    nika_schema::Spanned::new((*name).to_owned(), nika_schema::Span::default())
                })
                .collect();
            let refused =
                check_agent_tools_permits(Some(&granting(lines)), &tools, &PermitWitness::new());
            assert_eq!(refused.is_none(), allowed, "{lines:?} · {names:?}");
        }
    }

    /// The run half of the per-call exemption. Its check twin lives in
    /// `nika-check::permits_fit`; both read `is_pure_internal_call`, so
    /// check≡run holds by construction rather than by two lists agreeing.
    #[test]
    fn under_zero_authority_a_pure_tool_naming_a_path_is_refused() {
        let w = PermitWitness::new();
        let literal = json!({ "bundle": "/etc/passwd", "evidence": {} });
        let denial = check_tool_permits(
            None,
            "invoke · nika:decide",
            "nika:decide",
            Some(&literal),
            &w,
        );
        assert!(
            denial.is_some(),
            "a literal bundle path is an fs.read · zero authority must refuse it"
        );
    }

    #[test]
    fn under_zero_authority_the_same_tool_stays_pure_without_a_path() {
        let w = PermitWitness::new();
        let inline = json!({ "bundle": { "policy": {} }, "evidence": {} });
        assert!(
            check_tool_permits(None, "n", "nika:decide", Some(&inline), &w).is_none(),
            "an inline bundle touches no filesystem · the legal zero admits it"
        );
        assert!(
            check_tool_permits(None, "n", "nika:log", None, &w).is_none(),
            "pure compute still runs under an absent block"
        );
    }

    #[test]
    fn zero_authority_still_refuses_every_effectful_tool() {
        let w = PermitWitness::new();
        for tool in ["nika:read", "nika:write", "nika:fetch", "nika:grep"] {
            assert!(
                check_tool_permits(None, "n", tool, None, &w).is_some(),
                "{tool} must be refused under an absent permits block"
            );
        }
    }

    /// KR-01 regression (run half) · judged on the gate's VISIBLE
    /// verdict: the declared-block exemption holds only for a call
    /// proven pure at the resolved level — a literal-path bundle and a
    /// template-path bundle meet the SAME tools veto; the inline
    /// object stays exempt; the absent block keeps its deferral chain.
    #[test]
    fn declared_block_exemption_requires_a_proven_pure_call() {
        let w = PermitWitness::new();
        let empty = Permits::default(); // `permits: {}` · the declared zero
        let inline = json!({ "bundle": { "policy": {} }, "evidence": {} });
        let literal_path =
            json!({ "bundle": "/private/tmp/kimi-review/bundle.json", "evidence": {} });
        let templated_path = json!({ "bundle": "${{ const.bundle }}", "evidence": {} });

        // proven-pure calls run under any block form.
        assert!(
            check_tool_permits(Some(&empty), "n", "nika:jq", None, &w).is_none(),
            "a pure builtin under `permits: {{}}`"
        );
        assert!(
            check_tool_permits(Some(&empty), "n", "nika:decide", Some(&inline), &w).is_none(),
            "an inline object bundle stays exempt (decide really pure)"
        );

        // KR-01 · literal AND resolved/dynamic paths demand the same authority.
        assert!(
            check_tool_permits(Some(&empty), "n", "nika:decide", Some(&literal_path), &w).is_some(),
            "a literal path bundle meets the tools veto"
        );
        assert!(
            check_tool_permits(Some(&empty), "n", "nika:decide", Some(&templated_path), &w)
                .is_some(),
            "a templated path bundle meets the SAME veto (unproven · never the builtin backstop)"
        );

        // The fs right alone never admits the call (two independent rights).
        let mut fs_only = Permits::default();
        fs_only.fs = Some(nika_schema::types::FsPermits::new(
            vec!["/private/tmp/kimi-review/bundle.json".to_owned()],
            vec![],
        ));
        assert!(
            check_tool_permits(
                Some(&fs_only),
                "n",
                "nika:decide",
                Some(&templated_path),
                &w
            )
            .is_some(),
            "fs-only still meets the tools veto (KR-01's exact shape)"
        );

        // The absent block keeps its pre-existing deferral chain.
        assert!(
            check_tool_permits(None, "n", "nika:decide", Some(&templated_path), &w).is_none(),
            "absent: a dynamic bundle still defers to the builtin's empty-boundary backstop"
        );
        assert!(
            check_tool_permits(None, "n", "nika:decide", Some(&literal_path), &w).is_some(),
            "absent: a literal path is refused (the pre-existing zero-authority rule)"
        );

        // The effect class is untouched.
        assert!(
            check_tool_permits(Some(&empty), "n", "nika:write", None, &w).is_some(),
            "an effect tool is still refused under `permits: {{}}`"
        );
    }
}
