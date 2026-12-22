// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use nika_schema::{FileId, ParseMode, parse};

use super::*;

/// What the one task of a file, written as `task`, can use of `permits` in a run with no folder.
fn used(permits: &str, task: &str) -> Option<Value> {
    used_in(Path::new(""), permits, task)
}

/// [`used`], in a run whose folder is `root`.
fn used_in(root: &Path, permits: &str, task: &str) -> Option<Value> {
    let text = format!("nika: t\npermits: {permits}\ntasks:\n  one:\n    {task}\n");
    let wf = parse(&text, FileId::new(0), ParseMode::Strict).expect("the file parses");
    let permits = wf.permits.as_ref().map(|permits| &permits.value);
    reach(&wf.tasks[0].value, permits, root)
}

const WRITE: &str =
    r#"invoke: { tool: "nika:write", args: { path: "./out/a.txt", content: "x" } }"#;

/// Neither the order of a list, nor a repeat, nor a grant the task cannot use is a change.
#[test]
fn a_task_uses_the_grants_that_may_admit_what_it_names() {
    let one = used(
        r#"{ fs: { write: ["./out/**"] }, tools: ["nika:write"] }"#,
        WRITE,
    );
    assert_eq!(
        one,
        Some(json!({ "tools": ["nika:write"], "write": ["./out/**"] }))
    );
    let other = r#"{ exec: ["git"], net: { http: ["x.test"] }, env: ["LANG"],
        fs: { read: ["./in/**"], write: ["./logs/**", "./out/**", "./out/**"] },
        tools: ["nika:read", "nika:write"] }"#;
    assert_eq!(used(other, WRITE), one);
    let wider = r#"{ fs: { write: ["./out/**", "./out/*"] }, tools: ["nika:write"] }"#;
    assert_ne!(used(wider, WRITE), one, "a second grant admits the path");
    let page = used(
        other,
        r#"invoke: { tool: "nika:fetch", args: { url: "https://x.test/a" } }"#,
    );
    assert_eq!(
        page,
        Some(json!({ "net": ["x.test"] })),
        "a fetch uses the hosts"
    );
}

/// A path the file does not fix, a home folder and, in a run with no folder, an absolute grant
/// may meet once the task runs: they stay named.
#[test]
fn a_grant_that_may_meet_the_path_stays_named() {
    let permits = r#"{ fs: { write: ["/srv/**", "./logs/**", "~/notes/**"] } }"#;
    let fixed = used(permits, WRITE).expect("two grants may meet it");
    assert_eq!(fixed["write"], json!(["/srv/**", "~/notes/**"]));
    let template =
        r#"invoke: { tool: "nika:write", args: { path: "${{ run.id }}.txt", content: "x" } }"#;
    let open = used(permits, template).expect("every grant may meet it");
    assert_eq!(open["write"], json!(["./logs/**", "/srv/**", "~/notes/**"]));
}

/// A relative path is named from the run's folder, so an absolute grant counts where it holds
/// that path, as written or through a link, and nowhere else.
#[cfg(unix)]
#[test]
fn an_absolute_grant_counts_where_it_holds_the_path() {
    let room = std::env::temp_dir().join(format!("nika-reach-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&room);
    for folder in ["run/out", "elsewhere"] {
        std::fs::create_dir_all(room.join(folder)).expect("a folder");
    }
    std::os::unix::fs::symlink(room.join("run"), room.join("link")).expect("a link");
    let permits = |folder: &str| {
        let grant = room.join(folder);
        format!(
            r#"{{ fs: {{ write: ["{}/**", "/srv/**"] }} }}"#,
            grant.display()
        )
    };
    let grants = |root: &str, folder: &str| {
        used_in(&room.join(root), &permits(folder), WRITE).map(|used| used["write"].clone())
    };
    let holds = |folder: &str| Some(json!([format!("{}/**", room.join(folder).display())]));
    assert_eq!(grants("run", "run/out"), holds("run/out"));
    assert_eq!(
        grants("run", "link/out"),
        holds("link/out"),
        "through a link"
    );
    assert_eq!(grants("link", "run/not/made/yet"), None);
    assert_eq!(grants("run", "elsewhere"), None);
    assert_eq!(
        grants("run", "run/ou"),
        None,
        "a folder whose name starts the same"
    );
    let _ = std::fs::remove_dir_all(&room);
}

/// A command uses the program it names, the files, the hosts and the environment it may reach;
/// a shell line, any program of the list.
#[test]
fn a_command_uses_its_program_and_what_it_may_reach() {
    let permits = r#"{ exec: ["ls", "git"], env: ["LANG"], tools: ["nika:write"],
        net: { http: ["b.test", "a.test"] }, fs: { read: ["./in/**"], write: ["./out/**"] } }"#;
    let argv = used(permits, r#"exec: { command: ["git", "push"] }"#);
    assert_eq!(
        argv,
        Some(json!({
            "exec": ["git"], "env": ["LANG"], "net": ["a.test", "b.test"],
            "read": ["./in/**"], "write": ["./out/**"],
        }))
    );
    let shell = used(permits, r#"exec: { shell: "git push" }"#).expect("it may run");
    assert_eq!(shell["exec"], json!(["git", "ls"]));
    let any = used("{ exec: true }", r#"exec: { command: ["git"] }"#);
    assert_eq!(any, Some(json!({ "exec": "any" })));
    assert_eq!(
        used("{ exec: false }", r#"exec: { command: ["git"] }"#),
        None
    );
}

/// An external tool and an agent choose what they do: every grant they may use is named, and a
/// model that only answers uses none.
#[test]
fn a_task_that_chooses_uses_every_grant() {
    let permits = r#"{ exec: ["git"], tools: ["nika:read", "mcp:mail/*"],
        fs: { read: ["./in/**"], write: ["./out/**"] } }"#;
    let mail = used(permits, r#"invoke: { tool: "mcp:mail/send", args: {} }"#);
    assert_eq!(
        mail,
        Some(json!({
            "tools": ["mcp:mail/*"], "read": ["./in/**"], "write": ["./out/**"],
        }))
    );
    let agent = used(permits, r#"agent: { prompt: "go", model: "mock/echo" }"#);
    assert_eq!(
        agent,
        Some(json!({
            "exec": ["git"], "tools": ["mcp:mail/*", "nika:read"],
            "read": ["./in/**"], "write": ["./out/**"],
        }))
    );
    let infer = used(
        permits,
        r#"infer: { prompt: "say it", model: "mock/echo" }"#,
    );
    assert_eq!(infer, None);
}
