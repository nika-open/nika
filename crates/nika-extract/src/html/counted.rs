// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tree htmd converts, counted while it is built.
//!
//! [`RcDom`] finds a node among its siblings by reading them one after the other, so what a page
//! makes the parser move is charged to its [`Budget`] beside what it makes it build.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use html5ever_038::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever_038::tendril::StrTendril;
use html5ever_038::{Attribute, QualName};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use super::tree::{Budget, DEPTH_EVERY, NODE_WORK};

/// The node above `node`.
pub(super) fn parent(node: &Handle) -> Option<Handle> {
    // The cell gives its content by value: it is taken and put back.
    let held = node.parent.take();
    let parent = held.as_ref().and_then(std::rc::Weak::upgrade);
    node.parent.set(held);
    parent
}

/// [`RcDom`] under a [`Budget`].
pub(super) struct Counted {
    dom: RcDom,
    budget: RefCell<Budget>,
    spent: Cell<bool>,
    /// The element created last, and how many were since its depth was read.
    last: RefCell<Option<Handle>>,
    unread: Cell<usize>,
}

impl Counted {
    pub(super) fn new(budget: Budget) -> Self {
        Self {
            dom: RcDom::default(),
            budget: RefCell::new(budget),
            spent: Cell::new(false),
            last: RefCell::new(None),
            unread: Cell::new(0),
        }
    }

    /// Why the tree is not to be read, once the page went past its budget.
    pub(super) fn refusal(&self, source: &str) -> Option<String> {
        (self.spent.get()).then(|| self.budget.borrow().refusal(source))
    }

    fn take(&self, within: bool) {
        if !within {
            self.spent.set(true);
        }
    }

    /// Whether the page nests past `most` levels, read on the element created last, once in
    /// [`DEPTH_EVERY`] elements.
    pub(super) fn deeper_than(&self, most: usize) -> bool {
        if self.unread.get() < DEPTH_EVERY {
            return false;
        }
        self.unread.set(0);
        let last = self.last.borrow().clone();
        std::iter::successors(last, parent).nth(most).is_some()
    }

    /// Charge finding `node` among the children of its parent.
    fn moves(&self, node: &Handle) {
        if let Some(parent) = parent(node) {
            let siblings = parent.children.borrow().len();
            self.take(self.budget.borrow_mut().moved(siblings));
        }
    }
}

impl TreeSink for Counted {
    type Handle = Handle;
    /// The document, or `None` past the budget.
    type Output = Option<Handle>;
    type ElemName<'a>
        = <RcDom as TreeSink>::ElemName<'a>
    where
        Self: 'a;

    fn finish(self) -> Self::Output {
        (!self.spent.get()).then(|| Rc::clone(&self.dom.document))
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        let held = (attrs.iter())
            .map(|attr| attr.name.local.len() + attr.value.len())
            .sum();
        self.take(self.budget.borrow_mut().element(attrs.len(), held));
        let element = self.dom.create_element(name, attrs, flags);
        *self.last.borrow_mut() = Some(Rc::clone(&element));
        self.unread.set(self.unread.get() + 1);
        element
    }

    fn append_before_sibling(&self, sibling: &Handle, child: NodeOrText<Handle>) {
        self.moves(sibling);
        if let NodeOrText::AppendNode(node) = &child {
            self.moves(node);
        }
        self.dom.append_before_sibling(sibling, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        prev_element: &Handle,
        child: NodeOrText<Handle>,
    ) {
        self.moves(element);
        self.dom
            .append_based_on_parent_node(element, prev_element, child);
    }

    fn remove_from_parent(&self, target: &Handle) {
        self.moves(target);
        self.dom.remove_from_parent(target);
    }

    // `maybe_clone_an_option_into_selectedcontent` keeps the trait's default, which does nothing:
    // so does `RcDom`'s, which looks for a `<selectedcontent>` it never finds, but only after it
    // read the whole `<select>` once per option.

    fn parse_error(&self, msg: Cow<'static, str>) {
        // Nobody reads them, and a page may have one per tag.
        drop(msg);
    }

    fn get_document(&self) -> Handle {
        self.dom.get_document()
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> Self::ElemName<'a> {
        self.dom.elem_name(target)
    }

    fn create_comment(&self, text: StrTendril) -> Handle {
        self.take(self.budget.borrow_mut().node());
        self.dom.create_comment(text)
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> Handle {
        self.take(self.budget.borrow_mut().node());
        self.dom.create_pi(target, data)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        // A text after a text is one with it.
        let joins = (parent.children.borrow().last())
            .is_some_and(|last| matches!(last.data, NodeData::Text { .. }));
        if matches!(child, NodeOrText::AppendText(_)) && !joins {
            self.take(self.budget.borrow_mut().node());
        }
        self.dom.append(parent, child);
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        self.dom
            .append_doctype_to_document(name, public_id, system_id);
    }

    fn get_template_contents(&self, target: &Handle) -> Handle {
        self.dom.get_template_contents(target)
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        self.dom.same_node(x, y)
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.dom.set_quirks_mode(mode);
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        // Every tag of `<html>` and `<body>` is compared with all that the ones before it gave.
        if let NodeData::Element { attrs: held, .. } = &target.data {
            let compared = held.borrow().len() + attrs.len();
            self.take(self.budget.borrow_mut().moved(compared * NODE_WORK));
        }
        self.dom.add_attrs_if_missing(target, attrs);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        self.dom.reparent_children(node, new_parent);
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Handle) -> bool {
        self.dom.is_mathml_annotation_xml_integration_point(handle)
    }
}
