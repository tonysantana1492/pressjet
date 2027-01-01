//! Print HTML and CSS compiled into Pressjet's native document tree, so an HTML template renders
//! with the same layout engine, speed and standards as a JSON document.
//!
//! The compiler reads what print templates use: the CSS cascade with the browser defaults,
//! block flow with collapsing margins, inline formatting, flexbox, CSS grid on the engine's grid,
//! multi-column layout on the engine's columns, lists with their markers, tables with repeated
//! header rows, `position`, `@page` size, margins and margin boxes with page counters,
//! `@font-face`, `@media print`, `text-align: justify`, `orphans`, `widows` and the `break-*`
//! properties. What it cannot honour it reports as a diagnostic and leaves out, as a browser
//! ignores what it does not know; a missing image or a font without a fallback stops it.

mod build;
mod calc;
mod chart;
mod columns;
mod controls;
mod counters;
mod css;
mod sheets;
pub use sheets::with_stylesheet_cache;
mod diagnostics;
mod dom;
mod float;
mod grid;
mod hash;
mod margins;
mod paged;
mod paint;
pub mod print;
pub mod resources;
mod selectors;
mod svg;

/// Units of work done by the passes over an element's children, so tests can check that this
/// work grows with the number of siblings and not with its square. Counted only in tests.
#[cfg(test)]
mod work {
    use std::cell::Cell;

    thread_local! {
        static UNITS: Cell<u64> = const { Cell::new(0) };
    }

    pub fn add(units: usize) {
        UNITS.with(|counted| counted.set(counted.get() + units as u64));
    }

    /// The units counted on this thread since the last call.
    pub fn take() -> u64 {
        UNITS.with(|counted| counted.replace(0))
    }
}

#[cfg(not(test))]
mod work {
    #[inline(always)]
    pub fn add(_: usize) {}
}

use crate::hash::{HashMap, HashMapExt};
use std::collections::BTreeSet;
use std::time::Instant;

use serde_json::{Map, Value, json};
use simplecss::StyleSheet;

use crate::build::{Computed, Context};
use crate::css::{Declared, Length};
pub use crate::diagnostics::{Diagnostic, Diagnostics, Severity};

thread_local! {
    /// The quirks-mode additions to the user-agent sheet, parsed once per thread.
    static QUIRKS: StyleSheet<'static> = StyleSheet::parse(css::QUIRKS);
    /// Browser defaults for the additional static controls in Chromium mode.
    static PRINT_CONTROLS: StyleSheet<'static> = StyleSheet::parse(
        "button, input, select { font-size: 10pt; font-family: Arial }
         input[type=date] { font-family:monospace }
         select, button { box-sizing:border-box }
         button, input[type=reset], input[type=button], input[type=submit] { text-align: center; background-color:#efefef;
            border: 1px solid #767676; border-radius:2px }"
    );
    /// The user-agent sheet, parsed once per thread. It is the constant [`css::USER_AGENT`] and
    /// nothing else: no request changes it.
    static USER_AGENT: StyleSheet<'static> = StyleSheet::parse(css::USER_AGENT);
}

/// The keys an HTML request may carry.
pub const REQUEST_KEYS: [&str; 20] = [
    "version",
    "html",
    "stylesheets",
    "linkedStyles",
    "images",
    "forms",
    "pagination",
    "browserMargins",
    "omitImages",
    "onMissingResource",
    "fontFamily",
    "fonts",
    "profile",
    "facturX",
    "conformance",
    "created",
    "lang",
    "engine",
    "verification",
    "associatedFiles",
];

/// A compiled document: the native request body, and what the compiler noticed.
pub struct Compiled {
    pub body: Value,
    pub diagnostics: Diagnostics,
}

/// One node of the compiled `layout`, and the element it was built for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceNode {
    /// The position of the node's parent in [`SourceMap::nodes`] and the node's index in the
    /// parent's `children`; `None` for the document.
    pub parent: Option<(u32, u32)>,
    /// The line of the element's start tag, counted from 1, and the element's name. The document,
    /// the page and margin boxes made from CSS alone come from no element and have none.
    pub element: Option<(u32, String)>,
    pub path: Option<String>,
}

/// The least height Chromium gives a grid `body` in quirks mode: the page area, less the
/// vertical margins, padding and borders of the body and of `html`, when that is more than the
/// body's own least height and the body sets no height. `None` otherwise.
fn quirky_body_height(
    elements: &[dom::Element],
    computed: &[Computed],
    body: usize,
    page: &PageBox,
    root_size: f32,
) -> Option<f32> {
    let style = &computed[body];
    if style.get("display") != Some("grid")
        || style.get("height").is_some_and(|value| value != "auto")
    {
        return None;
    }
    let declared = match style.get("min-height") {
        None | Some("auto") => 0.0,
        Some(value) => match css::length(value, style.font_size, root_size)? {
            Length::Points(points) => points,
            _ => return None,
        },
    };
    let edges = |style: &Computed, content_box: bool| -> Option<f32> {
        let points = |name: &str| match style.get(name) {
            None | Some("auto") => Some(0.0),
            Some(value) => match css::length(value, style.font_size, root_size)? {
                Length::Points(points) => Some(points),
                _ => None,
            },
        };
        let border = |side: &str| {
            if style
                .get(&format!("border-{side}-style"))
                .is_none_or(|value| matches!(value, "none" | "hidden"))
            {
                Some(0.0)
            } else {
                points(&format!("border-{side}-width"))
            }
        };
        let inside =
            points("padding-top")? + points("padding-bottom")? + border("top")? + border("bottom")?;
        let border_box = !content_box && style.get("box-sizing") == Some("border-box");
        Some(
            points("margin-top")?
                + points("margin-bottom")?
                + if border_box { 0.0 } else { inside },
        )
    };
    let mut least = page.height - page.margins[0] - page.margins[2] - edges(style, false)?;
    if let Some(html) = elements.iter().position(|element| element.name == "html") {
        let html = &computed[html];
        if !matches!(html.get("height"), None | Some("auto")) {
            return None;
        }
        // The body fills what the root leaves of the page area inside its own edges.
        least -= edges(html, true)?;
    }
    (least > declared).then_some(least)
}

/// The node's `parent` and `element` as plain values, which `pressjet_engine::HtmlSources`
/// takes without this crate depending on the engine or the engine on this crate.
impl From<SourceNode> for (Option<(u32, u32)>, Option<(u32, String)>) {
    fn from(node: SourceNode) -> Self {
        (node.parent, node.element)
    }
}

/// Where the compiled layout came from in the HTML, and how long compiling it took.
#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    /// Every node of the compiled `layout`, in document order: the document first, and each node
    /// before its children.
    pub nodes: Vec<SourceNode>,
    /// `htmlParse`, `css` and `htmlBuild`, in that order, in milliseconds; each excludes the
    /// others.
    pub phases: Vec<(&'static str, f64)>,
}

impl SourceMap {
    /// The JSON Pointer in the layout of the node at `position` in [`SourceMap::nodes`]: `""` for
    /// the document, then `/children/{index}` per level.
    pub fn pointer(&self, position: usize) -> String {
        let mut indices = Vec::new();
        let mut at = position;

        while let Some((parent, index)) = self.nodes.get(at).and_then(|node| node.parent) {
            indices.push(index);
            at = parent as usize;
        }

        indices.iter().rev().map(|index| format!("/children/{index}")).collect()
    }
}

/// What [`compile_with_sources`] records while it compiles.
struct Recording {
    /// When the phase being timed began.
    since: Instant,
    map: SourceMap,
}

impl Recording {
    /// Ends the phase being timed and starts the next.
    fn lap(&mut self, phase: &'static str) {
        let now = Instant::now();

        self.map.phases.push((phase, now.duration_since(self.since).as_secs_f64() * 1000.0));
        self.since = now;
    }
}

/// Compiles HTML as [`compile_with_node_limit`] does, to the same body, and also returns the
/// line of the element each node was built for and how long each phase of compiling took.
pub fn compile_with_sources(
    request: &Map<String, Value>,
    families: &[String],
    image_references: &std::collections::HashMap<String, String>,
    maximum_nodes: Option<usize>,
) -> Result<(Compiled, SourceMap), Diagnostics> {
    let mut map = SourceMap::default();
    let compiled = compile_for_print(
        request,
        families,
        image_references,
        maximum_nodes,
        None,
        None,
        Some(&mut map),
    )?;

    Ok((compiled, map))
}

/// Compiles an HTML request body into a native request body. `families` names the font
/// families the renderer has (embedded and installed), to report a family it does not.
pub fn compile(request: &Map<String, Value>, families: &[String]) -> Result<Compiled, Diagnostics> {
    compile_with_images(request, families, &std::collections::HashMap::new())
}

/// Compiles HTML with image names bound to renderer-owned references.
pub fn compile_with_images(
    request: &Map<String, Value>,
    families: &[String],
    image_references: &std::collections::HashMap<String, String>,
) -> Result<Compiled, Diagnostics> {
    compile_for_print(request, families, image_references, None, None, None, None)
}

/// Compiles HTML as [`compile_with_images`] does, for a renderer that lays out at most
/// `maximum_nodes` native nodes: markup with more elements and comments than such a document can
/// hold is refused while it is read, and styles that set more than it can hold are refused while
/// they are applied (`html_too_large`), before the document is built.
pub fn compile_with_node_limit(
    request: &Map<String, Value>,
    families: &[String],
    image_references: &std::collections::HashMap<String, String>,
    maximum_nodes: usize,
) -> Result<Compiled, Diagnostics> {
    compile_for_print(request, families, image_references, Some(maximum_nodes), None, None, None)
}

/// Whether the renderer can draw an image, given the base64 text or the reference that stands for
/// it in the native document. The compiler reads no image data itself.
pub type ImageCheck<'a> = &'a dyn Fn(&str) -> bool;

/// Compiles HTML with everything a renderer can say about it. Without `maximum_nodes` it compiles
/// under the limits of [`compile_with_images`], with it under those of
/// [`compile_with_node_limit`]. `print` holds browser print defaults, only for requests with print
/// options. With `readable`, a request that asks for `onMissingResource` `browser` or `omit` has
/// an image that cannot be read treated as one that is missing. `sources` receives what
/// [`compile_with_sources`] returns.
pub fn compile_for_print(
    request: &Map<String, Value>,
    families: &[String],
    image_references: &std::collections::HashMap<String, String>,
    maximum_nodes: Option<usize>,
    print: Option<&print::Options>,
    readable: Option<ImageCheck<'_>>,
    sources: Option<&mut SourceMap>,
) -> Result<Compiled, Diagnostics> {
    let mut recording = Recording { since: Instant::now(), map: SourceMap::default() };
    let result = compile_within(
        request,
        families,
        image_references,
        maximum_nodes.map_or(dom::MAXIMUM_ELEMENTS, dom::element_limit),
        maximum_nodes.map_or(css::MAXIMUM_STYLE_BYTES, css::style_budget),
        build::built_node_limit(maximum_nodes.unwrap_or(dom::MAXIMUM_ELEMENTS)),
        sources.is_some().then_some(&mut recording),
        print,
        readable,
    );
    if let Some(sources) = sources {
        *sources = recording.map
    }
    result
}

/// Compiles with the parser building at most `element_limit` nodes, styles holding at most
/// `style_bytes` (see [`css::StyleBudget`]) and at most `node_limit` native nodes built. With a
/// `recording`, also maps the nodes to their elements and times the phases.
#[allow(clippy::too_many_arguments)]
fn compile_within(
    request: &Map<String, Value>,
    families: &[String],
    image_references: &std::collections::HashMap<String, String>,
    element_limit: usize,
    style_bytes: usize,
    node_limit: usize,
    mut recording: Option<&mut Recording>,
    print: Option<&print::Options>,
    readable: Option<ImageCheck<'_>>,
) -> Result<Compiled, Diagnostics> {
    let mut diagnostics = Diagnostics::default();
    let mut budget = css::StyleBudget::new(style_bytes);
    let too_many_styles = |diagnostics: &mut Diagnostics| {
        diagnostics.error(
            "html_too_large",
            "the HTML has too many styled elements for the node limit".into(),
            "Split the document into several renders, or set fewer properties on each element.",
        );
    };

    for key in request.keys().filter(|key| !REQUEST_KEYS.contains(&key.as_str())) {
        let short: String = key.chars().take(40).collect();

        diagnostics.error(
            "invalid_request",
            format!("unknown request field \"{short}\""),
            "Remove it.",
        );
    }

    let missing = match request.get("onMissingResource") {
        None => "error",
        Some(Value::String(mode)) if matches!(mode.as_str(), "browser" | "omit" | "error") => {
            mode.as_str()
        }
        _ => {
            diagnostics.error(
                "invalid_request",
                "Invalid onMissingResource".into(),
                "Use error, browser or omit.",
            );
            return Err(diagnostics);
        }
    };
    diagnostics.strict_resources = request.get("onMissingResource").is_some() && missing == "error";
    let smart_pagination = match request.get("pagination") {
        None => true,
        Some(value) if value == "smart" => true,
        Some(value) if value == "chromium" => false,
        _ => {
            diagnostics.error(
                "invalid_request",
                "Invalid pagination".into(),
                "Use smart or chromium.",
            );
            return Err(diagnostics);
        }
    };
    let browser_margins = match request.get("browserMargins") {
        None => false,
        Some(Value::Bool(value)) => *value,
        _ => {
            diagnostics_error(&mut diagnostics, "browserMargins must be a boolean".into());
            return Err(diagnostics);
        }
    };
    let static_forms = match request.get("forms") {
        None => false,
        Some(value) if value == "static" => true,
        Some(value) if value == "fillable" => false,
        _ => {
            diagnostics_error(&mut diagnostics, "forms must be static or fillable".into());
            return Err(diagnostics);
        }
    };
    let Some(html) = request.get("html").and_then(Value::as_str) else {
        diagnostics.error(
            "invalid_request",
            "the request has no html".into(),
            "Send the document as \"html\".",
        );
        return Err(diagnostics);
    };
    let stylesheets: Vec<&str> = request
        .get("stylesheets")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| list.iter().filter_map(Value::as_str).collect());
    // Borrowed from the request: an image's data is copied once, into the tree that uses it.
    let mut images: HashMap<&str, &str> = request
        .get("images")
        .and_then(Value::as_object)
        .map(|images| {
            images
                .iter()
                .filter_map(|(name, value)| {
                    let data = value.as_str()?;
                    let data = data.split_once(";base64,").map_or(data, |(_, data)| data);

                    Some((name.as_str(), data))
                })
                .collect()
        })
        .unwrap_or_default();
    let omitted = request.get("omitImages").and_then(Value::as_array).into_iter().flatten();

    for name in omitted.filter_map(Value::as_str) {
        // An image the caller chose to leave out is not drawn.
        images.insert(name, "");
    }

    let (mut elements, quirks) = match dom::parse(html, element_limit, recording.is_some()) {
        Ok(parsed) => parsed,
        Err(dom::Refusal::TooDeep) => {
            diagnostics.error(
                "html_too_deep",
                format!("the HTML nests elements more than {} levels deep", dom::MAXIMUM_DEPTH),
                "Flatten the markup; <html> counts as the first level.",
            );
            return Err(diagnostics);
        }
        Err(dom::Refusal::TooManyElements) => {
            diagnostics.error(
                "html_too_many_elements",
                "the HTML makes the parser create far more elements than its size explains".into(),
                "Close formatting elements such as <b> and <i> before starting new blocks.",
            );
            return Err(diagnostics);
        }
        Err(dom::Refusal::PastElementLimit) => {
            diagnostics.error(
                "html_too_large",
                "the HTML has more elements and comments than a document may lay out".into(),
                "Split the document into several renders.",
            );
            return Err(diagnostics);
        }
    };
    if let Some(recording) = recording.as_deref_mut() {
        recording.lap("htmlParse");
    }
    // Sanitize before evaluating selectors, generated attr(value) or form
    // metadata. A password can only paint a static mask, never a widget.
    for element in &mut elements {
        if element.name == "input"
            && element.attribute("type").is_some_and(|kind| kind.eq_ignore_ascii_case("password"))
        {
            for (_, value) in element.attributes.iter_mut().filter(|(key, _)| key == "value") {
                let count = value.chars().filter(|c| !matches!(c, '\n' | '\r')).take(1024).count();
                *value = if smart_pagination { String::new() } else { "•".repeat(count) };
            }
        }
    }
    svg::attach(&mut elements, &images);
    let paper = print.map_or((612., 792.), |options| options.paper);
    let mut author_text = Vec::new();
    let mut origins = Vec::new();
    let sheets = request.get("linkedStyles").and_then(Value::as_object);
    let mut remaining = 4 * 1024 * 1024usize;

    for element in &elements {
        match element.name.as_str() {
            "style" => {
                if css::for_print(
                    element.attribute("media").unwrap_or("all"),
                    paper,
                    &mut diagnostics,
                ) {
                    for child in &element.children {
                        if let dom::Child::Text(text) = child {
                            origins.push((
                                format!("style[{}]", origins.len() + 1),
                                element.line.max(1),
                            ));
                            author_text.push(text.clone());
                        }
                    }
                }
            }
            "link"
                if element
                    .attribute("rel")
                    .is_some_and(|rel| rel.eq_ignore_ascii_case("stylesheet")) =>
            {
                if !css::for_print(
                    element.attribute("media").unwrap_or("all"),
                    paper,
                    &mut diagnostics,
                ) {
                    continue;
                }
                if let Some(sheet) =
                    element.attribute("href").and_then(|href| sheets?.get(href)?.as_str())
                {
                    let Some(left) = remaining.checked_sub(sheet.len()) else {
                        too_many_styles(&mut diagnostics);
                        return Err(diagnostics);
                    };
                    remaining = left;
                    origins.push((element.attribute("href").unwrap_or_default().to_owned(), 1));
                    author_text.push(sheet.to_owned());
                    continue;
                }
                diagnostics.warn(
                    "missing_resource",
                    format!(
                        "the linked style sheet {} is not fetched",
                        element.attribute("href").unwrap_or_default()
                    ),
                    "Inline it in a <style> element or send it in stylesheets.",
                );
            }
            "input" => {
                if let Some(kind) = build::dropped_input_type(element)
                    && (smart_pagination
                        || !matches!(
                            kind.as_str(),
                            "reset" | "submit" | "button" | "color" | "range"
                        ))
                {
                    diagnostics.warn(
                        "ignored_html",
                        format!("an <input type=\"{kind}\"> has no printed form and is left out"),
                        "Use a text, number, date, checkbox or radio input, or print the value as \
                         text.",
                    );
                }
            }
            "script" => diagnostics.warn(
                "ignored_html",
                "scripts are not run".into(),
                "Render the content the script would produce into the HTML.",
            ),
            _ => {}
        }
    }

    origins.extend((0..stylesheets.len()).map(|i| (format!("stylesheets[{i}]"), 1)));
    author_text.extend(stylesheets.iter().map(|text| (*text).to_owned()));

    if let Some(sheets) = sheets {
        for text in &mut author_text {
            let Some(expanded) = resources::expand(text, sheets, &mut remaining) else {
                too_many_styles(&mut diagnostics);
                return Err(diagnostics);
            };
            *text = expanded;
        }
    }
    let mut splits: Vec<css::Split> = author_text
        .iter()
        .zip(&origins)
        .map(|(text, (name, line))| {
            diagnostics.location(name, *line, "");
            css::split(text, paper, &mut diagnostics)
        })
        .collect();
    diagnostics.location("", 0, "");
    let title = elements.iter().find(|element| element.name == "title").map(|title| {
        title
            .children
            .iter()
            .filter_map(
                |child| if let dom::Child::Text(text) = child { Some(text.as_str()) } else { None },
            )
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    });

    if let Some(options) = print {
        if !options.prefer_css {
            for page in splits.iter_mut().flat_map(|s| &mut s.pages) {
                page.declarations.retain(|(key, _)| key != "size");
            }
        }
        match options.rule(title.as_deref().unwrap_or_default()) {
            Ok(rule) => splits.insert(0, css::Split { pages: vec![rule], ..Default::default() }),
            Err(message) => {
                diagnostics_error(&mut diagnostics, message.into());
                return Err(diagnostics);
            }
        }
    }
    if print.is_some() {
        origins.insert(0, ("options".into(), 1))
    }
    if recording.is_none() {
        author_text.clear();
    }
    let mut nths = Vec::new();
    let mut excluded_classes = Vec::new();
    let mut has = Vec::new();
    let rewritten: Vec<selectors::Rewritten> = splits
        .iter_mut()
        .zip(&origins)
        .map(|(split, (name, line))| {
            diagnostics.location(name, *line, "");
            selectors::rewrite(
                &std::mem::take(&mut split.rules),
                &mut nths,
                &mut excluded_classes,
                &mut has,
                &mut diagnostics,
            )
        })
        .collect();

    diagnostics.location("", 0, "");
    selectors::mark(&mut elements, &nths, &excluded_classes, &mut budget);

    let marked = |marker: &str| {
        rewritten.iter().any(|sheet| {
            [
                &sheet.element,
                &sheet.before,
                &sheet.after,
                &sheet.footnote_call,
                &sheet.footnote_marker,
                &sheet.endnote_call,
                &sheet.endnote_marker,
                &sheet.marker,
                &sheet.first_letter,
                &sheet.first_line,
                &sheet.placeholder,
            ]
            .iter()
            .any(|text| text.contains(marker))
        })
    };
    if marked(selectors::EMPTY)
        || marked(selectors::FILLED)
        || has.iter().any(selectors::Has::needs_empty)
    {
        selectors::mark_empty(&mut elements, &mut budget);
    }
    if !has.is_empty() {
        selectors::mark_has(&mut elements, &has, &mut budget);
    }

    if budget.spent() {
        too_many_styles(&mut diagnostics);
        return Err(diagnostics);
    }

    let mut declared: Vec<css::Shared<Declared>> = vec![css::Shared::default(); elements.len()];
    let pseudo = |has_rules| {
        if has_rules { vec![css::Shared::default(); elements.len()] } else { Vec::new() }
    };
    let mut before = pseudo(rewritten.iter().any(|sheet| !sheet.before.is_empty()));
    let mut after = pseudo(rewritten.iter().any(|sheet| !sheet.after.is_empty()));
    let mut marker = pseudo(rewritten.iter().any(|sheet| !sheet.marker.is_empty()));
    let mut first_letter = pseudo(rewritten.iter().any(|sheet| !sheet.first_letter.is_empty()));
    let mut placeholders = pseudo(rewritten.iter().any(|sheet| !sheet.placeholder.is_empty()));
    let mut first_line = pseudo(rewritten.iter().any(|sheet| !sheet.first_line.is_empty()));
    let mut order = 0;
    let element_index = css::ElementIndex::new(&elements);

    USER_AGENT.with(|sheet| {
        css::cascade(
            smart_pagination,
            sheet,
            0,
            &element_index,
            &mut declared,
            &mut order,
            &mut budget,
        )
    });
    if !smart_pagination {
        PRINT_CONTROLS.with(|sheet| {
            css::cascade(
                smart_pagination,
                sheet,
                0,
                &element_index,
                &mut declared,
                &mut order,
                &mut budget,
            )
        });
    }
    if quirks {
        QUIRKS.with(|sheet| {
            css::cascade(
                smart_pagination,
                sheet,
                0,
                &element_index,
                &mut declared,
                &mut order,
                &mut budget,
            )
        });
    }

    let default_font_family = request.get("fontFamily").and_then(Value::as_str).unwrap_or("serif");
    if let Some(root) = elements.iter().position(|element| element.name == "html") {
        declared[root]
            .entry("font-family".into())
            .or_insert(Declared::new(default_font_family.to_owned(), (false, 0, [0, 0, 0], 0)));
    }

    let mut sheet_ends = Vec::new();
    for sheet in &rewritten {
        sheets::apply(&sheet.element, |sheet| {
            css::cascade(
                smart_pagination,
                sheet,
                1,
                &element_index,
                &mut declared,
                &mut order,
                &mut budget,
            )
        });
        sheet_ends.push(order);
        for (rules, declared) in [
            (&sheet.before, &mut before),
            (&sheet.after, &mut after),
            (&sheet.marker, &mut marker),
            (&sheet.first_letter, &mut first_letter),
            (&sheet.first_line, &mut first_line),
            (&sheet.placeholder, &mut placeholders),
        ] {
            if !rules.is_empty() {
                sheets::apply(rules, |sheet| {
                    css::cascade(
                        smart_pagination,
                        sheet,
                        1,
                        &element_index,
                        declared,
                        &mut order,
                        &mut budget,
                    )
                });
            }
        }
    }

    css::inline_styles(smart_pagination, &elements, &mut declared, &mut order, &mut budget);

    if budget.spent() {
        too_many_styles(&mut diagnostics);
        return Err(diagnostics);
    }

    css::resolve_generated(
        &elements,
        &declared,
        [&mut before, &mut after, &mut marker],
        smart_pagination,
        &mut budget,
    );

    // `::marker`, `::first-letter` and `::first-line` are computed as children of the element
    // they belong to, so they inherit from it and read its units as an element's style does.
    let pseudo_rules = [&marker, &first_letter, &first_line];
    let virtual_children: Vec<(usize, usize)> = pseudo_rules
        .iter()
        .enumerate()
        .flat_map(|(kind, rules)| {
            rules
                .iter()
                .enumerate()
                .filter(|(_, declared)| !declared.is_empty())
                .map(move |(index, _)| (kind, index))
        })
        .collect();
    let (mut computed, pseudo_styles) = if virtual_children.is_empty() {
        let computed = build::compute(
            &elements,
            &declared,
            default_font_family,
            &images,
            image_references,
            &mut diagnostics,
            &mut budget,
        );
        (computed, Vec::new())
    } else {
        let mut all_elements = elements.clone();
        let mut all_declared = declared.clone();
        for &(kind, index) in &virtual_children {
            all_elements.push(dom::Element {
                predicates: 0,
                excluded: 0,
                nth: 0,
                structure: 0,
                name: String::new(),
                attributes: Vec::new(),
                parent: Some(index),
                svg: None,
                previous: None,
                ordinal: 1,
                children: Vec::new(),
                line: elements[index].line,
            });
            all_declared.push(pseudo_rules[kind][index].clone());
        }
        let mut computed = build::compute(
            &all_elements,
            &all_declared,
            default_font_family,
            &images,
            image_references,
            &mut diagnostics,
            &mut budget,
        );
        let virtual_styles = computed.split_off(elements.len());
        (computed, virtual_styles)
    };
    // Chromium prints the source in flow and does not repeat it in
    // margin boxes. Keep named strings and running elements by default.
    if browser_margins {
        for style in &mut computed {
            if style.get("position").and_then(|value| paged::function(value, "running")).is_some() {
                style.values.remove("position");
            }
            if style.get("string-set").is_some() {
                style.values.remove("string-set");
            }
        }
        for rule in splits.iter_mut().flat_map(|split| &mut split.pages) {
            for (_, declarations) in &mut rule.boxes {
                declarations.retain(|(key, value)| {
                    let content = css::importance(value).0;
                    key != "content"
                        || (paged::function(content, "string").is_none()
                            && paged::function(content, "element").is_none())
                });
            }
        }
    }
    for (style, rules) in computed.iter_mut().zip(placeholders) {
        if rules.get("visibility").is_some_and(|d| d.value.eq_ignore_ascii_case("hidden")) {
            style.placeholder_hidden = true;
        }
    }
    // Locate the winning declaration rather than a rule that lost the cascade.
    if recording.is_some() {
        for entry in
            diagnostics.list.iter_mut().filter(|d| d.code == "ignored_css" && d.source.is_empty())
        {
            let Some(property) = entry
                .message
                .strip_prefix("the property ")
                .or_else(|| entry.message.strip_prefix("the declaration "))
                .and_then(|v| v.split([' ', ':']).next())
            else {
                continue;
            };
            let Some((index, d)) =
                declared.iter().enumerate().find_map(|(i, m)| Some((i, m.get(property)?)))
            else {
                continue;
            };
            entry.element = dom::path(&elements, index);
            match d.rank.1 {
                2 => {
                    entry.source = "html".into();
                    entry.line = elements[index].line;
                }
                1 => {
                    let n = sheet_ends.partition_point(|end| *end < d.rank.3);
                    if let Some((name, line)) = origins.get(n) {
                        entry.source = name.chars().take(256).collect();
                        entry.line = *line;
                        if let Some(text) =
                            author_text.get(n.saturating_sub(usize::from(print.is_some())))
                            && let Some(at) = text.find(property)
                        {
                            entry.line += text[..at].matches('\n').count() as u32;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if budget.spent() {
        too_many_styles(&mut diagnostics);
        return Err(diagnostics);
    }
    // Generated text is kept as it is generated and again in the native text it becomes, so it
    // is charged twice; past the budget nothing more is generated.
    let counters = counters::Counters::collect(
        &elements,
        &computed,
        [&before, &marker, &after],
        &mut budget,
        &mut diagnostics,
    );
    // A subtree without boxes has no counter snapshots. Avoid trying to
    // render its generated content and reporting a spurious missing counter.
    let mut hidden = Vec::new();
    if !marker.is_empty() || !before.is_empty() || !after.is_empty() {
        hidden.reserve(elements.len());
        for (index, element) in elements.iter().enumerate() {
            hidden.push(
                computed[index].display() == "none"
                    || element.parent.is_some_and(|parent| hidden[parent]),
            );
        }
    }
    let mut pseudo = build::PseudoStyles::default();
    for (&(kind, index), style) in virtual_children.iter().zip(pseudo_styles) {
        let element = &elements[index];
        if kind == 0 && (computed[index].display() != "list-item" || hidden[index]) {
            continue;
        }
        let content = pseudo_rules[kind][index]
            .get("content")
            .filter(|_| !budget.spent())
            .and_then(|content| {
                // An explicit none suppresses the marker. An absent value or
                // normal still falls back to list-style-type.
                if kind == 0 && content.value.trim().eq_ignore_ascii_case("none") {
                    return Some(build::Generated::Text(String::new()));
                }
                build::generated_content(
                    &content.value,
                    element,
                    smart_pagination,
                    &mut diagnostics,
                    |token| counters.render(token, element, index, false),
                )
            })
            .and_then(build::Generated::into_text);
        budget.charge(content.as_ref().map_or(0, |text| 2 * text.len()));
        let target = match kind {
            0 => &mut pseudo.marker,
            1 => &mut pseudo.first_letter,
            _ => &mut pseudo.first_line,
        };
        target.insert(index, (style, content));
    }
    let font_size = elements
        .iter()
        .position(|element| element.name == "html")
        .map_or(12.0, |root| computed[root].font_size);
    build::show_marked_controls(&elements, &mut computed, [&before, &after], font_size);
    if !smart_pagination {
        build::suppress_invisible(&elements, &mut computed);
    }
    let generated = |after: bool,
                     declared: Vec<css::Shared<Declared>>,
                     budget: &mut css::StyleBudget,
                     diagnostics: &mut Diagnostics|
     -> Vec<Option<build::Generated>> {
        if declared.is_empty() {
            return (0..elements.len()).map(|_| None).collect();
        }
        declared
            .into_iter()
            .zip(&elements)
            .enumerate()
            .map(|(index, (declared, element))| {
                let text = declared
                    .get("content")
                    .filter(|_| !hidden[index] && !budget.spent())
                    .and_then(|content| {
                        build::generated_content(
                            &content.value,
                            element,
                            smart_pagination,
                            diagnostics,
                            |token| counters.render(token, element, index, after),
                        )
                    });

                let keyword = |name: &str| declared.get(name).map(|d| css::keyword(d.value.trim()));
                let text =
                    if matches!(keyword("visibility").as_deref(), Some("hidden" | "collapse"))
                        || keyword("content-visibility").as_deref() == Some("hidden")
                        || declared.get("opacity").is_some_and(|v| build::transparent(&v.value))
                    {
                        text.and_then(build::Generated::into_text).map(build::Generated::Hidden)
                    } else if !smart_pagination && let Some(build::Generated::Text(value)) = text {
                        let mut value =
                            build::transform(keyword("text-transform").as_deref(), &value);
                        let flex = matches!(
                            computed[index].display(),
                            "flex" | "inline-flex" | "grid" | "inline-grid"
                        );
                        if flex {
                            value = value.trim().to_owned();
                        }
                        let block = !flex
                            && !value.is_empty()
                            && matches!(
                                keyword("display").as_deref(),
                                Some("block" | "flex" | "grid" | "flow-root")
                            );
                        let preserve = matches!(
                            keyword("white-space").as_deref(),
                            Some("pre" | "pre-wrap" | "pre-line" | "break-spaces")
                        );
                        if block || (preserve && value.contains('\n')) {
                            use build::GeneratedPart::{Break, Text};
                            let mut parts = Vec::new();
                            if block && after {
                                parts.push(Break);
                            }
                            if preserve {
                                for (i, line) in value.split('\n').enumerate() {
                                    if i > 0 {
                                        parts.push(Break);
                                    }
                                    parts.push(Text(line.to_owned()));
                                }
                            } else {
                                parts.push(Text(value));
                            }
                            if block && !after {
                                parts.push(Break);
                            }
                            Some(build::Generated::Parts(parts))
                        } else {
                            Some(build::Generated::Text(value))
                        }
                    } else {
                        text
                    };
                budget.charge(text.as_ref().map_or(0, |text| 2 * text.size()));
                text
            })
            .collect()
    };
    let asked = [columns::generated(&before), columns::generated(&after)];
    let hollow = [margins::hollow(&before), margins::hollow(&after)];
    let before = generated(false, before, &mut budget, &mut diagnostics);
    let mut clears_floats: Vec<Option<&'static str>> = vec![None; elements.len()];
    for (clear, style) in clears_floats.iter_mut().zip(&after) {
        *clear = style.get("clear").and_then(|clear| {
            ["left", "right", "both"]
                .into_iter()
                .find(|side| clear.value.trim().eq_ignore_ascii_case(side))
        });
    }
    let after = generated(true, after, &mut budget, &mut diagnostics);
    for (clear, content) in clears_floats.iter_mut().zip(&after) {
        if content.is_none() {
            *clear = None;
        }
    }

    if budget.spent() {
        too_many_styles(&mut diagnostics);
        return Err(diagnostics);
    }

    let root_size = elements
        .iter()
        .position(|element| element.name == "html")
        .map_or(12.0, |root| computed[root].font_size);
    let mut fonts: Vec<Value> =
        request.get("fonts").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut known: Vec<String> =
        families.iter().map(|family| family.to_ascii_lowercase()).collect();

    for font in &fonts {
        if let Some(family) = font.get("family").and_then(Value::as_str) {
            known.push(family.to_ascii_lowercase());
        }
    }

    let web_faces: Vec<_> = splits.iter().flat_map(|split| &split.fonts).collect();
    for face in &web_faces {
        if let Some(name) = descriptor(face, "font-family") {
            known.push(name.trim().trim_matches(['\'', '"']).to_ascii_lowercase());
        }
    }

    let pages: Vec<&css::PageRule> = splits.iter().flat_map(|split| &split.pages).collect();
    let ordinary_rules: Vec<_> =
        pages.iter().copied().filter(|rule| rule.selector.is_global()).collect();
    let page = page_box(&ordinary_rules, root_size, &mut diagnostics);
    // A printing browser's viewport is the page area: `100vh` is as tall as it.
    let area = (
        page.width - page.margins[1] - page.margins[3],
        page.height - page.margins[0] - page.margins[2],
    );
    if print.is_some_and(|opts| !opts.backgrounds) {
        for style in &mut computed {
            for key in ["background-color", "background-image", "-pressjet-attached-background"] {
                if style.values.contains_key(key) {
                    style.values.remove(key);
                }
            }
        }
    }
    let styles = computed.iter_mut().chain(
        [&mut pseudo.marker, &mut pseudo.first_letter, &mut pseudo.first_line]
            .into_iter()
            .flat_map(|styles| styles.values_mut().map(|(style, _)| style)),
    );
    for style in styles {
        // Looking up viewport units must not detach a shared style.
        let changes: Vec<_> = style
            .values
            .iter()
            .filter_map(|(key, value)| {
                css::resolve_viewport(value, area.0, area.1).map(|v| (key.clone(), v))
            })
            .collect();
        if !changes.is_empty() {
            style.values.extend(changes);
        }
    }
    // Named pages may be of other widths.
    let named_pages =
        computed.iter().any(|style| style.get("page").is_some_and(|name| name != "auto"));
    let page_width = (!named_pages).then_some(area.0);
    calc::resolve(&elements, &mut computed, page_width, root_size, &mut diagnostics);
    let body = elements.iter().position(|element| element.name == "body");
    let body_scale = if let Some(body) = body {
        let scale = build::fit_print_body(
            &mut computed[body],
            &declared[body],
            root_size,
            page.width - page.margins[1] - page.margins[3],
            page.height - page.margins[0] - page.margins[2],
        );
        if scale < 1.0 {
            build::scale_print_body(&elements[body..], &mut computed[body..], scale);
        }
        scale
    } else {
        1.0
    };
    if quirks {
        // The default margins at the edges of the body and of each table cell are dropped.
        let containers: Vec<usize> = (0..elements.len())
            .filter(|&index| {
                Some(index) == body
                    || (matches!(elements[index].name.as_str(), "td" | "th")
                        && computed[index].get("display") == Some("table-cell"))
            })
            .collect();
        for container in containers {
            for edge in [build::Edge::Top, build::Edge::Bottom] {
                build::discard_quirky_margins(
                    container,
                    edge,
                    &elements,
                    &declared,
                    &before,
                    &mut computed,
                );
            }
        }
    }
    // A scaled body's lengths are the scale's.
    if !named_pages && body_scale == 1.0 {
        let page_width = page.width - page.margins[1] - page.margins[3];
        margins::resolve_percentages(&elements, &mut computed, page_width, root_size);
    }
    // In quirks mode Chromium makes a grid body at least as tall as the page area: its `auto`
    // rows stretch to fill it. The document's `splitMinHeight` keeps that height to the first
    // page when the content is taller.
    if quirks
        && !named_pages
        && body_scale == 1.0
        && let Some(body) = body
        && let Some(least) = quirky_body_height(&elements, &computed, body, &page, root_size)
    {
        computed[body].values.insert("min-height".into(), format!("{least}pt"));
    }
    margins::collapse(
        &margins::Styles {
            elements: &elements,
            declared: &declared,
            before: &before,
            after: &after,
            hollow: &hollow,
            root_size,
        },
        &mut computed,
    );
    let mut notes = HashMap::new();
    let mut footnote_count = 0;
    let mut endnote_count = 0;
    for (index, style) in computed.iter().enumerate() {
        if matches!(style.get("float"), Some("footnote" | "endnote"))
            && std::iter::successors(Some(index), |&i| elements[i].parent)
                .all(|i| computed[i].get("display") != Some("none"))
        {
            if std::iter::successors(elements[index].parent, |&i| elements[i].parent)
                .any(|i| matches!(computed[i].get("float"), Some("footnote" | "endnote")))
            {
                diagnostics.error(
                    "unsupported_footnote",
                    "a footnote cannot contain another footnote".into(),
                    "Move the inner note into the body text.",
                );
                return Err(diagnostics);
            }
            let count = if style.get("float") == Some("endnote") {
                &mut endnote_count
            } else {
                &mut footnote_count
            };
            *count += 1;
            notes.insert(index, *count);
        }
    }
    let note_styles = |endnote: bool, marker: bool, budget: &mut css::StyleBudget| {
        if (endnote && endnote_count == 0) || (!endnote && footnote_count == 0) {
            return Vec::new();
        }
        let mut declarations = vec![css::Shared::default(); elements.len()];
        let mut order = 0;
        for sheet in &rewritten {
            let rules = match (endnote, marker) {
                (false, false) => &sheet.footnote_call,
                (false, true) => &sheet.footnote_marker,
                (true, false) => &sheet.endnote_call,
                (true, true) => &sheet.endnote_marker,
            };
            if !rules.is_empty() {
                sheets::apply(rules, |sheet| {
                    css::cascade(
                        smart_pagination,
                        sheet,
                        1,
                        &element_index,
                        &mut declarations,
                        &mut order,
                        budget,
                    )
                });
            }
        }
        declarations
    };
    let note_calls = note_styles(false, false, &mut budget);
    let note_markers = note_styles(false, true, &mut budget);
    let endnote_calls = note_styles(true, false, &mut budget);
    let endnote_markers = note_styles(true, true, &mut budget);
    if budget.spent() {
        too_many_styles(&mut diagnostics);
        return Err(diagnostics);
    }
    let html_index = elements.iter().position(|element| element.name == "html");
    let mut running = HashMap::<String, Vec<usize>>::new();
    for (index, style) in computed.iter().enumerate() {
        let Some(name) = style
            .get("position")
            .and_then(|value| paged::function(value, "running"))
            .map(str::trim)
        else {
            continue;
        };
        if std::iter::successors(Some(index), |&index| elements[index].parent)
            .all(|ancestor| computed[ancestor].get("display") != Some("none"))
        {
            running.entry(name.to_owned()).or_default().push(index);
        }
    }
    let dynamic_running = pages
        .iter()
        .flat_map(|rule| &rule.boxes)
        .flat_map(|(_, declarations)| declarations)
        .filter(|(key, _)| key == "content")
        .filter_map(|(_, value)| paged::running_element(css::importance(value).0))
        .filter_map(|(name, mode)| {
            let sources = running.get(name)?;
            (sources.len() > 1 || mode.is_some()).then_some(sources)
        })
        .flatten()
        .copied()
        .collect();
    if let Some(recording) = recording.as_deref_mut() {
        recording.lap("css");
    }
    let rendered_targets: crate::hash::HashSet<_> = before
        .iter()
        .chain(&after)
        .filter_map(|value| match value {
            Some(build::Generated::Parts(parts)) => Some(parts),
            _ => None,
        })
        .flatten()
        .filter_map(|part| match part {
            build::GeneratedPart::Target(id, ..) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut anchor_ids = HashMap::new();
    for (index, id) in elements
        .iter()
        .enumerate()
        .filter_map(|(index, element)| element.attribute("id").map(|id| (index, id)))
    {
        let first = *anchor_ids.entry(id).or_insert(index);
        if rendered_targets.contains(id) {
            if first != index {
                diagnostics.warn("duplicate_generated_destination",
                    "a generated reference points to a repeated HTML id".into(),
                    "Give each referenced element a unique id. References use the first occurrence.");
            } else if computed[index].get("visibility") == Some("hidden") {
                diagnostics.warn(
                    "hidden_generated_destination",
                    "a generated reference points to an invisible HTML element".into(),
                    "Use a rendered heading or caption as the destination.",
                );
            }
        }
    }
    let floats = float::any(&computed);
    let places =
        columns::places(&elements, &computed, &declared, &before, root_size, &mut diagnostics);
    for ((side, content), asked) in
        [("::before", &before), ("::after", &after)].into_iter().zip(asked)
    {
        columns::report_generated(
            side,
            asked,
            content,
            &computed,
            places.as_deref(),
            &mut diagnostics,
        );
    }
    columns::report_rules(&elements, &computed, root_size, &mut diagnostics);
    let contexts: Vec<bool> = computed
        .iter()
        .zip(&declared)
        .enumerate()
        .map(|(index, (style, declared))| {
            floats
                && (float::makes_context(style, declared)
                    // Columns hold their floats, and sit beside those around them.
                    || places.as_ref().is_some_and(|places| {
                        places[index].container != columns::Container::None
                    }))
        })
        .collect();
    drop(declared);
    drop(rewritten);
    drop(element_index);
    let mut context = Context {
        elements: &elements,
        computed: &computed,
        images: &images,
        image_references,
        readable: readable.filter(|_| missing != "error"),
        checked_images: HashMap::new(),
        diagnostics: &mut diagnostics,
        root_size,
        families: &known,
        before: &before,
        after: &after,
        clears_floats: &clears_floats,
        floats,
        contexts: &contexts,
        places: places.as_deref(),
        left_columns: Vec::new(),
        in_columns: false,
        item_notes: Default::default(),
        running: &running,
        dynamic_running,
        notes: &notes,
        note_calls: &note_calls,
        note_markers: &note_markers,
        endnote_calls: &endnote_calls,
        endnote_markers: &endnote_markers,
        initial_page_margins: page.margins,
        initial_page_area: [
            page.width - page.margins[1] - page.margins[3],
            page.height - page.margins[0] - page.margins[2],
        ],
        initial_positioned: Default::default(),
        last_before_content: body
            .map_or(usize::MAX, |body| build::last_before_content(&elements, &computed, body)),
        labels: build::field_labels(&elements),
        radios: build::radio_options(&elements),
        static_forms,
        smart_pagination,
        missing,
        field_names: Default::default(),
        anchor_ids,
        placed_floats: Default::default(),
        in_note: false,
        clamped: Default::default(),
        svg_rasters: svg::Rasters::new(&elements),
        list_numbers: std::cell::OnceCell::new(),
        grid_areas: Default::default(),
        box_styles: Default::default(),
        sources: recording.is_some(),
        pseudo: &pseudo,
    };
    let built = build::NodeBudget::start(node_limit);
    let named = computed.iter().any(|style| style.get("page").is_some_and(|name| name != "auto"));
    let variants = ordinary_rules.len() != pages.len();
    let mut ordinary = if !named && !variants {
        margin_boxes(&ordinary_rules, &page, root_size, &computed, html_index, &mut context)
    } else {
        Vec::new()
    };
    context.root_size *= body_scale;
    context.left_columns.push(Vec::new());
    context.in_columns = places
        .as_ref()
        .zip(html_index)
        .is_some_and(|(places, root)| places[root].container == columns::Container::Columns);
    let mut content = body.and_then(|index| context.block(index)).map(|(content, _)| content);
    let left = context.left_columns.pop().unwrap_or_default();
    context.in_columns = false;
    context.root_size = root_size;
    // The root has no box of its own here: its columns are a view around the body's.
    if let Some(root) = html_index
        && places
            .as_ref()
            .is_some_and(|places| places[root].container == columns::Container::Columns)
        && (content.is_some() || !left.is_empty())
    {
        let style = Map::from_iter([("style".into(), json!({ "display": "block" }))]);
        let mut columned = build::node("view", style, content.take().into_iter().collect());

        context.set_columns(root, &mut columned);
        if !left.is_empty() {
            columns::inner(&mut columned, true, left);
        }
        content = Some(columned);
    }

    // The root's own margins and padding are a box around the body's, which no margin of the body
    // collapses through.
    if let Some(root) = html_index
        && !named
        && let Some(inner) = content.take()
    {
        let style = &computed[root];
        let mut boxed = Map::from_iter([("display".into(), json!("block"))]);
        for side in ["top", "right", "bottom", "left"] {
            for (property, native) in [("margin", "margin"), ("padding", "padding")] {
                let points = style
                    .get(&format!("{property}-{side}"))
                    .and_then(|value| css::length(value, style.font_size, root_size));
                if let Some(css::Length::Points(points)) = points
                    && points != 0.0
                {
                    let mut name = side.to_owned();
                    name[..1].make_ascii_uppercase();
                    boxed.insert(format!("{native}{name}"), json!(points));
                }
            }
        }
        content = Some(if boxed.len() > 1 {
            let style = Map::from_iter([("style".into(), Value::Object(boxed))]);
            build::node("view", style, vec![inner])
        } else {
            inner
        });
    }

    let mut sources = if named {
        content.map_or_else(
            || vec![(String::new(), None)],
            |body| {
                paged::split_named(body, "")
                    .into_iter()
                    .map(|(name, body)| (name, Some(body)))
                    .collect()
            },
        )
    } else {
        vec![(String::new(), content)]
    };
    if endnote_count > 0 {
        let title = html_index
            .and_then(|index| elements[index].attribute("data-endnote-title"))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or("Notes");
        let heading = build::node(
            "text",
            Map::from_iter([
                ("role".into(), json!("heading")),
                ("level".into(), json!(1)),
                ("style".into(), json!({ "fontWeight": 700, "fontSize": 16, "marginBottom": 8 })),
            ]),
            vec![json!(title)],
        );
        let notes =
            build::node("view", Map::from_iter([("endnoteArea".into(), json!(true))]), Vec::new());
        let body = build::node("view", Map::new(), vec![heading, notes]);
        sources.push(("endnotes".to_owned(), Some(body)));
    }
    let mut page_nodes = Vec::new();
    let mut page_widths = Vec::new();
    // An unchanged @page profile can reuse the compiled stationery. Different physical
    // sections keep their own page size and their own copy of the page margins.
    for (index, (name, body)) in sources.into_iter().enumerate() {
        let mut eligible: Vec<_> =
            pages.iter().copied().filter(|rule| rule.selector.matches(&name, 0)).collect();
        eligible.sort_by_key(|rule| rule.selector.specificity());
        let page = if named || endnote_count > 0 {
            page_box(&eligible, root_size, context.diagnostics)
        } else {
            page.clone()
        };
        let (mut children, geometry) = if variants {
            selected_margin_boxes(
                &pages,
                &name,
                &page,
                root_size,
                &computed,
                html_index,
                &mut context,
            )
        } else if named || index > 0 {
            (
                margin_boxes(
                    &ordinary_rules,
                    &page,
                    root_size,
                    &computed,
                    html_index,
                    &mut context,
                ),
                Vec::new(),
            )
        } else {
            (std::mem::take(&mut ordinary), Vec::new())
        };
        if footnote_count > 0 {
            children.push(paged::footnote_area(&eligible, root_size));
        }
        if index == 0 {
            children.append(&mut context.initial_positioned[0]);
        }
        if let Some(body) = body {
            children.push(body);
        }
        if index == 0 {
            children.append(&mut context.initial_positioned[1]);
        }

        let mut style = Map::from_iter([
            ("paddingTop".into(), json!(page.margins[0])),
            ("paddingRight".into(), json!(page.print_padding(smart_pagination)[1])),
            ("paddingBottom".into(), json!(page.margins[2])),
            ("paddingLeft".into(), json!(page.margins[3])),
            ("display".into(), json!("block")),
        ]);
        if let Some(root) = html_index {
            inherit_root(&computed[root], root_size, &mut style);
        }
        let mut properties =
            Map::from_iter([("size".into(), json!(page.size)), ("style".into(), json!(style))]);
        if !geometry.is_empty() {
            properties.insert("pageGeometry".into(), Value::Array(geometry));
        }
        if let Some(reset) = page_counter_reset(&eligible, context.diagnostics) {
            properties.insert("pageReset".into(), json!(reset));
        }
        page_nodes.push(build::node("page", properties, children));
        page_widths.push(page.width);
    }

    if built.spent() {
        context.diagnostics.error(
            "html_too_large",
            "the HTML makes more layout nodes than the node limit allows".into(),
            "Split the document into several renders.",
        );
        return Err(diagnostics);
    }
    drop(built);
    if context.item_notes.get() {
        for (page, width) in page_nodes.iter_mut().zip(page_widths) {
            build::settle_item_notes(page, width.into());
        }
    }
    context.report_unclamped();
    if context.floats && float::limit(&mut page_nodes) > 0 {
        context.diagnostics.warn(
            "ignored_css",
            format!(
                "the property float has no effect past {} floats in one block formatting context",
                float::MAXIMUM_FLOATS
            ),
            "Put groups of floats in boxes with display: flow-root, or use flex or grid for them.",
        );
    }
    if computed.iter().enumerate().any(|(index, style)| {
        style.get("float").is_some_and(|value| value != "none")
            && !context.placed_floats.contains(&index)
    }) {
        context.diagnostics.warn(
            "ignored_css",
            "the property float has no effect here: a box floats only in block flow, written before the text of its line".into(),
            "Move the floated element before the paragraph's text, or use flex or grid for these elements.",
        );
    }

    let mut document = Map::new();
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        document.insert("title".into(), Value::String(title));
    }

    let lang = request.get("lang").and_then(Value::as_str).map(str::to_owned).or_else(|| {
        html_index.and_then(|root| elements[root].attribute("lang")).map(str::to_owned)
    });

    if let Some(lang) = lang.filter(|lang| !lang.is_empty()) {
        document.insert("lang".into(), Value::String(lang));
    }

    let mut conformance = Vec::new();

    match request.get("profile").and_then(Value::as_str) {
        Some(name @ ("pdf-ua-1" | "pdf-ua-2")) => conformance.push(json!(name)),
        Some(name @ ("pdf-a-2b" | "pdf-a-3b" | "pdf-a-4" | "pdf-a-4f")) => {
            conformance.push(json!(name))
        }
        Some("standard") | None => {}
        Some(other) => {
            diagnostics_error(context.diagnostics, format!("unknown profile \"{other}\""))
        }
    }

    if let Some(listed) = request.get("conformance") {
        match listed {
            Value::String(_) => conformance.push(listed.clone()),
            Value::Array(names) => conformance.extend(names.iter().cloned()),
            _ => {}
        }
    }

    conformance.dedup();

    if !conformance.is_empty() {
        document.insert("conformance".into(), Value::Array(conformance));
    }

    if let Some(verification) = request.get("verification") {
        document.insert("verification".into(), verification.clone());
    }

    if let Some(files) = request.get("associatedFiles") {
        document.insert("associatedFiles".into(), files.clone());
    }

    if let Some(invoice) = request.get("facturX") {
        document.insert("facturX".into(), invoice.clone());
    }

    if let Some(created) = request.get("created") {
        document.insert("created".into(), created.clone());
    }

    // As Chromium prints, content wider than the page is drawn smaller to fit it.
    document.insert("shrinkToFit".into(), Value::Bool(true));
    // As Chromium does, lines take their fonts' ascent, descent and gap in whole pixels.
    document.insert("lineMetrics".into(), Value::String("pixel".into()));
    // A least height counts once over the pages a box spans, as in Chromium.
    document.insert("splitMinHeight".into(), Value::Bool(true));
    // A flex item's margin at a page break is split, as in Chromium, not dropped.
    document.insert("splitFlexMargins".into(), Value::Bool(true));
    // Balanced columns are an even share of their content tall when it fits, as in Chromium.
    document.insert("evenColumnShare".into(), Value::Bool(true));

    if !smart_pagination {
        document.insert("pagination".into(), json!("chromium"));
    }

    let mut layout = build::node("document", document, page_nodes);

    if let Some(recording) = recording.as_deref_mut() {
        recording.map.nodes = take_sources(&mut layout, &elements);
    }
    let mut body = Map::new();

    body.insert("version".into(), json!(1));
    body.insert("layout".into(), layout);
    let mut body = Value::Object(body);

    if !web_faces.is_empty() {
        for face in used_faces(&web_faces, &body["layout"]) {
            if let Some(font) = font_face(face, &images, &mut diagnostics) {
                fonts.push(font)
            }
        }
    }
    if missing == "browser" {
        let sent = fonts.iter().filter_map(|font| font["family"].as_str());
        let available: Vec<&str> = families.iter().map(String::as_str).chain(sent).collect();
        for list in end_font_lists(&mut body["layout"], &available) {
            build::warn_substituted(&mut diagnostics, &list, "serif");
        }
    }
    if !fonts.is_empty() {
        body["fonts"] = Value::Array(fonts);
    }

    if diagnostics.has_errors() {
        return Err(diagnostics);
    }
    if let Some(recording) = recording {
        recording.lap("htmlBuild");
    }

    Ok(Compiled { body, diagnostics })
}

/// Ends each font list that names no available family with `serif`, the standard font a browser
/// falls back to, and returns those lists.
fn end_font_lists(layout: &mut Value, available: &[&str]) -> BTreeSet<String> {
    let mut ended = BTreeSet::new();
    let mut pending = vec![layout];

    while let Some(value) = pending.pop() {
        match value {
            Value::Object(fields) => {
                if let Some(Value::String(list)) = fields.get_mut("fontFamily")
                    && !list.split(',').any(|name| build::family_exists(name, available))
                {
                    ended.insert(list.clone());
                    list.push_str(", serif");
                }
                pending.extend(fields.values_mut());
            }
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }

    ended
}

/// Removes the element each node of `layout` was built for and lists every node in document
/// order, with its parent and that element.
fn take_sources(layout: &mut Value, elements: &[dom::Element]) -> Vec<SourceNode> {
    let mut nodes = Vec::new();
    let mut pending = vec![(layout, None)];

    while let Some((value, parent)) = pending.pop() {
        let Value::Object(node) = value else { continue };
        let position = nodes.len() as u32;
        let index = node
            .shift_remove(build::SOURCE)
            .and_then(|i| i.as_u64().map(|i| i as usize))
            .filter(|i| *i < elements.len());
        let path = index.map(|i| dom::path(elements, i));
        let element =
            index.map(|i| &elements[i]).map(|element| (element.line, element.name.clone()));

        nodes.push(SourceNode { parent, element, path });
        if let Some(Value::Array(children)) = node.get_mut("children") {
            // Pushed in reverse so the nodes are listed in document order.
            pending.extend(
                children
                    .iter_mut()
                    .enumerate()
                    .rev()
                    .filter(|(_, child)| child.is_object())
                    .map(|(index, child)| (child, Some((position, index as u32)))),
            );
        }
    }

    nodes
}

fn diagnostics_error(diagnostics: &mut Diagnostics, message: String) {
    diagnostics.error(
        "invalid_request",
        message,
        "Use standard, pdf-ua-1, pdf-ua-2, pdf-a-2b, pdf-a-3b, pdf-a-4 or pdf-a-4f.",
    );
}

/// The text properties of the root element, set on the page so everything inherits them.
fn inherit_root(root: &Computed, root_size: f32, style: &mut Map<String, Value>) {
    style.insert("fontSize".into(), json!((root.font_size * 1000.0).round() / 1000.0));

    if let Some(family) = root.get("font-family") {
        let list: Vec<&str> =
            family.split(',').map(|name| name.trim().trim_matches(['"', '\''])).collect();

        style.insert("fontFamily".into(), Value::String(list.join(", ")));
    }

    if let Some(color) = root.get("color") {
        style.insert("color".into(), json!(color));
    }

    // As in a browser, a word too wide for its line overflows unless CSS lets it break.
    style.insert("overflowWrap".into(), json!(build::overflow_wrap(root)));

    // What the body and the page's margin boxes inherit from the root, whose only box is the page.
    for (key, value) in build::own_text_style(root, root_size) {
        style.entry(key).or_insert(value);
    }
}

/// The page size and margins `@page` sets, in points: top, right, bottom, left.
#[derive(Clone, PartialEq)]
struct PageBox {
    size: String,
    width: f32,
    height: f32,
    margins: [f32; 4],
    clip_width: f32,
}

impl PageBox {
    // Layout uses whole CSS pixels, but the print clip retains the
    // fractional width. Send the unsnapped trailing inset to the paginator.
    fn print_padding(&self, smart: bool) -> [f32; 4] {
        let mut padding = self.margins;
        if !smart && self.clip_width > 0. {
            padding[1] = (self.width - padding[3] - self.clip_width).max(0.);
        }
        padding
    }
}

fn page_box(pages: &[&css::PageRule], root_size: f32, diagnostics: &mut Diagnostics) -> PageBox {
    // Chromium's default print margins: 1 cm, which its print settings keep in whole points.
    let mut page = PageBox {
        size: "LETTER".into(),
        width: 612.0,
        height: 792.0,
        margins: [28.0; 4],
        clip_width: 0.,
    };

    // Expand shorthands in cascade order so each side keeps its own priority.
    for priority in [false, true] {
        for (name, value) in pages.iter().flat_map(|rule| &rule.declarations) {
            let (value, important) = css::importance(value);
            if important != priority {
                continue;
            }
            if name == "size" {
                match page_size(value) {
                    Some((size, width, height)) => {
                        page.size = size;
                        page.width = width;
                        page.height = height;
                    }
                    None => diagnostics.warn("ignored_css", format!("the page size {value} is not understood"), "Use a named size (A4, Letter, Legal, A5), with landscape if needed, or two lengths."),
                }

                continue;
            }

            for (name, value) in css::expand(name, value) {
                let side = ["margin-top", "margin-right", "margin-bottom", "margin-left"]
                    .iter()
                    .position(|side| *side == name);

                if let (Some(side), Some(Length::Points(points))) =
                    (side, css::length(&value, root_size, root_size))
                {
                    page.margins[side] = points;
                }
            }
        }
    }

    page.clip_width = page.width - page.margins[1] - page.margins[3];
    snap_margins(&mut page);

    page
}

/// Puts the content of a page on whole CSS pixels, as Chromium prints it: its corner on the
/// nearest pixel, and its width and height rounded up, as far as the page goes.
fn snap_margins(page: &mut PageBox) {
    const PIXEL: f32 = 0.75;
    // An allowance for lengths written in points, inches or millimetres.
    const SLACK: f32 = 0.01;

    let [top, right, bottom, left] = page.margins;
    let snapped = |length: f32, start: f32, end: f32, content: f32| {
        if start < 0.0 || end < 0.0 || content <= 0.0 {
            return (start, end);
        }
        let start = (start / PIXEL + 0.5 + SLACK / 2.0).floor() * PIXEL;
        let content = (content / PIXEL - SLACK).ceil() * PIXEL;

        (start, (((length - start - content) * 1000.0).round() / 1000.0).max(0.0))
    };
    // Blink converts the page and its CSS insets to layout units before
    // rounding the fragmentainer up to a whole pixel. Fractional margins
    // can leave one extra unit and therefore one extra pixel per page.
    const UNIT: f32 = PIXEL / 64.;
    let extent = (page.height / UNIT).round() * UNIT;
    // Snap the available space only. Resolve the trailing inset against
    // the physical page, so filling a fractional sheet leaves zero padding.
    let height = extent - (top / UNIT).floor() * UNIT - (bottom / UNIT).floor() * UNIT;
    let (top, bottom) = snapped(page.height, top, bottom, height);
    let (left, right) = snapped(page.width, left, right, page.width - left - right);

    page.margins = [top, right, bottom, left];
}

/// A CSS page size as the native `size`, with its width and height in points.
fn page_size(value: &str) -> Option<(String, f32, f32)> {
    let parts: Vec<String> = value.split_whitespace().map(str::to_ascii_lowercase).collect();
    let landscape = parts.iter().any(|part| part == "landscape");
    let named = parts.iter().find_map(|part| {
        Some(match part.as_str() {
            "letter" => ("LETTER", 612.0, 792.0),
            "a4" => ("A4", 595.28, 841.89),
            "legal" => ("LEGAL", 612.0, 1008.0),
            "a5" => ("A5", 419.53, 595.28),
            _ => return None,
        })
    });

    if let Some((name, width, height)) = named {
        let (width, height) = if landscape { (height, width) } else { (width, height) };
        let size = if landscape { format!("{name} landscape") } else { name.to_owned() };

        return Some((size, width, height));
    }

    let lengths: Vec<f32> = parts
        .iter()
        .filter_map(|part| match css::length(part, 12.0, 12.0) {
            Some(Length::Points(points)) if points > 0.0 => Some(points),
            _ => None,
        })
        .collect();

    match lengths.as_slice() {
        [side] => Some((format!("{side} {side}"), *side, *side)),
        [width, height, ..] => Some((format!("{width} {height}"), *width, *height)),
        _ => None,
    }
}

/// The text of a `content` value: strings with their escapes, and the page counters as
/// `{pageNumber}` and `{totalPages}`.
/// The text of a margin box's `content`, its strings written as `case`, a `text-transform`, asks,
/// and whether it has a page counter.
fn content_text(value: &str, case: Option<&str>) -> (String, bool) {
    let mut text = String::new();
    let mut counted = false;
    let mut rest = value.trim();

    while !rest.is_empty() {
        if let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let start = text.len();
            let mut characters = rest[1..].char_indices();
            let mut end = rest.len();

            while let Some((index, character)) = characters.next() {
                if character == quote {
                    end = index + 2;
                    break;
                }

                if character == '\\' {
                    let hex: String = rest[1 + index + 1..]
                        .chars()
                        .take_while(char::is_ascii_hexdigit)
                        .take(6)
                        .collect();

                    if hex.is_empty() {
                        if let Some((_, escaped)) = characters.next() {
                            text.push(escaped);
                        }
                    } else {
                        if let Some(character) =
                            u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                        {
                            text.push(character);
                        }

                        for _ in 0..hex.len() {
                            characters.next();
                        }

                        // One space after the escape belongs to it.
                        if rest[1 + index + 1 + hex.len()..].starts_with(' ') {
                            characters.next();
                        }
                    }

                    continue;
                }

                text.push(character);
            }

            let written = build::transform(case, &text[start..]);
            text.replace_range(start.., &written);
            rest = rest[end.min(rest.len())..].trim_start();
        } else if let Some(after) = rest.strip_prefix("counter(") {
            let end = after.find(')').unwrap_or(after.len());

            match after[..end].trim() {
                "page" => text.push_str("{pageNumber}"),
                "pages" => text.push_str("{totalPages}"),
                _ => {}
            }

            counted = true;
            rest = after[(end + 1).min(after.len())..].trim_start();
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());

            rest = rest[end..].trim_start();
        }
    }

    (text, counted)
}

fn page_counter_reset(pages: &[&css::PageRule], diagnostics: &mut Diagnostics) -> Option<u32> {
    let value = pages
        .iter()
        .flat_map(|rule| &rule.declarations)
        .filter(|(name, _)| name == "counter-reset")
        .map(|(_, value)| css::importance(value))
        .max_by_key(|(_, important)| *important)?
        .0;
    let fields: Vec<_> = value.split_whitespace().collect();
    match fields.as_slice() {
        ["none"] => None,
        ["page"] => Some(0),
        ["page", number] => number.parse::<u32>().ok().filter(|number| *number <= 1_000_000),
        _ => {
            diagnostics.warn(
                "ignored_css",
                "invalid page counter reset".into(),
                "Use counter-reset: page with a nonnegative integer.",
            );
            None
        }
    }
}

fn selected_margin_boxes(
    pages: &[&css::PageRule],
    name: &str,
    page: &PageBox,
    root_size: f32,
    computed: &[Computed],
    root: Option<usize>,
    context: &mut Context<'_>,
) -> (Vec<Value>, Vec<Value>) {
    let mut variants: Vec<(Vec<usize>, u64)> = Vec::new();
    for state in paged::PAGE_STATES {
        let mut matched: Vec<_> = pages
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.selector.matches(name, state))
            .collect();
        matched.sort_by_key(|(_, rule)| rule.selector.specificity());
        let selected: Vec<_> = matched.into_iter().map(|(index, _)| index).collect();
        if let Some((_, mask)) = variants.iter_mut().find(|(keys, _)| keys == &selected) {
            *mask |= 1 << state;
        } else {
            variants.push((selected, 1 << state));
        }
    }
    let mut children = Vec::new();
    let mut geometries = Vec::new();
    for (selected, mask) in variants {
        let rules: Vec<_> = selected.iter().map(|&index| pages[index]).collect();
        let mut geometry = page_box(&rules, root_size, context.diagnostics);
        if geometry != *page {
            let content_width = |page: &PageBox| page.width - page.margins[1] - page.margins[3];
            let changing_width = (content_width(&geometry) - content_width(page)).abs() > 0.01;
            if changing_width && (context.smart_pagination || content_width(&geometry) <= 0.) {
                context.diagnostics.warn(
                    "ignored_css",
                    "conditional @page geometry would change the width of fragmented content"
                        .into(),
                    "Use named pages for changes to the printable width.",
                );
                geometry = page.clone();
            } else {
                geometries.push(json!({
                    "mask": mask,
                    "width": geometry.width,
                    "height": geometry.height,
                    "padding": geometry.print_padding(context.smart_pagination),
                }));
            }
        }
        for mut margin in margin_boxes(&rules, &geometry, root_size, computed, root, context) {
            let properties = margin["properties"].as_object_mut().expect("margin properties");
            properties.insert("pageMask".into(), json!(mask));
            // Repeated decorations cannot expose duplicate destinations.
            build::remove_ids(&mut margin);
            children.push(margin);
        }
    }
    (children, geometries)
}

/// The page's margin boxes (`@bottom-left` and the others) as repeated, absolutely placed text.
fn margin_boxes(
    pages: &[&css::PageRule],
    page: &PageBox,
    root_size: f32,
    computed: &[Computed],
    root: Option<usize>,
    context: &mut Context<'_>,
) -> Vec<Value> {
    // Keep the margin layout code out of a first print with no margin rules.
    if pages.iter().all(|rule| rule.boxes.is_empty()) {
        return Vec::new();
    }
    let rule = css::cascade_boxes(pages);
    build_margin_boxes(&[&rule], page, root_size, computed, root, context)
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn build_margin_boxes(
    pages: &[&css::PageRule],
    page: &PageBox,
    root_size: f32,
    computed: &[Computed],
    root: Option<usize>,
    context: &mut Context<'_>,
) -> Vec<Value> {
    let mut boxes = Vec::new();
    let [top, right, bottom, left] = page.margins;

    for rule in pages {
        for (name, declarations) in &rule.boxes {
            if name == "footnote" {
                continue;
            }
            let Some((_, content)) = declarations.iter().rev().find(|(key, _)| key == "content")
            else {
                continue;
            };
            // The last declaration of a property wins, and the root's value is inherited.
            let own = |property: &str| {
                declarations.iter().rev().find(|(key, _)| key == property).map(|(_, v)| v.as_str())
            };
            let inherited = |property: &str| {
                own(property).or_else(|| root.and_then(|root| computed[root].get(property)))
            };
            let case = inherited("text-transform");
            let element = paged::running_element(content);
            if content.trim_start().starts_with("element(") && element.is_none() {
                context.diagnostics.warn(
                    "unsupported_generated_content",
                    "invalid element() in a page margin box".into(),
                    "Use element(name) or specify first, start, last, or first-except.",
                );
                continue;
            }
            let source = element
                .and_then(|(name, _)| context.running.get(name))
                .and_then(|sources| sources.first())
                .copied();
            let dynamic = element
                .filter(|_| source.is_some_and(|index| context.dynamic_running.contains(&index)));
            let running =
                source.filter(|_| dynamic.is_none()).and_then(|index| context.running_block(index));
            let styled_counter = content.contains("counter(")
                && paged::tokens(content).any(|token| {
                    paged::function(token, "counter").is_some_and(|args| args.contains(','))
                });
            let named = if content.contains("string(") || styled_counter {
                let parsed = paged::margin_content(content, case);
                if parsed.is_none() {
                    context.diagnostics.warn(
                        "unsupported_generated_content",
                        "invalid string() or counter() in a page margin box".into(),
                        "Use string(name) or string(name, first | start | last | first-except).",
                    );
                    continue;
                }
                parsed
            } else {
                None
            };
            if paged::tokens(content)
                .any(|part| part.starts_with("target-") || part.starts_with("leader("))
            {
                context.diagnostics.warn(
                    "unsupported_generated_content",
                    "this generated content function is not supported in page margin boxes".into(),
                    "Use a string, string(), or a page counter in the margin box.",
                );
                continue;
            }
            let (text, counted) = content_text(content, case);

            if text.is_empty() && running.is_none() && named.is_none() && dynamic.is_none() {
                continue;
            }

            let (vertical, horizontal) = name.split_once('-').unwrap_or((name, "center"));
            let mut place = Map::new();

            place.insert("position".into(), json!("absolute"));

            match vertical {
                "top" => {
                    place.insert("top".into(), json!(0));
                    place.insert("height".into(), json!(top));
                }
                _ => {
                    place.insert("top".into(), json!(page.height - bottom));
                    place.insert("height".into(), json!(bottom));
                }
            }

            place.insert("left".into(), json!(left));
            place.insert("right".into(), json!(right));
            place.insert("justifyContent".into(), json!("center"));

            let font_size = root.map_or(root_size, |root| computed[root].font_size);
            let mut style = Map::new();

            style.insert(
                "textAlign".into(),
                json!(match horizontal {
                    "left" | "left-top" => "left",
                    "right" | "right-top" => "right",
                    _ => "center",
                }),
            );

            let font = root.map_or(css::FontSize::INITIAL, |root| computed[root].font).child(
                own("font-size"),
                inherited("font-family"),
                root_size,
            );
            if font.points != font_size {
                style.insert("fontSize".into(), json!(font.points));
            }

            for (key, value) in declarations {
                match key.as_str() {
                    "-pressjet-template-padding-left" | "-pressjet-template-padding-right" => {
                        if let Some(Length::Points(pt)) = css::length(value, font_size, root_size) {
                            place.insert(
                                if key.ends_with("left") { "left" } else { "right" }.into(),
                                json!(pt.max(0.)),
                            );
                        }
                    }
                    "font-family" => {
                        let list: Vec<&str> = value
                            .split(',')
                            .map(|name| name.trim().trim_matches(['"', '\'']))
                            .collect();

                        style.insert("fontFamily".into(), Value::String(list.join(", ")));
                    }
                    "color" => {
                        style.insert("color".into(), Value::String(value.clone()));
                    }
                    "font-weight" => {
                        style.insert(
                            "fontWeight".into(),
                            json!(match value.as_str() {
                                "bolder" => "bold",
                                "lighter" => "normal",
                                weight => weight,
                            }),
                        );
                    }
                    "font-style" => {
                        let italic = matches!(value.as_str(), "italic" | "oblique");
                        style.insert(
                            "fontStyle".into(),
                            json!(if italic { "italic" } else { "normal" }),
                        );
                    }
                    "text-align" => {
                        style.insert("textAlign".into(), Value::String(value.clone()));
                    }
                    _ => {}
                }
            }

            let mut properties = Map::new();

            properties.insert("style".into(), Value::Object(style));

            let children = if let Some(parts) = named {
                properties.insert("marginContent".into(), json!(parts));
                Vec::new()
            } else if counted {
                properties.insert("pageNumberText".into(), Value::String(text));
                Vec::new()
            } else {
                vec![Value::String(text)]
            };
            let margin_align = properties["style"]["textAlign"].clone();
            let label = match running {
                Some(mut block) => {
                    if let Some(object) =
                        block["properties"].get_mut("style").and_then(Value::as_object_mut)
                        && !object.contains_key("textAlign")
                        && let Some(align) = properties["style"].get("textAlign")
                    {
                        object.insert("textAlign".into(), align.clone());
                    }

                    block
                }
                None if dynamic.is_some() => Value::Null,
                None => build::native_node("text", properties, children),
            };
            let mut placed = Map::new();

            placed.insert("fixed".into(), Value::Bool(true));
            placed.insert("pageMargin".into(), Value::Bool(true));
            placed.insert("style".into(), Value::Object(place));
            if let Some((name, mode)) = dynamic {
                placed.insert("runningContent".into(), json!([name, mode.unwrap_or("first")]));
                placed.insert("runningAlign".into(), margin_align);
                boxes.push(build::native_node("view", placed, Vec::new()));
            } else {
                boxes.push(build::native_node("view", placed, vec![label]));
            }
        }
    }

    boxes
}

fn descriptor<'a>(face: &'a css::FontFace, key: &str) -> Option<&'a str> {
    face.declarations.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Match faces after cascade and generated content. An unused CSS font must
/// never enter the renderer's decode, licensing or shaping budgets.
fn used_faces<'a>(faces: &[&'a css::FontFace], layout: &Value) -> Vec<&'a css::FontFace> {
    use crate::hash::HashSet;
    let mut wanted = HashSet::default();
    let mut stack = vec![(layout, "", 400u16, false)];
    while let Some((node, family, weight, italic)) = stack.pop() {
        let props = &node["properties"];
        let style = &props["style"];
        let family = style["fontFamily"].as_str().unwrap_or(family);
        let weight = match &style["fontWeight"] {
            Value::Number(n) => n.as_f64().unwrap_or(400.) as u16,
            Value::String(s) => {
                if s == "bold" {
                    700
                } else {
                    s.parse().unwrap_or(400)
                }
            }
            _ => weight,
        };
        let italic = style["fontStyle"].as_str().map_or(italic, |s| s == "italic");
        if node.is_string()
            || props.get("pageNumberText").is_some()
            || node["type"] == "field"
            || node["type"] == "svg"
        {
            wanted.insert((family, weight, italic));
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().map(|child| (child, family, weight, italic)));
        }
    }
    let mut by_name = HashMap::new();
    for (i, face) in faces.iter().enumerate() {
        let Some(name) = descriptor(face, "font-family") else { continue };
        let name = name.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
        let italic = matches!(descriptor(face, "font-style"), Some("italic" | "oblique"));
        let w = descriptor(face, "font-weight").unwrap_or("normal");
        let weight = if w == "bold" {
            700
        } else {
            w.split_whitespace().next().and_then(|v| v.parse::<u16>().ok()).unwrap_or(400)
        };
        by_name.entry(name).or_insert_with(Vec::new).push((i, weight, italic));
    }
    let mut used = vec![false; faces.len()];
    for (list, w, italic) in wanted {
        for name in list.split(',') {
            let Some(options) = by_name.get(&name.trim().to_ascii_lowercase()) else { continue };
            // CSS Fonts weight fallback, including the special 400..500 interval.
            let rank = |&(_, weight, slant): &(usize, u16, bool)| {
                let group = if (400..=500).contains(&w) {
                    if (w..=500).contains(&weight) {
                        0
                    } else if weight < w {
                        1
                    } else {
                        2
                    }
                } else {
                    u8::from(if w < 400 { weight > w } else { weight < w })
                };
                (slant != italic, group, w.abs_diff(weight))
            };
            if let Some(best) = options.iter().map(rank).min() {
                for opt in options {
                    if rank(opt) == best {
                        used[opt.0] = true;
                    }
                }
            }
        }
    }
    faces.iter().zip(used).filter_map(|(face, keep)| keep.then_some(*face)).collect()
}

/// A `@font-face` rule as a request font, when its source is embedded or attached.
fn font_face(
    face: &css::FontFace,
    images: &HashMap<&str, &str>,
    diagnostics: &mut Diagnostics,
) -> Option<Value> {
    let get = |name: &str| {
        face.declarations.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    };
    let family = get("font-family")?.trim().trim_matches(['"', '\'']).to_owned();
    let source = get("src")?;
    let url = source.split("url(").nth(1)?.split(')').next()?.trim().trim_matches(['"', '\'']);
    let data = if let Some((_, data)) = url.split_once(";base64,") {
        data.to_owned()
    } else if let Some(data) = images.get(url) {
        (*data).to_owned()
    } else {
        diagnostics.warn(
            "missing_resource",
            format!("the font file {url} of {family} is not attached"),
            "Embed it as a data: URL, attach it under images with the same name, or install the font on the server.",
        );

        return None;
    };
    let mut font = Map::new();

    font.insert("family".into(), Value::String(family));
    font.insert("src".into(), Value::String(data));

    let mut font = Value::Object(font);

    if let Some(weight) = get("font-weight") {
        let weight = match weight.trim() {
            "bold" => 700.0,
            "normal" => 400.0,
            number => number.split_whitespace().next()?.parse().ok()?,
        };

        font["weight"] = json!(weight);
    }

    if let Some(style) = get("font-style") {
        font["style"] = json!(if style.contains("italic") || style.contains("oblique") {
            "italic"
        } else {
            "normal"
        });
    }

    Some(font)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{Map, Value, json};

    use super::{compile, content_text, page_size};
    use crate::css::{Length, expand, length};

    fn compiled(html: &str) -> (Value, Vec<String>) {
        let request = json!({ "version": 1, "html": html });
        let families: Vec<String> =
            ["Helvetica", "Times-Roman", "Courier", "Archivo"].map(str::to_owned).to_vec();
        let request = request.as_object().expect("an object");
        let result = compile(request, &families).expect("compiles");
        // Recording sources leaves the body as it is, byte for byte.
        let (mapped, _) = super::compile_with_sources(request, &families, &HashMap::new(), None)
            .expect("compiles with sources");

        assert_eq!(mapped.body.to_string(), result.body.to_string());
        let codes = result
            .diagnostics
            .list
            .iter()
            .map(|entry| format!("{}: {}", entry.code, entry.message))
            .collect();

        (result.body, codes)
    }

    fn find<'a>(value: &'a Value, found: &mut Vec<&'a Value>, wanted: &dyn Fn(&Value) -> bool) {
        if wanted(value) {
            found.push(value);
        }

        if let Some(children) = value.get("children").and_then(Value::as_array) {
            for child in children {
                find(child, found, wanted);
            }
        }
    }

    fn all<'a>(body: &'a Value, wanted: &dyn Fn(&Value) -> bool) -> Vec<&'a Value> {
        let mut found = Vec::new();

        find(&body["layout"], &mut found, wanted);
        found
    }

    /// The thread stack the compiler must work on, whatever the embedding application's threads
    /// have: far below the 2 MiB default of spawned threads.
    const SMALL_STACK: usize = 256 << 10;

    /// Compiles on a thread with a stack of known size, so a walk that recurses with the nesting
    /// of the markup fails here instead of depending on the stack of the test runner.
    fn compile_on_small_stack(html: String, stack: usize) -> Result<Value, Vec<&'static str>> {
        std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || {
                let request = json!({ "version": 1, "html": html });
                let families: Vec<String> =
                    ["Helvetica", "Times-Roman", "Courier", "Archivo"].map(str::to_owned).to_vec();

                match compile(request.as_object().expect("an object"), &families) {
                    Ok(compiled) => Ok(compiled.body),
                    Err(diagnostics) => {
                        Err(diagnostics.list.iter().map(|entry| entry.code).collect())
                    }
                }
            })
            .expect("a thread")
            .join()
            .expect("the compiler survives the nesting")
    }

    #[test]
    fn html_nested_100_000_deep_is_refused_not_aborted() {
        for tag in ["div", "span", "b"] {
            let html = format!("{}x", format!("<{tag}>").repeat(100_000));

            assert_eq!(
                compile_on_small_stack(html, SMALL_STACK).expect_err("refused"),
                ["html_too_deep"],
                "{tag}"
            );
        }
    }

    #[test]
    fn html_nested_512_deep_compiles() {
        // <html> is the first level and <body> the second.
        let wrap = |open: &str, close: &str| format!("{}x{}", open.repeat(510), close.repeat(510));
        let documents = [
            wrap("<div>", "</div>"),
            wrap("<div style=\"border: 1px solid #000; padding: 1px\">", "</div>"),
            wrap("<span style=\"color: #123\">", "</span>"),
            wrap("<div style=\"display: flex\">", "</div>"),
            wrap("<div style=\"display: grid\">", "</div>"),
            wrap("<blockquote>", "</blockquote>"),
            format!("{}x{}", "<div><span>".repeat(255), "</span></div>".repeat(255)),
            wrap("<div style=\"position: absolute; top: 1pt\">", "</div>"),
            format!("{}x{}", "<dl><dd>".repeat(255), "</dd></dl>".repeat(255)),
            format!("{}x{}", "<ol><li>".repeat(255), "</li></ol>".repeat(255)),
            wrap("<div style=\"float: left; width: 50%\">", "</div>"),
            format!("{}x{}", "<ul><li>".repeat(255), "</li></ul>".repeat(255)),
            format!(
                "{}x{}",
                "<table><tbody><tr><td>".repeat(127),
                "</td></tr></tbody></table>".repeat(127)
            ),
        ];

        for html in documents {
            let label: String = html.chars().take(50).collect();
            compile_on_small_stack(html, SMALL_STACK)
                .unwrap_or_else(|codes| panic!("{codes:?} for {}", label));
        }

        let at_limit = format!("<div>{}x", "<div>".repeat(509));
        let past_limit = format!("<div>{}x", "<div>".repeat(510));
        compile_on_small_stack(at_limit, SMALL_STACK).expect("the last allowed level compiles");
        assert_eq!(
            compile_on_small_stack(past_limit, SMALL_STACK).expect_err("one level too many"),
            ["html_too_deep"]
        );
    }

    #[test]
    fn html_with_more_elements_than_its_size_explains_is_refused_quickly() {
        let setup: String = (0..500).map(|number| format!("<b x={number}>")).collect();
        let html = format!("<p>{setup}{}", "<p>x".repeat(20_000));
        let started = std::time::Instant::now();

        assert_eq!(
            compile_on_small_stack(html, SMALL_STACK).expect_err("refused"),
            ["html_too_many_elements"]
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn recording_sources_without_a_limit_accepts_what_compile_accepts() {
        let html = format!("<!DOCTYPE html><body>{}</body>", "<p>x</p>".repeat(30_000));
        let request = json!({ "version": 1, "html": html });
        let request = request.as_object().expect("an object");
        let families = ["Helvetica".to_owned()];
        let plain = compile(request, &families).expect("compiles");
        let (mapped, map) = super::compile_with_sources(request, &families, &HashMap::new(), None)
            .expect("compiles with sources");

        assert_eq!(mapped.body.to_string(), plain.body.to_string());
        assert!(map.nodes.iter().any(|node| node.element.is_some()));
    }

    #[test]
    fn lengths_resolve_to_points() {
        assert_eq!(length("16px", 12.0, 12.0), Some(Length::Points(12.0)));
        assert_eq!(length("1in", 12.0, 12.0), Some(Length::Points(72.0)));
        assert_eq!(length("2em", 10.5, 12.0), Some(Length::Points(21.0)));
        assert_eq!(length("50%", 12.0, 12.0), Some(Length::Percent(50.0)));
        assert_eq!(length("auto", 12.0, 12.0), Some(Length::Auto));
        assert_eq!(length("12furlongs", 12.0, 12.0), None);
    }

    #[test]
    fn shorthands_expand_to_longhands() {
        let margin = expand("margin", "1px 2px 3px");

        assert_eq!(margin[3], ("margin-left".to_owned(), "2px".to_owned()));

        let border = expand("border-top", "0.5pt solid #999");

        assert!(border.contains(&("border-top-style".to_owned(), "solid".to_owned())));
        assert_eq!(
            expand("page-break-before", "always")[0],
            ("break-before".to_owned(), "page".to_owned())
        );
    }

    #[test]
    fn margin_box_content_reads_escapes_and_counters() {
        assert_eq!(
            content_text("\"KY \\00B7  Initials\"", None),
            ("KY · Initials".to_owned(), false)
        );
        assert_eq!(
            content_text("\"Page \" counter(page) \" of \" counter(pages)", None),
            ("Page {pageNumber} of {totalPages}".to_owned(), true)
        );
    }

    #[test]
    fn margin_box_font_shorthand_respects_declaration_order() {
        let (body, _) = compiled(
            "<style>@page { @bottom-left { content: counter(page); font-weight: bold;
             font: italic 8pt Helvetica, sans-serif; font-size: 7pt } }</style><p>Invoice</p>",
        );
        let footer = all(&body, &|node| node["properties"]["pageNumberText"] == "{pageNumber}");
        let style = &footer[0]["properties"]["style"];
        assert_eq!(style["fontFamily"], "Helvetica, sans-serif");
        assert_eq!(style["fontSize"], 7.0);
        assert_eq!(style["fontWeight"], "normal");
        assert_eq!(style["fontStyle"], "italic");
    }

    #[test]
    fn page_sizes_are_named_rotated_or_measured() {
        assert_eq!(page_size("Letter").map(|size| size.0), Some("LETTER".to_owned()));
        assert_eq!(page_size("A4 landscape").map(|size| (size.1, size.2)), Some((841.89, 595.28)));
        assert_eq!(page_size("100mm 150mm").map(|size| size.1.round()), Some(283.0));
    }

    #[test]
    fn structure_pagination_and_page_furniture_come_from_html_and_css() {
        let (body, codes) = compiled(
            "<html lang='en'><head><title>Lease</title><style>
               @page { size: A4; margin: 20mm; @bottom-right { content: 'Page ' counter(page) ' of ' counter(pages) } }
               h2 { break-after: avoid } .att { break-before: page } p { orphans: 3; text-align: justify }
               .box { mix-blend-mode: multiply }
             </style></head><body>
             <h1>Lease</h1><h2>1. Parties</h2><p>The <b>Tenant</b> pays.</p>
             <ul><li>Rent</li><li>Fee</li></ul>
             <table><thead><tr><th>Month</th><th>Amount</th></tr></thead><tbody><tr><td>May</td><td>$1</td></tr></tbody></table>
             <div class='att box'>Attachment</div></body></html>",
        );
        let layout = &body["layout"];

        assert_eq!(layout["properties"]["title"], json!("Lease"));
        assert_eq!(layout["properties"]["lang"], json!("en"));
        assert_eq!(layout["children"][0]["properties"]["size"], json!("A4"));

        let headings = all(&body, &|node| node["properties"]["role"] == "heading");

        assert_eq!(headings.len(), 2);
        assert_eq!(headings[1]["properties"]["keepWithNext"], json!(true));
        assert_eq!(all(&body, &|node| node["properties"]["role"] == "listItem").len(), 2);
        assert_eq!(
            all(&body, &|node| node["properties"]["role"] == "row"
                && node["properties"]["fixed"] == true)
            .len(),
            1
        );
        assert_eq!(all(&body, &|node| node["properties"]["break"] == true).len(), 1);
        assert_eq!(
            all(&body, &|node| node["properties"]["pageNumberText"]
                == "Page {pageNumber} of {totalPages}")
            .len(),
            1
        );
        assert!(all(&body, &|node| node["properties"]["style"]["orphans"] == 3).len() == 1);
        assert!(
            codes.iter().any(|code| code.starts_with("ignored_css: the property mix-blend-mode"))
        );
    }

    #[test]
    fn work_on_siblings_grows_linearly() {
        let shapes = [
            ("", "<p>", ""),
            ("", "<br>", ""),
            ("", "<table></table>", ""),
            ("", "<table></table><br>", ""),
            ("", "<table><br>", ""),
            ("", "<table>x", ""),
            ("<ol start=3>", "<li>a<li value=7>b<div>c</div>", "</ol>"),
            (
                "<style>p:nth-child(2n+1), p:last-of-type, b:nth-last-of-type(3), p:not(.x) \
                 { color: red }</style>",
                "<p class=x>a<b>b</b></p><b>c</b>",
                "",
            ),
        ];

        let mut superlinear = Vec::new();

        for (head, unit, tail) in shapes {
            let units = |count: usize| {
                let html = format!("{head}{}{tail}", unit.repeat(count));

                crate::work::take();
                compiled(&html);
                crate::work::take()
            };
            let (small, large) = (units(500), units(2_000));

            if large > small * 5 {
                superlinear.push(format!("{unit}: {small} units for 500, {large} for 2 000"));
            }
        }

        assert!(superlinear.is_empty(), "{superlinear:#?}");
    }

    #[test]
    fn html_past_the_node_limit_is_refused_while_it_is_read() {
        let request = |html: String| json!({ "version": 1, "html": html });
        let families = ["Helvetica".to_owned()];
        let compile = |html: String, nodes: usize| {
            super::compile_with_node_limit(
                request(html).as_object().expect("an object"),
                &families,
                &Default::default(),
                nodes,
            )
            .map(|_| ())
            .map_err(|diagnostics| {
                diagnostics.list.iter().map(|entry| entry.code).collect::<Vec<_>>()
            })
        };
        // A long statement: 1 500 rows of four cells, about 7 600 elements.
        let rows: String = (0..1_500)
            .map(|row| {
                format!("<tr><td>{row}</td><td>Rent</td><td>2026-01-01</td><td>9.00</td></tr>")
            })
            .collect();
        let statement = format!("<h1>Statement</h1><table>{rows}</table>");

        assert_eq!(compile(statement.clone(), 20_000), Ok(()));
        assert_eq!(compile(statement, 500), Err(vec!["html_too_large"]));
        assert_eq!(compile("<p>".repeat(200_000), 1_000), Err(vec!["html_too_large"]));
    }

    #[test]
    fn styles_and_layout_nodes_past_the_node_limit_are_refused() {
        let families = ["Helvetica".to_owned()];
        let messages = |html: String, nodes: usize| {
            let request = json!({ "version": 1, "html": html });

            super::compile_with_node_limit(
                request.as_object().expect("an object"),
                &families,
                &Default::default(),
                nodes,
            )
            .map(|_| ())
            .map_err(|diagnostics| {
                diagnostics
                    .list
                    .iter()
                    .map(|entry| format!("{}: {}", entry.code, entry.message))
                    .collect::<Vec<_>>()
            })
        };
        let properties = "color: #333; font-family: Helvetica; font-size: 10pt; line-height: 1.4; \
            margin: 1px; padding: 1px; border: 1px solid #ccc; background-color: #fff; \
            text-align: left; font-weight: 400; font-style: normal; letter-spacing: 0; \
            white-space: normal; text-transform: none; vertical-align: baseline; width: auto; \
            height: auto; display: block; opacity: 1; text-decoration: none";
        let styled_message =
            "html_too_large: the HTML has too many styled elements for the node limit";

        // 1 500 paragraphs are within the element limit at 500 nodes, their styles are not.
        let styled = format!("<style>* {{ {properties} }}</style>{}", "<p>x".repeat(1_500));

        assert_eq!(messages(styled.clone(), 500), Err(vec![styled_message.to_owned()]));
        assert_eq!(messages(styled, 20_000), Ok(()));

        let inline = format!("<p style='{properties}'>x").repeat(1_500);

        assert_eq!(messages(inline.clone(), 500), Err(vec![styled_message.to_owned()]));
        assert_eq!(messages(inline, 20_000), Ok(()));

        // Structural pseudo-classes mark every element they match with an attribute; at most 64
        // different ones of each kind are read.
        let nth: String =
            (0..1_000).map(|k| format!("p:nth-child(n+{k}) {{ color: red }}")).collect();
        let not: String = (0..1_000).map(|k| format!("p:not(.c{k}) {{ color: red }}")).collect();

        // Markers for 64 structural pseudo-classes on the many children of one parent.
        let both: String = (0..32)
            .map(|k| format!("p:nth-child(n+{k}), p:nth-last-child(n+{k}) {{ color: red }}"))
            .collect();
        let siblings = format!("<style>{both}</style><div>{}</div>", "<p>x".repeat(2_000));

        assert_eq!(messages(siblings.clone(), 500), Err(vec![styled_message.to_owned()]));
        assert_eq!(messages(siblings, 20_000), Ok(()));

        for rules in [nth, not] {
            let marked = format!("<style>{rules}</style>{}", "<p>x".repeat(2_000));

            assert_eq!(
                messages(marked.clone(), 500),
                Err(vec![
                    "ignored_css: the style sheets use more than 64 different :nth-* or :not() \
                     pseudo-classes; the rules past them are ignored"
                        .to_owned(),
                    styled_message.to_owned()
                ])
            );
            assert_eq!(messages(marked, 20_000), Ok(()));
        }

        // A long variable resolved for every element.
        let variable = format!(
            "<style>:root {{ --x: {} }} * {{ font-family: var(--x), serif }}</style>{}",
            "a".repeat(20_000),
            "<p>x".repeat(2_000)
        );

        assert_eq!(messages(variable.clone(), 500), Err(vec![styled_message.to_owned()]));
        assert_eq!(messages(variable, 20_000), Ok(()));

        // Each list item becomes several layout nodes: far more than 1 000 for 1 000 items.
        let list = format!("<ul>{}</ul>", "<li>a".repeat(1_000));

        assert_eq!(
            messages(list.clone(), 1_000),
            Err(vec![
                "html_too_large: the HTML makes more layout nodes than the node limit allows"
                    .to_owned()
            ])
        );
        assert_eq!(messages(list, 20_000), Ok(()));
    }

    #[test]
    fn list_numbers_match() {
        let (body, _) = compiled(
            "<ol><li>a<li>b<li>c</ol>
             <ol start=5><li>a<li value=20>b<li>c<div>not an item</div><li>d</ol>
             <ol start=3 reversed><li>a<li>b<li value=x>c</ol>
             <ol><li>a<li style='display: block'>b<p style='display: list-item'>c</p><li>d</ol>
             <ol start=2><li>a<li><ol start=9><li>inner<li>inner</ol><li>c</ol>",
        );
        // Each marker ends with a no-break space, the gap before its item.
        let numbers: Vec<&str> = all(&body, &|node| node["properties"]["role"] == "label")
            .iter()
            .filter_map(|label| label["children"][0].as_str())
            .map(|number| number.trim_end_matches('\u{a0}'))
            .collect();

        assert_eq!(
            numbers,
            [
                "1.", "2.", "3.", "5.", "20.", "21.", "22.", "3.", "2.", "1.", "1.", "1.", "2.",
                "2.", "3.", "9.", "10.", "4."
            ]
        );
    }

    #[test]
    fn reversed_and_signed_list_markers_follow_resets() {
        let (body, _) = compiled(
            "<ol reversed><li>a<li style=display:none>b<li value=-2>c<li>d</ol>
             <ol start=-1 type=A><li>a<li>b<li>c</ol>
             <ol reversed start=0><li>a<li value=7>b<li>c</ol>
             <ol type=i start=3999><li>a<li>b<li value=0>c<li>d</ol>",
        );
        let markers: Vec<_> = all(&body, &|node| node["properties"]["role"] == "label")
            .iter()
            .map(|label| label["children"][0].as_str().unwrap().trim_end())
            .collect();
        assert_eq!(&markers[..9], ["3.", "-2.", "-3.", "-1.", "0.", "A.", "0.", "7.", "6."]);
        assert_eq!(&markers[9..], ["mmmcmxcix.", "4000.", "0.", "i."]);
    }

    #[test]
    fn list_items_sit_in_a_list_for_tagged_pdf() {
        // PDF/UA-1 (veraPDF 7.2-17): an LI element must be contained in an L element.
        let (body, _) = compiled(
            "<ul><li>Rent</li><li>Fee</li></ul>
             <ol><li>One<ol><li>Inner</li></ol></li><li>Two</li></ol>
             <ul><li>Rent</li><li style='display: block'>Fee</li>
               <li style='display: flex'><span>Deposit</span><span>Two months</span></li></ul>",
        );
        let lists = all(&body, &|node| node["properties"]["role"] == "list");

        assert_eq!(lists.len(), 4);
        for list in &lists {
            let items = list["children"].as_array().expect("children");
            assert!(!items.is_empty());
            assert!(items.iter().all(|item| item["properties"]["role"] == "listItem"));
        }

        // An li with a block or flex display is still one list item, laid out as its display says.
        assert_eq!(lists[3]["children"][2]["properties"]["style"]["flexDirection"], "row");

        // A list laid out as a table, or as a list item, keeps that role. An li holding only a
        // paragraph keeps the paragraph as its own node, and a list of one block item keeps the
        // item.
        let (body, _) = compiled(
            "<ul style='display: table'><li style='display: table-row'>
               <span style='display: table-cell'>Rent</span></li></ul>
             <ul style='display: list-item'><li>Fee</li></ul>
             <ul><li style='display: block'><p>Deposit</p></li><li style='display: block'><p>Keys</p></li></ul>
             <ol><li style='display: block'>Parking</li></ol>",
        );
        let role = |role: &str| all(&body, &|node| node["properties"]["role"] == role).len();

        assert_eq!(
            (role("table"), role("list"), role("listItem"), role("paragraph")),
            (1, 2, 5, 2)
        );
    }

    #[test]
    fn floats_in_ordinary_block_flow_are_reported() {
        let (_, codes) = compiled(
            "<style>aside { float: right } header { position: fixed; width: 100% }</style>
             <header>Inline text <aside>Float</aside></header>
             <section><aside>A second unsupported float</aside></section>",
        );
        assert_eq!(
            codes.iter().filter(|code| code.starts_with("ignored_css: the property float")).count(),
            1
        );
    }

    /// Chromium rounds a border down to whole pixels, but never to nothing.
    #[test]
    fn borders_are_whole_pixels_wide() {
        for (width, expected) in [
            ("0.25pt", 0.75),
            ("0.5pt", 0.75),
            ("1px", 0.75),
            ("1pt", 0.75),
            ("1.5pt", 1.5),
            ("2.9px", 1.5),
            ("3pt", 3.0),
            ("thin", 0.75),
            ("medium", 2.25),
        ] {
            let (body, _) = compiled(&format!("<p style='border:{width} solid red'>Text</p>"));
            let style = &text_with(&body, "Text")["properties"]["style"];
            let border = format!("{expected} solid red");

            assert!(style.to_string().contains(&border), "{width}: {style}");
        }
        let (body, _) = compiled("<p style='border:0 solid red'>Text</p>");
        assert!(!text_with(&body, "Text").to_string().contains("solid"));
    }

    /// The corners Chromium 156 printed for these margins.
    #[test]
    fn the_content_of_a_page_starts_on_a_whole_pixel() {
        for (page, pixels) in [
            ("size: A4; margin: 40.4px", [40.0, 753.0, 40.0]),
            ("size: A4; margin: 40.5px", [41.0, 754.0, 41.0]),
            ("size: Letter; margin: 0.8in 0.9in 0.9in", [77.0, 730.0, 86.0]),
            ("size: A4; margin: 15mm", [57.0, 738.0, 57.0]),
            ("size: Letter; margin: 0.75in", [72.0, 744.0, 72.0]),
        ] {
            let mut diagnostics = crate::diagnostics::Diagnostics::default();
            let rule = crate::css::page_rule(page);
            let found = crate::page_box(&[&rule], 12.0, &mut diagnostics);
            let [top, right, _, left] = found.margins;
            let found = [top, found.width - right, left].map(|points| points / 0.75);

            for (found, expected) in found.iter().zip(pixels) {
                assert!((found - expected).abs() < 0.01, "{page}: {found} {expected}");
            }
        }
        // A fractional CSS pixel of remaining space rounds up at a page break.
        for (height, content) in [(263., 213.75), (326., 276.75)] {
            let rule = crate::css::page_rule(&format!("size:392pt {height}pt; margin:25pt"));
            let page = crate::page_box(&[&rule], 12., &mut Default::default());
            let [top, _, bottom, _] = page.margins;
            assert_eq!(page.height - top - bottom, content);
        }
        // Content that fills the page stays in it.
        let (body, _) = compiled("<style>@page { size: A4; margin: 0 }</style><p>Text</p>");
        let style = &body["layout"]["children"][0]["properties"]["style"];
        assert_eq!([&style["paddingRight"], &style["paddingBottom"]], [&json!(0.0), &json!(0.0)]);
    }

    #[test]
    fn a_margin_collapses_with_those_of_the_boxes_around_it() {
        let body_margin = 6.0;
        for (markup, first, last) in [
            ("<p>A</p><p>B</p>", [12.0, 0.0], [12.0, 0.0]),
            ("<main><section><p>A</p></section></main><p>B</p>", [12.0, 0.0], [12.0, 0.0]),
            // The larger margin wins, and a negative one is added to it.
            ("<p style='margin:3pt 0'>A</p><p style='margin:3pt 0'>B</p>", [6.0, 0.0], [6.0, 0.0]),
            ("<p style='margin-top:-4pt'>A</p><p>B</p>", [2.0, 0.0], [12.0, 0.0]),
            (
                "<div style='margin-top:-4pt'><p style='margin-top:20pt'>A</p></div><p>B</p>",
                [16.0, 0.0],
                [12.0, 0.0],
            ),
            // Text, padding, a border, a formatting context and a percentage keep them apart.
            ("Text<p>A</p><p>B</p>Text", [body_margin, 12.0], [body_margin, 12.0]),
            (
                "<div style='padding:1pt'><p>A</p><p>B</p></div>",
                [body_margin, 12.0],
                [body_margin, 12.0],
            ),
            (
                "<div style='border:1pt solid'><p>A</p><p>B</p></div>",
                [body_margin, 12.0],
                [body_margin, 12.0],
            ),
            (
                "<div style='display:flow-root'><p>A</p><p>B</p></div>",
                [body_margin, 12.0],
                [body_margin, 12.0],
            ),
            (
                "<div style='display:flex'><p>A</p><p>B</p></div>",
                [body_margin, 12.0],
                [body_margin, 12.0],
            ),
            // A box with a height of its own keeps the last margin; boxes out of the flow and
            // empty anchors do not count.
            (
                "<p>A</p><div style='min-height:90pt'><p>B</p></div>",
                [12.0, 0.0],
                [body_margin, 12.0],
            ),
            (
                "<div style='position:absolute'>Z</div><a id='x'></a><p>A</p><p>B</p>",
                [12.0, 0.0],
                [12.0, 0.0],
            ),
            // An empty block's margins pass through it, and so do those of an empty
            // generated box; a clearfix's table keeps them apart.
            ("<div style='margin-top:30pt'></div><p>A</p><p>B</p>", [30.0, 0.0], [12.0, 0.0]),
            (
                "<style>body::before{content:'';display:block}</style><p>A</p><p>B</p>",
                [12.0, 0.0],
                [12.0, 0.0],
            ),
            (
                "<style>body::before{content:'';display:table}</style><p>A</p><p>B</p>",
                [body_margin, 12.0],
                [12.0, 0.0],
            ),
        ] {
            let (body, _) = compiled(&format!("<!doctype html><body>{markup}</body>"));
            let page = &body["layout"]["children"][0];
            let outer = page["children"]
                .as_array()
                .and_then(|children| children.iter().find(|child| child["type"] == "view"))
                .unwrap_or_else(|| panic!("{markup}: {page}"));
            let side = |node: &Value, side: &str| {
                node["properties"]["style"][side].as_f64().unwrap_or_default()
            };

            assert_eq!(
                [side(outer, "marginTop"), side(text_with(&body, "A"), "marginTop")],
                first,
                "{markup}"
            );
            assert_eq!(
                [side(outer, "marginBottom"), side(text_with(&body, "B"), "marginBottom")],
                last,
                "{markup}"
            );
        }
    }

    #[test]
    fn a_block_split_between_named_pages_has_each_edge_once() {
        let (body, _) = compiled(
            "<!doctype html><style>@page wide { size: landscape } .wide { page: wide }</style>\
             <h1 style='margin-top:30pt'>First</h1><p class='wide'>Second</p>",
        );

        assert_eq!(body["layout"]["children"].as_array().map(Vec::len), Some(2));
        let edges = |body: &Value| {
            let pages = body["layout"]["children"].as_array().unwrap();
            let side = |page: &Value, name: &str| {
                let outer = page["children"].as_array().and_then(|children| children.last());
                outer.unwrap()["properties"]["style"][name].as_f64()
            };
            pages
                .iter()
                .map(|page| {
                    ["marginTop", "paddingTop", "marginBottom"].map(|name| side(page, name))
                })
                .collect::<Vec<_>>()
        };
        // The first margin of the body's content collapses with the body's, on the first page.
        assert_eq!(edges(&body), [[Some(30.0), None, None], [None, None, Some(12.0)]], "{body}");

        let (body, _) = compiled(
            "<!doctype html><style>body { margin: 9pt 0; padding: 5pt 0 } .wide { page: wide }</style>\
             <p>First</p><p class='wide'>Second</p><p>Third</p>",
        );
        assert_eq!(
            edges(&body),
            [[Some(9.0), Some(5.0), None], [None, None, None], [None, None, Some(9.0)]],
            "{body}"
        );

        // A block without a style of its own gets none, which the engine would refuse.
        let (body, _) = compiled(
            "<!doctype html><style>.wide { page: wide }</style><div style='display:flex'>\
             <section><p>First</p><p class='wide'>Second</p></section></div>\
             <section id=s><p>First</p><p class='wide'>Second</p></section>",
        );
        assert!(
            all(&body, &|node| node["properties"].get("style") == Some(&Value::Null)).is_empty()
        );
    }

    #[test]
    fn quirks_mode_discards_only_adjoining_default_top_margins() {
        let markup = "<div style='position:fixed'>Header</div><section><h4>First</h4><h4>Second</h4></section>";
        // The heading's margin collapses with the body's 6 pt, and is dropped in quirks mode.
        for (html, expected_first) in [
            (markup.to_owned(), 6.0),
            (format!("<!doctype html>{markup}"), 15.96),
            (markup.replace("<section>", "<section style='padding-top:1pt'>"), 15.96),
            (markup.replace("<h4>First", "<h4 style='margin-top:20pt'>First"), 20.0),
        ] {
            let (body, _) = compiled(&html);

            assert!((margin_over(&body, "First", "marginTop") - expected_first).abs() < 0.01);
            let second = text_with(&body, "Second");
            let second = second["properties"]["style"]["marginTop"].as_f64().unwrap();
            assert!((second - 15.96).abs() < 0.01);
        }
    }

    #[test]
    fn quirks_mode_drops_margins_through_list_items_but_not_in_a_flex_body() {
        for (html, expected) in [
            // The body's overflow is the page's, so its first child's margin is dropped still.
            ("<body style='overflow:hidden'><p>Q</p></body>", 6.0),
            ("<body><ul><li><p>Q</p></li></ul></body>", 6.0),
            // In a flex or grid body the margin is an item's, which stays.
            ("<body style='display:flex'><p>Q</p></body>", 12.0),
            ("<body style='display:grid'><p>Q</p></body>", 12.0),
        ] {
            let (body, _) = compiled(html);
            let found = margin_over(&body, "Q", "marginTop");
            assert!((found - expected).abs() < 0.01, "{html}: {found}");
        }
    }

    #[test]
    fn nested_body_attributes_style_one_box() {
        let (body, _) = compiled(
            "<!doctype html><style>body#outer.merged {padding: 15pt}</style>
             <body id=outer>A<body id=inner class=merged>B</body>C",
        );
        let page = &body["layout"]["children"][0];
        let content = &page["children"][0];
        assert_eq!(page["children"].as_array().unwrap().len(), 1);
        assert_eq!(content["properties"]["id"], "outer");
        assert_eq!(content["properties"]["style"]["paddingTop"], 15.0);
        assert_eq!(content["children"], json!(["ABC"]));
    }

    #[test]
    fn the_roots_margin_and_padding_are_a_box_around_the_body() {
        let (body, _) =
            compiled("<!doctype html><style>html{margin:15pt; padding:3pt}</style><p>A</p>");
        let page = &body["layout"]["children"][0];
        let root = &page["children"][0];
        assert_eq!(root["properties"]["style"]["marginTop"], json!(15.0), "{page}");
        assert_eq!(root["properties"]["style"]["paddingLeft"], json!(3.0), "{page}");
        assert_eq!(root["children"][0]["properties"]["style"]["marginTop"], json!(12.0));

        // Without them the body is the page's child, as it was.
        let (body, _) = compiled("<!doctype html><p>A</p>");
        let page = &body["layout"]["children"][0];
        assert_eq!(page["children"][0]["properties"]["style"]["marginTop"], json!(12.0));
    }

    #[test]
    fn the_default_page_margins_are_chromiums_in_whole_points() {
        let (body, _) = compiled("<!doctype html><p>A</p>");
        let style = &body["layout"]["children"][0]["properties"]["style"];
        // 28 points, on the nearest pixel.
        for side in ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"] {
            assert_eq!(style[side], json!(27.75), "{style}");
        }
    }

    #[test]
    fn old_table_attributes_are_presentational_hints() {
        let (body, _) = compiled(
            "<!doctype html><table border=2 cellpadding=5 cellspacing=0 width=300 \
             bgcolor=#eee><tr><td align=right valign=top>A</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0]["properties"];
        let style = &table["style"];
        // Outset: light on the top and left, dark on the bottom and right.
        assert_eq!(style["borderTop"], json!("1.5 solid #a8a8a8"), "{style}");
        assert_eq!(style["borderRight"], json!("1.5 solid #545454"), "{style}");
        assert_eq!(style["width"], json!(225.0), "{style}");
        assert_eq!(style["backgroundColor"], json!("#eee"), "{style}");
        let cell = &all(&body, &|node| node["properties"]["role"] == "cell")[0]["properties"];
        let style = &cell["style"];
        // Inset, one pixel wide, whatever the table's border.
        assert_eq!(style["borderTop"], json!("0.75 solid #545454"), "{style}");
        assert_eq!(style["borderBottom"], json!("0.75 solid #a8a8a8"), "{style}");
        assert_eq!(style["paddingLeft"], json!(3.75), "{style}");
        assert_eq!(style["textAlign"], json!("right"), "{style}");

        // An author's style wins over them, and `border=0` draws none.
        let (body, _) = compiled(
            "<!doctype html><style>td{padding:0}</style><table border=0 cellpadding=5>\
             <tr><td>A</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0];
        assert!(table["properties"]["style"].get("borderTop").is_none(), "{table}");
        let cell = &all(&body, &|node| node["properties"]["role"] == "cell")[0];
        assert_eq!(cell["properties"]["style"]["paddingLeft"], json!(0.0), "{cell}");
    }

    #[test]
    fn a_fixed_table_shares_what_its_first_row_and_columns_leave_equally() {
        let (body, _) = compiled(
            "<!doctype html><table style='table-layout:fixed;width:300pt'><colgroup>\
             <col style='width:60pt'><col span=2></colgroup><tr><td>a</td>\
             <td>bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</td><td>c</td></tr>\
             <tr><td style='width:200pt'>d</td><td>e</td><td>f</td></tr></table>",
        );
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        let style = |at: usize| &cells[at]["properties"]["style"];
        // The `col` sets the first column; a later row's width does not.
        assert_eq!(style(0)["width"], json!(60.0), "{}", style(0));
        assert_eq!(style(3)["width"], json!(60.0), "{}", style(3));
        // The others share the rest equally, however long their words.
        for at in [1, 2, 4, 5] {
            assert_eq!(style(at)["flex"], json!("1 1 0"), "{}", style(at));
            assert_eq!(style(at)["minWidth"], json!(0), "{}", style(at));
        }
    }

    #[test]
    fn an_inline_block_with_a_vertical_margin_is_a_box_on_the_baseline() {
        let (body, _) = compiled(
            "<!doctype html><p>Before <span style='display:inline-block;margin:10px 0 20px'>\
             Box</span> after</p>",
        );
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");
        assert_eq!(rows.len(), 1, "{body}");
        // The line is aligned on baselines, so the bottom margin hangs below it and the text beside
        // the box keeps its baseline.
        assert_eq!(rows[0]["properties"]["style"]["alignItems"], "baseline", "{body}");
        assert!(rows[0]["properties"]["style"].get("paddingBottom").is_none(), "{body}");
        let boxed = all(&body, &|node| node["properties"]["style"]["marginTop"] == json!(7.5));
        assert_eq!(boxed.len(), 1, "{body}");
        assert_eq!(boxed[0]["properties"]["style"]["marginBottom"], json!(15.0), "{body}");

        // A negative one only pulls it into the line: it stays a span of text.
        let (body, _) = compiled(
            "<!doctype html><p>Before <span style='display:inline-block;margin-top:-6px'>\
             Box</span> after</p>",
        );
        assert!(
            all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row").is_empty()
        );
    }

    #[test]
    fn a_percentage_margin_whose_basis_is_known_collapses() {
        // The page is 400 pt wide less 60 pt of margins, rounded up to 340.5 pt of whole pixels;
        // the body is 12 pt narrower, and the box in it another 30 pt: 10 % of 298.5 is 29.85.
        let html = "<!doctype html><style>@page{size:400pt 500pt;margin:30pt}</style>\
                    <div style='padding:0 20px'><p style='margin:10% 0'>AAA</p></div><p>BBB</p>";
        let (body, _) = compiled(html);
        let found = margin_over(&body, "AAA", "marginTop");
        assert!((found - 29.85).abs() < 0.01, "{found}");
        assert!(!body.to_string().contains("10%"), "{body}");

        // In a flex item, the basis is left to the layout.
        let html = "<!doctype html><div style='display:flex'><div><p style='margin-top:10%'>\
                    AAA</p></div></div>";
        let (body, _) = compiled(html);
        assert!(body.to_string().contains("\"10%\""), "{body}");
    }

    #[test]
    fn a_stated_cell_width_widens_to_content_that_cannot_be_narrower() {
        let (body, _) = compiled(
            "<!doctype html><table width='100%'><tr><td width='30%'>A<table style='width:350px'>\
             <tr><td>B</td></tr></table></td><td>C</td></tr></table>",
        );
        let cells = all(&body, &|node| node["properties"]["style"]["width"] == json!("30%"));
        assert_eq!(cells.len(), 1, "{body}");
        assert_eq!(cells[0]["properties"]["style"]["minWidth"], json!("auto"));
    }

    #[test]
    fn auto_filled_columns_with_only_a_max_height_put_everything_in_the_first() {
        let (body, codes) = compiled(
            "<!doctype html><div style='columns:3;column-gap:12pt;column-fill:auto;\
             max-height:100pt'><p>A</p><p>B</p></div>",
        );
        assert!(!body.to_string().contains("\"columns\""), "{body}");
        assert!(codes.iter().all(|code| !code.contains("column-fill")), "{codes:?}");
        // One column of three, 8 pt narrower for its share of the two gaps.
        let track = all(&body, &|node| node["properties"]["style"]["width"] == "33.333%");
        assert_eq!(track.len(), 1, "{body}");
        let column = &track[0]["children"][0]["properties"]["style"];
        assert_eq!(column["marginRight"], json!(8.0), "{column}");
        // The margin at the end of the column is left out.
        let last = text_with(&body, "B");
        assert!(last["properties"]["style"].get("marginBottom").is_none(), "{last}");

        // With a height the columns stay.
        let (body, _) = compiled(
            "<!doctype html><div style='columns:3;column-fill:auto;height:100pt'><p>A</p></div>",
        );
        assert!(body.to_string().contains("\"columns\""), "{body}");
    }

    #[test]
    fn a_least_or_largest_size_is_of_the_content_box() {
        let (body, _) = compiled(
            "<!doctype html><div style='max-height:80pt;padding:10pt'>A</div>\
             <div style='max-height:80pt;padding:10pt;box-sizing:border-box'>B</div>",
        );
        let sized = all(&body, &|node| node["properties"]["style"]["maxHeight"] == json!(80.0));
        assert_eq!(sized.len(), 2, "{body}");
        assert_eq!(sized[0]["properties"]["style"]["boxSizing"], "content-box");
        assert!(
            sized[1]["properties"]["style"].get("boxSizing").is_none_or(|v| v != "content-box")
        );
    }

    #[test]
    fn stated_cell_widths_in_points_go_to_the_automatic_table_layout() {
        let (body, _) = compiled(
            "<!doctype html><table border=1><tr><td width=200>A</td><td>B</td>\
             <td style='width:40pt;box-sizing:border-box'>C</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0];
        assert_eq!(table["properties"]["autoTableColumns"], json!(true), "{table}");
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        // 150 points of content, 1 px of padding and 1 px of border on each side.
        assert_eq!(cells[0]["properties"]["columnWidth"], json!(153.0), "{}", cells[0]);
        assert!(cells[0]["properties"]["style"].get("width").is_none(), "{}", cells[0]);
        assert!(cells[1]["properties"].get("columnWidth").is_none(), "{}", cells[1]);
        assert_eq!(cells[2]["properties"]["columnWidth"], json!(40.0), "{}", cells[2]);

        // A percentage in a table with a width keeps the shared widths estimated by the compiler.
        let (body, _) = compiled(
            "<!doctype html><table width='100%'><tr><td width='30%'>A</td><td>B</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0];
        assert!(table["properties"].get("autoTableColumns").is_none(), "{table}");
    }

    #[test]
    fn percentage_columns_of_a_table_without_a_width_are_shares_of_it() {
        let (body, _) = compiled(
            "<!doctype html><table><colgroup><col width='30%'><col><col width=80></colgroup>\
             <tr><td>A</td><td>B</td><td>C</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0];
        assert_eq!(table["properties"]["autoTableColumns"], json!(true), "{table}");
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        assert_eq!(cells[0]["properties"]["columnShare"], json!(30.0), "{}", cells[0]);
        assert!(cells[1]["properties"].get("columnShare").is_none(), "{}", cells[1]);
        // The column's whole width: no padding is added to a `col`'s.
        assert_eq!(cells[2]["properties"]["columnWidth"], json!(60.0), "{}", cells[2]);
        assert!(cells.iter().all(|cell| cell["properties"]["style"].get("width").is_none()));
    }

    #[test]
    fn a_calculated_table_width_is_worked_out_or_reported() {
        let (body, codes) = compiled(
            "<!doctype html><style>@page{size:400pt 500pt;margin:50pt}body{margin:0}</style>\
             <table style='width:calc(100% - 20pt)'><tr><td>A</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0];
        let width = table["properties"]["style"]["width"].as_f64().expect("a width");
        assert!((width - 280.0).abs() < 1.0, "{table}");
        assert!(codes.is_empty(), "{codes:?}");

        let (body, codes) = compiled(
            "<!doctype html><table style='width:calc(100% * 2px)'><tr><td>A</td></tr></table>",
        );
        let table = &all(&body, &|node| node["properties"]["role"] == "table")[0];
        assert!(table["properties"]["style"].get("width").is_none(), "{table}");
        assert_eq!(codes.len(), 1, "{codes:?}");
        assert!(codes[0].starts_with("ignored_css: "), "{codes:?}");
    }

    #[test]
    fn a_calculation_inside_a_width_limit_is_a_share_of_the_limited_width() {
        for (outer, width) in [
            ("max-width:200pt", 180.0),
            ("max-width:50%", 130.0),
            ("min-width:400pt", 380.0),
            ("width:50pt;min-width:100pt", 80.0),
            ("max-width:200pt;min-width:250pt", 230.0),
            ("max-width:200pt;padding:0 15pt", 180.0),
            ("max-width:200pt;padding:0 15pt;box-sizing:border-box", 150.0),
            ("max-width:calc(100% - 60pt)", 220.0),
            ("max-width:900pt", 280.0),
        ] {
            let (body, codes) = compiled(&format!(
                "<!doctype html><style>@page{{size:400pt 500pt;margin:50pt}}body{{margin:0}}</style>
                 <div style='{outer}'><div id=in style='width:calc(100% - 20pt)'>A</div></div>"
            ));
            let inner = &all(&body, &|node| node["properties"]["id"] == "in")[0];
            let found = inner["properties"]["style"]["width"].as_f64().expect("a width");
            assert!((found - width).abs() < 1.0, "{outer}: {found}, not {width}");
            assert!(codes.is_empty(), "{outer}: {codes:?}");
        }
    }

    #[test]
    fn a_control_out_of_the_flow_is_placed_from_the_box_around_its_line() {
        let fields = |body: &Value| all(body, &|node| node["type"] == "field").len();
        let css = "<style>.c{position:relative;padding-left:20pt}</style>";
        let input = |css: &str| format!("<input type=checkbox style='position:absolute;{css}'>");

        // In a block, beside its line and after it, or before it where it has no `top`.
        for (offsets, at) in [("left:0;top:2pt", 1), ("left:0", 0)] {
            let (body, _) =
                compiled(&format!("{css}<div id=box class=c>One {} two</div>", input(offsets)));
            let children = &all(&body, &|node| node["properties"]["id"] == "box")[0]["children"];
            assert_eq!(children.as_array().unwrap().len(), 2, "{children}");
            assert_eq!(children[at]["type"], "field", "{children}");
            assert_eq!(children[at]["properties"]["style"]["left"], json!(0.0), "{children}");
            assert_eq!(children[1 - at]["children"], json!(["One ", "two"]), "{children}");
        }
        // In an inline label, which is then a box of the line.
        let (body, _) = compiled(&format!(
            "{css}<p id=line>Pick <label class=c>{}One</label> now</p>",
            input("left:0;top:0")
        ));
        let line = &all(&body, &|node| node["properties"]["id"] == "line")[0]["children"][0];
        let label = &line["children"][1];
        assert_eq!(label["properties"]["style"]["paddingLeft"], json!(20.0), "{line}");
        assert!(
            label["children"].as_array().unwrap().iter().any(|child| child["type"] == "field"),
            "{line}"
        );
        // Without a side it takes no room where it is written.
        let (body, _) = compiled(&format!("<p id=line>One {}two</p>", input("")));
        let line = &all(&body, &|node| node["properties"]["id"] == "line")[0]["children"][0];
        assert_eq!(line["children"][1]["properties"]["style"]["width"], json!(0), "{line}");
        assert_eq!(fields(&body), 1, "{line}");
        // In a flex or grid container it is no item: no box around it takes a gap.
        for display in ["flex", "inline-flex", "grid"] {
            let (body, _) = compiled(&format!(
                "<div id=box style='display:{display};gap:8px'>{}<span>One</span></div>",
                input("")
            ));
            let children = &all(&body, &|node| node["properties"]["id"] == "box")[0]["children"];
            assert_eq!(children[0]["type"], "field", "{display}: {children}");
            assert_eq!(children[0]["properties"]["style"]["position"], "absolute", "{children}");
        }
        // One hidden for a mark drawn with generated content, which is set as text, takes its place.
        for (open, close) in [("<p><label class=c>", "</label></p>"), ("<div class=c>", "</div>")] {
            let (body, _) = compiled(&format!(
                "{css}<style>.c span::before{{content:'';position:absolute;left:0;top:0;\
                 width:14pt;height:14pt;border:1pt solid}}</style>{open}{}<span>One</span>{close}",
                input("opacity:0")
            ));
            let shown = all(&body, &|node| node["type"] == "field");
            assert_eq!(shown.len(), 1, "{open}: {body}");
            let style = &shown[0]["properties"]["style"];
            assert_eq!((&style["left"], &style["width"]), (&json!(0.0), &json!(14.0)), "{style}");
            assert!(style.get("opacity").is_none(), "{style}");
        }
        // Before a label that places its own mark, it sits in the line.
        let (body, _) = compiled(&format!(
            "<style>label{{position:relative}}label::before{{content:'';position:absolute;left:0;\
             width:14pt;height:14pt}}</style><p>{}<label>One</label></p>",
            input("opacity:0")
        ));
        let style = &all(&body, &|node| node["type"] == "field")[0]["properties"]["style"];
        assert!(style["position"] != "absolute", "{style}");
        assert_eq!(style["marginRight"], json!(3.0), "{style}");
        // One that is not to be seen is left out, and its line stays whole.
        for hidden in ["opacity:0", "left:-9999px", "width:1px;height:1px"] {
            let (body, _) = compiled(&format!("<p id=line>One {}two</p>", input(hidden)));
            let line = &all(&body, &|node| node["properties"]["id"] == "line")[0]["children"];
            assert_eq!(fields(&body), 0, "{hidden}: {body}");
            assert_eq!(line, &json!(["One ", "two"]), "{hidden}");
        }
    }

    #[test]
    fn an_automatic_margin_on_an_inline_box_is_zero() {
        const PNG: &str = "data:image/png;base64,iVBORw0KGgo=";
        for html in [
            format!("<p>a <img style='margin:auto' src='{PNG}'> b</p>"),
            format!("<div><img style='margin:0 auto' src='{PNG}'></div>"),
            "<p>a <span style='display:inline-block;margin:auto;width:20pt'>b</span></p>".into(),
            "<p>a <input style='margin:auto'></p>".into(),
        ] {
            let (body, _) = compiled(&format!("<!doctype html>{html}"));
            for side in ["Left", "Right", "Top", "Bottom"] {
                let side = format!("margin{side}");
                let auto = all(&body, &|node| node["properties"]["style"][&side] == "auto");
                assert!(auto.is_empty(), "{html}: {body}");
            }
        }
        // A block image is centred.
        let (body, _) = compiled(&format!(
            "<!doctype html><img style='display:block;margin:0 auto' src='{PNG}'>"
        ));
        assert!(body.to_string().contains("auto") || body.to_string().contains("center"), "{body}");
    }

    #[test]
    fn padding_and_margins_on_a_table_row_do_nothing() {
        let plain = "<!doctype html><table><tr><td>A</td></tr></table>";
        let styled = "<!doctype html><table><tr style='padding:10px;margin:5px;border:2px solid'>\
                      <td>A</td></tr></table>";
        assert_eq!(compiled(styled).0, compiled(plain).0);
    }

    #[test]
    fn a_label_keeps_its_control_in_the_line() {
        for control in ["checkbox", "radio"] {
            let (body, _) = compiled(&format!(
                "<!doctype html><p>Pick <label><input type={control} name=a value=1> One</label> \
                 <label>Two <input type={control} name=b value=1></label></p>"
            ));
            let lines = all(&body, &|node| node["properties"]["style"]["flexWrap"] == "wrap");
            assert_eq!(lines.len(), 1, "{body}");
            let line = lines[0]["children"].as_array().expect("pieces");
            let kinds: Vec<_> = line.iter().map(|piece| piece["type"].as_str()).collect();
            assert_eq!(kinds, [Some("text"), Some("field"), Some("text"), Some("field")]);
        }

        // The label's margin and padding stay in the line, around what it holds.
        let (body, _) = compiled(
            "<!doctype html><p><label style='margin-right:20pt'><input type=checkbox> One</label>\
             <label><input type=checkbox> Two</label></p>",
        );
        let one = all(&body, &|node| {
            node["type"] == "text" && node["properties"]["style"]["marginRight"] == json!(20.0)
        });
        assert_eq!(one.len(), 1, "{body}");
        assert!(one[0].to_string().contains("One"), "{body}");
    }

    /// Compiles `request` for a renderer that reads only images whose text starts with `ok`.
    fn compiled_for(request: Value) -> Result<(Value, Vec<String>), Vec<String>> {
        let list = |found: &super::Diagnostics| {
            let entry = |d: &super::diagnostics::Diagnostic| {
                format!("{:?} {}: {}", d.severity, d.code, d.message)
            };
            found.list.iter().map(entry).collect::<Vec<_>>()
        };
        super::compile_for_print(
            request.as_object().expect("an object"),
            &["Helvetica", "Times-Roman", "Courier"].map(str::to_owned),
            &HashMap::new(),
            None,
            None,
            Some(&|source| source.starts_with("ok")),
            None,
        )
        .map(|compiled| (compiled.body, list(&compiled.diagnostics)))
        .map_err(|found| list(&found))
    }

    #[test]
    fn an_image_that_cannot_be_read_is_a_missing_one_when_those_are_allowed() {
        let html = "<!doctype html><style>div{background-image:url(bad.png)}</style>\
                    <img alt=Logo src=bad.png><img src=good.png><div>text</div>";
        let request = |mode: Option<&str>| {
            let mut request = json!({ "version": 1, "html": html,
                "images": { "bad.png": "garbage", "good.png": "okay" } });
            if let Some(mode) = mode {
                request["onMissingResource"] = json!(mode);
            }
            compiled_for(request).expect("compiles")
        };
        let sources = |body: &Value| {
            let images = all(body, &|node| node["type"] == "image");
            images.iter().map(|node| node["properties"]["src"].clone()).collect::<Vec<_>>()
        };

        for mode in ["browser", "omit"] {
            let (body, found) = request(Some(mode));
            assert_eq!(sources(&body), ["okay"], "{mode}: {body}");
            assert_eq!(body.to_string().contains("Logo"), mode == "browser", "{body}");
            assert!(
                !found.is_empty()
                    && found.iter().all(|entry| entry
                        .starts_with("Warning missing_resource: the image bad.png cannot be read")),
                "{found:?}"
            );
        }
        // Otherwise the renderer sees the image, and refuses it.
        for mode in [None, Some("error")] {
            assert_eq!(sources(&request(mode).0).len(), 3);
        }
    }

    #[test]
    fn a_browser_ends_a_font_list_with_its_standard_font() {
        let html = "<!doctype html><style>@page{@bottom-center{content:'foot';font-family:Nope}}\
                    @font-face{font-family:Web;src:url(gone.woff2)}</style>\
                    <p style='font-family:Missing'>a</p><p style='font-family:Web'>b</p>\
                    <p style='font-family:Missing,Arial'>c</p>";
        let request = |mode: &str| json!({ "version": 1, "html": html, "onMissingResource": mode });
        let (body, found) = compiled_for(request("browser")).expect("compiles");
        let body = body.to_string();
        for list in ["Missing, serif", "Nope, serif", "Web, serif", "Missing, Arial\""] {
            assert!(body.contains(list), "{list}: {body}");
        }
        for name in ["missing", "nope", "web"] {
            let expected = format!(
                "Warning font_substituted: the font {name} is not available; serif is used"
            );
            assert!(found.contains(&expected), "{found:?}");
        }
        for mode in ["omit", "error"] {
            let found = compiled_for(request(mode)).expect_err("refused");
            assert!(found.iter().any(|e| e.starts_with("Error font_substituted")), "{found:?}");
        }
    }

    #[test]
    fn an_item_of_a_flex_column_is_no_shorter_than_its_content() {
        let least = |html: &str| {
            let (body, _) = compiled(html);
            let items = all(&body, &|node| node["properties"]["role"] == "paragraph");
            items[0]["properties"]["style"]["minHeight"].clone()
        };
        let column = "<!doctype html><div style='display:flex;flex-direction:column'>";
        assert_eq!(least(&format!("{column}<p>A</p></div>")), json!("auto"));
        // Its own least height, or a row, leave it as it is.
        assert_eq!(least(&format!("{column}<p style='min-height:20pt'>A</p></div>")), json!(20.0));
        let row = "<!doctype html><div style='display:flex'><p>A</p></div>";
        assert!(least(row).is_null());
    }

    #[test]
    fn viewport_units_are_of_the_page_area() {
        let page = "<style>@page{size:A4;margin:20mm}</style>";
        let (body, _) = compiled(&format!(
            "<!doctype html>{page}<div style='min-height:100vh;width:50vw;padding-top:10vmin'>A</div>"
        ));
        let divs = all(&body, &|node| node["properties"]["style"]["width"].is_number());
        let style = &divs[0]["properties"]["style"];
        // A4 less 20 mm on each side: 170 by 257 mm, which HTML lengths keep to Chromium's
        // pixels.
        let area = (170.0 * 72.0 / 25.4, 257.0 * 72.0 / 25.4);
        let near = |value: &serde_json::Value, expected: f64| {
            (value.as_f64().expect("a number") - expected).abs() < 0.75
        };
        assert!(near(&style["minHeight"], area.1), "{style}");
        assert!(near(&style["width"], area.0 / 2.0), "{style}");
        assert!(near(&style["paddingTop"], area.0 / 10.0), "{style}");
    }

    #[test]
    fn a_grid_body_in_quirks_mode_is_as_tall_as_the_page_area() {
        let least = |html: &str| {
            let (body, _) = compiled(html);
            let grids = all(&body, &|node| node["properties"]["style"]["display"] == "grid");
            grids.first().map(|grid| grid["properties"]["style"]["minHeight"].clone())
        };
        // A4 with 20 mm margins leaves 729 pt, in whole pixels as Chromium lays it out; the body's
        // default 6 pt margins come off it.
        let page = "<style>@page{size:A4;margin:20mm}</style>";
        let quirky =
            least(&format!("<html><head>{page}</head><body style='display:grid'><p>A</p>"));
        assert_eq!(quirky, Some(json!(717.0)));
        // A smaller least height of its own gives way; a larger one stays.
        let smaller = least(&format!(
            "<html><head>{page}</head><body style='display:grid;min-height:100pt'><p>A</p>"
        ));
        assert_eq!(smaller, Some(json!(717.0)));
        let larger = least(&format!(
            "<html><head>{page}</head><body style='display:grid;min-height:800pt'><p>A</p>"
        ));
        assert_eq!(larger, Some(json!(800.0)));
        // Not with a doctype, with a height, or in a block body.
        let standard = least(&format!(
            "<!doctype html><html><head>{page}</head><body style='display:grid'><p>A</p>"
        ));
        assert!(standard.as_ref().is_none_or(Value::is_null), "{standard:?}");
        let sized = least(&format!(
            "<html><head>{page}</head><body style='display:grid;height:50pt'><p>A</p>"
        ));
        assert!(sized.as_ref().is_none_or(Value::is_null), "{sized:?}");
    }

    #[test]
    fn controls_sit_in_their_line_at_chromiums_sizes() {
        let (body, _) = compiled(
            "<!doctype html><p>Name <input name=a> <select name=b><option>X</option></select> \
             <input name=c size=10> <textarea name=d cols=10 rows=3></textarea></p>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        let row = all(&body, &|node| {
            node["properties"]["style"]["flexDirection"] == "row"
                && node["children"].as_array().is_some_and(|children| children.len() == 5)
        });
        assert_eq!(row.len(), 1, "{body}");
        let size = |at: usize| {
            let style = &fields[at]["properties"]["style"];
            (style["width"].as_f64().unwrap(), style["height"].as_f64().unwrap())
        };
        // 20 glyphs of 8 px and 24 px of padding, border and room; 21 px high.
        assert_eq!(size(0), (138.0, 15.75));
        // The widest option, 8.89 px for "X", and 22 px for its arrow; 19 px high.
        assert!((size(1).0 - 23.17).abs() < 0.01 && size(1).1 == 14.25, "{:?}", size(1));
        assert_eq!(size(2), (78.0, 15.75));
        // 10 glyphs and 22 px; 3 lines of 15 px and 6 px.
        assert_eq!(size(3), (76.5, 38.25));
        // A control in its line keeps its width, as an inline box.
        assert_eq!(fields[0]["properties"]["style"]["minWidth"], json!(138.0));
    }

    /// The largest margin on one side of a text and of the boxes around it.
    fn margin_over(body: &Value, text: &str, side: &str) -> f64 {
        all(body, &|node| node.to_string().contains(&format!("\"{text}\"")))
            .iter()
            .filter_map(|node| node["properties"]["style"][side].as_f64())
            .fold(0.0, f64::max)
    }

    #[test]
    fn quirks_mode_keeps_the_margins_inside_a_formatting_context() {
        let kept = |body: &Value, text: &str, side: &str| {
            let found = all(body, &|node| node["children"][0] == text);
            assert_eq!(found.len(), 1, "{body}");
            found[0]["properties"]["style"].get(side).is_some()
        };

        for (style, context) in [
            ("column-count:2", true),
            ("column-width:60pt", true),
            ("columns:auto", false),
            ("column-span:all", true),
            ("display:flow-root", true),
            ("overflow:hidden", true),
            ("overflow-x:hidden", true),
            ("overflow-y:auto", true),
            ("overflow:clip", false),
            ("position:relative", false),
            ("", false),
        ] {
            let inner =
                format!("<section><div style='{style}'><p>One</p><p>Two</p></div></section>");
            for html in [inner.clone(), format!("<table><tr><td>{inner}</td></tr></table>")] {
                let (body, _) = compiled(&html);
                assert_eq!(kept(&body, "One", "marginTop"), context, "{html}");
                assert_eq!(kept(&body, "Two", "marginBottom"), context, "{html}");
                let (body, _) = compiled(&format!("<!doctype html>{html}"));
                assert_eq!(margin_over(&body, "One", "marginTop"), 12.0, "{html}");
                assert_eq!(margin_over(&body, "Two", "marginBottom"), 12.0, "{html}");
            }
        }
    }

    #[test]
    fn a_quirks_table_does_not_inherit_the_font() {
        // The compiled tree states only what differs from the parent, so a text's effective
        // value is the nearest ancestor that sets it.
        fn effective(node: &Value, word: &str, chain: &mut Vec<Value>) -> Option<Value> {
            chain.push(node["properties"]["style"].clone());
            if node["children"].as_array().is_some_and(|c| c.iter().any(|x| x == word)) {
                let merged: Map<String, Value> = chain
                    .iter()
                    .filter_map(Value::as_object)
                    .flat_map(|style| style.iter().map(|(k, v)| (k.clone(), v.clone())))
                    .collect();
                return Some(Value::Object(merged));
            }
            let found = node["children"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|child| effective(child, word, chain));
            chain.pop();
            found
        }

        let markup = "<body style='font: italic bold 12px/2 serif; text-align: center'>\
             <table><tr><td>Cell</td></tr></table></body>";
        for (html, quirks) in
            [(markup.to_owned(), true), (format!("<!doctype html>{markup}"), false)]
        {
            let (body, _) = compiled(&html);
            let style = effective(&body["layout"], "Cell", &mut Vec::new()).unwrap();
            if quirks {
                assert_eq!(style["fontSize"], json!(12.0), "{style}");
                assert_eq!(style["fontWeight"], json!(400), "{style}");
                assert_eq!(style["fontStyle"], json!("normal"), "{style}");
                assert_eq!(style["lineHeight"], json!("normal"), "{style}");
                // The compiler writes `start` as `left`.
                assert_eq!(style["textAlign"], json!("left"), "{style}");
            } else {
                assert_eq!(style["fontSize"], json!(9.0), "{style}");
                assert_eq!(style["fontWeight"], json!(700), "{style}");
                assert_eq!(style["fontStyle"], json!("italic"), "{style}");
                assert_eq!(style["lineHeight"], json!(2.0), "{style}");
                assert_eq!(style["textAlign"], json!("center"), "{style}");
            }
        }
    }

    #[test]
    fn quirks_mode_cells_drop_default_edge_margins() {
        let markup = "<body style='font-size:10pt'><div style='font-size:14pt; font-weight:bold'>\
             <table><tr><td><p>One</p><p>Two</p></td><td><p style='margin-top:9pt'>Own</p></td>\
             </tr></table></div></body>";
        for (html, quirks) in
            [(markup.to_owned(), true), (format!("<!doctype html>{markup}"), false)]
        {
            let (body, _) = compiled(&html);
            let texts = |word: &str| {
                all(&body, &|node| {
                    node["type"] == "text"
                        && node["children"].as_array().is_some_and(|children| {
                            children.iter().any(|child| child.as_str() == Some(word))
                        })
                })
            };
            let one = &texts("One")[0]["properties"]["style"];
            let two = &texts("Two")[0]["properties"]["style"];
            let own = &texts("Own")[0]["properties"]["style"];
            if quirks {
                // The default margins at a cell's edges are dropped; the ones between paragraphs
                // and an author's own stay.
                assert_eq!(one.get("marginTop"), None, "{one}");
                assert_eq!(two.get("marginBottom"), None, "{two}");
                // The table resets its font to 12pt, so the paragraphs' 1em is 12pt.
                assert_eq!(one["marginBottom"], json!(12.0), "{one}");
                assert_eq!(own["marginTop"], json!(9.0), "{own}");
            } else {
                assert_eq!(one["marginTop"], json!(14.0), "{one}");
                assert_eq!(two["marginBottom"], json!(14.0), "{two}");
            }
        }
    }

    #[test]
    fn only_in_flow_baseline_images_reserve_space_below_the_baseline() {
        let (body, _) = compiled(
            "<style>.middle { vertical-align: middle } .block { display: block }</style>
             <p><img src='data:image/png;base64,YQ=='> Text
             <img class='middle' src='data:image/png;base64,YQ=='>
             <img class='block' src='data:image/png;base64,YQ=='></p>",
        );
        let images = all(&body, &|node| node["type"] == "image");
        assert_eq!(images.len(), 3);
        assert_eq!(images[0]["properties"]["inlineBaseline"], true);
        assert!(images[1]["properties"].get("inlineBaseline").is_none());
        assert!(images[2]["properties"].get("inlineBaseline").is_none());
    }

    /// The lines of the only block of `html`, each as the types and texts of its pieces.
    fn lines_of(html: &str) -> Vec<String> {
        fn text(node: &Value) -> String {
            match node {
                Value::String(text) => text.replace('\n', "/"),
                _ => node["children"].as_array().into_iter().flatten().map(text).collect(),
            }
        }
        let (body, _) = compiled(html);
        let block = &all(&body, &|node| node["properties"]["id"] == "lines")[0];
        let piece = |node: &Value| match node["type"].as_str() {
            Some("text") => text(node).trim_matches([' ', '\u{a0}']).to_owned(),
            other => format!("<{}>", other.unwrap_or_default()),
        };
        block["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| match line["type"].as_str() {
                Some("view") => {
                    let pieces = line["children"].as_array().unwrap();
                    pieces.iter().map(piece).collect::<Vec<_>>().join(" ")
                }
                _ => piece(line),
            })
            .collect()
    }

    #[test]
    fn a_line_break_ends_the_line_of_a_control_or_an_image() {
        const IMAGE: &str = "<img src='data:image/png;base64,YQ=='>";
        const CHECK: &str = "<input type=checkbox>";
        let lines = |inner: &str| lines_of(&format!("<div id=lines>{inner}</div>"));

        // Between labels that hold controls, and after text.
        assert_eq!(
            lines(&format!("Accept:<br><label>{CHECK} Yes</label><br><label>{CHECK} No</label>")),
            ["Accept:/", "<field> Yes", "<field> No"]
        );
        // Between controls, and inside the element around one.
        assert_eq!(lines(&format!("{CHECK} One<br>{CHECK} Two")), ["<field> One", "<field> Two"]);
        assert_eq!(lines("<label>Name<br><input value=x></label>"), ["Name/", "<field>"]);
        assert_eq!(lines("<b>Name<br></b><input value=x> y"), ["Name/", "<field> y"]);
        // Text after an image's line starts a line of its own, and lines of text stay one text.
        assert_eq!(lines(&format!("{IMAGE} a<br>b<br>c")), ["<image> a", "b/c"]);
        // A second break is an empty line; one that ends the block adds none.
        assert_eq!(lines(&format!("{IMAGE}<br><br>{IMAGE}")), ["<image>", "/", "<image>"]);
        assert_eq!(lines(&format!("{IMAGE}<br>{IMAGE}<br>")), ["<image>", "<image>"]);
    }

    #[test]
    fn a_note_holds_the_text_of_a_control_and_not_its_box() {
        for note in ["footnote", "endnote"] {
            for (control, name) in [
                ("<input value=x>", "input"),
                ("<label><input type=checkbox> yes</label>", "input"),
                ("a<br><b><textarea>x</textarea></b>", "textarea"),
                ("<select><option>A</select>", "select"),
            ] {
                let (body, diagnostics) = compiled(&format!(
                    "<p><input value=body> text<span style='float:{note}'>note {control} end</span>
                     </p>"
                ));
                let notes = all(&body, &|node| node["properties"]["role"] == "note");
                assert_eq!(notes.len(), 1, "{body}");
                assert!(
                    all(notes[0], &|node| node["type"].is_string() && node["type"] != "text")
                        .is_empty(),
                    "{control}: {}",
                    notes[0]
                );
                assert!(notes[0].to_string().contains("end"), "{}", notes[0]);
                // The one in the body text is still drawn.
                assert!(body.to_string().contains("\"body\""), "{body}");
                let warning = format!("unsupported_footnote: the <{name}>");
                assert!(
                    diagnostics.iter().any(|entry| entry.starts_with(&warning)),
                    "{diagnostics:?}"
                );
            }
        }
    }

    #[test]
    fn a_column_share_that_rounds_to_nothing_is_none() {
        for (width, share) in [("0.0001%", None), ("0.001%", Some(0.001)), ("150%", Some(100.0))] {
            let (body, _) = compiled(&format!(
                "<table><tr><td style='width:{width}'>A</td><td>B</td></tr></table>"
            ));
            let cells = all(&body, &|node| node["properties"]["role"] == "cell");
            let found = cells[0]["properties"].get("columnShare").and_then(Value::as_f64);
            assert_eq!(found.map(|share| share as f32), share, "{width}: {}", cells[0]);
        }
    }

    #[test]
    fn an_image_without_a_size_is_a_css_pixel_for_each_of_its_pixels() {
        let (body, _) = compiled(
            "<img src='data:image/png;base64,YQ=='>
             <img style='display:block;max-width:100%' src='data:image/png;base64,YQ=='>
             <img width=20 src='data:image/png;base64,YQ=='>",
        );
        let images = all(&body, &|node| node["type"] == "image");
        assert_eq!(images.len(), 3);
        for image in images {
            assert_eq!(image["properties"]["pixelSize"], true, "{image}");
        }

        // A column flex container stretches its items.
        let column = |style: &str| {
            let (body, _) = compiled(&format!(
                "<div style='display:flex;flex-direction:column;{style}'>\
                 <img src='data:image/png;base64,YQ=='></div>"
            ));
            all(&body, &|node| node["type"] == "image")[0]["properties"]["pixelSize"].clone()
        };
        assert_eq!(column(""), Value::Null);
        assert_eq!(column("align-items:center"), true);
    }

    #[test]
    fn a_line_of_text_and_images_is_aligned_on_baselines() {
        let within = |node: &Value, kind: &str| {
            let mut found = Vec::new();
            find(node, &mut found, &|child| child["type"] == kind);
            found.into_iter().cloned().collect::<Vec<_>>()
        };
        let image = "src='data:image/png;base64,YQ==' width='24' height='24'";
        let (body, _) = compiled(&format!(
            "<p>Pay <img {image}> now</p>
             <p>Pay <img {image} style='vertical-align:middle'> now</p>
             <p>Pay <img {image} style='vertical-align:bottom'> now</p>"
        ));
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");
        assert_eq!(rows.len(), 3, "{body}");
        for (row, align) in rows.iter().zip(["baseline", "baseline", "flex-end"]) {
            assert_eq!(row["properties"]["style"]["alignItems"], align, "{row}");
            for text in within(row, "text") {
                let own = &text["properties"]["style"]["alignSelf"];
                assert_eq!(own == "baseline", align == "baseline", "{text}");
            }
        }
        let middle = &within(rows[1], "image")[0]["properties"];
        assert_eq!(middle["inlineMiddle"], true, "{middle}");
        assert_eq!(middle["style"]["alignSelf"], "baseline", "{middle}");
    }

    #[test]
    fn a_control_in_the_middle_of_its_line_sits_on_half_the_x_height() {
        for control in [
            "<input type=checkbox style='vertical-align:middle'>",
            "<input type=text style='vertical-align:middle'>",
            "<select style='vertical-align:middle'><option>A</select>",
            "<textarea style='vertical-align:middle'></textarea>",
        ] {
            let (body, _) = compiled(&format!("<!doctype html><p>Pay {control} now</p>"));
            let field = &all(&body, &|node| node["type"] == "field")[0]["properties"];
            assert_eq!(field["inlineMiddle"], true, "{field}");
            assert_eq!(field["style"]["alignSelf"], "baseline", "{field}");
        }
    }

    #[test]
    fn text_align_places_a_line_that_holds_a_box() {
        let image = "<img src='data:image/png;base64,YQ==' width=24>";
        let badge = "<span style='display:inline-block;padding:4px'>PAID</span>";
        for (align, justify) in [
            ("center", json!("center")),
            ("right", json!("flex-end")),
            ("end", json!("flex-end")),
            ("left", Value::Null),
            ("justify", Value::Null),
        ] {
            for boxed in [image, badge, "<input type=checkbox>"] {
                let (body, _) = compiled(&format!(
                    "<!doctype html><div style='text-align:{align}'><p>Status {boxed}</p></div>"
                ));
                let lines = all(&body, &|node| node["properties"]["style"]["flexWrap"] == "wrap");
                assert_eq!(lines.len(), 1, "{body}");
                assert_eq!(lines[0]["properties"]["style"]["justifyContent"], justify, "{body}");
            }
        }
    }

    #[test]
    fn the_space_beside_an_inline_block_is_part_of_the_text() {
        // As wide as a space of the text's font, which a margin of a set width is not.
        let (body, _) = compiled(
            "<p>A <span style='display:inline-block;margin-top:12px;vertical-align:top'>Top</span>
             B</p>",
        );
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");
        assert_eq!(rows.len(), 1, "{body}");
        let row = rows[0].to_string();
        assert!(row.contains('\u{a0}'), "{row}");
        assert!(!row.contains("marginLeft") && !row.contains("marginRight"), "{row}");
    }

    #[test]
    fn white_space_at_the_ends_of_a_line_of_boxes_takes_no_margin() {
        let (body, _) = compiled(
            "<div>\n<span style='display:inline-block;width:60px'>A</span>\n\
             <span style='display:inline-block;width:60px'>B</span>\n</div>",
        );
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");
        assert_eq!(rows.len(), 1, "{body}");
        let boxes = rows[0]["children"].as_array().unwrap();
        assert_eq!(boxes.len(), 2, "{body}");
        // Only the space between the two boxes is kept, after the first.
        assert!(boxes[0]["properties"]["style"].get("marginLeft").is_none(), "{body}");
        assert!(boxes[0]["properties"]["style"].get("marginRight").is_some(), "{body}");
        assert!(boxes[1]["properties"]["style"].get("marginLeft").is_none(), "{body}");
        assert!(boxes[1]["properties"]["style"].get("marginRight").is_none(), "{body}");
    }

    #[test]
    fn sub_and_sup_are_shifted_as_chromium_shifts_them() {
        // A fifth and a third of the parent's 16 px, plus a pixel, in 1/64 px, in points; in
        // Chromium's smaller font.
        let (body, _) = compiled(
            "<p style='font-size:16px'>H<sub>2</sub>O mc<sup>2</sup> \
             <span style='vertical-align:4pt'>up</span> \
             <span style='vertical-align:-50%;line-height:20pt'>down</span></p>",
        );
        let texts = all(&body, &|node| node["type"] == "text");
        let shift = |text: &str| {
            texts
                .iter()
                .find(|node| node["children"][0] == text)
                .map(|node| &node["properties"]["style"])
                .unwrap_or_else(|| panic!("{text} in {body}"))
                .clone()
        };
        let near = |value: &Value, expected: f64| {
            assert!((value.as_f64().unwrap() - expected).abs() < 1e-3, "{value} {body}")
        };
        // 4.1875 px.
        near(&shift("2")["baselineShift"], -4.1875 * 0.75);
        assert_eq!(shift("2")["fontSize"], json!(10.0), "{body}");
        let sup = texts.iter().filter(|node| node["children"][0] == "2").nth(1).unwrap();
        near(&sup["properties"]["style"]["baselineShift"], 4.746);
        near(&shift("up")["baselineShift"], 4.0);
        near(&shift("down")["baselineShift"], -10.0);
    }

    #[test]
    fn table_direction_preserves_source_order_and_respects_author_css() {
        let (body, _) = compiled(
            "<div dir=RTL><table><tr><td>A<td>B</table>
             <table dir=rtl style='direction:ltr'><tr><td>C<td>D</table></div>",
        );
        let rows = all(&body, &|node| node["properties"]["role"] == "row");
        assert_eq!(rows[0]["properties"]["style"]["flexDirection"], "row-reverse");
        assert_eq!(rows[1]["properties"]["style"]["flexDirection"], "row");
        assert!(rows[0]["children"][0].to_string().contains("\"A\""));
        assert!(rows[0]["children"][1].to_string().contains("\"B\""));
    }

    #[test]
    fn a_block_that_only_turns_right_to_left_aligns_right() {
        let (body, _) = compiled("<p>Left</p><p style='direction:rtl'>Right</p>");
        let texts = all(&body, &|node| node["type"] == "text");
        assert_eq!(texts[1]["properties"]["style"]["textAlign"], "right", "{body}");
        assert_ne!(texts[0]["properties"]["style"]["textAlign"], "right", "{body}");
    }

    #[test]
    fn borders_keep_their_style_and_controls_draw_chromiums_border() {
        let (body, _) = compiled(
            "<fieldset><legend>A</legend><input name=a> \
             <input name=b style='border:2px solid red'> <input name=c style='border:none'>\
             </fieldset><p style='border-bottom:3px double #333'>Total</p>",
        );
        let text = body.to_string();
        assert!(text.contains("groove"), "{text}");
        assert!(text.contains("double"), "{text}");
        let fields = all(&body, &|node| node["type"] == "field");
        let look = |at: usize| fields[at]["properties"]["appearance"].clone();
        assert_eq!(look(0)["borderWidth"], json!(0.75), "{text}");
        assert_eq!(look(0)["borderColor"], json!([0.463, 0.463, 0.463]), "{text}");
        assert_eq!(look(1)["borderWidth"], json!(1.5), "{text}");
        assert_eq!(look(1)["borderColor"], json!([1.0, 0.0, 0.0]), "{text}");
        assert_eq!(look(2)["borderWidth"], json!(0.0), "{text}");
    }

    #[test]
    fn choice_controls_preserve_the_square_glyph_inside_rectangular_slots() {
        let request = json!({"version": 1, "forms":"static",
            "html":"<style>input{object-fit:fill;object-position:left top}</style>
                <input type=radio style='width:18pt;height:32pt'>
                <input type=checkbox checked style='width:32pt;height:18pt'>"});
        let result = compile(request.as_object().unwrap(), &[]).unwrap();
        let shapes = all(&result.body, &|n| n["type"] == "svg");
        assert_eq!(shapes.len(), 2);
        for (shape, (w, h)) in shapes.iter().zip([(18., 32.), (32., 18.)]) {
            let style = &shape["properties"]["style"];
            assert_eq!(style["width"].as_f64(), Some(w));
            assert_eq!(style["height"].as_f64(), Some(h));
            assert_eq!(style["objectFit"], "contain");
            assert!(style.get("objectPosition").is_none());
        }
    }

    #[test]
    fn print_controls_use_point_line_heights_and_round_radios() {
        let request = json!({
            "version": 1, "forms": "static",
            "html": "<textarea>One\nTwo</textarea><input type=radio><input type=radio checked>
                     <input style='border:none' value=Printed><input type=checkbox checked>"
        });
        let result = compile(request.as_object().unwrap(), &[]).unwrap();
        let text = all(&result.body, &|n| n["type"] == "text");
        assert_eq!(text[0]["properties"]["style"]["lineHeight"], "11.25pt");
        assert!(text[1]["properties"]["style"].get("borderWidth").is_none());
        let shapes = all(&result.body, &|n| n["type"] == "svg");
        assert_eq!(shapes.len(), 3);
        for shape in &shapes[..2] {
            assert!(shape["properties"]["src"].as_str().unwrap().contains("<circle"));
        }
        assert!(shapes[2]["properties"]["src"].as_str().unwrap().contains("<path"));
    }

    #[test]
    fn fillable_field_names_do_not_collide_with_radio_groups() {
        let (body, warnings) = compiled(
            "<input name=x><input name=x-2><input name=x>
             <input name=x type=radio><input name=x type=radio>",
        );
        let names: Vec<_> = all(&body, &|n| n["type"] == "field")
            .iter()
            .map(|field| field["properties"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["x", "x-2", "x-3", "x-4", "x-4"]);
        assert!(warnings.iter().any(|w| w.contains("duplicate_field_name")));
    }

    #[test]
    fn a_radio_group_takes_chromiums_checked_button_and_options_of_its_own() {
        let (body, _) = compiled(
            "<p><input type=radio name=r checked><input type=radio name=r checked>\
             <input type=radio name=q value='Sí, claro'><input type=radio name=q value='Sí, claro'>\
             <input type=radio name=q value=Off></p>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        let field = |at: usize| {
            let properties = &fields[at]["properties"];
            (properties["option"].clone(), properties["value"].clone())
        };
        assert_eq!(field(0), (json!("on"), json!(false)), "{body}");
        assert_eq!(field(1), (json!("on-2"), json!(true)), "{body}");
        assert_eq!(field(2), (json!("S---claro"), json!(false)), "{body}");
        assert_eq!(field(3), (json!("S---claro-2"), json!(false)), "{body}");
        assert_eq!(field(4), (json!("onOff"), json!(false)), "{body}");
    }

    #[test]
    fn checkboxes_and_radio_buttons_take_chromiums_shape_and_accent() {
        let (body, _) = compiled(
            "<p><input type=checkbox name=a><input type=radio name=b>\
             <input type=checkbox name=c style='accent-color:#c33'><input name=d></p>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        let look = |at: usize| fields[at]["properties"]["appearance"].clone();
        assert_eq!(look(0)["borderRadius"], json!(1.5), "{body}");
        assert_eq!(look(0)["accentColor"], json!([0.0, 0.459, 1.0]), "{body}");
        assert_eq!(look(1)["borderRadius"], json!(4.875), "{body}");
        assert_eq!(look(2)["accentColor"], json!([0.8, 0.2, 0.2]), "{body}");
        assert!(look(3).get("borderRadius").is_none() && look(3).get("accentColor").is_none());
    }

    #[test]
    fn controls_in_a_line_sit_on_its_baseline_with_chromiums_text() {
        let (body, _) = compiled(
            "<p>Area <textarea name='a'>Note</textarea> <input type=checkbox name=c></p>\
             <p>Text <input name='b' style='vertical-align:top'></p>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        assert_eq!(fields.len(), 3, "{body}");
        let style = |at: usize| &fields[at]["properties"]["style"];
        assert_eq!(style(0)["alignSelf"], "baseline");
        assert_eq!(style(1)["alignSelf"], "baseline");
        assert_eq!(style(2)["alignSelf"], "flex-start");
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");
        assert_eq!(rows[0]["properties"]["style"]["alignItems"], "baseline", "{body}");
        // A textarea's text is DejaVu Sans Mono's in Chromium, drawn in Courier; a checkbox is
        // 13 px with 3 px margins above and below and 4 px before it.
        let look = &fields[0]["properties"]["appearance"];
        assert_eq!(look["fontFamily"], "Courier");
        assert_eq!(
            (look["lineHeight"].as_f64(), look["baseline"].as_f64()),
            (Some(11.25), Some(9.0))
        );
        assert_eq!(style(1)["width"], json!(9.75));
        assert_eq!(style(1)["marginLeft"], json!(3.0));
        assert_eq!(style(1)["marginBottom"], json!(2.25));
    }

    #[test]
    fn a_fieldset_draws_its_legend_on_its_top_border() {
        let (body, _) = compiled(
            "<fieldset><legend>Contact</legend><p>Mail</p></fieldset>\
             <fieldset style='height:80px'><legend>Set</legend>Text</fieldset>",
        );
        let grids = all(&body, &|node| node["properties"]["style"]["display"] == "grid");
        assert_eq!(grids.len(), 1, "{body}");
        let grid = &grids[0];
        let style = &grid["properties"]["style"];
        // 2 px of border and 0.75em (12 px) of padding before the legend; two rows share it.
        assert_eq!(style["gridTemplateColumns"], json!(["10.5pt", "auto", "1fr"]));
        assert_eq!(style["gridTemplateRows"], json!(["1fr", "1fr", "auto"]));
        assert_eq!(style["marginLeft"], json!(1.5));
        assert!(style.get("borderTop").is_none() && style.get("paddingTop").is_none(), "{style}");
        let parts = grid["children"].as_array().unwrap();
        // The box below the legend's middle, the top border on each side of it, the legend, and
        // the content below it.
        assert_eq!(parts.len(), 5, "{grid}");
        assert!(parts[0]["properties"]["style"]["borderLeft"].is_string());
        assert_eq!(parts[0]["properties"]["style"]["marginTop"], json!(-0.75));
        assert!(parts[1]["properties"]["style"]["borderTop"].is_string());
        assert_eq!(parts[3]["children"][0], "Contact");
        assert_eq!(parts[3]["properties"]["style"]["gridRow"], "1 / 3");
        let content = &parts[4]["properties"]["style"];
        assert_eq!(content["paddingLeft"], json!(10.5));
        assert!((content["paddingTop"].as_f64().unwrap() - 4.2).abs() < 0.001, "{content}");
        // A fieldset of a set height keeps its legend inside.
        assert!(body.to_string().contains("\"Set\""), "{body}");
        assert!(!body.to_string().contains("pjLegend"), "{body}");
    }

    #[test]
    fn collapsed_table_edges_have_one_winner() {
        let (body, _) = compiled(
            "<!doctype html><style>table {border-collapse:collapse; border:2px solid red}
             td {border:2px solid blue} td+td {border-left:4px dashed green}
             tr+tr td {border-top:hidden}</style>
             <table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table>",
        );
        let style = |role: &str| {
            all(&body, &|n| n["properties"]["role"] == role)
                .into_iter()
                .map(|n| n["properties"]["style"].clone())
                .collect::<Vec<_>>()
        };
        assert!(style("table")[0].get("borderTop").is_none());
        let cells = style("cell");
        assert_eq!(cells[0]["borderTop"], "1.5 solid blue");
        assert_eq!(cells[0]["borderRight"], "3 dashed green");
        assert!(cells[1].get("borderLeft").is_none());
        assert!(cells[0].get("borderBottom").is_none());
        assert!(cells[2].get("borderTop").is_none());
    }

    #[test]
    fn a_table_width_holds_its_borders() {
        // As in Chromium, whose tables are `box-sizing: border-box`.
        let (body, _) =
            compiled("<table border='1' style='width:400px'><tr><td>One</td></tr></table>");
        let tables = all(&body, &|node| node["properties"]["role"] == "table");
        assert!(!tables.is_empty(), "{body}");
        let style = &tables[0]["properties"]["style"];
        assert_ne!(style.get("boxSizing"), Some(&json!("content-box")), "{style}");
    }

    #[test]
    fn vertically_aligned_cells_preserve_block_flow_between_paragraphs() {
        for align in ["middle", "bottom"] {
            let (body, _) = compiled(&format!(
                "<style>p {{ margin: 4px 0 }}</style><table><tr>
                 <td style='vertical-align:{align}'><p>First</p><p>Second</p></td>
                 <td>Other</td></tr></table>"
            ));
            let cells = all(&body, &|node| node["properties"]["role"] == "cell");
            let group = &cells[0]["children"][0];
            assert_eq!(group["properties"]["style"]["display"], "block");
            assert_eq!(group["children"].as_array().unwrap().len(), 2);
            let justify = if align == "middle" { "center" } else { "flex-end" };
            assert_eq!(cells[0]["properties"]["style"]["justifyContent"], justify);
        }
    }

    #[test]
    fn a_cell_without_adjoining_margins_needs_no_extra_box() {
        let (body, _) = compiled("<table><tr><td><div>A</div><div>B</div></td></tr></table>");
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        assert_eq!(cells[0]["children"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn empty_table_cells_keep_their_box_without_an_invalid_style() {
        for collapse in ["collapse", "separate"] {
            let (body, _) = compiled(&format!(
                "<table style='border-collapse:{collapse}'>
                 <tr><td rowspan='5' style='width:40%;text-align:left'></td></tr>
                 <tr><td style='padding:3pt'></td><td>Amount Due: $152.50</td></tr>
                 <tr><td></td><td>Bank transfer</td></tr></table>",
            ));
            let cells = all(&body, &|node| node["properties"]["role"] == "cell");
            assert_eq!(cells.len(), 5);
            for index in [0, 1, 3] {
                assert!(
                    cells[index]["properties"]["style"].is_object(),
                    "{collapse}: {}",
                    cells[index]
                );
                assert_eq!(cells[index]["children"], json!([]));
            }
            assert_eq!(cells[1]["properties"]["style"]["paddingTop"], 3.0);
        }
    }

    #[test]
    fn table_cell_width_attributes_supply_hints_below_css() {
        let (body, _) = compiled(
            "<style>th.numeric { width: 40%; }</style>
             <table><thead><tr><th width='48'>Code</th><th class='numeric' width='25%'>Amount</th>
             <th width='-12'>Note</th></tr></thead>
             <tbody><tr><td>A</td><td width='25%'>10.00</td><td>Details</td></tr></tbody></table>",
        );
        let rows = all(&body, &|node| node["properties"]["role"] == "row");
        assert_eq!(rows.len(), 2);
        for row in rows {
            let cell = |index: usize| &row["children"][index]["properties"];
            assert!(cell(0)["columnWidth"].as_f64().is_some_and(|width| width >= 36.0));
            assert_eq!(cell(1)["columnShare"], 40.0);
            assert!(cell(2).get("columnWidth").or(cell(2).get("columnShare")).is_none());
        }
    }

    #[test]
    fn table_spans_stop_at_the_row_group_and_share_column_tracks() {
        let (body, _) = compiled(
            "<table><thead><tr><th width='80'>Group</th><th>First</th><th>Second</th></tr></thead>
             <tbody><tr><th rowspan='0'>North</th><td colspan='2'>Both</td></tr>
             <tr><td>A</td><td>B</td></tr></tbody>
             <tbody><tr><th rowspan='8'>South</th><td>C</td><td>D</td></tr></tbody></table>",
        );
        let groups = all(&body, &|node| node["properties"].get("tableColumns").is_some());
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0]["properties"]["fixed"], true);
        assert_eq!(groups[0]["properties"]["tableColumns"][0], "60pt");
        assert_eq!(
            groups[0]["properties"]["tableColumns"],
            groups[2]["properties"]["tableColumns"]
        );
        assert_eq!(groups[1]["children"].as_array().unwrap().len(), 2);
        assert_eq!(groups[1]["children"][0]["children"][0]["properties"]["rowSpan"], 2);
        assert_eq!(groups[1]["children"][0]["children"][1]["properties"]["columnSpan"], 2);
        assert!(groups[2]["children"][0]["children"][0]["properties"].get("rowSpan").is_none());
    }

    #[test]
    fn radios_preserve_the_group_name_and_individual_option_names() {
        let (body, _) = compiled(
            "<fieldset><legend>Contacto preferido</legend>
              <label for='mail'>Correo</label>
              <input type='radio' name='contact' id='mail' value='mail' checked>
              <input type='radio' name='contact' value='phone' aria-label='Teléfono'>
             </fieldset>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0]["properties"]["label"], "Contacto preferido");
        assert_eq!(fields[1]["properties"]["label"], "Contacto preferido");
        assert_eq!(fields[0]["properties"]["optionLabel"], "Correo");
        assert_eq!(fields[1]["properties"]["optionLabel"], "Teléfono");
    }

    #[test]
    fn inherited_variables_resolve_nested_fallbacks_with_author_importance() {
        let (body, _) = compiled(
            "<style>
                @media print { table th { background-color: #fff !important; } }
                .sheet table thead th {
                    background-color: var(--header, var(--fallback, #ddd)) !important;
                    border-bottom: 1px solid var(--missing);
                }
                .sheet table td { color: var(--cycle, #123456); }
             </style>
             <div class='sheet' style='--cycle:var(--cycle,#000);--fallback:#def'>
               <table style='--header:#f3f3f3'>
                 <thead><tr><th>Item</th></tr></thead>
                 <tbody><tr><td>Paid</td></tr></tbody>
               </table>
             </div>",
        );
        let header = all(&body, &|node| node["properties"]["role"] == "headerCell");
        assert_eq!(header[0]["properties"]["style"]["backgroundColor"], "#f3f3f3");
        assert!(header[0]["properties"]["style"].get("borderBottom").is_none());
        let colored = all(&body, &|node| node["properties"]["style"]["color"] == "#123456");
        assert_eq!(colored.len(), 1);
    }

    #[test]
    fn corner_overrides_use_negated_classes_and_the_cascade() {
        let (body, _) = compiled(
            "<style>
                .panel { --round: 10px; border-radius: 4px 8px; background: #ddd; }
                .panel:not(.plain) { border-top-left-radius: var(--round); }
             </style><div class='panel'>Styled</div><div class='panel plain'>Plain</div>",
        );
        let panels = all(&body, &|node| node["properties"]["style"]["backgroundColor"] == "#ddd");
        let rounded = &panels[0]["properties"]["style"];
        assert_eq!(rounded["borderTopLeftRadius"], 7.5);
        assert_eq!(rounded["borderTopRightRadius"], 6.0);
        assert_eq!(rounded["borderBottomRightRadius"], 3.0);
        assert_eq!(rounded["borderBottomLeftRadius"], 6.0);
        assert_eq!(panels[1]["properties"]["style"]["borderTopLeftRadius"], 3.0);
    }

    #[test]
    fn page_sized_visible_bodies_fragment_while_nested_and_clipped_sizes_stay() {
        let html = |overflow| {
            format!(
                "<style>@page {{ size: 225pt 300pt; margin: 22.5pt; }}
                 body {{ width: 225pt; height: 300pt; margin: 0; {overflow} }}
                 section {{ width: 100pt; height: 60pt; }}</style>
                 <section><p>Item</p><p>A second block</p></section>"
            )
        };
        for (overflow, has_body_size) in [("", false), ("overflow: hidden", true)] {
            let (body, _) = compiled(&html(overflow));
            let print_body = &body["layout"]["children"][0]["children"][0];
            let style = &print_body["properties"]["style"];
            assert_eq!(style.get("width").is_some(), has_body_size);
            assert_eq!(style.get("height").is_some(), has_body_size);
            let section = &print_body["children"][0];
            assert_eq!(
                section["properties"]["style"]["width"],
                if has_body_size { 100.0 } else { 80.0 }
            );
            assert_eq!(
                section["properties"]["style"]["height"],
                if has_body_size { 60.0 } else { 48.0 }
            );
        }
    }

    #[test]
    fn shared_table_columns_keep_their_content_minimum_and_nowrap_text_stays_on_one_line() {
        let (body, _) = compiled(
            "<table><tr><td>A long description of the work</td>
             <td style='white-space: nowrap'>1 010,00 EUR</td><td width='40'>Fixed</td></tr></table>",
        );
        let rows = all(&body, &|node| node["properties"]["role"] == "row");
        let cells = rows[0]["children"].as_array().unwrap();

        assert_eq!(cells[0]["properties"]["style"]["minWidth"], "auto");
        assert_eq!(cells[1]["properties"]["style"]["minWidth"], "auto");
        // A stated width is the column's widest, with 1 px of padding on each side, and its
        // longest word may widen it.
        assert_eq!(cells[2]["properties"]["columnWidth"], 31.5);
        assert_eq!(cells[2]["properties"]["style"]["minWidth"], "auto");
        // The words keep plain spaces, which copy as Chromium's do; the style keeps them on one
        // line.
        assert!(body.to_string().contains("1 010,00 EUR"), "{body}");
        let kept = all(&body, &|node| node["properties"]["style"]["whiteSpace"] == "nowrap");
        assert_eq!(kept.len(), 1, "{body}");
    }

    #[test]
    fn fixed_without_a_width_uses_intrinsic_columns_even_when_nested() {
        let (body, _) =
            compiled(include_str!("../../../bench/fidelity/browser/auto-seven-columns.html"));
        let tables = all(&body, &|n| n["properties"]["role"] == "table");
        assert_eq!(tables.len(), 3);
        for i in [0, 2] {
            assert!(tables[i]["properties"]["style"]["width"].is_null());
            assert_eq!(tables[i]["properties"]["autoTableColumns"], true);
        }
        assert_eq!(tables[1]["properties"]["style"]["width"], "100%");
    }

    #[test]
    fn table_columns_include_inline_image_width_in_their_shared_weights() {
        let (body, _) = compiled(
            "<style>img { max-width: 24pt }</style>
             <table><thead><tr><th>Name</th><th>Code</th></tr></thead>
             <tbody><tr><td><span><img width='60' src='data:image/png;base64,aGVsbG8='></span> Name</td>
             <td>Code</td></tr></tbody></table>",
        );
        let rows = all(&body, &|node| node["properties"]["role"] == "row");
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row["children"][0]["properties"]["style"]["flex"], "9 1 0");
            assert_eq!(row["children"][1]["properties"]["style"]["flex"], "5 1 0");
        }
    }

    #[test]
    fn empty_blocks_keep_forced_boundaries_in_block_and_inline_flow() {
        let (body, _) = compiled(
            "<p>First</p>
             <div style='page-break-after: always'></div>
             <div style='break-after: page'></div>
             <div style='position: absolute; break-after: page'>Overlay</div>
             <span>Second</span>
             <div style='break-before: page'></div>
             <p>Third</p>",
        );
        let breaks = all(&body, &|node| node["properties"]["break"] == true);

        assert_eq!(breaks.len(), 3);
        assert_eq!(breaks[0]["type"], json!("view"));
        assert_eq!(breaks[0]["children"], json!([]));
        assert_eq!(breaks[1]["children"][0]["children"], json!(["Second"]));
        assert_eq!(breaks[2]["type"], json!("view"));
        assert_eq!(breaks[2]["children"], json!([]));
    }

    #[test]
    fn a_trailing_break_propagates_out_of_nested_block_flow() {
        let (body, _) = compiled(
            "<section><div><p style='break-after: page'>First</p>
               <div style='position: absolute'>Overlay</div>
               <div style='display: none'>Hidden</div>
             </div></section>
             <section id='next'><p>Second</p></section>
             <section><div><p style='break-after: page'>Third</p><span>Tail</span></div></section>
             <section id='last'><p>Fourth</p></section>",
        );
        let breaks = all(&body, &|node| node["properties"]["break"] == true);

        assert_eq!(breaks.len(), 2);
        assert_eq!(breaks[0]["properties"]["id"], json!("next"));
        assert_eq!(breaks[1]["children"][0]["children"], json!(["Tail"]));
    }

    #[test]
    fn absolute_first_page_anchor_keeps_its_source_break() {
        let (body, _) = compiled(
            "<style>@page { margin: 21pt; } body { margin: 0; }</style>
             <section style='padding-left: 5pt'>
               <p style='break-after: page'>First</p>
               <aside style='position: absolute; top: 7pt'>Overlay</aside>
             </section>
             <section style='position: relative'>
               <aside style='position: absolute; top: 7pt'>Local</aside>
               <p>Second</p>
             </section>",
        );
        let page = &body["layout"]["children"][0]["children"];
        assert_eq!(page.as_array().unwrap().len(), 2);
        assert_eq!(page[1]["children"], json!(["Overlay"]));
        assert_eq!(page[1]["properties"]["style"]["top"], json!(28.0));
        assert_eq!(page[1]["properties"]["style"]["left"], json!(26.0));
        let breaks = all(&body, &|node| node["properties"]["break"] == true);
        assert_eq!(breaks.len(), 1);
        assert_eq!(breaks[0]["children"], json!([]));

        let (positioned_only, _) = compiled("<aside style='position:absolute; top:0'>Only</aside>");
        assert_eq!(
            positioned_only["layout"]["children"][0]["children"][0]["children"],
            json!(["Only"])
        );
    }

    #[test]
    fn a_lone_child_element_keeps_its_own_styles() {
        // A signature line with a hidden marker, and a paragraph alone in a bordered box: each
        // child is the only content of its parent, and must not take the parent's style.
        let (body, _) = compiled(
            "<style>.line { height: 34pt; border-bottom: 0.75pt solid #333; position: relative }
             .mk { position: absolute; left: 0; bottom: 2pt; font-size: 1pt; color: #fff }</style>
             <div class='line'><span class='mk'>[[sig:t1]]</span></div>
             <div style='border: 1pt solid #000'><p style='color: #c00; font-size: 20pt'>Red</p></div>",
        );

        let marker = all(&body, &|node| node["children"] == json!(["[[sig:t1]]"]));
        assert_eq!(marker.len(), 1);
        let style = &marker[0]["properties"]["style"];
        assert_eq!(style["position"], json!("absolute"));
        assert_eq!(style["fontSize"], json!(1.0));
        assert_eq!(style["color"], json!("#fff"));
        let line = all(&body, &|node| {
            node["type"] == "view" && node["properties"]["style"]["height"] == json!(34.0)
        });
        assert_eq!(line.len(), 1);
        assert_eq!(line[0]["children"][0]["children"], json!(["[[sig:t1]]"]));

        let red = all(&body, &|node| node["children"] == json!(["Red"]));
        assert_eq!(red.len(), 1);
        assert_eq!(red[0]["properties"]["style"]["color"], json!("#c00"));
        assert_eq!(red[0]["properties"]["style"]["fontSize"], json!(20.0));
        assert_eq!(red[0]["properties"]["role"], json!("paragraph"));
    }

    #[test]
    fn plain_wrappers_are_left_out_and_a_lone_child_keeps_its_style() {
        fn depth(node: &Value) -> usize {
            1 + node["children"].as_array().map_or(0, |children| {
                children.iter().filter(|child| child.is_object()).map(depth).max().unwrap_or(0)
            })
        }
        let deep = |inner: &str| format!("{}{inner}{}", "<div>".repeat(31), "</div>".repeat(31));

        let (bare, _) = compiled(&deep("hello"));
        assert!(depth(&bare["layout"]) <= 4, "depth {}", depth(&bare["layout"]));

        let (styled, _) = compiled(&deep("<p style='color: #c00'>Red</p>"));
        assert!(depth(&styled["layout"]) <= 4, "depth {}", depth(&styled["layout"]));
        let red = all(&styled, &|node| node["children"] == json!(["Red"]));
        assert_eq!(red[0]["properties"]["style"]["color"], json!("#c00"));
        assert_eq!(red[0]["properties"]["role"], json!("paragraph"));

        // A wrapper with an id, around a view, a positioned element or a percentage height,
        // stays; a fixed child takes its wrapper's place, so it repeats on every page, and so
        // does the paragraph of a running element.
        let (kept, _) = compiled(
            "<style>.top { position: running(top) } .row { margin-top: 18pt }
             .foot { position: running(foot); border-top: 1pt solid #000 }
             @page { @top-center { content: element(top) } @bottom-center { content: element(foot) } }</style>
             <div class='foot'><p>Footer note</p></div>
             <div id='kept'><p style='color: #c00'>Named</p></div>
             <div class='top'><div class='row'><p>Running</p><p>header</p></div></div>
             <div><span style='position: absolute; right: 2pt'>Placed</span></div>
             <div style='height: 200pt'><div><p style='height: 50%'>Half</p></div></div>
             <div><div style='position: fixed; bottom: 0'>Footer</div></div><p>After</p>",
        );
        assert_eq!(
            all(&kept, &|node| node["properties"]["id"] == "kept")[0]["type"],
            json!("view")
        );
        let row = all(&kept, &|node| node["properties"]["style"]["marginTop"] == json!(18.0));
        assert_eq!(row.len(), 1);
        let note = all(&kept, &|node| node["children"] == json!(["Footer note"]));
        assert!(note[0]["properties"]["style"]["borderTop"].is_string());
        // The paragraph's last margin passes through its wrapper, up to the box with a height.
        for (text, style) in [
            ("Placed", json!({ "display": "block" })),
            ("Half", json!({ "marginBottom": 12.0, "display": "block" })),
        ] {
            let wrapper = all(&kept, &|node| node["children"][0]["children"] == json!([text]));
            assert_eq!(wrapper.len(), 1);
            assert_eq!(wrapper[0]["properties"]["style"], style);
        }
        let footer = all(&kept, &|node| node["children"] == json!(["Footer"]));
        assert_eq!(footer[0]["properties"]["fixed"], json!(true));
        let body = all(&kept, &|node| {
            node["children"].as_array().is_some_and(|children| children.contains(footer[0]))
        });
        assert!(body[0]["children"].as_array().is_some_and(|children| children.len() > 1));
    }

    #[test]
    fn a_heading_whose_only_content_is_an_element_gives_it_the_heading() {
        // The bookmark and the tag read a heading's text from its own node.
        let (body, _) = compiled(
            "<h1><span style='display: block; color: #c00'>Lease</span></h1><h2><p>Terms</p></h2>",
        );

        assert_eq!(all(&body, &|node| node["properties"]["role"] == "heading").len(), 2);

        for (text, level) in [("Lease", 1), ("Terms", 2)] {
            let heading = all(&body, &|node| node["children"] == json!([text]));

            assert_eq!(heading.len(), 1);
            assert_eq!(heading[0]["properties"]["role"], json!("heading"));
            assert_eq!(heading[0]["properties"]["level"], json!(level));
        }

        let lease = all(&body, &|node| node["children"] == json!(["Lease"]));
        assert_eq!(lease[0]["properties"]["style"]["color"], json!("#c00"));
    }

    #[test]
    fn html_keeps_the_first_anchor_and_preserves_inline_links() {
        let (body, _) = compiled(
            "<style>#chapter { color: red }</style>
             <p><a href='#chapter'>Contents</a>
             <a href='https://example.org/manual'><b>Manual</b></a>
             <a href='javascript:alert(1)'>Plain text</a></p>
             <h2 id='chapter'>First</h2><h2 id='chapter'>Second</h2>",
        );
        let anchors = all(&body, &|node| node["properties"]["id"] == "chapter");
        let links = all(&body, &|node| node["properties"]["href"].is_string());
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0]["children"], json!(["First"]));
        assert_eq!(links.len(), 2);
        assert_eq!(links[0]["properties"]["href"], "#chapter");
        assert_eq!(links[1]["properties"]["href"], "https://example.org/manual");
        let headings = all(&body, &|node| node["properties"]["role"] == "heading");
        assert_eq!(
            headings[0]["properties"]["style"]["color"],
            headings[1]["properties"]["style"]["color"]
        );
    }

    /// A float in block flow is a native float (`float.rs`), blockified as CSS says: an inline
    /// span floated is a box of its own.
    #[test]
    fn a_float_compiles_to_the_float_style() {
        let (body, codes) = compiled(
            "<div style='float:left; width:50pt; height:20pt'>Left</div>
             <span style='float:right'>Right</span>
             <p>The paragraph beside them.</p>",
        );
        let floats = all(&body, &|node| node["properties"]["style"].get("float").is_some());
        let sides: Vec<&Value> =
            floats.iter().map(|node| &node["properties"]["style"]["float"]).collect();
        assert_eq!(sides, [&json!("left"), &json!("right")], "{body}");
        assert_eq!(floats[0]["properties"]["style"]["width"], 50.0);
        assert!(floats[1].to_string().contains("Right"));
        assert!(!codes.iter().any(|code| code.contains("float")), "{codes:?}");
        // The paragraph after them is a block of its own, not a text run with the span.
        assert_eq!(text_with(&body, "The paragraph beside them.")["type"], "text");

        // A float in a flex or grid container is a flex or grid item, which CSS does not float.
        for display in ["flex", "grid"] {
            let (body, codes) = compiled(&format!(
                "<div style='display:{display}'><div style='float:left'>Item</div><div>Other</div></div>"
            ));
            assert!(
                all(&body, &|node| node["properties"]["style"].get("float").is_some()).is_empty(),
                "{display}: {body}"
            );
            assert_eq!(
                codes
                    .iter()
                    .filter(|code| code.starts_with("ignored_css: the property float"))
                    .count(),
                1,
                "{display}: {codes:?}"
            );
        }
    }

    #[test]
    fn clear_compiles() {
        for side in ["left", "right", "both"] {
            let (body, _) = compiled(&format!(
                "<div style='float:left; width:40pt; height:40pt'></div>
                 <p style='clear:{side}'>Below the float.</p><p>Plain.</p>"
            ));
            assert_eq!(text_with(&body, "Below the float.")["properties"]["style"]["clear"], side);
            assert!(text_with(&body, "Plain.")["properties"]["style"].get("clear").is_none());
        }

        // A clearfix (`::after { clear: both }`) makes its box hold its floats: a last empty
        // child clears them.
        let (body, codes) = compiled(
            "<style>.row::after { content: ''; display: table; clear: both }</style>
             <div class='row'><div style='float:left; width:40%'>Customer</div>
             <div style='float:right; width:40%'>Seller</div></div><p>After.</p>",
        );
        let row = all(&body, &|node| {
            node["children"].as_array().is_some_and(|children| children.len() == 3)
                && node.to_string().contains("Customer")
        });
        assert_eq!(row.len(), 1, "{body}");
        assert_eq!(row[0]["children"][0]["properties"]["style"]["float"], "left");
        assert_eq!(row[0]["children"][1]["properties"]["style"]["float"], "right");
        assert_eq!(
            row[0]["children"][2],
            json!({
                "type": "view", "properties": { "style": { "clear": "both" } }, "children": []
            })
        );
        assert!(!codes.iter().any(|code| code.contains("float")), "{codes:?}");

        // An empty box that clears is kept: what follows it goes below the floats.
        let (body, _) = compiled(
            "<div style='float:left; width:40pt; height:40pt'></div><div style='clear:both'></div>
             <p>Below.</p>",
        );
        let cleared = all(&body, &|node| node["properties"]["style"]["clear"] == "both");
        assert_eq!(cleared.len(), 1, "{body}");
        assert_eq!(cleared[0]["type"], "view");

        // A document without floats is compiled as before: `clear` there changes nothing.
        let (body, _) = compiled("<p style='clear:both'>Alone.</p>");
        assert!(text_with(&body, "Alone.")["properties"]["style"].get("clear").is_none());
    }

    #[test]
    fn a_line_break_that_clears_parts_the_text_below_the_floats() {
        let float = "<div style='float:left; width:40pt; height:40pt'></div>";
        for (written, side) in [
            ("<br clear=all>", "both"),
            ("<br clear='ALL'>", "both"),
            ("<br clear=both>", "both"),
            ("<br clear=left>", "left"),
            ("<br clear=right>", "right"),
            ("<br style='clear:both'>", "both"),
            // The author's style wins over the attribute.
            ("<br clear=all style='clear:left'>", "left"),
        ] {
            let (body, codes) = compiled(&format!("{float}Beside.{written}Below."));
            let cleared = all(&body, &|node| node["properties"]["style"]["clear"] == side);
            assert_eq!(cleared.len(), 1, "{written}: {body}");
            assert_eq!(text_with(&body, "Beside.")["children"], json!(["Beside."]), "{written}");
            assert_eq!(text_with(&body, "Below.")["children"], json!(["Below."]), "{written}");
            assert!(codes.is_empty(), "{written}: {codes:?}");
        }
        // An ordinary one, and any in a document without floats, breaks the line and no more.
        for html in [
            format!("{float}Beside.<br clear=none>Below."),
            "Beside.<br clear=all>Below.".to_owned(),
        ] {
            let (body, _) = compiled(&html);
            assert_eq!(
                text_with(&body, "Beside.")["children"],
                json!(["Beside.", "\n", "Below."]),
                "{html}"
            );
        }
    }

    #[test]
    fn a_row_and_its_cells_are_at_least_as_tall_as_they_state() {
        let (body, _) = compiled(
            "<!doctype html><style>td{padding:0}</style><table><tr height=40>\
             <td height=80>A</td><td style='height:20pt;min-height:30pt'>B</td><td>C</td></tr>\
             </table>",
        );
        let row = &all(&body, &|node| node["properties"]["role"] == "row")[0]["properties"];
        assert_eq!(row["style"]["minHeight"], json!(30.0), "{row}");
        assert!(row["style"].get("height").is_none(), "{row}");
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        for (cell, least) in cells.iter().zip([json!(60.0), json!(30.0), Value::Null]) {
            let style = &cell["properties"]["style"];
            assert_eq!(style["minHeight"], least, "{cell}");
            assert!(style.get("height").is_none(), "{cell}");
        }
    }

    #[test]
    fn a_line_with_a_box_goes_on_and_only_the_first_is_indented() {
        let (body, _) = compiled(
            "<p style='text-indent:30pt'><input type=checkbox> one<br><input type=checkbox> two\
             </p><p style='direction:rtl'><input type=checkbox> three</p>",
        );
        let lines = all(&body, &|node| node["children"][0]["type"] == "field");
        assert_eq!(lines.len(), 3, "{body}");
        let margin = |line: &Value| {
            line["children"][0]["properties"]["style"]["marginLeft"].as_f64().expect("a margin")
        };
        assert!((margin(lines[0]) - margin(lines[1]) - 30.0).abs() < 0.01, "{body}");
        for line in &lines[..2] {
            assert_eq!(line["properties"]["continueText"], true, "{line}");
            assert_eq!(line["children"][1]["properties"]["style"]["textIndent"], 0, "{line}");
        }
        // A line from right to left keeps its boxes and texts apart, as it did.
        assert!(lines[2]["properties"].get("continueText").is_none(), "{body}");
    }

    #[test]
    fn calculations_are_worked_out_in_flex_gaps_and_text() {
        let (body, codes) = compiled(
            "<!doctype html><body style='font-size:10pt'>\
             <div style='display:flex;gap:calc(1em + 2pt)'>\
             <div style='flex:0 0 calc(20pt + 1em)'>a</div><div>b</div></div>\
             <p style='font-size:calc(1em + 4pt);line-height:calc(1em + 6pt)'>sized</p>\
             <p style='font-size:clamp(8pt, 3em, 20pt)'>clamped</p>\
             <p style='font-size:min(30pt, 150%)'>least</p>",
        );
        let row = &all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row")[0];
        assert_eq!(row["properties"]["style"]["gap"], json!("12 12"), "{row}");
        assert!(row["children"][0].to_string().contains("30"), "{row}");
        let style = |label: &str| text_with(&body, label)["properties"]["style"].clone();
        assert_eq!(style("sized")["fontSize"], json!(14.0));
        assert_eq!(style("clamped")["fontSize"], json!(20.0));
        assert_eq!(style("least")["fontSize"], json!(15.0));
        assert!(codes.is_empty(), "{codes:?}");
    }

    /// A clearfix ends its box below the floats of the side its `::after` clears, as written.
    #[test]
    fn a_clearfix_clears_the_side_it_declares() {
        for side in ["left", "right", "both"] {
            let (body, _) = compiled(&format!(
                "<style>.row::after {{ content: ''; display: table; clear: {side} }}</style>
                 <div class='row'><div style='float:left; width:40%'>Customer</div></div>
                 <p>After.</p>"
            ));
            let row =
                all(&body, &|node| node["children"][0]["properties"]["style"]["float"] == "left");
            assert_eq!(row.len(), 1, "{side}: {body}");
            assert_eq!(
                row[0]["children"][1],
                json!({ "type": "view", "properties": { "style": { "clear": side } },
                        "children": [] }),
                "{side}"
            );
        }
    }

    /// The engine holds at most 1000 floats in a block formatting context. Past that the
    /// compiler keeps the rest in the flow, as it keeps a grid it cannot lay out natively, and
    /// says so; floats in formatting contexts of their own count apart.
    #[test]
    fn floats_past_the_engine_s_limit_stay_in_the_flow_and_are_reported() {
        let floats =
            |count: usize| "<div style='float:left; width:1pt; height:1pt'></div>".repeat(count);
        let floated = |body: &Value| {
            all(body, &|node| node["properties"]["style"].get("float").is_some()).len()
        };
        let reported = |codes: &[String]| {
            codes.iter().filter(|code| code.contains("past 1000 floats")).count()
        };

        let (body, codes) = compiled(&format!("{}<p>After.</p>", floats(1001)));
        assert_eq!(floated(&body), 1000);
        assert_eq!(reported(&codes), 1, "{codes:?}");

        // Floats in a plain block count with the body's.
        let (body, _) =
            compiled(&format!("{}<div>{}</div><p>After.</p>", floats(600), floats(401)));
        assert_eq!(floated(&body), 1000);

        let (body, codes) = compiled(&format!(
            "<div style='display:flow-root'>{0}</div><div style='display:flow-root'>{0}</div>",
            floats(700)
        ));
        assert_eq!(floated(&body), 1400);
        assert_eq!(reported(&codes), 0, "{codes:?}");
    }

    /// A float written before any text of its paragraph is anchored on the paragraph's first line:
    /// it is emitted as a native float just before the paragraph's text, inside the paragraph.
    #[test]
    fn an_inline_floated_image_becomes_a_float_before_its_line() {
        let (body, codes) = compiled(
            "<p style='margin:0 0 6pt'><img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z9AAAAOBAYCirZaBAAAAAElFTkSuQmCC'
                 alt='Logo' style='float:right; width:40pt; height:30pt; margin-left:6pt'>
             The text of the paragraph wraps the image.</p>",
        );
        // The paragraph's box: its margins, around the float and its text.
        let paragraph = all(&body, &|node| node["properties"]["style"]["marginTop"] == 0.0);
        assert_eq!(paragraph.len(), 1, "{body}");
        let children = paragraph[0]["children"].as_array().expect("the paragraph's boxes");
        assert_eq!(children.len(), 2, "{body}");
        assert_eq!(children[0]["type"], "image");
        assert_eq!(children[0]["properties"]["style"]["float"], "right");
        assert_eq!(children[0]["properties"]["style"]["width"], 40.0);
        assert_eq!(children[1]["type"], "text");
        assert_eq!(children[1]["children"][0], "The text of the paragraph wraps the image.");
        assert!(!codes.iter().any(|code| code.contains("float")), "{codes:?}");
    }

    /// A float in the middle of a paragraph's text floats from the line it is in. The engine
    /// cannot yet split a paragraph at a line, so the compiler keeps the image inline, as it was
    /// before floats, and says so (rule 4 of the Chromium parity plan).
    #[test]
    fn a_float_in_the_middle_of_a_paragraph_stays_inline_and_is_reported() {
        let (body, codes) = compiled(
            "<p>Text before the image <img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z9AAAAOBAYCirZaBAAAAAElFTkSuQmCC'
                 alt='Logo' style='float:right; width:40pt; height:30pt'> and after it.</p>",
        );
        assert!(
            all(&body, &|node| node["properties"]["style"].get("float").is_some()).is_empty(),
            "{body}"
        );
        assert_eq!(all(&body, &|node| node["type"] == "image").len(), 1);
        assert_eq!(
            codes.iter().filter(|code| code.starts_with("ignored_css: the property float")).count(),
            1,
            "{codes:?}"
        );
    }

    #[test]
    fn overflow_hidden_and_flow_root_make_a_block_formatting_context() {
        let float = "<div style='float:left; width:40pt; height:40pt'></div>";
        let (body, _) = compiled(&format!(
            "{float}<div class='card' style='overflow:hidden; border:1pt solid'>{float}Card text</div>
             <div style='display:flow-root'>Only text</div>
             <div style='overflow:visible; border:1pt solid'><p>Plain</p><p>Block</p></div>
             <div style='overflow:clip; border:1pt solid'><p>Clipped</p><p>Block</p></div>"
        ));
        let display = |label: &str| {
            let found = all(&body, &|node| {
                node["type"] == "view"
                    && node["children"].as_array().is_some_and(|children| {
                        children.iter().any(|child| child["children"][0] == label)
                    })
            });
            assert_eq!(found.len(), 1, "{label}: {body}");
            found[0]["properties"]["style"]["display"].clone()
        };
        assert_eq!(display("Card text"), "flow-root");
        // A flow-root that holds only text stays a box: its text must not wrap the float beside it.
        assert_eq!(display("Only text"), "flow-root");
        assert_eq!(display("Plain"), "block");
        // `overflow: clip` does not make a formatting context.
        assert_eq!(display("Clipped"), "block");

        // Without a float the boxes compile as before.
        let (body, _) = compiled(
            "<div style='overflow:hidden; border:1pt solid'><p>A</p><p>B</p></div>
             <div style='display:flow-root'>Only text</div>",
        );
        assert!(!body.to_string().contains("flow-root"), "{body}");
        assert_eq!(text_with(&body, "Only text")["type"], "text");
    }

    #[test]
    fn image_link_uses_the_ancestor_anchor() {
        let (body, _) = compiled(
            "<p><a href='https://example.org'><span><img src='data:image/png;base64,AAAA' alt='Logo'></span></a>
             <a href='javascript:alert(1)'><img src='data:image/png;base64,AAAA' alt='Unsafe'></a></p>",
        );
        let images = all(&body, &|node| node["type"] == "image");
        assert_eq!(images.len(), 2);
        assert_eq!(images[0]["properties"]["href"], "https://example.org");
        assert!(images[1]["properties"].get("href").is_none());
    }

    #[test]
    fn grids_keep_their_column_tracks_and_gaps() {
        let html = "<div style='display:grid; grid-template-columns: 1fr 2fr; gap: 2pt 14pt'>\
                    <div>a</div><div>b</div><div>c</div></div>";
        let (body, _) = compiled(html);
        let grids = native_grids(&body);

        assert_eq!(grids.len(), 1, "{body}");
        assert_eq!(grids[0]["properties"]["style"]["gridTemplateColumns"], json!(["1fr", "2fr"]));
        assert_eq!(grids[0]["properties"]["style"]["gap"], json!("2 14"));
        assert_eq!(grids[0]["children"].as_array().map(Vec::len), Some(3), "{body}");

        // The emulation, for a grid the native grid does not read, makes rows of the tracks.
        let (body, _) = compiled(&html.replace("gap:", "grid-template-rows: masonry; gap:"));
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["children"][1]["properties"]["style"]["flex"], json!("2 1 0"));
        assert_eq!(rows[0]["properties"]["style"]["gap"], json!("0 14"));
    }

    #[test]
    fn missing_image_fallback_respects_src_alt_title_and_size() {
        for source in ["", " src=''", " src='gone.png'"] {
            for alt in ["", " alt=''", " alt='Photo'"] {
                for title in ["", " title='Chart'"] {
                    for size in ["", " width='80'", " height='120'", " width='80' height='120'"] {
                        let html =
                            format!("<!doctype html><div><img{source}{alt}{title}{size}></div>");
                        for policy in ["browser", "omit"] {
                            let request =
                                json!({"version":1,"html":html,"onMissingResource":policy});
                            let result = compile(request.as_object().unwrap(), &[]).unwrap();
                            let layout = result.body["layout"].to_string();
                            let browser = policy == "browser";
                            let both = size.contains("width") && size.contains("height");
                            let fallback = alt.is_empty() && !title.is_empty();
                            assert_eq!(
                                layout.contains("Chart"),
                                browser && fallback,
                                "{html} {layout}"
                            );
                            assert_eq!(
                                layout.contains("Photo"),
                                browser && alt.contains("Photo"),
                                "{html}"
                            );
                            let tall = browser
                                && size.contains("height")
                                && !alt.contains("Photo")
                                && (both || (source.is_empty() && !fallback));
                            assert_eq!(layout.contains("\"height\":90"), tall, "{html} {layout}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn missing_images_and_fonts_without_a_fallback_stop_the_document() {
        let request = json!({ "version": 1, "html": "<p style='font-family: Brand'>x <img src='logo.png'></p>" });
        let refused = compile(request.as_object().expect("an object"), &["Helvetica".to_owned()])
            .err()
            .expect("refused");
        let codes: Vec<&str> = refused.list.iter().map(|entry| entry.code).collect();

        assert!(codes.contains(&"missing_resource") && codes.contains(&"font_substituted"));

        let (_, codes) = compiled("<p style=\"font-family: Brand, sans-serif\">x</p>");

        assert!(codes.iter().any(|code| code.starts_with("font_substituted")));
    }

    #[test]
    fn running_footer_keeps_the_text_style_of_its_source() {
        let (body, codes) = compiled(
            "<!doctype html><style>
               @page { @bottom-right { content: element(foot); font-family: monospace } }
               html { font-family: serif; color: red }
               body { font-family: Archivo, sans-serif; font-size: 10pt; font-weight: 600;
                      font-style: italic; letter-spacing: 0.2em; line-height: 150%;
                      text-align: center }
               .foot { position: running(foot); font-size: 8pt }
             </style>
             <div class='foot' style='color: #555'>Footer <br>text</div><p>Body text</p>",
        );
        let fixed = all(&body, &|node| node["properties"]["fixed"] == true);
        assert!(codes.is_empty(), "{codes:?}");
        assert_eq!(fixed.len(), 1);
        let style = &fixed[0]["children"][0]["properties"]["style"];
        assert_eq!(style["fontFamily"], "Archivo, sans-serif");
        assert_eq!(style["fontSize"], 8.0);
        assert_eq!(style["fontWeight"], 600);
        assert_eq!(style["fontStyle"], "italic");
        assert_eq!(style["color"], "#555");
        assert_eq!(style["letterSpacing"], 2.0);
        assert_eq!(style["lineHeight"], "15pt");
        assert_eq!(style["textAlign"], "right");
    }

    #[test]
    fn the_font_shorthand_resets_omitted_values_in_flow_and_in_a_margin_box() {
        let (body, codes) = compiled(
            "<!doctype html><style>
               @page { @bottom-left { content: element(foot) } }
               body { font-family: Archivo, sans-serif; font-weight: 700;
                      font-style: italic; line-height: 2 }
               .foot { position: running(foot); font: 8pt Archivo, sans-serif }
               p { --caption-font: 8pt Archivo, sans-serif; font: var(--caption-font) }
             </style>
             <footer class='foot'>Margin label<br>Second line</footer><p>Body label</p>",
        );
        assert!(codes.is_empty(), "{codes:?}");
        for label in ["Margin label", "Body label"] {
            let text = all(&body, &|node| node["children"][0] == label);
            assert_eq!(text.len(), 1, "{label}");
            let style = &text[0]["properties"]["style"];
            assert_eq!(style["fontSize"], 8.0);
            assert_eq!(style["fontWeight"], 400);
            assert_eq!(style["fontStyle"], "normal");
            assert_eq!(style["lineHeight"], "normal");
        }
    }

    #[test]
    fn the_font_shorthand_respects_inherit_revert_and_invalid_values() {
        let (body, codes) = compiled(
            "<!doctype html><style>
               html { font: inherit }
               body { font-size: 14pt; font-weight: 600; line-height: 2 }
               th { vertical-align: top }
               .regular { font: 10pt serif }
               .rollback { font: 10pt serif; font: revert }
               .invalid { font-weight: 500; font: nonsense 10pt serif }
               .reset { font: initial }
               .inherited { font: 9pt serif; font: var(--missing, revert) }
             </style><table><tr>
               <th class='regular'>Regular</th><th class='rollback'>UA bold</th>
               <th class='invalid'>Earlier rule</th>
             </tr></table><p class='reset'>Initial values</p><p class='inherited'>Inherited values</p>",
        );
        assert!(codes.is_empty(), "{codes:?}");
        assert_eq!(body["layout"]["children"][0]["properties"]["style"]["fontFamily"], "serif");
        for (label, weight, size, leading) in [
            ("Regular", json!(400), json!(10.0), json!("normal")),
            ("UA bold", json!(700), Value::Null, Value::Null),
            ("Earlier rule", json!(500), Value::Null, Value::Null),
            ("Initial values", json!(400), json!(12.0), json!("normal")),
            ("Inherited values", Value::Null, Value::Null, Value::Null),
        ] {
            let text = all(&body, &|node| node["children"][0] == label);
            assert_eq!(text.len(), 1, "{label}");
            let style = &text[0]["properties"]["style"];
            assert_eq!(style["fontWeight"], weight, "{label}");
            assert_eq!(style["fontSize"], size, "{label}");
            assert_eq!(style["lineHeight"], leading, "{label}");
        }
    }

    #[test]
    fn css_text_resets_survive_inheritance_and_styled_blocks() {
        let (body, codes) = compiled(
            "<!doctype html><style>
               @page { @bottom-left { content: element(foot) } }
               body { font-family: Archivo, sans-serif; font-weight: 700;
                      letter-spacing: 2pt; line-height: 3 }
               .foot { position: running(foot) }
               .reset { line-height: normal }
             </style>
             <p>Spaced <span style='letter-spacing: normal'>unspaced</span>
               <span style='font-weight: initial'>regular</span></p>
             <p class='reset'>Body line<br>Second line</p>
             <footer class='foot'><p class='reset'>Footer line<br>Second line</p></footer>",
        );
        assert!(codes.is_empty(), "{codes:?}");
        for (label, key, value) in [
            ("unspaced", "letterSpacing", json!(0)),
            ("regular", "fontWeight", json!(400)),
            ("Body line", "lineHeight", json!("normal")),
            ("Footer line", "lineHeight", json!("normal")),
        ] {
            let text = all(&body, &|node| node["children"][0] == label);
            assert_eq!(text.len(), 1, "{label}");
            assert_eq!(text[0]["properties"]["style"][key], value, "{label}");
        }
        let fixed = all(&body, &|node| node["properties"]["fixed"] == true);
        assert_eq!(fixed[0]["children"][0]["properties"]["style"]["lineHeight"], 3.0);
    }

    #[test]
    fn scaled_table_cells_preserve_a_font_shorthand_line_height_reset() {
        let (body, codes) = compiled(
            "<!doctype html><style>
               @page { size: Letter; margin: 36pt }
               body { width: 1080pt; height: 900pt; line-height: 2 }
               td { vertical-align: top; font: 14pt serif }
             </style><table><tr><td>Scaled cell</td></tr></table>",
        );
        assert!(codes.is_empty(), "{codes:?}");
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        let style = &cells[0]["properties"]["style"];
        assert_eq!(style["fontSize"], 7.0);
        assert_eq!(style["lineHeight"], "normal");
    }

    #[test]
    fn running_margin_boxes_use_visible_elements_and_accept_unstyled_images() {
        let (body, codes) = compiled(
            "<!doctype html><style>
               @page {
                 @top-center { content: element(logo) }
                 @bottom-right { content: element(foot) }
               }
               .logo { position: running(logo) }
               .foot { position: running(foot) }
               .unused { position: running(unused) }
               .hidden { display: none }
             </style>
             <img class='logo' alt='Logo' src='data:image/png;base64,\
               iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC'>
             <footer class='foot' style='text-align: left'>Visible footer</footer>
             <img class='foot hidden' src='hidden-on-element.png'>
             <div class='hidden'><img class='foot' src='hidden-by-parent.png'></div>
             <img class='unused' src='unreferenced.png'><p>Body text</p>",
        );
        let fixed = all(&body, &|node| node["properties"]["fixed"] == true);
        assert!(codes.is_empty(), "{codes:?}");
        assert_eq!(fixed.len(), 2);
        let logo = &fixed[0]["children"][0];
        assert_eq!(logo["type"], "image");
        assert!(logo["properties"]["style"].is_object());
        let footer = &fixed[1]["children"][0];
        assert_eq!(footer["children"][0], "Visible footer");
        assert_eq!(footer["properties"]["style"]["textAlign"], "left");
    }

    #[test]
    fn structural_selectors_generated_counters_and_running_footers() {
        let (body, codes) = compiled(
            "<style>
               td:last-child, li:nth-child(2n) { text-align: right }
               .pages::after { content: 'Page ' counter(page) ' of ' counter(pages) }
               .foot { position: running(foot) }
               @page { @bottom-left { content: element(foot) } }
               a:hover { color: red } p:not(.x,.y) { color: blue }
             </style>
             <div class='foot'>Footer text</div>
             <table><tr><td>a</td><td>b</td></tr></table>
             <ul><li>one</li><li>two</li></ul>
             <p class='pages'></p>
             <p>Thanks <img src='data:image/png;base64,iVBORw0KGgo=' alt='heart'> again</p>",
        );
        let right = all(&body, &|node| node["properties"]["style"]["textAlign"] == "right");
        let counters = all(&body, &|node| {
            node["properties"]["pageNumberText"] == "Page {pageNumber} of {totalPages}"
        });
        let footer = all(&body, &|node| {
            node["properties"]["fixed"] == true && node.to_string().contains("Footer text")
        });
        let inline = all(&body, &|node| {
            node["properties"]["style"]["flexDirection"] == "row"
                && node["children"].as_array().is_some_and(|children| children.len() == 3)
        });

        assert!(right.len() >= 2, "{right:?}");
        assert_eq!(counters.len(), 1);
        assert_eq!(footer.len(), 1);
        assert_eq!(inline.len(), 1);
        assert!(!codes.iter().any(|code| code.contains("p:not(.x,.y)")));
        assert!(!all(&body, &|n| n["properties"]["style"]["color"] == "blue").is_empty());
    }

    /// Compiles `html` and returns the body, or the messages of the errors that stopped it.
    fn compiled_or_errors(html: &str) -> Result<Value, Vec<String>> {
        let request = json!({ "version": 1, "html": html });
        let families = ["Helvetica".to_owned()];

        compile(request.as_object().expect("an object"), &families)
            .map(|compiled| compiled.body)
            .map_err(|diagnostics| {
                diagnostics
                    .list
                    .iter()
                    .map(|entry| format!("{}: {}", entry.code, entry.message))
                    .collect()
            })
    }

    fn image_sources(body: &Value) -> Vec<String> {
        all(body, &|node| node["type"] == "image")
            .iter()
            .map(|node| node["properties"]["src"].as_str().expect("a source").to_owned())
            .collect()
    }

    const SVG_LIMIT: &str = "unsupported_svg: Inline SVGs exceed the document image size limit";

    #[test]
    fn a_repeated_svg_is_rasterised_once() {
        let icon = "<svg width='24' height='24'><circle cx='12' cy='12' r='9' fill='#c33'/></svg>";
        let other = "<svg width='24' height='24'><rect width='20' height='20' fill='#33c'/></svg>";
        let html = format!("<p>{icon} one</p><p>{icon} two</p><p>{other}</p><p>{icon} three</p>");

        // One compile: `compiled` also compiles with sources, which rasterises again.
        crate::svg::take_rasterised();
        let body = compiled_or_errors(&html).expect("compiles");

        assert_eq!(crate::svg::take_rasterised(), 2);
        let (_, codes) = compiled(&html);
        assert!(codes.is_empty(), "{codes:?}");
        let images = all(&body, &|node| node["type"] == "image");
        assert_eq!(images.len(), 4);
        // Every placement of the icon carries the same image at the same size.
        for repeat in [1, 3] {
            assert_eq!(images[repeat]["properties"], images[0]["properties"]);
        }
        assert_ne!(images[2]["properties"]["src"], images[0]["properties"]["src"]);
    }

    #[test]
    fn svg_pixel_budget_is_charged_once_per_distinct_image_and_still_enforced() {
        // Each of these is drawn at 2048 x 2048 pixels: half the document's pixel budget.
        let square = |fill: &str| {
            format!(
                "<svg width='1024' height='1024'><rect width='9' height='9' fill='{fill}'/></svg>"
            )
        };
        let red = square("red");

        // Placing one image many times charges its pixels once.
        let repeated = compiled_or_errors(&format!("<div>{red}{red}{red}{red}</div>"))
            .expect("a repeated image is within the budget");
        assert_eq!(image_sources(&repeated).len(), 4);

        // Two distinct images of that size are still past the budget.
        let distinct = compiled_or_errors(&format!("<div>{red}{red}{}</div>", square("blue")));
        assert_eq!(distinct.map(|_| ()), Err(vec![SVG_LIMIT.to_owned()]));
    }

    #[test]
    fn svg_placements_are_charged_for_the_image_data_they_copy() {
        // Noise does not compress: its PNG is about as large as its pixels.
        let noise = "<svg width='512' height='512'><filter id='n'>\
            <feTurbulence type='fractalNoise' baseFrequency='0.9' numOctaves='3'/></filter>\
            <rect width='512' height='512' filter='url(#n)'/></svg>";
        let placed =
            |count: usize| compiled_or_errors(&format!("<div>{}</div>", noise.repeat(count)));
        let once = image_sources(&placed(1).expect("one placement compiles"))[0].len();
        let fit = crate::svg::PLACED_BYTES / once;

        // More placements fit than the pixel budget would allow if each were charged its pixels.
        assert!(
            fit as u64 * 1024 * 1024 > u64::from(crate::svg::PIXELS),
            "{once} bytes per placement"
        );
        crate::svg::take_rasterised();
        assert_eq!(placed(fit).map(|body| image_sources(&body).len()), Ok(fit));
        assert_eq!(crate::svg::take_rasterised(), 1);
        assert_eq!(placed(fit + 1).map(|_| ()), Err(vec![SVG_LIMIT.to_owned()]));
    }

    #[test]
    fn the_user_agent_sheet_styles_every_document_alike() {
        let html = "<h1>Title</h1><ul><li>one</li></ul><table><tr><td>a</td></tr></table>";
        let first = compiled(html);

        // Later documents on the same thread reuse the parsed sheet and come out the same.
        assert_eq!(compiled(html), first);
        let other = std::thread::spawn(move || compiled(html)).join().expect("compiles");
        assert_eq!(other, first);
    }

    const FAMILIES: [&str; 4] = ["Helvetica", "Times-Roman", "Courier", "Archivo"];

    /// Compiles with the source map, and returns the body, its sources and the phases.
    fn with_sources(html: &str) -> (Value, Map<String, Value>, Vec<(&'static str, f64)>) {
        let request = json!({ "version": 1, "html": html });
        let families = FAMILIES.map(str::to_owned).to_vec();
        let (compiled, map) = super::compile_with_sources(
            request.as_object().expect("an object"),
            &families,
            &HashMap::new(),
            Some(20_000),
        )
        .unwrap_or_else(|diagnostics| panic!("compiles: {:?}", diagnostics.list));

        // Keyed by pointer, as a reader of the map finds the element of a node.
        let sources = map
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(position, node)| {
                let (line, tag) = node.element.as_ref()?;

                Some((map.pointer(position), json!({ "line": line, "tag": tag })))
            })
            .collect();

        (compiled.body, sources, map.phases)
    }

    /// The JSON Pointer, in the layout, of each node `wanted` accepts.
    fn pointers(layout: &Value, wanted: &dyn Fn(&Value) -> bool) -> Vec<String> {
        let mut found = Vec::new();
        let mut pending = vec![(layout, String::new())];

        while let Some((node, pointer)) = pending.pop() {
            if wanted(node) {
                found.push(pointer.clone());
            }
            if let Some(children) = node["children"].as_array() {
                for (index, child) in children.iter().enumerate().rev() {
                    if child.is_object() {
                        pending.push((child, format!("{pointer}/children/{index}")));
                    }
                }
            }
        }

        found
    }

    fn source(sources: &Map<String, Value>, pointer: &str) -> Value {
        sources.get(pointer).cloned().unwrap_or_else(|| panic!("no source for {pointer:?}"))
    }

    #[test]
    fn lines_of_elements() {
        let (body, sources, _) = with_sources("<html><body>\n<h1>A</h1>\n\n<p>B</p></body></html>");
        let layout = &body["layout"];
        let heading = pointers(layout, &|node| node["children"] == json!(["A"]));
        let paragraph = pointers(layout, &|node| node["children"] == json!(["B"]));

        assert_eq!(heading.len(), 1, "{layout}");
        assert_eq!(paragraph.len(), 1, "{layout}");
        assert!(heading[0].starts_with("/children/0/children/"), "{}", heading[0]);
        assert_eq!(source(&sources, &heading[0]), json!({ "line": 2, "tag": "h1" }));
        assert_eq!(source(&sources, &paragraph[0]), json!({ "line": 4, "tag": "p" }));

        // Every node the body built has a line; the document and the page come from no element.
        let built = pointers(layout, &|_| true);
        for pointer in &built {
            assert_eq!(
                sources.contains_key(pointer),
                pointer.len() > "/children/0".len(),
                "{pointer}"
            );
        }
        assert_eq!(sources.len(), built.len() - 2);
        assert!(!body.to_string().contains("\\u0000"), "{body}");
    }

    #[test]
    fn nodes_listed_in_document_order() {
        let request =
            json!({ "version": 1, "html": "<h1>A</h1><table><tr><td>1</td></tr></table>" });
        let families = FAMILIES.map(str::to_owned).to_vec();
        let (compiled, map) = super::compile_with_sources(
            request.as_object().expect("an object"),
            &families,
            &HashMap::new(),
            None,
        )
        .unwrap_or_else(|diagnostics| panic!("compiles: {:?}", diagnostics.list));
        let built = pointers(&compiled.body["layout"], &|_| true);
        let listed: Vec<String> =
            (0..map.nodes.len()).map(|position| map.pointer(position)).collect();

        assert_eq!(listed, built);
        assert_eq!(map.nodes[0].parent, None);
        assert!(map.nodes[1..].iter().all(|node| node.parent.is_some()));
    }

    #[test]
    fn synthesized_nodes_take_their_element_line() {
        // A header row repeats on each page as a fixed row.
        let (body, sources, _) = with_sources(
            "<table>\n<thead><tr><th>Head</th></tr></thead>\n<tbody>\n<tr><td>Body</td></tr>\n</tbody></table>",
        );
        let fixed = pointers(&body["layout"], &|node| node["properties"]["fixed"] == true);

        assert_eq!(fixed.len(), 1, "{body}");
        assert_eq!(source(&sources, &fixed[0])["line"], 2);

        // With row spans, the header rows are grouped into one fixed row the compiler makes,
        // which takes the line of the thead it stands for.
        let (body, sources, _) = with_sources(
            "<table>\n<thead>\n<tr><th rowspan=2>A</th><th>B</th></tr>\n<tr><th>C</th></tr>\n</thead>\n<tbody><tr><td>1</td><td>2</td></tr></tbody>\n</table>",
        );
        let layout = &body["layout"];
        let fixed = pointers(layout, &|node| node["properties"]["fixed"] == true);

        assert_eq!(fixed.len(), 1, "{body}");
        assert!(
            layout.pointer(&fixed[0]).expect("a node")["properties"]["tableColumns"].is_array()
        );
        assert_eq!(source(&sources, &fixed[0]), json!({ "line": 2, "tag": "thead" }));

        // The view that centres a cell's text is made for the cell, and takes its line.
        let cells = pointers(layout, &|node| node["properties"]["role"] == "headerCell");
        let lines: Vec<Value> = cells.iter().map(|cell| source(&sources, cell)).collect();

        assert_eq!(
            lines,
            [3, 3, 4].map(|line| json!({ "line": line, "tag": "th" })).to_vec(),
            "{body}"
        );
        for cell in &cells {
            let text = format!("{cell}/children/0");

            if layout.pointer(&text).is_some_and(|text| text["type"] == "text") {
                assert_eq!(source(&sources, &text)["tag"], "th");
            }
        }
    }

    #[test]
    fn compile_unchanged() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let families = FAMILIES.map(str::to_owned).to_vec();
        let mut compared = 0;

        for directory in ["docs/examples/files", "services/html"] {
            let mut paths: Vec<_> = std::fs::read_dir(root.join(directory))
                .expect("the directory")
                .map(|entry| entry.expect("an entry").path())
                .filter(|path| path.extension().is_some_and(|extension| extension == "html"))
                .collect();

            paths.sort();
            for path in paths {
                let html = std::fs::read_to_string(&path).expect("the file");
                let request = json!({ "version": 1, "html": html });
                let request = request.as_object().expect("an object");
                let plain =
                    super::compile_with_node_limit(request, &families, &HashMap::new(), 20_000);
                let mapped =
                    super::compile_with_sources(request, &families, &HashMap::new(), Some(20_000));

                match (plain, mapped) {
                    (Ok(plain), Ok((mapped, map))) => {
                        assert!(plain.body == mapped.body, "{}", path.display());
                        assert_eq!(plain.body.to_string(), mapped.body.to_string());
                        assert!(
                            map.nodes.iter().any(|node| node.element.is_some()),
                            "{}",
                            path.display()
                        );
                    }
                    (plain, mapped) => panic!(
                        "{}: {:?} and {:?}",
                        path.display(),
                        plain.err().map(|diagnostics| diagnostics.list),
                        mapped.err().map(|diagnostics| diagnostics.list)
                    ),
                }
                compared += 1;
            }
        }

        assert!(compared >= 3, "compared {compared}");
    }

    /// The native text node whose first child is `label`.
    fn text_with<'a>(body: &'a Value, label: &str) -> &'a Value {
        let found = all(body, &|node| node["type"] == "text" && node["children"][0] == label);

        assert_eq!(found.len(), 1, "{label}");
        found[0]
    }

    fn ignored(codes: &[String]) -> Vec<&String> {
        codes.iter().filter(|code| code.starts_with("ignored_css")).collect()
    }

    #[test]
    fn typography_properties_reach_the_native_text_style() {
        let (body, codes) = compiled(
            "<p lang=\"en\" style=\"hyphens:auto;text-wrap:pretty;\
             font-variant-numeric:tabular-nums\">Typeset paragraph</p>",
        );
        let text = text_with(&body, "Typeset paragraph");
        let style = &text["properties"]["style"];

        assert_eq!(style["hyphens"], "auto");
        assert_eq!(style["textWrap"], "pretty");
        assert_eq!(style["fontVariantNumeric"], "tabular-nums");
        assert_eq!(text["properties"]["lang"], "en");
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn text_wrap_takes_wrap_pretty_and_balance_and_ignores_the_rest() {
        for value in ["wrap", "pretty", "balance"] {
            let (body, codes) = compiled(&format!("<p style=\"text-wrap:{value}\">Heading</p>"));

            assert_eq!(text_with(&body, "Heading")["properties"]["style"]["textWrap"], value);
            assert!(ignored(&codes).is_empty(), "{codes:?}");
        }

        let (body, codes) = compiled("<p style=\"text-wrap:nowrap\">Heading</p>");

        assert!(text_with(&body, "Heading")["properties"]["style"].get("textWrap").is_none());
        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
        assert!(ignored(&codes)[0].contains("text-wrap: nowrap"), "{codes:?}");
    }

    #[test]
    fn inherited_typography_is_written_once_where_it_changes() {
        let (body, codes) = compiled(
            "<div style=\"hyphens:auto;font-feature-settings:'tnum' 1\">\
               <p>Inherits</p>\
               <p style=\"hyphens:manual;font-feature-settings:normal\">Resets</p>\
               <p style=\"hyphens:initial\">Initial</p>\
             </div>",
        );
        let divs = all(&body, &|node| node["properties"]["style"]["hyphens"] == "auto");

        assert_eq!(divs.len(), 1);
        assert_eq!(divs[0]["properties"]["style"]["fontFeatureSettings"], json!({ "tnum": 1 }));

        let inherits = &text_with(&body, "Inherits")["properties"]["style"];
        let resets = &text_with(&body, "Resets")["properties"]["style"];
        let initial = &text_with(&body, "Initial")["properties"]["style"];

        assert!(inherits.get("hyphens").is_none() && inherits.get("fontFeatureSettings").is_none());
        assert_eq!(resets["hyphens"], "manual");
        assert_eq!(resets["fontFeatureSettings"], json!({}));
        assert_eq!(initial["hyphens"], "manual");
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn hyphens_none_is_manual_without_the_soft_hyphens_of_the_element() {
        let (body, codes) = compiled(
            "<p style=\"hyphens:none\">in&shy;ter&shy;na&shy;tion<span>al&shy;ly</span></p>\
             <p style=\"hyphens:manual\">in&shy;ter&shy;na&shy;tion&shy;al</p>\
             <div style=\"hyphens:none\"><p>one&shy;two</p><p style=\"hyphens:manual\">\
             three&shy;four</p></div>",
        );
        let none = text_with(&body, "internation");

        assert_eq!(none["properties"]["style"]["hyphens"], "manual");
        assert_eq!(none["children"][0], "internation");
        assert_eq!(none["children"][1]["children"][0], "ally");
        assert_eq!(
            text_with(&body, "in\u{ad}ter\u{ad}na\u{ad}tion\u{ad}al")["properties"]["style"]["hyphens"],
            "manual"
        );
        assert_eq!(text_with(&body, "onetwo")["children"][0], "onetwo");
        assert_eq!(text_with(&body, "three\u{ad}four")["properties"]["style"]["hyphens"], "manual");
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn font_feature_settings_become_tags_with_values() {
        let (body, codes) = compiled(
            "<p style='font-feature-settings: \"tnum\" 1, \"liga\" off, \"smcp\", \"ss01\" on, \"zero\" 99'>Tags</p>",
        );
        let style = &text_with(&body, "Tags")["properties"]["style"];

        assert_eq!(
            style["fontFeatureSettings"],
            json!({ "tnum": 1, "liga": 0, "smcp": 1, "ss01": 1, "zero": 99 })
        );
        assert!(ignored(&codes).is_empty(), "{codes:?}");

        let (body, codes) = compiled("<p style=\"font-feature-settings: normal\">Normal</p>");

        assert_eq!(
            text_with(&body, "Normal")["properties"]["style"]["fontFeatureSettings"],
            json!({})
        );
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn malformed_font_feature_settings_are_ignored_and_named() {
        for (declaration, shown) in [
            ("font-feature-settings: 'tnum' 100", "font-feature-settings: 'tnum' 100"),
            ("font-feature-settings: 'tnum' -1", "font-feature-settings: 'tnum' -1"),
            ("font-feature-settings: 'tn' 1", "font-feature-settings: 'tn' 1"),
            ("font-feature-settings: 'tnum' 1, liga", "font-feature-settings: 'tnum' 1, liga"),
            ("font-feature-settings: 'TNUM' 1", "font-feature-settings: 'TNUM' 1"),
            ("font-feature-settings: 'tnum' 1.5", "font-feature-settings: 'tnum' 1.5"),
        ] {
            let (body, codes) = compiled(&format!("<p style=\"{declaration}\">Plain</p>"));

            assert!(
                text_with(&body, "Plain")["properties"]["style"]
                    .get("fontFeatureSettings")
                    .is_none(),
                "{declaration}"
            );
            assert_eq!(ignored(&codes).len(), 1, "{declaration}: {codes:?}");
            assert!(ignored(&codes)[0].contains(shown), "{declaration}: {codes:?}");
        }
    }

    #[test]
    fn font_variant_numeric_takes_the_native_keywords_only() {
        for value in ["normal", "tabular-nums", "oldstyle-nums", "slashed-zero"] {
            let (body, codes) =
                compiled(&format!("<p style=\"font-variant-numeric:{value}\">Figures</p>"));

            assert_eq!(
                text_with(&body, "Figures")["properties"]["style"]["fontVariantNumeric"],
                value
            );
            assert!(ignored(&codes).is_empty(), "{codes:?}");
        }

        let (body, codes) = compiled("<p style=\"font-variant-numeric:lining-nums\">Figures</p>");

        assert!(
            text_with(&body, "Figures")["properties"]["style"].get("fontVariantNumeric").is_none()
        );
        assert!(ignored(&codes)[0].contains("font-variant-numeric: lining-nums"), "{codes:?}");
    }

    #[test]
    fn nowrap_ellipsis_in_a_hidden_box_is_a_one_line_clamp() {
        let (body, codes) = compiled(
            "<p style=\"white-space:nowrap;overflow:hidden;text-overflow:ellipsis\">One line</p>",
        );
        let style = &text_with(&body, "One line")["properties"]["style"];

        assert_eq!(
            (style["maxLines"].clone(), style["textOverflow"].clone()),
            (json!(1), json!("ellipsis"))
        );
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn a_clamp_on_a_box_of_boxes_is_reported() {
        let (body, codes) = compiled("<div style=\"line-clamp:2\"><p>One</p><p>Two</p></div>");

        assert!(
            all(&body, &|node| node["properties"]["style"].get("maxLines").is_some()).is_empty()
        );
        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
        assert!(ignored(&codes)[0].contains("line-clamp: 2"), "{codes:?}");
    }

    #[test]
    fn a_list_item_of_text_takes_the_clamp() {
        let (body, codes) = compiled(
            "<ul><li style=\"white-space:nowrap;overflow:hidden;text-overflow:ellipsis\">Item</li>\
             <li style=\"line-clamp:2\">Second item</li></ul>",
        );
        let clamped = all(&body, &|node| node["properties"]["style"].get("maxLines").is_some());

        assert_eq!(clamped.len(), 2, "{body}");
        assert!(clamped.iter().all(|node| node["type"] == "text"));
        assert_eq!(clamped[0]["properties"]["style"]["maxLines"], 1);
        assert_eq!(clamped[1]["properties"]["style"]["maxLines"], 2);
        assert_eq!(clamped[1]["properties"]["style"]["textOverflow"], "ellipsis");
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn a_clamp_on_an_inline_span_is_reported_once() {
        let (body, codes) =
            compiled("<p>Before <span style=\"line-clamp:2\">inside</span> after</p>");

        assert!(
            all(&body, &|node| node["properties"]["style"].get("maxLines").is_some()).is_empty()
        );
        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
        assert!(ignored(&codes)[0].contains("line-clamp: 2"), "{codes:?}");
    }

    #[test]
    fn a_clamp_on_a_fixed_float_row_is_reported() {
        let (body, codes) = compiled(
            "<div style=\"position:fixed;width:300pt;line-clamp:2\">\
             <div style=\"float:right\">Title</div></div>",
        );

        assert!(
            all(&body, &|node| node["properties"]["style"].get("maxLines").is_some()).is_empty()
        );
        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
    }

    #[test]
    fn a_clamped_fixed_text_keeps_its_clamp_in_the_box_that_wraps_it() {
        let (body, codes) = compiled(
            "<div><p style='position:fixed;top:10pt;left:10pt;line-clamp:2'>Header text</p></div>",
        );
        let clamped = all(&body, &|node| node["properties"]["style"]["maxLines"] == 2);

        assert_eq!(clamped.len(), 1, "{body}");
        assert_eq!(clamped[0]["children"][0], "Header text");
        assert_eq!(clamped[0]["properties"]["fixed"], true);
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn a_clamped_empty_paragraph_is_not_reported() {
        let (_, codes) = compiled("<p style=\"line-clamp:2\"></p><p>Text</p>");

        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn line_clamp_is_max_lines_with_an_ellipsis() {
        for property in ["-webkit-line-clamp", "line-clamp"] {
            let (body, _) = compiled(&format!("<p style=\"{property}:3\">Clamped</p>"));
            let style = &text_with(&body, "Clamped")["properties"]["style"];

            assert_eq!(style["maxLines"], 3, "{property}");
            assert_eq!(style["textOverflow"], "ellipsis", "{property}");
        }

        let (body, codes) = compiled("<p style=\"line-clamp:none\">Free</p>");

        assert!(text_with(&body, "Free")["properties"]["style"].get("maxLines").is_none());
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn line_clamp_is_not_inherited() {
        let (body, _) = compiled("<div style=\"line-clamp:2\"><p>Child</p></div>");

        assert!(text_with(&body, "Child")["properties"]["style"].get("maxLines").is_none());
    }

    #[test]
    fn clamps_outside_the_table_are_ignored_and_named() {
        for (style, shown) in [
            ("text-overflow:ellipsis", "text-overflow: ellipsis"),
            ("white-space:nowrap;text-overflow:ellipsis", "text-overflow: ellipsis"),
            ("overflow:hidden;text-overflow:ellipsis", "text-overflow: ellipsis"),
            ("text-overflow:fade", "text-overflow: fade"),
            ("line-clamp:0", "line-clamp: 0"),
            ("-webkit-line-clamp:1001", "-webkit-line-clamp: 1001"),
            ("line-clamp:auto", "line-clamp: auto"),
        ] {
            let (body, codes) = compiled(&format!("<p style=\"{style}\">Whole</p>"));
            let node = &text_with(&body, "Whole")["properties"]["style"];

            assert!(
                node.get("maxLines").is_none() && node.get("textOverflow").is_none(),
                "{style}"
            );
            assert!(ignored(&codes).iter().any(|code| code.contains(shown)), "{style}: {codes:?}");
        }
    }

    #[test]
    fn phases_named() {
        let (_, _, phases) = with_sources("<p>Hello</p>");
        let names: Vec<&str> = phases.iter().map(|(name, _)| *name).collect();

        assert_eq!(names, ["htmlParse", "css", "htmlBuild"]);
        assert!(phases.iter().all(|(_, ms)| ms.is_finite() && *ms >= 0.0), "{phases:?}");
    }

    /// The elements that set no typography property skip its lookups: the values reach the
    /// native styles as they did when every element looked them up, through an element that
    /// declares nothing, `inherit`, `unset`, and a clamp property taken with `inherit`.
    #[test]
    fn typography_and_clamps_inherit_through_elements_that_set_none() {
        let (body, codes) = compiled(
            "<div style=\"hyphens:auto\"><div><p>Deep paragraph</p></div></div>\
             <div style=\"padding:1px;text-wrap:balance;font-variant-numeric:tabular-nums\">\
               <p style=\"text-wrap:inherit\">Inherited wrap</p>\
               <p style=\"text-wrap:unset;font-variant-numeric:unset\">Unset wrap</p>\
               <p style=\"hyphens:inherit\">Inherit with none</p>\
             </div>\
             <p style=\"hyphens:unset\">Unset alone</p>\
             <div style=\"padding:1px;line-clamp:2;text-overflow:ellipsis\">\
               <p style=\"line-clamp:inherit\">Clamp inherited</p>\
               <p style=\"text-overflow:inherit;white-space:nowrap;overflow:hidden\">\
                 Overflow inherited</p>\
             </div>",
        );
        let style_of = |label: &str| text_with(&body, label)["properties"]["style"].clone();
        let margins = json!({ "marginTop": 12.0, "marginBottom": 12.0 });
        let hyphenated = all(&body, &|node| node["properties"]["style"]["hyphens"] == "auto");
        let balanced = all(&body, &|node| node["properties"]["style"]["textWrap"] == "balance");

        // Written once, on the element that sets them, and inherited by the native tree below.
        assert_eq!(hyphenated.len(), 1, "{body}");
        assert_eq!(hyphenated[0]["children"][0]["children"][0], "Deep paragraph");
        assert_eq!(style_of("Deep paragraph"), json!({}));
        assert_eq!(balanced.len(), 1, "{body}");
        assert_eq!(balanced[0]["properties"]["style"]["fontVariantNumeric"], "tabular-nums");
        for label in ["Inherited wrap", "Unset wrap", "Inherit with none", "Unset alone"] {
            assert_eq!(style_of(label), margins, "{label}");
        }

        let clamp = |lines: u16| {
            json!({
                "marginTop": 12.0, "marginBottom": 12.0, "maxLines": lines,
                "textOverflow": "ellipsis",
            })
        };

        assert_eq!(style_of("Clamp inherited"), clamp(2));
        assert_eq!(style_of("Overflow inherited"), clamp(1));
        // The box that holds the paragraphs takes no clamp of its own.
        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
        assert!(ignored(&codes)[0].contains("line-clamp: 2 has no effect here"), "{codes:?}");
    }

    /// The native style value `key` of the one node of a styled `div` that has it, if any, and
    /// the compiler's `ignored_css` warnings.
    fn painted(css: &str, key: &str) -> (Option<Value>, Vec<String>) {
        let (body, codes) = compiled(&format!("<div style=\"height:20pt;{css}\">x</div>"));
        let found = all(&body, &|node| node["properties"]["style"].get(key).is_some());

        assert!(found.len() <= 1, "{body}");
        (
            found.first().map(|node| node["properties"]["style"][key].clone()),
            ignored(&codes).into_iter().cloned().collect(),
        )
    }

    #[test]
    fn gradients_and_box_shadows_reach_the_native_style() {
        let (body, codes) = compiled(
            "<div style=\"background:linear-gradient(90deg,#f00,#00f);\
             box-shadow:0 4px 12px rgba(0,0,0,.25)\">x</div>",
        );
        let painted =
            all(&body, &|node| node["properties"]["style"].get("backgroundImage").is_some());

        assert_eq!(painted.len(), 1, "{body}");
        let style = &painted[0]["properties"]["style"];
        assert_eq!(style["backgroundImage"], json!("linear-gradient(90deg,#f00,#00f)"));
        assert_eq!(style["boxShadow"], json!("0 3pt 9pt rgba(0,0,0,.25)"));
        // The gradient is the shorthand's image, not its color.
        assert_eq!(style.get("backgroundColor"), None, "{body}");
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn gradients_map_angles_to_degrees_and_pass_keywords_and_percentages_through() {
        for (css, expected) in [
            (
                "background-image: linear-gradient(45deg, red, blue)",
                "linear-gradient(45deg,red,blue)",
            ),
            (
                "background-image: linear-gradient(0.25turn, red, blue)",
                "linear-gradient(90deg,red,blue)",
            ),
            (
                "background-image: linear-gradient(100grad, red, blue)",
                "linear-gradient(90deg,red,blue)",
            ),
            (
                "background-image: linear-gradient(3.14159265rad, red, blue)",
                "linear-gradient(180deg,red,blue)",
            ),
            (
                "background-image: linear-gradient(to bottom right, #fff 10%, #36c 90%)",
                "linear-gradient(to bottom right,#fff 10%,#36c 90%)",
            ),
            (
                "background-image: radial-gradient(circle at 25% 75%, #fff, rgba(0, 0, 255, 0.5))",
                "radial-gradient(circle at 25% 75%,#fff,rgba(0, 0, 255, 0.5))",
            ),
            ("background-image: radial-gradient(#fff, #000)", "radial-gradient(#fff,#000)"),
            // A stop at a bare 0 is at 0%.
            (
                "background-image: linear-gradient(#fff 0, #fff 50%, #ccc 50%)",
                "linear-gradient(#fff 0%,#fff 50%,#ccc 50%)",
            ),
            // currentcolor is the element's color, as browsers compute it.
            (
                "color: #123456; background-image: linear-gradient(currentcolor, transparent)",
                "linear-gradient(#123456,transparent)",
            ),
            ("background: linear-gradient(red, blue) #eee", "linear-gradient(red,blue)"),
            // One gradient layer over the final layer's color.
            ("background: linear-gradient(red, blue), #eee", "linear-gradient(red,blue)"),
            // A size, position or repeat that leaves the gradient filling its box.
            (
                "background: linear-gradient(red, blue) center / cover no-repeat",
                "linear-gradient(red,blue)",
            ),
            (
                "background: linear-gradient(red, blue) 0 0 / 100% 100% repeat",
                "linear-gradient(red,blue)",
            ),
            (
                "background-image: linear-gradient(red, blue); background-size: auto 100%; \
                 background-position: right 0% top 0px; background-repeat: no-repeat",
                "linear-gradient(red,blue)",
            ),
        ] {
            let (image, ignored) = painted(css, "backgroundImage");

            assert_eq!(image, Some(json!(expected)), "{css}");
            assert!(ignored.is_empty(), "{css}: {ignored:?}");
        }

        // The shorthand keeps its color as before.
        for css in [
            "background: linear-gradient(red, blue) #eee",
            "background: linear-gradient(red, blue), #eee",
            "background: linear-gradient(red, blue) center / cover no-repeat #eee",
        ] {
            let (color, _) = painted(css, "backgroundColor");
            assert_eq!(color, Some(json!("#eee")), "{css}");
        }
    }

    #[test]
    fn box_shadows_take_their_lengths_in_points_and_the_current_color_by_default() {
        for (css, expected) in [
            ("box-shadow: 0 4px 12px rgba(0,0,0,.25)", "0 3pt 9pt rgba(0,0,0,.25)"),
            ("box-shadow: 1pt 2pt #000, 0 0 2px 1px red", "1pt 2pt #000, 0 0 1.5pt 0.75pt red"),
            ("box-shadow: #333 0.5em 0 0", "6pt 0 0 #333"),
            ("box-shadow: -3px -3px 0 -1px blue", "-2.25pt -2.25pt 0 -0.75pt blue"),
            ("color: #123456; box-shadow: 0 0 4pt", "0 0 4pt #123456"),
        ] {
            let (shadow, ignored) = painted(css, "boxShadow");

            assert_eq!(shadow, Some(json!(expected)), "{css}");
            assert!(ignored.is_empty(), "{css}: {ignored:?}");
        }

        assert_eq!(painted("box-shadow: none", "boxShadow"), (None, Vec::new()));
    }

    #[test]
    fn paint_values_the_native_style_refuses_are_ignored_by_declaration() {
        let stops = format!("linear-gradient({}blue)", "red, ".repeat(16));
        let refused = [
            ("background-image", "conic-gradient(red, blue)".to_owned()),
            ("background-image", "repeating-linear-gradient(red, blue 10%)".to_owned()),
            ("background-image", "url(photo.png)".to_owned()),
            (
                "background-image",
                "linear-gradient(red, blue), linear-gradient(green, white)".to_owned(),
            ),
            ("background-image", "linear-gradient(red 10px, blue)".to_owned()),
            ("background-image", "linear-gradient(red, 50%, blue)".to_owned()),
            ("background-image", "linear-gradient(red 120%, blue)".to_owned()),
            ("background-image", "linear-gradient(red, notacolor)".to_owned()),
            ("background-image", "radial-gradient(closest-side, red, blue)".to_owned()),
            ("background-image", "radial-gradient(circle at 10px 20px, red, blue)".to_owned()),
            ("background-image", stops),
            ("box-shadow", "inset 0 0 4px #000".to_owned()),
            ("box-shadow", "0 0 100px #000".to_owned()),
            ("box-shadow", "0 0 -2px #000".to_owned()),
            ("box-shadow", "2000px 0 #000".to_owned()),
            ("box-shadow", ["0 0 1px red"; 5].join(", ")),
            ("box-shadow", "10% 0 #000".to_owned()),
            ("box-shadow", "0 0 1px red blue".to_owned()),
            ("box-shadow", "0 #000".to_owned()),
        ];

        for (name, value) in refused {
            let key = if name == "box-shadow" { "boxShadow" } else { "backgroundImage" };
            let (found, ignored) = painted(&format!("{name}: {value}"), key);

            assert_eq!(found, None, "{name}: {value}");
            assert_eq!(ignored.len(), 1, "{name}: {value}: {ignored:?}");
            assert!(
                ignored[0].contains(&format!("the declaration {name}: {value} ")),
                "{ignored:?}"
            );
        }

        // A gradient placed as a tile or moved by a length is left out with what places it.
        for (css, named) in [
            (
                "background: linear-gradient(45deg,#000 25%,transparent 25%) 0 0 / 10px 10px repeat",
                "the declarations background-image: linear-gradient(45deg,#000 25%,transparent 25%); \
                 background-size: 10px 10px are not supported",
            ),
            (
                "background-image: linear-gradient(red, blue); background-size: 50% auto",
                "background-image: linear-gradient(red, blue); background-size: 50% auto",
            ),
            (
                "background-image: linear-gradient(red, blue); background-position: 10px 0",
                "background-image: linear-gradient(red, blue); background-position: 10px 0",
            ),
        ] {
            let (body, codes) = compiled(&format!("<div style=\"height:20pt;{css}\">x</div>"));
            let ignored = ignored(&codes);

            assert!(
                all(&body, &|node| node["properties"]["style"].get("backgroundImage").is_some())
                    .is_empty(),
                "{css}"
            );
            // The tile's repeat keyword is not taken for a color.
            assert!(
                all(&body, &|node| node["properties"]["style"].get("backgroundColor").is_some())
                    .is_empty(),
                "{css}"
            );
            assert_eq!(ignored.len(), 1, "{css}: {ignored:?}");
            assert!(ignored[0].contains(named), "{ignored:?}");
        }

        // A layer's comma is not part of the image a message names.
        let (_, ignored) = painted("background: url(photo.png), #fff", "backgroundImage");
        assert_eq!(ignored.len(), 1, "{ignored:?}");
        assert!(ignored[0].contains("background-image: url(photo.png) is"), "{ignored:?}");

        // A shorthand's url() image is reported; its color is kept.
        let (color, ignored) = painted("background: url(photo.png) #fff", "backgroundColor");
        assert_eq!(color, Some(json!("#fff")));
        assert_eq!(ignored.len(), 1, "{ignored:?}");
        assert!(ignored[0].contains("background-image: url(photo.png)"), "{ignored:?}");
    }

    #[test]
    fn a_background_shorthand_without_an_image_clears_an_earlier_gradient() {
        let (body, codes) = compiled(
            "<style>.a { background: linear-gradient(red, blue) } .a.b { background: #eee }</style>\
             <div class='a b' style='height:20pt'>x</div><div class='a' style='height:20pt'>y</div>",
        );
        let gradients =
            all(&body, &|node| node["properties"]["style"].get("backgroundImage").is_some());

        assert_eq!(gradients.len(), 1, "{body}");
        assert!(ignored(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn a_background_shorthand_without_a_gradient_resets_its_position_and_size() {
        let (body, codes) = compiled(
            "<style>.t { background: linear-gradient(red, blue) 0 0 / 10px 10px }\
             .t.p { background: #eee; background-image: linear-gradient(green, yellow) }</style>\
             <div class='t p' style='height:20pt'>x</div>",
        );
        let gradients =
            all(&body, &|node| node["properties"]["style"].get("backgroundImage").is_some());

        assert_eq!(gradients.len(), 1, "{body}");
        let style = &gradients[0]["properties"]["style"];
        assert_eq!(style["backgroundImage"], json!("linear-gradient(green,yellow)"));
        assert_eq!(style["backgroundColor"], json!("#eee"));
        assert!(ignored(&codes).is_empty(), "{codes:?}");

        let longhands = expand("background", "#eee");
        assert!(longhands.contains(&("background-position".to_owned(), "0% 0%".to_owned())));
        assert!(longhands.contains(&("background-size".to_owned(), "auto".to_owned())));
    }

    #[test]
    fn paint_on_an_inline_block_element_names_it() {
        let (_, codes) = compiled(
            "<p>a <span style='display: inline-block; box-shadow: 0 0 2px red'>b</span> c</p>",
        );

        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
        assert!(
            ignored(&codes)[0].contains("box-shadow has no effect on an inline-block"),
            "{codes:?}"
        );
    }

    #[test]
    fn paint_on_an_inline_element_is_ignored() {
        let (body, codes) =
            compiled("<p>a <span style='box-shadow: 0 0 2px red'>shadowed</span> word</p>");

        assert!(
            all(&body, &|node| node["properties"]["style"].get("boxShadow").is_some()).is_empty()
        );
        assert_eq!(ignored(&codes).len(), 1, "{codes:?}");
        assert!(ignored(&codes)[0].contains("box-shadow"), "{codes:?}");
    }

    const TEXT_SVG: &str = "<svg width='80' height='40' viewBox='0 0 80 40'><title>Total</title>\
        <rect width='80' height='40' fill='#eef'/><text x='4' y='24' font-size='12'>Total 42</text></svg>";

    #[test]
    fn legacy_percent_dimensions_apply_to_rules_tables_and_columns() {
        let (body, _) = compiled(
            "<hr width='80%'><hr width='80%' style='width:60%'><table width='90%' style='table-layout:fixed'><col width='30%'><col width='70%'><tr><td>a</td><th>b</th></tr></table>",
        );
        let widths = |expected: &str| {
            all(&body, &|node| node["properties"]["style"]["width"] == expected).len()
        };
        assert!(widths("80%") >= 1);
        assert!(widths("60%") >= 1);
        let tables = all(&body, &|node| node["properties"]["role"] == "table");
        assert_eq!(tables[0]["properties"]["style"]["width"], "90%");
        let cells = all(&body, &|node| {
            matches!(node["properties"]["role"].as_str(), Some("cell" | "headerCell"))
        });
        assert_eq!(cells[0]["properties"]["style"]["width"], "30%");
        assert_eq!(cells[1]["properties"]["style"]["width"], "70%");
    }

    #[test]
    fn image_percentage_attributes_are_presentational_hints() {
        let body = compiled_or_errors("<div><img src='data:image/png;base64,AA==' width='80%' height='25%'><img src='data:image/png;base64,AA==' width='80%' style='width:40%'></div>").unwrap();
        let images = all(&body, &|node| node["type"] == "image");
        assert_eq!(images[0]["properties"]["style"]["width"], "80%");
        assert_eq!(images[0]["properties"]["style"]["height"], "25%");
        assert_eq!(images[1]["properties"]["style"]["width"], "40%");
    }

    #[test]
    fn svg_attachment_dimensions_are_intrinsic_not_author_constraints() {
        use base64::Engine;
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='58' height='58' viewBox='0 0 58 58'><rect width='58' height='58'/></svg>";
        let data = base64::engine::general_purpose::STANDARD.encode(svg);
        for (attrs, present, absent) in
            [("height='70'", "height", "width"), ("style='width:70px'", "width", "height")]
        {
            let body = compiled_or_errors(&format!(
                "<img src='data:image/svg+xml;base64,{data}' {attrs}>"
            ))
            .unwrap();
            let images = all(&body, &|node| node["type"] == "image");
            let style = &images[0]["properties"]["style"];
            assert_eq!(style[present], json!(52.5), "{style}");
            assert!(style.get(absent).is_none(), "{style}");
            assert_eq!(style["aspectRatio"], json!(1.0));
            assert_eq!(style["objectFit"], "contain");
        }
    }

    #[test]
    fn inline_svg_with_text_becomes_a_native_svg_node() {
        for html in [format!("<div>{TEXT_SVG}</div>"), format!("<p>Sales {TEXT_SVG} this year</p>")]
        {
            let body = compiled_or_errors(&html).expect("compiles");
            let vectors = all(&body, &|node| node["type"] == "svg");

            assert_eq!(vectors.len(), 1, "{body}");
            assert!(image_sources(&body).is_empty(), "{body}");
            let properties = &vectors[0]["properties"];
            let source = properties["src"].as_str().expect("markup");
            assert!(source.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""), "{source}");
            assert!(source.contains(">Total 42</text>"), "{source}");
            assert_eq!(properties["style"]["width"], json!(60.0));
            assert_eq!(properties["style"]["height"], json!(30.0));
            assert_eq!(properties["alt"], json!("Total"));
            // The native svg node has no inline baseline.
            assert_eq!(properties.get("inlineBaseline"), None);
        }

        // An SVG without text is still drawn as before.
        let shapes =
            "<svg width='24' height='24'><circle cx='12' cy='12' r='9' fill='#c33'/></svg>";
        let body = compiled_or_errors(&format!("<div>{shapes}</div>")).expect("compiles");
        assert_eq!(image_sources(&body).len(), 1);
        assert!(all(&body, &|node| node["type"] == "svg").is_empty());
    }

    #[test]
    fn a_no_break_space_in_inline_svg_text_is_written_as_xml_reads_it() {
        let body = compiled_or_errors(
            "<div><svg width='80' height='20'><text x='0' y='15'>Total&nbsp;42</text></svg></div>",
        )
        .expect("compiles");
        let vectors = all(&body, &|node| node["type"] == "svg");

        assert_eq!(vectors.len(), 1, "{body}");
        let source = vectors[0]["properties"]["src"].as_str().expect("markup");
        assert!(source.contains(">Total&#160;42</text>"), "{source}");
    }

    #[test]
    fn inline_svg_text_beside_elements_the_native_profile_lacks_is_refused_as_before() {
        for markup in [
            "<svg width='10' height='10'><filter id='f'/><text x='1' y='5' filter='url(#f)'>A</text></svg>",
            "<svg width='10' height='10'><path id='p' d='M0 5H10'/><text><textPath href='#p'>A</textPath></text></svg>",
            "<svg width='10' height='10'><image href='x.png'/><text x='1' y='5'>A</text></svg>",
            "<svg width='10' height='10'><text x='1' y='5'>A</text><foreignObject/></svg>",
        ] {
            let errors = compiled_or_errors(&format!("<div>{markup}</div>")).expect_err(markup);

            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].starts_with("unsupported_svg: "), "{errors:?}");
        }
    }

    /// The chart nodes of a compiled body.
    fn charts(body: &Value) -> Vec<&Value> {
        all(body, &|node| node["type"] == "chart")
    }

    /// The `ignored_html` entries of a compile.
    fn ignored_html(codes: &[String]) -> Vec<&String> {
        codes.iter().filter(|code| code.starts_with("ignored_html")).collect()
    }

    #[test]
    fn a_pressjet_chart_element_becomes_a_native_chart() {
        let (body, codes) = compiled(
            "<pressjet-chart kind=\"bar\" alt=\"Revenue by quarter\" \
             data='{\"categories\":[\"Q1\",\"Q2\"],\"series\":[{\"name\":\"Revenue\",\"values\":[3,5]}]}' \
             style=\"width:360px;height:200px\"></pressjet-chart>",
        );
        let charts = charts(&body);

        assert_eq!(charts.len(), 1, "{body}");
        let properties = &charts[0]["properties"];

        assert_eq!(properties["kind"], "bar");
        assert_eq!(properties["alt"], "Revenue by quarter");
        assert_eq!(properties["categories"], json!(["Q1", "Q2"]));
        assert_eq!(properties["series"], json!([{ "name": "Revenue", "values": [3, 5] }]));
        assert_eq!(properties["style"]["width"], json!(270.0));
        assert_eq!(properties["style"]["height"], json!(150.0));
        assert_eq!(charts[0]["children"], json!([]));
        assert!(ignored_html(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn every_chart_attribute_maps_to_its_chart_property() {
        let (body, codes) = compiled(
            "<div><pressjet-chart kind=\"bar\" alt=\"Sales\" stacked horizontal=\"true\" \
             legend=\"top\" value-labels grid=\"false\" data-table=\"\" axis-min=\"-5\" \
             axis-max=\"1e2\" axis-title=\"EUR\" \
             data='{\"series\":[{\"values\":[1,2]},{\"values\":[3,4],\"color\":\"#0af\"}]}'>\
             <p>Fallback text for browsers</p></pressjet-chart></div>",
        );
        let charts = charts(&body);

        assert_eq!(charts.len(), 1, "{body}");
        assert_eq!(
            charts[0]["properties"],
            json!({
                "kind": "bar", "alt": "Sales",
                "series": [{ "values": [1, 2] }, { "values": [3, 4], "color": "#0af" }],
                "stacked": true, "horizontal": true, "legend": "top", "valueLabels": true,
                "grid": false, "dataTable": true,
                "axis": { "minimum": -5.0, "maximum": 100.0, "title": "EUR" },
            })
        );
        assert!(!body.to_string().contains("Fallback"), "{body}");
        assert!(ignored_html(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn a_chart_with_malformed_data_is_left_out_and_named() {
        let (body, codes) = compiled(
            "<p>Before</p><pressjet-chart kind=\"bar\" data='{\"series\":[{\"values\":[1,'>\
             </pressjet-chart><p>After</p>",
        );

        assert!(charts(&body).is_empty(), "{body}");
        assert_eq!(ignored_html(&codes).len(), 1, "{codes:?}");
        assert!(ignored_html(&codes)[0].contains("pressjet-chart"), "{codes:?}");
        assert!(ignored_html(&codes)[0].contains("data"), "{codes:?}");
        assert_eq!(all(&body, &|node| node["type"] == "text").len(), 2, "{body}");
    }

    #[test]
    fn a_chart_the_native_node_would_refuse_is_left_out_and_named() {
        for (element, reason) in [
            // A pie cannot show a negative value.
            (
                "kind=\"pie\" data='{\"categories\":[\"A\",\"B\"],\"series\":[{\"values\":[3,-1]}]}'",
                "negative",
            ),
            ("kind=\"radar\" data='{\"series\":[{\"values\":[1]}]}'", "kind"),
            ("data='{\"series\":[{\"values\":[1]}]}'", "kind"),
            ("kind=\"bar\" stacked=\"yes\" data='{\"series\":[{\"values\":[1]}]}'", "stacked"),
            ("kind=\"bar\" colour=\"red\" data='{\"series\":[{\"values\":[1]}]}'", "colour"),
            ("kind=\"bar\" data='{\"kind\":\"bar\",\"series\":[{\"values\":[1]}]}'", "kind"),
            ("kind=\"bar\" axis-min=\"ten\" data='{\"series\":[{\"values\":[1]}]}'", "axis-min"),
            ("kind=\"bar\" style=\"width:20px\" data='{\"series\":[{\"values\":[1]}]}'", "width"),
            ("kind=\"bar\" style=\"width:50%\" data='{\"series\":[{\"values\":[1]}]}'", "width"),
        ] {
            let (body, codes) = compiled(&format!("<pressjet-chart {element}></pressjet-chart>"));

            assert!(charts(&body).is_empty(), "{element}: {body}");
            assert_eq!(ignored_html(&codes).len(), 1, "{element}: {codes:?}");
            assert!(ignored_html(&codes)[0].contains("pressjet-chart"), "{element}: {codes:?}");
            assert!(ignored_html(&codes)[0].contains(reason), "{element}: {codes:?}");
        }
    }

    /// The size an `ignored_html` finding asks for: "make it at least W × H pt".
    fn asked_for(finding: &str) -> (u32, u32) {
        let (_, size) = finding.split_once("make it at least ").expect(finding);
        let size = size.strip_suffix(" pt").expect(finding);
        let (width, height) = size.split_once(" \u{d7} ").expect(finding);

        (width.parse().expect(finding), height.parse().expect(finding))
    }

    #[test]
    fn a_chart_too_small_for_its_labels_is_left_out_and_asked_to_grow() {
        let series = "{\"categories\":[\"Q1\",\"Q2\"],\"series\":[{\"name\":\"A\",\"values\":[3,5]},\
                      {\"name\":\"B\",\"values\":[2,4]}]}";
        let slices = "{\"categories\":[\"A\",\"B\"],\"series\":[{\"values\":[3,5]}]}";
        let huge = "{\"points\":[{\"values\":[[0,1],[1e300,2]]}]}";

        for (attributes, data, size) in [
            (
                "kind=\"bar\" legend=\"top\" axis-title=\"EUR\" value-labels",
                series,
                "80pt;height:50pt",
            ),
            ("kind=\"line\"", series, "200pt;height:40pt"),
            ("kind=\"bar\" horizontal value-labels", series, "60pt;height:120pt"),
            ("kind=\"pie\"", slices, "70pt;height:70pt"),
            ("kind=\"donut\" legend=\"bottom\"", slices, "100pt;height:36pt"),
            ("kind=\"scatter\"", huge, "300pt;height:200pt"),
        ] {
            let html = |size: &str| {
                format!(
                    "<p>Before</p><pressjet-chart {attributes} data='{data}' \
                     style=\"width:{size}\"></pressjet-chart>"
                )
            };
            let (body, codes) = compiled(&html(size));
            let findings = ignored_html(&codes);

            assert!(charts(&body).is_empty(), "{attributes}: {body}");
            assert_eq!(findings.len(), 1, "{attributes}: {codes:?}");
            assert!(findings[0].contains("too small for its labels"), "{findings:?}");

            // The size the finding asks for draws the chart.
            let (width, height) = asked_for(findings[0]);
            let (body, codes) = compiled(&html(&format!("{width}pt;height:{height}pt")));

            if width <= 1440 && height <= 1440 {
                assert_eq!(charts(&body).len(), 1, "{attributes}: {codes:?}");
                assert!(ignored_html(&codes).is_empty(), "{attributes}: {codes:?}");
            } else {
                // No size a chart may have is enough for its labels.
                assert!(charts(&body).is_empty(), "{attributes}: {codes:?}");
            }
        }
    }

    #[test]
    fn a_chart_with_visibility_hidden_is_not_drawn_and_not_reported() {
        let (body, codes) = compiled(
            "<p>Before</p><pressjet-chart kind=\"bar\" alt=\"Hidden\" \
             data='{\"series\":[{\"values\":[1,2]}]}' style=\"visibility:hidden\">\
             </pressjet-chart><p>After</p>",
        );

        assert!(charts(&body).is_empty(), "{body}");
        assert!(ignored_html(&codes).is_empty(), "{codes:?}");
        assert_eq!(all(&body, &|node| node["type"] == "text").len(), 2, "{body}");
    }

    #[test]
    fn chart_data_past_its_size_bound_is_not_parsed() {
        // Valid JSON, but longer than the bound: refused before it is read.
        let padding = " ".repeat(super::chart::MAXIMUM_DATA_BYTES);
        let (body, codes) = compiled(&format!(
            "<pressjet-chart kind=\"bar\" data='{{\"series\":[{{\"values\":[1]}}]}}{padding}'>\
             </pressjet-chart>"
        ));

        assert!(charts(&body).is_empty(), "{body}");
        assert_eq!(ignored_html(&codes).len(), 1, "{codes:?}");
        assert!(ignored_html(&codes)[0].contains("KiB"), "{codes:?}");
    }

    #[test]
    fn charts_keep_their_place_in_flow_inline_content_and_grids() {
        let chart = "<pressjet-chart kind=\"line\" data='{\"series\":[{\"values\":[1,3,2]}]}' \
                     style=\"margin-top:12px;break-before:page\"></pressjet-chart>";
        let (body, codes) = compiled(&format!(
            "<p>Text <span>{chart}</span> more</p>\
             <div style=\"display:grid;grid-template-columns:1fr 1fr\">{chart}{chart}</div>"
        ));
        let charts = charts(&body);

        assert_eq!(charts.len(), 3, "{body}");
        for chart in &charts {
            // The box properties sit on a view around the chart, whose own style is its size.
            assert!(chart["properties"].get("style").is_none(), "{chart}");
        }
        let around = all(&body, &|node| {
            node["children"]
                .as_array()
                .is_some_and(|children| children.len() == 1 && children[0]["type"] == "chart")
        });

        assert_eq!(around.len(), 3, "{body}");
        assert_eq!(around[0]["properties"]["style"]["marginTop"], json!(9.0));
        assert_eq!(around[0]["properties"]["break"], json!(true));
        assert!(ignored_html(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn password_input_never_reaches_the_native_document_as_a_secret_or_a_widget() {
        for mode in ["chromium", "smart"] {
            for forms in ["fillable", "static"] {
                let request = json!({
                    "version": 1, "pagination": mode, "forms": forms,
                    "html": "<input type=PASSWORD name=credential value='private-value'>"
                });
                let result =
                    compile(request.as_object().unwrap(), &["Helvetica".to_owned()]).unwrap();
                let serialized = result.body.to_string();
                assert!(!serialized.contains("private-value"));
                assert!(!serialized.contains("credential"));
                assert!(all(&result.body, &|node| node["type"] == "field").is_empty());
                assert_eq!(serialized.contains(&"•".repeat(13)), mode == "chromium");
            }
        }
    }

    #[test]
    fn date_time_and_number_inputs_become_text_fields() {
        // Each prints its value as Chromium shows it in an en-US locale.
        for (kind, value, shown) in [
            ("date", "2026-12-08", "12/08/2026"),
            ("time", "14:30", "02:30 PM"),
            ("time", "00:05:09", "12:05:09 AM"),
            ("datetime-local", "2026-12-08T09:15", "12/08/2026, 09:15 AM"),
            ("month", "2026-12", "December 2026"),
            ("week", "2026-W49", "Week 49, 2026"),
            ("number", "1250.5", "1250.5"),
            // A value the control does not take is dropped, as the browser sanitizes it.
            ("date", "8 Dec", ""),
            ("time", "2026-12-08", ""),
        ] {
            let (body, codes) =
                compiled(&format!("<input name='when' type='{kind}' value='{value}'>"));
            let fields = all(&body, &|node| node["type"] == "field");

            assert_eq!(fields.len(), 1, "{kind}: {body}");
            assert_eq!(fields[0]["properties"]["kind"], "text", "{kind}");
            assert_eq!(fields[0]["properties"]["value"], shown, "{kind} {value}");
            assert!(ignored_html(&codes).is_empty(), "{kind}: {codes:?}");
        }
    }

    #[test]
    fn empty_controls_print_chromium_masks_and_placeholders_without_a_value() {
        let (body, _) = compiled(
            "<input name='d' type='date'><input name='t' type='time'>\
             <input name='l' type='datetime-local'><input name='m' type='month'>\
             <input name='w' type='week'><input name='n' placeholder='Your name'>\
             <textarea name='x' placeholder='Notes'></textarea><input name='f' type='date' value='2026-12-08' placeholder='p'>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        let shown: Vec<(Value, Value, Value)> = fields
            .iter()
            .map(|field| {
                let properties = &field["properties"];
                (
                    properties["value"].clone(),
                    properties["placeholder"].clone(),
                    properties["placeholderColor"].clone(),
                )
            })
            .collect();

        // Date and time controls show their masks in the text colour; a placeholder is grey,
        // the engine's default. Neither is the field's value.
        let mask = |text: &str| (json!(""), json!(text), json!([0, 0, 0]));
        assert_eq!(shown[0], mask("mm/dd/yyyy"));
        assert_eq!(shown[1], mask("--:-- --"));
        assert_eq!(shown[2], mask("mm/dd/yyyy, --:-- --"));
        assert_eq!(shown[3], mask("--------- ----"));
        assert_eq!(shown[4], mask("Week --, ----"));
        assert_eq!(shown[5], (json!(""), json!("Your name"), Value::Null));
        assert_eq!(shown[6], (json!(""), json!("Notes"), Value::Null));
        // A control with a value shows the value alone.
        assert_eq!(shown[7], (json!("12/08/2026"), Value::Null, Value::Null));
    }

    #[test]
    fn an_input_with_no_printed_form_is_reported() {
        let (body, codes) = compiled("<input name='shade' type='color' value='#ff0000'>");

        assert!(all(&body, &|node| node["type"] == "field").is_empty(), "{body}");
        assert_eq!(ignored_html(&codes).len(), 1, "{codes:?}");
        assert!(ignored_html(&codes)[0].contains("type=\"color\""), "{codes:?}");

        // Hidden values and passwords stay out on purpose, without a finding.
        let (_, codes) = compiled(
            "<input name='token' type='hidden' value='1'><input name='p' type='password'>",
        );

        assert!(ignored_html(&codes).is_empty(), "{codes:?}");
    }

    #[test]
    fn inline_children_of_flex_and_grid_containers_are_items_of_their_own() {
        let (body, _) = compiled(
            "<div style='display:flex; justify-content:space-between'>\
             <span>Left</span><span style='display:inline-block'>Right</span></div>",
        );
        let rows =
            all(&body, &|node| node["properties"]["style"]["justifyContent"] == "space-between");

        assert_eq!(rows.len(), 1, "{body}");
        let items = rows[0]["children"].as_array().expect("items");
        assert_eq!(items.len(), 2, "{body}");
        assert_eq!(items[0]["children"], json!(["Left"]), "{body}");
        assert_eq!(items[1]["children"], json!(["Right"]), "{body}");

        let (body, _) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr'>\
             <span>One</span><span>Two</span><span>Three</span><span>Four</span></div>",
        );
        let items = native_grids(&body)[0]["children"].as_array().expect("items");

        assert_eq!(items.len(), 4, "{body}");
        assert_eq!(items[2]["children"], json!(["Three"]), "{body}");

        // A link that becomes an item keeps its target.
        let (body, _) = compiled(
            "<nav style='display:flex'><a href='https://example.org'>Home</a><a href='#x'>Next</a></nav>",
        );
        let links = all(&body, &|node| node["properties"]["href"] == "https://example.org");

        assert_eq!(links.len(), 1, "{body}");
    }

    #[test]
    fn auto_grid_tracks_take_their_content_width_beside_fr_tracks() {
        // The engine sizes auto tracks by their content, and stretches them when no fr track
        // takes the free space.
        let (body, _) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr auto'><div>Description</div><div>12.00</div></div>",
        );
        let style = &native_grids(&body)[0]["properties"]["style"];

        assert_eq!(style["gridTemplateColumns"], json!(["1fr", "auto"]), "{body}");

        let (body, _) = compiled(
            "<div style='display:grid; grid-template-columns: repeat(2, auto)'><div>a</div><div>b</div></div>",
        );
        let style = &native_grids(&body)[0]["properties"]["style"];

        assert_eq!(style["gridTemplateColumns"], json!(["auto", "auto"]), "{body}");
        assert!(style.get("justifyContent").is_none(), "{body}");
    }

    /// The strings of a compiled body, in order.
    fn strings(body: &Value) -> Vec<String> {
        fn walk(value: &Value, out: &mut Vec<String>) {
            match value {
                Value::String(text) => out.push(text.clone()),
                Value::Array(items) => items.iter().for_each(|item| walk(item, out)),
                Value::Object(map) => {
                    if let Some(children) = map.get("children") {
                        walk(children, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        walk(&body["layout"], &mut out);
        out
    }

    #[test]
    fn inline_blocks_with_a_box_keep_their_border_width_and_padding() {
        let (body, codes) = compiled(
            "<p>Status: <span style='display:inline-block; width:80pt; border:1pt solid black; \
             padding:2pt'>Paid</span> today</p>",
        );
        let boxes = all(&body, &|node| node["properties"]["style"]["width"] == json!(80.0));

        assert_eq!(boxes.len(), 1, "{body}");
        let style = &boxes[0]["properties"]["style"];
        assert!(style.get("borderTop").or(style.get("border")).is_some(), "{style}");
        assert_eq!(style["paddingTop"], json!(2.0), "{style}");
        assert!(codes.iter().all(|code| !code.contains("inline-block")), "{codes:?}");
        // The spaces around the box are kept as no-break spaces of the text beside it.
        assert_eq!(strings(&body), ["Status:\u{a0}", "Paid", "\u{a0}today"], "{body}");
        assert!(style.get("marginLeft").is_none() && style.get("marginRight").is_none(), "{style}");
    }

    #[test]
    fn a_list_type_attribute_sets_the_marker_below_author_rules() {
        let (body, _) = compiled(
            "<ol type='a'><li>x</li><li>y</li></ol><ol type='I'><li>z</li></ol>\
             <style>ol.c { list-style-type: decimal }</style><ol type='a' class='c'><li>w</li></ol>",
        );
        let text = strings(&body).join("|");

        assert!(text.contains("a.") && text.contains("b."), "{text}");
        assert!(text.contains("I."), "{text}");
        assert!(text.contains("1.|w") || text.contains("1. |w") || text.contains("1."), "{text}");
        assert!(!text.contains("a.|w"), "{text}");
    }

    #[test]
    fn a_table_footer_written_before_the_body_is_drawn_after_it() {
        let (body, _) = compiled(
            "<table><thead><tr><th>Head</th></tr></thead><tfoot><tr><td>Total</td></tr></tfoot>\
             <tbody><tr><td>Row one</td></tr><tr><td>Row two</td></tr></tbody></table>",
        );
        let text: Vec<String> =
            strings(&body).into_iter().filter(|text| !text.trim().is_empty()).collect();

        assert_eq!(text, ["Head", "Row one", "Row two", "Total"], "{body}");
    }

    #[test]
    fn a_table_footer_row_repeats_at_the_foot_and_is_never_split() {
        let (body, _) = compiled(
            "<table><tbody><tr><td>Row</td></tr></tbody>\
             <tfoot><tr><td>Total</td></tr><tr><td>Notes</td></tr></tfoot></table>",
        );
        let footers = all(&body, &|node| node["properties"]["repeatAtFoot"] == true);

        assert_eq!(footers.len(), 2, "{body}");
        for footer in footers {
            // Like a header row, a footer row moves whole rather than split across pages.
            assert_eq!(footer["properties"]["wrap"], json!(false), "{footer}");
            assert_eq!(footer["properties"]["role"], "row", "{footer}");
        }
    }

    #[test]
    fn a_table_footer_with_row_spans_repeats_at_the_foot_as_one_group() {
        let (body, _) = compiled(
            "<table><tbody><tr><td>1</td><td>2</td></tr></tbody>\
             <tfoot><tr><td rowspan=2>A</td><td>B</td></tr><tr><td>C</td></tr></tfoot></table>",
        );
        let tables = all(&body, &|node| node["properties"]["role"] == "table");
        let rows = tables[0]["children"].as_array().expect("rows");
        let footers = all(&body, &|node| node["properties"]["repeatAtFoot"] == true);

        // The footer's rows are joined into one group on the table's tracks, written last.
        assert_eq!(footers.len(), 1, "{body}");
        let group = rows.last().expect("a footer group");
        assert_eq!(group["properties"]["repeatAtFoot"], json!(true), "{group}");
        assert!(group["properties"]["tableColumns"].is_array(), "{group}");
        assert_eq!(group["properties"]["wrap"], json!(false), "{group}");
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| row["properties"].get("repeatAtFoot").is_none()),
            "{body}"
        );
    }

    #[test]
    fn a_control_smaller_than_a_widget_is_drawn_at_the_least_size() {
        let (body, _) = compiled(
            "<input type='checkbox' name='tiny' style='width:4pt;height:4pt'>\
             <input name='huge' style='width:2000pt'>",
        );
        let fields = all(&body, &|node| node["type"] == "field");

        assert_eq!(fields[0]["properties"]["style"]["width"], json!(8.0), "{body}");
        assert_eq!(fields[0]["properties"]["style"]["height"], json!(8.0), "{body}");
        assert_eq!(fields[1]["properties"]["style"]["width"], json!(750.0), "{body}");
    }

    #[test]
    fn controls_without_a_name_print_as_fields_of_their_own() {
        let (body, codes) = compiled(
            "<label>Name <input type='text' value='Jane'></label><input id='city' value='Rome'>\
             <input type='text' value='Ann'><textarea>Notes</textarea><input type='checkbox' checked>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        let names: Vec<&str> =
            fields.iter().filter_map(|field| field["properties"]["name"].as_str()).collect();

        assert_eq!(fields.len(), 5, "{body}");
        assert_eq!(fields[0]["properties"]["value"], "Jane", "{body}");
        // An id names the field; otherwise each control takes a name no other has.
        assert_eq!(names[1], "city", "{names:?}");
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 5, "{names:?}");
        assert!(ignored_html(&codes).is_empty(), "{codes:?}");

        let (body, _) =
            compiled("<input type='submit' value='Send'><input type='hidden' value='1'>");
        assert!(all(&body, &|node| node["type"] == "field").is_empty(), "{body}");
    }

    #[test]
    fn common_font_names_stand_for_the_standard_families() {
        for family in ["Times", "Times New Roman", "Arial", "Courier New"] {
            let (_, codes) = compiled(&format!("<p style=\"font-family: '{family}'\">x</p>"));

            assert!(
                codes.iter().all(|code| !code.starts_with("font_substituted")),
                "{family}: {codes:?}"
            );
        }
    }

    #[test]
    fn not_takes_structural_pseudo_classes_and_is_and_where_expand() {
        let (body, codes) = compiled(
            "<style>li:not(:last-child) { color: #ff0000 } p:not(:nth-child(2n)) { color: #0000ff }
               :is(h2, h3) { color: #00ff00 } ul:where(.a, .b) li { font-weight: bold }</style>
             <ul class='b'><li>a</li><li>b</li><li>c</li></ul><div><p>1</p><p>2</p><p>3</p></div>
             <h2>Two</h2><h3>Three</h3>",
        );
        let colored = |color: &str| {
            all(&body, &|node| node["properties"]["style"]["color"] == color)
                .iter()
                .flat_map(|node| strings(&json!({ "layout": node })))
                .collect::<Vec<_>>()
        };

        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        assert_eq!(colored("#ff0000"), ["a", "b"], "{body}");
        assert_eq!(colored("#0000ff"), ["1", "3"], "{body}");
        assert_eq!(colored("#00ff00"), ["Two", "Three"], "{body}");
        let bold: Vec<String> =
            all(&body, &|node| node["properties"]["style"]["fontWeight"] == 700)
                .iter()
                .flat_map(|node| strings(&json!({ "layout": node })))
                .collect();
        assert_eq!(bold, ["a", "b", "c", "Two", "Three"], "{body}");
    }

    #[test]
    fn empty_matches_elements_with_no_children_and_not_empty_the_others() {
        let (body, codes) = compiled(
            "<style>td:empty { background-color: #eeeeee } p:not(:empty) { color: #ff0000 }</style>
             <table><tr><td>One</td><td></td><td> </td></tr></table><p>Full</p><p></p>",
        );

        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        // Only the cell with nothing in it, not even a space, is empty.
        let shaded =
            all(&body, &|node| node["properties"]["style"]["backgroundColor"] == "#eeeeee");
        assert_eq!(shaded.len(), 1, "{body}");
        let red: Vec<String> =
            all(&body, &|node| node["properties"]["style"]["color"] == "#ff0000")
                .iter()
                .flat_map(|node| strings(&json!({ "layout": node })))
                .collect();
        assert_eq!(red, ["Full"], "{body}");
    }

    #[test]
    fn text_indent_moves_the_first_line_of_a_block_in() {
        let (body, codes) = compiled(
            "<style>p { text-indent: 2em; font-size: 10pt }</style>\
             <p>First paragraph</p><div style='text-indent: -15pt'>Block<p>Nested</p></div>\
             <p style='text-indent: 10%'>Share</p>",
        );
        let indents: Vec<Value> =
            all(&body, &|node| node["properties"]["style"].get("textIndent").is_some())
                .iter()
                .map(|node| node["properties"]["style"]["textIndent"].clone())
                .collect();

        assert!(codes.iter().all(|code| !code.contains("text-indent")), "{codes:?}");
        // Written where it changes, and inherited by the native tree below: the nested
        // paragraph's own rule wins over the hanging indent of its block.
        assert_eq!(indents, [json!(20.0), json!(-15.0), json!(20.0), json!("10%")], "{body}");
    }

    #[test]
    fn grid_template_rows_set_the_height_of_each_row() {
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr; grid-template-rows: 40pt repeat(2, 20pt)'>\
             <div>a</div><div>b</div><div>c</div><div>d</div><div>e</div><div>f</div></div>",
        );
        let style = &native_grids(&body)[0]["properties"]["style"];

        assert!(codes.iter().all(|code| !code.contains("grid-template-rows")), "{codes:?}");
        assert_eq!(style["gridTemplateRows"], json!(["40pt", "20pt", "20pt"]), "{body}");
    }

    #[test]
    fn aspect_ratio_is_kept_for_the_engine() {
        let (body, codes) = compiled(
            "<div style='width: 160pt; aspect-ratio: 16 / 9; background-color: #eeeeee'></div>\
             <div style='width: 50%; aspect-ratio: 1; background-color: #dddddd'></div>",
        );

        assert!(codes.iter().all(|code| !code.contains("aspect-ratio")), "{codes:?}");
        // The engine keeps the ratio from whichever size is set, a percentage included.
        let wide = all(&body, &|node| node["properties"]["style"]["backgroundColor"] == "#eeeeee");
        let ratio = wide[0]["properties"]["style"]["aspectRatio"].as_f64().expect("a ratio");
        assert!((ratio - 16.0 / 9.0).abs() < 1e-6, "{body}");
        assert!(wide[0]["properties"]["style"].get("height").is_none(), "{body}");
        let square =
            all(&body, &|node| node["properties"]["style"]["backgroundColor"] == "#dddddd");
        assert_eq!(square[0]["properties"]["style"]["aspectRatio"], json!(1.0), "{body}");
    }

    #[test]
    fn editable_hosts_supply_a_cascading_break_word_hint() {
        let wraps = |html: &str| {
            let (body, _) = compiled(html);
            !all(&body, &|node| node["properties"]["style"]["overflowWrap"] == "break-word")
                .is_empty()
        };
        for attr in ["contenteditable", "contenteditable=TRUE", "contenteditable=plaintext-only"] {
            assert!(wraps(&format!("<div {attr}>Longidentifier</div>")), "{attr}");
        }
        for attr in ["contenteditable=false", "contenteditable=yes"] {
            assert!(!wraps(&format!("<div {attr}>Longidentifier</div>")), "{attr}");
        }
        assert!(wraps(
            "<div contenteditable><div contenteditable=false>Longidentifier</div></div>"
        ));
        assert!(!wraps(
            "<style>*{overflow-wrap:normal}</style><div contenteditable>Longidentifier</div>"
        ));
        assert!(!wraps("<div contenteditable style='overflow-wrap:normal'>Longidentifier</div>"));
        assert!(!wraps("<div contenteditable style='word-wrap:normal'>Longidentifier</div>"));
    }

    #[test]
    fn printed_textarea_uses_its_own_wrapping_and_font_defaults() {
        let request = json!({"version": 1, "forms":"static",
            "html":"<body style='font:12px sans-serif'><textarea style='width:110px;height:50px'>Longidentifier</textarea>
            <textarea style='font-family:serif;overflow-wrap:normal'>Other</textarea>"});
        let result = compile(request.as_object().unwrap(), &[]).unwrap();
        let style = &text_with(&result.body, "Longidentifier")["properties"]["style"];
        assert_eq!(style["overflowWrap"], "break-word", "{style}");
        assert_eq!(style["fontFamily"], "monospace", "{style}");
        let other = &text_with(&result.body, "Other")["properties"]["style"];
        assert_ne!(other["overflowWrap"], "break-word", "{other}");
    }

    #[test]
    fn wrapping_and_flow_values_the_engine_follows_are_not_reported() {
        let (_, codes) = compiled(
            "<p style='overflow-wrap: break-word; word-break: normal'>x</p>\
             <p style='overflow-wrap: anywhere; word-break: break-word'>y</p>\
             <div style='display:grid; grid-auto-flow: row'><div>z</div></div>",
        );

        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");

        // Breaking between any two letters, or only between words, is read too.
        let (body, codes) =
            compiled("<p style='word-break: break-all'>x</p><p style='word-break: keep-all'>y</p>");
        assert!(codes.iter().all(|code| !code.contains("word-break")), "{codes:?}");
        let rules: Vec<Value> =
            all(&body, &|node| node["properties"]["style"].get("wordBreak").is_some())
                .iter()
                .map(|node| node["properties"]["style"]["wordBreak"].clone())
                .collect();
        assert_eq!(rules, [json!("break-all"), json!("keep-all")], "{body}");
    }

    #[test]
    fn grid_items_span_columns_and_flex_items_follow_their_order() {
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr 1fr; gap: 6pt'>\
             <div style='grid-column: 1 / -1'>Full</div><div style='grid-column: span 2'>Two</div>\
             <div>One</div><div>Last</div></div>\
             <div style='display:flex'><div style='order:2'>C</div><div>A</div><div style='order:1'>B</div></div>",
        );
        let items = native_grids(&body)[0]["children"].as_array().expect("items");

        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        assert_eq!(items[0]["properties"]["style"]["gridColumn"], json!("1 / -1"), "{body}");
        assert_eq!(items[1]["properties"]["style"]["gridColumn"], json!("span 2 / auto"));
        let text: Vec<String> = strings(&body).into_iter().skip(4).collect();
        assert_eq!(text, ["A", "B", "C"], "{body}");
        assert!(!body.to_string().contains("pjOrder") && !body.to_string().contains("pjGrid"));

        // The emulation, for a grid the native grid does not read, gives each item the tracks it
        // spans.
        let (body, _) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr 1fr; gap: 6pt; \
             grid-template-rows: masonry'>\
             <div style='grid-column: 1 / -1'>Full</div><div style='grid-column: span 2'>Two</div>\
             <div>One</div><div>Last</div></div>",
        );
        let rows = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "row");
        assert_eq!(rows[0]["children"][0]["properties"]["style"]["flex"], json!("3 1 12"));
        assert_eq!(rows[1]["children"][0]["properties"]["style"]["flex"], json!("2 1 6"));
        // The last row keeps the two tracks it does not fill.
        assert_eq!(rows[2]["children"].as_array().map(Vec::len), Some(2), "{body}");
        assert_eq!(rows[2]["children"][1]["properties"]["style"]["flex"], json!("2 1 6"));
        assert!(!body.to_string().contains("pjGrid"), "{body}");
    }

    /// The views the compiler laid out on the engine's own grid.
    fn native_grids(body: &Value) -> Vec<&Value> {
        all(body, &|node| node["properties"]["style"]["display"] == "grid")
    }

    fn fallbacks(codes: &[String]) -> Vec<&String> {
        codes.iter().filter(|code| code.starts_with("html-grid-fallback")).collect()
    }

    #[test]
    fn a_grid_compiles_to_native_tracks() {
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: repeat(2, 1fr) 80px; \
             grid-template-rows: 20px minmax(10px, auto) fit-content(100px); \
             grid-auto-rows: 30px; grid-auto-columns: min-content; grid-auto-flow: column dense; \
             gap: 6pt 9pt; justify-content: start; align-items: center'>\
             <div>a</div><div>b</div><div>c</div></div>",
        );
        let grids = native_grids(&body);

        assert!(fallbacks(&codes).is_empty(), "{codes:?}");
        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        assert_eq!(grids.len(), 1, "{body}");
        let style = &grids[0]["properties"]["style"];
        assert_eq!(style["gridTemplateColumns"], json!(["1fr", "1fr", "60pt"]), "{style}");
        assert_eq!(
            style["gridTemplateRows"],
            json!(["15pt", "minmax(7.5pt, auto)", "fit-content(75pt)"]),
            "{style}"
        );
        assert_eq!(style["gridAutoRows"], json!("22.5pt"), "{style}");
        assert_eq!(style["gridAutoColumns"], json!("min-content"), "{style}");
        assert_eq!(style["gridAutoFlow"], json!("column dense"), "{style}");
        assert_eq!(style["gap"], json!("6 9"), "{style}");
        assert_eq!(style["justifyContent"], json!("flex-start"), "{style}");
        assert_eq!(style["alignItems"], json!("center"), "{style}");
        // The items are the grid's own children, not rows of the emulation.
        let items = grids[0]["children"].as_array().expect("items");
        assert_eq!(items.len(), 3, "{body}");
        assert_eq!(items[2]["children"], json!(["c"]), "{body}");

        // A grid that asks for CSS `normal` leaves the engine's defaults: auto tracks stretch,
        // and the flow is by rows.
        let (body, _) = compiled(
            "<div style='display:grid; grid-template-columns: auto 1fr; justify-content: normal; \
             align-items: stretch'><span>One</span><span>Two</span></div>",
        );
        let style = &native_grids(&body)[0]["properties"]["style"];
        assert_eq!(style["gridTemplateColumns"], json!(["auto", "1fr"]), "{style}");
        for key in ["justifyContent", "alignItems", "gridAutoFlow", "gap"] {
            assert!(style.get(key).is_none(), "{key}: {style}");
        }
    }

    #[test]
    fn grid_template_areas_place_their_items() {
        let (body, codes) = compiled(
            "<style>.layout { display: grid; grid-template-columns: 140px 1fr; \
             grid-template-areas: 'head head' 'side main' 'foot foot'; gap: 10px }\
             header { grid-area: head } aside { grid-area: side } main { grid-area: main }\
             footer { grid-column: foot-start / foot-end; grid-row: foot }</style>\
             <div class='layout'><header>H</header><aside>S</aside><main>M</main>\
             <footer>F</footer><div>Extra</div></div>",
        );
        let grids = native_grids(&body);

        assert!(fallbacks(&codes).is_empty(), "{codes:?}");
        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        assert_eq!(grids.len(), 1, "{body}");
        let style = &grids[0]["properties"]["style"];
        assert_eq!(style["gridTemplateColumns"], json!(["105pt", "1fr"]), "{style}");
        // The areas make the rows, sized by their content.
        assert_eq!(style["gridTemplateRows"], json!(["auto", "auto", "auto"]), "{style}");
        let items = grids[0]["children"].as_array().expect("items");
        let place = |index: usize| {
            let style = &items[index]["properties"]["style"];
            (style["gridRow"].clone(), style["gridColumn"].clone())
        };
        assert_eq!(place(0), (json!("1 / 2"), json!("1 / 3")), "{body}");
        assert_eq!(place(1), (json!("2 / 3"), json!("1 / 2")), "{body}");
        assert_eq!(place(2), (json!("2 / 3"), json!("2 / 3")), "{body}");
        assert_eq!(place(3), (json!("3 / 4"), json!("1 / 3")), "{body}");
        // An item that names no place is placed by the grid's flow.
        assert_eq!(place(4), (Value::Null, Value::Null), "{body}");
        assert!(!body.to_string().contains("pjGrid"), "{body}");
    }

    #[test]
    fn grid_area_shorthand_names_four_lines() {
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr 1fr'>\
             <div style='grid-area: 2 / 1 / 4 / 3'>a</div>\
             <div style='grid-area: 1 / 2'>b</div>\
             <div style='grid-area: span 2 / 3'>c</div>\
             <div style='grid-area: 1 / 1 / 2 / 2; grid-row-end: 5'>d</div>\
             <div style='grid-row: 2 / -1; grid-column: span 3'>e</div></div>",
        );
        let grids = native_grids(&body);

        assert!(fallbacks(&codes).is_empty(), "{codes:?}");
        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        let items = grids[0]["children"].as_array().expect("items");
        let place = |index: usize| {
            let style = &items[index]["properties"]["style"];
            (style["gridRow"].clone(), style["gridColumn"].clone())
        };
        // row-start / column-start / row-end / column-end.
        assert_eq!(place(0), (json!("2 / 4"), json!("1 / 3")), "{body}");
        assert_eq!(place(1), (json!("1 / auto"), json!("2 / auto")), "{body}");
        assert_eq!(place(2), (json!("span 2 / auto"), json!("3 / auto")), "{body}");
        // A later longhand overrides the shorthand's line, as in the cascade.
        assert_eq!(place(3), (json!("1 / 5"), json!("1 / 2")), "{body}");
        assert_eq!(place(4), (json!("2 / -1"), json!("span 3 / auto")), "{body}");
    }

    #[test]
    fn a_subgrid_falls_back_and_says_so() {
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: subgrid'><div>a</div><div>b</div></div>",
        );

        assert!(native_grids(&body).is_empty(), "{body}");
        assert_eq!(fallbacks(&codes).len(), 1, "{codes:?}");
        assert!(fallbacks(&codes)[0].contains("subgrid"), "{codes:?}");
        // The emulation's rows, exactly as before the native grid.
        let emulated = all(&body, &|node| node["properties"]["style"]["flexDirection"] == "column");
        assert_eq!(
            *emulated[0],
            json!({"type":"view","properties":{"style":{"display":"flex","flexDirection":"column"}},
                "children":[
                    {"type":"view","properties":{"style":{"flexDirection":"row"}},"children":[
                        {"type":"text","properties":{"style":{"flex":"1 1 0"}},"children":["a"]}]},
                    {"type":"view","properties":{"style":{"flexDirection":"row"}},"children":[
                        {"type":"text","properties":{"style":{"flex":"1 1 0"}},"children":["b"]}]}]}),
            "{body}"
        );
    }

    #[test]
    fn a_grid_gap_in_percent_reaches_the_native_grid() {
        for (gaps, expected) in [
            ("column-gap: 5%", "0 5%"),
            ("row-gap: 10%; column-gap: 12px", "10% 9"),
            ("gap: 8px", "6 6"),
        ] {
            let (body, codes) = compiled(&format!(
                "<div style='display:grid; grid-template-columns: 1fr 1fr; {gaps}'>\
                 <div>a</div><div>b</div></div>"
            ));
            let grids = native_grids(&body);

            assert!(fallbacks(&codes).is_empty(), "{gaps}: {codes:?}");
            assert_eq!(grids[0]["properties"]["style"]["gap"], json!(expected), "{gaps}");
        }
    }

    #[test]
    fn deeply_nested_track_functions_fall_back_without_overflowing() {
        // CSS nests neither: fit-content() takes a length, and a repeat() pattern holds no
        // repeat(). Parsing either by recursion would overflow the stack on untrusted HTML.
        let deep = |open: &str, close: &str, depth: usize| {
            format!("{}1px{}", open.repeat(depth), close.repeat(depth))
        };
        for (value, word) in [
            (deep("fit-content(", ")", 50_000), "track"),
            (deep("repeat(1, ", ")", 100_000), "repeat()"),
            (deep("minmax(1px, ", ")", 50_000), "track"),
            ("repeat(2, repeat(2, 1fr))".to_owned(), "repeat()"),
        ] {
            for property in ["grid-template-columns", "grid-auto-rows"] {
                let html = format!(
                    "<div style='display:grid; {property}: {value}'><div>a</div><div>b</div></div>"
                );
                let (body, codes) = compiled(&html);

                assert!(native_grids(&body).is_empty(), "{property}: {}", &value[..30]);
                assert_eq!(fallbacks(&codes).len(), 1, "{property}: {codes:?}");
                assert!(fallbacks(&codes)[0].contains(word), "{property}: {codes:?}");
            }
        }
    }

    #[test]
    fn auto_fill_falls_back_and_says_so() {
        for (html, word) in [
            (
                "<div style='display:grid; grid-template-columns: repeat(auto-fill, minmax(100px, 1fr))'><div>a</div></div>",
                "auto-fill",
            ),
            (
                "<div style='display:grid; grid-template-columns: repeat(auto-fit, 100px)'><div>a</div></div>",
                "auto-fit",
            ),
            (
                "<div style='display:grid; grid-template-columns: [a] 1fr [b] 1fr'><div>a</div></div>",
                "named line",
            ),
            (
                "<div style='display:grid; grid-template-columns: 1fr 1fr; grid-template-rows: masonry'><div>a</div></div>",
                "masonry",
            ),
            (
                "<div style='display:grid; grid-template-columns: 1fr 1fr'><div style='grid-column: nav'>a</div></div>",
                "named line",
            ),
        ] {
            let (body, codes) = compiled(html);

            assert!(native_grids(&body).is_empty(), "{html}: {body}");
            assert_eq!(fallbacks(&codes).len(), 1, "{html}: {codes:?}");
            assert!(fallbacks(&codes)[0].contains(word), "{html}: {codes:?}");
            assert!(!body.to_string().contains("pjGrid"), "{body}");
        }
    }

    #[test]
    fn images_and_fields_on_a_grid_take_their_place() {
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr; \
             grid-template-areas: \"logo logo\" \"a b\"'>\
             <img src='data:image/png;base64,YQ==' style='grid-area: logo; align-self: center'>\
             <img src='data:image/png;base64,YQ==' style='grid-column: 1 / -1'>\
             <input type='text' value='x' style='grid-area: b'></div>",
        );
        let items = native_grids(&body)[0]["children"].as_array().expect("items");
        let style = |index: usize| &items[index]["properties"]["style"];

        assert!(fallbacks(&codes).is_empty(), "{codes:?}");
        assert_eq!(style(0)["gridRow"], json!("1 / 2"), "{body}");
        assert_eq!(style(0)["gridColumn"], json!("1 / 3"), "{body}");
        assert_eq!(style(0)["alignSelf"], json!("center"), "{body}");
        assert_eq!(style(1)["gridColumn"], json!("1 / -1"), "{body}");
        assert_eq!(style(2)["gridRow"], json!("2 / 3"), "{body}");
        assert_eq!(style(2)["gridColumn"], json!("2 / 3"), "{body}");
        assert!(!body.to_string().contains("pjGrid"), "{body}");

        // An image on a line no area names leaves the grid to the emulation, which says so.
        let (body, codes) = compiled(
            "<div style='display:grid; grid-template-columns: 1fr 1fr'>\
             <img src='data:image/png;base64,YQ==' style='grid-area: nav'></div>",
        );
        assert!(native_grids(&body).is_empty(), "{body}");
        assert!(fallbacks(&codes)[0].contains("named line"), "{codes:?}");
        assert!(!body.to_string().contains("pjGrid"), "{body}");
    }

    #[test]
    fn a_grid_s_areas_are_read_once_whatever_its_number_of_items() {
        // The areas cost the same work for 2 000 items as for none: a large template is read
        // once per grid, not once per item.
        let row = format!("'{}'", (0..250).map(|n| format!("a{n}")).collect::<Vec<_>>().join(" "));
        let rows = vec![row; 4].join(" ");
        let units = |areas: bool, items: usize| {
            let template =
                if areas { format!("grid-template-areas: {rows}") } else { String::new() };
            let html = format!(
                "<div style=\"display:grid; {template}\">{}</div>",
                "<i>x</i>".repeat(items)
            );
            crate::work::take();
            compiled(&html);
            crate::work::take()
        };
        let extra = |items: usize| units(true, items).saturating_sub(units(false, items));

        assert!(extra(2_000) <= extra(0) + 2_000, "{} then {}", extra(0), extra(2_000));
    }

    #[test]
    fn a_grid_past_the_engine_s_limits_falls_back() {
        // 257 tracks, which the engine refuses, are laid out by the emulation instead.
        let (body, codes) =
            compiled("<div style='display:grid; grid-template-columns: repeat(257, 1pt)'>x</div>");
        assert!(native_grids(&body).is_empty(), "{body}");
        assert!(fallbacks(&codes)[0].contains("256"), "{codes:?}");

        let (body, codes) =
            compiled("<div style='display:grid; grid-template-columns: repeat(256, 1pt)'>x</div>");
        assert_eq!(native_grids(&body).len(), 1, "{codes:?}");

        let items = "<div>i</div>".repeat(4097);
        let (body, codes) = compiled(&format!("<div style='display:grid'>{items}</div>"));
        assert!(native_grids(&body).is_empty());
        assert!(fallbacks(&codes)[0].contains("4096"), "{codes:?}");
    }

    #[test]
    fn elements_with_the_hidden_attribute_are_not_printed() {
        let (body, _) = compiled("<p>Shown</p><p hidden>Secret</p><div hidden><p>Also</p></div>");

        assert_eq!(strings(&body), ["Shown"], "{body}");
    }

    #[test]
    fn marker_pseudo_elements_style_and_replace_list_markers() {
        let (body, codes) = compiled(
            "<style>ol li::marker { color: #ff0000; font-weight: bold } \
             ul li::marker { content: '→ '; color: #0000ff }</style>\
             <ol><li>One</li></ol><ul><li>Two</li></ul>",
        );
        let labels = all(&body, &|node| node["properties"]["role"] == "label");

        assert!(codes.iter().all(|code| !code.contains("marker")), "{codes:?}");
        assert_eq!(labels.len(), 2, "{body}");
        assert_eq!(labels[0]["properties"]["style"]["color"], "#ff0000", "{body}");
        assert_eq!(labels[0]["properties"]["style"]["fontWeight"], json!(700), "{body}");
        // A marker with content is that text, in its own colour, in place of the bullet.
        assert_eq!(labels[1]["children"], json!(["→\u{a0}"]), "{body}");
        assert_eq!(labels[1]["properties"]["style"]["color"], "#0000ff", "{body}");
    }

    #[test]
    fn first_letter_styles_the_first_letter_and_first_line_is_written_for_the_engine() {
        let (body, codes) = compiled(
            "<style>p { font-size: 12pt } p.drop::first-letter { font-size: 2em; color: #0000ff } \
             p.lead::first-line { font-weight: bold; color: #ff0000 }</style>\
             <p class='drop'>“Hello world</p><p class='lead'>First line of text</p>",
        );

        assert!(codes.iter().all(|code| !code.contains("first-")), "{codes:?}");
        // The letter, with the punctuation before it, is a span of its own.
        let letters = all(&body, &|node| node["properties"]["style"]["color"] == "#0000ff");
        assert_eq!(letters.len(), 1, "{body}");
        assert_eq!(letters[0]["children"], json!(["“H"]), "{body}");
        assert_eq!(letters[0]["properties"]["style"]["fontSize"], json!(24.0), "{body}");
        // The first line's style goes to the engine, which knows where the line ends.
        let lead = all(&body, &|node| node["properties"].get("firstLine").is_some());
        assert_eq!(lead.len(), 1, "{body}");
        assert_eq!(lead[0]["properties"]["firstLine"]["fontWeight"], json!(700), "{body}");
        assert_eq!(lead[0]["properties"]["firstLine"]["color"], "#ff0000", "{body}");
    }

    #[test]
    fn has_matches_elements_by_their_children_and_descendants() {
        let (body, codes) = compiled(
            "<style>div:has(> b) { color: #ff0000 } li:has(.done) { color: #00ff00 } \
             section:has(h2) p { color: #0000ff }</style>\
             <div><b>Bold</b></div><div><i><b>Deep</b></i></div>\
             <ul><li>Open</li><li><span class='done'>Closed</span></li></ul>\
             <section><h2>Title</h2><p>Para</p></section><section><p>Plain</p></section>",
        );
        let colored = |color: &str| {
            all(&body, &|node| node["properties"]["style"]["color"] == color)
                .iter()
                .flat_map(|node| strings(&json!({ "layout": node })))
                .collect::<Vec<_>>()
        };

        assert!(codes.iter().all(|code| !code.starts_with("ignored_css")), "{codes:?}");
        // `>` asks for a child; without it any descendant counts.
        assert_eq!(colored("#ff0000"), ["Bold"], "{body}");
        assert_eq!(colored("#00ff00"), ["Closed"], "{body}");
        assert_eq!(colored("#0000ff"), ["Para"], "{body}");
    }

    #[test]
    fn an_auto_table_asks_for_automatic_columns() {
        let (body, _) = compiled(
            "<body style='padding: 1px'><table style='margin: 6px auto'><tr><td>a</td>\
             <td>a longer cell</td></tr></table>",
        );
        let tables = all(&body, &|node| node["properties"]["role"] == "table");
        let table = tables[0];

        assert_eq!(table["properties"]["autoTableColumns"], json!(true));
        let style = &table["properties"]["style"];
        // Centred by its auto margins, as wide as its content up to its room.
        assert_eq!(style["alignSelf"], json!("center"), "{style}");
        assert_eq!(style["maxWidth"], json!("100%"), "{style}");
        assert!(style.get("marginTop").is_none(), "{style}");
        let cells = all(&body, &|node| node["properties"]["role"] == "cell");
        let columns: Vec<_> =
            cells.iter().map(|cell| &cell["properties"]["sharedColumn"]).collect();
        assert_eq!(columns, [&json!(0), &json!(1)]);

        // The table sits in a column that does not stretch it and keeps its vertical margins.
        let holders = all(&body, &|node| {
            node["children"].as_array().is_some_and(|children| {
                children.iter().any(|child| child["properties"]["role"] == "table")
            })
        });
        let holder = &holders[0]["properties"]["style"];
        assert_eq!(holder["display"], json!("flex"), "{holder}");
        assert_eq!(holder["flexDirection"], json!("column"), "{holder}");
        assert_eq!(holder["marginTop"], json!(4.5), "{holder}");
        assert_eq!(holder["marginBottom"], json!(4.5), "{holder}");

        // A table with a width keeps it, and still sizes its columns by their content.
        let (body, _) = compiled("<table style='width: 400px'><tr><td>a</td></tr></table>");
        let tables = all(&body, &|node| node["properties"]["role"] == "table");
        assert_eq!(tables[0]["properties"]["autoTableColumns"], json!(true));
        assert!(tables[0]["properties"]["style"].get("alignSelf").is_none());
    }

    #[test]
    fn padded_spans_cover_whole_fixed_tracks() {
        let (body, _) = compiled(
            "<style>table{width:100%;table-layout:fixed;border-collapse:collapse}td{padding:8px}</style><table><tr><td colspan=3>A</td><td>B</td></tr></table>",
        );
        let cells = all(&body, &|n| n["properties"]["role"] == "cell");
        assert_eq!(cells[0]["properties"]["style"]["width"], "75%");
        assert_eq!(cells[1]["properties"]["style"]["width"], "25%");
    }

    #[test]
    fn a_table_with_fixed_layout_or_percentage_widths_keeps_its_tracks() {
        // Widths in points go to the automatic layout (`columnWidth`), and so do percentages in a
        // table without a width (`columnShare`); these do not.
        for html in [
            "<table style='table-layout: fixed; width: 300px'><tr><td>a</td><td>b</td></tr></table>",
            "<table width='100%'><tr><td style='width: 50%'>a</td><td>b</td></tr></table>",
            "<table style='width: 300px'><tr><td width='40%'>a</td><td>b</td></tr></table>",
        ] {
            let (body, _) = compiled(html);
            let tables = all(&body, &|node| node["properties"]["role"] == "table");
            assert!(tables[0]["properties"].get("autoTableColumns").is_none(), "{html}");
            let style = &tables[0]["properties"]["style"];
            assert!(style.get("alignSelf").is_none(), "{html}: {style}");
            let cells = all(&body, &|node| node["properties"]["role"] == "cell");
            assert!(cells.iter().all(|cell| cell["properties"].get("sharedColumn").is_none()));
        }
    }

    #[test]
    fn a_table_with_row_spans_shares_its_columns_between_its_groups_of_rows() {
        let rows = "<tr><td rowspan='2'>a</td><td>b</td></tr><tr><td>c</td></tr>\
                    <tr><td>d</td><td>e</td></tr>";
        let table = |html: &str| {
            let (body, _) = compiled(html);
            let tables = all(&body, &|node| node["properties"]["role"] == "table");
            tables[0].clone()
        };

        // Sized by its content, up to its room.
        let automatic = table(&format!("<table>{rows}</table>"));
        assert_eq!(automatic["properties"]["autoTableColumns"], json!(true));
        assert_eq!(automatic["properties"]["style"]["maxWidth"], json!("100%"));

        // A fixed algorithm needs a definite table width, including with row spans.
        let indefinite = table(&format!("<table style='table-layout: fixed'>{rows}</table>"));
        assert_eq!(indefinite["properties"]["autoTableColumns"], json!(true));
        assert_eq!(indefinite["properties"]["style"]["maxWidth"], json!("100%"));
        assert!(indefinite["properties"]["style"]["width"].is_null());

        for html in [
            format!("<table style='table-layout: fixed; width:100%'>{rows}</table>"),
            format!("<table>{}</table>", rows.replace("<td>b", "<td width='40'>b")),
        ] {
            let stated = table(&html);
            assert_eq!(stated["properties"]["autoTableColumns"], json!(true), "{html}");
            assert_eq!(stated["properties"]["style"]["width"], json!("100%"), "{html}");
        }
    }

    #[test]
    fn the_compiled_document_asks_for_pixel_line_metrics() {
        let (body, _) = compiled("<p>x</p>");

        assert_eq!(body["layout"]["properties"]["lineMetrics"], json!("pixel"));
        assert_eq!(body["layout"]["properties"]["splitMinHeight"], json!(true));
        assert_eq!(body["layout"]["properties"]["splitFlexMargins"], json!(true));
        assert_eq!(body["layout"]["properties"]["evenColumnShare"], json!(true));
    }

    /// The one view with `columns` of a body.
    fn columns_view(body: &Value) -> &Value {
        let views = all(body, &|node| node["properties"].get("columns").is_some());
        assert_eq!(views.len(), 1, "{body}");
        views[0]
    }

    /// The `columns` a `<div>` with two paragraphs and this style compiles to, with the
    /// diagnostics.
    fn columns_of(style: &str) -> (Value, Vec<String>) {
        let (body, codes) =
            compiled(&format!("<div style='font-size:10pt; {style}'><p>One.</p><p>Two.</p></div>"));
        let views = all(&body, &|node| node["properties"].get("columns").is_some());
        assert!(views.len() <= 1, "{body}");
        (views.first().map_or(Value::Null, |view| view["properties"]["columns"].clone()), codes)
    }

    #[test]
    fn column_count_compiles_to_columns() {
        let (body, codes) = compiled(
            "<div style='column-count:3; column-gap:24px; padding:4pt'><p>One.</p><p>Two.</p></div>",
        );
        let view = columns_view(&body);
        assert_eq!(view["type"], "view");
        assert_eq!(view["properties"]["columns"], json!({ "count": 3, "gap": 18.0 }));
        assert_eq!(view["properties"]["style"]["paddingTop"], 4.0);
        assert_eq!(view["children"].as_array().map(Vec::len), Some(2));
        assert!(codes.is_empty(), "{codes:?}");

        // `normal` is one em of the element's own font, which the engine leaves by itself.
        assert_eq!(columns_of("column-count:2; column-gap:normal").0, json!({ "count": 2 }));
        assert_eq!(columns_of("column-count:2; gap:1pt 2em").0, json!({ "count": 2, "gap": 20.0 }));
        // One column is a multi-column container too, and a width alone makes one.
        assert_eq!(columns_of("column-count:1").0, json!({ "count": 1 }));
        assert_eq!(columns_of("column-width:150px").0, json!({ "width": 112.5 }));
        assert_eq!(
            columns_of("column-count:2; column-fill:auto; height:90pt").0,
            json!({ "count": 2, "fill": "auto" })
        );
        assert_eq!(columns_of("column-count:2; column-fill:balance").0, json!({ "count": 2 }));
    }

    #[test]
    fn the_columns_shorthand_reads_count_and_width_in_any_order() {
        let both = json!({ "count": 3, "width": 75.0 });

        for value in ["3 100px", "100px 3", "  100PX   3 "] {
            assert_eq!(columns_of(&format!("columns:{value}")).0, both, "{value}");
        }
        for value in ["3", "auto 3", "3 auto"] {
            assert_eq!(columns_of(&format!("columns:{value}")).0, json!({ "count": 3 }), "{value}");
        }
        for value in ["100px", "auto 100px", "100px auto"] {
            assert_eq!(
                columns_of(&format!("columns:{value}")).0,
                json!({ "width": 75.0 }),
                "{value}"
            );
        }
        for value in ["auto", "auto auto", "initial", "inherit"] {
            assert_eq!(columns_of(&format!("columns:{value}")).0, Value::Null, "{value}");
        }
        // The shorthand resets the longhand it does not name, and reads a custom property.
        assert_eq!(columns_of("column-width:9pt; columns:2").0, json!({ "count": 2 }));
        assert_eq!(columns_of("--c:100px 3; columns:var(--c)").0, both);
        assert_eq!(columns_of("--n:3; column-count:var(--n)").0, json!({ "count": 3 }));
        assert_eq!(columns_of("--n:x; column-count:var(--n)").0, Value::Null);
    }

    /// A declaration that is not CSS is ignored, so an earlier one stands, as in Chromium.
    #[test]
    fn column_values_that_are_not_css_are_ignored() {
        for value in ["0", "-1", "2.5", "3.0", "1e1", "abc", "3 4", "NaN", "none"] {
            let (columns, codes) = columns_of(&format!("column-count:2; column-count:{value}"));
            assert_eq!(columns, json!({ "count": 2 }), "{value}");
            assert!(codes.is_empty(), "{value}: {codes:?}");
        }
        for value in ["-5px", "10", "50%", "NaNpx", "normal", "1px 2px"] {
            let (columns, _) = columns_of(&format!("column-width:9pt; column-width:{value}"));
            assert_eq!(columns, json!({ "width": 9.0 }), "{value}");
        }
        for value in ["3 4", "9pt 9pt", "auto auto auto", "0 100px", "3 -1px", "none", "3 inherit"]
        {
            let (columns, _) = columns_of(&format!("columns:2; columns:{value}"));
            assert_eq!(columns, json!({ "count": 2 }), "{value}");
        }
        for value in ["-1px solid", "1px solid foo", "1px solid red blue", "auto solid", "1px fff"]
        {
            let (columns, _) = columns_of(&format!(
                "column-count:2; column-rule:1pt dotted #123456; column-rule:{value}"
            ));
            assert_eq!(columns, json!({ "count": 2, "rule": "0.75 dotted #123456" }), "{value}");
        }
        for value in ["-1pt", "auto", "3"] {
            let (columns, _) = columns_of(&format!("column-count:2; column-gap:{value}"));
            assert_eq!(columns, json!({ "count": 2 }), "{value}");
        }
        // The older names of the breaks do not take the values of columns.
        let (body, _) = compiled(
            "<div style='column-count:2'><p>One.</p><p style='page-break-before:column'>Two.</p></div>",
        );
        assert!(text_with(&body, "Two.")["properties"].get("break").is_none());
    }

    /// A value CSS takes and the engine does not is clamped or left out, and reported: the
    /// engine never refuses the document for it.
    #[test]
    fn column_values_the_engine_does_not_take_are_reported() {
        for (style, expected, named) in [
            ("column-count:40", json!({ "count": 32 }), "column-count: 40"),
            ("column-count:99999999999999", json!({ "count": 32 }), "column-count: 9999"),
            ("column-count:calc(1 + 1)", json!({ "count": 1 }), "column-count: calc(1 + 1)"),
            ("column-width:1e9px", json!({ "width": 100_000.0 }), "column-width: 1e9px"),
            ("column-width:10cqi", json!({ "count": 1 }), "column-width: 10cqi"),
            ("columns:3 calc(1px + 1em)", json!({ "count": 3 }), "column-width: calc"),
            ("column-count:2; column-gap:20%", json!({ "count": 2 }), "column-gap: 20%"),
            (
                "column-count:2; column-gap:1e9px",
                json!({ "count": 2, "gap": 100_000.0 }),
                "column-gap: 1e9px",
            ),
            ("columns:3 / 10em", json!({ "count": 3 }), "column-height"),
        ] {
            let (columns, codes) = columns_of(style);
            assert_eq!(columns, expected, "{style}");
            assert_eq!(codes.len(), 1, "{style}: {codes:?}");
            assert!(codes[0].starts_with("ignored_css: "), "{style}: {codes:?}");
            assert!(codes[0].contains(named), "{style}: {codes:?}");
        }
        // A width of the viewport is of the page area, as Chromium prints it: a tenth of the
        // default page's, 556.5 points.
        let (columns, codes) = columns_of("column-width:10vw");
        let width = columns["width"].as_f64().unwrap_or_default();
        assert!((width - 55.65).abs() < 0.01 && codes.is_empty(), "{columns} {codes:?}");
        // A width of nothing is used as 1px (CSS Multi-column §3.4), which is no difference.
        let (columns, codes) = columns_of("column-width:0");
        assert_eq!((columns, codes.len()), (json!({ "width": 0.75 }), 0));
    }

    #[test]
    fn column_rule_compiles_to_a_border_string() {
        let rule = |style: &str| {
            let (columns, codes) = columns_of(&format!("color:#123456; column-count:2; {style}"));
            (columns["rule"].clone(), codes)
        };

        for (value, expected) in [
            ("1px solid #999", json!("0.75 solid #999")),
            ("dashed red 2pt", json!("1.5 dashed red")),
            ("thin dotted currentColor", json!("0.75 dotted #123456")),
            ("solid", json!("2.25 solid #123456")),
            ("thick solid rgb(1, 2, 3)", json!("3.75 solid rgb(1, 2, 3)")),
            ("0 solid", Value::Null),
            ("1px red", Value::Null),
            ("none", Value::Null),
            ("3px hidden", Value::Null),
        ] {
            let (found, codes) = rule(&format!("column-rule:{value}"));
            assert_eq!(found, expected, "{value}");
            assert!(codes.is_empty(), "{value}: {codes:?}");
        }
        assert_eq!(
            rule("column-rule-style:solid; column-rule-width:4pt; column-rule-color:teal").0,
            "3.75 solid teal"
        );
        // The styles the engine does not draw are drawn solid, and reported.
        for line in ["double", "groove", "ridge", "inset", "outset"] {
            let (found, codes) = rule(&format!("column-rule:3pt {line} red"));
            assert_eq!(found, "3 solid red", "{line}");
            assert_eq!(codes.len(), 1, "{line}: {codes:?}");
            assert!(codes[0].contains(&format!("column-rule-style: {line}")), "{codes:?}");
        }
        // A color CSS takes and the engine does not read gives way to the text's.
        let (found, codes) = rule("column-rule:3pt solid color-mix(in srgb, red, blue)");
        assert_eq!(found, "3 solid #123456");
        assert!(codes.len() == 1 && codes[0].contains("column-rule-color"), "{codes:?}");
    }

    #[test]
    fn column_span_all_compiles() {
        let (body, codes) = compiled(
            "<article style='column-count:2'><p>One.</p><h2 style='column-span:all'>Heading</h2>
             <p>Two.</p></article>",
        );
        let view = columns_view(&body);
        assert_eq!(view["children"][1]["properties"]["columnSpan"], "all");
        assert_eq!(view["children"][1]["properties"]["role"], "heading");
        assert!(view["children"][0]["properties"].get("columnSpan").is_none());
        assert!(codes.is_empty(), "{codes:?}");

        // Only a view or a text spans: an image spans in a block of its own.
        let (body, _) = compiled(
            "<div style='column-count:2'><p>One.</p><img src='data:image/png;base64,AAAA' alt='Map'
             style='display:block; column-span:all'><p>Two.</p></div>",
        );
        let image = &columns_view(&body)["children"][1];
        assert_eq!(image["properties"]["columnSpan"], "all");
        assert_eq!(image["children"][0]["type"], "image");

        // It means nothing outside columns, on a float, an absolute or an inline element.
        for html in [
            "<h2 style='column-span:all'>Alone</h2>",
            "<div style='column-count:2'><p>One.</p><h2 style='column-span:all; float:left'>H</h2></div>",
            "<div style='column-count:2'><p>One.</p><h2 style='column-span:all; position:absolute'>H</h2></div>",
            "<div style='column-count:2'><p>One <b style='column-span:all'>bold</b>.</p></div>",
        ] {
            let (body, codes) = compiled(html);
            assert!(!body.to_string().contains("olumnSpan"), "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }
    }

    /// Only a child of the columns spans in the engine. One deeper stays in its column, and is
    /// reported where CSS would have it span.
    #[test]
    fn a_nested_column_span_stays_in_its_column_and_says_so() {
        for wrapper in ["", "padding:4pt", "position:relative"] {
            let (body, codes) = compiled(&format!(
                "<div style='column-count:2'><p>One.</p><div style='{wrapper}'><p>Two.</p>
                 <h2 id='terms' style='column-span:all'>Heading</h2></div></div>"
            ));
            assert!(!body.to_string().contains("olumnSpan"), "{body}");
            assert_eq!(codes.len(), 1, "{codes:?}");
            assert!(codes[0].starts_with("html-multicol-span-nested: "), "{codes:?}");
            assert!(codes[0].contains("<h2 id=\"terms\">"), "{codes:?}");
        }
        // In a formatting context of its own it does not span in a browser either.
        for wrapper in ["display:flow-root", "overflow:hidden", "display:flex", "float:left"] {
            let (body, codes) = compiled(&format!(
                "<div style='column-count:2'><p>One.</p><div style='{wrapper}'><p>Two.</p>
                 <h2 style='column-span:all'>Heading</h2></div></div>"
            ));
            assert!(!body.to_string().contains("olumnSpan"), "{body}");
            assert!(!codes.iter().any(|code| code.contains("span")), "{wrapper}: {codes:?}");
        }
    }

    #[test]
    fn break_before_column_compiles_to_break() {
        let breaks = |style: &str| {
            let (body, _) = compiled(&format!(
                "<div style='column-count:2'><p>One.</p><p style='{style}'>Two.</p><p>Three.</p></div>"
            ));
            ["Two.", "Three."].map(|text| text_with(&body, text)["properties"]["break"].clone())
        };
        let none = Value::Null;

        assert_eq!(breaks("break-before:column"), [json!(true), none.clone()]);
        assert_eq!(breaks("break-after:column"), [none.clone(), json!(true)]);
        assert_eq!(breaks("-webkit-column-break-before:always"), [json!(true), none.clone()]);
        assert_eq!(breaks("-webkit-column-break-after:always"), [none.clone(), json!(true)]);
        // `always` is no value of `break-before`, and browsers ignore it.
        assert_eq!(breaks("break-before:always"), [none.clone(), none]);

        // Outside columns `column` breaks nothing, and the rest is read as ever.
        let (body, _) = compiled(
            "<p>One.</p><p style='break-before:column'>Two.</p><p style='break-before:page'>Three.</p>
             <p style='break-before:always'>Four.</p>",
        );
        assert!(text_with(&body, "Two.")["properties"].get("break").is_none());
        assert_eq!(text_with(&body, "Three.")["properties"]["break"], true);
        assert_eq!(text_with(&body, "Four.")["properties"]["break"], true);
    }

    /// No column ends at a block that spans them all, nor after the last content, so a break of
    /// the column there is none, as in Chromium.
    #[test]
    fn a_column_break_beside_a_spanning_block_is_none() {
        for html in [
            "<p>One.</p><h2 style='column-span:all; break-before:column'>H</h2><p>Two.</p>",
            "<p style='break-after:column'>One.</p><h2 style='column-span:all'>H</h2><p>Two.</p>",
            "<p>One.</p><h2 style='column-span:all; break-after:column'>H</h2><p>Two.</p>",
            "<p>One.</p><p style='break-after:column'>Two.</p>",
        ] {
            let (body, _) =
                compiled(&format!("<div style='column-count:2'>{html}</div><p>After.</p>"));
            assert!(
                all(&body, &|node| node["properties"].get("break").is_some()).is_empty(),
                "{html}: {body}"
            );
        }
    }

    /// A note holds lines of text and no boxes: columns in one, or on it, are left out.
    #[test]
    fn columns_in_a_note_are_ignored_and_reported() {
        for (note, named) in [
            ("<b style='float:footnote; display:block; column-count:2'>N</b>", "<b>"),
            (
                "<b style='float:footnote'>n <i style='display:inline-block; column-count:2'>N</i></b>",
                "<i>",
            ),
            (
                "<b style='float:endnote'><u><i style='display:inline-block; columns:60pt'>N</i></u></b>",
                "<i>",
            ),
            ("<div style='float:footnote'><p style='column-count:2'>N</p></div>", "<p>"),
        ] {
            for html in
                [format!("<p>a{note}</p>"), format!("<div style='column-count:2'>a{note}</div>")]
            {
                let (body, codes) = compiled(&html);
                let columns = all(&body, &|node| node["properties"].get("columns").is_some());
                let views = all(&body, &|node| {
                    node["type"] == "view" && node.to_string().contains("\"N\"")
                });

                assert_eq!(columns.len(), usize::from(html.starts_with("<div style")), "{body}");
                assert!(
                    views.iter().all(|view| view.to_string().contains("footnoteCall")),
                    "a box in a note: {body}"
                );
                assert_eq!(codes.len(), 1, "{html}: {codes:?}");
                assert!(
                    codes[0].starts_with("ignored_css: ") && codes[0].contains(named),
                    "{html}: {codes:?}"
                );
            }
        }
    }

    #[test]
    fn legacy_page_breaks_do_not_accept_modern_values() {
        for edge in ["before", "after"] {
            for value in ["page", "RECTO", "verso", "avoid-page", "column"] {
                assert!(expand(&format!("page-break-{edge}"), value).is_empty());
            }
            assert!(expand(&format!("break-{edge}"), "always").is_empty());
            assert_eq!(
                expand(&format!("page-break-{edge}"), "always"),
                vec![(format!("break-{edge}"), "page".to_owned())]
            );
        }
    }

    /// Columns change no break outside them, in a document with columns or without.
    #[test]
    fn a_break_to_a_side_outside_columns_is_as_before() {
        for (side, native) in
            [("left", "left"), ("verso", "left"), ("right", "right"), ("recto", "right")]
        {
            for columns in ["", "<div style='column-count:2'><p>C</p></div>"] {
                let (body, codes) =
                    compiled(&format!("{columns}<p>A</p><p style='break-before:{side}'>B</p>"));
                let properties = &text_with(&body, "B")["properties"];

                assert_eq!(properties["break"], true, "{side}: {body}");
                assert_eq!(properties["breakSide"], native, "{side}: {body}");
                assert!(codes.is_empty(), "{codes:?}");
            }
        }
    }

    /// Chromium ignores a page break in columns. So does the compiler, and says so.
    #[test]
    fn a_page_break_in_columns_is_ignored_and_reported() {
        for (style, named) in [
            ("break-before:page", "break-before: page"),
            ("break-before:left", "break-before: left"),
            ("break-before:right", "break-before: right"),
            ("break-before:recto", "break-before: recto"),
            ("break-before:verso", "break-before: verso"),
            ("page-break-before:always", "break-before: page"),
            ("break-after:page", "break-after: page"),
            ("break-after:verso", "break-after: verso"),
            ("page-break-after:always", "break-after: page"),
        ] {
            for text in [
                format!("<p style='{style}'>Two.</p>"),
                format!("<section><div style='{style}'><p>Two.</p></div></section>"),
            ] {
                let (body, codes) = compiled(&format!(
                    "<div style='column-count:2'><p>One.</p>{text}<p>Three.</p></div><p>After.</p>"
                ));
                assert!(
                    all(&body, &|node| {
                        node["properties"].get("break").is_some()
                            || node["properties"].get("breakSide").is_some()
                    })
                    .is_empty(),
                    "{style}: {body}"
                );
                assert_eq!(codes.len(), 1, "{style}: {codes:?}");
                assert!(codes[0].starts_with("html-multicol-page-break: "), "{codes:?}");
                assert!(codes[0].contains(named), "{style}: {codes:?}");
            }
        }

        // The container's own breaks are around it, and a break of the column beside an ignored
        // one of the page stays.
        let (body, _) = compiled(
            "<div style='column-count:2; break-before:page'><p style='break-after:page'>One.</p>
             <p style='break-before:column'>Two.</p></div>",
        );
        assert_eq!(columns_view(&body)["properties"]["break"], true);
        assert_eq!(text_with(&body, "Two.")["properties"]["break"], true);
        // What is not printed is not reported.
        let (_, codes) = compiled(
            "<div style='column-count:2'><p>One.</p><p style='display:none; break-before:page'>Two.</p></div>",
        );
        assert!(codes.is_empty(), "{codes:?}");
    }

    /// A block that spans the columns stands between rows of them, on the page: a page break
    /// before it is one, and so are those in its content. One after it is not, in Chromium.
    #[test]
    fn a_page_break_before_a_spanning_block_breaks_the_page() {
        let spanner = |style: &str| {
            let (body, codes) = compiled(&format!(
                "<div style='column-count:2'><p>One.</p><h2 style='column-span:all; {style}'>H</h2>
                 <p>Two.</p></div>"
            ));
            let view = columns_view(&body);
            let properties = &view["children"][1]["properties"];

            assert_eq!(properties["columnSpan"], "all");
            assert!(view["children"][2]["properties"].get("break").is_none(), "{body}");
            (properties["break"].clone(), properties["breakSide"].clone(), codes)
        };

        for (style, side) in [
            ("break-before:page", Value::Null),
            ("page-break-before:always", Value::Null),
            ("break-before:left", json!("left")),
            ("break-before:verso", json!("left")),
            ("break-before:right", json!("right")),
            ("break-before:recto", json!("right")),
        ] {
            assert_eq!(spanner(style), (json!("page"), side, Vec::new()), "{style}");
        }
        let (forced, _, codes) = spanner("break-after:page");
        assert_eq!(forced, Value::Null);
        assert!(
            codes.len() == 1 && codes[0].starts_with("html-multicol-page-break: "),
            "{codes:?}"
        );

        let (body, codes) = compiled(
            "<div style='column-count:2'><p>One.</p><section style='column-span:all'><p>A</p>
             <p style='break-before:page'>B</p><p style='break-before:column'>C</p>
             <p style='break-inside:avoid-page'>D</p><p style='break-inside:avoid-column'>E</p>
             </section><p>Two.</p></div>",
        );
        let get = |text: &str, key: &str| text_with(&body, text)["properties"].get(key).cloned();
        assert_eq!(get("B", "break"), Some(json!("page")));
        assert_eq!(get("C", "break"), None);
        assert_eq!(get("D", "keepTogether"), Some(json!(true)));
        assert_eq!(get("E", "keepTogether"), None);
        assert!(codes.is_empty(), "{codes:?}");

        // One deeper in the columns does not span here, so the page does not break there.
        let (body, codes) = compiled(
            "<div style='column-count:2'><p>One.</p><div><p>Two.</p>
             <h2 style='column-span:all; break-before:left'>H</h2></div></div>",
        );
        assert!(!body.to_string().contains("\"break"), "{body}");
        for code in ["html-multicol-span-nested", "html-multicol-page-break"] {
            assert_eq!(
                codes.iter().filter(|found| found.starts_with(code)).count(),
                1,
                "{codes:?}"
            );
        }
    }

    #[test]
    fn break_avoidance_in_columns_is_between_columns() {
        let flags = |columns: &str, value: &str| {
            let (body, _) = compiled(&format!(
                "<div style='{columns}'><p style='break-inside:{value}; break-after:{value}'>One.</p>
                 <p>Two.</p></div>"
            ));
            let properties = &text_with(&body, "One.")["properties"];
            ["keepTogether", "keepWithNext"].map(|key| properties.get(key) == Some(&json!(true)))
        };

        for (value, inside, outside) in
            [("avoid", true, true), ("avoid-column", true, false), ("avoid-page", false, true)]
        {
            assert_eq!(flags("column-count:2", value), [inside; 2], "{value} in columns");
            assert_eq!(flags("", value), [outside; 2], "{value} outside columns");
        }
    }

    #[test]
    fn nested_multicol_keeps_the_inner_as_one_column_and_says_so() {
        let (body, codes) = compiled(
            "<div style='column-count:2'><p>Outer.</p><section><div style='column-count:3'>
             <p>Inner.</p><p>More.</p><h2 style='column-span:all'>Wide</h2></div></section></div>",
        );
        assert_eq!(columns_view(&body)["properties"]["columns"]["count"], 2);
        assert_eq!(codes.len(), 1, "{codes:?}");
        assert!(codes[0].starts_with("html-multicol-nested: "), "{codes:?}");
        // The inner one still starts a formatting context, and its spanning block is as wide.
        let inner = all(&body, &|node| node["properties"]["style"]["display"] == "flow-root");
        assert_eq!(inner.len(), 1, "{body}");
        assert_eq!(inner[0]["children"][0]["children"][0], "Inner.");
        assert!(!body.to_string().contains("olumnSpan"), "{body}");
    }

    /// CSS reads `column-count` only on block containers.
    #[test]
    fn only_block_containers_have_columns() {
        for display in ["flex", "grid", "inline", "table", "inline-flex"] {
            let (body, codes) = compiled(&format!(
                "<div style='display:{display}; columns:2 90pt; column-gap:7pt'><b>One</b><b>Two</b></div>"
            ));
            assert!(!body.to_string().contains("\"columns\""), "{display}: {body}");
            assert!(!codes.iter().any(|code| code.contains("column")), "{display}: {codes:?}");
        }
        // The gap keeps its meaning there.
        let (body, _) = compiled(
            "<div style='display:flex; column-count:2; column-gap:7pt'><b>One</b><b>Two</b></div>",
        );
        assert_eq!(
            all(&body, &|node| node["properties"]["style"]["gap"] == "0 7").len(),
            1,
            "{body}"
        );

        for html in [
            "<p style='column-count:2'>Only text.</p>",
            "<p>Beside <span style='display:inline-block; column-count:2'>Only text.</span></p>",
            "<ul><li style='column-count:2'>Only text.</li></ul>",
            "<table><tr><td style='column-count:2'>Only text.</td><td>Other</td></tr></table>",
            "<table><caption style='column-count:2'>Only text.</caption><tr><td>A</td></tr></table>",
            "<div style='display:flex'><div style='column-count:2'>Only text.</div></div>",
            "<div style='float:left; column-count:2'>Only text.</div>",
            "<style>body { column-count:2 }</style>Only text.",
            "<style>html { column-count:2 }</style>Only text.",
        ] {
            let (body, codes) = compiled(html);
            let view = columns_view(&body);
            assert!(view.to_string().contains("Only text."), "{html}: {body}");
            assert!(!codes.iter().any(|code| code.contains("olumn")), "{html}: {codes:?}");
        }
        // A cell's columns are a block in it, which the cell centres whole.
        let (body, _) = compiled("<table><tr><td style='column-count:2'>A</td></tr></table>");
        let cell = all(&body, &|node| node["properties"]["role"] == "cell");
        assert_eq!(cell[0]["children"][0]["properties"]["columns"]["count"], 2, "{body}");
    }

    #[test]
    fn the_webkit_column_names_are_read_as_the_standard_ones() {
        assert_eq!(
            columns_of(
                "-webkit-column-count:2; -webkit-column-gap:9pt; -webkit-column-rule:1pt solid red"
            ),
            (json!({ "count": 2, "gap": 9.0, "rule": "0.75 solid red" }), Vec::new())
        );
        assert_eq!(columns_of("-webkit-columns:3 100px").0, json!({ "count": 3, "width": 75.0 }));
        let (body, _) = compiled(
            "<div style='-webkit-column-width:90pt'><p style='-webkit-column-break-inside:avoid'>One.</p>
             <h2 style='-webkit-column-span:all'>H</h2></div>",
        );
        assert_eq!(columns_view(&body)["children"][1]["properties"]["columnSpan"], "all");
        assert_eq!(text_with(&body, "One.")["properties"]["keepTogether"], true);
        // Chromium has no such name for `column-fill`.
        let (columns, codes) = columns_of("column-count:2; -webkit-column-fill:auto");
        assert_eq!(columns, json!({ "count": 2 }));
        assert_eq!(codes.len(), 1, "{codes:?}");
    }

    /// Floats in columns stay in them, and the columns sit beside the floats around them.
    #[test]
    fn columns_are_a_formatting_context_among_floats() {
        let (body, _) = compiled(
            "<div style='float:left; width:40pt; height:40pt'></div>
             <div style='column-count:2'><p>One.</p><p>Two.</p></div>",
        );
        assert_eq!(columns_view(&body)["properties"]["style"]["display"], "flow-root");
    }

    /// The columns of a document are found in one pass, and the spanning blocks in another, so
    /// the work grows with the document whatever its nesting.
    #[test]
    fn columns_at_the_depth_limit_compile_on_a_small_stack() {
        let depth = 400;
        let html = format!(
            "{}<h2 style='column-span:all'>Deep</h2>{}",
            "<div style='column-count:2'><p>x</p>".repeat(depth),
            "</div>".repeat(depth)
        );
        let body = compile_on_small_stack(html, SMALL_STACK).expect("compiles");

        assert_eq!(columns_view(&body)["properties"]["columns"]["count"], 2);
    }

    /// The children of the view around the only columns of a document, and where the columns
    /// stand in them.
    fn around_columns(body: &Value) -> (Value, usize) {
        let outer = all(body, &|node| {
            node["children"].as_array().is_some_and(|children| {
                children.iter().any(|child| child["properties"].get("columns").is_some())
            })
        });
        assert_eq!(outer.len(), 1, "{body}");
        let children = outer[0]["children"].as_array().expect("children");
        let at = children.iter().position(|child| child["properties"].get("columns").is_some());

        (outer[0].clone(), at.expect("the columns"))
    }

    /// The engine repeats a fixed box in every column, and places an absolute one against its
    /// column: those that belong to the page, or to the box that has the columns, stand outside.
    #[test]
    fn positioned_boxes_leave_the_columns() {
        for (style, after) in [
            ("position:fixed; bottom:0; left:0", true),
            ("position:fixed; top:0; left:0; right:0", false),
            ("position:absolute; top:0; right:0", false),
            ("position:absolute; bottom:5pt; right:0", true),
        ] {
            for html in [
                format!("<p>a</p><div style='{style}'>X</div><p>b</p>"),
                format!("<p>a</p><div><p>c</p><div style='{style}'>X</div></div><p>b</p>"),
                format!(
                    "<p>a</p><div style='column-span:all'><p>c</p><p style='{style}'>X</p></div>"
                ),
            ] {
                for tag in ["div", "li"] {
                    let (body, codes) = compiled(&format!(
                        "<{tag} style='position:relative; column-count:2; border:1pt solid'>{html}</{tag}>"
                    ));
                    let (outer, at) = around_columns(&body);
                    let children = outer["children"].as_array().expect("children");
                    let place = children.iter().position(|node| node["children"][0] == "X");

                    assert_eq!(place, Some(if after { at + 1 } else { at - 1 }), "{style}: {body}");
                    let found = &children[place.unwrap_or_default()]["properties"];
                    let fixed = style.starts_with("position:fixed");
                    assert_eq!(found["style"]["position"], "absolute", "{body}");
                    assert_eq!(found.get("fixed").is_some(), fixed, "{body}");
                    assert!(
                        children[at]["properties"]["style"].get("borderTop").is_none(),
                        "the edges stay on the box: {body}"
                    );
                    assert!(codes.is_empty(), "{codes:?}");
                }
            }
        }

        // Columns on the body and on the root, and columns in a box that leaves the columns.
        for root in ["body", "html"] {
            let (body, codes) = compiled(&format!(
                "<style>{root} {{ column-count: 2 }}</style><p>a</p>\
                 <div style='position:fixed; bottom:0; left:0'>X</div><p>b</p>"
            ));
            let (outer, at) = around_columns(&body);
            assert_eq!(outer["children"][at + 1]["children"][0], "X", "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }
        let (body, codes) = compiled(
            "<div style='column-count:2'><p>a</p><div style='position:fixed; bottom:0; left:0; \
             column-count:3'><p>b</p><p style='break-before:column'>c</p></div></div>",
        );
        assert_eq!(all(&body, &|node| node["properties"].get("columns").is_some()).len(), 2);
        assert_eq!(text_with(&body, "c")["properties"]["break"], true);
        assert!(codes.is_empty(), "{codes:?}");

        // It keeps the text style of the boxes it leaves.
        let (body, _) = compiled(
            "<div style='column-count:2; color:blue'><p>a</p><div style='color:red; \
             font-size:20pt; text-align:center'><p style='position:fixed; bottom:0; left:0'>X</p>\
             <p style='position:absolute; top:0; right:0'>Y</p></div></div>",
        );
        for text in ["X", "Y"] {
            let style = &text_with(&body, text)["properties"]["style"];
            assert_eq!(
                (&style["color"], &style["fontSize"], &style["textAlign"]),
                (&json!("red"), &json!(20.0), &json!("center")),
                "{body}"
            );
        }

        // An inline box too, once; not a table's cell, nor a box deep in inline ones.
        for inline in ["", "display:inline-block; background:red; "] {
            let (body, _) = compiled(&format!(
                "<div style='column-count:2'><p>a <span style='{inline}position:fixed; top:0; \
                 right:0'>X</span> b</p></div>"
            ));
            let (outer, at) = around_columns(&body);
            assert_eq!(body.to_string().matches("\"X\"").count(), 1, "{body}");
            assert_eq!(outer["children"][at - 1]["children"][0], "X", "{body}");
            let line = all(&body, &|node| {
                node["children"].as_array().is_some_and(|texts| {
                    texts.iter().filter_map(Value::as_str).collect::<String>() == "a b"
                })
            });
            assert_eq!(line.len(), 1, "the line stays whole: {body}");
        }
        for html in [
            "<table><tr><td style='position:fixed; top:0; left:0'><p style='column-count:2'>b</p>",
            "<p><span>a <b style='position:absolute; top:0; left:0'>\
             <i style='display:inline-block; column-count:2'>b</i></b></span></p>",
        ] {
            let (body, codes) = compiled(&format!("<div style='column-count:2'>{html}"));
            columns_view(&body);
            assert!(codes.iter().any(|code| code.contains("multicol-nested")), "{codes:?}");
        }

        // The first box of the columns has its static position at their corner.
        let (body, codes) = compiled(
            "<div style='column-count:2'><div style='position:fixed; bottom:0'>X</div><p>a</p></div>",
        );
        let (outer, at) = around_columns(&body);
        assert_eq!(outer["children"][at + 1]["children"][0], "X", "{body}");
        assert!(codes.is_empty(), "{codes:?}");
    }

    /// A positioned box stays in its column where the box it is placed against is there, or where
    /// its place in the flow decides where it goes.
    #[test]
    fn positioned_boxes_of_a_column_stay_in_it() {
        for (html, reported) in [
            (
                "<div style='position:relative'><p>c</p><p style='position:absolute; top:0; right:0'>X</p></div>",
                0,
            ),
            (
                "<div style='transform:rotate(1deg)'><p>c</p><p style='position:fixed; top:0; right:0'>X</p></div>",
                0,
            ),
            ("<p style='position:absolute'>X</p>", 0),
            ("<p style='position:absolute; top:9pt'>X</p>", 1),
            ("<p style='position:absolute; right:0'>X</p>", 1),
            ("<p style='position:fixed; right:0'>X</p>", 1),
            ("<p style='position:fixed'>X</p>", 1),
        ] {
            let (body, codes) =
                compiled(&format!("<div style='column-count:2'><p>a</p>{html}<p>b</p></div>"));
            let view = columns_view(&body);

            let mut found = Vec::new();
            find(view, &mut found, &|node| node["children"][0] == "X");
            assert_eq!(found.len(), 1, "{html}: {body}");
            assert!(
                found[0]["properties"].get("fixed").is_none(),
                "it would print in every column: {body}"
            );
            assert_eq!(codes.len(), reported, "{html}: {codes:?}");
            assert!(
                codes.iter().all(|code| code.starts_with("html-multicol-position: <p> ")),
                "{codes:?}"
            );
        }
    }

    /// The columns of a list item and of a caption are a view in it, which takes its height. A
    /// cell's height is only its least, and columns do not fill it in browsers.
    #[test]
    fn a_height_reaches_the_columns_of_a_list_item_and_a_caption() {
        let style = "height:60pt; column-count:2; column-fill:auto";
        for html in [
            format!("<ul><li style='{style}'><p>a</p><p>b</p></li></ul>"),
            format!(
                "<table><caption style='{style}'><p>a</p><p>b</p></caption><tr><td>t</td></tr></table>"
            ),
            format!(
                "<div style='{style}; position:relative'><p>a</p><p>b</p>\
                 <p style='position:absolute; top:0; left:0'>X</p></div>"
            ),
        ] {
            let (body, codes) = compiled(&html);
            let (outer, at) = around_columns(&body);

            assert_eq!(outer["children"][at]["properties"]["style"]["height"], "100%", "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }

        for html in [
            format!("<table><tr><td style='{style}'><p>a</p><p>b</p></td></tr></table>"),
            "<div style='column-count:2; column-fill:auto'><p>a</p><p>b</p></div>".to_owned(),
        ] {
            let (body, codes) = compiled(&html);

            assert!(columns_view(&body)["properties"]["style"].get("height").is_none(), "{body}");
            assert_eq!(codes.len(), 1, "{codes:?}");
            assert!(codes[0].starts_with("ignored_css: the declaration column-fill: auto "));
            let what = match html.contains("<td") {
                true => "of <td> has no effect: the height of a cell is only its least",
                false => "of <div> has no effect without a height",
            };
            assert!(codes[0].contains(what), "{codes:?}");
        }
    }

    #[test]
    fn a_link_that_is_the_columns_keeps_its_target() {
        let (body, codes) = compiled(
            "<a href='https://example.com/' style='display:block; column-count:2'>one<br>two</a>",
        );
        let view = columns_view(&body);

        assert_eq!(view["children"][0]["properties"]["href"], "https://example.com/", "{body}");
        assert!(codes.is_empty(), "{codes:?}");

        let (body, _) = compiled(
            "<div style='column-count:2'><p>a</p>\
             <a href='https://example.com/' style='display:block; column-count:2'>one</a></div>",
        );
        assert_eq!(text_with(&body, "one")["properties"]["href"], "https://example.com/");
    }

    #[test]
    fn an_empty_spanning_block_still_splits_the_columns() {
        for empty in [
            "<div style='column-span:all'></div>",
            "<div style='column-span:all'> </div>",
            "<div style='column-span:all; display:flex'></div>",
            "<div style='column-span:all; display:grid'></div>",
            "<table style='column-span:all'></table>",
            "<div style='column-span:all'><p style='position:fixed; top:0; left:0'>X</p></div>",
        ] {
            let (body, codes) =
                compiled(&format!("<div style='column-count:2'><p>a</p>{empty}<p>b</p></div>"));
            let view = columns_view(&body);

            assert_eq!(view["children"].as_array().map(Vec::len), Some(3), "{empty}: {body}");
            assert_eq!(view["children"][1]["properties"]["columnSpan"], "all", "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }
        let (body, _) = compiled(
            "<div style='column-count:2'><p>a</p><div style='column-span:all; display:none'></div>\
             <p>b</p></div>",
        );
        assert_eq!(columns_view(&body)["children"].as_array().map(Vec::len), Some(2));
    }

    /// Generated content is text in its element, not a box: what asks for columns is reported.
    #[test]
    fn columns_on_generated_content_are_reported() {
        let codes = |host: &str, style: &str| {
            compiled(&format!(
                "<style>.g::before {{ content: 'G'; {style} }} .g::after {{ content: 'H'; {style} }}\
                 </style><div style='{host}' class=g><p>a</p><p>b</p></div>"
            ))
            .1
        };
        for (style, named) in [
            ("display:block; column-span:all", "column-span"),
            ("display:block; break-after:column", "break-after"),
            ("display:block; break-before:column", "break-before"),
            ("display:block; column-count:2", "column-count"),
            ("float:left; column-width:60pt", "column-width"),
        ] {
            let found = codes("column-count:2", style);
            assert_eq!(found.len(), 2, "{style}: {found:?}");
            for (code, side) in found.iter().zip(["::before", "::after"]) {
                assert!(
                    code.starts_with("ignored_css: ")
                        && code.contains(named)
                        && code.contains(side),
                    "{style}: {found:?}"
                );
            }
        }
        // Without effect in CSS too.
        for (host, style) in [
            ("column-count:2", "column-span:all; break-after:column; column-count:2"),
            ("color:red", "display:block; column-span:all; break-after:column"),
            ("column-count:2", "display:block; column-span:none; column-count:auto"),
        ] {
            assert!(codes(host, style).is_empty(), "{style}: {:?}", codes(host, style));
        }
    }

    /// CSS makes a block of an inline element that floats or is absolutely placed.
    #[test]
    fn inline_elements_out_of_the_flow_have_columns() {
        for style in [
            "float:left; width:100pt",
            "position:absolute; top:0; left:0",
            "position:fixed; top:0; left:0",
        ] {
            let (body, codes) = compiled(&format!(
                "<div><span style='{style}; column-count:2'>a<br>b</span>k</div>"
            ));

            assert_eq!(columns_view(&body)["properties"]["columns"]["count"], 2, "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }
        let (_, codes) = compiled("<div><span style='column-count:2'>a</span></div>");
        assert!(codes.is_empty(), "{codes:?}");
    }

    /// Chromium draws the rule between the tracks of a grid and the items of a flex box too.
    #[test]
    fn a_column_rule_on_a_grid_or_a_flex_box_is_reported() {
        for display in ["grid", "flex", "inline-flex", "inline-grid"] {
            let codes = |rule: &str| {
                compiled(&format!(
                    "<div style='display:{display}; grid-template-columns:1fr 1fr; {rule}'>\
                     <p>a</p><p>b</p></div>"
                ))
                .1
            };
            let found = codes("column-rule:1pt solid red");

            assert_eq!(found.len(), 1, "{display}: {found:?}");
            assert!(found[0].starts_with("ignored_css: ") && found[0].contains("column-rule"));
            assert!(codes("column-rule:1pt none red").is_empty());
            assert!(codes("column-rule:0 solid red").is_empty());
        }
    }

    /// A named page starts at a block that spans the columns, or in one, and lasts until the
    /// next, as in Chromium.
    #[test]
    fn a_named_page_starts_at_a_spanning_block() {
        let pages = |content: &str| -> Vec<String> {
            let (body, codes) = compiled(&format!(
                "<style>@page w {{ size: 400pt 200pt }}</style><div style='column-count:2'>\
                 <p>a</p>{content}</div><p>z</p>"
            ));
            assert!(codes.is_empty(), "{codes:?}");
            assert!(!body.to_string().contains("__"), "{body}");
            body["layout"]["children"]
                .as_array()
                .expect("pages")
                .iter()
                .map(|page| {
                    ["a", "S", "T", "b", "c", "z"]
                        .into_iter()
                        .filter(|text| {
                            let mut found = Vec::new();
                            find(page, &mut found, &|node| node["children"][0] == *text);
                            !found.is_empty()
                        })
                        .collect()
                })
                .collect()
        };
        let spanner =
            |style: &str, text: &str| format!("<h2 style='column-span:all; {style}'>{text}</h2>");

        assert_eq!(pages(&format!("{}<p>b</p>", spanner("page:w", "S"))), ["a", "Sb", "z"]);
        assert_eq!(
            pages(&format!("{}<p>b</p>{}<p>c</p>", spanner("page:w", "S"), spanner("", "T"))),
            ["a", "Sb", "Tcz"]
        );
        assert_eq!(
            pages("<div style='column-span:all'><p>S</p><p style='page:w'>T</p></div><p>b</p>"),
            ["aS", "Tb", "z"]
        );
        assert_eq!(
            pages("<div style='column-span:all'><p style='page:w'>S</p><p>T</p></div><p>b</p>"),
            ["a", "S", "Tbz"]
        );
        // Nor does a box that left the columns; a fixed one is on every page.
        let html = "<style>@page w { size: 400pt 200pt }</style><div style='column-count:2'>\
                    <h2 style='column-span:all; page:w'>S</h2><p>b</p>\
                    <h2 style='column-span:all'>T</h2>\
                    <p style='position:absolute; top:0; right:0'>X</p>\
                    <p id=f style='position:fixed; bottom:0; left:0'>F</p></div>";
        let (body, _) = compiled(html);
        let sheets = body["layout"]["children"].as_array().expect("pages");
        let texts = |page| {
            let mut found = Vec::new();
            find(page, &mut found, &|node| node["type"] == "text");
            found.iter().filter_map(|node| node["children"][0].as_str()).collect::<String>()
        };
        assert_eq!(sheets.iter().map(texts).collect::<Vec<_>>(), ["SbFX", "TF"], "{body}");
        // A form field is in the document once, and a name in such a box starts no page.
        let (body, _) = compiled(&html.replace(">F<", "><input name=f><b style='page:w'>F</b><"));
        assert_eq!(all(&body, &|node| node["type"] == "field").len(), 1, "{body}");
        let (body, _) = compiled(&html.replace(
            ">X</p>",
            "></p><div style='position:absolute; top:0; right:0'><p style='page:w'>Y</p><p>Z</p></div>",
        ));
        assert!(!body.to_string().contains("__"), "{body}");
        assert_eq!(body["layout"]["children"].as_array().map(Vec::len), Some(2), "{body}");
        let (body, _) =
            compiled("<p>a</p><p style='page:w; position:absolute; top:0; left:0'>b</p>");
        assert!(!body.to_string().contains("__"), "{body}");
        // In a column a name starts no page.
        assert_eq!(pages("<p style='page:w'>b</p>"), ["abz"]);
    }

    #[test]
    fn column_values_are_read_as_browsers_read_them() {
        // `calc()` without a unit is the count, wherever it stands.
        for value in ["calc(3) 100px", "100px calc(3)"] {
            let (columns, codes) = columns_of(&format!("columns:{value}"));
            assert_eq!(columns["width"], 75.0, "{value}");
            assert_eq!(codes.len(), 1, "{codes:?}");
            assert!(codes[0].contains("column-count"), "{codes:?}");
        }
        // A value that is no CSS leaves the earlier one.
        assert_eq!(columns_of("column-width:60pt; column-width:10foo").0["width"], 60.0);
        for wrong in ["-5pt", "5foo", "5", "auto", "red"] {
            let (columns, codes) =
                columns_of(&format!("column-count:2; column-gap:40pt; column-gap:{wrong}"));
            assert_eq!(columns["gap"], 40.0, "{wrong}");
            assert!(codes.is_empty(), "{codes:?}");
        }
        for wrong in ["gap:5foo", "gap:5pt 5foo", "grid-column-gap:5"] {
            let (columns, _) = columns_of(&format!("column-count:2; column-gap:40pt; {wrong}"));
            assert_eq!(columns["gap"], 40.0, "{wrong}");
        }
        // Chromium takes an `env()`, which is not read here, over the earlier value.
        let (columns, codes) = columns_of("column-count:2; gap:40pt; gap:env(x, 5px)");
        assert!(columns.get("gap").is_none() && codes.len() == 1, "{columns} {codes:?}");
        assert_eq!(
            columns_of("column-count:2; column-gap:40pt; column-gap:normal").0.get("gap"),
            None
        );
        // A system color is a color, though not one the engine knows.
        for rule in [
            "column-rule:1pt solid CanvasText",
            "column-rule:1pt solid; column-rule-color:CanvasText",
        ] {
            let (columns, codes) = columns_of(&format!("column-count:2; {rule}"));
            assert_eq!(columns["rule"], "0.75 solid #000000", "{rule}");
            assert_eq!(codes.len(), 1, "{codes:?}");
        }
    }

    #[test]
    fn a_column_break_after_the_last_child_of_a_box_is_after_the_box() {
        for html in [
            "<div style='display:flow-root'><p>b</p><p style='break-after:column'>c</p></div>",
            "<ul><li><p>b</p><p style='break-after:column'>c</p></li></ul>",
        ] {
            let (body, codes) =
                compiled(&format!("<div style='column-count:2'><p>a</p>{html}<p>d</p></div>"));
            assert_eq!(text_with(&body, "d")["properties"]["break"], true, "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }
        // Page breaks outside columns are as before.
        let (body, _) = compiled(
            "<div style='display:flow-root'><p style='break-after:page'>c</p></div><p>d</p>",
        );
        assert!(text_with(&body, "d")["properties"].get("break").is_none());
    }

    #[test]
    fn a_form_field_breaks_to_a_side() {
        for (side, native) in [("left", "left"), ("recto", "right"), ("right", "right")] {
            let (body, codes) = compiled(&format!(
                "<p>a</p><input name=f style='display:block; break-before:{side}'><p>b</p>"
            ));
            let sides = all(&body, &|node| node["properties"].get("breakSide").is_some());

            assert_eq!(sides.len(), 1, "{body}");
            assert_eq!(sides[0]["type"], "view", "a field takes no side: {body}");
            assert_eq!(sides[0]["properties"]["break"], true);
            assert_eq!(sides[0]["properties"]["breakSide"], native);
            assert_eq!(sides[0]["children"][0]["type"], "field");
            assert!(sides[0]["children"][0]["properties"].get("break").is_none(), "{body}");
            assert!(codes.is_empty(), "{codes:?}");
        }
        // A flex item stays the field, and breaks.
        let (body, _) = compiled(
            "<div style='display:flex'><input name=f style='break-before:recto'><p>b</p></div>",
        );
        let fields = all(&body, &|node| node["type"] == "field");
        assert_eq!(fields[0]["properties"]["break"], true, "{body}");
        assert!(fields[0]["properties"].get("breakSide").is_none(), "{body}");
    }

    /// A fixed box beside columns is copied to every named page of them, and charged for it.
    #[test]
    fn fixed_boxes_on_many_named_pages_are_charged() {
        let html = format!(
            "<div style='column-count:2'>{}{}</div>",
            "<p style='position:fixed; top:0; left:0'>F</p>".repeat(1_000),
            "<h2 style='column-span:all; page:w'>S</h2><h2 style='column-span:all'>T</h2>"
                .repeat(1_000),
        );
        let request = json!({ "version": 1, "html": html });
        let refused = compile(request.as_object().expect("an object"), &["Helvetica".to_owned()]);

        assert!(refused.is_err(), "a million boxes");

        // A positioned box that has the columns itself is the only child of its parent.
        let (body, _) = compiled(
            "<h1 style='page:w'>S</h1><div><div style='position:absolute; top:0; right:0; \
             column-count:2'><p>a</p></div></div>",
        );
        assert_eq!(all(&body, &|node| node["children"][0] == "a").len(), 1, "{body}");
    }

    /// What an item notes for its flex or grid parent stays out of the document when the item
    /// does not reach that parent.
    #[test]
    fn the_notes_of_an_item_do_not_reach_the_document() {
        for parent in ["flex", "inline-flex", "grid; grid-template-columns:1fr 1fr", "inline-grid"]
        {
            for item in ["order:2", "grid-column:1/3", "grid-row:span 2", "grid-area:foo"] {
                for out in [
                    "position:absolute; top:0; right:0",
                    "position:absolute; top:0; left:0",
                    "position:fixed; bottom:0; right:0",
                    "position:fixed; bottom:0",
                    "position:running(h)",
                    "float:footnote",
                ] {
                    for columns in ["", "column-count:2"] {
                        let (body, _) = compiled(&format!(
                            "<style>@page {{ @top-left {{ content:element(h) }} }}</style>\
                             <div style='{columns}'><div style='display:{parent}'><p>a</p>\
                             <p style='{out}; {item}'>X</p></div></div>"
                        ));
                        assert!(!body.to_string().contains("pj"), "{parent} {item} {out}: {body}");
                    }
                }
            }
        }
    }

    /// A footer or a header without left or right prints on every page, from the left edge of
    /// the columns. That is reported where the flow would have it elsewhere.
    #[test]
    fn a_fixed_box_without_left_or_right_stands_at_the_left_of_the_columns() {
        let fixed = "<p style='position:fixed; bottom:0; width:100%'>X</p>";
        for (html, reported) in [
            (format!("{fixed}<p>a</p>"), false),
            (format!("<main>{fixed}<p>a</p></main>"), false),
            (format!("<main><section>{fixed}<p>a</p></section></main>"), false),
            (format!("<p>a</p><div style='column-span:all'><p>S</p>{fixed}</div>"), false),
            (format!("<p>a</p>{fixed}"), true),
            (format!("<main><p>a</p>{fixed}</main>"), true),
            (format!("<main style='padding-left:9pt'>{fixed}<p>a</p></main>"), true),
            (format!("<ul><li>{fixed}<p>a</p></li></ul>"), true),
            ("<p>a <b style='position:fixed; bottom:0'>X</b></p>".to_owned(), true),
        ] {
            for html in [html.clone(), html.replace("bottom", "top")] {
                let (body, codes) =
                    compiled(&format!("<div style='column-count:2'>{html}<p>b</p></div>"));
                let (outer, _) = around_columns(&body);
                let found: Vec<_> = outer["children"]
                    .as_array()
                    .expect("children")
                    .iter()
                    .filter(|node| node["children"][0] == "X")
                    .collect();

                assert_eq!(found.len(), 1, "{html}: {body}");
                assert_eq!(found[0]["properties"]["fixed"], true, "{body}");
                assert_eq!(codes.len(), usize::from(reported), "{html}: {codes:?}");
                assert!(
                    codes.iter().all(|code| code.starts_with("html-multicol-position: ")
                        && code.contains("left edge")),
                    "{codes:?}"
                );
            }
        }
    }

    /// A box that leaves the columns is still as faint as the boxes it is in, and in their
    /// language.
    #[test]
    fn a_box_that_leaves_the_columns_keeps_the_opacity_and_the_language_around_it() {
        let (body, _) = compiled(
            "<div lang=de style='column-count:2; position:relative; opacity:.9'><p>a</p>\
             <div lang=es style='opacity:.5'><div style='opacity:.4'>\
             <p style='position:fixed; bottom:0; left:0; opacity:.5'>X</p>\
             <p lang=fr style='position:absolute; top:0; right:0'>Y</p></div></div>\
             <p style='position:absolute; top:0; right:0'>Z</p></div>",
        );
        let of = |text: &str| text_with(&body, text)["properties"].clone();

        assert_eq!(
            of("X")["style"]["opacity"].as_f64().map(|value| (value * 1e3).round()),
            Some(100.0)
        );
        assert_eq!(
            of("Y")["style"]["opacity"].as_f64().map(|value| (value * 1e3).round()),
            Some(200.0)
        );
        assert_eq!((&of("X")["lang"], &of("Y")["lang"]), (&json!("es"), &json!("fr")));
        assert!(of("Z")["style"].get("opacity").is_none() && of("Z").get("lang").is_none());
    }

    /// The page stands for the root: the body, the boxes placed on the page and its margin boxes
    /// inherit the root's text style from it, as in Chromium.
    #[test]
    fn the_text_style_of_the_root_reaches_the_page() {
        let page = |html: &str| compiled(html).0["layout"]["children"][0].clone();
        let styled = page(
            "<!doctype html><style>@page{@top-left{content:'Head'}}
             html{font:italic bold 10pt/2em Arial;letter-spacing:.1em;text-align:right;
             text-indent:20pt}</style><body><p>Text</p>",
        );
        let style = &styled["properties"]["style"];
        assert_eq!(style["fontSize"], 10.0, "{style}");
        assert_eq!(style["fontWeight"], 700, "{style}");
        assert_eq!(style["fontStyle"], "italic", "{style}");
        assert_eq!(style["lineHeight"], "20pt", "{style}");
        assert_eq!(style["letterSpacing"], 1.0, "{style}");
        assert_eq!(style["textAlign"], "right", "{style}");
        assert_eq!(style["textIndent"], 20.0, "{style}");
        // A margin box keeps its own side.
        let margin = &styled["children"][0]["children"][0]["properties"]["style"];
        assert_eq!(margin["textAlign"], "left", "{styled}");

        // The body's own value wins, and a root without a style adds nothing to the page.
        let own = page(
            "<!doctype html><style>html{line-height:3}body{line-height:1}</style><body><p>Text</p>",
        );
        assert_eq!(own["children"][0]["properties"]["style"]["lineHeight"], 1.0, "{own}");
        let plain = page("<!doctype html><body><p>Text</p>");
        for key in ["lineHeight", "fontWeight", "textAlign", "letterSpacing", "whiteSpace"] {
            assert!(plain["properties"]["style"].get(key).is_none(), "{key}: {plain}");
        }
    }

    /// Chromium's default size is 13 px in the `monospace` family, and 16 px in the others.
    #[test]
    fn the_default_size_of_monospace_text_is_smaller() {
        let size = |markup: &str| {
            let (body, _) = compiled(&format!("<!doctype html><body>{markup}"));
            text_with(&body, "X")["properties"]["style"]["fontSize"].as_f64()
        };
        let code = |outer: &str, own: &str| {
            size(&format!("<div style='{outer}'>a<pre style='{own}'>X</pre></div>"))
        };
        for (outer, own, expected) in [
            ("", "", Some(9.75)),
            ("font-size:150%", "", Some(14.625)),
            ("", "font-size:2em", Some(19.5)),
            ("", "font-size:calc(200%)", Some(19.5)),
            ("", "font-size:x-large", Some(15.0)),
            ("", "font-size:xx-small", Some(6.75)),
            // A size that follows from a length stays, and so does that of a list of families.
            ("font-size:20px", "", None),
            ("font-size:20px", "font-size:2em", Some(30.0)),
            ("", "font-size:16px", None),
            ("", "font-size:1rem", None),
            ("", "font-family:Menlo, monospace", None),
            ("", "font-family:monospace, monospace", None),
        ] {
            assert_eq!(code(outer, own), expected, "{outer} / {own}");
        }
        // Back in another family it is the default size again.
        assert_eq!(size("<pre>a<span style='font-family:serif'>X</span></pre>"), Some(12.0));
    }

    /// A margin box writes its text as `text-transform` asks, its own or the root's.
    #[test]
    fn margin_boxes_apply_the_text_transform_and_the_monospace_size() {
        let (body, _) = compiled(
            "<!doctype html><style>html { text-transform: uppercase }
             @page { @top-left { content: 'Head' }
                     @top-right { content: 'Own'; text-transform: none; font-family: monospace }
                     @bottom-left { content: 'Page ' counter(page) } }</style><p>x",
        );
        text_with(&body, "HEAD");
        assert_eq!(text_with(&body, "Own")["properties"]["style"]["fontSize"], 9.75, "{body}");
        let counted = all(&body, &|node| node["properties"].get("pageNumberText").is_some());
        assert_eq!(counted[0]["properties"]["pageNumberText"], "PAGE {pageNumber}", "{body}");
    }

    /// Chromium's own style sheet keeps these from inheriting the spacing and indent around them.
    #[test]
    fn tables_and_controls_start_without_the_inherited_spacing() {
        let (body, _) = compiled(
            "<!doctype html><body style='text-indent:20pt; letter-spacing:2pt; line-height:3;
             text-transform:uppercase'><table><tr><td>Cell</td></tr></table>
             <p><button>Push</button></p><p><input value=abc></p>",
        );
        let table = all(&body, &|node| node["properties"]["style"]["textIndent"] == 0.0);
        assert!(!table.is_empty(), "{body}");
        let button = &text_with(&body, "Push")["properties"]["style"];
        assert_eq!(
            (&button["letterSpacing"], &button["lineHeight"]),
            (&json!(0), &json!("normal"))
        );
        let field = &all(&body, &|node| node["type"] == "field")[0]["properties"]["style"];
        assert_eq!(field["letterSpacing"], 0, "{field}");
        assert_eq!(field["height"], 15.75, "{field}");
    }

    /// The order of the page's nodes is the reading order of a tagged PDF.
    #[test]
    fn a_box_placed_on_the_first_page_is_read_where_it_is_written() {
        let order = |html: &str| {
            let (body, _) = compiled(&format!("<!doctype html><body>{html}"));
            all(&body, &|node| node["type"] == "text" && node["children"][0].is_string())
                .iter()
                .map(|node| node["children"][0].as_str().unwrap().trim().to_owned())
                .collect::<Vec<_>>()
        };
        let boxed = |text: &str, side: &str| {
            format!("<div style='position:absolute; {side}:0; left:0'>{text}</div>")
        };
        let (logo, foot) = (boxed("Logo", "top"), boxed("Foot", "bottom"));
        assert_eq!(order(&format!("{logo}<h1>One</h1>{foot}")), ["Logo", "One", "Foot"]);
        assert_eq!(order(&format!("<div>{foot}{logo}<h1>One</h1></div>")), ["Foot", "Logo", "One"]);
        assert_eq!(order(&format!("<div>One{logo}</div>{foot}")), ["One", "Logo", "Foot"]);
    }

    /// Text is written as its own element asks, not as the block it is in, and preserved text too.
    #[test]
    fn the_text_transform_is_that_of_the_nearest_element() {
        let (body, _) = compiled(
            "<!doctype html><p style='text-transform:uppercase'>a \
             <span style='text-transform:none'>Own</span></p>\
             <pre style='text-transform:uppercase'>kept</pre>",
        );
        text_with(&body, "Own");
        text_with(&body, "KEPT");
    }

    #[test]
    fn capitalization_keeps_inline_word_boundaries_and_unicode() {
        let (body, _) =
            compiled("<p style='text-transform:capitalize'>ho<strong>la</strong> árbol</p>");
        let printed = body.to_string();
        assert!(printed.contains("Ho"), "{body}");
        assert!(printed.contains("la"), "{body}");
        assert!(printed.contains("Árbol"), "{body}");
        assert!(!printed.contains("La"), "{body}");
    }

    #[test]
    fn important_margin_properties_survive_later_rules_and_page_selectors() {
        let (body, _) = compiled(
            "<style>@page { @top-center { content: 'Old' !important;
             content: 'Draft' !IMPORTANT; font: italic 9pt Helvetica !important;
             content: 'Final'; font: 12pt Helvetica } }
             @page:first { @top-center { content: 'First'; font-size: 14pt } }
             @page { @top-center { content: 'Later' } }</style><p>x",
        );
        let drafts = all(&body, &|node| node["children"][0] == "Draft");
        assert!(!drafts.is_empty());
        for draft in drafts {
            assert_eq!(draft["properties"]["style"]["fontSize"], 9.0);
            assert_eq!(draft["properties"]["style"]["fontStyle"], "italic");
        }
        let tree = body.to_string();
        for wrong in ["Old", "Final", "First", "Later"] {
            assert!(!tree.contains(&format!("\"{wrong}\"")), "{tree}");
        }
    }

    #[test]
    fn margin_box_uses_the_last_content_declaration() {
        let (body, _) = compiled(
            "<style>@page { @top-center { content: 'Draft'; content: 'Final' } }</style><p>x",
        );
        text_with(&body, "Final");
    }

    /// An absolute box with no positioned ancestor is placed against the page area of the first
    /// page, whichever its sides, and does not part the line it is written in.
    #[test]
    fn an_absolute_box_is_placed_from_any_side_of_the_first_page() {
        let page = |html: &str| {
            compiled(&format!(
                "<!doctype html><style>@page {{ size: 450pt 300pt; margin: 30pt }}</style>{html}"
            ))
            .0["layout"]["children"][0]
                .clone()
        };
        let foot = page("<p>one <b style='position:absolute; bottom:10%; right:5pt'>X</b> two</p>");
        let frame = &foot["children"][1];
        assert_eq!(
            frame["properties"]["style"],
            json!({ "position": "absolute", "top": 30.0, "left": 30.0, "width": 390.0, "height": 240.0 }),
            "{foot}"
        );
        let style = &frame["children"][0]["properties"]["style"];
        assert_eq!((&style["bottom"], &style["right"]), (&json!(24.0), &json!(5.0)), "{foot}");
        assert_eq!(style["maxWidth"], 385.0, "{foot}");
        assert_eq!(foot["children"][0]["children"].as_array().map(Vec::len), Some(1), "{foot}");

        let layered = page("<p>one</p><div style='position:absolute; bottom:0; z-index:7'>X</div>");
        assert_eq!(layered["children"][1]["properties"]["style"]["zIndex"], 7, "{layered}");

        // From the top left it needs no frame, but stops at the edge of the page area too.
        let head = page("<p>one</p><div style='position:absolute; top:5pt; left:40pt'>X</div>");
        let style = &head["children"][1]["properties"]["style"];
        assert_eq!((&style["top"], &style["left"]), (&json!(35.0), &json!(70.0)), "{head}");
        assert_eq!(style["maxWidth"], 350.0, "{head}");
    }

    /// A box placed on the first page is out of its ancestors, and keeps what it inherits there.
    #[test]
    fn a_box_placed_on_the_first_page_keeps_the_text_style_around_it() {
        let (body, _) = compiled(
            "<!doctype html><style>body{font-family:Arial;font-size:10pt;color:red}
             section{font-weight:bold;opacity:.5}</style><body><section lang=es>
             <div style='position:absolute;top:0;left:0'>Text</div>
             <div style='position:absolute;top:0;left:0;color:blue;opacity:.5'><p>Block</p></div>
             <input type=checkbox style='position:absolute;top:0;left:0'>
             </section><p>Flow</p>",
        );
        let children = body["layout"]["children"][0]["children"].as_array().expect("children");
        let boxes: Vec<&Value> = children
            .iter()
            .filter(|child| child["properties"]["style"]["position"] == "absolute")
            .collect();
        assert_eq!(boxes.len(), 3, "{body}");
        for (at, (color, opacity)) in [("red", 0.5), ("blue", 0.25)].into_iter().enumerate() {
            let properties = &boxes[at]["properties"];
            let style = &properties["style"];
            assert_eq!(style["fontFamily"], "Arial", "{properties}");
            assert_eq!(style["fontSize"], 10.0, "{properties}");
            assert_eq!(style["fontWeight"], 700, "{properties}");
            assert_eq!(style["color"], color, "{properties}");
            assert_eq!(style["opacity"], opacity, "{properties}");
            assert_eq!(properties["lang"], "es", "{properties}");
        }
        assert_eq!(boxes[2]["type"], "field", "{body}");
        assert_eq!(boxes[2]["properties"]["style"]["opacity"], 0.5, "{body}");
    }

    /// A body out of the flow leaves the columns of the root empty: it is placed against the
    /// page, not against the columns, which have no height.
    #[test]
    fn a_positioned_body_is_laid_out_as_without_the_columns_of_the_root() {
        for body in [
            "position:absolute; bottom:0; left:0",
            "position:absolute; bottom:0",
            "position:absolute; top:5pt",
            "position:absolute; top:0; right:0",
            "position:absolute",
            "position:fixed; bottom:0",
        ] {
            let [with, without] = ["column-count:2", ""].map(|root| {
                compiled(&format!(
                    "<html style='{root}'><body style='{body}'><p>t</p>\
                     <p style='position:absolute; bottom:0; right:0'>X</p>\
                     <div style='column-count:2'><p>a</p><p>b</p></div></body></html>"
                ))
                .0
            });
            assert_eq!(with, without, "{body}");
            columns_view(&with);
        }
    }

    /// Boxes that leave the columns on either side of them paint in the order of the source.
    #[test]
    fn boxes_that_leave_the_columns_paint_in_source_order() {
        let z = |first: &str, second: &str| {
            let (body, _) = compiled(&format!(
                "<div style='column-count:2; position:relative'><p>a</p>\
                 <p style='position:absolute; left:0; {first}'>X</p>\
                 <p style='position:absolute; left:0; right:0; {second}'>Y</p></div>"
            ));
            ["X", "Y"].map(|text| text_with(&body, text)["properties"]["style"]["zIndex"].as_i64())
        };
        assert_eq!(z("bottom:0", "top:0; right:0"), [Some(0), Some(1)]);
        assert_eq!(z("bottom:0; z-index:4", "top:0; right:0"), [Some(4), None]);
        assert_eq!(z("bottom:0; z-index:-1", "top:0; z-index:-1"), [Some(-2), Some(-1)]);
        assert_eq!(z("top:0; right:0", "bottom:0"), [None, None]);
    }

    /// A control is wider than a narrow column by default, and past the page in the last one,
    /// which refuses the document: it is as wide as its column at most.
    #[test]
    fn a_control_is_no_wider_than_its_column() {
        let limit = |html: &str| {
            let (body, _) = compiled(html);
            let fields = all(&body, &|node| node["type"] == "field");

            assert_eq!(fields.len(), 1, "{body}");
            let style = &fields[0]["properties"]["style"];
            // Nor narrower than a widget can be, however narrow the column is.
            assert_eq!(style["minWidth"] == 12.0, style["maxWidth"] == "100%", "{body}");
            style["maxWidth"].clone()
        };
        for control in ["<input name=a", "<textarea name=a", "<select name=a"] {
            for (style, parent, expected) in [
                ("", "column-count:3", json!("100%")),
                ("width:300pt", "column-count:3", json!("100%")),
                ("max-width:40pt; min-width:20pt", "column-count:3", json!(40.0)),
                ("", "", Value::Null),
                ("position:absolute; top:0; right:0", "column-count:3", Value::Null),
                ("column-span:all; display:block", "column-count:3", json!("100%")),
            ] {
                let end = if control.contains("textarea") { "</textarea>" } else { "" };
                let html =
                    format!("<div style='{parent}'><p>a</p>{control} style='{style}'>{end}</div>");
                assert_eq!(limit(&html), expected, "{html}");
            }
        }
    }

    /// In a box as wide as its content a limit of 100% is none: there a control stands in a
    /// track that goes from the least size of a widget to its own width.
    #[test]
    fn a_control_in_a_box_as_wide_as_its_content_shrinks_with_the_column() {
        let body = |columns: &str, html: &str| {
            compiled(&format!("<div style='{columns}'><p>a</p>{html}</div>")).0
        };
        fn tracks(body: &Value) -> Vec<&Value> {
            all(body, &|node| {
                node["properties"]["style"]["gridTemplateColumns"][0]
                    .as_str()
                    .is_some_and(|track| track.ends_with(", max-content)"))
            })
        }
        let least = |track: &Value| {
            let track = track["properties"]["style"]["gridTemplateColumns"][0].as_str();
            let (_, least) = track.expect("track").split_once('(').expect("minmax");

            least.split_once("pt").expect("points").0.parse::<f64>().expect("number")
        };
        let table = "<table><tr><td>n<td>CONTROL</table>";
        let control = "<input name=q style='margin:3pt; float:left; break-before:column'>";

        for html in [
            table,
            "<div style='display:grid; grid-template-columns:auto 1fr'><p>n</p>CONTROL</div>",
            "<div style='float:left'><p>CONTROL</p></div>",
            "<p>b <span style='display:inline-block'>CONTROL</span></p>",
            "<table><tr><td><div style='display:flex'><p>n</p>CONTROL</div></table>",
        ] {
            for control in
                // Controls wider than the column: an input is as wide as its `size`, a text
                // area as its `cols` and a dropdown as its widest option.
                [
                    "<input name=q size=30>",
                    "<textarea name=q cols=30></textarea>",
                    "<select name=q><option>An option long enough to pass the column</select>",
                ]
            {
                let html = html.replace("CONTROL", control);
                let with = body("column-count:3", &html);
                let found = tracks(&with);

                assert_eq!(found.len(), 1, "{html}: {with}");
                // Half of a column, which is 173.5 points at most, less the padding of a cell.
                assert!((85.0..=86.75).contains(&least(found[0])), "{html}: {with}");
                assert_eq!(found[0]["children"][0]["type"], "field", "{with}");
                assert!(tracks(&body("", &html)).is_empty(), "{html}");
                assert!(!with.to_string().contains("pj"), "{with}");
            }
        }
        // What places the control is of the track.
        let inner = "<div style='float:left; width:60pt'><div>CONTROL</div></div>";
        let with = body("column-count:3", &inner.replace("CONTROL", control));
        let track = tracks(&with)[0];

        assert_eq!(track["properties"]["style"]["marginLeft"], 3.0, "{with}");
        assert_eq!(track["properties"]["style"]["float"], "left", "{with}");
        let field = &track["children"][0]["properties"];
        assert!(field["style"].get("marginLeft").is_none() && field.get("break").is_none());

        // With room for it beside a label it keeps its width, and it is never made wider.
        let html = table.replace("CONTROL", "<input name=q>");
        assert!(tracks(&body("column-count:2", &html)).is_empty());
        let html =
            "<div style='float:left; padding:0 60pt'><input name=q style='width:50pt'></div>";
        let with = body("column-count:3", html);
        assert_eq!(least(tracks(&with)[0]), 26.75);
        // What is around the columns does not matter.
        let around = "<div style='float:left; column-count:3'><p>a</p><input name=q></div>";
        assert!(tracks(&body("", around)).is_empty());
        for (html, control) in [
            ("CONTROL", "<input name=q>"),
            ("<div><p>CONTROL</p></div>", "<input name=q>"),
            ("<div style='display:flex'><p>n</p>CONTROL</div>", "<input name=q>"),
            (table, "<input type=checkbox name=q>"),
            (table, "<input name=q style='width:100%'>"),
            (table, "<input name=q style='height:50%'>"),
            (table, "<input name=q style='max-width:90pt'>"),
            (table, "<input name=q style='position:absolute; top:0; right:0'>"),
            ("<div style='display:flex'>CONTROL</div>", "<input name=q style='flex:1'>"),
        ] {
            let html = html.replace("CONTROL", control);
            assert!(tracks(&body("column-count:3", &html)).is_empty(), "{html}");
        }
    }

    #[test]
    fn a_control_shrinks_with_columns_one_em_apart() {
        let least = |gap: &str, size: &str| {
            let html = format!(
                "<body style='font-size:{size}'><div style='column-count:3; {gap}'><p>a</p>\
                 <table><tr><td>n<td><input name=q></table></div>"
            );
            let (body, _) = compiled(&html);
            let found = all(&body, &|node| {
                node["properties"]["style"]["gridTemplateColumns"][0]
                    .as_str()
                    .is_some_and(|track| track.ends_with(", max-content)"))
            });
            assert_eq!(found.len(), 1, "{body}");
            found[0]["properties"]["style"]["gridTemplateColumns"][0].clone()
        };

        for size in ["10pt", "40pt"] {
            assert_eq!(least("", size), least("column-gap:1em", size), "{size}");
        }
        assert_ne!(least("", "40pt"), least("column-gap:0", "40pt"));
    }

    /// The codes are a contract: a report with one the schema does not name is refused by it.
    #[test]
    fn every_code_is_in_the_schema_the_contract_and_the_sdks() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |path: &str| std::fs::read_to_string(root.join(path)).expect(path);
        let schema: Value = serde_json::from_str(&read("spec/check.schema.json")).expect("JSON");
        let published: Vec<&str> = schema
            .pointer("/$defs/diagnostic/properties/code/enum")
            .and_then(Value::as_array)
            .expect("the codes")
            .iter()
            .map(|code| code.as_str().expect("a string"))
            .collect();

        let mut emitted = std::collections::BTreeSet::new();
        for entry in std::fs::read_dir(root.join("crates/pressjet-html/src")).expect("the sources")
        {
            let path = entry.expect("an entry").path();
            let source = std::fs::read_to_string(&path).expect("a source");
            let source = source.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default();

            // The file that defines `warn` and `error` passes the code on.
            if path.ends_with("diagnostics.rs") {
                continue;
            }
            for call in [".warn(", ".error("] {
                for (at, _) in source.match_indices(call) {
                    let argument = source[at + call.len()..].trim_start();
                    let code = argument.strip_prefix('"').and_then(|rest| rest.split('"').next());
                    let line = source[..at].lines().count();

                    emitted.insert(
                        code.unwrap_or_else(|| {
                            panic!("{}:{line}: the code is not a literal", path.display())
                        })
                        .to_owned(),
                    );
                }
            }
        }
        assert!(emitted.len() >= 19, "{emitted:?}");

        let missing: Vec<_> =
            emitted.iter().filter(|code| !published.contains(&code.as_str())).collect();
        assert!(missing.is_empty(), "not in spec/check.schema.json: {missing:?}");

        for (path, open, close) in [
            ("docs/layout-report.md", "| `", "` |"),
            ("sdks/typescript/src/types.ts", "\"", "\""),
            ("sdks/python/src/pressjet/_client.py", "= \"", "\""),
            ("sdks/go/client.go", "= \"", "\""),
            ("sdks/php/src/DiagnosticCode.php", "= '", "'"),
        ] {
            let text = read(path);
            let missing: Vec<_> = published
                .iter()
                .filter(|code| !text.contains(&format!("{open}{code}{close}")))
                .collect();
            assert!(missing.is_empty(), "not in {path}: {missing:?}");
        }
    }
}

#[cfg(test)]
mod print_compat {
    use super::*;
    fn render(html: &str) -> Value {
        let request = json!({"version":1,"html":html,"forms":"static"});
        compile(request.as_object().unwrap(), &["Helvetica".into()]).unwrap().body
    }
    #[test]
    fn unused_web_faces_are_not_admitted() {
        let body = render(
            "<style>@font-face{font-family:Unused;src:url(data:font/ttf;base64,AAAA)}@font-face{font-family:Demo;font-weight:500;src:url(data:font/ttf;base64,BBBB)}@font-face{font-family:Demo;font-weight:400;src:url(data:font/ttf;base64,CCCC)}p{font-family:Demo}</style><p>Hello</p>",
        );
        assert_eq!(body["fonts"].as_array().unwrap().len(), 1);
        assert_eq!(body["fonts"][0]["src"], "CCCC");
    }
    #[test]
    fn general_sibling_and_relational_negation_in_print() {
        let s=render("<style>@media print{h2 ~ section:has(table) td,div:not(:has(*)),article:has(> b):not(:has(> *:not(b))){display:none}}</style><h2>Start</h2><p>Keep</p><section><table><tr><td>RemoveA</td></tr></table></section><div>RemoveB</div><article><b>RemoveC</b></article><article><b>KeepB</b><i>x</i></article>").to_string();
        assert!(!s.contains("Remove") && s.contains("KeepB"));
    }
    #[test]
    fn substring_attributes_are_not_token_matches() {
        let s=render("<style>[data-v$='.png'],[title^='start'],[data-x*='mid']{display:none}</style><i data-v='x.png'>Remove1</i><b title='starter'>Remove2</b><p data-x='amidst'>Remove3</p><p data-v='png'>Keep</p>").to_string();
        assert!(!s.contains("Remove") && s.contains("Keep"));
    }
    #[test]
    fn an_empty_editing_host_reserves_a_line() {
        let line = |attr: &str| {
            render(&format!("<div style='line-height:25px' {attr}></div>"))
                .to_string()
                .contains("\"height\":18.75")
        };
        assert!(line("contenteditable"));
        assert!(!line("contenteditable=false"));
    }
    #[test]
    fn collapsed_tables_ignore_table_padding_only() {
        let table = |pad| {
            render(&format!(
                "<style>table{{border-collapse:collapse;padding:{pad}px}}td{{padding:5px}}</style><table><tr><td>A</td></tr></table>"
            ))
        };
        assert_eq!(table(18), table(0));
    }
    #[test]
    fn hide_only_the_placeholder() {
        let s=render("<style>@media print{.quiet::placeholder{visibility:hidden!important}}</style><input class=quiet placeholder=Remove><input placeholder=Keep><input class=quiet value=Filled>").to_string();
        assert!(!s.contains("Remove") && s.contains("Keep") && s.contains("Filled"));
    }
}
