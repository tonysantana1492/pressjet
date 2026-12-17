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
//! selected, found as a fixpoint so that glyphs showing text in other Type 3 fonts count theirs.
//! Every image drawn in any of these contexts is measured, and refused past the per-image limit,
//! and the pixels of all drawings together are bounded.
//!
//! Functions are costed per evaluation (calculator operators, sampled-table corners, stitched
//! parts) and refused past fixed limits. Evaluations the interpreter makes per use (the 256-entry
//! tables of Separation colour spaces and transfer functions) or per pixel (DeviceN images,
//! shadings) are counted as function operations. Shadings drawn where the measuring pass sees
//! them are charged there by their device area; in pattern cells, soft masks and Type 3 glyphs,
//! which only the rasterizer interprets, they are charged here for the largest page area.
//! Costs are memoised per stream, resource dictionary and context, so the walk visits each once,
//! and a cycle is refused, since the interpreter would expand it to its nesting limit.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use lopdf::{Dictionary, Document, Object, ObjectId};

use hayro::hayro_interpret::hayro_syntax::content::UntypedIter;
use hayro::hayro_interpret::hayro_syntax::object::Object as Syntax;

use super::pixels::{
    Coding, FUNCTION_OPERATIONS, MAX_IMAGE_PIXELS, MAX_PIECES, PIECE_WORK, decoded_pixels,
    inline_image_pixels,
};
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
/// Nesting followed while looking for fonts, functions, colour spaces and shadings in one object.
const MAX_OBJECT_DEPTH: u8 = 32;
/// Operators (with their operands) one PostScript calculator function may hold. Tint transforms
/// written by layout programs hold tens.
pub(super) const MAX_CALCULATOR_OPERATORS: u64 = 1_024;
/// Work one evaluation of any function may take: calculator operators, sampled-table corners
/// times their inputs and outputs, stitched parts.
const MAX_FUNCTION_COST: u64 = 4_096;
/// Values one sampled function's table may hold.
const MAX_FUNCTION_SAMPLES: u64 = 1 << 20;
/// Functions nested inside one function at most.
const MAX_FUNCTION_DEPTH: u8 = 8;
/// Function operations one redaction may run per pass outside the measuring pass's view: about
/// 1.3 seconds of calculator operators, as the measuring pass's work budget allows.
pub(super) const MAX_FUNCTION_OPERATIONS: u64 = 1 << 30;
/// The device pixels of the largest page: 2 000 pt at two pixels per point, squared.
const PAGE_PIXELS: u64 = 4_000 * 4_000;
/// Entries of the tables the interpreter builds for Separation colour spaces and transfer
/// functions, each one evaluation.
const TABLE_ENTRIES: u64 = 256;
/// Most paints one Type 3 glyph may make, the glyphs of the text it shows included.
pub(super) const MAX_GLYPH_PAINTS: u64 = 4_096;
/// Rounds of the glyph paint fixpoint at most: one per level of glyphs showing text.
const MAX_GLYPH_ROUNDS: usize = 8;
/// Operators summarised over the whole walk, which bounds the memory the summaries take.
const MAX_SUMMARISED: u64 = 2 * MAX_OPERATORS;
/// Events the walk may visit, all streams and rounds together.
pub(super) const MAX_EVENTS: u64 = 1 << 24;
/// Events visited between two reads of the clock.
const EVENT_STRIDE: u64 = 4_096;
/// Triangles one mesh shading may make, a patch counting as [`PATCH_TRIANGLES`].
pub(super) const MAX_MESH_TRIANGLES: u64 = 1 << 18;
/// Triangles one patch of a patch mesh counts as: a 20 by 20 grid. The interpreter halves a patch
/// until its pieces are small, which the measuring pass charges.
pub(super) const PATCH_TRIANGLES: u64 = 2 * 19 * 19;

const PAINTS: &[&str] = &["f", "F", "f*", "B", "B*", "b", "b*", "S", "s"];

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
    /// A shading painted by `sh`, which is also a paint.
    Shading(Vec<u8>),
    /// A stroke, which is also a paint, and the length of its path (its control polygon) in
    /// the user space it is stroked in.
    Stroke(u64),
    /// A dash pattern set by `d`: the length of one period, 0 for solid lines.
    Dash(f64),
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
    /// Function operations: evaluations times the cost of each.
    evaluations: u64,
    /// The length of the strokes in it and its forms, which a dash pattern set before them
    /// applies to.
    stroked: u64,
}

/// What interpreting every page once would cost.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Totals {
    pub(super) operators: u64,
    pub(super) pixels: u64,
    pub(super) evaluations: u64,
    /// The most function operations one device pixel of any shading in the document takes.
    pub(super) shading_sample: u64,
    /// The most paints one Type 3 glyph makes.
    pub(super) glyph_paints: u64,
}

/// The function operations a colour space takes: once per use, to fill a table, and per pixel.
#[derive(Clone, Copy, Default)]
struct Tint {
    per_use: u64,
    per_pixel: u64,
}

impl Tint {
    fn max(self, other: Tint) -> Tint {
        Tint {
            per_use: self.per_use.max(other.per_use),
            per_pixel: self.per_pixel.max(other.per_pixel),
        }
    }
}

/// What the document holds that is costed on its own: Type 3 fonts, functions, colour spaces
/// with tint transforms, and shadings.
#[derive(Default)]
struct Found<'d> {
    fonts: Vec<&'d Dictionary>,
    functions: Vec<&'d Object>,
    spaces: Vec<&'d Object>,
    shadings: Vec<&'d Object>,
    /// Whether a graphics state or soft mask has a transfer function.
    transfers: bool,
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
    /// The most a colour space of the document takes, for images whose colour space is a name.
    largest_tint: Tint,
    /// Whether the streams being costed are ones only the rasterizer interprets.
    hidden: bool,
    /// Whether a graphics state or soft mask of the document has a transfer function.
    transfers: bool,
    summaries: HashMap<ObjectId, Rc<Summary>>,
    costs: HashMap<(ObjectId, usize, bool), Cost>,
    glyphs: HashMap<(usize, usize), Cost>,
    images: HashMap<ObjectId, u64>,
    functions: HashMap<usize, u64>,
    meshes: HashMap<usize, u64>,
    active: HashSet<(ObjectId, usize, bool)>,
    /// Operators summarised so far, and events visited so far.
    summarised: u64,
    events: u64,
}

/// Refuses a document whose pages would interpret more than [`MAX_OPERATORS`] operators or draw
/// more than [`MAX_DOCUMENT_PIXELS`] image pixels, or that draws an image past the per-image
/// limit anywhere.
pub(super) fn check(document: &Document, deadline: &Deadline) -> Result<Totals> {
    let totals = totals(document, deadline)?;
    if totals.operators > MAX_OPERATORS
        || totals.pixels > MAX_DOCUMENT_PIXELS
        || totals.evaluations > MAX_FUNCTION_OPERATIONS
    {
        return Err(RedactionError::LimitExceeded);
    }
    Ok(totals)
}

/// The expanded cost of every page together.
pub(super) fn totals(document: &Document, deadline: &Deadline) -> Result<Totals> {
    let empty = Dictionary::new();
    let mut walker = Walker {
        document,
        deadline,
        empty: &empty,
        glyph_paints: 0,
        largest_tint: Tint::default(),
        hidden: false,
        transfers: false,
        summaries: HashMap::new(),
        costs: HashMap::new(),
        glyphs: HashMap::new(),
        images: HashMap::new(),
        functions: HashMap::new(),
        meshes: HashMap::new(),
        active: HashSet::new(),
        summarised: 0,
        events: 0,
    };
    let mut found = Found::default();
    for object in document.objects.values() {
        collect(object, 0, &mut found);
    }
    walker.transfers = found.transfers;
    // Every function is costed, and refused past the limits, whether or not it is used.
    for function in &found.functions {
        walker.function_cost(function, 0)?;
    }
    for space in &found.spaces {
        walker.largest_tint = walker.largest_tint.max(walker.tint(space, walker.empty, 0)?);
    }
    let mut totals = Totals::default();
    for shading in &found.shadings {
        // Every mesh is bounded, used or not, before the interpreter can build it.
        walker.mesh_triangles(shading)?;
        let Some(dictionary) = walker.dictionary(shading) else { continue };
        let (_, sample) = walker.shading(dictionary, walker.empty)?;
        totals.shading_sample = totals.shading_sample.max(sample);
    }
    totals.glyph_paints = walker.glyph_paints(&found.fonts)?;
    walker.glyph_paints = totals.glyph_paints;
    for page in document.get_pages().into_values() {
        let cost = walker.page(page)?;
        add(&mut totals.operators, cost.operators);
        add(&mut totals.pixels, cost.pixels);
        add(&mut totals.evaluations, cost.evaluations);
        if totals.operators > MAX_OPERATORS
            || totals.pixels > MAX_DOCUMENT_PIXELS
            || totals.evaluations > MAX_FUNCTION_OPERATIONS
        {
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
    /// Charges a dash pattern set before the strokes counted so far: one operator for each dash
    /// along them. A pattern of no length draws solid lines.
    fn charge_dashes(&mut self, period: f64) {
        if period > 0.0 {
            let dashes = (self.stroked as f64 / period).ceil();
            add(&mut self.operators, if dashes.is_finite() { dashes as u64 } else { u64::MAX });
        }
    }

    /// Adds `other` drawn `times` times, without its paints and shown bytes.
    fn charge(&mut self, other: Cost, times: u64) {
        add(&mut self.operators, other.operators.saturating_mul(times));
        add(&mut self.pixels, other.pixels.saturating_mul(times));
        add(&mut self.evaluations, other.evaluations.saturating_mul(times));
    }
}

/// Collects what is costed on its own in an object, without following references.
fn collect<'d>(object: &'d Object, depth: u8, found: &mut Found<'d>) {
    if depth > MAX_OBJECT_DEPTH {
        return;
    }
    let dictionary = match object {
        Object::Dictionary(dictionary) => dictionary,
        Object::Stream(stream) => &stream.dict,
        Object::Array(items) => {
            let kind = items.first().and_then(name);
            if matches!(kind, Some(b"Separation" | b"DeviceN" | b"Indexed")) {
                found.spaces.push(object);
            }
            for item in items {
                collect(item, depth + 1, found);
            }
            return;
        }
        _ => return,
    };
    if dictionary.get(b"Subtype").ok().and_then(name) == Some(b"Type3") {
        found.fonts.push(dictionary);
    }
    if dictionary.has(b"FunctionType") {
        found.functions.push(object);
    }
    if dictionary.has(b"ShadingType") {
        found.shadings.push(object);
    }
    found.transfers |= dictionary.has(b"TR") || dictionary.has(b"TR2");
    for (_, value) in dictionary.iter() {
        collect(value, depth + 1, found);
    }
}

/// The operators and operands of a PostScript calculator function.
fn calculator_operators(program: &[u8]) -> u64 {
    let mut count = 0u64;
    let mut comment = false;
    let mut token = false;
    for byte in program {
        match byte {
            b'%' => comment = true,
            b'\n' | b'\r' if comment => comment = false,
            _ if comment => {}
            b'{' | b'}' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'\0' => token = false,
            _ => {
                if !token {
                    count += 1;
                }
                token = true;
            }
        }
    }
    count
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

/// The length of a path being built, as its control polygon, and where it stands.
#[derive(Default)]
struct PathLength {
    start: (f64, f64),
    current: (f64, f64),
    length: f64,
}

impl PathLength {
    fn to(&mut self, point: (f64, f64)) {
        self.length += (point.0 - self.current.0).hypot(point.1 - self.current.1);
        self.current = point;
    }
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

    /// The most paints one glyph of any Type 3 font makes, where a glyph that shows text counts
    /// each byte as one paint plus that most: found by rounds until it no longer grows. A font
    /// whose glyphs show text in itself is refused as a cycle; one that still grows after
    /// [`MAX_GLYPH_ROUNDS`] rounds, or makes more than [`MAX_GLYPH_PAINTS`], is refused.
    fn glyph_paints(&mut self, fonts: &[&'d Dictionary]) -> Result<u64> {
        let mut paints = 0;
        for _ in 0..MAX_GLYPH_ROUNDS {
            self.glyph_paints = paints;
            self.costs.clear();
            self.glyphs.clear();
            let mut largest = 0;
            for font in fonts {
                largest = largest.max(self.glyph_of(font, self.empty)?.paints);
            }
            if largest > MAX_GLYPH_PAINTS {
                return Err(RedactionError::LimitExceeded);
            }
            if largest == paints {
                // Costs found in the rounds count text with fewer paints than they have.
                self.costs.clear();
                self.glyphs.clear();
                return Ok(paints);
            }
            paints = largest;
        }
        Err(RedactionError::LimitExceeded)
    }

    /// The work of one evaluation of a function, refused past the limits.
    fn function_cost(&mut self, function: &'d Object, depth: u8) -> Result<u64> {
        if depth > MAX_FUNCTION_DEPTH {
            return Err(RedactionError::LimitExceeded);
        }
        let Some(resolved) = self.resolve(function) else { return Ok(0) };
        let key = std::ptr::from_ref(resolved) as usize;
        if let Some(cost) = self.functions.get(&key) {
            return Ok(*cost);
        }
        let (dictionary, stream) = match resolved {
            // A function per output, each evaluated.
            Object::Array(parts) => {
                let mut total = 0u64;
                for part in parts {
                    add(&mut total, self.function_cost(part, depth + 1)?);
                }
                return Ok(total);
            }
            Object::Dictionary(dictionary) => (dictionary, None),
            Object::Stream(stream) => (&stream.dict, Some(stream)),
            _ => return Ok(0),
        };
        let numbers = |key: &[u8]| -> Vec<u64> {
            dictionary
                .get(key)
                .ok()
                .and_then(|value| self.resolve(value))
                .and_then(|value| value.as_array().ok())
                .map(|items| {
                    items.iter().map(|item| item.as_i64().map_or(1, |n| n.max(0) as u64)).collect()
                })
                .unwrap_or_default()
        };
        let inputs = (numbers(b"Domain").len() / 2) as u64;
        let outputs = ((numbers(b"Range").len() / 2).max(numbers(b"C0").len()).max(1)) as u64;
        let cost = match dictionary.get(b"FunctionType").and_then(Object::as_i64).ok() {
            Some(0) => {
                let samples = numbers(b"Size")
                    .into_iter()
                    .fold(outputs, |total, size| total.saturating_mul(size));
                if samples > MAX_FUNCTION_SAMPLES || inputs > 32 {
                    return Err(RedactionError::LimitExceeded);
                }
                // Each evaluation interpolates between 2^inputs corners of the table.
                (1u64 << inputs).saturating_mul(inputs + outputs)
            }
            Some(2) => outputs + 1,
            Some(3) => {
                let parts = dictionary
                    .get(b"Functions")
                    .ok()
                    .and_then(|parts| self.resolve(parts))
                    .and_then(|parts| parts.as_array().ok());
                let mut largest = 0u64;
                for part in parts.into_iter().flatten() {
                    largest = largest.max(self.function_cost(part, depth + 1)?);
                }
                largest.saturating_add(parts.map_or(0, |parts| parts.len() as u64))
            }
            Some(4) => {
                let program = stream
                    .map(|stream| stream.get_plain_content_with_limit(MAX_STREAM_BYTES))
                    .transpose()
                    .map_err(|_| RedactionError::LimitExceeded)?
                    .unwrap_or_default();
                let operators = calculator_operators(&program);
                if operators > MAX_CALCULATOR_OPERATORS {
                    return Err(RedactionError::LimitExceeded);
                }
                operators
            }
            _ => 1,
        };
        if cost > MAX_FUNCTION_COST {
            return Err(RedactionError::LimitExceeded);
        }
        self.functions.insert(key, cost);
        Ok(cost)
    }

    /// The function operations a colour space takes. Separation and one-colourant DeviceN
    /// spaces, and the palettes of Indexed ones, are evaluated into a 256-entry table each time
    /// one is made; DeviceN spaces of more colourants are evaluated for each pixel.
    fn tint(&mut self, space: &'d Object, scope: Scope<'d>, depth: u8) -> Result<Tint> {
        if depth > MAX_FUNCTION_DEPTH {
            return Err(RedactionError::LimitExceeded);
        }
        let Some(space) = self.resolve(space) else { return Ok(Tint::default()) };
        let items = match space {
            Object::Name(named) => {
                return match self.entry(scope, b"ColorSpace", named) {
                    Some(resource) => self.tint(resource, self.empty, depth + 1),
                    None => Ok(Tint::default()),
                };
            }
            Object::Array(items) => items,
            _ => return Ok(Tint::default()),
        };
        Ok(match items.first().and_then(name) {
            Some(b"Separation") => {
                let cost = match items.get(3) {
                    Some(function) => self.function_cost(function, 0)?,
                    None => 0,
                };
                Tint { per_use: TABLE_ENTRIES.saturating_mul(cost), per_pixel: 0 }
            }
            Some(b"DeviceN") => {
                let cost = match items.get(3) {
                    Some(function) => self.function_cost(function, 0)?,
                    None => 0,
                };
                let colourants = items
                    .get(1)
                    .and_then(|names| self.resolve(names))
                    .and_then(|names| names.as_array().ok())
                    .map_or(0, Vec::len);
                if colourants <= 1 {
                    Tint { per_use: TABLE_ENTRIES.saturating_mul(cost), per_pixel: 0 }
                } else {
                    Tint { per_use: 0, per_pixel: cost }
                }
            }
            Some(b"Indexed") => {
                let base = match items.get(1) {
                    Some(base) => self.tint(base, scope, depth + 1)?,
                    None => Tint::default(),
                };
                let palette = TABLE_ENTRIES.saturating_mul(base.per_pixel);
                Tint { per_use: base.per_use.saturating_add(palette), per_pixel: 0 }
            }
            Some(b"Pattern") => match items.get(1) {
                Some(base) => self.tint(base, scope, depth + 1)?,
                None => Tint::default(),
            },
            _ => Tint::default(),
        })
    }

    /// The colour components a colour space has, for the size of mesh data; 1 when unknown,
    /// which counts the most vertices.
    fn components(&self, space: Option<&'d Object>) -> u64 {
        let Some(space) = space.and_then(|space| self.resolve(space)) else { return 1 };
        match space {
            Object::Name(name) => match name.as_slice() {
                b"DeviceRGB" | b"RGB" => 3,
                b"DeviceCMYK" | b"CMYK" => 4,
                _ => 1,
            },
            Object::Array(items) => match items.first().and_then(name) {
                Some(b"ICCBased") => items
                    .get(1)
                    .and_then(|profile| self.dictionary(profile))
                    .and_then(|profile| profile.get(b"N").and_then(Object::as_i64).ok())
                    .map_or(1, |n| n.clamp(1, 32) as u64),
                Some(b"DeviceN") => items
                    .get(1)
                    .and_then(|names| self.resolve(names))
                    .and_then(|names| names.as_array().ok())
                    .map_or(1, |names| names.len().clamp(1, 32) as u64),
                Some(b"Lab" | b"CalRGB") => 3,
                _ => 1,
            },
            _ => 1,
        }
    }

    /// The triangles a mesh shading (types 4 to 7) can make: its data's bits over the fewest
    /// bits one vertex, or one patch, takes, a patch counting as the triangles it is split into.
    /// Refused past [`MAX_MESH_TRIANGLES`]; other shadings make none.
    fn mesh_triangles(&mut self, shading: &'d Object) -> Result<u64> {
        let Some(Object::Stream(stream)) = self.resolve(shading) else { return Ok(0) };
        let key = std::ptr::from_ref(stream) as usize;
        if let Some(triangles) = self.meshes.get(&key) {
            return Ok(*triangles);
        }
        let dict = &stream.dict;
        let kind = dict.get(b"ShadingType").and_then(Object::as_i64).ok();
        if !matches!(kind, Some(4..=7)) {
            return Ok(0);
        }
        let number = |key: &[u8]| {
            dict.get(key)
                .ok()
                .and_then(|value| self.resolve(value))
                .and_then(|value| value.as_i64().ok())
                .map_or(0, |bits| bits.clamp(0, 64) as u64)
        };
        let (coordinate, component, flag) =
            (number(b"BitsPerCoordinate"), number(b"BitsPerComponent"), number(b"BitsPerFlag"));
        let colours =
            if dict.has(b"Function") { 1 } else { self.components(dict.get(b"ColorSpace").ok()) };
        let bits = stream
            .get_plain_content_with_limit(MAX_STREAM_BYTES)
            .map_err(|_| RedactionError::LimitExceeded)?
            .len() as u64
            * 8;
        let over = |size: u64| bits / size.max(1);
        let triangles = match kind {
            Some(4) => over(flag + 2 * coordinate + colours * component),
            Some(5) => 2 * over(2 * coordinate + colours * component),
            Some(6) => over(flag + 16 * coordinate + 2 * colours * component)
                .saturating_mul(PATCH_TRIANGLES),
            _ => over(flag + 24 * coordinate + 2 * colours * component)
                .saturating_mul(PATCH_TRIANGLES),
        };
        if triangles > MAX_MESH_TRIANGLES {
            return Err(RedactionError::LimitExceeded);
        }
        self.meshes.insert(key, triangles);
        Ok(triangles)
    }

    /// The function operations the pieces of a mesh of `triangles` triangles take at most. The
    /// interpreter halves triangles whose colours it cannot blend directly: those without a
    /// function, in a colour space other than device gray or RGB or under a transfer function. It
    /// makes [`MAX_PIECES`] of the visible part of their boxes, but of a thin triangle up to
    /// twice the root of that part of its box is visible.
    fn mesh_pieces(&self, shading: &Dictionary, triangles: u64) -> u64 {
        let space = shading.get(b"ColorSpace").ok().and_then(|space| self.resolve(space));
        let direct =
            matches!(space.and_then(name), Some(b"DeviceGray" | b"G" | b"DeviceRGB" | b"RGB"));
        if shading.has(b"Function") || direct && !self.transfers {
            return 0;
        }
        let meshes = triangles.min(2 * triangles.isqrt().saturating_add(1));
        meshes.saturating_mul(MAX_PIECES as u64).saturating_mul(PIECE_WORK * FUNCTION_OPERATIONS)
    }

    /// A shading's function operations once per use, and per device pixel.
    fn shading(&mut self, shading: &'d Dictionary, scope: Scope<'d>) -> Result<(u64, u64)> {
        let function = match shading.get(b"Function") {
            Ok(function) => self.function_cost(function, 0)?,
            Err(_) => 0,
        };
        let tint = match shading.get(b"ColorSpace") {
            Ok(space) => self.tint(space, scope, 0)?,
            Err(_) => Tint::default(),
        };
        Ok((tint.per_use, function.saturating_add(tint.per_pixel)))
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
        let mut path = PathLength::default();
        // The interpreter's own reader, so that operators and inline images are split exactly
        // as it splits them; it bounds the nesting and the number of operands itself.
        let mut instructions = UntypedIter::new(&bytes);
        while let Some(instruction) = instructions.next() {
            let operator: &[u8] = instruction.operator;
            let operands: Vec<&Syntax<'_>> = instruction.operands().collect();
            if operator == b"BI" {
                let pixels = match operands.last() {
                    Some(Syntax::Stream(image)) => inline_image_pixels(image),
                    _ => None,
                };
                summary.events.push(Event::Inline(pixels));
            }
            summary.operators += 1;
            if summary.operators > MAX_OPERATORS {
                return Err(RedactionError::LimitExceeded);
            }
            let last = operands.last();
            let named = || match last {
                Some(Syntax::Name(name)) => Some(name.to_vec()),
                _ => None,
            };
            let numbers: Vec<f64> = operands
                .iter()
                .map(|value| match value {
                    Syntax::Number(number) => number.as_f64(),
                    _ => 0.0,
                })
                .collect();
            let point = |index: usize| -> (f64, f64) {
                let at = numbers.len().saturating_sub(index * 2);
                (
                    numbers.get(at).copied().unwrap_or(0.0),
                    numbers.get(at + 1).copied().unwrap_or(0.0),
                )
            };
            summary.names_resources |= match operator {
                b"Do" | b"gs" | b"Tf" | b"sh" => true,
                b"scn" | b"SCN" | b"BDC" => named().is_some(),
                _ => false,
            };
            let event = match operator {
                b"Do" => named().map(Event::Form),
                b"scn" | b"SCN" => named().map(Event::Pattern),
                b"gs" => named().map(Event::State),
                b"sh" => named().map(Event::Shading),
                b"Tf" => match operands.len().checked_sub(2).and_then(|at| operands.get(at)) {
                    Some(Syntax::Name(font)) => Some(Event::Font(font.to_vec())),
                    _ => None,
                },
                b"Tj" | b"'" | b"\"" => Some(Event::Text(match last {
                    Some(Syntax::String(text)) => text.as_bytes().len() as u64,
                    _ => 0,
                })),
                // The interpreter shows the strings at the array's top level.
                b"TJ" => Some(Event::Text(match last {
                    Some(Syntax::Array(items)) => items
                        .iter::<Syntax<'_>>()
                        .map(|item| match item {
                            Syntax::String(text) => text.as_bytes().len() as u64,
                            _ => 0,
                        })
                        .fold(0, u64::saturating_add),
                    _ => 0,
                })),
                b"d" => match operands.len().checked_sub(2).and_then(|at| operands.get(at)) {
                    Some(Syntax::Array(lengths)) => {
                        let lengths: Vec<f64> = lengths
                            .iter::<Syntax<'_>>()
                            .filter_map(|item| match item {
                                Syntax::Number(number) => Some(number.as_f64().abs()),
                                _ => None,
                            })
                            .collect();
                        let sum: f64 = lengths.iter().sum();
                        Some(Event::Dash(if lengths.len() % 2 == 1 { sum * 2.0 } else { sum }))
                    }
                    _ => None,
                },
                b"m" => {
                    path.start = point(1);
                    path.current = path.start;
                    None
                }
                b"l" => {
                    path.to(point(1));
                    None
                }
                b"c" => {
                    for index in [3, 2, 1] {
                        path.to(point(index));
                    }
                    None
                }
                b"v" | b"y" => {
                    for index in [2, 1] {
                        path.to(point(index));
                    }
                    None
                }
                b"re" => {
                    let (width, height) = point(1);
                    path.length += 2.0 * (width.abs() + height.abs());
                    path.start = point(2);
                    path.current = path.start;
                    None
                }
                b"h" => {
                    path.to(path.start);
                    None
                }
                b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" => {
                    let length = path.length.ceil();
                    path.length = 0.0;
                    Some(Event::Stroke(if length.is_finite() { length as u64 } else { u64::MAX }))
                }
                b"f" | b"F" | b"f*" | b"n" => {
                    path.length = 0.0;
                    Some(Event::Paint)
                }
                _ if PAINTS.contains(&std::str::from_utf8(operator).unwrap_or("")) => {
                    Some(Event::Paint)
                }
                _ => None,
            };
            summary.events.extend(event);
        }
        self.summarised = self.summarised.saturating_add(summary.operators);
        if self.summarised > MAX_SUMMARISED {
            return Err(RedactionError::LimitExceeded);
        }
        let summary = Rc::new(summary);
        self.summaries.insert(id, summary.clone());
        Ok(summary)
    }

    /// The memoised cost of one stream interpreted with `scope`.
    fn stream(&mut self, id: ObjectId, scope: Scope<'d>) -> Result<Cost> {
        let key = (id, scope_key(scope), self.hidden);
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

    /// The memoised cost of a stream only the rasterizer interprets.
    fn hidden_stream(&mut self, id: ObjectId, scope: Scope<'d>) -> Result<Cost> {
        let visible = !std::mem::replace(&mut self.hidden, true);
        let cost = self.stream(id, scope);
        if visible {
            self.hidden = false;
        }
        cost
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
                self.events += 1;
                if self.events > MAX_EVENTS {
                    return Err(RedactionError::LimitExceeded);
                }
                if self.events.is_multiple_of(EVENT_STRIDE) {
                    self.deadline.check()?;
                }
                if cost.operators > MAX_OPERATORS
                    || cost.pixels > MAX_DOCUMENT_PIXELS
                    || cost.evaluations > MAX_FUNCTION_OPERATIONS
                {
                    return Err(RedactionError::LimitExceeded);
                }
                match event {
                    Event::Stroke(length) => {
                        add(&mut cost.stroked, *length);
                        add(&mut cost.paints, 1);
                        add(&mut cost.evaluations, self.largest_tint.per_pixel);
                    }
                    Event::Dash(period) => cost.charge_dashes(*period),
                    Event::Paint => {
                        add(&mut cost.paints, 1);
                        add(&mut cost.evaluations, self.largest_tint.per_pixel);
                    }
                    Event::Text(bytes) => {
                        add(&mut cost.text, *bytes);
                        add(&mut cost.paints, (*bytes).max(1).saturating_mul(per_byte));
                        add(&mut cost.evaluations, self.largest_tint.per_pixel);
                    }
                    Event::Inline(pixels) => {
                        let pixels = pixels
                            .filter(|pixels| *pixels <= MAX_IMAGE_PIXELS)
                            .ok_or(RedactionError::LimitExceeded)?;
                        add(&mut cost.pixels, pixels);
                        add(&mut cost.paints, 1);
                        // An inline image's colour space is costed as the document's largest.
                        let tint = self.largest_tint;
                        let per_pixel = tint.per_pixel.saturating_mul(pixels);
                        add(&mut cost.evaluations, tint.per_use.saturating_add(per_pixel));
                    }
                    Event::Shading(key) => {
                        add(&mut cost.paints, 1);
                        let Some(object) = self.entry(scope, b"Shading", key) else { continue };
                        let Some(shading) = self.dictionary(object) else { continue };
                        let (per_use, per_pixel) = self.shading(shading, scope)?;
                        let triangles = self.mesh_triangles(object)?;
                        add(&mut cost.evaluations, per_use);
                        if self.hidden {
                            // Each triangle of a mesh is sampled over its box, up to the page.
                            let area = PAGE_PIXELS.saturating_mul(triangles.max(1));
                            add(
                                &mut cost.evaluations,
                                per_pixel.saturating_add(1).saturating_mul(area),
                            );
                            add(&mut cost.evaluations, self.mesh_pieces(shading, triangles));
                        }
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
                                add(&mut cost.stroked, inner.stroked);
                            }
                            Some(b"Image") => {
                                let pixels = self.image(child)?;
                                add(&mut cost.pixels, pixels);
                                let tint = match form.get(b"ColorSpace") {
                                    Ok(space) => self.tint(space, scope, 0)?,
                                    Err(_) => Tint::default(),
                                };
                                let per_pixel = tint.per_pixel.saturating_mul(pixels);
                                add(&mut cost.evaluations, tint.per_use.saturating_add(per_pixel));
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
                            let mask = self.hidden_stream(group, self.scope(form, scope))?;
                            cost.charge(mask, 1);
                        }
                        // Transfer functions, of the soft mask and of the state, are evaluated
                        // into 256-entry tables each time they are used.
                        let mask_transfer = state
                            .get(b"SMask")
                            .ok()
                            .and_then(|mask| self.dictionary(mask))
                            .and_then(|mask| mask.get(b"TR").ok());
                        let transfers =
                            [mask_transfer, state.get(b"TR2").ok(), state.get(b"TR").ok()];
                        for transfer in transfers.into_iter().flatten() {
                            let cost_of = self.function_cost(transfer, 0)?;
                            add(&mut cost.evaluations, TABLE_ENTRIES.saturating_mul(cost_of));
                        }
                        // A graphics state's /D [array phase] sets the dash pattern as d does.
                        let dashes = state
                            .get(b"D")
                            .ok()
                            .and_then(|dash| self.resolve(dash))
                            .and_then(|dash| dash.as_array().ok())
                            .and_then(|dash| dash.first())
                            .and_then(|array| self.resolve(array))
                            .and_then(|array| array.as_array().ok());
                        if let Some(array) = dashes {
                            let lengths: Vec<f64> = array
                                .iter()
                                .map(|length| length.as_float().map_or(0.0, |n| f64::from(n).abs()))
                                .collect();
                            let sum: f64 = lengths.iter().sum();
                            let period = if lengths.len() % 2 == 1 { sum * 2.0 } else { sum };
                            cost.charge_dashes(period);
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
                            add(&mut cost.stroked, glyph.stroked.saturating_mul(cost.text));
                        }
                    }
                    Event::Pattern(key) => {
                        let Some(pattern) = self.entry(scope, b"Pattern", key) else { continue };
                        let Some(pattern_id) = self.stream_id(pattern) else {
                            // A shading pattern: its table once, and its pixels for every paint
                            // the measuring pass does not see.
                            let object = self
                                .dictionary(pattern)
                                .and_then(|pattern| pattern.get(b"Shading").ok());
                            let shading = object.and_then(|shading| self.dictionary(shading));
                            if let (Some(object), Some(shading)) = (object, shading) {
                                let (per_use, per_pixel) = self.shading(shading, self.empty)?;
                                let triangles = self.mesh_triangles(object)?;
                                add(&mut cost.evaluations, per_use);
                                if self.hidden {
                                    let area = PAGE_PIXELS.saturating_mul(triangles.max(1));
                                    let each = per_pixel
                                        .saturating_add(1)
                                        .saturating_mul(area)
                                        .saturating_add(self.mesh_pieces(shading, triangles));
                                    add(&mut cost.evaluations, each.saturating_mul(cost.paints));
                                }
                            }
                            continue;
                        };
                        let pattern = pattern_id;
                        let Some(dictionary) = self.stream_dictionary(pattern) else { continue };
                        let copies = tile_copies(dictionary);
                        // A pattern cell is interpreted with its own resources only.
                        let own = self.scope(dictionary, self.empty);
                        let mut cell = self.hidden_stream(pattern, own)?;
                        let repeat =
                            |value: u64| (value as f64 * copies).min(u64::MAX as f64) as u64;
                        cell.operators = repeat(cell.operators);
                        cell.pixels = repeat(cell.pixels);
                        cell.evaluations = repeat(cell.evaluations);
                        cost.charge(cell, cost.paints);
                    }
                    Event::Font(key) => {
                        let font = self.entry(scope, b"Font", key);
                        let Some(font) = font.and_then(|font| self.dictionary(font)) else {
                            continue;
                        };
                        let glyph = self.glyph_of(font, scope)?;
                        cost.charge(glyph, cost.text);
                        // Glyph procedures stroke with the dash pattern of the text.
                        add(&mut cost.stroked, glyph.stroked.saturating_mul(cost.text));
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
            let cost = self.hidden_stream(procedure, own.unwrap_or(scope))?;
            largest.operators = largest.operators.max(cost.operators);
            largest.paints = largest.paints.max(cost.paints);
            largest.pixels = largest.pixels.max(cost.pixels);
            largest.evaluations = largest.evaluations.max(cost.evaluations);
            largest.stroked = largest.stroked.max(cost.stroked);
        }
        self.glyphs.insert(memo, largest);
        Ok(largest)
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
