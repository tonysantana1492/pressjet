//! The document as html5ever parses it, flattened into a list of elements.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use html5ever::serialize::{SerializeOpts, TraversalScope, serialize};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{ElementFlags, NodeOrText, Quirks, QuirksMode, TreeSink};
use html5ever::{Attribute, ExpandedName, ParseOpts, QualName, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom, SerializableHandle};

/// A child of an element: another element, by index, or text.
#[derive(Clone, Debug)]
pub enum Child {
    Element(usize),
    Text(String),
}

#[derive(Clone, Debug, Default)]
pub struct Element {
    /// The tag name in lower case; empty for the document itself.
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub parent: Option<usize>,
    pub svg: Option<Result<String, &'static str>>,
    /// The previous sibling that is an element.
    pub previous: Option<usize>,
    pub children: Vec<Child>,
}

impl Element {
    pub(crate) fn is_image(&self) -> bool {
        self.name == "img" || self.svg.is_some()
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// The deepest element nesting the compiler accepts, counting `<html>` as the first level.
///
/// The document is walked, styled and turned into a native layout level by level, so a bound on
/// nesting keeps the work and the stack it uses proportional to the size of a reasonable page.
pub const MAXIMUM_DEPTH: usize = 512;

/// Why the markup was refused before it became a list of elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The HTML nests elements beyond [`MAXIMUM_DEPTH`].
    TooDeep,
    /// The parser would create far more nodes than the size of the markup explains.
    TooManyElements,
}

/// The parser stops once its tree is this deep. The guard is only a little looser than
/// [`MAXIMUM_DEPTH`] and stops work on markup that is past the real limit; the exact limit is
/// checked while the elements are listed.
///
/// Note for a parser sink of our own: depth here is the depth of nodes already attached, and
/// `<template>` contents start again at zero. What makes the tree builder slow is the number of
/// open elements, so such a sink must count the parser's open-element stack itself.
const PARSER_DEPTH_GUARD: usize = MAXIMUM_DEPTH + 64;

/// How much markup the parser reads between checks of the guards. Small, so that work a chunk
/// can cause (for example elements the tree builder re-opens) stays small.
const PARSE_CHUNK: usize = 512;

/// A node count a document of `bytes` bytes may reach: the elements a page of that size can
/// explain, plus a fixed allowance for the implied ones.
fn node_budget(bytes: usize) -> usize {
    bytes / 2 + 10_000
}

/// Hashes a node address; node addresses are already well spread.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*byte);
        }
    }

    fn write_usize(&mut self, value: usize) {
        self.0 = (value as u64 >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// What made the parser stop, shared with the sink that notices it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    No,
    Deep,
    Many,
}

/// Builds the tree with `RcDom`, remembers how deep each attached node sits and how many nodes
/// were created, and reports when either guard trips so the caller can stop feeding the parser.
/// Bounded this way: the depth of the tree the parser has built (to [`PARSER_DEPTH_GUARD`]) and
/// the number of nodes it creates, including elements it re-opens (to [`node_budget`]). Both are
/// checked between chunks of [`PARSE_CHUNK`] bytes.
struct GuardedDom {
    dom: RcDom,
    stop: Rc<Cell<Stop>>,
    depths: RefCell<HashMap<usize, usize, BuildHasherDefault<AddressHasher>>>,
    created: Cell<usize>,
    budget: usize,
}

impl GuardedDom {
    fn depth_of(&self, node: &Handle) -> usize {
        self.depths.borrow().get(&(Rc::as_ptr(node) as usize)).copied().unwrap_or(0)
    }

    /// Records a node that was just attached at `depth` levels below the root.
    fn attach(&self, child: &NodeOrText<Handle>, depth: usize) {
        if let NodeOrText::AppendNode(node) = child
            && matches!(node.data, NodeData::Element { .. })
        {
            self.depths.borrow_mut().insert(Rc::as_ptr(node) as usize, depth);
            if depth > PARSER_DEPTH_GUARD {
                self.stop.set(Stop::Deep);
            }
        }
    }

    fn created(&self) {
        let count = self.created.get() + 1;

        self.created.set(count);
        if count > self.budget && self.stop.get() == Stop::No {
            self.stop.set(Stop::Many);
        }
    }
}

impl TreeSink for GuardedDom {
    type Handle = Handle;
    type Output = RcDom;
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) -> RcDom {
        self.dom
    }

    fn parse_error(&self, message: Cow<'static, str>) {
        self.dom.parse_error(message);
    }

    fn get_document(&self) -> Handle {
        self.dom.get_document()
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> ExpandedName<'a> {
        self.dom.elem_name(target)
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        self.created();
        self.dom.create_element(name, attrs, flags)
    }

    fn create_comment(&self, text: StrTendril) -> Handle {
        self.created();
        self.dom.create_comment(text)
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> Handle {
        self.created();
        self.dom.create_pi(target, data)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        self.attach(&child, self.depth_of(parent) + 1);
        self.dom.append(parent, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        previous: &Handle,
        child: NodeOrText<Handle>,
    ) {
        let has_parent = {
            let parent = element.parent.take();
            let has_parent = parent.is_some();

            element.parent.set(parent);
            has_parent
        };
        let depth = if has_parent { self.depth_of(element) } else { self.depth_of(previous) + 1 };

        self.attach(&child, depth);
        self.dom.append_based_on_parent_node(element, previous, child);
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        self.dom.append_doctype_to_document(name, public_id, system_id);
    }

    fn mark_script_already_started(&self, node: &Handle) {
        self.dom.mark_script_already_started(node);
    }

    fn pop(&self, node: &Handle) {
        // An element that has left the stack of open elements gets no more children, so its depth
        // is no longer needed (a missing one reads as zero, which can only under-count).
        self.depths.borrow_mut().remove(&(Rc::as_ptr(node) as usize));
        self.dom.pop(node);
    }

    fn get_template_contents(&self, target: &Handle) -> Handle {
        let contents = self.dom.get_template_contents(target);

        self.depths.borrow_mut().insert(Rc::as_ptr(&contents) as usize, 0);
        contents
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        self.dom.same_node(x, y)
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.dom.set_quirks_mode(mode);
    }

    fn append_before_sibling(&self, sibling: &Handle, child: NodeOrText<Handle>) {
        self.attach(&child, self.depth_of(sibling));
        self.dom.append_before_sibling(sibling, child);
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        self.dom.add_attrs_if_missing(target, attrs);
    }

    fn associate_with_form(
        &self,
        target: &Handle,
        form: &Handle,
        nodes: (&Handle, Option<&Handle>),
    ) {
        self.dom.associate_with_form(target, form, nodes);
    }

    fn remove_from_parent(&self, target: &Handle) {
        self.dom.remove_from_parent(target);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let depth = self.depth_of(new_parent) + 1;

        for child in node.children.borrow().iter() {
            self.depths.borrow_mut().insert(Rc::as_ptr(child) as usize, depth);
        }
        self.dom.reparent_children(node, new_parent);
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Handle) -> bool {
        self.dom.is_mathml_annotation_xml_integration_point(handle)
    }

    fn set_current_line(&self, line_number: u64) {
        self.dom.set_current_line(line_number);
    }

    fn allow_declarative_shadow_roots(&self, intended_parent: &Handle) -> bool {
        self.dom.allow_declarative_shadow_roots(intended_parent)
    }

    fn attach_declarative_shadow(
        &self,
        location: &Handle,
        template: &Handle,
        attrs: &[Attribute],
    ) -> bool {
        self.dom.attach_declarative_shadow(location, template, attrs)
    }

    fn maybe_clone_an_option_into_selectedcontent(&self, option: &Handle) {
        self.dom.maybe_clone_an_option_into_selectedcontent(option);
    }
}

/// Reads the markup in chunks and stops as soon as either guard trips. Also returns how many
/// bytes of the markup were fed to the parser.
fn build_tree(html: &str) -> (Result<RcDom, Refusal>, usize) {
    let stop = Rc::new(Cell::new(Stop::No));
    let mut parser = parse_document(
        GuardedDom {
            dom: RcDom::default(),
            stop: stop.clone(),
            depths: RefCell::default(),
            created: Cell::new(0),
            budget: node_budget(html.len()),
        },
        ParseOpts::default(),
    )
    .from_utf8();
    let mut fed = 0;

    for chunk in html.as_bytes().chunks(PARSE_CHUNK) {
        parser.process(chunk.into());
        fed += chunk.len();
        match stop.get() {
            Stop::No => {}
            Stop::Deep => return (Err(Refusal::TooDeep), fed),
            Stop::Many => return (Err(Refusal::TooManyElements), fed),
        }
    }

    (Ok(parser.finish()), fed)
}

/// Parses HTML the way a browser does and lists its elements; element 0 is the document.
pub fn parse(html: &str) -> Result<(Vec<Element>, bool), Refusal> {
    let dom = build_tree(html).0?;
    let mut elements = vec![Element::default()];
    let quirks = dom.quirks_mode.get() == Quirks;
    let children: Vec<Handle> = dom.document.children.borrow().clone();

    visit_all(children, &mut elements)?;

    Ok((elements, quirks))
}

/// Flattens the nodes in document order with an explicit stack, so the depth of the markup never
/// reaches the call stack. Elements nested beyond [`MAXIMUM_DEPTH`] stop the walk.
fn visit_all(roots: Vec<Handle>, elements: &mut Vec<Element>) -> Result<(), Refusal> {
    // Each entry is a node, the element that holds it and the level of that element's children.
    let mut pending: Vec<(Handle, usize, usize)> =
        roots.into_iter().rev().map(|handle| (handle, 0, 1)).collect();

    while let Some((handle, parent, depth)) = pending.pop() {
        match &handle.data {
            NodeData::Text { contents } => {
                let text = contents.borrow().to_string();

                elements[parent].children.push(Child::Text(text));
            }
            NodeData::Element { name, attrs, .. } => {
                if depth > MAXIMUM_DEPTH {
                    return Err(Refusal::TooDeep);
                }
                let index = elements.len();
                let previous =
                    elements[parent].children.iter().rev().find_map(|child| match child {
                        Child::Element(index) => Some(*index),
                        Child::Text(_) => None,
                    });
                let mut attributes: Vec<(String, String)> = attrs
                    .borrow()
                    .iter()
                    .map(|attribute| {
                        (attribute.name.local.to_string(), attribute.value.to_string())
                    })
                    .collect();

                let svg = (&*name.local == "svg" && &*name.ns == "http://www.w3.org/2000/svg")
                    .then(|| inline_svg(&handle, &attributes));
                let skip_children = svg.is_some();
                if skip_children
                    && !attributes.iter().any(|(name, _)| name == "title")
                    && let Some(title) = svg_title(&handle)
                {
                    attributes.push(("title".to_owned(), title));
                }
                elements.push(Element {
                    name: name.local.to_string().to_ascii_lowercase(),
                    attributes,
                    svg,
                    parent: Some(parent),
                    previous,
                    children: Vec::new(),
                });
                elements[parent].children.push(Child::Element(index));

                if skip_children {
                    continue;
                }
                // Pushed in reverse so the first child is visited next.
                let children = handle.children.borrow();

                pending
                    .extend(children.iter().rev().map(|child| (child.clone(), index, depth + 1)));
            }
            _ => {}
        }
    }

    Ok(())
}

fn inline_svg(handle: &Handle, attributes: &[(String, String)]) -> Result<String, &'static str> {
    let mut pending = vec![(handle.clone(), 0)];
    let mut visited = 0;
    while let Some((node, depth)) = pending.pop() {
        visited += 1;
        if visited > 512 || depth > 24 {
            return Err("Inline SVG is too complex");
        }
        if let NodeData::Element { name, attrs, .. } = &node.data {
            if matches!(name.local.as_ref(), "image" | "text" | "foreignObject" | "script") {
                return Err("Inline SVG supports self-contained shapes and paths");
            }
            if attrs
                .borrow()
                .iter()
                .any(|attr| &*attr.name.local == "href" && !attr.value.starts_with('#'))
            {
                return Err("Inline SVG references must point to an element inside the SVG");
            }
        }
        pending.extend(node.children.borrow().iter().cloned().map(|child| (child, depth + 1)));
    }
    let mut bytes = Vec::new();
    serialize(
        &mut bytes,
        &SerializableHandle::from(handle.clone()),
        SerializeOpts { traversal_scope: TraversalScope::IncludeNode, ..Default::default() },
    )
    .map_err(|_| "Could not read the inline SVG")?;
    if bytes.len() > 128 * 1024 {
        return Err("Inline SVG exceeds 128 KiB");
    }
    let mut markup = String::from_utf8(bytes).map_err(|_| "Could not read the inline SVG")?;
    if !attributes.iter().any(|(name, _)| name == "xmlns") {
        markup.insert_str(4, r#" xmlns="http://www.w3.org/2000/svg""#);
    }
    Ok(markup)
}

fn svg_title(handle: &Handle) -> Option<String> {
    let root_children = handle.children.borrow();
    let title = root_children.iter().find(
        |child| matches!(&child.data, NodeData::Element { name, .. } if &*name.local == "title"),
    )?;
    let title: String = title
        .children
        .borrow()
        .iter()
        .filter_map(|child| match &child.data {
            NodeData::Text { contents } => Some(contents.borrow().to_string()),
            _ => None,
        })
        .collect();
    (!title.trim().is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::{Refusal, build_tree, node_budget};

    #[test]
    fn deep_markup_stops_the_parser_long_before_the_end() {
        let html = "<div>".repeat(100_000);
        let (result, fed) = build_tree(&html);

        assert_eq!(result.err(), Some(Refusal::TooDeep));
        assert!(fed < html.len() / 100, "fed {fed} of {} bytes", html.len());
    }

    #[test]
    fn markup_that_creates_too_many_nodes_stops_the_parser() {
        let setup: String = (0..500).map(|number| format!("<b x={number}>")).collect();
        let html = format!("<p>{setup}{}", "<p>x".repeat(20_000));
        let (result, fed) = build_tree(&html);

        assert_eq!(result.err(), Some(Refusal::TooManyElements));
        assert!(fed < html.len() / 2, "fed {fed} of {} bytes", html.len());
        assert!(node_budget(html.len()) < 100_000);
    }
}
