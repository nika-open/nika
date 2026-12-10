// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The world hash a record binds (spec 10, standing consent (b)), keyed so that no copy and no
//! trace holds a guessable digest of a short value.

use std::collections::BTreeMap;

use serde_json::Value;

/// The static members of a run's world a record binds, each named once: everything but the
/// inventory of the read reach, which [`world_hash`] combines with their digest.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct WorldParts {
    /// The execution snapshot's digest: the workflow, every child it calls, the skills it loads
    /// and the MCP pins, by their bytes.
    pub snapshot: String,
    /// The resolved value of each input, a default included, by name.
    pub inputs: BTreeMap<String, Value>,
    /// Each model the run may call, by name: the route it resolves to and the endpoint it
    /// reaches (an overridden base address included).
    pub models: BTreeMap<String, (String, String)>,
    /// The bytes of the project file, `None` when the project has none.
    pub project_file: Option<Vec<u8>>,
}

impl WorldParts {
    /// A world of `snapshot`, with no input, no model and no project file yet.
    #[must_use]
    pub fn new(snapshot: impl Into<String>) -> Self {
        Self {
            snapshot: snapshot.into(),
            ..Self::default()
        }
    }

    /// With the resolved value of input `name`.
    #[must_use]
    pub fn with_input(mut self, name: impl Into<String>, value: Value) -> Self {
        self.inputs.insert(name.into(), value);
        self
    }

    /// With `model`, the route it resolves to and the endpoint it reaches.
    #[must_use]
    pub fn with_model(
        mut self,
        model: impl Into<String>,
        route: impl Into<String>,
        endpoint: impl Into<String>,
    ) -> Self {
        self.models
            .insert(model.into(), (route.into(), endpoint.into()));
        self
    }

    /// With the bytes of the project file.
    #[must_use]
    pub fn with_project_file(mut self, bytes: Vec<u8>) -> Self {
        self.project_file = Some(bytes);
        self
    }

    /// The keyed digest of the static members: one keyed hash over their canonical listing,
    /// each field prefixed with its length, each input value keyed on its own first. A
    /// journal carries it, so that a grant can recombine it with an inventory that leaves the
    /// run's own writes out.
    #[must_use]
    pub fn static_digest(&self, key: &[u8; 32]) -> String {
        let mut listing = Listing::new("static-v1");
        listing.field("snapshot");
        listing.field(&self.snapshot);
        for (name, value) in &self.inputs {
            listing.field("input");
            listing.field(name);
            listing.field(&keyed(key, canonical(value).as_bytes()));
        }
        for (model, (route, endpoint)) in &self.models {
            listing.field("model");
            listing.field(model);
            listing.field(route);
            listing.field(endpoint);
        }
        let project = (self.project_file.as_deref())
            .map_or_else(|| "none".to_owned(), |bytes| keyed(key, bytes));
        listing.field("project");
        listing.field(&project);
        keyed(key, listing.text.as_bytes())
    }
}

/// The workflow a record names, by its path from `root`: `file` as the run was given it,
/// lexically, its parts joined by `/`, with no `.` part (an empty part or a trailing `/` adds
/// none). The door that journals a world and the door that looks a record up both call this
/// one function, so the two strings are the same bytes.
///
/// # Errors
///
/// `workflow_outside` when the path climbs (`..`), when an absolute path does not lie under
/// `root` as `root` is spelled (another spelling of the same folder included), or when nothing
/// is left; `workflow_name` when a part is not UTF-8.
pub fn workflow_path(
    root: &std::path::Path,
    file: &std::path::Path,
) -> Result<String, &'static str> {
    use std::path::Component;
    const OUTSIDE: &str = "workflow_outside";
    let tail = if file.is_absolute() {
        file.strip_prefix(root).map_err(|_| OUTSIDE)?
    } else {
        file
    };
    let mut parts = Vec::new();
    for part in tail.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => parts.push(name.to_str().ok_or("workflow_name")?),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(OUTSIDE);
            }
        }
    }
    if parts.is_empty() {
        return Err(OUTSIDE);
    }
    Ok(parts.join("/"))
}

/// A fresh standing key: 32 bytes from the system's random source.
///
/// # Errors
///
/// The random source cannot be read.
pub fn fresh_key() -> std::io::Result<[u8; 32]> {
    use std::io::Read as _;
    let mut key = [0_u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut key)?;
    Ok(key)
}

/// The keyed hash of `bytes` (hex).
#[must_use]
pub fn keyed(key: &[u8; 32], bytes: &[u8]) -> String {
    blake3::keyed_hash(key, bytes).to_hex().to_string()
}

/// The keyed hash of a 32-byte checksum, as 32 bytes: how an inventory is keyed
/// ([`nika_builtin::Inventory::keyed`]) before a journal or a record holds it.
#[must_use]
pub fn keyed_checksum(key: &[u8; 32], checksum: &[u8; 32]) -> [u8; 32] {
    *blake3::keyed_hash(key, checksum).as_bytes()
}

/// The world hash: the keyed combine of the static members' digest
/// ([`WorldParts::static_digest`]) and the digest of the keyed inventory of the read reach, the
/// run's own state files left out. Admission, grant and reuse all call this one function.
#[must_use]
pub fn world_hash(key: &[u8; 32], static_digest: &str, inventory_digest: &str) -> String {
    let mut listing = Listing::new("world-v2");
    listing.field("static");
    listing.field(static_digest);
    listing.field("inventory");
    listing.field(inventory_digest);
    keyed(key, listing.text.as_bytes())
}

/// The world hash a record binds: the static members and the keyed inventory, the files
/// `state` names left out. The grant and the run that reuses its record both hash through here.
#[must_use]
pub fn bound_world(
    key: &[u8; 32],
    static_digest: &str,
    keyed_inventory: &nika_builtin::Inventory,
    state: &[String],
) -> String {
    let inventory = keyed_inventory.without_state(state).digest();
    world_hash(key, static_digest, &inventory)
}

/// The keyed digest of the environment values a record that admits agents binds (spec 10,
/// standing consent (b)): each name, in the order given, with the keyed hash of its value's bytes,
/// or `absent`. An empty value is not an absent one. No value and no plain hash of one is kept.
#[must_use]
pub fn env_digest(key: &[u8; 32], values: &[(String, Option<Vec<u8>>)]) -> String {
    let mut listing = Listing::new("env-v1");
    for (name, value) in values {
        listing.field("env");
        listing.field(name);
        let held =
            (value.as_deref()).map_or_else(|| "absent".to_owned(), |bytes| keyed(key, bytes));
        listing.field(&held);
    }
    keyed(key, listing.text.as_bytes())
}

/// A listing of length-prefixed fields, opened by its version.
struct Listing {
    text: String,
}

impl Listing {
    fn new(version: &str) -> Self {
        let mut listing = Self {
            text: String::new(),
        };
        listing.field(version);
        listing
    }

    fn field(&mut self, text: &str) {
        use std::fmt::Write as _;
        let _ = write!(self.text, "{}:{text}", text.len());
    }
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
