// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The registry's `catalog` field and the rule of a remote server's catalog
//! binding (ADR-159), judged before any request.

use std::path::PathBuf;

use serde_json::json;

use nika_catalog::{McpServer, McpToolPrice};
use nika_check::McpPriceData;

use super::catalog_refusal;
use super::test_catalog::{VENDOR_REMOTE, lookup};
use crate::client::{
    McpServerConfig, SERVERS_PATH, ToolsListDyn, approve_server, load_server_configs,
};
use crate::pin::{McpToolDef, PINS_PATH, PinError};
use crate::remote::RemoteMcpClient;

fn tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nika-mcp-catalog-binding-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".nika")).expect("tmp dir");
    dir
}

/// A server that lists one tool, with no subprocess and no request.
struct Listing;

impl ToolsListDyn for Listing {
    fn tools_list(&self) -> Result<Vec<McpToolDef>, PinError> {
        Ok(vec![McpToolDef::new("search", "Search the web", json!({}))])
    }
}

/// A server a refused entry must never reach.
struct Unreached;

impl ToolsListDyn for Unreached {
    fn tools_list(&self) -> Result<Vec<McpToolDef>, PinError> {
        panic!("an entry refused before any request never reaches its server")
    }
}

/// The additive `catalog` field parses on a `command` entry and on a `url`
/// entry, as written; `null` is no binding. It is not identity: a bound entry
/// and the same entry unbound pin the same server.
#[test]
fn the_catalog_field_parses_on_either_entry_and_is_not_identity() {
    let dir = tmp("parse");
    std::fs::write(
        dir.join(SERVERS_PATH),
        r#"{"mcp_servers_format": 1, "servers": {
            "pg": {"command": "npx", "args": ["-y", "@mcp/pg"], "catalog": "postgres"},
            "search": {"url": "https://mcp.exa.ai/mcp", "connection": "api", "catalog": "exa"},
            "plain": {"command": "plain-srv", "catalog": null}
        }}"#,
    )
    .unwrap();
    let pg = McpServerConfig::stdio("pg", "npx", vec!["-y".to_owned(), "@mcp/pg".to_owned()]);
    let search = McpServerConfig::remote("search", "https://mcp.exa.ai/mcp").with_connection("api");
    let plain = McpServerConfig::stdio("plain", "plain-srv", Vec::new());
    assert_eq!(
        load_server_configs(&dir).unwrap(),
        vec![
            pg.clone().with_catalog("postgres"),
            plain,
            search.clone().with_catalog("exa"),
        ]
    );
    assert_eq!(
        pg.clone().with_catalog("postgres").identity(),
        pg.identity()
    );
    assert_eq!(
        search.clone().with_catalog("exa").identity(),
        search.identity()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `catalog` that is not a string refuses the registry whole
/// (NIKA-MCP-004), on either kind of entry: no server of it loads.
#[test]
fn a_catalog_that_is_not_a_string_refuses_the_registry() {
    let dir = tmp("not-a-string");
    for (value, kind) in [
        ("7", "integer `7`"),
        ("true", "boolean `true`"),
        (r#"["exa"]"#, "sequence"),
        (r#"{"id": "exa"}"#, "map"),
    ] {
        for entry in [
            format!(r#"{{"command": "x", "catalog": {value}}}"#),
            format!(r#"{{"url": "https://mcp.exa.ai/mcp", "catalog": {value}}}"#),
        ] {
            std::fs::write(
                dir.join(SERVERS_PATH),
                format!(r#"{{"mcp_servers_format": 1, "servers": {{"a": {entry}}}}}"#),
            )
            .unwrap();
            let err = load_server_configs(&dir).expect_err(&entry);
            assert_eq!(err.code(), Some("NIKA-MCP-004"), "{entry}: {err}");
            let PinError::Corrupt { why, .. } = &err else {
                panic!("{entry}: a corrupt registry, not another refusal: {err}");
            };
            let opening = format!(
                "not valid JSON for mcp_servers_format 1: invalid type: {kind}, expected a string"
            );
            assert!(why.starts_with(&opening), "{entry}: {why}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A binding resolves by id or alias, in any letter case; no binding, or an
/// id the catalog does not hold, resolves to no entry. A row that holds for
/// one remote URL of the entry prices a call to that URL, in any spelling of
/// its normal form, and to no other way the server is reached.
#[test]
fn a_binding_resolves_by_id_or_alias_and_a_remote_by_normal_form() {
    const AT_REMOTE: &[McpToolPrice] = &[McpToolPrice::priced(
        "vendor-search",
        "deep",
        9_000_000,
        "https://vendor.example/pricing",
        "2026-12-04",
    )
    .at_remote(VENDOR_REMOTE)];
    let data = McpPriceData::new(AT_REMOTE, lookup);
    let id_of = |catalog: Option<&str>| data.entry(catalog).map(|entry| entry.id);
    assert_eq!(id_of(Some("vendor-search")), Some("vendor-search"));
    assert_eq!(id_of(Some("VSearch")), Some("vendor-search"));
    assert_eq!(id_of(Some("local-tools")), Some("local-tools"));
    assert_eq!(id_of(Some("no-such-entry")), None);
    assert_eq!(id_of(None), None);
    let rate = |catalog: &str, url: Option<&str>| {
        data.row(Some(catalog), url, "deep")
            .map(|row| row.nano_usd_per_call)
    };
    assert_eq!(
        rate("vendor-search", Some("https://mcp.example.com/mcp")),
        Some(9_000_000)
    );
    assert_eq!(
        rate("VSEARCH", Some("HTTPS://MCP.EXAMPLE.COM:443/mcp")),
        Some(9_000_000)
    );
    assert_eq!(
        rate("vendor-search", Some("https://mcp.example.com/v2/mcp")),
        None
    );
    assert_eq!(rate("vendor-search", None), None, "no row for every way");
    assert_eq!(
        rate("local-tools", Some("https://mcp.example.com/mcp")),
        None
    );
}

/// No remote URL of the shipped catalog belongs to two of its entries in
/// normal form, judged by the comparison the run binds and prices by: a
/// server at a URL binds the one entry that names it, so no second entry, a
/// free one included, can price it. Each remote URL parses, or no server
/// could ever bind it.
#[test]
fn no_remote_url_of_the_shipped_catalog_is_two_entries() {
    let entries = nika_catalog::all_mcp_servers();
    let mut seen = Vec::new();
    for entry in entries {
        for remote in entry.remotes {
            let url = url::Url::parse(remote.url)
                .unwrap_or_else(|err| panic!("`{}` · {}: {err}", entry.id, remote.url));
            let remotes = |entry: &McpServer| -> Vec<&'static str> {
                entry.remotes.iter().map(|remote| remote.url).collect()
            };
            let bound: Vec<&str> = (entries.iter())
                .filter(|other| {
                    nika_schema::types::project::mcp_catalog_remote(&url, &remotes(other)).is_some()
                })
                .map(|other| other.id)
                .collect();
            assert_eq!(bound, [entry.id], "{} ({url})", remote.url);
            seen.push(url.to_string());
        }
    }
    assert!(
        seen.iter().any(|url| url == "https://mcp.exa.ai/mcp"),
        "the shipped catalog reaches `exa` remotely: {seen:?}"
    );
}

/// The rule of a remote binding: no binding, or an entry whose remote URLs
/// include the server's in normal form, prices it; an entry whose remote URLs
/// do not, an entry with none and an id the catalog does not hold are each
/// refused in their own words.
#[test]
fn a_remote_binding_is_refused_unless_its_entry_names_the_url() {
    let at = |url: &str| McpServerConfig::remote("hosted", url);
    let normal = url::Url::parse("https://mcp.example.com/mcp").unwrap();
    let elsewhere = url::Url::parse("https://mcp.example.com/v2/mcp").unwrap();
    let refusal = |id: Option<&str>, url: &url::Url| {
        let config = at(url.as_str());
        let config = match id {
            Some(id) => config.with_catalog(id),
            None => config,
        };
        catalog_refusal(&config, url, lookup)
    };
    assert_eq!(refusal(None, &elsewhere), None, "no binding, no rule");
    assert_eq!(refusal(Some("vendor-search"), &normal), None);
    assert_eq!(refusal(Some("VSEARCH"), &normal), None);
    assert_eq!(
        refusal(Some("vendor-search"), &elsewhere).as_deref(),
        Some(
            "it binds catalog entry `vendor-search` for its price, whose remote URLs \
             (https://MCP.Example.com:443/mcp) do not include its `url`"
        )
    );
    assert_eq!(
        refusal(Some("local-tools"), &normal).as_deref(),
        Some("it binds catalog entry `local-tools` for its price, which names no remote URL")
    );
    assert_eq!(
        refusal(Some("no-such-entry"), &normal).as_deref(),
        Some(
            "it binds catalog entry `no-such-entry` for its price, and the engine's catalog \
             holds no such entry"
        )
    );
}

/// Approval judges a remote entry's binding against the engine's catalog
/// before any request (NIKA-MCP-007), as the client for the project does:
/// nothing is asked and nothing is pinned. An entry bound to the catalog
/// entry whose remote URL it is, in any spelling, is approved, and its pin
/// identity is its URL alone. A server the engine starts may bind an id the
/// catalog does not hold: it is approved, and prices nothing.
#[test]
fn approval_refuses_a_remote_binding_that_cannot_price_the_server() {
    let dir = tmp("approve");
    let refused = |config: &McpServerConfig, why: &str| {
        let expected = PinError::Refused {
            server: "search".to_owned(),
            why: why.to_owned(),
        };
        let err = approve_server(config, &Unreached, &dir, 1).expect_err(why);
        assert_eq!(err.code(), Some("NIKA-MCP-007"));
        assert_eq!(err, expected);
        let err = RemoteMcpClient::for_project(config, &dir).err();
        assert_eq!(err, Some(expected));
    };
    refused(
        &McpServerConfig::remote("search", "https://mcp.exa.ai/v2/mcp").with_catalog("exa"),
        "it binds catalog entry `exa` for its price, whose remote URLs (https://mcp.exa.ai/mcp) \
         do not include its `url`",
    );
    refused(
        &McpServerConfig::remote("search", "https://mcp.exa.ai/mcp").with_catalog("no-such-entry"),
        "it binds catalog entry `no-such-entry` for its price, and the engine's catalog holds no \
         such entry",
    );
    assert!(!dir.join(PINS_PATH).exists(), "nothing was pinned");

    let bound = McpServerConfig::remote("search", "HTTPS://MCP.Exa.AI:443/mcp").with_catalog("exa");
    let report = approve_server(&bound, &Listing, &dir, 1).expect("a binding that prices it");
    assert_eq!(report.pins.len(), 1);
    let text = std::fs::read_to_string(dir.join(PINS_PATH)).unwrap();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        file["servers"]["search"]["identity"],
        json!({"url": "https://mcp.exa.ai/mcp"}),
        "the binding is not identity: {text}"
    );
    let local =
        McpServerConfig::stdio("local", "local-srv", Vec::new()).with_catalog("no-such-entry");
    let report = approve_server(&local, &Listing, &dir, 1).expect("a started server binds any id");
    assert_eq!(report.server, "local");
    let _ = std::fs::remove_dir_all(&dir);
}
