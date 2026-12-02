//! The document as html5ever parses it, flattened into a list of elements.

use std::borrow::Cow;
use std::cell::Cell;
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

/// The HTML nests elements beyond [`MAXIMUM_DEPTH`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooDeep;

/// The parser stops once the tree it has built is this deep. The limit is looser than
/// [`MAXIMUM_DEPTH`] on purpose: it only stops work on markup that is far past the real limit,
/// which is then checked exactly while the elements are listed.
const PARSER_DEPTH_GUARD: usize = 2 * MAXIMUM_DEPTH;

/// How much markup the parser reads between checks of the depth of its tree.
const PARSE_CHUNK: usize = 16 * 1024;

/// Builds the tree with `RcDom` and reports when it grows past [`PARSER_DEPTH_GUARD`], so the
/// caller can stop feeding the parser. The tree builder's own work grows with the number of open
/// elements, so very deep markup is cut off before it is parsed in full.
struct GuardedDom {
    dom: RcDom,
    too_deep: Rc<Cell<bool>>,
}

impl GuardedDom {
    /// Notes whether a node that was just attached sits deeper than the guard.
    fn check(&self, node: &Handle) {
        let mut depth = 0;
        let mut current = node.clone();

        loop {
            let parent = current.parent.take();
            current.parent.set(parent.clone());
            let Some(parent) = parent.and_then(|parent| parent.upgrade()) else { return };

            depth += 1;
            if depth > PARSER_DEPTH_GUARD {
                self.too_deep.set(true);
                return;
            }
            current = parent;
        }
    }

    fn attached(&self, child: &NodeOrText<Handle>) -> Option<Handle> {
        match child {
            NodeOrText::AppendNode(node) => Some(node.clone()),
            NodeOrText::AppendText(_) => None,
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
        self.dom.create_element(name, attrs, flags)
    }

    fn create_comment(&self, text: StrTendril) -> Handle {
        self.dom.create_comment(text)
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> Handle {
        self.dom.create_pi(target, data)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        let node = self.attached(&child);

        self.dom.append(parent, child);
        if let Some(node) = node {
            self.check(&node);
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        previous: &Handle,
        child: NodeOrText<Handle>,
    ) {
        let node = self.attached(&child);

        self.dom.append_based_on_parent_node(element, previous, child);
        if let Some(node) = node {
            self.check(&node);
        }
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
        self.dom.pop(node);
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

    fn append_before_sibling(&self, sibling: &Handle, child: NodeOrText<Handle>) {
        let node = self.attached(&child);

        self.dom.append_before_sibling(sibling, child);
        if let Some(node) = node {
            self.check(&node);
        }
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

/// Reads the markup in chunks, and stops as soon as the tree is far deeper than the limit.
fn build_tree(html: &str) -> Result<RcDom, TooDeep> {
    let too_deep = Rc::new(Cell::new(false));
    let mut parser = parse_document(
        GuardedDom { dom: RcDom::default(), too_deep: too_deep.clone() },
        ParseOpts::default(),
    )
    .from_utf8();

    for chunk in html.as_bytes().chunks(PARSE_CHUNK) {
        parser.process(chunk.into());
        if too_deep.get() {
            return Err(TooDeep);
        }
    }

    Ok(parser.finish())
}

/// Parses HTML the way a browser does and lists its elements; element 0 is the document.
pub fn parse(html: &str) -> Result<(Vec<Element>, bool), TooDeep> {
    let dom = build_tree(html)?;
    let mut elements = vec![Element::default()];
    let quirks = dom.quirks_mode.get() == Quirks;
    let children: Vec<Handle> = dom.document.children.borrow().clone();

    visit_all(children, &mut elements)?;

    Ok((elements, quirks))
}

/// Flattens the nodes in document order with an explicit stack, so the depth of the markup never
/// reaches the call stack. Elements nested beyond [`MAXIMUM_DEPTH`] stop the walk.
fn visit_all(roots: Vec<Handle>, elements: &mut Vec<Element>) -> Result<(), TooDeep> {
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
                    return Err(TooDeep);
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
