// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which builtin answers a need: one row per job a person asks for, with
//! the call that does it and the value it gives.
//!
//! One table, three readers: the MCP `nika_tools` tool ranks it for a
//! `need:`, `nika explain nika:<name>` shows a builtin's rows, and the
//! authoring skill prints it (a test holds the skill's copy to this one).
//! The tests below hold it to the engine: every builtin, every extraction
//! mode and every argument named here exists, and none is left out.

/// One job, the builtin that does it, and how.
pub(crate) struct Need {
    /// The job, in a person's words.
    pub(crate) job: &'static str,
    /// The builtin, without `nika:`.
    pub(crate) tool: &'static str,
    /// The arguments that do it, beside the obvious ones.
    pub(crate) with: &'static str,
    /// The value the call gives, at `.output`.
    pub(crate) gives: &'static str,
    /// Other words people use for the job: searched, never printed.
    pub(crate) also: &'static str,
}

const fn need([job, tool, with, gives, also]: [&'static str; 5]) -> Need {
    Need {
        job,
        tool,
        with,
        gives,
        also,
    }
}

/// The need table as rows `{for, tool, with, gives, also}`, the tool by its
/// full name, in the table's order. `also` holds other words for the job, to
/// search and not to show.
#[must_use]
pub fn needs_json() -> Vec<serde_json::Value> {
    NEEDS
        .iter()
        .map(|need| {
            serde_json::json!({
                "for": need.job,
                "tool": format!("{}{}", crate::NAMESPACE, need.tool),
                "with": need.with,
                "gives": need.gives,
                "also": need.also,
            })
        })
        .collect()
}

/// Every need, the web first (it has the most options), then files, data,
/// decisions, people and time, media, and the two tools of an agent loop.
pub(crate) const NEEDS: &[Need] = &[
    need([
        "a page as text",
        "fetch",
        "mode: markdown (default)",
        "string",
        "read web content article for a model",
    ]),
    need([
        "an article, no menus",
        "fetch",
        "mode: article",
        "string",
        "blog post news prose reader",
    ]),
    need([
        "a page as plain text",
        "fetch",
        "mode: text",
        "string",
        "strip html tags",
    ]),
    need([
        "one region of a page",
        "fetch",
        "mode: selector, selector: \"main\"",
        "HTML",
        "css element table section",
    ]),
    need([
        "fields of a JSON API",
        "fetch",
        "mode: jq, jq: \".items\"",
        "the result",
        "rest endpoint query",
    ]),
    need([
        "title and image of a link",
        "fetch",
        "mode: metadata",
        "{title, description, canonical, og}",
        "open graph preview description json-ld meta tags",
    ]),
    need([
        "links of a page",
        "fetch",
        "mode: links",
        "[url]",
        "every href anchors outbound",
    ]),
    need([
        "RSS or Atom entries",
        "fetch",
        "mode: feed",
        "{title, items: [{id, title, link, published?}]}",
        "new entries feed news releases blog podcast",
    ]),
    need([
        "pages of a site",
        "fetch",
        "mode: sitemap",
        "[{loc, lastmod?}]",
        "which pages changed sitemap xml list urls",
    ]),
    need([
        "the body as served",
        "fetch",
        "mode: raw",
        "string",
        "bytes download hash csv",
    ]),
    need([
        "is it up, is it 404",
        "fetch",
        "response: {accept: [200, 404]}",
        "{status_code, url, body}",
        "health probe status monitor alive",
    ]),
    need([
        "response headers",
        "fetch",
        "response: {accept: [200], headers: true}",
        "+ headers, links [{href, rel}]",
        "link relations linkset next page cache etag canonical",
    ]),
    need([
        "where a link redirects",
        "fetch",
        "redirects: {max: 5}",
        "+ hops [{url, status_code}]",
        "lead chain short url final destination",
    ]),
    need([
        "crawl a site",
        "fetch",
        "traverse: {max_pages: 10}",
        "{pages: [{url, title, text}]}",
        "spider every page whole website 25 at most",
    ]),
    need([
        "post JSON, a form, a file",
        "fetch",
        "method: POST, body: | form: | multipart:",
        "the answer",
        "send upload submit put patch api webhook",
    ]),
    need([
        "an API with a stored key",
        "fetch",
        "connection: crm, path: /deals",
        "the answer",
        "credential token secret project connection",
    ]),
    need([
        "read a file",
        "read",
        "path",
        "string",
        "open load local bytes binary",
    ]),
    need([
        "write a file",
        "write",
        "path, content, overwrite: true, create_dirs: true",
        "the path",
        "save json report output",
    ]),
    need([
        "replace text in a file",
        "edit",
        "path, find, replace",
        "the path",
        "modify substitute",
    ]),
    need([
        "delete a file",
        "remove_file",
        "path",
        "the path",
        "remove clean",
    ]),
    need([
        "list files",
        "glob",
        "pattern: \"notes/**/*.md\"",
        "[path]",
        "folder directory find by name",
    ]),
    need([
        "search in files",
        "grep",
        "pattern, path",
        "[{path, line, match}]",
        "regex text occurrences",
    ]),
    need([
        "reshape, join, group, sort",
        "jq",
        "input, expression",
        "one value",
        "filter map count sum rows transform data",
    ]),
    need([
        "CSV, YAML, TOML to JSON",
        "convert",
        "input, from: csv, to: json",
        "rows, or text",
        "parse spreadsheet back export",
    ]),
    need([
        "does a value fit a shape",
        "validate",
        "data, schema",
        "{valid, errors}",
        "json schema check contract",
    ]),
    need([
        "stop on a false condition",
        "assert",
        "condition, message",
        "true",
        "fail guard limit budget invariant",
    ]),
    need([
        "what changed",
        "json_diff",
        "before, after",
        "[{op, path, value}]",
        "since last run compare difference new",
    ]),
    need([
        "overrides on defaults",
        "json_merge_patch",
        "target, patch",
        "the object",
        "merge config settings",
    ]),
    need([
        "a fingerprint",
        "hash",
        "content, algo: sha256",
        "string",
        "dedupe digest checksum idempotency key",
    ]),
    need([
        "now, a window, a gap",
        "date",
        "op: now | add | subtract | format | parse | diff",
        "string, or number",
        "today time yesterday days ago timestamp",
    ]),
    need([
        "an identifier",
        "uuid",
        "version: v7",
        "string",
        "unique id random",
    ]),
    need([
        "apply written rules",
        "decide",
        "bundle, evidence",
        "{outcome, dimensions}",
        "score options criteria policy reasons",
    ]),
    need([
        "ask the person",
        "prompt",
        "message, mode: confirm | input | choice",
        "true or false, or string",
        "approve human gate question choose",
    ]),
    need([
        "alert a webhook",
        "notify",
        "target, message",
        "null",
        "send slack message notify",
    ]),
    need([
        "pause",
        "wait",
        "duration: \"30s\" | until:",
        "null",
        "wait seconds sleep delay until a time",
    ]),
    need([
        "a line in the run",
        "log",
        "message",
        "null",
        "print show person",
    ]),
    need([
        "an event for a program",
        "emit",
        "event_type, payload",
        "null",
        "machine journal",
    ]),
    need([
        "what the run did and cost",
        "inspect",
        "view: cost | records | dag_info",
        "{view, …}",
        "spend tokens report itself",
    ]),
    need([
        "a chart",
        "chart",
        "data, chart: {type: bar, x, y}, out: c.svg",
        "{path}",
        "draw graph plot bar line svg rows",
    ]),
    need([
        "draw or edit an image",
        "image_generate",
        "prompt, output_dir, mode: generate | edit",
        "{images: [{path}]}",
        "picture illustration create",
    ]),
    need([
        "resize or style a PNG",
        "image_fx",
        "input, ops: [{resize: {width: 800}}], out",
        "{path}",
        "image crop dither effect filter",
    ]),
    need([
        "images on one sheet",
        "image_compose",
        "inputs, layout: grid | row | column, out",
        "{path}",
        "contact collage combine several",
    ]),
    need([
        "text to speech",
        "tts_generate",
        "text, output_dir",
        "{audio: {path}}",
        "voice audio speak narration",
    ]),
    need([
        "end an agent loop",
        "done",
        "result",
        "the output",
        "agent finish stop tool",
    ]),
    need([
        "check a draft workflow",
        "compose",
        "workflow_yaml",
        "the verdict",
        "agent writes validate itself tool",
    ]),
];

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::NEEDS;

    /// Every builtin answers a need, and every row names a builtin and
    /// arguments it takes.
    #[test]
    fn every_builtin_has_a_row_and_every_row_a_builtin() {
        let defs = crate::tool_defs();
        for def in &defs {
            let bare = def.name.trim_start_matches(crate::NAMESPACE);
            assert!(
                NEEDS.iter().any(|n| n.tool == bare),
                "{bare} answers no need"
            );
        }
        for need in NEEDS {
            let def = defs
                .iter()
                .find(|d| d.name.trim_start_matches(crate::NAMESPACE) == need.tool)
                .expect("a builtin");
            let takes = def.parameters["properties"].as_object().expect("arguments");
            // The arguments stand outside the braces of a nested value and
            // the parentheses of a remark: `name`, or `name: value`.
            let mut depth = 0_i32;
            let outside: String = need
                .with
                .chars()
                .filter(|c| {
                    depth += i32::from("{[(".contains(*c)) - i32::from("}])".contains(*c));
                    depth == 0
                })
                .collect();
            for part in outside.split([',', '|']) {
                let name = part.trim().split([':', ' ']).next().unwrap_or_default();
                let is_value = !part.contains(':') && outside.contains(": ");
                assert!(
                    name.is_empty() || is_value || takes.contains_key(name),
                    "nika:{} takes no `{name}`: {}",
                    need.tool,
                    need.with
                );
            }
        }
    }

    /// Every extraction mode, and every option that changes the shape of a
    /// fetch, has its row.
    #[test]
    fn every_fetch_mode_and_shape_option_has_a_row() {
        let rows: Vec<&str> = NEEDS
            .iter()
            .filter(|n| n.tool == "fetch")
            .map(|n| n.with)
            .collect();
        let modes = nika_types::ExtractMode::ALL.map(|m| format!("mode: {}", m.as_str()));
        let options = shape_options();
        for wanted in modes.iter().map(String::as_str).chain(options) {
            assert!(rows.iter().any(|with| with.contains(wanted)), "{wanted}");
        }
    }

    fn shape_options() -> [&'static str; 6] {
        [
            "accept: ",
            "headers: true",
            "redirects: ",
            "traverse: ",
            "connection: ",
            "form: ",
        ]
    }
}
