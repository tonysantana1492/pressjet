//! The document as html5ever parses it, flattened into a list of elements.

use html5ever::serialize::{SerializeOpts, TraversalScope, serialize};
use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::Quirks;
use html5ever::{ParseOpts, parse_document};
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

/// Parses HTML the way a browser does and lists its elements; element 0 is the document.
pub fn parse(html: &str) -> (Vec<Element>, bool) {
    let dom = parse_document(RcDom::default(), ParseOpts::default())
        .from_utf8()
        .read_from(&mut html.as_bytes());
    let mut elements = vec![Element::default()];
    let mut quirks = false;

    if let Ok(dom) = dom {
        quirks = dom.quirks_mode.get() == Quirks;
        let children: Vec<Handle> = dom.document.children.borrow().clone();

        for child in children {
            visit(&child, 0, &mut elements);
        }
    }

    (elements, quirks)
}

fn visit(handle: &Handle, parent: usize, elements: &mut Vec<Element>) {
    match &handle.data {
        NodeData::Text { contents } => {
            let text = contents.borrow().to_string();

            elements[parent].children.push(Child::Text(text));
        }
        NodeData::Element { name, attrs, .. } => {
            let index = elements.len();
            let previous = elements[parent].children.iter().rev().find_map(|child| match child {
                Child::Element(index) => Some(*index),
                Child::Text(_) => None,
            });
            let mut attributes: Vec<(String, String)> = attrs
                .borrow()
                .iter()
                .map(|attribute| (attribute.name.local.to_string(), attribute.value.to_string()))
                .collect();

            let svg = (&*name.local == "svg" && &*name.ns == "http://www.w3.org/2000/svg")
                .then(|| inline_svg(handle, &attributes));
            let skip_children = svg.is_some();
            if skip_children
                && !attributes.iter().any(|(name, _)| name == "title")
                && let Some(title) = svg_title(handle)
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
                return;
            }
            let children: Vec<Handle> = handle.children.borrow().clone();

            for child in children {
                visit(&child, index, elements);
            }
        }
        _ => {}
    }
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
