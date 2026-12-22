// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Markup into a tree, under a budget.
//!
//! Every parse of this crate goes through here, so that reading a page costs in proportion to the
//! page: the parser is fed a piece at a time, what it builds and how deep it stands are read
//! between two pieces ([`Budget`]), and a page is read only when its whole tree costs a bounded
//! number of passes over it ([`weigh`]). It also stops between two pieces once nobody waits for
//! it ([`crate::stop`]).
//!
//! The depth is the real tree's. [`super::depth_guard`] refuses most deep pages before any parse,
//! on their text; what it takes for text and the parser for markup is refused here.

use std::rc::Rc;

use htmd::Node as RcNode;
use html5ever::driver;
use html5ever::tendril::TendrilSink as _;
use markup5ever_rcdom::NodeData;
use nika_types::extract::ExtractMode;
use scraper::{Html, HtmlTreeSink, Node};

use super::attributes::{MAX_ATTRIBUTES, crowded};
use super::counted::Counted;
use super::depth_guard::{MAX_HTML_DEPTH, nests_too_deep};
use super::runs::join;
use crate::{ExtractError, stop};

/// Elements the parser may build for one tag of the page, and beyond that.
const ELEMENTS_PER_TAG: usize = 4;
const SPARE_ELEMENTS: usize = 64 * 1024;

/// Bytes of attributes the tree may hold for one byte of the page, and beyond that.
const ATTRIBUTES_PER_BYTE: usize = 2;
const SPARE_ATTRIBUTES: usize = 1024 * 1024;

/// Elements, texts and comments a page may have built, [`ATTRIBUTES_PER_NODE`] attributes counting
/// as one: the tree takes near 600 MB then, and the conversion to Markdown 800 MB. The largest real
/// page measured, 16 MB, has 744,000.
const MAX_NODES: usize = 4_000_000;
const ATTRIBUTES_PER_NODE: usize = 4;

/// What reading the tree may cost for one byte of the page, and beyond that ([`weigh`]).
const WORK_PER_BYTE: usize = 64;
const SPARE_WORK: usize = 128 * 1024 * 1024;

/// What the finest cleaning of an article may cost for one byte of the page, and beyond that
/// ([`cleaning`]): under a second for a page of 400 KB.
const CLEANING_PER_BYTE: u64 = 512;
const SPARE_CLEANING: u64 = 512 * 1024 * 1024;

/// The blocks readability takes away or keeps by what they hold, and the ones it reads below them.
const WEIGHED: &[&str] = &["div", "fieldset", "form", "table", "ul"];
const READ_BELOW: &[&str] = &[
    "blockquote",
    "div",
    "dl",
    "img",
    "li",
    "ol",
    "p",
    "pre",
    "span",
    "table",
    "td",
    "ul",
];

/// What one node costs a walk beside its bytes.
pub(super) const NODE_WORK: usize = 16;

/// Bytes of the page between two counts, few enough that one never comes long after the budget is
/// spent. A piece ends with a tag when one ends near.
const PIECE: usize = 64;
const LONG_PIECE: usize = 4096;

/// Levels of a page, and the elements the parser adds around one the depth guard admitted at its
/// limit.
const MAX_DEPTH: usize = MAX_HTML_DEPTH + 8;

/// Nodes the parser creates between two readings of the depth, each a walk up to the root.
pub(super) const DEPTH_EVERY: usize = 64;

/// The nodes, the elements and the attributes a page may still have built, and the steps its
/// parser may still take to move nodes among their siblings.
pub(super) struct Budget {
    nodes: usize,
    elements: usize,
    attributes: usize,
    moves: usize,
}

impl Budget {
    fn of(source: &str) -> Self {
        let tags = (source.as_bytes().windows(2))
            .filter(|pair| pair[0] == b'<' && pair[1].is_ascii_alphabetic())
            .count();
        Self {
            nodes: MAX_NODES,
            elements: tags * ELEMENTS_PER_TAG + SPARE_ELEMENTS,
            attributes: source.len() * ATTRIBUTES_PER_BYTE + SPARE_ATTRIBUTES,
            moves: work_of(source),
        }
    }

    /// Take one element holding `attributes` of that many `bytes`. `false` once the budget is
    /// spent.
    pub(super) fn element(&mut self, attributes: usize, bytes: usize) -> bool {
        take(&mut self.nodes, 1 + attributes / ATTRIBUTES_PER_NODE)
            & take(&mut self.elements, 1)
            & take(&mut self.attributes, bytes)
    }

    /// Take one text or one comment. `false` once the budget is spent.
    pub(super) fn node(&mut self) -> bool {
        take(&mut self.nodes, 1)
    }

    /// Take the steps of finding a node among `siblings`. `false` once the budget is spent.
    pub(super) fn moved(&mut self, siblings: usize) -> bool {
        take(&mut self.moves, siblings)
    }

    /// Why a page that spent it is not read.
    pub(super) fn refusal(&self, source: &str) -> String {
        if self.nodes == 0 {
            return format!(
                "it holds more than {MAX_NODES} elements and texts: read it with `mode: raw`"
            );
        }
        multiplies(source)
    }
}

/// Take `some` of what is `left`, all of it when that is less: `false` then.
fn take(left: &mut usize, some: usize) -> bool {
    let within = some <= *left;
    *left = left.saturating_sub(some);
    within
}

/// What reading the tree of `source` may cost.
fn work_of(source: &str) -> usize {
    source.len() * WORK_PER_BYTE + SPARE_WORK
}

/// Why a page is not read: its markup multiplies.
fn multiplies(source: &str) -> String {
    format!(
        "its markup makes the parser build far more than the page holds ({} bytes): read it with \
         `mode: raw`",
        source.len()
    )
}

/// Why a page is not read: a tag holds too many attributes.
fn crowds() -> String {
    format!("one of its tags holds more than {MAX_ATTRIBUTES} attributes: read it with `mode: raw`")
}

/// `source`, a piece at a time.
fn pieces(source: &str) -> impl Iterator<Item = &str> {
    let mut rest = source;
    std::iter::from_fn(move || {
        let long = rest.floor_char_boundary(LONG_PIECE);
        let end = (rest.as_bytes()[..long].iter().enumerate().skip(PIECE))
            .find(|(_, byte)| **byte == b'>')
            .map_or(long, |(at, _)| at + 1);
        let (piece, after) = rest.split_at(end);
        rest = after;
        (!piece.is_empty()).then_some(piece)
    })
}

/// Feed `source` to `parser`. The tree holds what was read before a refusal.
fn build(
    mut parser: driver::Parser<HtmlTreeSink>,
    source: &str,
    mut budget: Budget,
) -> (Html, Option<String>) {
    let (mut counted, mut refused) = (0, None);
    // `<html>` and `<body>`, which take the attributes of every other tag of theirs.
    let mut gathering = Vec::new();
    for piece in pieces(source) {
        if stop::asked() {
            refused = Some(stop::REASON.to_owned());
            break;
        }
        parser.process(piece.into());
        let html = parser.tokenizer.sink.sink.0.borrow();
        let built = html.tree.values().len();
        let mut within = true;
        for node in html.tree.nodes().rev().take(built - counted) {
            let Some(element) = node.value().as_element() else {
                within &= budget.node();
                continue;
            };
            let held = element
                .attrs()
                .map(|(name, value)| name.len() + value.len());
            within &= budget.element(element.attrs.len(), held.sum());
            if gathering.len() < 2 && matches!(element.name(), "html" | "body") {
                gathering.push(node.id());
            }
        }
        let deep = built / DEPTH_EVERY != counted / DEPTH_EVERY
            && (html.tree.nodes().next_back())
                .is_some_and(|last| last.ancestors().nth(MAX_DEPTH).is_some());
        let gathered = (gathering.iter().filter_map(|id| html.tree.get(*id)))
            .filter_map(|node| node.value().as_element())
            .any(|element| element.attrs.len() > MAX_ATTRIBUTES);
        counted = built;
        if deep || gathered || !within {
            refused = Some(if deep {
                nests_too_deep()
            } else if gathered {
                multiplies(source)
            } else {
                budget.refusal(source)
            });
            break;
        }
    }
    (parser.finish(), refused)
}

/// The tree of a page an entry of this crate already admitted ([`admitted`]). Once nobody waits
/// for it, it holds what was read until then.
pub(crate) fn document(body: &str) -> Html {
    build(document_parser(), body, Budget::of(body)).0
}

/// The tree of a piece of markup, or `None` when it is not read ([`Budget`]).
pub(crate) fn fragment(source: &str) -> Option<Html> {
    let sink = HtmlTreeSink::new(Html::new_fragment());
    let body = html5ever::QualName::new(None, html5ever::ns!(html), html5ever::local_name!("body"));
    let parser =
        driver::parse_fragment(sink, driver::ParseOpts::default(), body, Vec::new(), false);
    let (tree, refused) = build(parser, source, Budget::of(source));
    refused.is_none().then_some(tree)
}

fn document_parser() -> driver::Parser<HtmlTreeSink> {
    let sink = HtmlTreeSink::new(Html::new_document());
    driver::parse_document(sink, driver::ParseOpts::default())
}

/// The tree of a page, which every mode reads: refused when the page nests too deep, when its
/// markup multiplies, or when reading its tree would cost out of proportion to its size.
pub(crate) fn admitted(body: &str, mode: ExtractMode) -> Result<Html, ExtractError> {
    super::guard_depth(body, mode)?;
    if crowded(body, MAX_ATTRIBUTES) {
        return Err(ExtractError::Html {
            mode,
            reason: crowds(),
        });
    }
    let (tree, refused) = build(document_parser(), body, Budget::of(body));
    if let Some(reason) = refused {
        return Err(ExtractError::Html { mode, reason });
    }
    judge(weight(&tree), body, mode)?;
    Ok(tree)
}

/// The tree readability builds of a page, and whether its finest cleaning costs in proportion to
/// the page ([`cleaning`]): nothing ends readability once it started.
///
/// Readability parses as a browser without scripts does: what a `<noscript>` holds is markup to
/// it and text to [`document`], so the page is admitted again here, on the tree it will have.
pub(crate) fn scorable(page: &str) -> Result<(Html, bool), ExtractError> {
    let mode = ExtractMode::Article;
    let mut opts = driver::ParseOpts::default();
    opts.tree_builder.scripting_enabled = false;
    let sink = HtmlTreeSink::new(Html::new_document());
    let (tree, refused) = build(driver::parse_document(sink, opts), page, Budget::of(page));
    if let Some(reason) = refused {
        return Err(ExtractError::Html { mode, reason });
    }
    judge(weight(&tree), page, mode)?;
    let most = page.len() as u64 * CLEANING_PER_BYTE + SPARE_CLEANING;
    let (cleaned, merged) = cleaning(&tree);
    if merged > most {
        return Err(ExtractError::Html {
            mode,
            reason: format!(
                "its nested elements hold too many attributes to find the article of a page of {} \
                 bytes: read it with `mode: markdown` or `mode: text`",
                page.len()
            ),
        });
    }
    Ok((tree, cleaned <= most))
}

/// What readability reads again of a tree once it found the article. To clean it, it weighs each
/// block of [`WEIGHED`] by the text of each block of [`READ_BELOW`] that stands below it: a node
/// is read once per pair of the two around it. Then it gives an element the attributes of those
/// around it, each looked for among all it already has.
fn cleaning(tree: &Html) -> (u64, u64) {
    let (mut cleaned, mut merged) = (0u64, 0u64);
    // Each node with the blocks, the pairs and the attributes around it.
    let mut pending = vec![(tree.tree.root(), 0u64, 0u64, 0u64)];
    while let Some((node, mut blocks, mut pairs, mut held)) = pending.pop() {
        let mut bytes = NODE_WORK;
        match node.value() {
            Node::Text(text) => bytes += text.len(),
            Node::Element(element) => {
                blocks += u64::from(WEIGHED.contains(&element.name()));
                pairs += u64::from(READ_BELOW.contains(&element.name())) * blocks;
                held += element.attrs.len() as u64;
                merged = merged.saturating_add(held.saturating_mul(element.attrs.len() as u64));
            }
            _ => {}
        }
        cleaned = cleaned.saturating_add(pairs.saturating_mul(bytes as u64));
        pending.extend(node.children().map(|child| (child, blocks, pairs, held)));
    }
    (cleaned, merged)
}

/// What [`weigh`] says of a page.
fn weight(tree: &Html) -> (usize, usize) {
    weigh(
        tree.tree.root(),
        |node, below| below.extend(node.children()),
        |node| match node.value() {
            Node::Text(text) => text.len(),
            Node::Element(element) => element.attrs().map(|(_, value)| value.len()).sum(),
            _ => 0,
        },
    )
}

/// The depth of a tree, and what reading it costs when every element reads all that stands
/// below it: each node once per element around it, its bytes and [`NODE_WORK`].
fn weigh<N>(
    root: N,
    below: impl Fn(&N, &mut Vec<N>),
    bytes: impl Fn(&N) -> usize,
) -> (usize, usize) {
    // Iterative: the depth of a page never becomes the depth of the stack.
    let (mut level, mut next) = (vec![root], Vec::new());
    let (mut depth, mut work) = (0usize, 0usize);
    while !level.is_empty() {
        let own: usize = level.iter().map(|node| NODE_WORK + bytes(node)).sum();
        work = work.saturating_add(own.saturating_mul(depth));
        for node in &level {
            below(node, &mut next);
        }
        level.clear();
        std::mem::swap(&mut level, &mut next);
        depth += 1;
    }
    (depth, work)
}

fn judge(
    (depth, work): (usize, usize),
    source: &str,
    mode: ExtractMode,
) -> Result<(), ExtractError> {
    if depth > MAX_DEPTH {
        return Err(ExtractError::Html {
            mode,
            reason: nests_too_deep(),
        });
    }
    if work > work_of(source) {
        return Err(ExtractError::Html {
            mode,
            reason: format!(
                "it holds too much markup inside deeply nested elements for a page of {} bytes: \
                 read it with `mode: raw`",
                source.len()
            ),
        });
    }
    Ok(())
}

/// The tree htmd converts, under the same budget.
pub(super) fn for_markdown(source: &str, mode: ExtractMode) -> Result<Rc<RcNode>, ExtractError> {
    let sink = Counted::new(Budget::of(source));
    let mut parser = html5ever_038::parse_document(sink, html5ever_038::ParseOpts::default());
    let refused = |reason: String| Err(ExtractError::Html { mode, reason });
    if crowded(source, MAX_ATTRIBUTES) {
        return refused(crowds());
    }
    for piece in pieces(source) {
        if stop::asked() {
            return refused(stop::REASON.to_owned());
        }
        parser.process(piece.into());
        let sink = &parser.tokenizer.sink.sink;
        if sink.deeper_than(MAX_DEPTH) {
            return refused(nests_too_deep());
        }
        if let Some(reason) = sink.refusal(source) {
            return refused(reason);
        }
    }
    let Some(root) = parser.finish() else {
        return refused(multiplies(source));
    };
    let weight = weigh(
        Rc::clone(&root),
        |node, below| below.extend(node.children.borrow().iter().cloned()),
        |node| match &node.data {
            NodeData::Text { contents } => contents.borrow().len(),
            NodeData::Element { attrs, .. } => {
                (attrs.borrow().iter()).map(|attr| attr.value.len()).sum()
            }
            _ => 0,
        },
    );
    judge(weight, source, mode)?;
    if blank_lines(&root) > work_of(source) {
        return refused(format!(
            "its `<pre>` and `<code>` hold too many blank lines for a page of {} bytes: read it \
             with `mode: text`",
            source.len()
        ));
    }
    join(&root);
    Ok(root)
}

/// What htmd reads again of the blank lines of a `<pre>` or a `<code>`: before it writes an
/// element, all those that end what it wrote.
fn blank_lines(root: &Rc<RcNode>) -> usize {
    let (mut run, mut read) = (0usize, 0usize);
    let mut pending = vec![(Rc::clone(root), false)];
    while let Some((node, mut kept)) = pending.pop() {
        match &node.data {
            NodeData::Text { contents } => {
                let text = contents.borrow();
                let ending = text.len() - text.trim_end_matches('\n').len();
                run = match (kept, ending == text.len()) {
                    (true, true) => run + ending,
                    (true, false) => ending,
                    // Elsewhere a line break is written as a space.
                    (false, _) => 0,
                };
            }
            NodeData::Element { name, .. } => {
                read = read.saturating_add(run);
                kept |= matches!(&*name.local, "code" | "pre");
            }
            _ => {}
        }
        let children = node.children.borrow();
        pending.extend((children.iter().rev()).map(|child| (Rc::clone(child), kept)));
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal<T>(read: Result<T, ExtractError>) -> String {
        read.err()
            .map(|refusal| refusal.to_string())
            .unwrap_or_default()
    }

    /// The tree is judged on its depth and on its cost, each at its limit.
    #[test]
    fn a_tree_is_judged_at_its_limits() {
        let judged = |depth, work| refusal(judge((depth, work), "", ExtractMode::Text));
        assert_eq!(judged(MAX_DEPTH, SPARE_WORK), "");
        assert!(judged(MAX_DEPTH + 1, 0).contains("2048-level cap"));
        assert!(judged(1, SPARE_WORK + 1).contains("too much markup"));
    }

    /// Four attributes count as one node, and the refusal says which part of the budget is spent.
    #[test]
    fn a_budget_says_what_was_spent() {
        let mut budget = Budget::of("<p>");
        assert!((0..MAX_NODES).all(|_| budget.node()) && !budget.node());
        assert!(budget.refusal("<p>").contains("4000000 elements and texts"));
        let mut budget = Budget::of("<p>");
        let elements = ELEMENTS_PER_TAG + SPARE_ELEMENTS;
        assert!((0..elements).all(|_| budget.element(0, 0)) && !budget.element(0, 0));
        assert!(budget.refusal("<p>").contains("build far more"));
        let mut budget = Budget::of("<p>");
        assert!(!budget.element(MAX_NODES * ATTRIBUTES_PER_NODE, 0));
        assert!(budget.refusal("<p>").contains("4000000 elements and texts"));
        assert!(!Budget::of("<p>").element(0, SPARE_ATTRIBUTES + 7));
    }

    /// A page past the number of nodes is refused while it is built, by both parsers: elements,
    /// texts and comments count, and a text that goes on is one.
    #[test]
    fn the_nodes_of_a_page_are_counted_while_it_is_built() {
        let few = || Budget {
            nodes: 9,
            ..Budget::of("")
        };
        let built = |source: &str| {
            let (_, refused) = build(document_parser(), source, few());
            let opts = html5ever_038::ParseOpts::default();
            let mut parser = html5ever_038::parse_document(Counted::new(few()), opts);
            parser.process(source.into());
            [refused, parser.tokenizer.sink.sink.refusal(source)]
        };
        // `<html>`, `<head>` and `<body>` take three, the document one more of the first parser.
        assert_eq!(built("<p>a<p>b"), [None, None]);
        assert_eq!(
            built(&format!("<p>{}", "a\n&amp;".repeat(50))),
            [None, None]
        );
        for source in [
            "<p>a<p>b<p>c<p>d",
            "<!----><!----><!----><!----><!----><!----><!----><!----><!----><!---->",
            "<p a b c d e f g h i j k l m n o p q r s t u v w x>",
        ] {
            for refused in built(source) {
                let refusal = refused.expect(source);
                assert!(refusal.contains("elements and texts"), "{refusal}");
            }
        }
    }

    /// The runs of an inline element are joined before htmd reads the tree.
    #[test]
    fn runs_are_joined_before_the_conversion() {
        let root = for_markdown("<b>a</b><b>b</b><b>c</b>", ExtractMode::Markdown).expect("a tree");
        let (mut runs, mut pending) = (0, vec![Rc::clone(&root)]);
        while let Some(node) = pending.pop() {
            if let NodeData::Element { name, .. } = &node.data {
                runs += usize::from(&*name.local == "b");
            }
            pending.extend(node.children.borrow().iter().cloned());
        }
        assert_eq!(runs, 1);
    }

    /// The cost of cleaning counts a text once per pair of blocks around it, and an attribute once
    /// per attribute of the elements around it.
    #[test]
    fn the_cost_of_cleaning_is_counted_by_pairs() {
        let cost = |page: &str| cleaning(&document(page));
        let (word, block) = ((NODE_WORK + 4) as u64, NODE_WORK as u64);
        // One block, and itself below it: a pair. Two: three pairs around the word.
        assert_eq!(cost("<div>word"), (word + block, 0));
        assert_eq!(cost("<div><div>word"), (3 * word + 3 * block + block, 0));
        // A quote is read and never weighed, a section neither.
        assert_eq!(cost("<blockquote><section>word"), (0, 0));
        assert_eq!(cost("<section a b><p c>word").1, 2 * 2 + 3);
    }
}
