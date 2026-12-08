use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::{Map, Value};

use super::anchors;
use super::engine::layout_page;
use super::paginate::LaidPage;
use super::tree::{Node, PageSource};
use super::{Laid, lay_out_once};
use crate::limits::Limits;

pub(super) const MARGIN: u8 = 1;
pub(super) const TARGET: u8 = 2;
pub(super) const FOOTNOTE: u8 = 4;
pub(super) const TARGET_TEXT: u8 = 8;

pub(crate) enum GeneratedSpan {
    Target(Rc<str>, bool),
    Footnote(Rc<Node>, bool),
    Leader,
}

impl std::fmt::Debug for GeneratedSpan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Target(name, _) => formatter.debug_tuple("Target").field(name).finish(),
            Self::Leader => formatter.write_str("Leader"),
            Self::Footnote(note, _) => formatter.debug_tuple("Footnote").field(&note.id).finish(),
        }
    }
}

impl PartialEq for GeneratedSpan {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Target(left, a), Self::Target(right, b)) => left == right && a == b,
            (Self::Leader, Self::Leader) => true,
            (Self::Footnote(left, a), Self::Footnote(right, b)) => {
                Rc::ptr_eq(left, right) && a == b
            }
            _ => false,
        }
    }
}
const MAX_PASSES: usize = 8;

pub(super) enum MarginPart {
    Text(Rc<str>),
    Page,
    Pages,
    String(Rc<str>, Selection),
}

pub(super) enum Selection {
    First,
    Start,
    Last,
    FirstExcept,
}

#[derive(Default)]
pub(super) struct PagedNode {
    strings: Vec<(Rc<str>, Rc<str>)>,
    margin: Vec<MarginPart>,
}

impl PagedNode {
    pub(super) fn read(properties: &Map<String, Value>) -> Result<Option<Rc<Self>>, &'static str> {
        let strings = properties.get("namedStrings");
        let margin = properties.get("marginContent");
        if strings.is_none() && margin.is_none() {
            return Ok(None);
        }
        let mut result = Self::default();
        if let Some(strings) = strings {
            let strings = strings
                .as_array()
                .filter(|items| items.len() <= 16)
                .ok_or("namedStrings must be an array of at most 16 name and text pairs")?;
            for item in strings {
                let pair =
                    item.as_array().and_then(|pair| <&[Value; 2]>::try_from(pair.as_slice()).ok());
                let Some([name, text]) = pair else {
                    return Err("a named string must contain a name and text");
                };
                let name = name
                    .as_str()
                    .filter(|name| !name.is_empty() && name.len() <= 256)
                    .ok_or("invalid named string name")?;
                let text = text
                    .as_str()
                    .filter(|text| text.len() <= 4096)
                    .ok_or("invalid named string text")?;
                result.strings.push((Rc::from(name), Rc::from(text)));
            }
        }
        if let Some(margin) = margin {
            let margin = margin
                .as_array()
                .filter(|items| (1..=32).contains(&items.len()))
                .ok_or("marginContent must be an array of 1 to 32 content parts")?;
            for part in margin {
                let part = if let Some(text) = part.as_str().filter(|text| text.len() <= 4096) {
                    MarginPart::Text(Rc::from(text))
                } else if let Some(name) =
                    part["string"].as_str().filter(|name| !name.is_empty() && name.len() <= 256)
                {
                    let selection = match part["select"].as_str() {
                        Some("first") => Selection::First,
                        Some("start") => Selection::Start,
                        Some("last") => Selection::Last,
                        Some("first-except") => Selection::FirstExcept,
                        _ => return Err("invalid marginContent string selection"),
                    };
                    MarginPart::String(Rc::from(name), selection)
                } else {
                    match part["counter"].as_str() {
                        Some("page") => MarginPart::Page,
                        Some("pages") => MarginPart::Pages,
                        _ => return Err("invalid marginContent part"),
                    }
                };
                result.margin.push(part);
            }
        }
        Ok(Some(Rc::new(result)))
    }

    pub(super) fn is_margin(&self) -> bool {
        !self.margin.is_empty()
    }
}

fn target_names(node: &Node, names: &mut HashSet<Rc<str>>) {
    if node.paged_flags & TARGET_TEXT == 0 {
        return;
    }
    if let Some(block) = &node.text {
        for span in block.spans().iter() {
            if let Some(GeneratedSpan::Target(name, true)) = span.generated.as_deref() {
                names.insert(name.clone());
            }
        }
    }
    for child in &node.children {
        target_names(child, names);
    }
}

fn target_text(
    node: &Node,
    names: &HashSet<Rc<str>>,
    texts: &mut HashMap<Rc<str>, String>,
) -> Result<(), String> {
    fn collect(node: &Node, text: &mut String) -> Result<(), String> {
        if let Some(block) = &node.text {
            for span in block.spans().iter() {
                if span.generated.is_none() {
                    text.push_str(&span.text);
                    if text.len() > 4096 {
                        return Err("Generated target text is longer than 4096 bytes".into());
                    }
                }
            }
        }
        for child in &node.children {
            collect(child, text)?;
            text.push(' ');
        }
        Ok(())
    }
    if let Some(name) = &node.anchor
        && names.contains(name)
    {
        let mut value = String::new();
        collect(node, &mut value)?;
        texts.insert(name.clone(), value.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    for child in &node.children {
        target_text(child, names, texts)?;
    }
    Ok(())
}

pub(super) fn lay_out(mut sources: Vec<PageSource>, limits: &Limits) -> Result<Laid, String> {
    let flags = sources.iter().fold(0, |flags, source| flags | source.node.paged_flags);
    let mut laid = if flags & (TARGET | TARGET_TEXT) == 0 {
        lay_out_once(sources, limits)?
    } else {
        let mut texts = HashMap::new();
        if flags & TARGET_TEXT != 0 {
            let mut names = HashSet::new();
            for source in &sources {
                target_names(&source.node, &mut names);
            }
            for source in &sources {
                target_text(&source.node, &names, &mut texts)?;
            }
        }
        let mut result = None;
        for _ in 0..MAX_PASSES {
            let laid = lay_out_once(sources.clone(), limits)?;
            let targets = anchors(&laid.pages)
                .into_iter()
                .map(|anchor| (anchor.name, (anchor.page + 1).to_string()))
                .collect();
            let mut changed = false;
            for source in &mut sources {
                changed |= source.node.resolve_targets(&targets, &texts)?;
            }
            if !changed {
                result = Some(laid);
                break;
            }
        }
        result.ok_or("Generated page references did not stabilize within eight layout passes")?
    };

    if flags & MARGIN != 0 {
        fill_margins(&mut laid.pages)?;
    }

    Ok(laid)
}

#[derive(Default)]
struct Assignments {
    first: Option<Rc<str>>,
    starts_page: bool,
    last: Option<Rc<str>>,
}

/// Walk the flow in its layout order. Continuations share an id with their first fragment.
fn page_strings(
    node: &Node,
    at_start: &mut bool,
    seen: &mut HashSet<u32>,
    values: &mut HashMap<Rc<str>, Assignments>,
) {
    if node.style.absolute || node.is_fixed() {
        return;
    }
    if let Some(paged) = &node.paged
        && !paged.strings.is_empty()
        && seen.insert(node.id)
    {
        for (name, text) in &paged.strings {
            let entry = values.entry(name.clone()).or_default();
            if entry.first.is_none() {
                entry.first = Some(text.clone());
                entry.starts_page = *at_start;
            }
            entry.last = Some(text.clone());
        }
    }
    for child in &node.children {
        page_strings(child, at_start, seen, values);
    }
    if node.frame.height > 0.0 {
        *at_start = false;
    }
}

fn fill_margins(pages: &mut [LaidPage]) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut carried = HashMap::new();
    let mut values = HashMap::new();
    let total = pages.len();
    for (index, page) in pages.iter_mut().enumerate() {
        page_strings(&page.node, &mut true, &mut seen, &mut values);
        if fill_margin_nodes(&mut page.node, &carried, &values, index + 1, total) {
            layout_page(&mut page.node, page.width, page.height, Some(page.height))?;
        }
        for (name, assignment) in values.drain() {
            if let Some(last) = assignment.last {
                carried.insert(name, last);
            }
        }
    }
    Ok(())
}

fn fill_margin_nodes(
    node: &mut Node,
    carried: &HashMap<Rc<str>, Rc<str>>,
    values: &HashMap<Rc<str>, Assignments>,
    page: usize,
    total: usize,
) -> bool {
    if node.paged_flags & MARGIN == 0 {
        return false;
    }
    let mut changed = false;
    if let Some(paged) = node.paged.clone()
        && paged.is_margin()
    {
        let mut text = String::new();
        for part in &paged.margin {
            match part {
                MarginPart::Text(value) => text.push_str(value),
                MarginPart::Page => text.push_str(&page.to_string()),
                MarginPart::Pages => text.push_str(&total.to_string()),
                MarginPart::String(name, mode) => {
                    let assignment = values.get(name);
                    let value = match (mode, assignment) {
                        (Selection::First, Some(value)) => value.first.as_deref(),
                        (Selection::Start, Some(value)) if value.starts_page => {
                            value.first.as_deref()
                        }
                        (Selection::Last, Some(value)) => value.last.as_deref(),
                        (Selection::FirstExcept, Some(_)) => None,
                        _ => carried.get(name).map(Rc::as_ref),
                    };
                    text.push_str(value.unwrap_or_default());
                }
            }
        }
        changed = node.set_page_number_text(&text);
    }
    for child in &mut node.children {
        changed |= fill_margin_nodes(child, carried, values, page, total);
    }
    if changed {
        node.measured = false;
    }
    changed
}
