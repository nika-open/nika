// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A chart's `.vl.json` through the real dispatcher route: under `compile_to: vega_lite` the
//! file beside `out` is judged against the write grant before anything is written, as `out`
//! is, so a grant of the svg alone refuses the call and leaves nothing behind.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::TokioFs;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn};
use nika_kernel_mock::{MockClock, MockHttp};

use super::{BuiltinDispatcher, FsBoundary, NoWorkflow, NonInteractive, NullEmitter};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch() -> std::path::PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("nika-builtin-vega-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("out")).unwrap();
    root
}

/// A bar chart of three rows written to `out`, with its Vega-Lite file, under a scoped witness:
/// the result and each recorded `(gate, decision)`.
async fn chart(
    write: Vec<String>,
    out: &std::path::Path,
) -> (
    nika_kernel::runtime::tool_executor::ToolResult,
    Vec<(String, String)>,
) {
    let dispatcher = BuiltinDispatcher::new(
        Arc::new(TokioFs),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(FsBoundary::declared(vec![], write));
    let witness = Arc::new(nika_cap::PermitWitness::new());
    let call = ToolCall::new(
        "t",
        "nika:chart",
        serde_json::json!({
            "data": [
                { "step": "fetch", "ms": 141.0 },
                { "step": "jq", "ms": 6.0 },
                { "step": "infer", "ms": 2412.0 },
            ],
            "semantics": { "step": "category", "ms": "duration_ms" },
            "chart": { "type": "bar", "x": "step", "y": "ms" },
            "out": out.to_string_lossy(),
            "compile_to": "vega_lite",
        }),
    );
    let result = crate::witness::scope_attempt_witness(witness.clone(), dispatcher.execute(call))
        .await
        .expect("dispatches");
    let decisions = (witness.take().into_iter())
        .map(|d| (d.gate, d.decision.to_owned()))
        .collect();
    (result, decisions)
}

/// Each recorded decision as (whether its gate is the vega file, the decision).
fn vega_gates(decisions: &[(String, String)]) -> Vec<(bool, &str)> {
    (decisions.iter())
        .map(|(gate, decision)| (gate.ends_with("chart.vl.json"), decision.as_str()))
        .collect()
}

#[tokio::test]
async fn a_grant_of_the_svg_alone_refuses_the_vega_file_before_any_write() {
    let root = scratch();
    // A folder that does not exist yet: a refused call makes nothing, not even the folder.
    let out = root.join("fresh/chart.svg");
    let (result, decisions) = chart(vec![out.to_string_lossy().into_owned()], &out).await;
    assert!(
        result.is_error,
        "the .vl.json lies outside the grant: {result:?}"
    );
    assert!(
        result.content.starts_with("NIKA-SEC-004"),
        "{}",
        result.content
    );
    assert!(
        result.content.contains("chart.vl.json"),
        "the refusal names the vega file, not the svg: {}",
        result.content
    );
    assert!(
        !root.join("fresh").exists(),
        "nothing was made, not the folder"
    );
    assert_eq!(
        vega_gates(&decisions),
        [(false, "allow"), (true, "deny")],
        "the svg allowed, the vega file refused, both recorded: {decisions:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_grant_of_the_folder_writes_both_files() {
    let root = scratch();
    let out = root.join("out/chart.svg");
    let vega = root.join("out/chart.vl.json");
    let grant = format!("{}/out/**", root.display());
    let (result, decisions) = chart(vec![grant], &out).await;
    assert!(!result.is_error, "{}", result.content);
    assert_eq!(
        vega_gates(&decisions),
        [(false, "allow"), (true, "allow")],
        "both writes recorded as allowed: {decisions:?}"
    );
    let outputs = result.structured.expect("the chart's outputs");
    assert_eq!(outputs["path"], out.to_string_lossy().as_ref());
    assert_eq!(
        outputs["vega_lite"]["path"],
        vega.to_string_lossy().as_ref()
    );
    let bytes = std::fs::read(&vega).expect("the vega file landed");
    assert_eq!(
        outputs["vega_lite"]["sha256"],
        nika_chart::det_hash::sha256_hex(&bytes),
        "the receipt hashes the bytes on disk"
    );
    assert!(out.exists(), "the svg landed");
    let _ = std::fs::remove_dir_all(&root);
}
