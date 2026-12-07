// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The world hash a record binds (spec 10, standing consent (b)), keyed so that no copy and no
//! trace holds a guessable digest of a short value.

use std::collections::BTreeMap;

use serde_json::Value;

/// The parts of a run's world a record binds, each named once.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct WorldParts {
    /// The execution snapshot's digest: the workflow, every child it calls, the skills it loads
    /// and the MCP pins, by their bytes.
    pub snapshot: String,
    /// The resolved value of each input, a default included, by name.
    pub inputs: BTreeMap<String, Value>,
    /// Each task's resolved model and the endpoint it reaches, by task.
    pub models: BTreeMap<String, (String, String)>,
    /// The bytes of the project file, `None` when the project has none.
    pub project_file: Option<Vec<u8>>,
    /// The digest of the inventory of the read reach.
    pub inventory: String,
}

impl WorldParts {
    /// A world of `snapshot` and `inventory`, with no input, no model and no project file yet.
    #[must_use]
    pub fn new(snapshot: impl Into<String>, inventory: impl Into<String>) -> Self {
        Self {
            snapshot: snapshot.into(),
            inventory: inventory.into(),
            ..Self::default()
        }
    }

    /// With the resolved value of input `name`.
    #[must_use]
    pub fn with_input(mut self, name: impl Into<String>, value: Value) -> Self {
        self.inputs.insert(name.into(), value);
        self
    }

    /// With the model task `task` resolves to and the endpoint it reaches.
    #[must_use]
    pub fn with_model(
        mut self,
        task: impl Into<String>,
        model: impl Into<String>,
        endpoint: impl Into<String>,
    ) -> Self {
        self.models
            .insert(task.into(), (model.into(), endpoint.into()));
        self
    }

    /// With the bytes of the project file.
    #[must_use]
    pub fn with_project_file(mut self, bytes: Vec<u8>) -> Self {
        self.project_file = Some(bytes);
        self
    }
}

/// The keyed hash of `bytes` (hex).
#[must_use]
pub fn keyed(key: &[u8; 32], bytes: &[u8]) -> String {
    blake3::keyed_hash(key, bytes).to_hex().to_string()
}

/// The world hash: one keyed hash over the canonical listing of the parts, each field prefixed
/// with its length, each input value keyed on its own first.
#[must_use]
pub fn world_hash(key: &[u8; 32], parts: &WorldParts) -> String {
    let mut listing = String::new();
    let mut field = |text: &str| {
        use std::fmt::Write as _;
        let _ = write!(listing, "{}:{text}", text.len());
    };
    field("world-v1");
    field("snapshot");
    field(&parts.snapshot);
    for (name, value) in &parts.inputs {
        field("input");
        field(name);
        field(&keyed(key, canonical(value).as_bytes()));
    }
    for (task, (model, endpoint)) in &parts.models {
        field("model");
        field(task);
        field(model);
        field(endpoint);
    }
    let project = parts
        .project_file
        .as_deref()
        .map_or_else(|| "none".to_owned(), |bytes| keyed(key, bytes));
    field("project");
    field(&project);
    field("inventory");
    field(&parts.inventory);
    keyed(key, listing.as_bytes())
}

/// `value` written with every object's keys in order, so one value has one spelling.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{}:{}", Value::String(key.clone()), canonical(&map[key])))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}
