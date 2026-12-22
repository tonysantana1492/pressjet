//! The document as html5ever parses it, flattened into a list of elements.

use crate::hash::HashMap;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use html5ever::serialize::{SerializeOpts, TraversalScope, serialize};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{ElementFlags, NodeOrText, Quirks, QuirksMode, TreeSink};
use html5ever::{Attribute, ExpandedName, ParseOpts, QualName, parse_document};
use markup5ever_rcdom::{Handle, Node, NodeData, RcDom, SerializableHandle};

/// A child of an element: another element, by index, or text.
#[derive(Clone, Debug)]
pub enum Child {
    Element(usize),
    Text(String),
}

/// The markup of an inline SVG, and how it is drawn.
#[derive(Clone, Debug)]
pub enum Svg {
    /// Shapes and paths, rasterised as they always were.
    Raster(String),
    /// Text, which the rasteriser has no fonts to draw: a native `svg` node sets it as real text.
    Native(String),
}

#[derive(Clone, Debug, Default)]
pub struct Element {
    /// The tag name in lower case; empty for the document itself.
    pub name: String,
    pub attributes: Vec<(String, String)>,
    /// Matches for the compiler’s bounded set of relational selectors.
    pub predicates: u64,
    pub excluded: u64,
    pub nth: u64,
    pub structure: u8,
    pub parent: Option<usize>,
    pub svg: Option<Result<Svg, &'static str>>,
    /// The previous sibling that is an element.
    pub previous: Option<usize>,
    pub ordinal: usize,
    pub children: Vec<Child>,
    /// The line of the markup, from 1, where the parser made the element; 0 for the document,
    /// and for every element when lines were not recorded.
    pub line: u32,
}

/// The element a native `chart` node is written as. Its content is fallback for browsers, which do
/// not know it, and is not read.
pub const CHART: &str = "pressjet-chart";

pub(crate) fn path(elements: &[Element], index: usize) -> String {
    let mut parts = vec![];
    for i in std::iter::successors(Some(index), |&i| elements[i].parent).take(20) {
        let el = &elements[i];
        if el.name.is_empty() {
            break;
        }
        if let Some(id) = el.attribute("id").filter(|s| !s.is_empty() && s.len() <= 128) {
            parts.push(format!("#{id}"));
            break;
        }
        parts.push(format!("{}:nth-child({})", el.name, el.ordinal));
    }
    parts.reverse();
    parts.join(" > ")
}

impl Element {
    pub(crate) fn is_image(&self) -> bool {
        self.name == "img" || self.svg.is_some()
    }

    pub(crate) fn is_chart(&self) -> bool {
        self.name == CHART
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

/// The most elements and comments the parser builds for one document, whatever the caller's node
/// limit: the highest node budget any renderer configuration accepts.
pub const MAXIMUM_ELEMENTS: usize = 500_000;

/// How many elements and comments the parser may build per native node the caller allows. They
/// are not native nodes: comments, plain wrappers, `<head>`, hidden elements, inline SVG content
/// and spans merged into a run of text produce none. Measured as parser nodes per native node over
/// the fidelity corpus and every HTML document in this repository: at most 2.86 (inline SVG
/// fixture), then 2.09 (dev page) and 1.89 (signing page); printed documents 0.38 to 1.38. This is
/// twice the most, rounded up. An SVG sprite fragment in the docs theme (5.3) is left out: it is a partial
/// included in other pages, not a document anyone renders.
pub const ELEMENTS_PER_NODE: usize = 6;

/// The elements and comments the parser may build for a document limited to `maximum_nodes`
/// native nodes.
pub fn element_limit(maximum_nodes: usize) -> usize {
    maximum_nodes.saturating_mul(ELEMENTS_PER_NODE).min(MAXIMUM_ELEMENTS)
}

/// Why the markup was refused before it became a list of elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The HTML nests elements beyond [`MAXIMUM_DEPTH`].
    TooDeep,
    /// The parser would create far more nodes than the size of the markup explains.
    TooManyElements,
    /// The HTML has more elements and comments than the document may have (see
    /// [`element_limit`]).
    PastElementLimit,
}

/// The parser stops once its tree is this deep. The guard is only a little looser than
/// [`MAXIMUM_DEPTH`] and stops work on markup that is past the real limit; the exact limit is
/// checked while the elements are listed.
///
/// Note for a parser sink of our own: depth here is the depth of nodes already attached, and
/// `<template>` contents start again at zero. What makes the tree builder slow is the number of
/// open elements, so such a sink must count the parser's open-element stack itself.
const PARSER_DEPTH_GUARD: usize = MAXIMUM_DEPTH + 64;

/// How much markup the parser reads between checks of the guards. Small, so that the work one
/// chunk can cause stays small.
const PARSE_CHUNK: usize = 512;

/// A node count a document of `bytes` bytes may reach: one node per three bytes, the densest
/// markup that is not just repeated tags (`<p>`), plus a fixed allowance for the implied ones.
fn node_budget(bytes: usize) -> usize {
    bytes / 3 + 10_000
}

/// What made the parser stop, shared with the sink that notices it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    No,
    Deep,
    Many,
    Large,
}

/// Builds the tree with `RcDom`, notes the line each element was made on, measures how deep each
/// node it attaches sits, and counts the nodes created, and reports when either guard trips so the
/// caller can stop feeding the parser.
/// Bounded this way: the depth of the tree the parser has built (to [`PARSER_DEPTH_GUARD`]) and
/// the number of nodes it creates, whatever creates them (to [`node_budget`], and to
/// the caller's [`element_limit`] whatever the size of the markup). Both are checked between
/// chunks of [`PARSE_CHUNK`] bytes. Depth is read from the parent pointers of the tree itself, so
/// it stays true when the tree builder moves nodes around.
struct GuardedDom {
    dom: RcDom,
    stop: Rc<Cell<Stop>>,
    created: Cell<usize>,
    budget: usize,
    limit: usize,
    /// The line the parser is reading, as it last said.
    line: Cell<u64>,
    /// The line each element was made on, by the address of its node, when lines are recorded.
    /// `RcDom` keeps no line, and a node lives as long as the tree, so its address names it
    /// until the tree is listed.
    lines: Option<RefCell<HashMap<usize, u32>>>,
}

impl GuardedDom {
    /// Notes whether a node that was just attached sits deeper than the guard: walks up its
    /// parents, at most [`PARSER_DEPTH_GUARD`] steps.
    fn check(&self, node: &Handle) {
        let mut current = node.clone();

        for _ in 0..=PARSER_DEPTH_GUARD {
            let parent = current.parent.take();
            current.parent.set(parent.clone());
            let Some(parent) = parent.and_then(|parent| parent.upgrade()) else { return };

            current = parent;
        }
        self.stop.set(Stop::Deep);
    }

    fn attached(child: &NodeOrText<Handle>) -> Option<Handle> {
        match child {
            NodeOrText::AppendNode(node) => Some(node.clone()),
            NodeOrText::AppendText(_) => None,
        }
    }

    fn created(&self) {
        let count = self.created.get() + 1;

        self.created.set(count);
        if self.stop.get() == Stop::No {
            if count > self.limit {
                self.stop.set(Stop::Large);
            } else if count > self.budget {
                self.stop.set(Stop::Many);
            }
        }
    }
}

impl TreeSink for GuardedDom {
    type Handle = Handle;
    type Output = Tree;
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) -> Tree {
        Tree { dom: self.dom, lines: self.lines.map(RefCell::into_inner) }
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
        let element = self.dom.create_element(name, attrs, flags);

        if let Some(lines) = &self.lines {
            let line = u32::try_from(self.line.get()).unwrap_or(u32::MAX);

            lines.borrow_mut().insert(Rc::as_ptr(&element) as usize, line);
        }
        element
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
        let node = Self::attached(&child);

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
        let node = Self::attached(&child);

        // As `RcDom` does, but through this sink's own `append_before_sibling`.
        let parent = element.parent.take();
        let has_parent = parent.is_some();
        element.parent.set(parent);
        if has_parent {
            insert_before_sibling(element, child);
        } else {
            self.dom.append(previous, child);
        }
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
        let node = Self::attached(&child);

        insert_before_sibling(sibling, child);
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
        remove_from_parent(target);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        self.dom.reparent_children(node, new_parent);
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Handle) -> bool {
        self.dom.is_mathml_annotation_xml_integration_point(handle)
    }

    fn set_current_line(&self, line_number: u64) {
        self.line.set(line_number);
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

/// The parent of a node and the node's place among the parent's children.
///
/// `RcDom` finds the place by searching from the first child, though the tree builder mostly
/// inserts and removes next to the newest children (content moved in front of the table being
/// built, an element the adoption agency moves). This search works in from both ends at once:
/// at most twice `RcDom`'s comparisons, few when the node is near either end. A node sits once
/// among its parent's children, so both find the same place.
fn parent_and_index(target: &Handle) -> Option<(Handle, usize)> {
    let weak = target.parent.take()?;
    let parent = weak.upgrade().expect("a parent outlives its children");

    target.parent.set(Some(weak));
    let index = {
        let children = parent.children.borrow();
        let last = children.len().saturating_sub(1);
        let mut steps = 0;
        let found = (0..children.len().div_ceil(2)).find_map(|step| {
            steps += 1;
            [last - step, step].into_iter().find(|&index| Rc::ptr_eq(&children[index], target))
        });

        crate::work::add(steps);
        found.expect("a node is among its parent's children")
    };

    Some((parent, index))
}

fn remove_from_parent(target: &Handle) {
    if let Some((parent, index)) = parent_and_index(target) {
        parent.children.borrow_mut().remove(index);
        target.parent.set(None);
    }
}

/// `RcDom::append_before_sibling`, with the place found by [`parent_and_index`].
fn insert_before_sibling(sibling: &Handle, child: NodeOrText<Handle>) {
    let (parent, index) =
        parent_and_index(sibling).expect("the tree builder inserts next to an attached node");
    let child = match child {
        NodeOrText::AppendText(text) => {
            // Text right after a text node joins it.
            if index > 0
                && let NodeData::Text { contents } = &parent.children.borrow()[index - 1].data
            {
                contents.borrow_mut().push_slice(&text);
                return;
            }
            Node::new(NodeData::Text { contents: RefCell::new(text) })
        }
        NodeOrText::AppendNode(node) => node,
    };

    // As in `RcDom`, the place is found before the child leaves its old parent.
    remove_from_parent(&child);
    child.parent.set(Some(Rc::downgrade(&parent)));
    parent.children.borrow_mut().insert(index, child);
}

/// The tree the parser built, and the line each of its elements was made on when recorded.
struct Tree {
    dom: RcDom,
    lines: Option<HashMap<usize, u32>>,
}

/// Reads the markup in chunks and stops as soon as a guard trips, building at most `limit` nodes.
/// With `lines`, notes the line each element was made on. Also returns how many bytes of the
/// markup were fed to the parser.
fn build_tree(html: &str, limit: usize, lines: bool) -> (Result<Tree, Refusal>, usize) {
    let stop = Rc::new(Cell::new(Stop::No));
    let mut parser = parse_document(
        GuardedDom {
            dom: RcDom::default(),
            stop: stop.clone(),
            created: Cell::new(0),
            budget: node_budget(html.len()),
            limit,
            line: Cell::new(1),
            lines: lines.then(RefCell::default),
        },
        ParseOpts::default(),
    )
    .from_utf8();
    let mut fed = 0;

    let refusal = |stop: Stop| match stop {
        Stop::No => None,
        Stop::Deep => Some(Refusal::TooDeep),
        Stop::Many => Some(Refusal::TooManyElements),
        Stop::Large => Some(Refusal::PastElementLimit),
    };

    for chunk in html.as_bytes().chunks(PARSE_CHUNK) {
        parser.process(chunk.into());
        fed += chunk.len();
        if let Some(refusal) = refusal(stop.get()) {
            return (Err(refusal), fed);
        }
    }

    let tree = parser.finish();

    match refusal(stop.get()) {
        Some(refusal) => (Err(refusal), fed),
        None => (Ok(tree), fed),
    }
}

/// Parses HTML the way a browser does and lists its elements; element 0 is the document. The
/// parser builds at most `limit` nodes (see [`element_limit`]). With `lines`, each element
/// carries the line it was made on; otherwise its line is 0.
pub fn parse(html: &str, limit: usize, lines: bool) -> Result<(Vec<Element>, bool), Refusal> {
    let Tree { dom, lines } = build_tree(html, limit, lines).0?;
    let mut elements = vec![Element::default()];
    let quirks = dom.quirks_mode.get() == Quirks;
    let children: Vec<Handle> = dom.document.children.borrow().clone();

    visit_all(children, lines.as_ref(), &mut elements)?;

    Ok((elements, quirks))
}

/// Flattens the nodes in document order with an explicit stack, so the depth of the markup never
/// reaches the call stack. Elements nested beyond [`MAXIMUM_DEPTH`] stop the walk.
fn visit_all(
    roots: Vec<Handle>,
    lines: Option<&HashMap<usize, u32>>,
    elements: &mut Vec<Element>,
) -> Result<(), Refusal> {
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
                let previous = elements[parent].children.iter().rev().find_map(|child| {
                    crate::work::add(1);
                    match child {
                        Child::Element(index) => Some(*index),
                        Child::Text(_) => None,
                    }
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
                let skip_children = svg.is_some() || &*name.local == CHART;
                if svg.is_some()
                    && !attributes.iter().any(|(name, _)| name == "title")
                    && let Some(title) = svg_title(&handle)
                {
                    attributes.push(("title".to_owned(), title));
                }
                // An element the tree builder copied without the sink takes its parent's line.
                let line = lines.map_or(0, |lines| {
                    lines
                        .get(&(Rc::as_ptr(&handle) as usize))
                        .copied()
                        .unwrap_or(elements[parent].line)
                });

                elements.push(Element {
                    predicates: 0,
                    excluded: 0,
                    nth: 0,
                    structure: 0,
                    name: name.local.to_string().to_ascii_lowercase(),
                    attributes,
                    svg,
                    parent: Some(parent),
                    ordinal: previous.map_or(1, |i: usize| elements[i].ordinal + 1),
                    previous,
                    children: Vec::new(),
                    line,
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

/// The elements of the native `svg` node's profile, which an inline SVG with text is drawn with.
const NATIVE_SVG: [&str; 21] = [
    "svg",
    "g",
    "defs",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "title",
    "desc",
    "use",
    "symbol",
    "clipPath",
    "linearGradient",
    "radialGradient",
    "stop",
    "style",
    "text",
    "tspan",
];

fn inline_svg(handle: &Handle, attributes: &[(String, String)]) -> Result<Svg, &'static str> {
    let mut pending = vec![(handle.clone(), 0)];
    let mut visited = 0;
    let mut text = false;
    let mut beyond_native = false;
    while let Some((node, depth)) = pending.pop() {
        visited += 1;
        if visited > 512 || depth > 24 {
            return Err("Inline SVG is too complex");
        }
        if let NodeData::Element { name, attrs, .. } = &node.data {
            if matches!(name.local.as_ref(), "image" | "foreignObject" | "script") {
                return Err("Inline SVG supports self-contained shapes and paths");
            }
            text |= &*name.local == "text";
            beyond_native |= !NATIVE_SVG.contains(&name.local.as_ref());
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
    // Text is set by the native node, which draws a narrower profile than the rasteriser.
    if text && beyond_native {
        return Err(
            "Inline SVG text is drawn with shapes, paths, groups, use, clip paths, gradients and styles only",
        );
    }
    let mut bytes = Vec::new();
    serialize(
        &mut bytes,
        &SerializableHandle::from(handle.clone()),
        SerializeOpts { traversal_scope: TraversalScope::IncludeNode, ..Default::default() },
    )
    .map_err(|_| "Could not read the inline SVG")?;
    let mut markup = String::from_utf8(bytes).map_err(|_| "Could not read the inline SVG")?;
    // The HTML serializer writes a no-break space as `&nbsp;`, which XML does not define; the
    // other references it writes (`&amp;`, `&lt;`, `&gt;`, `&quot;`) are XML's own.
    if markup.contains("&nbsp;") {
        markup = markup.replace("&nbsp;", "&#160;");
    }
    if markup.len() > 128 * 1024 {
        return Err("Inline SVG exceeds 128 KiB");
    }
    if !attributes.iter().any(|(name, _)| name == "xmlns") {
        markup.insert_str(4, r#" xmlns="http://www.w3.org/2000/svg""#);
    }
    Ok(if text { Svg::Native(markup) } else { Svg::Raster(markup) })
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
    use html5ever::serialize::{SerializeOpts, serialize};
    use html5ever::tendril::TendrilSink;
    use html5ever::{ParseOpts, parse_document};
    use markup5ever_rcdom::{RcDom, SerializableHandle};

    use super::{MAXIMUM_ELEMENTS, Refusal, build_tree, element_limit, node_budget};

    fn serialized(dom: &RcDom) -> String {
        let mut bytes = Vec::new();
        let document = SerializableHandle::from(dom.document.clone());

        serialize(&mut bytes, &document, SerializeOpts::default()).expect("serializes");
        String::from_utf8(bytes).expect("utf-8")
    }

    #[test]
    fn html_tree_recovery_in_print_documents() {
        let cases = [
            (
                "<body id=outer>A<body id=inner class=merged>B</body>C",
                r#"<body id="outer" class="merged">ABC</body>"#,
            ),
            ("<body>A</html><div>B</div>", "<body>A<div>B</div></body>"),
            ("<p>A<section>B</section>C", "<body><p>A</p><section>B</section>C</body>"),
            (
                "<p>A<table><tr><td>B</table>C",
                "<body><p>A</p><table><tbody><tr><td>B</td></tr></tbody></table>C</body>",
            ),
        ];
        for (source, expected) in cases {
            let markup = format!("<!doctype html>{source}");
            for lines in [false, true] {
                let tree = build_tree(&markup, MAXIMUM_ELEMENTS, lines).0.expect("parses");
                let html = serialized(&tree.dom);
                assert!(html.contains(expected), "{html}");
            }
        }
        // Quirks mode allows a table inside the paragraph.
        let tree =
            build_tree("<p>A<table><tr><td>B</table>C", MAXIMUM_ELEMENTS, false).0.expect("parses");
        assert!(serialized(&tree.dom).contains("<p>A<table>"));
    }

    #[test]
    fn moved_content_lands_where_rcdom_puts_it() {
        // Content moved in front of a table, joined to the text before it, and elements the
        // adoption agency moves between parents.
        let samples = [
            "<table>x<td>a</td>y<b>z</b>w</table>tail",
            "<table><br>x<table><br>y<tr>z</table>",
            "<p>a<table>b<i>c</i>d<tr><td>e</td>f</tr>g</table>h",
            "<b><i><div><span></b>x</i>y</div>",
            "<a><p>1<a>2</a>3</p></a><table><a>4<td>5</a></table>",
            "<div><b>a<p>b</b>c</p><table>d<b>e<tr><td>f</b>g</table></div>",
        ];

        for sample in samples {
            let html = sample.repeat(20);
            let reference =
                parse_document(RcDom::default(), ParseOpts::default()).one(html.as_str());
            let guarded = build_tree(&html, MAXIMUM_ELEMENTS, true).0.expect("parses");

            assert_eq!(serialized(&guarded.dom), serialized(&reference), "{sample}");
        }
    }

    #[test]
    fn deep_markup_stops_the_parser_long_before_the_end() {
        let html = "<div>".repeat(100_000);
        let (result, fed) = build_tree(&html, MAXIMUM_ELEMENTS, false);

        assert_eq!(result.err(), Some(Refusal::TooDeep));
        assert!(fed < html.len() / 100, "fed {fed} of {} bytes", html.len());
    }

    #[test]
    fn markup_that_creates_too_many_nodes_stops_the_parser() {
        let setup: String = (0..500).map(|number| format!("<b x={number}>")).collect();
        let html = format!("<p>{setup}{}", "<p>x".repeat(20_000));
        let (result, fed) = build_tree(&html, MAXIMUM_ELEMENTS, false);

        assert_eq!(result.err(), Some(Refusal::TooManyElements));
        assert!(fed < html.len() / 2, "fed {fed} of {} bytes", html.len());
        assert!(node_budget(html.len()) < 100_000);
    }

    #[test]
    fn markup_that_the_adoption_agency_rearranges_is_measured_by_its_real_depth() {
        // Every `</b>` moves the open block into a copy of the formatting elements, so the
        // tree grows deeper with each repeat.
        let unit = "<b><i><div><span></b>";
        let html = unit.repeat(100_000);
        let (result, fed) = build_tree(&html, MAXIMUM_ELEMENTS, false);

        assert_eq!(result.err(), Some(Refusal::TooDeep), "{unit}");
        assert!(fed < html.len() / 100, "{unit}: fed {fed} of {} bytes", html.len());
    }

    #[test]
    fn foster_parenting_markup_is_refused_by_its_node_count() {
        // Content that cannot sit in a table is moved in front of it; the tree stays shallow but
        // fills with copies, so the node budget ends it.
        let html = "<table><b><i><div><span></b>".repeat(20_000);

        assert_eq!(
            build_tree(&html, MAXIMUM_ELEMENTS, false).0.err(),
            Some(Refusal::TooManyElements)
        );
    }

    #[test]
    fn markup_past_the_element_cap_stops_the_parser_early() {
        // Plain siblings, dense enough for the size of the markup, but twelve times the elements
        // any document may hold.
        let html = "<p>".repeat(12 * MAXIMUM_ELEMENTS);
        let (result, fed) = build_tree(&html, MAXIMUM_ELEMENTS, false);

        assert_eq!(result.err(), Some(Refusal::PastElementLimit));
        assert!(fed < html.len() / 10, "fed {fed} of {} bytes", html.len());
    }

    #[test]
    fn the_element_limit_follows_the_node_limit_up_to_the_cap() {
        assert_eq!(element_limit(20_000), 120_000);
        assert_eq!(element_limit(500_000), MAXIMUM_ELEMENTS);
        assert_eq!(element_limit(usize::MAX), MAXIMUM_ELEMENTS);

        let html = "<p>x".repeat(30_000);

        assert_eq!(
            build_tree(&html, element_limit(2_000), false).0.err(),
            Some(Refusal::PastElementLimit)
        );
        assert!(build_tree(&html, element_limit(20_000), false).0.is_ok());
    }
}
