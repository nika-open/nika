// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! COMP-002 repair attribution through the public composed-check door.
//! All sources come from the injected reader: no filesystem or effects.

use nika_check::{CheckReport, check_composed};
use nika_schema::{ParseMode, parse, source::FileId};

const PARENT: &str = "workflows/main.nika";
const CHILD: &str = "workflows/children/worker.nika";
const TARGET: &str = "./children/worker.nika";
const ECHO: &str = "exec: { command: [echo, hello] }";
const ECHO_GRANT: &str = "{ exec: [echo] }";

fn source(name: &str, permits: Option<&str>, action: &str) -> String {
    let permits = permits.map_or_else(String::new, |p| format!("permits: {p}\n"));
    format!("nika: {name}\n{permits}tasks:\n  work:\n    {action}\n")
}

fn composed(parent: Option<&str>, child: Option<&str>, action: &str) -> CheckReport {
    let parent = source(
        "parent",
        parent,
        &format!("invoke: {{ workflow: '{TARGET}' }}"),
    );
    let child = source("child", child, action);
    let workflow = parse(&parent, FileId::new(0), ParseMode::Strict).expect("valid parent");
    check_composed(&workflow, PARENT, &mut |path| match path {
        CHILD => Ok(child.clone()),
        other => Err(format!("no fixture for {other}")),
    })
}

fn refusal(report: &CheckReport) -> &str {
    assert_eq!(report.composition.len(), 1, "{:?}", report.composition);
    let finding = &report.composition[0];
    assert_eq!(finding.code, "NIKA-COMP-002");
    assert_eq!(finding.target, TARGET, "preserve the authored target");
    &finding.detail
}

#[test]
fn an_empty_child_names_the_child_repair_and_grants_never_descend() {
    let report = composed(Some(ECHO_GRANT), Some("{}"), ECHO);
    let detail = refusal(&report);
    assert!(detail.contains(CHILD), "{detail}");
    assert!(detail.contains("permits: {}"), "{detail}");
    assert!(
        !detail.contains(PARENT),
        "the parent already admits echo: {detail}"
    );
    assert!(detail.contains("echo"), "{detail}");
    assert!(
        composed(Some(ECHO_GRANT), Some(ECHO_GRANT), ECHO)
            .composition
            .is_empty()
    );
}

#[test]
fn an_absent_child_is_distinguished_from_a_declared_empty_child() {
    let report = composed(Some(ECHO_GRANT), None, ECHO);
    let detail = refusal(&report);
    assert!(detail.contains(CHILD), "{detail}");
    assert!(detail.contains("absent"), "{detail}");
    assert!(!detail.contains("permits: {}"), "{detail}");
    assert!(!detail.contains(PARENT), "{detail}");
}

#[test]
fn a_missing_parent_and_two_denying_sides_name_the_actual_repairs() {
    let report = composed(None, Some(ECHO_GRANT), ECHO);
    let detail = refusal(&report);
    assert!(detail.contains(PARENT), "{detail}");
    assert!(detail.contains("absent"), "{detail}");
    assert!(
        !detail.contains(CHILD),
        "the child already admits echo: {detail}"
    );
    let both = composed(Some("{}"), Some("{}"), ECHO);
    let detail = refusal(&both);
    assert!(
        detail.contains(PARENT) && detail.contains(CHILD),
        "{detail}"
    );
    assert!(
        composed(Some(ECHO_GRANT), Some(ECHO_GRANT), ECHO)
            .composition
            .is_empty()
    );
}

#[test]
fn a_missing_category_does_not_claim_that_the_whole_block_is_empty() {
    let report = composed(
        Some(ECHO_GRANT),
        Some("{ net: { http: [api.example.com] } }"),
        ECHO,
    );
    let detail = refusal(&report);
    assert!(detail.contains(CHILD), "{detail}");
    assert!(!detail.contains("permits: {}"), "{detail}");
    assert!(!detail.contains("absent"), "{detail}");
}

/// Each child grant sits inside the parent's: `nika:read` under `nika:*`,
/// `./data/item.txt` under `./data/**`, `api.example.com` under
/// `*.example.com`. The meet keeps the narrower grant, so these compose
/// (they were refused while the meet compared spellings).
#[test]
fn two_individually_admitting_patterns_compose_through_the_meet() {
    let cases = [
        (
            "{ tools: ['nika:*'], fs: { read: ['./data/item.txt'] } }",
            "{ tools: ['nika:read'], fs: { read: ['./data/item.txt'] } }",
            "invoke: { tool: 'nika:read', args: { path: './data/item.txt' } }",
        ),
        (
            "{ tools: ['nika:read'], fs: { read: ['./data/**'] } }",
            "{ tools: ['nika:read'], fs: { read: ['./data/item.txt'] } }",
            "invoke: { tool: 'nika:read', args: { path: './data/item.txt' } }",
        ),
        (
            "{ tools: ['nika:fetch'], net: { http: ['*.example.com'] } }",
            "{ tools: ['nika:fetch'], net: { http: ['api.example.com'] } }",
            "invoke: { tool: 'nika:fetch', args: { url: 'https://api.example.com/item' } }",
        ),
    ];
    for (parent, child, action) in cases {
        let report = composed(Some(parent), Some(child), action);
        assert!(report.composition.is_empty(), "{:?}", report.composition);
        assert!(
            composed(Some(child), Some(child), action)
                .composition
                .is_empty()
        );
    }
}

/// `./data/*.txt` and `./data/item*` both admit `./data/item.txt` and
/// neither contains the other: the run judges the file by each block on its
/// own and reads it, so the check refuses nothing. A file one of them does
/// not admit is refused, and that one is named.
#[test]
fn a_file_two_incomparable_patterns_admit_is_admitted_by_both() {
    let (parent, child) = (read_grant("./data/*.txt"), read_grant("./data/item*"));
    let read = |path: &str| composed(Some(&parent), Some(&child), &read_of(path));
    let both = read("./data/item.txt");
    assert!(both.composition.is_empty(), "{:?}", both.composition);
    assert_eq!(
        refusal(&read("./data/item.csv")),
        parent_refusal("./data/item.csv")
    );
    let report = read("./data/other.txt");
    let detail = refusal(&report);
    assert!(
        detail.contains(CHILD) && !detail.contains(PARENT),
        "{detail}"
    );
}

/// The jail of a program lists the grants both files hold together, so a file only a program opens
/// needs one grant inside the other: two patterns that both admit it, neither inside the other,
/// leave nothing the program can open. The same holds for an image a seat is shown, whose path
/// the run judges by the names of that common boundary.
#[test]
fn two_incomparable_patterns_still_fail_the_conservative_meet_for_a_program() {
    let block = |glob: &str| {
        format!("{{ exec: [python3], tools: ['nika:read'], fs: {{ read: ['{glob}'] }} }}")
    };
    let judged = |parent: &str, child: &str, action: &str| {
        composed(Some(&block(parent)), Some(&block(child)), action)
    };
    let script = "exec: { command: [python3, ./data/item.py] }";
    let seat =
        "agent: { prompt: look, vision: [{ source: file, path: ./data/item.png }], max_turns: 1 }";
    for (parent, action) in [("./data/*.py", script), ("./data/*.png", seat)] {
        let report = judged(parent, "./data/item*", action);
        let detail = refusal(&report);
        assert!(detail.contains("conservative"), "{detail}");
        assert!(
            detail.contains(PARENT) && detail.contains(CHILD),
            "{detail}"
        );
        // One pattern inside the other leaves the narrower.
        for (parent, child) in [("./data/**", "./data/item*"), ("./data/item*", "./data/**")] {
            let report = judged(parent, child, action);
            assert!(report.composition.is_empty(), "{:?}", report.composition);
        }
    }
}

/// A run starts a child only when the child's own check admits it, and that check compares words:
/// the caller's check says so before the run, and names the file to change.
#[test]
fn a_child_that_spells_its_own_path_another_way_is_refused_by_its_callers_check() {
    let report = composed(
        Some(&read_grant("./**")),
        Some(&read_grant("/srv/app/**")),
        &read_of("./data/v.json"),
    );
    let detail = refusal(&report);
    assert!(
        detail.contains(CHILD) && !detail.contains(PARENT),
        "{detail}"
    );
    assert!(
        detail.contains("`./data/v.json`") && detail.contains("as the task writes the path"),
        "{detail}"
    );
}

/// The run judges a path by the place it leads to, whichever way each file spells it. The check
/// refuses what the names alone settle, an absolute path under neither grant, and leaves the rest
/// to the run: a grant of another kind may name the same folder, which only the disk says.
#[test]
fn a_path_outside_the_project_is_judged_by_its_name_or_left_to_the_run() {
    let judged = |parent: &str, child: &str, path: &str| {
        composed(
            Some(&read_grant(parent)),
            Some(&read_grant(child)),
            &read_of(path),
        )
    };
    for (parent, child, path) in [
        ("/srv/data/**", "/srv/data/x.txt", "/srv/data/x.txt"),
        ("/srv/data/**", "/srv/data/x*", "/srv/data/x.txt"),
        ("/tmp/w/**", "/private/tmp/w/x", "/private/tmp/w/x"),
        ("/private/tmp/**", "/tmp/w/x", "/tmp/w/x"),
        ("../shared/**", "../shared/x.txt", "../shared/x.txt"),
        // The project may stand under the folder the parent names.
        ("/srv/app/**", "./data/x.txt", "./data/x.txt"),
        ("./data/**", "/srv/app/data/x.txt", "/srv/app/data/x.txt"),
        ("~/work/**", "/srv/x.txt", "/srv/x.txt"),
    ] {
        let report = judged(parent, child, path);
        assert!(
            report.composition.is_empty(),
            "{parent} and {child}: {:?}",
            report.composition
        );
    }
    for (parent, path) in [
        ("/srv/data/**", "/srv/other/x.txt"),
        ("/private/tmp/w/**", "/tmp/other/x"),
        ("../shared/**", "../other/x.txt"),
    ] {
        assert_eq!(refusal(&judged(parent, path, path)), parent_refusal(path));
    }
}

/// A variable the caller does not pass on is left out of a child's programs with no failure of
/// its own: the check says it, names the file to change, and refuses nothing.
#[test]
fn a_variable_the_parent_does_not_pass_is_said_and_never_refused() {
    let child = "{ exec: [echo], env: [DEMO_NAME, CI_JOB_ID] }";
    let hints = |parent: &str| {
        let report = composed(Some(parent), Some(child), ECHO);
        assert!(report.composition.is_empty(), "{:?}", report.composition);
        (report.hints.into_iter())
            .filter(|hint| hint.advice.contains("permits.env"))
            .map(|hint| (hint.kind.to_owned(), hint.task, hint.advice))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        hints("{ exec: [echo], env: [CI_JOB_ID] }"),
        vec![(
            "permits".to_owned(),
            "work".to_owned(),
            format!(
                "`{CHILD}` passes `DEMO_NAME` to its programs (`permits.env`), and a file above \
                 it does not: they start without it · to pass it, add `DEMO_NAME` to \
                 `permits.env` in `{PARENT}`"
            )
        )]
    );
    assert_eq!(
        hints("{ exec: [echo], env: [CI_JOB_ID, DEMO_NAME] }"),
        vec![]
    );
}

// ─── a child grant inside the parent's glob composes (spec 14 laws 3/4) ───

const SHELL: &str = "./references/preview-shell.html";

fn read_grant(glob: &str) -> String {
    format!("{{ tools: ['nika:read'], fs: {{ read: ['{glob}'] }} }}")
}

fn read_of(path: &str) -> String {
    format!("invoke: {{ tool: 'nika:read', args: {{ path: '{path}' }} }}")
}

/// Today's refusal when the parent does not admit a read the child grants.
fn parent_refusal(need: &str) -> String {
    format!(
        "child body needs fs read `{need}`; parent boundary in `{PARENT}` \
         (`permits:` declared) does not admit it; add the intended grant in \
         that file (spec 14 laws 3/4)"
    )
}

fn finding_codes(report: &CheckReport) -> Vec<Option<String>> {
    report.findings.iter().map(|f| f.code.clone()).collect()
}

/// The reported journey: the parent grants `./references/**` and the child
/// declares and reads exactly one file in it. That honest grant now checks
/// exactly as the workaround did (repeating the parent's glob in the child).
#[test]
fn a_literal_inside_the_parent_glob_composes_like_the_repeated_glob() {
    let parent = read_grant("./references/**");
    let honest = composed(Some(&parent), Some(&read_grant(SHELL)), &read_of(SHELL));
    let repeated = composed(Some(&parent), Some(&parent), &read_of(SHELL));
    assert!(honest.composition.is_empty(), "{:?}", honest.composition);
    assert!(
        repeated.composition.is_empty(),
        "{:?}",
        repeated.composition
    );
    assert_eq!(finding_codes(&honest), finding_codes(&repeated));
}

#[test]
fn a_literal_outside_the_parent_glob_keeps_todays_refusal() {
    let parent = read_grant("./references/**");
    let inside = composed(Some(&parent), Some(&read_grant(SHELL)), &read_of(SHELL));
    assert!(inside.composition.is_empty(), "{:?}", inside.composition);
    let outside = "./other/x.html";
    let report = composed(Some(&parent), Some(&read_grant(outside)), &read_of(outside));
    assert_eq!(refusal(&report), parent_refusal(outside));
}

/// A narrower child glob composes; a wider one (`./**`) is cut to the
/// parent's tree: a read inside it composes, a read outside it is refused.
#[test]
fn a_narrower_glob_composes_and_a_wider_child_glob_stays_capped() {
    let parent = read_grant("./references/**");
    let nested = composed(
        Some(&parent),
        Some(&read_grant("./references/html/**")),
        &read_of("./references/html/a.html"),
    );
    assert!(nested.composition.is_empty(), "{:?}", nested.composition);
    let wide = read_grant("./**");
    let within = composed(Some(&parent), Some(&wide), &read_of(SHELL));
    assert!(within.composition.is_empty(), "{:?}", within.composition);
    let outside = "./other/x.html";
    let report = composed(Some(&parent), Some(&wide), &read_of(outside));
    assert_eq!(refusal(&report), parent_refusal(outside));
}

/// Containment reads paths as the matcher does: the `./` spelling folds,
/// case does not, and a `..` that stays in the project folds too, as the run
/// that opens the file reads it.
#[test]
fn dot_spelling_case_and_climbs_follow_the_matcher() {
    let spelled = composed(
        Some(&read_grant("references/**")),
        Some(&read_grant(SHELL)),
        &read_of(SHELL),
    );
    assert!(spelled.composition.is_empty(), "{:?}", spelled.composition);
    let parent = read_grant("./references/**");
    let upper = "./References/x.html";
    let report = composed(Some(&parent), Some(&read_grant(upper)), &read_of(upper));
    assert_eq!(refusal(&report), parent_refusal(upper));
    let climbing = composed(
        Some(&parent),
        Some(&read_grant("./references/../references/x.html")),
        &read_of("./references/x.html"),
    );
    assert!(
        climbing.composition.is_empty(),
        "{:?}",
        climbing.composition
    );
}

#[test]
fn a_shell_body_still_needs_any_exec_even_if_the_program_list_contains_echo() {
    let shell = "exec: { shell: 'echo hello' }";
    for (parent, child, denied_path) in [
        ("{ exec: true }", ECHO_GRANT, CHILD),
        (ECHO_GRANT, "{ exec: true }", PARENT),
    ] {
        let report = composed(Some(parent), Some(child), shell);
        let detail = refusal(&report);
        assert!(detail.contains(denied_path), "{detail}");
        assert!(detail.contains("exec: true"), "{detail}");
        assert!(!detail.contains("child declares `exec: true`"), "{detail}");
    }
    assert!(
        composed(Some("{ exec: true }"), Some("{ exec: true }"), shell)
            .composition
            .is_empty()
    );
}

#[test]
fn every_concrete_axis_points_to_the_denying_child() {
    for (grant, action, effect, count) in [
        (ECHO_GRANT, ECHO, "exec program", 1),
        (
            "{ tools: ['nika:read'], fs: { read: ['./data/item.txt'] } }",
            "invoke: { tool: 'nika:read', args: { path: './data/item.txt' } }",
            "fs read",
            2,
        ),
        (
            "{ tools: ['nika:write'], fs: { write: ['./data/item.txt'] } }",
            "invoke: { tool: 'nika:write', args: { path: './data/item.txt', content: hello } }",
            "fs write",
            2,
        ),
        (
            "{ tools: ['nika:fetch'], net: { http: ['api.example.com'] } }",
            "invoke: { tool: 'nika:fetch', args: { url: 'https://api.example.com/item' } }",
            "net host",
            2,
        ),
    ] {
        let report = composed(Some(grant), Some("{}"), action);
        assert_eq!(
            report.composition.len(),
            count,
            "{effect}: {:?}",
            report.composition
        );
        assert!(report.composition.iter().any(|f| f.detail.contains(effect)));
        for finding in &report.composition {
            assert_eq!(finding.code, "NIKA-COMP-002");
            assert!(finding.detail.contains(CHILD), "{finding:?}");
            assert!(!finding.detail.contains(PARENT), "{finding:?}");
        }
        assert!(
            composed(Some(grant), Some(grant), action)
                .composition
                .is_empty()
        );
    }
}

#[test]
fn the_public_finding_retains_the_same_repair_and_source_anchor() {
    let report = composed(Some(ECHO_GRANT), Some("{}"), ECHO);
    let detail = refusal(&report);
    let public = report
        .findings
        .iter()
        .find(|f| f.code.as_deref() == Some("NIKA-COMP-002"))
        .expect("composition projected through the shared public door");
    assert!(public.message.contains(detail), "{public:?}");
    assert_eq!(public.span, Some(report.composition[0].span));
    assert_eq!(public.task.as_deref(), Some("work"));
}

// ── the composed boundary at every depth ────────────────────────────────────
//
// A root calls a middle file, which calls a leaf. The leaf is judged against
// everything above it, and the refusal sits on the root's own call.

const ROOT_DEEP: &str = "workflows/root.nika";
const MID_DEEP: &str = "workflows/mid.nika";
const LEAF_DEEP: &str = "workflows/deep/leaf.nika";

fn root_source(permits: &str) -> String {
    format!("nika: root\n{permits}tasks:\n  top:\n    invoke: {{ workflow: './mid.nika' }}\n")
}

/// Three levels: `root` calls `mid`, `mid` calls `leaf`, `leaf` acts.
fn depth(root: &str, mid: &str, leaf: &str, action: &str) -> CheckReport {
    let root_src = root_source(root);
    let mid_src = format!(
        "nika: mid\n{mid}tasks:\n  work:\n    invoke: {{ workflow: './deep/leaf.nika' }}\n"
    );
    let leaf_src = format!("nika: leaf\n{leaf}tasks:\n  work:\n    {action}\n");
    let workflow = parse(&root_src, FileId::new(0), ParseMode::Strict).expect("valid root");
    check_composed(&workflow, ROOT_DEEP, &mut |path| match path {
        MID_DEEP => Ok(mid_src.clone()),
        LEAF_DEEP => Ok(leaf_src.clone()),
        other => Err(format!("no fixture for {other}")),
    })
}

/// The one refusal of the leaf: it names the files composed above it, and it
/// points at the root's call, the only line the checked file has for it.
fn depth_refusal(root: &str, mid: &str, leaf: &str, action: &str) -> String {
    let report = depth(root, mid, leaf, action);
    assert_eq!(report.composition.len(), 1, "{:?}", report.composition);
    let finding = &report.composition[0];
    assert_eq!(finding.code, "NIKA-COMP-002");
    assert_eq!(
        (finding.task.as_str(), finding.target.as_str()),
        ("top", "./mid.nika")
    );
    let source = root_source(root);
    let at = source.get(finding.span.start as usize..);
    assert!(
        at.is_some_and(|at| at.starts_with("'./mid.nika'")),
        "{at:?}"
    );
    let detail = finding.detail.clone();
    assert!(
        detail.contains(&format!("along `{ROOT_DEEP} -> {MID_DEEP}`")),
        "{detail}"
    );
    detail
}

const WRITE: &str =
    "invoke:\n      tool: 'nika:write'\n      args: { path: './out/x.md', content: x }";

#[test]
fn a_leaf_is_judged_against_every_boundary_above_it() {
    for (family, root, mid, leaf, action) in [
        (
            "exec",
            "permits: { exec: [echo] }\n",
            "permits: { exec: [echo, cat] }\n",
            "permits: { exec: [echo, cat] }\n",
            "exec: { command: [cat, x] }",
        ),
        (
            "tools",
            "permits: { tools: ['nika:read'], fs: { write: ['./out/**'] } }\n",
            "permits: { tools: ['nika:read', 'nika:write'], fs: { write: ['./out/**'] } }\n",
            "permits: { tools: ['nika:write'], fs: { write: ['./out/**'] } }\n",
            WRITE,
        ),
        (
            "net",
            "permits: { tools: ['nika:fetch'], net: { http: ['a.example'] } }\n",
            "permits: { tools: ['nika:fetch'], net: { http: ['a.example', 'b.example'] } }\n",
            "permits: { tools: ['nika:fetch'], net: { http: ['a.example', 'b.example'] } }\n",
            "invoke:\n      tool: 'nika:fetch'\n      args: { url: 'https://b.example' }",
        ),
    ] {
        let detail = depth_refusal(root, mid, leaf, action);
        assert!(
            detail.contains("does not admit it; add the intended grant in each of those files"),
            "{family}: {detail}"
        );
    }
}

#[test]
fn an_absent_root_block_is_the_empty_boundary_at_every_depth() {
    let echo = "permits: { exec: [echo] }\n";
    for root in ["", "permits: {}\n"] {
        let detail = depth_refusal(root, echo, echo, "exec: { command: [echo, hi] }");
        assert!(detail.contains("exec program `echo`"), "{root:?}: {detail}");
    }
}

/// A middle file may hold more than the root for nothing: the leaf is judged on
/// what it does, and inside every boundary above it nothing is refused.
#[test]
fn a_leaf_inside_every_boundary_is_admitted() {
    let report = depth(
        "permits: { exec: [echo] }\n",
        "permits: { exec: [echo, cat] }\n",
        "permits: { exec: [echo] }\n",
        "exec: { command: [echo, hi] }",
    );
    assert!(report.composition.is_empty(), "{:?}", report.composition);
}

/// Two calls of one leaf are two calls: the second one's `args:` are judged too.
#[test]
fn every_call_below_the_root_is_judged_on_its_own_args() {
    let mid = "nika: mid\ntasks:\n  first:\n    invoke: { workflow: './deep/leaf.nika' }\n  second:\n    invoke: { workflow: './deep/leaf.nika', args: { nope: 1 } }\n";
    let leaf = "nika: leaf\ntasks:\n  work:\n    invoke: { tool: 'nika:uuid' }\n";
    let workflow = parse(&root_source(""), FileId::new(0), ParseMode::Strict).expect("valid root");
    let report = check_composed(&workflow, ROOT_DEEP, &mut |path| match path {
        MID_DEEP => Ok(mid.to_owned()),
        LEAF_DEEP => Ok(leaf.to_owned()),
        other => Err(format!("no fixture for {other}")),
    });
    let typed: Vec<&str> = (report.composition.iter())
        .filter(|finding| finding.code == "NIKA-COMP-004")
        .map(|finding| finding.detail.as_str())
        .collect();
    assert_eq!(typed.len(), 1, "{:?}", report.composition);
    assert!(typed[0].contains("nope"), "{typed:?}");
}

/// A file reached by a long route and by a short one is judged to the end of the short one,
/// whichever the root calls first: the long route stops at the nesting limit.
#[test]
fn a_shorter_route_judges_what_the_depth_limit_left_out() {
    // f1 -> f2 -> … -> f8 -> f9, and f9 alone needs `cat`, which no file above it grants.
    let file = |path: &str| {
        let number = path.strip_prefix("f").and_then(|p| p.strip_suffix(".nika"));
        match number.and_then(|n| n.parse::<usize>().ok()) {
            Some(9) => Ok("nika: f9\npermits: { exec: [echo, cat] }\ntasks:\n  leaf:\n    exec: { command: [cat, x] }\n".to_owned()),
            Some(n) => Ok(format!(
                "nika: f{n}\npermits: {{ exec: [echo] }}\ntasks:\n  next:\n    invoke: {{ workflow: './f{}.nika' }}\n",
                n + 1
            )),
            None => Err(format!("no fixture for {path}")),
        }
    };
    let refused_tasks = |calls: &[(&str, usize)]| {
        let tasks: Vec<String> = (calls.iter())
            .map(|(id, n)| format!("  {id}:\n    invoke: {{ workflow: './f{n}.nika' }}\n"))
            .collect();
        let root = format!(
            "nika: f0\npermits: {{ exec: [echo] }}\ntasks:\n{}",
            tasks.concat()
        );
        let workflow = parse(&root, FileId::new(0), ParseMode::Strict).expect("valid root");
        let report = check_composed(&workflow, "f0.nika", &mut |path| file(path));
        (report.composition.iter())
            .map(|finding| (finding.code.to_owned(), finding.task.clone()))
            .collect::<Vec<_>>()
    };
    let near = [("NIKA-COMP-002".to_owned(), "near".to_owned())];
    assert_eq!(refused_tasks(&[("far", 1)]), [], "past the nesting limit");
    assert_eq!(refused_tasks(&[("near", 7)]), near);
    assert_eq!(refused_tasks(&[("far", 1), ("near", 7)]), near);
    assert_eq!(refused_tasks(&[("near", 7), ("far", 1)]), near);
}
