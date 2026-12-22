//! CSS multi-column layout compiled to the engine's native columns: `column-count` and
//! `column-width` on a block container become the native view property `columns`, with its gap,
//! rule and fill, and `column-span: all` on a block directly in the columns the native
//! `columnSpan: "all"`.
//!
//! Where an element stands decides how its breaks are read ([`Place`]), as in Chromium: in
//! columns, `break-before: column` starts the next column and `avoid-column` keeps a box in one,
//! while the values of pages do nothing. A block that spans the columns stands on the page
//! itself: `break-before: page` on it, and the page breaks in its content, break the page.
//! Outside columns every value is read as it was before columns.
//!
//! The engine places and repeats what is in a column against that column, so a positioned box
//! whose containing block is the box with the columns, or around it, leaves them
//! ([`Position::Leaves`]): the columns become a view inside the box, beside such boxes.
//!
//! What the native columns do not hold is reported: columns inside columns, which are laid out
//! as one column (`html-multicol-nested`); a block that would span the columns from inside
//! another box, which stays in its column (`html-multicol-span-nested`); a page break in columns
//! (`html-multicol-page-break`); a positioned box that would leave the columns but whose place in
//! them is not known (`html-multicol-position`); and values the engine does not take, which are
//! clamped or left out (`ignored_css`).

use crate::hash::{HashMap, HashSet, HashSetExt};

use serde_json::{Map, Value, json};

use crate::build::{Computed, Generated, border_width, color_of, field_kind, node};
use crate::css::{self, Declared, Length};
use crate::diagnostics::Diagnostics;
use crate::dom::{Child, Element};
use crate::{float, paint};

/// The most columns the engine lays out.
const MAXIMUM_COLUMNS: u32 = 32;
/// The widest column, gap and rule written, in points: the engine's own limit.
const MAXIMUM_LENGTH: f32 = 100_000.0;
/// The narrowest column width used: 1px, as CSS Multi-column §3.4 says.
const MINIMUM_WIDTH: f32 = 0.75;
/// The longest rule the engine reads.
const MAXIMUM_RULE: usize = 160;

/// The property that holds, until the columns are built, the element that asks to span them.
pub(crate) const SPANNER: &str = "__columnSpanner";

/// Whether an element is a multi-column container, and how it is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Container {
    #[default]
    None,
    /// Laid out by the engine's columns.
    Columns,
    /// Inside other columns, which the engine does not nest: one column.
    Nested,
}

/// Where an `absolute` or `fixed` box in columns is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Position {
    /// In its column, as every box that is not positioned: the box it is placed against is
    /// there, or it has no offsets and stands where the flow leaves it.
    #[default]
    Stays,
    /// Against the box that has the columns, outside them. `first` is whether nothing of the
    /// flow stands before it there, so that an axis without offsets starts at that box's edge.
    /// `guess` is whether it has no offset across, and the flow has it elsewhere than at that
    /// edge, or may.
    Leaves { first: bool, guess: bool },
    /// In its column although it belongs outside: an axis without offsets takes its place from
    /// the flow, which only the layout knows. A fixed box only stays for want of `top` and
    /// `bottom`: every page needs its footer, at the left edge at worst.
    Unknown,
}

/// What the generated content of an element, `::before` or `::after`, asks of columns: the
/// longhands and their values.
type Asked = (usize, Vec<(&'static str, String)>);

/// The generated boxes that ask for columns, to span them or to break them, by their declared
/// styles. The compiler makes text of them, and [`report_generated`] says so.
pub(crate) fn generated(declared: &[crate::css::Shared<Declared>]) -> Vec<Asked> {
    let mut asked = Vec::new();

    for (index, declared) in declared.iter().enumerate() {
        let value = |name: &str| declared.get(name).map(|value| value.value.as_str());
        let display = value("display").unwrap_or("inline");
        let out = matches!(value("position"), Some("absolute" | "fixed"))
            || matches!(value("float"), Some("left" | "right"));
        let block = matches!(display, "block" | "flow-root" | "list-item");
        let mut asks = Vec::new();

        for name in ["column-count", "column-width"] {
            if (out || block || display == "inline-block")
                && let Some(value) = value(name).filter(|value| *value != "auto")
            {
                asks.push((name, value.to_owned()));
            }
        }
        if block && !out {
            if value("column-span") == Some("all") {
                asks.push(("column-span", "all".to_owned()));
            }
            for name in ["break-before", "break-after"] {
                if value(name) == Some("column") {
                    asks.push((name, "column".to_owned()));
                }
            }
        }
        if !asks.is_empty() {
            asked.push((index, asks));
        }
    }

    asked
}

/// Reports what the generated content of elements asks of columns and would have in CSS.
pub(crate) fn report_generated(
    side: &str,
    asked: Vec<Asked>,
    content: &[Option<Generated>],
    computed: &[Computed],
    places: Option<&[Place]>,
    diagnostics: &mut Diagnostics,
) {
    for (index, asks) in asked {
        let style = &computed[index];
        if content[index].is_none() || style.get("display") == Some("none") {
            continue;
        }
        let place = places.map(|places| places[index]).unwrap_or_default();
        let in_columns = place.container != Container::None
            || (place.in_columns && !(place.direct && spans(style, place)));

        for (name, value) in asks {
            if in_columns || matches!(name, "column-count" | "column-width") {
                diagnostics.warn(
                    "ignored_css",
                    format!(
                        "the declaration {name}: {} has no effect on {side}, whose content is set \
                         as text of its element",
                        shorten(&value)
                    ),
                    "Put the content in an element of its own.",
                );
            }
        }
    }
}

/// Whether a grid or a flex box has items side by side, with room for a rule between them.
fn has_tracks(style: &Computed) -> bool {
    let set = |name| style.get(name).is_some_and(|value| value != "none");
    let columns = |name| style.get(name).is_some_and(|value| value.starts_with("column"));

    match style.get("display") {
        Some("grid" | "inline-grid") => {
            set("grid-template-columns") || set("grid-template-areas") || columns("grid-auto-flow")
        }
        _ => !columns("flex-direction") || style.get("flex-wrap").is_some_and(|v| v != "nowrap"),
    }
}

/// Reports the rules between the tracks of grids and the items of flex boxes, which browsers
/// draw and the engine does not.
pub(crate) fn report_rules(
    elements: &[Element],
    computed: &[Computed],
    root_size: f32,
    diagnostics: &mut Diagnostics,
) {
    for (element, style) in elements.iter().zip(computed) {
        let items = element.children.iter().filter(|child| match child {
            Child::Text(text) => !text.trim().is_empty(),
            Child::Element(child) => computed[*child].get("display") != Some("none"),
        });
        if matches!(style.get("display"), Some("grid" | "inline-grid" | "flex" | "inline-flex"))
            && items.take(2).count() == 2
            && has_tracks(style)
            && rule(style, root_size, &mut |_, _, _| {}).is_some()
        {
            diagnostics.warn(
                "ignored_css",
                format!(
                    "the column-rule of <{}> is not drawn: only columns have one",
                    element.name
                ),
                "Give the items a border instead.",
            );
        }
    }
}

/// Where an element stands in the document's columns.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub container: Container,
    /// Whether it is in the content of a multi-column container.
    pub inside: bool,
    /// Whether the nearest fragments around it are columns: it is in the content of a container,
    /// and not in that of a block that spans the columns, which only pages cut.
    pub in_columns: bool,
    /// Whether it is directly in columns the engine lays out, where a block can span them.
    direct: bool,
    /// Whether it is a note or in one, which holds lines of text and no boxes.
    in_note: bool,
    /// Whether a block here spans the columns in CSS: only plain blocks stand between it and
    /// the container, which is not one laid out as one column.
    reaches: bool,
    /// Where it is placed, when it is `absolute` or `fixed`.
    pub position: Position,
    /// Whether a box between it and the container, or itself, holds its `absolute` descendants.
    holds_absolute: bool,
    /// The same for its `fixed` descendants.
    holds_fixed: bool,
    /// Whether a block here starts at the left edge of its column.
    flush: bool,
}

/// The place of every element, parents first as the elements are. `None` when the document has
/// no multi-column container. Columns in a note are left out, and reported.
pub(crate) fn places(
    elements: &[Element],
    computed: &[Computed],
    declared: &[crate::css::Shared<Declared>],
    before: &[Option<Generated>],
    root_size: f32,
    diagnostics: &mut Diagnostics,
) -> Option<Vec<Place>> {
    if !elements.iter().zip(computed).any(|(element, style)| is_container(element, style)) {
        return None;
    }
    Some(column_places(elements, computed, declared, before, root_size, diagnostics))
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn column_places(
    elements: &[Element],
    computed: &[Computed],
    declared: &[crate::css::Shared<Declared>],
    before: &[Option<Generated>],
    root_size: f32,
    diagnostics: &mut Diagnostics,
) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::with_capacity(elements.len());
    // The elements that stand before all the flow of their container, or start it.
    let mut leading = HashSet::new();

    for (index, element) in elements.iter().enumerate() {
        let style = &computed[index];
        let parent = element.parent.map(|parent| (parent, places[parent]));
        let in_content = parent.is_some_and(|(_, place)| place.container != Container::None);
        // What is in a box that left the columns is outside them too.
        let parent_inside = parent.is_some_and(|(_, place)| {
            place.inside && !matches!(place.position, Position::Leaves { .. })
        });
        let inside = in_content || parent_inside;
        let in_columns = parent.is_some_and(|(parent, place)| {
            let in_spanner = place.direct && spans(&computed[parent], place);
            !in_spanner && (in_content || (parent_inside && place.in_columns))
        });
        let direct = parent.is_some_and(|(_, place)| place.container == Container::Columns);
        let reaches = parent.is_some_and(|(parent, place)| match place.container {
            Container::Columns => true,
            Container::Nested => false,
            Container::None => place.reaches && is_plain(&computed[parent], &declared[parent]),
        });
        let flush = parent.is_some_and(|(parent, place)| {
            direct
                || (place.flush
                    && place.reaches
                    && starts_at_its_edge(&computed[parent], root_size))
        });
        let held = parent.filter(|_| parent_inside).map(|(_, place)| place).unwrap_or_default();
        let position = match inside.then(|| position(style)).flatten() {
            Some("absolute") if held.holds_absolute => Position::Stays,
            Some("fixed") if held.holds_fixed => Position::Stays,
            None => Position::Stays,
            Some(kind) => {
                let set = |names: [&str; 2]| {
                    names.iter().any(|name| style.get(name).is_some_and(|value| value != "auto"))
                };
                let (across, down) = (set(["left", "right"]), set(["top", "bottom"]));
                let leads = leading.contains(&index);
                let first = direct && leads;
                // Where the flow would have it: an inline box, beside what its line holds.
                let inline = !matches!(style.get("display"), Some(display) if !display.starts_with("inline"));
                let known = flush
                    && style.get("direction") != Some("rtl")
                    && match inline {
                        true => {
                            leads
                                && matches!(
                                    style.get("text-align"),
                                    None | Some("left" | "start" | "justify")
                                )
                        }
                        false => leads || !in_columns,
                    };
                let fixed = kind == "fixed" && down;

                match () {
                    () if first || fixed || (across && down) => {
                        Position::Leaves { first, guess: fixed && !across && !known }
                    }
                    () if !across && !down && kind == "absolute" => Position::Stays,
                    () => Position::Unknown,
                }
            }
        };
        let turns = style.get("transform").is_some_and(|value| value != "none");
        let holds_fixed = inside && (held.holds_fixed || turns);
        let holds_absolute = inside
            && (held.holds_absolute
                || turns
                || style.get("position").is_some_and(|value| value != "static"));
        let in_note = is_note(style) || parent.is_some_and(|(_, place)| place.in_note);
        let container = match is_container(element, style) {
            false => Container::None,
            true if in_note => {
                diagnostics.warn(
                    "ignored_css",
                    format!(
                        "the columns of <{}> are in a footnote or an endnote, which holds only \
                         lines of text, and are ignored",
                        element.name
                    ),
                    "Put the columns outside the note.",
                );
                Container::None
            }
            true if body_is_out_of_flow(element, elements, computed) => Container::None,
            true if inside && !matches!(position, Position::Leaves { .. }) => Container::Nested,
            true => Container::Columns,
        };
        let starts = match container {
            Container::Columns => true,
            Container::Nested => false,
            Container::None => inside && leading.contains(&index),
        };
        if starts && before[index].is_none() {
            leading.extend(before_flow(element, computed));
        }
        places.push(Place {
            container,
            inside,
            in_columns,
            direct,
            in_note,
            reaches,
            position,
            holds_absolute,
            holds_fixed,
            flush,
        });
    }

    places
}

/// Whether the blocks in a box start at its left edge.
fn starts_at_its_edge(style: &Computed, root_size: f32) -> bool {
    let none = |name: &str| {
        style.get(name).is_none_or(|value| {
            matches!(css::length(value, style.font_size, root_size), Some(Length::Points(0.0)))
        })
    };
    let border = match style.get("border-left-style") {
        None | Some("none" | "hidden") => true,
        Some(_) => none("border-left-width"),
    };

    border && none("margin-left") && none("padding-left")
}

/// The children of a box up to the first of its flow: the positioned ones and that one.
fn before_flow(element: &Element, computed: &[Computed]) -> Vec<usize> {
    let mut leading = Vec::new();

    for child in &element.children {
        match child {
            Child::Text(text) if text.trim().is_empty() => {}
            Child::Text(_) => break,
            Child::Element(child) if position(&computed[*child]).is_some() => leading.push(*child),
            Child::Element(child) if computed[*child].get("display") == Some("none") => {}
            Child::Element(child) => {
                leading.push(*child);
                break;
            }
        }
    }

    leading
}

/// Whether an element is the root of a positioned body: that is all it holds, so there is
/// nothing to lay out in its columns.
fn body_is_out_of_flow(root: &Element, elements: &[Element], computed: &[Computed]) -> bool {
    root.name == "html"
        && root.children.iter().any(|child| match child {
            Child::Element(child) => {
                elements[*child].name == "body" && position(&computed[*child]).is_some()
            }
            Child::Text(_) => false,
        })
}

/// `absolute` or `fixed`, for an element that is. The compiler lays the parts of a table out in
/// it whatever their position.
fn position(style: &Computed) -> Option<&str> {
    style
        .get("position")
        .filter(|position| matches!(*position, "absolute" | "fixed"))
        .filter(|_| !style.get("display").is_some_and(|display| display.starts_with("table-")))
}

/// Whether a positioned box goes before the columns it leaves: the engine puts one that hangs
/// from the top on the page of what follows it, and one that stands on the bottom on the page of
/// what comes before.
pub(crate) fn goes_first(style: &Computed) -> bool {
    let set = |name| style.get(name).is_some_and(|value| value != "auto");

    set("top") || !set("bottom")
}

/// Moves the columns of a box to a view of their own in it, beside the positioned boxes that
/// left them: the engine reads the children of some views as something else (a caption's), and
/// `boxes` are placed against the box. `sized` is whether the box's height is the columns' too.
pub(crate) fn inner(value: &mut Value, sized: bool, boxes: Vec<(bool, Value)>) {
    let columns = value["properties"]
        .as_object_mut()
        .and_then(|properties| properties.shift_remove("columns"));
    if columns.is_none() && boxes.is_empty() {
        return;
    }
    wrap_columns(value, sized, boxes, columns);
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn wrap_columns(
    value: &mut Value,
    sized: bool,
    mut boxes: Vec<(bool, Value)>,
    columns: Option<Value>,
) {
    let sized = sized && value["properties"]["style"].get("height").is_some();
    let Some(children) = value.get_mut("children").and_then(Value::as_array_mut) else { return };
    let content = std::mem::take(children);
    keep_paint_order(&mut boxes);
    let (before, after): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|(first, _)| *first);

    children.extend(before.into_iter().map(|(_, child)| child));
    match columns {
        Some(columns) => {
            let mut style = Map::from_iter([("display".to_owned(), json!("block"))]);
            if sized {
                style.insert("height".into(), json!("100%"));
            }
            let mut properties = Map::from_iter([("style".to_owned(), Value::Object(style))]);

            properties.insert("columns".into(), columns);
            children.push(node("view", properties, content));
        }
        None => children.extend(content),
    }
    children.extend(after.into_iter().map(|(_, child)| child));
}

/// Gives the boxes a `zIndex` in the order of the source, which is the order they paint in, where
/// standing before and after the columns would change it.
fn keep_paint_order(boxes: &mut [(bool, Value)]) {
    let layer = |value: &Value| value["properties"]["style"]["zIndex"].as_i64().unwrap_or_default();
    let mut wanted: Vec<usize> = (0..boxes.len()).collect();
    wanted.sort_by_key(|&index| layer(&boxes[index].1));
    let mut painted = wanted.clone();
    painted.sort_by_key(|&index| (layer(&boxes[index].1), !boxes[index].0));

    if painted == wanted {
        return;
    }
    let below = wanted.iter().filter(|&&index| layer(&boxes[index].1) < 0).count() as i64;
    for (rank, index) in (-below..).zip(wanted) {
        if let Some(style) = boxes[index].1["properties"]["style"].as_object_mut() {
            style.insert("zIndex".into(), json!(rank));
        }
    }
}

/// Whether an element is a multi-column container: a block container with a `column-count` or a
/// `column-width`. CSS reads neither on an inline, flex, grid, table or replaced box.
pub(crate) fn is_container(element: &Element, style: &Computed) -> bool {
    let set = |name| style.get(name).is_some_and(|value| value != "auto");

    (set("column-count") || set("column-width"))
        && match style.get("display") {
            Some(
                "block" | "flow-root" | "inline-block" | "list-item" | "table-cell"
                | "table-caption",
            ) => true,
            // CSS makes a block of an inline box that is out of the flow.
            None | Some("inline") => is_out_of_flow(style),
            _ => false,
        }
        && !element.is_image()
        && !element.is_chart()
        && field_kind(element).is_none()
}

/// Whether a block in this box can still span the columns the box is in: the box is an in-flow
/// block that makes no formatting context and contains no fixed boxes (CSS Multi-column §6).
fn is_plain(style: &Computed, declared: &HashMap<String, Declared>) -> bool {
    matches!(style.get("display"), None | Some("inline" | "block" | "list-item" | "contents"))
        && !is_out_of_flow(style)
        && style.get("transform").is_none_or(|value| value == "none")
        && !float::makes_context(style, declared)
}

fn is_note(style: &Computed) -> bool {
    matches!(style.get("float"), Some("footnote" | "endnote"))
}

fn is_out_of_flow(style: &Computed) -> bool {
    float::side(style).is_some()
        || is_note(style)
        || style.get("position").is_some_and(|position| {
            matches!(position, "absolute" | "fixed") || position.starts_with("running(")
        })
}

/// Whether an element asks to span the columns it is in, and would in CSS.
pub(crate) fn spans(style: &Computed, place: Place) -> bool {
    place.reaches
        && style.get("column-span") == Some("all")
        && matches!(
            style.get("display"),
            Some("block" | "flow-root" | "list-item" | "table" | "flex" | "grid")
        )
        && !is_out_of_flow(style)
}

/// Whether the `page` of an element names the page it is on: not in a column, only at a block
/// that spans them or in it.
pub(crate) fn takes_page_name(style: &Computed, place: Place) -> bool {
    !place.in_columns || (place.direct && spans(style, place))
}

/// A forced break, as the engine's `break` takes it. The later wins where two meet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Break {
    #[default]
    None,
    /// `true`: the next column in columns, the next page outside them.
    Next,
    /// `"page"`: the next page, from a block that spans the columns or from inside one.
    Page,
}

impl Break {
    /// The break that `side` (`break-before` or `break-after`) of an element inside a container
    /// forces.
    pub(crate) fn inside(style: &Computed, side: &str, place: Place) -> Self {
        let spans = spans(style, place);

        match style.get(side) {
            // No column ends or starts at a block that spans them all, nor inside it.
            Some("column") if place.in_columns && !spans => Self::Next,
            value
                if is_page_break(value)
                    && (!place.in_columns || (spans && side == "break-before")) =>
            {
                Self::Page
            }
            _ => Self::None,
        }
    }

    /// Adds the break to a native node, which keeps the stronger of the two it may have.
    pub(crate) fn set(self, node: &mut Value) {
        let Some(properties) = node.get_mut("properties").and_then(Value::as_object_mut) else {
            return;
        };
        let value = match self {
            Self::None => return,
            // No column starts at a block that spans them all.
            Self::Next if properties.contains_key(SPANNER) => return,
            Self::Next if properties.get("break").is_some_and(|value| value == "page") => return,
            Self::Next => json!(true),
            Self::Page => json!("page"),
        };
        properties.insert("break".into(), value);
    }
}

/// Whether a value breaks the page. `always` is no CSS value, and browsers ignore it
/// (`page-break-before: always` was read as `page`).
fn is_page_break(value: Option<&str>) -> bool {
    matches!(value, Some("page" | "left" | "right" | "recto" | "verso"))
}

/// Reports the page breaks of an element that have no effect where it stands in columns.
pub(crate) fn report_page_breaks(style: &Computed, place: Place, diagnostics: &mut Diagnostics) {
    if !place.in_columns || is_out_of_flow(style) {
        return;
    }
    for side in ["break-before", "break-after"] {
        let value = style.get(side);
        if is_page_break(value) && Break::inside(style, side, place) == Break::None {
            report_page_break(side, value.unwrap_or_default(), diagnostics);
        }
    }
}

pub(crate) fn report_page_break(side: &str, value: &str, diagnostics: &mut Diagnostics) {
    diagnostics.warn(
        "html-multicol-page-break",
        format!("the declaration {side}: {value} has no effect inside columns, and is ignored"),
        "Use break-before: column to start a new column, or end the columns before the page break.",
    );
}

/// The native `columns` of a multi-column container. A value the engine does not take is clamped
/// or left out, and reported under the name of the `element`.
pub(crate) fn native(
    element: &str,
    style: &Computed,
    root_size: f32,
    diagnostics: &mut Diagnostics,
) -> Map<String, Value> {
    let mut report = |name: &str, value: &str, what: &str| {
        diagnostics.warn(
            "ignored_css",
            format!("the declaration {name}: {} {what}", shorten(value)),
            "Use a value the native columns take: see the HTML documentation's columns section.",
        );
    };
    let round = |points: f32| (points * 1000.0).round() / 1000.0;
    let mut columns = Map::new();

    if let Some(value) = style.get("column-count").filter(|value| *value != "auto") {
        match count(value) {
            Some(count) if count > MAXIMUM_COLUMNS => {
                report("column-count", value, "is laid out as 32 columns, the most there are");
                columns.insert("count".into(), json!(MAXIMUM_COLUMNS));
            }
            Some(count) => {
                columns.insert("count".into(), json!(count));
            }
            None => report("column-count", value, UNREAD),
        }
    }
    if let Some(value) = style.get("column-width").filter(|value| *value != "auto") {
        match css::length(value, style.font_size, root_size) {
            Some(Length::Points(points)) => {
                if points > MAXIMUM_LENGTH {
                    report("column-width", value, "is read as 100000pt, the widest there is");
                }
                let width = round(points.clamp(MINIMUM_WIDTH, MAXIMUM_LENGTH));
                columns.insert("width".into(), json!(width));
            }
            _ => report("column-width", value, UNREAD),
        }
    }
    // A container whose count and width cannot be read is still one: a single column.
    if columns.is_empty() {
        columns.insert("count".into(), json!(1));
    }

    // Without a gap the engine leaves one em of the view's font, as `normal` asks.
    if let Some(value) = style.get("column-gap").filter(|value| *value != "normal") {
        match css::length(value, style.font_size, root_size) {
            Some(Length::Points(points)) if points >= 0.0 => {
                if points > MAXIMUM_LENGTH {
                    report("column-gap", value, "is read as 100000pt, the widest there is");
                }
                columns.insert("gap".into(), json!(round(points.min(MAXIMUM_LENGTH))));
            }
            // A negative gap, `auto` or a bare number is no CSS, and is ignored as browsers do.
            Some(Length::Points(_) | Length::Auto) => {}
            _ if value.parse::<f32>().is_ok() => {}
            _ => report("column-gap", value, "is not read in columns, which are one em apart"),
        }
    }
    if let Some(rule) = rule(style, root_size, &mut report) {
        columns.insert("rule".into(), json!(rule));
    }
    if style.get("column-fill") == Some("auto") && !first_column_only(style) {
        // The height of a cell is only its least.
        let sized = style.get("height").is_some_and(|height| height != "auto")
            && style.get("display") != Some("table-cell");
        if !sized {
            let why = match style.get("display") {
                Some("table-cell") => ": the height of a cell is only its least",
                _ => " without a height",
            };
            report(
                "column-fill",
                "auto",
                &format!("of <{element}> has no effect{why}, and the columns are balanced"),
            );
        } else {
            columns.insert("fill".into(), json!("auto"));
        }
    }

    columns
}

/// Whether columns that fill one after another (`column-fill: auto`) have nothing that ends the
/// first: no height, but a `max-height`. Chromium then puts the whole content in the first
/// column, which passes the `max-height`, and leaves the others empty. Only a `column-count`
/// says here how wide that column is.
pub(crate) fn first_column_only(style: &Computed) -> bool {
    let set = |name: &str| style.get(name).is_some_and(|value| !matches!(value, "auto" | "none"));
    style.get("column-fill") == Some("auto")
        && !set("height")
        && set("max-height")
        && style.get("display") != Some("table-cell")
        && !set("column-width")
        && style.get("column-count").and_then(count).is_some()
}

const UNREAD: &str = "is not read by the print profile and is ignored";

fn shorten(value: &str) -> String {
    value.chars().take(60).collect()
}

/// The native `rule` of columns: a width, a style the engine draws and a color.
fn rule(
    style: &Computed,
    root_size: f32,
    report: &mut impl FnMut(&str, &str, &str),
) -> Option<String> {
    let line = match style.get("column-rule-style")? {
        "none" | "hidden" => return None,
        line @ ("solid" | "dashed" | "dotted") => line,
        other => {
            report("column-rule-style", other, "is drawn solid");
            "solid"
        }
    };
    let value = style.get("column-rule-width").unwrap_or("medium");
    if !matches!(value, "thin" | "medium" | "thick")
        && !matches!(css::length(value, style.font_size, root_size), Some(Length::Points(_)))
    {
        report("column-rule-width", value, UNREAD);
        return None;
    }
    let width = border_width(value, style, root_size).min(MAXIMUM_LENGTH);
    let width = (width * 1000.0).round() / 1000.0;
    if width <= 0.0 {
        return None;
    }
    let current = || {
        let color = color_of("currentcolor", style);
        if paint::is_color(&color) { color } else { "#000000".to_owned() }
    };
    let value = style.get("column-rule-color").unwrap_or("currentcolor");
    let color = color_of(value, style);
    let color = if paint::is_color(&color) {
        color
    } else {
        if !value.eq_ignore_ascii_case("currentcolor") {
            report("column-rule-color", value, "is not read: the rule takes the text's color");
        }
        current()
    };
    let text = format!("{width} {line} {color}");

    if text.len() > MAXIMUM_RULE {
        report("column-rule-color", value, "is not read: the rule takes the text's color");
        return Some(format!("{width} {line} {}", current()))
            .filter(|rule| rule.len() <= MAXIMUM_RULE);
    }
    Some(text)
}

/// A `column-count`: a whole number above 0, with the largest `u32` standing for any larger.
fn count(value: &str) -> Option<u32> {
    let digits = value.strip_prefix('+').unwrap_or(value);

    (!digits.is_empty()
        && digits.bytes().all(|digit| digit.is_ascii_digit())
        && digits.bytes().any(|digit| digit != b'0'))
    .then(|| digits.parse().unwrap_or(u32::MAX))
}

/// Whether a value is a length CSS takes where no negative one is: 0, a number from 0 with a
/// unit, or a calculation, which the compiler does not read.
fn is_length(value: &str) -> bool {
    const UNITS: [&str; 19] = [
        "px", "pt", "pc", "in", "cm", "mm", "q", "em", "rem", "ex", "rex", "ch", "rch", "cap",
        "rcap", "ic", "ric", "lh", "rlh",
    ];

    (is_calculation(value) && has_unit(value))
        || css::dimension(value).is_some_and(|(number, unit)| match unit {
            "" => number == 0.0,
            unit => number >= 0.0 && (UNITS.contains(&unit) || is_viewport_or_container(unit)),
        })
}

/// The units of the viewport (`vmin`, `svw`) and of containers (`cqi`).
fn is_viewport_or_container(unit: &str) -> bool {
    let side = unit
        .strip_prefix("cq")
        .or_else(|| unit.strip_prefix(['s', 'l', 'd']).unwrap_or(unit).strip_prefix('v'));

    side.is_some_and(|side| matches!(side, "w" | "h" | "i" | "b" | "min" | "max"))
}

/// Whether a calculation is of lengths: one of its numbers has a unit. Without any it gives a
/// number, which is a count.
fn has_unit(value: &str) -> bool {
    value.as_bytes().windows(2).any(|pair| {
        (pair[0].is_ascii_digit() || pair[0] == b'.')
            && (pair[1].is_ascii_alphabetic() || pair[1] == b'%')
    })
}

/// Whether a value is a `column-gap` in CSS: `normal`, or a length or percentage from 0. A
/// keyword every property takes, a `var()`, read later, and an `env()`, which is not read, are too.
pub(crate) fn is_gap(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();

    value == "normal"
        || css::css_wide_keyword(&value).is_some()
        || value.contains("var(")
        || value.contains("env(")
        || is_length(&value)
        || value
            .strip_suffix('%')
            .and_then(|number| number.parse::<f32>().ok())
            .is_some_and(|number| number >= 0.0)
}

fn is_function(value: &str) -> bool {
    value.contains('(') && value.ends_with(')')
}

/// Whether a value is a function that gives a number or a length.
fn is_calculation(value: &str) -> bool {
    is_function(value)
        && ["calc(", "min(", "max(", "clamp("].iter().any(|name| value.starts_with(name))
}

/// The colors of CSS that take their value from the system, which the engine does not know.
const SYSTEM_COLORS: [&str; 42] = [
    "accentcolor",
    "accentcolortext",
    "activetext",
    "buttonborder",
    "buttonface",
    "buttontext",
    "canvas",
    "canvastext",
    "field",
    "fieldtext",
    "graytext",
    "highlight",
    "highlighttext",
    "linktext",
    "mark",
    "marktext",
    "selecteditem",
    "selecteditemtext",
    "visitedtext",
    "activeborder",
    "activecaption",
    "appworkspace",
    "background",
    "buttonhighlight",
    "buttonshadow",
    "captiontext",
    "inactiveborder",
    "inactivecaption",
    "inactivecaptiontext",
    "infobackground",
    "infotext",
    "menu",
    "menutext",
    "scrollbar",
    "threeddarkshadow",
    "threedface",
    "threedhighlight",
    "threedlightshadow",
    "threedshadow",
    "window",
    "windowframe",
    "windowtext",
];

/// Whether a value is a color: one the engine reads, `currentcolor`, a system color, or a
/// function, whose value it may not read.
fn is_color(value: &str) -> bool {
    value.eq_ignore_ascii_case("currentcolor")
        || SYSTEM_COLORS.iter().any(|color| value.eq_ignore_ascii_case(color))
        || (is_function(value) && !is_calculation(value))
        // The color parser also reads `fff` without its `#`, which is no CSS.
        || (paint::is_color(value) && !value.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn is_rule_width(value: &str) -> bool {
    matches!(value, "thin" | "medium" | "thick") || is_length(value)
}

/// The longhands a `columns` or `column-*` declaration sets, with their values in lower case;
/// empty when the value is not CSS, so that the declaration is ignored and an earlier one
/// stands. `None` for a property that is not of columns. The `-webkit-` names are those Chromium
/// reads as these. `column-gap` is left as written: grids and flex boxes read it too.
pub(crate) fn expand(name: &str, value: &str) -> Option<Vec<(String, String)>> {
    let own = |name: &str, value: &str| Some(vec![(name.to_owned(), value.to_owned())]);
    let word = value.trim().to_ascii_lowercase();
    // A `var()` is replaced later, and the declaration expanded again.
    let open = css::css_wide_keyword(&word).is_some() || word.contains("var(");
    let all = |names: &[&str]| {
        Some(names.iter().map(|name| ((*name).to_owned(), value.trim().to_owned())).collect())
    };
    let when = |valid: bool| match open {
        true => own(name, value.trim()),
        false if valid => own(name, &word),
        false => Some(Vec::new()),
    };

    match name {
        "-webkit-columns"
        | "-webkit-column-count"
        | "-webkit-column-width"
        | "-webkit-column-rule"
        | "-webkit-column-rule-width"
        | "-webkit-column-rule-style"
        | "-webkit-column-rule-color"
        | "-webkit-column-span" => expand(&name["-webkit-".len()..], value),
        "-webkit-column-gap" => expand("column-gap", value),
        "column-gap" if is_gap(&word) => own(name, value),
        "column-gap" => Some(Vec::new()),
        "-webkit-column-break-before"
        | "-webkit-column-break-after"
        | "-webkit-column-break-inside" => {
            let name = &name["-webkit-column-".len()..];
            match word.as_str() {
                _ if open => own(name, value),
                "always" if name != "break-inside" => own(name, "column"),
                "auto" | "avoid" => own(name, &word),
                _ => Some(Vec::new()),
            }
        }
        "column-count" => when(
            word == "auto" || count(&word).is_some() || (is_calculation(&word) && !has_unit(&word)),
        ),
        "column-width" => when(word == "auto" || is_length(&word)),
        "column-fill" => when(matches!(word.as_str(), "auto" | "balance")),
        "column-span" => when(matches!(word.as_str(), "all" | "none")),
        "column-rule-width" => when(is_rule_width(&word)),
        "column-rule-style" => when(css::is_border_style(&word)),
        "column-rule-color" => when(is_color(&word)),
        "columns" if open => all(&["column-count", "column-width"]),
        "columns" => Some(columns(&word).unwrap_or_default()),
        "column-rule" if open => {
            all(&["column-rule-width", "column-rule-style", "column-rule-color"])
        }
        "column-rule" => Some(column_rule(&word).unwrap_or_default()),
        _ => None,
    }
}

/// The longhands of a `columns` value: a count and a width, in either order, `auto` for the one
/// left out, and a height after a slash, which the print profile reports as unread.
fn columns(value: &str) -> Option<Vec<(String, String)>> {
    let (value, height) = value
        .split_once('/')
        .filter(|_| !value.contains('('))
        .map_or((value, None), |(value, height)| (value, Some(height.trim())));
    let words = css::tokens(value);
    let (mut number, mut width) = (None, None);

    if !(1..=2).contains(&words.len()) {
        return None;
    }
    for word in words.iter().filter(|word| *word != "auto") {
        let slot = if count(word).is_some() || (is_calculation(word) && !has_unit(word)) {
            &mut number
        } else if is_length(word) {
            &mut width
        } else {
            return None;
        };
        if slot.replace(word.clone()).is_some() {
            return None;
        }
    }
    let auto = || "auto".to_owned();
    let mut longhands = vec![
        ("column-count".to_owned(), number.unwrap_or_else(auto)),
        ("column-width".to_owned(), width.unwrap_or_else(auto)),
    ];
    longhands.extend(height.map(|height| ("column-height".to_owned(), height.to_owned())));

    Some(longhands)
}

/// The longhands of a `column-rule` value: a width, a style and a color, in any order, each at
/// most once and its initial value when left out.
fn column_rule(value: &str) -> Option<Vec<(String, String)>> {
    let (mut width, mut line, mut color) = (None, None, None);
    let words = css::tokens(value);

    if words.is_empty() {
        return None;
    }
    for word in words {
        let slot = if css::is_border_style(&word) {
            &mut line
        } else if is_color(&word) {
            &mut color
        } else if is_rule_width(&word) {
            &mut width
        } else {
            return None;
        };
        if slot.replace(word).is_some() {
            return None;
        }
    }

    Some(vec![
        ("column-rule-width".to_owned(), width.unwrap_or_else(|| "medium".to_owned())),
        ("column-rule-style".to_owned(), line.unwrap_or_else(|| "none".to_owned())),
        ("column-rule-color".to_owned(), color.unwrap_or_else(|| "currentcolor".to_owned())),
    ])
}

/// Settles the blocks that asked to span the columns whose content `children` is: one directly
/// in them spans them (`columnSpan`); one deeper stays in its column, and its element is added
/// to `nested`. Returns whether any was found, so that a document without them walks nothing.
pub(crate) fn settle_spanners(children: &mut [Value], nested: &mut Vec<usize>) {
    for child in children {
        if take_spanner(child).is_some()
            && let Some(properties) = child["properties"].as_object_mut()
        {
            properties.insert("columnSpan".into(), json!("all"));
        }
        settle_inside(child, nested);
    }
}

fn settle_inside(node: &mut Value, nested: &mut Vec<usize>) {
    let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) else { return };

    for child in children {
        if let Some(element) = take_spanner(child) {
            nested.push(element);
            // Its page break was read as that of a block that spans.
            if let Some(properties) = child["properties"].as_object_mut() {
                properties.shift_remove("break");
                properties.shift_remove("breakSide");
            }
        }
        settle_inside(child, nested);
    }
}

/// Takes the element that asked to span the columns from its native node.
fn take_spanner(node: &mut Value) -> Option<usize> {
    let element = node.get_mut("properties")?.as_object_mut()?.shift_remove(SPANNER)?;

    element.as_u64().map(|element| element as usize)
}
