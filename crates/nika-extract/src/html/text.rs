// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `mode: text` — tags stripped, text preserved with block-level line
//! breaks.

use ego_tree::iter::Edge;
use scraper::{Html, Node};

/// Tags whose SUBTREES never contribute content (any mode).
const SKIP_TAGS: &[&str] = &["script", "style", "noscript", "template"];

/// Block-level elements whose close emits a line break.
const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "ul",
    "ol",
    "tr",
    "table",
    "section",
    "article",
    "header",
    "footer",
    "blockquote",
    "pre",
    "title",
];

/// Elements whose edges end a line only where the source left nothing between
/// two words (`<dt>Color</dt><dd>Blue</dd>`), as the open of a block does.
const REGION_TAGS: &[&str] = &[
    "address",
    "aside",
    "caption",
    "dd",
    "details",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "form",
    "hr",
    "legend",
    "main",
    "nav",
    "optgroup",
    "option",
    "summary",
];

/// `mode: text` — iterative tree walk (parser-hostile depth must never become
/// stack depth); script/style subtrees skipped via a depth counter.
/// Infallible: html5ever error-recovers, the walk is total.
pub(crate) fn text(doc: &Html) -> serde_json::Value {
    let mut lines = Lines::default();
    let mut skip_depth = 0usize;

    for edge in doc.root_element().traverse() {
        match edge {
            Edge::Open(node) => match node.value() {
                Node::Element(el) => {
                    let name = el.name();
                    if SKIP_TAGS.contains(&name) {
                        skip_depth += 1;
                    } else if skip_depth == 0 {
                        lines.open(name);
                    }
                }
                Node::Text(t) if skip_depth == 0 => lines.text(t),
                _ => {}
            },
            Edge::Close(node) => {
                if let Node::Element(el) = node.value() {
                    let name = el.name();
                    if SKIP_TAGS.contains(&name) {
                        skip_depth = skip_depth.saturating_sub(1);
                    } else if skip_depth == 0 {
                        lines.close(name);
                    }
                }
            }
        }
    }

    serde_json::Value::String(lines.out)
}

/// The text written so far and the gap since its last character.
///
/// HTML whitespace is presentation, not content: what separates two words is
/// written once the second one comes. The source's own whitespace decides it
/// (a run of spaces is one space, a run of blank lines one blank line, nothing
/// leads or trails); where the source has none, the elements between the two
/// words do ([`Self::apart`]). A `<pre>` keeps its lines and their indentation.
#[derive(Default)]
struct Lines {
    out: String,
    /// Whitespace since the last character.
    space: bool,
    /// Line breaks since the last character.
    breaks: usize,
    /// What the elements crossed since the last character ask for, the first
    /// one asked for.
    apart: Option<char>,
    /// How many `<pre>` are open.
    pre: usize,
    /// The gap started inside a `<pre>`: every break of it counts.
    exact: bool,
    /// The whitespace since the last character of the line a `<pre>` writes.
    indent: String,
}

impl Lines {
    fn open(&mut self, name: &str) {
        if name == "br" {
            self.breaks += 1;
        } else {
            self.edge(name);
        }
        if name == "pre" {
            self.pre += 1;
            self.indent.clear();
        }
    }

    fn close(&mut self, name: &str) {
        if name == "pre" {
            // Past the block, whitespace is presentation again.
            self.pre = self.pre.saturating_sub(1);
            self.space |= !self.indent.is_empty();
            self.indent.clear();
            self.exact = false;
        }
        if BLOCK_TAGS.contains(&name) {
            self.breaks += 1;
        } else {
            self.edge(name);
        }
    }

    /// The edge of an element that keeps two words apart: a cell from the next
    /// one on its line, a block or a region on a line of its own.
    fn edge(&mut self, name: &str) {
        if matches!(name, "td" | "th") {
            self.apart.get_or_insert(' ');
        } else if BLOCK_TAGS.contains(&name) || REGION_TAGS.contains(&name) {
            self.apart.get_or_insert('\n');
        }
    }

    fn text(&mut self, text: &str) {
        for c in text.chars() {
            if self.pre > 0 {
                self.verbatim(c);
            } else if c == '\n' {
                self.breaks += 1;
            } else if c.is_whitespace() {
                self.space = true;
            } else {
                self.gap();
                self.out.push(c);
            }
        }
    }

    /// One character of a `<pre>`: its lines and its indentation kept, the
    /// whitespace that ends a line dropped.
    fn verbatim(&mut self, c: char) {
        if c == '\n' {
            self.exact |= self.breaks == 0;
            self.breaks += 1;
            self.indent.clear();
        } else if c == '\r' {
            // Half of a line end.
        } else if c.is_whitespace() {
            self.indent.push(c);
        } else {
            self.gap();
            self.out.push_str(&self.indent);
            self.indent.clear();
            self.out.push(c);
        }
    }

    /// Write what separates the last character from the next one.
    fn gap(&mut self) {
        if !self.out.is_empty() {
            if self.breaks > 0 {
                let breaks = if self.exact {
                    self.breaks
                } else {
                    self.breaks.min(2)
                };
                self.out.extend(std::iter::repeat_n('\n', breaks));
            } else if self.space {
                self.out.push(' ');
            } else if self.indent.is_empty()
                && let Some(apart) = self.apart
            {
                self.out.push(apart);
            }
        }
        self.space = false;
        self.breaks = 0;
        self.apart = None;
        self.exact = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{Lines, text};

    fn tidy_text(raw: &str) -> String {
        let mut lines = Lines::default();
        lines.text(raw);
        lines.out
    }

    // The single-pass rewrite's contract: intra-line whitespace collapses,
    // blank-line RUNS collapse to at most one, leading/trailing blanks are
    // stripped. Pins behavior the end-to-end `text()` tests don't fully
    // exercise (multi-blank runs · padded edges).
    #[test]
    fn tidy_text_collapses_runs_and_strips_edges() {
        // intra-line runs → single spaces; the line keeps its content.
        assert_eq!(tidy_text("  a   b\tc  "), "a b c");
        // a single interior blank survives (paragraph break).
        assert_eq!(tidy_text("one\n\ntwo"), "one\n\ntwo");
        // a RUN of blanks collapses to exactly one.
        assert_eq!(tidy_text("one\n\n\n\ntwo"), "one\n\ntwo");
        // adjacent content lines stay single-`\n` separated.
        assert_eq!(tidy_text("one\ntwo"), "one\ntwo");
        // leading + trailing blank runs are stripped entirely.
        assert_eq!(tidy_text("\n\n  \nhi\n  \n\n"), "hi");
        // whitespace-only input yields empty (no spurious blank line).
        assert_eq!(tidy_text("   \n\t\n  "), "");
        assert_eq!(tidy_text(""), "");
    }

    /// The text this mode wrote before it kept words apart (0.129): the reference the next test
    /// compares with.
    fn before(body: &str) -> String {
        use ego_tree::iter::Edge;
        use scraper::{Html, Node};
        let doc = Html::parse_document(body);
        let (mut raw, mut skipped) = (String::new(), 0usize);
        for edge in doc.root_element().traverse() {
            match edge {
                Edge::Open(node) => match node.value() {
                    Node::Element(el) if super::SKIP_TAGS.contains(&el.name()) => skipped += 1,
                    Node::Element(el) if skipped == 0 && el.name() == "br" => raw.push('\n'),
                    Node::Text(t) if skipped == 0 => raw.push_str(t),
                    _ => {}
                },
                Edge::Close(node) => {
                    if let Node::Element(el) = node.value() {
                        if super::SKIP_TAGS.contains(&el.name()) {
                            skipped -= 1;
                        } else if skipped == 0 && super::BLOCK_TAGS.contains(&el.name()) {
                            raw.push('\n');
                        }
                    }
                }
            }
        }
        let (mut out, mut blank) = (String::new(), false);
        for line in raw.lines() {
            let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            if line.is_empty() {
                blank = !out.is_empty();
                continue;
            }
            if !out.is_empty() {
                out.push_str(if blank { "\n\n" } else { "\n" });
            }
            blank = false;
            out.push_str(&line);
        }
        out
    }

    proptest::proptest! {
        /// A document whose words the source keeps apart, with no `<pre>`, reads byte for byte as
        /// it did, whatever its elements and its whitespace.
        #[test]
        fn a_document_with_whitespace_between_its_elements_reads_as_before(
            parts in proptest::collection::vec((0usize..12, 0usize..6, 0usize..4), 0..40)
        ) {
            const TAGS: [&str; 12] = [
                "p", "div", "li", "td", "th", "dt", "dd", "nav", "span", "h2", "option", "main",
            ];
            const GAPS: [&str; 6] = [" ", "\n", "\r\n", "\n\n", " \n\t\n ", "<br>\n"];
            let mut body = String::new();
            for (tag, gap, shape) in parts {
                let (tag, gap) = (TAGS[tag], GAPS[gap]);
                let part = match shape {
                    0 => format!("<{tag}> one{gap}</{tag}>{gap}"),
                    1 => format!("<table> <tr> <{tag}> two{gap}</{tag}> </tr> </table>{gap}"),
                    2 => format!("<dl> <{tag}> <b>three</b>four{gap}</{tag}> </dl>{gap}"),
                    _ => format!("five  <i>six</i>{gap}<{tag}>{gap}"),
                };
                body.push_str(&part);
            }
            let serde_json::Value::String(now) = text(&super::super::document(&body)) else {
                return Err(proptest::test_runner::TestCaseError::fail("text is a string"));
            };
            proptest::prop_assert_eq!(now, before(&body));
        }
    }
}
