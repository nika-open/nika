// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Helpers the pin submodules' tests share.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{McpToolDef, PinStore, ServerIdentity};

pub(super) fn def(name: &str, desc: &str, schema: Value) -> McpToolDef {
    McpToolDef::new(name, desc, schema)
}

pub(super) fn query_def() -> McpToolDef {
    def(
        "query",
        "Run a SQL query",
        json!({"type": "object", "properties": {"sql": {"type": "string"}}, "required": ["sql"]}),
    )
}

pub(super) fn store_in(dir: &Path) -> PinStore {
    PinStore::load(dir).expect("a missing lockfile loads as the clean first-run state")
}

pub(super) fn tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nika-mcp-pin-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

pub(super) fn srv() -> ServerIdentity {
    ServerIdentity {
        command: Some("srv".to_owned()),
        args: Vec::new(),
        url: None,
    }
}

pub(super) fn hosted() -> ServerIdentity {
    ServerIdentity {
        command: None,
        args: Vec::new(),
        url: Some("https://mcp.example.com/mcp".to_owned()),
    }
}

/// One remote tool `search` as listed, with `title` and `annotations`.
pub(super) fn listed_search(title: &str, annotations: &Value) -> Vec<McpToolDef> {
    let tools = json!([{
        "name": "search",
        "title": title,
        "description": "Find documents",
        "inputSchema": {"type": "object"},
        "outputSchema": {"type": "object", "properties": {"hits": {"type": "array"}}},
        "annotations": annotations,
    }]);
    McpToolDef::from_remote_list_value("hosted", &tools).expect("a remote listing parses")
}
