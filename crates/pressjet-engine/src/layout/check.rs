//! The layout report: what is wrong with a document, as data a program can act on.
//!
//! A report is made in three steps. A first reading of the raw tree collects every key and value
//! the format does not have, each with the supported way to get the same effect, so one answer
//! lists them all. A document that passes is validated and laid out exactly as it is rendered.
//! The laid-out pages are then measured: characters no embedded font can draw, boxes that reach
//! past the page or past the view that holds them, lines set closer than the text is tall, words
//! broken by a narrow column, a last page
//! that is nearly empty, a heading left alone at the bottom of a page, and images drawn larger
//! than their pixels allow.
//!
//! Every diagnostic names its place as a JSON Pointer into the layout and states a fix. None
//! repeats document text: they carry key names the caller wrote, shortened, code points and
//! measurements.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::fonts::fonts;
use crate::layout::paint::shadows_left_out;
use crate::layout::shadow::{MAXIMUM_SHADOW_PIXELS, ShadowBudget};
use crate::layout::style::{BOTTOM, Color, Display, Hyphens, LEFT, RIGHT, TOP};
use crate::layout::tree::{self, Kind, Node, STYLE_KEYS};
use crate::layout::{Laid, lay_out};
use crate::limits::Limits;

/// A box may pass an edge by this much before it is reported, so rounding is never a finding.
const TOLERANCE: f32 = 0.5;
const MAXIMUM_DIAGNOSTICS: usize = 50;
/// A last page with less of its content area used than this is reported.
const SPARSE_PAGE: f32 = 0.15;
/// An image drawn with fewer pixels per inch than this looks soft in print.
/// The smallest module, in millimetres, that common scanners and phone cameras read in print.
const MINIMUM_MODULE_MM: f32 = 0.25;
const MINIMUM_IMAGE_DPI: f32 = 100.0;
const LISTED_CHARACTERS: usize = 8;
/// Lines closer together than this share of the font size are reported as overlapping.
const CRAMPED_LINES: f32 = 0.85;
/// A justified line whose spaces grow by more than this share of a space, so each space is over
/// three times its natural width, is reported as loose. Ordinary justified columns stretch their
/// spaces well past half a space (the lease fixture reaches 1.8); beyond 2 the gaps read as holes
/// in the column, which `textWrap: "pretty"` or `hyphens: "auto"` close.
const LOOSE_SPACE: f32 = 2.0;
/// How deep the first reading follows children; validation refuses trees deeper than 32.
const MAXIMUM_LINT_DEPTH: usize = 40;
const SIDES: [(usize, &str); 4] =
    [(TOP, "top"), (RIGHT, "right"), (BOTTOM, "bottom"), (LEFT, "left")];
const NODE_KEYS: [&str; 3] = ["type", "properties", "children"];
const NODE_KINDS: &[&str] = &[
    "document",
    "page",
    "view",
    "text",
    "image",
    "svg",
    "barcode",
    "table",
    "field",
    #[cfg(feature = "charts")]
    "chart",
];
const MAXIMUM_SOURCE_FRAGMENTS: usize = 4_096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Severity {
    /// Content is missing, unreadable or the document cannot be rendered.
    Error,
    /// The content is all there but the page will look wrong.
    Warning,
}

#[derive(Default)]
struct Report {
    diagnostics: Vec<Value>,
    seen: HashSet<(&'static str, String)>,
    checked_faces: HashSet<crate::fonts::FaceId>,
    errors: usize,
    dropped: usize,
    /// Where each named node was placed.
    anchors: Vec<Value>,
    fragments: Vec<Value>,
    omitted_fragments: usize,
}

struct Finding<'a> {
    code: &'static str,
    severity: Severity,
    pointer: &'a str,
    page: Option<usize>,
    message: String,
    fix: String,
    details: Vec<(&'static str, Value)>,
}

impl Report {
    /// Records a finding once per code and place: a node repeated on every page reports once.
    /// Past [`MAXIMUM_DIAGNOSTICS`] an error takes the place of the last warning listed, so a
    /// report never hides an error to show a warning.
    fn add(&mut self, finding: Finding) {
        if !self.seen.insert((finding.code, finding.pointer.to_owned())) {
            return;
        }

        if self.diagnostics.len() >= MAXIMUM_DIAGNOSTICS {
            if finding.severity == Severity::Warning {
                self.dropped += 1;
                return;
            }
            if self.diagnostics.len() > self.errors
                && let Some(i) = self.diagnostics.iter().rposition(|d| d["severity"] == "warning")
            {
                self.diagnostics.remove(i);
                self.dropped += 1;
            }
        }
        if finding.severity == Severity::Error {
            self.errors += 1
        }

        let mut entry = Map::new();
        let severity = if finding.severity == Severity::Error { "error" } else { "warning" };

        entry.insert("code".into(), json!(finding.code));
        entry.insert("severity".into(), json!(severity));
        entry.insert("pointer".into(), json!(finding.pointer));

        if let Some(page) = finding.page {
            entry.insert("page".into(), json!(page));
        }

        entry.insert("message".into(), json!(finding.message));
        entry.insert("fix".into(), json!(finding.fix));

        for (name, value) in finding.details {
            entry.insert(name.into(), value);
        }

        self.diagnostics.push(Value::Object(entry));
    }

    fn refuse(&mut self, pointer: &str, message: impl Into<String>, fix: impl Into<String>) {
        self.add(Finding {
            code: "invalid_document",
            severity: Severity::Error,
            pointer,
            page: None,
            message: message.into(),
            fix: fix.into(),
            details: Vec::new(),
        });
    }

    fn finish(mut self, pages: Vec<Value>) -> Value {
        let mut report = Map::new();

        report.insert("ok".into(), json!(self.errors == 0));
        report.insert("pageCount".into(), json!(pages.len()));
        report.insert("pages".into(), Value::Array(pages));

        if !self.anchors.is_empty() {
            report.insert("anchors".into(), Value::Array(self.anchors));
        }

        if !self.fragments.is_empty() {
            report.insert("fragments".into(), Value::Array(self.fragments));
        }
        if self.omitted_fragments > 0 {
            report.insert("omittedFragments".into(), json!(self.omitted_fragments));
        }

        self.diagnostics.sort_by_key(|d| d["severity"] != "error");
        report.insert("diagnostics".into(), Value::Array(self.diagnostics));

        if self.dropped > 0 {
            report.insert("dropped".into(), json!(self.dropped));
        }

        Value::Object(report)
    }
}

/// A measurement in points, to one decimal.
fn points(value: f32) -> Value {
    json!((f64::from(value) * 10.0).round() / 10.0)
}

/// A key the caller wrote, made safe to repeat: shortened and without control characters.
fn shown(key: &str) -> String {
    key.chars().filter(|character| !character.is_control()).take(40).collect()
}

fn pointer_segment(key: &str) -> String {
    shown(key).replace('~', "~0").replace('/', "~1")
}

/// The number of single-character edits between two short keys.
fn distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();

    for (index, character) in left.chars().enumerate() {
        let mut previous = row[0];

        row[0] = index + 1;

        for (column, other) in right.iter().enumerate() {
            let substitution = previous + usize::from(character != *other);

            previous = row[column + 1];
            row[column + 1] = substitution.min(previous + 1).min(row[column] + 1);
        }
    }

    row[right.len()]
}

/// The candidate closest to `key`, when it is close enough to be a slip of the same word.
fn nearest<'a>(key: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let lowered = key.to_lowercase();

    candidates
        .iter()
        .map(|candidate| (distance(&lowered, &candidate.to_lowercase()), *candidate))
        .filter(|(edits, candidate)| *edits <= 2 && *edits * 3 <= candidate.len())
        .min_by_key(|(edits, _)| *edits)
        .map(|(_, candidate)| candidate)
}

/// What to write instead of a style key the format does not have.
fn style_advice(key: &str) -> String {
    let known = match key {
        "border" => "Use borderWidth: \"1 solid #dddddd\".",
        "flexGrow" | "flexShrink" | "flexBasis" => {
            "Use flex: \"grow shrink basis\"; flex: 1 grows and shrinks from a basis of 0."
        }
        "rowGap" | "columnGap" => "Use gap: \"row column\".",
        "background" | "backgroundColour" | "bgColor" => {
            "Use backgroundColor, and backgroundImage for a gradient."
        }
        "fontStyle" => "Italic faces are not embedded. Use fontWeight or color for emphasis.",
        "textDecoration" | "textDecorationLine" => {
            "Underlines are not drawn. Wrap the text in a view with borderBottomWidth."
        }
        "textTransform" => "Write the text in the case you need.",
        "visibility" => "To hide a node, leave it out.",
        "overflow" => {
            "Nothing is clipped. Size the content so it fits, or cut text short with maxLines."
        }
        "zIndex" => "Nodes are painted in the order written; write the one on top last.",
        "textAlignVertical" => "Use justifyContent or alignItems on the parent view.",
        "alignContent" => "Use alignItems on the view, or alignSelf on a child.",
        "whiteSpace" | "wordBreak" | "wordWrap" => {
            "Line breaking is not configurable. Use \"\\n\" in a string for a forced break."
        }
        "shadow" | "dropShadow" => "Use boxShadow: \"0 4pt 12pt rgba(0, 0, 0, 0.25)\".",
        "filter" => "The format has no such style. Remove it.",
        "fixed" | "hideOnFirstPage" | "wrap" | "break" | "keepTogether" | "keepWithNext"
        | "pageNumberText" | "src" => {
            "It is a property, not a style: move it out of \"style\", beside it in \"properties\"."
        }
        "size" | "orientation" => {
            "Page size is the page's \"size\" property: LETTER, A4, LEGAL or A5."
        }
        _ => "",
    };

    if !known.is_empty() {
        return known.to_owned();
    }

    match nearest(key, STYLE_KEYS) {
        Some(candidate) => format!("Did you mean \"{candidate}\"?"),
        None => "Remove it. The supported style keys are listed by `pressjet guide`.".to_owned(),
    }
}

/// What to write instead of a node type the format does not have.
fn kind_advice(kind: &str) -> String {
    let known = match kind.to_lowercase().as_str() {
        "tr" | "td" | "th" | "row" | "cell" | "column" | "grid" | "thead" | "tbody" => {
            "Use a \"table\" node: properties columns (header, width, align) and rows (lists of cells)."
        }
        "div" | "section" | "box" | "container" | "block" | "group" | "stack" | "header"
        | "footer" => "Use \"view\".",
        "span" | "p" | "paragraph" | "heading" | "title" | "label" | "h1" | "h2" | "h3" | "h4"
        | "strong" | "b" | "em" => {
            "Use \"text\"; nested text nodes are spans with their own style."
        }
        "img" | "picture" | "logo" => "Use \"image\" with a base64 \"src\".",
        "link" | "a" => "Set href in the properties of a text, image, or svg node.",
        "canvas" | "line" | "rect" | "path" | "hr" | "divider" => {
            "Use an svg node with outlined vector artwork in src."
        }
        "graph" | "plot" | "diagram" if cfg!(feature = "charts") => {
            "Use a \"chart\" node: properties kind (bar, line, area, pie, donut or scatter), categories and series."
        }
        "chart" | "graph" | "plot" | "diagram" => {
            "This build has no charts. Draw the chart as an svg node with outlined vector artwork in src."
        }
        "br" | "spacer" => "Use \"\\n\" inside a string, or a view with a height.",
        "pagenumber" => "Use a text node with the pageNumberText property.",
        _ => "",
    };

    if !known.is_empty() {
        return known.to_owned();
    }

    match nearest(kind, NODE_KINDS) {
        Some(candidate) => format!("Did you mean \"{candidate}\"?"),
        None => "Use one of document, page, view, text, image.".to_owned(),
    }
}

/// What to do with a key written beside `type`, `properties` and `children`.
fn node_key_advice(key: &str) -> String {
    let known = match key {
        "style" | "fixed" | "hideOnFirstPage" | "wrap" | "break" | "keepTogether"
        | "keepWithNext" | "src" | "size" | "title" | "author" | "pageNumberText" => {
            "Move it inside \"properties\"."
        }
        "props" | "attributes" | "attrs" | "property" => "Rename it to \"properties\".",
        "content" | "text" | "value" | "child" | "items" => "Put it in the \"children\" array.",
        "kind" | "name" | "tag" | "node" => "Rename it to \"type\".",
        _ => "",
    };

    if !known.is_empty() {
        return known.to_owned();
    }

    match nearest(key, &NODE_KEYS) {
        Some(candidate) => format!("Did you mean \"{candidate}\"?"),
        None => "Remove it. A node has only \"type\", \"properties\" and \"children\".".to_owned(),
    }
}

/// What to do with a property the node kind does not have.
fn property_advice(key: &str, kind: &str, allowed: &[&str]) -> String {
    if STYLE_KEYS.contains(&key) {
        return "It is a style: move it inside \"properties\".\"style\".".to_owned();
    }

    let known = match key {
        "source" | "url" | "uri" | "data" if kind == "image" => "Rename it to \"src\".",
        "orientation" | "landscape" => {
            "Pages are portrait. Choose a size: LETTER, A4, LEGAL or A5."
        }
        "minPresenceAhead" | "orphans" | "widows" => {
            "Use wrap: false on a view around the nodes that must stay together."
        }
        "render" => "Dynamic content is not available. Page numbers use pageNumberText.",
        "showOnFirstPage" | "skipFirstPage" | "hideFirstPage" | "firstPage" | "notFirstPage"
        | "fromPage" | "startPage" => {
            "To leave a fixed header off the first page, set hideOnFirstPage: true on it."
        }
        "debug" | "id" | "key" | "className" | "bookmark" | "dpi" | "cache" => "Remove it.",
        _ => "",
    };

    if !known.is_empty() {
        return known.to_owned();
    }

    match nearest(key, allowed) {
        Some(candidate) => format!("Did you mean \"{candidate}\"?"),
        None if allowed.contains(&key) => String::new(),
        None => format!("A {kind} has only: {}.", allowed.join(", ")),
    }
}

/// The text of style `key` of a node of the request, when it is text.
fn style_text<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get("properties")
        .and_then(|properties| properties.get("style"))
        .and_then(|style| style.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
}

/// The values a keyword style accepts; any other is ignored when rendering.
fn keywords(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "display" => &["flex", "block", "grid", "flow-root"],
        "float" => &["none", "left", "right"],
        "clear" => &["none", "left", "right", "both"],
        "gridAutoFlow" => &["row", "column", "row dense", "column dense"],
        "flexDirection" => &["column", "row", "column-reverse", "row-reverse"],
        "flexWrap" => &["nowrap", "wrap", "wrap-reverse"],
        "justifyContent" => {
            &["flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly"]
        }
        "alignItems" | "alignSelf" => &["flex-start", "flex-end", "center", "stretch", "baseline"],
        "textAlign" => &["left", "right", "center", "justify"],
        "textAlignLast" => &["auto", "left", "right", "center", "justify"],
        "verticalAlign" => &["baseline", "top", "bottom"],
        "textDirection" => &["ltr", "rtl"],
        "textWrap" => &["wrap", "pretty", "balance"],
        "hyphens" => &["manual", "auto"],
        "textOverflow" => &["clip", "ellipsis"],
        "fontVariantNumeric" => &["normal", "tabular-nums", "oldstyle-nums", "slashed-zero"],
        "position" => &["relative", "absolute"],
        "borderStyle" | "borderTopStyle" | "borderRightStyle" | "borderBottomStyle"
        | "borderLeftStyle" => &["solid", "dashed", "dotted", "none", "hidden"],
        "objectFit" => &["fill", "contain", "cover", "none", "scale-down"],
        _ => return None,
    })
}

/// The first reading: everything the format does not have, found without stopping at the first.
struct Lint<'a> {
    report: &'a mut Report,
    /// The index in `children` at each level of the node being read.
    path: Vec<usize>,
    /// Whether the document asks for PDF/UA-1, whose requirements are checked as it is read.
    accessible: Option<&'static str>,
}

impl Lint<'_> {
    fn at(&self, suffix: &str) -> String {
        let mut pointer = String::new();

        for index in &self.path {
            pointer.push_str("/children/");
            pointer.push_str(&index.to_string());
        }
        pointer.push_str(suffix);

        pointer
    }

    /// Where style property `key` of the node being read is. Built only for a finding.
    fn style_place(&self, key: &str) -> String {
        self.at(&format!("/properties/style/{}", pointer_segment(key)))
    }

    fn style(&mut self, style: &Map<String, Value>) {
        for (key, value) in style {
            if !STYLE_KEYS.contains(&key.as_str()) {
                let message = format!("unknown style property \"{}\"", shown(key));
                let place = self.style_place(key);

                self.report.refuse(&place, message, style_advice(key));

                continue;
            }

            let Some(text) = value.as_str().map(str::trim) else { continue };

            let ignored = match keywords(key) {
                Some(allowed) if !allowed.contains(&text) => {
                    Some(format!("Use one of: {}.", allowed.join(", ")))
                }
                None if key.ends_with("olor") && key != "borderColor" => Color::parse(text)
                    .is_none()
                    .then(|| "Use a CSS color: #rrggbb, a color name, rgb() or hsl().".to_owned()),
                _ => None,
            };

            if let Some(fix) = ignored {
                let place = self.style_place(key);

                self.report.add(Finding {
                    code: "ignored_value",
                    severity: Severity::Warning,
                    pointer: &place,
                    page: None,
                    message: format!(
                        "the value of \"{key}\" is not one the format has, so it is ignored"
                    ),
                    fix,
                    details: Vec::new(),
                });
            }
        }
    }

    /// What PDF/UA-1 needs from a node: a title and a language on the document, and alternative
    /// text on every image and figure that is not decoration.
    fn accessibility(
        &mut self,
        profile: &str,
        kind: Option<&str>,
        properties: Option<&Map<String, Value>>,
    ) {
        let has = |key: &str| {
            properties
                .and_then(|properties| properties.get(key))
                .and_then(Value::as_str)
                .is_some_and(|text| !text.trim().is_empty())
        };
        let role = properties.and_then(|properties| properties.get("role")).and_then(Value::as_str);

        match kind {
            Some("document") => {
                for (key, what) in [("title", "a title"), ("lang", "a language, such as \"en\"")] {
                    if !has(key) {
                        self.report.refuse(
                            &self.at(&format!("/properties/{key}")),
                            format!("{profile} needs {what}"),
                            format!("Set the document's {key}."),
                        );
                    }
                }
            }
            Some("image" | "svg" | "view" | "text")
                if (matches!(kind, Some("image" | "svg")) || role == Some("figure"))
                    && role != Some("artifact")
                    && !has("alt") =>
            {
                self.report.refuse(
                    &self.at("/properties/alt"),
                    format!("{profile} needs alternative text for every image and figure"),
                    "Describe it in alt, or give a purely decorative image role: \"artifact\".",
                );
            }
            _ => {}
        }
    }

    /// Checks a chart node: its data and properties, its style, and its alternative text.
    #[cfg(feature = "charts")]
    fn chart(&mut self, value: &Value) {
        if let Err(refusal) = super::chart::node(value) {
            let fix = if refusal.suffix == "/properties/alt" {
                "Shorten the alt to at most 2,000 characters: say what the chart shows, such as its trend and its extremes, and leave the numbers to dataTable."
            } else {
                "A chart has a kind, categories and series (points for scatter), within 12 series, 2,000 values and 366 categories."
            };

            self.report.refuse(&self.at(&refusal.suffix), refusal.reason, fix);

            return;
        }

        let properties = value.get("properties").and_then(Value::as_object);

        if let Some(style) =
            properties.and_then(|properties| properties.get("style")).and_then(Value::as_object)
        {
            self.style(style);
        }

        let described = properties
            .and_then(|properties| properties.get("alt"))
            .and_then(Value::as_str)
            .is_some_and(|alt| !alt.trim().is_empty());

        if let Some(profile) = self.accessible
            && !described
        {
            self.report.refuse(
                &self.at("/properties/alt"),
                format!("{profile} needs alternative text for every chart"),
                CHART_ALT_FIX,
            );
        }
    }

    fn node(&mut self, value: &Value, parent: Option<&str>, depth: usize) {
        let Some(node) = value.as_object() else {
            self.report.refuse(
                &self.at(""),
                "expected a node object",
                "A node is { \"type\", \"properties\", \"children\" }.",
            );

            return;
        };

        // A table is read as the views it becomes; a mistake in its columns or rows is one finding.
        if node.get("type").and_then(Value::as_str) == Some("table") {
            match super::table::table(value, "") {
                Ok(view) => self.node(&view, parent, depth),
                Err(refusal) => {
                    let (message, suffix) = refusal.rsplit_once(" at ").unwrap_or((&refusal, ""));

                    self.report.refuse(
                        &self.at(suffix),
                        message.to_owned(),
                        "A table has columns (a header, or { header, width, align, style }) and rows, each a list of one cell per column.",
                    );
                }
            }

            return;
        }

        // A chart is checked as a whole: a mistake in its data is one finding, at the chart. The
        // nodes it is lowered to are the engine's, not the request's, and are not read here.
        #[cfg(feature = "charts")]
        if node.get("type").and_then(Value::as_str) == Some("chart") {
            self.chart(value);

            return;
        }

        for key in node.keys().filter(|key| !NODE_KEYS.contains(&key.as_str())) {
            let message = format!("unknown node key \"{}\"", shown(key));

            self.report.refuse(&self.at(""), message, node_key_advice(key));
        }

        let kind = node.get("type").and_then(Value::as_str);
        let allowed = kind.and_then(tree::properties_of);

        match (kind, allowed) {
            (None, _) => self.report.refuse(
                &self.at("/type"),
                "missing node type",
                "Add \"type\": document, page, view, text or image.",
            ),
            (Some(kind), None) => {
                let message = format!("unknown node type \"{}\"", shown(kind));

                self.report.refuse(&self.at("/type"), message, kind_advice(kind));
            }
            _ => {}
        }

        if let Some(profile) = self.accessible {
            self.accessibility(profile, kind, node.get("properties").and_then(Value::as_object));
        }

        match node.get("properties").map(Value::as_object) {
            Some(Some(properties)) => {
                if let (Some(kind), Some(allowed)) = (kind, allowed) {
                    for key in properties.keys().filter(|key| !allowed.contains(&key.as_str())) {
                        let message = format!("unknown property \"{}\"", shown(key));
                        let fix = property_advice(key, kind, allowed);

                        self.report.refuse(&self.at("/properties"), message, fix);
                    }
                }

                if let Some(style) = properties.get("style").and_then(Value::as_object) {
                    self.style(style);
                }
            }
            _ => self.report.refuse(
                &self.at("/properties"),
                "missing properties object",
                "Add \"properties\": {} (it is required even when empty).",
            ),
        }

        let Some(children) = node.get("children").and_then(Value::as_array) else {
            self.report.refuse(
                &self.at("/children"),
                "missing children array",
                "Add \"children\": [] (it is required even when empty).",
            );

            return;
        };

        if depth >= MAXIMUM_LINT_DEPTH {
            return;
        }

        // Whether this node lays its children out as block flow, where a float is placed.
        let block_flow = matches!(style_text(value, "display"), Some("block" | "flow-root"));

        for (index, child) in children.iter().enumerate() {
            self.path.push(index);

            let floats = matches!(style_text(child, "float"), Some("left" | "right"));
            let absolute = style_text(child, "position") == Some("absolute");
            let ignored = match (floats, absolute, block_flow) {
                (true, true, _) => Some((
                    "\"float\" is ignored here: an absolutely positioned box does not float",
                    "Remove float, or position: \"absolute\".",
                )),
                (true, false, false) => Some((
                    "\"float\" is ignored here: a float is placed only in block flow, and its \
                     parent is a flex or grid container",
                    "Give the parent display: \"block\" or \"flow-root\". A page and a view are \
                     flex containers by default.",
                )),
                _ => None,
            };

            if let Some((message, fix)) = ignored {
                let place = self.style_place("float");

                self.report.add(Finding {
                    code: "ignored_value",
                    severity: Severity::Warning,
                    pointer: &place,
                    page: None,
                    message: message.to_owned(),
                    fix: fix.to_owned(),
                    details: Vec::new(),
                });
            }

            match (child.is_string(), kind) {
                (true, Some("text")) => {}
                (true, _) => self.report.refuse(
                    &self.at(""),
                    "text must be inside a text node",
                    "Wrap the string: { \"type\": \"text\", \"properties\": {}, \"children\": [\"...\"] }.",
                ),
                (false, _) => self.node(child, kind.or(parent), depth + 1),
            }

            self.path.pop();
        }
    }
}

const GRADIENT_FIX: &str = "Write linear-gradient(90deg, #0ea5e9, #6366f1) or radial-gradient(circle at 50% 50%, #ffffff, #e2e8f0): 2 to 16 CSS colors, each with an optional offset in percent.";
const SHADOW_FIX: &str = "Write up to 4 outer shadows such as 0 4pt 12pt rgba(0, 0, 0, 0.25): x and y offsets, an optional blur from 0 to 64 and spread, in points, and a CSS color.";
const SVG_ELEMENT_FIX: &str = "An svg node draws shapes, paths, groups, use and symbol, clip paths, linear and radial gradients with spreadMethod pad, and text, in solid colors or gradients. Convert other elements (image, filter, mask, pattern, marker) and blend modes to paths, or send the artwork as a PNG in an image node.";
const SVG_GRADIENT_FIX: &str =
    "In an svg node, give each gradient spreadMethod pad and at most 64 stops.";
const SVG_TEXT_FIX: &str = "In an svg node, place text with one x and y per text or tspan, and style it with font-size, font-family, font-weight, font-style, fill and text-anchor. Draw text on a path, outlined or letter by letter as paths. An svg sets at most 4 KB of text.";
const BUDGET_FIX: &str = "Split the document, or raise the limit on your server.";
const GUIDE_FIX: &str = "See the format guide: `pressjet guide`.";
const CHART_FIX: &str = "The engine draws a chart's plot as SVG and its labels as nodes, which count toward the document's SVG and node budgets: draw fewer bars or points, use fewer charts per document, or split the document.";
const CHART_ALT_FIX: &str =
    "Describe what the chart shows in its alt, such as its trend and its extremes.";

/// The fix for a refusal the validator or the layout made. The refusals of gradients, shadows
/// and the svg node's profile are known by how their reason opens, so a reason that only
/// mentions a gradient or a shadow is not taken for one; the others by a phrase they hold.
fn refusal_fix(reason: &str) -> &'static str {
    const OPENINGS: [(&str, &str); 14] = [
        ("Use linear-gradient or radial-gradient", GRADIENT_FIX),
        ("A gradient has", GRADIENT_FIX),
        ("A linear gradient's direction", GRADIENT_FIX),
        ("A radial gradient is", GRADIENT_FIX),
        ("backgroundImage is a gradient", GRADIENT_FIX),
        ("A shadow is", SHADOW_FIX),
        ("A shadow's", SHADOW_FIX),
        ("Inset shadows", SHADOW_FIX),
        ("A node has at most 4 shadows", SHADOW_FIX),
        ("boxShadow is a list of shadows", SHADOW_FIX),
        ("Unsupported SVG element", SVG_ELEMENT_FIX),
        ("SVG masks, filters and blend modes", SVG_ELEMENT_FIX),
        ("Use SVG shapes and text without raster images", SVG_ELEMENT_FIX),
        ("Use solid colors and gradients for native SVG", SVG_ELEMENT_FIX),
    ];
    const FIXES: [(&str, &str); 21] = [
        ("alternative text for every chart", CHART_ALT_FIX),
        (
            "unknown font family",
            "Use Helvetica, Times-Roman, Courier or Archivo, a family installed on the server, or one sent in the request's fonts. A list such as \"Brand, Archivo, sans-serif\" takes the first it has.",
        ),
        ("Unsupported font weight", "Use 100 to 900, or normal, bold, semibold."),
        (
            "invalid style value",
            "Style values are numbers (points) or strings of at most 160 characters, within ±100000.",
        ),
        ("maxLines", "Write the most lines the text shows as a whole number, such as 2."),
        ("SVG gradient", SVG_GRADIENT_FIX),
        ("SVG text", SVG_TEXT_FIX),
        (
            "fontFeatureSettings",
            "Write an object of OpenType tags and integer values, such as { \"tnum\": 1, \"liga\": 0 }.",
        ),
        (
            "holds at most 1000 floats",
            "Put groups of floats in views with display \"flow-root\", at most 1000 in each.",
        ),
        ("unknown page size", "Use LETTER, A4, LEGAL or A5."),
        ("the root node must be a document", "Wrap the pages in { \"type\": \"document\" }."),
        ("a document contains only pages", "Put the node inside a page."),
        ("pages belong directly to the document", "Move the page up to the document's children."),
        ("an image needs a src", "Give the image a base64 \"src\" and an empty \"children\"."),
        (
            "text contains only strings",
            "A text node holds strings and nested text. Close it before the view or image.",
        ),
        ("expected a boolean", "Use true or false, without quotes."),
        ("expected a string", "Use a string."),
        ("nesting is too deep", "Flatten the tree: at most 32 levels."),
        (
            "Image pixel budget exceeded",
            "Shrink the images, split the document, or raise PRESSJET_MAX_PIXELS for the CLI or server.",
        ),
        ("budget exceeded", BUDGET_FIX),
        ("needs at least one page", "Add a page node to the document's children."),
    ];

    // A node a chart was lowered to is the engine's: the fix is about the chart's data.
    if reason.ends_with(tree::IN_CHART) {
        return CHART_FIX;
    }

    let opening = OPENINGS.iter().find(|(opening, _)| reason.starts_with(opening));

    opening
        .or_else(|| FIXES.iter().find(|(needle, _)| reason.contains(needle)))
        .map_or(GUIDE_FIX, |(_, fix)| fix)
}

/// Turns a refusal such as `Invalid visual layout: reason at /pointer` into a finding.
fn refuse(report: &mut Report, refusal: &str) {
    let text = refusal.strip_prefix("Invalid visual layout: ").unwrap_or(refusal);
    let (reason, pointer) = match text.rfind(" at /") {
        Some(index) => (&text[..index], &text[index + 4..]),
        None => (text.strip_suffix(" at ").unwrap_or(text), ""),
    };
    let limit = reason.contains("budget exceeded");

    report.add(Finding {
        code: if limit { "limit_exceeded" } else { "invalid_document" },
        severity: Severity::Error,
        pointer,
        page: None,
        message: reason.to_owned(),
        fix: refusal_fix(reason).to_owned(),
        details: Vec::new(),
    });
}

#[derive(Clone, Copy)]
struct Rect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Rect {
    /// How far each side reaches past `outer`, in the order of [`SIDES`]; zero or less is inside.
    fn beyond(&self, outer: &Rect) -> [f32; 4] {
        let mut over = [0.0; 4];

        over[TOP] = outer.top - self.top;
        over[RIGHT] = self.right - outer.right;
        over[BOTTOM] = self.bottom - outer.bottom;
        over[LEFT] = outer.left - self.left;

        over
    }
}

fn opaque(node: &Node) -> bool {
    node.style.background.is_some_and(|color| color.alpha >= 1.)
        && node.style.opacity.unwrap_or(1.) >= 1.
        && node.frame.width > 0.
        && node.frame.height > 0.
}

/// The box of a node on its page, and for text the reach of its lines when they pass that box.
fn ink(node: &Node, x: f32, y: f32, page: Option<(f32, f32)>) -> Rect {
    let frame = &node.frame;
    let mut rect = Rect { left: x, top: y, right: x + frame.width, bottom: y + frame.height };

    if node.kind == Kind::Text {
        let origin_x = x + frame.padding[LEFT] + frame.border[LEFT];
        let origin_y = y + frame.padding[TOP] + frame.border[TOP];

        // Clip only line ink. The frame itself and vertical overflow are
        // still checked, even when the text is intentionally cut at a margin.
        let edge = node.line_clip(origin_x, page).map_or(f32::INFINITY, |(_, right)| right);
        for line in node.lines.iter() {
            rect.right = rect.right.max((origin_x + line.x + line.width).min(edge));
            if !node.clips_rows() {
                rect.bottom = rect.bottom.max(origin_y + line.y + line.height);
            }
        }
    }

    rect
}

fn kind_name(node: &Node) -> &'static str {
    node.kind.name()
}

/// The sides that pass an edge, as a phrase and as the details of a finding.
fn describe(over: [f32; 4], reported: [bool; 4]) -> (String, Value) {
    let mut phrases = Vec::new();
    let mut details = Map::new();

    for (side, name) in SIDES {
        if reported[side] {
            phrases.push(format!("{:.1} pt past the {name} edge", over[side]));
            details.insert(name.into(), points(over[side]));
        }
    }

    (phrases.join(" and "), Value::Object(details))
}

/// Characters that take no glyph: they shape or join their neighbours, or are not drawn.
fn invisible(character: char) -> bool {
    character.is_control()
        || character.is_whitespace()
        || matches!(
            character as u32,
            0x00AD | 0x200B..=0x200F | 0x2028..=0x202F | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF
        )
}

/// The blurred shadows the painter leaves out of a document: how many, and the `boxShadow` and
/// page of the first.
#[derive(Default)]
struct LeftOut {
    count: usize,
    first: Option<(String, usize)>,
}

type RowColumns = Vec<(u32, f32, f32)>;

struct Inspector<'a> {
    report: &'a mut Report,
    pointers: &'a tree::NodePaths,
    source: Option<&'a Value>,
    /// Text nodes already checked for glyphs: a paragraph split across pages is read once.
    read: HashSet<u32>,
    page: usize,
    sheet: Rect,
    print_edges: Option<(f32, f32)>,
    /// The transforms of the ancestors of the node being visited, composed.
    matrix: [f32; 6],
    /// Barcodes and everything else that puts ink on the page being visited, by node id.
    barcodes: Vec<(Rect, u32)>,
    marks: Vec<(Rect, u32)>,
    has_fills: bool,
    /// Set while visiting the rows of a table grid, and then the cells of one such row.
    in_grid: bool,
    grid_row_holds: bool,
    /// The scale a shrunk page draws its content at, taken by its page node.
    page_content: Option<[f32; 6]>,
    // Keep only adjacent pages' row geometries. A fragmented row must retain
    // its source cells in their original horizontal tracks.
    previous_rows: HashMap<u32, RowColumns>,
    current_rows: HashMap<u32, RowColumns>,
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn compose(m: [f32; 6], n: [f32; 6]) -> [f32; 6] {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

impl Rect {
    /// The box that holds this one once `matrix` moves it.
    fn mapped(&self, m: [f32; 6]) -> Rect {
        if m == IDENTITY {
            return *self;
        }

        let corners = [
            (self.left, self.top),
            (self.right, self.top),
            (self.right, self.bottom),
            (self.left, self.bottom),
        ]
        .map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));

        Rect {
            left: corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min),
            top: corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min),
            right: corners.iter().map(|c| c.0).fold(f32::NEG_INFINITY, f32::max),
            bottom: corners.iter().map(|c| c.1).fold(f32::NEG_INFINITY, f32::max),
        }
    }

    /// Whether the two boxes share more than a hairline.
    fn overlaps(&self, other: &Rect) -> bool {
        self.left.max(other.left) + TOLERANCE < self.right.min(other.right)
            && self.top.max(other.top) + TOLERANCE < self.bottom.min(other.bottom)
    }
}

impl Inspector<'_> {
    fn pointer(&self, node: &Node) -> String {
        self.pointers.pointer(node.id)
    }

    fn find(
        &mut self,
        code: &'static str,
        severity: Severity,
        node: &Node,
        message: String,
        fix: &str,
        details: Vec<(&'static str, Value)>,
    ) {
        let pointer = self.pointer(node);

        self.report.add(Finding {
            code,
            severity,
            pointer: &pointer,
            page: Some(self.page),
            message,
            fix: fix.to_owned(),
            details,
        });
    }

    /// Counts the shadows the painter leaves out on this page into `left_out`, and names the
    /// first of the document: a blurred shadow whose new mask would pass the document's mask
    /// budget even at its lowest resolution is not painted, and the document still renders.
    fn shadows_left_out(&mut self, page: &Node, budget: &mut ShadowBudget, left_out: &mut LeftOut) {
        let mut nodes = Vec::new();

        shadows_left_out(page, (0.0, 0.0), budget, &mut nodes);

        for (node, count) in nodes {
            left_out.count += count;
            if left_out.first.is_none() {
                let pointer = format!("{}/properties/style/boxShadow", self.pointer(node));

                left_out.first = Some((pointer, self.page));
            }
        }
    }

    /// Reports the shadows left out, once for the document, at the first of them.
    fn shadow_budget(&mut self, left_out: LeftOut) {
        let Some((pointer, page)) = left_out.first else { return };
        let past = format!("past {MAXIMUM_SHADOW_PIXELS} pixels");
        let message = match left_out.count {
            1 => format!(
                "a blurred shadow is left out: its mask would take the document's shadow masks {past} even at its lowest resolution"
            ),
            count => format!(
                "{count} blurred shadows are left out, the first here: their masks would take the document's shadow masks {past} even at their lowest resolution"
            ),
        };

        self.report.add(Finding {
            code: "shadow_budget",
            severity: Severity::Warning,
            pointer: &pointer,
            page: Some(page),
            message,
            fix: "Use fewer distinct shadow sizes or wider blurs, which need fewer mask pixels: every box of one size and shadow shares a mask.".to_owned(),
            details: vec![("count", json!(left_out.count))],
        });
    }

    /// Reports, once for the page, the roots of the block formatting contexts whose lines had
    /// not settled beside their floats when the page's layout passes reached their cap. Each is
    /// named by its JSON Pointer, or by its place from the page when it has none.
    fn unsettled_floats(&mut self, page: &Node) {
        fn collect(
            node: &Node,
            path: &mut Vec<usize>,
            pointers: &tree::NodePaths,
            roots: &mut Vec<String>,
        ) {
            if node.unsettled {
                let pointer = pointers.pointer(node.id);
                roots.push(if pointer.is_empty() {
                    path.iter().map(|index| format!("/children/{index}")).collect()
                } else {
                    pointer
                });
            }
            for (index, child) in node.children.iter().enumerate() {
                path.push(index);
                collect(child, path, pointers, roots);
                path.pop();
            }
        }

        let mut roots = Vec::new();
        collect(page, &mut Vec::new(), self.pointers, &mut roots);
        let Some(first) = roots.first().cloned() else { return };
        let page = self.page;

        self.report.add(Finding {
            code: "unsettled_floats",
            severity: Severity::Warning,
            pointer: &first,
            page: Some(page),
            message: format!(
                "the lines beside the floats of {} still moved after {} layout passes: {}",
                if roots.len() == 1 { "one box" } else { "these boxes" },
                super::engine::MAXIMUM_FLOAT_PASSES,
                roots.join(", ")
            ),
            fix: "Give the box beside the floats a fixed width, or move its floats before the text that wraps them, so its width no longer depends on its own height.".to_owned(),
            details: Vec::new(),
        });
    }

    fn glyphs(&mut self, node: &Node) {
        let Some(text) = node.text.as_ref() else { return };

        if !self.read.insert(node.id) {
            return;
        }

        let fonts = fonts();
        for run in &text.shaped().runs {
            if self.report.checked_faces.insert(run.face)
                && let Some((name, bytes)) = fonts.face(run.face).full_embedding()
            {
                self.report.diagnostics.push(json!({
                    "severity": "info", "code": "full_font_embedding",
                    "message": format!("{name} requires full embedding ({bytes} compressed bytes)"),
                    "face": name, "bytes": bytes, "page": self.page, "pointer": self.pointer(node),
                    "fix": "No change needed."
                }));
            }
        }
        let mut missing: Vec<char> = Vec::new();
        let mut missing_count = 0usize;

        for span in text.spans().iter() {
            for character in span.text.chars().filter(|character| !invisible(*character)) {
                if fonts.face_for(span.face, character).is_none() {
                    missing_count += 1;

                    if !missing.contains(&character) && missing.len() < LISTED_CHARACTERS {
                        missing.push(character);
                    }
                }
            }
        }

        if missing_count > 0 {
            let listed: Vec<String> =
                missing.iter().map(|character| format!("U+{:04X}", *character as u32)).collect();

            self.find(
                "missing_glyph",
                Severity::Error,
                node,
                format!(
                    "{missing_count} character(s) have no glyph in the embedded fonts and print as empty boxes: {}",
                    listed.join(" ")
                ),
                "Replace them with characters the fonts cover (Latin, Greek, Cyrillic, punctuation, currency, arrows, mathematical and technical symbols), or draw them as an image.",
                vec![("characters", json!(listed)), ("count", json!(missing_count))],
            );
        }

        let substituted = text.spans().iter().find_map(|span| {
            let face = fonts.face(span.face);
            let weight = (face.weight - span.requested_weight).abs() >= 100.0;

            (weight || span.slanted).then_some((span.requested_weight, face.weight, span.slanted))
        });

        if let Some((asked, drawn, slanted)) = substituted {
            let mut problems = Vec::new();

            if (asked - drawn).abs() >= 100.0 {
                problems.push(format!("weight {asked:.0} is drawn with the family's {drawn:.0}"));
            }

            if slanted {
                problems.push("italic is the upright face slanted".to_owned());
            }

            self.find(
                "font_substituted",
                Severity::Warning,
                node,
                format!("The font family lacks the face the text asks for: {}", problems.join(" and ")),
                "Use a weight and style the family has, or send the face with the request's fonts or install it on the server.",
                vec![("requestedWeight", json!(asked)), ("weight", json!(drawn)), ("slanted", json!(slanted))],
            );
        }
    }

    /// Lines set closer together than the text is tall print over one another.
    fn cramped_lines(&mut self, node: &Node) {
        let Some(text) = node.text.as_ref() else { return };
        let cramped = text
            .spans()
            .iter()
            .filter_map(|span| span.line_height.map(|height| (height, span.size)))
            .find(|(height, size)| *height < size * CRAMPED_LINES);

        if let Some((height, size)) = cramped.filter(|_| node.lines.len() > 1) {
            self.find(
                "cramped_lines",
                Severity::Error,
                node,
                format!("lines are {height:.1} pt apart but the text is {size:.1} pt tall, so they print over one another"),
                "Remove the lineHeight in points that this text sets or inherits, or give a multiple such as 1.3.",
                vec![("lineHeight", points(height)), ("fontSize", points(size))],
            );
        }
    }

    fn broken_words(&mut self, node: &Node) {
        let broken = node.lines.iter().filter(|line| line.broken_word).count();

        if broken == 0 {
            return;
        }

        let frame = &node.frame;
        let width = frame.width
            - frame.padding[LEFT]
            - frame.padding[RIGHT]
            - frame.border[LEFT]
            - frame.border[RIGHT];

        self.find(
            "word_broken",
            Severity::Warning,
            node,
            format!("{broken} line(s) end in the middle of a word because the text is only {width:.1} pt wide"),
            "Give the text more width (a larger width or flex on its column, fewer columns) or a smaller fontSize.",
            vec![("lines", json!(broken)), ("width", points(width))],
        );
    }

    /// Justified lines whose spaces stretch far beyond their width read as rivers of white.
    fn loose_lines(&mut self, node: &Node) {
        let Some(text) = node.text.as_ref() else { return };
        let shaped = text.shaped();
        let loose = node
            .lines
            .iter()
            .filter(|line| {
                // Only justified lines that do not end a paragraph have a stretch.
                if line.space_stretch <= 0.0 {
                    return false;
                }
                let (glyphs, _, range) = line.content(shaped);
                let spaces: Vec<f32> = glyphs[range]
                    .iter()
                    .filter(|glyph| glyph.whitespace && glyph.advance > 0.0)
                    .map(|glyph| glyph.advance)
                    .collect();
                let space = spaces.iter().sum::<f32>() / spaces.len().max(1) as f32;

                !spaces.is_empty() && line.space_stretch > LOOSE_SPACE * space
            })
            .count();

        if loose > 0 {
            self.find(
                "loose_line",
                Severity::Warning,
                node,
                format!(
                    "{loose} justified line(s) widen their spaces by more than {:.0}% of a space",
                    LOOSE_SPACE * 100.0
                ),
                "Set textWrap: \"pretty\" or hyphens: \"auto\".",
                vec![("lines", json!(loose))],
            );
        }
    }

    /// Text that asks for automatic hyphens but has no language breaks only at spaces.
    fn hyphens_without_language(&mut self, node: &Node) {
        let Some(text) = node.text.as_ref() else { return };
        let unknown = text
            .spans()
            .iter()
            .any(|span| span.hyphens == Hyphens::Auto && span.hyphenation.is_none());

        if unknown {
            self.find(
                "hyphens_without_language",
                Severity::Warning,
                node,
                "the text asks for hyphens: \"auto\" but has no language, so no word is hyphenated"
                    .to_owned(),
                "Set lang on the document, or on the text or a view that holds it.",
                Vec::new(),
            );
        }
    }

    fn resolution(&mut self, node: &Node) {
        let Some(picture) = node.picture.as_ref() else { return };
        let frame = &node.frame;
        let width = frame.width - frame.padding[LEFT] - frame.padding[RIGHT];
        let height = frame.height - frame.padding[TOP] - frame.padding[BOTTOM];

        if width <= 0.0 || height <= 0.0 || picture.width <= 0.0 || picture.height <= 0.0 {
            return;
        }

        // The smaller of the two scales is the least the picture can be enlarged in this box.
        let scale = (width / picture.width).min(height / picture.height);
        let dpi = 72.0 / scale;

        if dpi < MINIMUM_IMAGE_DPI {
            self.find(
                "low_resolution_image",
                Severity::Warning,
                node,
                format!("the image is drawn at {dpi:.0} pixels per inch and will look soft"),
                "Use an image with more pixels, or draw it smaller.",
                vec![("dpi", json!(dpi.round()))],
            );
        }
    }

    /// A code whose modules are smaller than a quarter of a millimetre prints too fine for most
    /// scanners and phone cameras.
    fn barcode_size(&mut self, node: &Node) {
        let Some(barcode) = node.barcode.as_ref() else { return };
        let frame = &node.frame;
        let width = frame.width - frame.padding[LEFT] - frame.padding[RIGHT];
        let height = frame.height - frame.padding[TOP] - frame.padding[BOTTOM];
        let (module, _, _, _) = barcode.symbol.fit(width.max(0.0), height.max(0.0));
        let millimetres = module * 25.4 / 72.0;

        if millimetres < MINIMUM_MODULE_MM {
            self.find(
                "barcode_too_small",
                Severity::Warning,
                node,
                format!("the barcode's modules are {millimetres:.2} mm wide; scanners need {MINIMUM_MODULE_MM} mm or more"),
                "Make the barcode larger, or put less in its value.",
                vec![("module", json!((millimetres * 100.0).round() / 100.0))],
            );
        }
    }

    fn table_row_columns(&mut self, row: &Node) {
        if row.role != Some(tree::Role::Row) || row.is_fixed() {
            return;
        }
        let columns: RowColumns = row
            .children
            .iter()
            .filter(|cell| matches!(cell.role, Some(tree::Role::Cell | tree::Role::HeaderCell)))
            .map(|cell| (cell.id, cell.frame.left, cell.frame.width))
            .collect();
        if columns.is_empty() {
            return;
        }
        let changed = self.previous_rows.get(&row.id).is_some_and(|previous| {
            previous.len() != columns.len()
                || previous.iter().zip(&columns).any(
                    |((id, left, width), (next_id, next_left, next_width))| {
                        id != next_id
                            || (left - next_left).abs() > TOLERANCE
                            || (width - next_width).abs() > TOLERANCE
                    },
                )
        });
        if changed {
            self.find(
                "table_column_shift",
                Severity::Error,
                row,
                "a table row changes its cell columns across a page break".to_owned(),
                "Do not use this output; the renderer changed the table's column positions during pagination.",
                Vec::new(),
            );
        }
        self.current_rows.insert(row.id, columns);
    }

    /// Checks one node at its place on the page, then its children. `inherited` marks the page
    /// edges an ancestor already passes, so one oversized box reports once and not per child.
    /// `whole` is set inside a block that may not be split across pages.
    fn visit(
        &mut self,
        node: &Node,
        origin: (f32, f32),
        parent: Option<(&Node, Rect)>,
        inherited: [bool; 4],
        whole: bool,
    ) {
        // The place an item of a torn grid row holds on the next page: nothing of it is there.
        if node.is_place_holder() {
            return;
        }
        let x = origin.0 + node.frame.left;
        let y = origin.1 + node.frame.top;
        let outer = self.matrix;

        if let Some(own) = node.style.transform_matrix(x, y, node.frame.width, node.frame.height) {
            self.matrix = compose(outer, own);
        }

        self.table_row_columns(node);
        self.has_fills |= opaque(node);
        let local_edges = self.print_edges.and_then(|edges| {
            Node::local_edges(edges, self.matrix[0], self.matrix[2], self.matrix[4])
        });
        let mut rect = ink(node, x, y, local_edges).mapped(self.matrix);
        // Outside list labels are clipped horizontally at paint time. Report
        // the visible box, while retaining the normal vertical overflow checks.
        if node.style.chromium_pagination
            && node.style.absolute
            && node.role == Some(tree::Role::Label)
        {
            rect.left = rect.left.max(self.sheet.left);
            rect.right = rect.right.min(self.sheet.right);
        }
        let pointer = self.source.filter(|_| node.kind != Kind::Page).and_then(|source| {
            let pointer = self.pointers.pointer(node.id);

            source.pointer(&pointer)?.get("type").map(|_| pointer)
        });

        if let Some(pointer) = pointer {
            if self.report.fragments.len() < MAXIMUM_SOURCE_FRAGMENTS {
                self.report.fragments.push(json!({
                    "pointer": pointer,
                    "page": self.page,
                    "kind": kind_name(node),
                    "x": points(rect.left),
                    "y": points(rect.top),
                    "width": points(rect.right - rect.left),
                    "height": points(rect.bottom - rect.top),
                }));
            } else {
                self.report.omitted_fragments += 1;
            }
        }
        let mut outside = inherited;
        let whole = whole || (node.kind != Kind::Page && !node.wrap);
        // A label, plot or data table a chart was lowered to: the engine placed it inside the
        // chart's box, so only the box passing the page is the request's to fix, at the chart.
        // The invisible data table, and everything in it, is never reported.
        let generated = self.pointers.generated(node.id);
        let chart = self.pointers.chart(node.id).is_some();
        let hidden = self.pointers.hidden(node.id);

        if node.kind != Kind::Page && !hidden {
            let over = rect.beyond(&self.sheet);
            let passes = over.map(|amount| amount > TOLERANCE);
            let reported: [bool; 4] = std::array::from_fn(|side| passes[side] && !inherited[side]);

            outside = std::array::from_fn(|side| passes[side] || inherited[side]);

            if reported.contains(&true) {
                let (phrase, details) = describe(over, reported);
                let fix = if chart {
                    "A chart is drawn at its style width and height and never splits: make it no larger than the page's content area."
                } else if whole && (reported[TOP] || reported[BOTTOM]) {
                    "It is part of a block taller than the page that cannot be split (wrap: false, a float, or an image). Remove wrap: false, or make the block shorter."
                } else if reported[LEFT] || reported[RIGHT] {
                    "Make it fit the width: remove the fixed width, or give the part that should shrink flex: 1 so its text can wrap."
                } else {
                    "Make it fit the height: remove the fixed height or the absolute position so it can flow onto the next page."
                };

                self.find(
                    "outside_page",
                    Severity::Error,
                    node,
                    format!("the {} reaches {phrase} of the page and is cut off", kind_name(node)),
                    fix,
                    vec![("overflow", details)],
                );
            } else if let Some((holder, holder_rect)) = parent.filter(|(holder, _)| {
                // Of the nodes a chart was lowered to, only its box is checked against the
                // chart's own view, which takes the width of the view that holds the chart.
                let chart_box = generated && self.pointers.chart(holder.id) == Some(holder.id);

                // The cells of a table grid's row are placed on the grid, and one that spans rows
                // reaches past the row that holds it by design.
                holder.kind == Kind::View
                    && !node.style.absolute
                    && (!generated || chart_box)
                    && !self.grid_row_holds
            }) {
                let over = rect.beyond(&holder_rect);
                let passes = over.map(|amount| amount > TOLERANCE);

                if passes.contains(&true) {
                    let (phrase, details) = describe(over, passes);
                    let (what, fix) = if chart {
                        (
                            "chart",
                            "A chart is drawn at its style width and height: set its width and height to fit the view that holds it.",
                        )
                    } else {
                        (
                            kind_name(node),
                            "A fixed size on a view neither clips nor shrinks its content. Remove the fixed size on the parent, or make this node smaller.",
                        )
                    };

                    self.find(
                        "overflows_parent",
                        Severity::Warning,
                        node,
                        format!(
                            "the {what} reaches {phrase} of the {} that holds it and may cover what follows",
                            kind_name(holder)
                        ),
                        fix,
                        vec![("overflow", details)],
                    );
                }
            }
        }

        match node.kind {
            Kind::Text if generated => self.glyphs(node),
            Kind::Text => {
                self.glyphs(node);
                self.broken_words(node);
                self.cramped_lines(node);
                self.loose_lines(node);
                self.hyphens_without_language(node);

                let frame = &node.frame;
                let (left, top) = (
                    x + frame.padding[LEFT] + frame.border[LEFT],
                    y + frame.padding[TOP] + frame.border[TOP],
                );

                let (start, end) =
                    node.line_clip(left, local_edges).unwrap_or((f32::NEG_INFINITY, f32::INFINITY));
                for line in node.lines.iter().filter(|line| line.width > 0.0) {
                    let line_box = Rect {
                        left: (left + line.x).max(start),
                        top: top + line.y,
                        right: (left + line.x + line.width).min(end),
                        bottom: top + line.y + line.height,
                    };

                    if line_box.right > line_box.left {
                        self.marks.push((line_box.mapped(self.matrix), node.id));
                    }
                }
            }
            Kind::Image => {
                self.resolution(node);
                self.marks.push((rect, node.id));
            }
            Kind::Barcode => {
                self.barcode_size(node);
                self.barcodes.push((rect, node.id));
            }
            Kind::Page | Kind::View => {}
        }

        let frame = &node.frame;
        let own = Rect { left: x, top: y, right: x + frame.width, bottom: y + frame.height }
            .mapped(self.matrix);

        // A shrunk page's content is checked where it is drawn; its margin boxes keep their size.
        let base = self.matrix;
        let content = if node.kind == Kind::Page { self.page_content.take() } else { None };
        let saved = (self.in_grid, self.grid_row_holds);
        self.grid_row_holds = self.in_grid;
        self.in_grid = node.table_grid.is_some();
        for child in &node.children {
            self.matrix = match content {
                Some(content) if !child.page_margin => compose(base, content),
                _ => base,
            };
            self.visit(child, (x, y), Some((node, own)), outside, whole);
        }
        (self.in_grid, self.grid_row_holds) = saved;

        self.matrix = outer;
    }

    // Walk the display order backwards. Only resolve glyph outlines for
    // lines intersecting a later opaque fill. Text is never clipped to a cell.
    fn visibility(
        &mut self,
        node: &Node,
        origin: (f32, f32),
        content: Option<[f32; 6]>,
        mut table: Option<&mut Vec<Rect>>,
        mut hoisted: Option<&mut Vec<Rect>>,
        fills: &mut Vec<Rect>,
    ) {
        if node.is_place_holder() || self.pointers.hidden(node.id) {
            return;
        }
        let x = origin.0 + node.frame.left;
        let y = origin.1 + node.frame.top;
        let saved = self.matrix;
        if let Some(m) = node.style.transform_matrix(x, y, node.frame.width, node.frame.height) {
            self.matrix = compose(saved, m);
        }
        let base = self.matrix;
        let mut children: Vec<_> = node.children.iter().collect();
        children.sort_by_key(|child| super::paint::paint_key(child));
        let mut backgrounds = Vec::new();
        let mut under_floats = Vec::new();
        let carried = hoisted.is_some() || node.holds_float;
        for child in children.into_iter().rev() {
            // paint_node hoists in-flow decorations above negative z-index
            // children but below floats. Only the BFC root drains this layer.
            if !under_floats.is_empty() && super::paint::paint_key(child).0 == 0 {
                fills.append(&mut under_floats);
            }
            self.matrix = match content {
                Some(m) if !child.page_margin => compose(base, m),
                _ => base,
            };
            let parts = if super::paint::table_part(node, child) {
                Some(table.as_deref_mut().unwrap_or(&mut backgrounds))
            } else {
                None
            };
            let flow = if carried && super::float::takes_part(child, node.style.display) {
                Some(hoisted.as_deref_mut().unwrap_or(&mut under_floats))
            } else {
                None
            };
            self.visibility(child, (x, y), None, parts, flow, fills);
        }
        fills.extend(under_floats);
        fills.extend(backgrounds);
        self.matrix = base;
        if !fills.is_empty() && node.kind == Kind::Text && !node.lines.is_empty() {
            let left = x + node.frame.padding[LEFT] + node.frame.border[LEFT];
            let top = y + node.frame.padding[TOP] + node.frame.border[TOP];
            let shaped = node.text.as_ref().unwrap().shaped();
            let mut covered = 0;
            let (start_edge, end_edge) = node
                .line_clip(
                    left,
                    self.print_edges
                        .and_then(|edges| Node::local_edges(edges, base[0], base[2], base[4])),
                )
                .unwrap_or((f32::NEG_INFINITY, f32::INFINITY));
            for line in node.lines.iter() {
                let mut pen = left + line.x;
                let rect = Rect {
                    left: pen.max(start_edge),
                    top: top + line.y,
                    right: (pen + line.width).min(end_edge),
                    bottom: top + line.y + line.height,
                }
                .mapped(base);
                if !fills.iter().any(|f| rect.overlaps(f)) {
                    continue;
                }
                let (glyphs, runs, range) = line.content(shaped);
                let order = shaped.reorder_runs(glyphs, runs, &range);
                let start = runs.partition_point(|r| r.glyphs.end <= range.start);
                let end = runs.partition_point(|r| r.glyphs.start < range.end);
                for slot in start..end {
                    let run = &runs[order.as_ref().map_or(slot, |order| order[slot - start])];
                    let span = &line.spans(shaped)[run.span];
                    let face = fonts().face(run.face);
                    let slice =
                        &glyphs[run.glyphs.start.max(range.start)..run.glyphs.end.min(range.end)];
                    for i in 0..slice.len() {
                        let g = &slice[if run.level.is_rtl() { slice.len() - 1 - i } else { i }];
                        if g.discretionary && !line.hyphen {
                            continue;
                        }
                        if !span.hidden
                            && !g.whitespace
                            && !g.control
                            && let Some([l, t, r, b]) = face.ink_bounds(g.id, span.size)
                        {
                            let gx = pen + g.x_offset;
                            let gy = top + line.y + line.ascent
                                - span.baseline_offset(&face, line)
                                - g.y_offset;
                            let ink =
                                Rect { left: gx + l, top: gy + t, right: gx + r, bottom: gy + b }
                                    .mapped(base);
                            if r > l
                                && gx + r > start_edge
                                && gx + l < end_edge
                                && b > t
                                && fills.iter().any(|f| ink.beyond(f).iter().all(|&v| v <= 0.))
                            {
                                covered += 1;
                            }
                        }
                        pen += g.advance_at(pen - (left + line.x))
                            + if g.whitespace { line.space_stretch } else { 0. };
                    }
                }
            }
            if covered > 0 {
                self.find(
                    "covered_glyph",
                    Severity::Error,
                    node,
                    format!("{covered} glyph(s) hidden by a later opaque background"),
                    "Move the covering box or place its background below the text.",
                    vec![("glyphs", json!(covered))],
                );
            }
        }
        if opaque(node) && base[1] == 0. && base[2] == 0. {
            table.or(hoisted).unwrap_or(fills).push(
                Rect {
                    left: x,
                    top: y,
                    right: x + node.frame.width,
                    bottom: y + node.frame.height,
                }
                .mapped(base),
            );
        }
        self.matrix = saved;
    }

    /// A barcode that text or an image covers cannot be scanned, and what covers it cannot be
    /// read: reported once per barcode, on the page being visited.
    fn covered_barcodes(&mut self) {
        let barcodes = std::mem::take(&mut self.barcodes);
        let marks = std::mem::take(&mut self.marks);

        for (code, id) in barcodes {
            if marks.iter().any(|(mark, other)| *other != id && mark.overlaps(&code)) {
                let pointer = self.pointers.pointer(id);

                self.report.add(Finding {
                    code: "barcode_covered",
                    severity: Severity::Warning,
                    pointer: &pointer,
                    page: Some(self.page),
                    message: "text or an image is drawn over the barcode, which then cannot be scanned".into(),
                    fix: "Move the barcode or what covers it; a verification code can take another position.".into(),
                    details: Vec::new(),
                });
            }
        }
    }
}

/// Whether a child takes part in the flow of its column: not repeated and not placed by hand.
fn in_flow(node: &&Node) -> bool {
    !node.is_fixed() && !node.style.absolute
}

/// The text a page's flow ends with, when the path to it runs down columns only.
fn closing_text(node: &Node) -> Option<&Node> {
    match node.kind {
        Kind::Text => Some(node),
        Kind::Image | Kind::Barcode => None,
        Kind::Page | Kind::View => {
            // A row's or a grid's last child in flow need not end it at the bottom.
            if node.style.is_row() || node.style.display == Display::Grid {
                return None;
            }

            closing_text(node.children.iter().rev().find(in_flow)?)
        }
    }
}

/// The text a page's flow begins with.
fn opening_text(node: &Node) -> Option<&Node> {
    match node.kind {
        Kind::Text => Some(node),
        Kind::Image | Kind::Barcode => None,
        Kind::Page | Kind::View => opening_text(node.children.iter().find(in_flow)?),
    }
}

/// The size and weight a text node starts with.
fn appearance(node: &Node) -> Option<(f32, f32)> {
    let spans = node.text.as_ref()?.spans();
    let span = spans.first()?;

    Some((span.size, fonts().weight(span.face)))
}

/// Whether `last`, closing one page, reads as the heading of `next`, which opens the following.
fn is_stranded_heading(last: &Node, next: &Node) -> bool {
    if last.lines_kept || last.lines.is_empty() || last.lines.len() > 2 {
        return false;
    }

    let (Some((size, weight)), Some((next_size, next_weight))) =
        (appearance(last), appearance(next))
    else {
        return false;
    };

    size >= next_size + 1.0 || (size >= next_size && weight >= 600.0 && next_weight < 600.0)
}

/// How much of the page's content area its flowing content uses, from 0 to 1.
fn filled(page: &Node, height: f32) -> f32 {
    let top = page.frame.padding[TOP];
    let area = height - top - page.frame.padding[BOTTOM];
    let bottom = page
        .children
        .iter()
        .filter(in_flow)
        .map(|child| child.frame.top + child.frame.height)
        .fold(top, f32::max);

    if area <= 0.0 {
        return 1.0;
    }

    ((bottom - top) / area).clamp(0.0, 1.0)
}

/// Measures the laid-out pages and returns the summary of each. Pages are searched for shadows
/// left out only when the document has a blurred shadow.
fn inspect(
    laid: &Laid,
    pointers: &tree::NodePaths,
    source: Option<&Value>,
    blurred_shadows: bool,
    report: &mut Report,
) -> Vec<Value> {
    let mut inspector = Inspector {
        report,
        pointers,
        source,
        read: HashSet::new(),
        page: 0,
        print_edges: None,
        sheet: Rect { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 },
        matrix: IDENTITY,
        barcodes: Vec::new(),
        marks: Vec::new(),
        has_fills: false,
        in_grid: false,
        grid_row_holds: false,
        page_content: None,
        previous_rows: HashMap::new(),
        current_rows: HashMap::new(),
    };
    let mut summaries = Vec::new();
    // The shadow masks of the pages so far, as the painter counts them, and the shadows it leaves
    // out.
    let mut shadows = ShadowBudget::default();
    let mut left_out = LeftOut::default();

    for (index, page) in laid.pages.iter().enumerate() {
        let number = index + 1;
        let used = filled(&page.node, page.height);
        let source = laid.sources[index];
        let continues = laid.sources.get(index + 1) == Some(&source);
        let continued = index > 0 && laid.sources[index - 1] == source;

        inspector.page = number;
        inspector.sheet = Rect { left: 0.0, top: 0.0, right: page.width, bottom: page.height };
        inspector.page_content = page.content_matrix();
        inspector.print_edges = page.cuts.then(|| page.print_edges());
        inspector.visit(&page.node, (0.0, 0.0), None, [false; 4], false);
        std::mem::swap(&mut inspector.previous_rows, &mut inspector.current_rows);
        inspector.current_rows.clear();
        if inspector.has_fills {
            let mut fills = Vec::new();
            inspector.visibility(
                &page.node,
                (0., 0.),
                page.content_matrix(),
                None,
                None,
                &mut fills,
            );
            inspector.has_fills = false;
        }
        inspector.covered_barcodes();
        inspector.unsettled_floats(&page.node);
        if blurred_shadows {
            inspector.shadows_left_out(&page.node, &mut shadows, &mut left_out);
        }

        if continued && !continues && used < SPARSE_PAGE {
            inspector.find(
                "sparse_last_page",
                Severity::Warning,
                &page.node,
                format!("the last page uses {:.0}% of its height", used * 100.0),
                "Tighten spacing or font size a little so the content ends on the page before, or move a whole block onto this page with break: true.",
                vec![("filled", json!((f64::from(used) * 100.0).round() / 100.0))],
            );
        }

        if continues {
            let heading = closing_text(&page.node);
            let body = opening_text(&laid.pages[index + 1].node);

            if let (Some(heading), Some(body)) = (heading, body)
                && is_stranded_heading(heading, body)
            {
                inspector.find(
                    "stranded_heading",
                    Severity::Warning,
                    heading,
                    "a heading is the last thing on the page and what it introduces starts on the next".to_owned(),
                    "Set keepWithNext: true on the heading, so it moves to the next page with the first lines of what it introduces.",
                    Vec::new(),
                );
            }
        }

        summaries.push(json!({
            "number": number,
            "width": points(page.width),
            "height": points(page.height),
            "filled": (f64::from(used) * 100.0).round() / 100.0,
        }));
    }
    inspector.shadow_budget(left_out);

    summaries
}

/// Reports what is wrong with the layout tree of a request, as JSON. A document that cannot be
/// rendered is a report with errors, not a failure.
pub fn check(layout: Option<&Value>, fonts: Option<&Value>, limits: &Limits) -> Vec<u8> {
    check_layout(layout, fonts, limits).to_string().into_bytes()
}

/// Check an in-memory layout and return its report for local callers.
pub fn check_layout(layout: Option<&Value>, fonts: Option<&Value>, limits: &Limits) -> Value {
    check_print_layout(layout, fonts, limits, &super::PrintSettings::default())
}

pub fn check_print_layout(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
    settings: &super::PrintSettings,
) -> Value {
    check_print_layout_with_images(layout, fonts, limits, settings, None)
}

/// Check native layout using the same binary image attachments as rendering.
pub fn check_print_layout_with_images(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
    settings: &super::PrintSettings,
    assets: Option<&crate::ImageAssets>,
) -> Value {
    check_then(layout, fonts, limits, false, settings, assets, |_, _| ()).0
}

pub(crate) fn checked_pdf(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
    trace: bool,
) -> Result<(Value, Option<Vec<u8>>), String> {
    let (report, pdf) = check_then(
        layout,
        fonts,
        limits,
        trace,
        &super::PrintSettings::default(),
        None,
        |document, laid| super::paint_document(document, laid, limits),
    );
    Ok((report, pdf.transpose()?))
}

/// Places the signature boxes against the same laid-out pages that become the PDF.
pub(crate) fn checked_signing_pdf(
    layout: &Value,
    limits: &Limits,
) -> Result<(Value, Option<Vec<u8>>), String> {
    let (mut report, rendered) = check_then(
        Some(layout),
        None,
        limits,
        false,
        &super::PrintSettings::default(),
        None,
        |document, laid| {
            if document.has_fields {
                return Err("Signing templates must use static PDF content".into());
            }
            let fields = super::signing_boxes(&laid.pages)?;
            let pdf = super::paint_document(document, laid, limits)?;
            Ok::<_, String>((fields, pdf))
        },
    );
    let pdf = rendered.transpose()?.map(|(fields, pdf)| {
        report["fields"] = json!(fields);
        pdf
    });
    Ok((report, pdf))
}

fn check_then<T>(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
    trace: bool,
    settings: &super::PrintSettings,
    assets: Option<&crate::ImageAssets>,
    when_valid: impl FnOnce(tree::Document, &Laid) -> T,
) -> (Value, Option<T>) {
    crate::fonts::with_request_fonts(fonts, || {
        Ok(check_with_fonts(layout, limits, trace, settings, assets, when_valid))
    }).unwrap_or_else(|reason| {
        let mut report = Report::default();

        report.refuse("/fonts", reason, "Send each font as { family, weight, style, src } with src a TrueType or OpenType file in base64.");

        (report.finish(Vec::new()), None)
    })
}

/// Reports what is wrong with the request's layout before it is laid out.
fn lint(root: &Value, report: &mut Report) {
    let conformance = root.pointer("/properties/conformance");
    let accessible = ["pdf-ua-2", "pdf-ua-1"].into_iter().find(|profile| {
        conformance.is_some_and(|value| {
            value.as_str() == Some(profile)
                || value
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name.as_str() == Some(profile)))
        })
    });

    Lint { report, path: Vec::new(), accessible }.node(root, None, 0);
}

/// Inspect the same pages that will be painted, including binary attachments.
pub(super) fn has_errors(laid: &Laid, pointers: &tree::NodePaths) -> bool {
    let mut report = Report::default();
    inspect(laid, pointers, None, false, &mut report);
    report.errors != 0
}

/// The findings [`check`] reports, for a layout already laid out as `laid`: those of the request
/// itself, then those of the pages, and how many more its cap left out (its `dropped`). `layout`
/// is the stamped layout the pages were built from.
pub(crate) fn diagnostics(
    layout: Option<&Value>,
    laid: &Laid,
    pointers: &tree::NodePaths,
    blurred_shadows: bool,
) -> (Vec<Value>, usize) {
    let mut report = Report::default();

    if let Some(root) = layout {
        lint(root, &mut report);
    }
    inspect(laid, pointers, None, blurred_shadows, &mut report);

    (report.diagnostics, report.dropped)
}

fn check_with_fonts<T>(
    layout: Option<&Value>,
    limits: &Limits,
    trace: bool,
    settings: &super::PrintSettings,
    assets: Option<&crate::ImageAssets>,
    when_valid: impl FnOnce(tree::Document, &Laid) -> T,
) -> (Value, Option<T>) {
    let mut report = Report::default();
    let source = trace.then_some(layout).flatten();
    let stamped = crate::verification::stamp(layout);
    let layout = stamped.as_ref().or(layout);

    let Some(root) = layout else {
        report.refuse("", "the request has no layout", "Send the document as \"layout\".");

        return (report.finish(Vec::new()), None);
    };

    lint(root, &mut report);

    if report.errors > 0 {
        return (report.finish(Vec::new()), None);
    }

    let laid = crate::inspect::span(crate::inspect::Phase::Build, || {
        tree::build_with(layout.map(std::borrow::Cow::Borrowed), limits, true, assets)
    })
    .and_then(|(mut document, pointers)| {
        let laid =
            super::paged::print_pages(std::mem::take(&mut document.pages), limits, settings)?;
        Ok((document, laid, pointers))
    });

    match laid {
        Ok((document, laid, pointers)) => {
            let pages = inspect(&laid, &pointers, source, document.blurred_shadows, &mut report);

            report.anchors = super::anchors(&laid.pages)
                .into_iter()
                .map(|anchor| {
                    json!({
                        "id": anchor.name.as_ref(),
                        "page": anchor.page + 1,
                        "x": points(anchor.left),
                        "y": points(anchor.top),
                        "width": points(anchor.width),
                        "height": points(anchor.height),
                    })
                })
                .collect();

            let result = (report.errors == 0).then(|| when_valid(document, &laid));
            (report.finish(pages), result)
        }
        Err(refusal) => {
            refuse(&mut report, &refusal);

            (report.finish(Vec::new()), None)
        }
    }
}

/// The text of each page as a reader of the PDF finds it: lines from top to bottom, and the
/// pieces of one line (the cells of a table row) joined left to right. The command line prints
/// it so an agent can check a document without extracting the text from the PDF again.
pub fn page_lines(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
) -> Result<Vec<Vec<String>>, String> {
    crate::fonts::with_request_fonts(fonts, || {
        let (document, _) = tree::build_with_pointers(layout, limits)?;
        let laid = lay_out(document.pages, limits)?;

        Ok(laid
            .pages
            .iter()
            .map(|page| {
                let mut pieces = Vec::new();

                collect_lines(&page.node, (0.0, 0.0), &mut pieces);

                join_rows(pieces)
            })
            .collect())
    })
}

/// A line of text on a page: its top, its left edge and its words.
struct Piece {
    top: f32,
    left: f32,
    text: String,
}

fn collect_lines(node: &Node, origin: (f32, f32), pieces: &mut Vec<Piece>) {
    let x = origin.0 + node.frame.left;
    let y = origin.1 + node.frame.top;

    if let Some(text) = node.text.as_ref() {
        let shaped = text.shaped();
        let inner_x = x + node.frame.padding[LEFT] + node.frame.border[LEFT];
        let inner_y = y + node.frame.padding[TOP] + node.frame.border[TOP];

        for line in node.lines.iter() {
            let glyphs = &shaped.glyphs[line.glyphs.clone()];
            let words: String = match (glyphs.first(), glyphs.last()) {
                (Some(first), Some(last)) => shaped.text[first.start as usize..last.end as usize]
                    .chars()
                    .map(|character| if character.is_control() { ' ' } else { character })
                    .collect(),
                // A line cut back to its ellipsis alone.
                _ => String::new(),
            };
            let mut words = words.split_whitespace().collect::<Vec<_>>().join(" ");

            // What a reader sees at the end of text cut short.
            if let Some(ellipsis) = line.ellipsis_text() {
                words.push_str(ellipsis);
            }

            if !words.is_empty() {
                pieces.push(Piece { top: inner_y + line.y, left: inner_x + line.x, text: words });
            }
        }
    }

    for child in &node.children {
        collect_lines(child, (x, y), pieces);
    }
}

/// Orders the pieces as they are read and joins those that share a line.
fn join_rows(mut pieces: Vec<Piece>) -> Vec<String> {
    const SAME_LINE: f32 = 2.0;

    pieces.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));

    let mut rows: Vec<(f32, Vec<Piece>)> = Vec::new();

    for piece in pieces {
        match rows.last_mut() {
            Some((top, row)) if (piece.top - *top).abs() <= SAME_LINE => row.push(piece),
            _ => rows.push((piece.top, vec![piece])),
        }
    }

    rows.into_iter()
        .map(|(_, mut row)| {
            row.sort_by(|a, b| a.left.total_cmp(&b.left));
            row.into_iter().map(|piece| piece.text).collect::<Vec<_>>().join(" | ")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::check;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 20,
        maximum_pixels: 2_000_000,
        maximum_nodes: 2_000,
        maximum_response_bytes: 1 << 24,
    };

    fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": kind, "properties": properties, "children": children })
    }

    fn text(style: Value, content: &str) -> Value {
        node("text", json!({ "style": style }), vec![json!(content)])
    }

    fn document(children: Vec<Value>) -> Value {
        let page = node(
            "page",
            json!({ "size": "LETTER", "style": { "padding": 36, "fontSize": 10 } }),
            children,
        );

        node("document", json!({}), vec![page])
    }

    fn report(layout: &Value) -> Value {
        serde_json::from_slice(&check(Some(layout), None, &LIMITS)).expect("a JSON report")
    }

    #[test]
    fn a_fragmented_table_column_shift_is_an_error() {
        use super::{Kind, Node, Report, inspect, lay_out, tree};
        fn body_row(node: &mut Node) -> Option<&mut Node> {
            if node.role == Some(tree::Role::Row) && !node.is_fixed() {
                return Some(node);
            }
            node.children.iter_mut().find_map(body_row)
        }
        let content = (0..30).map(|n| format!("<div>Line {n}</div>")).collect::<String>();
        let html = format!(
            "<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
             body{{margin:0;font:10pt/20pt sans-serif}}table{{width:100%;table-layout:fixed}}
             </style><table><tr><td>Name</td><td>{content}</td></tr></table>"
        );
        let request = json!({"version":1,"html":html});
        let compiled =
            pressjet_html::compile(request.as_object().unwrap(), &crate::font_families()).unwrap();
        crate::fonts::with_request_fonts(None, || {
            let (document, pointers) =
                tree::build_with_pointers(Some(&compiled.body["layout"]), &LIMITS)?;
            let mut laid = lay_out(document.pages, &LIMITS)?;
            assert!(laid.pages.len() > 1);
            let mut clean = Report::default();
            inspect(&laid, &pointers, None, false, &mut clean);
            assert!(!clean.diagnostics.iter().any(|d| d["code"] == "table_column_shift"));
            let row = body_row(&mut laid.pages[1].node).expect("continued row");
            let cell = &mut row.children[1];
            assert_eq!(cell.kind, Kind::View);
            cell.frame.left += 20.0;
            let mut broken = Report::default();
            inspect(&laid, &pointers, None, false, &mut broken);
            assert!(
                broken
                    .diagnostics
                    .iter()
                    .any(|d| d["code"] == "table_column_shift" && d["severity"] == "error")
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn page_lines_read_top_to_bottom_and_join_a_row() {
        let row = node(
            "view",
            json!({ "style": { "flexDirection": "row" } }),
            vec![text(json!({ "width": 100 }), "SKU"), text(json!({ "flex": 1 }), "Description")],
        );
        let layout = document(vec![text(json!({}), "Invoice"), row]);
        let pages = super::page_lines(Some(&layout), None, &LIMITS).expect("the page lines");

        assert_eq!(pages, vec![vec!["Invoice".to_owned(), "SKU | Description".to_owned()]]);
    }

    #[test]
    fn a_header_hidden_on_the_first_page_repeats_from_the_second() {
        let header = node(
            "text",
            json!({ "fixed": true, "hideOnFirstPage": true,
                    "style": { "position": "absolute", "top": 10, "left": 36 } }),
            vec![json!("Quarterly report")],
        );
        let mut children = vec![header];

        children.extend((0..200).map(|line| text(json!({}), &format!("Line {line}"))));

        let layout = document(children);
        let pages = super::page_lines(Some(&layout), None, &LIMITS).expect("the page lines");
        let headed = |page: &Vec<String>| page.iter().any(|line| line == "Quarterly report");

        assert!(pages.len() >= 3, "{} pages", pages.len());
        assert!(!headed(&pages[0]));
        assert!(pages[1..].iter().all(headed));
        assert_eq!(report(&layout)["ok"], json!(true));
    }

    #[test]
    fn a_table_repeats_its_header_and_reports_a_short_row() {
        let rows: Vec<Value> = (0..150).map(|row| json!([format!("A-{row}"), row])).collect();
        let table = node(
            "table",
            json!({ "columns": [{ "header": "SKU", "width": 80 }, { "header": "Qty", "align": "right" }],
                    "rows": rows }),
            vec![],
        );
        let layout = document(vec![table]);
        let pages = super::page_lines(Some(&layout), None, &LIMITS).expect("the page lines");

        assert!(pages.len() >= 2, "{} pages", pages.len());
        assert!(pages.iter().all(|page| page[0] == "SKU | Qty"), "{pages:?}");
        assert!(codes(&report(&layout)).is_empty());

        let short = document(vec![node(
            "table",
            json!({ "columns": ["A", "B"], "rows": [["1"]] }),
            vec![],
        )]);

        assert_eq!(
            findings(&report(&short)),
            [(
                "invalid_document".to_owned(),
                "/children/0/children/0/properties/rows/0".to_owned()
            )]
        );
    }

    #[test]
    fn a_chart_is_checked_as_the_figure_it_becomes() {
        let chart = |properties: Value| document(vec![node("chart", properties, vec![])]);
        let sound = chart(json!({ "kind": "bar", "alt": "Revenue", "categories": ["Jan", "Feb"],
            "series": [{ "name": "Revenue", "values": [120, 87] }], "dataTable": true }));

        assert!(codes(&report(&sound)).is_empty(), "{}", report(&sound));

        let wrong = chart(json!({ "kind": "bar", "series": [{ "values": [1, "2"] }] }));

        assert_eq!(
            findings(&report(&wrong)),
            [(
                "invalid_document".to_owned(),
                "/children/0/children/0/properties/series/0/values/1".to_owned()
            )]
        );

        // Under PDF/UA, a chart without alt is the missing alternative text, at its alt.
        let mut unnamed = chart(json!({ "kind": "pie", "categories": ["A", "B"],
            "series": [{ "values": [1, 2] }] }));

        unnamed["properties"] =
            json!({ "title": "Charts", "lang": "en", "conformance": "pdf-ua-1" });
        assert!(
            findings(&report(&unnamed)).contains(&(
                "invalid_document".to_owned(),
                "/children/0/children/0/properties/alt".to_owned()
            )),
            "{}",
            report(&unnamed)
        );
    }

    #[test]
    fn findings_in_a_chart_name_the_chart_and_skip_the_engines_own_labels() {
        let chart = |properties: Value| node("chart", properties, vec![]);
        let months: Vec<String> = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]
        .map(str::to_owned)
        .to_vec();
        let values: Vec<f64> = (0..12).map(|month| f64::from(month * 7 + 40)).collect();
        let mut accessible = document(vec![
            node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Revenue")]),
            chart(json!({ "kind": "bar", "alt": "Revenue by month", "categories": months,
                "series": [{ "name": "Revenue", "values": values }], "dataTable": true })),
        ]);

        accessible["properties"] =
            json!({ "title": "Charts", "lang": "en", "conformance": "pdf-ua-1" });
        assert!(codes(&report(&accessible)).is_empty(), "{}", report(&accessible));

        // A year of days in five series: the generated labels raise nothing.
        let days: Vec<String> = (1..=366).map(|day| format!("Day {day}")).collect();
        let series: Vec<Value> = (0..5)
            .map(|index| json!({ "name": format!("Series {index}"),
                "values": (0..366).map(|day| f64::from((day * (index + 3)) % 41)).collect::<Vec<f64>>() }))
            .collect();
        let crowded =
            document(vec![chart(json!({ "kind": "bar", "alt": "Days", "categories": days,
            "series": series, "valueLabels": true }))]);

        assert!(codes(&report(&crowded)).is_empty(), "{}", report(&crowded));

        // Plots share the document's SVG budget; the chart that passes it is named, with advice
        // about charts.
        // Each chart its own data, so no plot is shared.
        let scatters: Vec<Value> = (0..6)
            .map(|chart_index| {
                let points: Vec<Value> = (0..2_000)
                    .map(|index| json!([f64::from(index), f64::from((index + chart_index) % 97)]))
                    .collect();

                chart(json!({ "kind": "scatter", "alt": "Spread", "style": { "height": 100 },
                    "points": [{ "name": "p", "values": points }] }))
            })
            .collect();
        let budget = report(&document(scatters));
        let diagnostics = budget["diagnostics"].as_array().expect("diagnostics");

        assert_eq!(diagnostics.len(), 1, "{budget}");
        assert_eq!(diagnostics[0]["code"], "limit_exceeded");
        assert_eq!(diagnostics[0]["pointer"], "/children/0/children/4");
        assert!(
            diagnostics[0]["fix"].as_str().is_some_and(|fix| fix.contains("chart")),
            "{budget}"
        );

        // A chart larger than the page is named, with advice about its size.
        let huge = report(&document(vec![chart(json!({ "kind": "line", "alt": "Big",
            "series": [{ "values": [1, 2, 3] }], "style": { "width": 1440, "height": 1440 } }))]));
        let outside: Vec<&Value> = huge["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|finding| finding["code"] == "outside_page")
            .collect();

        assert_eq!(outside.len(), 1, "{huge}");
        assert_eq!(outside[0]["pointer"], "/children/0/children/0");
        assert!(outside[0]["fix"].as_str().is_some_and(|fix| fix.starts_with("A chart")), "{huge}");
    }

    #[test]
    fn a_chart_wider_than_its_view_is_reported_at_the_chart() {
        let chart = node(
            "chart",
            json!({ "kind": "bar", "alt": "Revenue", "categories": ["A", "B"],
            "series": [{ "values": [3, 5] }], "style": { "width": 360, "height": 150 } }),
            vec![],
        );
        let narrow =
            document(vec![node("view", json!({ "style": { "width": 200 } }), vec![chart.clone()])]);
        let narrowed = report(&narrow);
        let overflow: Vec<&Value> = narrowed["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|finding| finding["code"] == "overflows_parent")
            .collect();

        assert_eq!(overflow.len(), 1, "{narrowed}");
        assert_eq!(overflow[0]["pointer"], "/children/0/children/0/children/0");
        assert!(
            overflow[0]["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("the chart reaches"))
        );
        assert!(
            overflow[0]["fix"].as_str().is_some_and(|fix| fix.starts_with("A chart is drawn")),
            "{narrowed}"
        );
        assert_eq!(overflow[0]["overflow"], json!({ "right": 160.0 }), "{narrowed}");

        // In a view wide enough, nothing is reported.
        let wide = document(vec![node("view", json!({ "style": { "width": 400 } }), vec![chart])]);

        assert!(codes(&report(&wide)).is_empty(), "{}", report(&wide));
    }

    /// The `(code, pointer)` of every diagnostic, in order.
    fn findings(report: &Value) -> Vec<(String, String)> {
        report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .map(|entry| {
                let field = |name: &str| entry[name].as_str().expect(name).to_owned();

                (field("code"), field("pointer"))
            })
            .collect()
    }

    fn codes(report: &Value) -> Vec<String> {
        findings(report).into_iter().map(|(code, _)| code).collect()
    }

    #[test]
    fn a_sound_document_reports_its_pages_and_nothing_else() {
        let report = report(&document(vec![text(json!({}), "Readable envío 123 € ✓ ⌀ → Ω")]));

        assert_eq!(report["ok"], json!(true));
        assert_eq!(report["pageCount"], json!(1));
        assert_eq!(report["pages"][0]["width"], json!(612.0));
        assert_eq!(report["diagnostics"], json!([]));
    }

    #[test]
    fn every_unknown_key_is_reported_at_once_with_its_replacement() {
        let mut layout = document(vec![
            node("view", json!({ "style": { "flexGrow": 1, "flexDirecton": "row" } }), vec![]),
            node("tr", json!({}), vec![]),
            json!({ "type": "text", "style": {}, "children": ["x"] }),
        ]);

        layout["children"][0]["properties"]["orientation"] = json!("landscape");

        let report = report(&layout);
        let fixes: Vec<&str> = report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .map(|entry| entry["fix"].as_str().expect("a fix"))
            .collect();

        assert_eq!(report["ok"], json!(false));
        assert_eq!(report["pageCount"], json!(0));
        assert_eq!(
            findings(&report),
            [
                ("invalid_document", "/children/0/properties"),
                ("invalid_document", "/children/0/children/0/properties/style/flexGrow"),
                ("invalid_document", "/children/0/children/0/properties/style/flexDirecton"),
                ("invalid_document", "/children/0/children/1/type"),
                ("invalid_document", "/children/0/children/2"),
                ("invalid_document", "/children/0/children/2/properties"),
            ]
            .map(|(code, pointer)| (code.to_owned(), pointer.to_owned()))
        );
        assert!(fixes[0].contains("portrait"));
        assert!(fixes[1].contains("flex:"));
        assert!(fixes[2].contains("\"flexDirection\""));
        assert!(fixes[3].contains("\"table\" node"));
        assert!(fixes[4].contains("inside \"properties\""));
    }

    #[test]
    fn pdf_ua_needs_a_title_a_language_and_alternative_text() {
        let mut layout = document(vec![node("image", json!({ "src": "AAAA" }), vec![])]);

        layout["properties"] = json!({ "conformance": "pdf-ua-1" });

        let report = report(&layout);
        let places: Vec<&str> = report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .map(|entry| entry["pointer"].as_str().expect("a pointer"))
            .collect();

        assert_eq!(
            places,
            ["/properties/title", "/properties/lang", "/children/0/children/0/properties/alt"]
        );
    }

    #[test]
    fn named_nodes_are_reported_where_they_were_placed() {
        let line = node(
            "view",
            json!({ "id": "sig:t1", "style": { "width": 200, "height": 30 } }),
            vec![],
        );
        let placed = report(&document(vec![
            node("view", json!({ "style": { "height": 40 } }), vec![]),
            line,
        ]));

        assert_eq!(placed["anchors"][0]["id"], json!("sig:t1"));
        assert_eq!(placed["anchors"][0]["page"], json!(1));
        assert_eq!(placed["anchors"][0]["width"], json!(200.0));

        let twice = document(vec![
            node("view", json!({ "id": "a" }), vec![]),
            node("view", json!({ "id": "a" }), vec![]),
        ]);

        assert_eq!(codes(&report(&twice)), ["invalid_document"]);
    }

    #[test]
    fn covered_and_tiny_barcodes_are_reported() {
        let code = |width: f32| {
            node(
                "barcode",
                json!({ "format": "qr", "value": "https://example.com/a/long/address", "style": { "width": width } }),
                vec![],
            )
        };
        let over = node(
            "text",
            json!({ "style": { "position": "absolute", "top": 40, "left": 40 } }),
            vec![json!("Covering words")],
        );
        let covered = report(&document(vec![code(60.0), over]));

        assert!(codes(&covered).contains(&"barcode_covered".to_owned()));
        assert_eq!(codes(&report(&document(vec![code(14.0)]))), ["barcode_too_small"]);
    }

    #[test]
    fn a_property_written_as_a_style_is_sent_back_to_the_properties() {
        let report =
            report(&document(vec![node("view", json!({ "style": { "fixed": true } }), vec![])]));
        let fix = report["diagnostics"][0]["fix"].as_str().expect("a fix");

        assert!(fix.contains("move it out of \"style\""));
    }

    #[test]
    fn a_keyword_the_format_lacks_is_reported_as_ignored() {
        let report = report(&document(vec![node(
            "view",
            json!({ "style": { "flexDirection": "horizontal", "backgroundColor": "notacolor" } }),
            vec![],
        )]));

        assert_eq!(report["ok"], json!(true));
        assert_eq!(codes(&report), ["ignored_value", "ignored_value"]);
    }

    #[test]
    fn a_bare_dense_grid_flow_is_refused() {
        // A grid's flow is one of the four the format lists: CSS's bare `dense` is `row dense`.
        for (flow, codes_of) in
            [("dense", vec!["invalid_document", "ignored_value"]), ("row dense", vec![])]
        {
            let report = report(&document(vec![node(
                "view",
                json!({ "style": { "display": "grid", "gridAutoFlow": flow } }),
                vec![],
            )]));
            assert_eq!(codes(&report), codes_of, "{flow}");
        }
    }

    #[test]
    fn text_wrap_takes_its_three_keywords_and_reports_any_other_as_ignored() {
        for wrap in ["wrap", "pretty", "balance"] {
            let sound = report(&document(vec![text(json!({ "textWrap": wrap }), "Wrapped")]));

            assert_eq!(sound["diagnostics"], json!([]), "{wrap}");
        }

        let ignored = report(&document(vec![text(json!({ "textWrap": "nowrap" }), "Wrapped")]));

        assert_eq!(
            findings(&ignored),
            [(
                "ignored_value".to_owned(),
                "/children/0/children/0/properties/style/textWrap".to_owned()
            )]
        );
    }

    #[test]
    fn max_lines_and_text_overflow_are_styles_with_closed_values() {
        for style in [
            json!({ "maxLines": 1, "textOverflow": "ellipsis" }),
            json!({ "maxLines": 1000, "textOverflow": "clip" }),
            json!({ "maxLines": 3 }),
            json!({ "textOverflow": "ellipsis" }),
        ] {
            let sound = report(&document(vec![text(style.clone(), "A clamped description")]));

            assert_eq!(sound["diagnostics"], json!([]), "{style}");
        }

        let ignored = report(&document(vec![text(json!({ "textOverflow": "fade" }), "Text")]));

        assert_eq!(
            findings(&ignored),
            [(
                "ignored_value".to_owned(),
                "/children/0/children/0/properties/style/textOverflow".to_owned()
            )]
        );

        for wrong in [json!(0), json!(1001), json!(2.5), json!(-1), json!("2"), json!(true)] {
            let refused = report(&document(vec![text(json!({ "maxLines": wrong.clone() }), "T")]));

            assert_eq!(
                findings(&refused),
                [(
                    "invalid_document".to_owned(),
                    "/children/0/children/0/properties/style/maxLines".to_owned()
                )],
                "{wrong}"
            );
        }
    }

    #[test]
    fn background_images_are_gradients_checked_like_other_closed_values() {
        let view = |image: Value| {
            node("view", json!({ "style": { "height": 40, "backgroundImage": image } }), vec![])
        };

        for sound in [
            "linear-gradient(90deg, #0ea5e9 0%, #6366f1 100%)",
            "linear-gradient(to bottom right, red, rgba(0, 0, 255, 0.5))",
            "radial-gradient(circle at 25% 75%, #fff, #000)",
        ] {
            assert_eq!(
                report(&document(vec![view(json!(sound))]))["diagnostics"],
                json!([]),
                "{sound}"
            );
        }

        let long = format!("linear-gradient(red, {}blue)", " ".repeat(1024));
        for wrong in [
            json!("conic-gradient(red, blue)"),
            json!("linear-gradient(red)"),
            json!("url(photo.png)"),
            json!(long),
            json!(1),
        ] {
            let refused = report(&document(vec![view(wrong.clone())]));

            assert_eq!(
                findings(&refused),
                [(
                    "invalid_document".to_owned(),
                    "/children/0/children/0/properties/style/backgroundImage".to_owned()
                )],
                "{wrong}"
            );
            assert!(
                refused["diagnostics"][0]["fix"].as_str().unwrap().contains("linear-gradient(")
            );
        }
    }

    #[test]
    fn box_shadows_are_checked_like_other_closed_values() {
        let view = |shadow: Value| {
            node("view", json!({ "style": { "height": 40, "boxShadow": shadow } }), vec![])
        };

        for sound in ["0 4pt 12pt rgba(0, 0, 0, 0.25)", "0 1pt 2pt 1pt #0003, 2 2 #000", "none"] {
            assert_eq!(
                report(&document(vec![view(json!(sound))]))["diagnostics"],
                json!([]),
                "{sound}"
            );
        }

        let long = format!("0 0 {}#000", " ".repeat(512));
        for wrong in [
            json!("inset 0 0 4pt #000"),
            json!("0 0 65pt #000"),
            json!("1px 1px #000"),
            json!(long),
            json!(1),
        ] {
            let refused = report(&document(vec![view(wrong.clone())]));

            assert_eq!(
                findings(&refused),
                [(
                    "invalid_document".to_owned(),
                    "/children/0/children/0/properties/style/boxShadow".to_owned()
                )],
                "{wrong}"
            );
            assert!(refused["diagnostics"][0]["fix"].as_str().unwrap().contains("0 4pt 12pt"));
        }
    }

    #[test]
    fn numeric_variants_take_their_keywords_and_feature_settings_are_validated() {
        for variant in ["normal", "tabular-nums", "oldstyle-nums", "slashed-zero"] {
            let sound =
                report(&document(vec![text(json!({ "fontVariantNumeric": variant }), "1,234")]));

            assert_eq!(sound["diagnostics"], json!([]), "{variant}");
        }

        let ignored =
            report(&document(vec![text(json!({ "fontVariantNumeric": "lining-nums" }), "1")]));

        assert_eq!(
            findings(&ignored),
            [(
                "ignored_value".to_owned(),
                "/children/0/children/0/properties/style/fontVariantNumeric".to_owned()
            )]
        );

        let sound = json!({ "tnum": 1, "liga": 0, "ss01": 99 });
        assert_eq!(
            report(&document(vec![text(json!({ "fontFeatureSettings": sound }), "1")]))["diagnostics"],
            json!([])
        );

        let seventeen: Map<String, Value> =
            (0..17).map(|index| (format!("ss{index:02}"), json!(1))).collect();
        for wrong in [
            json!("tnum"),
            json!({ "tnu": 1 }),
            json!({ "tnums": 1 }),
            json!({ "TNUM": 1 }),
            json!({ "tnum": 100 }),
            json!({ "tnum": -1 }),
            json!({ "tnum": 1.5 }),
            json!({ "tnum": true }),
            Value::Object(seventeen),
        ] {
            let layout = document(vec![text(json!({ "fontFeatureSettings": wrong.clone() }), "1")]);

            assert_eq!(
                findings(&report(&layout)),
                [(
                    "invalid_document".to_owned(),
                    "/children/0/children/0/properties/style/fontFeatureSettings".to_owned()
                )],
                "{wrong}"
            );
        }
    }

    #[test]
    fn automatic_hyphens_need_a_language() {
        let auto = || text(json!({ "hyphens": "auto" }), "Hyphenation");
        let bare = report(&document(vec![auto()]));

        assert_eq!(
            findings(&bare),
            [("hyphens_without_language".to_owned(), "/children/0/children/0".to_owned())]
        );
        assert_eq!(bare["diagnostics"][0]["severity"], json!("warning"));

        let mut tagged = document(vec![auto()]);
        tagged["properties"]["lang"] = json!("en");
        assert_eq!(report(&tagged)["diagnostics"], json!([]));

        let local = node("view", json!({ "lang": "es" }), vec![auto()]);
        assert_eq!(report(&document(vec![local]))["diagnostics"], json!([]));

        let ignored = report(&document(vec![text(json!({ "hyphens": "none" }), "Hyphenation")]));
        assert_eq!(codes(&ignored), ["ignored_value"]);
    }

    #[test]
    fn hyphenation_exceptions_are_validated_at_their_property() {
        for wrong in [
            json!("Press-jet"),
            json!(["Press--jet"]),
            json!([42]),
            Value::from(vec!["abcde"; 257]),
        ] {
            let mut layout = document(vec![text(json!({}), "Pressjet")]);
            layout["properties"]["hyphenationExceptions"] = wrong.clone();

            assert_eq!(
                findings(&report(&layout)),
                [("invalid_document".to_owned(), "/properties/hyphenationExceptions".to_owned())],
                "{wrong}"
            );
        }

        let mut sound = document(vec![text(json!({}), "Pressjet")]);
        sound["properties"]["hyphenationExceptions"] = json!(["Press-jet", "table"]);
        assert_eq!(report(&sound)["diagnostics"], json!([]));
    }

    #[test]
    fn justified_lines_with_stretched_spaces_are_reported_as_loose() {
        let words = "An incomprehensibility of characteristically interdisciplinary \
                     responsibilities overwhelmed the administration.";
        let column = |align: &str| text(json!({ "width": 150, "textAlign": align }), words);
        let loose = report(&document(vec![column("justify")]));

        assert_eq!(codes(&loose), ["loose_line"]);
        assert_eq!(
            loose["diagnostics"][0]["fix"],
            json!("Set textWrap: \"pretty\" or hyphens: \"auto\".")
        );
        assert_eq!(report(&document(vec![column("left")]))["diagnostics"], json!([]));
    }

    #[test]
    fn a_line_height_is_inherited_as_a_multiple_and_cramped_lines_are_reported() {
        let page = |heading_style: Value| {
            let page = node(
                "page",
                json!({ "style": { "padding": 36, "fontSize": 10, "lineHeight": 1.3 } }),
                vec![text(heading_style, "A heading\nof two lines")],
            );

            node("document", json!({}), vec![page])
        };
        let inherited = report(&page(json!({ "fontSize": 22 })));
        let cramped = report(&page(json!({ "fontSize": 22, "lineHeight": "13pt" })));

        assert_eq!(inherited["diagnostics"], json!([]));
        assert_eq!(
            findings(&cramped),
            [("cramped_lines".to_owned(), "/children/0/children/0".to_owned())]
        );
        assert_eq!(cramped["ok"], json!(false));
    }

    #[test]
    fn a_refusal_of_the_validator_keeps_its_place_and_gains_a_fix() {
        let report = report(&document(vec![text(json!({ "fontFamily": "Comic Sans" }), "x")]));
        let entry = &report["diagnostics"][0];

        assert_eq!(entry["code"], json!("invalid_document"));
        assert_eq!(entry["pointer"], json!("/children/0/children/0/properties/style/fontFamily"));
        assert_eq!(entry["message"], json!("unknown font family"));
        assert!(entry["fix"].as_str().expect("a fix").contains("Helvetica"));
    }

    #[test]
    fn characters_without_a_glyph_are_listed_by_code_point_and_never_quoted() {
        let report = report(&document(vec![text(json!({}), "Done ✓ 中文 ok \u{1F642}")]));
        let entry = &report["diagnostics"][0];

        assert_eq!(report["ok"], json!(false));
        assert_eq!(entry["code"], json!("missing_glyph"));
        assert_eq!(entry["pointer"], json!("/children/0/children/0"));
        assert_eq!(entry["characters"], json!(["U+4E2D", "U+6587", "U+1F642"]));
        assert!(!entry.to_string().contains('中'));
    }

    #[test]
    fn available_right_to_left_glyphs_are_accepted() {
        let report = report(&document(vec![text(json!({}), "שלום")]));

        assert_eq!(report["ok"], true);
    }

    #[test]
    fn a_box_wider_than_the_page_is_reported_once_and_not_for_its_children() {
        let report = report(&document(vec![node(
            "view",
            json!({ "style": { "width": 700, "flexDirection": "row" } }),
            vec![text(json!({ "width": 690 }), "wide")],
        )]));
        let entry = &report["diagnostics"][0];

        assert_eq!(
            findings(&report),
            [("outside_page".to_owned(), "/children/0/children/0".to_owned())]
        );
        assert_eq!(entry["page"], json!(1));
        assert_eq!(entry["overflow"], json!({ "right": 124.0 }));
    }

    #[test]
    fn every_gradient_shadow_and_svg_refusal_gets_its_own_fix() {
        use super::super::{gradient, shadow, tree, vector};
        use super::{
            BUDGET_FIX, GRADIENT_FIX, GUIDE_FIX, SHADOW_FIX, SVG_ELEMENT_FIX, SVG_GRADIENT_FIX,
            SVG_TEXT_FIX, refusal_fix,
        };

        let svg = vector::REFUSALS;
        let groups: [(&[&str], &str); 8] = [
            (&gradient::REFUSALS, GRADIENT_FIX),
            (&[tree::GRADIENT_TEXT], GRADIENT_FIX),
            (&shadow::REFUSALS, SHADOW_FIX),
            (&[tree::SHADOW_TEXT], SHADOW_FIX),
            (svg.elements, SVG_ELEMENT_FIX),
            (svg.gradients, SVG_GRADIENT_FIX),
            (svg.text, SVG_TEXT_FIX),
            (svg.budgets, BUDGET_FIX),
        ];

        for (reasons, fix) in groups {
            for reason in reasons {
                assert_eq!(refusal_fix(reason), fix, "{reason}");
            }
        }
        for reason in svg.others {
            assert_eq!(refusal_fix(reason), GUIDE_FIX, "{reason}");
        }

        // Any refusal of a node a chart was lowered to is about the chart's data, whatever it
        // opens with; a chart without alt has its own fix.
        let inside: Vec<&str> = [svg.elements, svg.gradients, svg.text, svg.budgets, svg.others]
            .into_iter()
            .flatten()
            .copied()
            .chain(["node budget exceeded", "nesting is too deep"])
            .collect();

        for reason in inside {
            let reason = format!("{reason} {}", tree::IN_CHART);

            assert_eq!(refusal_fix(&reason), super::CHART_FIX, "{reason}");
        }
        #[cfg(feature = "charts")]
        assert_eq!(refusal_fix(tree::CHART_ALT), super::CHART_ALT_FIX);

        // The svg node's refusal for an element outside its profile, end to end.
        let image = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="x.png" width="10" height="10"/></svg>"#;
        let refused = report(&document(vec![node("svg", json!({ "src": image }), vec![])]));

        assert_eq!(refused["diagnostics"][0]["fix"], json!(SVG_ELEMENT_FIX), "{refused}");
    }

    #[test]
    fn an_error_found_after_50_warnings_takes_the_place_of_one() {
        let mut children: Vec<Value> =
            (0..60).map(|_| text(json!({ "hyphens": "auto" }), "word")).collect();

        children.push(node("view", json!({ "style": { "width": 700, "height": 10 } }), vec![]));

        let report = report(&document(children));
        let codes = codes(&report);

        assert_eq!(report["ok"], json!(false));
        assert_eq!(codes.len(), 50);
        assert_eq!(codes.iter().filter(|code| *code == "hyphens_without_language").count(), 49);
        assert_eq!(codes.first().map(String::as_str), Some("outside_page"));
        assert_eq!(report["dropped"], json!(11));
    }

    #[test]
    fn shadows_left_out_are_one_warning_and_never_hide_an_error() {
        // 80 boxes of distinct sizes with 1pt blurs: masks of up to 504 by 504 pixels, past the
        // document's budget even when made coarser, then a box past the page's edge.
        let mut children: Vec<Value> = (0..80)
            .map(|index| {
                node(
                    "view",
                    json!({ "style": { "position": "absolute", "width": 250 + index,
                                       "height": 250, "boxShadow": "0 0 1pt #0004" } }),
                    vec![],
                )
            })
            .collect();

        children.push(node("view", json!({ "style": { "width": 700, "height": 10 } }), vec![]));

        let report = report(&document(children));
        let budget: Vec<&Value> = report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|entry| entry["code"] == "shadow_budget")
            .collect();

        assert_eq!(report["ok"], json!(false));
        assert!(codes(&report).contains(&"outside_page".to_owned()), "{report}");
        assert_eq!(budget.len(), 1, "{report}");
        assert_eq!(budget[0]["severity"], json!("warning"));
        assert_eq!(budget[0]["page"], json!(1));
        let count = budget[0]["count"].as_u64().expect("a count");
        assert!((40..80).contains(&count), "{count}");
        let first = 80 - count;
        assert_eq!(
            budget[0]["pointer"],
            json!(format!("/children/0/children/{first}/properties/style/boxShadow"))
        );
        assert!(budget[0]["message"].as_str().unwrap().starts_with(&format!("{count} blurred")));
    }

    #[test]
    fn a_block_that_cannot_split_and_is_taller_than_the_page_is_cut_off() {
        let lines = vec!["line"; 90].join("\n");
        let report = report(&document(vec![node(
            "view",
            json!({ "wrap": false }),
            vec![text(json!({}), &lines)],
        )]));

        assert_eq!(report["pageCount"], json!(1));
        assert_eq!(codes(&report), ["outside_page"]);
        assert!(report["diagnostics"][0]["fix"].as_str().expect("a fix").contains("wrap: false"));
    }

    #[test]
    fn text_of_an_absolute_box_in_columns_past_the_page_is_reported() {
        let absolute = |style: Value, lines: &str| {
            let mut style = style;
            style["position"] = json!("absolute");
            node("view", json!({ "style": style }), vec![text(json!({}), lines)])
        };
        for (name, held) in [
            ("below the page", absolute(json!({ "top": 2000 }), "Low")),
            ("taller than the page", absolute(json!({}), &vec!["line"; 200].join("\n"))),
        ] {
            for wrapped in [false, true] {
                let held = held.clone();
                let held = if wrapped { node("view", json!({}), vec![held]) } else { held };
                let report = report(&document(vec![node(
                    "view",
                    json!({ "columns": { "count": 2 } }),
                    vec![held, text(json!({}), "After")],
                )]));

                assert_eq!(report["ok"], json!(false), "{name}, wrapped {wrapped}: {report}");
                assert!(codes(&report).contains(&"outside_page".to_owned()), "{name}: {report}");
            }
        }
    }

    #[test]
    fn content_taller_than_its_fixed_parent_is_reported() {
        let report = report(&document(vec![node(
            "view",
            json!({ "style": { "height": 20 } }),
            vec![text(json!({}), "one\ntwo\nthree\nfour")],
        )]));

        assert_eq!(
            findings(&report),
            [("overflows_parent".to_owned(), "/children/0/children/0/children/0".to_owned())]
        );
    }

    #[test]
    fn a_word_broken_by_a_narrow_column_is_reported() {
        let report = report(&document(vec![text(json!({ "width": 30 }), "Uncharacteristically")]));

        assert_eq!(codes(&report), ["word_broken"]);
        assert_eq!(report["diagnostics"][0]["width"], json!(30.0));
    }

    #[test]
    fn a_nearly_empty_last_page_is_reported() {
        let block = |height: u32| {
            node("view", json!({ "wrap": false, "style": { "height": height } }), vec![])
        };
        let report = report(&document(vec![block(700), block(40)]));

        assert_eq!(report["pageCount"], json!(2));
        assert_eq!(codes(&report), ["sparse_last_page"]);
        assert_eq!(report["diagnostics"][0]["page"], json!(2));
    }

    #[test]
    fn a_heading_left_at_the_foot_of_a_page_is_reported() {
        let filler = node("view", json!({ "style": { "height": 690 } }), vec![]);
        let heading = text(json!({ "fontSize": 16, "fontWeight": "bold" }), "Section two");
        let body = node(
            "view",
            json!({ "wrap": false, "style": { "height": 300 } }),
            vec![text(json!({}), "Body")],
        );
        let report = report(&document(vec![filler, heading, body]));

        assert_eq!(report["pageCount"], json!(2));
        assert_eq!(
            findings(&report),
            [("stranded_heading".to_owned(), "/children/0/children/1".to_owned())]
        );
    }

    #[test]
    fn an_enlarged_image_is_reported_with_its_resolution() {
        let mut bytes = Vec::new();

        image::RgbImage::from_pixel(40, 20, image::Rgb([30, 120, 200]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("a PNG");

        let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);
        let report = report(&document(vec![node(
            "image",
            json!({ "src": png, "style": { "width": 288, "height": 144 } }),
            vec![],
        )]));

        assert_eq!(codes(&report), ["low_resolution_image"]);
        assert_eq!(report["diagnostics"][0]["dpi"], json!(10.0));
    }

    #[test]
    fn a_repeated_node_reports_once() {
        let footer = node(
            "text",
            json!({ "fixed": true, "style": { "position": "absolute", "bottom": 10, "left": 36 } }),
            vec![json!("中")],
        );
        let block = node("view", json!({ "wrap": false, "style": { "height": 500 } }), vec![]);
        let report = report(&document(vec![block.clone(), block.clone(), block, footer]));

        assert_eq!(report["pageCount"], json!(3));
        assert_eq!(codes(&report), ["missing_glyph"]);
    }

    /// The fixture every implementation of the report must reproduce.
    #[test]
    fn the_conformance_document_gives_the_conformance_report() {
        let fixture = |name: &str| -> Value {
            let path = format!("{}/../../spec/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));

            serde_json::from_str(&std::fs::read_to_string(path).expect("a fixture")).expect("JSON")
        };

        let found = report(&fixture("defects.document.json"));
        // `PRESSJET_UPDATE_GOLDEN=1` writes the report again, for a change that moves it.
        if std::env::var_os("PRESSJET_UPDATE_GOLDEN").is_some() {
            let path =
                format!("{}/../../spec/fixtures/defects.report.json", env!("CARGO_MANIFEST_DIR"));
            // In the fixture's own layout: four spaces a level.
            let mut text = Vec::new();
            let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
            let mut writer = serde_json::Serializer::with_formatter(&mut text, formatter);
            serde::Serialize::serialize(&found, &mut writer).expect("JSON");
            text.push(b'\n');
            std::fs::write(path, text).expect("the fixture is written");
        }

        assert_eq!(found, fixture("defects.report.json"));
    }

    #[test]
    fn a_request_without_a_layout_is_a_report() {
        let report: Value =
            serde_json::from_slice(&check(None, None, &LIMITS)).expect("a JSON report");

        assert_eq!(report["ok"], json!(false));
        assert_eq!(codes(&report), ["invalid_document"]);
    }
}
