// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `connections:` — the declaration's shape laws and the four-step path resolution (ADR-157).

use super::{
    Connection, ConnectionBinding, ConnectionCredential, ConnectionPathError, EchoPolicy,
    McpEntryFields, McpEntryKind, Presentation, ProjectErrorKind, is_kept_header, is_mcp_server_id,
    is_mcp_transport_header, mcp_binding_refusal, mcp_catalog_refusal, mcp_catalog_remote,
    mcp_entry_kind, mcp_entry_url, parse,
};

const FULL: &str = r#"
nika: research
connections:
  api:
    base_url: "https://API.Example.com:443/v1"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }
    mcp: { header: "Authorization", scheme: "Bearer" }
    headers: { X-Org: "my-team" }
  public-api:
    base_url: "https://public.example.com"
    credential: { source: file, path: "keys/public" }
    http: { header: "X-Api-Token" }
    reads_private: false
    on_echo: fail
"#;

fn connection(text: &str, name: &str) -> Connection {
    parse(text)
        .expect("the project parses")
        .connection(name)
        .expect("the connection is declared")
        .clone()
}

fn api() -> Connection {
    connection(FULL, "api")
}

/// Refuse `entry` (the body of one connection named `x`) and return the refusal's kind and text.
fn refused(entry: &str) -> (ProjectErrorKind, String) {
    let text = format!("nika: p\nconnections:\n  x:\n{entry}");
    let err = parse(&text).expect_err("the connection is refused");
    (err.kind(), err.to_string())
}

const BASE: &str =
    "    base_url: \"https://api.example.com\"\n    credential: { source: env, key: T }\n";

#[test]
fn a_full_declaration_reads_every_key_and_its_defaults() {
    let api = api();
    assert_eq!(api.base_url.as_str(), "https://api.example.com/v1");
    assert_eq!(api.origin(), "https://api.example.com");
    assert_eq!(
        api.credential,
        ConnectionCredential::Env {
            key: "API_TOKEN".to_owned()
        }
    );
    assert_eq!(api.credential.describe(), "env API_TOKEN");
    assert_eq!(
        api.http.as_ref().map(|p| p.header.as_str()),
        Some("X-Api-Token")
    );
    let mcp = api.mcp.as_ref().expect("the mcp presentation");
    assert_eq!(
        Connection::header_value(mcp, "tok"),
        "Bearer tok",
        "a scheme prefixes the value"
    );
    assert_eq!(
        Connection::header_value(api.http.as_ref().expect("http"), "tok"),
        "tok"
    );
    assert_eq!(
        api.headers.get("X-Org").map(String::as_str),
        Some("my-team")
    );
    assert!(api.reads_private, "a connection is private data by default");
    assert_eq!(api.on_echo, EchoPolicy::Mask);

    let public = connection(FULL, "public-api");
    assert_eq!(
        public.credential,
        ConnectionCredential::File {
            path: "keys/public".to_owned()
        }
    );
    assert!(!public.reads_private);
    assert_eq!(public.on_echo, EchoPolicy::Fail);
    assert_eq!(public.on_echo.as_str(), "fail");
}

#[test]
fn a_project_without_connections_declares_none() {
    let project = parse("nika: p\nceiling: 0.5\n").expect("parses");
    assert!(project.connections().is_empty());
    assert!(project.connection("api").is_none());
}

#[test]
fn a_base_url_is_a_literal_https_url_with_a_host_and_nothing_else() {
    for (base_url, why) in [
        ("http://api.example.com", "only sent over https"),
        ("https://user:pw@api.example.com", "a user or a password"),
        ("https://api.example.com/v1?key=1", "a query or a fragment"),
        ("https://api.example.com/v1#top", "a query or a fragment"),
        ("https://${{ inputs.host }}/v1", "never a template"),
        ("not a url", "not a URL"),
    ] {
        let entry = format!(
            "    base_url: \"{base_url}\"\n    credential: {{ source: env, key: T }}\n    http: {{ header: X-T }}\n"
        );
        let (kind, text) = refused(&entry);
        assert_eq!(kind, ProjectErrorKind::BadValue, "{base_url}");
        assert!(text.contains(why), "{base_url}: {text}");
    }
}

#[test]
fn the_required_keys_are_named_when_absent() {
    let (_, text) = refused("    credential: { source: env, key: T }\n    http: { header: X-T }\n");
    assert!(text.contains("no `base_url:`"), "{text}");
    let (_, text) =
        refused("    base_url: \"https://api.example.com\"\n    http: { header: X-T }\n");
    assert!(text.contains("no `credential:`"), "{text}");
    let (_, text) = refused(BASE);
    assert!(text.contains("presents its credential nowhere"), "{text}");
}

#[test]
fn a_credential_is_a_store_and_vault_waits() {
    for (credential, why) in [
        ("{ source: vault, key: T }", "does not resolve yet"),
        ("{ source: env }", "`source: env` takes `key:`"),
        ("{ source: env, path: f }", "`source: env` takes `key:`"),
        ("{ source: file, key: T }", "`source: env` takes `key:`"),
        ("{ source: env, key: \"\" }", "`source: env` takes `key:`"),
    ] {
        let entry = format!(
            "    base_url: \"https://api.example.com\"\n    credential: {credential}\n    http: {{ header: X-T }}\n"
        );
        let (kind, text) = refused(&entry);
        assert_eq!(kind, ProjectErrorKind::BadValue, "{credential}");
        assert!(text.contains(why), "{credential}: {text}");
    }
    let (kind, _) = refused(
        "    base_url: \"https://api.example.com\"\n    credential: { source: env, key: T, value: x }\n    http: { header: X-T }\n",
    );
    assert_eq!(
        kind,
        ProjectErrorKind::UnknownKey,
        "a credential never holds a value"
    );
}

#[test]
fn literal_headers_stay_away_from_the_credential_and_the_kept_headers() {
    for (headers, why) in [
        ("{ x-t: \"guess\" }", "the header the credential rides"),
        (
            "{ Host: \"elsewhere.example.net\" }",
            "not a header a connection may set",
        ),
        (
            "{ X-Forwarded-For: \"10.0.0.1\" }",
            "not a header a connection may set",
        ),
        (
            "{ Transfer-Encoding: \"chunked\" }",
            "not a header a connection may set",
        ),
        ("{ X-Org: \"${{ secrets.org }}\" }", "is a template"),
    ] {
        let entry = format!("{BASE}    http: {{ header: X-T }}\n    headers: {headers}\n");
        let (kind, text) = refused(&entry);
        assert_eq!(kind, ProjectErrorKind::BadValue, "{headers}");
        assert!(text.contains(why), "{headers}: {text}");
    }
    let (_, text) = refused(&format!("{BASE}    http: {{ header: Host }}\n"));
    assert!(text.contains("a header the transport keeps"), "{text}");
    let (_, text) = refused(&format!(
        "{BASE}    http: {{ header: X-T, scheme: \"Two words\" }}\n"
    ));
    assert!(text.contains("must be one word"), "{text}");
    assert!(is_kept_header("X-FORWARDED-HOST"));
    assert!(is_kept_header("keep-alive"));
    assert!(!is_kept_header("X-Api-Token"));
}

#[test]
fn the_operator_keys_keep_their_shape() {
    let (_, text) = refused(&format!(
        "{BASE}    http: {{ header: X-T }}\n    reads_private: \"false\"\n"
    ));
    assert!(text.contains("must be a bool"), "{text}");
    let (_, text) = refused(&format!(
        "{BASE}    http: {{ header: X-T }}\n    on_echo: ignore\n"
    ));
    assert!(text.contains("the closed set is mask · fail"), "{text}");
    let (kind, _) = refused(&format!(
        "{BASE}    http: {{ header: X-T }}\n    retries: 3\n"
    ));
    assert_eq!(kind, ProjectErrorKind::UnknownKey);
    let err = parse("nika: p\nconnections:\n  Api:\n    base_url: \"https://a.example.com\"\n")
        .expect_err("a connection name is kebab-case");
    assert!(err.to_string().contains("kebab-case"), "{err}");
}

#[test]
fn a_path_resolves_under_the_base_url_in_four_steps() {
    let api = api();
    let resolved = |path: &str| api.resolve(path).map(|url| url.to_string());
    assert_eq!(
        resolved("/search?q=nika").as_deref(),
        Ok("https://api.example.com/v1/search?q=nika")
    );
    assert_eq!(resolved("/").as_deref(), Ok("https://api.example.com/v1/"));
    // `..%2f` is not a dot segment for the WHATWG parser: it stays a name under the base.
    assert_eq!(
        resolved("/..%2fadmin").as_deref(),
        Ok("https://api.example.com/v1/..%2fadmin")
    );
    assert_eq!(resolved("search"), Err(ConnectionPathError::NotAbsolute));
    assert_eq!(
        resolved("/../admin"),
        Err(ConnectionPathError::LeavesBasePath)
    );
    assert_eq!(
        resolved("/%2e%2e/admin"),
        Err(ConnectionPathError::LeavesBasePath),
        "the parser reads %2e as a dot"
    );
    assert_eq!(
        resolved("/../v10/search"),
        Err(ConnectionPathError::LeavesBasePath),
        "/v10 starts with the string /v1 but is not under it"
    );
    let root = connection(FULL, "public-api");
    assert_eq!(
        root.resolve("/../x").map(|url| url.to_string()).as_deref(),
        Ok("https://public.example.com/x"),
        "a base without a path keeps every path of its origin"
    );
}

#[test]
fn a_trailing_slash_on_the_base_url_changes_nothing() {
    let slashed = connection(
        "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com/v1/\"\n    credential: { source: env, key: T }\n    http: { header: X-T }\n",
        "api",
    );
    assert_eq!(
        slashed
            .resolve("/search")
            .map(|url| url.to_string())
            .as_deref(),
        Ok("https://api.example.com/v1/search")
    );
    assert_eq!(
        slashed.resolve("/../v10"),
        Err(ConnectionPathError::LeavesBasePath)
    );
    let _: Option<&Presentation> = slashed.http.as_ref();
}

/// The schema's connection block and the parser close the same key sets.
#[test]
fn the_project_schema_mirrors_the_connection_keys() {
    let schema: serde_json::Value =
        serde_json::from_str(super::PROJECT_SCHEMA_JSON).expect("the schema is JSON");
    let keys = |node: &serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = node["properties"]
            .as_object()
            .expect("an object schema")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    let sorted = |set: &[&str]| -> Vec<String> {
        let mut keys: Vec<String> = set.iter().map(|k| (*k).to_owned()).collect();
        keys.sort();
        keys
    };
    let connection = &schema["properties"]["connections"]["additionalProperties"];
    assert_eq!(
        keys(connection),
        sorted(super::connections::CONNECTION_KEYS)
    );
    assert_eq!(
        keys(&connection["properties"]["credential"]),
        sorted(super::connections::CREDENTIAL_KEYS)
    );
    for transport in ["http", "mcp"] {
        assert_eq!(
            keys(&connection["properties"][transport]),
            sorted(super::connections::PRESENTATION_KEYS)
        );
    }
    assert_eq!(
        connection["additionalProperties"], false,
        "the grammar is closed"
    );
}

/// A connection calls a remote API: an IP-literal or `localhost` base passes no run (the network
/// floor refuses those hosts), so the project's check refuses it first (NIKA-PARSE-029).
#[test]
fn an_ip_literal_or_localhost_base_is_refused() {
    for base_url in [
        "https://127.0.0.1/v1",
        "https://10.0.0.8",
        "https://[::1]:8443/v1",
        "https://localhost/v1",
        "https://LOCALHOST.",
        "https://api.localhost/v1",
    ] {
        let entry = format!(
            "    base_url: \"{base_url}\"\n    credential: {{ source: env, key: T }}\n    http: {{ header: X-T }}\n"
        );
        let (kind, text) = refused(&entry);
        assert_eq!(kind, ProjectErrorKind::BadValue, "{base_url}");
        assert!(text.contains("domain name"), "{base_url}: {text}");
    }
}

/// A `file` credential stays inside the project: a path that is absolute or climbs out with `..`
/// is refused when the project file is read (NIKA-PARSE-029).
#[test]
fn a_file_credential_path_stays_under_the_project_directory() {
    for path in [
        "/etc/api-key",
        "../keys/api",
        "keys/../../api",
        "~/keys/api",
    ] {
        let entry = format!(
            "    base_url: \"https://api.example.com\"\n    credential: {{ source: file, path: \"{path}\" }}\n    http: {{ header: X-T }}\n"
        );
        let (kind, text) = refused(&entry);
        assert_eq!(kind, ProjectErrorKind::BadValue, "{path}");
        assert!(text.contains("project directory"), "{path}: {text}");
    }
    let fine = "    base_url: \"https://api.example.com\"\n    credential: { source: file, path: \"keys/./api\" }\n    http: { header: X-T }\n";
    assert!(parse(&format!("nika: p\nconnections:\n  x:\n{fine}")).is_ok());
}

/// The kept list reads names in any case and with `_` for `-`, and holds the client-address
/// headers a proxy trusts.
#[test]
fn the_kept_headers_include_the_client_address_ones_in_any_spelling() {
    for name in [
        "X-Real-IP",
        "x_real_ip",
        "True-Client-IP",
        "X-Forwarded",
        "X_Forwarded_For",
    ] {
        assert!(is_kept_header(name), "{name}");
    }
    assert!(!is_kept_header("X-Request-Id"));
}

/// A credential file that is a link out of the project directory is refused when the project
/// file is found; one that stays inside is admitted.
#[cfg(unix)]
#[test]
fn a_credential_file_linked_out_of_the_project_is_refused_when_found() {
    let root = std::env::temp_dir().join(format!("nika-conn-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (project, outside) = (root.join("project"), root.join("outside"));
    std::fs::create_dir_all(project.join("keys")).expect("dirs");
    std::fs::create_dir_all(&outside).expect("dirs");
    std::fs::write(outside.join("api"), "operator-key").expect("key");
    std::fs::write(project.join("keys/inside"), "operator-key").expect("key");
    std::os::unix::fs::symlink(outside.join("api"), project.join("keys/api")).expect("link");
    let yaml = |path: &str| {
        format!(
            "nika: p\nconnections:\n  x:\n    base_url: \"https://api.example.com\"\n    credential: {{ source: file, path: \"{path}\" }}\n    http: {{ header: X-T }}\n"
        )
    };
    std::fs::write(project.join("nika.yaml"), yaml("keys/api")).expect("project");
    let err = crate::project::discover_for_folder(&project).expect_err("the link leads out");
    assert_eq!(err.kind(), ProjectErrorKind::BadValue);
    assert!(
        err.to_string().contains("leads out of the project"),
        "{err}"
    );
    std::fs::write(project.join("nika.yaml"), yaml("keys/inside")).expect("project");
    assert!(crate::project::discover_for_folder(&project).is_ok());
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// The entry rules of a connection bound to a remote MCP server (ADR-158 §1), each refusal with
/// its own words: no `mcp` presentation, a header the MCP transport sets, another origin. A
/// connection that keeps all three authenticates the server, whatever the URL's path.
#[test]
fn a_connection_authenticates_an_mcp_server_only_at_its_own_origin() {
    let url = |text: &str| url::Url::parse(text).expect("a URL");
    let at = url("https://api.example.com/mcp");
    assert_eq!(mcp_binding_refusal("api", &api(), &at), None);
    assert_eq!(
        mcp_binding_refusal("api", &api(), &url("https://API.example.com:443/other/mcp")),
        None,
        "the origin after normalisation, any path"
    );
    assert_eq!(
        mcp_binding_refusal("api", &api(), &url("https://mcp.example.com/mcp")).as_deref(),
        Some(
            "its origin https://mcp.example.com is not the origin https://api.example.com of \
             connection `api`"
        )
    );
    assert_eq!(
        mcp_binding_refusal("public-api", &connection(FULL, "public-api"), &at).as_deref(),
        Some(
            "connection `public-api` declares no `mcp` presentation (`mcp: { header: …, scheme: \
             … }`), so it cannot authenticate an MCP server"
        )
    );
    let accept = connection(
        "nika: p\nconnections:\n  x:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: K }\n    mcp: { header: Authorization }\n    headers: { Accept: \"text/plain\" }\n",
        "x",
    );
    assert_eq!(
        mcp_binding_refusal("x", &accept, &at).as_deref(),
        Some(
            "connection `x` sets `Accept` in its `headers:`, a header the MCP transport sets itself"
        )
    );
}

/// The headers the MCP transport sets are matched in any case, `_` read as `-`; any other
/// header is the connection's to set.
#[test]
fn the_mcp_transport_headers_match_in_any_spelling() {
    for name in [
        "Mcp-Session-Id",
        "MCP_PROTOCOL_VERSION",
        " accept ",
        "Content_Type",
    ] {
        assert!(is_mcp_transport_header(name), "{name}");
    }
    for name in ["X-Org", "Authorization", "Accept-Language", "Mcp-Session"] {
        assert!(!is_mcp_transport_header(name), "{name}");
    }
}

/// A binding to a remote MCP server names it after the line a fetch's binding reads.
#[test]
fn the_binding_line_names_the_mcp_server() {
    let fetch = ConnectionBinding::of(
        "t",
        ("api", &api()),
        "./nika.yaml",
        "X-Api-Token".to_owned(),
    );
    assert_eq!(fetch.server, None);
    assert_eq!(
        fetch.line(),
        "secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com (X-Api-Token)"
    );
    let mcp = ConnectionBinding::of(
        "t",
        ("api", &api()),
        "./nika.yaml",
        "Authorization".to_owned(),
    )
    .on_server("search");
    assert_eq!(mcp.server.as_deref(), Some("search"));
    assert_eq!(
        mcp.line(),
        "secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com (Authorization) · \
         mcp:search"
    );
}

/// The one transport rule of an MCP registry entry, which the run's loader and the check share:
/// exactly one of `command` and `url`, `args` and `network` beside `command` only, `connection`
/// beside `url` only; a server id is `[a-z0-9][a-z0-9-]*`.
#[test]
fn an_mcp_entry_declares_exactly_one_transport() {
    let fields = |set: &[&str]| {
        let mut out = McpEntryFields::new();
        out.command = set.contains(&"command");
        out.url = set.contains(&"url");
        out.args = set.contains(&"args");
        out.network = set.contains(&"network");
        out.connection = set.contains(&"connection");
        out
    };
    assert_eq!(McpEntryFields::new(), McpEntryFields::default());
    assert_eq!(
        mcp_entry_kind("srv", fields(&["command", "args", "network"])),
        Ok(McpEntryKind::Stdio)
    );
    assert_eq!(
        mcp_entry_kind("hosted", fields(&["url", "connection"])),
        Ok(McpEntryKind::Remote)
    );
    for (set, rule) in [
        (&["command", "url"][..], "declares both `command` and `url`"),
        (&[][..], "declares neither `command` nor `url`"),
        (&["url", "args"][..], "sets `args` without `command`"),
        (&["url", "network"][..], "sets `network` without `command`"),
        (
            &["command", "connection"][..],
            "sets `connection` on a `command` entry",
        ),
    ] {
        let refused = mcp_entry_kind("x", fields(set)).expect_err(rule);
        assert!(
            refused.starts_with(&format!("server `x` {rule}")),
            "{refused}"
        );
    }
    for id in ["srv", "0day", "my-server"] {
        assert!(is_mcp_server_id(id), "{id}");
    }
    for id in ["", "-srv", "Srv", "doc*", "a_b", "é"] {
        assert!(!is_mcp_server_id(id), "{id}");
    }
}

/// The URL rule of a remote MCP server's entry, which the run and the check share: an https URL
/// on a domain name, plain http only on an exact loopback host, no userinfo, query or fragment;
/// a refusal never quotes the URL as written.
#[test]
fn a_remote_mcp_url_obeys_the_url_rules() {
    for ok in [
        "https://mcp.example.com/mcp",
        "http://127.0.0.1:8931/mcp",
        "http://localhost/mcp",
    ] {
        assert!(mcp_entry_url(ok).is_ok(), "{ok}");
    }
    for (raw, rule) in [
        ("mcp.example.com/mcp", "is not an absolute URL"),
        ("ftp://mcp.example.com/", "is not https"),
        ("https://u:hunter2@mcp.example.com/", "carries userinfo"),
        ("https://mcp.example.com/?key=hunter2", "carries a query"),
        ("https://mcp.example.com/#hunter2", "carries a fragment"),
        ("https://10.0.0.7/mcp", "is an IP literal"),
        ("https://api.localhost/mcp", "is a `.localhost` name"),
        ("http://mcp.example.com/mcp", "is plain http"),
    ] {
        let refused = mcp_entry_url(raw).expect_err(raw);
        assert!(refused.contains(rule), "{raw}: {refused}");
        assert!(!refused.contains("hunter2"), "{raw}: {refused}");
    }
}

/// The catalog binding of a remote MCP server, which the run and the check share: the bound
/// entry's remote URLs include the server's, compared in normal form (letter case, a default
/// port written out, an empty path written `/`); an entry whose remote URLs do not, one that
/// names none and an id the catalog does not hold are each refused in their own words, which
/// name the catalog's URLs, never the server's.
#[test]
fn a_catalog_binding_prices_a_remote_server_only_at_one_of_its_urls() {
    let url = |text: &str| url::Url::parse(text).expect("a URL");
    let remotes = [
        "https://MCP.Vendor.example:443/mcp",
        "https://vendor.example",
    ];
    for (at, remote) in [
        (
            "https://mcp.vendor.example/mcp",
            "https://MCP.Vendor.example:443/mcp",
        ),
        (
            "HTTPS://mcp.VENDOR.example/mcp",
            "https://MCP.Vendor.example:443/mcp",
        ),
        ("https://vendor.example/", "https://vendor.example"),
        ("https://vendor.example:443", "https://vendor.example"),
    ] {
        assert_eq!(
            mcp_catalog_remote(&url(at), &remotes),
            Some(remote),
            "{at}: the remote as the entry writes it"
        );
        assert_eq!(
            mcp_catalog_refusal("vendor", &url(at), Some(&remotes)),
            None,
            "{at}"
        );
    }
    let elsewhere = url("https://mcp.vendor.example/v2/mcp");
    assert_eq!(mcp_catalog_remote(&elsewhere, &remotes), None);
    assert_eq!(
        mcp_catalog_remote(
            &url("https://vendor.example/"),
            &["not a url", "https://vendor.example"]
        ),
        Some("https://vendor.example"),
        "a remote that does not parse matches nothing, and the next one still does"
    );
    assert_eq!(
        mcp_catalog_refusal("vendor", &elsewhere, Some(&remotes)).as_deref(),
        Some(
            "it binds catalog entry `vendor` for its price, whose remote URLs \
             (https://MCP.Vendor.example:443/mcp, https://vendor.example) do not include its `url`"
        )
    );
    assert_eq!(
        mcp_catalog_refusal("local-only", &elsewhere, Some(&[])).as_deref(),
        Some("it binds catalog entry `local-only` for its price, which names no remote URL")
    );
    assert_eq!(
        mcp_catalog_refusal("ghost", &elsewhere, None).as_deref(),
        Some(
            "it binds catalog entry `ghost` for its price, and the engine's catalog holds no \
             such entry"
        )
    );
    assert_eq!(
        mcp_catalog_refusal("gh\u{7}ost", &elsewhere, None).as_deref(),
        Some(
            "it binds catalog entry `gh\\u{7}ost` for its price, and the engine's catalog holds no \
             such entry"
        ),
        "a control character in the id is never written raw"
    );
}
