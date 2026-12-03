//! The `inspection` report of one render: the box tree of the laid-out pages, the fonts it used,
//! the checker's findings and the time each phase took. Coordinates are points from the top left
//! of the page, and sides are ordered `[top, right, bottom, left]`.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{BreakEntry, FontSource, Recording};
use crate::fonts::Fonts;
use crate::layout::style::{
    Align, BOTTOM, BorderStyle, Color, Direction, Display, Length, LineHeight, ObjectFit, Style,
    TOP, TextAlign, TransformStep, Wrap,
};
use crate::layout::tree::{Kind, Node};
use crate::layout::{LaidPage, Rendered};

/// The version of the report's shape.
const VERSION: u32 = 1;
/// The most boxes one report lists; the rest are counted in `omittedBoxes`.
const MAXIMUM_BOXES: usize = 20_000;
/// The most page breaks one report lists; the rest are counted in `omittedBreaks`.
const MAXIMUM_BREAKS: usize = 5_000;

/// What to inspect and what to add to the report.
#[derive(Clone, Debug, Default)]
pub struct InspectOptions {
    /// List the boxes of these pages only, numbered from 1, both ends included. Timings, fonts
    /// and diagnostics always cover the whole render.
    pub pages: Option<(usize, usize)>,
    /// The source map and phase timings of the HTML compilation the layout came from.
    pub html: Option<HtmlSources>,
}

/// What compiling HTML into the layout recorded.
#[derive(Clone, Debug, Default)]
pub struct HtmlSources {
    /// The report's `sources`: for each pointer of the compiled layout, where its element is.
    pub sources: Map<String, Value>,
    /// The compiler's own phases in milliseconds, listed before the engine's.
    pub phases: Vec<(&'static str, f64)>,
}

/// The PDF of a render and the report of how it was made.
#[derive(Clone, Debug)]
pub struct Inspected {
    /// The same bytes `generate_request` returns for the request.
    pub pdf: Vec<u8>,
    pub inspection: Value,
}

/// Builds the report of a render from its laid-out pages and what the recorder saw.
pub(crate) fn assemble(
    rendered: Rendered,
    recording: Recording,
    options: &InspectOptions,
) -> Inspected {
    let Rendered { pdf, pages, pointers, diagnostics, omitted_diagnostics, fonts } = rendered;
    let mut boxes = Boxes {
        pointers: &pointers,
        fonts: &fonts,
        default: Style::default(),
        parts: parts(pages.iter().map(|page| &page.node)),
        seen: HashMap::new(),
        left: MAXIMUM_BOXES,
        omitted: 0,
    };
    let mut listed = Vec::new();
    let shown =
        |number: usize| options.pages.is_none_or(|(from, to)| (from..=to).contains(&number));

    for (index, page) in pages.iter().enumerate() {
        let number = index + 1;
        let shown = shown(number);
        let roots = boxes.children(&page.node, (page.node.frame.left, page.node.frame.top), shown);

        if shown {
            let mut entry = Map::new();

            entry.insert("number".into(), json!(number));
            entry.insert("width".into(), number_value(page.width));
            entry.insert("height".into(), number_value(page.height));
            entry.insert("remaining".into(), number_value(remaining(page)));
            entry.insert("repeated".into(), repeated(&page.node, &pointers));
            entry.insert("boxes".into(), Value::Array(roots));
            listed.push(Value::Object(entry));
        }
    }

    let in_range: Vec<&BreakEntry> =
        recording.breaks.iter().filter(|entry| shown(entry.page)).collect();
    let omitted_breaks = in_range.len().saturating_sub(MAXIMUM_BREAKS);
    let breaks: Vec<Value> = in_range
        .into_iter()
        .take(MAXIMUM_BREAKS)
        .map(|entry| break_entry(entry, &pointers))
        .collect();
    let mut report = Map::new();

    report.insert("version".into(), json!(VERSION));
    report.insert("pages".into(), Value::Array(listed));
    report.insert("breaks".into(), Value::Array(breaks));
    report.insert("fonts".into(), fonts_used(&recording));
    report.insert("diagnostics".into(), Value::Array(diagnostics));
    report.insert("timings".into(), timings(&recording, options.html.as_ref()));
    if let Some(html) = &options.html {
        report.insert("sources".into(), Value::Object(html.sources.clone()));
    }
    report.insert("omittedBoxes".into(), json!(boxes.omitted));
    report.insert("omittedBreaks".into(), json!(omitted_breaks));
    report.insert("omittedDiagnostics".into(), json!(omitted_diagnostics));

    Inspected { pdf, inspection: Value::Object(report) }
}

/// The points left in the page's content area below the last node that flows on it.
fn remaining(page: &LaidPage) -> f32 {
    let frame = &page.node.frame;
    let bottom = page
        .node
        .children
        .iter()
        .filter(|child| !child.is_fixed() && !child.style.absolute)
        .fold(frame.padding[TOP], |bottom, child| bottom.max(child.frame.top + child.frame.height));

    (page.height - frame.padding[BOTTOM] - bottom).max(0.0)
}

/// The pointers of the `fixed` nodes on a page, in layout order. Their descendants repeat with
/// them and are not listed.
fn repeated(page: &Node, pointers: &[String]) -> Value {
    fn walk(node: &Node, pointers: &[String], out: &mut Vec<Value>) {
        for child in &node.children {
            if child.is_fixed() {
                out.push(json!(pointer(child.id, pointers)));
            } else {
                walk(child, pointers, out);
            }
        }
    }

    let mut out = Vec::new();

    walk(page, pointers, &mut out);

    Value::Array(out)
}

fn pointer(id: u32, pointers: &[String]) -> &str {
    pointers.get(id as usize).map_or("", String::as_str)
}

fn break_entry(entry: &BreakEntry, pointers: &[String]) -> Value {
    let mut out = Map::new();

    out.insert("page".into(), json!(entry.page));
    out.insert("id".into(), json!(entry.id));
    out.insert("pointer".into(), json!(pointer(entry.id, pointers)));
    out.insert("decision".into(), json!(entry.decision.name()));
    out.insert("reason".into(), json!(entry.reason.name()));
    out.insert("remaining".into(), number_value(entry.remaining));
    out.insert("needed".into(), number_value(entry.needed));
    for (key, value) in [
        ("keptLines", entry.kept_lines),
        ("movedLines", entry.moved_lines),
        ("orphans", entry.orphans),
        ("widows", entry.widows),
    ] {
        if let Some(value) = value {
            out.insert(key.into(), json!(value));
        }
    }

    Value::Object(out)
}

/// How many parts a page break divided each node into, for the nodes it divided. The copies of
/// a `fixed` node and of its descendants repeat; a break did not divide them.
fn parts<'a>(pages: impl Iterator<Item = &'a Node>) -> HashMap<u32, usize> {
    fn count(node: &Node, counts: &mut HashMap<u32, usize>) {
        if node.is_fixed() {
            return;
        }
        *counts.entry(node.id).or_default() += 1;
        for child in &node.children {
            count(child, counts);
        }
    }

    let mut counts = HashMap::new();

    for page in pages {
        for child in &page.children {
            count(child, &mut counts);
        }
    }
    counts.retain(|_, count| *count > 1);

    counts
}

struct Boxes<'a> {
    pointers: &'a [String],
    fonts: &'a Fonts,
    default: Style,
    parts: HashMap<u32, usize>,
    /// The parts of each divided node met so far, on every page, listed or not.
    seen: HashMap<u32, usize>,
    /// How many more boxes the report may list.
    left: usize,
    omitted: usize,
}

impl Boxes<'_> {
    /// The boxes of the children of `node`, whose border box starts at `origin`. Every node is
    /// walked, so the parts of a divided node keep their numbers on the pages not listed.
    fn children(&mut self, node: &Node, origin: (f32, f32), shown: bool) -> Vec<Value> {
        node.children.iter().filter_map(|child| self.node(child, origin, false, shown)).collect()
    }

    fn node(&mut self, node: &Node, origin: (f32, f32), fixed: bool, shown: bool) -> Option<Value> {
        let fixed = fixed || node.is_fixed();
        let part = if fixed {
            None
        } else {
            self.parts.get(&node.id).map(|count| {
                let seen = self.seen.entry(node.id).or_default();
                let index = *seen;

                *seen += 1;
                (index, *count)
            })
        };
        let listed = shown && self.left > 0;

        if listed {
            self.left -= 1;
        } else if shown {
            self.omitted += 1;
        }

        let frame = &node.frame;
        let (x, y) = (origin.0 + frame.left, origin.1 + frame.top);
        let children: Vec<Value> = node
            .children
            .iter()
            .filter_map(|child| self.node(child, (x, y), fixed, shown))
            .collect();

        if !listed {
            return None;
        }

        let mut entry = Map::new();
        let pointer = pointer(node.id, self.pointers);

        entry.insert("id".into(), json!(node.id));
        entry.insert("pointer".into(), json!(pointer));
        entry.insert("kind".into(), json!(node.kind.name()));
        if let Some((index, count)) = part {
            entry.insert("part".into(), json!({ "index": index, "count": count }));
        }
        entry.insert("x".into(), number_value(x));
        entry.insert("y".into(), number_value(y));
        entry.insert("width".into(), number_value(frame.width));
        entry.insert("height".into(), number_value(frame.height));
        entry.insert("margin".into(), numbers(frame.margin));
        entry.insert("border".into(), numbers(frame.border));
        entry.insert("padding".into(), numbers(frame.padding));
        entry.insert("style".into(), Value::Object(style(&node.style, &self.default, self.fonts)));
        if node.kind == Kind::Text {
            entry.insert("lines".into(), json!(node.lines.len()));
        }
        entry.insert("children".into(), Value::Array(children));

        Some(Value::Object(entry))
    }
}

/// A measurement rounded to a hundredth.
fn round(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

fn number_value(value: f32) -> Value {
    json!(round(value))
}

/// A font weight: a whole number, such as 400, unless the request asked for a fraction.
fn weight(value: f32) -> Value {
    let rounded = round(value);

    if rounded.fract() == 0.0 { json!(rounded as i64) } else { json!(rounded) }
}

fn numbers(sides: [f32; 4]) -> Value {
    Value::Array(sides.into_iter().map(number_value).collect())
}

/// A length as the request writes it: points as a number, a share of the container as a
/// percentage, or `auto`.
fn length(value: Length) -> Value {
    match value {
        Length::Auto => json!("auto"),
        Length::Points(points) => number_value(points),
        Length::Fraction(fraction) => json!(format!("{}%", round(fraction * 100.0))),
    }
}

/// A length inside a CSS function or shorthand.
fn length_text(value: Length) -> String {
    match value {
        Length::Auto => "auto".into(),
        Length::Points(points) => format!("{}pt", round(points)),
        Length::Fraction(fraction) => format!("{}%", round(fraction * 100.0)),
    }
}

fn color(value: Color) -> Value {
    let rgb = format!("#{:02x}{:02x}{:02x}", value.red, value.green, value.blue);

    if value.alpha >= 1.0 {
        json!(rgb)
    } else {
        json!(format!("{rgb}{:02x}", (value.alpha.clamp(0.0, 1.0) * 255.0).round() as u8))
    }
}

fn align(value: Align) -> &'static str {
    match value {
        Align::Start => "flex-start",
        Align::Center => "center",
        Align::End => "flex-end",
        Align::Stretch => "stretch",
        Align::Baseline => "baseline",
        Align::SpaceBetween => "space-between",
        Align::SpaceAround => "space-around",
        Align::SpaceEvenly => "space-evenly",
    }
}

fn transform(steps: &[TransformStep]) -> String {
    let degrees = |radians: f32| round(radians.to_degrees());
    let step = |step: &TransformStep| match *step {
        TransformStep::Rotate(angle) => format!("rotate({}deg)", degrees(angle)),
        TransformStep::Scale(x, y) => format!("scale({}, {})", round(x), round(y)),
        TransformStep::Translate(x, y) => {
            format!("translate({}, {})", length_text(x), length_text(y))
        }
        TransformStep::Skew(x, y) => format!("skew({}deg, {}deg)", degrees(x), degrees(y)),
    };

    steps.iter().map(step).collect::<Vec<_>>().join(" ")
}

/// The properties of `style` that differ from their defaults, in the request's camelCase names
/// and with lengths in points.
fn style(style: &Style, default: &Style, fonts: &Fonts) -> Map<String, Value> {
    let mut out = Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.into(), value);
    };

    if style.display != default.display {
        put("display", json!(if style.display == Display::Block { "block" } else { "flex" }));
    }
    if style.content_box != default.content_box {
        put("boxSizing", json!(if style.content_box { "content-box" } else { "border-box" }));
    }
    if style.direction != default.direction {
        let name = match style.direction {
            Direction::Column => "column",
            Direction::ColumnReverse => "column-reverse",
            Direction::Row => "row",
            Direction::RowReverse => "row-reverse",
        };
        put("flexDirection", json!(name));
    }
    if style.wrap != default.wrap {
        let name = match style.wrap {
            Wrap::Single => "nowrap",
            Wrap::Multiple => "wrap",
            Wrap::Reversed => "wrap-reverse",
        };
        put("flexWrap", json!(name));
    }
    if style.align_items != default.align_items {
        put("alignItems", json!(align(style.align_items)));
    }
    if let Some(value) = style.align_self {
        put("alignSelf", json!(align(value)));
    }
    if style.justify_content != default.justify_content {
        put("justifyContent", json!(align(style.justify_content)));
    }
    if (style.flex_grow, style.flex_shrink, style.flex_basis)
        != (default.flex_grow, default.flex_shrink, default.flex_basis)
    {
        let basis = style.flex_basis.map_or_else(|| "auto".to_owned(), length_text);
        put(
            "flex",
            json!(format!("{} {} {basis}", round(style.flex_grow), round(style.flex_shrink))),
        );
    }
    if (style.row_gap, style.column_gap) != (default.row_gap, default.column_gap) {
        put("gap", json!([length(style.row_gap), length(style.column_gap)]));
    }
    for (key, value) in [
        ("width", style.width),
        ("height", style.height),
        ("minWidth", style.min_width),
        ("minHeight", style.min_height),
        ("maxWidth", style.max_width),
        ("maxHeight", style.max_height),
    ] {
        if let Some(value) = value {
            put(key, length(value));
        }
    }
    if style.padding != default.padding {
        put("padding", Value::Array(style.padding.map(length).to_vec()));
    }
    if style.margin != default.margin {
        put("margin", Value::Array(style.margin.map(length).to_vec()));
    }
    for (key, value) in ["top", "right", "bottom", "left"].into_iter().zip(style.inset) {
        if let Some(value) = value {
            put(key, length(value));
        }
    }
    if style.absolute != default.absolute {
        put("position", json!(if style.absolute { "absolute" } else { "relative" }));
    }
    if style.border_width != default.border_width {
        put("borderWidth", numbers(style.border_width));
    }
    if style.border_color != default.border_color {
        put("borderColor", Value::Array(style.border_color.map(color).to_vec()));
    }
    if style.border_style != default.border_style {
        let names = style.border_style.map(|side| match side {
            BorderStyle::Solid => json!("solid"),
            BorderStyle::Dashed => json!("dashed"),
            BorderStyle::Dotted => json!("dotted"),
        });
        put("borderStyle", Value::Array(names.to_vec()));
    }
    if style.radius != default.radius {
        put("borderRadius", Value::Array(style.radius.map(length).to_vec()));
    }
    if let Some(value) = style.background {
        put("backgroundColor", color(value));
    }
    if style.object_fit != default.object_fit {
        let name = match style.object_fit {
            ObjectFit::Fill => "fill",
            ObjectFit::Contain => "contain",
            ObjectFit::Cover => "cover",
            ObjectFit::None => "none",
            ObjectFit::ScaleDown => "scale-down",
        };
        put("objectFit", json!(name));
    }
    if style.transform != default.transform {
        put("transform", json!(transform(&style.transform)));
    }
    if style.transform_origin != default.transform_origin {
        put("transformOrigin", Value::Array(style.transform_origin.map(length).to_vec()));
    }
    if style.object_position != default.object_position {
        let sides = style.object_position.map(|side| side.map_or(Value::Null, length));
        put("objectPosition", Value::Array(sides.to_vec()));
    }
    if let Some(value) = style.color {
        put("color", color(value));
    }
    if let Some(family) = style.font_family {
        put("fontFamily", json!(fonts.family_name(family)));
    }
    if let Some(size) = style.font_size {
        put("fontSize", number_value(size));
    }
    if let Some(value) = style.font_weight {
        put("fontWeight", weight(value));
    }
    if let Some(italic) = style.italic {
        put("fontStyle", json!(if italic { "italic" } else { "normal" }));
    }
    if let Some(lines) = style.decoration {
        let name = match (lines.underline, lines.line_through) {
            (true, true) => "underline line-through",
            (true, false) => "underline",
            (false, true) => "line-through",
            (false, false) => "none",
        };
        put("textDecoration", json!(name));
    }
    if let Some(spacing) = style.letter_spacing {
        put("letterSpacing", number_value(spacing));
    }
    if let Some(height) = style.line_height {
        let value = match height {
            LineHeight::Normal => json!("normal"),
            LineHeight::Multiple(multiple) => number_value(multiple),
            LineHeight::Points(points) => json!(format!("{}pt", round(points))),
        };
        put("lineHeight", value);
    }
    if let Some(value) = style.text_align {
        let name = match value {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify => "justify",
        };
        put("textAlign", json!(name));
    }
    if let Some(opacity) = style.opacity {
        put("opacity", number_value(opacity));
    }
    if let Some(count) = style.orphans {
        put("orphans", json!(count));
    }
    if let Some(count) = style.widows {
        put("widows", json!(count));
    }

    out
}

fn fonts_used(recording: &Recording) -> Value {
    let fonts = recording.fonts.iter().map(|font| {
        let source = match font.source {
            FontSource::BuiltIn => "builtIn",
            FontSource::Installed => "installed",
            FontSource::Request => "request",
        };

        json!({
            "family": font.family,
            "weight": weight(font.weight),
            "style": if font.italic { "italic" } else { "normal" },
            "source": source,
        })
    });

    Value::Array(fonts.collect())
}

/// Milliseconds rounded to a thousandth.
fn milliseconds(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// The phases of the HTML compilation first, then the engine's, and the total of both.
fn timings(recording: &Recording, html: Option<&HtmlSources>) -> Value {
    let compiled = html.map_or(&[][..], |html| html.phases.as_slice());
    let engine = recording.phases.iter().map(|(phase, ms)| (phase.name(), *ms));
    let phases: Vec<Value> = compiled
        .iter()
        .copied()
        .chain(engine)
        .map(|(name, ms)| json!({ "name": name, "ms": milliseconds(ms) }))
        .collect();
    let total = recording.total_ms + compiled.iter().map(|(_, ms)| ms).sum::<f64>();

    json!({ "totalMs": milliseconds(total), "phases": phases })
}
