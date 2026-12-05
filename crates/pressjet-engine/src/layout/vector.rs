//! Bounded vector artwork for native document nodes.
//!
//! The SVG is checked against a closed profile before usvg reads it: shapes and paths, groups,
//! `use` and `symbol`, clip paths, linear and radial gradients, style sheets without at-rules,
//! and text. Nothing outside the SVG is ever read: a reference to anything but an element of the
//! same SVG (`#id`) is ignored, as usvg ignores it, and draws nothing. usvg copies what each `use`
//! references, and a clip path in object bounding box units for each element it clips, so the
//! element budget is counted over those copies first, without building them, and a `use` or clip
//! path that would contain itself is refused. Text is set by the engine (see [`text`]):
//! each `text` element stands in usvg's tree as an empty group that keeps its place and
//! transform, and is painted there as selectable text.

mod text;

use std::borrow::Cow;
use std::collections::HashMap;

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
/// The nodes of usvg's tree, clip paths counted each time they clip. usvg gives a shape that has
/// a transform, an opacity or a clip a group of its own, so an SVG within the element budget can
/// have up to twice as many nodes.
const MAXIMUM_NODES: usize = 2 * MAXIMUM_ELEMENTS + 1;

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";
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
const CYCLE: &str =
    "An SVG use or clip path must not refer to itself or to an element that contains it";

pub(super) struct Vector {
    tree: usvg::Tree,
    texts: Vec<Text>,
    /// The id prefix of the groups that stand for `texts`; empty without text.
    text_id: String,
}

impl Vector {
    pub fn parse(source: &str, remaining: &mut usize) -> Result<Self, &'static str> {
        if source.len() > MAXIMUM_BYTES {
            return Err("SVG byte budget exceeded");
        }

        let xml = Document::parse(source).map_err(|_| "Invalid SVG XML")?;
        let mut ids = HashMap::new();
        let mut clips: HashMap<&str, Vec<Node>> = HashMap::new();
        let mut sheets = Vec::new();
        let mut has_text = false;
        for (index, element) in xml.descendants().filter(Node::is_element).enumerate() {
            if index >= MAXIMUM_ELEMENTS
                || element.ancestors().take(MAXIMUM_DEPTH + 1).count() > MAXIMUM_DEPTH
            {
                return Err(BUDGET);
            }
            check_element(element)?;
            if let Some(id) = element.attribute("id") {
                // A `use` takes the first element of a repeated id.
                ids.entry(id).or_insert(element);
                if is(element, "clipPath")
                    && element.attribute("clipPathUnits").map(str::trim)
                        == Some("objectBoundingBox")
                {
                    clips.entry(id).or_default().push(element);
                }
            }
            if is(element, "style")
                && element
                    .attribute("type")
                    .is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"))
            {
                sheets
                    .push(element.children().filter_map(|child| child.text()).collect::<String>());
            }
            has_text |= element.tag_name().name() == "text";
        }
        let sheet = Sheet::new(&sheets);
        let links = Links { uses: &ids, clips: &clips, sheet: &sheet };
        Expansion::check(&xml, &links)?;

        let (source, texts, text_id) = if has_text {
            let text_id = text_id(&ids);
            let (rewritten, texts) = text::extract(&xml, &links, source, &text_id)?;
            (Cow::Owned(rewritten), texts, text_id)
        } else {
            (Cow::Borrowed(source), Vec::new(), String::new())
        };
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(&source, &options).map_err(|_| "Invalid SVG artwork")?;
        validate(tree.root(), &mut Budget { segments: remaining, nodes: 0 })?;
        Ok(Self { tree, texts, text_id })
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

/// A prefix no author id starts with: [`TEXT_ID`], made longer than every author id that does.
fn text_id(ids: &HashMap<&str, Node>) -> String {
    let longest = ids.keys().filter(|id| id.starts_with(TEXT_ID)).map(|id| id.len()).max();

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
    if name == "style" && element.children().filter_map(|child| child.text()).any(at_rule) {
        return Err("SVG style sheets take plain rules, without @import or other at-rules");
    }
    if matches!(name, "linearGradient" | "radialGradient")
        && element.children().filter(|child| is(*child, "stop")).count() > MAXIMUM_STOPS
    {
        return Err("SVG gradient stop budget exceeded");
    }
    Ok(())
}

fn is(node: Node, name: &str) -> bool {
    node.has_tag_name((SVG_NAMESPACE, name))
}

/// Whether a style sheet has an at-rule outside its comments.
fn at_rule(sheet: &str) -> bool {
    let mut rest = sheet;

    loop {
        let (code, after) = rest.split_once("/*").unwrap_or((rest, ""));
        if code.contains('@') {
            return true;
        }
        match after.split_once("*/") {
            Some((_, next)) => rest = next,
            None => return false,
        }
    }
}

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

/// What usvg copies: the element each `use` refers to, and the clip path in object bounding box
/// units each element names, which usvg converts again for every element it clips.
struct Links<'l, 'a, 'input> {
    uses: &'l HashMap<&'a str, Node<'a, 'input>>,
    /// Clip paths in object bounding box units, by id; all of an id's, since a `url(#id)` takes
    /// the last element of a repeated id and a `use` the first.
    clips: &'l HashMap<&'a str, Vec<Node<'a, 'input>>>,
    sheet: &'l Sheet<'l>,
}

impl<'a, 'input> Links<'_, 'a, 'input> {
    /// The clip paths in object bounding box units an element's `clip-path` may name.
    fn clips_of(&self, element: Node<'a, 'input>) -> &[Node<'a, 'input>] {
        if self.clips.is_empty() {
            return &[];
        }
        self.sheet
            .declared(element, "clip-path")
            .and_then(|value| self.clips.get(url_id(&value)?).map(Vec::as_slice))
            .unwrap_or(&[])
    }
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

/// Counts the SVG's elements as usvg builds them, with each `use` replaced by a copy of what it
/// refers to and each element that names a clip path in object bounding box units charged a copy
/// of it. Each element's count is kept, so shared copies are counted without being walked again
/// and the count stops as soon as it passes the budget: a chain of clip paths that would double
/// at each step is refused after a few steps.
struct Expansion {
    /// By node id: the element count and height of the element's expansion once known, and
    /// `None` while it is being counted.
    counts: Vec<Option<Option<(usize, usize)>>>,
}

impl Expansion {
    fn check(xml: &Document, links: &Links) -> Result<(), &'static str> {
        let mut expansion = Self { counts: vec![None; xml.descendants().count()] };

        expansion.count(xml.root_element(), links, 1).map(|_| ())
    }

    fn count<'a, 'input>(
        &mut self,
        element: Node<'a, 'input>,
        links: &Links<'_, 'a, 'input>,
        depth: usize,
    ) -> Result<(usize, usize), &'static str> {
        let slot = element.id().get_usize();

        match self.counts[slot] {
            Some(Some((elements, height))) if depth + height <= MAXIMUM_DEPTH + 1 => {
                return Ok((elements, height));
            }
            Some(Some(_)) => return Err(BUDGET),
            Some(None) => return Err(CYCLE),
            None if depth > MAXIMUM_DEPTH => return Err(BUDGET),
            None => {}
        }
        self.counts[slot] = Some(None);

        let copied = if is(element, "use") { referenced(element, links.uses) } else { None };
        let (mut elements, mut height) = (1usize, 0);
        for child in element.children().filter(Node::is_element).chain(copied) {
            let (count, below) = self.count(child, links, depth + 1)?;

            elements = elements.saturating_add(count);
            height = height.max(below);
            if elements > MAXIMUM_ELEMENTS {
                return Err(BUDGET);
            }
        }
        // A clip path is a tree of its own, so it adds elements but not height.
        let mut clip = 0;
        for &target in links.clips_of(element) {
            clip = clip.max(self.count(target, links, depth + 1)?.0);
        }
        elements = elements.saturating_add(clip);
        if elements > MAXIMUM_ELEMENTS {
            return Err(BUDGET);
        }
        self.counts[slot] = Some(Some((elements, height + 1)));
        Ok((elements, height + 1))
    }
}

/// The rules of an SVG's style sheets, matched against the elements as usvg matches them.
struct Sheet<'s>(simplecss::StyleSheet<'s>);

impl<'s> Sheet<'s> {
    fn new(sheets: &'s [String]) -> Self {
        let mut sheet = simplecss::StyleSheet::new();
        for text in sheets {
            sheet.parse_more(text);
        }
        Self(sheet)
    }

    /// Passes an element's declarations to `apply` in the order usvg applies them, the last
    /// winning: presentation attributes, then style sheet rules from the least specific, then the
    /// `style` attribute; important declarations come last, those of the sheet first.
    fn declarations(
        &self,
        element: Node,
        mut apply: impl FnMut(&str, &str) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        for attribute in element.attributes().filter(|attribute| attribute.namespace().is_none()) {
            if attribute.name() != "font" {
                apply(attribute.name(), attribute.value())?;
            }
        }
        let style = element.attribute("style").unwrap_or("");
        let rules: Vec<_> =
            self.0.rules.iter().filter(|rule| rule.selector.matches(&Element(element))).collect();
        for important in [false, true] {
            for rule in &rules {
                for declaration in rule.declarations.iter().filter(|d| d.important == important) {
                    apply(declaration.name, declaration.value)?;
                }
            }
            for declaration in simplecss::DeclarationTokenizer::from(style)
                .filter(|declaration| declaration.important == important)
            {
                apply(declaration.name, declaration.value)?;
            }
        }
        Ok(())
    }

    /// The value an element declares for a property that is not inherited.
    fn declared(&self, element: Node, name: &str) -> Option<String> {
        let mut found = None;
        let _ = self.declarations(element, |declared, value| {
            if declared == name {
                found = Some(value.trim().to_owned());
            }
            Ok(())
        });

        found
    }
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

/// What the artwork has used of its budgets, after usvg copied each `use` and clip path.
struct Budget<'a> {
    /// Path segments left for the whole document.
    segments: &'a mut usize,
    nodes: usize,
}

impl Budget<'_> {
    fn charge(&mut self, path: &usvg::Path) -> Result<(), &'static str> {
        *self.segments = self
            .segments
            .checked_sub(path.data().segments().count())
            .ok_or("SVG path budget exceeded")?;

        Ok(())
    }
}

fn validate(group: &usvg::Group, budget: &mut Budget) -> Result<(), &'static str> {
    if group.mask().is_some()
        || !group.filters().is_empty()
        || group.blend_mode() != usvg::BlendMode::Normal
    {
        return Err("SVG masks, filters and blend modes are unsupported");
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
            _ => return Err("Use SVG shapes and text without raster images"),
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
        usvg::Paint::Pattern(_) => return Err("Use solid colors and gradients for native SVG"),
    };

    if spread == usvg::SpreadMethod::Pad {
        Ok(())
    } else {
        Err("SVG gradients spread with pad only; reflect and repeat are unsupported")
    }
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
    use super::Vector;

    #[test]
    fn accepts_use_clip_gradient_and_style() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
      <defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
      <clipPath id="c"><circle cx="20" cy="20" r="18"/></clipPath><rect id="r" width="40" height="40"/></defs>
      <style>.a{fill:url(#g)}</style><use href="#r" class="a" clip-path="url(#c)"/></svg>"##;
        assert!(Vector::parse(svg, &mut 20_000).is_ok());
    }

    #[test]
    fn refuses_images_filters_and_runaway_use() {
        let image = r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="x.png"/></svg>"#;
        assert!(Vector::parse(image, &mut 20_000).is_err());
        let filter = r#"<svg xmlns="http://www.w3.org/2000/svg"><filter id="f"/></svg>"#;
        assert!(Vector::parse(filter, &mut 20_000).is_err());
        let recursive =
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#a"/></g></svg>"##;
        assert!(Vector::parse(recursive, &mut 20_000).is_err());
    }

    fn refusal(svg: &str) -> &'static str {
        Vector::parse(svg, &mut 20_000).err().unwrap_or_else(|| panic!("accepted {svg}"))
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
            let vector =
                Vector::parse(svg, &mut 20_000).unwrap_or_else(|reason| panic!("{reason}"));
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
        let commented = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>/* by studio@example.org */ rect { fill: red } /* @import */</style><rect width="4" height="4"/></svg>"#;
        assert!(Vector::parse(commented, &mut 20_000).is_ok());
    }

    #[test]
    fn nested_clip_paths_in_bounding_box_units_are_counted_before_usvg_copies_them() {
        // Each clip path holds two shapes clipped by the next: 2^40 conversions in usvg.
        let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>");
        for level in 1..=40 {
            let next = format!("url(#k{})", level + 1);
            svg += &format!("<clipPath id='k{level}' clipPathUnits='objectBoundingBox'>");
            svg += &format!("<rect width='1' height='1' clip-path='{next}'/>").repeat(2);
            svg += "</clipPath>";
        }
        svg += "<clipPath id='k41' clipPathUnits='objectBoundingBox'><rect width='1' height='1'/></clipPath>";
        svg += "<rect width='9' height='9' clip-path='url(#k1)'/></svg>";
        let started = std::time::Instant::now();
        assert_eq!(refusal(&svg), "SVG element budget exceeded");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));

        // The same chain through a style sheet.
        let styled = svg.replace("clip-path='url(#k", "class='to-k").replace(")'/>", "'/>");
        let rules: String =
            (2..=41).map(|level| format!(".to-k{level} {{ clip-path: url(#k{level}) }}")).collect();
        let styled = styled.replacen(
            "viewBox='0 0 9 9'>",
            &format!("viewBox='0 0 9 9'><style>{rules}</style>"),
            1,
        );
        assert_eq!(refusal(&styled), "SVG element budget exceeded");

        // A clip path in user space is converted once, however often it clips.
        let mut shared = String::from(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><clipPath id='u'>",
        );
        shared += &"<rect width='1' height='1'/>".repeat(100);
        shared += "</clipPath>";
        shared += &"<rect width='9' height='9' clip-path='url(#u)'/>".repeat(30);
        shared += "</svg>";
        assert!(Vector::parse(&shared, &mut 20_000).is_ok());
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
        assert!(Vector::parse(&svg, &mut 20_000).is_ok());
    }

    #[test]
    fn author_ids_never_meet_the_ids_that_stand_for_text() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">
            <g id="pressjet-text-0"><rect width="4" height="4"/></g><text id="pressjet-text-" x="1" y="8">A</text>
            <g id="pressjet-text-___"/></svg>"#;
        let vector = Vector::parse(svg, &mut 20_000).expect("author ids are free");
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
        assert!(Vector::parse(&collapsed, &mut 20_000).is_ok());
    }
}
