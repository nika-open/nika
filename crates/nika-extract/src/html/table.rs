// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The Markdown tables htmd loses rows or cells of (#2430).
//!
//! htmd reads a table as one header of `<th>` over rows of `<td>`, and leaves
//! out what does not fit: a `<td>` in the header's row, a `<th>` that names
//! its own row, the second row of a `<thead>`; a table with no
//! `<th>` at all comes out as one paragraph per cell. Here a row is its cells,
//! `<th>` and `<td>` alike, in the order written, under the table's own header
//! or, when it has none, a blank one: Markdown has no table without a header
//! row, and a first row of data is not column names.
//!
//! Every other table goes to htmd's own handler, so its output does not move:
//! one htmd loses no cell of ([`reads_whole`]), one that stands in the cell of
//! another, and one with no `<th>` that is page layout ([`is_data`]). Only a
//! table whose padding the page has no room left for ([`Ceiling::pads`]) is
//! written here, whole, its columns not padded.

use std::rc::Rc;
use std::sync::Arc;

use htmd::Node;
use htmd::element_handler::{HandlerResult, Handlers};
use markup5ever_rcdom::NodeData;

use super::ceiling::Ceiling;
use super::counted::parent;

/// Elements that make a cell of a table with no `<th>` a piece of page layout.
const LAYOUT: &[&str] = &[
    "article",
    "aside",
    "blockquote",
    "dl",
    "fieldset",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "main",
    "nav",
    "ol",
    "pre",
    "section",
    "table",
    "ul",
];

/// Where a row stands: the first of a `<thead>`, another of a `<thead>`, or the
/// table's body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Head,
    RestOfHead,
    Body,
}

/// One row of the source, its cells in the order written.
struct Row {
    cells: Vec<Rc<Node>>,
    place: Place,
}

impl Row {
    /// Whether it has a cell of this tag.
    fn has(&self, name: &str) -> bool {
        self.cells.iter().any(|cell| tag(cell) == Some(name))
    }
}

/// htmd `table` handler (see the module docs).
pub(super) fn handler(
    ceiling: Arc<Ceiling>,
) -> impl Fn(&dyn Handlers, htmd::Element<'_>) -> Option<HandlerResult> + Send + Sync + 'static {
    move |handlers, element| convert(handlers, element, &ceiling)
}

/// Which reading a table gets is decided on its structure, and on the padding
/// htmd would write.
fn convert(
    handlers: &dyn Handlers,
    element: htmd::Element<'_>,
    ceiling: &Ceiling,
) -> Option<HandlerResult> {
    let (mut rows, captions) = structure(element.node);
    let named = (rows.iter()).any(|row| row.place != Place::Body || row.has("th"));
    let whole = reads_whole(&rows);
    rows.retain(|row| !row.cells.is_empty());
    let ours = if named {
        !whole
    } else {
        is_data(&element, &rows)
    };
    // htmd pads a table that names its columns, and no table inside another.
    if inside_cell(element.node) || !(ours || named) {
        return handlers.fallback(element);
    }
    let converted = |node: &Rc<Node>| {
        handlers
            .handle(node)
            .map(|read| one_line(&read.content))
            .unwrap_or_default()
    };
    let mut lines: Vec<Vec<String>> = Vec::with_capacity(rows.len() + 1);
    for row in &rows {
        let cells: Vec<String> = row.cells.iter().map(converted).collect();
        if lines.is_empty() && !is_header(row, &cells) {
            lines.push(Vec::new());
        }
        lines.push(cells);
    }
    let mut widths = widths(&lines);
    let padded = ceiling.pads(padding(&lines, &widths));
    if padded && !ours {
        return handlers.fallback(element);
    }
    if !padded {
        widths.fill(0);
    }
    let mut out = String::from("\n\n");
    for caption in captions {
        if let Some(read) = handlers.handle(&caption) {
            out.push_str(read.content.trim());
            out.push('\n');
        }
    }
    write(&mut out, &lines, &widths);
    out.push('\n');
    Some(out.into())
}

/// Whether htmd keeps every cell of a table that has a `<th>` or a `<thead>`.
/// Its header is the first row of the `<thead>`, or the first body row with a
/// `<th>` while it has none, of one kind of cell; every other row it keeps is a
/// body row, of `<td>` alone.
fn reads_whole(rows: &[Row]) -> bool {
    // `headed`: it looks for no header any more. `names`: the header it holds has cells.
    let (mut headed, mut names) = (false, false);
    for row in rows {
        let (th, td) = (row.has("th"), row.has("td"));
        let kept = match row.place {
            // A `<thead>` after a header that has cells replaces it.
            Place::Head => !(names || th && td),
            Place::RestOfHead => !th && !td,
            Place::Body => !th || (!headed && !td),
        };
        if !kept {
            return false;
        }
        headed |= th || row.place != Place::Body;
        names |= th || (td && row.place == Place::Head);
    }
    true
}

/// Whether a first row names the columns: the `<thead>`'s, or one whose every
/// cell that says something is a `<th>` (an empty corner is often a `<td>`).
fn is_header(row: &Row, cells: &[String]) -> bool {
    let th = |node: &Rc<Node>| tag(node) == Some("th");
    row.place != Place::Body
        || (row.cells.iter().any(th)
            && (row.cells.iter().zip(cells)).all(|(node, text)| th(node) || text.is_empty()))
}

/// The table's own rows, in the order written, and its captions. A `<thead>`
/// with no row counts as an empty one. The parser puts every `<tr>` in a
/// section.
fn structure(table: &Rc<Node>) -> (Vec<Row>, Vec<Rc<Node>>) {
    let row = |node: &Rc<Node>, place: Place| Row {
        cells: children(node)
            .into_iter()
            .filter(|cell| matches!(tag(cell), Some("th" | "td")))
            .collect(),
        place,
    };
    let (mut rows, mut captions) = (Vec::new(), Vec::new());
    for child in children(table) {
        let section = tag(&child);
        if section == Some("caption") {
            captions.push(child);
            continue;
        }
        if !matches!(section, Some("thead" | "tbody" | "tfoot")) {
            continue;
        }
        let head = section == Some("thead");
        let before = rows.len();
        for node in (children(&child).iter()).filter(|node| tag(node) == Some("tr")) {
            let place = match (head, rows.len() == before) {
                (false, _) => Place::Body,
                (true, true) => Place::Head,
                (true, false) => Place::RestOfHead,
            };
            rows.push(row(node, place));
        }
        if head && rows.len() == before {
            rows.push(row(&child, Place::Head));
        }
    }
    (rows, captions)
}

/// Whether a table with no `<th>` holds data rather than page layout: at least
/// two rows of several plain cells, and no `role="presentation"`.
fn is_data(element: &htmd::Element<'_>, rows: &[Row]) -> bool {
    let presentation = element.attrs.iter().any(|attr| {
        attr.name.local.as_ref() == "role"
            && ["presentation", "none"]
                .iter()
                .any(|role| attr.value.trim().eq_ignore_ascii_case(role))
    });
    if presentation || rows.iter().filter(|row| row.cells.len() > 1).count() < 2 {
        return false;
    }
    // Iterative: the depth of a document never becomes the depth of the stack.
    let mut pending: Vec<Rc<Node>> = rows.iter().flat_map(|row| row.cells.clone()).collect();
    while let Some(node) = pending.pop() {
        if tag(&node).is_some_and(|name| LAYOUT.contains(&name)) {
            return false;
        }
        let below = children(&node);
        let paragraphs = below
            .iter()
            .filter(|child| matches!(tag(child), Some("p" | "div")))
            .count();
        if paragraphs > 1 {
            return false;
        }
        pending.extend(below);
    }
    true
}

/// Whether the table stands in the cell of another one.
fn inside_cell(table: &Rc<Node>) -> bool {
    let mut above = parent(table);
    while let Some(node) = above {
        if matches!(tag(&node), Some("td" | "th")) {
            return true;
        }
        above = parent(&node);
    }
    false
}

/// The width of each column: its longest cell.
fn widths(lines: &[Vec<String>]) -> Vec<usize> {
    let mut widths = vec![0usize; lines.iter().map(Vec::len).max().unwrap_or(0)];
    for line in lines {
        for (width, cell) in widths.iter_mut().zip(line) {
            *width = (*width).max(cell.chars().count());
        }
    }
    widths
}

/// The bytes that padding every line to these widths writes beside the cells.
fn padding(lines: &[Vec<String>], widths: &[usize]) -> usize {
    let line: usize = widths.iter().map(|width| width + 3).sum();
    let text: usize = lines
        .iter()
        .flatten()
        .map(|cell| cell.chars().count())
        .sum();
    line.saturating_mul(lines.len() + 1).saturating_sub(text)
}

/// Write the header, the separator and the rows, the columns padded to `widths`.
fn write(out: &mut String, lines: &[Vec<String>], widths: &[usize]) {
    let padded = widths.iter().any(|width| *width > 0);
    for (at, line) in lines.iter().enumerate() {
        out.push('|');
        // The header has every column; a row ends with its last cell once the table is too
        // wide to pad.
        let blanks = at == 0 || padded;
        for (column, width) in widths.iter().enumerate() {
            let Some(cell) = line
                .get(column)
                .map(String::as_str)
                .or(blanks.then_some(""))
            else {
                break;
            };
            out.push(' ');
            out.push_str(cell);
            let pad = width.saturating_sub(cell.chars().count());
            out.extend(std::iter::repeat_n(' ', pad));
            out.push_str(" |");
        }
        out.push('\n');
        if at == 0 {
            out.push('|');
            for width in widths {
                out.push(' ');
                out.extend(std::iter::repeat_n('-', (*width).max(1)));
                out.push_str(" |");
            }
            out.push('\n');
        }
    }
}

/// A cell on one line, its pipes escaped, as htmd writes them.
fn one_line(cell: &str) -> String {
    let blank = |c: char| c.is_ascii_whitespace();
    cell.trim_matches(blank)
        .replace('\n', " ")
        .replace('\r', "")
        .replace('|', "&#124;")
        .trim_matches(blank)
        .to_owned()
}

fn children(node: &Rc<Node>) -> Vec<Rc<Node>> {
    node.children.borrow().iter().cloned().collect()
}

fn tag(node: &Rc<Node>) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(&name.local),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// The padding of the columns is bounded: one long cell over many rows costs its text a few
    /// times, never its length once per row, and no cell is lost.
    #[test]
    fn a_long_cell_over_many_rows_stays_in_proportion() {
        let long = "x".repeat(20_000);
        let rows = "<tr><td>a</td><td>b</td></tr>".repeat(2_000);
        let body = format!("<table><tr><td>{long}</td><td>c</td></tr>{rows}</table>");
        let Ok(serde_json::Value::String(out)) = super::super::markdown(&body) else {
            panic!("markdown is a string");
        };
        assert!(out.len() < 4 * body.len() + 1024 * 1024, "{}", out.len());
        assert_eq!(out.matches("| a | b |\n").count(), 1_999);
        assert!(out.starts_with("|  |  |\n| - | - |\n| xxx"));
        assert!(out.ends_with("| a | b |"));
    }

    /// The table as htmd alone writes it, which is what 0.129 gave.
    fn by_htmd(body: &str) -> String {
        htmd::HtmlToMarkdown::builder()
            .build()
            .convert(body)
            .expect("htmd reads a table")
    }

    /// An empty `<thead>` names no column, so the one after it replaces nothing.
    #[test]
    fn a_head_after_an_empty_one_is_htmd_s_to_read() {
        let body = "<table><thead><tr></tr></thead><thead><tr><td><b>a</b> | b</td></tr></thead>\
                    <tr><td>1</td></tr></table>";
        let read = super::super::markdown(body).expect("markdown reads a table");
        assert_eq!(read, serde_json::Value::String(by_htmd(body)));
        assert!(by_htmd(body).contains("| **a** &#124; b |"));
    }

    proptest::proptest! {
        /// A table with a header out of which htmd loses no cell keeps htmd's bytes, whatever its
        /// sections, its rows and its cells; and no cell of any table is lost.
        #[test]
        fn a_table_htmd_reads_whole_keeps_its_bytes(
            rows in proptest::collection::vec(
                (0usize..4, proptest::collection::vec((0usize..2, 0usize..4), 0..5)), 1..6)
        ) {
            let (mut body, mut words) = (String::from("<table>"), Vec::new());
            for (section, cells) in rows {
                let (open, close) = [("", ""), ("<thead>", "</thead>"), ("<tbody>", "</tbody>"),
                    ("<tfoot>", "</tfoot>")][section];
                body.push_str(open);
                body.push_str("<tr>");
                for (tag, shape) in cells {
                    let (tag, word) = (["td", "th"][tag], format!("w{}x", words.len()));
                    let inner = match shape {
                        0 => word.clone(),
                        1 => format!("<b>{word}</b> | y"),
                        2 => format!("<p>{word}</p>"),
                        _ => format!(" {word}<br>z "),
                    };
                    let cell = format!("<{tag}>{inner}</{tag}>");
                    body.push_str(&cell);
                    words.push(word);
                }
                body.push_str("</tr>");
                body.push_str(close);
            }
            body.push_str("</table>");
            let plain = by_htmd(&body);
            let Ok(serde_json::Value::String(ours)) = super::super::markdown(&body) else {
                return Err(proptest::test_runner::TestCaseError::fail("markdown is a string"));
            };
            for word in &words {
                proptest::prop_assert!(ours.contains(word), "{word} lost: {ours}\n{body}");
            }
            let whole = words.iter().all(|word| plain.contains(word));
            if whole && plain.contains("| -") {
                proptest::prop_assert_eq!(ours, plain, "{}", body);
            }
        }
    }
}
