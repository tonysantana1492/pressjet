//! Bounded vector artwork for native document nodes.
//!
//! The SVG is checked against a closed profile before usvg reads it: shapes and paths, groups,
//! `use` and `symbol`, clip paths, linear and radial gradients, style sheets without at-rules,
//! and text. Nothing outside the SVG is ever read: a reference to anything but an element of the
//! same SVG (`#id`) is ignored, as usvg ignores it, and draws nothing. usvg copies what each `use`
//! references, so the element budget is counted over those copies first, without building them,
//! and a `use` that would contain itself is refused. usvg also builds a clip path again for each
//! element it clips; nothing inside a clip path may be clipped again, so each element costs at
//! most one copy of the largest clip path, and that product is bounded before usvg runs. The
//! style sheets are parsed once, each rule checked, and written again as one canonical sheet that
//! usvg reads in place of the style elements, so usvg applies exactly the rules the engine
//! checked. Text is set by the engine (see [`text`]): each `text` element stands in usvg's tree as
//! an empty group that keeps its place and transform, and is painted there as selectable text.

mod text;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use krilla::color::rgb;
use krilla::geom::{PathBuilder, Transform};
use krilla::mask::{Mask, MaskType};
use krilla::num::NormalizedF32;
use krilla::paint::{
    Fill, FillRule, LineCap, LineJoin, LinearGradient, Paint, RadialGradient, SpreadMethod, Stroke,
    StrokeDash,
};
use krilla::surface::Surface;
use roxmltree::{Document, Node};
use usvg::tiny_skia_path::PathSegment;

use super::gradient::{Stop, krilla_stops};
use super::style::Color;
use text::Text;

const MAXIMUM_BYTES: usize = 128 * 1024;
const MAXIMUM_ELEMENTS: usize = 2_000;
const MAXIMUM_DEPTH: usize = 32;
pub(super) const MAXIMUM_SEGMENTS: usize = 20_000;
/// The text one SVG may draw, in UTF-8 bytes once its white space is collapsed.
pub(super) const MAXIMUM_TEXT_BYTES: usize = 4 * 1024;
/// The stops of one gradient element.
const MAXIMUM_STOPS: usize = 64;
/// usvg builds a clip path again for each element it clips. Before usvg runs, the elements times
/// one more than the elements of the largest clip path must stay within this multiple of the
/// element budget.
const MAXIMUM_CLIP_COPIES: usize = 16;
/// The work of one svg: reading its style sheets ([`read_work`]); the declarations usvg sets on
/// the elements it builds, copies included, for the rules that match them ([`Sheet::sets`]); and
/// the attributes each `use` copies ([`Built::copies`]).
const MAXIMUM_WORK: usize = 250_000;
/// usvg tries every rule on every element it builds, copies included ([`Sheet::scan`]).
const MAXIMUM_STYLE_SCAN: usize = 1_000_000;
/// The work of every svg node of a document together: for each, its work and its rule tries
/// (see [`Allowance`]).
pub(super) const MAXIMUM_DOCUMENT_WORK: usize = 1_000_000;
/// usvg parses a declaration's value, and the attributes a `use` copies, again for each element
/// it builds: they cost one more for every this many bytes.
const VALUE_BYTES: usize = 16;
/// The text of an SVG's style sheets, and the canonical sheet they are written as, one rule per
/// selector.
const MAXIMUM_STYLE_BYTES: usize = 16 * 1024;
const STYLE_BUDGET: &str = "SVG style budget exceeded";
const DOCUMENT_STYLE_BUDGET: &str = "SVG style budget exceeded for the document";
const DOCUMENT_COPY_BUDGET: &str = "SVG element budget exceeded for the document";
/// The nodes of usvg's tree, clip paths counted each time they clip. usvg gives a shape that has
/// a transform, an opacity or a clip a group of its own, so an SVG within the element budget can
/// have up to twice as many nodes.
const MAXIMUM_NODES: usize = 2 * MAXIMUM_ELEMENTS + 1;

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
/// The elements an svg node took before the wider profile. An SVG made only of these keeps
/// rendering as it did, whatever attributes it carries.
const FIRST_PROFILE: [&str; 12] = [
    "svg", "g", "defs", "path", "rect", "circle", "ellipse", "line", "polyline", "polygon",
    "title", "desc",
];
const ELEMENTS: [&str; 21] = [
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
/// The start of the ids of the groups that stand for texts in usvg's tree, followed by the
/// text's index. It is lengthened when an author id starts with it, so the two never meet.
const TEXT_ID: &str = "pressjet-text-";

const BUDGET: &str = "SVG element budget exceeded";
const UNSUPPORTED: &str =
    "Unsupported SVG element; use shapes, paths, groups, use, clip paths, gradients and text";
const CYCLE: &str = "An SVG use must not refer to itself or to an element that contains it";
const CLIPPED_AGAIN: &str = "Nothing in an SVG clip path may have a clip-path of its own";
const SELECTOR: &str =
    "Unsupported SVG style selector; use a type, class or id selector, *, or a comma list of them";
const STYLE_CONTENT: &str = "SVG style elements hold text only, without comments or elements";
const STYLE_VALUE: &str = "Unsupported SVG style value";
const STYLE_UNREAD: &str = "SVG style sheet reads back differently once rewritten";
const AT_RULE: &str = "SVG style sheets take plain rules, without @import or other at-rules";
const BYTE_BUDGET: &str = "SVG byte budget exceeded";
const PATH_BUDGET: &str = "SVG path budget exceeded";
const STOP_BUDGET: &str = "SVG gradient stop budget exceeded";
const XML: &str = "Invalid SVG XML";
const ARTWORK: &str = "Invalid SVG artwork";
/// Why what usvg built is outside the profile: an effect, a raster image or a pattern paint.
const EFFECTS: &str = "SVG masks, filters and blend modes are unsupported";
const RASTER: &str = "Use SVG shapes and text without raster images";
const PATTERN: &str = "Use solid colors and gradients for native SVG";
const SPREAD: &str = "SVG gradients spread with pad only; reflect and repeat are unsupported";

/// The svg node's refusals, grouped by the fix `check` gives them.
#[cfg(test)]
pub(super) struct Refusals {
    /// Elements and paints outside the profile.
    pub elements: &'static [&'static str],
    pub gradients: &'static [&'static str],
    pub text: &'static [&'static str],
    pub budgets: &'static [&'static str],
    /// The rest, which the format guide covers.
    pub others: &'static [&'static str],
}

#[cfg(test)]
pub(super) const REFUSALS: Refusals = Refusals {
    elements: &[UNSUPPORTED, EFFECTS, RASTER, PATTERN],
    gradients: &[STOP_BUDGET, SPREAD],
    text: &[text::FEATURE, text::CLIPPED, text::BUDGET],
    budgets: &[
        BUDGET,
        BYTE_BUDGET,
        PATH_BUDGET,
        STYLE_BUDGET,
        DOCUMENT_STYLE_BUDGET,
        DOCUMENT_COPY_BUDGET,
    ],
    others: &[
        XML,
        ARTWORK,
        CYCLE,
        CLIPPED_AGAIN,
        SELECTOR,
        STYLE_CONTENT,
        STYLE_VALUE,
        STYLE_UNREAD,
        NAMESPACED,
        AT_RULE,
    ],
};
/// The properties usvg takes from style sheets: its presentation attributes and the `font` and
/// `marker` shorthands. Declarations of any other property are not handed to usvg, which would
/// ignore them.
const STYLE_PROPERTIES: [&str; 68] = [
    "font",
    "marker",
    "alignment-baseline",
    "baseline-shift",
    "background-color",
    "clip-path",
    "clip-rule",
    "color",
    "color-interpolation",
    "color-interpolation-filters",
    "color-rendering",
    "direction",
    "display",
    "dominant-baseline",
    "fill",
    "fill-opacity",
    "fill-rule",
    "filter",
    "flood-color",
    "flood-opacity",
    "font-family",
    "font-kerning",
    "font-optical-sizing",
    "font-size",
    "font-size-adjust",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-weight",
    "font-variation-settings",
    "glyph-orientation-horizontal",
    "glyph-orientation-vertical",
    "image-rendering",
    "isolation",
    "letter-spacing",
    "lighting-color",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "mask-type",
    "mix-blend-mode",
    "opacity",
    "overflow",
    "paint-order",
    "shape-rendering",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "text-decoration",
    "text-overflow",
    "text-rendering",
    "transform",
    "transform-origin",
    "unicode-bidi",
    "vector-effect",
    "visibility",
    "white-space",
    "word-spacing",
    "writing-mode",
];
const NAMESPACED: &str = "SVG attributes in the svg, xlink or xml namespace are limited to xlink:href, xml:space and xml:lang";
/// The properties the engine reads from the cascade: those of text, and the group properties of
/// texts and of what clip paths hold. Style rules that set none of them are left to usvg alone.
const READ: [&str; 27] = [
    "font",
    "font-size",
    "font-family",
    "font-weight",
    "font-style",
    "fill",
    "fill-opacity",
    "color",
    "text-anchor",
    "visibility",
    "display",
    "opacity",
    "stroke",
    "letter-spacing",
    "word-spacing",
    "baseline-shift",
    "dominant-baseline",
    "alignment-baseline",
    "writing-mode",
    "text-decoration",
    "text-decoration-line",
    "transform",
    "clip-path",
    "filter",
    "mask",
    "mix-blend-mode",
    "transform-origin",
];

pub(super) struct Vector {
    tree: usvg::Tree,
    texts: Vec<Text>,
    /// The id prefix of the groups that stand for `texts`; empty without text.
    text_id: String,
    /// How many path segments and glyphs it draws.
    drawn: usize,
}

impl Vector {
    pub fn drawn(&self) -> usize {
        self.drawn
    }

    pub fn parse(source: &str, remaining: &mut Allowance) -> Result<Self, &'static str> {
        if source.len() > MAXIMUM_BYTES {
            return Err(BYTE_BUDGET);
        }

        let xml = Document::parse(source).map_err(|_| XML)?;
        let mut ids = HashMap::new();
        let mut bounding_clips = HashSet::new();
        let mut sheets: Vec<String> = Vec::new();
        let mut styles = Vec::new();
        let mut has_text = false;
        let mut namespaced = false;
        let mut widened = false;
        for (index, element) in xml.descendants().filter(Node::is_element).enumerate() {
            if index >= MAXIMUM_ELEMENTS
                || element.ancestors().take(MAXIMUM_DEPTH + 1).count() > MAXIMUM_DEPTH
            {
                return Err(BUDGET);
            }
            check_element(element)?;
            namespaced |= has_namespaced_attribute(element);
            widened |= !FIRST_PROFILE.contains(&element.tag_name().name());
            if let Some(id) = element.attribute("id") {
                // A `use` takes the first element of a repeated id.
                ids.entry(id).or_insert(element);
                if is(element, "clipPath")
                    && element.attribute("clipPathUnits").map(str::trim)
                        == Some("objectBoundingBox")
                {
                    bounding_clips.insert(id);
                }
            }
            if is(element, "style") {
                // usvg reads the text of a style element and skips anything else in it.
                if !element.children().all(|child| child.is_text()) {
                    return Err(STYLE_CONTENT);
                }
                if element
                    .attribute("type")
                    .is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"))
                {
                    sheets.push(element.children().filter_map(|child| child.text()).collect());
                }
                styles.push(element);
            }
            has_text |= element.tag_name().name() == "text";
        }
        if namespaced && widened {
            return Err(NAMESPACED);
        }
        if sheets.iter().map(String::len).sum::<usize>() > MAXIMUM_STYLE_BYTES {
            return Err(STYLE_BUDGET);
        }
        // Each sheet is read here, and the canonical sheet twice: by `Sheet::new` and by usvg.
        let mut work = Work { left: MAXIMUM_WORK, document: &mut remaining.work };
        work.charge_style(sheets.iter().map(|text| read_work(text.len())).sum())?;
        let canonical = canonical_sheet(&sheets)?;
        work.charge_style(2 * read_work(canonical.len()))?;
        let sheet = Sheet::new(&canonical)?;
        // Bounded before the engine matches rules itself, as it does on what clip paths hold.
        let built = Expansion::check(&xml, &ids, &sheet)?;
        if built.scan > MAXIMUM_STYLE_SCAN {
            return Err(STYLE_BUDGET);
        }
        work.charge_style(built.sets)?;
        work.charge_copies(built.copies)?;
        work.charge_document(built.scan)?;
        let links = Links { uses: &ids, bounding_clips: &bounding_clips, sheet: &sheet };
        check_clips(&xml, &links)?;

        // usvg reads the canonical sheet in place of the style elements, which are left empty.
        let mut edits: Vec<Edit> = styles
            .iter()
            .filter(|style| !style.ancestors().any(|above| is(above, "text")))
            .map(|style| (style.range(), empty_style(*style)))
            .collect();
        let (texts, text_id) = if has_text {
            let text_id = text_id(ids.keys().copied().chain(sheet.ids.keys().map(String::as_str)));
            let (stand_ins, texts) = text::extract(&xml, &links, &text_id)?;
            edits.extend(stand_ins);
            (texts, text_id)
        } else {
            (Vec::new(), String::new())
        };
        let source = if edits.is_empty() {
            Cow::Borrowed(source)
        } else {
            edits.sort_by_key(|(range, _)| range.start);
            let mut rewritten = String::with_capacity(source.len());
            let mut written = 0;
            for (range, replacement) in edits {
                rewritten.push_str(&source[written..range.start]);
                rewritten.push_str(&replacement);
                written = range.end;
            }
            rewritten.push_str(&source[written..]);
            Cow::Owned(rewritten)
        };
        let options = usvg::Options {
            style_sheet: (!canonical.is_empty()).then_some(canonical.clone()),
            ..Default::default()
        };
        // No image is loaded, from a file or from the markup.
        let resolvers = usvg::Resolvers {
            image_href: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _, _| None),
                resolve_string: Box::new(|_, _, _| None),
            },
        };
        let tree = usvg::Tree::from_str(&source, &options, &resolvers).map_err(|_| ARTWORK)?;
        let allowed = remaining.segments;
        validate(tree.root(), &mut Budget { segments: &mut remaining.segments, nodes: 0 })?;
        let glyphs: usize = texts.iter().map(Text::glyphs).sum();
        let drawn = allowed - remaining.segments + glyphs;
        Ok(Self { tree, texts, text_id, drawn })
    }

    pub fn size(&self) -> (f32, f32) {
        (self.tree.size().width() * 0.75, self.tree.size().height() * 0.75)
    }

    pub fn paint(&self, surface: &mut Surface, left: f32, top: f32, width: f32, height: f32) {
        let size = self.tree.size();
        let mut viewport = PathBuilder::new();
        viewport.move_to(0.0, 0.0);
        viewport.line_to(size.width(), 0.0);
        viewport.line_to(size.width(), size.height());
        viewport.line_to(0.0, size.height());
        viewport.close();
        let Some(clip) = viewport.finish() else { return };
        let fill = surface.get_fill().cloned();
        let stroke = surface.get_stroke().cloned();
        surface.push_transform(&Transform::from_row(
            width / size.width(),
            0.0,
            0.0,
            height / size.height(),
            left,
            top,
        ));
        surface.push_clip_path(&clip, &FillRule::NonZero);
        self.paint_group(surface, self.tree.root());
        surface.pop();
        surface.pop();
        surface.set_fill(fill);
        surface.set_stroke(stroke);
    }

    fn paint_group(&self, surface: &mut Surface, group: &usvg::Group) {
        surface.push_transform(&transform(group.transform()));
        let clips = group.clip_path().map_or(0, |clip| push_clip(surface, clip));
        let opacity = group.opacity().get();
        if opacity < 1.0 {
            surface.push_opacity(NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE));
            surface.push_isolated();
        }
        if let Some(text) = self.text(group) {
            text.paint(surface);
        }
        for child in group.children() {
            match child {
                usvg::Node::Group(child) => self.paint_group(surface, child),
                usvg::Node::Path(path) if path.is_visible() => paint_path(surface, path),
                _ => {}
            }
        }
        if opacity < 1.0 {
            surface.pop();
            surface.pop();
        }
        for _ in 0..clips {
            surface.pop();
        }
        surface.pop();
    }

    /// The text a group stands for.
    fn text(&self, group: &usvg::Group) -> Option<&Text> {
        if self.texts.is_empty() {
            return None;
        }
        let index = group.id().strip_prefix(self.text_id.as_str())?.parse::<usize>().ok()?;

        self.texts.get(index)
    }
}

/// A prefix no author id starts with, of an element or in a style sheet's `#id` selector:
/// [`TEXT_ID`], made longer than every author id that does.
fn text_id<'i>(ids: impl Iterator<Item = &'i str>) -> String {
    let longest = ids.filter(|id| id.starts_with(TEXT_ID)).map(str::len).max();

    match longest {
        Some(length) => format!("{TEXT_ID}{}-", "_".repeat(length + 1 - TEXT_ID.len())),
        None => TEXT_ID.to_owned(),
    }
}

/// Refuses an element outside the profile.
fn check_element(element: Node) -> Result<(), &'static str> {
    let name = element.tag_name().name();

    if element.tag_name().namespace() != Some(SVG_NAMESPACE) {
        return Err(UNSUPPORTED);
    }
    if name == "textPath"
        || (name == "tspan" && !element.ancestors().skip(1).any(|parent| is(parent, "text")))
    {
        return Err(text::FEATURE);
    }
    if !ELEMENTS.contains(&name) {
        return Err(UNSUPPORTED);
    }
    if matches!(name, "linearGradient" | "radialGradient")
        && element.children().filter(|child| is(*child, "stop")).count() > MAXIMUM_STOPS
    {
        return Err(STOP_BUDGET);
    }
    Ok(())
}

/// Whether an element has an attribute in the SVG, XLink or XML namespace other than
/// `xlink:href`, `xml:space` and `xml:lang`. usvg reads those as presentation attributes and ids,
/// which the engine's checks and cascade would not see, so an SVG that uses any element beyond
/// the first profile may not have one.
fn has_namespaced_attribute(element: Node) -> bool {
    element.attributes().any(|attribute| match attribute.namespace() {
        Some(SVG_NAMESPACE) => true,
        Some(XLINK_NAMESPACE) => attribute.name() != "href",
        Some(XML_NAMESPACE) => !matches!(attribute.name(), "space" | "lang"),
        _ => false,
    })
}

fn is(node: Node, name: &str) -> bool {
    node.has_tag_name((SVG_NAMESPACE, name))
}

/// The SVG's style sheets read as usvg reads them, with every rule checked against the profile
/// and written again in one canonical sheet. That sheet replaces the style elements for usvg, and
/// the engine's own checks and cascade read the same sheet, so the two never see different rules.
/// No at-rule is taken, nor a comment or string that holds an `@`.
fn canonical_sheet(sheets: &[String]) -> Result<String, &'static str> {
    let mut parsed = simplecss::StyleSheet::new();
    for text in sheets {
        if text.contains('@') {
            return Err(AT_RULE);
        }
        parsed.parse_more(text);
    }

    write_rules(&parsed.rules)
}

/// Writes rules in the canonical form, one per line: the selector, then each declaration of a
/// property usvg reads from style sheets, as `name:value;` or `name:value !important;`. A rule
/// left without declarations is not written. Refuses a selector outside the profile and a value
/// that could end a declaration or a rule early.
fn write_rules(rules: &[simplecss::Rule]) -> Result<String, &'static str> {
    let mut written = String::new();

    for rule in rules {
        let selector = simple_selector(&rule.selector).ok_or(SELECTOR)?;
        let mut declarations = String::new();
        for declaration in &rule.declarations {
            if !STYLE_PROPERTIES.contains(&declaration.name) {
                continue;
            }
            let value = declaration.value;
            if ["{", "}", ";", "!", "\\", "/*", "*/"].iter().any(|text| value.contains(text)) {
                return Err(STYLE_VALUE);
            }
            let important = if declaration.important { " !important" } else { "" };
            declarations += &format!("{}:{value}{important};\n", declaration.name);
        }
        if declarations.is_empty() {
            continue;
        }
        written += &format!("{selector}{{\n{declarations}}}\n");
        // A comma list repeats its declarations for each selector.
        if written.len() > MAXIMUM_STYLE_BYTES {
            return Err(STYLE_BUDGET);
        }
    }
    Ok(written)
}

/// A selector of the profile in its canonical form: `*`, a type other than `a`, `.class` or
/// `#id`. Such a selector matches the element itself only, at a cost that does not grow with the
/// document, and never the stand-ins of texts. The parsed selector is read through its display
/// form, which shows a class as `*[class~='name']` and an id as `*[id='name']`.
fn simple_selector(selector: &simplecss::Selector) -> Option<String> {
    let shown = selector.to_string();
    let name = |name: &str| {
        name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_' || first == '-')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    let inside = |prefix: &str| shown.strip_prefix(prefix)?.strip_suffix("']").filter(|n| name(n));

    if shown == "*" || (shown != "a" && name(&shown)) {
        Some(shown.clone())
    } else if let Some(class) = inside("*[class~='") {
        Some(format!(".{class}"))
    } else {
        inside("*[id='").map(|id| format!("#{id}"))
    }
}

/// An empty style element that keeps the id of the one it replaces, which a `use` may name.
fn empty_style(style: Node) -> String {
    let id = style.attribute("id").map_or(String::new(), |id| {
        format!(" id=\"{}\"", id.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;"))
    });

    format!("<style xmlns=\"{SVG_NAMESPACE}\"{id}/>")
}

/// A part of the source and what usvg reads in its place.
type Edit = (std::ops::Range<usize>, String);

/// The element a `use` refers to, found as usvg finds it: by `href`, else `xlink:href`, up to the
/// first space after the `#`. usvg ignores a `use` that names nothing in the SVG.
fn referenced<'a, 'input>(
    element: Node<'a, 'input>,
    ids: &HashMap<&str, Node<'a, 'input>>,
) -> Option<Node<'a, 'input>> {
    let href = |namespace| {
        element
            .attributes()
            .find(|attribute| attribute.name() == "href" && attribute.namespace() == namespace)
    };

    href(None)
        .or_else(|| href(Some(XLINK_NAMESPACE)))
        .and_then(|href| {
            let fragment = href.value().trim_start_matches([' ', '\t', '\n', '\r']);
            let id = fragment.strip_prefix('#')?.split(' ').next()?;

            ids.get(id)
        })
        .copied()
}

/// What the SVG's references and style sheets resolve to.
struct Links<'l, 'a, 'input> {
    /// The element each id names for a `use`: the first of a repeated id.
    uses: &'l HashMap<&'a str, Node<'a, 'input>>,
    /// The ids of clip paths in object bounding box units.
    bounding_clips: &'l HashSet<&'a str>,
    sheet: &'l Sheet<'l>,
}

/// The id a `url(#id)` names, read as usvg reads it.
fn url_id(value: &str) -> Option<&str> {
    let rest = value.trim_start().strip_prefix("url(")?.trim_start();
    let id = match rest.chars().next()? {
        quote @ ('"' | '\'') => {
            rest[1..].trim_start().strip_prefix('#')?.split(quote).next()?.trim_end()
        }
        _ => rest.strip_prefix('#')?.split([' ', ')']).next()?,
    };

    (!id.is_empty()).then_some(id)
}

/// Refuses a `clip-path` from any source on a clip path or on anything it holds, including what
/// a `use` inside it copies: usvg would build that clip again for each copy of the clip path
/// around it, which can grow exponentially.
fn check_clips(xml: &Document, links: &Links) -> Result<(), &'static str> {
    let mut pending: Vec<Node> = xml.descendants().filter(|node| is(*node, "clipPath")).collect();
    let mut seen = HashSet::new();

    while let Some(element) = pending.pop() {
        if !seen.insert(element.id()) {
            continue;
        }
        if links.sheet.declares(element, "clip-path") {
            return Err(CLIPPED_AGAIN);
        }
        pending.extend(element.children().filter(Node::is_element));
        if is(element, "use") {
            pending.extend(referenced(element, links.uses));
        }
    }
    Ok(())
}

/// Counts the SVG's elements as usvg builds them, with each `use` replaced by a copy of what it
/// refers to, and the style work of each. Each element's count is kept, so shared copies are
/// counted without being walked again and the count stops as soon as it passes the budget.
struct Expansion<'e> {
    /// By node id: what the element's expansion builds and its height once known, and `None`
    /// while it is being counted.
    counts: Vec<Option<Option<(Built, usize)>>>,
    sheet: &'e Sheet<'e>,
}

/// What usvg builds of an element and everything in it.
#[derive(Clone, Copy)]
struct Built {
    elements: usize,
    /// The weighted declarations usvg sets on them ([`Sheet::sets`]).
    sets: usize,
    /// The work of trying each rule on each of them ([`Sheet::scan`]).
    scan: usize,
    /// The bytes of their attributes, names and values.
    bytes: usize,
    /// The work of reading their `style` attributes ([`read_work`]).
    styles: usize,
    /// For each `use` among them, copies included, what usvg reads again for the copy: one for
    /// every [`VALUE_BYTES`] of the attributes it copies, and the work of reading the `style`
    /// attributes it copies.
    copies: usize,
}

impl Built {
    fn add(&mut self, below: Self) {
        self.elements = self.elements.saturating_add(below.elements);
        self.sets = self.sets.saturating_add(below.sets);
        self.scan = self.scan.saturating_add(below.scan);
        self.bytes = self.bytes.saturating_add(below.bytes);
        self.styles = self.styles.saturating_add(below.styles);
        self.copies = self.copies.saturating_add(below.copies);
    }
}

impl<'e> Expansion<'e> {
    /// Each element may name a clip path, which usvg builds again for it, so the elements times
    /// one more than the largest clip path bound what usvg builds.
    /// Returns what usvg builds of the whole SVG; usvg reads styles once per element it builds,
    /// not again for each clip.
    fn check<'a, 'input>(
        xml: &'a Document<'input>,
        ids: &HashMap<&str, Node<'a, 'input>>,
        sheet: &'e Sheet<'e>,
    ) -> Result<Built, &'static str> {
        let mut expansion = Self { counts: vec![None; xml.descendants().count()], sheet };
        let (built, _) = expansion.count(xml.root_element(), ids, 1)?;
        let mut largest_clip = 0;

        for clip in xml.descendants().filter(|node| is(*node, "clipPath")) {
            largest_clip = largest_clip.max(expansion.count(clip, ids, 1)?.0.elements);
        }
        if built.elements.saturating_mul(largest_clip + 1) > MAXIMUM_ELEMENTS * MAXIMUM_CLIP_COPIES
        {
            return Err(BUDGET);
        }
        Ok(built)
    }

    fn count<'a, 'input>(
        &mut self,
        element: Node<'a, 'input>,
        ids: &HashMap<&str, Node<'a, 'input>>,
        depth: usize,
    ) -> Result<(Built, usize), &'static str> {
        let slot = element.id().get_usize();

        match self.counts[slot] {
            Some(Some((built, height))) if depth + height <= MAXIMUM_DEPTH + 1 => {
                return Ok((built, height));
            }
            Some(Some(_)) => return Err(BUDGET),
            Some(None) => return Err(CYCLE),
            None if depth > MAXIMUM_DEPTH => return Err(BUDGET),
            None => {}
        }
        self.counts[slot] = Some(None);

        let copied = if is(element, "use") { referenced(element, ids) } else { None };
        let mut built = Built {
            elements: 1,
            sets: self.sheet.sets(element),
            scan: self.sheet.scan(element),
            bytes: element
                .attributes()
                .map(|attribute| attribute.name().len() + attribute.value().len())
                .sum(),
            styles: element.attribute("style").map_or(0, |style| read_work(style.len())),
            copies: 0,
        };
        let mut height = 0;
        let children = element.children().filter(Node::is_element).map(|child| (child, false));
        for (child, is_copy) in children.chain(copied.map(|copy| (copy, true))) {
            let (below, below_height) = self.count(child, ids, depth + 1)?;

            built.add(below);
            if is_copy {
                let copied = (below.bytes / VALUE_BYTES).saturating_add(below.styles);
                built.copies = built.copies.saturating_add(copied);
            }
            height = height.max(below_height);
            if built.elements > MAXIMUM_ELEMENTS {
                return Err(BUDGET);
            }
        }
        self.counts[slot] = Some(Some((built, height + 1)));
        Ok((built, height + 1))
    }
}

/// The rules of the canonical style sheet that set a property the engine reads ([`READ`]), matched
/// against the elements as usvg matches them.
struct Sheet<'s> {
    read: Vec<simplecss::Rule<'s>>,
    /// All the rules, which usvg tries on every element.
    rules: usize,
    /// The rules whose selector is a class or an id, which look the attribute up each time.
    attribute_rules: usize,
    /// The declarations of the rules of each selector, each weighted by the properties usvg sets
    /// for it: of `*`, and by type, class and id.
    everything: usize,
    types: HashMap<String, usize>,
    classes: HashMap<String, usize>,
    /// The ids `#id` selectors name, with the weight of their declarations.
    ids: HashMap<String, usize>,
}

/// An element's declared values, by property, in the order they were first set.
pub(super) type Declared = Vec<(String, String)>;

impl<'s> Sheet<'s> {
    /// Reads the canonical sheet as usvg will, and refuses it unless that reading writes it again
    /// unchanged: what the engine checked is then exactly what usvg applies.
    fn new(canonical: &'s str) -> Result<Self, &'static str> {
        let sheet = simplecss::StyleSheet::parse(canonical);
        if write_rules(&sheet.rules)? != canonical {
            return Err(STYLE_UNREAD);
        }
        let mut weighed = Self {
            read: Vec::new(),
            rules: sheet.rules.len(),
            attribute_rules: 0,
            everything: 0,
            types: HashMap::new(),
            classes: HashMap::new(),
            ids: HashMap::new(),
        };
        for rule in &sheet.rules {
            let weight = rule.declarations.iter().fold(0usize, |weight, declaration| {
                weight.saturating_add(declaration_weight(declaration))
            });
            let selector = simple_selector(&rule.selector).ok_or(SELECTOR)?;
            let (names, name) = if selector == "*" {
                weighed.everything = weighed.everything.saturating_add(weight);
                continue;
            } else if let Some(class) = selector.strip_prefix('.') {
                (&mut weighed.classes, class)
            } else if let Some(id) = selector.strip_prefix('#') {
                (&mut weighed.ids, id)
            } else {
                let entry = weighed.types.entry(selector).or_default();
                *entry = entry.saturating_add(weight);
                continue;
            };
            let entry = names.entry(name.to_owned()).or_default();
            *entry = entry.saturating_add(weight);
            weighed.attribute_rules += 1;
        }
        let mut read = sheet.rules;
        for rule in &mut read {
            rule.declarations.retain(|declaration| READ.contains(&declaration.name));
        }
        read.retain(|rule| !rule.declarations.is_empty());

        Ok(Self { read, ..weighed })
    }

    /// The weighted declarations usvg sets on an element: those of each rule whose selector is
    /// `*`, the element's type, its id or one of its classes. A class matches once however often
    /// the list names it; the list is split at spaces, as the selector matcher splits it.
    fn sets(&self, element: Node) -> usize {
        if self.rules == 0 {
            return 0;
        }
        let weight = |names: &HashMap<String, usize>, name| names.get(name).copied().unwrap_or(0);
        let classes = element.attribute("class").map_or(0, |list| {
            let classes: HashSet<&str> = list.split(' ').collect();
            classes
                .into_iter()
                .fold(0usize, |sum, class| sum.saturating_add(weight(&self.classes, class)))
        });

        self.everything
            .saturating_add(weight(&self.types, element.tag_name().name()))
            .saturating_add(element.attribute("id").map_or(0, |id| weight(&self.ids, id)))
            .saturating_add(classes)
    }

    /// The work of trying every rule on an element: one for each rule, and for each class or id
    /// rule one more for every 16 attributes and bytes of class list the element has, which the
    /// rule looks through each time it is tried.
    fn scan(&self, element: Node) -> usize {
        if self.rules == 0 {
            return 0;
        }
        let looked_through =
            element.attributes().len() + element.attribute("class").map_or(0, str::len);

        self.rules.saturating_add(self.attribute_rules.saturating_mul(looked_through / 16))
    }

    fn matching<'r>(&'r self, element: Node) -> impl Iterator<Item = &'r simplecss::Rule<'s>> {
        self.read.iter().filter(move |rule| rule.selector.matches(&Element(element)))
    }

    /// The values an element declares for the properties the engine reads, resolved as usvg
    /// resolves them: presentation attributes, then style sheet rules from the least specific,
    /// then the `style` attribute, each value replacing the one before unless that one was
    /// important. The `font` shorthand is set as its longhands.
    fn declared(&self, element: Node) -> Result<Declared, &'static str> {
        let mut values: Vec<(String, String, bool)> = Vec::new();
        let mut set = |name: &str, value: &str, important: bool| match values
            .iter_mut()
            .find(|(set, ..)| set == name)
        {
            Some(entry) if !entry.2 => {
                *entry = (name.to_owned(), value.trim().to_owned(), important)
            }
            Some(_) => {}
            None => values.push((name.to_owned(), value.trim().to_owned(), important)),
        };
        let mut declare = |name: &str, value: &str, important: bool| -> Result<(), &'static str> {
            if name == "font" {
                for (longhand, value) in text::font_longhands(value)? {
                    set(longhand, &value, important);
                }
            } else if READ.contains(&name) {
                set(name, value, important);
            }
            Ok(())
        };

        for attribute in element.attributes().filter(|attribute| attribute.namespace().is_none()) {
            if attribute.name() != "font" {
                declare(attribute.name(), attribute.value(), false)?;
            }
        }
        for rule in self.matching(element) {
            for declaration in &rule.declarations {
                declare(declaration.name, declaration.value, declaration.important)?;
            }
        }
        for declaration in
            simplecss::DeclarationTokenizer::from(element.attribute("style").unwrap_or(""))
        {
            declare(declaration.name, declaration.value, declaration.important)?;
        }

        Ok(values.into_iter().map(|(name, value, _)| (name, value)).collect())
    }

    /// Whether any source declares a property for an element, whatever its value or importance.
    fn declares(&self, element: Node, name: &str) -> bool {
        element
            .attributes()
            .any(|attribute| attribute.namespace().is_none() && attribute.name() == name)
            || simplecss::DeclarationTokenizer::from(element.attribute("style").unwrap_or(""))
                .any(|declaration| declaration.name == name)
            || self
                .matching(element)
                .any(|rule| rule.declarations.iter().any(|declaration| declaration.name == name))
    }
}

/// What usvg sets for a declaration on each element it matches: one property, or 18 for a
/// `font` and 3 for a `marker` (the properties they set), each one more for every
/// [`VALUE_BYTES`] of the value, which usvg parses again for each element.
fn declaration_weight(declaration: &simplecss::Declaration) -> usize {
    let properties: usize = match declaration.name {
        "font" => 18,
        "marker" => 3,
        _ => 1,
    };

    properties.saturating_mul(1 + declaration.value.len() / VALUE_BYTES)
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

/// What a document's svg nodes may still use, shared by all of them.
pub(super) struct Allowance {
    /// Path segments, copies included.
    pub segments: usize,
    /// Work: for each svg, reading its sheets, the declarations set, the attributes copied and
    /// the rule tries.
    pub work: usize,
}

impl Default for Allowance {
    fn default() -> Self {
        Self { segments: MAXIMUM_SEGMENTS, work: MAXIMUM_DOCUMENT_WORK }
    }
}

/// The work of reading a style sheet or `style` attribute of `length` bytes. The parser measures
/// a text position from the start of the text at every term and at every declaration it cannot
/// read, so reading takes time that grows with the square of the length: one for every 4,096
/// square bytes.
fn read_work(length: usize) -> usize {
    length.saturating_mul(length).div_ceil(4_096)
}

/// The work one svg may still do, and its document.
struct Work<'a> {
    left: usize,
    document: &'a mut usize,
}

impl Work<'_> {
    /// Charges reading style sheets and setting their declarations to the svg and its document.
    fn charge_style(&mut self, work: usize) -> Result<(), &'static str> {
        self.charge(work, STYLE_BUDGET, DOCUMENT_STYLE_BUDGET)
    }

    /// Charges the attributes `use` copies to the svg and its document.
    fn charge_copies(&mut self, work: usize) -> Result<(), &'static str> {
        self.charge(work, BUDGET, DOCUMENT_COPY_BUDGET)
    }

    /// Charges rule tries to the document only; the svg bounds them on its own.
    fn charge_document(&mut self, work: usize) -> Result<(), &'static str> {
        *self.document = self.document.checked_sub(work).ok_or(DOCUMENT_STYLE_BUDGET)?;

        Ok(())
    }

    fn charge(
        &mut self,
        work: usize,
        svg: &'static str,
        document: &'static str,
    ) -> Result<(), &'static str> {
        self.left = self.left.checked_sub(work).ok_or(svg)?;
        *self.document = self.document.checked_sub(work).ok_or(document)?;

        Ok(())
    }
}

/// What the artwork has used of its budgets, after usvg copied each `use` and clip path.
struct Budget<'a> {
    /// Path segments left for the whole document.
    segments: &'a mut usize,
    nodes: usize,
}

impl Budget<'_> {
    fn charge(&mut self, path: &usvg::Path) -> Result<(), &'static str> {
        *self.segments =
            self.segments.checked_sub(path.data().segments().count()).ok_or(PATH_BUDGET)?;

        Ok(())
    }
}

fn validate(group: &usvg::Group, budget: &mut Budget) -> Result<(), &'static str> {
    if group.mask().is_some()
        || !group.filters().is_empty()
        || group.blend_mode() != usvg::BlendMode::Normal
    {
        return Err(EFFECTS);
    }
    if let Some(clip) = group.clip_path() {
        validate_clip(clip, budget)?;
    }
    for child in group.children() {
        budget.nodes += 1;
        if budget.nodes > MAXIMUM_NODES {
            return Err(BUDGET);
        }
        match child {
            usvg::Node::Group(child) => validate(child, budget)?,
            usvg::Node::Path(path) => {
                for paint in path
                    .fill()
                    .map(usvg::Fill::paint)
                    .into_iter()
                    .chain(path.stroke().map(usvg::Stroke::paint))
                {
                    check_paint(paint)?;
                }
                budget.charge(path)?;
            }
            _ => return Err(RASTER),
        }
    }
    Ok(())
}

/// Counts a clip path each time it clips, since it is drawn each time.
fn validate_clip(clip: &usvg::ClipPath, budget: &mut Budget) -> Result<(), &'static str> {
    if let Some(inner) = clip.clip_path() {
        validate_clip(inner, budget)?;
    }
    validate(clip.root(), budget)
}

fn check_paint(paint: &usvg::Paint) -> Result<(), &'static str> {
    let spread = match paint {
        usvg::Paint::Color(_) => return Ok(()),
        usvg::Paint::LinearGradient(gradient) => gradient.spread_method(),
        usvg::Paint::RadialGradient(gradient) => gradient.spread_method(),
        usvg::Paint::Pattern(_) => return Err(PATTERN),
    };

    if spread == usvg::SpreadMethod::Pad { Ok(()) } else { Err(SPREAD) }
}

fn transform(t: usvg::Transform) -> Transform {
    Transform::from_row(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty)
}

/// Krilla's paint for a checked usvg paint. usvg has already moved gradients in object bounding
/// box units into user space.
fn paint(paint: &usvg::Paint) -> Option<Paint> {
    let stops = |stops: &[usvg::Stop]| {
        let stops: Vec<Stop> = stops
            .iter()
            .map(|stop| Stop {
                offset: stop.offset().get(),
                color: Color {
                    red: stop.color().red,
                    green: stop.color().green,
                    blue: stop.color().blue,
                    alpha: stop.opacity().get(),
                },
            })
            .collect();

        krilla_stops(&stops)
    };

    Some(match paint {
        usvg::Paint::Color(color) => rgb::Color::new(color.red, color.green, color.blue).into(),
        usvg::Paint::LinearGradient(gradient) => LinearGradient {
            x1: gradient.x1(),
            y1: gradient.y1(),
            x2: gradient.x2(),
            y2: gradient.y2(),
            transform: transform(gradient.transform()),
            spread_method: SpreadMethod::Pad,
            stops: stops(gradient.stops()),
            anti_alias: false,
        }
        .into(),
        usvg::Paint::RadialGradient(gradient) => RadialGradient {
            fx: gradient.fx(),
            fy: gradient.fy(),
            fr: gradient.fr().get(),
            cx: gradient.cx(),
            cy: gradient.cy(),
            cr: gradient.r().get(),
            transform: transform(gradient.transform()),
            spread_method: SpreadMethod::Pad,
            stops: stops(gradient.stops()),
            anti_alias: false,
        }
        .into(),
        usvg::Paint::Pattern(_) => return None,
    })
}

/// Krilla's path for a usvg path, moved by `t`. Without a move the coordinates are kept as they
/// are, bit for bit.
fn outline(path: &usvg::Path, t: usvg::Transform) -> Option<krilla::geom::Path> {
    let identity = t.is_identity();
    let map = |point: usvg::tiny_skia_path::Point| {
        if identity {
            (point.x, point.y)
        } else {
            (t.sx * point.x + t.kx * point.y + t.tx, t.ky * point.x + t.sy * point.y + t.ty)
        }
    };
    let mut builder = PathBuilder::new();

    for segment in path.data().segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                let (x, y) = map(p);
                builder.move_to(x, y);
            }
            PathSegment::LineTo(p) => {
                let (x, y) = map(p);
                builder.line_to(x, y);
            }
            PathSegment::QuadTo(a, b) => {
                let ((x1, y1), (x, y)) = (map(a), map(b));
                builder.quad_to(x1, y1, x, y);
            }
            PathSegment::CubicTo(a, b, c) => {
                let ((x1, y1), (x2, y2), (x, y)) = (map(a), map(b), map(c));
                builder.cubic_to(x1, y1, x2, y2, x, y);
            }
            PathSegment::Close => builder.close(),
        }
    }
    builder.finish()
}

fn fill_rule(path: &usvg::Path) -> FillRule {
    match path.fill().map(usvg::Fill::rule) {
        Some(usvg::FillRule::EvenOdd) => FillRule::EvenOdd,
        _ => FillRule::NonZero,
    }
}

/// Clips the surface to a clip path, and to the clip path that clips it, in the clipped group's
/// user space. Returns how many layers to pop. A clip path of one shape is a PDF clipping path;
/// the union of several shapes, each with its own rule, is an alpha mask drawn from them.
fn push_clip(surface: &mut Surface, clip: &usvg::ClipPath) -> usize {
    let pushed = clip.clip_path().map_or(0, |inner| push_clip(surface, inner));

    if let Some((path, t)) = single_path(clip.root(), clip.transform())
        && let Some(shape) = outline(path, t)
    {
        surface.push_clip_path(&shape, &fill_rule(path));
    } else {
        let mask = {
            let mut builder = surface.stream_builder();
            let mut inner = builder.surface();

            inner.set_stroke(None);
            inner.set_fill(Some(Fill::default()));
            inner.push_transform(&transform(clip.transform()));
            draw_clip_shapes(&mut inner, clip.root());
            inner.pop();
            inner.finish();
            builder.finish()
        };
        surface.push_mask(Mask::new(mask, MaskType::Alpha));
    }
    pushed + 1
}

/// The only visible shape under a clip path's root, with the transform to the root's parent, if
/// there is exactly one and nothing under the root is clipped again.
fn single_path(group: &usvg::Group, t: usvg::Transform) -> Option<(&usvg::Path, usvg::Transform)> {
    let mut found = None;

    for child in group.children() {
        let shape = match child {
            usvg::Node::Group(child) if child.clip_path().is_none() => {
                single_path(child, t.pre_concat(child.transform()))?
            }
            usvg::Node::Path(path) if path.is_visible() => (path.as_ref(), t),
            usvg::Node::Path(_) => continue,
            _ => return None,
        };
        if found.replace(shape).is_some() {
            return None;
        }
    }
    found
}

/// Fills each visible shape of a clip path opaquely, with its own rule, into an alpha mask.
fn draw_clip_shapes(surface: &mut Surface, group: &usvg::Group) {
    surface.push_transform(&transform(group.transform()));
    let clips = group.clip_path().map_or(0, |clip| push_clip(surface, clip));
    for child in group.children() {
        match child {
            usvg::Node::Group(child) => draw_clip_shapes(surface, child),
            usvg::Node::Path(path) if path.is_visible() => {
                if let Some(shape) = outline(path, usvg::Transform::identity()) {
                    surface.set_fill(Some(Fill { rule: fill_rule(path), ..Fill::default() }));
                    surface.draw_path(&shape);
                }
            }
            _ => {}
        }
    }
    for _ in 0..clips {
        surface.pop();
    }
    surface.pop();
}

fn paint_path(surface: &mut Surface, path: &usvg::Path) {
    let Some(outline) = outline(path, usvg::Transform::identity()) else { return };
    let fill = path.fill().and_then(|f| {
        Some(Fill {
            paint: paint(f.paint())?,
            opacity: NormalizedF32::new(f.opacity().get())?,
            rule: fill_rule(path),
        })
    });
    let stroke = path.stroke().and_then(|s| {
        Some(Stroke {
            paint: paint(s.paint())?,
            width: s.width().get(),
            miter_limit: s.miterlimit().get(),
            line_cap: match s.linecap() {
                usvg::LineCap::Butt => LineCap::Butt,
                usvg::LineCap::Round => LineCap::Round,
                usvg::LineCap::Square => LineCap::Square,
            },
            line_join: match s.linejoin() {
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => LineJoin::Miter,
                usvg::LineJoin::Round => LineJoin::Round,
                usvg::LineJoin::Bevel => LineJoin::Bevel,
            },
            opacity: NormalizedF32::new(s.opacity().get())?,
            dash: s
                .dasharray()
                .map(|array| StrokeDash { array: array.to_vec(), offset: s.dashoffset() }),
        })
    });
    if path.paint_order() == usvg::PaintOrder::StrokeAndFill && stroke.is_some() {
        surface.set_fill(None);
        surface.set_stroke(stroke);
        surface.draw_path(&outline);
        surface.set_stroke(None);
        if fill.is_some() {
            surface.set_fill(fill);
            surface.draw_path(&outline);
        }
    } else if fill.is_some() || stroke.is_some() {
        surface.set_fill(fill);
        surface.set_stroke(stroke);
        surface.draw_path(&outline);
    }
}

#[cfg(test)]
mod tests {
    use super::{Allowance, Vector};

    #[test]
    fn accepts_use_clip_gradient_and_style() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
      <defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
      <clipPath id="c"><circle cx="20" cy="20" r="18"/></clipPath><rect id="r" width="40" height="40"/></defs>
      <style>.a{fill:url(#g)}</style><use href="#r" class="a" clip-path="url(#c)"/></svg>"##;
        assert!(Vector::parse(svg, &mut Allowance::default()).is_ok());
    }

    #[test]
    fn refuses_images_filters_and_runaway_use() {
        let image = r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="x.png"/></svg>"#;
        assert!(Vector::parse(image, &mut Allowance::default()).is_err());
        let filter = r#"<svg xmlns="http://www.w3.org/2000/svg"><filter id="f"/></svg>"#;
        assert!(Vector::parse(filter, &mut Allowance::default()).is_err());
        let recursive =
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#a"/></g></svg>"##;
        assert!(Vector::parse(recursive, &mut Allowance::default()).is_err());
    }

    fn refusal(svg: &str) -> &'static str {
        Vector::parse(svg, &mut Allowance::default())
            .err()
            .unwrap_or_else(|| panic!("accepted {svg}"))
    }

    #[test]
    fn use_is_counted_after_its_expansion() {
        // 301 elements, but 300 copies of a 100-segment path.
        let segments = "L1 1 ".repeat(99);
        let copies = "<use href='#p'/>".repeat(300);
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><defs><path id='p' d='M0 0 {segments}'/></defs>{copies}</svg>"
        );
        assert_eq!(refusal(&svg), "SVG path budget exceeded");

        // Ten copies of ten copies of ten copies of ten rectangles: 49 elements written, 11,110
        // once expanded. The count stops at the budget instead of building the copies.
        let mut svg = String::from(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><defs><g id='l0'>",
        );
        svg += &"<rect width='1' height='1'/>".repeat(10);
        svg += "</g>";
        for level in 1..4 {
            svg += &format!("<g id='l{level}'>");
            svg += &format!("<use href='#l{}'/>", level - 1).repeat(10);
            svg += "</g>";
        }
        svg += "</defs><use href='#l3'/></svg>";
        assert_eq!(refusal(&svg), "SVG element budget exceeded");

        // A chain of uses deeper than the depth budget.
        let mut svg = String::from(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><defs><rect id='u0' width='1' height='1'/>",
        );
        for level in 1..40 {
            svg += &format!("<use id='u{level}' href='#u{}'/>", level - 1);
        }
        svg += "</defs><use href='#u39'/></svg>";
        assert_eq!(refusal(&svg), "SVG element budget exceeded");
    }

    #[test]
    fn use_cycles_are_refused_and_outside_references_ignored() {
        let cycle = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></defs><use href="#a"/></svg>"##;
        assert!(refusal(cycle).contains("refer to itself"));
        let unused_cycle =
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="a" href="#a"/></svg>"##;
        assert!(refusal(unused_cycle).contains("refer to itself"));

        // As usvg does, and as before `use` was accepted: nothing outside the SVG is read, and a
        // reference to it draws nothing.
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><use href="other.svg#a"/></svg>"#,
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="https://example.org/a.svg#a"/></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use href="#missing"/></svg>"##,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="4" height="4" fill="url(https://example.org/g.svg#g)"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="4" height="4" style="fill: url( 'x.svg#g' )"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><style>rect { fill: url(x.svg#g) }</style><rect width="4" height="4"/></svg>"#,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><path href="https://example.org/" d="M0 0 L4 4" stroke="red"/></svg>"##,
        ] {
            let vector = Vector::parse(svg, &mut Allowance::default())
                .unwrap_or_else(|reason| panic!("{reason}"));
            assert!(vector.texts.is_empty(), "{svg}");
        }
        // The expansion follows the element usvg copies: the first of a repeated id, and `href`
        // over `xlink:href`.
        let mut big = String::from("<g id='big'>");
        big += &"<rect width='1' height='1'/>".repeat(900);
        big += "</g>";
        for svg in [
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><defs>{big}<rect id='small'/><rect id='big'/></defs><use href='#big'/><use href='#big'/></svg>"
            ),
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'><defs>{big}<rect id='small'/></defs><use xlink:href='#small' href='#big'/><use href='#big x'/></svg>"
            ),
        ] {
            assert_eq!(refusal(&svg), "SVG element budget exceeded");
        }

        let import = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>@import "x.css"; rect { fill: red }</style><rect width="4" height="4"/></svg>"#;
        assert!(refusal(import).contains("at-rules"));
        let media = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>/* a@b */ rect { fill: red } /* */@media print { }</style></svg>"#;
        assert!(refusal(media).contains("at-rules"));
        // No `@` is taken anywhere in a sheet, so no reading of comments decides what is a rule.
        let commented = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>/* by studio@example.org */ rect { fill: red }</style><rect width="4" height="4"/></svg>"#;
        assert!(refusal(commented).contains("at-rules"));
    }

    /// A chain of `levels` clip paths in which each holds two shapes, written by `shape`, clipped
    /// by the next; usvg would build 2^levels clips.
    fn clip_chain(levels: usize, units: &str, shape: impl Fn(usize) -> String) -> String {
        let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>");
        for level in 1..=levels {
            svg += &format!("<clipPath id='k{level}' clipPathUnits='{units}'>");
            svg += &shape(level + 1).repeat(2);
            svg += "</clipPath>";
        }
        svg += &format!("<clipPath id='k{}'/>", levels + 1);
        svg + "<rect width='9' height='9' clip-path='url(#k1)'/></svg>"
    }

    #[test]
    fn nothing_in_a_clip_path_is_clipped_again() {
        let rect = |attributes: &str| format!("<rect width='1' height='1' {attributes}/>");
        let chains = [
            clip_chain(40, "objectBoundingBox", |next| rect(&format!("clip-path='url(#k{next})'"))),
            // An empty clip path in user space is never kept, so usvg builds it again each time.
            clip_chain(40, "userSpaceOnUse", |next| rect(&format!("clip-path='url(#k{next})'"))),
            // usvg keeps the first important value, so the second does not hide the first.
            clip_chain(40, "objectBoundingBox", |next| {
                rect(&format!(
                    "style='clip-path:url(#k{next}) !important;clip-path:none !important'"
                ))
            }),
            clip_chain(40, "objectBoundingBox", |next| rect(&format!("class='to-k{next}'")))
                .replacen("'>", "'><style>rect { clip-path: url(#k2) }</style>", 1),
            clip_chain(40, "objectBoundingBox", |_| rect("clip-path='none'")),
        ];
        // `inherit` takes the clip path of the clip path itself.
        let mut inherited =
            String::from("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>");
        for level in 1..=40 {
            inherited += &format!(
                "<clipPath id='k{level}' clipPathUnits='objectBoundingBox' clip-path='url(#k{})'>",
                level + 1
            );
            inherited += &rect("clip-path='inherit'").repeat(2);
            inherited += "</clipPath>";
        }
        inherited += "<rect width='9' height='9' clip-path='url(#k1)'/></svg>";
        // What a `use` inside a clip path copies.
        let copied = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>
            <clipPath id='c'><use href='#r'/></clipPath><clipPath id='d'><rect width='1' height='1'/></clipPath>
            <rect id='r' width='4' height='4' clip-path='url(#d)'/></svg>";

        for svg in chains.iter().map(String::as_str).chain([inherited.as_str(), copied]) {
            let started = std::time::Instant::now();
            assert_eq!(refusal(svg), super::CLIPPED_AGAIN);
            assert!(started.elapsed() < std::time::Duration::from_millis(500));
        }
    }

    #[test]
    fn style_sheets_are_bounded_by_the_matches_usvg_makes() {
        // 130 fills on `.x` over 1,998 rects that carry the class are 259,740 settings, past
        // 250,000. A class no rule names costs nothing beyond trying the rule.
        let svg = |class: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><style>.x {{ {} }}</style>{}</svg>",
                "fill: red; ".repeat(130),
                format!("<rect class='{class}'/>").repeat(1_998)
            )
        };
        assert_eq!(refusal(&svg("x")), "SVG style budget exceeded");
        assert_eq!(refusal(&svg("x y x")), "SVG style budget exceeded");
        assert!(Vector::parse(&svg("y"), &mut Allowance::default()).is_ok());

        // usvg tries every rule on every element: 500 rules over 2,000 elements (the root and the
        // style element included) are 1,000,000 tries, though none matches; one rule more is too
        // many. A document allowance large enough for both leaves the svg's own bound to decide.
        let svg = |rules: usize| {
            let rules: String = (0..rules).map(|rule| format!(".c{rule}{{fill:red}}")).collect();
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><style>{rules}</style>{}</svg>",
                "<rect class='x'/>".repeat(1_998)
            )
        };
        let unbounded = || Allowance { segments: super::MAXIMUM_SEGMENTS, work: usize::MAX };
        assert!(Vector::parse(&svg(500), &mut unbounded()).is_ok());
        assert_eq!(Vector::parse(&svg(501), &mut unbounded()).err(), Some(super::STYLE_BUDGET));

        // A class rule looks through the element's attributes and its whole class list each time
        // it is tried: 100 class rules tried on 901 copies of a rect with 40,000 classes.
        let svg = |classes: usize| {
            let rules: String = (0..100).map(|rule| format!(".c{rule}{{fill:red}}")).collect();
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><style>{rules}</style><defs><rect id='r' class='{}'/></defs>{}</svg>",
                vec!["x"; classes].join(" "),
                "<use href='#r'/>".repeat(900)
            )
        };
        let started = std::time::Instant::now();
        assert_eq!(refusal(&svg(40_000)), "SVG style budget exceeded");
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        assert!(Vector::parse(&svg(1), &mut Allowance::default()).is_ok());

        // A comma list is written as one rule per selector, with its declarations each time.
        let selectors: Vec<String> = (0..1_000).map(|i| format!(".c{i}")).collect();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>{} {{ fill: red; stroke: blue; stroke-width: 2 }}</style><rect/></svg>",
            selectors.join(",")
        );
        let started = std::time::Instant::now();
        assert_eq!(refusal(&svg), "SVG style budget exceeded");
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        let svg = svg.replace(&selectors[100..].join(","), "#d");
        assert!(Vector::parse(&svg, &mut Allowance::default()).is_ok());

        // Rules without spaces between them, which the style sheet parser reads slowly.
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>{}</style></svg>",
            "q{a:b}".repeat(16 * 1024 / 6 + 1)
        );
        let started = std::time::Instant::now();
        assert_eq!(refusal(&svg), "SVG style budget exceeded");
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
    }

    #[test]
    fn style_declarations_weigh_what_usvg_sets_for_them() {
        // usvg sets 18 properties for a `font` and 3 for a `marker`: ten fonts, or sixty markers,
        // weigh 180, which on 1,398 rects is past 250,000. As many fills weigh 10 and 60.
        let svg = |declaration: &str, times: usize| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><style>rect {{ {} }}</style>{}</svg>",
                format!("{declaration}; ").repeat(times),
                "<rect/>".repeat(1_398)
            )
        };
        for (declaration, times) in [("font: 9px a", 10), ("marker: none", 60)] {
            let started = std::time::Instant::now();
            assert_eq!(refusal(&svg(declaration, times)), "SVG style budget exceeded");
            assert!(started.elapsed() < std::time::Duration::from_millis(500));
            assert!(Vector::parse(&svg("fill: red", times), &mut Allowance::default()).is_ok());
        }
    }

    #[test]
    fn the_style_work_of_a_document_is_shared_by_its_svgs() {
        // 100 fills on 1,998 rects are 199,800 settings, and one rule tried on 2,000 elements
        // 2,000 tries. Reading the 1,108-byte sheet is charged 300 and the 1,008-byte canonical
        // sheet twice 249: 202,598 in all. Four such svgs fit in one document; the fifth does not.
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>rect {{ {}}}</style>{}</svg>",
            "fill: red; ".repeat(100),
            "<rect/>".repeat(1_998)
        );
        let mut document = Allowance::default();
        for _ in 0..4 {
            assert!(Vector::parse(&svg, &mut document).is_ok());
        }
        assert_eq!(document.work, 1_000_000 - 4 * 202_598);
        let reason = Vector::parse(&svg, &mut document).err().expect("a refusal");
        assert_eq!(reason, "SVG style budget exceeded for the document");
        // Refused as a limit, like the svg's own style budget.
        assert_eq!(crate::Error::from_reason(reason.to_owned()).kind, crate::ErrorKind::Limit);
        assert!(Vector::parse(&svg, &mut Allowance::default()).is_ok());

        // An svg without a style element uses none of it.
        let mut document = Allowance { segments: super::MAXIMUM_SEGMENTS, work: 0 };
        let plain = "<svg xmlns='http://www.w3.org/2000/svg'><rect width='4' height='4'/></svg>";
        assert!(Vector::parse(plain, &mut document).is_ok());
    }

    #[test]
    fn style_sheets_are_charged_by_the_square_of_their_length() {
        // A 16 KB sheet without a `:` holds no declaration, yet its parser measures a text
        // position from the start of the sheet at each of the 4,096 it cannot read: reading it is
        // charged 16,384² / 4,096 = 65,536. Fifteen such svgs fit in one document; the sixteenth
        // does not.
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>{}</style><rect/></svg>",
            "q{a}".repeat(4_096)
        );
        let mut document = Allowance::default();
        for _ in 0..15 {
            assert!(Vector::parse(&svg, &mut document).is_ok());
        }
        assert_eq!(document.work, 1_000_000 - 15 * 65_536);
        assert_eq!(
            Vector::parse(&svg, &mut document).err(),
            Some("SVG style budget exceeded for the document")
        );

        // The canonical sheet is read twice more, by the engine and by usvg. A rule of 1,600
        // fills that matches nothing is charged 50,647 for its 14,403 bytes, twice 62,540 for
        // the 16,005 bytes of the canonical sheet, and 3 for trying it on the three elements.
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>q{{{}}}</style><rect/></svg>",
            "fill:red;".repeat(1_600)
        );
        let mut document = Allowance::default();
        assert!(Vector::parse(&svg, &mut document).is_ok());
        assert_eq!(document.work, 1_000_000 - (50_647 + 2 * 62_540 + 3));
    }

    #[test]
    fn style_declarations_weigh_their_values() {
        // usvg parses a value again for each element it sets it on: a 5,999-byte dash array
        // weighs 1 + 5,999 / 16 = 375, and with the stroke 376 for each line.
        let svg = |lines: usize| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><style>line{{stroke:red;stroke-dasharray:{}}}</style>{}</svg>",
                vec!["1"; 3_000].join(" "),
                "<line x2='9' y2='9'/>".repeat(lines)
            )
        };
        assert_eq!(refusal(&svg(1_990)), "SVG style budget exceeded");
        assert!(Vector::parse(&svg(500), &mut Allowance::default()).is_ok());
    }

    #[test]
    fn use_copies_weigh_the_attributes_they_copy() {
        // Each copy of a line with a 14,999-byte dash array copies 15,033 bytes of attributes,
        // which usvg parses again: 939 each. 300 copies are past 250,000 for one svg; 200 fit,
        // five times in a document.
        let svg = |copies: usize| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><defs><line id='l' x2='9' y2='9' stroke='red' stroke-dasharray='{}'/></defs>{}</svg>",
                vec!["1"; 7_500].join(" "),
                "<use href='#l'/>".repeat(copies)
            )
        };
        assert_eq!(refusal(&svg(300)), super::BUDGET);
        let mut document = Allowance::default();
        for _ in 0..5 {
            assert!(Vector::parse(&svg(200), &mut document).is_ok());
        }
        assert_eq!(document.work, 1_000_000 - 5 * 200 * 939);
        let reason = Vector::parse(&svg(200), &mut document).err().expect("a refusal");
        assert_eq!(reason, "SVG element budget exceeded for the document");
        assert_eq!(crate::Error::from_reason(reason.to_owned()).kind, crate::ErrorKind::Limit);

        // The line itself, without copies, costs nothing.
        let mut document = Allowance { segments: super::MAXIMUM_SEGMENTS, work: 0 };
        assert!(Vector::parse(&svg(0), &mut document).is_ok());
    }

    #[test]
    fn use_copies_weigh_the_style_attributes_they_copy() {
        // usvg reads a `style` attribute again for each copy, in time that grows with the square
        // of its length: each copy of a 15,005-byte one is charged ⌈15,005² / 4,096⌉ = 54,969,
        // besides its 15,019 bytes of attributes (938), so four copies fit, 260 are refused at
        // once, a 100 KB one is refused at its first copy, and the original costs nothing.
        let svg = |length: usize, copies: usize| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><defs><g id='g' style='stroke:red;stroke-dasharray:{}'><line x2='9' y2='9'/></g></defs>{}</svg>",
                vec!["1"; length / 2].join(" "),
                "<use href='#g'/>".repeat(copies)
            )
        };
        for (length, copies) in [(14_978, 260), (100_000, 1)] {
            let started = std::time::Instant::now();
            assert_eq!(refusal(&svg(length, copies)), super::BUDGET, "{length} × {copies}");
            assert!(started.elapsed() < std::time::Duration::from_millis(500));
        }
        let mut document = Allowance::default();
        assert!(Vector::parse(&svg(14_978, 0), &mut document).is_ok());
        assert_eq!(document.work, 1_000_000);
        let mut document = Allowance::default();
        assert!(Vector::parse(&svg(14_978, 4), &mut document).is_ok());
        assert_eq!(document.work, 1_000_000 - 4 * (54_969 + 938));
        assert_eq!(refusal(&svg(14_978, 5)), super::BUDGET);
    }

    /// An icon sprite: 20 symbols of a 55-point path, used 100 times, three times in a document.
    #[test]
    fn a_sprite_of_symbols_renders() {
        let path = |seed: usize| {
            let points: String = (0..55)
                .map(|point| {
                    format!("L{} {}", (seed * 7 + point * 13) % 24, (seed + point * 5) % 24)
                })
                .collect();
            format!("<path style='fill:#333;stroke:none' d='M12 2{points}Z'/>")
        };
        let symbols: String = (0..20)
            .map(|symbol| {
                format!("<symbol id='i{symbol}' viewBox='0 0 24 24'>{}</symbol>", path(symbol))
            })
            .collect();
        let uses: String = (0..100)
            .map(|copy| {
                format!(
                    "<use href='#i{}' x='{}' y='{}' width='8' height='8'/>",
                    copy % 20,
                    copy % 10 * 10,
                    copy / 10 * 5
                )
            })
            .collect();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 50'><defs>{symbols}</defs>{uses}</svg>"
        );
        let mut document = Allowance::default();
        for _ in 0..3 {
            assert!(Vector::parse(&svg, &mut document).is_ok());
        }
    }

    #[test]
    fn an_element_takes_the_declarations_of_every_rule_that_names_it() {
        let rules =
            "*{fill:red}rect{stroke:blue}.a{opacity:.5}.b{stroke-width:2}#i{fill-opacity:.5}";
        let canonical = super::canonical_sheet(&[format!("{rules}.c{{fill:red}}")]).unwrap();
        let sheet = super::Sheet::new(&canonical).unwrap();
        let xml = roxmltree::Document::parse(
            "<svg xmlns='http://www.w3.org/2000/svg'><rect id='i' class='a b a  b'/><circle class='c'/></svg>",
        )
        .unwrap();
        let sets: Vec<usize> = xml
            .descendants()
            .filter(|node| node.is_element())
            .map(|element| sheet.sets(element))
            .collect();
        // `*`, its type, its id and each of its classes once, however often the list names it.
        assert_eq!(sets, [1, 5, 2]);

        // The whole svg: reading the 79-byte sheet (2) and the 99-byte canonical sheet twice (3
        // each), the 7 declarations set on the root, the style element and the rect, and the 5
        // rules tried on each of the three.
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 50' width='40' height='20'><style>{rules}</style><rect id='i' class='a b a  b' width='9' height='9'/></svg>"
        );
        let mut document = Allowance::default();
        assert!(Vector::parse(&svg, &mut document).is_ok());
        assert_eq!(document.work, 1_000_000 - (2 + 2 * 3 + 7 + 15));
    }

    #[test]
    fn style_selectors_name_one_type_class_or_id() {
        let sheet = |rules: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><style>{rules}</style><rect class='x' width='9' height='9'/></svg>"
            )
        };
        let deep = format!("q {}rect {{ fill: red }}", "g ".repeat(14));
        for rules in [
            deep.as_str(),
            "a + text + .c2 { clip-path: url(#k2) }",
            "text + .c { fill: red }",
            "g > rect { fill: red }",
            "g rect { fill: red }",
            "[id] { opacity: 0.15 }",
            "[style] { opacity: 0.15 }",
            "a { opacity: 0.15 !important }",
            "rect:first-child { fill: red }",
            "rect.x { fill: red }",
            "rect[class~='x'] { fill: red }",
            "*[class~='x y'] { fill: red }",
            "rect, g rect { fill: red }",
        ] {
            let started = std::time::Instant::now();
            assert_eq!(refusal(&sheet(rules)), super::SELECTOR, "{rules}");
            assert!(started.elapsed() < std::time::Duration::from_millis(500));
        }
        // Accepted, each drawn as usvg reads the sheet: what its parser cannot read as a rule, or
        // a declaration it does not take, is not handed to usvg at all.
        for (rules, fill) in [
            ("rect { fill: red }", "#ff0000"),
            (".x, #y, clipPath, linearGradient { fill: red } * { stroke: none }", "#ff0000"),
            ("/* text + rect */ .x{fill:red}.y{fill:blue}", "#ff0000"),
            ("*.x { fill: red }", "#ff0000"),
            ("[class~='x'] { fill: red }", "#ff0000"),
            (".x { fill: red ", "#ff0000"),
            ("rect, , .x { fill: red }", "#ff0000"),
            ("rect { fill: red } stray", "#ff0000"),
            (".x { fill: \"red\" }", "#000000"),
            ("rect::before { fill: red }", "#000000"),
            ("{ fill: red }", "#000000"),
            ("\\72 ect { fill: red }", "#000000"),
            ("rect { x: 5; fill-x: red }", "#000000"),
            ("", "#000000"),
        ] {
            assert_eq!(fills(&sheet(rules)), [fill], "{rules}");
        }
    }

    /// The fill colors of an accepted SVG's paths, as usvg built them.
    fn fills(svg: &str) -> Vec<String> {
        fn walk(group: &usvg::Group, fills: &mut Vec<String>) {
            for child in group.children() {
                match child {
                    usvg::Node::Group(child) => walk(child, fills),
                    usvg::Node::Path(path) => {
                        fills.push(match path.fill().map(usvg::Fill::paint) {
                            Some(usvg::Paint::Color(color)) => {
                                format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
                            }
                            Some(_) => "paint".to_owned(),
                            None => "none".to_owned(),
                        })
                    }
                    _ => {}
                }
            }
        }
        let vector =
            Vector::parse(svg, &mut Allowance::default()).unwrap_or_else(|error| panic!("{error}"));
        let mut fills = Vec::new();
        walk(vector.tree.root(), &mut fills);
        fills
    }

    #[test]
    fn style_rules_reach_the_renderer_only_as_the_engine_read_them() {
        let nested =
            format!("{}<rect width='9' height='9'/>{}", "<g>".repeat(28), "</g>".repeat(28));
        let svg = |sheet: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><style>{sheet}</style>{nested}</svg>"
            )
        };
        let deep = format!("q {}rect {{ fill: red }}", "g ".repeat(14));
        let timed = |svg: &str| {
            let started = std::time::Instant::now();
            let refusal = refusal(svg);
            assert!(started.elapsed() < std::time::Duration::from_millis(500), "{svg}");
            refusal
        };

        // usvg reads only the text of a style element, so an XML comment or a child element
        // would hide rules from a scan of the whole content.
        for sheet in [
            format!("<!--/*-->{deep}<!--*/-->"),
            format!("<title>/*</title>{deep}<title>*/</title>"),
            "<!--/*-->a { opacity: 0 !important }<!--*/-->".to_owned(),
            "<!-- note -->rect { fill: red }".to_owned(),
            "<?pi x?>rect { fill: red }".to_owned(),
        ] {
            assert_eq!(
                timed(&svg(&sheet)),
                "SVG style elements hold text only, without comments or elements",
                "{sheet}"
            );
        }

        // A comment opener inside a string or a url() is no comment: the rules after it are read.
        for sheet in [
            format!(".x{{fill:\"/*\"}} {deep} .y{{fill:\"*/\"}}"),
            format!(".x{{fill:url(/*)}} {deep} .y{{fill:url(*/)}}"),
            ".x{fill:\"/*\"} a { opacity: 0 !important } .y{fill:\"*/\"}".to_owned(),
        ] {
            assert_eq!(timed(&svg(&sheet)), super::SELECTOR, "{sheet}");
        }
        // The same openers in values on their own are refused as values.
        for sheet in [".x{fill:\"/*\"}", ".x{fill:url(/*)}", ".x{fill:url(a;b)}", ".x{fill:\"}\"}"]
        {
            assert_eq!(timed(&svg(sheet)), "Unsupported SVG style value", "{sheet}");
        }

        // A chain of clip paths in object bounding box units whose sheet rules sit after a
        // string holding a comment opener: the rules are read, so the clip chain is refused.
        let mut chain = String::from("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>");
        let mut rules = String::from("#k0{fill:'x'} ");
        for level in 1..=14 {
            chain += &format!(
                "<clipPath id='k{level}' clipPathUnits='objectBoundingBox' class='p{level}'><rect width='1' height='1' class='r{level}'/><rect width='1' height='1' class='r{level}'/></clipPath>"
            );
            rules += &format!(".p{level},.r{level}{{clip-path:url(#k{})}}", level + 1);
        }
        chain += &format!(
            "<clipPath id='k15'/><style>{rules}</style><rect width='9' height='9' clip-path='url(#k1)'/></svg>"
        );
        assert_eq!(timed(&chain), super::CLIPPED_AGAIN);
        assert_eq!(timed(&chain.replace("<style>", "<style><!--/*-->")), {
            "SVG style elements hold text only, without comments or elements"
        });

        // CDATA is text, as usvg reads it.
        assert_eq!(fills(&svg("<![CDATA[rect { fill: #0000ff }]]>")), ["#0000ff"]);
    }

    #[test]
    fn svgs_of_the_first_profile_keep_any_attributes() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' xml:base='https://example.org/' width='40' height='40'><g xml:id='mark' xlink:title='Logo'><rect width='30' height='20' fill='#0ea5e9'/><circle cx='30' cy='30' r='8' fill='#be123c' xlink:title='Dot'/></g></svg>";
        assert!(Vector::parse(svg, &mut Allowance::default()).is_ok());

        let clipped = svg.replace(
            "</svg>",
            "<clipPath id='c'><rect width='4' height='4' xml:clip-path='url(#c)'/></clipPath></svg>",
        );
        assert_eq!(refusal(&clipped), super::NAMESPACED);
    }

    #[test]
    fn attributes_in_svg_xlink_and_xml_namespaces_are_limited() {
        let svg = |attribute: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' xmlns:s='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' xmlns:i='urn:x-editor' viewBox='0 0 9 9'><rect id='r' width='9' height='9'/><use href='#r' {attribute}/></svg>"
            )
        };
        for attribute in [
            "xml:clip-path='url(#k)'",
            "xlink:clip-path='url(#k)'",
            "s:clip-path='url(#k)'",
            "xml:id='k'",
            "xlink:title='Logo'",
        ] {
            let started = std::time::Instant::now();
            assert_eq!(refusal(&svg(attribute)), super::NAMESPACED, "{attribute}");
            assert!(started.elapsed() < std::time::Duration::from_millis(500));
        }
        for attribute in
            ["xlink:href='#r'", "xml:space='preserve'", "xml:lang='en'", "i:label='Logo'"]
        {
            assert!(
                Vector::parse(&svg(attribute), &mut Allowance::default()).is_ok(),
                "{attribute}"
            );
        }
    }

    #[test]
    fn clip_copies_are_bounded_before_usvg_builds_them() {
        // 600 shapes, each clipped by a clip path of 60: 36,600 elements built.
        let mut svg = String::from(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><clipPath id='c'>",
        );
        svg += &"<rect width='1' height='1'/>".repeat(60);
        svg += "</clipPath>";
        svg += &"<rect width='9' height='9' clip-path='url(#c)'/>".repeat(600);
        svg += "</svg>";
        assert_eq!(refusal(&svg), "SVG element budget exceeded");

        // A clip path in user space of 100 shapes clipping 30 elements stays well inside.
        let mut shared = String::from(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><clipPath id='u'>",
        );
        shared += &"<rect width='1' height='1'/>".repeat(100);
        shared += "</clipPath>";
        shared += &"<rect width='9' height='9' clip-path='url(#u)'/>".repeat(30);
        shared += "</svg>";
        assert!(Vector::parse(&shared, &mut Allowance::default()).is_ok());
    }

    #[test]
    fn shapes_usvg_wraps_in_groups_fit_the_node_budget() {
        // 1,100 shapes with an opacity each are 2,200 usvg nodes, accepted before the wider
        // profile.
        let circles: String = (0..1_100)
            .map(|i| {
                format!("<circle cx='{}' cy='{}' r='4' opacity='0.7'/>", i * 37 % 400, i * 53 % 300)
            })
            .collect();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='400' height='300'>{circles}</svg>"
        );
        assert!(Vector::parse(&svg, &mut Allowance::default()).is_ok());
    }

    #[test]
    fn author_ids_never_meet_the_ids_that_stand_for_text() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">
            <g id="pressjet-text-0"><rect width="4" height="4"/></g><text id="pressjet-text-" x="1" y="8">A</text>
            <g id="pressjet-text-___"/></svg>"#;
        let vector = Vector::parse(svg, &mut Allowance::default()).expect("author ids are free");
        let usvg::Node::Group(author) = &vector.tree.root().children()[0] else { panic!() };

        assert_eq!(author.id(), "pressjet-text-0");
        assert!(vector.text(author).is_none());
        assert!(!"pressjet-text-___".starts_with(&vector.text_id));
        let stand_in = vector.tree.root().children().iter().find_map(|node| match node {
            usvg::Node::Group(group) => vector.text(group).map(|_| group.id().to_owned()),
            _ => None,
        });
        assert_eq!(stand_in, Some(format!("{}0", vector.text_id)));
    }

    #[test]
    fn masks_patterns_and_foreign_content_stay_refused() {
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><mask id="m"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><pattern id="p"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><foreignObject/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><script>1</script></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="urn:x"><x:rect/></svg>"#,
        ] {
            assert!(refusal(svg).starts_with("Unsupported SVG element"), "{svg}");
        }
        let reflect = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><linearGradient id="g" spreadMethod="reflect" x2="0.5"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="4" height="4" fill="url(#g)"/></svg>"##;
        assert!(refusal(reflect).contains("pad"));
    }

    #[test]
    fn text_features_outside_the_profile_are_refused() {
        let text = |inner: &str| {
            format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 99 40'>{inner}</svg>")
        };
        for inner in [
            "<defs><path id='p' d='M0 0 L9 9'/></defs><text><textPath href='#p'>On a path</textPath></text>",
            "<text x='1 2 3' y='20'>Each letter</text>",
            "<text x='1' y='20' dx='2'>Shifted</text>",
            "<text x='1' y='20'><tspan dy='1 2'>Shifted</tspan></text>",
            "<text x='1' y='20' rotate='30'>Turned</text>",
            "<text x='1' y='20' stroke='black'>Outlined</text>",
            "<g style='stroke: red'><text x='1' y='20'>Outlined</text></g>",
            "<text x='1' y='20' fill='url(#g)'>Painted</text><linearGradient id='g'><stop/></linearGradient>",
            "<text x='1' y='20' letter-spacing='2'>Spaced</text>",
            "<clipPath id='c'><text x='1' y='20'>Clip</text></clipPath>",
            "<defs><g id='label'><text x='1' y='20'>Copied</text></g></defs><use href='#label'/>",
            "<tspan>Loose</tspan>",
        ] {
            assert_eq!(refusal(&text(inner)), "Unsupported SVG text feature", "{inner}");
        }

        let long = text(&format!("<text x='1' y='20'>{}</text>", "a".repeat(4 * 1024 + 1)));
        assert_eq!(refusal(&long), "SVG text budget exceeded");
        let collapsed = text(&format!("<text x='1' y='20'>a{}b</text>", " ".repeat(5_000)));
        assert!(Vector::parse(&collapsed, &mut Allowance::default()).is_ok());
    }
}
