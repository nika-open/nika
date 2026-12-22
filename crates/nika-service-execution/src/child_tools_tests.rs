// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A child workflow runs inside its caller's `permits.tools`: a tool the caller denies is refused
//! at run, a pure builtin included, and a child that only computes needs no grant in either file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::Path;

use nika_fs::OwnedDir;
use nika_runtime::child::{ChildCall, ChildRunner};
use nika_schema::types::{FsPermits, Permits};
use serde_json::Value;

use super::ServiceExecutionDriver;

/// The driver of a project whose `root.nika` calls `./child.nika`, both as written.
fn driver(directory: &Path, root: &str, child: &str) -> ServiceExecutionDriver {
    std::fs::write(directory.join("root.nika"), root).unwrap();
    std::fs::write(directory.join("child.nika"), child).unwrap();
    std::fs::create_dir_all(directory.join("out")).unwrap();
    let project = OwnedDir::open(directory).unwrap();
    let service = nika_execution::ExecutionService::default();
    let admitted = service
        .admit_with_model_override(&project, Path::new("root.nika"), None)
        .unwrap();
    let session = service.begin(admitted);
    ServiceExecutionDriver::new(session.context(), directory).unwrap()
}

fn root(permits: &str) -> String {
    format!("nika: root\n{permits}tasks:\n  call:\n    invoke: {{ workflow: \"./child.nika\" }}\n")
}

const GRANTS: &str = "permits:\n  tools: [\"nika:*\"]\n  fs: { write: [\"./out/**\"] }\n";

fn child(permits: &str, tool: &str, args: &str) -> String {
    format!(
        "nika: child\n{permits}tasks:\n  t:\n    invoke: {{ tool: \"{tool}\", args: {{ {args} }} \
         }}\noutputs:\n  got: ${{{{ tasks.t.output }}}}\n"
    )
}

/// The child's run under a caller that grants `tools`: its output, or its failure.
async fn under(
    driver: &ServiceExecutionDriver,
    tools: &[&str],
) -> Result<Option<Value>, (String, String)> {
    let mut caller = Permits::new();
    caller.tools = Some(tools.iter().map(|line| (*line).to_owned()).collect());
    caller.fs = Some(FsPermits::new(Vec::new(), vec!["./out/**".to_owned()]));
    let call = ChildCall::new("./child.nika", BTreeMap::new(), 1).with_parent_permits(Some(caller));
    let ran = driver.run_child(call).await.expect("the child starts");
    match ran.failure {
        None => Ok(ran.outputs.get("got").cloned()),
        Some(failure) => Err(failure),
    }
}

#[tokio::test]
async fn a_child_never_runs_a_tool_its_caller_denies() {
    let disk = tempfile::tempdir().unwrap();
    let write = child(
        GRANTS,
        "nika:write",
        "path: \"./out/a.txt\", content: \"x\"",
    );
    let write = driver(disk.path(), &root(GRANTS), &write);
    let file = disk.path().join("out/a.txt");
    let (code, text) = under(&write, &["nika:*", "!nika:write"])
        .await
        .expect_err("refused");
    assert_eq!(code, "NIKA-SEC-004", "{text}");
    assert!(text.contains("`!nika:write`"), "{text}");
    assert!(!file.exists(), "nothing is written");
    under(&write, &["nika:*", "!nika:read"])
        .await
        .expect("granted by both");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
}

#[tokio::test]
async fn a_child_never_runs_a_pure_builtin_its_caller_denies() {
    for own in [GRANTS, "permits: {}\n", ""] {
        let disk = tempfile::tempdir().unwrap();
        let hash = driver(
            disk.path(),
            &root(own),
            &child(own, "nika:hash", "content: \"abc\""),
        );
        let refused = under(&hash, &["nika:*", "!nika:hash"]).await;
        let (code, text) = refused.expect_err("refused");
        assert_eq!(code, "NIKA-SEC-004", "{own}: {text}");
        assert!(text.contains("`!nika:hash`"), "{text}");
        under(&hash, &["!nika:read"])
            .await
            .expect("no line denies it");
    }
}
