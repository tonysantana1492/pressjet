//! SVG `text` and `tspan`, set by the engine.
//!
//! Text is read from the XML, not from usvg: the properties `font-size`, `font-family`,
//! `font-weight`, `font-style` (and the `font` shorthand), `fill`, `fill-opacity`, `color`,
//! `text-anchor`, `visibility`, `display` and `opacity` are resolved as CSS does, from
//! presentation attributes, style sheets and `style` attributes, down the elements. usvg applies
//! what the groups above a text set; the opacity of a `text` or `tspan` multiplies its fill's. `font-family` names a family of
//! the document's catalog as a text node's `fontFamily` does, falling back to the default family.
//! `x` and `y` take one coordinate each; an element that sets one starts a new chunk, which its
//! `text-anchor` aligns. Each chunk is shaped once, as one line, and painted as text, so it can be
//! selected and its faces are embedded with the document's other text. Anything that would place
//! text otherwise (per-character positions, `dx`, `dy`, `rotate`, `textLength`, a text path,
//! strokes, spacing, baseline shifts, vertical writing) is refused rather than drawn wrong.

use std::collections::{HashMap, HashSet};

use krilla::color::rgb;
use krilla::geom::{Point, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule};
use krilla::surface::Surface;
use krilla::text::{GlyphId, KrillaGlyph};
use roxmltree::{Document, Node, NodeId};

use super::{MAXIMUM_TEXT_BYTES, SVG_NAMESPACE, is, referenced};
use crate::fonts::{Family, fonts};
use crate::layout::paint::SYNTHETIC_SLANT;
use crate::layout::style::{Color, Hyphens};
use crate::layout::text::{Decoration, Glyph, Shaped, Span};

pub(super) const FEATURE: &str = "Unsupported SVG text feature";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
/// The size of text that sets none, as CSS `medium`.
const DEFAULT_SIZE: f32 = 16.0;
const MAXIMUM_SIZE: f32 = 1_000.0;
/// Attributes that place characters one by one or fit text to a length.
const PLACEMENT: [&str; 5] = ["dx", "dy", "rotate", "textLength", "lengthAdjust"];

/// The text of one `text` element: chunks of shaped text, each at its own place.
pub(super) struct Text {
    chunks: Vec<Chunk>,
}

struct Chunk {
    /// The left end of the chunk's baseline, after its anchor.
    x: f32,
    y: f32,
    shaped: Shaped,
}

#[derive(Clone, Copy, PartialEq)]
enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, PartialEq)]
enum Ink {
    None,
    Color(Color),
    Current,
    /// A paint server, which text cannot take.
    Gradient,
}

/// The computed text properties of an element. All but `displayed` are inherited; `opacity`
/// is the product of the opacities from the `text` element down.
#[derive(Clone)]
struct Properties {
    size: f32,
    family: Family,
    weight: f32,
    italic: bool,
    fill: Ink,
    fill_opacity: f32,
    color: Color,
    anchor: Anchor,
    visible: bool,
    displayed: bool,
    opacity: f32,
    preserve_space: bool,
    /// A stroke, spacing, baseline shift or writing mode that the text would have to honor.
    unsupported: bool,
}

impl Default for Properties {
    fn default() -> Self {
        Properties {
            size: DEFAULT_SIZE,
            family: Family::HELVETICA,
            weight: 400.0,
            italic: false,
            fill: Ink::Color(Color::BLACK),
            fill_opacity: 1.0,
            color: Color::BLACK,
            anchor: Anchor::Start,
            visible: true,
            displayed: true,
            opacity: 1.0,
            preserve_space: false,
            unsupported: false,
        }
    }
}

/// Characters with the properties of the element that holds them.
struct Piece {
    text: String,
    properties: Properties,
}

/// The pieces between two absolute positions, before shaping.
struct Pending {
    x: Option<f32>,
    y: Option<f32>,
    anchor: Anchor,
    pieces: Vec<Piece>,
}

/// The source with each `text` element replaced by an empty group that keeps its transform and
/// clip path, whose id is `text_id` and the text's index, and the texts in that order.
pub(super) fn extract<'a, 'input>(
    xml: &'a Document<'input>,
    ids: &HashMap<&str, Node<'a, 'input>>,
    source: &str,
    text_id: &str,
) -> Result<(String, Vec<Text>), &'static str> {
    let sheets: Vec<String> = xml
        .descendants()
        .filter(|node| {
            is(*node, "style")
                && node
                    .attribute("type")
                    .is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"))
        })
        .map(|style| style.children().filter_map(|child| child.text()).collect())
        .collect();
    let mut sheet = simplecss::StyleSheet::new();
    for text in &sheets {
        sheet.parse_more(text);
    }
    let copied: HashSet<NodeId> = xml
        .descendants()
        .filter(|node| is(*node, "use"))
        .filter_map(|node| referenced(node, ids))
        .map(|node| node.id())
        .collect();
    let mut cascade = Cascade { sheet, computed: HashMap::new() };
    let mut rewritten = String::with_capacity(source.len());
    let mut texts = Vec::new();
    let mut written = 0;
    let mut budget = MAXIMUM_TEXT_BYTES;

    for element in xml.descendants().filter(|node| is(*node, "text")) {
        // usvg drops the ids of copies, and draws no group in a clip path.
        if element.ancestors().any(|above| copied.contains(&above.id()) || is(above, "clipPath")) {
            return Err(FEATURE);
        }
        let text = Text::read(element, &mut cascade, &mut budget)?;

        let range = element.range();
        rewritten.push_str(&source[written..range.start]);
        rewritten.push_str("<g xmlns=\"");
        rewritten.push_str(SVG_NAMESPACE);
        rewritten.push_str("\" id=\"");
        rewritten.push_str(text_id);
        rewritten.push_str(&texts.len().to_string());
        rewritten.push('"');
        for name in ["transform", "clip-path"] {
            if let Some(value) = element.attribute(name) {
                rewritten.push(' ');
                rewritten.push_str(name);
                rewritten.push_str("=\"");
                for character in value.chars() {
                    match character {
                        '&' => rewritten.push_str("&amp;"),
                        '<' => rewritten.push_str("&lt;"),
                        '"' => rewritten.push_str("&quot;"),
                        other => rewritten.push(other),
                    }
                }
                rewritten.push('"');
            }
        }
        rewritten.push_str("/>");
        written = range.end;
        texts.push(text);
    }
    rewritten.push_str(&source[written..]);

    Ok((rewritten, texts))
}

impl Text {
    /// The text of a `text` element, whose bytes are taken from `budget` before it is shaped.
    fn read(
        element: Node,
        cascade: &mut Cascade,
        budget: &mut usize,
    ) -> Result<Text, &'static str> {
        let mut pending = Vec::new();
        collect(element, cascade, &mut pending)?;
        *budget =
            budget.checked_sub(collapse_space(&mut pending)).ok_or("SVG text budget exceeded")?;
        let (mut pen_x, mut pen_y) = (0.0, 0.0);
        let mut chunks = Vec::with_capacity(pending.len());

        for chunk in pending {
            let (x, y) = (chunk.x.unwrap_or(pen_x), chunk.y.unwrap_or(pen_y));
            let spans: Vec<Span> = chunk
                .pieces
                .into_iter()
                .filter(|piece| !piece.text.is_empty())
                .map(|piece| span(piece.text, &piece.properties))
                .collect();

            (pen_x, pen_y) = (x, y);
            if spans.is_empty() {
                continue;
            }
            let shaped = Shaped::new(spans);
            let width: f32 = shaped
                .glyphs
                .iter()
                .filter(|glyph| !glyph.discretionary)
                .map(|glyph| glyph.advance)
                .sum();
            let left = match chunk.anchor {
                Anchor::Start => x,
                Anchor::Middle => x - width / 2.0,
                Anchor::End => x - width,
            };

            pen_x = left + width;
            chunks.push(Chunk { x: left, y, shaped });
        }

        Ok(Text { chunks })
    }

    /// Draws the chunks in the user space of the `text` element.
    pub(super) fn paint(&self, surface: &mut Surface) {
        let fonts = fonts();
        let mut drawn = Vec::new();

        surface.set_stroke(None);
        for chunk in &self.chunks {
            let shaped = &chunk.shaped;
            let order =
                shaped.reorder_runs(&shaped.glyphs, &shaped.runs, &(0..shaped.glyphs.len()));
            let mut pen = chunk.x;

            for slot in 0..shaped.runs.len() {
                let run = &shaped.runs[order.as_ref().map_or(slot, |order| order[slot])];
                let span = &shaped.spans[run.span];
                let face = fonts.face(run.face);
                let start = pen;
                drawn.clear();
                let mut add = |glyph: &Glyph| {
                    if glyph.discretionary {
                        return;
                    }
                    pen += glyph.advance;
                    let id = if glyph.control { face.space_glyph() } else { u32::from(glyph.id) };
                    drawn.push(KrillaGlyph::new(
                        GlyphId::new(id),
                        glyph.advance / span.size,
                        glyph.x_offset / span.size,
                        glyph.y_offset / span.size,
                        0.0,
                        glyph.start as usize..glyph.end as usize,
                        None,
                    ));
                };

                let glyphs = &shaped.glyphs[run.glyphs.clone()];
                if run.level.is_rtl() {
                    for cluster in glyphs.chunk_by(|a, b| a.start == b.start).rev() {
                        cluster.iter().for_each(&mut add);
                    }
                } else {
                    glyphs.iter().for_each(add);
                }

                let opacity = span.opacity.unwrap_or(span.color.alpha);
                if drawn.is_empty() || opacity <= 0.0 || span.size <= 0.0 {
                    continue;
                }
                surface.set_fill(Some(Fill {
                    paint: rgb::Color::new(span.color.red, span.color.green, span.color.blue)
                        .into(),
                    opacity: NormalizedF32::new(opacity.min(1.0)).unwrap_or(NormalizedF32::ONE),
                    rule: FillRule::NonZero,
                }));
                if span.slanted {
                    surface.push_transform(&Transform::from_row(
                        1.0,
                        0.0,
                        -SYNTHETIC_SLANT,
                        1.0,
                        SYNTHETIC_SLANT * chunk.y,
                        0.0,
                    ));
                }
                surface.draw_glyphs(
                    Point::from_xy(start, chunk.y),
                    &drawn,
                    face.font.clone(),
                    &shaped.text,
                    span.size,
                    false,
                );
                if span.slanted {
                    surface.pop();
                }
            }
        }
    }
}

/// Gathers the characters of a `text` or `tspan` element and of the elements under it.
fn collect(
    element: Node,
    cascade: &mut Cascade,
    pending: &mut Vec<Pending>,
) -> Result<(), &'static str> {
    if PLACEMENT.iter().any(|name| element.has_attribute(*name)) {
        return Err(FEATURE);
    }
    let properties = cascade.properties(element)?;
    if !properties.displayed {
        return Ok(());
    }
    let x = coordinate(element.attribute("x"))?;
    let y = coordinate(element.attribute("y"))?;

    if pending.is_empty() || x.is_some() || y.is_some() {
        pending.push(Pending { x, y, anchor: properties.anchor, pieces: Vec::new() });
    }
    for child in element.children() {
        if let Some(text) = child.text().filter(|_| child.is_text()) {
            if properties.unsupported || properties.fill == Ink::Gradient {
                return Err(FEATURE);
            }
            if let Some(chunk) = pending.last_mut() {
                chunk.pieces.push(Piece { text: text.to_owned(), properties: properties.clone() });
            }
        } else if is(child, "tspan") {
            collect(child, cascade, pending)?;
        } else if child.is_element() && !is(child, "title") && !is(child, "desc") {
            return Err(FEATURE);
        }
    }
    Ok(())
}

/// One coordinate, in user units.
fn coordinate(value: Option<&str>) -> Result<Option<f32>, &'static str> {
    let Some(value) = value else { return Ok(None) };
    let value = value.trim();
    let number = value.strip_suffix("px").unwrap_or(value);

    number.parse::<f32>().ok().filter(|number| number.is_finite()).map(Some).ok_or(FEATURE)
}

/// Collapses white space as CSS `white-space: normal` does across the whole text, except in
/// pieces under `xml:space="preserve"`, where each white-space character becomes a space.
/// Returns the bytes left.
fn collapse_space(pending: &mut [Pending]) -> usize {
    let mut after_space = true;
    let mut last = None;

    for (chunk, pieces) in pending.iter_mut().enumerate() {
        for (index, piece) in pieces.pieces.iter_mut().enumerate() {
            let mut collapsed = String::with_capacity(piece.text.len());
            for character in piece.text.chars() {
                let space = matches!(character, ' ' | '\t' | '\n' | '\r');
                if piece.properties.preserve_space {
                    collapsed.push(if space { ' ' } else { character });
                    after_space = false;
                } else if !space {
                    collapsed.push(character);
                    after_space = false;
                } else if !after_space {
                    collapsed.push(' ');
                    after_space = true;
                }
            }
            piece.text = collapsed;
            if !piece.text.is_empty() {
                last = Some((chunk, index));
            }
        }
    }
    if let Some((chunk, index)) = last {
        let piece = &mut pending[chunk].pieces[index];
        if !piece.properties.preserve_space && piece.text.ends_with(' ') {
            piece.text.pop();
        }
    }

    pending.iter().flat_map(|chunk| &chunk.pieces).map(|piece| piece.text.len()).sum()
}

fn span(text: String, properties: &Properties) -> Span {
    let (face, slanted) = fonts().resolve(properties.family, properties.weight, properties.italic);
    let ink = match properties.fill {
        Ink::Color(color) => color,
        Ink::Current => properties.color,
        Ink::None | Ink::Gradient => Color { alpha: 0.0, ..Color::BLACK },
    };
    let opacity = if properties.visible {
        ink.alpha * properties.fill_opacity * properties.opacity
    } else {
        0.0
    };

    Span {
        text,
        face,
        slanted,
        requested_weight: properties.weight,
        size: properties.size,
        color: ink,
        opacity: Some(opacity),
        letter_spacing: 0.0,
        line_height: None,
        background: None,
        decoration: Decoration::default(),
        href: None,
        lang: None,
        hyphens: Hyphens::Manual,
        hyphenation: None,
        features: None,
    }
}

/// Resolves text properties down the elements, keeping each element's result.
struct Cascade<'s> {
    sheet: simplecss::StyleSheet<'s>,
    computed: HashMap<NodeId, Properties>,
}

impl Cascade<'_> {
    fn properties(&mut self, element: Node) -> Result<Properties, &'static str> {
        if let Some(properties) = self.computed.get(&element.id()) {
            return Ok(properties.clone());
        }
        let parent = match element.parent_element() {
            Some(parent) => self.properties(parent)?,
            None => Properties::default(),
        };
        let mut properties = parent.clone();
        properties.displayed = true;
        let style = element.attribute("style").unwrap_or("");
        let inline = || simplecss::DeclarationTokenizer::from(style);
        let matching =
            || self.sheet.rules.iter().filter(|rule| rule.selector.matches(&Element(element)));

        // Presentation attributes, then style sheet rules from the least specific, then the
        // `style` attribute; important declarations come last, those of the sheet first.
        for attribute in element.attributes().filter(|attribute| attribute.namespace().is_none()) {
            if attribute.name() != "font" {
                apply(&mut properties, &parent, attribute.name(), attribute.value())?;
            }
        }
        for important in [false, true] {
            for rule in matching() {
                for declaration in rule.declarations.iter().filter(|d| d.important == important) {
                    apply(&mut properties, &parent, declaration.name, declaration.value)?;
                }
            }
            for declaration in inline().filter(|declaration| declaration.important == important) {
                apply(&mut properties, &parent, declaration.name, declaration.value)?;
            }
        }
        // Above the text, opacity is a group's, which usvg applies.
        if !is(element, "text") && !is(element, "tspan") {
            properties.opacity = 1.0;
        }
        if let Some(space) = element.attribute((XML_NAMESPACE, "space")) {
            properties.preserve_space = space == "preserve";
        }
        self.computed.insert(element.id(), properties.clone());
        Ok(properties)
    }
}

/// Sets one declared property. Values outside the supported set are refused.
fn apply(
    properties: &mut Properties,
    parent: &Properties,
    name: &str,
    value: &str,
) -> Result<(), &'static str> {
    let value = value.trim();
    if value == "inherit" {
        return Ok(());
    }

    match name {
        "font-size" => properties.size = font_size(value, parent.size)?,
        "font-family" => properties.family = family(value),
        "font-weight" => properties.weight = font_weight(value, parent.weight)?,
        "font-style" => properties.italic = font_style(value)?,
        "font" => font(properties, parent, value)?,
        "fill" => {
            properties.fill = match value {
                "none" => Ink::None,
                "currentColor" => Ink::Current,
                _ if value.starts_with("url(") => Ink::Gradient,
                _ => Ink::Color(Color::parse(value).ok_or(FEATURE)?),
            }
        }
        "fill-opacity" => properties.fill_opacity = opacity(value)?,
        "color" => properties.color = Color::parse(value).ok_or(FEATURE)?,
        "text-anchor" => {
            properties.anchor = match value {
                "start" => Anchor::Start,
                "middle" => Anchor::Middle,
                "end" => Anchor::End,
                _ => return Err(FEATURE),
            }
        }
        "visibility" => properties.visible = value == "visible",
        "display" => properties.displayed = value != "none",
        "opacity" => properties.opacity = parent.opacity * opacity(value)?,
        "stroke" => properties.unsupported |= value != "none",
        "letter-spacing" | "word-spacing" => {
            properties.unsupported |= !matches!(value, "normal" | "0" | "0px")
        }
        "baseline-shift" => properties.unsupported |= !matches!(value, "baseline" | "0" | "0px"),
        "dominant-baseline" | "alignment-baseline" => {
            properties.unsupported |= !matches!(value, "auto" | "alphabetic" | "baseline")
        }
        "writing-mode" => {
            properties.unsupported |= !matches!(value, "horizontal-tb" | "lr" | "lr-tb")
        }
        "text-decoration" | "text-decoration-line" => properties.unsupported |= value != "none",
        _ => {}
    }
    Ok(())
}

fn family(value: &str) -> Family {
    Family::from_name(value).unwrap_or(Family::HELVETICA)
}

/// A size in user units: a number, or px, pt, em or a percentage of the parent's size.
fn font_size(value: &str, parent: f32) -> Result<f32, &'static str> {
    let number = |text: &str| text.trim().parse::<f32>().ok();
    let size = if let Some(points) = value.strip_suffix("pt") {
        number(points).map(|points| points * 4.0 / 3.0)
    } else if let Some(pixels) = value.strip_suffix("px") {
        number(pixels)
    } else if let Some(ems) = value.strip_suffix("em") {
        number(ems).map(|ems| ems * parent)
    } else if let Some(percent) = value.strip_suffix('%') {
        number(percent).map(|percent| percent / 100.0 * parent)
    } else {
        number(value)
    };

    size.filter(|size| (0.0..=MAXIMUM_SIZE).contains(size)).ok_or(FEATURE)
}

/// A CSS weight, `bolder` and `lighter` taken from the parent's as CSS does.
fn font_weight(value: &str, parent: f32) -> Result<f32, &'static str> {
    match value {
        "normal" => Ok(400.0),
        "bold" => Ok(700.0),
        "bolder" => Ok(if parent < 350.0 {
            400.0
        } else if parent < 550.0 {
            700.0
        } else {
            parent.max(900.0)
        }),
        "lighter" => Ok(if parent < 550.0 {
            100.0
        } else if parent < 750.0 {
            400.0
        } else {
            700.0
        }),
        _ => value
            .parse::<f32>()
            .ok()
            .filter(|weight| (1.0..=1000.0).contains(weight))
            .ok_or(FEATURE),
    }
}

fn font_style(value: &str) -> Result<bool, &'static str> {
    match value {
        "normal" => Ok(false),
        "italic" | "oblique" => Ok(true),
        _ => Err(FEATURE),
    }
}

/// The `font` shorthand: optional style and weight, a size with an optional line height, then
/// the family.
fn font(properties: &mut Properties, parent: &Properties, value: &str) -> Result<(), &'static str> {
    let mut rest = value;
    let (mut italic, mut weight) = (false, 400.0);

    loop {
        let (word, after) = rest.split_once(char::is_whitespace).ok_or(FEATURE)?;
        match word {
            "normal" | "small-caps" => {}
            "italic" | "oblique" => italic = true,
            // A size takes a unit, so a bare integer is a weight.
            "bold" | "bolder" | "lighter" => weight = font_weight(word, parent.weight)?,
            _ if word.bytes().all(|byte| byte.is_ascii_digit()) => {
                weight = font_weight(word, parent.weight)?;
            }
            _ => break,
        }
        rest = after.trim_start();
    }
    let (size, family_list) = rest.split_once(char::is_whitespace).ok_or(FEATURE)?;
    let size = size.split_once('/').map_or(size, |(size, _)| size);
    let family_list = family_list.trim();
    if family_list.is_empty() {
        return Err(FEATURE);
    }

    properties.size = font_size(size, parent.size)?;
    properties.family = family(family_list);
    properties.weight = weight;
    properties.italic = italic;
    Ok(())
}

fn opacity(value: &str) -> Result<f32, &'static str> {
    let number = match value.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok().map(|percent| percent / 100.0),
        None => value.parse::<f32>().ok(),
    };

    number.filter(|number| number.is_finite()).map(|number| number.clamp(0.0, 1.0)).ok_or(FEATURE)
}

/// An element as CSS selectors see it, the same way usvg matches them.
struct Element<'a, 'input>(Node<'a, 'input>);

impl simplecss::Element for Element<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Element)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Element)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, name: &str, operator: simplecss::AttributeOperator) -> bool {
        self.0.attribute(name).is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild)
            && self.0.prev_sibling_element().is_none()
    }
}

#[cfg(test)]
mod tests {
    use crate::fonts::{Family, fonts};
    use crate::layout::style::Color;
    use crate::layout::vector::Vector;

    fn vector(inner: &str) -> Vector {
        let svg =
            format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 100'>{inner}</svg>");
        Vector::parse(&svg, &mut 20_000).unwrap_or_else(|reason| panic!("{reason}: {inner}"))
    }

    /// Each chunk of the first text: its left end, baseline and the text of its spans.
    fn chunks(vector: &Vector) -> Vec<(f32, f32, Vec<String>)> {
        vector.texts[0]
            .chunks
            .iter()
            .map(|chunk| {
                let spans = chunk.shaped.spans.iter().map(|span| span.text.clone()).collect();
                (chunk.x, chunk.y, spans)
            })
            .collect()
    }

    #[test]
    fn white_space_collapses_across_spans_unless_preserved() {
        let text = vector("<text x='1' y='2'>\n   Total\t <tspan> 42 </tspan>\n</text>");
        assert_eq!(chunks(&text), [(1.0, 2.0, vec!["Total ".to_owned(), "42".to_owned()])]);

        let text = vector("<text xml:space='preserve' x='1' y='2'> a\n b </text>");
        assert_eq!(chunks(&text)[0].2, [" a  b "]);
    }

    #[test]
    fn a_tspan_with_a_position_starts_a_chunk_its_anchor_aligns() {
        let text = vector(
            "<text x='10' y='20'>A<tspan x='100' text-anchor='end'>B</tspan>C<tspan y='40'>D</tspan></text>",
        );
        let chunks = chunks(&text);
        let width = |text: &str| crate::layout::text::measure(text, 2, 16.0);

        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0], (10.0, 20.0, vec!["A".to_owned()]));
        // "BC" ends at 100, and D continues where it ends, 20 units lower.
        assert!((chunks[1].0 - (100.0 - width("BC"))).abs() < 0.01, "{chunks:?}");
        assert_eq!(chunks[1].2, ["B", "C"]);
        assert_eq!((chunks[2].0, chunks[2].1), (100.0, 40.0));
    }

    #[test]
    fn properties_cascade_from_attributes_style_sheets_and_style() {
        let text = vector(
            "<style>.big { font-size: 2em; fill: #00f } #t { font-weight: bold !important }</style>
             <g font-family='Courier' font-size='10' fill='red' color='#0f0'>
               <text id='t' class='big' x='0' y='50' font-weight='300' style='font-weight: 400'>a<tspan
                 fill='currentColor' style='font: italic 12pt Georgia, serif'>b</tspan><tspan
                 fill-opacity='50%' visibility='hidden'>c</tspan></text></g>",
        );
        let spans = &text.texts[0].chunks[0].shaped.spans;
        let courier = Family::from_name("Courier").unwrap();
        let times = Family::from_name("serif").unwrap();

        assert_eq!(spans[0].face, fonts().resolve(courier, 700.0, false).0);
        assert_eq!(spans[0].size, 20.0);
        assert_eq!(spans[0].color, Color { red: 0, green: 0, blue: 255, alpha: 1.0 });
        assert_eq!(spans[0].opacity, Some(1.0));
        assert_eq!(spans[1].face, fonts().resolve(times, 400.0, true).0);
        assert_eq!(spans[1].size, 16.0);
        assert_eq!(spans[1].color, Color { red: 0, green: 255, blue: 0, alpha: 1.0 });
        // Hidden text keeps its place but draws nothing.
        assert_eq!(spans[2].opacity, Some(0.0));
        assert_eq!(spans[2].size, 20.0);

        let text = vector(
            "<style>text { opacity: 0.5 } .gone { display: none }</style>
             <g opacity='0.5'><text x='0' y='9'>a<tspan opacity='0.5'>b</tspan><tspan class='gone'>c</tspan></text></g>",
        );
        let spans = &text.texts[0].chunks[0].shaped.spans;
        // The group's opacity is usvg's to apply.
        assert_eq!(
            spans.iter().map(|span| span.opacity).collect::<Vec<_>>(),
            [Some(0.5), Some(0.25)]
        );
    }

    #[test]
    fn text_draws_nothing_where_usvg_draws_nothing() {
        // Text in unused definitions and an unfilled text stay out of the way.
        let text =
            vector("<defs><text>Hidden</text></defs><text fill='none' x='1' y='9'>No ink</text>");
        assert_eq!(text.texts.len(), 2);
        assert_eq!(text.texts[1].chunks[0].shaped.spans[0].opacity, Some(0.0));
    }

    #[test]
    fn reference_cycles_between_resources_end() {
        let gradients = "<linearGradient id='a' href='#b'/><linearGradient id='b' href='#a'/>
            <rect width='9' height='9' fill='url(#a)'/>";
        let clips = "<clipPath id='c' clip-path='url(#c)'><rect width='9' height='9'/></clipPath>
            <rect width='9' height='9' clip-path='url(#c)'/>";
        for inner in [gradients, clips] {
            let svg =
                format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>{inner}</svg>");
            let _ = Vector::parse(&svg, &mut 20_000);
        }
    }
}
