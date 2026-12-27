//! What one page shows: every glyph of its text with its place, and the boxes painted around it.
//! Form XObjects are read where the page draws them, each drawing on its own.

use std::collections::HashMap;
use std::ops::Range;

use lopdf::{Dictionary, Document, Object, ObjectId};

use super::lexer::{Lexer, Operand};
use super::pdf_font::PdfFont;

pub(super) const DAMAGED: &str = "The PDF has page content that cannot be read";
/// The most decoded bytes read from one page and the forms it draws.
const MAX_CONTENT: usize = 32 << 20;
const MAX_GLYPHS: usize = 400_000;
const MAX_FORMS: usize = 512;
const MAX_FORM_DEPTH: usize = 8;
const MAX_SAVES: usize = 512;
const MAX_FONTS: usize = 256;
const MAX_BOXES: usize = 20_000;

pub(super) type Matrix = [f64; 6];
pub(super) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The matrix that applies `first`, then `then`.
pub(super) fn multiply(first: &Matrix, then: &Matrix) -> Matrix {
    let [a, b, c, d, e, f] = *first;
    let [ta, tb, tc, td, te, tf] = *then;
    [
        a * ta + b * tc,
        a * tb + b * td,
        c * ta + d * tc,
        c * tb + d * td,
        e * ta + f * tc + te,
        e * tb + f * td + tf,
    ]
}

pub(super) fn invert(matrix: &Matrix) -> Option<Matrix> {
    let [a, b, c, d, e, f] = *matrix;
    let determinant = a * d - b * c;
    if !determinant.is_normal() {
        return None;
    }
    let inverse = [
        d / determinant,
        -b / determinant,
        -c / determinant,
        a / determinant,
        (c * f - d * e) / determinant,
        (b * e - a * f) / determinant,
    ];
    inverse.iter().all(|value| value.is_finite()).then_some(inverse)
}

pub(super) fn apply(matrix: &Matrix, x: f64, y: f64) -> (f64, f64) {
    let [a, b, c, d, e, f] = *matrix;
    (a * x + c * y + e, b * x + d * y + f)
}

/// A box in the page's own coordinates, its sides parallel to the page's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bounds {
    const NONE: Bounds = Bounds {
        x0: f64::INFINITY,
        y0: f64::INFINITY,
        x1: f64::NEG_INFINITY,
        y1: f64::NEG_INFINITY,
    };
    pub const ALL: Bounds = Bounds {
        x0: f64::NEG_INFINITY,
        y0: f64::NEG_INFINITY,
        x1: f64::INFINITY,
        y1: f64::INFINITY,
    };

    fn add(&mut self, (x, y): (f64, f64)) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    pub fn within(&self, other: &Bounds) -> Bounds {
        Bounds {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.x0 > self.x1 || self.y0 > self.y1
    }
}

/// A content stream the page shows: its own, or that of a form drawn by another.
pub(super) struct Stream<'d> {
    pub content: Vec<u8>,
    pub resources: Option<&'d Dictionary>,
    pub form: Option<Form>,
}

pub(super) struct Form {
    pub id: ObjectId,
    /// The stream that draws it and the bytes of that `Do`.
    pub parent: usize,
    pub call: Range<usize>,
}

/// A marked-content sequence: what its text means to a tagged PDF.
pub(super) struct Mark {
    pub parent: Option<usize>,
    pub stream: usize,
    pub id: Option<i64>,
    /// Ranges of inline ActualText properties that are no longer valid after an edit.
    pub actual_text: Vec<Range<usize>>,
    /// This mark or an enclosing mark uses a shared ActualText resource.
    pub shared_actual_text: bool,
}

/// One `BT` … `ET`.
#[derive(Default)]
pub(super) struct TextObject {
    /// The operators that only move the text position, with what must stay in their place.
    pub moves: Vec<(Range<usize>, String)>,
    pub shows: Vec<usize>,
    /// A show starts where one that could not be measured ends.
    pub lost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShowKind {
    /// `Tj` or `TJ`.
    Plain,
    /// `'`, which moves to the next line first.
    NextLine,
    /// `"`, which sets word and character spacing as well.
    Spaced,
}

/// One operator that shows text.
pub(super) struct Show {
    pub stream: usize,
    pub object: usize,
    pub range: Range<usize>,
    pub kind: ShowKind,
    /// The operand of `Tj`, `'` or `"`.
    pub plain: Vec<u8>,
    pub font: usize,
    /// The resource name the font was selected by.
    pub font_name: Option<Vec<u8>>,
    pub size: f64,
    pub char_space: f64,
    pub word_space: f64,
    pub stretch: f64,
    pub rise: f64,
    /// Neither filled nor stroked: the text layer of a scan, or a clip.
    pub invisible: bool,
    /// The text matrix it starts with.
    pub start: Matrix,
    pub page: Matrix,
    pub glyphs: Range<usize>,
    pub mark: Option<usize>,
    pub clip: Bounds,
    /// The unit vector the text runs along, and the one it stands on, on the page.
    pub along: (f64, f64),
    pub up: (f64, f64),
    /// Page units per unit of text space, along and up.
    pub scale: (f64, f64),
    /// The text runs left to right on a straight, upright baseline.
    pub regular: bool,
}

impl Show {
    /// The font size as it appears on the page.
    pub fn height(&self) -> f64 {
        self.size * self.scale.1
    }

    /// How far `width`, a fraction of the font size, moves the pen on the page.
    pub fn advance(&self, width: f64, space: bool) -> f64 {
        let word = if space { self.word_space } else { 0.0 };
        (width * self.size + self.char_space + word) * self.stretch * self.scale.0
    }
}

pub(super) struct Glyph {
    pub show: usize,
    pub code: u32,
    pub text: Option<String>,
    /// Its origin along and above the page's origin, in the direction of its text.
    pub x: f64,
    pub y: f64,
    pub advance: f64,
}

pub(super) struct Scene<'d> {
    pub streams: Vec<Stream<'d>>,
    pub fonts: Vec<PdfFont<'d>>,
    pub objects: Vec<TextObject>,
    pub shows: Vec<Show>,
    pub glyphs: Vec<Glyph>,
    pub marks: Vec<Mark>,
    /// Filled or stroked paths and images.
    pub boxes: Vec<Bounds>,
}

#[derive(Clone)]
struct State {
    page: Matrix,
    clip: Bounds,
    font: usize,
    font_name: Option<Vec<u8>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    stretch: f64,
    leading: f64,
    rise: f64,
    mode: i64,
}

struct Reader<'d> {
    document: &'d Document,
    scene: Scene<'d>,
    /// A font is read once, however many names and forms select it.
    known: HashMap<usize, usize>,
    bytes: usize,
}

/// The resources of a page, its own or inherited.
pub(super) fn page_resources(document: &Document, page: ObjectId) -> Option<&Dictionary> {
    let mut node = document.get_dictionary(page).ok()?;
    for _ in 0..64 {
        if let Ok(resources) = node.get_deref(b"Resources", document) {
            return resources.as_dict().ok();
        }
        node = node.get_deref(b"Parent", document).ok()?.as_dict().ok()?;
    }
    None
}

fn resource<'d>(
    document: &'d Document,
    resources: Option<&'d Dictionary>,
    kind: &[u8],
    name: &[u8],
) -> Option<(Option<ObjectId>, &'d Object)> {
    let list = resources?.get_deref(kind, document).ok()?.as_dict().ok()?;
    document.dereference(list.get(name).ok()?).ok()
}

pub(super) fn read_page<'d>(
    document: &'d Document,
    page: ObjectId,
) -> Result<Scene<'d>, &'static str> {
    let mut content = Vec::new();
    for id in document.get_page_contents(page) {
        let Ok(stream) = document.get_object(id).and_then(Object::as_stream) else { continue };
        let room = MAX_CONTENT.checked_sub(content.len()).ok_or(DAMAGED)?;
        content.extend(stream.decompressed_content_with_limit(room).map_err(|_| DAMAGED)?);
        content.push(b'\n');
    }
    let mut reader = Reader {
        document,
        scene: Scene {
            streams: Vec::new(),
            fonts: vec![PdfFont::missing()],
            objects: Vec::new(),
            shows: Vec::new(),
            glyphs: Vec::new(),
            marks: Vec::new(),
            boxes: Vec::new(),
        },
        known: HashMap::new(),
        bytes: 0,
    };
    let state = State {
        page: IDENTITY,
        clip: Bounds::ALL,
        font: 0,
        font_name: None,
        size: 0.0,
        char_space: 0.0,
        word_space: 0.0,
        stretch: 1.0,
        leading: 0.0,
        rise: 0.0,
        mode: 0,
    };
    let stream = Stream { content, resources: page_resources(document, page), form: None };
    reader.stream(stream, state, None, 0)?;
    Ok(reader.scene)
}

fn numbers<const N: usize>(operands: &[Operand]) -> Option<[f64; N]> {
    let last = operands.get(operands.len().checked_sub(N)?..)?;
    let mut values = [0.0; N];
    for (value, operand) in values.iter_mut().zip(last) {
        *value = operand.number()?;
    }
    Some(values)
}

impl<'d> Reader<'d> {
    fn font(&mut self, font: &'d Object) -> Result<usize, &'static str> {
        let Ok(font) = font.as_dict() else { return Ok(0) };
        let key = std::ptr::from_ref(font).addr();
        if let Some(known) = self.known.get(&key) {
            return Ok(*known);
        }
        if self.scene.fonts.len() >= MAX_FONTS {
            return Err("A page uses too many fonts");
        }
        self.scene.fonts.push(PdfFont::read(self.document, font));
        self.known.insert(key, self.scene.fonts.len() - 1);
        Ok(self.scene.fonts.len() - 1)
    }

    fn stream(
        &mut self,
        stream: Stream<'d>,
        mut state: State,
        outer_mark: Option<usize>,
        depth: usize,
    ) -> Result<(), &'static str> {
        self.bytes += stream.content.len();
        if self.bytes > MAX_CONTENT {
            return Err("A page has too much content to edit");
        }
        let index = self.scene.streams.len();
        let resources = stream.resources;
        let content = stream.content.clone();
        self.scene.streams.push(stream);

        let mut saved: Vec<State> = Vec::new();
        let mut mark = outer_mark;
        let mut object: Option<usize> = None;
        let mut text = IDENTITY;
        let mut line = IDENTITY;
        // The end of the last show could not be worked out.
        let mut lost = false;
        // The parts of the current path, each on its own: a table's rules may be one path.
        let mut path: Vec<Bounds> = Vec::new();
        let mut clipping = false;
        let mut lexer = Lexer::new(&content);

        while let Some(operator) = lexer.next().map_err(|_| DAMAGED)? {
            let operands = &lexer.operands;
            let range = operator.range;
            match operator.name {
                b"q" => {
                    if saved.len() >= MAX_SAVES {
                        return Err(DAMAGED);
                    }
                    saved.push(state.clone());
                }
                b"Q" => {
                    if let Some(previous) = saved.pop() {
                        state = previous;
                    }
                }
                b"cm" => {
                    if let Some(matrix) = numbers::<6>(operands) {
                        state.page = multiply(&matrix, &state.page);
                    }
                }
                b"gs" => {
                    let font = operands
                        .first()
                        .and_then(Operand::name)
                        .and_then(|name| resource(self.document, resources, b"ExtGState", name))
                        .and_then(|(_, value)| value.as_dict().ok())
                        .and_then(|value| value.get_deref(b"Font", self.document).ok())
                        .and_then(|font| font.as_array().ok());
                    if let Some([font, size]) = font.map(Vec::as_slice) {
                        let font = self.document.dereference(font).map_err(|_| DAMAGED)?.1;
                        state.font = self.font(font)?;
                        state.font_name = None;
                        state.size = size.as_float().map_err(|_| DAMAGED)?.into();
                    }
                }

                b"BT" => {
                    text = IDENTITY;
                    line = IDENTITY;
                    lost = false;
                    self.scene.objects.push(TextObject::default());
                    object = Some(self.scene.objects.len() - 1);
                }
                b"ET" => object = None,
                b"Tc" => set(&mut state.char_space, operands),
                b"Tw" => set(&mut state.word_space, operands),
                b"Tz" => {
                    if let Some([percent]) = numbers(operands) {
                        state.stretch = percent / 100.0;
                    }
                }
                b"TL" => set(&mut state.leading, operands),
                b"Ts" => set(&mut state.rise, operands),
                b"Tr" => {
                    if let Some([mode]) = numbers(operands) {
                        state.mode = mode as i64;
                    }
                }
                b"Tf" => {
                    if let [.., Operand::Name(name), Operand::Number(size)] = operands.as_slice() {
                        let font = resource(self.document, resources, b"Font", name);
                        state.font = font.map_or(Ok(0), |(_, font)| self.font(font))?;
                        state.font_name = Some(name.clone());
                        state.size = *size;
                    }
                }
                name @ (b"Td" | b"TD" | b"Tm" | b"T*") => {
                    let mut keep = String::new();
                    match name {
                        b"Tm" => {
                            if let Some(matrix) = numbers::<6>(operands) {
                                line = matrix;
                            }
                        }
                        b"T*" => line = multiply(&translate(0.0, -state.leading), &line),
                        _ => {
                            let [x, y] = numbers(operands).ok_or(DAMAGED)?;
                            if name == b"TD" {
                                state.leading = -y;
                                keep = format!("{} TL", decimal(-y));
                            }
                            line = multiply(&translate(x, y), &line);
                        }
                    }
                    text = line;
                    lost = false;
                    if let Some(object) = object {
                        self.scene.objects[object].moves.push((range, keep));
                    }
                }
                name @ (b"Tj" | b"TJ" | b"'" | b"\"") => {
                    let kind = match name {
                        b"'" => ShowKind::NextLine,
                        b"\"" => ShowKind::Spaced,
                        _ => ShowKind::Plain,
                    };
                    if kind != ShowKind::Plain {
                        if kind == ShowKind::Spaced
                            && let [Operand::Number(word), Operand::Number(character), _] =
                                operands.as_slice()
                        {
                            state.word_space = *word;
                            state.char_space = *character;
                        }
                        line = multiply(&translate(0.0, -state.leading), &line);
                        text = line;
                        lost = false;
                    }
                    let Some(object) = object else { continue };
                    let single;
                    let items = match operands.last() {
                        Some(Operand::Array(items)) => items.as_slice(),
                        Some(item @ Operand::Text(_)) => {
                            single = [item.clone()];
                            &single
                        }
                        _ => continue,
                    };
                    let show =
                        self.show(index, object, range, kind, items, &state, &mut text, mark)?;
                    if lost {
                        self.scene.objects[object].lost = true;
                    }
                    lost |= self.scene.fonts[self.scene.shows[show].font].problem.is_some();
                }

                b"BMC" | b"BDC" => {
                    let properties = match operands.get(1) {
                        Some(Operand::Name(name)) => {
                            resource(self.document, resources, b"Properties", name)
                                .and_then(|(_, value)| value.as_dict().ok())
                                .map(|value| {
                                    let id = value.get_deref(b"MCID", self.document);
                                    (id.and_then(Object::as_i64).ok(), value.has(b"ActualText"))
                                })
                        }
                        Some(inline) => Some((
                            inline
                                .get(b"MCID")
                                .and_then(Operand::number)
                                .map(|number| number as i64),
                            inline.get(b"ActualText").is_some(),
                        )),
                        None => None,
                    };
                    let (id, replaces_text) = properties.unwrap_or_default();
                    let shared_actual_text =
                        replaces_text && matches!(operands.get(1), Some(Operand::Name(_)));
                    let actual_text = if replaces_text && !shared_actual_text {
                        Lexer::new(&content[range.clone()])
                            .dictionary_entry_ranges(b"ActualText")
                            .map_err(|_| DAMAGED)?
                            .into_iter()
                            .map(|entry| range.start + entry.start..range.start + entry.end)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    // Cache the inherited restriction once, even for deeply nested content.
                    let shared_actual_text = shared_actual_text
                        || mark.is_some_and(|outer| self.scene.marks[outer].shared_actual_text);
                    self.scene.marks.push(Mark {
                        parent: mark,
                        stream: index,
                        id,
                        actual_text,
                        shared_actual_text,
                    });
                    mark = Some(self.scene.marks.len() - 1);
                }
                b"EMC" => {
                    if mark != outer_mark {
                        mark = mark.and_then(|mark| self.scene.marks[mark].parent);
                    }
                }

                b"re" => {
                    if let Some([x, y, width, height]) = numbers(operands) {
                        let mut part = Bounds::NONE;
                        for (x, y) in
                            [(x, y), (x + width, y), (x, y + height), (x + width, y + height)]
                        {
                            part.add(apply(&state.page, x, y));
                        }
                        path.push(part);
                    }
                }
                name @ (b"m" | b"l" | b"c" | b"v" | b"y") => {
                    if name == b"m" || path.is_empty() {
                        path.push(Bounds::NONE);
                    }
                    let part = path.last_mut().ok_or(DAMAGED)?;
                    for pair in operands.as_chunks::<2>().0 {
                        if let [Operand::Number(x), Operand::Number(y)] = pair {
                            part.add(apply(&state.page, *x, *y));
                        }
                    }
                }
                b"W" | b"W*" => clipping = true,
                name @ (b"n" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*") => {
                    if name != b"n" {
                        for part in &path {
                            self.paint(part.within(&state.clip));
                        }
                    }
                    if clipping {
                        let mut whole = Bounds::NONE;
                        for part in &path {
                            whole.add((part.x0, part.y0));
                            whole.add((part.x1, part.y1));
                        }
                        state.clip = state.clip.within(&whole);
                    }
                    clipping = false;
                    path.clear();
                }
                b"Do" => {
                    let found = operands
                        .first()
                        .and_then(Operand::name)
                        .and_then(|name| resource(self.document, resources, b"XObject", name));
                    let Some((id, Object::Stream(drawn))) = found else { continue };
                    if drawn.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form") {
                        let mut image = Bounds::NONE;
                        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                            image.add(apply(&state.page, x, y));
                        }
                        self.paint(image.within(&state.clip));
                        continue;
                    }
                    let Some(id) = id else { continue };
                    if depth >= MAX_FORM_DEPTH || self.scene.streams.len() >= MAX_FORMS {
                        return Err("The page nests too many drawings to edit its text");
                    }
                    let content =
                        drawn.decompressed_content_with_limit(MAX_CONTENT).map_err(|_| DAMAGED)?;
                    let own = drawn
                        .dict
                        .get_deref(b"Resources", self.document)
                        .ok()
                        .and_then(|own| own.as_dict().ok());
                    let mut inner = state.clone();
                    let list = |key: &[u8]| {
                        drawn.dict.get_deref(key, self.document).ok()?.as_array().ok().map(|list| {
                            list.iter()
                                .filter_map(|item| self.document.dereference(item).ok())
                                .filter_map(|(_, item)| item.as_float().ok().map(f64::from))
                                .collect::<Vec<f64>>()
                        })
                    };
                    if let Some(matrix) =
                        list(b"Matrix").and_then(|matrix| Matrix::try_from(matrix).ok())
                    {
                        inner.page = multiply(&matrix, &inner.page);
                    }
                    if let Some(&[x0, y0, x1, y1]) = list(b"BBox").as_deref() {
                        let mut shown = Bounds::NONE;
                        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                            shown.add(apply(&inner.page, x, y));
                        }
                        inner.clip = inner.clip.within(&shown);
                    }
                    let form = Some(Form { id, parent: index, call: range });
                    let stream = Stream { content, resources: own.or(resources), form };
                    self.stream(stream, inner, mark, depth + 1)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn paint(&mut self, bounds: Bounds) {
        if !bounds.is_empty() && self.scene.boxes.len() < MAX_BOXES {
            self.scene.boxes.push(bounds);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of the state one operator reads")]
    fn show(
        &mut self,
        stream: usize,
        object: usize,
        range: Range<usize>,
        kind: ShowKind,
        items: &[Operand],
        state: &State,
        text: &mut Matrix,
        mark: Option<usize>,
    ) -> Result<usize, &'static str> {
        let whole = multiply(text, &state.page);
        let width = whole[0].hypot(whole[1]);
        let along = if width > 0.0 { (whole[0] / width, whole[1] / width) } else { (1.0, 0.0) };
        let up = (-along.1, along.0);
        // The part of the y axis that stands on the baseline; the rest leans the text.
        let height = whole[2] * up.0 + whole[3] * up.1;
        let show = Show {
            stream,
            object,
            range,
            kind,
            plain: match items {
                [Operand::Text(text)] => text.clone(),
                _ => Vec::new(),
            },
            font: state.font,
            font_name: state.font_name.clone(),
            size: state.size,
            char_space: state.char_space,
            word_space: state.word_space,
            stretch: state.stretch,
            rise: state.rise,
            invisible: matches!(state.mode, 3 | 7),
            start: *text,
            page: state.page,
            glyphs: self.scene.glyphs.len()..self.scene.glyphs.len(),
            mark,
            clip: state.clip,
            along,
            up,
            scale: (width, height),
            regular: width > 1e-9
                && height > 1e-9
                && state.size > 0.0
                && state.stretch > 0.0
                && whole.iter().all(|value| value.is_finite())
                && invert(&state.page).is_some(),
        };
        let font = &self.scene.fonts[state.font];
        let index = self.scene.shows.len();
        let first = self.scene.glyphs.len();
        if font.problem.is_none() {
            for item in items {
                match item {
                    Operand::Number(amount) => {
                        let back = -amount / 1000.0 * state.size * state.stretch;
                        *text = multiply(&translate(back, 0.0), text);
                    }
                    Operand::Text(codes) => {
                        for code in font.codes(codes) {
                            if self.scene.glyphs.len() >= MAX_GLYPHS {
                                return Err("A page has too much text to edit");
                            }
                            let (x, y) = apply(&multiply(text, &state.page), 0.0, state.rise);
                            let space = !font.wide && code == 32;
                            let advance = show.advance(font.width(code), space);
                            font.shown.borrow_mut().insert(code);
                            self.scene.glyphs.push(Glyph {
                                show: index,
                                code,
                                text: font.text(code),
                                x: x * along.0 + y * along.1,
                                y: x * up.0 + y * up.1,
                                advance,
                            });
                            let moved = if width > 0.0 { advance / width } else { 0.0 };
                            *text = multiply(&translate(moved, 0.0), text);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.scene.shows.push(Show { glyphs: first..self.scene.glyphs.len(), ..show });
        self.scene.objects[object].shows.push(index);
        Ok(index)
    }
}

fn translate(x: f64, y: f64) -> Matrix {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

fn set(value: &mut f64, operands: &[Operand]) {
    if let Some([number]) = numbers(operands) {
        *value = number;
    }
}

/// A number as a content stream writes it: no exponent and no needless digits.
pub(super) fn decimal(value: f64) -> String {
    let mut text = format!("{value:.6}");
    text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
    if text == "-0" { "0".into() } else { text }
}
