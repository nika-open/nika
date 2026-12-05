// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A host whose nika plugin already serves the oracle. Claude Code and
//! Codex start the MCP server a plugin declares with no line in the file
//! `wire` writes: read alone, that file says the host is not wired, and
//! writing it declares the same server a second time. So before a host is
//! planned, its plugin is looked for where the host records it.
//!
//! The reading is narrow on purpose. It answers yes only when the host's
//! own file holds no `nika` entry at all, the host records the plugin as
//! enabled, and the installed copy declares a `nika` server that runs
//! `nika mcp`. Whatever it cannot read is a no, and a no is the plan
//! `wire` has always made.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::{NIKA_MCP_ARGS, WireTarget, json_argv, read_json};

/// The kit as a host records it: the plugin, at its marketplace.
const PLUGIN: &str = "nika@nika";

/// The file where the installed nika plugin declares the oracle for
/// `target`, when the plugin is what serves it: `host`, the file `wire`
/// would write, holds no `nika` entry, and the host's own records say
/// the plugin is installed and enabled. `None` for every other host, and
/// for these two whenever one of those facts cannot be read.
pub(crate) fn serves(
    target: WireTarget,
    host: &Path,
    home: Option<&Path>,
    dir: &Path,
) -> Option<PathBuf> {
    let home = home?;
    let declared = match target {
        WireTarget::Claude => claude(host, home, dir)?,
        WireTarget::Codex => codex(host, home)?,
        _ => return None,
    };
    declares_oracle(&declared).then_some(declared)
}

/// The line of a host its plugin serves, as `detected` reports it.
pub(super) fn current(target: WireTarget, declared: &Path) -> String {
    format!(
        "{}: served by the nika plugin ({})",
        target.id(),
        declared.display()
    )
}

/// What a wiring by name adds to its verdict when the plugin already
/// serves the host: the person asked for the entry and gets it, told
/// that it is a second declaration.
pub(super) fn hint(declared: &Path) -> String {
    format!(
        "the nika plugin already serves this server ({})",
        declared.display()
    )
}

/// Claude Code. `~/.claude.json` holds no `nika` server, `enabledPlugins`
/// turns the plugin on where this project reads it, and
/// `installed_plugins.json` records an install for the user inside
/// `~/.claude/plugins`. A `mcpServers` that is not an object is the
/// writer's to refuse, so it is no answer here.
fn claude(host: &Path, home: &Path, dir: &Path) -> Option<PathBuf> {
    let root = read_json(host).ok()?;
    match root.as_object()?.get("mcpServers") {
        None => {}
        Some(Value::Object(servers)) if !servers.contains_key("nika") => {}
        Some(_) => return None,
    }
    if !claude_enables(home, dir) {
        return None;
    }
    let plugins = home.join(".claude").join("plugins");
    let registry = read_json(&plugins.join("installed_plugins.json")).ok()?;
    registry
        .get("plugins")?
        .get(PLUGIN)?
        .as_array()?
        .iter()
        .filter(|entry| entry.get("scope").and_then(Value::as_str) == Some("user"))
        .filter_map(|entry| entry.get("installPath")?.as_str())
        .map(PathBuf::from)
        .find(|install| inside(&plugins, install))
        .map(|install| install.join(".mcp.json"))
}

/// Whether Claude Code's settings turn the plugin on for this project.
/// `enabledPlugins` merges key by key and the highest file that names the
/// plugin decides: the project's local settings, then the project's, then
/// the user's. A file that is there and does not read as JSON, or names
/// the plugin with anything but a boolean, could say either, so the
/// answer is no. A managed policy and a `--settings` flag sit above
/// these three and are not read: this says what the three files say.
fn claude_enables(home: &Path, dir: &Path) -> bool {
    let sources = [
        dir.join(".claude").join("settings.local.json"),
        dir.join(".claude").join("settings.json"),
        home.join(".claude").join("settings.json"),
    ];
    for source in sources {
        if !source.exists() {
            continue;
        }
        let Ok(settings) = read_json(&source) else {
            return false;
        };
        match settings
            .get("enabledPlugins")
            .and_then(|plugins| plugins.get(PLUGIN))
        {
            None => {}
            Some(Value::Bool(on)) => return *on,
            Some(_) => return false,
        }
    }
    false
}

/// Whether `install` is a path under `plugins` with no step back out. The
/// registry is a file like any other: a path it names is read only while
/// it stays in the folder the host keeps its plugins in.
fn inside(plugins: &Path, install: &Path) -> bool {
    install.starts_with(plugins)
        && !install
            .components()
            .any(|step| matches!(step, Component::ParentDir))
}

/// Codex. One file says both halves: `~/.codex/config.toml` holds no
/// `[mcp_servers.nika]` table, and its `[plugins."nika@nika"]` table says
/// `enabled = true` in so many words (a table that leaves it out inherits
/// a default this does not guess). The installed copy is the highest
/// version in the plugin cache, the one the next session loads. A project
/// layer or a profile can still turn the plugin off for one session: this
/// says what the user's file says.
fn codex(host: &Path, home: &Path) -> Option<PathBuf> {
    let body = crate::detect::read_config(host).ok()?;
    let doc: toml_edit::DocumentMut = body.parse().ok()?;
    match doc.get("mcp_servers") {
        None => {}
        Some(servers) if servers.is_table_like() && servers.get("nika").is_none() => {}
        Some(_) => return None,
    }
    if !doc.get("plugins")?.get(PLUGIN)?.get("enabled")?.as_bool()? {
        return None;
    }
    let cache = home
        .join(".codex")
        .join("plugins")
        .join("cache")
        .join("nika")
        .join("nika");
    let version = crate::probe::codex_cache_version(&cache)?;
    Some(cache.join(version).join(".mcp.json"))
}

/// Whether the kit at `declared` declares the server `wire` would write:
/// a `nika` entry under `mcpServers` whose command is a non-empty string
/// and whose args are exactly ours, the rule [`super::judged`] holds an
/// entry of the host's own file to.
fn declares_oracle(declared: &Path) -> bool {
    read_json(declared)
        .ok()
        .and_then(|root| json_argv(&root, "mcpServers"))
        .is_some_and(|(command, args)| !command.is_empty() && args == NIKA_MCP_ARGS)
}

/// An active nika plugin, planted in a throwaway home the way each host
/// records one: the fixture the `wire` and `probe` tests share.
#[cfg(test)]
pub(crate) mod planted {
    use std::path::{Path, PathBuf};

    /// The declaration the kit of this repository ships, byte for byte.
    pub(crate) fn kit_declaration() -> String {
        let kit = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.agents/plugins/nika/.mcp.json"
        );
        std::fs::read_to_string(kit).expect("the kit declares its MCP server")
    }

    pub(crate) fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, body).expect("write");
    }

    /// Claude Code with the plugin installed for the user and enabled in
    /// the user's settings. Returns the file that declares the oracle.
    pub(crate) fn claude(home: &Path) -> PathBuf {
        let install = home
            .join(".claude")
            .join("plugins")
            .join("cache")
            .join("nika")
            .join("nika")
            .join("0.126.1");
        let declared = install.join(".mcp.json");
        write(&declared, &kit_declaration());
        let registry = serde_json::json!({
            "version": 2,
            "plugins": {"nika@nika": [{
                "scope": "user",
                "installPath": install.display().to_string(),
                "version": "0.126.1",
            }]},
        });
        write(
            &home
                .join(".claude")
                .join("plugins")
                .join("installed_plugins.json"),
            &registry.to_string(),
        );
        write(
            &home.join(".claude").join("settings.json"),
            r#"{"enabledPlugins": {"nika@nika": true, "other@market": false}}"#,
        );
        declared
    }

    /// The Codex plugin cache with one version of the kit. Returns the
    /// file that declares the oracle; the `[plugins]` table is the
    /// caller's, in the config it seeds.
    pub(crate) fn codex_cache(home: &Path, version: &str) -> PathBuf {
        let declared = home
            .join(".codex")
            .join("plugins")
            .join("cache")
            .join("nika")
            .join("nika")
            .join(version)
            .join(".mcp.json");
        write(&declared, &kit_declaration());
        declared
    }

    /// A Codex config that enables the plugin and holds no server table.
    pub(crate) const CODEX_ENABLED: &str =
        "model = \"gpt\"\n\n[plugins.\"nika@nika\"]\nenabled = true\n";
}
