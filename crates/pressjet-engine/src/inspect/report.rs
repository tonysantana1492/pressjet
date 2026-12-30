//! The `inspection` report of one render: the box tree of the laid-out pages, the fonts it used,
//! the diagnostics and the time each phase took. Coordinates are points from the top left of the
//! page, and sides are ordered `[top, right, bottom, left]`.
//!
//! The report is written straight into JSON text, without a `serde_json::Value` tree: a box costs
//! its bytes and nothing else. Boxes name their style by its index in the top-level `styles`, and
//! boxes, breaks and repeated nodes name their node by its id in the top-level `nodes`.

use std::collections::HashMap;

use serde_json::Value;

use super::{BreakEntry, Decision, FontSource, FontUse, Recording};
use crate::fonts::Fonts;
use crate::layout::style::{
    Align, BOTTOM, BorderStyle, Clear, Color, Direction, Display, Float, Length, LineHeight,
    ObjectFit, Style, TOP, TextAlign, TransformStep, VerticalAlign, Wrap,
};
use crate::layout::tree::{Frame, Kind, Node, NodePaths};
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
    /// List the boxes and breaks of these pages only, numbered from 1, both ends included.
    /// Timings, fonts and diagnostics always cover the whole render.
    pub pages: Option<(usize, usize)>,
    /// What the HTML compilation the layout came from recorded.
    pub html: Option<HtmlSources>,
}

/// One node of the layout HTML compiled to, as `pressjet_html::SourceNode` lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HtmlNode {
    /// The position of the node's parent in [`HtmlSources::nodes`] and the node's index in the
    /// parent's `children`; `None` for the document.
    pub parent: Option<(u32, u32)>,
    /// The line of the element the node was built for, from 1, and the element's name.
    pub element: Option<(u32, String)>,
}

/// What compiling HTML into the layout recorded.
#[derive(Clone, Debug, Default)]
pub struct HtmlSources {
    /// Every node of the compiled layout in document order, each before its children, with the
    /// element it was built for. The report's `nodes` take their `line` and `tag` from the node
    /// at the same place in the layout.
    pub nodes: Vec<HtmlNode>,
    /// The compiler's own phases in milliseconds, listed before the engine's.
    pub phases: Vec<(&'static str, f64)>,
    /// The compiler's diagnostics, merged in severity order.
    pub diagnostics: Vec<Value>,
}

impl HtmlSources {
    /// What the HTML compiler recorded: the nodes of its source map in order, each as its
    /// `parent` and `element` (a `pressjet_html::SourceNode` converts into them), its phases and
    /// its diagnostics.
    pub fn from_compiler<N>(
        nodes: impl IntoIterator<Item = N>,
        phases: Vec<(&'static str, f64)>,
        diagnostics: Vec<Value>,
    ) -> Self
    where
        N: Into<(Option<(u32, u32)>, Option<(u32, String)>)>,
    {
        let nodes = nodes
            .into_iter()
            .map(|node| {
                let (parent, element) = node.into();

                HtmlNode { parent, element }
            })
            .collect();

        HtmlSources { nodes, phases, diagnostics }
    }
}

/// The PDF of a render and the report of how it was made.
#[derive(Clone, Debug)]
pub struct Inspected {
    /// The same bytes `generate_request` returns for the request.
    pub pdf: Vec<u8>,
    /// The report, as JSON text in the shape of `spec/inspection.schema.json`.
    pub inspection: String,
}

/// Builds the report of a render from its laid-out pages and what the recorder saw.
pub(crate) fn assemble(
    rendered: Rendered,
    recording: Recording,
    options: &InspectOptions,
) -> Inspected {
    let Rendered { pdf, pages, paths, diagnostics, omitted_diagnostics, fonts } = rendered;
    let shown =
        |number: usize| options.pages.is_none_or(|(from, to)| (from..=to).contains(&number));
    let mut boxes = Boxes {
        fonts: &fonts,
        default: Style::default(),
        parts: parts(&pages, &recording.breaks),
        left: MAXIMUM_BOXES,
        omitted: 0,
        styles: HashMap::new(),
        scratch: Vec::new(),
        mentioned: vec![false; paths.count()],
        drawn: (1.0, 0.0, 0.0),
    };
    let mut out = Vec::with_capacity(4096);

    out.extend_from_slice(b"{\"version\":");
    integer(&mut out, VERSION.into());
    out.extend_from_slice(b",\"pages\":[");

    let mut listed_pages = 0;

    for (index, page) in pages.iter().enumerate() {
        let number = index + 1;

        if !shown(number) {
            // Only the numbering of the parts of divided nodes depends on the pages not listed.
            if !boxes.parts.is_empty() {
                boxes.children(None, &page.node, (page.node.frame.left, page.node.frame.top));
            }
            continue;
        }
        if listed_pages > 0 {
            out.push(b',');
        }
        listed_pages += 1;
        boxes.page(&mut out, number, page);
    }

    out.extend_from_slice(b"],\"breaks\":[");

    let mut kept_breaks = 0;
    let mut omitted_breaks = 0;

    for entry in recording.breaks.iter().filter(|entry| shown(entry.page)) {
        if kept_breaks == MAXIMUM_BREAKS {
            omitted_breaks += 1;
            continue;
        }
        if kept_breaks > 0 {
            out.push(b',');
        }
        kept_breaks += 1;
        boxes.mention(entry.id);
        break_entry(&mut out, entry);
    }

    out.extend_from_slice(b"],\"fonts\":");
    fonts_used(&mut out, &recording, &fonts);

    out.extend_from_slice(b",\"diagnostics\":[");

    let compiled = options.html.as_ref().map_or(&[][..], |html| html.diagnostics.as_slice());

    let mut ordered = compiled.iter().chain(&diagnostics).collect::<Vec<_>>();
    ordered.sort_by_key(|d| match d["severity"].as_str() {
        Some("error") => 0,
        Some("warning") => 1,
        _ => 2,
    });
    for (index, diagnostic) in ordered.into_iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        value(&mut out, diagnostic);
    }

    out.extend_from_slice(b"],\"timings\":");
    timings(&mut out, &recording, options.html.as_ref());

    out.extend_from_slice(b",\"styles\":[");
    let mut styles: Vec<(&[u8], usize)> =
        boxes.styles.iter().map(|(text, index)| (&**text, *index)).collect();

    styles.sort_unstable_by_key(|(_, index)| *index);
    for (index, (text, _)) in styles.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(text);
    }

    out.extend_from_slice(b"],\"nodes\":{");
    nodes(&mut out, &mut boxes.mentioned, &paths, options.html.as_ref());

    out.extend_from_slice(b"},\"omittedBoxes\":");
    integer(&mut out, boxes.omitted as u64);
    out.extend_from_slice(b",\"omittedBreaks\":");
    integer(&mut out, omitted_breaks);
    out.extend_from_slice(b",\"omittedDiagnostics\":");
    integer(&mut out, omitted_diagnostics as u64);
    out.push(b'}');

    // Every byte written is JSON text built from `&str`s and ASCII.
    let inspection = String::from_utf8(out).unwrap_or_default();

    Inspected { pdf, inspection }
}

/// No position: a node of the layout the HTML compiled to that has no counterpart.
const UNMATCHED: u32 = u32::MAX;

/// The nodes the report mentions and their ancestors, keyed by id: each one's parent and index in
/// the parent's `children` (none for the document), so its JSON Pointer is the chain of
/// `/children/{index}` from the document, and for HTML input the line and tag of the element it
/// was built for. A node whose parent is not a node has its `pointer` instead.
fn nodes(out: &mut Vec<u8>, mentioned: &mut [bool], paths: &NodePaths, html: Option<&HtmlSources>) {
    // A parent's id is lower than its children's, so one pass from the end lists every ancestor.
    for id in (0..mentioned.len()).rev() {
        if mentioned[id]
            && let Some((parent, _)) = paths.parent(id as u32)
            && let Some(parent) = mentioned.get_mut(parent as usize)
        {
            *parent = true;
        }
    }

    // For HTML, each listed node's position among the compiled nodes, found by its parent's.
    let children: HashMap<(u32, u32), u32> = html.map_or_else(HashMap::new, |html| {
        let nodes = html.nodes.iter().enumerate();

        nodes.filter_map(|(position, node)| Some((node.parent?, position as u32))).collect()
    });
    let mut positions = vec![UNMATCHED; if html.is_some() { mentioned.len() } else { 0 }];
    let ids = mentioned.iter().enumerate().filter(|(_, mentioned)| **mentioned);

    for (count, (id, _)) in ids.enumerate() {
        let link = paths.parent(id as u32);
        let detached = paths.detached(id as u32);

        if count > 0 {
            out.push(b',');
        }
        out.push(b'"');
        integer(out, id as u64);
        out.extend_from_slice(b"\":{");

        let mut written = false;
        let mut key = |out: &mut Vec<u8>, name: &str| {
            if written {
                out.push(b',');
            }
            written = true;
            out.push(b'"');
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b"\":");
        };

        if let Some((parent, index)) = link {
            key(out, "parent");
            integer(out, parent.into());
            key(out, "index");
            integer(out, index.into());
        } else if let Some(pointer) = detached {
            key(out, "pointer");
            text(out, pointer);
        }
        if let Some(html) = html {
            let position = match link {
                Some((parent, index)) => positions
                    .get(parent as usize)
                    .filter(|position| **position != UNMATCHED)
                    .and_then(|position| children.get(&(*position, index)).copied()),
                // The document is the first node listed.
                None if detached.is_none() => {
                    html.nodes.first().filter(|node| node.parent.is_none()).map(|_| 0)
                }
                None => None,
            };

            if let Some(position) = position {
                positions[id] = position;
                if let Some((line, tag)) = &html.nodes[position as usize].element {
                    key(out, "line");
                    integer(out, (*line).into());
                    key(out, "tag");
                    text(out, tag);
                }
            }
        }
        out.push(b'}');
    }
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

fn break_entry(out: &mut Vec<u8>, entry: &BreakEntry) {
    out.extend_from_slice(b"{\"page\":");
    integer(out, entry.page as u64);
    out.extend_from_slice(b",\"id\":");
    integer(out, entry.id.into());
    out.extend_from_slice(b",\"decision\":");
    text(out, entry.decision.name());
    out.extend_from_slice(b",\"reason\":");
    text(out, entry.reason.name());
    out.extend_from_slice(b",\"remaining\":");
    points(out, entry.remaining);
    out.extend_from_slice(b",\"needed\":");
    points(out, entry.needed);
    for (key, value) in [
        ("keptLines", entry.kept_lines),
        ("movedLines", entry.moved_lines),
        ("orphans", entry.orphans),
        ("widows", entry.widows),
    ] {
        if let Some(value) = value {
            key_after(out, key);
            integer(out, value as u64);
        }
    }
    out.push(b'}');
}

/// How many parts a page break divided each node into, and how many of them were met so far,
/// for the nodes a `split` break entry names. Pagination records such an entry at every nesting
/// level a cut passes through, so these are the nodes that reach more than one page. The copies
/// of a `fixed` node and of its descendants repeat; a break did not divide them.
fn parts(pages: &[LaidPage], breaks: &[BreakEntry]) -> HashMap<u32, (usize, usize)> {
    fn count(node: &Node, counts: &mut HashMap<u32, (usize, usize)>) {
        if node.is_fixed() {
            return;
        }
        if let Some((count, _)) = counts.get_mut(&node.id) {
            *count += 1;
        }
        for child in &node.children {
            count(child, counts);
        }
    }

    let mut counts: HashMap<u32, (usize, usize)> = breaks
        .iter()
        .filter(|entry| entry.decision == Decision::Split)
        .map(|entry| (entry.id, (0, 0)))
        .collect();

    if counts.is_empty() {
        return counts;
    }
    for page in pages {
        for child in &page.node.children {
            count(child, &mut counts);
        }
    }
    counts.retain(|_, (count, _)| *count > 1);

    counts
}

/// Where the boxes of a parent go: the page's `boxes`, open from the start, or the parent's
/// `children`, opened by the first child listed and left out when none is.
struct Siblings {
    listed: usize,
    /// Written before the first box: nothing for `boxes`, the `children` key for a box.
    opening: &'static [u8],
}

impl Siblings {
    fn next(&mut self, out: &mut Vec<u8>) {
        if self.listed == 0 {
            out.extend_from_slice(self.opening);
        } else {
            out.push(b',');
        }
        self.listed += 1;
    }
}

struct Boxes<'a> {
    fonts: &'a Fonts,
    default: Style,
    /// For each divided node: how many parts it has, and how many were met so far on every
    /// page, listed or not.
    parts: HashMap<u32, (usize, usize)>,
    /// How many more boxes the report may list.
    left: usize,
    omitted: usize,
    /// Each distinct style written, as JSON text, with its index in `styles`.
    styles: HashMap<Box<[u8]>, usize>,
    /// The style of the box being written, before it is looked up in `styles`.
    scratch: Vec<u8>,
    /// The ids the report names, which `nodes` lists.
    mentioned: Vec<bool>,
    /// The scale the page being written draws its content at, and the corner it scales about:
    /// boxes are reported where they are drawn.
    drawn: (f32, f32, f32),
}

impl Boxes<'_> {
    fn mention(&mut self, id: u32) {
        if let Some(mentioned) = self.mentioned.get_mut(id as usize) {
            *mentioned = true;
        }
    }

    fn page(&mut self, out: &mut Vec<u8>, number: usize, page: &LaidPage) {
        out.extend_from_slice(b"{\"number\":");
        integer(out, number as u64);
        out.extend_from_slice(b",\"width\":");
        points(out, page.width);
        out.extend_from_slice(b",\"height\":");
        points(out, page.height);
        let scale = page.scale;
        let (left, top) = page.content_origin();
        self.drawn = (scale, left, top);
        if scale < 1.0 {
            out.extend_from_slice(b",\"scale\":");
            points(out, scale);
        }
        out.extend_from_slice(b",\"remaining\":");
        points(out, remaining(page) * scale);
        out.extend_from_slice(b",\"repeated\":[");
        self.repeated(out, &page.node, &mut 0);
        out.extend_from_slice(b"],\"boxes\":[");

        let mut roots = Siblings { listed: 0, opening: b"" };

        self.children(
            Some((out, &mut roots)),
            &page.node,
            (page.node.frame.left, page.node.frame.top),
        );
        out.extend_from_slice(b"]}");
    }

    /// The ids of the `fixed` nodes on a page, in layout order. Their descendants repeat with
    /// them and are not listed.
    fn repeated(&mut self, out: &mut Vec<u8>, node: &Node, written: &mut usize) {
        for child in &node.children {
            if child.is_fixed() {
                if *written > 0 {
                    out.push(b',');
                }
                *written += 1;
                integer(out, child.id.into());
                self.mention(child.id);
            } else {
                self.repeated(out, child, written);
            }
        }
    }

    /// Walks the children of `node`, whose border box starts at `origin`, and writes their boxes
    /// when `listing` names where. Every node of a page is walked, so the parts of a divided node
    /// keep their numbers on the pages not listed.
    fn children(
        &mut self,
        mut listing: Option<(&mut Vec<u8>, &mut Siblings)>,
        node: &Node,
        origin: (f32, f32),
    ) {
        for child in &node.children {
            let listing = listing.as_mut().map(|(out, siblings)| (&mut **out, &mut **siblings));
            // A margin box keeps its size when the page's content is drawn smaller.
            let drawn = self.drawn;
            if child.page_margin {
                self.drawn = (1.0, 0.0, 0.0);
            }
            self.node(listing, child, origin, false);
            self.drawn = drawn;
        }
    }

    fn node(
        &mut self,
        listing: Option<(&mut Vec<u8>, &mut Siblings)>,
        node: &Node,
        origin: (f32, f32),
        fixed: bool,
    ) {
        // The place an item of a torn grid row holds on the next page: nothing of it is there.
        if node.is_place_holder() {
            return;
        }
        let fixed = fixed || node.is_fixed();
        let part = if fixed {
            None
        } else {
            self.parts.get_mut(&node.id).map(|(count, seen)| {
                let index = *seen;

                *seen += 1;
                (index, *count)
            })
        };
        let frame = &node.frame;
        let (x, y) = (origin.0 + frame.left, origin.1 + frame.top);
        let shown = listing.is_some();
        let listed = shown && self.left > 0;

        if listed {
            self.left -= 1;
        } else if shown {
            self.omitted += 1;
        }

        let Some((out, siblings)) = listing.filter(|_| listed) else {
            // Not listed: walk on for the part numbers and, on a listed page, the boxes omitted.
            for child in &node.children {
                if shown {
                    // The budget is spent: count what the cap leaves out.
                    self.count_omitted(child, fixed);
                } else {
                    self.node(None, child, (x, y), fixed);
                }
            }
            return;
        };

        siblings.next(out);
        self.mention(node.id);
        out.extend_from_slice(b"{\"id\":");
        integer(out, node.id.into());
        out.extend_from_slice(b",\"kind\":");
        text(out, node.kind.name());
        if let Some((index, count)) = part {
            out.extend_from_slice(b",\"part\":{\"index\":");
            integer(out, index as u64);
            out.extend_from_slice(b",\"count\":");
            integer(out, count as u64);
            out.push(b'}');
        }
        let (scale, left, top) = self.drawn;
        out.extend_from_slice(b",\"x\":");
        points(out, left + (x - left) * scale);
        out.extend_from_slice(b",\"y\":");
        points(out, top + (y - top) * scale);
        out.extend_from_slice(b",\"width\":");
        points(out, frame.width * scale);
        out.extend_from_slice(b",\"height\":");
        points(out, frame.height * scale);
        for (key, sides) in
            [("margin", frame.margin), ("border", frame.border), ("padding", frame.padding)]
        {
            let sides = sides.map(|side| side * scale);
            if sides.iter().any(|side| round(*side) != 0.0) {
                key_after(out, key);
                numbers(out, sides);
            }
        }
        if let Some(index) = self.style(node, frame) {
            out.extend_from_slice(b",\"style\":");
            integer(out, index as u64);
        }
        if node.kind == Kind::Text {
            out.extend_from_slice(b",\"lines\":");
            integer(out, node.lines.len() as u64);
        }

        let mut children = Siblings { listed: 0, opening: b",\"children\":[" };

        for child in &node.children {
            self.node(Some((&mut *out, &mut children)), child, (x, y), fixed);
        }
        if children.listed > 0 {
            out.push(b']');
        }
        out.push(b'}');
    }

    /// Counts a node the box cap leaves out, and its descendants, keeping the part numbers.
    fn count_omitted(&mut self, node: &Node, fixed: bool) {
        if node.is_place_holder() {
            return;
        }
        let fixed = fixed || node.is_fixed();

        if !fixed && let Some((_, seen)) = self.parts.get_mut(&node.id) {
            *seen += 1;
        }
        self.omitted += 1;
        for child in &node.children {
            self.count_omitted(child, fixed);
        }
    }

    /// The index in `styles` of the style of `node`, or `None` when nothing in it differs from
    /// the defaults.
    fn style(&mut self, node: &Node, frame: &Frame) -> Option<usize> {
        let mut scratch = std::mem::take(&mut self.scratch);

        scratch.clear();
        style(&mut scratch, &node.style, &self.default, self.fonts, frame);

        let index = if scratch.len() <= 2 {
            None
        } else if let Some(index) = self.styles.get(scratch.as_slice()) {
            Some(*index)
        } else {
            let index = self.styles.len();

            self.styles.insert(scratch.as_slice().into(), index);
            Some(index)
        };

        self.scratch = scratch;
        index
    }
}

/// A measurement rounded to a hundredth.
fn round(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

/// Writes a JSON string.
fn text(out: &mut Vec<u8>, value: &str) {
    // Writing into a `Vec` cannot fail.
    let _ = serde_json::to_writer(&mut *out, value);
}

fn integer(out: &mut Vec<u8>, value: u64) {
    let _ = serde_json::to_writer(&mut *out, &value);
}

/// Writes a number, a whole one as an integer (`40`, not `40.0`).
fn decimal(out: &mut Vec<u8>, value: f64) {
    // Within this bound every whole `f64` is an exact `i64`.
    const EXACT: f64 = 9_007_199_254_740_992.0;

    if value.fract() == 0.0 && value.abs() < EXACT {
        let _ = serde_json::to_writer(&mut *out, &(value as i64));
    } else {
        // `null` when the value is not finite, as `serde_json` writes it.
        let _ = serde_json::to_writer(&mut *out, &value);
    }
}

/// Writes points rounded to a hundredth.
fn points(out: &mut Vec<u8>, value: f32) {
    decimal(out, round(value));
}

/// Writes `,"key":`.
fn key_after(out: &mut Vec<u8>, key: &str) {
    out.extend_from_slice(b",\"");
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(b"\":");
}

fn numbers(out: &mut Vec<u8>, sides: [f32; 4]) {
    out.push(b'[');
    for (index, side) in sides.into_iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        points(out, side);
    }
    out.push(b']');
}

/// Writes a JSON value as `serde_json` would, with whole numbers as integers.
fn value(out: &mut Vec<u8>, item: &Value) {
    match item {
        Value::Number(number) if number.is_f64() => decimal(out, number.as_f64().unwrap_or(0.0)),
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                value(out, item);
            }
            out.push(b']');
        }
        Value::Object(fields) => {
            out.push(b'{');
            for (index, (key, item)) in fields.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                text(out, key);
                out.push(b':');
                value(out, item);
            }
            out.push(b'}');
        }
        other => {
            let _ = serde_json::to_writer(&mut *out, other);
        }
    }
}

/// A length as the request writes it: points as a number, a share of the container as a
/// percentage, or `auto`.
fn length(out: &mut Vec<u8>, value: Length) {
    match value {
        Length::Auto => text(out, "auto"),
        Length::Points(points) => self::points(out, points),
        Length::Fraction(fraction) => text(out, &format!("{}%", round(fraction * 100.0))),
    }
}

fn lengths(out: &mut Vec<u8>, values: &[Length]) {
    out.push(b'[');
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        length(out, *value);
    }
    out.push(b']');
}

/// A length inside a CSS function or shorthand.
fn length_text(value: Length) -> String {
    match value {
        Length::Auto => "auto".into(),
        Length::Points(points) => format!("{}pt", round(points)),
        Length::Fraction(fraction) => format!("{}%", round(fraction * 100.0)),
    }
}

/// Whether declared sides are the resolved ones: every side in points, equal to the hundredth.
fn resolved(declared: &[Length; 4], sides: [f32; 4]) -> bool {
    declared.iter().zip(sides).all(|(declared, side)| match declared {
        Length::Points(points) => round(*points) == round(side),
        Length::Auto | Length::Fraction(_) => false,
    })
}

fn color(out: &mut Vec<u8>, value: Color) {
    let rgb = format!("#{:02x}{:02x}{:02x}", value.red, value.green, value.blue);

    if value.alpha >= 1.0 {
        text(out, &rgb);
    } else {
        let alpha = (value.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;

        text(out, &format!("{rgb}{alpha:02x}"));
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
        TransformStep::Matrix(m) => {
            format!("matrix({})", m.map(|v| round(v).to_string()).join(", "))
        }
        TransformStep::Rotate(angle) => format!("rotate({}deg)", degrees(angle)),
        TransformStep::Scale(x, y) => format!("scale({}, {})", round(x), round(y)),
        TransformStep::Translate(x, y) => {
            format!("translate({}, {})", length_text(x), length_text(y))
        }
        TransformStep::Skew(x, y) => format!("skew({}deg, {}deg)", degrees(x), degrees(y)),
    };

    steps.iter().map(step).collect::<Vec<_>>().join(" ")
}

/// Writes a JSON object key by key, with the commas between them.
struct Fields<'a> {
    out: &'a mut Vec<u8>,
    written: bool,
}

impl Fields<'_> {
    fn key(&mut self, key: &str) -> &mut Vec<u8> {
        if self.written {
            self.out.push(b',');
        }
        self.written = true;
        self.out.push(b'"');
        self.out.extend_from_slice(key.as_bytes());
        self.out.extend_from_slice(b"\":");
        self.out
    }

    fn text(&mut self, key: &str, value: &str) {
        text(self.key(key), value);
    }
}

/// Writes the properties of `style` that differ from their defaults, in the request's camelCase
/// names and with lengths in points. Margins, paddings and border widths the box's resolved
/// geometry already shows are left out.
fn style(out: &mut Vec<u8>, style: &Style, default: &Style, fonts: &Fonts, frame: &Frame) {
    out.push(b'{');

    let mut put = Fields { out, written: false };

    if style.display != default.display {
        let name = match style.display {
            Display::Flex => "flex",
            Display::Block => "block",
            Display::Grid => "grid",
            Display::FlowRoot => "flow-root",
        };
        put.text("display", name);
    }
    if style.content_box != default.content_box {
        put.text("boxSizing", if style.content_box { "content-box" } else { "border-box" });
    }
    if style.direction != default.direction {
        let name = match style.direction {
            Direction::Column => "column",
            Direction::ColumnReverse => "column-reverse",
            Direction::Row => "row",
            Direction::RowReverse => "row-reverse",
        };
        put.text("flexDirection", name);
    }
    if style.wrap != default.wrap {
        let name = match style.wrap {
            Wrap::Single => "nowrap",
            Wrap::Multiple => "wrap",
            Wrap::Reversed => "wrap-reverse",
        };
        put.text("flexWrap", name);
    }
    if style.align_items != default.align_items {
        put.text("alignItems", align(style.align_items));
    }
    if let Some(value) = style.align_self {
        put.text("alignSelf", align(value));
    }
    if style.justify_content != default.justify_content {
        put.text("justifyContent", align(style.justify_content));
    }
    if (style.flex_grow, style.flex_shrink, style.flex_basis)
        != (default.flex_grow, default.flex_shrink, default.flex_basis)
    {
        let basis = style.flex_basis.map_or_else(|| "auto".to_owned(), length_text);
        let flex = format!("{} {} {basis}", round(style.flex_grow), round(style.flex_shrink));

        put.text("flex", &flex);
    }
    if (style.row_gap, style.column_gap) != (default.row_gap, default.column_gap) {
        lengths(put.key("gap"), &[style.row_gap, style.column_gap]);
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
            length(put.key(key), value);
        }
    }
    if style.padding != default.padding && !resolved(&style.padding, frame.padding) {
        lengths(put.key("padding"), &style.padding);
    }
    if style.margin != default.margin && !resolved(&style.margin, frame.margin) {
        lengths(put.key("margin"), &style.margin);
    }
    for (key, value) in ["top", "right", "bottom", "left"].into_iter().zip(style.inset) {
        if let Some(value) = value {
            length(put.key(key), value);
        }
    }
    if style.absolute != default.absolute {
        put.text("position", if style.absolute { "absolute" } else { "relative" });
    }
    if style.float != default.float {
        let name = match style.float {
            Float::None => "none",
            Float::Left => "left",
            Float::Right => "right",
        };
        put.text("float", name);
    }
    if style.clear != default.clear {
        let name = match style.clear {
            Clear::None => "none",
            Clear::Left => "left",
            Clear::Right => "right",
            Clear::Both => "both",
        };
        put.text("clear", name);
    }
    if style.border_width != default.border_width
        && style.border_width.map(round) != frame.border.map(round)
    {
        numbers(put.key("borderWidth"), style.border_width);
    }
    if style.border_color != default.border_color {
        let out = put.key("borderColor");

        out.push(b'[');
        for (index, side) in style.border_color.into_iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            color(out, side);
        }
        out.push(b']');
    }
    if style.border_style != default.border_style {
        let out = put.key("borderStyle");

        out.push(b'[');
        for (index, side) in style.border_style.into_iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            let name = match side {
                BorderStyle::Solid => "solid",
                BorderStyle::Dashed => "dashed",
                BorderStyle::Dotted => "dotted",
                BorderStyle::Double => "double",
                BorderStyle::Groove => "groove",
                BorderStyle::Ridge => "ridge",
                BorderStyle::Inset => "inset",
                BorderStyle::Outset => "outset",
            };
            text(out, name);
        }
        out.push(b']');
    }
    if style.radius != default.radius {
        lengths(put.key("borderRadius"), &style.radius);
    }
    if let Some(value) = style.background {
        color(put.key("backgroundColor"), value);
    }
    if style.object_fit != default.object_fit {
        let name = match style.object_fit {
            ObjectFit::Fill => "fill",
            ObjectFit::Contain => "contain",
            ObjectFit::Cover => "cover",
            ObjectFit::None => "none",
            ObjectFit::ScaleDown => "scale-down",
        };
        put.text("objectFit", name);
    }
    if style.transform != default.transform {
        put.text("transform", &transform(&style.transform));
    }
    if style.transform_origin != default.transform_origin {
        lengths(put.key("transformOrigin"), &style.transform_origin);
    }
    if style.object_position != default.object_position {
        let out = put.key("objectPosition");

        out.push(b'[');
        for (index, side) in style.object_position.into_iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            match side {
                Some(side) => length(out, side),
                None => out.extend_from_slice(b"null"),
            }
        }
        out.push(b']');
    }
    if let Some(value) = style.color {
        color(put.key("color"), value);
    }
    if let Some(family) = style.font_family {
        put.text("fontFamily", fonts.family_name(family));
    }
    if let Some(size) = style.font_size {
        points(put.key("fontSize"), size);
    }
    if let Some(value) = style.font_weight {
        points(put.key("fontWeight"), value);
    }
    if let Some(italic) = style.italic {
        put.text("fontStyle", if italic { "italic" } else { "normal" });
    }
    if let Some(lines) = style.decoration {
        let name = match (lines.underline, lines.line_through) {
            (true, true) => "underline line-through",
            (true, false) => "underline",
            (false, true) => "line-through",
            (false, false) => "none",
        };
        put.text("textDecoration", name);
    }
    if let Some(spacing) = style.letter_spacing {
        points(put.key("letterSpacing"), spacing);
    }
    if let Some(height) = style.line_height {
        match height {
            LineHeight::Normal => put.text("lineHeight", "normal"),
            LineHeight::Multiple(multiple) => points(put.key("lineHeight"), multiple),
            LineHeight::Points(points) => {
                put.text("lineHeight", &format!("{}pt", round(points)));
            }
        }
    }
    let alignment = |value| match value {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::Justify => "justify",
    };
    if let Some(value) = style.text_align {
        put.text("textAlign", alignment(value));
    }
    if let Some(last) = style.text_align_last {
        put.text("textAlignLast", last.map_or("auto", alignment));
    }
    match style.vertical_align {
        VerticalAlign::Top => put.text("verticalAlign", "top"),
        VerticalAlign::Bottom => put.text("verticalAlign", "bottom"),
        VerticalAlign::Baseline => (),
    }
    if let Some(opacity) = style.opacity {
        // As `paint` draws it.
        points(put.key("opacity"), opacity.clamp(0.0, 1.0));
    }
    if let Some(count) = style.orphans {
        integer(put.key("orphans"), count as u64);
    }
    if let Some(count) = style.widows {
        integer(put.key("widows"), count as u64);
    }

    out.push(b'}');
}

/// Each face the render set text in, once, in the order first used.
fn fonts_used(out: &mut Vec<u8>, recording: &Recording, fonts: &Fonts) {
    let mut used: Vec<FontUse> = Vec::with_capacity(recording.fonts.len());

    for face in &recording.fonts {
        let font = fonts.face_use(*face);

        if !used.contains(&font) {
            used.push(font);
        }
    }

    out.push(b'[');
    for (index, font) in used.iter().enumerate() {
        let source = match font.source {
            FontSource::BuiltIn => "builtIn",
            FontSource::Installed => "installed",
            FontSource::Request => "request",
        };

        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"family\":");
        text(out, &font.family);
        out.extend_from_slice(b",\"weight\":");
        points(out, font.weight);
        out.extend_from_slice(b",\"style\":");
        text(out, if font.italic { "italic" } else { "normal" });
        out.extend_from_slice(b",\"source\":");
        text(out, source);
        out.push(b'}');
    }
    out.push(b']');
}

/// Milliseconds rounded to a thousandth.
fn milliseconds(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// The phases of the HTML compilation first, then the engine's, and the total of both.
fn timings(out: &mut Vec<u8>, recording: &Recording, html: Option<&HtmlSources>) {
    let compiled = html.map_or(&[][..], |html| html.phases.as_slice());
    let engine = recording.phases.iter().map(|(phase, ms)| (phase.name(), *ms));
    let total = recording.total_ms + compiled.iter().map(|(_, ms)| ms).sum::<f64>();

    out.extend_from_slice(b"{\"totalMs\":");
    decimal(out, milliseconds(total));
    out.extend_from_slice(b",\"phases\":[");
    for (index, (name, ms)) in compiled.iter().copied().chain(engine).enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"name\":");
        text(out, name);
        out.extend_from_slice(b",\"ms\":");
        decimal(out, milliseconds(ms));
        out.push(b'}');
    }
    out.extend_from_slice(b"]}");
}
