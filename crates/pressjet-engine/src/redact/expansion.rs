//! Bound the content operators interpreting a document can run, from its content stream graph,
//! before any page is interpreted.
//!
//! A content stream's cost is its own operator count plus, for each form it draws, the number of
//! times it draws it times the form's cost; tiling patterns, Type 3 glyph procedures, soft-mask
//! groups and annotation appearances count the same way. Costs are memoised per stream and
//! resource scope, so the walk visits each pair once. A cycle is refused, since the interpreter
//! would expand it to its nesting limit.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId};

use super::{Deadline, RedactionError, Result};

/// Content operators one redaction may interpret per pass, with forms, patterns, glyph
/// procedures and soft masks expanded. The repository's PDF corpus needs at most about 124 000
/// for 17 pages.
pub(super) const MAX_OPERATORS: u64 = 2_000_000;
/// Stream and resource-scope pairs one walk may cost.
const MAX_SCOPES: usize = 65_536;
/// Bytes one content stream may decode to.
const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
/// Tile copies counted per axis at most, so the product stays finite.
const MAX_COPIES: f64 = 1_000_000.0;

const PAINTS: &[&str] =
    &["f", "F", "f*", "B", "B*", "b", "b*", "S", "s", "sh", "Do", "Tj", "TJ", "'", "\"", "EI"];

#[derive(Default)]
struct Summary {
    operators: u64,
    paints: u64,
    text_bytes: u64,
    forms: HashMap<Vec<u8>, u64>,
    patterns: HashSet<Vec<u8>>,
    states: HashMap<Vec<u8>, u64>,
}

struct Walker<'d> {
    document: &'d Document,
    deadline: &'d Deadline,
    summaries: HashMap<ObjectId, Rc<Summary>>,
    costs: HashMap<(ObjectId, ObjectId), u64>,
    active: HashSet<(ObjectId, ObjectId)>,
}

/// Refuses a document whose pages would interpret more than [`MAX_OPERATORS`] operators.
pub(super) fn check(document: &Document, deadline: &Deadline) -> Result<()> {
    operators(document, deadline).and_then(|total| {
        if total > MAX_OPERATORS { Err(RedactionError::LimitExceeded) } else { Ok(()) }
    })
}

/// The expanded operator count of every page together.
pub(super) fn operators(document: &Document, deadline: &Deadline) -> Result<u64> {
    let mut walker = Walker {
        document,
        deadline,
        summaries: HashMap::new(),
        costs: HashMap::new(),
        active: HashSet::new(),
    };
    let mut total = 0u64;
    for page in document.get_pages().into_values() {
        total = total.saturating_add(walker.page(page)?);
        if total > MAX_OPERATORS {
            break;
        }
    }
    Ok(total)
}

fn name(object: &Object) -> Option<&[u8]> {
    object.as_name().ok()
}

impl<'d> Walker<'d> {
    fn resolve<'r>(&self, object: &'r Object) -> Option<&'r Object>
    where
        'd: 'r,
    {
        match object {
            Object::Reference(id) => self.document.get_object(*id).ok(),
            other => Some(other),
        }
    }

    fn dictionary<'r>(&self, object: &'r Object) -> Option<&'r Dictionary>
    where
        'd: 'r,
    {
        match self.resolve(object)? {
            Object::Dictionary(dictionary) => Some(dictionary),
            Object::Stream(stream) => Some(&stream.dict),
            _ => None,
        }
    }

    /// The resources of a page, inherited through its page tree, and the node that holds them.
    fn page_resources(&self, page: ObjectId) -> Option<(&'d Dictionary, ObjectId)> {
        let mut node = page;
        for _ in 0..64 {
            let dictionary = self.document.get_dictionary(node).ok()?;
            if let Ok(resources) = dictionary.get(b"Resources") {
                return Some((self.dictionary(resources)?, node));
            }
            node = dictionary.get(b"Parent").ok()?.as_reference().ok()?;
        }
        None
    }

    fn entry<'r>(&self, resources: &'r Dictionary, kind: &[u8], key: &[u8]) -> Option<&'r Object>
    where
        'd: 'r,
    {
        self.dictionary(resources.get(kind).ok()?)?.get(key).ok()
    }

    fn page(&mut self, page: ObjectId) -> Result<u64> {
        let empty = Dictionary::new();
        let (resources, owner) = self.page_resources(page).unwrap_or((&empty, page));
        let dictionary =
            self.document.get_dictionary(page).map_err(|_| RedactionError::InvalidPdf)?;
        let mut streams = Vec::new();
        match dictionary.get(b"Contents") {
            Ok(Object::Reference(id)) => match self.document.get_object(*id) {
                Ok(Object::Array(items)) => {
                    streams.extend(items.iter().filter_map(|item| item.as_reference().ok()))
                }
                _ => streams.push(*id),
            },
            Ok(Object::Array(items)) => {
                streams.extend(items.iter().filter_map(|item| item.as_reference().ok()))
            }
            _ => {}
        }
        // Annotation appearances are interpreted with the page.
        if let Ok(annotations) = dictionary.get(b"Annots")
            && let Some(Object::Array(annotations)) = self.resolve(annotations)
        {
            for annotation in annotations {
                let Some(appearance) = self
                    .dictionary(annotation)
                    .and_then(|annotation| annotation.get(b"AP").ok())
                    .and_then(|appearance| self.dictionary(appearance))
                    .and_then(|appearance| appearance.get(b"N").ok())
                else {
                    continue;
                };
                match appearance {
                    Object::Reference(id) => streams.push(*id),
                    other => {
                        if let Some(states) = self.dictionary(other) {
                            streams
                                .extend(states.iter().filter_map(|(_, s)| s.as_reference().ok()));
                        }
                    }
                }
            }
        }
        let mut total = 0u64;
        for stream in streams {
            total = total.saturating_add(self.stream(stream, resources, owner)?);
            if total > MAX_OPERATORS {
                break;
            }
        }
        Ok(total)
    }

    fn summary(&mut self, id: ObjectId) -> Result<Rc<Summary>> {
        if let Some(summary) = self.summaries.get(&id) {
            return Ok(summary.clone());
        }
        self.deadline.check()?;
        let Ok(stream) = self.document.get_object(id).and_then(Object::as_stream) else {
            return Ok(Rc::default());
        };
        let bytes = stream
            .get_plain_content_with_limit(MAX_STREAM_BYTES)
            .map_err(|_| RedactionError::LimitExceeded)?;
        let mut summary = Summary::default();
        match Content::decode(&bytes) {
            Ok(content) => {
                for operation in &content.operations {
                    summary.operators += 1;
                    let operator = operation.operator.as_str();
                    if PAINTS.contains(&operator) {
                        summary.paints += 1;
                    }
                    let last = operation.operands.last();
                    match operator {
                        "Do" => {
                            if let Some(key) = last.and_then(name) {
                                *summary.forms.entry(key.to_vec()).or_default() += 1;
                            }
                        }
                        "scn" | "SCN" => {
                            if let Some(key) = last.and_then(name) {
                                summary.patterns.insert(key.to_vec());
                            }
                        }
                        "gs" => {
                            if let Some(key) = last.and_then(name) {
                                *summary.states.entry(key.to_vec()).or_default() += 1;
                            }
                        }
                        "Tj" | "'" | "\"" => {
                            if let Some(Object::String(text, _)) = last {
                                summary.text_bytes += text.len() as u64;
                            }
                        }
                        "TJ" => {
                            if let Some(Object::Array(items)) = last {
                                summary.text_bytes += items
                                    .iter()
                                    .map(|item| match item {
                                        Object::String(text, _) => text.len() as u64,
                                        _ => 0,
                                    })
                                    .sum::<u64>();
                            }
                        }
                        _ => {}
                    }
                }
            }
            // Every operator takes at least two bytes with its separator.
            Err(_) => summary.operators = bytes.len() as u64 / 2 + 1,
        }
        let summary = Rc::new(summary);
        self.summaries.insert(id, summary.clone());
        Ok(summary)
    }

    /// The resources a child stream uses: its own, or else its parent's.
    fn scope<'r>(
        &self,
        child: &'r Dictionary,
        id: ObjectId,
        resources: &'r Dictionary,
        owner: ObjectId,
    ) -> (&'r Dictionary, ObjectId)
    where
        'd: 'r,
    {
        match child.get(b"Resources").ok().and_then(|own| self.dictionary(own)) {
            Some(own) => (own, id),
            None => (resources, owner),
        }
    }

    fn stream(&mut self, id: ObjectId, resources: &Dictionary, owner: ObjectId) -> Result<u64> {
        let empty = Dictionary::new();
        let key = (id, owner);
        if let Some(cost) = self.costs.get(&key) {
            return Ok(*cost);
        }
        if !self.active.insert(key) || self.costs.len() + self.active.len() > MAX_SCOPES {
            return Err(RedactionError::LimitExceeded);
        }
        let summary = self.summary(id)?;
        let mut cost = summary.operators;
        let multiply = |count: u64, child: u64| count.max(1).saturating_mul(child);

        for (key, count) in &summary.forms {
            let Some(Object::Reference(child)) = self.entry(resources, b"XObject", key) else {
                continue;
            };
            let Ok(form) = self.document.get_object(*child).and_then(Object::as_stream) else {
                continue;
            };
            if form.dict.get(b"Subtype").ok().and_then(name) != Some(b"Form") {
                continue;
            }
            let (scope, scope_owner) = self.scope(&form.dict, *child, resources, owner);
            cost = cost.saturating_add(multiply(*count, self.stream(*child, scope, scope_owner)?));
        }

        for key in &summary.patterns {
            let Some(Object::Reference(child)) = self.entry(resources, b"Pattern", key) else {
                continue;
            };
            let Ok(pattern) = self.document.get_object(*child).and_then(Object::as_stream) else {
                continue;
            };
            let copies = tile_copies(&pattern.dict);
            let scope = pattern.dict.get(b"Resources").ok().and_then(|own| self.dictionary(own));
            let tile = self.stream(*child, scope.unwrap_or(&empty), *child)?;
            let repeated = (tile as f64 * copies).min(u64::MAX as f64) as u64;
            cost = cost.saturating_add(multiply(summary.paints, repeated));
        }

        if summary.text_bytes > 0 {
            let mut glyph = 0u64;
            let fonts = resources
                .get(b"Font")
                .ok()
                .and_then(|fonts| self.dictionary(fonts))
                .map(|fonts| fonts.iter().map(|(_, font)| font).collect::<Vec<_>>())
                .unwrap_or_default();
            for font in fonts {
                let (Some(font), font_owner) = (self.dictionary(font), font.as_reference().ok())
                else {
                    continue;
                };
                if font.get(b"Subtype").ok().and_then(name) != Some(b"Type3") {
                    continue;
                }
                let (scope, scope_owner) =
                    self.scope(font, font_owner.unwrap_or(owner), resources, owner);
                let procedures = font
                    .get(b"CharProcs")
                    .ok()
                    .and_then(|procedures| self.dictionary(procedures))
                    .map(|procedures| {
                        procedures.iter().filter_map(|(_, p)| p.as_reference().ok()).collect()
                    })
                    .unwrap_or_else(Vec::new);
                for procedure in procedures {
                    glyph = glyph.max(self.stream(procedure, scope, scope_owner)?);
                }
            }
            cost = cost.saturating_add(summary.text_bytes.saturating_mul(glyph));
        }

        for (key, count) in &summary.states {
            let Some(group) = self
                .entry(resources, b"ExtGState", key)
                .and_then(|state| self.dictionary(state))
                .and_then(|state| state.get(b"SMask").ok())
                .and_then(|mask| self.dictionary(mask))
                .and_then(|mask| mask.get(b"G").ok())
                .and_then(|group| group.as_reference().ok())
            else {
                continue;
            };
            let Ok(form) = self.document.get_object(group).and_then(Object::as_stream) else {
                continue;
            };
            let (scope, scope_owner) = self.scope(&form.dict, group, resources, owner);
            cost = cost.saturating_add(multiply(*count, self.stream(group, scope, scope_owner)?));
        }

        self.active.remove(&key);
        self.costs.insert(key, cost);
        Ok(cost)
    }
}

/// How many times a tiling pattern's cell can be interpreted for one fill: per axis, the cell
/// width over the step, plus two.
fn tile_copies(pattern: &Dictionary) -> f64 {
    if pattern.get(b"PatternType").and_then(Object::as_i64).ok() != Some(1) {
        return 1.0;
    }
    let number = |object: &Object| object.as_float().map(f64::from).ok();
    let bounds = pattern
        .get(b"BBox")
        .and_then(Object::as_array)
        .ok()
        .map(|items| items.iter().filter_map(number).collect::<Vec<_>>())
        .filter(|values| values.len() == 4)
        .unwrap_or_else(|| vec![0.0; 4]);
    let axis = |width: f64, step: Option<f64>| {
        let step = step.map_or(0.0, f64::abs);
        if step > 0.0 && width.is_finite() {
            (width.abs() / step + 2.0).min(MAX_COPIES)
        } else {
            MAX_COPIES
        }
    };
    let x = axis(bounds[2] - bounds[0], pattern.get(b"XStep").ok().and_then(number));
    let y = axis(bounds[3] - bounds[1], pattern.get(b"YStep").ok().and_then(number));
    x * y
}
