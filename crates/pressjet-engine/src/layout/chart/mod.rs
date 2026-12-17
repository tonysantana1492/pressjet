//! Native charts: a `chart` node is lowered to ordinary nodes while the tree is built.
//!
//! A chart becomes a plain `view` holding a box of the chart's size. In that box one `svg` node
//! with `role: "figure"` and the chart's `alt` draws the plot with shapes only (bars, lines,
//! areas, slices, dots, grid and axis lines), and native `text` nodes with `role: "artifact"` set
//! every label (ticks, categories, legend, values, axis title), each in a box no other label
//! shares, measured in the face the labels are set in. The plot is the chart's one figure, so its
//! `alt` is read once. With `dataTable`, an invisible table beside the plot holds every number for
//! assistive technology; its text is also found by text extraction and search.
//!
//! The data is bounded and checked finite before anything is generated. The generated SVG
//! writes every coordinate as a whole number of hundredths of a point and every number shown
//! comes from [`scale::label`], so the same chart gives the same nodes on every platform.

mod bar;
mod legend;
mod line;
mod pie;
pub(crate) mod scale;

use std::ops::RangeInclusive;

use serde_json::{Map, Value, json};

use crate::fonts::{FaceId, Family, fonts};
use scale::{Scale, label, places_label};

/// The most series a chart draws.
pub(crate) const MAXIMUM_SERIES: usize = 12;
/// The most values (or scatter points) a chart holds across all its series.
pub(crate) const MAXIMUM_POINTS: usize = 2_000;
/// The most categories a chart has: a year of days.
pub(crate) const MAXIMUM_CATEGORIES: usize = 366;
/// The colors series (or pie slices) take in order, unless a series names its own.
const PALETTE: [&str; 12] = [
    "#2563eb", "#f59e0b", "#10b981", "#ef4444", "#8b5cf6", "#06b6d4", "#f97316", "#84cc16",
    "#ec4899", "#64748b", "#14b8a6", "#a855f7",
];
/// The properties a chart node may carry.
pub(crate) const PROPERTIES: [&str; 16] = [
    "kind",
    "alt",
    "categories",
    "series",
    "points",
    "stacked",
    "horizontal",
    "legend",
    "valueLabels",
    "grid",
    "dataTable",
    "axis",
    "style",
    "keepWithNext",
    "break",
    "id",
];
const KINDS: [&str; 6] = ["bar", "line", "area", "pie", "donut", "scatter"];
const SERIES_KEYS: [&str; 3] = ["name", "values", "color"];
const AXIS_KEYS: [&str; 3] = ["minimum", "maximum", "title"];
/// The longest category, series name or axis title, in characters.
const MAXIMUM_LABEL: usize = 200;
/// The sides of a chart, in points, and its size when the style names none.
const SIDE: RangeInclusive<f64> = 36.0..=1_440.0;
const DEFAULT_WIDTH: f64 = 360.0;
const DEFAULT_HEIGHT: f64 = 200.0;
/// The labels' font size, in points, and its default.
const FONT_SIZE: RangeInclusive<f64> = 4.0..=72.0;
const DEFAULT_FONT_SIZE: f64 = 8.0;
/// The labels' line height, as a multiple of the font size.
const LINE_HEIGHT: f64 = 1.2;
/// Room added to a measured text width, in points, so rounding never makes it wrap.
const TEXT_SLACK: f64 = 1.0;
/// The longest alternative text, in UTF-16 code units, as for any node.
const MAXIMUM_ALT: usize = 2_000;
/// The space between a label and what it labels, in points.
const GAP: f64 = 3.0;
/// The narrowest and shortest plot a chart draws, in points.
const MINIMUM_PLOT: f64 = 16.0;
/// The narrowest box a category label gets, as a multiple of the font size, and the widest the
/// longest word of a category may ask for: narrower bands label one category in two, three...
const MINIMUM_CATEGORY_WIDTH: f64 = 3.0;
const MAXIMUM_CATEGORY_WIDTH: f64 = 10.0;
/// The data table's largest and smallest font size, in points. The invisible table takes the
/// largest size, at most this, at which its wrapped rows fit the chart's box.
const TABLE_FONT_SIZE: f64 = 2.0;
const MINIMUM_TABLE_FONT_SIZE: f64 = 0.1;
const TEXT_COLOR: &str = "#475569";
const GRID_COLOR: &str = "#e2e8f0";
const AXIS_COLOR: &str = "#94a3b8";
/// The color of value labels set on a bar or a slice.
const INSIDE_COLOR: &str = "#ffffff";

/// Why a chart was refused, and where in the chart node.
pub(crate) struct Refusal {
    /// A JSON Pointer from the chart node, such as `/properties/series/0/values/2`.
    pub suffix: String,
    pub reason: String,
}

impl Refusal {
    /// The refusal as [`lower`] gives it; the tree names the chart as it names any node.
    #[cfg(test)]
    fn at(&self, path: &str) -> String {
        format!("Pressjet chart at {path}{}: {}", self.suffix, self.reason)
    }
}

fn refuse<T>(suffix: impl Into<String>, reason: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal { suffix: suffix.into(), reason: reason.into() })
}

/// The `view` a chart with these properties becomes, its labels measured in the engine's default
/// face. `path` names the chart node in a refusal.
#[cfg(test)]
pub(crate) fn lower(properties: &Map<String, Value>, path: &str) -> Result<Value, String> {
    lower_in(properties, default_face()).map_err(|refusal| refusal.at(path))
}

/// The face labels are set in when nothing names one.
fn default_face() -> FaceId {
    fonts().resolve(Family::HELVETICA, 400.0, false).0
}

/// The view a whole chart node becomes, its own shape checked first, for checking a request.
pub(crate) fn node(node: &Value) -> Result<Value, Refusal> {
    lower_in(properties(node)?, default_face())
}

/// The properties of a chart node with no other keys than a node's and no children.
pub(crate) fn properties(node: &Value) -> Result<&Map<String, Value>, Refusal> {
    let Some(fields) = node.as_object() else {
        return refuse("", "expected a node object");
    };

    if let Some(key) =
        fields.keys().find(|key| !["type", "properties", "children"].contains(&key.as_str()))
    {
        return refuse("", format!("unknown node key \"{}\"", shown(key)));
    }

    match fields.get("children") {
        None => {}
        Some(Value::Array(children)) if children.is_empty() => {}
        Some(_) => {
            return refuse(
                "/children",
                "a chart's data goes in its properties; its children must be empty",
            );
        }
    }

    match fields.get("properties") {
        Some(Value::Object(properties)) => Ok(properties),
        _ => refuse("/properties", "a chart needs a properties object"),
    }
}

/// The `view` a chart with these properties becomes, its labels measured in `face`.
pub(crate) fn lower_in(properties: &Map<String, Value>, face: FaceId) -> Result<Value, Refusal> {
    let chart = read(properties)?;
    let mut drawing = Drawing::new(&chart, face);
    let entries = legend::entries(&chart);
    let area = legend::place(&chart, &entries, &mut drawing);

    match chart.kind {
        Kind::Bar => bar::draw(&chart, area, &mut drawing)?,
        Kind::Line | Kind::Area => line::draw(&chart, area, &mut drawing)?,
        Kind::Scatter => line::scatter(&chart, area, &mut drawing)?,
        Kind::Pie | Kind::Donut => pie::draw(&chart, area, &mut drawing)?,
    }

    Ok(figure(&chart, properties, drawing))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Bar,
    Line,
    Area,
    Pie,
    Donut,
    Scatter,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Bar => "bar",
            Kind::Line => "line",
            Kind::Area => "area",
            Kind::Pie => "pie",
            Kind::Donut => "donut",
            Kind::Scatter => "scatter",
        }
    }

    fn is_round(self) -> bool {
        matches!(self, Kind::Pie | Kind::Donut)
    }
}

/// Where the legend goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    None,
    Top,
    Bottom,
    Right,
}

struct Series {
    name: String,
    values: Vec<f64>,
    color: String,
}

struct PointSeries {
    name: String,
    values: Vec<(f64, f64)>,
    color: String,
}

#[derive(Default)]
struct Axis {
    minimum: Option<f64>,
    maximum: Option<f64>,
    title: Option<String>,
}

struct Chart {
    kind: Kind,
    alt: Option<String>,
    categories: Option<Vec<String>>,
    series: Vec<Series>,
    points: Vec<PointSeries>,
    stacked: bool,
    horizontal: bool,
    legend: Place,
    value_labels: bool,
    grid: bool,
    data_table: bool,
    axis: Axis,
    width: f64,
    height: f64,
    font_size: f64,
}

impl Chart {
    /// How many places the category axis has.
    fn positions(&self) -> usize {
        match &self.categories {
            Some(categories) => categories.len(),
            None => self.series.first().map_or(0, |series| series.values.len()),
        }
    }
}

/// The text of a key the caller wrote: shortened, without control characters.
fn shown(key: &str) -> String {
    key.chars().filter(|character| !character.is_control()).take(40).collect()
}

fn flag(properties: &Map<String, Value>, name: &str) -> Result<Option<bool>, Refusal> {
    match properties.get(name) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => refuse(format!("/properties/{name}"), "expected a boolean"),
    }
}

/// A string of at most [`MAXIMUM_LABEL`] characters.
fn text(value: &Value, place: &str, what: &str) -> Result<String, Refusal> {
    match value.as_str() {
        Some(text) if text.chars().count() <= MAXIMUM_LABEL => Ok(text.to_owned()),
        _ => refuse(place, format!("{what} is a string of at most {MAXIMUM_LABEL} characters")),
    }
}

fn finite(value: &Value, place: &str) -> Result<f64, Refusal> {
    match value.as_f64() {
        Some(number) if number.is_finite() => Ok(number),
        _ => refuse(place, "expected a finite number"),
    }
}

/// A `#rgb` or `#rrggbb` color, written as `#rrggbb` in lower case.
fn color(value: &Value, place: &str) -> Result<String, Refusal> {
    let invalid = || refuse(place, "a series color is #rgb or #rrggbb");
    let Some(hex) = value.as_str().and_then(|text| text.strip_prefix('#')) else {
        return invalid();
    };

    if !hex.chars().all(|digit| digit.is_ascii_hexdigit()) {
        return invalid();
    }

    let hex = hex.to_ascii_lowercase();

    match hex.len() {
        3 => Ok(hex.chars().fold(String::from("#"), |mut color, digit| {
            color.push(digit);
            color.push(digit);
            color
        })),
        6 => Ok(format!("#{hex}")),
        _ => invalid(),
    }
}

/// The series a chart lists under `name`, each an object with known keys and a list of values,
/// and no more than [`MAXIMUM_POINTS`] values in all: bounded before a single number is read.
fn series_list<'v>(
    properties: &'v Map<String, Value>,
    name: &str,
    kind: Kind,
) -> Result<&'v [Value], Refusal> {
    let place = format!("/properties/{name}");
    let list = match properties.get(name) {
        Some(Value::Array(list)) if (1..=MAXIMUM_SERIES).contains(&list.len()) => list,
        _ => {
            let shape = if kind == Kind::Scatter { "[x, y] pairs" } else { "values" };

            return refuse(
                place,
                format!(
                    "a {} chart needs {name}: a list of 1 to {MAXIMUM_SERIES} series of {shape}",
                    kind.name()
                ),
            );
        }
    };
    let mut count = 0_usize;

    for (index, entry) in list.iter().enumerate() {
        let entry_place = format!("{place}/{index}");
        let Some(fields) = entry.as_object() else {
            return refuse(entry_place, "a series is an object with name, values and color");
        };

        if let Some(key) = fields.keys().find(|key| !SERIES_KEYS.contains(&key.as_str())) {
            return refuse(
                entry_place,
                format!(
                    "unknown series key \"{}\"; a series has name, values and color",
                    shown(key)
                ),
            );
        }

        let Some(values) = fields.get("values").and_then(Value::as_array) else {
            return refuse(format!("{entry_place}/values"), "a series needs a list of values");
        };

        count += values.len();
    }

    if count > MAXIMUM_POINTS {
        return refuse(
            place,
            format!("a chart has at most 2,000 values across its series, not {count}"),
        );
    }

    Ok(list)
}

/// The name and color of series `index`.
fn identity(entry: &Value, index: usize, place: &str) -> Result<(String, String), Refusal> {
    let name = match entry.get("name") {
        None => String::new(),
        Some(name) => text(name, &format!("{place}/name"), "a series name")?,
    };
    let color = match entry.get("color") {
        None => PALETTE[index % PALETTE.len()].to_owned(),
        Some(value) => color(value, &format!("{place}/color"))?,
    };

    Ok((name, color))
}

/// The values of a series entry that [`series_list`] checked.
fn values(entry: &Value) -> &[Value] {
    entry.get("values").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// Reads and checks a chart's properties: closed keys, bounded and finite data.
fn read(properties: &Map<String, Value>) -> Result<Chart, Refusal> {
    if let Some(key) = properties.keys().find(|key| !PROPERTIES.contains(&key.as_str())) {
        return refuse(
            "/properties",
            format!(
                "unknown property \"{}\"; a chart has only: {}",
                shown(key),
                PROPERTIES.join(", ")
            ),
        );
    }

    let kind = match properties.get("kind").and_then(Value::as_str) {
        Some("bar") => Kind::Bar,
        Some("line") => Kind::Line,
        Some("area") => Kind::Area,
        Some("pie") => Kind::Pie,
        Some("donut") => Kind::Donut,
        Some("scatter") => Kind::Scatter,
        _ => return refuse("/properties/kind", format!("kind is one of {}", KINDS.join(", "))),
    };
    let alt = match properties.get("alt") {
        None => None,
        Some(Value::String(alt)) if alt.encode_utf16().count() <= MAXIMUM_ALT => Some(alt.clone()),
        Some(Value::String(_)) => {
            return refuse("/properties/alt", "alternative text is at most 2000 characters");
        }
        Some(_) => return refuse("/properties/alt", "expected a string"),
    };

    flag(properties, "keepWithNext")?;
    if properties.get("break").is_some_and(|value| !value.is_boolean() && value != "page") {
        return refuse("/properties/break", super::tree::INVALID_BREAK);
    }

    let stacked = flag(properties, "stacked")?.unwrap_or(false);
    let horizontal = flag(properties, "horizontal")?.unwrap_or(false);
    let value_labels = flag(properties, "valueLabels")?.unwrap_or(false);
    let grid = flag(properties, "grid")?;
    let data_table = flag(properties, "dataTable")?.unwrap_or(false);

    if stacked && !matches!(kind, Kind::Bar | Kind::Line | Kind::Area) {
        return refuse("/properties/stacked", "stacked applies to bar, line and area charts");
    }
    if horizontal && kind != Kind::Bar {
        return refuse("/properties/horizontal", "horizontal applies to bar charts");
    }
    if value_labels && kind == Kind::Scatter {
        return refuse("/properties/valueLabels", "a scatter chart has no value labels");
    }
    if kind.is_round() && grid == Some(true) {
        return refuse("/properties/grid", format!("a {} has no grid", kind.name()));
    }
    if kind.is_round() && properties.contains_key("axis") {
        return refuse("/properties/axis", format!("a {} has no axis", kind.name()));
    }

    let legend = match properties.get("legend").map(Value::as_str) {
        None => None,
        Some(Some("none")) => Some(Place::None),
        Some(Some("top")) => Some(Place::Top),
        Some(Some("bottom")) => Some(Place::Bottom),
        Some(Some("right")) => Some(Place::Right),
        Some(_) => return refuse("/properties/legend", "legend is none, top, bottom or right"),
    };
    let categories = match properties.get("categories") {
        None => None,
        Some(Value::Array(list)) if list.len() > MAXIMUM_CATEGORIES => {
            return refuse(
                "/properties/categories",
                format!("a chart has at most {MAXIMUM_CATEGORIES} categories, not {}", list.len()),
            );
        }
        Some(Value::Array(list)) => Some(
            list.iter()
                .enumerate()
                .map(|(index, name)| {
                    text(name, &format!("/properties/categories/{index}"), "a category")
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => return refuse("/properties/categories", "categories is a list of strings"),
    };

    let mut series: Vec<Series> = Vec::new();
    let mut points = Vec::new();

    if kind == Kind::Scatter {
        if properties.contains_key("series") {
            return refuse("/properties/series", "a scatter chart takes points, not series");
        }
        if categories.is_some() {
            return refuse("/properties/categories", "a scatter chart has no categories");
        }

        for (index, entry) in series_list(properties, "points", kind)?.iter().enumerate() {
            let place = format!("/properties/points/{index}");
            let (name, color) = identity(entry, index, &place)?;
            let values = values(entry)
                .iter()
                .enumerate()
                .map(|(point, pair)| {
                    let place = format!("{place}/values/{point}");

                    match pair.as_array().map(Vec::as_slice) {
                        Some([x, y]) if x.is_number() && y.is_number() => {
                            Ok((finite(x, &place)?, finite(y, &place)?))
                        }
                        _ => refuse(place, "a point is [x, y], two finite numbers"),
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;

            points.push(PointSeries { name, values, color });
        }

        if points.iter().all(|series| series.values.is_empty()) {
            return refuse("/properties/points", "a scatter chart needs at least one point");
        }
    } else {
        if properties.contains_key("points") {
            return refuse("/properties/points", "points are for scatter charts; use series");
        }

        let list = series_list(properties, "series", kind)?;

        if kind.is_round() {
            if list.len() != 1 {
                return refuse(
                    "/properties/series",
                    format!("a {} takes exactly one series", kind.name()),
                );
            }
            if list[0].get("color").is_some() {
                return refuse(
                    "/properties/series/0/color",
                    format!("the slices of a {} take the palette's colors", kind.name()),
                );
            }
            if categories.is_none() {
                return refuse(
                    "/properties/categories",
                    format!("a {} needs categories, one per value", kind.name()),
                );
            }
        }

        for (index, entry) in list.iter().enumerate() {
            let place = format!("/properties/series/{index}");
            let (name, color) = identity(entry, index, &place)?;
            let values = values(entry)
                .iter()
                .enumerate()
                .map(|(value, number)| finite(number, &format!("{place}/values/{value}")))
                .collect::<Result<Vec<_>, _>>()?;
            let (expected, against) = match (&categories, series.first()) {
                (Some(categories), _) => (categories.len(), "the chart has"),
                (None, Some(first)) => (first.values.len(), "the first series has"),
                (None, None) => (values.len(), ""),
            };

            if values.len() != expected {
                let noun = if categories.is_some() { "categories" } else { "values" };

                return refuse(
                    format!("{place}/values"),
                    format!(
                        "this series has {} values and {against} {expected} {noun}",
                        values.len()
                    ),
                );
            }

            series.push(Series { name, values, color });
        }

        if series[0].values.is_empty() {
            return refuse("/properties/series/0/values", "a chart needs at least one value");
        }
    }

    let axis = match properties.get("axis") {
        None => Axis::default(),
        Some(Value::Object(fields)) => {
            if let Some(key) = fields.keys().find(|key| !AXIS_KEYS.contains(&key.as_str())) {
                return refuse(
                    "/properties/axis",
                    format!(
                        "unknown axis key \"{}\"; an axis has minimum, maximum and title",
                        shown(key)
                    ),
                );
            }

            let bound = |name: &str| {
                fields
                    .get(name)
                    .map(|value| finite(value, &format!("/properties/axis/{name}")))
                    .transpose()
            };
            let axis = Axis {
                minimum: bound("minimum")?,
                maximum: bound("maximum")?,
                title: fields
                    .get("title")
                    .map(|title| text(title, "/properties/axis/title", "an axis title"))
                    .transpose()?,
            };

            if let (Some(minimum), Some(maximum)) = (axis.minimum, axis.maximum)
                && minimum >= maximum
            {
                return refuse("/properties/axis", "the axis minimum must be below its maximum");
            }

            axis
        }
        Some(_) => {
            return refuse("/properties/axis", "axis is an object with minimum, maximum and title");
        }
    };

    let style = match properties.get("style") {
        None => None,
        Some(Value::Object(style)) => Some(style),
        Some(_) => return refuse("/properties/style", "style must be an object"),
    };
    let number = |name: &str, range: RangeInclusive<f64>, default: f64, what: &str| match style
        .and_then(|style| style.get(name))
    {
        None => Ok(default),
        Some(value) => match value.as_f64() {
            Some(number) if range.contains(&number) => Ok(number),
            _ => refuse(format!("/properties/style/{name}"), what.to_owned()),
        },
    };
    let width = number(
        "width",
        SIDE,
        DEFAULT_WIDTH,
        "a chart's width is a number of points from 36 to 1440",
    )?;
    let height = number(
        "height",
        SIDE,
        DEFAULT_HEIGHT,
        "a chart's height is a number of points from 36 to 1440",
    )?;
    let font_size = number(
        "fontSize",
        FONT_SIZE,
        DEFAULT_FONT_SIZE,
        "a chart's fontSize is a number of points from 4 to 72",
    )?;
    let legend = legend.unwrap_or(if kind.is_round() {
        Place::Right
    } else if series.len() + points.len() > 1 {
        Place::Bottom
    } else {
        Place::None
    });

    Ok(Chart {
        kind,
        alt,
        categories,
        series,
        points,
        stacked,
        horizontal,
        legend,
        value_labels,
        grid: grid.unwrap_or(!kind.is_round()),
        data_table,
        axis,
        width,
        height,
        font_size,
    })
}

/// A rectangle in points from the chart's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn right(&self) -> f64 {
        self.x + self.width
    }

    fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

/// Room kept around a plot for value labels, in points.
#[derive(Clone, Copy, Default)]
struct Margins {
    top: f64,
    right: f64,
    bottom: f64,
    left: f64,
}

/// A coordinate of the generated SVG: hundredths of a point, a whole number. Every shape is
/// written from these, so the SVG's text never depends on how a float is formatted.
fn units(points: f64) -> i64 {
    (points * 100.0).round() as i64
}

/// A length in points rounded to the hundredths the SVG uses, for a label's style.
fn rounded(points: f64) -> f64 {
    units(points) as f64 / 100.0
}

/// How a label is set in its box.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
        }
    }
}

/// One label: its text in a box, at most `lines` lines, with an ellipsis past them.
struct Label<'a> {
    text: String,
    rect: Rect,
    align: Align,
    lines: u32,
    /// Centered from top to bottom in its box, rather than set from its top.
    middle: bool,
    color: Option<&'a str>,
}

impl Label<'_> {
    /// A one-line label in the chart's text color, set from the top of its box.
    fn line(text: String, rect: Rect, align: Align) -> Self {
        Self { text, rect, align, lines: 1, middle: false, color: None }
    }
}

/// What a chart draws: the plot's SVG elements and its label nodes, in the chart's box.
struct Drawing {
    width: f64,
    height: f64,
    font_size: f64,
    /// The face the labels are set in, which measures them.
    face: FaceId,
    shapes: String,
    labels: Vec<Value>,
}

impl Drawing {
    fn new(chart: &Chart, face: FaceId) -> Self {
        Self {
            width: chart.width,
            height: chart.height,
            font_size: chart.font_size,
            face,
            shapes: String::new(),
            labels: Vec::new(),
        }
    }

    fn line_height(&self) -> f64 {
        self.font_size * LINE_HEIGHT
    }

    /// The width `text` takes on one line in the labels' face, with a little slack.
    fn text_width(&self, text: &str) -> f64 {
        f64::from(super::text::measure(text, self.face, self.font_size as f32)) + TEXT_SLACK
    }

    /// The width of the widest word of `text`: the narrowest box that sets it without
    /// breaking a word.
    fn word_width(&self, text: &str) -> f64 {
        text.split_whitespace().map(|word| self.text_width(word)).fold(0.0, f64::max)
    }

    /// The widest of `texts`.
    fn widest<'t>(&self, texts: impl IntoIterator<Item = &'t String>) -> f64 {
        texts.into_iter().map(|text| self.text_width(text)).fold(0.0, f64::max)
    }

    /// Adds a label, unless it is empty or its box is under a point wide.
    fn label(&mut self, label: Label<'_>) {
        let rect = label.rect;
        let left = units(rect.x);
        let width = units(rect.right()) - left;

        if width < 100 || label.text.is_empty() {
            return;
        }

        let (left, width) = (left as f64 / 100.0, width as f64 / 100.0);
        let mut style = json!({
            "width": width, "textAlign": label.align.name(), "maxLines": label.lines,
            "textOverflow": "ellipsis",
        });

        if let Some(color) = label.color {
            style["color"] = json!(color);
        }

        let top = rounded(rect.y);
        let mut text = json!({ "type": "text", "properties": { "role": "artifact" }, "children": [label.text] });

        if label.middle {
            text["properties"]["style"] = style;
            self.labels.push(
                json!({ "type": "view", "properties": { "role": "artifact", "style": {
                "position": "absolute", "left": left, "top": top, "width": width,
                "height": rounded(rect.height), "justifyContent": "center",
            } }, "children": [text] }),
            );
        } else {
            style["position"] = json!("absolute");
            style["left"] = json!(left);
            style["top"] = json!(top);
            text["properties"]["style"] = style;
            self.labels.push(text);
        }
    }

    /// Straight lines in one stroke, each from `(x1, y1)` to `(x2, y2)`.
    fn lines(&mut self, lines: &[(f64, f64, f64, f64)], color: &str, width: f64) {
        if lines.is_empty() {
            return;
        }

        let mut path = String::new();

        for (x1, y1, x2, y2) in lines {
            path.push_str(&format!("M{} {}L{} {}", units(*x1), units(*y1), units(*x2), units(*y2)));
        }

        self.shapes.push_str(&format!(
            "<path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>",
            units(width)
        ));
    }

    /// The plot as an SVG document over the chart's box, in hundredths of a point.
    fn svg(&self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\">{}</svg>",
            units(self.width),
            units(self.height),
            self.shapes
        )
    }
}

/// The most decimals a data value shows; smaller values are written with a power of ten.
const MAXIMUM_VALUE_DECIMALS: i32 = 15;

/// The text of a data value: the fewest decimals, up to three, that show it exactly. A value
/// that three decimals do not show keeps two significant digits instead, so `0.00012` reads
/// "0.00012", never "0.000"; one that would need more than 15 decimals for them is written with
/// a power of ten, `7e-16`.
pub(crate) fn value_text(value: f64) -> String {
    // Exact within binary noise relative to the value itself, so a tiny value is never zero.
    let exact = |value: f64, places: i32| {
        let scaled = value.abs() * 10f64.powi(places);

        !scaled.is_finite() || (scaled - scaled.round()).abs() <= 1e-9 * scaled
    };

    if let Some(places) = (0..=3).find(|places| exact(value, *places)) {
        return places_label(value, places);
    }

    let magnitude = value.abs().log10().floor() as i32;
    // Two significant digits after the zeros the magnitude puts behind the point.
    let places = (1 - magnitude).max(3);

    if places <= MAXIMUM_VALUE_DECIMALS {
        let places = (4..=places).find(|places| exact(value, *places)).unwrap_or(places);

        return places_label(value, places);
    }

    let mut exponent = magnitude;
    let mut mantissa = value / 10f64.powi(exponent);

    if places_label(mantissa.abs(), 1).len() > 3 {
        // 9.96 shows as 10.0: one more power of ten.
        exponent += 1;
        mantissa /= 10.0;
    }

    // Two significant digits: the mantissa to one decimal, which a whole number does not show.
    let mantissa = (mantissa * 10.0).round() / 10.0;
    let places = if exact(mantissa, 0) { 0 } else { 1 };

    format!("{}e{exponent}", places_label(mantissa, places))
}

/// A value axis: positions on its scale, and the ticks it labels and grids.
struct ValueAxis {
    scale: Scale,
    ticks: Vec<f64>,
}

impl ValueAxis {
    /// The axis for data from `low` to `high`, with zero when `include_zero`, held to the
    /// chart's `axis.minimum` and `axis.maximum` where set. Zero is added only to a side no
    /// bound holds, so a minimum above zero keeps its ticks; bars and areas, which grow from
    /// zero, then grow from the axis' start.
    fn new(chart: &Chart, low: f64, high: f64, include_zero: bool) -> Result<Self, Refusal> {
        let (pinned_low, pinned_high) = (chart.axis.minimum, chart.axis.maximum);
        let low = match pinned_low {
            Some(pinned) => pinned,
            None if include_zero => low.min(0.0),
            None => low,
        };
        let high = match pinned_high {
            Some(pinned) => pinned,
            None if include_zero => high.max(0.0),
            None => high,
        };

        if (pinned_low.is_some() || pinned_high.is_some()) && low >= high {
            return refuse(
                "/properties/axis",
                "the axis leaves no range: its minimum must be below its maximum",
            );
        }

        // `low` and `high` already reach zero where no bound holds them.
        let nice = Scale::nice(low, high, false);
        let minimum = pinned_low.unwrap_or(nice.minimum);
        let maximum = pinned_high.unwrap_or(nice.maximum);
        let ticks =
            nice.ticks().into_iter().filter(|tick| (minimum..=maximum).contains(tick)).collect();

        Ok(Self { scale: Scale { minimum, maximum, step: nice.step }, ticks })
    }

    /// An axis for data from `low` to `high` that no `axis` property holds: a scatter chart's
    /// horizontal one.
    fn free(low: f64, high: f64) -> Self {
        let scale = Scale::nice(low, high, false);

        Self { ticks: scale.ticks(), scale }
    }

    /// Where `value` lands, from 0 at the minimum to 1 at the maximum; values past the axis are
    /// held at its ends.
    fn position(&self, value: f64) -> f64 {
        f64::from(self.scale.position(value)).clamp(0.0, 1.0)
    }

    /// The ticks' labels, with the decimals of the step; a step finer than 15 decimals labels
    /// each tick as a data value, with a power of ten.
    fn tick_texts(&self) -> Vec<String> {
        let tiny = self.scale.step < 1e-15;

        self.ticks
            .iter()
            .map(|tick| if tiny { value_text(*tick) } else { label(*tick, self.scale.step) })
            .collect()
    }
}

/// The width of the column of tick labels left of a plot, gap included.
fn tick_column(drawing: &Drawing, area: Rect, texts: &[String]) -> f64 {
    drawing.widest(texts).min(area.width * 0.4) + GAP
}

/// The room an axis title takes above a plot.
fn title_room(chart: &Chart, drawing: &Drawing) -> f64 {
    if chart.axis.title.is_some() { drawing.line_height() + GAP } else { 0.0 }
}

fn fits(plot: Rect) -> Result<Rect, Refusal> {
    if plot.width < MINIMUM_PLOT || plot.height < MINIMUM_PLOT {
        return refuse(
            "/properties/style",
            "the chart is too small for its labels and legend: give it more width or height",
        );
    }

    Ok(plot)
}

/// The plot of a chart whose value axis runs up its left side: under the axis title and half a
/// line for the top tick label, right of the tick labels, `below` points above the bottom of
/// `area`, with `margins` kept free around it.
fn vertical_plot(
    chart: &Chart,
    drawing: &Drawing,
    area: Rect,
    ticks: &[String],
    below: f64,
    margins: Margins,
) -> Result<Rect, Refusal> {
    let top = area.y + title_room(chart, drawing) + drawing.line_height() / 2.0 + margins.top;
    let left = area.x + tick_column(drawing, area, ticks) + margins.left;

    fits(Rect {
        x: left,
        y: top,
        width: area.right() - margins.right - left,
        height: area.bottom() - below - margins.bottom - top,
    })
}

/// One tick in how many is labelled, so that labels `size` long fit between the ticks of an
/// axis `length` long.
fn every_tick(length: f64, axis: &ValueAxis, size: f64) -> usize {
    let spacing = match axis.ticks.as_slice() {
        [first, second, ..] => (axis.position(*second) - axis.position(*first)) * length,
        _ => return 1,
    };

    if spacing <= 0.0 { 1 } else { (size / spacing).ceil().max(1.0) as usize }
}

/// The axis title over the tick labels, and the tick labels left of `plot`, each on its tick.
/// Ticks closer than a line apart are labelled one in two, one in three...
fn left_ticks(chart: &Chart, drawing: &mut Drawing, area: Rect, plot: Rect, axis: &ValueAxis) {
    let texts = axis.tick_texts();
    let line = drawing.line_height();
    let column = tick_column(drawing, area, &texts) - GAP;

    if let Some(title) = &chart.axis.title {
        let rect = Rect { x: area.x, y: area.y, width: area.width, height: line };

        drawing.label(Label::line(title.clone(), rect, Align::Left));
    }

    let every = every_tick(plot.height, axis, line);

    for (index, (tick, text)) in axis.ticks.iter().zip(texts).enumerate() {
        if index % every == 0 {
            let y = plot.bottom() - axis.position(*tick) * plot.height;
            let rect = Rect { x: area.x, y: y - line / 2.0, width: column, height: line };

            drawing.label(Label::line(text, rect, Align::Right));
        }
    }
}

/// Tick labels under `plot`, centered on their ticks, in boxes no wider than halfway to the
/// neighbouring ticks labelled. Ticks closer than a label's width are labelled one in two, one in three...
fn bottom_ticks(drawing: &mut Drawing, area: Rect, plot: Rect, axis: &ValueAxis) {
    let texts = axis.tick_texts();
    // Room for the widest label and a gap, so an end label moved inward still clears the next.
    let every = every_tick(plot.width, axis, drawing.widest(&texts) + GAP);
    let shown: Vec<(f64, String)> = axis
        .ticks
        .iter()
        .zip(texts)
        .enumerate()
        .filter(|(index, _)| index % every == 0)
        .map(|(_, (tick, text))| (plot.x + axis.position(*tick) * plot.width, text))
        .collect();
    let line = drawing.line_height();

    for (index, (x, text)) in shown.iter().enumerate() {
        let before = index.checked_sub(1).and_then(|before| shown.get(before)).map(|tick| tick.0);
        let after = shown.get(index + 1).map(|tick| tick.0);
        // Halfway to the nearer neighbour, and no further than the chart's edges: the box stays
        // centered on its tick, so the label reads under it.
        let spacing = match (before, after) {
            (Some(before), Some(after)) => (x - before).min(after - x),
            (Some(before), None) => x - before,
            (None, Some(after)) => after - x,
            (None, None) => plot.width,
        };
        let half = (spacing / 2.0).min(x - area.x).min(area.right() - x);
        let width = drawing.text_width(text);
        // A label wider than that room at an edge moves inward only as far as it must, so its
        // tick stays under it.
        let (left, right) = if 2.0 * half >= width {
            (x - half, x + half)
        } else {
            let left = (x - width / 2.0).max(area.x).min(area.right() - width).max(area.x);

            (left, (left + width).min(area.right()))
        };
        let rect = Rect { x: left, y: plot.bottom() + GAP, width: right - left, height: line };

        drawing.label(Label::line(text.clone(), rect, Align::Center));
    }
}

/// The room under a plot for its category labels: two lines, half a line under the plot.
fn category_room(chart: &Chart, drawing: &Drawing) -> f64 {
    if chart.categories.as_ref().is_some_and(|categories| !categories.is_empty()) {
        2.5 * drawing.line_height()
    } else {
        GAP
    }
}

/// One category in how many is labelled: the fewest that gives each label `wanted` room in
/// bands `band` wide, raised by up to half when a larger step lands on the last category too.
fn every_category(count: usize, wanted: f64, band: f64) -> usize {
    let every = (wanted / band).ceil().max(1.0) as usize;

    if every == 1 || count < 2 {
        return 1.max(every);
    }

    (every..=every + every / 2).find(|step| (count - 1).is_multiple_of(*step)).unwrap_or(every)
}

/// Category labels under `plot`, one per band, at most two lines each and never broken inside
/// a word. Bands narrower than the longest word (within a few to ten characters) label one
/// category in two, one in three..., from the first: each label's box is centered on its band and
/// spans its share of the bands less a gap, so boxes never touch; the first and last boxes stop
/// at the chart's edges. A label whose own longest word is wider than its box keeps one line and
/// ends in an ellipsis. They start half a line under `top`, below the lowest tick label.
fn bottom_categories(chart: &Chart, drawing: &mut Drawing, area: Rect, plot: Rect, top: f64) {
    let Some(categories) = chart.categories.as_ref().filter(|names| !names.is_empty()) else {
        return;
    };
    let size = drawing.font_size;
    let band = plot.width / categories.len() as f64;
    let longest = categories.iter().map(|name| drawing.word_width(name)).fold(0.0, f64::max);
    let wanted = longest.clamp(MINIMUM_CATEGORY_WIDTH * size, MAXIMUM_CATEGORY_WIDTH * size) + GAP;
    let every = every_category(categories.len(), wanted, band);
    // Edges in half bands from the plot's left: neighbouring labels compute a shared edge alike.
    let edge = |half_bands: isize| plot.x + half_bands as f64 * band / 2.0;
    let height = 2.0 * drawing.line_height();
    let top = top + drawing.line_height() / 2.0;

    // Each label's box, centered on its band and spanning its group of bands less a gap.
    let mut boxes: Vec<(usize, Rect, Align)> = (0..categories.len())
        .step_by(every)
        .map(|index| {
            let middle = 2 * index as isize + 1;
            let left = edge(middle - every as isize).max(area.x);
            let right = edge(middle + every as isize).min(area.right());

            (
                index,
                Rect { x: left + GAP / 2.0, y: top, width: right - left - GAP, height },
                Align::Center,
            )
        })
        .collect();

    if every > 1 {
        edge_labels(drawing, categories, &mut boxes, plot, band, every as f64 * band - GAP);
    }

    for (index, rect, align) in boxes {
        let name = &categories[index];

        drawing.label(Label {
            text: name.clone(),
            rect,
            align,
            lines: if drawing.word_width(name) <= rect.width { 2 } else { 1 },
            middle: false,
            color: None,
        });
    }
}

/// Narrows a centered box about its middle so it lies between `left` and `right`. A neighbour
/// is only moved up to the edge of this box's text, so the text still fits.
fn narrow(rect: &mut Rect, left: f64, right: f64) {
    let middle = rect.x + rect.width / 2.0;
    let half = (rect.width / 2.0).min(middle - left).min(right - middle);

    *rect = Rect { x: middle - half, width: 2.0 * half, ..*rect };
}

/// Whether `text` sets whole, without an ellipsis, in at most two lines `width` wide: each word
/// fits, and the words filled greedily take two lines at most.
fn sets_whole(drawing: &Drawing, text: &str, width: f64) -> bool {
    let space = drawing.text_width(" ") - TEXT_SLACK;
    let mut lines = 1;
    let mut used = 0.0;

    for word in text.split_whitespace() {
        let word = drawing.text_width(word);

        if word > width {
            return false;
        }

        if used > 0.0 && used + space + word > width {
            lines += 1;
            used = word;
        } else {
            used += if used > 0.0 { space + word } else { word };
        }
    }

    lines <= 2
}

/// The first and last of thinned category labels, whose centered boxes the chart's edges cut.
/// The first category starts at the plot's left edge, so its label is set from there; the last
/// category ends at the right edge, so a label of the last category is set up to there. Each is
/// as wide as its neighbour's text leaves room for, up to a whole group (`group` wide). A last
/// label of an earlier category stays centered on its band (`band` wide), in a box narrowed to
/// the chart. One that still does not set whole is left out, so no label shown is cut short.
fn edge_labels(
    drawing: &Drawing,
    categories: &[String],
    boxes: &mut Vec<(usize, Rect, Align)>,
    plot: Rect,
    band: f64,
    group: f64,
) {
    // Where a centered label's text reaches, from its box's middle.
    let reach = |(index, rect, _): &(usize, Rect, Align)| {
        let half = drawing.text_width(&categories[*index]).min(rect.width) / 2.0;
        let middle = rect.x + rect.width / 2.0;

        (middle - half, middle + half)
    };

    if let Some(first) = boxes.first().copied() {
        let limit = boxes.get(1).map_or(plot.right(), |next| reach(next).0 - GAP);
        let width = (limit - plot.x).min(group);

        if sets_whole(drawing, &categories[first.0], width) {
            boxes[0] = (first.0, Rect { x: plot.x, width, ..first.1 }, Align::Left);

            if let Some(next) = boxes.get_mut(1) {
                narrow(&mut next.1, plot.x + width + GAP, f64::INFINITY);
            }
        } else {
            boxes.remove(0);
        }
    }

    if boxes.len() > 1
        && let Some(last) = boxes.last().copied()
    {
        let at = boxes.len() - 1;
        let before = &boxes[at - 1];
        let limit = if before.2 == Align::Left { before.1.right() } else { reach(before).1 } + GAP;
        let (rect, align) = if last.0 + 1 == categories.len() {
            let width = (plot.right() - limit).min(group);

            (Rect { x: plot.right() - width, width, ..last.1 }, Align::Right)
        } else {
            let middle = plot.x + (last.0 as f64 + 0.5) * band;
            let half = (group / 2.0).min(middle - limit).min(plot.right() - middle);

            (Rect { x: middle - half, width: 2.0 * half, ..last.1 }, Align::Center)
        };

        if rect.width > 0.0 && sets_whole(drawing, &categories[last.0], rect.width) {
            boxes[at] = (last.0, rect, align);

            if boxes[at - 1].2 == Align::Center {
                narrow(&mut boxes[at - 1].1, f64::NEG_INFINITY, rect.x - GAP);
            }
        } else {
            boxes.pop();
        }
    }
}

/// The width of the column of category labels left of a horizontal plot, gap included.
fn category_column(chart: &Chart, drawing: &Drawing, area: Rect) -> f64 {
    match &chart.categories {
        // On a narrow chart the share falls below the floor; the share wins.
        Some(categories) if !categories.is_empty() => (drawing.widest(categories) + GAP)
            .max(MINIMUM_CATEGORY_WIDTH * drawing.font_size)
            .min(area.width * 0.35),
        _ => 0.0,
    }
}

/// Category labels left of `plot`, in a column `width` wide from the left of `area`, right
/// aligned and centered on their bands. Bands shorter than a line are labelled one in two, one
/// in three..., from the first, and a label's box spans its share of the bands, never above the
/// chart nor below the plot, where the tick labels are. A label takes two lines only where its box is tall enough and its words fit.
fn left_categories(chart: &Chart, drawing: &mut Drawing, area: Rect, plot: Rect, width: f64) {
    let Some(categories) = chart.categories.as_ref().filter(|names| !names.is_empty()) else {
        return;
    };
    let line = drawing.line_height();
    let band = plot.height / categories.len() as f64;
    let every = every_category(categories.len(), line, band);
    let edge = |half_bands: isize| plot.y + half_bands as f64 * band / 2.0;

    for index in (0..categories.len()).step_by(every) {
        let middle = 2 * index as isize + 1;
        let top = edge(middle - every as isize).max(area.y);
        let bottom = edge(middle + every as isize).min(plot.bottom());
        let height = bottom - top;
        let name = &categories[index];
        let fits = height >= 2.0 * line && drawing.word_width(name) <= width - GAP;

        drawing.label(Label {
            text: name.clone(),
            rect: Rect { x: area.x, y: top, width: width - GAP, height },
            align: Align::Right,
            lines: if fits { 2 } else { 1 },
            middle: true,
            color: None,
        });
    }
}

/// Grid lines across `plot` at the axis ticks: horizontal ones when `across`, else vertical.
fn grid(chart: &Chart, drawing: &mut Drawing, plot: Rect, axis: &ValueAxis, across: bool) {
    if !chart.grid {
        return;
    }

    let lines: Vec<(f64, f64, f64, f64)> = axis
        .ticks
        .iter()
        .map(|tick| {
            let position = axis.position(*tick);

            if across {
                let y = plot.bottom() - position * plot.height;

                (plot.x, y, plot.right(), y)
            } else {
                let x = plot.x + position * plot.width;

                (x, plot.y, x, plot.bottom())
            }
        })
        .collect();

    drawing.lines(&lines, GRID_COLOR, 0.5);
}

/// One cell of the data table: its text, role and header scope.
struct Cell {
    text: String,
    role: &'static str,
    scope: Option<&'static str>,
}

/// The table assistive technology reads beside the plot: the categories as header cells, then
/// one row per series headed by its name. It sits invisibly over the chart and takes no room.
/// Its cells are never clipped: they wrap within the chart's width, set in the largest size up
/// to 2 pt (and down to 0.1 pt) at which every row fits the chart's height, so every number is
/// in the tagged text and, inside the chart's box, in what text extraction and search find.
fn data_table(chart: &Chart, face: FaceId) -> Value {
    let header = |text: String, scope| Cell { text, role: "headerCell", scope: Some(scope) };
    let value = |text: String| Cell { text, role: "cell", scope: None };
    let mut rows: Vec<Vec<Cell>> = Vec::new();

    if let Some(categories) = chart.categories.as_ref().filter(|names| !names.is_empty()) {
        let corner = chart.axis.title.clone().unwrap_or_default();

        rows.push(
            std::iter::once(header(corner, "column"))
                .chain(categories.iter().map(|name| header(name.clone(), "column")))
                .collect(),
        );
    }

    for series in &chart.series {
        rows.push(
            std::iter::once(header(series.name.clone(), "row"))
                .chain(series.values.iter().map(|number| value(value_text(*number))))
                .collect(),
        );
    }

    let columns = chart.points.iter().map(|series| series.values.len()).max().unwrap_or(0);

    for series in &chart.points {
        rows.push(
            std::iter::once(header(series.name.clone(), "row"))
                .chain((0..columns).map(|index| {
                    value(
                        series
                            .values
                            .get(index)
                            .map(|(x, y)| format!("{}, {}", value_text(*x), value_text(*y)))
                            .unwrap_or_default(),
                    )
                }))
                .collect(),
        );
    }

    let size = table_font_size(&rows, face, chart.width, chart.height);
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|cells| {
            let cells: Vec<Value> = cells
                .into_iter()
                .map(|cell| {
                    let mut properties =
                        json!({ "role": cell.role, "style": { "marginRight": size } });

                    if let Some(scope) = cell.scope {
                        properties["headerScope"] = json!(scope);
                    }

                    if cell.text.is_empty() {
                        // An empty cell keeps its place in the table's structure.
                        properties["rowSpan"] = json!(1);

                        return json!({ "type": "text", "properties": properties, "children": [] });
                    }

                    json!({ "type": "text", "properties": properties, "children": [cell.text] })
                })
                .collect();

            json!({ "type": "view", "properties": { "role": "row", "style": {
                "flexDirection": "row", "flexWrap": "wrap",
            } }, "children": cells })
        })
        .collect();

    json!({ "type": "view", "properties": { "role": "table", "style": {
        "position": "absolute", "left": 0, "top": 0, "width": chart.width, "opacity": 0,
        "fontSize": size, "lineHeight": LINE_HEIGHT,
    } }, "children": rows })
}

/// The data table's font size: the largest, from [`TABLE_FONT_SIZE`] down by steps of 15 % to
/// [`MINIMUM_TABLE_FONT_SIZE`], at which its rows, each wrapped like a flex row of cells followed
/// by a one-em margin within 95 % of `width`, take at most 95 % of `height`. Hundredths of a
/// point, rounded down.
fn table_font_size(rows: &[Vec<Cell>], face: FaceId, width: f64, height: f64) -> f64 {
    let widths: Vec<Vec<f64>> = rows
        .iter()
        .map(|cells| {
            cells
                .iter()
                .map(|cell| f64::from(super::text::measure(&cell.text, face, 1.0)))
                .collect()
        })
        .collect();
    let lines = |size: f64| -> usize {
        widths
            .iter()
            .map(|cells| {
                let (mut lines, mut used) = (1, 0.0);

                for cell in cells {
                    let item = (cell + 1.0) * size;

                    if used > 0.0 && used + item > width * 0.95 {
                        lines += 1;
                        used = 0.0;
                    }

                    used += item;
                }

                lines
            })
            .sum()
    };
    let mut size = TABLE_FONT_SIZE;

    while size > MINIMUM_TABLE_FONT_SIZE && lines(size) as f64 * size * LINE_HEIGHT > height * 0.95
    {
        size = (size * 0.85).max(MINIMUM_TABLE_FONT_SIZE);
    }

    (size * 100.0).floor() / 100.0
}

/// The chart's view: a plain group with the chart's own style around a box of the chart's size
/// holding the plot and its labels, and the data table when asked for. The plot is the one
/// figure, so the table is its sibling in the structure, not hidden under its description.
fn figure(chart: &Chart, properties: &Map<String, Value>, drawing: Drawing) -> Value {
    let table = chart.data_table.then(|| data_table(chart, drawing.face));
    let mut style = Map::new();

    style.insert("color".into(), json!(TEXT_COLOR));

    if let Some(Value::Object(own)) = properties.get("style") {
        for (key, value) in own {
            if !matches!(key.as_str(), "width" | "height") {
                style.insert(key.clone(), value.clone());
            }
        }
    }

    let mut plot = json!({ "role": "figure", "style": {
        "position": "absolute", "left": 0, "top": 0, "width": chart.width, "height": chart.height,
    } });

    // The plot stands for the chart in the structure. Without a description, PDF/UA refuses it
    // as it refuses any figure without alternative text.
    if let Some(alt) = &chart.alt {
        plot["alt"] = json!(alt);
    }

    plot["src"] = json!(drawing.svg());

    let mut content = vec![json!({ "type": "svg", "properties": plot, "children": [] })];

    content.extend(drawing.labels);

    let body = json!({ "type": "view", "properties": { "style": {
        "width": chart.width, "height": chart.height, "fontSize": chart.font_size,
        "lineHeight": LINE_HEIGHT,
    } }, "children": content });
    let mut children = vec![body];

    if let Some(table) = table {
        children.push(table);
    }

    let mut view = Map::new();

    view.insert("wrap".into(), json!(false));
    view.insert("style".into(), Value::Object(style));

    for name in ["keepWithNext", "break", "id"] {
        if let Some(value) = properties.get(name) {
            view.insert(name.into(), value.clone());
        }
    }

    json!({ "type": "view", "properties": view, "children": children })
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::{GAP, default_face, lower, value_text};
    use crate::layout::text::measure;
    use crate::layout::vector::{Allowance, Vector};

    fn properties(value: Value) -> Map<String, Value> {
        value.as_object().expect("an object").clone()
    }

    /// The strings of every text node in the lowered tree, in order.
    fn text_of(node: &Value) -> Vec<String> {
        fn visit(node: &Value, texts: &mut Vec<String>) {
            let text = node["type"] == "text";

            for child in node["children"].as_array().into_iter().flatten() {
                match child {
                    Value::String(string) if text => texts.push(string.clone()),
                    _ => visit(child, texts),
                }
            }
        }

        let mut texts = Vec::new();
        visit(node, &mut texts);
        texts
    }

    /// The nodes of the lowered tree, depth first.
    fn nodes(node: &Value) -> Vec<&Value> {
        let mut found = vec![node];

        for child in node["children"].as_array().into_iter().flatten() {
            if child.is_object() {
                found.extend(nodes(child));
            }
        }

        found
    }

    /// The source of the one svg node the chart draws its plot with.
    fn svg_of(node: &Value) -> String {
        let svgs: Vec<&Value> =
            nodes(node).into_iter().filter(|node| node["type"] == "svg").collect();

        assert_eq!(svgs.len(), 1, "one plot");
        svgs[0]["properties"]["src"].as_str().expect("an SVG source").to_owned()
    }

    #[derive(Debug)]
    struct Box {
        left: f64,
        top: f64,
        right: f64,
        bottom: f64,
    }

    /// The value of attribute `name` in an SVG element's text, in points.
    fn attribute(element: &str, name: &str) -> f64 {
        let start = element.find(&format!(" {name}=\"")).expect("the attribute") + name.len() + 3;
        let length = element[start..].find('"').expect("a closing quote");

        element[start..start + length].parse::<f64>().expect("a number") / 100.0
    }

    /// The bars of a lowered chart drawn as `rect` elements, in the order drawn.
    fn rectangles(node: &Value) -> Vec<Box> {
        svg_of(node)
            .split("<rect")
            .skip(1)
            .map(|element| {
                let (left, top) = (attribute(element, "x"), attribute(element, "y"));

                Box {
                    left,
                    top,
                    right: left + attribute(element, "width"),
                    bottom: top + attribute(element, "height"),
                }
            })
            .collect()
    }

    /// The plot parses as an svg node within every SVG budget of a document; the path segments
    /// it takes of the document's allowance.
    fn within_budgets(node: &Value) -> usize {
        let source = svg_of(node);
        let mut allowance = Allowance::default();

        assert!(source.len() <= 128 * 1024, "{} bytes", source.len());
        assert!(!source.contains("NaN") && !source.contains("inf"), "{source}");
        if let Err(reason) = Vector::parse(&source, &mut allowance) {
            panic!("{reason}");
        }

        Allowance::default().segments - allowance.segments
    }

    /// The labels of a lowered chart whose text is one of `names`, left to right, as (left,
    /// right, text, lines).
    fn category_labels(node: &Value, names: &[String]) -> Vec<(f64, f64, String, u64)> {
        let mut labels: Vec<(f64, f64, String, u64)> = nodes(node)
            .into_iter()
            .filter(|node| node["type"] == "text")
            .filter_map(|node| {
                let text = node["children"][0].as_str()?.to_owned();
                let style = &node["properties"]["style"];
                let left = style["left"].as_f64()?;

                names.contains(&text).then(|| {
                    assert_eq!(style["textOverflow"], "ellipsis");
                    let right = left + style["width"].as_f64().expect("a width");

                    (left, right, text, style["maxLines"].as_u64().expect("lines"))
                })
            })
            .collect();

        labels.sort_by(|a, b| a.0.total_cmp(&b.0));
        labels
    }

    #[test]
    fn a_bar_chart_lowers_to_a_figure_with_bars_axis_and_labels() {
        let lowered = lower(&properties(json!({
            "kind": "bar", "alt": "Revenue by month", "categories": ["Jan", "Feb"],
            "series": [{ "name": "Revenue", "values": [120, 87] }], "style": { "width": 360, "height": 200 }
        })), "/children/0").unwrap();
        // The chart's view is a plain group; the plot is the one figure, with the chart's alt.
        assert!(
            lowered["properties"].get("role").is_none()
                && lowered["properties"].get("alt").is_none()
        );
        let plot = nodes(&lowered).into_iter().find(|node| node["type"] == "svg").expect("a plot");
        assert_eq!(plot["properties"]["role"], "figure");
        assert_eq!(plot["properties"]["alt"], "Revenue by month");
        let texts = text_of(&lowered);
        assert!(texts.contains(&"Jan".to_owned()) && texts.contains(&"120".to_owned()));
        assert_eq!(rectangles(&lowered).len(), 2);
    }

    #[test]
    fn narrow_charts_with_legends_and_category_columns_never_panic() {
        // A right legend's column, a band legend's cell and a horizontal chart's category
        // column each have a floor in font sizes and a ceiling in the chart's width; on a
        // narrow chart the ceiling falls below the floor, and the ceiling wins.
        for width in [1.0, 10.0, 30.0, 60.0, 90.0, 113.0, 120.0] {
            for (kind, horizontal) in
                [("bar", false), ("bar", true), ("line", false), ("pie", false)]
            {
                for legend in ["right", "top", "bottom"] {
                    let chart = json!({
                        "kind": kind, "horizontal": horizontal, "legend": legend, "alt": "Narrow",
                        "categories": ["North region", "South region"],
                        "series": [{ "name": "Revenue this year", "values": [3, 4] },
                                   { "name": "Revenue last year", "values": [2, 5] }],
                        "style": { "width": width, "height": 120 }
                    });
                    let _ = lower(&properties(chart), "/c");
                }
            }
        }
    }

    #[test]
    fn negative_bars_hang_from_a_drawn_zero_line() {
        let lowered = lower(&properties(json!({ "kind": "bar", "alt": "Net", "categories": ["A", "B"],
            "series": [{ "name": "Net", "values": [10, -5] }], "style": { "width": 300, "height": 150 } })), "/c").unwrap();
        let bars = rectangles(&lowered);
        assert!(bars[1].top >= bars[0].bottom - 0.01);
        assert!(bars[0].right <= bars[1].left, "side by side: {bars:?}");

        // The zero line is drawn where both bars meet, over the plot's width.
        let zero = format!(" {}L", (bars[0].bottom * 100.0).round());
        let source = svg_of(&lowered);
        let axis =
            source.split("<path").find(|path| path.contains("#94a3b8")).expect("an axis line");
        assert!(axis.contains(&zero), "{axis} at {zero}");
        // Every label but the plot is an artifact: the figure reads as one unit.
        let labels = nodes(&lowered).into_iter().filter(|node| node["type"] == "text");
        assert!(labels.into_iter().all(|label| label["properties"]["role"] == "artifact"));
    }

    #[test]
    fn bad_pies_and_oversized_data_are_refused() {
        let pie = |values: Value| {
            lower(
                &properties(json!({ "kind": "pie", "alt": "x", "categories": ["A", "B"],
            "series": [{ "name": "s", "values": values }] })),
                "/c",
            )
        };
        assert_eq!(
            pie(json!([0, 0])).unwrap_err(),
            "Pressjet chart at /c: a pie needs a positive total"
        );
        assert_eq!(
            pie(json!([3, -1])).unwrap_err(),
            "Pressjet chart at /c: a pie cannot show a negative value"
        );
        assert!(pie(json!([1, 0])).is_ok());
        let many: Vec<f64> = vec![1.0; 2_001];
        assert!(lower(&properties(json!({ "kind": "line", "alt": "x", "series": [{ "name": "s", "values": many }] })), "/c").is_err());
    }

    #[test]
    fn data_that_is_not_bounded_and_finite_is_refused_where_it_is() {
        let chart = |value: Value| lower(&properties(value), "/c").unwrap_err();
        let categories: Vec<String> = (0..367).map(|day| format!("{day}")).collect();
        let series: Vec<Value> = (0..13).map(|_| json!({ "values": [1] })).collect();

        assert_eq!(
            chart(json!({ "kind": "bar", "series": [{ "values": [1, "2"] }] })),
            "Pressjet chart at /c/properties/series/0/values/1: expected a finite number"
        );
        assert!(
            chart(json!({ "kind": "bar", "categories": categories, "series": [] })).contains("366")
        );
        assert!(
            chart(json!({ "kind": "bar", "series": series }))
                .starts_with("Pressjet chart at /c/properties/series:")
        );
        assert_eq!(
            chart(json!({ "kind": "bar", "series": [{ "values": [1] }], "shadow": true })),
            "Pressjet chart at /c/properties: unknown property \"shadow\"; a chart has only: kind, alt, categories, series, points, stacked, horizontal, legend, valueLabels, grid, dataTable, axis, style, keepWithNext, break, id"
        );
        assert!(
            chart(json!({ "kind": "radar", "series": [{ "values": [1] }] }))
                .starts_with("Pressjet chart at /c/properties/kind:")
        );
        assert!(
            chart(json!({ "kind": "scatter", "points": [{ "values": [[1]] }] }))
                .starts_with("Pressjet chart at /c/properties/points/0/values/0:")
        );
        assert!(
            chart(json!({ "kind": "bar", "categories": ["A"], "series": [{ "values": [1, 2] }] }))
                .starts_with("Pressjet chart at /c/properties/series/0/values:")
        );
        assert!(
            chart(json!({ "kind": "bar", "series": [{ "values": [1], "color": "blue" }] }))
                .starts_with("Pressjet chart at /c/properties/series/0/color:")
        );
        // Stacking past the largest float is refused rather than drawn from infinity.
        assert!(
            lower(
                &properties(json!({ "kind": "bar", "stacked": true,
            "series": [{ "values": [1e308] }, { "values": [1e308] }] })),
                "/c"
            )
            .is_err()
        );
    }

    #[test]
    fn equal_or_zero_values_still_draw_on_an_axis_with_a_span() {
        for kind in ["bar", "line", "area"] {
            for values in [json!([0, 0, 0]), json!([5, 5, 5]), json!([-2, -2, -2])] {
                let lowered = lower(
                    &properties(json!({ "kind": kind, "alt": "Flat",
                    "categories": ["A", "B", "C"], "series": [{ "name": "s", "values": values }],
                    "valueLabels": true })),
                    "/c",
                )
                .unwrap_or_else(|error| panic!("{kind} {values}: {error}"));

                within_budgets(&lowered);
                // At least two ticks: the axis spans something.
                assert!(
                    text_of(&lowered).iter().filter(|text| text.parse::<f64>().is_ok()).count()
                        >= 2
                );
            }
        }
    }

    #[test]
    fn a_whole_pie_is_a_circle_and_a_whole_donut_a_ring() {
        for kind in ["pie", "donut"] {
            let lowered = lower(
                &properties(json!({ "kind": kind, "alt": "All A", "categories": ["A", "B"],
                "series": [{ "name": "s", "values": [4, 0] }] })),
                "/c",
            )
            .unwrap();
            let source = svg_of(&lowered);

            assert_eq!(source.matches("<circle").count(), 1, "{source}");
            assert!(!source.contains("<path"), "{source}");
            within_budgets(&lowered);
        }

        let split = lower(
            &properties(json!({ "kind": "donut", "alt": "Split", "categories": ["A", "B", "C"],
            "series": [{ "name": "s", "values": [1, 2, 3] }] })),
            "/c",
        )
        .unwrap();
        assert_eq!(svg_of(&split).matches("<path").count(), 3);
        // The legend names each slice.
        let texts = text_of(&split);
        assert!(["A", "B", "C"].iter().all(|name| texts.contains(&(*name).to_owned())));
    }

    #[test]
    fn category_labels_are_clamped_to_two_lines_and_never_overlap() {
        for count in [6, 40, 366] {
            let categories: Vec<String> =
                (0..count).map(|index| format!("A rather long category name {index}")).collect();
            let values: Vec<f64> = (0..count).map(|index| index as f64).collect();
            let lowered = lower(
                &properties(json!({ "kind": "bar", "alt": "Long", "categories": categories,
                "series": [{ "name": "s", "values": values }] })),
                "/c",
            )
            .unwrap();
            let labels = category_labels(&lowered, &categories);

            assert!(!labels.is_empty());
            // Inside the chart every label keeps two lines; the first and last stop at its edges.
            let inner = &labels[1..labels.len().saturating_sub(1).max(1)];
            assert!(inner.iter().all(|label| label.3 == 2), "{labels:?}");
            // Labels never touch: a gap separates their boxes.
            assert!(
                labels.windows(2).all(|pair| pair[1].0 >= pair[0].1 + GAP - 0.02),
                "{count}: {labels:?}"
            );
            assert!(labels.iter().all(|label| label.0 >= 0.0 && label.1 <= 360.0 + 1e-9));
            within_budgets(&lowered);
        }
    }

    #[test]
    fn category_labels_never_break_inside_a_word() {
        let width = |text: &str| f64::from(measure(text, default_face(), 8.0));

        for (count, name) in [
            (12, "Administration"),
            (30, "Administration"),
            (8, "Supercalifragilisticexpialidocious"),
        ] {
            let categories: Vec<String> =
                (0..count).map(|index| format!("{name} {index}")).collect();
            let values: Vec<f64> = (0..count).map(|index| index as f64 + 1.0).collect();
            let lowered = lower(
                &properties(json!({ "kind": "bar", "alt": "Words", "categories": categories,
                "series": [{ "name": "s", "values": values }] })),
                "/c",
            )
            .unwrap();
            let labels = category_labels(&lowered, &categories);

            assert!(!labels.is_empty());
            for (left, right, text, lines) in &labels {
                let widest = text.split_whitespace().map(width).fold(0.0, f64::max);

                // Two lines only where every word fits; otherwise one line ending in an ellipsis.
                assert!(
                    *lines == 1 || widest <= right - left,
                    "{count} {text:?}: {widest} in {}",
                    right - left
                );
            }
            // Names whose words fit are thinned by the longest word, so they keep two lines, but
            // for the first and last, whose boxes stop at the chart's edges.
            if name == "Administration" {
                let inner = &labels[1..labels.len() - 1];

                assert!(inner.iter().all(|label| label.3 == 2), "{labels:?}");
            }
        }
    }

    #[test]
    fn legend_names_are_measured_in_their_face() {
        let lowered = lower(
            &properties(json!({ "kind": "pie", "alt": "Share",
            "categories": ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"],
            "series": [{ "values": [42, 23, 17, 11, 7] }] })),
            "/c",
        )
        .unwrap();
        let legend: Vec<&Value> = nodes(&lowered)
            .into_iter()
            .filter(|node| node["type"] == "text" && node["children"][0] == "Gamma")
            .collect();
        let room = legend[0]["properties"]["style"]["width"].as_f64().expect("a width");

        assert!(f64::from(measure("Gamma", default_face(), 8.0)) <= room, "{room}");
    }

    #[test]
    fn value_labels_of_lines_and_areas_need_a_single_series() {
        let chart = |series: Value| {
            text_of(
                &lower(
                    &properties(json!({ "kind": "line", "alt": "x", "categories": ["A", "B"],
                "series": series, "valueLabels": true, "legend": "none" })),
                    "/c",
                )
                .unwrap(),
            )
        };

        assert!(chart(json!([{ "values": [17, 23] }])).contains(&"17".to_owned()));
        assert!(
            !chart(json!([{ "values": [17, 23] }, { "values": [3, 4] }]))
                .contains(&"17".to_owned())
        );
    }

    #[test]
    fn thinned_categories_start_with_the_first() {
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
        let labelled = |width: f64| {
            let lowered = lower(
                &properties(json!({ "kind": "bar", "alt": "Months", "categories": months,
                "series": [{ "values": [3, 5, 2, 8, 6, 4, 7, 9, 5, 6, 8, 4] }],
                "style": { "width": width, "height": 160 } })),
                "/c",
            )
            .unwrap();

            category_labels(&lowered, &months).into_iter().map(|label| label.2).collect::<Vec<_>>()
        };

        for width in [160.0, 360.0] {
            let shown = labelled(width);

            assert_eq!(shown.first().map(String::as_str), Some("January"), "{width}: {shown:?}");
            assert!(shown.len() < 12, "{width}: {shown:?}");
        }
        // Wide enough for every month: December too.
        assert_eq!(labelled(900.0), months);

        // A step that lands on the last category is preferred when it is close.
        assert_eq!(super::every_category(13, 50.0, 25.0), 2);
        assert_eq!(super::every_category(12, 50.0, 25.0), 2);
        assert_eq!(super::every_category(10, 50.0, 25.0), 3);
        assert_eq!(super::every_category(366, 60.0, 1.0), 73);
        assert_eq!(super::every_category(366, 90.0, 1.0), 90);
    }

    #[test]
    fn edge_labels_stay_whole() {
        let width = |text: &str| f64::from(measure(text, default_face(), 8.0));

        for days in [30_u32, 90] {
            let dates: Vec<String> = (0..days)
                .map(|day| format!("2026-{:02}-{:02}", 1 + day / 30, 1 + day % 30))
                .collect();
            let values: Vec<f64> = (0..days).map(f64::from).collect();

            for chart_width in [240.0, 360.0, 480.0] {
                let lowered = lower(&properties(json!({ "kind": "line", "alt": "Days", "categories": dates,
                    "series": [{ "values": values }], "style": { "width": chart_width, "height": 160 } })), "/c")
                .unwrap();
                let labels = category_labels(&lowered, &dates);
                let case = format!("{days} days at {chart_width}");

                assert!(labels.len() >= 2, "{case}: {labels:?}");
                // Every label shown is whole: the date fits its box, so no ellipsis is drawn.
                for (left, right, text, _) in &labels {
                    assert!(width(text) <= right - left, "{case}: {text} in {}", right - left);
                }
                // The first label shown is one of the first dates, and boxes never touch.
                let first = dates.iter().position(|date| *date == labels[0].2).expect("a date");
                assert!(first <= (days as usize) / labels.len(), "{case}: {labels:?}");
                assert!(
                    labels.windows(2).all(|pair| pair[1].0 >= pair[0].1 + GAP - 0.02),
                    "{case}: {labels:?}"
                );
                // Only the final date is set up to the right edge; an earlier last label stays on
                // its own band.
                for node in nodes(&lowered) {
                    let style = &node["properties"]["style"];

                    if node["type"] == "text"
                        && style["maxLines"] == 2
                        && style["textAlign"] == "right"
                    {
                        assert_eq!(node["children"][0], json!(dates.last()), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn bottom_value_ticks_are_labelled_under_their_ticks() {
        let scatter = json!({ "kind": "scatter", "alt": "x", "style": { "width": 520, "height": 200 },
            "points": [{ "name": "a", "values": [[0.4, 3], [6.9, 8], [3.2, 5]] },
                       { "name": "b", "values": [[1.1, 2], [5.5, 9]] }] });
        let bars = json!({ "kind": "bar", "alt": "x", "horizontal": true, "style": { "width": 360 },
            "categories": ["Administration and finance", "Engineering", "Sales"],
            "series": [{ "values": [420, 310, 960] }] });

        for chart in [scatter, bars] {
            let lowered = lower(&properties(chart.clone()), "/c").unwrap();
            let source = svg_of(&lowered);
            // The x of every vertical grid line: the value ticks.
            let ticks: Vec<f64> = source
                .split("<path")
                .filter(|path| path.contains("#e2e8f0"))
                .flat_map(|path| path.split('M').skip(1).map(str::to_owned).collect::<Vec<_>>())
                .filter_map(|line| {
                    let numbers: Vec<f64> = line
                        .split(['L', ' ', '"'])
                        .filter_map(|number| number.parse::<f64>().ok())
                        .collect();

                    (numbers.len() >= 4 && numbers[0] == numbers[2]).then(|| numbers[0] / 100.0)
                })
                .collect();
            let labels: Vec<(f64, String)> = nodes(&lowered)
                .into_iter()
                .filter(|node| {
                    node["type"] == "text" && node["properties"]["style"]["maxLines"] == 1
                })
                .filter_map(|node| {
                    let text = node["children"][0].as_str()?;
                    let style = &node["properties"]["style"];

                    text.replace(',', "").parse::<f64>().ok()?;
                    let middle = style["left"].as_f64()? + style["width"].as_f64()? / 2.0;

                    ticks
                        .iter()
                        .any(|tick| (tick - middle).abs() < 3.0)
                        .then(|| (middle, text.to_owned()))
                })
                .collect();

            assert!(labels.len() >= 4, "{chart}: {labels:?} on {ticks:?}");
            for (middle, text) in &labels {
                assert!(
                    ticks.iter().any(|tick| (tick - middle).abs() <= 0.02),
                    "{text} at {middle}, ticks {ticks:?}"
                );
            }
            // The first and last ticks are labelled.
            for tick in [
                ticks.iter().copied().fold(f64::INFINITY, f64::min),
                ticks.iter().copied().fold(0.0, f64::max),
            ] {
                assert!(
                    labels.iter().any(|(middle, _)| (middle - tick).abs() <= 0.02),
                    "{tick}: {labels:?}"
                );
            }
        }
    }

    #[test]
    fn a_minimum_above_zero_keeps_its_ticks() {
        for kind in ["bar", "area", "line"] {
            let lowered = lower(&properties(json!({ "kind": kind, "alt": "x", "categories": ["A", "B", "C", "D"],
                "series": [{ "values": [96, 97.5, 99.2, 98] }], "axis": { "minimum": 95, "maximum": 100 } })), "/c")
            .unwrap();
            let ticks: Vec<String> =
                text_of(&lowered).into_iter().filter(|text| text.parse::<f64>().is_ok()).collect();

            assert_eq!(ticks, ["95", "96", "97", "98", "99", "100"], "{kind}");
        }

        // Bars grow from the axis' start: the first bar's bottom is the plot's bottom.
        let lowered = lower(
            &properties(json!({ "kind": "bar", "alt": "x", "categories": ["A", "B"],
            "series": [{ "values": [96, 99] }], "axis": { "minimum": 95 } })),
            "/c",
        )
        .unwrap();
        let bars = rectangles(&lowered);

        assert!(
            (bars[0].bottom - bars[1].bottom).abs() < 0.01 && bars[0].top > bars[1].top,
            "{bars:?}"
        );
    }

    #[test]
    fn small_values_keep_their_significant_digits() {
        assert_eq!(value_text(0.00012), "0.00012");
        assert_eq!(value_text(0.0001234), "0.00012");
        assert_eq!(value_text(1.0 / 3.0), "0.333");
        assert_eq!(value_text(120.0), "120");
        assert_eq!(value_text(-1_250_000.5), "-1,250,000.5");
        assert_eq!(value_text(0.0), "0");
        assert_eq!(value_text(-2.5e-9), "-0.0000000025");
        assert_eq!(value_text(1e-20), "1e-20");
        assert_eq!(value_text(7e-16), "7e-16");
        assert_eq!(value_text(-9.96e-17), "-1e-16");
        // Ticks of such small data are never all "0".
        for (low, high) in [(-2.5e-9, 7e-16), (1e-20, 3e-20)] {
            let lowered = lower(
                &properties(json!({ "kind": "line", "alt": "Tiny",
                "categories": ["a", "b"], "series": [{ "values": [low, high] }] })),
                "/c",
            )
            .unwrap();
            let ticks: Vec<String> =
                text_of(&lowered).into_iter().filter(|text| text != "a" && text != "b").collect();

            assert!(ticks.iter().filter(|tick| *tick != "0").count() >= 2, "{ticks:?}");
        }
    }

    #[test]
    fn a_slice_just_short_of_the_whole_is_still_drawn() {
        for kind in ["pie", "donut"] {
            for values in [json!([99_999, 1]), json!([999_999, 1])] {
                let lowered = lower(
                    &properties(json!({ "kind": kind, "alt": "x", "categories": ["A", "B"],
                    "series": [{ "values": values }] })),
                    "/c",
                )
                .unwrap();
                let source = svg_of(&lowered);
                let big = source.split("<path").nth(1).expect("the big slice");

                // Its outline is two half arcs through the far side, never one arc between two
                // ends that round to the same point.
                assert!(big.matches('A').count() >= 2, "{big}");
                within_budgets(&lowered);
            }
        }
    }

    #[test]
    fn alternative_text_is_bounded() {
        let alt = "x".repeat(2_001);
        let refusal = lower(
            &properties(json!({ "kind": "bar", "alt": alt, "series": [{ "values": [1] }] })),
            "/c",
        )
        .unwrap_err();

        assert_eq!(
            refusal,
            "Pressjet chart at /c/properties/alt: alternative text is at most 2000 characters"
        );
    }

    #[test]
    fn the_largest_charts_fit_the_svg_budgets() {
        let ramp = |count: usize| -> Vec<f64> {
            (0..count).map(|index| (index % 97) as f64 - 30.0).collect()
        };
        let days: Vec<String> = (1..=366).map(|day| format!("Day {day}")).collect();
        // 2,000 values as one line, with the categories left out, and as an area.
        for kind in ["line", "area"] {
            within_budgets(
                &lower(
                    &properties(json!({ "kind": kind, "alt": "x",
                "series": [{ "name": "s", "values": ramp(2_000) }] })),
                    "/c",
                )
                .unwrap(),
            );
        }
        // A year of days in five series (1,830 bars, within the 2,000 values), each way.
        let five: Vec<Value> = (0..5)
            .map(|index| json!({ "name": format!("S{index}"), "values": ramp(366) }))
            .collect();
        for (stacked, horizontal) in [(false, false), (true, false), (false, true), (true, true)] {
            within_budgets(
                &lower(
                    &properties(json!({ "kind": "bar", "alt": "x", "categories": days,
                "series": five, "stacked": stacked, "horizontal": horizontal, "valueLabels": true,
                "dataTable": true, "legend": "right" })),
                    "/c",
                )
                .unwrap(),
            );
        }
        // Twelve series of 166 bars: 1,992 bars, the most series.
        let twelve: Vec<Value> = (0..12)
            .map(|index| json!({ "name": format!("S{index}"), "values": ramp(166) }))
            .collect();
        within_budgets(
            &lower(&properties(json!({ "kind": "bar", "alt": "x", "series": twelve })), "/c")
                .unwrap(),
        );
        // 2,000 scatter points and a pie of 366 slices.
        let points: Vec<Value> =
            (0..2_000).map(|index| json!([index as f64 / 7.0, (index % 13) as f64])).collect();
        let segments = within_budgets(
            &lower(
                &properties(json!({ "kind": "scatter", "alt": "x",
            "points": [{ "name": "p", "values": points }] })),
                "/c",
            )
            .unwrap(),
        );
        // Two segments a dot: five of these fit one document's SVG allowance.
        assert!(segments <= 4_100, "{segments} segments");
        let slices: Vec<f64> = (0..366).map(|index| 1.0 + index as f64).collect();
        within_budgets(
            &lower(
                &properties(json!({ "kind": "pie", "alt": "x", "categories": days,
            "series": [{ "name": "s", "values": slices }], "valueLabels": true })),
                "/c",
            )
            .unwrap(),
        );
    }

    #[test]
    fn the_same_chart_gives_the_same_nodes() {
        let chart = properties(json!({ "kind": "donut", "alt": "x", "categories": ["A", "B", "C"],
            "series": [{ "name": "s", "values": [0.1, 0.2, 0.30000000000000004] }], "valueLabels": true }));
        let first = lower(&chart, "/c").unwrap();

        assert_eq!(first, lower(&chart, "/c").unwrap());
        // Value labels never show float noise.
        assert!(text_of(&first).contains(&"0.3".to_owned()), "{:?}", text_of(&first));
    }

    /// A `<pressjet-chart>` element with the properties of a chart node: data in `data`, the
    /// other properties as attributes, and the size as CSS pixels.
    fn element(chart: &Map<String, Value>) -> String {
        let escape = |text: &str| text.replace('&', "&amp;").replace('"', "&quot;");
        let mut attributes = String::new();
        let mut data = Map::new();
        let mut css = String::new();

        for (key, value) in chart {
            let mut attribute = |name: &str, text: String| {
                attributes.push_str(&format!(" {name}=\"{}\"", escape(&text)));
            };

            match key.as_str() {
                "categories" | "series" | "points" => {
                    data.insert(key.clone(), value.clone());
                }
                "kind" | "alt" | "legend" | "grid" | "stacked" | "horizontal" => {
                    attribute(key, value.as_str().map_or_else(|| value.to_string(), str::to_owned));
                }
                "valueLabels" => attribute("value-labels", value.to_string()),
                "dataTable" => attribute("data-table", value.to_string()),
                "axis" => {
                    for (key, value) in value.as_object().expect("an axis object") {
                        match key.as_str() {
                            "minimum" => attribute("axis-min", value.to_string()),
                            "maximum" => attribute("axis-max", value.to_string()),
                            _ => attribute("axis-title", value.as_str().expect("a title").into()),
                        }
                    }
                }
                "style" => {
                    for (key, value) in value.as_object().expect("a style object") {
                        let points = value.as_f64().expect("a length in points");

                        css.push_str(&format!("{key}:{}px;", points / 0.75));
                    }
                }
                _ => panic!("no attribute for {key}"),
            }
        }

        format!(
            "<pressjet-chart{attributes} data=\"{}\" style=\"{css}\"></pressjet-chart>",
            escape(&Value::Object(data).to_string())
        )
    }

    /// The chart nodes HTML compiles to, and its `ignored_html` findings.
    fn compiled(html: &str) -> (Vec<Value>, Vec<String>) {
        let request = json!({ "version": 1, "html": html });
        let compiled = pressjet_html::compile(
            request.as_object().expect("an object"),
            &crate::font_families(),
        )
        .expect("HTML with a chart compiles");
        let charts = nodes(&compiled.body["layout"])
            .into_iter()
            .filter(|node| node["type"] == "chart")
            .cloned()
            .collect();
        let ignored = compiled
            .diagnostics
            .list
            .iter()
            .filter(|entry| entry.code == "ignored_html")
            .map(|entry| entry.message.clone())
            .collect();

        (charts, ignored)
    }

    /// The HTML compiler cannot read the engine's chart rules, so it repeats them: across every
    /// kind with data and options that reach each refusal, it draws a chart exactly when this
    /// node draws it, the same chart, and reports the element otherwise.
    #[test]
    fn html_charts_are_refused_exactly_where_chart_nodes_are() {
        let long = "x".repeat(201);
        let many_categories: Vec<String> = (0..367).map(|day| day.to_string()).collect();
        let thirteen: Vec<Value> = (0..13).map(|_| json!({ "values": [1] })).collect();
        let data = [
            json!({ "categories": ["A", "B", "C"], "series": [{ "name": "s", "values": [1, 2, 3] }] }),
            json!({ "series": [{ "values": [1, -2, 3] }, { "values": [4, 5, -6] }] }),
            json!({ "categories": ["A", "B"], "series": [{ "values": [3, -1] }] }),
            json!({ "categories": ["A", "B"], "series": [{ "values": [0, 0] }] }),
            json!({ "categories": ["A", "B"], "series": [{ "values": [1e308, 1e308] }] }),
            json!({ "series": [{ "values": [1e308, 1] }, { "values": [1e308, 1] }] }),
            json!({ "series": [{ "values": [-1e308] }, { "values": [-1e308] }] }),
            json!({ "categories": ["A", "B"], "series": [{ "values": [1] }] }),
            json!({ "series": [{ "values": [1, 2] }, { "values": [1] }] }),
            json!({ "series": [{ "values": [] }] }),
            json!({ "categories": [], "series": [{ "values": [] }] }),
            json!({ "categories": ["A"], "series": [{ "values": [1], "color": "#0af" }] }),
            json!({ "series": [{ "values": [1], "color": "blue" }] }),
            json!({ "series": [{ "values": [1], "color": "#0a" }] }),
            json!({ "series": thirteen }),
            json!({ "series": [{ "values": vec![1; 2_001] }] }),
            json!({ "categories": many_categories, "series": [{ "values": [1] }] }),
            json!({ "categories": [long], "series": [{ "values": [1] }] }),
            json!({ "categories": [1], "series": [{ "values": [1] }] }),
            json!({ "categories": "A", "series": [{ "values": [1] }] }),
            json!({ "series": [{ "values": [1], "label": "x" }] }),
            json!({ "series": [{ "name": 5, "values": [1] }] }),
            json!({ "series": [{ "name": long, "values": [1] }] }),
            json!({ "series": [] }),
            json!({ "series": [1] }),
            json!({ "series": [{ "name": "s" }] }),
            json!({ "series": [{ "values": [1, "2"] }] }),
            json!({ "series": { "values": [1] } }),
            json!({}),
            json!({ "points": [{ "values": [[1, 2], [3, 4]] }] }),
            json!({ "points": [{ "values": [[-5, -3], [2, -1]] }, { "values": [[0, 9]] }] }),
            json!({ "points": [{ "values": [[1]] }] }),
            json!({ "points": [{ "values": [[1, "2"]] }] }),
            json!({ "points": [{ "values": [] }] }),
            json!({ "points": [{ "values": [[1, 2]] }], "categories": ["A"] }),
            json!({ "points": [{ "values": [[1, 2]] }], "series": [{ "values": [1] }] }),
            json!({ "points": [{ "values": [[1, 2]], "color": "#123456", "name": "p" }] }),
        ];
        let options = [
            json!({}),
            json!({ "alt": "What the chart shows" }),
            json!({ "alt": "x".repeat(2_001) }),
            json!({ "stacked": true }),
            json!({ "stacked": false }),
            json!({ "horizontal": true }),
            json!({ "valueLabels": true }),
            json!({ "grid": true }),
            json!({ "grid": false }),
            json!({ "dataTable": true }),
            json!({ "legend": "top" }),
            json!({ "axis": { "minimum": 10 } }),
            json!({ "axis": { "maximum": -10 } }),
            json!({ "axis": { "minimum": 5, "maximum": 1 } }),
            json!({ "axis": { "minimum": -1, "maximum": 0.5 } }),
            json!({ "axis": { "title": "EUR" } }),
            json!({ "axis": { "title": "x".repeat(201) } }),
            json!({ "stacked": true, "axis": { "minimum": 0, "maximum": 1 } }),
            json!({ "style": { "width": 300, "height": 150 } }),
            json!({ "style": { "width": 30 } }),
            json!({ "style": { "height": 1_500 } }),
        ];
        let (mut drawn, mut refused, mut too_small, mut careful) = (0, 0, 0, 0);

        for kind in ["bar", "line", "area", "pie", "donut", "scatter"] {
            for data in &data {
                for options in &options {
                    let mut chart = properties(json!({ "kind": kind }));

                    chart.extend(properties(data.clone()));
                    chart.extend(properties(options.clone()));

                    let html = element(&chart);
                    let (charts, ignored) = compiled(&html);
                    let case = || format!("{}", Value::Object(chart.clone()));

                    match lower(&chart, "") {
                        // A chart the engine draws but the compiler finds too small for its
                        // labels is the margin the compiler keeps.
                        Ok(_)
                            if charts.is_empty()
                                && ignored.iter().any(|entry| entry.contains("too small")) =>
                        {
                            careful += 1;
                        }
                        Ok(native) => {
                            assert_eq!(charts.len(), 1, "drawn natively, not in HTML: {}", case());
                            assert!(ignored.is_empty(), "{}: {ignored:?}", case());
                            let from_html = properties(charts[0]["properties"].clone());

                            assert_eq!(lower(&from_html, ""), Ok(native), "{}", case());
                            drawn += 1;
                        }
                        // The compiler asks for more room than the labels can take, and
                        // never draws what the engine would refuse.
                        Err(reason) if reason.contains("too small for its labels") => {
                            if charts.is_empty() {
                                assert_eq!(ignored.len(), 1, "{}: {ignored:?}", case());
                                assert!(ignored[0].contains("too small"), "{ignored:?}");
                            } else {
                                too_small += 1;
                            }
                        }
                        Err(reason) => {
                            assert!(
                                charts.is_empty(),
                                "drawn in HTML, not natively: {reason}: {}",
                                case()
                            );
                            assert_eq!(ignored.len(), 1, "{}: {ignored:?}", case());
                            assert!(ignored[0].starts_with("a pressjet-chart is not drawn"));
                            refused += 1;
                        }
                    }
                }
            }
        }

        // Both outcomes are well represented, and the compiler's margin costs few charts.
        assert!(drawn > 300 && refused > 2_000, "{drawn} drawn, {refused} refused");
        assert_eq!(too_small, 0, "{too_small} drawn in HTML and too small for the engine");
        assert!(careful < drawn / 10, "{careful} left out for their size, {drawn} drawn");
    }
    /// A chart the compiler draws is never one the engine refuses for its size, whatever its
    /// features and numbers, from the smallest sizes up.
    #[test]
    fn html_charts_the_compiler_draws_are_never_too_small_for_the_engine() {
        let data = [
            json!({ "categories": ["A", "B", "C"], "series": [
                { "name": "first", "values": [1, 2, 3] }, { "name": "second", "values": [3, -2, 1] }] }),
            json!({ "categories": ["Q1", "Q2"], "series": [
                { "name": "small", "values": [0.00012, 0.5] }, { "values": [-0.3, 1234.5678] }] }),
            json!({ "categories": ["A", "B"], "series": [{ "values": [123456789012.0, -987654321098.0] }] }),
            json!({ "points": [{ "name": "p", "values": [[0.001, 5], [1e15, -3]] }] }),
            json!({ "points": [{ "values": [[-1e30, 1], [1e30, 2]] }, { "values": [[0, 0]] }] }),
        ];
        let options = [
            json!({}),
            json!({ "legend": "top", "axis": { "title": "EUR" } }),
            json!({ "legend": "bottom", "valueLabels": true }),
            json!({ "legend": "right", "valueLabels": true, "axis": { "title": "EUR" } }),
            json!({ "horizontal": true, "valueLabels": true }),
            json!({ "horizontal": true, "legend": "right", "axis": { "title": "EUR" } }),
            json!({ "stacked": true, "legend": "top", "valueLabels": true }),
            json!({ "dataTable": true, "legend": "none" }),
        ];
        let sizes: Vec<f64> = [36.0, 48.0, 60.0, 80.0, 110.0, 150.0, 220.0, 360.0].to_vec();
        let (mut drawn, mut left_out) = (0, 0);

        for kind in ["bar", "line", "area", "pie", "donut", "scatter"] {
            for data in &data {
                for options in &options {
                    for width in &sizes {
                        for height in &sizes {
                            let mut chart = properties(json!({ "kind": kind }));

                            chart.extend(properties(data.clone()));
                            chart.extend(properties(options.clone()));
                            chart.insert(
                                "style".into(),
                                json!({ "width": width, "height": height }),
                            );

                            let (charts, ignored) = compiled(&element(&chart));

                            if charts.is_empty() {
                                left_out += usize::from(
                                    ignored.iter().any(|entry| entry.contains("too small")),
                                );
                                continue;
                            }

                            let from_html = properties(charts[0]["properties"].clone());

                            if let Err(reason) = lower(&from_html, "") {
                                assert!(
                                    !reason.contains("too small"),
                                    "{reason}: {}",
                                    Value::Object(chart.clone())
                                );
                            }
                            drawn += 1;
                        }
                    }
                }
            }
        }

        assert!(drawn > 500 && left_out > 500, "{drawn} drawn, {left_out} left out for their size");
    }
}
