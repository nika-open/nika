// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Runs of one inline element, joined.
//!
//! htmd joins the neighbours of `<b>a</b><b>b</b>` into one element before it converts them, and
//! moves every sibling after them once per join. Here a run is joined in one pass, by the same
//! rule: htmd finds none left, and converts the tree it would have made.

use std::rc::Rc;

use htmd::Node;
use markup5ever_rcdom::NodeData;

/// The elements htmd never joins: its `BLOCK_ELEMENTS`, and the links.
const APART: &[&str] = &[
    "a",
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "pre",
    "script",
    "search",
    "section",
    "style",
    "summary",
    "table",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// Join every run below `root`.
pub(super) fn join(root: &Rc<Node>) {
    // Iterative: the depth of a page never becomes the depth of the stack.
    let mut pending = vec![Rc::clone(root)];
    while let Some(node) = pending.pop() {
        let mut children = node.children.borrow_mut();
        let mut joined: Vec<Rc<Node>> = Vec::with_capacity(children.len());
        for child in children.drain(..) {
            if !(joined.last()).is_some_and(|before| takes(before, &child)) {
                joined.push(child);
            }
        }
        pending.extend(joined.iter().cloned());
        *children = joined;
    }
}

/// Give `before` the text of `after`, when htmd reads the two as one element: the same inline
/// element, each around a text and nothing else.
fn takes(before: &Rc<Node>, after: &Rc<Node>) -> bool {
    let (
        NodeData::Element {
            name,
            attrs,
            template_contents,
            mathml_annotation_xml_integration_point: point,
        },
        NodeData::Element {
            name: next_name,
            attrs: next_attrs,
            template_contents: next_contents,
            mathml_annotation_xml_integration_point: next_point,
        },
    ) = (&before.data, &after.data)
    else {
        return false;
    };
    let same = name == next_name
        || matches!(
            (&*name.local, &*next_name.local),
            ("i", "em") | ("em", "i") | ("b", "strong") | ("strong", "b")
        );
    if !same || attrs != next_attrs || point != next_point || APART.contains(&&*name.local) {
        return false;
    }
    if template_contents.borrow().is_some() || next_contents.borrow().is_some() {
        return false;
    }
    let (inside, next_inside) = (before.children.borrow(), after.children.borrow());
    let ([inside], [next_inside]) = (inside.as_slice(), next_inside.as_slice()) else {
        return false;
    };
    let (NodeData::Text { contents }, NodeData::Text { contents: more }) =
        (&inside.data, &next_inside.data)
    else {
        return false;
    };
    contents.borrow_mut().push_tendril(&more.borrow());
    true
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::rc::Rc;

    use htmd::Node;
    use html5ever_038::tendril::TendrilSink as _;
    use markup5ever_rcdom::{NodeData, RcDom};

    use super::{APART, join};

    fn tree(source: &str) -> Rc<Node> {
        html5ever_038::parse_document(RcDom::default(), html5ever_038::ParseOpts::default())
            .one(source)
            .document
    }

    /// The elements and the texts of a tree, one per line.
    fn drawn(root: &Rc<Node>) -> String {
        let (mut out, mut pending) = (String::new(), vec![(Rc::clone(root), 0usize)]);
        while let Some((node, depth)) = pending.pop() {
            let _ = match &node.data {
                NodeData::Element { name, attrs, .. } => {
                    let attrs = attrs.borrow();
                    let held: Vec<&str> = attrs.iter().map(|attr| &*attr.value).collect();
                    writeln!(out, "{depth} <{}> {held:?}", &*name.local)
                }
                NodeData::Text { contents } => writeln!(out, "{depth} {:?}", &*contents.borrow()),
                _ => writeln!(out, "{depth}"),
            };
            let children = node.children.borrow();
            pending.extend(
                children
                    .iter()
                    .rev()
                    .map(|child| (Rc::clone(child), depth + 1)),
            );
        }
        out
    }

    /// htmd joins in place the runs of the tree it converts: both trees are the same after it,
    /// and so is the Markdown.
    fn joined_as_htmd_joins(source: &str) -> Result<(), String> {
        let (theirs, ours) = (tree(source), tree(source));
        join(&ours);
        let before = drawn(&ours);
        let converter = htmd::HtmlToMarkdown::new();
        let (by_htmd, by_us) = (
            converter.tree_to_markdown(&theirs),
            converter.tree_to_markdown(&ours),
        );
        if by_htmd != by_us {
            return Err(format!("{source}\n{by_htmd}\n--\n{by_us}"));
        }
        if drawn(&ours) != before {
            return Err(format!(
                "{source}: htmd had something left to join\n{before}"
            ));
        }
        (drawn(&theirs) == before)
            .then_some(())
            .ok_or_else(|| format!("{source}\n{}\n--\n{before}", drawn(&theirs)))
    }

    /// The rule is htmd's for every element, by its name: one htmd stops joining, or starts to,
    /// fails here.
    #[test]
    fn every_element_is_joined_or_left_as_htmd_does() {
        let inline = "abbr acronym audio b bdi bdo big blink canvas cite code custom-tag data del dfn \
                      em font i ins kbd label map mark meter nobr object output picture progress q rp \
                      rt ruby s samp slot small span strike strong sub sup time tt u unknown var video";
        for name in APART.iter().copied().chain(inline.split_whitespace()) {
            // What a script or a style holds is never converted.
            if !matches!(name, "script" | "style" | "head") {
                let pair = format!("<{name}>x</{name}><{name}>y</{name}><{name} id=z>z</{name}>");
                for around in ["div", "pre", "li", "td"] {
                    let body = format!("<table><tr><td><{around}>{pair}</{around}>");
                    joined_as_htmd_joins(&body).expect(name);
                }
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn a_run_is_joined_as_htmd_joins_it(
            units in proptest::collection::vec((0usize..9, 0usize..3, 0usize..6), 0..24)
        ) {
            let names = ["b", "strong", "i", "em", "span", "code", "a", "p", "x-y"];
            let mut body = String::from("<div>");
            for (name, attribute, inside) in units {
                let name = names[name];
                let attribute = ["", " class=c", " class=d"][attribute];
                let inside = ["x", " y ", "", "<u>z</u>", "x<br>", "* _z_"][inside];
                let _ = write!(body, "<{name}{attribute}>{inside}</{name}>");
            }
            joined_as_htmd_joins(&body).map_err(proptest::test_runner::TestCaseError::fail)?;
        }
    }
}
