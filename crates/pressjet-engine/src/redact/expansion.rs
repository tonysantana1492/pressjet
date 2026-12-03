//! Bound the content operators and image pixels interpreting a document can run into, from its
//! content stream graph, before any page is interpreted.
//!
//! A content stream costs its own operators plus, for each form it draws, the form's cost each
//! time it draws it; soft-mask groups and annotation appearances count the same way. Graphics
//! state flows from a stream into the forms it draws, so a tiling pattern or Type 3 font selected
//! in a stream (by `scn`, `Tf` or a graphics state's `/Font`) is charged where it is selected:
//! the pattern cell's cost for every paint, and the largest glyph procedure's cost for every
//! shown byte, that follow in the stream and in the forms it draws afterwards. A shown byte counts
//! as one paint plus the most paints any Type 3 glyph of the document makes, wherever its font is
//! selected. Every image drawn in any of these contexts is measured, and refused past the
//! per-image limit, and the pixels of all drawings together are bounded. Costs are memoised per
//! stream and resource dictionary, so the walk visits each pair once, and a cycle is refused,
//! since the interpreter would expand it to its nesting limit.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId};

use super::pixels::{Coding, MAX_IMAGE_PIXELS, decoded_pixels};
use super::{Deadline, RedactionError, Result};

/// Content operators one redaction may interpret per pass, with forms, patterns, glyph
/// procedures and soft masks expanded. The repository's PDF corpus needs at most about 124 000
/// for 17 pages.
pub(super) const MAX_OPERATORS: u64 = 2_000_000;
/// Decoded image pixels one redaction may draw per pass, counting each drawing.
pub(super) const MAX_DOCUMENT_PIXELS: u64 = 256 * 1024 * 1024;
/// Stream and resource-scope pairs one walk may cost.
const MAX_SCOPES: usize = 65_536;
/// Bytes one content stream may decode to.
const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
/// Tile copies counted per axis at most, so the product stays finite.
const MAX_COPIES: f64 = 1_000_000.0;
/// Nesting followed while looking for Type 3 fonts inside one object.
const MAX_OBJECT_DEPTH: u8 = 32;

const PAINTS: &[&str] = &["f", "F", "f*", "B", "B*", "b", "b*", "S", "s", "sh"];

/// What a content stream does, in order, as far as the bound needs.
enum Event {
    Paint,
    /// A text-showing operator and the bytes it shows.
    Text(u64),
    /// A drawn XObject, which is also a paint.
    Form(Vec<u8>),
    Pattern(Vec<u8>),
    Font(Vec<u8>),
    State(Vec<u8>),
    /// An inline image and the pixels it decodes to, if they can be told.
    Inline(Option<u64>),
}

#[derive(Default)]
struct Summary {
    operators: u64,
    /// Whether the stream looks anything up in its resources.
    names_resources: bool,
    events: Vec<Event>,
}

/// The expanded cost of a stream: the operators it interprets and the image pixels it draws, and
/// the paints and shown bytes in it and in its forms, which a pattern or Type 3 font selected
/// before them applies to.
#[derive(Clone, Copy, Default)]
struct Cost {
    operators: u64,
    paints: u64,
    text: u64,
    pixels: u64,
}

/// What interpreting every page once would cost.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Totals {
    pub(super) operators: u64,
    pub(super) pixels: u64,
}

/// A resource dictionary, identified by its place in the parsed document.
type Scope<'d> = &'d Dictionary;

fn scope_key(scope: Scope<'_>) -> usize {
    std::ptr::from_ref(scope) as usize
}

struct Walker<'d> {
    document: &'d Document,
    deadline: &'d Deadline,
    empty: &'d Dictionary,
    /// The most paints one Type 3 glyph of the document makes.
    glyph_paints: u64,
    summaries: HashMap<ObjectId, Rc<Summary>>,
    costs: HashMap<(ObjectId, usize), Cost>,
    glyphs: HashMap<(usize, usize), Cost>,
    images: HashMap<ObjectId, u64>,
    active: HashSet<(ObjectId, usize)>,
}

/// Refuses a document whose pages would interpret more than [`MAX_OPERATORS`] operators or draw
/// more than [`MAX_DOCUMENT_PIXELS`] image pixels, or that draws an image past the per-image
/// limit anywhere.
pub(super) fn check(document: &Document, deadline: &Deadline) -> Result<()> {
    let totals = totals(document, deadline)?;
    if totals.operators > MAX_OPERATORS || totals.pixels > MAX_DOCUMENT_PIXELS {
        return Err(RedactionError::LimitExceeded);
    }
    Ok(())
}

/// The expanded cost of every page together.
pub(super) fn totals(document: &Document, deadline: &Deadline) -> Result<Totals> {
    let empty = Dictionary::new();
    let mut walker = Walker {
        document,
        deadline,
        empty: &empty,
        glyph_paints: 0,
        summaries: HashMap::new(),
        costs: HashMap::new(),
        glyphs: HashMap::new(),
        images: HashMap::new(),
        active: HashSet::new(),
    };
    walker.glyph_paints = walker.type3_fonts()?;
    // Costs found before the glyph paints were known count text with none.
    walker.costs.clear();
    walker.glyphs.clear();
    let mut totals = Totals::default();
    for page in document.get_pages().into_values() {
        let cost = walker.page(page)?;
        add(&mut totals.operators, cost.operators);
        add(&mut totals.pixels, cost.pixels);
        if totals.operators > MAX_OPERATORS || totals.pixels > MAX_DOCUMENT_PIXELS {
            break;
        }
    }
    Ok(totals)
}

fn name(object: &Object) -> Option<&[u8]> {
    object.as_name().ok()
}

fn add(total: &mut u64, value: u64) {
    *total = total.saturating_add(value);
}

impl Cost {
    /// Adds `other` drawn `times` times, without its paints and shown bytes.
    fn charge(&mut self, other: Cost, times: u64) {
        add(&mut self.operators, other.operators.saturating_mul(times));
        add(&mut self.pixels, other.pixels.saturating_mul(times));
    }
}

/// Collects the Type 3 font dictionaries in an object, without following references.
fn collect_type3<'d>(object: &'d Object, depth: u8, fonts: &mut Vec<&'d Dictionary>) {
    if depth > MAX_OBJECT_DEPTH {
        return;
    }
    let dictionary = match object {
        Object::Dictionary(dictionary) => dictionary,
        Object::Stream(stream) => &stream.dict,
        Object::Array(items) => {
            for item in items {
                collect_type3(item, depth + 1, fonts);
            }
            return;
        }
        _ => return,
    };
    if dictionary.get(b"Subtype").ok().and_then(name) == Some(b"Type3") {
        fonts.push(dictionary);
    }
    for (_, value) in dictionary.iter() {
        collect_type3(value, depth + 1, fonts);
    }
}

/// The pixels a stored image decodes to, by the same rule as the measuring pass; `None` when
/// they cannot be told.
fn stored_pixels(document: &Document, stream: &lopdf::Stream) -> Option<u64> {
    fn resolved<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Object> {
        document.dereference(object).ok().map(|(_, value)| value)
    }
    let dict = &stream.dict;
    let value = |long: &[u8], short: &[u8]| {
        let found = dict.get(long).or_else(|_| dict.get(short)).ok()?;
        resolved(document, found)
    };
    let number = |long: &[u8], short: &[u8]| {
        value(long, short).and_then(|value| value.as_i64().ok()).map_or(0, |n| n.max(0) as u64)
    };
    let codings: Vec<Coding> = match value(b"Filter", b"F") {
        Some(Object::Name(filter)) => vec![filter.as_slice()],
        Some(Object::Array(items)) => {
            items.iter().filter_map(|item| resolved(document, item)).filter_map(name).collect()
        }
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|filter| *filter != b"Crypt")
    .map(|filter| match filter {
        b"JPXDecode" => Coding::Jpx,
        b"JBIG2Decode" => Coding::Jbig2,
        b"CCITTFaxDecode" | b"CCF" => Coding::Ccitt,
        _ => Coding::Other,
    })
    .collect();
    let parameters: Vec<&Object> = match value(b"DecodeParms", b"DP") {
        Some(Object::Array(items)) => {
            items.iter().filter_map(|item| resolved(document, item)).collect()
        }
        Some(single) => vec![single],
        None => Vec::new(),
    };
    let columns = parameters
        .into_iter()
        .filter_map(|parameters| parameters.as_dict().ok())
        .filter_map(|parameters| parameters.get(b"Columns").and_then(Object::as_i64).ok())
        .filter_map(|columns| u32::try_from(columns).ok())
        .max();
    decoded_pixels(
        number(b"Width", b"W"),
        number(b"Height", b"H"),
        &codings,
        columns,
        &stream.content,
    )
}

impl<'d> Walker<'d> {
    fn resolve(&self, object: &'d Object) -> Option<&'d Object> {
        match object {
            Object::Reference(id) => self.document.get_object(*id).ok(),
            other => Some(other),
        }
    }

    fn dictionary(&self, object: &'d Object) -> Option<&'d Dictionary> {
        match self.resolve(object)? {
            Object::Dictionary(dictionary) => Some(dictionary),
            Object::Stream(stream) => Some(&stream.dict),
            _ => None,
        }
    }

    /// The object a reference names, if it is a stream.
    fn stream_id(&self, object: &Object) -> Option<ObjectId> {
        let id = object.as_reference().ok()?;
        self.document.get_object(id).ok()?.as_stream().ok().map(|_| id)
    }

    fn stream_dictionary(&self, id: ObjectId) -> Option<&'d Dictionary> {
        self.document.get_object(id).and_then(Object::as_stream).ok().map(|s| &s.dict)
    }

    /// The resources of a page, inherited through its page tree.
    fn page_resources(&self, page: ObjectId) -> Option<Scope<'d>> {
        let mut node = page;
        for _ in 0..64 {
            let dictionary = self.document.get_dictionary(node).ok()?;
            if let Ok(resources) = dictionary.get(b"Resources") {
                return self.dictionary(resources);
            }
            node = dictionary.get(b"Parent").ok()?.as_reference().ok()?;
        }
        None
    }

    fn entry(&self, resources: Scope<'d>, kind: &[u8], key: &[u8]) -> Option<&'d Object> {
        self.dictionary(resources.get(kind).ok()?)?.get(key).ok()
    }

    /// A dictionary's own resources.
    fn own(&self, child: &'d Dictionary) -> Option<Scope<'d>> {
        child.get(b"Resources").ok().and_then(|own| self.dictionary(own))
    }

    /// The resources a form or pattern is interpreted with: its own, or else `parent`.
    fn scope(&self, child: &'d Dictionary, parent: Scope<'d>) -> Scope<'d> {
        self.own(child).unwrap_or(parent)
    }

    /// Checks every Type 3 font of the document and returns the most paints one glyph makes.
    fn type3_fonts(&mut self) -> Result<u64> {
        let mut fonts = Vec::new();
        for object in self.document.objects.values() {
            collect_type3(object, 0, &mut fonts);
        }
        let mut largest = 0;
        for font in fonts {
            largest = largest.max(self.glyph_of(font, self.empty)?.paints);
        }
        Ok(largest)
    }

    fn page(&mut self, page: ObjectId) -> Result<Cost> {
        let resources = self.page_resources(page).unwrap_or(self.empty);
        let dictionary =
            self.document.get_dictionary(page).map_err(|_| RedactionError::InvalidPdf)?;
        // The content streams are interpreted as one sequence.
        let contents = dictionary.get(b"Contents").ok();
        let contents: Vec<ObjectId> = match contents.and_then(|c| self.resolve(c)) {
            Some(Object::Array(items)) => items.iter().filter_map(|i| self.stream_id(i)).collect(),
            _ => contents.and_then(|c| self.stream_id(c)).into_iter().collect(),
        };
        let mut total = self.sequence(&contents, resources)?;
        // Annotation appearances are drawn after the page, as forms in a fresh graphics state,
        // with their own resources or else the page's.
        let annotations = dictionary.get(b"Annots").ok().and_then(|a| self.resolve(a));
        if let Some(Object::Array(annotations)) = annotations {
            for annotation in annotations {
                if total.operators > MAX_OPERATORS {
                    break;
                }
                let Some(annotation) = self.dictionary(annotation) else { continue };
                let Some(appearance) = self.appearance(annotation) else { continue };
                let Some(form) = self.stream_dictionary(appearance) else { continue };
                let scope = self.scope(form, resources);
                let cost = self.stream(appearance, scope)?;
                total.charge(cost, 1);
            }
        }
        Ok(total)
    }

    /// The normal appearance the interpreter draws: `/N` itself when it is a stream, else the
    /// state `/AS` names in it, else its `/Off` state.
    fn appearance(&self, annotation: &'d Dictionary) -> Option<ObjectId> {
        let normal = self.dictionary(annotation.get(b"AP").ok()?)?.get(b"N").ok()?;
        if let Some(id) = self.stream_id(normal) {
            return Some(id);
        }
        let states = self.dictionary(normal)?;
        let state = |key: &[u8]| states.get(key).ok().and_then(|s| self.stream_id(s));
        annotation.get(b"AS").ok().and_then(name).and_then(state).or_else(|| state(b"Off"))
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
                    let operands = &operation.operands;
                    let last = operands.last();
                    let named = || last.and_then(name).map(<[u8]>::to_vec);
                    summary.names_resources |= match operator {
                        "Do" | "gs" | "Tf" | "sh" => true,
                        "scn" | "SCN" | "BDC" => last.and_then(name).is_some(),
                        _ => false,
                    };
                    let event = match operator {
                        "Do" => named().map(Event::Form),
                        "scn" | "SCN" => named().map(Event::Pattern),
                        "gs" => named().map(Event::State),
                        "Tf" => {
                            operands.first().and_then(name).map(|font| Event::Font(font.to_vec()))
                        }
                        "Tj" | "'" | "\"" | "TJ" => Some(Event::Text(shown(last))),
                        "BI" => Some(Event::Inline(match operands.as_slice() {
                            [Object::Stream(image)] => stored_pixels(self.document, image),
                            _ => None,
                        })),
                        _ if PAINTS.contains(&operator) => Some(Event::Paint),
                        _ => None,
                    };
                    summary.events.extend(event);
                }
            }
            // Every operator takes at least two bytes with its separator.
            Err(_) => summary.operators = bytes.len() as u64 / 2 + 1,
        }
        let summary = Rc::new(summary);
        self.summaries.insert(id, summary.clone());
        Ok(summary)
    }

    /// The memoised cost of one stream interpreted with `scope`.
    fn stream(&mut self, id: ObjectId, scope: Scope<'d>) -> Result<Cost> {
        let key = (id, scope_key(scope));
        if let Some(cost) = self.costs.get(&key) {
            return Ok(*cost);
        }
        if !self.active.insert(key) || self.costs.len() + self.active.len() > MAX_SCOPES {
            return Err(RedactionError::LimitExceeded);
        }
        let cost = self.sequence(&[id], scope)?;
        self.active.remove(&key);
        self.costs.insert(key, cost);
        Ok(cost)
    }

    /// The pixels an image XObject and its masks decode to, refused past the per-image limit.
    fn image(&mut self, id: ObjectId) -> Result<u64> {
        if let Some(pixels) = self.images.get(&id) {
            return Ok(*pixels);
        }
        let Ok(stream) = self.document.get_object(id).and_then(Object::as_stream) else {
            return Ok(0);
        };
        let mut pixels = stored_pixels(self.document, stream);
        for key in [b"SMask".as_slice(), b"Mask"] {
            let mask = stream.dict.get(key).ok().and_then(|mask| self.stream_id(mask));
            let mask = mask.and_then(|mask| self.document.get_object(mask).ok());
            if let Some(Object::Stream(mask)) = mask {
                let more = stored_pixels(self.document, mask);
                pixels = pixels.zip(more).map(|(a, b)| a.saturating_add(b));
            }
        }
        let pixels = pixels
            .filter(|pixels| *pixels <= MAX_IMAGE_PIXELS)
            .ok_or(RedactionError::LimitExceeded)?;
        self.images.insert(id, pixels);
        Ok(pixels)
    }

    /// The cost of streams interpreted one after another with `scope`. Events are read
    /// backwards, so the paints and shown bytes that follow a selection are known when it is met.
    fn sequence(&mut self, ids: &[ObjectId], scope: Scope<'d>) -> Result<Cost> {
        let mut cost = Cost::default();
        let per_byte = self.glyph_paints.saturating_add(1);
        for id in ids.iter().rev() {
            let summary = self.summary(*id)?;
            add(&mut cost.operators, summary.operators);
            for event in summary.events.iter().rev() {
                match event {
                    Event::Paint => add(&mut cost.paints, 1),
                    Event::Text(bytes) => {
                        add(&mut cost.text, *bytes);
                        add(&mut cost.paints, (*bytes).max(1).saturating_mul(per_byte));
                    }
                    Event::Inline(pixels) => {
                        let pixels = pixels
                            .filter(|pixels| *pixels <= MAX_IMAGE_PIXELS)
                            .ok_or(RedactionError::LimitExceeded)?;
                        add(&mut cost.pixels, pixels);
                        add(&mut cost.paints, 1);
                    }
                    Event::Form(key) => {
                        add(&mut cost.paints, 1);
                        let Some(child) = self.entry(scope, b"XObject", key) else { continue };
                        let Some(child) = self.stream_id(child) else { continue };
                        let Some(form) = self.stream_dictionary(child) else { continue };
                        match form.get(b"Subtype").ok().and_then(name) {
                            Some(b"Form") => {
                                let inner = self.stream(child, self.scope(form, scope))?;
                                cost.charge(inner, 1);
                                add(&mut cost.paints, inner.paints);
                                add(&mut cost.text, inner.text);
                            }
                            Some(b"Image") => {
                                let pixels = self.image(child)?;
                                add(&mut cost.pixels, pixels);
                            }
                            _ => {}
                        }
                    }
                    Event::State(key) => {
                        let Some(state) = self
                            .entry(scope, b"ExtGState", key)
                            .and_then(|state| self.dictionary(state))
                        else {
                            continue;
                        };
                        let group = state
                            .get(b"SMask")
                            .ok()
                            .and_then(|mask| self.dictionary(mask))
                            .and_then(|mask| mask.get(b"G").ok())
                            .and_then(|group| self.stream_id(group));
                        if let Some(group) = group
                            && let Some(form) = self.stream_dictionary(group)
                        {
                            let mask = self.stream(group, self.scope(form, scope))?;
                            cost.charge(mask, 1);
                        }
                        // A graphics state's /Font [font size] selects the font as Tf does.
                        let font = state
                            .get(b"Font")
                            .ok()
                            .and_then(|font| self.resolve(font))
                            .and_then(|font| font.as_array().ok())
                            .and_then(|items| items.first())
                            .and_then(|font| self.dictionary(font));
                        if let Some(font) = font {
                            let glyph = self.glyph_of(font, scope)?;
                            cost.charge(glyph, cost.text);
                        }
                    }
                    Event::Pattern(key) => {
                        let Some(pattern) = self.entry(scope, b"Pattern", key) else { continue };
                        let Some(pattern) = self.stream_id(pattern) else { continue };
                        let Some(dictionary) = self.stream_dictionary(pattern) else { continue };
                        let copies = tile_copies(dictionary);
                        // A pattern cell is interpreted with its own resources only.
                        let own = self.scope(dictionary, self.empty);
                        let mut cell = self.stream(pattern, own)?;
                        let repeat =
                            |value: u64| (value as f64 * copies).min(u64::MAX as f64) as u64;
                        cell.operators = repeat(cell.operators);
                        cell.pixels = repeat(cell.pixels);
                        cost.charge(cell, cost.paints);
                    }
                    Event::Font(key) => {
                        let font = self.entry(scope, b"Font", key);
                        let Some(font) = font.and_then(|font| self.dictionary(font)) else {
                            continue;
                        };
                        let glyph = self.glyph_of(font, scope)?;
                        cost.charge(glyph, cost.text);
                    }
                }
            }
        }
        Ok(cost)
    }

    /// The largest cost of one glyph of a Type 3 font, and nothing for other fonts. A glyph
    /// procedure is interpreted with its own resources, else the font's, else those of the stream
    /// that shows the text. That last stream is not known here, so a font where neither it nor a
    /// glyph procedure has resources, and that procedure looks anything up in them, is refused.
    fn glyph_of(&mut self, font: &'d Dictionary, scope: Scope<'d>) -> Result<Cost> {
        if font.get(b"Subtype").ok().and_then(name) != Some(b"Type3") {
            return Ok(Cost::default());
        }
        let memo = (scope_key(font), scope_key(scope));
        if let Some(cost) = self.glyphs.get(&memo) {
            return Ok(*cost);
        }
        let font_own = self.own(font);
        let procedures: Vec<ObjectId> = font
            .get(b"CharProcs")
            .ok()
            .and_then(|procedures| self.dictionary(procedures))
            .map(|procedures| procedures.iter().filter_map(|(_, p)| self.stream_id(p)).collect())
            .unwrap_or_default();
        let mut largest = Cost::default();
        for procedure in procedures {
            let Some(program) = self.stream_dictionary(procedure) else { continue };
            let own = self.own(program).or(font_own);
            if own.is_none() && self.summary(procedure)?.names_resources {
                return Err(RedactionError::UnsupportedContent);
            }
            let cost = self.stream(procedure, own.unwrap_or(scope))?;
            largest.operators = largest.operators.max(cost.operators);
            largest.paints = largest.paints.max(cost.paints);
            largest.pixels = largest.pixels.max(cost.pixels);
        }
        self.glyphs.insert(memo, largest);
        Ok(largest)
    }
}

/// The bytes a text-showing operator's last operand shows.
fn shown(operand: Option<&Object>) -> u64 {
    let string = |object: &Object| match object {
        Object::String(text, _) => text.len() as u64,
        _ => 0,
    };
    match operand {
        Some(Object::Array(items)) => items.iter().map(string).sum(),
        Some(other) => string(other),
        None => 0,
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
