//! From styled elements to Pressjet's native tree: blocks become views in block flow, runs of
//! inline content become text with nested spans, and lists, tables, grids and page margin boxes
//! become the views that lay them out the way a browser prints them.

use crate::hash::{HashMap, HashMapExt, HashSet};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::calc;
use crate::columns::{self, Break, Container, Place, Position};
use crate::css::{
    self, Declared, Length, PROPERTY_COST, StyleBudget, Variables, list_marker, tokens,
};
use crate::diagnostics::Diagnostics;
use crate::dom::{Child, Element, Svg};
use crate::float;
use crate::grid;
use crate::{chart, paint};

/// Properties every element takes from its parent unless it sets its own, with [`TYPOGRAPHY`].
const INHERITED: [&str; 24] = [
    "color",
    "accent-color",
    "word-spacing",
    "overflow-wrap",
    "word-wrap",
    "word-break",
    "text-indent",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "line-height",
    "text-align",
    "text-align-last",
    "letter-spacing",
    "text-transform",
    "white-space",
    "tab-size",
    "list-style-type",
    "list-style-position",
    "orphans",
    "widows",
    "visibility",
    "direction",
];

/// The inherited typography properties. They are kept apart from [`INHERITED`] so that the
/// elements of a document that sets none of them skip looking them up.
const TYPOGRAPHY: [&str; 4] =
    ["text-wrap", "hyphens", "font-feature-settings", "font-variant-numeric"];

/// The properties a text clamp is read from; none is inherited. [`group`] names them in its
/// match, which is what the compiler reads; a test keeps the two equal.
#[cfg(test)]
const CLAMP: [&str; 3] = ["line-clamp", "-webkit-line-clamp", "text-overflow"];

/// Which of [`TYPOGRAPHY`] and the clamp properties (`CLAMP`, kept for the test) a property
/// belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Typography,
    Clamp,
    Other,
}

/// The group of a property, by one match rather than a search of both lists; a test keeps the
/// match equal to the lists, which the skipped lookups of [`compute`] rely on.
fn group(name: &str) -> Group {
    match name {
        "text-wrap" | "hyphens" | "font-feature-settings" | "font-variant-numeric" => {
            Group::Typography
        }
        "line-clamp" | "-webkit-line-clamp" | "text-overflow" => Group::Clamp,
        _ => Group::Other,
    }
}

/// Properties the compiler reads; any other is reported once as ignored.
const KNOWN: [&str; 129] = [
    "resize",
    "accent-color",
    "text-indent",
    "word-spacing",
    "z-index",
    "aspect-ratio",
    "grid-template-rows",
    "grid-template-areas",
    "grid-auto-flow",
    "grid-auto-rows",
    "grid-auto-columns",
    "overflow-wrap",
    "word-break",
    "display",
    "float",
    "footnote-policy",
    "clear",
    "position",
    "top",
    "right",
    "bottom",
    "left",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
    "border-top-style",
    "border-right-style",
    "border-bottom-style",
    "border-left-style",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-radius",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "background-color",
    "background-image",
    "background-position",
    "background-size",
    "background-repeat",
    "box-shadow",
    "color",
    "opacity",
    "content-visibility",
    "contain-intrinsic-size",
    "contain-intrinsic-height",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "line-height",
    "text-align",
    "text-align-last",
    "letter-spacing",
    "text-transform",
    "white-space",
    "tab-size",
    "text-decoration-line",
    "list-style-type",
    "list-style-position",
    "orphans",
    "widows",
    "visibility",
    "break-before",
    "break-after",
    "break-inside",
    "flex-direction",
    "flex-wrap",
    "justify-content",
    "align-items",
    "align-self",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "row-gap",
    "column-gap",
    "column-count",
    "column-width",
    "column-rule-width",
    "column-rule-style",
    "column-rule-color",
    "column-fill",
    "column-span",
    "grid-template-columns",
    "grid-column-start",
    "grid-column-end",
    "grid-row-start",
    "grid-row-end",
    "order",
    "border-collapse",
    "border-spacing",
    "box-sizing",
    "transform",
    "transform-origin",
    "object-fit",
    "object-position",
    "direction",
    "content",
    "string-set",
    "page",
    "counter-reset",
    "counter-increment",
    "counter-set",
    "vertical-align",
    "text-wrap",
    "hyphens",
    "font-feature-settings",
    "font-variant-numeric",
    "text-overflow",
    "-webkit-line-clamp",
    "line-clamp",
];

/// The overflow properties: they are not applied, but a text clamp reads them.
const OVERFLOW: [&str; 3] = ["overflow", "overflow-x", "overflow-y"];

/// The computed values the clamp of a text leaves for the native style; no CSS property has
/// these names.
const MAX_LINES: &str = "-pressjet-max-lines";
const TEXT_OVERFLOW: &str = "-pressjet-text-overflow";
/// The declaration the clamp comes from, to name it when no text takes it.
const CLAMP_SOURCE: &str = "-pressjet-clamp-source";

/// Properties browsers apply that change nothing on a printed page.
const HARMLESS: [&str; 21] = [
    "cursor",
    "outline",
    "outline-color",
    "outline-style",
    "outline-width",
    "user-select",
    "pointer-events",
    "transition",
    "animation",
    "-webkit-print-color-adjust",
    "print-color-adjust",
    "color-adjust",
    "font-variant",
    "font-kerning",
    "text-rendering",
    "-webkit-font-smoothing",
    "-moz-osx-font-smoothing",
    "table-layout",
    "caption-side",
    "empty-cells",
    "word-wrap",
];

/// The cascaded and inherited style of one element.
#[derive(Clone, Debug, Default)]
pub struct Computed {
    /// A global ::placeholder rule must not detach every element's property map.
    pub placeholder_hidden: bool,
    pub values: css::Shared<String>,
    /// Font size in points.
    pub font_size: f32,
    /// The same size as its children inherit it.
    pub font: css::FontSize,
    /// The elements whose font sizes apply to inherited CSS lengths.
    line_height_source: usize,
    letter_spacing_source: usize,
    /// Whether one of the [`TYPOGRAPHY`] properties may be among the values: false when the
    /// element neither declares nor inherits any, so their lookups can be skipped.
    typography: bool,
    /// Whether the values hold a text clamp ([`MAX_LINES`]).
    clamp: bool,
}

impl Computed {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub(crate) fn display(&self) -> &str {
        self.get("display").unwrap_or("inline")
    }
}

/// Resolves inheritance and font sizes, parents first (elements are in document order). Each
/// computed property is charged to the budget; once it is spent the styles are left incomplete,
/// and the caller refuses the document.
pub fn compute(
    elements: &[Element],
    declared: &[crate::css::Shared<Declared>],
    default_font_family: &str,
    images: &HashMap<&str, &str>,
    image_references: &std::collections::HashMap<String, String>,
    diagnostics: &mut Diagnostics,
    budget: &mut StyleBudget,
) -> Vec<Computed> {
    let mut computed: Vec<Computed> = Vec::with_capacity(elements.len());
    // Include table-level hints that apply to descendants without attributes.
    let has_table_hints = elements.iter().any(|e| {
        e.attributes.iter().any(|(key, _)| {
            matches!(
                key.as_str(),
                "bgcolor"
                    | "align"
                    | "valign"
                    | "width"
                    | "height"
                    | "border"
                    | "cellspacing"
                    | "cellpadding"
                    | "clear"
            )
        })
    });
    // All maps stay alive throughout this pass. Remember the last result per
    // declaration set, with its logical cost when it can be replayed.
    let mut previous: HashMap<usize, (usize, Option<usize>)> = HashMap::new();
    let mut ignored: Vec<String> = Vec::new();
    let mut ignored_values: Vec<String> = Vec::new();
    let mut ignored_paint: Vec<String> = Vec::new();
    let mut environments: Vec<Variables<'_>> = Vec::with_capacity(elements.len());
    let mut resolutions = css::Resolutions::default();
    // Each computed property is charged as it is set.
    let cost = |name: &str, value: &str| PROPERTY_COST + name.len() + value.len();

    for (index, element) in elements.iter().enumerate() {
        // Read in place: the parent's style is not copied for each child.
        let parent = element.parent.map(|parent| &computed[parent]);
        let parent_font = parent.map_or(css::FontSize::INITIAL, |parent| parent.font);
        let mut own_size = false;
        let root_size = computed.get(1).map_or(12.0, |root| root.font_size);
        let mut line_height_source = parent.map_or(index, |style| style.line_height_source);
        let mut letter_spacing_source = parent.map_or(index, |style| style.letter_spacing_source);
        let mut values: HashMap<String, String> = HashMap::new();
        let mut overflow_ignored: Vec<&String> = Vec::new();
        let environment = element
            .parent
            .map(|parent| environments[parent].clone())
            .unwrap_or_default()
            .with(&declared[index]);

        let mut hints = if has_table_hints { table_hints(elements, index) } else { Vec::new() };
        if let Some(dir) = element.attribute("dir").map(str::to_ascii_lowercase)
            && matches!(dir.as_str(), "ltr" | "rtl")
        {
            hints.push(("direction".to_owned(), dir));
        }
        if matches!(element.name.as_str(), "img" | "hr") {
            for key in ["width", "height"] {
                if element.name == "hr" && key == "height" {
                    continue;
                }
                if let Some(value) = element.attribute(key).and_then(dimension_hint) {
                    hints.push((key.to_owned(), value));
                }
            }
        }
        // Blink maps valid editing-host attributes to a presentational hint,
        // not an author declaration. False and invalid values set nothing, so
        // they still inherit the wrapping behavior of an editable ancestor.
        if is_editing_host(element) {
            hints.push(("overflow-wrap".to_owned(), "break-word".to_owned()));
        }
        let plain =
            hints.is_empty() && !matches!(element.name.as_str(), "ol" | "ul" | "li") && index > 1;
        let key = declared[index].identity();
        let shared = declared[index].is_shared();
        let prior = if shared { previous.get(&key).copied() } else { None };
        if plain
            && let Some((last, Some(charge))) = prior
            && let Some(parent) = parent
            && let Some(other) = elements[last].parent.map(|p| &computed[p])
            && parent.values.identity() == other.values.identity()
            && parent.font == other.font
            && parent.typography == other.typography
        {
            // Equal styles can belong to different branches. Inherited lengths
            // use the current ancestor's font, local declarations use this node.
            let mut style = computed[last].clone();
            style.line_height_source =
                if style.line_height_source == last { index } else { line_height_source };
            style.letter_spacing_source =
                if style.letter_spacing_source == last { index } else { letter_spacing_source };
            budget.charge(charge);
            computed.push(style);
            environments.push(environment);
            if budget.spent() {
                break;
            }
            continue;
        }
        let remaining = budget.remaining();

        // Whether the element may hold a typography property, declares a text clamp, or a
        // gradient or shadow.
        let mut typography = false;
        let mut clamp_declared = false;
        let mut paint = false;

        if let Some(parent) = parent {
            let typography_inherited = if parent.typography { &TYPOGRAPHY[..] } else { &[] };

            for name in INHERITED.into_iter().chain(typography_inherited.iter().copied()) {
                if let Some(value) = parent.values.get(name) {
                    budget.charge(cost(name, value));
                    values.insert(name.to_owned(), value.clone());
                }
            }
            typography = parent.typography;
        }

        for (name, declaration) in declared[index].iter() {
            if budget.spent() {
                break;
            }
            if name.starts_with("--") {
                continue;
            }
            let value = declaration.resolved(name, &environment, &mut resolutions, budget);
            let value = value.as_deref().unwrap_or("unset").trim();
            let keyword = match css::css_wide_keyword(value) {
                Some("unset")
                    if INHERITED.contains(&name.as_str()) || group(name) == Group::Typography =>
                {
                    Some("inherit")
                }
                Some("unset") => Some("initial"),
                keyword => keyword,
            };

            if keyword == Some("inherit")
                && let Some(value) = parent.and_then(|parent| parent.values.get(name))
            {
                typography |= group(name) == Group::Typography;
                clamp_declared |= group(name) == Group::Clamp;
                paint |= PAINT.contains(&name.as_str());
                budget.charge(cost(name, value));
                values.insert(name.clone(), value.clone());
                continue;
            }

            let value = if matches!(keyword, Some("initial" | "inherit")) {
                match name.as_str() {
                    "font-family" => default_font_family,
                    "font-size" => "medium",
                    "font-style" | "font-weight" | "line-height" | "letter-spacing" => "normal",
                    _ => {
                        values.remove(name);
                        continue;
                    }
                }
            } else {
                value
            };

            if (name == "clip-path" && empty_clip(value))
                || (name == "scale" && collapsed_axes(value))
            {
                values.insert(name.clone(), value.to_owned());
                budget.charge(cost(name, value));
                continue;
            }
            if !KNOWN.contains(&name.as_str()) && !HARMLESS.contains(&name.as_str()) {
                // A text clamp may still read the overflow; it is reported after that.
                if OVERFLOW.contains(&name.as_str()) {
                    overflow_ignored.push(name);
                } else if !ignored.contains(name) {
                    ignored.push(name.clone());
                }

                continue;
            }

            // `none` is no image, and writes nothing: the `background` shorthand sets it on every
            // element that has one.
            if name == "background-image" && value.eq_ignore_ascii_case("none") {
                values.remove(name);
                continue;
            }

            if unsupported_value(name, value) {
                let declaration = format!("{name}: {value}");

                if !ignored_values.contains(&declaration) {
                    ignored_values.push(declaration);
                }

                continue;
            }

            match name.as_str() {
                "font-size" => own_size = true,
                "line-height" => line_height_source = index,
                "letter-spacing" => letter_spacing_source = index,
                _ => {}
            }
            match group(name) {
                Group::Typography => typography = true,
                Group::Clamp => clamp_declared = true,
                Group::Other => {}
            }
            paint |= PAINT.contains(&name.as_str());
            budget.charge(cost(name, value));
            // Only fold keyword properties, after variable substitution. Strings, URLs,
            // counter names, font families and custom properties retain their spelling.
            let value = match name.as_str() {
                "visibility" if value.eq_ignore_ascii_case("collapse") => "hidden".to_owned(),
                "content-visibility"
                | "direction"
                | "display"
                | "visibility"
                | "text-transform"
                | "white-space"
                | "text-align"
                | "text-align-last"
                | "list-style-position"
                | "break-before"
                | "break-after"
                | "break-inside"
                | "float"
                | "clear"
                | "flex-direction"
                | "flex-wrap"
                | "overflow"
                | "overflow-x"
                | "overflow-y" => css::keyword(value),
                "list-style-type" => {
                    let keyword = css::keyword(value);
                    if keyword == "none" || css::list_marker(&keyword).is_some() {
                        keyword
                    } else {
                        value.to_owned()
                    }
                }
                _ => value.to_owned(),
            };
            values.insert(name.clone(), value);
        }

        // The type attribute of a list or list item is a presentational hint for its marker:
        // below any author rule, above the user agent's.
        if matches!(element.name.as_str(), "ol" | "ul" | "li")
            && let Some(kind) = element.attribute("type").and_then(list_type_hint)
            && declared[index].get("list-style-type").is_none_or(|declared| declared.rank.1 == 0)
        {
            budget.charge(cost("list-style-type", kind));
            values.insert("list-style-type".to_owned(), kind.to_owned());
        }

        // The attributes of old tables (`border`, `cellpadding`, `cellspacing`, `bgcolor`,
        // `align`, `valign`) are presentational hints too, as HTML's rendering section maps them.
        for (name, value) in hints {
            if declared[index].get(name.as_str()).is_none_or(|declared| declared.rank.1 == 0) {
                budget.charge(cost(&name, &value));
                values.insert(name, value);
            }
        }

        // The UA list indent is padding-inline-start. Keep physical author
        // declarations on their declared sides, including an explicit zero.
        if matches!(element.name.as_str(), "ol" | "ul")
            && values.get("direction").is_some_and(|dir| dir == "rtl")
        {
            if declared[index].get("padding-left").is_some_and(|d| d.rank.1 == 0) {
                values.remove("padding-left");
            }
            values.entry("padding-right".into()).or_insert_with(|| "40px".into());
        }

        // The children of a flex or grid container are its items, blockified as CSS Display
        // says: an inline span is laid out as a block of its own, not as text in a run.
        if parent.is_some_and(|parent| {
            matches!(parent.display(), "flex" | "inline-flex" | "grid" | "inline-grid")
        }) {
            let blockified = match values.get("display").map_or("inline", String::as_str) {
                "inline" | "inline-block" => Some("block"),
                "inline-flex" => Some("flex"),
                "inline-grid" => Some("grid"),
                "inline-table" => Some("table"),
                _ => None,
            };
            if let Some(display) = blockified {
                budget.charge(cost("display", display));
                values.insert("display".to_owned(), display.to_owned());
            }
        }

        let (used_overflow, clamp) = if clamp_declared {
            clamp_text(&declared[index], &mut values, &mut ignored_values, budget)
        } else {
            (false, false)
        };

        // A one-line viewport has a real right edge even without an ellipsis.
        let hides_x =
            overflow_x(&declared[index]).is_some_and(|v| v.eq_ignore_ascii_case("hidden"));
        let clips_line =
            hides_x && !clamp && values.get("white-space").is_some_and(|v| v == "nowrap");
        // A visible axis computes to auto when its partner scrolls or clips
        // with hidden. A zero scrollport exposes none of its children's ink.
        let scrolls =
            |value: &str| matches!(css::keyword(value).as_str(), "hidden" | "auto" | "scroll");
        let vertical = overflow_axis(&declared[index], "overflow-y").unwrap_or("visible");
        let clips_height = (scrolls(vertical)
            || vertical.eq_ignore_ascii_case("clip")
            || (vertical.eq_ignore_ascii_case("visible")
                && overflow_x(&declared[index]).is_some_and(scrolls)))
            && ["height", "max-height"].iter().any(|key| {
                values.get(*key).is_some_and(|v| {
                    matches!(
                        css::length(v, parent_font.points, root_size),
                        Some(Length::Points(0.))
                    )
                })
            });
        if clips_height {
            values.insert("overflow-y".into(), "hidden".into());
        }
        if clips_line {
            values.insert("overflow".into(), "hidden".into());
        }
        if !used_overflow && !clips_line && !clips_height {
            for name in overflow_ignored {
                if !ignored.contains(name) {
                    ignored.push(name.clone());
                }
            }
        }

        let font = parent_font.child(
            values.get("font-size").filter(|_| own_size).map(String::as_str),
            values.get("font-family").map(String::as_str),
            root_size,
        );
        let font_size = font.points;

        for name in calc::TEXT {
            let Some(value) = values.get(name).filter(|value| calc::is_calculation(value)) else {
                continue;
            };
            match calc::text_value(name, value, font_size, root_size) {
                Some(written) => {
                    budget.charge(cost(name, &written));
                    values.insert(name.to_owned(), written);
                }
                None => {
                    let declaration = format!("{name}: {}", calc::shorten(value));
                    if !ignored_values.contains(&declaration) {
                        ignored_values.push(declaration);
                    }
                    values.remove(name);
                }
            }
        }

        if paint {
            if let Some(value) = values.get("background-image").cloned()
                && let Some(r) = crate::resources::css(&value).next()
                && !r.stylesheet
                && r.span == (0..value.len())
                && (images.contains_key(r.name.as_str())
                    || image_references.contains_key(r.name.as_str()))
            {
                values.remove("background-image");
                values.insert("-pressjet-attached-background".into(), r.name);
            }
            native_paint(&mut values, font_size, root_size, &mut ignored_paint);
        }

        let font_size_value = format!("{font_size}pt");

        budget.charge(cost("font-size", &font_size_value));
        values.insert("font-size".to_owned(), font_size_value);
        if shared {
            // Variable expansion has its own scope-dependent cache and charges.
            let charge = (plain && !declared[index].values().any(Declared::uses_variables))
                .then_some(remaining - budget.remaining());
            previous.insert(key, (index, charge));
        }
        let values = css::Shared::reuse(values, prior.map(|(i, _)| &computed[i].values));
        computed.push(Computed {
            placeholder_hidden: false,
            values,
            font_size,
            font,
            line_height_source,
            letter_spacing_source,
            typography,
            clamp,
        });
        environments.push(environment);
        if budget.spent() {
            break;
        }
    }

    for name in ignored {
        diagnostics.warn(
            "ignored_css",
            format!("the property {name} has no effect in print and is ignored"),
            "Remove it, or use a property the print profile reads.",
        );
    }

    for declaration in ignored_values {
        diagnostics.warn(
            "ignored_css",
            format!("the declaration {declaration} is not supported in print and is ignored"),
            "Use a value the print profile reads: see the HTML documentation's text section.",
        );
    }

    for declaration in ignored_paint {
        let message = if declaration.contains("; ") {
            format!("the declarations {declaration} are not supported in print and are ignored")
        } else {
            format!("the declaration {declaration} is not supported in print and is ignored")
        };

        diagnostics.warn(
            "ignored_css",
            message,
            "Use one linear or radial gradient, or outer shadows: see the HTML documentation's \
             gradients and shadows.",
        );
    }

    computed
}

/// The paint properties: their values are written as the native style takes them, once the
/// element's font size and color are known.
const PAINT: [&str; 2] = ["background-image", "box-shadow"];

/// Writes an element's gradient and shadows as the native style takes them (see [`paint`]),
/// in place of the CSS values. A value the native style would refuse is left out and its
/// declaration reported as ignored.
#[cfg_attr(target_family = "wasm", inline(never))]
fn native_paint(
    values: &mut HashMap<String, String>,
    font_size: f32,
    root_size: f32,
    ignored: &mut Vec<String>,
) {
    let color = match values.get("color").map(String::as_str) {
        None => "#000000",
        Some(color) if color.eq_ignore_ascii_case("currentcolor") => "#000000",
        Some(color) => color,
    }
    .to_owned();

    for name in PAINT {
        let Some(value) = values.get(name) else { continue };
        // A gradient fills the box: one placed as a tile or moved by a length is left out with
        // the declarations that place it. A repeat changes nothing once it fills the box.
        let placed: Vec<String> = if name == "background-image" {
            [
                ("background-size", paint::fills_the_box as fn(&str) -> bool),
                ("background-position", paint::stays_in_place),
            ]
            .into_iter()
            .filter_map(|(property, fits)| {
                values
                    .get(property)
                    .filter(|value| !fits(value))
                    .map(|value| format!("{property}: {value}"))
            })
            .collect()
        } else {
            Vec::new()
        };
        let native = if name == "box-shadow" {
            if value.eq_ignore_ascii_case("none") {
                values.remove(name);
                continue;
            }
            paint::box_shadow(value, font_size, root_size, &color)
        } else if placed.is_empty() {
            paint::gradient(value, &color)
        } else {
            None
        };

        match native {
            Some(native) => {
                values.insert(name.to_owned(), native);
            }
            None => {
                let declaration = [format!("{name}: {}", values.remove(name).unwrap_or_default())]
                    .into_iter()
                    .chain(placed)
                    .collect::<Vec<_>>()
                    .join("; ");

                if !ignored.contains(&declaration) {
                    ignored.push(declaration);
                }
            }
        }
    }
}

/// Whether a declaration of a typography property holds a value the native style cannot take.
/// Everything else is read (or ignored) as before.
fn unsupported_value(name: &str, value: &str) -> bool {
    let is = |keywords: &[&str]| !keywords.iter().any(|word| value.eq_ignore_ascii_case(word));

    match name {
        "text-wrap" => is(&["wrap", "pretty", "balance"]),
        "hyphens" => is(&["auto", "manual", "none"]),
        "font-variant-numeric" => is(&["normal", "tabular-nums", "oldstyle-nums", "slashed-zero"]),
        "font-feature-settings" => css::font_feature_settings(value).is_none(),
        // The engine breaks a word too long for its line, as these ask; breaking between any
        // two letters it does not do.
        "resize" => is(&["none", "both", "horizontal", "vertical", "block", "inline"]),
        "overflow-wrap" => is(&["normal", "break-word", "anywhere"]),
        "word-break" => is(&["normal", "break-word", "break-all", "keep-all"]),
        "grid-auto-flow" => is(&[
            "row",
            "column",
            "dense",
            "row dense",
            "column dense",
            "dense row",
            "dense column",
        ]),
        // A length or a percentage, negative included; the `hanging` and `each-line` keywords
        // are not read.
        "text-indent" => value.contains(' ') && !calc::is_calculation(value),
        "aspect-ratio" => aspect_ratio(value).is_none(),
        _ => false,
    }
}

/// The width over the height that an `aspect-ratio` value asks for, `auto` read as the ratio.
fn aspect_ratio(value: &str) -> Option<f32> {
    let value = value.trim();
    let value = value.strip_prefix("auto").map_or(value, str::trim);
    let value = value.strip_suffix("auto").map_or(value, str::trim);
    let (width, height) = value.split_once('/').unwrap_or((value, "1"));
    let (width, height) = (width.trim().parse::<f32>().ok()?, height.trim().parse::<f32>().ok()?);
    (width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite())
        .then_some(width / height)
}

/// The most lines `line-clamp` may keep, as the native style allows.
const MAXIMUM_LINES: u16 = 1000;

/// Turns `line-clamp` and `text-overflow` into the native clamp: `line-clamp: N` keeps N lines
/// with an ellipsis, and an ellipsis on a `white-space: nowrap` box that hides its overflow keeps
/// one. What fits neither is reported as an ignored declaration. Returns whether the box's
/// `overflow` decided the result, so it is not reported as unread, and whether a clamp was set.
#[cfg_attr(target_family = "wasm", inline(never))]
fn clamp_text(
    declared: &HashMap<String, Declared>,
    values: &mut HashMap<String, String>,
    ignored_values: &mut Vec<String>,
    budget: &mut StyleBudget,
) -> (bool, bool) {
    let mut report = |name: &str, value: &str| {
        let declaration = format!("{name}: {value}");

        if !ignored_values.contains(&declaration) {
            ignored_values.push(declaration);
        }
    };
    let mut lines: Option<u16> = None;
    let mut source = String::new();
    let mut used_overflow = false;

    if let Some((name, value)) = ["line-clamp", "-webkit-line-clamp"]
        .into_iter()
        .find_map(|name| values.get(name).map(|value| (name, value.trim())))
    {
        match value.parse::<u16>() {
            Ok(count) if (1..=MAXIMUM_LINES).contains(&count) && !value.starts_with('+') => {
                lines = Some(count);
                source = format!("{name}: {value}");
            }
            _ if value.eq_ignore_ascii_case("none") => {}
            _ => report(name, value),
        }
    }

    match values.get("text-overflow").map(|value| value.trim()) {
        Some(value) if value.eq_ignore_ascii_case("ellipsis") => {
            if lines.is_none() {
                used_overflow = overflow_x(declared).is_some();

                if values.get("white-space").map(String::as_str) == Some("nowrap")
                    && overflow_x(declared).is_some_and(|word| word.eq_ignore_ascii_case("hidden"))
                {
                    lines = Some(1);
                    source = format!("text-overflow: {value}");
                } else {
                    report("text-overflow", value);
                }
            }
        }
        Some(value) if !value.eq_ignore_ascii_case("clip") => report("text-overflow", value),
        _ => {}
    }

    if let Some(count) = lines {
        let count = count.to_string();

        budget.charge(PROPERTY_COST + MAX_LINES.len() + count.len());
        budget.charge(PROPERTY_COST + TEXT_OVERFLOW.len() + "ellipsis".len());
        budget.charge(PROPERTY_COST + CLAMP_SOURCE.len() + source.len());
        values.insert(CLAMP_SOURCE.to_owned(), source);
        values.insert(MAX_LINES.to_owned(), count);
        values.insert(TEXT_OVERFLOW.to_owned(), "ellipsis".to_owned());
    }

    (used_overflow, lines.is_some())
}

/// The first word of the `overflow` that wins the cascade for the horizontal axis.
fn overflow_x(declared: &HashMap<String, Declared>) -> Option<&str> {
    overflow_axis(declared, "overflow-x")
}

fn overflow_axis<'a>(declared: &'a HashMap<String, Declared>, axis: &str) -> Option<&'a str> {
    [
        declared.get("overflow").and_then(|value| {
            let mut words = value.value.split_whitespace();
            let first = words.next()?;
            let word = if axis == "overflow-y" { words.next().unwrap_or(first) } else { first };
            Some((value.rank, word))
        }),
        declared.get(axis).map(|value| (value.rank, value.value.as_str())),
    ]
    .into_iter()
    .flatten()
    .max_by_key(|(rank, _)| *rank)
    .map(|(_, word)| word)
}

/// Writes CSS values as native styles.
struct Native<'a> {
    style: Map<String, Value>,
    computed: &'a Computed,
    root_size: f32,
}

impl Native<'_> {
    fn length(&self, value: &str) -> Option<Value> {
        match css::length(value, self.computed.font_size, self.root_size)? {
            // Preserve exact layout-unit boundaries. Rounding to thousandths
            // of a point can move a line just below its required width.
            Length::Points(points) if points % (0.75 / 64.) == 0. => Some(json!(points)),
            Length::Points(points) => Some(json!(round(points))),
            Length::Percent(percent) => Some(Value::String(format!("{}%", round(percent)))),
            Length::Auto => Some(json!("auto")),
        }
    }

    fn set_length(&mut self, css: &str, native: &str) {
        if let Some(value) = self.computed.get(css).and_then(|value| self.length(value)) {
            self.style.insert(native.to_owned(), value);
        }
    }

    fn set(&mut self, native: &str, value: Value) {
        self.style.insert(native.to_owned(), value);
    }
}

/// The computed style of a pseudo-element by the element it belongs to, with the text its
/// `content` generates, if any.
#[derive(Default)]
pub struct PseudoStyles {
    pub marker: HashMap<usize, (Computed, Option<String>)>,
    pub first_letter: HashMap<usize, (Computed, Option<String>)>,
    pub first_line: HashMap<usize, (Computed, Option<String>)>,
}

/// Runs one level of the recursive build on a stack that grows on demand. Nested markup is built
/// level by level, and a caller's thread (an embedding application's, or a 2 MiB default one)
/// may not have room for the deepest document the compiler accepts. The red zone is large
/// because each level also copies and walks the finished subtree below it, recursively, after
/// the deeper levels return: unoptimised builds of a 510-level grid need about 2 MiB for that.
/// The memory is only reserved; it is touched as the document needs it.
#[cfg(not(target_family = "wasm"))]
fn grow_stack<R>(level: impl FnOnce() -> R) -> R {
    const RED_ZONE: usize = 4 * 1024 * 1024;
    const GROWTH: usize = 16 * 1024 * 1024;

    stacker::maybe_grow(RED_ZONE, GROWTH, level)
}

/// WebAssembly runs on the fixed stack the module was linked with, which the growth library
/// cannot measure: it would take a fresh 16 MiB segment from the heap for every document, and
/// linear memory never shrinks, so a reused instance would keep growing. Overflowing that stack
/// traps instead of corrupting memory; the reactor in pressjet-wasm links a stack that holds a
/// document at the depth limit.
#[cfg(target_family = "wasm")]
fn grow_stack<R>(level: impl FnOnce() -> R) -> R {
    level()
}

/// Lays out the content of `view` in the first of its `columns` alone, as Chromium prints
/// columns that `column-fill: auto` fills without a height to end the first: a block as wide as
/// one column, `(W - (count - 1) × gap) / count`, written as a share of the view and a margin.
/// The content passes the view's `maxHeight`, as it passes the box in Chromium.
fn first_column(view: &mut Value, columns: &Map<String, Value>, font_size: f32) {
    let count = columns.get("count").and_then(Value::as_f64).unwrap_or(1.0).max(1.0) as f32;
    let gap = columns.get("gap").and_then(Value::as_f64).map_or(font_size, |gap| gap as f32);
    let mut children = view
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    // Chromium leaves out the margins at the end of the column.
    let mut last = children.last_mut();
    while let Some(child) = last {
        let Some(style) = child.pointer_mut("/properties/style").and_then(Value::as_object_mut)
        else {
            break;
        };
        style.remove("marginBottom");
        let closed = ["paddingBottom", "borderBottom", "height", "minHeight"]
            .iter()
            .any(|name| style.contains_key(*name));
        if closed || child["type"] != "view" {
            break;
        }
        last = child.get_mut("children").and_then(Value::as_array_mut).and_then(|c| c.last_mut());
    }
    let share = (100.0 / count * 1000.0).round() / 1000.0;
    let column = node(
        "view",
        with_style(Map::from_iter([
            ("display".into(), json!("block")),
            ("marginRight".into(), json!(round((count - 1.0) * gap / count))),
        ])),
        children,
    );
    let track = node(
        "view",
        with_style(Map::from_iter([
            ("display".into(), json!("block")),
            ("width".into(), json!(format!("{share}%"))),
        ])),
        vec![column],
    );
    view["children"] = json!([track]);
    let display = view["properties"]["style"].get("display").and_then(Value::as_str);
    if display.is_none_or(|display| display == "flex") {
        set_style(view, Map::from_iter([("display".into(), json!("block"))]));
    }
}

/// The padding and border widths at the left and right of a compiled node, in points.
fn horizontal_edges(node: &Value) -> f32 {
    let style = &node["properties"]["style"];
    let padding = |side: &str| style[side].as_f64().unwrap_or(0.0) as f32;
    let border = |side: &str| {
        style[side]
            .as_str()
            .and_then(|border| border.split_whitespace().next())
            .and_then(|width| width.parse::<f32>().ok())
            .or_else(|| style[side].as_f64().map(|width| width as f32))
            .unwrap_or(0.0)
    };
    padding("paddingLeft") + padding("paddingRight") + border("borderLeft") + border("borderRight")
}

fn round(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

/// The width of a border, an outline or a column rule in points. It is a whole number of CSS
/// pixels, rounded down but never to zero (CSS Values 4, "snap a length as a border width").
pub(crate) fn border_width(value: &str, computed: &Computed, root: f32) -> f32 {
    const PIXEL: f32 = 0.75;

    let width = match value {
        "thin" => 0.75,
        "medium" => 2.25,
        "thick" => 3.75,
        other => match css::length(other, computed.font_size, root) {
            Some(Length::Points(points)) => points,
            _ => 0.0,
        },
    };

    if width <= 0.0 {
        return width;
    }
    // A width written in points or inches can come out a hair under its pixels.
    ((width / PIXEL + 0.001).floor() * PIXEL).max(PIXEL)
}

/// The color a `currentcolor` border or background means.
pub(crate) fn color_of(value: &str, computed: &Computed) -> String {
    if value.eq_ignore_ascii_case("currentcolor") {
        computed.get("color").unwrap_or("#000000").to_owned()
    } else {
        value.to_owned()
    }
}

/// The box and paint properties of an element as native styles, for a view or a text.
/// The opacity and native `visibility` that stand for `visibility`. A hidden element paints
/// nothing and writes no text; a visible one inside a hidden parent paints again, so it takes
/// back its own opacity in place of the parent's, which the native style inherits.
fn visibility_opacity(
    computed: &Computed,
    parent: Option<&Computed>,
) -> Option<(f32, &'static str)> {
    if computed.get("visibility") == Some("hidden") {
        return Some((0.0, "hidden"));
    }
    parent
        .filter(|parent| parent.get("visibility") == Some("hidden"))
        .map(|_| (opacity(computed), "visible"))
}

/// Whether a box out of the flow is one a page hides without `display: none`: transparent, a
/// pixel large or off the page.
fn is_unseen(style: &Computed, root_size: f32) -> bool {
    /// Points past which an offset puts a box off any page, as in `left: -9999px`.
    const OFF_PAGE: f32 = -700.0;

    let points = |name: &str| match css::length(style.get(name)?, style.font_size, root_size)? {
        Length::Points(points) => Some(points),
        _ => None,
    };
    let least = |name: &str| points(name).is_some_and(|size| size <= 0.75);
    opacity(style) == 0.0
        || (least("width") && least("height"))
        || ["left", "right", "top", "bottom"]
            .iter()
            .any(|side| points(side).is_some_and(|offset| offset < OFF_PAGE))
}

/// Shows the checkboxes and radio buttons a page hides to draw its own with an empty `::before`
/// or `::after` of the next element. Generated content is set as text here, so such a mark is
/// not drawn: the control itself goes in its place, and still tells whether it is checked.
pub fn show_marked_controls(
    elements: &[Element],
    computed: &mut [Computed],
    generated: [&[css::Shared<css::Declared>]; 2],
    root_size: f32,
) {
    if generated.iter().all(|rules| rules.is_empty()) {
        return;
    }
    // The control waiting for the element after it, for each parent.
    let mut waiting: HashMap<usize, usize> = HashMap::new();
    for index in 0..elements.len() {
        let Some(parent) = elements[index].parent else { continue };
        let control = waiting.remove(&parent);
        if matches!(field_kind(&elements[index]), Some("checkbox" | "radio"))
            && !is_in_flow(&computed[index])
            && computed[index].display() != "none"
            && is_unseen(&computed[index], root_size)
        {
            waiting.insert(parent, index);
            continue;
        }
        let Some(control) = control else { continue };
        let mark = generated.iter().filter_map(|rules| rules.get(index)).find(|rules| {
            let empty = rules
                .get("content")
                .is_some_and(|content| matches!(content.value.trim(), "''" | "\"\""));
            empty && ["width", "height"].iter().all(|side| rules.contains_key(*side))
        });
        let Some(mark) = mark else { continue };

        // The element after it is what the mark is placed from: one in the line, a label, is set
        // as text, with no room for the mark at its start.
        let own = computed[index].get("position").is_some_and(|position| position != "static");
        let beside = own && computed[index].display() == "inline";
        let absolute = mark.get("position").is_some_and(|position| position.value == "absolute");
        let values = &mut computed[control].values;
        for name in ["opacity", "width", "height", "left", "right", "top", "bottom"] {
            values.remove(name);
        }
        for side in ["margin-top", "margin-right", "margin-bottom", "margin-left"] {
            values.insert(side.to_owned(), "0".to_owned());
        }
        let mut copied = vec!["width", "height"];
        if !absolute || beside {
            // It sits in the line, before the text.
            values.insert("position".to_owned(), "static".to_owned());
            let after = mark.get("margin-right").map_or("4px", |margin| margin.value.as_str());
            values.insert("margin-right".to_owned(), after.to_owned());
        } else if !own {
            copied.extend(["left", "right", "top", "bottom"]);
        }
        for name in copied {
            if let Some(length) = mark.get(name) {
                values.insert(name.to_owned(), length.value.clone());
            }
        }
    }
}

pub(crate) fn transparent(value: &str) -> bool {
    value.trim().trim_end_matches('%').parse::<f32>().is_ok_and(|n| n <= 0.)
}

fn opacity(computed: &Computed) -> f32 {
    computed
        .get("opacity")
        .and_then(|value| {
            if let Some(pct) = value.strip_suffix('%') {
                Some(pct.parse::<f32>().ok()? / 100.)
            } else {
                value.parse().ok()
            }
        })
        .unwrap_or(1.0)
}

// Inset percentages are resolved relative to the reference box. Crossing
// opposite sides leaves an empty clip regardless of the final dimensions.
fn empty_inset(value: &str) -> bool {
    let value = css::keyword(value);
    let Some(parts) = value.strip_prefix("inset(").and_then(|p| p.strip_suffix(')')) else {
        return false;
    };
    let mut widths = [(0., 0.); 4];
    let mut count = 0;
    let mut tokens = parts.split_whitespace();
    while let Some(part) = tokens.next() {
        if part == "round" {
            // Rounding cannot give an empty inset area. Still reject
            // malformed radii so an invalid clip never hides real content.
            let mut radii = 0;
            let mut slash = false;
            for radius in tokens {
                if radius == "/" && !slash && radii > 0 {
                    slash = true;
                    radii = 0;
                    continue;
                }
                if !matches!(css::length(radius, 1., 1.), Some(Length::Points(n) | Length::Percent(n)) if n >= 0.)
                    || radii == 4
                {
                    return false;
                }
                radii += 1;
            }
            if radii == 0 {
                return false;
            }
            break;
        }
        let n = match part.strip_suffix('%').and_then(|v| v.parse::<f32>().ok()) {
            Some(n) if n.is_finite() => (n, 0.),
            None => match css::length(part, 1., 1.) {
                Some(Length::Points(points)) => (0., points),
                _ => return false,
            },
            _ => return false,
        };
        if count == 4 {
            return false;
        }
        widths[count] = n;
        count += 1;
    }
    // Only suppress if an entire axis is empty regardless of the box size.
    let empty = |a: &(f32, f32), b: &(f32, f32)| a.0 + b.0 >= 100. && a.1 >= 0. && b.1 >= 0.;
    match &widths[..count] {
        [a] => empty(a, a),
        [a, b] => empty(a, a) || empty(b, b),
        [a, b, c] => empty(a, c) || empty(b, b),
        [a, b, c, d] => empty(a, c) || empty(b, d),
        _ => false,
    }
}

// A zero radius collapses the clipping region even when its center
// is elsewhere. Unknown shapes must not suppress their descendants.
fn empty_clip(value: &str) -> bool {
    if empty_inset(value) {
        return true;
    }
    let value = css::keyword(value);
    let Some((name, args)) = value.strip_suffix(')').and_then(|v| v.split_once('(')) else {
        return false;
    };
    let radius = |part: &str| match css::length(part, 1., 1.) {
        Some(Length::Points(n) | Length::Percent(n)) if n >= 0. => Some(n),
        _ => None,
    };
    let mut words = args.split_whitespace();
    let zero = match name {
        "circle" => words.next().and_then(radius) == Some(0.),
        "ellipse" => words
            .next()
            .and_then(radius)
            .zip(words.next().and_then(radius))
            .is_some_and(|(x, y)| x == 0. || y == 0.),
        _ => false,
    };
    if !zero {
        return false;
    }
    match words.next() {
        None => true,
        Some("at") => {
            let length = |v: &str| {
                matches!(css::length(v, 1., 1.), Some(Length::Points(_) | Length::Percent(_)))
            };
            let x = |v: &str| matches!(v, "left" | "right" | "center");
            let y = |v: &str| matches!(v, "top" | "bottom" | "center");
            match (words.next(), words.next(), words.next(), words.next(), words.next()) {
                (Some(a), None, None, None, None) => x(a) || y(a) || length(a),
                (Some(a), Some(b), None, None, None) => {
                    (x(a) || length(a)) && (y(b) || length(b)) || y(a) && x(b)
                }
                (Some(a), Some(b), Some(c), Some(d), None) => {
                    a != "center"
                        && c != "center"
                        && (x(a) && y(c) || y(a) && x(c))
                        && length(b)
                        && length(d)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn factor(value: &str) -> Option<f64> {
    let value = value.trim();
    let (raw, denom) = value.strip_suffix('%').map_or((value, 1.), |v| (v, 100.));
    raw.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v / denom)
}

fn collapsed_axes(value: &str) -> bool {
    let mut axes = value.split_whitespace();
    let Some(x) = axes.next().and_then(factor) else {
        return false;
    };
    let Some(y) = axes.next() else {
        return x == 0.;
    };
    let Some(y) = factor(y) else {
        return false;
    };
    let z = axes.next().map_or(Some(1.), factor);
    axes.next().is_none() && z.is_some_and(|z| x == 0. || y == 0. || z == 0.)
}

// The product of a list of planar transforms is singular if any
// component is singular. Validate the whole list before dropping ink.
#[derive(PartialEq)]
enum Mapping {
    Identity,
    Singular,
    Other,
}

fn scaling(x: f64, y: f64) -> Mapping {
    if x == 0. || y == 0. {
        Mapping::Singular
    } else if x == 1. && y == 1. {
        Mapping::Identity
    } else {
        Mapping::Other
    }
}

fn mapping(value: &str) -> Option<Mapping> {
    let value = css::keyword(value);
    let mut result = Mapping::Identity;
    for token in crate::paged::tokens(&value) {
        let (name, args) = token.strip_suffix(')')?.split_once('(')?;
        let mut args = args.split(',').map(str::trim);
        let a = args.next()?;
        let b = args.next();
        let component = match (name, b) {
            ("scale" | "scalex", None) => scaling(factor(a)?, 1.),
            ("scaley", None) => scaling(1., factor(a)?),
            ("scale", Some(b)) => scaling(factor(a)?, factor(b)?),
            ("scale3d", Some(b)) => {
                let (x, y, z) = (factor(a)?, factor(b)?, factor(args.next()?)?);
                if z == 0. { Mapping::Singular } else { scaling(x, y) }
            }
            ("matrix", Some(b)) => {
                let number = |v: &str| v.parse::<f64>().ok().filter(|n| n.is_finite());
                let (a, b, c, d, e, f) = (
                    number(a)?,
                    number(b)?,
                    number(args.next()?)?,
                    number(args.next()?)?,
                    number(args.next()?)?,
                    number(args.next()?)?,
                );
                if a * d - b * c == 0. {
                    Mapping::Singular
                } else if (a, b, c, d, e, f) == (1., 0., 0., 1., 0., 0.) {
                    Mapping::Identity
                } else {
                    Mapping::Other
                }
            }
            ("translate" | "translatex" | "translatey", None)
                if matches!(
                    css::length(a, 1., 1.),
                    Some(Length::Percent(_) | Length::Points(_))
                ) =>
            {
                Mapping::Other
            }
            ("translate", Some(b))
                if [a, b].iter().all(|v| {
                    matches!(css::length(v, 1., 1.), Some(Length::Percent(_) | Length::Points(_)))
                }) =>
            {
                Mapping::Other
            }
            ("rotate" | "skewx" | "skewy", None)
                if matches!(
                    css::dimension(a),
                    Some((_, "deg" | "rad" | "grad" | "turn") | (0., ""))
                ) =>
            {
                Mapping::Other
            }
            _ => return None,
        };
        if args.next().is_some() {
            return None;
        }
        if result == Mapping::Identity || component == Mapping::Singular {
            result = component;
        }
    }
    Some(result)
}

// Unlike visibility, the group opacity of an ancestor cannot be overridden
// by a visible descendant. Do this after resolving custom checkbox marks.
pub(crate) fn suppress_invisible(elements: &[Element], styles: &mut [Computed]) {
    let mut suppressed = vec![false; elements.len()];
    for (i, (element, style)) in elements.iter().zip(styles).enumerate() {
        let transform = style.get("transform").and_then(mapping);
        // A collapsed matrix can still enlarge the scrollable overflow.
        let matrix = transform == Some(Mapping::Singular)
            && style
                .get("transform")
                .is_some_and(|v| v.starts_with("matrix(") && v.matches('(').count() == 1);
        if transform == Some(Mapping::Identity) || (transform == Some(Mapping::Singular) && !matrix)
        {
            // Identity needs no PDF transform. For a singular transform the
            // visibility pass below retains the box but emits no widget.
            style.values.remove("transform");
        }
        if element.parent.is_some_and(|p| suppressed[p])
            || style.get("content-visibility") == Some("hidden")
            || style.get("clip-path").is_some_and(empty_clip)
            || style.get("scale").is_some_and(collapsed_axes)
            || transform == Some(Mapping::Singular)
            || (style.get("overflow-y") == Some("hidden")
                && ["height", "max-height"].iter().any(|key| {
                    style.get(key).is_some_and(|h| {
                        matches!(
                            css::length(h, style.font_size, style.font_size),
                            Some(Length::Points(0.))
                        )
                    })
                })
                && ["padding-bottom", "min-height"].iter().all(|key| {
                    style.get(key).is_none_or(|value| {
                        matches!(
                            css::length(value, style.font_size, style.font_size),
                            Some(Length::Points(0.) | Length::Percent(0.))
                        )
                    })
                }))
            || style.get("opacity").is_some_and(transparent)
        {
            suppressed[i] = true;
            style.values.insert("visibility".into(), "hidden".into());
        }
    }
}

/// Repeated blocks (including table cells) start from the same native style.
/// Only retain a bounded number of small maps, before any node-specific edits.
#[derive(Default)]
pub struct BoxStyles(HashMap<usize, BoxEntry>);

struct BoxEntry {
    index: usize,
    root: u32,
    style: Map<String, Value>,
}

fn same_box_input(a: &Computed, b: &Computed) -> bool {
    a.values.identity() == b.values.identity()
        && a.font_size.to_bits() == b.font_size.to_bits()
        && a.typography == b.typography
        && a.clamp == b.clamp
}

fn box_style(computed: &Computed, root: f32, parent: Option<&Computed>) -> Map<String, Value> {
    let mut native = Native { style: Map::new(), computed, root_size: root };

    // Compile the CSS and native keys once instead of allocating them for every box.
    macro_rules! edge {
        ($side:literal, $title:literal) => {
            (
                concat!("margin-", $side),
                concat!("margin", $title),
                concat!("padding-", $side),
                concat!("padding", $title),
                concat!("border-", $side, "-style"),
                concat!("border-", $side, "-width"),
                concat!("border-", $side, "-color"),
                concat!("border", $title),
            )
        };
    }
    for (
        margin,
        margin_key,
        padding,
        padding_key,
        border_style,
        border_size,
        border_color,
        border_key,
    ) in [
        edge!("top", "Top"),
        edge!("right", "Right"),
        edge!("bottom", "Bottom"),
        edge!("left", "Left"),
    ] {
        native.set_length(margin, margin_key);
        native.set_length(padding, padding_key);
        let style = computed.get(border_style).unwrap_or("none");

        if !matches!(style, "none" | "hidden") {
            let width = computed.get(border_size).unwrap_or("medium");
            let width = border_width(width, computed, root);

            if width > 0.0 {
                let color =
                    color_of(computed.get(border_color).unwrap_or("currentcolor"), computed);
                let style = match style {
                    "dashed" => "dashed",
                    "dotted" => "dotted",
                    "double" => "double",
                    "groove" => "groove",
                    "ridge" => "ridge",
                    "inset" => "inset",
                    "outset" => "outset",
                    _ => "solid",
                };

                native.set(border_key, Value::String(format!("{} {style} {color}", round(width))));
            }
        }
    }

    for (css, key) in [
        ("width", "width"),
        ("height", "height"),
        ("min-width", "minWidth"),
        ("min-height", "minHeight"),
        ("max-width", "maxWidth"),
        ("max-height", "maxHeight"),
        ("top", "top"),
        ("right", "right"),
        ("bottom", "bottom"),
        ("left", "left"),
        ("border-radius", "borderRadius"),
        ("border-top-left-radius", "borderTopLeftRadius"),
        ("border-top-right-radius", "borderTopRightRadius"),
        ("border-bottom-right-radius", "borderBottomRightRadius"),
        ("border-bottom-left-radius", "borderBottomLeftRadius"),
    ] {
        // Printed pages have no scrolling viewport. Sticky boxes keep
        // their normal-flow position, without the sticky insets.
        if computed.get("position") == Some("sticky")
            && matches!(css, "top" | "right" | "bottom" | "left")
        {
            continue;
        }
        native.set_length(css, key);
    }

    if let Some(color) = computed.get("background-color").filter(|color| *color != "transparent") {
        native.set("backgroundColor", Value::String(color_of(color, computed)));
    }

    // Written as the native style takes them by `compute`.
    for (css, key) in [("background-image", "backgroundImage"), ("box-shadow", "boxShadow")] {
        if let Some(value) = computed.get(css) {
            native.set(key, json!(value));
        }
    }

    if let Some(opacity) = computed.get("opacity").and_then(|value| value.parse::<f32>().ok()) {
        native.set("opacity", json!(opacity));
    }

    if let Some((opacity, visibility)) = visibility_opacity(computed, parent) {
        native.set("opacity", json!(opacity));
        native.set("visibility", json!(visibility));
    }

    // A least or largest size is of the content box too.
    let sized = ["width", "height", "min-width", "min-height", "max-width", "max-height"]
        .into_iter()
        .any(|name| computed.get(name).is_some_and(|value| !matches!(value, "auto" | "none")));
    if computed.get("box-sizing") != Some("border-box") && sized {
        native.set("boxSizing", json!("content-box"));
    }

    if matches!(computed.get("position"), Some("absolute" | "fixed")) {
        native.set("position", json!("absolute"));
    }

    // A transform creates a stacking context even when it can be reduced
    // to a translation. Sticky boxes remain positioned in print.
    let positioned = computed.get("position").is_some_and(|position| position != "static");
    let transformed = computed.get("transform").is_some_and(|value| value != "none");
    if (positioned || transformed)
        && let Some(index) = computed.get("z-index").and_then(|value| value.parse::<i32>().ok())
    {
        native.set("zIndex", json!(index));
    } else if transformed || computed.get("position") == Some("sticky") {
        native.set("zIndex", json!(0));
    }

    for (css, key) in [("transform", "transform"), ("transform-origin", "transformOrigin")] {
        if let Some(value) = computed.get(css).filter(|value| *value != "none") {
            native.set(key, json!(value));
        }
    }

    for (css, key) in [("object-fit", "objectFit"), ("object-position", "objectPosition")] {
        if let Some(value) = computed.get(css) {
            native.set(key, json!(value));
        }
    }

    text_style(computed, parent, &mut native);

    // The engine keeps the ratio, from whichever size is set, a percentage included.
    if let Some(ratio) = computed.get("aspect-ratio").and_then(aspect_ratio) {
        native.style.insert("aspectRatio".into(), json!(ratio));
    }
    native.style
}

/// The native clamp of an element's text, from the values [`clamp_text`] left on it.
fn text_clamp(computed: &Computed) -> Map<String, Value> {
    let mut clamp = Map::new();

    if computed.clamp
        && let Some(lines) = computed.get(MAX_LINES).and_then(|lines| lines.parse::<u16>().ok())
    {
        clamp.insert("maxLines".to_owned(), json!(lines));
        clamp.insert("textOverflow".to_owned(), json!("ellipsis"));
    }

    clamp
}

/// The inherited text properties an element sets differently from its parent.
fn is_editing_host(element: &Element) -> bool {
    element.attribute("contenteditable").is_some_and(|value| {
        value.is_empty()
            || value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("plaintext-only")
    })
}

/// The native `overflowWrap` of an element: whether a word wider than its line breaks to fit
/// (`break-word`, `anywhere`, or the older `word-wrap` and `word-break: break-word`) or
/// overflows its box (`normal`, the default).
pub fn overflow_wrap(computed: &Computed) -> &'static str {
    let value = computed.get("overflow-wrap").or_else(|| computed.get("word-wrap"));
    match value {
        Some("anywhere") => "anywhere",
        Some("break-word") => "break-word",
        _ if computed.get("word-break") == Some("break-word") => "break-word",
        _ => "normal",
    }
}

/// How far `vertical-align` raises a span of text off its parent's baseline, in points (negative
/// lowers it), as Chromium places it: `sub` and `super` by a fifth and a third of the parent's
/// font size in CSS pixels, plus one pixel, in whole layout units (1/64 px); a length as given;
/// a percentage of the span's line height. `None` for the baseline and for the keywords that
/// align to the line or the parent's letters, which stay on the baseline.
fn baseline_shift(computed: &Computed, parent: Option<&Computed>, root_size: f32) -> Option<f32> {
    const PIXEL: f32 = 0.75;
    let layout_units = |pixels: f32| (pixels * 64.0).floor() / 64.0 * PIXEL;
    let parent_size = parent.map_or(computed.font_size, |parent| parent.font_size);
    let shift = match computed.get("vertical-align")?.trim() {
        "sub" => -layout_units(parent_size / PIXEL / 5.0 + 1.0),
        "super" => layout_units(parent_size / PIXEL / 3.0 + 1.0),
        value => match css::length(value, computed.font_size, root_size)? {
            Length::Points(points) => points,
            Length::Percent(percent) => {
                let size = computed.font_size;
                let line_height = match computed.get("line-height").map(str::trim) {
                    None | Some("normal") => size * 1.15,
                    Some(value) => match value.parse::<f32>() {
                        Ok(multiple) => multiple * size,
                        Err(_) => match css::length(value, size, root_size)? {
                            Length::Points(points) => points,
                            Length::Percent(percent) => percent / 100.0 * size,
                            _ => return None,
                        },
                    },
                };
                percent / 100.0 * line_height
            }
            _ => return None,
        },
    };

    (shift != 0.0 && shift.is_finite()).then_some(shift)
}

/// The native text style of an element that inherits from none.
pub fn own_text_style(computed: &Computed, root_size: f32) -> Map<String, Value> {
    let mut native = Native { style: Map::new(), computed, root_size };
    text_style(computed, None, &mut native);
    native.style
}

fn text_style(computed: &Computed, parent: Option<&Computed>, native: &mut Native<'_>) {
    let inherited_wrap = parent.map_or("normal", overflow_wrap);
    if inherited_wrap != overflow_wrap(computed) {
        native.set("overflowWrap", json!(overflow_wrap(computed)));
    }

    // `white-space: nowrap` keeps the words on one line, unless an ellipsis already clamps the
    // text to one; `pre` keeps its own line breaks and is written apart.
    let no_wrap = |style: &Computed| {
        matches!(style.get("white-space"), Some("nowrap" | "pre"))
            && style.get("text-overflow").map(str::trim) != Some("ellipsis")
    };
    if parent.is_none_or(|parent| no_wrap(parent) != no_wrap(computed))
        && (no_wrap(computed) || parent.is_some())
    {
        native.set("whiteSpace", json!(if no_wrap(computed) { "nowrap" } else { "normal" }));
    }

    let changed = |name: &str| {
        let own = computed.get(name);

        own.is_some() && parent.is_none_or(|parent| parent.get(name) != own)
    };

    if changed("color") {
        native.set("color", json!(computed.get("color")));
    }

    if changed("font-family") {
        native.set(
            "fontFamily",
            Value::String(family_list(computed.get("font-family").unwrap_or_default())),
        );
    }

    if parent.is_none_or(|parent| (parent.font_size - computed.font_size).abs() > 0.001) {
        native.set("fontSize", json!(round(computed.font_size)));
    }

    if changed("font-weight") {
        let weight = match computed.get("font-weight").unwrap_or("normal") {
            "bold" | "bolder" => json!(700),
            "normal" | "lighter" => json!(400),
            number => match css::font_weight_number(number) {
                Some(weight) if weight.fract() == 0.0 => json!(weight as u16),
                Some(weight) => json!(weight),
                None => json!(400),
            },
        };

        native.set("fontWeight", weight);
    }

    if changed("font-style") {
        let italic = matches!(computed.get("font-style"), Some("italic" | "oblique"));

        native.set("fontStyle", json!(if italic { "italic" } else { "normal" }));
    }

    if changed("line-height") {
        let value = computed.get("line-height").unwrap_or("normal");
        let height = if value.eq_ignore_ascii_case("normal") {
            Some(json!("normal"))
        } else if let Ok(multiple) = value.parse::<f32>() {
            Some(json!(multiple))
        } else {
            match css::length(value, computed.font_size, native.root_size) {
                Some(Length::Percent(percent)) => Some(json!(percent / 100.0)),
                Some(Length::Points(points)) => Some(Value::String(format!("{}pt", round(points)))),
                _ => None,
            }
        };

        if let Some(height) = height {
            native.set("lineHeight", height);
        }
    }

    if changed("direction")
        && let Some(direction @ ("rtl" | "ltr")) = computed.get("direction")
    {
        native.set("textDirection", json!(direction));
    }
    if changed("text-align") || changed("direction") {
        native.set("textAlign", json!(text_align(computed)));
    }

    if (changed("text-align-last") || changed("direction"))
        && let Some(last @ ("auto" | "left" | "right" | "center" | "start" | "end" | "justify")) =
            computed.get("text-align-last")
    {
        let rtl = computed.get("direction") == Some("rtl");
        native.set(
            "textAlignLast",
            json!(match last {
                "start" if rtl => "right",
                "end" if !rtl => "right",
                "start" | "end" => "left",
                _ => last,
            }),
        );
    }

    if changed("tab-size")
        && let Some(value) = computed.get("tab-size")
    {
        if let Ok(count) = value.parse::<f32>() {
            if count.is_finite() && count >= 0. {
                native.set("tabSize", json!(count));
            }
        } else if let Some(Value::Number(points)) = native.length(value)
            && points.as_f64().is_some_and(|v| v >= 0.)
        {
            native.set("tabSize", json!(format!("{points}pt")));
        }
    }

    if changed("letter-spacing") {
        if computed.get("letter-spacing").is_some_and(|value| value.eq_ignore_ascii_case("normal"))
        {
            native.set("letterSpacing", json!(0));
        } else {
            native.set_length("letter-spacing", "letterSpacing");
        }
    }

    if changed("word-spacing") {
        if computed.get("word-spacing").is_some_and(|value| value.eq_ignore_ascii_case("normal")) {
            native.set("wordSpacing", json!(0));
        } else {
            native.set_length("word-spacing", "wordSpacing");
        }
    }

    // `break-word` is `overflow-wrap: anywhere`, written with the wrapping above.
    if changed("word-break") {
        let rule = match computed.get("word-break") {
            Some("break-all") => "break-all",
            Some("keep-all") => "keep-all",
            _ => "normal",
        };
        native.set("wordBreak", json!(rule));
    }

    // A length, a percentage of the block's width, or a negative value that hangs the line.
    if changed("text-indent") {
        native.set_length("text-indent", "textIndent");
    }

    // An inherited property reset with `initial` is gone from the element but not from its
    // parent: the native style needs the initial value written.
    let set = |name: &str| {
        changed(name)
            || (computed.get(name).is_none() && parent.is_some_and(|p| p.get(name).is_some()))
    };
    let keyword = |name: &str, initial: &'static str| {
        computed.get(name).map_or_else(|| initial.to_owned(), str::to_ascii_lowercase)
    };

    // Neither the element nor its parent holds a typography property in most documents.
    if computed.typography || parent.is_some_and(|parent| parent.typography) {
        if set("text-wrap") {
            native.set("textWrap", json!(keyword("text-wrap", "wrap")));
        }

        if set("hyphens") {
            // `none` also takes the soft hyphens out of the text (see Builder::unhyphenated).
            let hyphens = if keyword("hyphens", "manual") == "auto" { "auto" } else { "manual" };

            native.set("hyphens", json!(hyphens));
        }

        if set("font-variant-numeric") {
            native.set("fontVariantNumeric", json!(keyword("font-variant-numeric", "normal")));
        }

        if set("font-feature-settings") {
            let settings = computed
                .get("font-feature-settings")
                .and_then(css::font_feature_settings)
                .unwrap_or_default();

            native.set(
                "fontFeatureSettings",
                Value::Object(
                    settings.into_iter().map(|(tag, value)| (tag, json!(value))).collect(),
                ),
            );
        }
    }

    for name in ["orphans", "widows"] {
        if changed(name)
            && let Some(count) = computed.get(name).and_then(|value| value.parse::<u16>().ok())
        {
            native.set(name, json!(count.clamp(1, 1000)));
        }
    }

    if let Some(lines) = computed.get("text-decoration-line") {
        let parts: Vec<&str> = lines
            .split_whitespace()
            .filter(|part| matches!(*part, "underline" | "line-through" | "none"))
            .collect();

        if !parts.is_empty() {
            native.set("textDecoration", Value::String(parts.join(" ")));
        }
    }
}

/// `text` as a value of `text-transform` writes it.
pub fn transform(value: Option<&str>, text: &str) -> String {
    transform_in(value, text, &mut true)
}

/// Keep word boundaries across adjacent inline elements, even when their styles differ.
fn transform_in(value: Option<&str>, text: &str, word_start: &mut bool) -> String {
    let mut capitalized = String::new();
    for character in text.chars() {
        if value == Some("capitalize") {
            if *word_start && character.is_alphabetic() {
                capitalized.extend(character.to_uppercase());
            } else {
                capitalized.push(character);
            }
        }
        if character.is_whitespace() || character == '-' {
            *word_start = true;
        } else if character.is_alphanumeric() {
            *word_start = false;
        }
    }
    match value {
        Some("uppercase") => text.to_uppercase(),
        Some("lowercase") => text.to_lowercase(),
        Some("capitalize") => capitalized,
        _ => text.to_owned(),
    }
}

/// A CSS font-family list as the native list, quotes removed.
fn family_list(value: &str) -> String {
    value
        .split(',')
        .map(|name| name.trim().trim_matches(['"', '\'']))
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

thread_local! {
    /// The native nodes the document being compiled on this thread may still build, or `None`
    /// once it has asked for more.
    static IMAGE_BYTES: Cell<usize> = const { Cell::new(0) };
    static NODES_LEFT: Cell<Option<usize>> = const { Cell::new(Some(usize::MAX)) };
}

/// How many native nodes the compiler may build per node the caller allows: some it builds are
/// left out again (plain wrappers whose child takes their place). Documents measured build at
/// most as many as they keep; the renderer refuses a document with more than the limit anyway.
pub const BUILT_NODES_PER_NODE: usize = 2;

/// The native nodes the compiler may build for a document limited to `maximum_nodes`.
pub fn built_node_limit(maximum_nodes: usize) -> usize {
    maximum_nodes.saturating_mul(BUILT_NODES_PER_NODE)
}

/// Bounds the native nodes built while it is held: past `limit`, [`node`] returns empty nodes
/// and drops what it was given, so the tree stops growing, and [`NodeBudget::spent`] is true.
pub(crate) struct NodeBudget;

impl NodeBudget {
    pub(crate) fn start(limit: usize) -> Self {
        IMAGE_BYTES.set(0);
        NODES_LEFT.with(|left| left.set(Some(limit)));
        Self
    }

    pub(crate) fn spent(&self) -> bool {
        nodes_spent()
    }
}

// Bound amplification from placing one large attachment many times.
fn charge_image(bytes: usize) -> bool {
    let total = IMAGE_BYTES.get().saturating_add(bytes);
    if total > 64 * 1024 * 1024 {
        NODES_LEFT.set(None);
        return false;
    }
    IMAGE_BYTES.set(total);
    true
}

/// Whether the document being built has asked for more native nodes than it may have.
fn nodes_spent() -> bool {
    NODES_LEFT.with(|left| left.get().is_none())
}

impl Drop for NodeBudget {
    fn drop(&mut self) {
        NODES_LEFT.with(|left| left.set(Some(usize::MAX)));
    }
}

/// The key under which a node carries the index of the element it was built for, while the
/// compiler records sources. No layout key can hold a NUL, and the key is removed before the
/// layout leaves the compiler.
pub(crate) const SOURCE: &str = "\u{0}source";

/// Marks `value` and every descendant not yet marked as built for element `index`. A marked node
/// was built for an element of its own, and so was everything below it, so the walk stops there
/// and each node is visited about once over the whole build.
fn mark_source(value: &mut Value, index: usize) {
    let mut pending = vec![value];

    while let Some(value) = pending.pop() {
        let Value::Object(node) = value else { continue };

        if node.contains_key(SOURCE) {
            continue;
        }
        node.insert(SOURCE.to_owned(), Value::from(index));
        if let Some(Value::Array(children)) = node.get_mut("children") {
            pending.extend(children.iter_mut());
        }
    }
}

pub(crate) fn node(kind: &str, properties: Map<String, Value>, children: Vec<Value>) -> Value {
    // Past the budget the node keeps its shape but not its content; the document is refused.
    let built = NODES_LEFT.with(|left| {
        left.set(left.get().and_then(|remaining| remaining.checked_sub(1)));
        left.get().is_some()
    });
    let (properties, children) =
        if built { (properties, children) } else { (Map::new(), Vec::new()) };

    native_node(kind, properties, children)
}

/// A copy of a node, charged to the node budget for its nodes and the length of its texts, as
/// one node per 64 bytes. `None` once the budget is spent.
pub(crate) fn copy(value: &Value) -> Option<Value> {
    let mut size = 0;
    let mut pending = vec![value];

    while let Some(value) = pending.pop() {
        size += 1;
        match value.get("children").and_then(Value::as_array) {
            Some(children) => pending.extend(children),
            None => size += value.as_str().map_or(0, |text| text.len() / 64),
        }
    }
    NODES_LEFT.with(|left| {
        left.set(left.get().and_then(|remaining| remaining.checked_sub(size)));
        left.get().map(|_| value.clone())
    })
}

/// A native node built from its parts without charging the node budget. The parts are moved in:
/// `json!` would copy every descendant at every level.
pub(crate) fn native_node(
    kind: &str,
    properties: Map<String, Value>,
    children: Vec<Value>,
) -> Value {
    let mut value = Map::new();

    value.insert("type".to_owned(), Value::String(kind.to_owned()));
    value.insert("properties".to_owned(), Value::Object(properties));
    value.insert("children".to_owned(), Value::Array(children));
    Value::Object(value)
}

fn with_style(style: Map<String, Value>) -> Map<String, Value> {
    let mut properties = Map::new();

    if !style.is_empty() {
        properties.insert("style".into(), Value::Object(style));
    }

    properties
}

/// Reports that the first font of `list` is missing and `fallback` is used.
pub fn warn_substituted(diagnostics: &mut Diagnostics, list: &str, fallback: &str) {
    let first = list.split(',').next().unwrap_or_default();
    let first = first.trim().trim_matches(['"', '\'']).to_ascii_lowercase();

    diagnostics.warn(
        "font_substituted",
        format!("the font {first} is not available; {fallback} is used"),
        "Install the font on the server (PRESSJET_FONTS_DIR), send it in the request's fonts, or add it with @font-face.",
    );
}

/// Whether a name in a font list stands for a font: a generic family, or one of `families` as the
/// engine reads names (see `Family::from_name`).
pub fn family_exists(name: &str, families: &[impl AsRef<str>]) -> bool {
    let name = name.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    let standard = match name.as_str() {
        "sans-serif" | "serif" | "monospace" | "system-ui" | "cursive" | "fantasy" => return true,
        "times" | "times new roman" => "times-roman",
        "arial" => "helvetica",
        "courier new" => "courier",
        other => other,
    };

    families.iter().any(|family| family.as_ref().eq_ignore_ascii_case(standard))
}

/// The last element that starts before the first text, image or control in the flow of `body`.
pub fn last_before_content(elements: &[Element], computed: &[Computed], body: usize) -> usize {
    let mut last = body;
    let mut open = vec![elements[body].children.iter()];
    while let Some(children) = open.last_mut() {
        match children.next() {
            None => {
                open.pop();
            }
            Some(Child::Text(text)) if text.trim().is_empty() => {}
            Some(Child::Text(_)) => return last,
            Some(&Child::Element(index)) => {
                last = index;
                let (element, style) = (&elements[index], &computed[index]);
                let flows = style.display() != "none"
                    && style
                        .get("position")
                        .is_none_or(|value| matches!(value, "static" | "relative" | "sticky"));
                if flows && (element.is_image() || field_kind(element).is_some()) {
                    return last;
                }
                if flows {
                    open.push(element.children.iter());
                }
            }
        }
    }
    usize::MAX
}

/// Where a box goes on the first page.
struct Anchor {
    /// Its native insets.
    position: Map<String, Value>,
    /// The most a box as wide as its content may be.
    most: Option<f32>,
    /// Whether they are in a frame of the size of the page area, not on the sheet.
    framed: bool,
}

/// Everything conversion needs besides the element being converted.
pub struct Context<'a> {
    pub elements: &'a [Element],
    pub computed: &'a [Computed],
    /// Attached images by name, borrowed from the request.
    pub images: &'a HashMap<&'a str, &'a str>,
    pub image_references: &'a std::collections::HashMap<String, String>,
    /// Whether the renderer can draw an image, asked only when one it cannot draw is to be
    /// treated as missing, and what it answered for each.
    pub readable: Option<crate::ImageCheck<'a>>,
    pub checked_images: HashMap<&'a str, bool>,
    pub diagnostics: &'a mut Diagnostics,
    pub root_size: f32,
    /// Families the renderer has, in lower case, to report a family that is not there.
    pub families: &'a [String],
    /// The text `::before` and `::after` generate for each element.
    pub before: &'a [Option<Generated>],
    pub after: &'a [Option<Generated>],
    /// For each element, the side its `::after` clears when it generates a box (a clearfix).
    pub clears_floats: &'a [Option<&'static str>],
    /// Whether the document floats anything (see [`float`]): only then do `clear` and the boxes
    /// that make a formatting context of their own reach the native document.
    pub floats: bool,
    /// For each element, whether it makes a block formatting context ([`float::makes_context`]).
    pub contexts: &'a [bool],
    /// Where each element stands in the document's columns (see [`columns`]); `None` when the
    /// document has none.
    pub places: Option<&'a [Place]>,
    /// For each box with columns being built, the positioned boxes that left them, and whether
    /// each goes before them.
    pub left_columns: Vec<Vec<(bool, Value)>>,
    /// Whether an item noted something for its flex or grid container.
    pub item_notes: Cell<bool>,
    /// Whether what is being built goes in native columns.
    pub in_columns: bool,
    /// Elements taken out of the flow with `position: running(name)`, by name.
    pub notes: &'a HashMap<usize, usize>,
    /// The `::marker`, `::first-letter` and `::first-line` styles by element.
    pub pseudo: &'a PseudoStyles,
    pub note_calls: &'a [crate::css::Shared<Declared>],
    pub note_markers: &'a [crate::css::Shared<Declared>],
    pub endnote_calls: &'a [crate::css::Shared<Declared>],
    pub endnote_markers: &'a [crate::css::Shared<Declared>],
    pub running: &'a HashMap<String, Vec<usize>>,
    pub dynamic_running: HashSet<usize>,
    /// The first page's content area, in points.
    pub initial_page_margins: [f32; 4],
    /// The width and height inside the margins of the first page.
    pub initial_page_area: [f32; 2],
    /// The boxes placed on the first page: those written before the content of the body, and the
    /// others. They are on either side of it, so that they are read, and painted, in order.
    pub initial_positioned: [Vec<Value>; 2],
    /// See [`last_before_content`].
    pub last_before_content: usize,
    pub static_forms: bool,
    pub smart_pagination: bool,
    pub missing: &'a str,
    pub field_names: crate::controls::Names,
    pub labels: HashMap<&'a str, String>,
    /// Each radio button's option and whether it prints checked, from `radio_options`.
    pub radios: HashMap<usize, (String, bool)>,
    pub anchor_ids: HashMap<&'a str, usize>,
    pub placed_floats: HashSet<usize>,
    /// Whether the content of a footnote or an endnote is being built, which holds no boxes.
    pub in_note: bool,
    /// The elements whose text clamp a native text took.
    pub clamped: HashSet<usize>,
    /// The document's inline SVGs, each rasterised once.
    pub svg_rasters: crate::svg::Rasters<'a>,
    /// Signed list ordinals, computed once when the first marker is needed.
    pub list_numbers: OnceCell<Vec<i32>>,
    /// The named areas of each grid container, read once for all its items.
    pub grid_areas: RefCell<HashMap<usize, Rc<grid::Areas>>>,
    pub box_styles: BoxStyles,
    /// Whether each node carries the element it was built for, under [`SOURCE`].
    pub sources: bool,
}

/// Number each sibling list independently. A reversed list without a start needs a count
/// first. Even with nested lists the total work is linear in the number of children.
pub(crate) fn list_numbers(elements: &[Element], computed: &[Computed]) -> Vec<i32> {
    list_sequence(elements, computed, false)
}

/// Chromium keeps HTML ordinals and the generated list-item counter distinct.
/// Both apply CSS operations on the item, but only HTML uses li[value] and
/// counts the children for the implicit start of a reversed ol.
pub(crate) fn list_sequence(
    elements: &[Element],
    computed: &[Computed],
    generated: bool,
) -> Vec<i32> {
    let mut numbers = vec![1; elements.len()];
    let integer = |element: &Element, name| element.attribute(name)?.trim().parse::<i32>().ok();
    use crate::counters::list_value;
    for (index, parent) in elements.iter().enumerate() {
        if parent.children.is_empty() {
            continue;
        }
        let items = parent.children.iter().filter_map(|child| {
            crate::work::add(1);
            match *child {
                Child::Element(i) if computed[i].display() == "list-item" => Some(i),
                _ => None,
            }
        });
        let ordered = parent.name == "ol";
        let reversed = ordered && parent.attribute("reversed").is_some();
        let start = match (ordered, integer(parent, "start")) {
            (true, Some(start)) => start,
            _ if reversed && generated => 0,
            _ if reversed => items.clone().count() as i32,
            _ => 1,
        };
        // Start one step before the HTML ordinal, so an explicit increment
        // replaces the implicit step. Widen first to preserve i32::MIN/MAX.
        let step = if reversed { -1 } else { 1 };
        let mut current = i64::from(start) - i64::from(step);
        if generated
            && let Some(initial) = list_value(&computed[index], "counter-set")
                .or_else(|| list_value(&computed[index], "counter-reset"))
        {
            current = i64::from(initial);
        }
        for i in items {
            let style = &computed[i];
            if let Some(reset) = list_value(style, "counter-reset") {
                current = i64::from(reset);
            }
            current += i64::from(list_value(style, "counter-increment").unwrap_or(step));
            let explicit = list_value(style, "counter-set").or_else(|| {
                if !generated && elements[i].name == "li" {
                    integer(&elements[i], "value")
                } else {
                    None
                }
            });
            current = explicit.map_or(current, i64::from).clamp(i32::MIN.into(), i32::MAX.into());
            numbers[i] = current as i32;
        }
    }
    numbers
}

/// Gets element text without markup or script/style content.
fn element_text(elements: &[Element], index: usize) -> String {
    let mut output = String::new();
    let mut children: Vec<_> = elements[index].children.iter().rev().collect();
    while let Some(child) = children.pop() {
        match child {
            Child::Text(text) => output.push_str(text),
            Child::Element(index)
                if !matches!(elements[*index].name.as_str(), "script" | "style") =>
            {
                children.extend(elements[*index].children.iter().rev());
            }
            Child::Element(_) => {}
        }
    }
    output
}

pub fn field_labels(elements: &[Element]) -> HashMap<&str, String> {
    let mut labels = HashMap::new();
    for (index, element) in elements.iter().enumerate() {
        if element.name == "label"
            && let Some(target) = element.attribute("for")
        {
            labels.entry(target).or_insert_with(|| {
                element_text(elements, index).split_whitespace().collect::<Vec<_>>().join(" ")
            });
        }
    }
    labels
}

/// Each radio button's option name and whether it is checked, as Chromium takes a group: the
/// last checked button of a group is the checked one, and a button without a `value` is `on`.
/// A field's options are identifiers apart from each other, so a value is spelled with letters,
/// digits, `-` and `_` only, and a repeated one is numbered after its place in the group.
pub fn radio_options(elements: &[Element]) -> HashMap<usize, (String, bool)> {
    let mut groups: HashMap<&str, (HashSet<String>, Option<usize>)> = HashMap::new();
    let mut radios = HashMap::new();
    for (index, element) in elements.iter().enumerate() {
        if field_kind(element) != Some("radio") {
            continue;
        }
        let mut option: String = element
            .attribute("value")
            .unwrap_or("on")
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '-' })
            .take(56)
            .collect();
        if option.is_empty() || option == "Off" {
            option.insert_str(0, "on");
        }
        let checked = element.attribute("checked").is_some();
        let Some(name) = element
            .attribute("name")
            .or_else(|| element.attribute("id"))
            .filter(|name| !name.is_empty())
        else {
            // A button without a name is a group of its own.
            radios.insert(index, (option, checked));
            continue;
        };
        let (seen, last_checked) = groups.entry(name).or_default();
        let mut unique = option.clone();
        let mut count = 1;
        while seen.contains(&unique) {
            count += 1;
            unique = format!("{option}-{count}");
        }
        seen.insert(unique.clone());
        if checked
            && let Some(earlier) = last_checked.replace(index)
            && let Some((_, on)) = radios.get_mut(&earlier)
        {
            *on = false;
        }
        radios.insert(index, (unique, checked));
    }
    radios
}

pub(crate) fn field_kind(element: &Element) -> Option<&'static str> {
    match element.name.as_str() {
        "textarea" => Some("multiline"),
        "select"
            if element.attribute("multiple").is_some()
                || element
                    .attribute("size")
                    .and_then(|size| size.parse::<u16>().ok())
                    .is_some_and(|size| size > 1) =>
        {
            Some("listbox")
        }
        "select" => Some("dropdown"),
        "input" => {
            match element.attribute("type").unwrap_or("text").to_ascii_lowercase().as_str() {
                // Date, time and number controls print as the text they hold.
                "text" | "email" | "search" | "tel" | "url" | "number" | "date" | "time"
                | "datetime-local" | "month" | "week" => Some("text"),
                "checkbox" => Some("checkbox"),
                "radio" => Some("radio"),
                _ => None,
            }
        }
        "pressjet-signature" => Some("signature"),
        _ => None,
    }
}

/// The text a control prints for its value. Date and time controls show it as Chromium does
/// in an en-US locale, and drop a value they do not take, as the browser sanitizes it.
fn shown_value(element: &Element, control: &str, value: &str) -> String {
    let shown = match control {
        "number" => valid_number(value).then(|| value.to_owned()),
        "date" => shown_date(value),
        "time" => shown_time(element, value),
        "datetime-local" => value.split_once(['T', ' ']).and_then(|(date, time)| {
            Some(format!("{}, {}", shown_date(date)?, shown_time(element, time)?))
        }),
        "month" => {
            year_month(value).map(|(year, month)| format!("{} {year}", MONTHS[month as usize - 1]))
        }
        "week" => value.split_once("-W").and_then(|(year, week)| {
            let year = positive_year(year)?;
            let week = digits(week, 2)?;
            ((1..=52).contains(&week) || week == 53 && has_week_53(year))
                .then(|| format!("Week {week:02}, {year:04}"))
        }),
        "email" | "url" => {
            let line = value.replace(['\r', '\n'], "");
            let trim = |c: char| matches!(c, ' ' | '\t' | '\x0c');
            return if control == "email" && element.attribute("multiple").is_some() {
                line.split(',').map(|s| s.trim_matches(trim)).collect::<Vec<_>>().join(",")
            } else {
                line.trim_matches(trim).to_owned()
            };
        }
        _ => return value.replace(['\r', '\n'], ""),
    };
    shown.unwrap_or_default()
}

/// Sets the first letter of a run, with any punctuation before it, in a span of `style`, as
/// `::first-letter` styles it. Returns whether the run starts with text to split.
fn split_first_letter(run: &mut Vec<Inline>, style: &Map<String, Value>, source: usize) -> bool {
    for index in 0..run.len() {
        match &mut run[index] {
            Inline::Text(text) => {
                let Some(start) = text.find(|c: char| !c.is_whitespace()) else { continue };
                let mut end = start;
                for character in text[start..].chars() {
                    end += character.len_utf8();
                    if character.is_alphanumeric() {
                        break;
                    }
                }
                let (before, rest) = (text[..start].to_owned(), text[end..].to_owned());
                let letter = Inline::Span {
                    style: style.clone(),
                    href: None,
                    lang: None,
                    children: vec![Inline::Text(text[start..end].to_owned())],
                    source,
                };
                let parts: Vec<Inline> = [
                    (!before.is_empty()).then(|| Inline::Text(before)),
                    Some(letter),
                    (!rest.is_empty()).then(|| Inline::Text(rest)),
                ]
                .into_iter()
                .flatten()
                .collect();
                run.splice(index..=index, parts);
                return true;
            }
            Inline::Span { children, .. } => {
                if split_first_letter(children, style, source) {
                    return true;
                }
                if children
                    .iter()
                    .any(|child| !matches!(child, Inline::Text(text) if text.trim().is_empty()))
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

/// What Chromium prints in an empty date or time control.
fn empty_mask(element: &Element, control: &str) -> Option<&'static str> {
    Some(match control {
        "date" => "mm/dd/yyyy",
        "time" => match time_precision(element) {
            (_, true) => "--:--:--.--- --",
            (true, _) => "--:--:-- --",
            _ => "--:-- --",
        },
        "datetime-local" => match time_precision(element) {
            (_, true) => "mm/dd/yyyy, --:--:--.--- --",
            (true, _) => "mm/dd/yyyy, --:--:-- --",
            _ => "mm/dd/yyyy, --:-- --",
        },
        "month" => "--------- ----",
        "week" => "Week --, ----",
        _ => return None,
    })
}

/// A `placeholder` attribute as one line a field can show, if it has any text.
fn placeholder(value: Option<&str>) -> Option<String> {
    let text: String = value?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(200).collect())
}

const MONTHS: [&str; 12] = [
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
];

/// A number written with exactly `width` digits, or with at least four for a year.
fn digits(text: &str, width: usize) -> Option<u32> {
    let fits = if width == 4 { text.len() >= 4 } else { text.len() == width };
    (fits && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

// The HTML floating-point syntax is narrower than Rust's float parser. A leading
// plus and a trailing point are invalid. The exponent may have either sign.
fn valid_number(value: &str) -> bool {
    let mantissa = value.split(['e', 'E']).next().unwrap_or_default();
    !value.starts_with('+')
        && !mantissa.ends_with('.')
        && value.parse::<f64>().is_ok_and(f64::is_finite)
}

fn positive_year(value: &str) -> Option<u32> {
    digits(value, 4).filter(|year| *year != 0)
}

fn leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

// January 1, year 1 was Monday. An ISO year has week 53 if it starts on
// Thursday, or on Wednesday in a leap year.
fn has_week_53(year: u32) -> bool {
    let y = u64::from(year) - 1;
    let jan_1 = (y + y / 4 - y / 100 + y / 400) % 7;
    jan_1 == 3 || jan_1 == 2 && leap_year(year)
}

fn year_month(value: &str) -> Option<(u32, u32)> {
    let (year, month) = value.split_once('-')?;
    let (year, month) = (positive_year(year)?, digits(month, 2)?);
    (1..=12).contains(&month).then_some((year, month))
}

fn shown_date(value: &str) -> Option<String> {
    let (year_month_text, day) = value.rsplit_once('-')?;
    let (year, month) = year_month(year_month_text)?;
    let day = digits(day, 2)?;
    let leap = leap_year(year);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (1..=days).contains(&day).then(|| format!("{month:02}/{day:02}/{year:04}"))
}

fn time_precision(element: &Element) -> (bool, bool) {
    let step = element
        .attribute("step")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
        .unwrap_or(60.0);
    (step % 60.0 != 0.0, step.fract() != 0.0)
}

fn shown_time(element: &Element, value: &str) -> Option<String> {
    let mut parts = value.splitn(3, ':');
    let hour = digits(parts.next()?, 2)?;
    let minute = digits(parts.next()?, 2)?;
    let (second, millis) = match parts.next() {
        Some(seconds) => match seconds.split_once('.') {
            Some((whole, fraction)) => {
                if !(1..=3).contains(&fraction.len()) {
                    return None;
                }
                let millis =
                    digits(fraction, fraction.len())? * 10u32.pow(3 - fraction.len() as u32);
                (digits(whole, 2)?, millis)
            }
            None => (digits(seconds, 2)?, 0),
        },
        None => (0, 0),
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let (clock, half) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    let (show_seconds, show_millis) = time_precision(element);
    let mut text = format!("{clock:02}:{minute:02}");
    if show_seconds || second != 0 || millis != 0 {
        text.push_str(&format!(":{second:02}"));
    }
    if show_millis || millis != 0 {
        text.push_str(&format!(".{millis:03}"));
    }
    Some(format!("{text} {half}"))
}

/// The type of an `<input>` that prints nothing and becomes no field, for a diagnostic.
/// Hidden inputs, and passwords and files, which a printed form must not carry, are left out
/// on purpose and not reported.
pub fn dropped_input_type(element: &Element) -> Option<String> {
    if element.name != "input" || field_kind(element).is_some() {
        return None;
    }
    let kind = element.attribute("type").unwrap_or("text").to_ascii_lowercase();
    let named = element.attribute("name").is_some_and(|name| !name.is_empty());
    // A button without a name is page furniture, left out as before without a finding.
    let button = matches!(kind.as_str(), "submit" | "reset" | "button" | "image");
    (!matches!(kind.as_str(), "hidden" | "password" | "file") && (named || !button)).then_some(kind)
}

/// Stand-ins for the page counters in generated text, replaced when the text is written.
const PAGE: char = '\u{E000}';
const PAGES: char = '\u{E001}';

/// The text a `content` value generates for an element, or `None` for none.
pub fn generated(value: &str, element: &Element) -> Option<String> {
    let mut text = String::new();
    let value = value.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("normal")
    {
        return None;
    }
    for token in crate::paged::tokens(value) {
        if let Some(literal) = crate::paged::literal(token) {
            text.push_str(&literal);
        } else if let Some(inside) = crate::paged::function(token, "counter") {
            match inside.split(',').next().unwrap_or_default().trim() {
                "page" => text.push(PAGE),
                "pages" => text.push(PAGES),
                _ => {}
            }
        } else if let Some(inside) = crate::paged::function(token, "attr") {
            text.push_str(element.attribute(inside.trim()).unwrap_or_default());
        }
    }
    Some(text)
}

/// A CSS string's escapes: `\\` and a character, or up to six hexadecimal digits.
pub(crate) fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut characters = text.chars().peekable();

    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }

        let mut hex = String::new();

        while hex.len() < 6 && characters.peek().is_some_and(char::is_ascii_hexdigit) {
            hex.push(characters.next().unwrap_or_default());
        }

        if hex.is_empty() {
            if let Some(next) = characters.next() {
                out.push(next);
            }
        } else {
            out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));

            if characters.next_if_eq(&'\r').is_some() {
                characters.next_if_eq(&'\n');
            } else {
                characters.next_if(|ch| matches!(ch, ' ' | '\n' | '\t' | '\x0c'));
            }
        }
    }

    out
}

pub(crate) enum Generated {
    Hidden(String),
    Text(String),
    Parts(Vec<GeneratedPart>),
}

pub(crate) enum GeneratedPart {
    Break,
    Text(String),
    Target(String, bool, Option<String>),
    Leader(char),
}

impl Generated {
    /// Inline markers can contain text and resolved counters, but no layout objects.
    pub(crate) fn into_text(self) -> Option<String> {
        match self {
            Self::Hidden(_) => None,
            Self::Text(text) => Some(text),
            Self::Parts(parts) => {
                let mut result = String::new();
                for part in parts {
                    let GeneratedPart::Text(text) = part else { return None };
                    result.push_str(&text);
                }
                Some(result)
            }
        }
    }

    pub fn size(&self) -> usize {
        match self {
            Self::Text(text) | Self::Hidden(text) => text.len(),
            Self::Parts(parts) => parts
                .iter()
                .map(|part| match part {
                    GeneratedPart::Break => 1,
                    GeneratedPart::Text(text) => text.len(),
                    GeneratedPart::Target(id, _, style) => {
                        id.len() + 64 + style.as_ref().map_or(0, String::len)
                    }
                    GeneratedPart::Leader(_) => 64,
                })
                .sum(),
        }
    }
}

pub(crate) fn generated_content(
    value: &str,
    element: &Element,
    smart_pagination: bool,
    diagnostics: &mut Diagnostics,
    mut counter: impl FnMut(&str) -> Option<String>,
) -> Option<Generated> {
    use crate::paged;
    if !["target-", "leader(", "string(", "counter(", "counters("]
        .iter()
        .any(|function| value.contains(function))
    {
        return generated(value, element).map(Generated::Text);
    }
    let mut parts = Vec::new();
    for token in paged::tokens(value) {
        // Body pseudo-elements resolve before pagination in Chromium. Page
        // margin boxes have their own counter resolver and keep real numbers.
        if !smart_pagination
            && let Some(args) = paged::function(token, "counter")
            && matches!(args.trim(), "page" | "pages")
        {
            parts.push(GeneratedPart::Text("0".into()));
        } else if let Some(text) = counter(token) {
            parts.push(GeneratedPart::Text(text));
        } else if let Some((id, text, style)) = paged::target(token, element) {
            parts.push(GeneratedPart::Target(id, text, style));
        } else if let Some(pattern) = paged::leader(token) {
            parts.push(GeneratedPart::Leader(pattern));
        } else if token.starts_with("target-")
            || token.starts_with("leader(")
            || token.starts_with("string(")
            || token.starts_with("counters(")
            || (token.starts_with("counter(")
                && !matches!(
                    paged::function(token, "counter").map(str::trim),
                    Some("page" | "pages")
                ))
        {
            diagnostics.warn(
                "unsupported_generated_content",
                "a generated content function or its arguments are unsupported".into(),
                "Use a supported counter style and a visible local destination for cross-references.",
            );
            // The whole generated value is omitted so a partial reference is never printed.
            return None;
        } else if let Some(text) = generated(token, element) {
            parts.push(GeneratedPart::Text(text));
        }
    }
    Some(Generated::Parts(parts))
}

/// A child of an element, or the text its `::before` or `::after` generates, borrowed from the
/// parsed document so building reads it without copying the element's children.
#[derive(Clone, Copy)]
enum Part<'a> {
    Break,
    Hidden(&'a str),
    Element(usize),
    Text(&'a str),
    Target(&'a str, bool, Option<&'a str>),
    Leader(char),
}

// Use the same non-painting inline style as a hidden span. Its advance
// participates in wrapping and whitespace collapse.
fn hidden_inline(source: usize, text: &str) -> Inline {
    Inline::Span {
        style: Map::from_iter([
            ("visibility".into(), json!("hidden")),
            ("opacity".into(), json!(0)),
        ]),
        children: vec![Inline::Text(text.to_owned())],
        href: None,
        lang: None,
        source,
    }
}

/// The children of element `index` between the text its `::before` and `::after` generate.
fn parts<'a>(
    elements: &'a [Element],
    before: &'a [Option<Generated>],
    after: &'a [Option<Generated>],
    index: usize,
) -> impl Iterator<Item = Part<'a>> + use<'a> {
    fn generated(value: &Option<Generated>) -> impl Iterator<Item = Part<'_>> {
        let (text, parts) = match value {
            Some(Generated::Hidden(text)) => (Some(Part::Hidden(text)), &[][..]),
            Some(Generated::Text(text)) => (Some(Part::Text(text)), &[][..]),
            Some(Generated::Parts(parts)) => (None, parts.as_slice()),
            None => (None, &[][..]),
        };
        text.into_iter().chain(parts.iter().map(|part| match part {
            GeneratedPart::Break => Part::Break,
            GeneratedPart::Text(text) => Part::Text(text),
            GeneratedPart::Target(id, text, style) => Part::Target(id, *text, style.as_deref()),
            GeneratedPart::Leader(pattern) => Part::Leader(*pattern),
        }))
    }
    generated(&before[index])
        .chain(elements[index].children.iter().map(|child| match child {
            Child::Element(child) => Part::Element(*child),
            Child::Text(text) => Part::Text(text),
        }))
        .chain(generated(&after[index]))
}

/// A piece of inline content while a run is collected.
enum Inline {
    /// An image set in the line, such as an icon before a word.
    Image(Value),
    Target(String, bool, Option<String>),
    Leader(char),
    Footnote {
        call: String,
        body: Value,
        block: bool,
        endnote: bool,
    },
    Text(String),
    Span {
        style: Map<String, Value>,
        href: Option<String>,
        lang: Option<String>,
        children: Vec<Inline>,
        /// The element the span was made for.
        source: usize,
    },
    Break,
    /// A control out of the flow, placed from the box around the line and not in it, and whether
    /// it goes after the line: one without a `top` or a `bottom` starts where the line does.
    Positioned(Value, bool),
    /// The room an inline element's margin and padding leave at one of its sides, in points. It
    /// parts the boxes of a line; a run of text alone has none.
    Gap(f32),
}

fn element_language(lang: Option<&str>) -> Option<&str> {
    lang.map(str::trim).filter(|value| {
        (2..=35).contains(&value.len())
            && value.split('-').all(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
    })
}

fn is_block(display: &str) -> bool {
    !matches!(display, "inline" | "contents" | "none")
}

/// Keeps a normal-flow print body within the page's inline area and lets its visible
/// content fragment. A sheet-sized body is common in templates; carrying that fixed height
/// into the native tree would exhaust the body before all its children had flowed.
pub fn fit_print_body(
    style: &mut Computed,
    declared: &HashMap<String, Declared>,
    root_size: f32,
    page_width: f32,
    page_height: f32,
) -> f32 {
    if style.display() != "block"
        || !matches!(style.get("position"), None | Some("static" | "relative"))
    {
        return 1.0;
    }

    let length = |name: &str, basis| match style
        .get(name)
        .and_then(|value| css::length(value, style.font_size, root_size))
    {
        Some(Length::Points(points)) => Some(points),
        Some(Length::Percent(percent)) => Some(basis * (percent / 100.0)),
        _ => None,
    };
    let overflow_visible = |axis: &str| {
        [
            declared.get("overflow").and_then(|value| {
                value
                    .value
                    .split_whitespace()
                    .nth(if axis == "overflow-x" { 0 } else { 1 })
                    .or_else(|| value.value.split_whitespace().next())
                    .map(|word| (value.rank, word))
            }),
            declared.get(axis).map(|value| (value.rank, value.value.as_str())),
        ]
        .into_iter()
        .flatten()
        .max_by_key(|(rank, _)| *rank)
        .is_none_or(|(_, value)| matches!(value, "visible" | "initial" | "unset" | "revert"))
    };
    let clamp_width = overflow_visible("overflow-x")
        && length("width", page_width).is_some_and(|width| {
            let outer_width = ["left", "right"].iter().fold(width, |width, side| {
                let margin = length(&format!("margin-{side}"), page_width).unwrap_or_default();
                if style.get("box-sizing") == Some("border-box") {
                    return width + margin;
                }
                let padding = length(&format!("padding-{side}"), page_width).unwrap_or_default();
                let border = match style.get(&format!("border-{side}-style")) {
                    None | Some("none" | "hidden") => 0.0,
                    _ => border_width(
                        style.get(&format!("border-{side}-width")).unwrap_or("medium"),
                        style,
                        root_size,
                    ),
                };
                width + margin + padding + border
            });
            let max_width = length("max-width", page_width).unwrap_or(width);
            let min_width = length("min-width", page_width).unwrap_or_default();
            outer_width - width + width.min(max_width).max(min_width) > page_width + 0.01
        });

    // The page is the initial containing block. A percentage height can run
    // out just like an absolute one, but does not describe a fixed-size sheet.
    let specified = style.get("height").and_then(|v| css::length(v, style.font_size, root_size));
    let fixed = matches!(specified, Some(Length::Points(_)));
    let flow_height =
        overflow_visible("overflow-y") && (fixed || matches!(specified, Some(Length::Percent(_))));
    let height = length("height", page_height).unwrap_or_default();
    let width = length("width", page_width).unwrap_or_default();
    let scale =
        if clamp_width && flow_height && fixed && height >= page_height && width > page_width {
            page_width / width
        } else {
            1.0
        };
    let minimum = length("min-height", page_height).unwrap_or_default();

    // Without a sheet's height, a body wider than the page keeps its width: like any content
    // wider than the page, it shrinks the whole document to fit (`shrinkToFit`).
    if scale < 1.0 {
        style.values.remove("width");
    }
    if flow_height {
        style.values.remove("height");
        if height < page_height && height > minimum {
            style.values.insert("min-height".into(), format!("{height}pt"));
        }
    }
    scale
}

/// Shrinks absolute CSS lengths and resolved font sizes together. Percentages and the
/// relative units resolved later already scale with their containing block or font.
pub fn scale_print_body(elements: &[Element], styles: &mut [Computed], scale: f32) {
    for (element, style) in elements.iter().zip(styles) {
        // Preserve the pagination adjustment for cells with no CSS line-height.
        if matches!(element.name.as_str(), "td" | "th") && style.get("line-height").is_none() {
            style.values.insert("line-height".into(), "1.2".into());
        }
        style.font_size *= scale;
        for value in style.values.values_mut() {
            if ["px", "pt", "pc", "in", "cm", "mm", "q"].iter().any(|unit| value.ends_with(unit))
                && let Some(Length::Points(points)) = css::length(value, 0.0, 0.0)
            {
                *value = format!("{}pt", points * scale);
            }
        }
    }
}

/// An edge of a box, for the quirks-mode margins it drops.
#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    Top,
    Bottom,
}

/// In quirks mode, browsers discard the default content margins adjoining the top or bottom
/// edge of the body or of a table cell, through nested blocks. A border, padding or non-block
/// content of a nested block ends the chain, and so does a block that makes a formatting context
/// of its own, whose margins stay inside it; an author's margin stays.
pub fn discard_quirky_margins(
    container: usize,
    edge: Edge,
    elements: &[Element],
    declared: &[crate::css::Shared<Declared>],
    before: &[Option<Generated>],
    computed: &mut [Computed],
) {
    let (padding, border, margin, side_break) = match edge {
        Edge::Top => ("padding-top", "border-top-style", "margin-top", "break-before"),
        Edge::Bottom => ("padding-bottom", "border-bottom-style", "margin-bottom", "break-after"),
    };
    let mut parent = container;
    loop {
        let style = &computed[parent];
        // The container's own padding and border stand between its edge and nothing: its
        // content starts there. A block nested inside must let the margin through.
        let nested = parent != container;
        let padded = style.get(padding).and_then(|value| css::length(value, style.font_size, 12.0));
        // The container itself is a block: in a flex or grid body, the margins are an item's.
        let block = matches!(style.display(), "block" | "list-item");
        if (!nested && !block && style.display() != "table-cell")
            || (nested
            && (!block
                || padded.is_some_and(|value| {
                    !matches!(value, Length::Points(0.0) | Length::Percent(0.0))
                })
                || style.get(border).is_some_and(|value| !matches!(value, "none" | "hidden"))
                || float::makes_context(style, &declared[parent])
                || columns::is_container(&elements[parent], style)
                || style.get("column-span") == Some("all")))
            || matches!(style.get("white-space"), Some("pre" | "pre-wrap" | "break-spaces"))
            // The body's `overflow` is the page's, unless the root has its own.
            || ((nested || elements[parent].name != "body")
                && declared[parent]
                    .get("overflow")
                    .is_some_and(|d| !matches!(d.value.as_str(), "visible" | "clip")))
            || (edge == Edge::Top && before[parent].is_some())
        {
            return;
        }

        let content = |child: &&Child| match child {
            Child::Text(text) => !text.chars().all(is_collapsible_space),
            Child::Element(index) => {
                let style = &computed[*index];
                style.display() != "none"
                    && is_in_flow(style)
                    && !style.get("position").is_some_and(|value| value.starts_with("running("))
            }
        };
        let children = &elements[parent].children;
        let adjoining = match edge {
            Edge::Top => children.iter().find(content),
            Edge::Bottom => children.iter().rev().find(content),
        };
        let Some(Child::Element(child)) = adjoining else { return };
        let style = &mut computed[*child];
        if !matches!(style.display(), "block" | "list-item")
            || style.get("float").is_some_and(|value| value != "none")
            || is_forced_break(style.get(side_break))
        {
            return;
        }
        if let Some(declaration) = declared[*child].get(margin) {
            if declaration.rank.1 != 0 {
                return;
            }
            style.values.remove(margin);
        }
        parent = *child;
    }
}

impl<'a> Context<'a> {
    fn style_of(&self, index: usize) -> &Computed {
        &self.computed[index]
    }

    /// Where an element stands in the document's columns.
    fn place(&self, index: usize) -> Place {
        self.places.map_or_else(Place::default, |places| places[index])
    }

    /// The break an element's `break-before` or `break-after` forces ([`Break::inside`]); outside
    /// columns it is of the page, as the engine's plain `break` is.
    fn forced_break(&self, index: usize, side: &str) -> Break {
        let place = self.place(index);
        let style = &self.computed[index];

        if !is_in_flow(style) {
            return Break::None;
        }
        if !place.inside {
            let value = style.get(side);
            return if is_forced_break(value)
                || (!self.smart_pagination && matches!(value, Some("recto" | "verso")))
            {
                Break::Next
            } else {
                Break::None
            };
        }
        Break::inside(style, side, place)
    }

    /// Whether `break-inside` or `break-after` asks an element not to break there. In columns
    /// that is between them too, so `avoid-page` alone asks nothing, as in Chromium.
    fn avoids_break(&self, index: usize, name: &str) -> bool {
        match self.computed[index].get(name) {
            Some("avoid") => true,
            Some("avoid-page") => !self.place(index).in_columns,
            Some("avoid-column") => self.place(index).in_columns,
            _ => false,
        }
    }

    /// Makes `node`, whose children are an element's content, the columns the element asks for,
    /// and settles which of its blocks span them.
    pub fn set_columns(&mut self, index: usize, node: &mut Value) {
        let mut nested = Vec::new();

        if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
            if children.is_empty() {
                return;
            }
            columns::settle_spanners(children, &mut nested);
        }
        for element in nested {
            if self.forced_break(element, "break-before") == Break::Page {
                let value = self.computed[element].get("break-before").unwrap_or_default();
                columns::report_page_break("break-before", value, self.diagnostics);
            }
            let mut name = self.elements[element].name.clone();
            if let Some(id) = self.elements[element].attribute("id") {
                name = format!("{name} id=\"{}\"", shorten(id));
            }
            self.diagnostics.warn(
                "html-multicol-span-nested",
                format!(
                    "<{name}> has column-span: all inside another box of the columns, and stays \
                     in its column"
                ),
                "Make it a direct child of the element that has the columns.",
            );
        }
        let columns = columns::native(
            &self.elements[index].name,
            &self.computed[index],
            self.root_size,
            self.diagnostics,
        );
        let spanned = node["children"].as_array().is_some_and(|children| {
            children.iter().any(|child| child["properties"]["columnSpan"] == "all")
        });
        if columns::first_column_only(&self.computed[index]) && !spanned {
            first_column(node, &columns, self.computed[index].font_size);
            return;
        }
        set_property(node, "columns", Value::Object(columns));
    }

    /// Reports columns inside columns, which are laid out as one.
    fn report_nested(&mut self, index: usize) {
        self.diagnostics.warn(
            "html-multicol-nested",
            format!(
                "the columns of <{}> are inside other columns, and are laid out as one column",
                self.elements[index].name
            ),
            "Use a grid or a table for columns inside columns.",
        );
    }

    /// When sources are recorded, marks the nodes built for element `index` that no element of
    /// their own claimed: the node itself and what the compiler made for it.
    fn mark(&self, index: usize, value: &mut Value) {
        if self.sources {
            mark_source(value, index);
        }
    }

    fn check_family(&mut self, index: usize) {
        let Some(list) = self.computed[index].get("font-family") else { return };
        let names: Vec<String> = list
            .split(',')
            .map(|name| name.trim().trim_matches(['"', '\'']).to_ascii_lowercase())
            .collect();
        let exists = |name: &str| family_exists(name, self.families);
        let Some(first) = names.first() else { return };

        if !exists(first) {
            // A browser ends every list with its standard font (see `end_font_lists`).
            let standard = (self.missing == "browser").then_some("serif");
            let fallback = names.iter().map(String::as_str).find(|name| exists(name)).or(standard);

            if let Some(fallback) = fallback {
                warn_substituted(self.diagnostics, first, fallback);
            } else {
                self.diagnostics.error(
                    "font_substituted",
                    format!("the font {first} is not available and the list has no fallback"),
                    "Install the font on the server, send it in the request's fonts, or end the list with sans-serif, serif or monospace.",
                );
            }
        }
    }

    /// Only a label on a line of its own introduces the following block.
    /// An inline label alongside a field or other text belongs to that line.
    fn standalone_label(&self, run: &[Inline]) -> bool {
        let mut visible = run
            .iter()
            .filter(|item| !matches!(item, Inline::Text(s) if s.chars().all(is_collapsible_space)));
        let Some(Inline::Span { source, .. }) = visible.next() else { return false };
        self.elements[*source].name == "label"
            && visible.next().is_none()
            && ((self.smart_pagination && self.style_of(*source).get("break-after").is_none())
                || self.avoids_break(*source, "break-after"))
    }

    /// The native children and any forced break after the last in-flow child.
    fn block_children(&mut self, index: usize) -> (Vec<Value>, Break) {
        let mut output = Vec::new();
        let mut run: Vec<Inline> = Vec::new();
        let mut pending_break = Break::None;
        // Floats are placed only in block flow: a flex or grid container's children are its
        // items, and the compiler lays other boxes (a table cell, a list item) out otherwise.
        let block_flow =
            self.floats && matches!(self.style_of(index).display(), "block" | "flow-root");
        let mut holds_float = false;
        for child in parts(self.elements, self.before, self.after, index) {
            // Past the node budget the document is refused; what follows is not built.
            if nodes_spent() {
                break;
            }
            match child {
                Part::Break => run.push(Inline::Break),
                Part::Hidden(text) => run.push(hidden_inline(index, text)),
                Part::Leader(pattern) => run.push(Inline::Leader(pattern)),
                Part::Target(id, text, style) => {
                    run.push(Inline::Target(id.to_owned(), text, style.map(str::to_owned)))
                }
                Part::Text(text) => {
                    run.push(Inline::Text(self.unhyphenated(index, text.to_owned())))
                }
                Part::Element(child) => {
                    if self.notes.contains_key(&child) {
                        run.push(self.inline(child));
                        continue;
                    }
                    let display = self.style_of(child).display().to_owned();
                    let absolute = self.style_of(child).get("position") == Some("absolute");

                    if display == "none" || self.elements[child].name == "head" {
                        continue;
                    }
                    if self.is_running(child) {
                        if self.dynamic_running.contains(&child)
                            && let Some(marker) = self.running_marker(child)
                        {
                            self.flush_block_run(index, &mut run, &mut output, &mut pending_break);
                            output.push(marker);
                        }
                        continue;
                    }

                    // A box that leaves the columns does not part the line it is written in.
                    if matches!(self.place(child).position, Position::Leaves { .. }) {
                        if let Some((block, _)) = self.block(child) {
                            if let Some(anchor) = self.initial_absolute_position(child) {
                                self.place_on_first_page(child, block, anchor);
                            } else {
                                self.flush_block_run(
                                    index,
                                    &mut run,
                                    &mut output,
                                    &mut pending_break,
                                );
                                output.push(block);
                            }
                        }
                        continue;
                    }

                    // A float before any text of its line floats from that line's top: a native
                    // float ahead of the line. Images before it in the run (a logo beside a
                    // floated title) are taken to share that first line, and stay in the run
                    // after the float. One after text would float from a line the compiler does
                    // not know, and stays where it is (float.rs).
                    if block_flow
                        && let Some(side) = float::side(self.style_of(child))
                        && run.iter().all(|item| match item {
                            Inline::Text(text) => text.chars().all(is_collapsible_space),
                            Inline::Image(_) => true,
                            _ => false,
                        })
                    {
                        let held = if run.iter().any(|item| matches!(item, Inline::Image(_))) {
                            std::mem::take(&mut run)
                        } else {
                            self.flush_block_run(index, &mut run, &mut output, &mut pending_break);
                            Vec::new()
                        };
                        if let Some((mut block, break_after)) = self.block(child) {
                            let mut keys = Map::from_iter([("float".into(), json!(side))]);
                            if let Some(clear) = float::clear(self.style_of(child)) {
                                keys.insert("clear".into(), json!(clear));
                            }
                            set_style(&mut block, keys);
                            pending_break.set(&mut block);
                            pending_break = break_after;
                            output.push(block);
                        }
                        run = held;
                        self.placed_floats.insert(child);
                        holds_float = true;
                        continue;
                    }

                    if self.is_line_control(child) {
                        if let Some(field) = self.line_control(child) {
                            run.push(Inline::Image(field));
                        }
                        continue;
                    }
                    if self.is_positioned_control(child) {
                        run.extend(self.positioned_control(child));
                        continue;
                    }
                    if self.control_kind(child).is_some() || self.elements[child].is_chart() {
                        self.flush_block_run(index, &mut run, &mut output, &mut pending_break);
                        if let Some((mut field, break_after)) = self.block(child) {
                            pending_break.set(&mut field);
                            pending_break = break_after;
                            output.push(field);
                        }
                    } else if self.elements[child].name == "br"
                        && block_flow
                        && let Some(side) = float::clear(self.style_of(child))
                    {
                        // The next line starts below the floats: the text is parted here. The
                        // break ends a line of its own where nothing is before it.
                        let before = output.len();
                        self.flush_block_run(index, &mut run, &mut output, &mut pending_break);
                        if output.len() == before {
                            output.push(node("text", Map::new(), vec![json!("\u{a0}")]));
                        }
                        let cleared = Map::from_iter([("clear".into(), json!(side))]);
                        output.push(node("view", with_style(cleared), Vec::new()));
                    } else if self.elements[child].name == "br" {
                        run.push(Inline::Break);
                    } else if self.elements[child].is_image() && display != "block" && !absolute {
                        if let Some(image) = self.inline_image(child) {
                            run.push(Inline::Image(image));
                        }
                    } else if !absolute && let Some(piece) = self.inline_box(child) {
                        run.push(Inline::Image(piece));
                    } else if absolute
                        && !run.is_empty()
                        && pending_break == Break::None
                        && let Some(anchor) = self.initial_absolute_position(child)
                    {
                        // Out of the flow, it does not part the line it is written in.
                        if let Some((block, _)) = self.block(child) {
                            self.place_on_first_page(child, block, anchor);
                        }
                    } else if absolute
                        || is_block(&display) && display != "inline-block"
                        // `position: fixed` makes a block of it, which can have columns.
                        || self.style_of(child).get("position") == Some("fixed")
                            && self.container(child) != Container::None
                        || self.has_block_child(child)
                    {
                        let label = self.standalone_label(&run);
                        let start = output.len();
                        self.flush_block_run(index, &mut run, &mut output, &mut pending_break);

                        if let Some((mut block, break_after)) = self.block(child) {
                            let style = self.style_of(child);
                            if is_in_flow(style) {
                                // Both sides of a sibling boundary constrain the same break.
                                if ((label && output.len() > start)
                                    || self.avoids_break(child, "break-before"))
                                    && let Some(previous) = output.iter_mut().rev().find(|v| {
                                        let p = &v["properties"];
                                        p["fixed"] != true && p["style"]["position"] != "absolute"
                                    })
                                    && matches!(
                                        previous["type"].as_str(),
                                        Some("view" | "text" | "image" | "svg")
                                    )
                                {
                                    set_property(previous, "keepWithNext", json!(true));
                                }
                                pending_break.set(&mut block);
                                pending_break = break_after;
                                if block_flow && let Some(clear) = float::clear(style) {
                                    set_style(
                                        &mut block,
                                        Map::from_iter([("clear".into(), json!(clear))]),
                                    );
                                }
                            }

                            if absolute && let Some(anchor) = self.initial_absolute_position(child)
                            {
                                self.place_on_first_page(child, block, anchor);
                                if pending_break != Break::None {
                                    // Chromium advances the flow past a forced break at the
                                    // source position, even when the box paints on page one.
                                    let mut empty = node("view", Map::new(), Vec::new());
                                    pending_break.set(&mut empty);
                                    output.push(empty);
                                    pending_break = Break::None;
                                }
                            } else {
                                output.push(block);
                            }
                        } else if pending_break != Break::None
                            && is_in_flow(self.style_of(child))
                            && display == "block"
                        {
                            // A zero-height in-flow block still consumes a forced break.
                            let mut empty = node("view", Map::new(), Vec::new());
                            pending_break.set(&mut empty);
                            output.push(empty);
                            pending_break = Break::None;
                        }
                    } else {
                        run.push(self.inline(child));
                    }
                }
            }
        }

        self.flush_block_run(index, &mut run, &mut output, &mut pending_break);
        // A clearfix (`::after { content: ''; clear: both }`) ends the box below its floats of
        // the side it clears, so the box holds them.
        if holds_float && let Some(side) = self.clears_floats[index] {
            output.push(node(
                "view",
                with_style(Map::from_iter([("clear".into(), json!(side))])),
                Vec::new(),
            ));
        }
        (output, pending_break)
    }

    fn flush_block_run(
        &mut self,
        parent: usize,
        run: &mut Vec<Inline>,
        output: &mut Vec<Value>,
        pending_break: &mut Break,
    ) {
        let first = output.len();
        self.flush(parent, run, output);
        let line = output[first..]
            .iter()
            .position(|block| block["properties"]["style"]["position"] != "absolute");
        if let Some(block) = output.get_mut(first + line.unwrap_or(0)) {
            std::mem::take(pending_break).set(block);
        }
    }

    fn is_running(&self, index: usize) -> bool {
        self.computed[index]
            .get("position")
            .is_some_and(|position| position.starts_with("running("))
    }

    /// First-page anchors with a definite top or bottom and horizontal insets through ordinary
    /// blocks. A positioned ancestor, transform or unresolved static position keeps its local
    /// layout.
    fn initial_absolute_position(&self, index: usize) -> Option<Anchor> {
        let style = self.style_of(index);
        let [area_width, area_height] = self.initial_page_area;
        // `None` for one that is not known here.
        let inset = |side: &str, whole: f32| match style.get(side) {
            None | Some("auto") => Some(None),
            Some(value) => match css::length(value, style.font_size, self.root_size)? {
                Length::Points(points) => Some(Some(points)),
                Length::Percent(percent) => Some(Some(whole * percent / 100.0)),
                Length::Auto => Some(None),
            },
        };
        let (top, bottom) = (inset("top", area_height)?, inset("bottom", area_height)?);
        let (css_left, right) = (inset("left", area_width)?, inset("right", area_width)?);
        if top.or(bottom).is_none()
            || [top, bottom].into_iter().flatten().any(|at| !(0.0..area_height).contains(&at))
        {
            return None;
        }

        // In columns the flow leaves it at a column's edge, not at its ancestors'.
        let place = self.place(index);
        if place.inside
            && css_left.or(right).is_none()
            && !matches!(place.position, Position::Leaves { first: true, .. })
        {
            return None;
        }
        let mut left = 0.0;
        let mut ancestor = self.elements[index].parent;
        while let Some(parent) = ancestor {
            let element = &self.elements[parent];
            if element.name.is_empty() {
                break;
            }
            let style = self.style_of(parent);
            if style.display() != "block"
                || style.get("position").is_some_and(|value| value != "static")
                || style.get("transform").is_some_and(|value| value != "none")
            {
                return None;
            }
            if css_left.or(right).is_none() && element.name != "html" {
                for property in ["margin-left", "padding-left", "border-left-width"] {
                    if let Some(value) = style.get(property) {
                        let Length::Points(points) =
                            css::length(value, style.font_size, self.root_size)?
                        else {
                            return None;
                        };
                        left += points;
                    }
                }
            }
            ancestor = element.parent;
        }

        // The native containing block is the sheet. A box that is measured from the right or
        // bottom of the page area, or is a share of it, gets a frame of its size to be in.
        let framed = bottom.or(right).is_some()
            || ["width", "height", "min-width", "min-height", "max-width", "max-height"]
                .iter()
                .any(|name| style.get(name).is_some_and(|value| value.contains('%')));
        let [page_top, .., page_left] = if framed { [0.0; 4] } else { self.initial_page_margins };
        let mut position = Map::new();
        if let Some(top) = top {
            position.insert("top".into(), json!(round(page_top + top)));
        }
        if let Some(bottom) = bottom {
            position.insert("bottom".into(), json!(round(bottom)));
        }
        if let Some(right) = right {
            position.insert("right".into(), json!(round(right)));
        }
        if css_left.is_some() || right.is_none() {
            left = css_left.unwrap_or(left);
            position.insert("left".into(), json!(round(page_left + left)));
        } else {
            left = 0.0;
        }
        // A box as wide as its content stops at the edge of the page area.
        let auto = |name: &str| style.get(name).is_none_or(|v| matches!(v, "auto" | "none"));
        let most = ((css_left.is_none() || right.is_none()) && auto("width") && auto("max-width"))
            .then(|| {
                let margins: f32 = ["margin-left", "margin-right"]
                    .iter()
                    .filter_map(|side| inset(side, area_width).flatten())
                    .sum();
                area_width - left - right.unwrap_or(0.0) - margins
            })
            .filter(|most| *most > 0.0);
        Some(Anchor { position, most, framed })
    }

    /// Puts a box on the first page at its `anchor`, out of its ancestors.
    fn place_on_first_page(
        &mut self,
        index: usize,
        mut value: Value,
        Anchor { mut position, most, framed }: Anchor,
    ) {
        // A control or an image has a width of its own.
        if let Some(most) = most.filter(|_| value["type"] == "text" || value["type"] == "view") {
            position.insert("maxWidth".into(), json!(round(most)));
        }
        set_style(&mut value, position);
        crate::paged::remove_page_names(&mut value);
        let between: Vec<usize> = std::iter::successors(self.elements[index].parent, |&parent| {
            self.elements[parent].parent
        })
        .take_while(|&parent| !matches!(self.elements[parent].name.as_str(), "" | "html"))
        .collect();
        self.keep_inherited(index, &between, &mut value);
        if framed {
            let [width, height] = self.initial_page_area;
            let [top, .., left] = self.initial_page_margins;
            let mut style = json!({
                "position": "absolute", "top": round(top), "left": round(left),
                "width": round(width), "height": round(height),
            });
            if let Some(child_style) =
                value.pointer_mut("/properties/style").and_then(Value::as_object_mut)
                && let Some(layer) = child_style.shift_remove("zIndex")
            {
                style["zIndex"] = layer;
            }
            value = node("view", Map::from_iter([("style".into(), style)]), vec![value]);
        }
        let after = usize::from(index > self.last_before_content);
        self.initial_positioned[after].push(value);
    }

    /// Gives a box that is taken out of the ancestors in `between`, nearest first, what they give
    /// it: text style, language and opacity. It inherits the rest from the parent of the last.
    fn keep_inherited(&self, index: usize, between: &[usize], value: &mut Value) {
        let style = self.style_of(index);
        let outer = between
            .last()
            .map_or(self.elements[index].parent, |&outermost| self.elements[outermost].parent);
        let mut native = Native { style: Map::new(), computed: style, root_size: self.root_size };
        text_style(style, outer.map(|index| &self.computed[index]), &mut native);
        let opacity: f32 = between.iter().map(|&index| opacity(&self.computed[index])).product();
        let lang = between
            .iter()
            .find_map(|&index| element_language(self.elements[index].attribute("lang")));
        if let Some(own) = value["properties"].get_mut("style").and_then(Value::as_object_mut) {
            if opacity < 1.0 {
                let own_opacity = own.get("opacity").and_then(Value::as_f64).unwrap_or(1.0);
                own.insert("opacity".into(), json!(own_opacity as f32 * opacity));
            }
            for (key, inherited) in native.style {
                own.entry(key).or_insert(inherited);
            }
        }
        if let Some(lang) = lang
            && matches!(value["type"].as_str(), Some("view" | "text"))
            && value["properties"].get("lang").is_none()
        {
            set_property(value, "lang", json!(lang));
        }
    }

    /// Reports the text clamps no native text took: those of inline spans, of boxes that hold
    /// other boxes, and of any other element, as one `ignored_css` warning each.
    pub fn report_unclamped(&mut self) {
        for (index, style) in self.computed.iter().enumerate() {
            if style.clamp
                && style.get(MAX_LINES).is_some()
                && style.display() != "none"
                && !self.clamped.contains(&index)
            {
                self.diagnostics.warn(
                    "ignored_css",
                    format!(
                        "the declaration {} has no effect here: a clamp counts the lines of a \
                         paragraph, heading or list item that holds only text, and is ignored",
                        style.get(CLAMP_SOURCE).unwrap_or_default()
                    ),
                    "Put the clamp on the block that holds the text.",
                );
            }
        }
    }

    fn running_marker(&mut self, index: usize) -> Option<Value> {
        let name = crate::paged::function(self.style_of(index).get("position")?, "running")?
            .trim()
            .to_owned();
        let mut block = self.running_block(index)?;
        // The same artwork may appear on many pages. Destinations belong to the document flow.
        remove_ids(&mut block);
        Some(node(
            "view",
            Map::from_iter([
                ("runningName".into(), json!(name)),
                ("role".into(), json!("artifact")),
            ]),
            vec![block],
        ))
    }

    /// A running element as it is placed in a page margin box.
    pub fn running_block(&mut self, index: usize) -> Option<Value> {
        let (mut block, _) = self.block(index)?;
        if let Some(properties) = block["properties"].as_object_mut() {
            properties.remove("__pageName");
        }

        if let Some(style) = block["properties"].get_mut("style").and_then(Value::as_object_mut) {
            for key in ["marginTop", "marginBottom", "position", "top", "bottom"] {
                style.remove(key);
            }
        }

        // The block will inherit from the page instead of its DOM parent. Write its full
        // text style, resolving inherited lengths against the font where they were specified.
        let mut computed = self.computed[index].clone();
        for (name, source) in [
            ("line-height", computed.line_height_source),
            ("letter-spacing", computed.letter_spacing_source),
        ] {
            let Some(value) = computed.get(name) else { continue };
            let font_size = self.computed[source].font_size;
            let points = match css::length(value, font_size, self.root_size) {
                Some(Length::Points(points)) => points,
                Some(Length::Percent(percent)) if name == "line-height" => {
                    font_size * percent / 100.0
                }
                _ => continue,
            };
            computed.values.insert(name.into(), format!("{points}pt"));
        }

        let mut native =
            Native { style: Map::new(), computed: &computed, root_size: self.root_size };
        text_style(&computed, None, &mut native);
        // Keep the original block's alignment override, if any, or use the margin box's.
        native.style.remove("textAlign");
        set_style(&mut block, native.style);

        Some(block)
    }

    /// These print-only controls participate in line layout in both form modes.
    fn control_kind(&self, index: usize) -> Option<&'static str> {
        let element = &self.elements[index];
        if !self.smart_pagination {
            if element.name == "input" {
                let kind = element.attribute("type").unwrap_or_default();
                if kind.eq_ignore_ascii_case("password") {
                    return Some("password");
                }
                for button in ["reset", "submit", "button", "color", "range", "file"] {
                    if kind.eq_ignore_ascii_case(button) {
                        return Some(button);
                    }
                }
            }
            // A button with rich content still needs its child boxes.
            if element.name == "button"
                && self.before[index].is_none()
                && self.after[index].is_none()
                && element.children.iter().all(|c| matches!(c, Child::Text(_)))
            {
                return Some("button");
            }
        }
        field_kind(element)
    }

    /// Whether an element is a control that sits in a line of text, as an inline box does: beside
    /// the text and the other controls, wrapping as the line does, as in Chromium.
    fn is_line_control(&self, index: usize) -> bool {
        self.control_kind(index).is_some()
            && is_in_flow(self.style_of(index))
            && matches!(self.style_of(index).display(), "inline" | "inline-block")
            && (!self.smart_pagination || self.style_of(index).get("visibility") != Some("hidden"))
            && self.forced_break(index, "break-before") == Break::None
            && self.forced_break(index, "break-after") == Break::None
    }

    /// The box of a control in a line of text (see [`Self::is_line_control`]).
    fn line_control(&mut self, index: usize) -> Option<Value> {
        let (mut field, _) = self.block(index)?;
        self.grid_item(index, &mut field);
        zero_auto_margins(&mut field);
        // An inline box keeps its width: one wider than the line passes it, and makes the page
        // shrink to fit, as Chromium prints it.
        let style = &field["properties"]["style"];
        if style.get("minWidth").is_none()
            && style.get("maxWidth").is_none()
            && let Some(width) = style.get("width").filter(|width| width.is_number())
        {
            let least = Map::from_iter([("minWidth".into(), width.clone())]);
            set_style(&mut field, least);
        }
        // It sits on the baseline as Chromium sets a control in a line.
        let align = match self.style_of(index).get("vertical-align") {
            None | Some("baseline")
                if !self.smart_pagination
                    && match self.control_kind(index) {
                        // The baseline of a multi-row widget already falls at
                        // the bottom. A one-line area still uses its box edge,
                        // not the baseline of the text inside it.
                        Some("multiline") => {
                            self.static_forms
                                || self.elements[index]
                                    .attribute("rows")
                                    .and_then(|n| n.trim().parse::<u32>().ok())
                                    == Some(1)
                        }
                        Some("listbox") => self.static_forms,
                        _ => false,
                    } =>
            {
                "flex-end"
            }
            None | Some("baseline") => "baseline",
            Some("top" | "text-top") => "flex-start",
            Some("middle") => "center",
            _ => "flex-end",
        };
        set_style(&mut field, Map::from_iter([("alignSelf".into(), json!(align))]));
        // Defer the parent strut until the inline run is known. Adjacent text
        // already contributes that ascent and descent to the line.
        if !self.smart_pagination
            && self.control_kind(index) == Some("multiline")
            && matches!(self.style_of(index).get("vertical-align"), None | Some("baseline"))
        {
            field["$textareaBaseline"] = json!(true);
        }
        if !self.smart_pagination
            && matches!(self.control_kind(index), Some("radio" | "checkbox" | "dropdown"))
            && matches!(self.style_of(index).get("vertical-align"), None | Some("baseline"))
        {
            field["$controlBaseline"] = json!(self.control_kind(index));
        }
        Some(field)
    }

    /// Whether an element is a control out of the flow, which does not part the line it is
    /// written in.
    fn is_positioned_control(&self, index: usize) -> bool {
        self.control_kind(index).is_some()
            && !is_in_flow(self.style_of(index))
            && self.style_of(index).display() != "none"
    }

    /// A control out of the flow (see [`Self::is_positioned_control`]); `None` for one that
    /// paints nothing, such as the control a page hides to draw its own in its place.
    fn positioned_control(&mut self, index: usize) -> Option<Inline> {
        let style = self.style_of(index);
        if is_unseen(style, self.root_size) {
            return None;
        }
        let set = |name: &str| style.get(name).is_some_and(|value| value != "auto");
        let across = set("left") || set("right");
        let down = set("top") || set("bottom");
        // A field to fill in is on one page; one that is printed may be on them all.
        let fixed = style.get("position") == Some("fixed") && self.static_forms;

        let (mut field, _) = self.block(index)?;
        if fixed {
            set_property(&mut field, "fixed", json!(true));
        } else if let Some(anchor) = self.initial_absolute_position(index) {
            self.place_on_first_page(index, field, anchor);
            return None;
        }
        // An item of a flex or grid container would be the box around it, and take its place.
        let item = self.elements[index].parent.is_some_and(|parent| {
            matches!(
                self.style_of(parent).display(),
                "flex" | "inline-flex" | "grid" | "inline-grid"
            )
        });
        if across || fixed || item {
            return Some(Inline::Positioned(field, down));
        }
        // Without a side it stays where the line has come to: in a box there that takes no room.
        let mut place = Map::from_iter([("left".into(), json!(0))]);
        if !down {
            place.insert("top".into(), json!(0));
        }
        set_style(&mut field, place);
        let style = json!({ "width": 0, "height": 0, "alignSelf": "flex-start" });
        Some(Inline::Image(node("view", Map::from_iter([("style".into(), style)]), vec![field])))
    }

    /// Whether an inline element is the box its positioned children are placed from, as a label
    /// that draws its own checkbox is. A span of text has no box, so it is laid out as one that
    /// sits in the line.
    fn places_children(&self, index: usize) -> bool {
        let style = self.style_of(index);
        style.display() == "inline"
            && style.get("position") == Some("relative")
            && self.elements[index].children.iter().any(|child| match child {
                Child::Element(child) => {
                    self.is_positioned_control(*child)
                        || (self.elements[index].name == "label"
                            && self.style_of(*child).get("position") == Some("absolute")
                            && self.style_of(*child).display() != "none")
                }
                Child::Text(_) => false,
            })
    }

    fn has_block_child(&self, index: usize) -> bool {
        self.elements[index].children.iter().any(|child| match child {
            Child::Element(child) => {
                let display = self.style_of(*child).display();

                (is_block(display) && display != "inline-block")
                    || (self.control_kind(*child).is_some()
                        && display != "none"
                        && !self.is_line_control(*child)
                        && !self.is_positioned_control(*child))
                    || (self.elements[*child].is_chart() && display != "none")
                    || self.has_block_child(*child)
            }
            Child::Text(_) => false,
        })
    }

    fn inline(&mut self, index: usize) -> Inline {
        grow_stack(|| {
            if let Some(&number) = self.notes.get(&index) {
                self.footnote(index, number)
            } else {
                self.inline_in(index)
            }
        })
    }

    fn footnote(&mut self, index: usize, number: usize) -> Inline {
        use crate::paged;
        let endnote = self.computed[index].get("float") == Some("endnote");
        let format = |styles: &[crate::css::Shared<Declared>], default: String| {
            styles
                .get(index)
                .and_then(|props| props.get("content"))
                .map_or(Some(default), |decl| paged::note_content(&decl.value, number))
        };
        let (calls, markers) = if endnote {
            (self.endnote_calls, self.endnote_markers)
        } else {
            (self.note_calls, self.note_markers)
        };
        let call = format(calls, format!("[{number}]"));
        let marker = format(markers, format!("[{number}] "));
        if call.is_none() || marker.is_none() {
            self.diagnostics.warn(
                "unsupported_generated_content",
                "unsupported footnote call or marker content".into(),
                "Use literal text and counter(footnote).",
            );
        }
        let call =
            call.filter(|call| !call.trim().is_empty()).unwrap_or_else(|| format!("[{number}]"));
        let marker = marker.unwrap_or_else(|| format!("[{number}] "));
        let computed = &self.computed[index];
        let parent = self.elements[index].parent.map(|parent| &self.computed[parent]);
        let mut native = Native { style: Map::new(), computed, root_size: self.root_size };
        text_style(computed, parent, &mut native);
        let style = native.style;
        self.in_note = true;
        let span = self.inline_in(index);
        self.in_note = false;
        let children = std::iter::once(json!(marker))
            .chain(self.inline_value(span, false, &mut true, index, &mut true))
            .collect();
        let mut props = with_style(style);
        props.insert("role".into(), json!("note"));
        self.placed_floats.insert(index);
        Inline::Footnote {
            call,
            body: node("text", props, children),
            block: computed.get("footnote-policy") == Some("block"),
            endnote,
        }
    }

    /// An inline-block with a box of its own (a size, padding, border, margin or background),
    /// laid out as a box that sits in the line like an inline image, so that its box is drawn.
    /// One without such a box is set as a span of its text.
    fn inline_box(&mut self, index: usize) -> Option<Value> {
        let computed = &self.computed[index];
        let places_children = self.places_children(index);
        if (computed.display() != "inline-block" && !places_children)
            || self.control_kind(index).is_some()
            || self.elements[index].is_image()
            || self.elements[index].is_chart()
        {
            return None;
        }
        let set = |name: &str| {
            computed.get(name).is_some_and(|value| {
                !matches!(value, "auto" | "none" | "0" | "0pt" | "0px" | "transparent" | "normal")
            })
        };
        // A negative top or bottom margin only pulls the box into the line, which a span of
        // its text is too.
        let set_margin = |value: &str| !matches!(value, "auto" | "0" | "0pt" | "0px");
        let sides = ["top", "right", "bottom", "left"];
        let boxed =
            ["width", "height", "min-width", "min-height", "background-color"].into_iter().any(set)
                || sides.iter().any(|side| {
                    set(&format!("padding-{side}"))
                        || set(&format!("border-{side}-style"))
                        || computed.get(&format!("margin-{side}")).is_some_and(|margin| {
                            set_margin(margin)
                                && (matches!(*side, "left" | "right") || !margin.starts_with('-'))
                        })
                })
                || self.container(index) != Container::None;
        if !boxed && !places_children {
            return None;
        }
        let align = match computed.get("vertical-align") {
            Some("top" | "text-top") => "flex-start",
            Some("middle") => "center",
            None | Some("baseline") => "baseline",
            _ => "flex-end",
        };
        let print_mono = !self.smart_pagination
            && computed.get("font-family") == Some("monospace")
            && computed.get("font-weight").is_none_or(|w| matches!(w, "400" | "normal"))
            && computed.get("font-style").is_none_or(|s| s == "normal");
        let (mut value, _) = self.block(index)?;
        if print_mono && value["type"] == "text" {
            value["properties"]["style"]["fontFamily"] = json!("DejaVu Sans Mono");
        }
        zero_auto_margins(&mut value);
        set_style(
            &mut value,
            Map::from_iter([
                ("alignSelf".into(), json!(align)),
                ("flex".into(), json!("0 0 auto")),
            ]),
        );
        Some(value)
    }

    fn inline_in(&mut self, index: usize) -> Inline {
        let computed = &self.computed[index];
        let parent = self.elements[index].parent.map(|parent| &self.computed[parent]);
        let mut native = Native { style: Map::new(), computed, root_size: self.root_size };

        text_style(computed, parent, &mut native);

        if let Some(edge @ ("top" | "bottom")) = computed.get("vertical-align") {
            native.set("verticalAlign", json!(edge));
        } else if let Some(shift) = baseline_shift(computed, parent, self.root_size) {
            native.set("baselineShift", json!(round(shift)));
        }

        if let Some(color) =
            computed.get("background-color").filter(|color| *color != "transparent")
        {
            native.set("backgroundColor", Value::String(color_of(color, computed)));
        }

        // A span of text has no box of its own to paint them on; an inline-block element is set
        // as one too.
        let element = if computed.display() == "inline-block" {
            "an inline-block element, which is set as a span of text,"
        } else {
            "an inline element"
        };

        for name in PAINT.into_iter().filter(|name| computed.get(name).is_some()) {
            self.diagnostics.warn(
                "ignored_css",
                format!("the property {name} has no effect on {element} and is ignored"),
                "Put it on a block, such as a div or a paragraph.",
            );
        }

        let mut style = native.style;

        if let Some((opacity, visibility)) = visibility_opacity(computed, parent) {
            style.insert("opacity".into(), json!(opacity));
            style.insert("visibility".into(), json!(visibility));
        }

        self.check_family(index);

        let mut children = Vec::new();

        for child in parts(self.elements, self.before, self.after, index) {
            match child {
                Part::Element(child) if self.is_running(child) => {}
                Part::Element(child)
                    if self.elements[child].is_image()
                        && self.style_of(child).display() != "none" =>
                {
                    if let Some(image) = self.inline_image(child) {
                        children.push(Inline::Image(image));
                    }
                }
                Part::Break => children.push(Inline::Break),
                Part::Hidden(text) => children.push(hidden_inline(index, text)),
                Part::Leader(pattern) => children.push(Inline::Leader(pattern)),
                Part::Target(id, text, style) => {
                    children.push(Inline::Target(id.to_owned(), text, style.map(str::to_owned)))
                }
                Part::Text(text) => {
                    children.push(Inline::Text(self.unhyphenated(index, text.to_owned())))
                }
                Part::Element(child) if self.elements[child].name == "br" => {
                    children.push(Inline::Break)
                }
                Part::Element(child)
                    if self.in_note
                        && (self.is_line_control(child) || self.is_positioned_control(child)) =>
                {
                    self.diagnostics.warn(
                        "unsupported_footnote",
                        format!(
                            "the <{}> in a footnote or an endnote is not drawn: a note holds only \
                             lines of text",
                            self.elements[child].name
                        ),
                        "Move the control into the body text.",
                    );
                    children.push(self.inline(child));
                }
                Part::Element(child) if self.is_line_control(child) => {
                    if let Some(field) = self.line_control(child) {
                        children.push(Inline::Image(field));
                    }
                }
                Part::Element(child) if self.is_positioned_control(child) => {
                    children.extend(self.positioned_control(child));
                }
                Part::Element(child) if self.style_of(child).display() != "none" => {
                    match self.inline_box(child) {
                        Some(piece) => children.push(Inline::Image(piece)),
                        None => children.push(self.inline(child)),
                    }
                }
                Part::Element(_) => {}
            }
        }

        if children.iter().any(contains_image) {
            let side = |side: &str| {
                let computed = &self.computed[index];
                [format!("margin-{side}"), format!("padding-{side}")]
                    .iter()
                    .filter_map(|name| {
                        match css::length(computed.get(name)?, computed.font_size, self.root_size)?
                        {
                            Length::Points(points) => Some(points),
                            _ => None,
                        }
                    })
                    .sum::<f32>()
            };
            let (left, right) = (side("left"), side("right"));
            if left != 0.0 {
                children.insert(0, Inline::Gap(left));
            }
            if right != 0.0 {
                children.push(Inline::Gap(right));
            }
        }

        let href = (self.elements[index].name == "a")
            .then(|| self.elements[index].attribute("href"))
            .flatten()
            .map(str::trim)
            .filter(|href| supported_href(href))
            .map(str::to_owned);
        let lang = element_language(self.elements[index].attribute("lang")).map(str::to_owned);
        Inline::Span { style, href, lang, children, source: index }
    }

    /// The text of an element with `hyphens: none`, which allows no break at a soft hyphen, as
    /// the browsers show it: without them.
    fn unhyphenated(&self, index: usize, text: String) -> String {
        if !self.computed[index].typography {
            return text;
        }

        match self.computed[index].get("hyphens") {
            Some(value) if value.eq_ignore_ascii_case("none") => text.replace('\u{ad}', ""),
            _ => text,
        }
    }

    fn transform(&self, index: usize, text: &str) -> String {
        transform(self.computed[index].get("text-transform"), text)
    }

    /// Turns a collected run into one text node, collapsing white space as CSS does.
    fn flush(&mut self, parent: usize, run: &mut Vec<Inline>, output: &mut Vec<Value>) {
        if run.is_empty() {
            return;
        }
        let mut positioned = Vec::new();
        take_positioned(run, &mut positioned);
        if !positioned.is_empty() {
            let (after, before): (Vec<_>, Vec<_>) =
                positioned.into_iter().partition(|(_, after)| *after);
            let start = output.len();
            self.flush(parent, run, output);
            output.extend(after.into_iter().map(|(control, _)| control));
            output.splice(start..start, before.into_iter().map(|(control, _)| control));
            return;
        }
        // The boxes of a line are laid out in a row, which has no line breaks: each line that
        // holds one is a row of its own.
        if run.iter().any(contains_image) && run.iter().any(contains_break) {
            for mut line in split_lines(std::mem::take(run)) {
                self.flush(parent, &mut line, output);
            }
            return;
        }
        // Whether this text opens its block, so that its first letter and line are the block's.
        let first = output.is_empty();
        // What is out of the flow, or floats, is not on the first line.
        let opens = !output.iter().any(|block| {
            let style = &block["properties"]["style"];
            style["position"] != "absolute" && style["float"].is_null()
        });

        if first && let Some((letter, _)) = self.pseudo.first_letter.get(&parent) {
            let mut native =
                Native { style: Map::new(), computed: letter, root_size: self.root_size };
            text_style(letter, Some(&self.computed[parent]), &mut native);
            if let Some(background) =
                letter.get("background-color").filter(|color| *color != "transparent")
            {
                native.set("backgroundColor", json!(background));
            }
            split_first_letter(run, &native.style, parent);
        }

        if run.iter().any(contains_image) {
            let items = std::mem::take(run);
            let mut pieces: Vec<Value> = Vec::new();
            let mut text: Vec<Inline> = Vec::new();

            // A space between text and a box in the line goes on the text as a no-break space,
            // so it is as wide as the font's, since each piece of text is trimmed at its ends; a
            // space between two boxes is kept as a margin on the first.
            let space = inline_space(&self.computed[parent], self.root_size);
            // Whether the space since the last box is already placed after it.
            let mut spaced = false;
            let mut last_box: Option<usize> = None;
            // A box whose space after it waits for the text after it.
            let mut waiting: Option<usize> = None;
            // The gap that opens an inline element, and the piece it goes before.
            let mut opening: Option<(usize, f32)> = None;

            let items = lift_boxes(items, false);
            let has_text = items.iter().any(has_line_text);
            // Uniform collapsed spaces belong between the boxes on each line.
            // A flex gap, unlike a trailing margin, disappears at a line break.
            let gaps = items.len() >= 3 && items.len() % 2 == 1 && items.iter().enumerate().all(|(i, item)| {
                if i % 2 == 0 {
                    matches!(item, Inline::Image(_))
                } else {
                    matches!(item, Inline::Text(text) if !text.is_empty() && text.chars().all(is_collapsible_space))
                }
            });
            for item in items {
                if gaps && matches!(item, Inline::Text(_)) {
                    continue;
                }
                match item {
                    Inline::Gap(points) => {
                        let ends_with_space = ends_with_space(&text);
                        let before = pieces.len();
                        self.flush(parent, &mut text, &mut pieces);
                        let flushed = pieces.len() > before;
                        if let Some(index) = waiting.take()
                            && !(flushed && space_at(&mut pieces[before], false))
                        {
                            add_margin(&mut pieces[index], "marginRight", space);
                        }
                        // The space before the gap is the line's, and one after it collapses
                        // into it.
                        if ends_with_space
                            && !spaced
                            && let Some(last) = pieces.last_mut()
                        {
                            if !(flushed && space_at(last, true)) {
                                add_margin(last, "marginRight", space);
                            }
                            spaced = true;
                            last_box = None;
                        } else if flushed {
                            spaced = false;
                            last_box = Some(pieces.len() - 1);
                        }
                        if let Some((index, points)) = opening
                            && let Some(piece) = pieces.get_mut(index)
                        {
                            add_margin(piece, "marginLeft", points);
                            opening = None;
                        }
                        match pieces.last_mut() {
                            Some(piece) => add_margin(piece, "marginRight", points),
                            None => {
                                let known = opening.map_or(0.0, |(_, known)| known);
                                opening = Some((0, known + points));
                            }
                        }
                    }
                    Inline::Image(mut image) => {
                        if image
                            .as_object_mut()
                            .and_then(|v| v.shift_remove("$textareaBaseline"))
                            .is_some()
                        {
                            if has_text {
                                set_style(
                                    &mut image,
                                    Map::from_iter([("alignSelf".into(), json!("baseline"))]),
                                );
                            } else {
                                reserve_strut(&mut image, &self.computed[parent]);
                            }
                        }
                        if let Some(kind) =
                            image.as_object_mut().and_then(|v| v.shift_remove("$controlBaseline"))
                            && !has_text
                        {
                            let parent_style = &self.computed[parent];
                            let line = line_height(parent_style);
                            let style = &image["properties"]["style"];
                            let points = |key: &str| {
                                style.get(key).and_then(Value::as_f64).unwrap_or_default() as f32
                            };
                            if kind == "dropdown" {
                                let missing = line
                                    - points("height")
                                    - points("marginTop")
                                    - points("marginBottom");
                                if missing > 0. && points("height") > 0. {
                                    add_margin(&mut image, "marginTop", missing);
                                }
                            } else {
                                // The checkbox bottom edge is on the baseline. The
                                // parent text descent and the bottom margin overlap.
                                let size = parent_style.font_size / 0.75;
                                let ascent = (size * 0.905).round();
                                let descent = (size * 0.212).round();
                                let above =
                                    ascent + ((line / 0.75 - ascent - descent) * 0.5).floor();
                                let missing = line - above * 0.75 - points("marginBottom");
                                if missing > 0. {
                                    add_margin(&mut image, "marginBottom", missing);
                                }
                            }
                        }
                        let ends_with_space = ends_with_space(&text);
                        let before = pieces.len();
                        self.flush(parent, &mut text, &mut pieces);
                        let flushed = pieces.len() > before;
                        if let Some(index) = waiting.take()
                            && !(flushed && space_at(&mut pieces[before], false))
                        {
                            add_margin(&mut pieces[index], "marginRight", space);
                        }
                        // White space that opens the line collapses away, as CSS removes
                        // it at the start of a line.
                        if ends_with_space
                            && !spaced
                            && !pieces.is_empty()
                            && !(flushed
                                && pieces.last_mut().is_some_and(|last| space_at(last, true)))
                        {
                            add_margin(&mut image, "marginLeft", space);
                        }
                        spaced = false;
                        pieces.push(image);
                        last_box = Some(pieces.len() - 1);
                    }
                    other => {
                        if text.is_empty()
                            && let Some(index) = last_box.take()
                            && starts_with_space(&other)
                        {
                            waiting = Some(index);
                            spaced = true;
                        }
                        spaced &= matches!(
                            &other,
                            Inline::Text(text) if text.chars().all(char::is_whitespace)
                        );
                        text.push(other);
                    }
                }
            }

            let before = pieces.len();
            self.flush(parent, &mut text, &mut pieces);
            // White space that ends the line collapses away too: a box last in it takes no
            // margin for it.
            if let Some(index) = waiting.take()
                && pieces.len() > before
                && !space_at(&mut pieces[before], false)
            {
                add_margin(&mut pieces[index], "marginRight", space);
            }

            if let Some((index, points)) = opening
                && let Some(piece) = pieces.get_mut(index)
            {
                add_margin(piece, "marginLeft", points);
            }

            if !pieces.is_empty() {
                // Images in a line: the pieces sit side by side on their baseline, as inline boxes.
                // When every box is a text, an image or a control, whose baselines the engine knows, the
                // line is aligned on them, as CSS lines up an inline formatting context. A box
                // with blocks inside sits on the bottom of the line, which its text then keeps to,
                // and so does a box set at the bottom (`vertical-align: bottom`), beside which
                // Chromium puts the text at the bottom of the line too.
                let on_baselines = pieces.iter().all(|piece| {
                    (matches!(piece["type"].as_str(), Some("text" | "image" | "svg" | "field"))
                        && piece["properties"]["style"]["alignSelf"] != "flex-end")
                        || takes_no_room(piece)
                });
                let mut style: Map<String, Value> = [
                    ("flexDirection".to_owned(), json!("row")),
                    ("flexWrap".to_owned(), json!("wrap")),
                    (
                        "alignItems".to_owned(),
                        json!(if on_baselines { "baseline" } else { "flex-end" }),
                    ),
                ]
                .into_iter()
                .collect();
                if gaps {
                    // Keep the source separator in the text layer even
                    // when the label fills its entire inline box.
                    let count = pieces.len();
                    for piece in pieces.iter_mut().take(count - 1) {
                        if piece["type"] == "text"
                            && piece["properties"]["style"].get("maxLines").is_none()
                            && piece["properties"]["style"]["width"].is_number()
                            && let Some(Value::String(text)) =
                                piece["children"].as_array_mut().and_then(|c| c.last_mut())
                        {
                            text.push(' ');
                        }
                    }
                    // Blink floors the inline box width to a layout unit
                    // and rounds the intervening text run outwards.
                    // These fractions accumulate on long, tight lines.
                    const UNIT: f32 = 0.75 / 64.;
                    for piece in &mut pieces {
                        let style = &mut piece["properties"]["style"];
                        if style["flex"] == "0 0 auto"
                            && style.get("maxLines").is_none()
                            && let Some(width) = style["width"].as_f64()
                            && width >= f64::from(UNIT)
                        {
                            let unit = f64::from(UNIT);
                            style["width"] = json!((width / unit).floor() * unit);
                        }
                    }
                    let gap = (space / UNIT).ceil() * UNIT;
                    style.insert("gap".to_owned(), json!(format!("0 {gap}")));
                    // Blink lets an inline run fit up to one layout unit
                    // past the line end. Give the wrapping row that room
                    // once, without reducing any intervening gap.
                    if !self.smart_pagination
                        && text_align(&self.computed[parent]) == "left"
                        && self.computed[parent].get("direction") != Some("rtl")
                    {
                        style.insert("marginRight".into(), json!(-UNIT));
                    }
                }
                match text_align(&self.computed[parent]) {
                    "center" => style.insert("justifyContent".into(), json!("center")),
                    "right" => style.insert("justifyContent".into(), json!("flex-end")),
                    _ => None,
                };
                for piece in &mut pieces {
                    align_in_line(piece, on_baselines);
                }
                self.indent_line(parent, opens, &mut pieces);
                // A synthetic row around a lone positioned inline must paint in the
                // same layer as its child. Never lift unrelated siblings with it.
                if let [piece] = pieces.as_slice()
                    && let Some(layer) = piece.pointer("/properties/style/zIndex")
                {
                    style.insert("zIndex".into(), layer.clone());
                }
                // On the bottom of the line, an inline-block's bottom margin hangs below the line
                // instead of lifting the text beside it: the deepest one is kept under the line.
                if !on_baselines && pieces.len() > 1 {
                    let mut hanging = 0.0_f64;
                    for piece in &mut pieces {
                        if piece["type"] == "image" {
                            continue;
                        }
                        let Some(style) = piece
                            .get_mut("properties")
                            .and_then(|properties| properties.get_mut("style"))
                            .and_then(Value::as_object_mut)
                        else {
                            continue;
                        };
                        let on_baseline = style.get("alignSelf").is_some_and(|a| a == "flex-end");
                        let below = style.get("marginBottom").and_then(Value::as_f64);
                        if let (true, Some(below)) = (on_baseline, below.filter(|m| *m > 0.0)) {
                            style.remove("marginBottom");
                            hanging = hanging.max(below);
                        }
                    }
                    if hanging > 0.0 {
                        style.insert("paddingBottom".to_owned(), json!(round(hanging as f32)));
                    }
                }

                if !self.smart_pagination
                    && self.computed[parent].get("font-family") == Some("monospace")
                    && pieces.iter().any(|piece| {
                        piece["properties"]["style"]["fontFamily"] == "DejaVu Sans Mono"
                    })
                {
                    // The PDF backend receives hundredths of a CSS pixel.
                    let size = (self.computed[parent].font_size / 0.75 * 100.).floor() * 0.0075;
                    if size > 0. {
                        style.insert("fontSize".into(), json!(size));
                    }
                    style.insert("fontFamily".into(), json!("DejaVu Sans Mono"));
                }
                let mut properties = with_style(style);
                // A text too long for the room beside a box starts there all the same.
                if pieces.iter().skip(1).any(|piece| piece["type"] == "text")
                    && self.computed[parent].get("direction") != Some("rtl")
                {
                    properties.insert("continueText".into(), json!(true));
                }
                output.push(node("view", properties, pieces));
            }

            return;
        }

        let preserve = matches!(
            self.computed[parent].get("white-space"),
            Some("pre" | "pre-wrap" | "break-spaces")
        );
        let mut children = Vec::new();
        let mut last_space = true;
        let items = std::mem::take(run);
        let mut word_start = true;

        for item in items {
            if let Some(value) =
                self.inline_value(item, preserve, &mut last_space, parent, &mut word_start)
            {
                children.push(value);
            }
        }

        trim_end(&mut children);

        let has_text = children.iter().any(has_visible_text);

        if has_text {
            let flat = flatten(&children);

            if flat.contains(PAGE) || flat.contains(PAGES) {
                // Text that names the page is filled in on each page.
                let template = flat.replace(PAGE, "{pageNumber}").replace(PAGES, "{totalPages}");
                let mut properties = Map::new();

                properties.insert("pageNumberText".into(), Value::String(template));
                output.push(node("text", properties, Vec::new()));
            } else {
                let mut properties = Map::new();
                // The engine knows where the first line ends: it is given the line's style.
                if first && let Some((line, _)) = self.pseudo.first_line.get(&parent) {
                    let mut native =
                        Native { style: Map::new(), computed: line, root_size: self.root_size };
                    text_style(line, Some(&self.computed[parent]), &mut native);
                    if !native.style.is_empty() {
                        properties.insert("firstLine".into(), Value::Object(native.style));
                    }
                }
                output.push(node("text", properties, children));
            }
            if !opens && let Some(text) = output.last_mut() {
                self.indent_line(parent, false, std::slice::from_mut(text));
            }
        }
    }

    /// Indents the pieces of a line as `text-indent` asks: the block's first line (`opens`)
    /// moves in, by its first piece, and nothing else does. A text takes the indent of its block
    /// by itself, and a box takes it as a margin.
    fn indent_line(&self, parent: usize, opens: bool, pieces: &mut [Value]) {
        let style = &self.computed[parent];
        let indent = style
            .get("text-indent")
            .and_then(|value| css::length(value, style.font_size, self.root_size));
        let indented = match indent {
            Some(Length::Points(points)) => points != 0.0,
            Some(Length::Percent(percent)) => percent != 0.0,
            _ => false,
        };
        if !indented {
            return;
        }
        for (index, piece) in pieces.iter_mut().enumerate() {
            let text = piece["type"] == "text";
            match indent {
                _ if text && (index > 0 || !opens) => {
                    set_style(piece, Map::from_iter([("textIndent".into(), json!(0))]));
                }
                Some(Length::Points(points)) if !text && index == 0 && opens => {
                    add_margin(piece, "marginLeft", points);
                }
                Some(Length::Percent(percent))
                    if !text
                        && index == 0
                        && opens
                        && piece["properties"]["style"]["marginLeft"].is_null() =>
                {
                    let margin =
                        Map::from_iter([("marginLeft".into(), json!(format!("{percent}%")))]);
                    set_style(piece, margin);
                }
                _ => {}
            }
        }
    }

    fn inline_value(
        &mut self,
        item: Inline,
        preserve: bool,
        last_space: &mut bool,
        source: usize,
        word_start: &mut bool,
    ) -> Option<Value> {
        grow_stack(|| self.inline_value_in(item, preserve, last_space, source, word_start))
    }

    fn inline_value_in(
        &mut self,
        item: Inline,
        preserve: bool,
        last_space: &mut bool,
        source: usize,
        word_start: &mut bool,
    ) -> Option<Value> {
        match item {
            Inline::Image(image) => Some(image),
            Inline::Footnote { call, body, block, endnote } => {
                *last_space = false;
                Some(node(
                    "text",
                    Map::from_iter([
                        ("footnoteCall".into(), json!(call)),
                        ("footnoteBlock".into(), json!(block)),
                        ("endnoteReference".into(), json!(endnote)),
                    ]),
                    vec![body],
                ))
            }
            Inline::Leader(pattern) => {
                *last_space = false;
                Some(node(
                    "text",
                    Map::from_iter([("leader".into(), json!(pattern.to_string()))]),
                    Vec::new(),
                ))
            }
            Inline::Target(id, text, style) => {
                *last_space = false;
                let mut properties = Map::from_iter([(
                    if text { "textTarget" } else { "pageTarget" }.into(),
                    json!(id),
                )]);
                if let Some(style) = style {
                    properties.insert("targetStyle".into(), json!(style));
                }
                Some(node("text", properties, Vec::new()))
            }
            Inline::Gap(_) | Inline::Positioned(..) => None,
            Inline::Break => {
                *last_space = true;
                *word_start = true;

                Some(json!("\n"))
            }
            Inline::Text(text) => {
                let text =
                    transform_in(self.computed[source].get("text-transform"), &text, word_start);
                let text = if self.computed[source].get("white-space") == Some("pre-line") {
                    let mut result = String::new();
                    for (n, part) in text.split('\n').enumerate() {
                        if n != 0 {
                            if result.ends_with(' ') {
                                result.pop();
                            }
                            result.push('\n');
                            *last_space = true;
                        }
                        result.push_str(&collapse(part, last_space));
                    }
                    result
                } else if preserve {
                    text
                } else {
                    collapse(&text, last_space)
                };

                (!text.is_empty()).then_some(Value::String(text))
            }
            Inline::Span { style, href, lang, children: items, source } => {
                let children: Vec<Value> = items
                    .into_iter()
                    .filter_map(|item| {
                        self.inline_value(item, preserve, last_space, source, word_start)
                    })
                    .collect();

                if children.is_empty() {
                    return None;
                }

                let mut properties = with_style(style);
                if let Some(href) = href {
                    properties.insert("href".into(), Value::String(href));
                }
                if let Some(lang) = lang {
                    properties.insert("lang".into(), Value::String(lang));
                }

                let mut span = node("text", properties, children);

                self.mark(source, &mut span);
                Some(span)
            }
        }
    }

    /// Whether the renderer can draw the image `source` names, whose text in the native document
    /// is `data`. Always so unless it was asked to say.
    fn image_is_readable(&mut self, source: &'a str, data: &str) -> bool {
        let Some(readable) = self.readable else { return true };

        *self.checked_images.entry(source).or_insert_with(|| readable(data))
    }

    /// Reports that the image of element `index` is treated as missing.
    fn warn_unreadable(&mut self, index: usize, source: &str) {
        self.diagnostics.location(
            "html",
            self.elements[index].line,
            &crate::dom::path(self.elements, index),
        );
        self.diagnostics.warn(
            "missing_resource",
            format!("the image {} cannot be read and is treated as missing", shorten(source)),
            "Send a whole PNG, JPEG, GIF or WebP file.",
        );
        self.diagnostics.location("", 0, "");
    }

    fn image(&mut self, index: usize) -> Option<Value> {
        let element: &'a Element = &self.elements[index];
        // An SVG with text is a native svg node, which sets the text; any other is a raster.
        let native = matches!(element.svg, Some(Ok(Svg::Native(_))));
        let svg = if let Some(svg) = &element.svg {
            let rendered = match svg {
                Ok(Svg::Raster(markup)) => self.svg_rasters.place(markup),
                Ok(Svg::Native(markup)) => self.svg_rasters.native(markup),
                Err(reason) => Err(*reason),
            };
            match rendered {
                Ok(image) => Some(image),
                Err(message) => {
                    self.diagnostics.error(
                        "unsupported_svg",
                        message.to_owned(),
                        "Convert the artwork to paths or attach a PNG.",
                    );
                    return None;
                }
            }
        } else {
            None
        };
        let source = element.attribute("src").unwrap_or_default();
        // The image data is copied into the tree once: a rasterised SVG is moved in.
        let (png, svg_size) = match svg {
            Some((png, width, height)) => (Some(png), Some((width, height))),
            None => (None, None),
        };
        let data = if png.is_some() {
            png
        } else if let Some((_, data)) = source.split_once(";base64,") {
            Some(data.to_owned())
        } else {
            self.images
                .get(source)
                .filter(|data| charge_image(data.len()))
                .map(|data| (*data).to_owned())
                .or_else(|| self.image_references.get(source).cloned())
        };
        if data.as_deref() == Some("") {
            return None;
        }
        let unreadable = svg_size.is_none()
            && data.as_deref().is_some_and(|data| !self.image_is_readable(source, data));
        let data = data.filter(|_| !unreadable);

        let computed = &self.computed[index];
        let parent = element.parent.map(|parent| &self.computed[parent]);
        let mut style = box_style(computed, self.root_size, parent);

        // SVG attributes use SVG lengths. HTML image dimensions were already
        // applied as presentational hints in the cascade.
        if element.name != "img" {
            for key in ["width", "height"] {
                if !style.contains_key(key)
                    && let Some(points) = image_attribute_length(element, key)
                {
                    style.insert(key.into(), json!(round(points)));
                }
            }
        }

        if let Some((width, height)) = svg_size {
            // Intrinsic dimensions are not both definite CSS constraints: doing so
            // stretches the artwork when one author size or a min/max size changes.
            style.entry("aspectRatio").or_insert(json!(width / height));
            let specified = |key: &str| style.get(key).is_some_and(|v| v != "auto");
            if !specified("width") && !specified("height") {
                let markup = match &element.svg {
                    Some(Ok(Svg::Raster(markup) | Svg::Native(markup))) => markup.as_str(),
                    _ => "",
                };
                let relative =
                    crate::svg::viewport(markup).is_some_and(|viewport| viewport.relative);
                style.insert(
                    "width".into(),
                    if relative { json!("100%") } else { json!(round(width)) },
                );
            }
            if let Some(Ok(Svg::Raster(markup) | Svg::Native(markup))) = &element.svg
                && let Some(viewport) = crate::svg::viewport(markup)
                && let Some(fit) = viewport.fit
            {
                style.entry("objectFit").or_insert(json!(fit));
                style.entry("objectPosition").or_insert(json!(viewport.position));
            }
        }

        style.remove("boxSizing");

        let mut properties = with_style(style);

        let Some(data) = data else {
            self.diagnostics.location(
                "html",
                element.line,
                &crate::dom::path(self.elements, index),
            );
            let message = format!("the image {} is not attached", shorten(source));
            let fix = "Attach it under images with the same name, or use a data: URL.";
            if self.missing == "error" {
                self.diagnostics.error("missing_resource", message, fix);
                self.diagnostics.location("", 0, "");
                return None;
            }
            if unreadable {
                self.warn_unreadable(index, source);
            } else {
                self.diagnostics.warn("missing_resource", message, fix);
            }
            self.diagnostics.location("", 0, "");
            if self.missing == "omit" {
                return None;
            }
            // A missing src and an empty src have distinct fallback boxes.
            // An explicit empty alternative suppresses both title and icon.
            let alt = element.attribute("alt");
            let label = alt.or_else(|| element.attribute("title")).unwrap_or_default();
            let absent = element.attribute("src").is_none();
            let mut style = properties
                .remove("style")
                .and_then(|v| match v {
                    Value::Object(map) => Some(map),
                    _ => None,
                })
                .unwrap_or_default();
            let sized = |key: &str| style.get(key).is_some_and(|v| v != "auto");
            let replaced = sized("width") && sized("height") && alt.is_none_or(str::is_empty);
            if !replaced && !(absent && label.is_empty()) {
                style.remove("height");
                style.remove("width");
            }
            let icon =
                !label.is_empty() || (alt.is_none() && (!source.trim().is_empty() || replaced));
            if !icon {
                // A zero-sized inline replacement still establishes a line box.
                if computed.display() == "inline" {
                    style.entry("minHeight").or_insert(json!(round(line_height(computed))));
                }
                style.entry("width").or_insert(json!(0));
                style.entry("height").or_insert(json!(0));
                return Some(node("view", with_style(style), vec![]));
            }
            // A 16 CSS pixel placeholder drawn as vectors, independent of font coverage.
            const SYMBOL: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect x='1' y='1' width='13' height='13' fill='white' stroke='#999'/><path d='M2 12L6 6L9 10L11 8L13 12Z' fill='#69985c'/><circle cx='10' cy='5' r='2' fill='#82afdc'/></svg>";
            let mut children = vec![node(
                "svg",
                Map::from_iter([
                    ("src".into(), json!(SYMBOL)),
                    ("role".into(), json!("artifact")),
                    ("style".into(), json!({"width":12,"height":12,"flex":"0 0 auto"})),
                ]),
                vec![],
            )];
            if !label.is_empty() {
                children.push(node("text", Map::new(), vec![json!(label)]));
            }
            style.insert("flexDirection".into(), json!("row"));
            style.insert("alignItems".into(), json!("flex-start"));
            return Some(node("view", with_style(style), children));
        };
        properties.insert("src".into(), Value::String(data));
        if svg_size.is_none() && !self.is_stretched_in_column(index) {
            // Without a width or a height it is as large as the file, a CSS pixel each.
            properties.insert("pixelSize".into(), json!(true));
        }
        let anchor = std::iter::successors(element.parent, |&parent| self.elements[parent].parent)
            .map(|parent| &self.elements[parent])
            .find(|parent| parent.name == "a");
        if let Some(href) =
            anchor.and_then(|anchor| anchor.attribute("href")).filter(|href| supported_href(href))
        {
            properties.insert("href".into(), json!(href));
        }

        let alt = if svg_size.is_some() && element.name != "img" {
            if element.attribute("aria-hidden") == Some("true") {
                Some("")
            } else {
                element.attribute("aria-label").or_else(|| element.attribute("title"))
            }
        } else {
            element.attribute("alt")
        };
        match alt {
            Some("") => {
                properties.insert("role".into(), json!("artifact"));
            }
            Some(alt) => {
                properties.insert("alt".into(), json!(alt));
            }
            None => {}
        }

        Some(node(if native { "svg" } else { "image" }, properties, Vec::new()))
    }

    /// Whether an element is an item its column flex container stretches to its own width.
    fn is_stretched_in_column(&self, index: usize) -> bool {
        let Some(parent) = self.elements[index].parent.map(|parent| self.style_of(parent)) else {
            return false;
        };
        let style = self.style_of(index);
        let stretches = |value: Option<&str>| matches!(value, None | Some("normal" | "stretch"));
        matches!(parent.display(), "flex" | "inline-flex")
            && parent.get("flex-direction").is_some_and(|value| value.starts_with("column"))
            && is_in_flow(style)
            && match style.get("align-self") {
                None | Some("auto") => stretches(parent.get("align-items")),
                own => stretches(own),
            }
            && ["margin-left", "margin-right"].iter().all(|side| style.get(side) != Some("auto"))
    }

    fn inline_image(&mut self, index: usize) -> Option<Value> {
        let style = self.style_of(index);
        let baseline =
            matches!(style.get("vertical-align"), None | Some("baseline")) && is_in_flow(style);
        let align = match style.get("vertical-align") {
            _ if baseline => None,
            Some("top" | "text-top") => Some("flex-start"),
            Some("middle") => Some("center"),
            _ => Some("flex-end"),
        };
        let mut image = self.image(index)?;
        // A native svg node keeps to the bottom of its line.
        if baseline && image["type"] == "image" {
            set_property(&mut image, "inlineBaseline", json!(true));
        }
        if let Some(align) = align {
            set_style(&mut image, Map::from_iter([("alignSelf".into(), json!(align))]));
        }
        let style = self.style_of(index);
        if matches!(style.display(), "inline" | "inline-block") && is_in_flow(style) {
            zero_auto_margins(&mut image);
        }
        self.mark(index, &mut image);
        Some(image)
    }

    /// Whether a box between an element and the columns it is in may be as wide as its content.
    fn in_fitted_box(&self, index: usize) -> bool {
        std::iter::successors(self.elements[index].parent, |&index| self.elements[index].parent)
            .take_while(|&index| self.place(index).container != Container::Columns)
            .any(|index| {
                let style = &self.computed[index];

                !matches!(
                    self.style_of(index).display(),
                    "block" | "flow-root" | "list-item" | "inline" | "contents" | "flex"
                ) || style.get("float").is_some_and(|side| side != "none")
                    || !is_in_flow(style)
                    || !self.in_block_flow(index)
            })
    }

    /// Whether an element is the legend its fieldset draws on its border, as Chromium does: the
    /// first child element, a `legend` in flow, of a fieldset laid out as a block of a set
    /// height or none.
    fn is_drawn_legend(&self, index: usize) -> bool {
        let element = &self.elements[index];
        let Some(parent) = element.parent else { return false };
        let style = self.style_of(index);
        let fieldset = self.style_of(parent);
        element.name == "legend"
            && self.elements[parent].name == "fieldset"
            && self.elements[parent].children.iter().find_map(|child| match child {
                Child::Element(id) => Some(*id),
                Child::Text(_) => None,
            }) == Some(index)
            && is_in_flow(style)
            && style.get("float").is_none_or(|side| side == "none")
            && style.display() != "none"
            && fieldset.display() == "block"
            && self.container(parent) == Container::None
            && ["height", "min-height"]
                .into_iter()
                .all(|side| fieldset.get(side).is_none_or(|value| value == "auto"))
    }

    fn radio_group_label(&self, index: usize) -> Option<String> {
        let mut ancestor = self.elements[index].parent;
        while let Some(index) = ancestor {
            let element = &self.elements[index];
            if element.name == "fieldset" {
                let label =
                    element.attribute("aria-label").filter(|label| !label.trim().is_empty());
                let text = label.map(str::to_owned).or_else(|| {
                    let legend = element.children.iter().find_map(|child| match child {
                        Child::Element(id) if self.elements[*id].name == "legend" => Some(*id),
                        _ => None,
                    })?;
                    Some(element_text(self.elements, legend))
                })?;
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                return (!text.is_empty()).then_some(text);
            }
            ancestor = element.parent;
        }
        None
    }

    /// The `option` elements of a `select`, in order, also those in its groups.
    fn options(&self, index: usize) -> Vec<usize> {
        let mut options = Vec::new();
        let mut children: Vec<_> = self.elements[index].children.iter().rev().collect();
        while let Some(child) = children.pop() {
            let Child::Element(at) = child else { continue };
            match self.elements[*at].name.as_str() {
                "optgroup" => children.extend(self.elements[*at].children.iter().rev()),
                "option" => options.push(*at),
                _ => {}
            }
        }
        options
    }

    // Only descendants of a disabled fieldset's first legend are exempt.
    // A nested fieldset cannot cancel an outer fieldset's restriction.
    fn disabled_control(&self, mut index: usize) -> bool {
        if self.elements[index].attribute("disabled").is_some() {
            return true;
        }
        while let Some(parent) = self.elements[index].parent {
            let fieldset = &self.elements[parent];
            if fieldset.name == "fieldset" && fieldset.attribute("disabled").is_some() {
                let exempt = self.elements[index].name == "legend"
                    && fieldset.children.iter().find_map(|child| match child {
                        Child::Element(i) if self.elements[*i].name == "legend" => Some(*i),
                        _ => None,
                    }) == Some(index);
                if !exempt {
                    return true;
                }
            }
            index = parent;
        }
        false
    }

    /// Translate a printed HTML control into an interactive PDF field.
    fn form_field(&self, index: usize, kind: &str) -> Value {
        let element = &self.elements[index];
        let attr = |name| element.attribute(name);
        // A control without a name prints all the same, as Chromium does: its id names the
        // field, or else a name no other control takes.
        let generated = format!("field-{}", index + 1);
        let name = attr("name")
            .or_else(|| attr("id"))
            .filter(|name| !name.is_empty())
            .unwrap_or(&generated);
        let explicit_label = attr("aria-label").filter(|label| !label.trim().is_empty());
        let linked_label = attr("id")
            .and_then(|id| self.labels.get(id).map(String::as_str))
            .filter(|label| !label.is_empty());
        let group_label = (kind == "radio").then(|| self.radio_group_label(index)).flatten();
        let label = if kind == "radio" {
            group_label.as_deref().or(explicit_label).unwrap_or(name)
        } else {
            explicit_label.or(linked_label).unwrap_or(name)
        };
        let computed = &self.computed[index];
        let mut style = box_style(computed, self.root_size, None);
        // A pure translation preserves an axis-aligned widget. Resolve it
        // as a relative offset so both the appearance and hit box move.
        if (!self.static_forms || !self.smart_pagination)
            && !["left", "right", "top", "bottom", "position"]
                .iter()
                .any(|key| style.contains_key(*key))
            && let Some(value) = computed.get("transform")
            && let Some((x, y)) = translation(value, computed.font_size, self.root_size)
        {
            style.shift_remove("transform");
            style.shift_remove("transformOrigin");
            style.insert("left".into(), json!(round(x)));
            style.insert("top".into(), json!(round(y)));
        }
        if !self.smart_pagination && matches!(kind, "checkbox" | "radio") {
            // Native checkboxes and radio buttons ignore padding.
            style.retain(|key, _| !key.starts_with("padding"));
        }
        // Chromium's sizes, in CSS pixels, for its default control fonts (Arial's and DejaVu Sans
        // Mono's metrics at 13.33 px, whose average glyph is 8 px wide): a text input is `size`
        // glyphs wide, a text area `cols` glyphs by `rows` lines.
        let count = |name: &str, default: u32| {
            element
                .attribute(name)
                .and_then(|value| value.trim().parse::<u32>().ok())
                .filter(|count| *count > 0)
                .unwrap_or(default)
                .min(1000)
        };
        let pixels = |pixels: u32| f64::from(pixels) * 0.75;
        let control = attr("type").unwrap_or("text").trim().to_ascii_lowercase();
        // A collapsed select can display a selected hidden option. An expanded
        // list paints only visible rows, including those inside optgroups.
        let visible = |at: usize| {
            if self.smart_pagination || kind != "listbox" {
                return true;
            }
            let style = self.style_of(at);
            style.display() != "none"
                && style.get("visibility") != Some("hidden")
                && self.elements[at].parent.is_none_or(|i| self.style_of(i).display() != "none")
        };
        let widest = || {
            let rows = self
                .options(index)
                .iter()
                .filter(|&&option| visible(option))
                .map(|option| {
                    let el = &self.elements[*option];
                    let text = element_text(self.elements, *option);
                    let label = el.attribute("label").filter(|v| !v.is_empty()).unwrap_or(&text);
                    let width = arial_width(label, 13.333);
                    if kind == "listbox"
                        && !self.smart_pagination
                        && el.parent.is_some_and(|p| self.elements[p].name == "optgroup")
                    {
                        width + 18.
                    } else {
                        width
                    }
                })
                .fold(0.0_f32, f32::max);
            if self.smart_pagination || kind != "listbox" {
                return rows;
            }
            // A visible group heading occupies a row even without options.
            // Measure it once in bold, independently of its children.
            element
                .children
                .iter()
                .filter_map(|child| {
                    let Child::Element(i) = child else { return None };
                    let group = &self.elements[*i];
                    if group.name != "optgroup" || !visible(*i) {
                        return None;
                    }
                    Some(label_width(group.attribute("label")?, 13.333, &BOLD_WIDTHS))
                })
                .fold(rows, f32::max)
        };
        let caption = match kind {
            // A file picker always starts empty. Never use a supplied path.
            "file" => Some(if attr("multiple").is_some() {
                "Choose Files   No file chosen".to_owned()
            } else {
                "Choose File   No file chosen".to_owned()
            }),
            "reset" => Some(attr("value").unwrap_or("Reset").to_owned()),
            "submit" => Some(attr("value").unwrap_or("Submit").to_owned()),
            "button" if element.name == "input" => Some(attr("value").unwrap_or("").to_owned()),
            "button" => Some(
                element_text(self.elements, index).split_whitespace().collect::<Vec<_>>().join(" "),
            ),
            _ => None,
        };
        let caption = caption.map(|value| self.transform(index, &value));
        // A textarea reserves two character cells in addition to cols. CSS
        // dimensions are content-box unless the author requests border-box.
        let area = kind == "multiline" && !self.smart_pagination;
        let font = f64::from(computed.font_size).clamp(4., 42.);
        let normal = ((font / 0.75 * 0.93).round() + (font / 0.75 * 0.236).round()) * 0.75;
        let leading = if computed.get("line-height").is_none_or(|v| v == "normal") {
            normal
        } else {
            f64::from(line_height(computed))
        }
        .clamp(4., 100.);
        let wrap_area = attr("wrap").is_none_or(|v| !v.eq_ignore_ascii_case("off"))
            && !matches!(computed.get("white-space"), Some("nowrap" | "pre"));
        let inset = |key: &str, edge: &str| {
            let border = match computed.get(&format!("border-{edge}-style")) {
                None => 0.75,
                Some("none" | "hidden") => 0.,
                Some(_) => f64::from(border_width(
                    computed.get(&format!("border-{edge}-width")).unwrap_or("medium"),
                    computed,
                    self.root_size,
                )),
            };
            style.get(key).and_then(Value::as_f64).unwrap_or(1.5) + border
        };
        let (left, right, top, bottom) = (
            inset("paddingLeft", "left"),
            inset("paddingRight", "right"),
            inset("paddingTop", "top"),
            inset("paddingBottom", "bottom"),
        );
        let mono = computed.get("font-family").is_some_and(|f| {
            matches!(
                family_list(f).to_ascii_lowercase().split(',').next(),
                Some("monospace" | "courier" | "courier new")
            )
        });
        if area {
            if style.get("boxSizing").is_some_and(|v| v == "content-box") {
                for (key, padding) in [("width", left + right), ("height", top + bottom)] {
                    if let Some(n) = style.get(key).and_then(Value::as_f64) {
                        style.insert(key.into(), json!(n + padding));
                    }
                }
                style.remove("boxSizing");
            }
            style.insert("lineHeight".into(), json!(format!("{leading}pt")));
            style.entry("paddingRight").or_insert(json!(right - 0.75));

            if !wrap_area {
                style.insert("whiteSpace".into(), json!("nowrap"));
                style.insert("overflowWrap".into(), json!("normal"));
            }
        }
        let (width, height) = match kind {
            "file" => (pixels(253), pixels(21)),
            "password" => (pixels(8 * count("size", 20) + 25), pixels(21)),
            "reset" | "submit" | "button" => {
                let text = caption.as_deref().unwrap_or_default();
                let width = text
                    .lines()
                    .map(|line| arial_width(line, computed.font_size))
                    .fold(0.0_f32, f32::max);
                (
                    f64::from(width + 12.),
                    pixels(21) + 11.25 * text.lines().count().saturating_sub(1) as f64,
                )
            }
            "checkbox" | "radio" => (pixels(13), pixels(13)),
            "color" => (pixels(50), pixels(27)),
            "range" => (pixels(129), pixels(16)),
            // A text area has room for its scroll bar, 15 px.
            "multiline" if area => (
                f64::from(count("cols", 20) + 2) * (font * 0.602 / 0.75).round() * 0.75
                    + left
                    + right,
                leading * f64::from(count("rows", 2)) + top + bottom,
            ),
            "multiline" => (pixels(8 * count("cols", 20) + 22), pixels(15 * count("rows", 2) + 6)),
            // Print omits the screen scrollbar. Only the horizontal option
            // padding (4px) and two 1px borders surround the widest label.
            "listbox" => (
                f64::from(
                    ((widest() + if self.smart_pagination { 21. } else { 6. }) * 0.75 * 100.0)
                        .round()
                        / 100.0,
                ),
                pixels(17 * count("size", 4) + 2),
            ),
            "text"
                if matches!(
                    control.as_str(),
                    "text" | "email" | "password" | "search" | "tel" | "url"
                ) =>
            {
                // Chromium's intrinsic width includes 25 CSS pixels of
                // fixed space, shared with password controls.
                let fixed = if self.smart_pagination { 24 } else { 25 };
                (pixels(8 * count("size", 20) + fixed), pixels(21))
            }
            "text" if !self.smart_pagination && control == "number" => (pixels(185), pixels(21)),
            "text"
                if !self.smart_pagination
                    && matches!(
                        control.as_str(),
                        "date" | "month" | "week" | "time" | "datetime-local"
                    ) =>
            {
                // Browser defaults at 13.33px. The picker grows by one
                // segment for seconds and again for fractional seconds.
                let base = match control.as_str() {
                    "date" => 94.,
                    "week" => 110.5,
                    "month" => 116.5,
                    "time" => 78.,
                    _ => 158.5,
                };
                let time = control == "time";
                let extra = if time || control == "datetime-local" {
                    let text = shown_value(element, &control, attr("value").unwrap_or(""));
                    let text = if text.is_empty() {
                        empty_mask(element, &control).unwrap_or("")
                    } else {
                        &text
                    };
                    if text.contains('.') {
                        45.
                    } else if text.matches(':').count() == 2 {
                        19.5
                    } else {
                        0.
                    }
                } else {
                    0.
                };
                (base + extra, if time { 18. } else { 16. })
            }
            "text" if control == "date" => (pixels(124), pixels(21)),
            // A dropdown is as wide as its widest option, with room for its arrow.
            "dropdown" => {
                (f64::from(((widest() + 22.0) * 0.75 * 100.0).round() / 100.0), pixels(19))
            }
            _ => (180.0, 22.0),
        };
        // A list box reserves a full row for each visible option at the
        // computed font size. A button's automatic height follows its line.
        let row = (normal + 1.5).max(12.75);
        let height = if !self.smart_pagination && kind == "dropdown" {
            // A native select reserves four CSS pixels around a single
            // line. Round the sans ascender and descender separately.
            let pixels = font / 0.75;
            let padding = |side: &str| style.get(side).and_then(Value::as_f64).unwrap_or_default();
            ((pixels * 1854. / 2048.).round() + (pixels * 434. / 2048.).round() + 4.) * 0.75
                + padding("paddingTop")
                + padding("paddingBottom")
        } else if !self.smart_pagination && kind == "listbox" {
            row * f64::from(count("size", 4)) + 1.5
        } else if !self.smart_pagination
            && matches!(kind, "text" | "password")
            && computed.get("line-height").is_none_or(|v| v == "normal")
            && normal > 11.25
        {
            height.max(normal + 4.5)
        } else if (self.static_forms || !self.smart_pagination)
            && kind == "text"
            && style.get("lineHeight").is_some_and(|height| height != "normal")
        {
            // A text control reserves its line plus two 2px borders and 1px vertical padding.
            f64::from(line_height(computed)) + pixels(6)
        } else {
            height
        };
        let auto_button =
            !self.smart_pagination && element.name == "button" && !style.contains_key("height");
        // The UA height already includes padding and borders. Convert
        // an authored content width once for both widget representations.
        let text_content_width = !self.smart_pagination
            && matches!(kind, "text" | "password")
            && style.get("width").is_some_and(Value::is_number)
            && style.get("boxSizing").is_some_and(|v| v == "content-box");
        let auto_input = text_content_width
            && !style.contains_key("height")
            && computed.get("border-top-style").is_none()
            && matches!(
                control.as_str(),
                "text" | "email" | "tel" | "url" | "number" | "date" | "password"
            );
        let mut height = height;
        let mut serif_inset = None;
        if auto_input {
            let inset = |key: &str, fallback| {
                style.get(key).and_then(Value::as_f64).map_or(fallback, |v| v + 1.5)
            };
            // The date editor adds an inner pixel around its segments.
            let segment =
                if control == "date" && style.contains_key("paddingTop") { 0.75 } else { 0. };
            let x = inset("paddingLeft", 3.) + segment;
            let y = inset("paddingTop", 2.25) + segment;
            let right = inset("paddingRight", 3.);
            let width = style["width"].as_f64().unwrap_or_default() + x + right - segment;
            height += y + inset("paddingBottom", 2.25) - 4.5 + segment;
            if segment > 0. {
                height = (height / 0.75).round() * 0.75;
            }
            if computed.get("font-family") == Some("serif")
                && computed.get("line-height").is_none_or(|v| v == "normal")
            {
                // Blink rounds the ascent, descent and line gap independently
                // in CSS pixels for the default serif face.
                serif_inset = Some(y);
                let px = font / 0.75;
                height = ((px * 1825. / 2048.).round()
                    + (px * 443. / 2048.).round()
                    + (px * 87. / 2048.).round())
                    * 0.75
                    + y
                    + inset("paddingBottom", 2.25)
                    + segment;
            }
            style.insert("width".into(), json!(width));
            style.remove("boxSizing");
            if self.static_forms || kind == "password" {
                style.insert("paddingLeft".into(), json!(x - 0.75));
                style.insert("paddingRight".into(), json!(right - 0.75));
                style.insert("paddingTop".into(), json!(y - 0.75));
            } else {
                for key in ["paddingLeft", "paddingTop", "paddingRight", "paddingBottom"] {
                    style.remove(key);
                }
            }
        } else if text_content_width
            && !self.static_forms
            && let Some(w) = style.get("width").and_then(Value::as_f64)
        {
            style.insert("width".into(), json!(w + 6.));
        }
        style.entry("width").or_insert(json!(width));
        let auto_text = !self.smart_pagination && kind == "text" && !style.contains_key("height");
        if auto_button {
            style.entry("paddingBottom").or_insert(json!(1.5));
            style.entry("paddingRight").or_insert(json!(5.25));
        } else {
            style.entry("height").or_insert(json!(height));
        }
        // Keep the layout box without ever materializing a hidden value or widget.
        if computed.get("visibility") == Some("hidden")
            || (computed.font_size == 0.
                && matches!(kind, "text" | "multiline" | "password" | "dropdown" | "listbox"))
        {
            if auto_button {
                // There is no caption to supply the button's intrinsic height.
                style.insert("height".into(), json!(leading + 4.5));
            }
            // A placeholder has no text to establish its inline strut. Keep
            // at least the containing line, rounded out to a CSS pixel.
            if auto_text
                && computed.display().starts_with("inline")
                && is_in_flow(computed)
                && let Some(parent) = element.parent.map(|p| self.style_of(p))
                && matches!(parent.display(), "block" | "inline" | "flow-root")
            {
                let strut = (f64::from(line_height(parent)) / 0.75).ceil() * 0.75;
                style.insert("height".into(), json!(height.max(strut)));
            }
            return node("view", with_style(style), Vec::new());
        }
        if kind == "color" {
            let color = attr("value")
                .filter(|v| {
                    v.len() == 7
                        && v.starts_with('#')
                        && v[1..].bytes().all(|b| b.is_ascii_hexdigit())
                })
                .unwrap_or("#000000");
            return crate::controls::swatch(style, label, color);
        }
        if kind == "range" {
            let number =
                |key| attr(key).filter(|v| valid_number(v)).and_then(|v| v.parse::<f64>().ok());
            let min = number("min").unwrap_or(0.);
            let max = number("max").unwrap_or(100.).max(min);
            let mut value = number("value").unwrap_or(min / 2. + max / 2.).clamp(min, max);
            if !attr("step").is_some_and(|v| v.eq_ignore_ascii_case("any")) {
                let step = number("step").filter(|n| *n > 0.).unwrap_or(1.);
                let base = number("min").or_else(|| number("value")).unwrap_or(0.);
                let ticks = ((value - base) / step).round().min(((max - base) / step).floor());
                let rounded = base + ticks * step;
                if rounded.is_finite() && rounded >= min {
                    value = rounded.min(max);
                }
            }
            let fraction = if max > min { (value - min) / (max - min) } else { 0. };
            return crate::controls::slider(
                style,
                label,
                value,
                if fraction.is_finite() { fraction } else { 0. },
            );
        }
        // A widget takes 8 to 750 points: a smaller control, such as a 4 pt checkbox, is drawn
        // at the least size instead of refusing the whole document.
        for side in ["width", "height"] {
            if let Some(points) = style.get(side).and_then(Value::as_f64) {
                style.insert(side.into(), json!(points.clamp(8.0, 750.0)));
            }
        }
        // In the last of several narrow columns even the default width passes the edge of the
        // page, where no widget can be: it stops at its column, or at the least size, instead of
        // refusing the document.
        let mut properties = Map::new();
        if self.in_columns && is_in_flow(computed) && !matches!(kind, "checkbox" | "radio") {
            // A percentage already gives way in a box as wide as its content, and so does an
            // item that grows; a length needs a track that does.
            if !style.contains_key("maxWidth")
                && !style.contains_key("flex")
                && style["width"].is_number()
                && style["height"].is_number()
                && self.in_fitted_box(index)
            {
                properties.insert(TRACK.into(), json!(true));
                self.item_notes.set(true);
            }
            style.entry("maxWidth").or_insert_with(|| json!("100%"));
            style.entry("minWidth").or_insert(json!(12.0));
        }
        // Chromium's text in its controls: Arial, or DejaVu Sans Mono in a text area, at 13.33 px,
        // whose lines are 15 px with the baseline 12 px down; a list's options are 17 px.
        let line = |height: f64, left: f64, top: f64| json!({ "lineHeight": height, "baseline": 9, "paddingLeft": left, "paddingTop": top });
        let mut look = match kind {
            // The browser edits each segment separately, with fixed-width digits
            // and space around separators. Keep the field value free of spacers.
            "text"
                if !self.smart_pagination
                    && matches!(control.as_str(), "time" | "datetime-local" | "month" | "week") =>
            {
                let mut look = line(11.25, 3., 2.25);
                let size =
                    if matches!(control.as_str(), "time" | "datetime-local") { 10.75 } else { 10. };
                look["fontFamily"] = json!("Courier");
                look["fontSize"] = json!(size);
                style.insert("fontFamily".into(), json!("Courier"));
                style.insert("fontSize".into(), json!(size));
                Some(look)
            }
            "text" | "password" => Some(line(11.25, 3.0, 2.25)),
            "button" | "submit" | "reset" | "file" => Some(line(11.25, 6., 2.25)),
            "dropdown" => Some(line(11.25, 3.75, 0.75)),
            "listbox" => Some(line(12.75, 2.25, 0.75)),
            "multiline" => {
                let mut look = if area {
                    let mut look = line(leading, left.min(50.), top.min(50.));
                    look["fontSize"] = json!(font);
                    look["baseline"] = json!((normal * 0.8 + (leading - normal) / 2.).min(leading));
                    look["wrapText"] = json!(wrap_area);
                    // A scrollable, unwrapped row paints through the end
                    // padding and clips at the inside of the border.
                    let clip = if wrap_area {
                        right
                    } else {
                        right - style.get("paddingRight").and_then(Value::as_f64).unwrap_or(1.5)
                    };
                    look["paddingRight"] = json!(clip.min(50.));
                    look
                } else {
                    line(11.25, 2.25, 2.25)
                };
                if !self.smart_pagination && self.static_forms {
                    style.insert("textOverflow".into(), json!("clip"));
                }
                if !area || mono {
                    look["fontFamily"] = json!("Courier");
                }
                Some(look)
            }
            "checkbox" | "radio" => Some(json!({})),
            _ => None,
        };
        // Chromium draws a control's own border, one pixel of #767676, unless the author gives
        // it a border, which it draws instead (or none).
        if let Some(look) = &mut look {
            let (width, color) = match computed.get("border-top-style") {
                None => (0.75, "#767676".to_owned()),
                Some("none" | "hidden") => (0.0, "#000".to_owned()),
                Some(_) => (
                    border_width(
                        computed.get("border-top-width").unwrap_or("medium"),
                        computed,
                        self.root_size,
                    )
                    .min(5.0),
                    color_of(computed.get("border-top-color").unwrap_or("currentcolor"), computed),
                ),
            };
            let text_input = !self.smart_pagination
                && matches!(kind, "text" | "password")
                && matches!(
                    control.as_str(),
                    "text" | "email" | "search" | "tel" | "url" | "password"
                );
            if (area || text_input)
                && computed.get("border-top-style").is_none()
                && computed.get("border-radius").is_none()
                && !style.keys().any(|k| k.ends_with("Radius"))
            {
                // The UA text control has a two-pixel radius at the centre
                // of its one-pixel stroke. Our radii are outside radii.
                look["borderRadius"] = json!(1.875);
            }
            look["borderWidth"] = json!(round(width));
            if width > 0.0
                && let Ok(color) = csscolorparser::parse(&color)
            {
                // As the field's appearance takes it: three numbers from 0 to 1.
                let channel = |value: f32| (f64::from(value) * 1000.0).round() / 1000.0;
                look["borderColor"] = json!([channel(color.r), channel(color.g), channel(color.b)]);
            }
        }
        // Chromium rounds a checkbox's corners by two pixels and draws a radio button round, and
        // draws them checked in the accent color, its blue unless the author sets one.
        if let Some(look) = look.as_mut().filter(|_| matches!(kind, "checkbox" | "radio")) {
            look["borderRadius"] = json!(if kind == "radio" { 4.875 } else { 1.5 });
            let accent = computed
                .get("accent-color")
                .filter(|value| *value != "auto")
                .map_or_else(|| "#0075ff".to_owned(), |value| color_of(value, computed));
            if let Ok(color) = csscolorparser::parse(&accent) {
                let channel = |value: f32| (f64::from(value) * 1000.0).round() / 1000.0;
                look["accentColor"] = json!([channel(color.r), channel(color.g), channel(color.b)]);
            }
        }
        if !self.smart_pagination
            && let Some(look) = look.as_mut()
            && !matches!(kind, "checkbox" | "radio")
        {
            if let Some(case @ ("uppercase" | "lowercase")) = computed.get("text-transform") {
                look["textTransform"] = json!(case);
            }
            if let Some(ink) = computed.get("color").and_then(|v| csscolorparser::parse(v).ok()) {
                if ink.a == 0. {
                    look["transparentText"] = json!(true);
                } else if area && !self.static_forms && [ink.r, ink.g, ink.b] != [0.; 3] {
                    let channel = |v: f32| (f64::from(v.clamp(0., 1.)) * 1000.).round() / 1000.;
                    look["textColor"] = json!([channel(ink.r), channel(ink.g), channel(ink.b)]);
                }
            }
            if let Some(tracking) = style
                .get("letterSpacing")
                .and_then(Value::as_f64)
                .filter(|v| v.abs() <= 100. && *v != 0.)
            {
                look["letterSpacing"] = json!(tracking);
                // Chrome sends hundredths of a CSS pixel to the PDF backend.
                let size = (font * 100. / 0.75).floor() * 0.75 / 100.;
                style.insert("fontSize".into(), json!(size.max(4.)));
                look["fontSize"] = json!(size.max(4.));
            }
            if !area && (look.get("fontSize").is_none() || kind == "dropdown") {
                if (font - 10.).abs() > 0.01 {
                    if look.get("fontSize").is_none() {
                        look["fontSize"] = json!(font);
                    }
                    let line = if kind == "listbox" { row } else { normal };
                    look["lineHeight"] = json!(line);
                    look["baseline"] = json!((normal * 0.8).min(line));
                }
                if computed.get("font-family").is_some_and(|f| f.eq_ignore_ascii_case("monospace"))
                {
                    look["fontFamily"] = json!("Courier");
                }
            }
        }
        if auto_input
            && control == "date"
            && let Some(look) = look.as_mut()
        {
            // Native date controls inset each editable segment by one CSS pixel.
            look["dateSegmentPadding"] = json!(0.75);
        }
        if auto_input && control == "date" && computed.get("font-family") == Some("monospace") {
            // Date segment digits use the browser's fixed-width face.
            style.insert("fontFamily".into(), json!("DejaVu Sans Mono"));
            if let Some(look) = look.as_mut() {
                look["fontFamily"] = json!("Courier");
            }
            if let Some(h) = style.get("height").and_then(Value::as_f64) {
                style.insert("height".into(), json!((h / 0.75).round() * 0.75));
            }
        }
        if area && !self.smart_pagination && computed.get("font-family") == Some("monospace") {
            style.insert("fontFamily".into(), json!("DejaVu Sans Mono"));
        } else if (area || kind == "dropdown") && self.static_forms && mono {
            let spacing = style.get("letterSpacing").and_then(Value::as_f64).unwrap_or_default();
            // Match the advance of DejaVu Sans Mono with Liberation Mono.
            style.insert("letterSpacing".into(), json!(spacing + font * 0.002));
        }
        if text_content_width
            && !self.static_forms
            && let Some(look) = look.as_mut()
        {
            if auto_input {
                look["paddingLeft"] = json!(
                    (left
                        + if control == "date" && computed.get("padding-left").is_some() {
                            1.5
                        } else {
                            0.75
                        })
                    .min(50.)
                );
            }
            look["paddingRight"] = json!(3.);
        }
        if !self.smart_pagination && kind == "dropdown" {
            if let Some(look) = look.as_mut() {
                // Four pixels to the label plus the native arrow and border.
                let left = style.get("paddingLeft").and_then(Value::as_f64).unwrap_or_default();
                let right = style.get("paddingRight").and_then(Value::as_f64).unwrap_or_default();
                let top = style.get("paddingTop").and_then(Value::as_f64).unwrap_or_default();
                if computed.get("font-family") == Some("serif")
                    && computed.get("height").is_none_or(|v| v == "auto")
                    && computed.get("line-height").is_none_or(|v| v == "normal")
                {
                    serif_inset = Some(top + 1.5);
                }
                look["paddingRight"] = json!((12.75 + right).min(50.));
                look["paddingLeft"] = json!((3.75 + left).min(50.));
                if self.static_forms {
                    style.insert("paddingLeft".into(), json!(left + 3.));
                    style.insert("paddingTop".into(), json!(top + 0.75));
                }
            }
            if self.static_forms {
                style.entry("paddingRight").or_insert(json!(12.));
                style.insert("whiteSpace".into(), json!("nowrap"));
                style.insert("textOverflow".into(), json!("clip"));
            }
        }
        if !self.static_forms
            && kind != "password"
            && let Some(inset) = serif_inset
            && let Some(look) = look.as_mut()
            && let Some(line) = look["lineHeight"].as_f64()
        {
            // Editable fields centre their line box. Offset its baseline to
            // match the static control's top inset and rounded serif metrics.
            let px = font / 0.75;
            let ascent = (px * 1825. / 2048.).round();
            let descent = (px * 443. / 2048.).round();
            let above = ((line / 0.75 + ascent - descent) / 2.).floor() * 0.75;
            let baseline = inset + above - (height - line) / 2.;
            look["baseline"] = json!(baseline.clamp(0., line));
        }
        // A native textarea retains its white canvas behind an authored solid
        // border unless the author supplied a background (including transparent).
        if area
            && computed.get("border-top-style") == Some("solid")
            && computed.get("background-color").is_none()
            && computed.get("background-image").is_none()
            && computed.get("appearance") != Some("none")
        {
            style.entry("backgroundColor").or_insert(json!("#ffffff"));
        }
        if area && !computed.get("resize").is_some_and(|v| v.eq_ignore_ascii_case("none")) {
            properties.insert("resizeGrip".into(), json!(true));
        }
        if let Some(look) = look {
            properties.insert("appearance".into(), look);
        }
        if let Some(caption) = caption {
            properties.insert("style".into(), Value::Object(style));
            properties.insert("kind".into(), json!("caption"));
            properties.insert("value".into(), json!(caption));
            return crate::controls::printed(properties);
        }
        if !self.smart_pagination && self.static_forms && kind == "text" {
            // Clip at the final laid-out width instead of wrapping and
            // dropping the word which straddles the right edge.
            style.insert("whiteSpace".into(), json!("nowrap"));
            style.insert("textOverflow".into(), json!("clip"));
        }
        let password = kind == "password";
        let kind = if password { "text" } else { kind };
        properties.insert("name".into(), Value::from(name));
        properties.insert("label".into(), Value::from(label));
        properties.insert("kind".into(), Value::from(kind));
        properties.insert("style".into(), Value::Object(style));
        properties.insert(
            "readOnly".into(),
            Value::Bool(attr("readonly").is_some() || self.disabled_control(index)),
        );
        properties.insert("required".into(), Value::Bool(attr("required").is_some()));
        if let Some(order) =
            attr("tabindex").and_then(|value| value.parse::<u16>().ok()).filter(|order| *order > 0)
        {
            properties.insert("tabIndex".into(), json!(order));
        }
        match kind {
            "text" => {
                let control = attr("type").unwrap_or("text").to_ascii_lowercase();
                let value = shown_value(element, &control, attr("value").unwrap_or(""));
                // An empty control shows what Chromium prints for it: a date or time control
                // its mask, in the text colour, and any other its placeholder, in grey.
                if value.is_empty() {
                    if let Some(mask) = empty_mask(element, &control) {
                        properties.insert("placeholder".into(), json!(mask));
                        properties.insert("placeholderColor".into(), json!([0, 0, 0]));
                    } else if let Some(placeholder) = placeholder(
                        attr("placeholder").filter(|_| !self.computed[index].placeholder_hidden),
                    ) {
                        properties.insert("placeholder".into(), json!(placeholder));
                    }
                }
                properties.insert("value".into(), Value::from(value));
            }
            "multiline" => {
                let value = element_text(self.elements, index);
                if value.is_empty()
                    && !self.computed[index].placeholder_hidden
                    && let Some(hint) = attr("placeholder").filter(|s| !s.is_empty())
                {
                    let hint = hint.replace("\r\n", "\n").replace('\r', "\n");
                    properties.insert(
                        "placeholder".into(),
                        json!(hint.chars().take(200).collect::<String>()),
                    );
                }
                properties.insert("value".into(), Value::String(value));
            }
            "checkbox" | "radio" => {
                properties.insert("value".into(), Value::Bool(attr("checked").is_some()));
                if kind == "radio" {
                    let (option, checked) = self
                        .radios
                        .get(&index)
                        .cloned()
                        .unwrap_or_else(|| (attr("value").unwrap_or("on").to_owned(), false));
                    properties.insert("value".into(), Value::Bool(checked));
                    properties.insert("option".into(), Value::from(option));
                    if let Some(option_label) =
                        explicit_label.filter(|option| *option != label).or(linked_label)
                    {
                        properties.insert("optionLabel".into(), Value::from(option_label));
                    }
                }
            }
            "dropdown" | "listbox" => {
                let mut options = Vec::new();
                let mut selected = Vec::new();

                let mut rows = Vec::new();
                let mut values = HashSet::default();
                let mut duplicate = false;
                let multiple = attr("multiple").is_some();
                // In a single select the last selected attribute wins, even
                // if an earlier option was disabled.
                let effective = (!multiple && !self.smart_pagination)
                    .then(|| {
                        self.options(index)
                            .into_iter()
                            .rev()
                            .find(|&i| self.elements[i].attribute("selected").is_some())
                    })
                    .flatten();
                let mut first_enabled = None;
                let mut children: Vec<_> = element.children.iter().rev().collect();
                while let Some(child) = children.pop() {
                    let Child::Element(index) = child else { continue };
                    let option = &self.elements[*index];
                    if !self.smart_pagination
                        && kind == "listbox"
                        && self.style_of(*index).display() == "none"
                    {
                        continue;
                    }
                    if option.name == "optgroup" {
                        if self.smart_pagination && option.attribute("disabled").is_some() {
                            continue;
                        }
                        if !self.smart_pagination && kind == "listbox" {
                            let title = option
                                .attribute("label")
                                .unwrap_or("")
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            rows.push(if visible(*index) { json!(title) } else { Value::Null });
                        }
                        children.extend(option.children.iter().rev());
                    } else if option.name == "option" {
                        let group = option
                            .parent
                            .map(|p| &self.elements[p])
                            .filter(|p| p.name == "optgroup");
                        let disabled = option.attribute("disabled").is_some()
                            || group.is_some_and(|g| g.attribute("disabled").is_some());
                        let chosen = effective.map_or_else(
                            || option.attribute("selected").is_some(),
                            |i| i == *index,
                        );
                        if disabled && (self.smart_pagination || (kind == "dropdown" && !chosen)) {
                            continue;
                        }
                        // visibility:hidden occupies a row without exposing
                        // a label or a selectable value. display:none does not.
                        if !visible(*index) {
                            rows.push(Value::Null);
                            continue;
                        }
                        let content = element_text(self.elements, *index);
                        let text = content
                            .split(is_collapsible_space)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let value = option.attribute("value").unwrap_or(&text);
                        let label =
                            option.attribute("label").filter(|v| !v.is_empty()).unwrap_or(&text);
                        let label = label
                            .split(is_collapsible_space)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        // A nonempty spaces-only label suppresses the text fallback.
                        let label = if label.is_empty() { " " } else { &label };
                        if disabled {
                            // AcroForm has no per-option disabled bit. Preserve
                            // the printed rows and prevent invalid selections.
                            properties.insert("readOnly".into(), json!(true));
                        } else if first_enabled.is_none() {
                            first_enabled = Some(options.len());
                        }
                        if chosen {
                            selected.push(options.len());
                        }
                        duplicate |= !values.insert(value.to_owned());
                        let mut item = json!({ "value": value, "label": label });
                        if !self.smart_pagination && kind == "listbox" {
                            if group.is_some() {
                                item["groupLabel"] = json!("");
                            }
                            rows.push(json!(options.len()));
                        }
                        options.push(item);
                    }
                }
                if multiple {
                    properties.insert("multiple".into(), Value::Bool(true));
                    properties.insert(
                        "value".into(),
                        Value::Array(
                            selected.iter().map(|&i| options[i]["value"].clone()).collect(),
                        ),
                    );
                } else {
                    selected = selected
                        .pop()
                        .or_else(|| (kind == "dropdown").then_some(first_enabled).flatten())
                        .into_iter()
                        .collect();
                    if let Some(&i) = selected.first() {
                        properties.insert("value".into(), options[i]["value"].clone());
                    }
                }
                if duplicate || self.static_forms {
                    properties.insert("selectedIndices".into(), json!(selected));
                }
                if rows.len() > options.len() {
                    properties.insert("listRows".into(), Value::Array(rows));
                }
                let empty_list = !self.smart_pagination && options.is_empty();
                properties.insert("options".into(), Value::Array(options));
                if empty_list {
                    return crate::controls::printed(properties);
                }
            }
            _ => {}
        }
        if self.static_forms || password {
            crate::controls::printed(properties)
        } else {
            node("field", properties, Vec::new())
        }
    }

    /// What an element with columns is laid out as. The engine refuses columns in columns, so
    /// those in a positioned box that was not taken out of them, such as one in the middle of
    /// nested inline elements, are one column.
    fn container(&self, index: usize) -> Container {
        match self.place(index).container {
            Container::Columns if self.in_columns => Container::Nested,
            container => container,
        }
    }

    /// The children of a box with the positioned boxes that left its columns.
    fn columns_children(&mut self, index: usize) -> (Vec<Value>, Break, Vec<(bool, Value)>) {
        if self.container(index) != Container::Columns {
            let (children, trailing_break) = self.block_children(index);

            return (children, trailing_break, Vec::new());
        }
        self.left_columns.push(Vec::new());
        self.in_columns = true;
        let (children, trailing_break) = self.block_children(index);
        self.in_columns = false;
        let left = self.left_columns.pop();

        (children, trailing_break, left.unwrap_or_default())
    }

    /// Whether an element's parent lays its children out as blocks, not as flex or grid items.
    fn in_block_flow(&self, index: usize) -> bool {
        self.elements[index].parent.is_none_or(|parent| {
            !matches!(
                self.style_of(parent).display(),
                "flex" | "inline-flex" | "grid" | "inline-grid"
            )
        })
    }

    /// Takes a positioned box out of the columns it belongs outside of, or reports it.
    fn leave_columns(&mut self, index: usize, mut value: Value) -> Option<Value> {
        let style = &self.computed[index];

        match self.place(index).position {
            Position::Stays => {}
            Position::Leaves { guess, .. } => {
                if guess {
                    self.diagnostics.warn(
                        "html-multicol-position",
                        format!(
                            "<{}> is position: fixed in columns without left or right, and is \
                             placed at the left edge of the columns",
                            self.elements[index].name
                        ),
                        "Set left or right.",
                    );
                }
                let on_first_page = style.get("position") == Some("absolute")
                    && self.initial_absolute_position(index).is_some();

                if !on_first_page && !self.left_columns.is_empty() {
                    // It inherits from the box that has the columns now, and keeps what the boxes
                    // in between give it: text style, language and opacity.
                    let between: Vec<usize> =
                        std::iter::successors(self.elements[index].parent, |&parent| {
                            self.elements[parent].parent
                        })
                        .take_while(|&parent| self.place(parent).container != Container::Columns)
                        .collect();
                    self.keep_inherited(index, &between, &mut value);
                    if let Some(left) = self.left_columns.last_mut() {
                        left.push((columns::goes_first(style), value));
                    }
                    return None;
                }
            }
            Position::Unknown => self.diagnostics.warn(
                "html-multicol-position",
                format!(
                    "<{}> is position: {} in columns without an offset on each axis, and is \
                     placed in its column, once",
                    self.elements[index].name,
                    style.get("position").unwrap_or_default()
                ),
                "Set left or right, and top or bottom, or put it first in the columns.",
            ),
        }

        Some(value)
    }

    pub(crate) fn block(&mut self, index: usize) -> Option<(Value, Break)> {
        let leaves = matches!(self.place(index).position, Position::Leaves { .. });
        let in_columns = self.in_columns;
        self.in_columns = in_columns && !leaves;
        let built = grow_stack(|| self.block_in(index));
        self.in_columns = in_columns;
        let (mut value, break_after) = built?;

        self.mark(index, &mut value);
        if let Some(name) = self.computed[index].get("page")
            && crate::paged::name(name)
            && name != "auto"
            // Chromium starts no named page in a column, only at a block that spans them.
            && columns::takes_page_name(&self.computed[index], self.place(index))
        {
            set_property(&mut value, "__pageName", json!(name));
        }
        if let Some(side) = self.computed[index].get("break-before") {
            let right = match side {
                "left" | "verso" => Some("left"),
                "right" | "recto" => Some("right"),
                _ => None,
            };
            // Outside columns every side breaks the page, `recto` and `verso` too, which
            // `forced_break` does not read there.
            let forced = match self.place(index).inside {
                true => self.forced_break(index, "break-before"),
                false if is_in_flow(&self.computed[index]) => Break::Next,
                false => Break::None,
            };
            if let Some(right) = right
                && forced != Break::None
            {
                // A native field breaks, but to no side: a block around it does. A flex or grid
                // item stays the field, and only breaks.
                if value["type"] == "field" && self.in_block_flow(index) {
                    if let Some(field) = value["properties"].as_object_mut() {
                        field.shift_remove("break");
                    }
                    let block = Map::from_iter([("display".to_owned(), json!("block"))]);
                    value = node("view", with_style(block), vec![value]);
                }
                forced.set(&mut value);
                // Chromium treats side requests as ordinary forced page breaks.
                // Only smart pagination inserts a blank facing page.
                if self.smart_pagination && value["type"] != "field" {
                    set_property(&mut value, "breakSide", json!(right));
                }
            }
        }
        if let Some(declaration) = self.computed[index].get("string-set")
            && declaration != "none"
        {
            match self.named_strings(index, declaration) {
                Some(values) if matches!(value["type"].as_str(), Some("text" | "view")) => {
                    set_property(&mut value, "namedStrings", json!(values));
                }
                _ => self.diagnostics.warn(
                    "unsupported_generated_content",
                    "string-set needs a block and a supported value".into(),
                    "Use string-set: name content() on a heading or text block.",
                ),
            }
        }

        Some((self.leave_columns(index, value)?, break_after))
    }

    fn named_strings(&self, index: usize, declaration: &str) -> Option<Vec<(String, String)>> {
        use crate::paged;
        fn append(context: &Context<'_>, index: usize, text: &mut String) -> Option<()> {
            if context.computed[index].get("display") == Some("none") {
                return Some(());
            }
            for child in &context.elements[index].children {
                match child {
                    Child::Text(raw) => text.push_str(raw),
                    Child::Element(child) => append(context, *child, text)?,
                }
                if text.len() > 4096 {
                    return None;
                }
            }
            Some(())
        }

        let mut values = Vec::new();
        let mut tokens = paged::tokens(declaration).peekable();
        while let Some(name) = tokens.next() {
            if !paged::name(name) || values.len() >= 16 {
                return None;
            }
            let mut value = String::new();
            while tokens.peek().is_some_and(|token| *token != ",") {
                let token = tokens.next()?;
                if token == "content()" || token == "content(text)" {
                    let mut raw = String::new();
                    append(self, index, &mut raw)?;
                    value.push_str(
                        &self.transform(
                            index,
                            &raw.split_whitespace().collect::<Vec<_>>().join(" "),
                        ),
                    );
                } else if let Some(attr) = paged::function(token, "attr") {
                    value.push_str(self.elements[index].attribute(attr.trim()).unwrap_or_default());
                } else {
                    value.push_str(&paged::literal(token)?);
                }
                if value.len() > 4096 {
                    return None;
                }
            }
            values.push((name.to_owned(), value));
            tokens.next();
        }
        Some(values)
    }

    fn block_in(&mut self, index: usize) -> Option<(Value, Break)> {
        let name = self.elements[index].name.clone();
        let display = self.style_of(index).display().to_owned();
        let style = &self.computed[index];
        let in_flow = is_in_flow(style);
        let break_after = self.forced_break(index, "break-after");

        if display != "none" {
            columns::report_page_breaks(style, self.place(index), self.diagnostics);
        }
        if let Some(kind) = self.control_kind(index) {
            if display == "none"
                || (self.smart_pagination && style.get("visibility") == Some("hidden"))
            {
                return None;
            }
            let mut value = self.form_field(index, kind);
            if value["type"] == "field" {
                self.field_names.register(&mut value, self.diagnostics);
            }
            if self.place(index).inside {
                self.forced_break(index, "break-before").set(&mut value);
            } else if is_forced_break(style.get("break-before")) {
                set_property(&mut value, "break", json!(true));
            }
            self.grid_item(index, &mut value);
            return Some((self.spanner(index, value), break_after));
        }

        if !self.smart_pagination && style.get("content-visibility") == Some("hidden") {
            // Skipped contents use the fallback intrinsic block dimension.
            let mut native = box_style(style, self.root_size, None);
            if !native.contains_key("height")
                && let Some(value) = style
                    .get("contain-intrinsic-height")
                    .or_else(|| style.get("contain-intrinsic-size"))
                && let Some(last) = value.split_whitespace().last()
                && let Some(Length::Points(n)) = css::length(last, style.font_size, self.root_size)
                && n >= 0.
            {
                native.insert("height".into(), json!(round(n)));
            }
            return Some((node("view", with_style(native), Vec::new()), break_after));
        }
        if self.elements[index].is_image() {
            return self.image(index).map(|mut image| {
                self.grid_item(index, &mut image);
                (self.spanner(index, image), break_after)
            });
        }

        // Like a form field, a chart that is not visible takes no space and is not checked.
        if self.elements[index].is_chart()
            && self.style_of(index).get("visibility") == Some("hidden")
        {
            return None;
        }

        self.check_family(index);

        let (mut value, trailing_break) = match display.as_str() {
            _ if self.elements[index].is_chart() => (self.chart(index)?, Break::None),
            "table" | "inline-table" => (self.or_spanner(index, Self::table)?, Break::None),
            "grid" | "inline-grid" => (self.or_spanner(index, Self::grid)?, Break::None),
            "list-item" => self.list_item(index)?,
            _ => self.plain_block(index, &display)?,
        };

        self.flags(index, &mut value, &name);
        self.item_placement(index, &mut value);
        if self.is_drawn_legend(index) {
            set_property(&mut value, LEGEND, json!(true));
        }
        if let Some(lang) = element_language(self.elements[index].attribute("lang")) {
            set_property(&mut value, "lang", json!(lang));
        }

        // Only in an ordinary block: a grid or flex item gets its track width or flex size set on
        // this box, which its child must not take instead. A running element keeps its own rule
        // (see plain_block).
        let in_block = !self.is_running(index)
            && self.elements[index]
                .parent
                .is_some_and(|parent| self.style_of(parent).display() == "block");
        let value = if in_block { unwrap_plain_wrapper(value) } else { value };
        let trailing_break = if in_flow { trailing_break } else { Break::None };

        Some((self.spanner(index, value), break_after.max(trailing_break)))
    }

    /// A box as `build` builds it, or an empty one for a block that spans columns and has
    /// nothing in it: it still ends the columns above it.
    fn or_spanner(
        &mut self,
        index: usize,
        build: impl FnOnce(&mut Self, usize) -> Option<Value>,
    ) -> Option<Value> {
        build(self, index).or_else(|| {
            columns::spans(&self.computed[index], self.place(index)).then(|| {
                let block = Map::from_iter([("display".to_owned(), json!("block"))]);

                node("view", with_style(block), Vec::new())
            })
        })
    }

    /// Notes on an element's node that it asks to span the columns it is in, for the columns to
    /// settle ([`Self::set_columns`]). Only a view or a text spans: anything else goes in one.
    fn spanner(&self, index: usize, value: Value) -> Value {
        if !columns::spans(&self.computed[index], self.place(index)) {
            return value;
        }
        let mut value = if matches!(value["type"].as_str(), Some("view" | "text")) {
            value
        } else {
            let mut value = value;
            let mut properties =
                with_style(Map::from_iter([("display".to_owned(), json!("block"))]));

            // The breaks beside it are the spanning view's.
            if let Some(inner) = value["properties"].as_object_mut() {
                for key in ["break", "breakSide", "keepWithNext"] {
                    properties.extend(inner.shift_remove(key).map(|set| (key.to_owned(), set)));
                }
            }
            node("view", properties, vec![value])
        };
        set_property(&mut value, columns::SPANNER, json!(index));
        value
    }

    /// A `<pressjet-chart>`: the native chart, in a view that takes the element's box and flow
    /// properties, so a grid track or a flex size set on the item never reaches the chart's own
    /// size. An element the chart would refuse is reported and draws nothing.
    fn chart(&mut self, index: usize) -> Option<Value> {
        let computed = &self.computed[index];
        let chart = match chart::properties(&self.elements[index], computed, self.root_size) {
            Ok(properties) => node("chart", properties, Vec::new()),
            Err(reason) => {
                self.diagnostics.warn(
                    "ignored_html",
                    format!("a pressjet-chart is not drawn: {reason}"),
                    "Correct the attribute or data it names; see the chart node in the document format.",
                );
                return None;
            }
        };
        let parent = self.elements[index].parent.map(|parent| &self.computed[parent]);
        let mut style = box_style(computed, self.root_size, parent);

        // The chart's width and height are its own.
        for key in
            ["width", "height", "minWidth", "minHeight", "maxWidth", "maxHeight", "boxSizing"]
        {
            style.remove(key);
        }
        self.flex_item(index, &mut style);

        Some(node("view", with_style(style), vec![chart]))
    }

    /// The place and `alignSelf` of a grid item built without [`Self::item_placement`] and
    /// [`Self::flex_item`]: an image or a form field.
    fn grid_item(&self, index: usize, value: &mut Value) {
        let Some(parent) = self.elements[index].parent else { return };
        if !matches!(self.style_of(parent).display(), "grid" | "inline-grid") {
            return;
        }
        if value.get("properties").is_some_and(Value::is_object) {
            self.item_placement(index, value);
        }
        if let Some(align) = self.computed[index].get("align-self").and_then(grid::align) {
            set_style(value, Map::from_iter([("alignSelf".into(), json!(align))]));
        }
    }

    /// Notes on a flex or grid item the placement its container reads and then removes: the
    /// flex `order`, and the number of grid columns the item spans.
    fn item_placement(&self, index: usize, value: &mut Value) {
        let Some(parent) = self.elements[index].parent else { return };
        let computed = &self.computed[index];
        let Some(properties) = value.get_mut("properties").and_then(Value::as_object_mut) else {
            return;
        };
        let noted = properties.len();
        match self.style_of(parent).display() {
            "flex" | "inline-flex" => {
                if let Some(order) = computed
                    .get("order")
                    .and_then(|order| order.trim().parse::<i32>().ok())
                    .filter(|order| *order != 0)
                {
                    properties.insert(ORDER.into(), json!(order));
                }
            }
            "grid" | "inline-grid" => {
                if let Some(span) = grid_span(computed) {
                    properties.insert(SPAN.into(), json!(span));
                }
                // Where the item asks to be on a grid the engine lays out, or why it cannot.
                let areas =
                    Rc::clone(self.grid_areas.borrow_mut().entry(parent).or_insert_with(|| {
                        Rc::new(grid::areas(&self.computed[parent]).unwrap_or_default())
                    }));
                match grid::place(computed, &areas) {
                    Ok(place) if place.is_empty() => {}
                    Ok(place) => {
                        properties.insert(PLACE.into(), Value::Object(place));
                    }
                    Err(reason) => {
                        properties.insert(PLACE.into(), Value::String(reason));
                    }
                }
            }
            _ => {}
        }
        if properties.len() > noted {
            self.item_notes.set(true);
        }
    }

    fn block_style(&mut self, index: usize) -> Map<String, Value> {
        let computed = &self.computed[index];
        let parent = |i: usize| self.elements[i].parent.map(|p| &self.computed[p]);
        let key = computed.values.identity();
        if let Some(entry) = self.box_styles.0.get(&key)
            && entry.root == self.root_size.to_bits()
            && same_box_input(computed, &self.computed[entry.index])
            && match (parent(index), parent(entry.index)) {
                (None, None) => true,
                (Some(a), Some(b)) => same_box_input(a, b),
                _ => false,
            }
        {
            return entry.style.clone();
        }
        let style = box_style(computed, self.root_size, parent(index));
        if self.box_styles.0.len() < 64
            && computed.values.is_shared()
            && style.values().all(|v| v.as_str().is_none_or(|s| s.len() <= 256))
        {
            self.box_styles.0.insert(
                key,
                BoxEntry { index, root: self.root_size.to_bits(), style: style.clone() },
            );
        }
        style
    }

    fn plain_block(&mut self, index: usize, display: &str) -> Option<(Value, Break)> {
        let mut style = self.block_style(index);
        let computed = &self.computed[index];
        let flex = matches!(display, "flex" | "inline-flex");
        let mut clamp = text_clamp(computed);
        if !self.smart_pagination
            && clamp.is_empty()
            && computed.get("overflow") == Some("hidden")
            && computed.get("white-space") == Some("nowrap")
        {
            clamp.insert("maxLines".into(), json!(1));
            clamp.insert("textOverflow".into(), json!("clip"));
        }
        // A box with a formatting context of its own, in a document with floats: it sits beside
        // the floats outside it and holds those inside it (float.rs).
        // Columns inside columns are one column, but still keep their margins and floats in.
        let container = self.container(index);
        let context =
            !flex && ((self.floats && self.contexts[index]) || container == Container::Nested);

        if flex {
            let direction = computed.get("flex-direction").unwrap_or("row");
            let direction = match (computed.get("direction"), direction) {
                (Some("rtl"), "row") => "row-reverse",
                (Some("rtl"), "row-reverse") => "row",
                _ => direction,
            };

            style.insert("flexDirection".into(), json!(direction));

            for (css, key) in [
                ("flex-wrap", "flexWrap"),
                ("justify-content", "justifyContent"),
                ("align-items", "alignItems"),
            ] {
                if let Some(value) = computed.get(css) {
                    style.insert(key.into(), json!(flex_keyword(value)));
                }
            }

            let gap = |name: &str| {
                computed
                    .get(name)
                    .and_then(|value| css::length(value, computed.font_size, self.root_size))
            };

            if let (row, column) = (gap("row-gap"), gap("column-gap"))
                && (row.is_some() || column.is_some())
            {
                let points = |length: Option<Length>| match length {
                    Some(Length::Points(points)) => round(points),
                    _ => 0.0,
                };

                style.insert(
                    "gap".into(),
                    Value::String(format!("{} {}", points(row), points(column))),
                );
            }
        } else if context {
            style.insert("display".into(), json!("flow-root"));
        } else {
            style.insert("display".into(), json!("block"));
        }

        self.flex_item(index, &mut style);

        // Empty in-flow boxes can still separate pages. Keeping the box also preserves
        // empty pages between consecutive forced breaks.
        let has_page_boundary = ["break-before", "break-after"]
            .into_iter()
            .any(|side| self.forced_break(index, side) != Break::None);
        let (mut children, trailing_break, left) = self.columns_children(index);
        // Chromium reserves one line for the caret of an empty editing host.
        if children.is_empty()
            && display == "block"
            && self.elements[index].children.is_empty()
            && is_editing_host(&self.elements[index])
        {
            children.push(node(
                "view",
                with_style(Map::from_iter([(
                    "height".into(),
                    json!(round(line_height(computed))),
                )])),
                vec![],
            ));
        }
        if flex {
            // Items are laid out in `order`, the source order among equals.
            let order = |child: &Value| child["properties"][ORDER].as_i64().unwrap_or(0);
            children.sort_by_key(order);
            for child in &mut children {
                if let Some(properties) = child["properties"].as_object_mut() {
                    properties.shift_remove(ORDER);
                }
            }
        }
        // A normal block carries a forced break after its last in-flow child.
        // Flex and grid have their own propagation rules.
        let trailing_break = match trailing_break {
            // A column, unlike a page, also breaks after the last child of these boxes.
            Break::Next
                if self.place(index).in_columns
                    && container == Container::None
                    && (display == "flow-root"
                        || (display == "flex"
                            && computed.get("flex-direction") == Some("column"))) =>
            {
                Break::Next
            }
            _ if display != "block" => Break::None,
            // No column follows the last of them.
            _ if container != Container::None => Break::None,
            // Nor does the page break after a block that spans them.
            Break::Page if columns::spans(computed, self.place(index)) => {
                columns::report_page_break("break-after", "page", self.diagnostics);
                Break::None
            }
            trailing_break => trailing_break,
        };
        if let Some(at) = children.iter().position(|child| child["properties"][LEGEND] == true) {
            let mut legend = children.remove(at);
            if let Some(properties) = legend["properties"].as_object_mut() {
                properties.shift_remove(LEGEND);
            }
            match fieldset(&mut style, legend, children) {
                Ok(value) => return Some((value, trailing_break)),
                Err((legend, rest)) => {
                    children = rest;
                    children.insert(at, legend);
                }
            }
        }
        // Absolute decoration paints first without changing the flow height.
        let styles: &'a [Computed] = self.computed;
        if let Some(name) = styles[index].get("-pressjet-attached-background")
            && let Some(data) = self
                .images
                .get(name)
                .copied()
                .filter(|data| !data.is_empty() && charge_image(data.len()))
                .or_else(|| self.image_references.get(name).map(String::as_str))
            // One that cannot be read paints nothing, as in a browser.
            && (self.image_is_readable(name, data) || {
                self.warn_unreadable(index, name);
                false
            })
        {
            let properties = json!({"src":data,"role":"artifact","style":{
                "position":"absolute","left":0,"top":0,"width":"100%","height":"100%","objectFit":"fill"
            }});
            children.insert(0, node("image", properties.as_object().unwrap().clone(), Vec::new()));
        }
        // The block's own inline content has no style yet, and a lone child element that adds
        // nothing (no style, no other property) can take the block's box as well. A child with
        // styles of its own (a paragraph in a div, an absolutely placed span) keeps its box,
        // colour, size and position inside this block instead of taking the block's. A fixed
        // child still takes the block's place, so the paginator repeats it on every page, and so
        // does the child of a running element, whose text style and margins running_block sets;
        // either keeps its own node when its typography needs its own inheritance boundary.
        // A formatting context keeps its box: its text, merged into it, would wrap the floats
        // beside it instead.
        let only_text = children.len() == 1
            && children[0]["type"] == "text"
            && !flex
            && !context
            && container == Container::None;
        let merge = only_text && {
            let child = &children[0];
            // A child text block with its own typography needs its own inheritance boundary.
            let child_has_typography = || {
                [
                    "fontFamily",
                    "fontSize",
                    "fontWeight",
                    "fontStyle",
                    "lineHeight",
                    "letterSpacing",
                    "tabSize",
                    "textWrap",
                    "hyphens",
                    "fontFeatureSettings",
                    "fontVariantNumeric",
                    "maxLines",
                    "textOverflow",
                ]
                .into_iter()
                .any(|key| child["properties"]["style"].get(key).is_some())
            };
            let takes_place = || child["properties"]["fixed"] == true || self.is_running(index);

            adds_nothing(child) || (takes_place() && !child_has_typography())
        };

        if merge {
            // A block that holds only inline content is one text node with the block's box.
            let mut text = children.into_iter().next()?;

            // The node is the block's box now, so it is the block's.
            if self.sources
                && let Some(object) = text.as_object_mut()
            {
                object.shift_remove(SOURCE);
            }

            style.remove("display");
            // A link laid out as a block (a flex or grid item, say) keeps its target.
            if self.elements[index].name == "a"
                && let Some(href) =
                    self.elements[index].attribute("href").filter(|href| supported_href(href))
                && let Some(object) = text["properties"].as_object_mut()
            {
                object.entry("href").or_insert_with(|| Value::String(href.to_owned()));
            }
            if !clamp.is_empty() {
                self.clamped.insert(index);
            }
            style.extend(clamp);

            if let Some(object) = text["properties"].as_object_mut() {
                object.insert("style".into(), Value::Object(style));
            }

            return Some((text, trailing_break));
        }

        // A box that holds other boxes has no lines to clamp: its clamp is reported with the
        // other elements that did not take it (see `report_unclamped`). An empty box has no text
        // to clamp either, and its clamp is not reported.
        if children.is_empty() && !clamp.is_empty() {
            self.clamped.insert(index);
        }

        let has_spacing = is_in_flow(computed)
            && ["marginTop", "marginBottom", "paddingTop", "paddingBottom"].into_iter().any(
                |key| style.get(key).and_then(Value::as_f64).is_some_and(|points| points != 0.0),
            );
        // An empty `clear` box still moves what follows below the floats (float.rs).
        let clears = self.floats && is_in_flow(computed) && float::clear(computed).is_some();
        if children.is_empty()
            && left.is_empty()
            && !columns::spans(computed, self.place(index))
            && !has_paint(&style)
            && !has_page_boundary
            && !has_spacing
            && !clears
        {
            return None;
        }

        // A link that is the columns gives its target to the texts in them.
        if container != Container::None
            && self.elements[index].name == "a"
            && let Some(href) =
                self.elements[index].attribute("href").filter(|href| supported_href(href))
        {
            for child in children.iter_mut().filter(|child| child["type"] == "text") {
                if let Some(properties) = child["properties"].as_object_mut() {
                    properties.entry("href").or_insert_with(|| json!(href));
                }
            }
        }

        // An empty block that spans columns ends those above it and starts those below.
        let spans = columns::spans(computed, self.place(index));
        if spans && children.is_empty() && !has_paint(&style) {
            separate_margins(&mut style);
        }

        let mut value = node("view", with_style(style), children);
        match container {
            Container::Columns => {
                self.set_columns(index, &mut value);
                if !left.is_empty() {
                    // A cell's height is only its least.
                    columns::inner(&mut value, computed.display() != "table-cell", left);
                }
            }
            Container::Nested => self.report_nested(index),
            Container::None => {}
        }

        Some((value, trailing_break))
    }

    /// The flex item properties of a child of a flex container.
    fn flex_item(&self, index: usize, style: &mut Map<String, Value>) {
        let Some(parent) = self.elements[index].parent else { return };

        let computed = &self.computed[index];

        match self.style_of(parent).display() {
            "flex" | "inline-flex" => {}
            "grid" | "inline-grid" => {
                if let Some(value) = computed.get("align-self").and_then(grid::align) {
                    style.insert("alignSelf".into(), json!(value));
                }
                return;
            }
            _ => return,
        }

        let grow = computed.get("flex-grow").unwrap_or("0");
        let shrink = computed.get("flex-shrink").unwrap_or("1");
        let basis = computed.get("flex-basis").unwrap_or("auto");
        let basis = match css::length(basis, computed.font_size, self.root_size) {
            Some(Length::Points(points)) => format!("{}pt", round(points)).replace(".0pt", "pt"),
            Some(Length::Percent(percent)) => format!("{percent}%"),
            _ => "auto".to_owned(),
        };
        let basis = if basis == "0pt" { "0".to_owned() } else { basis };

        if (grow, shrink, basis.as_str()) != ("0", "1", "auto") {
            style.insert("flex".into(), Value::String(format!("{grow} {shrink} {basis}")));
        }

        if let Some(value) = computed.get("align-self") {
            style.insert("alignSelf".into(), json!(flex_keyword(value)));
        }

        // In a column the item is no shorter than its content (CSS `min-height: auto`): the
        // column never shrinks it below its lines, also on a page that its part is cut to.
        let column = self.computed[parent]
            .get("flex-direction")
            .is_some_and(|direction| direction.starts_with("column"));
        if column && computed.get("min-height").is_none_or(|least| least == "auto") {
            style.entry("minHeight").or_insert_with(|| json!("auto"));
        }
    }

    /// Page-break and structure properties from the element's CSS and tag.
    fn flags(&self, index: usize, value: &mut Value, name: &str) {
        let computed = &self.computed[index];

        self.forced_break(index, "break-before").set(value);

        if self.avoids_break(index, "break-after")
            || (self.smart_pagination
                && matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "label")
                && computed.get("break-after").is_none())
        {
            set_property(value, "keepWithNext", json!(true));
        }

        if self.avoids_break(index, "break-inside") {
            set_property(value, "keepTogether", json!(true));
        }

        // In a column a fixed box would repeat in each of them.
        let place = self.place(index);
        let repeats = !place.inside || matches!(place.position, Position::Leaves { .. });
        if computed.get("position") == Some("fixed") && repeats {
            set_property(value, "fixed", json!(true));
        }

        let role_now = value["properties"]["role"].as_str();
        let role = match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                // The bookmark and the tag take a heading's text from its own node: a heading
                // whose only content kept its own node (a styled span or paragraph) is that node.
                let lone_text = value["type"] == "view"
                    && value["children"].as_array().is_some_and(|children| {
                        children.len() == 1 && children[0]["type"] == "text"
                    });
                let heading = if lone_text { &mut value["children"][0] } else { &mut *value };

                set_property(heading, "level", json!(name[1..].parse::<u8>().unwrap_or(1)));
                set_property(heading, "role", json!("heading"));
                None
            }
            "p" if value["type"] == "text" => Some("paragraph"),
            // The items carry listItem; PDF/UA needs them inside a list element (L).
            "ul" | "ol" | "menu" if role_now.is_none() && value["type"] == "view" => Some("list"),
            // An li with a block, flex or grid display is one item, laid out as its display says;
            // the engine puts its content in an LBody.
            "li" if role_now.is_none() => Some("listItem"),
            "blockquote" => Some("quote"),
            // Keep the caption at the edge of its own group in the tag tree.
            // Images already provide their own Figure tags and alternative text.
            "section" | "article" | "figure" => Some("section"),
            "figcaption" | "caption" => Some("caption"),
            _ => None,
        };

        if let Some(role) = role {
            set_property(value, "role", json!(role));
        }

        if let Some(id) = self.elements[index].attribute("id").filter(|id| valid_id(id))
            && self.anchor_ids.get(id) == Some(&index)
        {
            set_property(value, "id", json!(id));
        }
    }

    fn list_item(&mut self, index: usize) -> Option<(Value, Break)> {
        let computed = self.computed[index].clone();
        let parent = self.elements[index].parent.map(|parent| self.computed[parent].clone());
        let mut style = box_style(&computed, self.root_size, parent.as_ref());

        style.insert("display".into(), json!("block"));

        let (mut body, trailing_break, left) = self.columns_children(index);
        // Outside columns the break after the last child of an item is not read.
        let place = self.place(index);
        let trailing_break = match place.in_columns && self.container(index) == Container::None {
            true if trailing_break == Break::Next => Break::Next,
            _ => Break::None,
        };

        // The item's text is the lines the clamp counts, when the body is one text.
        if let [text] = body.as_mut_slice()
            && text["type"] == "text"
        {
            let clamp = text_clamp(&computed);

            if !clamp.is_empty() {
                self.clamped.insert(index);
                set_style(text, clamp);
            }
        }

        let kind = computed.get("list-style-type").unwrap_or("disc").to_owned();
        let number = self.item_number(index);
        // `::marker` styles the marker, and its `content` replaces it with text.
        let pseudo = self.pseudo.marker.get(&index);
        let content = pseudo.and_then(|(_, content)| content.clone());
        let marker_style = pseudo.map_or_else(Map::new, |(style, _)| {
            let mut native =
                Native { style: Map::new(), computed: style, root_size: self.root_size };
            text_style(style, Some(&computed), &mut native);
            native.style
        });
        let shape = content.is_none() && matches!(kind.as_str(), "disc" | "circle" | "square");
        let marker = content.clone().or_else(|| {
            let marker = list_marker(&kind)?;
            if shape {
                Some(marker(1))
            } else {
                crate::counters::format_number(number, &kind).map(|text| format!("{text}."))
            }
        });
        let mut children = Vec::new();

        if let Some(marker) = marker.filter(|marker| !marker.is_empty()) {
            let inside = computed.get("list-style-position") == Some("inside");
            if inside && (!shape || self.smart_pagination) {
                let text = if content.is_some() { marker } else { format!("{marker} ") };
                let marker = node("text", with_style(marker_style), vec![Value::String(text)]);
                // A paragraph can compile to a single text node too. Only
                // splice into a run belonging to the list item itself.
                let inline = parts(self.elements, self.before, self.after, index).find_map(
                    |part| match part {
                        Part::Text(text) if text.chars().all(is_collapsible_space) => None,
                        Part::Element(i) => match self.style_of(i).display() {
                            "none" => None,
                            "inline"
                                if self.elements[i].children.is_empty()
                                    && self.before[i].is_none()
                                    && self.after[i].is_none()
                                    && !self.elements[i].is_image()
                                    && self.control_kind(i).is_none()
                                    && self.elements[i].name != "br" =>
                            {
                                None
                            }
                            display => Some(!is_block(display) || display == "inline-block"),
                        },
                        _ => Some(true),
                    },
                );
                if inline == Some(true)
                    && let Some(first) = body.first_mut()
                    && first["type"] == "text"
                    && let Some(runs) = first.get_mut("children").and_then(Value::as_array_mut)
                {
                    runs.insert(0, marker);
                } else {
                    // A leading block starts below the marker's anonymous line.
                    body.insert(0, marker);
                }
            } else {
                // The absolutely positioned marker alone gives the item no
                // height. Reserve its line even when there is no body text.
                if body.is_empty() {
                    style
                        .entry("minHeight")
                        .or_insert_with(|| json!(round(line_height(&computed))));
                }
                let rtl = computed.get("direction") == Some("rtl");
                let start = if rtl { "right" } else { "left" };
                let padding = if rtl { "padding-right" } else { "padding-left" };
                let indent = parent
                    .as_ref()
                    .and_then(|parent| parent.get(padding))
                    .and_then(|value| css::length(value, computed.font_size, self.root_size))
                    .map_or(30.0, |length| match length {
                        Length::Points(points) => points,
                        _ => 30.0,
                    });
                let marker_computed = pseudo.map_or(&computed, |(style, _)| style);
                let size = marker_computed.font_size;
                let mut label = Map::new();
                let mut properties;

                label.insert("position".into(), json!("absolute"));

                if shape {
                    // As browsers do, a bullet is a shape about a third of an em across, centred on
                    // the x-height of the first line, seven tenths of an em before the content.
                    let line = line_height(&computed);
                    let diameter = if inside {
                        // Blink snaps the diameter to whole CSS pixels.
                        (size / 0.75 / 3.0).floor().max(1.0) * 0.75
                    } else {
                        round(size * 0.32)
                    };
                    let color = marker_computed.get("color").unwrap_or("#000000").to_owned();

                    let offset = if inside {
                        // Shape markers occupy space only on the first line. Drawing
                        // them as geometry keeps bullets out of the extracted text.
                        if let Some(first) =
                            body.first_mut().filter(|first| first["type"] == "text")
                        {
                            set_style(
                                first,
                                Map::from_iter([(
                                    "textIndent".into(),
                                    json!(round(diameter + size + 0.75)),
                                )]),
                            );
                        } else {
                            body.insert(
                                0,
                                node(
                                    "view",
                                    with_style(Map::from_iter([(
                                        "height".into(),
                                        json!(round(line)),
                                    )])),
                                    Vec::new(),
                                ),
                            );
                        }
                        0.0
                    } else {
                        -(size * 0.7) - diameter
                    };
                    label.insert(start.into(), json!(round(offset)));
                    label.insert(
                        "top".into(),
                        json!(round(
                            (line - diameter) / 2.0 + if inside { 0.0 } else { size * 0.09 }
                        )),
                    );
                    label.insert("width".into(), json!(diameter));
                    label.insert("height".into(), json!(diameter));

                    match kind.as_str() {
                        "circle" => {
                            label.insert(
                                "borderWidth".into(),
                                Value::String(format!("{} solid {color}", round(size * 0.06))),
                            );
                            label.insert("borderRadius".into(), json!(diameter / 2.0));
                        }
                        "square" => {
                            label.insert("backgroundColor".into(), Value::String(color));
                        }
                        _ => {
                            label.insert("backgroundColor".into(), Value::String(color));
                            label.insert("borderRadius".into(), json!(diameter / 2.0));
                        }
                    }

                    properties = with_style(label);
                    properties.insert("role".into(), json!("artifact"));
                    children.push(node("view", properties, Vec::new()));
                } else {
                    // Align the label to the inner edge of the logical start gutter.
                    label.insert(start.into(), json!(round(-indent.max(size))));
                    label.insert("top".into(), json!(0));
                    label.insert("width".into(), json!(round(indent.max(size))));
                    label.extend(marker_style);
                    label.insert("textAlign".into(), json!(if rtl { "left" } else { "right" }));
                    properties = with_style(label);
                    properties.insert("role".into(), json!("label"));
                    // As in Chromium, the marker ends with a space of its own font, kept at the
                    // end of the right-aligned line as a no-break space.
                    let text = if content.is_some() {
                        let kept = marker.trim_end().len();
                        format!("{}{}", &marker[..kept], "\u{a0}".repeat(marker.len() - kept))
                    } else {
                        format!("{marker}\u{a0}")
                    };
                    children.push(node("text", properties, vec![Value::String(text)]));
                }
            }
        }

        let mut body_properties =
            with_style([("display".to_owned(), json!("block"))].into_iter().collect());

        body_properties.insert("role".into(), json!("listBody"));
        let mut body = node("view", body_properties, body);
        // The marker stays outside the columns, which are the item's content.
        match self.container(index) {
            Container::Columns => {
                self.set_columns(index, &mut body);
                // The item's height is the columns'.
                if style.contains_key("height") {
                    set_style(&mut body, Map::from_iter([("height".into(), json!("100%"))]));
                }
                if !left.is_empty() {
                    columns::inner(&mut body, true, left);
                }
            }
            Container::Nested => self.report_nested(index),
            Container::None => {}
        }
        children.push(body);

        let mut properties = with_style(style);

        properties.insert("role".into(), json!("listItem"));

        Some((node("view", properties, children), trailing_break))
    }

    /// The signed ordinal after applying the list direction and any resets.
    fn item_number(&self, index: usize) -> i32 {
        self.list_numbers.get_or_init(|| list_numbers(self.elements, self.computed))[index]
    }

    /// A CSS grid, laid out by the engine's own grid, or by the emulation when it asks for what
    /// the native grid does not read; the emulation says so.
    fn grid(&mut self, index: usize) -> Option<Value> {
        let computed = self.computed[index].clone();
        let parent = self.elements[index].parent.map(|parent| self.computed[parent].clone());
        let mut style = box_style(&computed, self.root_size, parent.as_ref());
        let (mut items, _) = self.block_children(index);

        // The engine lays the grid out unless it asks for what the native grid does not read.
        let native = grid::native(&computed, computed.font_size, self.root_size).and_then(|grid| {
            if items.len() > grid::MAXIMUM_ITEMS {
                return Err(format!("it has more than {} items", grid::MAXIMUM_ITEMS));
            }
            match items.iter().find_map(|item| item["properties"][PLACE].as_str()) {
                Some(reason) => Err(reason.to_owned()),
                None => Ok(grid),
            }
        });
        match native {
            Ok(grid) => {
                style.extend(grid);
                for item in &mut items {
                    let Some(properties) = item["properties"].as_object_mut() else { continue };
                    properties.shift_remove(SPAN);
                    if let Some(Value::Object(place)) = properties.shift_remove(PLACE) {
                        set_style(item, place);
                    }
                }
                Some(node("view", with_style(style), items))
            }
            Err(reason) => {
                self.diagnostics.warn(
                    "html-grid-fallback",
                    format!("a grid is laid out as rows of its column tracks: {reason}"),
                    "Use numbered lines, areas and tracks of a fixed count (no subgrid, masonry, \
                     named lines or repeat(auto-fill | auto-fit)); see docs/html.md.",
                );
                for item in &mut items {
                    if let Some(properties) = item["properties"].as_object_mut() {
                        properties.shift_remove(PLACE);
                    }
                }
                self.emulated_grid(&computed, style, items)
            }
        }
    }

    /// A CSS grid with explicit columns, as rows of items in proportion to the column tracks:
    /// the grids the native grid does not lay out.
    fn emulated_grid(
        &mut self,
        computed: &Computed,
        mut style: Map<String, Value>,
        items: Vec<Value>,
    ) -> Option<Value> {
        let tracks = grid_tracks(computed.get("grid-template-columns").unwrap_or("none"));
        let gap = |name: &str| match computed
            .get(name)
            .and_then(|value| css::length(value, computed.font_size, self.root_size))
        {
            Some(Length::Points(points)) => round(points),
            _ => 0.0,
        };
        let (row_gap, column_gap) = (gap("row-gap"), gap("column-gap"));
        // Rows sized in points keep their height; auto, fr and others size to their content.
        let row_heights: Vec<Option<f32>> = computed
            .get("grid-template-rows")
            .map(|value| {
                track_tokens(value)
                    .iter()
                    .map(|token| match css::length(token, computed.font_size, self.root_size) {
                        Some(Length::Points(points)) if points >= 0.0 => Some(round(points)),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();

        style.insert("display".into(), json!("flex"));
        style.insert("flexDirection".into(), json!("column"));

        if row_gap > 0.0 {
            style.insert("gap".into(), json!(row_gap));
        }

        let columns = tracks.len().max(1);
        let mut shared = false;
        let mut items = items.into_iter().peekable();
        let mut rows: Vec<Value> = Vec::new();

        // The items are moved into their rows, each taking the tracks it spans; one that does not
        // fit in what is left of a row starts the next, as auto-placement does.
        while items.peek().is_some() {
            let mut cells: Vec<Value> = Vec::new();
            let mut used = 0;
            while let Some(item) = items.peek() {
                let span =
                    (item["properties"][SPAN].as_u64().unwrap_or(1) as usize).clamp(1, columns);
                if used > 0 && used + span > columns {
                    break;
                }
                let mut item = items.next().expect("peeked");
                if let Some(properties) = item["properties"].as_object_mut() {
                    properties.shift_remove(SPAN);
                }
                set_style(&mut item, spanned_track(&tracks[used..used + span], column_gap));
                // An item alone in a content-sized track shares the track's width with the
                // same track in every other row, measured by the engine.
                if span == 1
                    && is_content_track(&tracks[used])
                    && matches!(item["type"].as_str(), Some("view" | "text"))
                    && used <= usize::from(u8::MAX)
                {
                    set_property(&mut item, "sharedColumn", json!(used));
                    shared = true;
                }
                cells.push(item);
                used += span;
                if used == columns {
                    break;
                }
            }
            // A row the items do not fill keeps its empty tracks, so its items keep their width.
            if used < columns {
                let filler = spanned_track(&tracks[used..], column_gap);
                cells.push(node("view", with_style(filler), Vec::new()));
            }
            let mut row = Map::new();

            row.insert("flexDirection".into(), json!("row"));

            if let Some(Some(height)) = row_heights.get(rows.len()) {
                row.insert("height".into(), json!(height));
            }

            if column_gap > 0.0 {
                row.insert("gap".into(), Value::String(format!("0 {column_gap}")));
            }

            rows.push(node("view", with_style(row), cells));
        }

        let mut properties = with_style(style);
        if shared && rows.len() > 1 {
            properties.insert("sharedColumns".into(), json!(true));
        } else if shared {
            for cell in rows.iter_mut().flat_map(|row| row["children"].as_array_mut()).flatten() {
                if let Some(properties) = cell["properties"].as_object_mut() {
                    properties.shift_remove("sharedColumn");
                }
            }
        }

        Some(node("view", properties, rows))
    }

    /// A table as a column of rows: header rows repeat on each page, columns share the width in
    /// proportion to their longest content, and collapsed borders are drawn once.
    fn table(&mut self, index: usize) -> Option<Value> {
        let computed = self.computed[index].clone();
        let parent = self.elements[index].parent.map(|parent| self.computed[parent].clone());
        let mut style = box_style(&computed, self.root_size, parent.as_ref());
        let collapse = computed.get("border-collapse") == Some("collapse");
        // In the collapsed model padding belongs to cells only (CSS 2.1 §17.6.2).
        if collapse {
            style.retain(|name, _| !name.starts_with("padding"));
        }
        let mut rows: Vec<(usize, bool)> = Vec::new();
        let mut caption = None;

        // A footer group is drawn after the body rows wherever the markup puts it, as HTML
        // allows a tfoot before the tbody.
        let mut footer_rows = Vec::new();

        for child in self.element_children(index) {
            match self.style_of(child).display() {
                "table-row" => rows.push((child, false)),
                "table-header-group" | "table-row-group" | "table-footer-group" => {
                    let display = self.style_of(child).display();
                    let header = display == "table-header-group";
                    let target =
                        if display == "table-footer-group" { &mut footer_rows } else { &mut rows };

                    for row in self.element_children(child) {
                        if self.style_of(row).display() == "table-row" {
                            target.push((row, header));
                        }
                    }
                }
                "table-caption" | "block" if self.elements[child].name == "caption" => {
                    caption = Some(child)
                }
                _ => {}
            }
        }
        // Footer rows repeat under the last row on every page (`repeatAtFoot`), as Chromium
        // draws a tfoot.
        let footer_start = rows.len();
        rows.extend(footer_rows);

        let cells: Vec<Vec<usize>> = rows
            .iter()
            .map(|(row, _)| {
                self.element_children(*row)
                    .into_iter()
                    .filter(|cell| self.style_of(*cell).display() == "table-cell")
                    .collect()
            })
            .collect();
        let grid = if cells.iter().flatten().any(|cell| row_span(&self.elements[*cell]) != 1) {
            match TableGrid::place(&rows, &cells, self.elements) {
                Ok(grid) => grid,
                Err(reason) => {
                    self.diagnostics.error(
                        "html-table-grid",
                        reason.into(),
                        "Check the table row and column spans.",
                    );
                    return None;
                }
            }
        } else {
            None
        };
        let columns = grid.as_ref().map_or_else(
            || {
                cells
                    .iter()
                    .map(|row| row.iter().map(|cell| span(&self.elements[*cell])).sum::<usize>())
                    .max()
                    .unwrap_or(0)
            },
            |grid| grid.columns,
        );

        if columns == 0 {
            return None;
        }

        // Each column's share: a stated width, or the largest content size
        // estimate among the cells that span only this column.
        let mut weights = vec![1.0_f32; columns];
        let mut fixed = vec![None; columns];
        let mut width_hints = vec![None; columns];
        // The width in points of each column, its cell's padding and border in it: a `col`
        // element's is the column's whole, a cell's is known once the cell is built.
        let mut column_widths: Vec<Option<f32>> = vec![None; columns];
        let mut stating_cells: Vec<Option<usize>> = vec![None; columns];
        // A fixed layout (CSS 2 §17.5.2.1), which needs a table width: the columns take the widths
        // of the `col` elements and of the cells of the first row, and share the rest equally.
        let fixed_layout = computed.get("table-layout") == Some("fixed")
            && computed.get("width").is_some_and(|width| width != "auto");

        // A `col` element's width is its column's, as a cell's in the first row.
        let mut column = 0;
        for child in self.element_children(index) {
            let element = &self.elements[child];
            let cols = match element.name.as_str() {
                "col" => vec![child],
                "colgroup" => {
                    let cols: Vec<usize> = self
                        .element_children(child)
                        .into_iter()
                        .filter(|col| self.elements[*col].name == "col")
                        .collect();
                    if cols.is_empty() {
                        column += col_span(element);
                        continue;
                    }
                    cols
                }
                _ => continue,
            };
            for col in cols {
                let spans = col_span(&self.elements[col]);
                let width = self.computed[col]
                    .get("width")
                    .and_then(|value| {
                        css::length(value, self.computed[col].font_size, self.root_size)
                    })
                    .or_else(|| {
                        self.elements[col].attribute("width").and_then(css::cell_width_hint)
                    })
                    .filter(|width| !matches!(width, Length::Auto));
                let end = (column + spans).min(columns);
                for slot in column..end {
                    fixed[slot] = fixed[slot].or(width);
                    if let Some(Length::Points(points)) = fixed[slot] {
                        column_widths[slot] = Some(points);
                    }
                }
                column += spans;
            }
        }

        for (row_index, row) in cells.iter().enumerate() {
            let mut column = 0;
            if fixed_layout && row_index > 0 {
                break;
            }

            for (cell_index, cell) in row.iter().enumerate() {
                let spans = span(&self.elements[*cell]);
                if let Some(grid) = &grid {
                    column = grid.rows[row_index][cell_index].column;
                }

                if spans == 1 && column < columns {
                    if !fixed_layout {
                        let length =
                            self.table_content_weight(*cell, self.style_of(*cell).font_size);
                        weights[column] = weights[column].max(length);
                    }

                    let width =
                        |value| css::length(value, self.computed[*cell].font_size, self.root_size);
                    let element = &self.elements[*cell];
                    // A width that a `col` element set is kept.
                    let unset = fixed[column].is_none();
                    if unset && let Some(value) = self.computed[*cell].get("width").and_then(width)
                    {
                        fixed[column] = Some(value);
                        stating_cells[column] = Some(*cell);
                    } else if unset
                        && matches!(element.name.as_str(), "td" | "th")
                        && let Some(value) =
                            element.attribute("width").and_then(css::cell_width_hint)
                    {
                        width_hints[column] = Some(value);
                        stating_cells[column] = Some(*cell);
                    }
                }

                column += spans;
            }
        }

        let grid_tracks = grid.as_ref().map(|_| {
            fixed
                .iter()
                .zip(&width_hints)
                .zip(&weights)
                .map(|((width, hint), weight)| match width.or(*hint) {
                    Some(Length::Points(points)) => Value::String(format!("{}pt", round(points))),
                    Some(Length::Percent(percent)) => Value::String(format!("{percent}%")),
                    Some(Length::Auto) | None => json!(round(*weight)),
                })
                .collect::<Vec<_>>()
        });
        let widths: Vec<Option<Value>> = fixed
            .into_iter()
            .zip(width_hints)
            .map(|(css, hint)| match css.or(hint) {
                Some(Length::Points(points)) => Some(json!(round(points))),
                Some(Length::Percent(percent)) => Some(Value::String(format!("{percent}%"))),
                Some(Length::Auto) | None => None,
            })
            .collect();
        // A `table-layout: auto` table whose columns are sized by their content, or by widths
        // stated in points (`columnWidth`), leaves the columns to the engine's automatic table
        // layout, as Chromium sizes them. Stated percentages in a table with a width, and stated
        // widths in one with `rowspan`, keep the shared widths estimated here.
        let unstated = widths.iter().all(Option::is_none);
        let in_points = grid.is_none() && widths.iter().flatten().all(Value::is_number);
        // A table without a width takes the one its percentages ask for (`columnShare`). A cell
        // over both such a column and another has no size the engine can state, but for one over
        // the whole table, such as its title, which is as wide as its row.
        let share = |column: usize| {
            widths.get(column).is_some_and(|w| w.as_ref().is_some_and(Value::is_string))
        };
        let shared_out = grid.is_none()
            && !in_points
            && computed.get("width").is_none_or(|width| width == "auto")
            && cells.iter().all(|row| {
                let mut column = 0;
                row.iter().all(|cell| {
                    let first = column;
                    column += span(&self.elements[*cell]);
                    (first == 0 && column >= columns)
                        || (first..column.min(columns)).all(|column| share(column) == share(first))
                })
            });
        let auto_columns = !fixed_layout
            && columns <= usize::from(u8::MAX) + 1
            && (unstated || in_points || shared_out);
        let rtl = computed.get("direction") == Some("rtl");
        let leading = if rtl { 1 } else { 3 };
        let trailing = if rtl { 3 } else { 1 };
        let row_count = rows.len();
        // Index the starts of cells, not the slots covered by their spans.
        let mut starts = HashMap::new();
        if collapse {
            remove_frame(&mut style);
            for (y, row) in cells.iter().enumerate() {
                let mut x = 0;
                for (i, &cell) in row.iter().enumerate() {
                    if let Some(grid) = &grid {
                        x = grid.rows[y][i].column;
                    }
                    starts.insert((y, x), cell);
                    x += span(&self.elements[cell]);
                }
            }
        }
        let mut native_rows = Vec::new();
        // In the separated border model, cells are spaced apart by border-spacing (2px by default).
        let spacing = if collapse {
            0.0
        } else {
            let first = computed
                .get("border-spacing")
                .and_then(|value| value.split_whitespace().next())
                .unwrap_or("2px");

            match css::length(first, computed.font_size, self.root_size) {
                Some(Length::Points(points)) => round(points),
                _ => 1.5,
            }
        };

        if let Some(caption) = caption
            && let Some((mut value, _)) = self.block(caption)
        {
            // The engine reads the children of a table's rows as cells, and columns are neither.
            columns::inner(&mut value, true, Vec::new());
            set_property(&mut value, "role", json!("caption"));
            native_rows.push(value);
        }

        let mut grid_rows = Vec::new();
        let mut grid_end = 0;
        for (row_index, ((row, header), row_cells)) in rows.iter().zip(&cells).enumerate() {
            if nodes_spent() {
                break;
            }
            let row_computed = self.computed[*row].clone();
            let mut row_style = box_style(&row_computed, self.root_size, Some(&computed));

            // A row has no padding or margins, and a border only in the collapsed model, where
            // its cells own it (CSS 2.1 §17.6, CSS Tables 3 §3).
            row_style.retain(|name, _| !name.starts_with("padding") && !name.starts_with("margin"));
            remove_frame(&mut row_style);
            least_height(&mut row_style);
            let direction = if rtl { "row-reverse" } else { "row" };
            row_style.insert("flexDirection".into(), json!(direction));

            if spacing > 0.0 && grid.is_none() {
                row_style.insert("gap".into(), Value::String(format!("0 {spacing}")));
                row_style.insert("paddingHorizontal".into(), json!(spacing));
                row_style.insert("marginTop".into(), json!(spacing));
            }

            let mut column = 0;
            let mut native_cells = Vec::new();

            grid_end = grid_end.max(row_index + 1);
            for (cell_index, cell) in row_cells.iter().enumerate() {
                let spans = span(&self.elements[*cell]);
                let position = grid.as_ref().map(|grid| &grid.rows[row_index][cell_index]);
                if let Some(position) = position {
                    column = position.column;
                    grid_end = grid_end.max(row_index + position.height);
                }
                let mut value = self.cell(*cell)?;
                if let Some(style) =
                    value["properties"].get_mut("style").and_then(Value::as_object_mut)
                {
                    least_height(style);
                }
                if collapse {
                    let end = row_index + position.map_or(1, |p| p.height);
                    let right = column + spans;
                    let mut edges = Map::new();
                    let current = &self.computed[*cell];
                    let last = &self.computed[rows[end - 1].0];
                    let next_row = rows.get(end).map(|(row, _)| &self.computed[*row]);
                    let neighbour = |y, x| starts.get(&(y, x)).map(|&id| &self.computed[id]);
                    // The upper or leading cell owns a shared edge. Resolve both sides
                    // before discarding the other copy, including one-sided rules.
                    for (side, outer, adjacent, row, other_row) in [
                        (0, row_index == 0, None, Some(&row_computed), None),
                        (
                            trailing,
                            right == columns,
                            neighbour(row_index, right),
                            (right == columns).then_some(&row_computed),
                            None,
                        ),
                        (2, end == row_count, neighbour(end, column), Some(last), next_row),
                        (leading, column == 0, None, (column == 0).then_some(&row_computed), None),
                    ] {
                        if !outer && (side == 0 || side == leading) {
                            continue;
                        }
                        let opposite = (side + 2) % 4;
                        let candidates = [
                            (Some(current), side),
                            (adjacent, opposite),
                            (row, side),
                            (other_row, opposite),
                            (outer.then_some(&computed), side),
                        ];
                        if let Some(edge) = collapsed_edge(candidates, self.root_size) {
                            edges.insert(BORDERS[side].into(), edge);
                        }
                    }
                    if let Some(style) =
                        value["properties"].get_mut("style").and_then(Value::as_object_mut)
                    {
                        remove_frame(style);
                    }
                    set_style(&mut value, edges);
                }
                let mut size = Map::new();

                if let Some(position) = position {
                    if position.height > 1 {
                        set_property(&mut value, "rowSpan", json!(position.height));
                    }
                    if let Some(style) =
                        value["properties"].get_mut("style").and_then(Value::as_object_mut)
                    {
                        style.remove("width");
                        // A grid cell keeps its column at least as wide as its longest word.
                        style.entry("minWidth").or_insert_with(|| json!("auto"));
                    }
                } else if fixed_layout && unstated && collapse {
                    // A colspan covers complete tracks, including padding and
                    // borders. A flex ratio would divide only the spare space.
                    // The leading cell owns an extra border. Exclude that
                    // border from the track area and give it back to that cell.
                    if column == 0
                        && let Some(width) = value["properties"]["style"][BORDERS[leading]]
                            .as_str()
                            .and_then(|v| v.split_whitespace().next()?.parse::<f32>().ok())
                    {
                        let padding = if rtl { "paddingRight" } else { "paddingLeft" };
                        let margin = if rtl { "marginRight" } else { "marginLeft" };
                        row_style.insert(padding.into(), json!(width));
                        size.insert(margin.into(), json!(-width));
                        size.insert("flex".into(), json!("1 0 auto"));
                    }
                    let percent = 100.0 * spans.min(columns) as f64 / columns as f64;
                    size.insert("width".into(), json!(format!("{percent}%")));
                    size.insert("boxSizing".into(), json!("border-box"));
                    size.insert("minWidth".into(), json!(0));
                } else if spans == 1
                    && !auto_columns
                    && let Some(width) = &widths[column.min(columns - 1)]
                {
                    size.insert("width".into(), width.clone());
                    // An automatic column's percentage sizes the entire track.
                    // Adding cell padding outside it steals room from its neighbours.
                    if !fixed_layout && width.is_string() {
                        size.insert("boxSizing".into(), json!("border-box"));
                    }
                    // As in Chromium, a stated width is the least of an automatic table's
                    // column: content that cannot be narrower, such as a table of a set
                    // width, widens it.
                    if !fixed_layout && value["properties"]["style"].get("minWidth").is_none() {
                        size.insert("minWidth".into(), json!("auto"));
                    }
                } else {
                    let weight: f32 =
                        (column..(column + spans).min(columns)).map(|column| weights[column]).sum();

                    size.insert("flex".into(), Value::String(format!("{} 1 0", round(weight))));
                    // As in a browser's automatic table layout, a shared column is never
                    // narrower than its longest word; in a fixed layout the word passes it.
                    if value["properties"]["style"].get("minWidth").is_none() {
                        let least = if fixed_layout { json!(0) } else { json!("auto") };
                        size.insert("minWidth".into(), least);
                    }
                    if auto_columns {
                        set_property(&mut value, "sharedColumn", json!(column));
                        if spans == 1
                            && let Some(share) = widths[column.min(columns - 1)]
                                .as_ref()
                                .and_then(Value::as_str)
                                .and_then(|share| share.strip_suffix('%')?.parse::<f32>().ok())
                                .map(|share| round(share.min(100.0)))
                                // One that rounds to nothing is no share.
                                .filter(|share| *share > 0.0)
                        {
                            set_property(&mut value, "columnShare", json!(share));
                        }
                        if spans == 1
                            && let Some(width) =
                                widths[column.min(columns - 1)].as_ref().and_then(Value::as_f64)
                        {
                            // A stated width is of the content box of the cell that states it,
                            // unless that says `border-box`; the column is the cell's whole box.
                            let slot = &mut column_widths[column.min(columns - 1)];
                            if stating_cells[column.min(columns - 1)] == Some(*cell) {
                                let border_box =
                                    self.computed[*cell].get("box-sizing") == Some("border-box");
                                let edges = if border_box { 0.0 } else { horizontal_edges(&value) };
                                *slot = Some(width as f32 + edges);
                            }
                            let width = slot.unwrap_or(width as f32);
                            set_property(&mut value, "columnWidth", json!(round(width)));
                        }
                    }
                }

                set_style(&mut value, size);
                native_cells.push(value);
                column += spans;
            }

            // A cell height is a minimum for the entire row. Keep that
            // minimum on the row so pagination consumes it once, including
            // the vertical edges of content-box cells, across fragments.
            if !self.smart_pagination && grid.is_none() && !collapse {
                for cell in &mut native_cells {
                    let style = &mut cell["properties"]["style"];
                    if let Some(mut height) = style["minHeight"].as_f64() {
                        if style["boxSizing"] == "content-box" {
                            if ["paddingTop", "paddingBottom"].iter().any(|k| style[*k].is_string())
                            {
                                continue;
                            }
                            for side in ["paddingTop", "paddingBottom", "borderTop", "borderBottom"]
                            {
                                height += style[side]
                                    .as_f64()
                                    .or_else(|| {
                                        style[side]
                                            .as_str()?
                                            .split_whitespace()
                                            .next()?
                                            .parse()
                                            .ok()
                                    })
                                    .unwrap_or(0.);
                            }
                        }
                        let current =
                            row_style.get("minHeight").and_then(Value::as_f64).unwrap_or(0.);
                        row_style.insert("minHeight".into(), json!(height.max(current)));
                        if let Some(style) = style.as_object_mut() {
                            style.remove("minHeight");
                        }
                    }
                }
            }
            let mut properties = with_style(row_style);

            properties.insert("role".into(), json!("row"));

            let footer = row_index >= footer_start;
            if *header && grid.is_none() {
                properties.insert("fixed".into(), json!(true));
                // Chromium does not leave a header alone at the foot of a page.
                properties.insert("keepWithNext".into(), json!(true));
            }
            if footer && grid.is_none() {
                properties.insert("repeatAtFoot".into(), json!(true));
            }

            // Header and footer rows repeat on every page, so each moves whole, as Chromium
            // never splits them.
            if *header || footer {
                properties.insert("wrap".into(), json!(false));
            } else if self.avoids_break(*row, "break-inside") {
                // An ordinary row taller than a page still has to fragment.
                properties.insert("keepTogether".into(), json!(true));
            }

            let mut native_row = node("view", properties, native_cells);

            columns::report_page_breaks(&self.computed[*row], self.place(*row), self.diagnostics);
            self.mark(*row, &mut native_row);
            if let Some(tracks) = &grid_tracks {
                grid_rows.push(native_row);
                if row_index + 1 == grid_end {
                    let mut group = Map::new();
                    if spacing > 0.0 {
                        group.insert("gap".into(), json!(spacing));
                        group.insert("paddingHorizontal".into(), json!(spacing));
                        group.insert("marginTop".into(), json!(spacing));
                    }
                    let mut properties = with_style(group);
                    properties.insert("wrap".into(), json!(false));
                    properties.insert("tableColumns".into(), Value::Array(tracks.clone()));
                    if *header {
                        properties.insert("fixed".into(), json!(true));
                        properties.insert("keepWithNext".into(), json!(true));
                    }
                    if footer {
                        properties.insert("repeatAtFoot".into(), json!(true));
                    }
                    // The rows a span joins are one row the compiler makes, for their row group
                    // (or the table, for rows directly under it).
                    let mut joined = node("view", properties, std::mem::take(&mut grid_rows));

                    self.mark(self.elements[*row].parent.unwrap_or(index), &mut joined);
                    native_rows.push(joined);
                }
            } else {
                native_rows.push(native_row);
            }
        }

        style.insert("display".into(), json!("block"));

        if spacing > 0.0 {
            style.insert("paddingBottom".into(), json!(spacing));
        }

        let element_is_table = self.elements[index].name == "table";
        // The groups of joined rows of a table with stated widths or a fixed layout share its
        // columns too, at the width the table had without that: the engine measures them once.
        let placed = !matches!(computed.get("position"), Some("absolute" | "fixed"));
        let sized = style.get("width").is_some_and(|width| width != "auto");
        let shares = grid.is_some() && !auto_columns && (sized || (element_is_table && placed));
        // A flex item is as wide as its content by itself, and its container places it: there such
        // a table is a box of its own, with the margins and the alignment it states, and only
        // needs its room as the most it takes. A flex column that stretches its items makes the
        // table as wide as itself. A float is as wide as its content too, but does not give way
        // to its own margins: the box that holds it floats, no wider than its room with them.
        let flex_parent =
            parent.as_ref().filter(|parent| matches!(parent.display(), "flex" | "inline-flex"));
        let stretched_item = flex_parent.is_some_and(|parent| {
            parent.get("flex-direction").is_some_and(|way| way.starts_with("column"))
                && parent
                    .get("align-items")
                    .is_none_or(|align| matches!(align, "normal" | "stretch"))
                && !["margin-left", "margin-right"]
                    .iter()
                    .any(|side| computed.get(side) == Some("auto"))
        });
        let floats = computed.get("float").is_some_and(|side| side != "none");
        let loose = grid.is_some() && element_is_table && placed && !sized;
        // A share of the width of the box around the float would be one of the holder's there.
        let limited = ["minWidth", "maxWidth"].iter().any(|limit| {
            style.get(*limit).and_then(Value::as_str).is_some_and(|limit| limit.ends_with('%'))
        });
        let floated = loose && floats && flex_parent.is_none() && !limited;
        let placed_by_parent =
            loose && !stretched_item && !floated && (floats || flex_parent.is_some());
        let stretches = loose && !placed_by_parent && !floated && (shares || stretched_item);

        // An automatic table without a width is as wide as its content, as a browser sizes it,
        // up to the room it has: it sits in a column that does not stretch it, aligned by its
        // auto margins, and the column takes its vertical margins so they still collapse. Only
        // a <table> is held so: the column would take the role another element (a list laid out
        // as a table) gives its box.
        let fits = (auto_columns || floated)
            && element_is_table
            && computed.get("width").is_none_or(|width| width == "auto")
            && !sized
            && placed
            && !placed_by_parent
            && !stretches;
        let mut holder = Map::new();
        // A margin at its side that is not automatic would push a table that takes all its room
        // out of it: a box that takes the margins leaves it the room between them. Automatic ones
        // stay with the table, and place one that a maximum width keeps narrower.
        let held = (stretches || (fits && grid.is_some() && !floated))
            && ["marginLeft", "marginRight"].iter().any(|side| {
                style
                    .get(*side)
                    .is_some_and(|margin| margin != "auto" && margin.as_f64() != Some(0.0))
            });
        if held {
            for side in ["marginTop", "marginRight", "marginBottom", "marginLeft"] {
                if let Some(margin) = style.remove(side) {
                    if margin == "auto" {
                        style.insert(side.into(), margin);
                    } else {
                        holder.insert(side.into(), margin);
                    }
                }
            }
        }
        if loose && style.remove("width").is_some() && !stretches {
            // `width: auto` gives no size. Without another one, the edges of the table stay
            // inside the most it takes.
            let sizes = ["minWidth", "maxWidth", "height", "minHeight", "maxHeight"];
            if !sizes.iter().any(|size| style.contains_key(*size)) {
                style.remove("boxSizing");
            }
        }
        if stretches {
            // The table's own border and padding stay inside its room.
            style.insert("boxSizing".into(), json!("border-box"));
            style.insert("width".into(), json!("100%"));
        }
        if placed_by_parent {
            style.entry("maxWidth").or_insert_with(|| json!("100%"));
        }
        if floated {
            for (side, inside) in [("marginLeft", "paddingLeft"), ("marginRight", "paddingRight")] {
                let Some(margin) = style.remove(side).filter(|margin| margin != "auto") else {
                    continue;
                };
                // No padding is negative: such a margin only moves the box.
                let outside = margin.as_f64().is_some_and(|points| points < 0.0)
                    || margin.as_str().is_some_and(|text| text.starts_with('-'));
                holder.insert((if outside { side } else { inside }).into(), margin);
            }
            holder.insert("maxWidth".into(), json!("100%"));
        }
        if fits {
            for side in ["marginTop", "marginBottom"] {
                if let Some(margin) = style.remove(side) {
                    holder.insert(side.into(), margin);
                }
            }
            let auto = |side: &str| computed.get(side) == Some("auto");
            let align = match (auto("margin-left"), auto("margin-right")) {
                (true, true) => "center",
                (true, false) => "flex-end",
                _ => "flex-start",
            };
            holder.insert("display".into(), json!("flex"));
            // A float finds its width from its content, before a share of that width means
            // anything to the table in it: there the table gives way as an item of a row.
            let (direction, align) =
                if floated { ("row", "flex-start") } else { ("column", align) };
            holder.insert("flexDirection".into(), json!(direction));
            style.insert("alignSelf".into(), json!(align));
            // Fit-content stops at the room the column has.
            style.entry("maxWidth").or_insert_with(|| json!("100%"));
        }

        let mut properties = with_style(style);

        properties.insert("role".into(), json!("table"));
        if auto_columns || shares {
            properties.insert("autoTableColumns".into(), json!(true));
        }

        let table = node("view", properties, native_rows);
        Some(if fits || held { node("view", with_style(holder), vec![table]) } else { table })
    }

    fn cell(&mut self, cell: usize) -> Option<Value> {
        let element = &self.elements[cell];
        let header = element.name == "th";
        let column_span = span(element);
        let header_id = header
            .then(|| element.attribute("id"))
            .flatten()
            .filter(|name| {
                (1..=64).contains(&name.len())
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
            })
            .map(str::to_owned);
        let headers = element
            .attribute("headers")
            .map(|value| value.split_ascii_whitespace().map(str::to_owned).collect::<Vec<_>>())
            .filter(|names| !names.is_empty());
        let header_scope = if header {
            match element.attribute("scope") {
                Some("row" | "rowgroup") => Some("row"),
                Some("col" | "colgroup") => Some("column"),
                _ => None,
            }
        } else {
            None
        };
        let mut value = match self.plain_block(cell, "block") {
            Some((value, _)) => value,
            None => {
                let style = self.block_style(cell);
                node("view", with_style(style), Vec::new())
            }
        };

        // A cell's content sits in the middle of its row unless it asks for the top or bottom.
        let align = match self.computed[cell].get("vertical-align").unwrap_or("middle") {
            "top" | "baseline" | "text-top" => None,
            "bottom" | "text-bottom" => Some("flex-end"),
            _ => Some("center"),
        };

        // A cell aligns its columns whole.
        columns::inner(&mut value, false, Vec::new());

        if let Some(align) = align {
            value = middle(value, align);
        }

        set_property(&mut value, "role", json!(if header { "headerCell" } else { "cell" }));

        if let Some(scope) = header_scope {
            set_property(&mut value, "headerScope", json!(scope));
        }
        if column_span > 1 {
            set_property(&mut value, "columnSpan", json!(column_span));
        }
        if let Some(id) = header_id {
            set_property(&mut value, "tableHeaderId", Value::String(id));
        }
        if let Some(headers) = headers {
            set_property(
                &mut value,
                "headers",
                Value::Array(headers.into_iter().map(Value::String).collect()),
            );
        }

        self.mark(cell, &mut value);
        Some(value)
    }

    fn element_children(&self, index: usize) -> Vec<usize> {
        self.elements[index]
            .children
            .iter()
            .filter_map(|child| match child {
                Child::Element(child) => Some(*child),
                Child::Text(_) => None,
            })
            .collect()
    }

    /// Estimate one column's share in character units. An inline image with an authored
    /// width or upper bound contributes to the same line as the text around it.
    fn table_content_weight(&self, index: usize, cell_font_size: f32) -> f32 {
        self.elements[index]
            .children
            .iter()
            .map(|child| match child {
                Child::Text(text) => {
                    text.split_whitespace().map(|word| word.chars().count() + 1).sum::<usize>()
                        as f32
                }
                Child::Element(child) => {
                    let element = &self.elements[*child];
                    let style = self.style_of(*child);
                    if style.display() == "none" || !is_in_flow(style) {
                        0.0
                    } else if element.is_image() && style.display() == "inline" {
                        // The CSS length parser also uses half the font size for one ch.
                        self.image_width_hint(*child) / (cell_font_size * 0.5).max(1.0)
                    } else {
                        self.table_content_weight(*child, cell_font_size)
                    }
                }
            })
            .sum()
    }

    fn image_width_hint(&self, index: usize) -> f32 {
        let style = self.style_of(index);
        let length = |name| {
            style.get(name).and_then(|value| css::length(value, style.font_size, self.root_size))
        };
        let cap = match length("max-width") {
            Some(Length::Points(points)) => points,
            _ => f32::INFINITY,
        };
        let width = match length("width") {
            Some(Length::Points(points)) => Some(points),
            None if self.elements[index].name != "img" => {
                image_attribute_length(&self.elements[index], "width")
            }
            None => None,
            _ => None,
        };
        let width = width.unwrap_or(cap);
        if width.is_finite() { width.min(cap).max(0.0) } else { 0.0 }
    }
}

/// The height of one line of the element's text, in points.
fn line_height(computed: &Computed) -> f32 {
    let size = computed.font_size;

    match computed.get("line-height").unwrap_or("normal") {
        "normal" => size * 1.2,
        value => value.parse::<f32>().map(|multiple| multiple * size).unwrap_or_else(|_| {
            match css::length(value, size, size) {
                Some(Length::Points(points)) => points,
                Some(Length::Percent(percent)) => size * percent / 100.0,
                _ => size * 1.2,
            }
        }),
    }
}

/// A cell whose content is aligned in its height: a view with the cell's box around the content.
fn middle(cell: Value, align: &str) -> Value {
    let mut cell = cell;

    if cell["type"] == "text" {
        // The style is taken out, not copied, and its text half put back in its place.
        let style = match cell["properties"].get_mut("style").map(Value::take) {
            Some(Value::Object(style)) => style,
            _ => Map::new(),
        };
        let (outer, inner): (Map<String, Value>, Map<String, Value>) =
            style.into_iter().partition(|(key, _)| is_box_key(key));
        // The rest of the cell is copied on purpose: copying it measured a lower peak than
        // moving it, which measured 13 % more peak memory on a 500-row table
        // (`html-invoice-500` in bench/perf).
        let mut text = cell.clone();

        drop(cell);

        text["properties"]["style"] = Value::Object(inner);

        let mut view = Map::new();

        view.insert("justifyContent".into(), json!(align));
        view.extend(outer);

        return node("view", with_style(view), vec![text]);
    }

    // Vertical alignment needs a flex wrapper, but the contents of a table
    // cell still establish block flow. Align the group as a unit so adjoining
    // paragraph margins collapse, including in a row taller than a page.
    if cell["properties"]["style"]["display"] == "block"
        && let Some(children) = cell["children"].as_array_mut()
        && children.windows(2).any(|pair| {
            let bottom = &pair[0]["properties"]["style"]["marginBottom"];
            let top = &pair[1]["properties"]["style"]["marginTop"];
            !bottom.is_null()
                && !top.is_null()
                && bottom.as_f64() != Some(0.0)
                && top.as_f64() != Some(0.0)
        })
    {
        let mut style = Map::new();
        style.insert("display".into(), json!("block"));
        let group = node("view", with_style(style), std::mem::take(children));
        children.push(group);
    }

    if let Some(style) = cell["properties"].get_mut("style").and_then(Value::as_object_mut) {
        style.remove("display");
        style.insert("justifyContent".into(), json!(align));
    }

    cell
}

/// Writes the height of a row or a cell of a table as its least: the row is as tall as the
/// tallest of its cells asks, and each cell as its row (CSS 2.1 §17.5.3).
fn least_height(style: &mut Map<String, Value>) {
    if let Some(height) = style.get("height").and_then(Value::as_f64) {
        style.shift_remove("height");
        let least = style.get("minHeight").and_then(Value::as_f64).unwrap_or(0.0);
        style.insert("minHeight".into(), json!(height.max(least)));
    }
}

/// Whether a native style key belongs to the box (and moves to a wrapping view).
fn is_box_key(key: &str) -> bool {
    key.starts_with("margin")
        || key.starts_with("padding")
        || key.starts_with("border")
        || matches!(
            key,
            "backgroundColor"
                | "backgroundImage"
                | "boxShadow"
                | "width"
                | "height"
                | "minWidth"
                | "minHeight"
                | "maxWidth"
                | "maxHeight"
                | "flex"
                | "boxSizing"
                | "opacity"
        )
}

const BORDERS: [&str; 4] = ["borderTop", "borderRight", "borderBottom", "borderLeft"];

fn remove_frame(style: &mut Map<String, Value>) {
    for key in BORDERS {
        style.remove(key);
    }
}

/// CSS 2 §17.6.2.1. Candidates come in source priority order, so ties
/// favour cells over rows over the table, then the upper or left cell.
fn collapsed_edge(candidates: [(Option<&Computed>, usize); 5], root: f32) -> Option<Value> {
    let mut best = (0.0, 0);
    let mut winner = None;
    for (candidate, side) in candidates {
        let Some(style) = candidate else { continue };
        let name = ["top", "right", "bottom", "left"][side];
        let Some(line) = style.get(
            ["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"]
                [side],
        ) else {
            continue;
        };
        let rank = match line {
            "hidden" => return None,
            "double" => 8,
            "solid" => 7,
            "dashed" => 6,
            "dotted" => 5,
            "ridge" => 4,
            "outset" => 3,
            "groove" => 2,
            "inset" => 1,
            _ => continue,
        };
        let width = border_width(
            style.get(&format!("border-{name}-width")).unwrap_or("medium"),
            style,
            root,
        );
        if width > 0.0 && (width, rank) > best {
            best = (width, rank);
            winner = Some((style, name, line));
        }
    }
    let (style, side, line) = winner?;
    let color =
        color_of(style.get(&format!("border-{side}-color")).unwrap_or("currentcolor"), style);
    let line = match line {
        "inset" => "ridge",
        "outset" => "groove",
        _ => line,
    };
    Some(json!(format!("{} {line} {color}", round(best.0))))
}

fn span(element: &Element) -> usize {
    element.attribute("colspan").and_then(|value| value.parse().ok()).unwrap_or(1).clamp(1, 64)
}

/// The columns a `col` or `colgroup` element stands for.
fn col_span(element: &Element) -> usize {
    element
        .attribute("span")
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(1)
        .clamp(1, 1000)
}

fn row_span(element: &Element) -> usize {
    if !matches!(element.name.as_str(), "td" | "th") {
        return 1;
    }
    element.attribute("rowspan").and_then(|value| value.trim().parse().ok()).unwrap_or(1)
}

struct TablePosition {
    column: usize,
    height: usize,
}

struct TableGrid {
    columns: usize,
    rows: Vec<Vec<TablePosition>>,
}

impl TableGrid {
    fn place(
        rows: &[(usize, bool)],
        cells: &[Vec<usize>],
        elements: &[Element],
    ) -> Result<Option<Self>, &'static str> {
        const MAX_COLUMNS: usize = 256;
        let mut group_ends = vec![rows.len(); rows.len()];
        for (index, pair) in rows.windows(2).enumerate().rev() {
            group_ends[index] = if elements[pair[0].0].parent == elements[pair[1].0].parent {
                group_ends[index + 1]
            } else {
                index + 1
            };
        }
        let mut occupied = [0; MAX_COLUMNS];
        let mut widest = 0;
        let mut spanning = false;
        let mut positions = Vec::with_capacity(rows.len());
        for (index, cells) in cells.iter().enumerate() {
            let group_remaining = group_ends[index] - index;
            let mut next = 0;
            let mut row = Vec::with_capacity(cells.len().min(MAX_COLUMNS));
            for cell in cells {
                let element = &elements[*cell];
                let height = match row_span(element) {
                    0 => group_remaining,
                    span => span.min(group_remaining),
                };
                if height > 64 {
                    return Err("A table cell may span at most 64 rows.");
                }
                spanning |= height > 1;
                while occupied.get(next).is_some_and(|until| *until > index) {
                    next += 1;
                }
                let end = next + span(element);
                let slots = occupied
                    .get_mut(next..end)
                    .ok_or("A table with row spans may have at most 256 columns.")?;
                if slots.iter().any(|until| *until > index) {
                    return Err("The table has overlapping cells.");
                }
                slots.fill(index + height);
                row.push(TablePosition { column: next, height });
                widest = widest.max(end);
                next = end;
            }
            positions.push(row);
        }
        Ok(spanning.then_some(Self { columns: widest, rows: positions }))
    }
}

fn image_attribute_length(element: &Element, attribute: &str) -> Option<f32> {
    element
        .attribute(attribute)
        .and_then(|value| value.trim_end_matches("px").parse::<f32>().ok())
        .map(|pixels| pixels * 0.75)
}

/// Properties a flex or grid item carries to its container, which removes them.
const ORDER: &str = "pjOrder";
const SPAN: &str = "pjGridSpan";
/// Marks the legend a fieldset draws on its border (see `Builder::fieldset`).
const LEGEND: &str = "pjLegend";
/// Takes the notes of the items off a finished page of this `width`: an item that is placed
/// elsewhere (out of the columns, in a margin box or on the first page) is not met by its
/// container. A control noted as [`TRACK`] gets one where its column has no room for it.
pub(crate) fn settle_item_notes(page: &mut Value, width: f64) {
    // The compiler sets the font size of a page; the engine's own default is never met.
    let mut pending = vec![(page, width, 12.0)];

    while let Some((node, room, inherited)) = pending.pop() {
        let mut inner = room;
        let mut font_size = inherited;
        if let Some(properties) = node.get_mut("properties").and_then(Value::as_object_mut) {
            for note in [ORDER, SPAN, PLACE, LEGEND] {
                properties.shift_remove(note);
            }
            if let Some(size) = properties.get("style").and_then(|style| style.get("fontSize")) {
                font_size = size.as_f64().unwrap_or(inherited);
            }
            inner = room_inside(properties, room, font_size);
            if properties.shift_remove(TRACK).is_some() {
                set_in_track(node, room);
                continue;
            }
        }
        if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
            pending.extend(children.iter_mut().map(|child| (child, inner, font_size)));
        }
    }
}

/// The width of the content of a native node in a box with this much `room`, or of one of its
/// columns, as far as lengths in points tell: never less than it is. Columns without a gap are
/// one em apart, as in the engine: the node's `font_size`.
fn room_inside(properties: &Map<String, Value>, room: f64, font_size: f64) -> f64 {
    let number =
        |of: &str, key: &str| properties.get(of).and_then(|of| of.get(key)).and_then(Value::as_f64);
    let sides = ["marginLeft", "marginRight", "paddingLeft", "paddingRight"];
    let mut room = room - sides.iter().filter_map(|side| number("style", side)).sum::<f64>();

    if let Some(width) = number("style", "width") {
        room = room.min(width);
    }
    if properties.contains_key("columns") {
        let gap = number("columns", "gap").unwrap_or(font_size);
        let fitting =
            number("columns", "width").map(|width| ((room + gap) / (width + gap)).floor());
        let count = match (number("columns", "count"), fitting) {
            (Some(count), Some(fitting)) => count.min(fitting),
            (count, fitting) => count.or(fitting).unwrap_or(1.0),
        };
        let count = count.max(1.0);

        room = (room - gap * (count - 1.0)) / count;
    }
    room.max(0.0)
}

/// Note on a control that stands in a track of its own, see [`set_in_track`].
const TRACK: &str = "pjTrack";

/// Puts a control in a grid of one track that goes from half the `room` of its column to its own
/// width, so that a box as wide as its content shrinks with the column. One that leaves room for
/// a label stays as it is: some tables share their width by the least widths of their cells.
fn set_in_track(control: &mut Value, room: f64) {
    let Some(properties) = control["properties"].as_object_mut() else { return };
    let Some(style) = properties.get_mut("style").and_then(Value::as_object_mut) else { return };
    let own = style.get("width").and_then(Value::as_f64).unwrap_or(0.0);
    if own <= room * 0.75 {
        return;
    }
    let least = style.get("minWidth").and_then(Value::as_f64).unwrap_or(12.0);
    let least = ((room / 2.0).min(own).max(least) * 100.0).round() / 100.0;
    let mut outer = Map::from_iter([
        ("display".to_owned(), json!("grid")),
        ("gridTemplateColumns".to_owned(), json!([format!("minmax({least}pt, max-content)")])),
    ]);

    // What places the control in its parent places the track.
    for key in [
        "marginTop",
        "marginRight",
        "marginBottom",
        "marginLeft",
        "float",
        "clear",
        "alignSelf",
        "gridColumn",
        "gridRow",
    ] {
        if let Some(value) = style.shift_remove(key) {
            outer.insert(key.into(), value);
        }
    }
    let broken = properties.shift_remove("break");
    let mut properties = with_style(outer);
    if let Some(broken) = broken {
        properties.insert("break".into(), broken);
    }
    let mut track = node("view", properties, Vec::new());

    if let Some(source) = control.get(SOURCE) {
        track[SOURCE] = source.clone();
    }
    track["children"] = json!([control.take()]);
    *control = track;
}

/// Where a grid item asks to be: its `gridRow` and `gridColumn`, or why the native grid cannot
/// place it.
const PLACE: &str = "pjGridPlace";

/// The number of grid columns an item's `grid-column` spans, when more than one: `span N`,
/// `a / span N`, `a / b` with line numbers, or `1 / -1` for the whole row (64 at most).
fn grid_span(computed: &Computed) -> Option<usize> {
    let (start, end) = (computed.get("grid-column-start"), computed.get("grid-column-end"));
    if start.is_none() && end.is_none() {
        return None;
    }
    let (start, end) = (start.unwrap_or("auto"), end.unwrap_or("auto"));
    let span_of = |part: &str| part.trim().strip_prefix("span").and_then(|n| n.trim().parse().ok());
    let span = if let Some(span) = span_of(start).or_else(|| span_of(end)) {
        span
    } else {
        let line = |part: &str| part.trim().parse::<i32>().ok();
        match (line(start), line(end)) {
            (Some(_), Some(-1)) => 64,
            (Some(start), Some(end)) if end > start => (end - start) as usize,
            _ => return None,
        }
    };
    (span > 1).then_some(span.min(64))
}

/// The style of an item spanning `tracks`: fr tracks add their fractions, fixed tracks their
/// widths, each with the gaps between them.
fn spanned_track(tracks: &[Map<String, Value>], gap: f32) -> Map<String, Value> {
    if let [track] = tracks {
        return track.clone();
    }
    let gaps = gap * (tracks.len() - 1) as f32;
    let fractions: Option<f32> = tracks
        .iter()
        .map(|track| {
            let flex = track.get("flex")?.as_str()?;
            flex.strip_suffix(" 1 0")?.parse::<f32>().ok()
        })
        .sum();
    let widths: Option<f32> =
        tracks.iter().map(|track| track.get("width")?.as_f64().map(|w| w as f32)).sum();
    let mut style = Map::new();
    if let Some(fraction) = fractions {
        style.insert("flex".into(), Value::String(format!("{fraction} 1 {}", round(gaps))));
    } else if let Some(width) = widths {
        style.insert("width".into(), json!(round(width + gaps)));
    } else {
        // Mixed tracks: the item shares the free space like one fr track.
        style.insert("flex".into(), Value::String(format!("1 1 {}", round(gaps))));
    }
    style
}

/// Convert a legacy HTML dimension to a CSS declaration.
fn dimension_hint(value: &str) -> Option<String> {
    match css::cell_width_hint(value)? {
        Length::Points(points) => Some(format!("{}px", points / 0.75)),
        Length::Percent(percent) => Some(format!("{percent}%")),
        Length::Auto => None,
    }
}

/// The presentational hints of the attributes of a table, a row, a cell or a line break, as CSS
/// longhands (HTML §15.3.8). Chromium draws a table's `border` outset and its cells' inset, in shades of grey:
/// they are drawn solid in those shades.
#[cfg_attr(target_family = "wasm", inline(never))]
fn table_hints(elements: &[Element], index: usize) -> Vec<(String, String)> {
    const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
    const LIGHT: &str = "#a8a8a8";
    const DARK: &str = "#545454";
    let element = &elements[index];
    let name = element.name.as_str();
    if !matches!(name, "table" | "tr" | "td" | "th" | "body" | "thead" | "tbody" | "tfoot" | "br") {
        return Vec::new();
    }
    let mut hints = Vec::new();
    let pixels = |value: &str| -> Option<u32> {
        let digits: String =
            value.trim_start().chars().take_while(char::is_ascii_digit).take(6).collect();
        digits.parse().ok()
    };
    // Legacy table dimensions ignore zero.
    let dimension =
        |value: &str| dimension_hint(value).filter(|value| value != "0px" && value != "0%");
    let border = |width: u32, light_first: bool, hints: &mut Vec<(String, String)>| {
        for (at, side) in SIDES.iter().enumerate() {
            let light = (at == 0 || at == 3) == light_first;
            hints.push((format!("border-{side}-width"), format!("{width}px")));
            hints.push((format!("border-{side}-style"), "solid".to_owned()));
            hints.push((
                format!("border-{side}-color"),
                if light { LIGHT } else { DARK }.to_owned(),
            ));
        }
    };
    if let Some(color) = element.attribute("bgcolor").map(str::trim).filter(|c| !c.is_empty())
        && name != "thead"
        && name != "tbody"
        && name != "tfoot"
    {
        hints.push(("background-color".to_owned(), color.to_owned()));
    }
    if matches!(name, "td" | "th" | "tr" | "thead" | "tbody" | "tfoot") {
        if let Some(align) =
            element.attribute("align").map(|value| value.trim().to_ascii_lowercase())
            && matches!(align.as_str(), "left" | "center" | "right" | "justify")
        {
            hints.push(("text-align".to_owned(), align));
        }
        if let Some(valign) =
            element.attribute("valign").map(|value| value.trim().to_ascii_lowercase())
            && matches!(valign.as_str(), "top" | "middle" | "bottom" | "baseline")
        {
            hints.push(("vertical-align".to_owned(), valign));
        }
    }
    match name {
        "br" => {
            let clear = element.attribute("clear").map(|value| value.trim().to_ascii_lowercase());
            let side = match clear.as_deref() {
                Some("left") => "left",
                Some("right") => "right",
                Some("all" | "both") => "both",
                _ => return hints,
            };
            hints.push(("clear".to_owned(), side.to_owned()));
        }
        "table" => {
            if let Some(value) = element.attribute("border") {
                // An empty or unreadable value is a border of 1.
                let width = pixels(value).unwrap_or(1);
                if width > 0 {
                    border(width, true, &mut hints);
                }
            }
            // `width` and `height` are lengths in pixels, or percentages.
            for (attribute, property) in [("width", "width"), ("height", "height")] {
                if let Some(value) = element.attribute(attribute).and_then(dimension) {
                    hints.push((property.to_owned(), value));
                }
            }
            if let Some(spacing) = element.attribute("cellspacing").and_then(pixels) {
                hints.push(("border-spacing".to_owned(), format!("{spacing}px")));
            }
        }
        "tr" | "td" | "th" => {
            if let Some(value) = element.attribute("height").and_then(dimension) {
                hints.push(("height".to_owned(), value));
            }
            if name == "tr" {
                return hints;
            }
            let table = std::iter::successors(element.parent, |at| elements[*at].parent)
                .take(3)
                .find(|at| elements[*at].name == "table");
            if let Some(table) = table.map(|at| &elements[at]) {
                if table.attribute("border").is_some_and(|value| pixels(value).unwrap_or(1) > 0) {
                    border(1, false, &mut hints);
                }
                if let Some(padding) = table.attribute("cellpadding").and_then(pixels) {
                    for side in SIDES {
                        hints.push((format!("padding-{side}"), format!("{padding}px")));
                    }
                }
            }
        }
        _ => {}
    }
    hints
}

/// Widths of the printable ASCII characters in Arial (and Helvetica), in thousandths of an em.
const ARIAL_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// Printable ASCII advances from the bundled Liberation Sans Bold, in thousandths of an em.
const BOLD_WIDTHS: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// The width of `text` set in Arial at `size` CSS pixels, in pixels: what Chromium sizes a
/// dropdown by. Characters past ASCII count as a digit does.
fn arial_width(text: &str, size: f32) -> f32 {
    label_width(text, size, &ARIAL_WIDTHS)
}
fn label_width(text: &str, size: f32, widths: &[u16; 95]) -> f32 {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let thousandths: u32 = text
        .chars()
        .map(|character| {
            let code = character as usize;
            u32::from(if (32..127).contains(&code) { widths[code - 32] } else { 556 })
        })
        .sum();
    thousandths as f32 * size / 1000.0
}

fn list_type_hint(value: &str) -> Option<&'static str> {
    Some(match value.trim() {
        "1" => "decimal",
        "a" => "lower-alpha",
        "A" => "upper-alpha",
        "i" => "lower-roman",
        "I" => "upper-roman",
        other if other.eq_ignore_ascii_case("disc") => "disc",
        other if other.eq_ignore_ascii_case("circle") => "circle",
        other if other.eq_ignore_ascii_case("square") => "square",
        _ => return None,
    })
}

/// A content-sized grid track before [`grid_tracks`] knows whether an fr track shares the row.
const CONTENT_TRACK: &str = "content";

/// Whether a track is sized by its content (`auto`), as `grid_tracks` writes one.
fn is_content_track(track: &Map<String, Value>) -> bool {
    matches!(track.get("flex").and_then(Value::as_str), Some("0 1 auto" | "1 1 auto"))
        && !track.contains_key("width")
}

fn grid_tracks(value: &str) -> Vec<Map<String, Value>> {
    let mut tracks = track_list(value);

    // Content-sized tracks share the free space only when no fr track takes it.
    let fractions = tracks.iter().any(|track| {
        track.get("flex").and_then(Value::as_str).is_some_and(|flex| flex.ends_with(" 1 0"))
    });
    for track in &mut tracks {
        if track.get("flex").and_then(Value::as_str) == Some(CONTENT_TRACK) {
            track.insert("flex".into(), json!(if fractions { "0 1 auto" } else { "1 1 auto" }));
        }
    }

    if tracks.is_empty() {
        tracks.push([("flex".to_owned(), json!("1 1 0"))].into_iter().collect());
    }

    tracks
}

/// The tracks of a grid template, one token each, `repeat()` expanded. A `repeat()` inside a
/// pattern, which CSS does not allow, stays one token: expanding it would recurse as deep as the
/// text nests and multiply the tracks at every level.
fn track_tokens(value: &str) -> Vec<String> {
    let mut tracks = Vec::new();

    for token in tokens(value) {
        if let Some(inner) = token.strip_prefix("repeat(").and_then(|inner| inner.strip_suffix(')'))
        {
            let (count, track) = inner.split_once(',').unwrap_or(("1", inner));
            let count: usize = count.trim().parse().unwrap_or(1).min(64);
            let pattern = tokens(track.trim());

            for _ in 0..count {
                tracks.extend(pattern.iter().cloned());
            }
        } else {
            tracks.push(token.to_owned());
        }
    }

    tracks
}

/// The tracks of a `grid-template-columns` value, `repeat()` expanded.
fn track_list(value: &str) -> Vec<Map<String, Value>> {
    let mut tracks = Vec::new();

    for token in track_tokens(value) {
        let mut style = Map::new();

        if let Some(fraction) =
            token.strip_suffix("fr").and_then(|number| number.parse::<f32>().ok())
        {
            style.insert("flex".into(), Value::String(format!("{fraction} 1 0")));
        } else if let Some(Length::Points(points)) = css::length(&token, 12.0, 12.0) {
            style.insert("width".into(), json!(round(points)));
        } else if let Some(Length::Percent(percent)) = css::length(&token, 12.0, 12.0) {
            style.insert("width".into(), Value::String(format!("{percent}%")));
        } else if matches!(token.as_str(), "auto" | "min-content" | "max-content")
            || token.starts_with("fit-content(")
        {
            // Sized by its content; grid_tracks settles whether it also takes free space.
            style.insert("flex".into(), json!(CONTENT_TRACK));
        } else {
            style.insert("flex".into(), json!("1 1 0"));
        }

        tracks.push(style);
    }

    tracks
}

fn flex_keyword(value: &str) -> &str {
    match value {
        "start" | "left" | "normal" => "flex-start",
        "end" | "right" => "flex-end",
        other => other,
    }
}

/// Keeps the top and bottom margins of an empty box apart, where CSS does and the engine
/// collapses them.
fn separate_margins(style: &mut Map<String, Value>) {
    let margin = |key: &str| style.get(key).and_then(Value::as_f64).filter(|points| *points > 0.0);

    if let (Some(top), Some(bottom)) = (margin("marginTop"), margin("marginBottom")) {
        style.insert("marginTop".into(), json!(top + bottom));
        style.insert("marginBottom".into(), json!(0.0));
    }
}

fn has_paint(style: &Map<String, Value>) -> bool {
    style.keys().any(|key| {
        key.starts_with("border")
            || key == "backgroundColor"
            || key == "backgroundImage"
            || key == "boxShadow"
            || key == "height"
            || key == "minHeight"
    })
}

pub(crate) fn is_in_flow(style: &Computed) -> bool {
    !matches!(style.get("position"), Some("absolute" | "fixed"))
}

pub(crate) fn is_forced_break(value: Option<&str>) -> bool {
    matches!(value, Some("page" | "always" | "left" | "right"))
}

pub(crate) fn remove_ids(node: &mut Value) {
    if let Some(props) = node.get_mut("properties").and_then(Value::as_object_mut) {
        props.remove("id");
    }
    if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
        children.iter_mut().for_each(remove_ids);
    }
}

fn set_property(value: &mut Value, name: &str, property: Value) {
    if let Some(properties) = value.get_mut("properties").and_then(Value::as_object_mut) {
        properties.insert(name.into(), property);
    }
}

fn set_style(value: &mut Value, extra: Map<String, Value>) {
    if let Some(properties) = value.get_mut("properties").and_then(Value::as_object_mut) {
        let style = properties.entry("style").or_insert_with(|| json!({}));

        if let Some(style) = style.as_object_mut() {
            style.extend(extra);
        }
    }
}

/// No style yet, or an empty style and no other property.
fn adds_nothing(node: &Value) -> bool {
    let Some(properties) = node["properties"].as_object() else { return false };

    properties
        .get("style")
        .is_none_or(|style| style.as_object().is_some_and(Map::is_empty) && properties.len() == 1)
}

/// A block view with no box, no role, id or other property is left out around a lone text node:
/// a wrapper at every level could pass the renderer's 32-level nesting limit on deeply nested
/// HTML. It stays when it places the node: around an absolutely positioned node, or a percentage
/// height or offset, which resolves against the wrapper's auto height.
fn unwrap_plain_wrapper(mut value: Value) -> Value {
    let plain = value["type"] == "view"
        && value["properties"].as_object().is_some_and(|properties| {
            properties.len() == 1
                && properties.get("style").and_then(Value::as_object).is_some_and(|style| {
                    style.iter().all(|(key, value)| key == "display" && value == "block")
                })
        });
    let Some([child]) = value["children"].as_array().map(Vec::as_slice) else { return value };
    let style = &child["properties"]["style"];
    let placed = style["position"] == "absolute"
        || ["height", "minHeight", "maxHeight", "top", "bottom"]
            .iter()
            .any(|key| style[*key].as_str().is_some_and(|value| value.ends_with('%')));

    if plain && child["type"] == "text" && !placed {
        // The lone child is moved out of the wrapper.
        match value["children"].take() {
            Value::Array(mut children) => children.pop().unwrap_or_default(),
            _ => Value::Null,
        }
    } else {
        value
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

fn supported_href(href: &str) -> bool {
    if let Some(id) = href.strip_prefix('#') {
        return valid_id(id);
    }
    href.len() <= 2048
        && href.bytes().all(|byte| byte.is_ascii_graphic())
        && ["https://", "http://"]
            .iter()
            .any(|prefix| href.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty()))
}

fn shorten(text: &str) -> String {
    text.chars().take(60).collect()
}

/// Collapses white space as `white-space: normal` does, across the pieces of a run.
fn collapse(text: &str, last_space: &mut bool) -> String {
    let mut out = String::with_capacity(text.len());

    for character in text.chars() {
        if is_collapsible_space(character) {
            if !*last_space {
                out.push(' ');
                *last_space = true;
            }
        } else {
            out.push(character);
            *last_space = false;
        }
    }

    out
}

pub(crate) fn is_collapsible_space(character: char) -> bool {
    matches!(character, ' ' | '\n' | '\t' | '\r' | '\u{c}')
}

/// Removes the space a run ends with.
/// Generated inline nodes have no text children until the engine formats them.
fn has_generated_span(object: &Map<String, Value>) -> bool {
    object.get("properties").and_then(Value::as_object).is_some_and(|properties| {
        ["pageTarget", "textTarget", "leader", "footnoteCall"]
            .iter()
            .any(|key| properties.contains_key(*key))
    })
}

fn trim_end(children: &mut Vec<Value>) {
    while let Some(last) = children.last_mut() {
        match last {
            Value::String(text) => {
                let trimmed = text.trim_end_matches(' ').to_owned();

                if trimmed.is_empty() {
                    children.pop();
                    continue;
                }

                *text = trimmed;
            }
            Value::Object(object) => {
                if has_generated_span(object) {
                    break;
                }
                if let Some(Value::Array(inner)) = object.get_mut("children") {
                    trim_end(inner);

                    if inner.is_empty() {
                        children.pop();
                        continue;
                    }
                }
            }
            _ => {}
        }

        break;
    }
}

/// Whether a run of inline content ends with collapsible space.
fn ends_with_space(run: &[Inline]) -> bool {
    match run.last() {
        Some(Inline::Text(text)) => text.ends_with(char::is_whitespace),
        Some(Inline::Span { children, .. }) => ends_with_space(children),
        _ => false,
    }
}

/// Puts a no-break space at the end (or the start) of a text node, as wide as its font's
/// space. Returns false for a node that holds no text of its own.
fn space_at(piece: &mut Value, end: bool) -> bool {
    if piece["type"] != "text" {
        return false;
    }
    let Some(children) = piece.get_mut("children").and_then(Value::as_array_mut) else {
        return false;
    };
    if children.is_empty() {
        return false;
    }
    let edge = if end { children.len() - 1 } else { 0 };
    match &mut children[edge] {
        Value::String(text) if end => text.push('\u{a0}'),
        Value::String(text) => text.insert(0, '\u{a0}'),
        _ if end => children.push(json!("\u{a0}")),
        _ => children.insert(0, json!("\u{a0}")),
    }
    true
}

/// Sets how a piece of a line of text and boxes is aligned in it. On baselines, its text and
/// the boxes on the baseline keep to it, and a box with `vertical-align: middle` (`center`)
/// sits with its middle above it by half the x-height (`inlineMiddle`). On the bottom of the
/// line, a box on the baseline keeps to the bottom.
/// A fieldset with its legend on its top border, as Chromium draws it: a grid whose first two
/// rows share the legend's height, so the border runs through the middle of the legend and its
/// content starts below it. The border's top is drawn on both sides of the legend, its other
/// sides and the background by a box from the middle of the legend down. `style` is the
/// fieldset's box; a fieldset whose border or padding is not in points keeps its legend
/// inside, which comes back with the other children.
fn fieldset(
    style: &mut Map<String, Value>,
    legend: Value,
    children: Vec<Value>,
) -> Result<Value, (Value, Vec<Value>)> {
    let points = |key: &str| match style.get(key) {
        None => Some(0.0),
        Some(value) => value.as_f64(),
    };
    let border = |key: &str| match style.get(key) {
        None => Some(0.0),
        Some(value) => value.as_str()?.split_whitespace().next()?.parse::<f64>().ok(),
    };
    let sides = ["Top", "Right", "Bottom", "Left"];
    let paddings: Option<Vec<f64>> =
        sides.iter().map(|side| points(&format!("padding{side}"))).collect();
    let borders: Option<Vec<f64>> =
        sides.iter().map(|side| border(&format!("border{side}"))).collect();
    let (Some(padding), Some(widths)) = (paddings, borders) else {
        return Err((legend, children));
    };
    let mut take = |key: &str| style.shift_remove(key);
    let edges: Vec<Option<Value>> =
        sides.iter().map(|side| take(&format!("border{side}"))).collect();
    let top_padding = take("paddingTop").unwrap_or(json!(0.0));
    for side in &sides[1..] {
        take(&format!("padding{side}"));
    }
    let display = take("display");
    let mut frame = Map::new();
    for (side, edge) in sides.iter().zip(&edges).skip(1) {
        if let Some(edge) = edge {
            frame.insert(format!("border{side}"), edge.clone());
        }
    }
    for key in [
        "backgroundColor",
        "borderRadius",
        "borderTopLeftRadius",
        "borderTopRightRadius",
        "borderBottomRightRadius",
        "borderBottomLeftRadius",
    ] {
        if let Some(value) = take(key) {
            frame.insert(key.into(), value);
        }
    }
    let half = round((widths[0] / 2.0) as f32);
    frame.insert("gridColumn".into(), json!("1 / 4"));
    frame.insert("gridRow".into(), json!("2 / 4"));
    if half > 0.0 {
        frame.insert("marginTop".into(), json!(-half));
    }
    let mut parts = vec![node("view", with_style(frame), Vec::new())];
    if let Some(top) = &edges[0] {
        for column in ["1", "3"] {
            let piece = Map::from_iter([
                ("gridColumn".into(), json!(column)),
                ("gridRow".into(), json!("2")),
                ("alignSelf".into(), json!("flex-start")),
                ("height".into(), json!(round(widths[0] as f32))),
                ("marginTop".into(), json!(-half)),
                ("borderTop".into(), top.clone()),
            ]);
            parts.push(node("view", with_style(piece), Vec::new()));
        }
    }
    let mut legend = legend;
    set_style(
        &mut legend,
        Map::from_iter([("gridColumn".into(), json!("2")), ("gridRow".into(), json!("1 / 3"))]),
    );
    parts.push(legend);
    let content = Map::from_iter([
        ("gridColumn".into(), json!("1 / 4")),
        ("gridRow".into(), json!("3")),
        ("display".into(), display.unwrap_or_else(|| json!("block"))),
        ("paddingTop".into(), top_padding),
        ("paddingRight".into(), json!(round((padding[1] + widths[1]) as f32))),
        ("paddingBottom".into(), json!(round((padding[2] + widths[2]) as f32))),
        ("paddingLeft".into(), json!(round((padding[3] + widths[3]) as f32))),
    ]);
    parts.push(node("view", with_style(content), children));
    style.insert("display".into(), json!("grid"));
    style.insert(
        "gridTemplateColumns".into(),
        json!([format!("{}pt", round((padding[3] + widths[3]) as f32)), "auto", "1fr"]),
    );
    style.insert("gridTemplateRows".into(), json!(["1fr", "1fr", "auto"]));
    Ok(node("view", with_style(std::mem::take(style)), parts))
}

/// Whether a piece of a line only holds the place of a control out of the flow.
fn takes_no_room(piece: &Value) -> bool {
    let style = &piece["properties"]["style"];
    piece["type"] == "view" && style["width"] == 0 && style["height"] == 0
}

/// Where `text-align` sets the lines of a block. `start` and `end` follow the writing direction, so
/// a block that only changes its direction changes its alignment too.
fn text_align(computed: &Computed) -> &'static str {
    let rtl = computed.get("direction") == Some("rtl");
    match computed.get("text-align").unwrap_or("start") {
        "right" | "-webkit-right" => "right",
        "end" if !rtl => "right",
        "start" if rtl => "right",
        "center" | "-webkit-center" => "center",
        "justify" => "justify",
        _ => "left",
    }
}

fn align_in_line(piece: &mut Value, on_baselines: bool) {
    let align = piece["properties"]["style"]["alignSelf"].as_str().map(str::to_owned);
    let text = piece["type"] == "text";
    match (align.as_deref(), on_baselines) {
        (None, true) if text => {
            set_style(piece, Map::from_iter([("alignSelf".into(), json!("baseline"))]))
        }
        (Some("center"), true) => {
            set_style(piece, Map::from_iter([("alignSelf".into(), json!("baseline"))]));
            set_property(piece, "inlineMiddle", json!(true));
        }
        (Some("baseline"), false) => {
            set_style(piece, Map::from_iter([("alignSelf".into(), json!("flex-end"))]));
        }
        _ => {}
    }
}

/// Removes the automatic margins of a box in a line, which count as zero there (CSS 2.1
/// §10.3.2): the line is a flex row, in which they would take the room beside the box.
fn zero_auto_margins(piece: &mut Value) {
    if let Some(style) = piece["properties"].get_mut("style").and_then(Value::as_object_mut) {
        style.retain(|name, value| !(name.starts_with("margin") && value == "auto"));
    }
}

/// Advance of a collapsed space between atomic inline boxes. No text run
/// survives here for the shaper to measure. Use the bundled faces' U+0020
/// advances in ems, retaining the estimate for a custom face.
fn inline_space(style: &Computed, root: f32) -> f32 {
    let family = style
        .get("font-family")
        .unwrap_or_default()
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(['"', '\''])
        .to_ascii_lowercase();
    let em = match family.as_str() {
        "archivo" => {
            let weight = match style.get("font-weight").unwrap_or("normal") {
                "bold" | "bolder" => 700.,
                value => css::font_weight_number(value).unwrap_or(400.),
            };
            if weight > 600. {
                0.196
            } else if weight > 500. {
                0.200
            } else {
                0.209
            }
        }
        "liberation sans" | "arial" | "helvetica" | "sans-serif" | "system-ui" => 569. / 2048.,
        "liberation serif" | "times" | "times new roman" | "times-roman" | "serif" => 0.25,
        "liberation mono" | "courier" | "courier new" => 1229. / 2048.,
        "dejavu sans mono" | "monospace" => 1233. / 2048.,
        "dejavu sans" => 651. / 2048.,
        _ => 0.28,
    };
    let spacing = |key| match style.get(key).and_then(|v| css::length(v, style.font_size, root)) {
        Some(Length::Points(value)) => value,
        _ => 0.,
    };
    // Quantize the font size before measuring the space. Spacing is
    // applied separately, before the line builder rounds the total gap.
    let unit = 0.75 / 64.;
    let size = (style.font_size / unit).floor() * unit;
    size * em + spacing("word-spacing") + spacing("letter-spacing")
}

fn translation(value: &str, size: f32, root: f32) -> Option<(f32, f32)> {
    let (name, args) = value.strip_suffix(')')?.split_once('(')?;
    let points = |v: &str| match css::length(v.trim(), size, root)? {
        Length::Points(n) if n.is_finite() => Some(n),
        _ => None,
    };
    match (name, args.split_once(',')) {
        ("translate", Some((x, y))) => Some((points(x)?, points(y)?)),
        ("translate" | "translateX", None) => Some((points(args)?, 0.)),
        ("translateY", None) => Some((0., points(args)?)),
        _ => None,
    }
}

fn has_line_text(item: &Inline) -> bool {
    match item {
        Inline::Text(text) => !text.trim_matches(is_collapsible_space).is_empty(),
        Inline::Span { children, .. } => children.iter().any(has_line_text),
        _ => false,
    }
}

fn reserve_strut(field: &mut Value, parent: &Computed) {
    if matches!(parent.display(), "block" | "inline" | "flow-root") {
        let height = line_height(parent);
        let size = parent.font_size / 0.75;
        let ascent = (size * 0.905).round();
        let descent = (size * 0.212).round();
        let above = ascent + ((height / 0.75 - ascent - descent) * 0.5).floor();
        let style = &field["properties"]["style"];
        if let Some(box_height) = style.get("height").and_then(Value::as_f64) {
            let margin = |key: &str| style.get(key).and_then(Value::as_f64).unwrap_or(0.);
            let before =
                above * 0.75 - (box_height + margin("marginTop") + margin("marginBottom")) as f32;
            if before > 0. {
                add_margin(field, "marginTop", before);
            }
        }
        add_margin(field, "marginBottom", (height - above * 0.75).max(0.));
    }
}

/// Adds to a margin of a box in a line.
fn add_margin(piece: &mut Value, side: &str, points: f32) {
    let known = piece["properties"]["style"][side].as_f64().unwrap_or(0.0) as f32;
    set_style(piece, Map::from_iter([(side.to_owned(), json!(round(known + points)))]));
}

/// Whether a piece of inline content starts with collapsible space.
fn starts_with_space(item: &Inline) -> bool {
    match item {
        Inline::Text(text) => text.starts_with(char::is_whitespace),
        Inline::Span { children, .. } => children.first().is_some_and(starts_with_space),
        _ => false,
    }
}

fn contains_image(item: &Inline) -> bool {
    match item {
        Inline::Image(_) => true,
        Inline::Span { children, .. } => children.iter().any(contains_image),
        Inline::Text(_)
        | Inline::Target(..)
        | Inline::Leader(_)
        | Inline::Gap(_)
        | Inline::Positioned(..)
        | Inline::Footnote { .. }
        | Inline::Break => false,
    }
}

/// Takes the controls out of the flow from a run, in order.
fn take_positioned(items: &mut Vec<Inline>, taken: &mut Vec<(Value, bool)>) {
    for item in std::mem::take(items) {
        match item {
            Inline::Positioned(control, after) => taken.push((control, after)),
            Inline::Span { style, href, lang, mut children, source } => {
                take_positioned(&mut children, taken);
                items.push(Inline::Span { style, href, lang, children, source });
            }
            other => items.push(other),
        }
    }
}

fn contains_break(item: &Inline) -> bool {
    match item {
        Inline::Break => true,
        Inline::Span { children, .. } => children.iter().any(contains_break),
        _ => false,
    }
}

/// Parts a run at its line breaks: each line that holds a box (an image, a control) is on its
/// own, and the lines of text between two of those stay together, with their breaks.
fn split_lines(items: Vec<Inline>) -> Vec<Vec<Inline>> {
    let mut runs: Vec<Vec<Inline>> = Vec::new();
    let mut line = Vec::new();
    // Whether the last run is of text, which the next line of text joins.
    let mut text = false;
    let mut end = |mut line: Vec<Inline>| {
        if line.iter().any(contains_image) {
            // The row ends its line itself.
            line.pop_if(|item| matches!(item, Inline::Break));
            runs.push(line);
            text = false;
        } else if text && let Some(run) = runs.last_mut() {
            run.append(&mut line);
        } else {
            runs.push(line);
            text = true;
        }
    };

    for item in lift_boxes(items, true) {
        let ends = matches!(item, Inline::Break);
        line.push(item);
        if ends {
            end(std::mem::take(&mut line));
        }
    }
    if !line.is_empty() {
        end(line);
    }
    runs
}

/// Lifts images, and line breaks with `breaks`, out of the spans that hold them, so a run
/// divides at each; the text around them keeps its span's style.
fn lift_boxes(items: Vec<Inline>, breaks: bool) -> Vec<Inline> {
    let mut out = Vec::new();

    for item in items {
        match item {
            Inline::Span { style, href, lang, children: inner, source }
                if inner.iter().any(contains_image)
                    || breaks && inner.iter().any(contains_break) =>
            {
                let mut pending = Vec::new();

                for piece in lift_boxes(inner, breaks) {
                    if matches!(piece, Inline::Image(_) | Inline::Gap(_))
                        || breaks && matches!(piece, Inline::Break)
                    {
                        if !pending.is_empty() {
                            out.push(Inline::Span {
                                style: style.clone(),
                                href: href.clone(),
                                lang: lang.clone(),
                                children: std::mem::take(&mut pending),
                                source,
                            });
                        }

                        out.push(piece);
                    } else {
                        pending.push(piece);
                    }
                }

                if !pending.is_empty() {
                    out.push(Inline::Span { style, href, lang, children: pending, source });
                }
            }
            other => out.push(other),
        }
    }

    out
}

/// The text of a run's nodes, without their styles.
fn flatten(children: &[Value]) -> String {
    let mut text = String::new();

    flatten_into(children, &mut text);
    text
}

/// Appends the text of a run's nodes to `text`, without copying each piece first.
fn flatten_into(children: &[Value], text: &mut String) {
    for child in children {
        match child {
            Value::String(piece) => text.push_str(piece),
            Value::Object(object) => {
                if let Some(inner) = object.get("children").and_then(Value::as_array) {
                    flatten_into(inner, text);
                }
            }
            _ => {}
        }
    }
}

fn has_visible_text(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.trim().is_empty() || text.contains('\n'),
        Value::Object(object) => {
            has_generated_span(object)
                || object
                    .get("children")
                    .and_then(Value::as_array)
                    .is_some_and(|children| children.iter().any(has_visible_text))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value};

    use super::{
        CLAMP, Computed, Group, HARMLESS, INHERITED, KNOWN, OVERFLOW, TYPOGRAPHY, group,
        list_numbers, node,
    };
    use crate::dom::{Child, MAXIMUM_ELEMENTS, parse};
    #[test]
    fn invalid_shapes_and_transforms_do_not_suppress_visible_content() {
        use super::{Mapping, collapsed_axes, empty_clip, mapping};
        for value in [
            "scale(0) bogus(1)",
            "scale(1,0,1)",
            "scale(0, NaN)",
            "matrix(0,1,2)",
            "rotate(12) scaleY(0)",
        ] {
            assert!(mapping(value).is_none(), "{value}");
        }
        for value in ["0 1 invalid", "1 0 1 0", "0px", "0 1% NaN"] {
            assert!(!collapsed_axes(value), "{value}");
        }
        for value in [
            "circle(0 at bogus)",
            "ellipse(0 10px at top top)",
            "ellipse(0)",
            "circle(0 1px)",
            "ellipse(0 -1px)",
            "circle(1px)",
        ] {
            assert!(!empty_clip(value), "{value}");
        }
        assert!(matches!(mapping("matrix(1,0,0,1,0,0)"), Some(Mapping::Identity)));
        assert!(matches!(mapping("rotate(20deg) scale(0%,1)"), Some(Mapping::Singular)));
        assert!(matches!(mapping("scale(1) translateX(4pt)"), Some(Mapping::Other)));
    }

    #[test]
    fn shared_cell_styles_keep_sources_hints_and_logical_costs() {
        use super::{Declared, Diagnostics, HashMap, HashMapExt, StyleBudget, compute, css};
        let html = "<table><tr><td>A<td>B<td bgcolor=red>C<td>D<tr><td>E<td>F</table>";
        let (elements, _) = parse(html, MAXIMUM_ELEMENTS, false).unwrap();
        let cells: Vec<_> =
            elements.iter().enumerate().filter(|(_, e)| e.name == "td").map(|(i, _)| i).collect();
        let mut row = css::Shared::default();
        let mut cell = css::Shared::default();
        let rank = (false, 1, [0; 3], 1);
        row.insert("line-height".into(), Declared::new("2em".into(), rank));
        cell.insert("letter-spacing".into(), Declared::new("0.1em".into(), rank));
        let shared = elements
            .iter()
            .map(|e| match e.name.as_str() {
                "tr" => row.clone(),
                "td" => cell.clone(),
                _ => css::Shared::default(),
            })
            .collect::<Vec<_>>();
        let separate = shared
            .iter()
            .map(|d| {
                let mut copy = css::Shared::default();
                *copy = (**d).clone();
                copy
            })
            .collect::<Vec<_>>();
        let run = |maps: &[css::Shared<Declared>], size| {
            let mut budget = StyleBudget::new(size);
            let styles = compute(
                &elements,
                maps,
                "serif",
                &HashMap::new(),
                &std::collections::HashMap::new(),
                &mut Diagnostics::default(),
                &mut budget,
            );
            (styles, size - budget.remaining(), budget.spent())
        };
        let (styles, cost, _) = run(&shared, usize::MAX);
        let (expected, independent_cost, _) = run(&separate, usize::MAX);
        assert_eq!(cost, independent_cost);
        assert!(!run(&shared, cost).2);
        assert!(run(&shared, cost - 1).2);
        for &index in &cells {
            assert_eq!(*styles[index].values, *expected[index].values);
            assert_eq!(styles[index].line_height_source, elements[index].parent.unwrap());
            assert_eq!(styles[index].letter_spacing_source, index);
        }
        assert_eq!(styles[cells[2]].get("background-color"), Some("red"));
        assert_eq!(styles[cells[3]].get("background-color"), None);
        assert_eq!(styles[cells[0]].values.identity(), styles[cells[1]].values.identity());
    }

    /// The flags `compute` sets from `group` decide which lookups it skips, so the match must
    /// name exactly the properties of the two lists, and every one of them must be read.
    #[test]
    fn the_property_groups_match_the_typography_and_clamp_lists() {
        for name in TYPOGRAPHY.into_iter().chain(CLAMP) {
            assert!(KNOWN.contains(&name), "{name} is not read");
        }

        for name in KNOWN.into_iter().chain(INHERITED).chain(HARMLESS).chain(OVERFLOW) {
            let expected = if TYPOGRAPHY.contains(&name) {
                Group::Typography
            } else if CLAMP.contains(&name) {
                Group::Clamp
            } else {
                Group::Other
            };

            assert_eq!(group(name), expected, "{name}");
        }
    }

    #[test]
    fn node_preserves_key_order() {
        let mut properties = Map::new();

        properties.insert("role".into(), Value::from("paragraph"));
        properties.insert("id".into(), Value::from("first"));

        let built = node("text", properties, vec![Value::from("Hello")]);

        assert_eq!(
            serde_json::to_string(&built).expect("serialises"),
            r#"{"type":"text","properties":{"role":"paragraph","id":"first"},"children":["Hello"]}"#
        );
    }

    #[test]
    fn list_numbers_match_a_backwards_search_for_the_last_reset() {
        let items: String = (0..2_000)
            .map(|number| match number % 5 {
                0 => "<li>a</li>".to_owned(),
                1 => "<li class=block>b</li>".to_owned(),
                2 => "<p class=item>c</p> text ".to_owned(),
                3 => format!("<li value={number}><ol><li>d<li>e</ol></li>"),
                _ => "<div>f</div>".to_owned(),
            })
            .collect();
        let (elements, _) =
            parse(&format!("<ol start=4>{items}</ol>"), MAXIMUM_ELEMENTS, false).expect("parses");
        let computed: Vec<Computed> = elements
            .iter()
            .map(|element| {
                let item = (element.name == "li" && element.attribute("class") != Some("block"))
                    || element.attribute("class") == Some("item");
                let mut style = Computed::default();

                style
                    .values
                    .insert("display".into(), if item { "list-item" } else { "block" }.to_owned());
                style
            })
            .collect();
        let numbers = list_numbers(&elements, &computed);

        assert!(elements.len() > 2_500);
        for (i, item) in elements.iter().enumerate() {
            if computed[i].display() != "list-item" {
                continue;
            }
            let parent = &elements[item.parent.unwrap()];
            let start = parent.attribute("start").unwrap_or("1").parse::<i32>().unwrap();
            let mut expected = start - 1;
            let mut distance = 0;
            for child in parent.children.iter().rev() {
                if let Child::Element(j) = *child
                    && j <= i
                    && computed[j].display() == "list-item"
                {
                    if let Some(value) = elements[j].attribute("value") {
                        expected = value.parse().unwrap();
                        break;
                    }
                    distance += 1;
                }
            }
            assert_eq!(numbers[i], expected + distance, "{i}");
        }
    }
}
