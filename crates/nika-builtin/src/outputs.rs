// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What each builtin returns (#2268): the JSON Schema of the value a
//! successful call gives, as a workflow reads it at `${{ tasks.<id>.output }}`.
//! `nika catalog --tools --json` and the MCP `nika_tools` tool publish it as
//! `output`, beside the `parameters` the call takes, so an author or a
//! reviewer reads the fields instead of guessing them.
//!
//! Each schema is the success value `render` passes through unchanged
//! (`lib.rs`). Where an argument selects the shape, the schema is a `oneOf`
//! whose branches name it in their `description`. `{}` is « any JSON value »:
//! the caller's own data (`nika:jq`'s result, a parsed document). A builtin
//! that returns nothing returns `null`. The parity test below holds one
//! entry per builtin in [`crate::defs::tool_defs`].

use serde_json::{Value, json};

fn string() -> Value {
    json!({"type": "string"})
}

fn nullable(kind: &str) -> Value {
    json!({"type": [kind, "null"]})
}

fn null(why: &str) -> Value {
    json!({"type": "null", "description": why})
}

/// A file a media builtin wrote: where, and its digest.
fn file_ref() -> Value {
    json!({
        "type": "object",
        "required": ["path", "sha256"],
        "properties": {"path": string(), "sha256": string()}
    })
}

/// The output schema of the builtin `name` (bare, without `nika:`): `None`
/// for a name that is not a builtin.
#[must_use]
pub fn output_schema(name: &str) -> Option<Value> {
    core(name)
        .or_else(|| files(name))
        .or_else(|| data(name))
        .or_else(|| network_and_media(name))
}

/// The core builtins: the ones that return nothing, `assert`, `prompt`.
fn core(name: &str) -> Option<Value> {
    Some(match name {
        "log" => null("nothing: the line goes to the run stream"),
        "emit" => null("nothing: the event goes to the run stream"),
        "wait" => null("nothing: the call returns once the time has passed"),
        "notify" => null("nothing: the notification was delivered"),
        "assert" => json!({"const": true, "description": "true; a false condition is a failure"}),
        "done" | "compose" => null("never a workflow value: callable inside an agent loop only"),
        "prompt" => json!({
            "anyOf": [
                {"type": "boolean", "description": "mode: confirm (the default)"},
                {"type": "string", "description": "mode: input, or mode: choice (one of `choices`)"}
            ]
        }),
        _ => return None,
    })
}

/// The file builtins.
fn files(name: &str) -> Option<Value> {
    Some(match name {
        "read" => json!({
            "anyOf": [
                {"type": "string", "description": "the file's text (the default)"},
                {
                    "type": "object",
                    "description": "binary: true",
                    "required": ["bytes_base64", "len"],
                    "properties": {"bytes_base64": string(), "len": {"type": "integer"}}
                }
            ]
        }),
        "write" | "edit" | "remove_file" => json!({
            "type": "string", "description": "the `path` argument, as given"
        }),
        "glob" => json!({
            "type": "array", "items": string(), "description": "matching paths, sorted"
        }),
        "grep" => json!({
            "type": "array",
            "description": "matches, sorted by path then line",
            "items": {
                "type": "object",
                "required": ["path", "line", "match"],
                "properties": {
                    "path": string(),
                    "line": {"type": "integer", "description": "1-based"},
                    "match": string()
                }
            }
        }),
        _ => return None,
    })
}

/// The data builtins.
fn data(name: &str) -> Option<Value> {
    Some(match name {
        "jq" | "json_merge_patch" => {
            json!({"description": "the value the expression or the patch gives"})
        }
        "json_diff" => json!({
            "type": "array",
            "description": "RFC 6902 operations, from the first value to the second",
            "items": {"type": "object", "required": ["op", "path"]}
        }),
        "validate" => json!({
            "type": "object",
            "required": ["valid", "errors"],
            "properties": {
                "valid": {"type": "boolean"},
                "errors": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["path", "schema_path", "message"],
                        "properties": {
                            "path": {"type": "string", "description": "JSON Pointer into the instance"},
                            "schema_path": {"type": "string", "description": "JSON Pointer into the schema"},
                            "message": string()
                        }
                    }
                }
            }
        }),
        "convert" => json!({
            "anyOf": [
                {"type": "string", "description": "to: yaml, toml or csv"},
                {"description": "to: json: the parsed value (from: csv gives an array of rows)"}
            ]
        }),
        "uuid" => string(),
        "date" => json!({
            "anyOf": [
                {"type": "string", "description": "op: now, add, subtract, parse (ISO 8601) or format (the pattern)"},
                {"type": "integer", "description": "op: diff, signed, in `unit`"}
            ]
        }),
        "hash" => json!({
            "type": "string",
            "description": "the digest: hex (default), base64, sri (`<algo>-<base64>`) or oci (`<algo>:<hex>`)"
        }),
        "decide" => decide(),
        _ => return None,
    })
}

/// The network, introspection and media builtins.
fn network_and_media(name: &str) -> Option<Value> {
    Some(match name {
        "fetch" => fetch(),
        "inspect" => json!({
            "type": "object",
            "required": ["available", "view"],
            "description": "available: false with a `reason` outside a live run; otherwise the view's fields: cost {total_usd, metered, by_task, by_provider} · records {tasks: [{id, status, duration_ms}]} · dag_info {nodes, edges, waves} · threads {active, queued, completed}",
            "properties": {"available": {"type": "boolean"}, "view": string(), "reason": string()}
        }),
        "chart" => json!({
            "type": "object",
            "required": ["path", "sha256", "data_sha256", "width", "height", "bytes", "wrote", "warnings"],
            "properties": {
                "path": string(), "sha256": string(), "data_sha256": string(),
                "width": {"type": "integer"}, "height": {"type": "integer"},
                "bytes": {"type": "integer"}, "wrote": {"type": "boolean"},
                "warnings": {"type": "array", "items": string()},
                "vega_lite": file_ref()
            }
        }),
        "image_fx" => json!({
            "type": "object",
            "required": ["input", "input_sha256", "path", "sha256", "format", "size_bytes", "width", "height", "ops_applied", "seed", "skipped_existing"],
            "properties": {
                "input": string(), "input_sha256": string(), "path": string(), "sha256": string(),
                "format": string(), "size_bytes": {"type": "integer"},
                "width": {"type": "integer"}, "height": {"type": "integer"},
                "ops_applied": {"type": "integer"}, "seed": {"type": "integer"},
                "skipped_existing": {"type": "boolean"}
            }
        }),
        "image_compose" => json!({
            "type": "object",
            "required": ["path", "sha256", "format", "layout", "width", "height", "inputs", "skipped_existing"],
            "properties": {
                "path": string(), "sha256": string(), "format": {"const": "png"},
                "layout": string(), "scale": string(), "size_bytes": {"type": "integer"},
                "width": {"type": "integer"}, "height": {"type": "integer"},
                "columns": {"type": "integer"}, "rows": {"type": "integer"},
                "inputs": {"type": "array", "items": file_ref()},
                "skipped_existing": {"type": "boolean"}
            }
        }),
        "image_generate" => json!({
            "type": "object",
            "required": ["provider", "model", "mode", "prompt", "count", "images", "warnings"],
            "properties": {
                "provider": string(), "model": string(), "mode": string(), "prompt": string(),
                "revised_prompt": nullable("string"), "count": {"type": "integer"},
                "cost_usd": nullable("number"),
                "images": {"type": "array", "items": {
                    "type": "object",
                    "required": ["index", "path", "sha256", "width", "height"],
                    "properties": {
                        "index": {"type": "integer"}, "path": string(), "sha256": string(),
                        "width": {"type": "integer"}, "height": {"type": "integer"},
                        "seed": nullable("integer")
                    }
                }},
                "warnings": {"type": "array", "items": string()}
            }
        }),
        "tts_generate" => json!({
            "type": "object",
            "required": ["provider", "model", "voice", "audio", "warnings"],
            "properties": {
                "provider": string(), "model": string(), "voice": string(),
                "cost_usd": nullable("number"),
                "audio": {
                    "type": "object",
                    "required": ["path", "sha256", "format"],
                    "properties": {
                        "path": string(), "sha256": string(), "format": string(),
                        "size_bytes": {"type": "integer"}, "duration_ms": nullable("integer")
                    }
                },
                "warnings": {"type": "array", "items": string()}
            }
        }),
        _ => return None,
    })
}

/// `nika:fetch`: the extracted body, the observation `response:` or
/// `redirects:` opts into, or the crawl `traverse:` gives.
fn fetch() -> Value {
    let headers = json!({
        "type": "array",
        "description": "response.headers: true — the answer's headers in the order received: names lowercase, a repeated header kept apart, a credential's value (set-cookie, www-authenticate, an API key) [redacted], at most 64 entries and 16 KiB",
        "items": {
            "type": "object",
            "required": ["name", "value"],
            "properties": {"name": string(), "value": string()}
        }
    });
    let left_out = json!({"type": "integer", "description": "how many headers past the bound were left out (present only when any were)"});
    let links = json!({
        "type": "array",
        "description": "response.headers: true — the RFC 8288 links its Link headers announce, at most 64: href and anchor resolved against the answer's URL, rel as lowercase relation types",
        "items": {
            "type": "object",
            "required": ["href", "rel", "anchor", "type", "hreflang", "title", "params"],
            "properties": {
                "href": string(),
                "rel": {"type": "array", "items": string()},
                "anchor": nullable("string"),
                "type": nullable("string"),
                "hreflang": nullable("string"),
                "title": nullable("string"),
                "params": {"type": "object", "description": "the other parameters, names lowercase, the first occurrence of each"}
            }
        }
    });
    let hop = json!({
        "type": "object",
        "required": ["url", "status_code", "location", "content_type", "elapsed_ms"],
        "properties": {
            "url": {"type": "string", "description": "the URL the answer came from, query kept, no userinfo or fragment"},
            "status_code": {"type": "integer"},
            "location": nullable("string"),
            "content_type": nullable("string"),
            "elapsed_ms": nullable("integer"),
            "headers": headers,
            "headers_left_out": left_out,
            "links": links
        }
    });
    json!({
        "anyOf": [
            {"description": "neither response: nor redirects: nor traverse: — the body, extracted by `mode` (a string for markdown, article, text, selector and raw; the value for jq; an array for links and sitemap; an object for feed and metadata)"},
            {
                "type": "object",
                "description": "response: or redirects: — the observation; `hops` only with redirects:",
                "required": ["status_code", "url", "body"],
                "properties": {
                    "status_code": {"type": "integer"},
                    "url": {"type": ["string", "null"], "description": "the final route, without userinfo, query or fragment"},
                    "body": {"description": "extracted by `mode`"},
                    "headers": headers,
                    "headers_left_out": left_out,
                    "links": links,
                    "hops": {"type": "array", "items": hop, "description": "every answer of the chain, the final one last"}
                }
            },
            {
                "type": "object",
                "description": "traverse: — the crawl",
                "required": ["url", "page_count", "pages", "assets"],
                "properties": {
                    "url": string(),
                    "page_count": {"type": "integer"},
                    "pages": {"type": "array", "items": {"type": "object", "required": ["url"]}},
                    "assets": {
                        "type": "object",
                        "properties": {
                            "images": {"type": "array", "items": string()},
                            "colors": {"type": "array", "items": string()}
                        }
                    }
                }
            }
        ]
    })
}

/// `nika:decide`: the decision receipt.
fn decide() -> Value {
    json!({
        "type": "object",
        "required": ["decision_receipt_format", "outcome", "dimensions", "conflicts"],
        "properties": {
            "decision_receipt_format": {"const": 1},
            "bundle": {"type": "object"},
            "snapshot": {"type": "object"},
            "dimensions": {"type": "object"},
            "conflicts": {"type": "array", "items": {"type": "object"}},
            "outcome": {"enum": ["recommend", "defer", "human_required"]},
            "determination_provenance": {"type": "array", "items": string()}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One output schema per builtin, and none for a name that is not one.
    #[test]
    fn every_builtin_says_what_it_returns() {
        for def in crate::defs::tool_defs() {
            let bare = def.name.strip_prefix("nika:").unwrap_or(&def.name);
            let schema = output_schema(bare);
            assert!(schema.is_some(), "`{}` documents no output", def.name);
        }
        assert_eq!(output_schema("typo_tool"), None);
    }

    /// Values the builtins really return, as `lib.rs`'s tests pin them, are
    /// valid against the schemas published for them, and a wrong shape is
    /// not: the schemas are judged, never only read.
    #[test]
    fn the_published_schemas_admit_what_the_builtins_return() {
        let fits = |name: &str, value: &Value| {
            let schema = output_schema(name).expect(name);
            jsonschema::validator_for(&schema)
                .expect("a valid schema")
                .is_valid(value)
        };
        let returned = [
            (
                "validate",
                json!({"valid": false, "errors": [{"path": "", "schema_path": "/required", "message": "\"n\" is a required property"}]}),
            ),
            ("validate", json!({"valid": true, "errors": []})),
            (
                "grep",
                json!([{"path": "a.md", "line": 3, "match": "rule"}]),
            ),
            ("glob", json!(["a.md", "b.md"])),
            ("read", json!("text")),
            ("read", json!({"bytes_base64": "YWJj", "len": 3})),
            ("hash", json!("ba7816bf")),
            ("date", json!(3)),
            ("prompt", json!(true)),
            ("assert", json!(true)),
            ("log", Value::Null),
            (
                "fetch",
                json!({"status_code": 302, "url": "https://x.test/a", "body": "", "hops": [{"url": "https://x.test/a?q=1", "status_code": 302, "location": "/b", "content_type": null, "elapsed_ms": 4}]}),
            ),
        ];
        for (name, value) in &returned {
            assert!(fits(name, value), "`nika:{name}` returns {value}");
        }
        for (name, wrong) in [
            ("validate", json!({"ok": true})),
            ("grep", json!([{"path": "a.md"}])),
            ("glob", json!("a.md")),
            ("assert", json!(false)),
            ("log", json!("a line")),
        ] {
            assert!(!fits(name, &wrong), "`nika:{name}` must not admit {wrong}");
        }
    }
}
