// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One whole `tools/list`, paged by `nextCursor` and bounded, as both
//! transports follow it.

use std::collections::BTreeSet;
use std::io::Write;

use serde_json::{Value, json};

use super::bounded;
use crate::pin::PinError;

/// The most `tools/list` pages one listing follows (ADR-158 §8), on both
/// transports: a server that pages past it is refused, never truncated.
pub(crate) const MAX_TOOL_PAGES: usize = 64;

/// The most bytes the pages of one `tools/list` may hold together, each page
/// counted as its result in compact JSON: a listing past it is
/// refused, never truncated.
pub(crate) const MAX_LISTING_BYTES: u64 = 16 * 1024 * 1024;

/// The most tools one `tools/list` may list, all its pages together.
pub(crate) const MAX_LISTED_TOOLS: usize = 1024;

/// The params of one `tools/list` page: none for the first, the server's
/// own `nextCursor` for each next one.
pub(crate) fn list_params(cursor: Option<&str>) -> Value {
    cursor.map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }))
}

/// One whole `tools/list`, following `nextCursor` (MCP pagination) on either
/// transport: `page` asks for one page (its cursor, `None` first) and answers
/// that page's RESULT; the answer is every page's `tools`, in order, as one
/// array the caller vets in its transport's shape (so a name served on two
/// pages is the duplicate it is). Each page is checked as it arrives, before
/// any of its entries is kept ([`vet_page`]). A cursor the server already
/// gave is a paging loop, and a listing past [`MAX_TOOL_PAGES`] pages,
/// [`MAX_LISTING_BYTES`] bytes or [`MAX_LISTED_TOOLS`] tools is unbounded:
/// each is refused (NIKA-MCP-002), never truncated.
///
/// # Errors
///
/// What `page` answers · [`PinError::Malformed`] for a page with no `tools`
/// array, an entry that is not an object with a string `name`, a
/// `nextCursor` that is not a string, a repeated cursor, or a listing past
/// one of its bounds.
pub(crate) fn paged_tools_list(
    server: &str,
    mut page: impl FnMut(Option<&str>) -> Result<Value, PinError>,
) -> Result<Value, PinError> {
    let malformed = |why: String| PinError::Malformed {
        server: server.to_owned(),
        why,
    };
    let mut tools: Vec<Value> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut cursor: Option<String> = None;
    let mut listed_bytes: u64 = 0;
    for _ in 0..MAX_TOOL_PAGES {
        let result = page(cursor.as_deref())?;
        listed_bytes = listed_bytes.saturating_add(json_bytes(&result));
        let page_tools = vet_page(&result, tools.len(), listed_bytes).map_err(malformed)?;
        tools.extend(page_tools.iter().cloned());
        match result.get("nextCursor") {
            None | Some(Value::Null) => return Ok(Value::Array(tools)),
            Some(Value::String(next)) => {
                if !seen.insert(next.clone()) {
                    return Err(malformed(format!(
                        "tools/list repeats the cursor {} — a paging loop is refused",
                        bounded(&Value::String(next.clone()))
                    )));
                }
                cursor = Some(next.clone());
            }
            Some(other) => {
                return Err(malformed(format!(
                    "tools/list `nextCursor` is not a string: {}",
                    bounded(other)
                )));
            }
        }
    }
    Err(malformed(format!(
        "tools/list pages past {MAX_TOOL_PAGES} pages — an unbounded listing is refused, never \
         truncated"
    )))
}

/// One `tools/list` page as it arrives, checked before any entry is kept: the
/// listing's bytes so far (`listed_bytes`, this page included) within
/// [`MAX_LISTING_BYTES`], its tools with the `kept` ones within
/// [`MAX_LISTED_TOOLS`], and each entry an object with a string `name`. The
/// answer is the page's `tools`; a refusal says why.
fn vet_page(result: &Value, kept: usize, listed_bytes: u64) -> Result<&[Value], String> {
    if listed_bytes > MAX_LISTING_BYTES {
        return Err(format!(
            "tools/list pages hold more than {} MiB together — an unbounded listing is refused, \
             never truncated",
            MAX_LISTING_BYTES >> 20
        ));
    }
    let Some(page_tools) = result.get("tools").and_then(Value::as_array) else {
        return Err("tools/list result `tools` is not an array".to_owned());
    };
    if kept.saturating_add(page_tools.len()) > MAX_LISTED_TOOLS {
        return Err(format!(
            "tools/list lists more than {MAX_LISTED_TOOLS} tools — an unbounded listing is \
             refused, never truncated"
        ));
    }
    let unnamed =
        (page_tools.iter()).position(|entry| entry.get("name").and_then(Value::as_str).is_none());
    if let Some(offset) = unnamed {
        return Err(format!(
            "tools/list entry #{} is not an object with a string `name`",
            kept.saturating_add(offset)
        ));
    }
    Ok(page_tools.as_slice())
}

/// The bytes `value` takes as compact JSON, counted as it is written and
/// never built.
fn json_bytes(value: &Value) -> u64 {
    /// A writer that keeps only the count of what it is given.
    struct Count(u64);

    impl Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len() as u64);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut count = Count(0);
    // A `Value` written to a writer that never fails cannot fail.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::pin::McpToolDef;

    /// A page of `tools/list`: the named tools, and the next cursor if any.
    fn page(names: &[&str], next: Option<&str>) -> Value {
        let tools: Vec<Value> = names
            .iter()
            .map(|name| json!({"name": name, "description": format!("{name} tool")}))
            .collect();
        match next {
            Some(cursor) => json!({"tools": tools, "nextCursor": cursor}),
            None => json!({"tools": tools}),
        }
    }

    /// The listing follows `nextCursor` across pages, sending each cursor
    /// the server gave, and vets the pages' tools as one list.
    #[test]
    fn a_listing_follows_the_next_cursor_across_pages() {
        let mut asked: Vec<Option<String>> = Vec::new();
        let listed = paged_tools_list("paged", |cursor| {
            asked.push(cursor.map(str::to_owned));
            Ok(match cursor {
                None => page(&["alpha"], Some("c-2")),
                Some("c-2") => page(&["beta", "gamma"], None),
                Some(other) => panic!("an unknown cursor {other}"),
            })
        })
        .expect("two pages");
        let tools = McpToolDef::from_list_value("paged", &listed).expect("one list");
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta", "gamma"]);
        assert_eq!(asked, [None, Some("c-2".to_owned())]);
        assert_eq!(list_params(None), json!({}));
        assert_eq!(list_params(Some("c-2")), json!({"cursor": "c-2"}));
    }

    /// A cursor the server already gave is a loop, a listing past the page
    /// bound is unbounded, a cursor that is not a string is unvettable, and a
    /// name served on two pages is a duplicate: each is refused (MCP-002),
    /// never truncated to what came first.
    #[test]
    fn a_listing_that_loops_or_never_ends_is_refused() {
        let looped = paged_tools_list("loop", |cursor| {
            Ok(match cursor {
                None => page(&["a"], Some("c-1")),
                Some(_) => page(&["b"], Some("c-1")),
            })
        })
        .expect_err("a repeated cursor");
        assert_eq!(looped.code(), Some("NIKA-MCP-002"));
        assert!(
            looped.to_string().contains("repeats the cursor"),
            "{looped}"
        );

        let mut pages = 0usize;
        let endless = paged_tools_list("endless", |_| {
            pages += 1;
            Ok(page(&[], Some(&format!("c-{pages}"))))
        })
        .expect_err("an endless listing");
        assert_eq!(pages, MAX_TOOL_PAGES, "it stops at the bound");
        assert!(endless.to_string().contains("pages past 64"), "{endless}");

        let numeric = paged_tools_list("numeric", |_| Ok(json!({"tools": [], "nextCursor": 7})))
            .expect_err("a numeric cursor");
        assert!(numeric.to_string().contains("not a string"), "{numeric}");

        let listed = paged_tools_list("twice", |cursor| {
            Ok(match cursor {
                None => page(&["same"], Some("c-2")),
                Some(_) => page(&["same"], None),
            })
        })
        .expect("two pages");
        let twice = McpToolDef::from_list_value("twice", &listed).expect_err("a duplicate");
        assert!(twice.to_string().contains("twice"), "{twice}");
    }

    /// Pages of about 6 MiB each (one tool, a large description): the
    /// listing's bytes pass the 16 MiB budget on the third page, which is
    /// refused (MCP-002) at once: no fourth page is asked, nothing is kept.
    #[test]
    fn a_listing_past_its_byte_budget_is_refused_within_one_page() {
        let description = "d".repeat(6 * 1024 * 1024);
        let mut asked = 0usize;
        let err = paged_tools_list("heavy", |_| {
            asked += 1;
            Ok(json!({
                "tools": [{ "name": format!("tool-{asked}"), "description": description }],
                "nextCursor": format!("c-{asked}"),
            }))
        })
        .expect_err("past the byte budget");
        assert_eq!(asked, 3, "refused on the first page past the budget");
        assert_eq!(err.code(), Some("NIKA-MCP-002"));
        assert!(err.to_string().contains("more than 16 MiB"), "{err}");
        // The count is the compact JSON of each page's result.
        let page = json!({ "tools": [{ "name": "a" }] });
        assert_eq!(json_bytes(&page), page.to_string().len() as u64);
    }

    /// One listing holds at most 1024 tools, its pages together: 1024 are
    /// kept, 1025 are refused on the page that passes the bound.
    #[test]
    fn a_listing_past_1024_tools_is_refused() {
        let names = |from: usize, to: usize| -> Vec<String> {
            (from..to).map(|n| format!("t{n}")).collect()
        };
        let first = names(0, 1000);
        let second = names(1000, 1024);
        let full = paged_tools_list("full", |cursor| {
            let refs: Vec<&str> = match cursor {
                None => first.iter().map(String::as_str).collect(),
                Some(_) => second.iter().map(String::as_str).collect(),
            };
            Ok(page(&refs, cursor.is_none().then_some("c-2")))
        })
        .expect("1024 tools");
        assert_eq!(full.as_array().map(Vec::len), Some(MAX_LISTED_TOOLS));

        let mut asked = 0usize;
        let over = paged_tools_list("over", |_| {
            asked += 1;
            let refs: Vec<&str> = first.iter().map(String::as_str).collect();
            Ok(page(&refs, Some(&format!("c-{asked}"))))
        })
        .expect_err("2000 tools");
        assert_eq!(asked, 2, "refused on the page that passes 1024");
        assert!(over.to_string().contains("more than 1024 tools"), "{over}");
    }

    /// An entry that is not an object with a string `name` is refused on the
    /// page that carries it, before the next page is asked.
    #[test]
    fn an_unnamed_entry_is_refused_as_its_page_arrives() {
        for entry in [
            json!(7),
            json!({ "name": 7 }),
            json!({ "title": "no name" }),
        ] {
            let mut asked = 0usize;
            let err = paged_tools_list("unnamed", |_| {
                asked += 1;
                Ok(json!({ "tools": [{ "name": "fine" }, entry.clone()], "nextCursor": "c-2" }))
            })
            .expect_err("an unnamed entry");
            assert_eq!(asked, 1, "{entry}");
            assert!(
                err.to_string().contains("entry #1 is not an object"),
                "{err}"
            );
        }
    }
}
