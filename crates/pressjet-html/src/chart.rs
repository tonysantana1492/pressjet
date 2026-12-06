//! The `<pressjet-chart>` element: its attributes and CSS size read as the properties of a native
//! `chart` node.
//!
//! An element the native node would refuse is not drawn and is reported instead, so a chart never
//! stops an HTML document. The compiler does not depend on the engine, so the engine's rules for
//! a chart's data are repeated here; a test in the engine checks that the two agree. The engine's
//! refusal of a chart too small for its labels needs the labels measured in their font, which the
//! compiler cannot do: it asks instead for a size generous enough that the refusal cannot happen
//! (see [`smallest`]).

use std::ops::RangeInclusive;

use serde_json::{Map, Value};

use crate::build::Computed;
use crate::css::{self, Length};
use crate::dom::Element;

/// The longest `data` attribute read, in bytes; a longer one is refused before it is parsed.
pub(crate) const MAXIMUM_DATA_BYTES: usize = 256 << 10;
/// The attributes any element may carry, which say nothing about the chart.
const GLOBAL_ATTRIBUTES: [&str; 6] = ["id", "class", "style", "lang", "dir", "title"];
/// The start of the attributes [`crate::selectors::mark`] gives elements that structural
/// pseudo-classes match.
const MARK_PREFIX: &str = "data-pj-";
/// The attributes of the chart itself.
const CHART_ATTRIBUTES: [&str; 12] = [
    "kind",
    "alt",
    "data",
    "stacked",
    "horizontal",
    "legend",
    "value-labels",
    "grid",
    "data-table",
    "axis-min",
    "axis-max",
    "axis-title",
];
/// The boolean attributes and the chart properties they set.
const FLAGS: [(&str, &str); 5] = [
    ("stacked", "stacked"),
    ("horizontal", "horizontal"),
    ("value-labels", "valueLabels"),
    ("grid", "grid"),
    ("data-table", "dataTable"),
];
/// The members of the `data` attribute.
const DATA_KEYS: [&str; 3] = ["categories", "series", "points"];
const KINDS: [&str; 6] = ["bar", "line", "area", "pie", "donut", "scatter"];
const LEGENDS: [&str; 4] = ["none", "top", "bottom", "right"];
const SERIES_KEYS: [&str; 3] = ["name", "values", "color"];
/// The engine's bounds on a chart: series, values across them, categories, the characters of a
/// label, the UTF-16 code units of `alt`, and its sides in points.
const MAXIMUM_SERIES: usize = 12;
const MAXIMUM_POINTS: usize = 2_000;
const MAXIMUM_CATEGORIES: usize = 366;
const MAXIMUM_LABEL: usize = 200;
const MAXIMUM_ALT: usize = 2_000;
const SIDE: RangeInclusive<f64> = 36.0..=1_440.0;
/// A chart's size when its style names none, in points.
const DEFAULT_WIDTH: f64 = 360.0;
const DEFAULT_HEIGHT: f64 = 200.0;
/// What the engine's layout takes from a chart's box, mirrored by [`smallest`]. The labels' font
/// size, line height as a multiple of it, and the room added to a measured text width, in points.
const DEFAULT_FONT_SIZE: f64 = 8.0;
const LINE_HEIGHT: f64 = 1.2;
const TEXT_SLACK: f64 = 1.0;
/// The space between a label and what it labels, in points.
const GAP: f64 = 3.0;
/// The narrowest and shortest plot the engine draws, in points.
const MINIMUM_PLOT: f64 = 16.0;
/// The most of the chart's height a top or bottom legend takes, and of its width a right one, and
/// the least a legend cell is, as a multiple of the font size.
const BAND_SHARE: f64 = 0.3;
const COLUMN_SHARE: f64 = 0.35;
const MINIMUM_CELL: f64 = 4.0;
/// The most of the width the tick labels take, and the narrowest the categories' column of a
/// horizontal bar chart is, as a multiple of the font size.
const TICK_SHARE: f64 = 0.4;
const MINIMUM_CATEGORY_WIDTH: f64 = 3.0;
/// The width of the widest character of a number's label, as a multiple of the font size: wider
/// than the digits of any font a document is likely to set the labels in.
const GLYPH_WIDTH: f64 = 0.7;
/// Points added to every size asked for, so that rounding never makes a chart refused.
const SAFETY: f64 = 2.0;

/// The properties of the native chart an element stands for, or why it draws nothing.
pub(crate) fn properties(
    element: &Element,
    computed: &Computed,
    root_size: f32,
) -> Result<Map<String, Value>, String> {
    if let Some((name, _)) = element.attributes.iter().find(|(name, _)| {
        !GLOBAL_ATTRIBUTES.contains(&name.as_str())
            && !CHART_ATTRIBUTES.contains(&name.as_str())
            && !name.starts_with(MARK_PREFIX)
    }) {
        return Err(format!(
            "it has the unknown attribute \"{}\"; a chart takes {}",
            shown(name),
            CHART_ATTRIBUTES.join(", ")
        ));
    }

    let mut properties = Map::new();
    let kind = match element.attribute("kind") {
        Some(kind) if KINDS.contains(&kind) => kind,
        Some(kind) => {
            return Err(format!("kind=\"{}\" is not one of {}", shown(kind), KINDS.join(", ")));
        }
        None => return Err(format!("it needs a kind: {}", KINDS.join(", "))),
    };

    properties.insert("kind".into(), Value::from(kind));

    if let Some(alt) = element.attribute("alt") {
        if alt.encode_utf16().count() > MAXIMUM_ALT {
            return Err(format!("its alt is longer than {MAXIMUM_ALT} characters"));
        }
        properties.insert("alt".into(), Value::from(alt));
    }

    properties.extend(data(element.attribute("data"))?);

    for (attribute, property) in FLAGS {
        let flag = match element.attribute(attribute) {
            None => continue,
            Some("" | "true") => true,
            Some("false") => false,
            Some(value) => {
                return Err(format!(
                    "{attribute}=\"{}\" is not empty, true or false",
                    shown(value)
                ));
            }
        };

        properties.insert(property.into(), Value::Bool(flag));
    }

    if let Some(legend) = element.attribute("legend") {
        if !LEGENDS.contains(&legend) {
            return Err(format!(
                "legend=\"{}\" is not one of {}",
                shown(legend),
                LEGENDS.join(", ")
            ));
        }
        properties.insert("legend".into(), Value::from(legend));
    }

    let mut axis = Map::new();

    for (attribute, key) in [("axis-min", "minimum"), ("axis-max", "maximum")] {
        if let Some(text) = element.attribute(attribute) {
            match text.trim().parse::<f64>() {
                Ok(number) if number.is_finite() => {
                    axis.insert(key.into(), Value::from(number));
                }
                _ => return Err(format!("{attribute}=\"{}\" is not a number", shown(text))),
            }
        }
    }
    if let Some(title) = element.attribute("axis-title") {
        if title.chars().count() > MAXIMUM_LABEL {
            return Err(format!("its axis-title is longer than {MAXIMUM_LABEL} characters"));
        }
        axis.insert("title".into(), Value::from(title));
    }
    if !axis.is_empty() {
        properties.insert("axis".into(), Value::Object(axis));
    }

    let mut style = Map::new();

    for name in ["width", "height"] {
        if let Some(points) = side(computed, name, root_size)? {
            style.insert(name.into(), Value::from(points));
        }
    }
    if !style.is_empty() {
        properties.insert("style".into(), Value::Object(style));
    }

    check(&properties)?;
    too_small(&properties)?;
    Ok(properties)
}

/// Refuses a chart whose box is under [`smallest`]: the engine would refuse it while laying the
/// document out, and a chart never fails a document.
fn too_small(properties: &Map<String, Value>) -> Result<(), String> {
    let (width, height) = smallest(properties);
    let side = |name: &str, default: f64| {
        properties
            .get("style")
            .and_then(|style| style.get(name))
            .and_then(Value::as_f64)
            .unwrap_or(default)
    };

    if side("width", DEFAULT_WIDTH) < width || side("height", DEFAULT_HEIGHT) < height {
        return Err(format!(
            "it is too small for its labels; make it at least {width} \u{d7} {height} pt"
        ));
    }

    Ok(())
}

/// The smallest width and height, in whole points, at which the engine's plot is at least
/// [`MINIMUM_PLOT`] on each side, for the features the chart asks for. The engine's layout is
/// mirrored from its most generous reading, not from measured text: tick labels are held to their
/// widest possible digits and decimals, a legend takes the most of the box the engine lets it, and
/// [`SAFETY`] points more are added, so a chart this size is never refused. A chart whose tick
/// labels are wider than any size allows (`1e300`) asks for more than the sides may be, and is
/// never drawn.
fn smallest(properties: &Map<String, Value>) -> (f64, f64) {
    let text = |name: &str| properties.get(name).and_then(Value::as_str);
    let flag = |name: &str| properties.get(name).and_then(Value::as_bool) == Some(true);
    let kind = text("kind").unwrap_or_default();
    let round = matches!(kind, "pie" | "donut");
    let list =
        |name: &str| properties.get(name).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let entries = list("series").len() + list("points").len();
    let legend = match text("legend") {
        Some(place) => place,
        None if round => "right",
        None if entries > 1 => "bottom",
        None => "none",
    };
    let axis = properties.get("axis").and_then(Value::as_object);
    let line = DEFAULT_FONT_SIZE * LINE_HEIGHT;
    let title = if axis.is_some_and(|axis| axis.contains_key("title")) { line + GAP } else { 0.0 };
    let categorised = !list("categories").is_empty();
    // The numbers the value labels and the axis' tick labels are made of.
    let mut along = Vec::new();
    let mut across = Vec::new();

    if kind == "scatter" {
        for series in list("points") {
            for pair in series.get("values").and_then(Value::as_array).into_iter().flatten() {
                let pair = pair.as_array().map_or(&[][..], Vec::as_slice);

                across.extend(pair.first().and_then(Value::as_f64));
                along.extend(pair.get(1).and_then(Value::as_f64));
            }
        }
    } else {
        for series in list("series") {
            along.extend(
                series
                    .get("values")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_f64),
            );
        }
    }
    along.extend(axis.into_iter().flat_map(|axis| {
        ["minimum", "maximum"].into_iter().filter_map(|key| axis.get(key)?.as_f64())
    }));

    // Stacked values add up, which can take a digit more.
    let reach = if flag("stacked") { list("series").len().max(1) as f64 } else { 1.0 };
    let (width, height) = if round {
        // A circle of at least the plot's size, a gap round it.
        let side = MINIMUM_PLOT + 2.0 * GAP;

        (side, side)
    } else if flag("horizontal") {
        let overhang = label_width(&along, reach) / 2.0;
        let sides = usize::from(along.iter().any(|value| *value > 0.0))
            + usize::from(along.iter().any(|value| *value < 0.0));
        let labels = if flag("valueLabels") {
            sides as f64 * (label_width(&along, reach) + GAP)
        } else {
            0.0
        };
        let wanted = MINIMUM_PLOT + overhang + labels;
        // The categories' column takes at most its share of the width, and at least its minimum.
        let width = if categorised {
            (wanted / (1.0 - COLUMN_SHARE))
                .max(MINIMUM_CATEGORY_WIDTH * DEFAULT_FONT_SIZE / COLUMN_SHARE)
        } else {
            wanted
        };

        (width, GAP + line + GAP + title + MINIMUM_PLOT)
    } else {
        // Room right of a scatter chart's plot for the half of its last label.
        let overhang = if kind == "scatter" { label_width(&across, 1.0) / 2.0 } else { 0.0 };
        let below = if kind == "scatter" {
            line + GAP
        } else if categorised {
            2.5 * line
        } else {
            GAP
        };
        let labelled = match kind {
            _ if !flag("valueLabels") => 0.0,
            "bar" => 2.0 * line,
            _ => line + GAP,
        };

        (
            (MINIMUM_PLOT + GAP + overhang) / (1.0 - TICK_SHARE),
            title + line / 2.0 + labelled + below + MINIMUM_PLOT,
        )
    };
    let (width, height) = match legend {
        "right" => (
            ((width + GAP) / (1.0 - COLUMN_SHARE))
                .max(MINIMUM_CELL * DEFAULT_FONT_SIZE / COLUMN_SHARE),
            height,
        ),
        "top" | "bottom" => (width, ((height + GAP) / (1.0 - BAND_SHARE)).max(height + line + GAP)),
        _ => (width, height),
    };

    let side = |points: f64| (points + SAFETY).ceil().max(*SIDE.start());

    (side(width), side(height))
}

/// The width in points of the longest label `numbers` can give an axis or a value label, at the
/// engine's default size: the most digits, grouping commas and decimals the numbers, summed
/// `reach` times over, can need.
fn label_width(numbers: &[f64], reach: f64) -> f64 {
    let largest = numbers.iter().fold(0.0_f64, |largest, number| largest.max(number.abs())) * reach;
    let smallest = numbers
        .iter()
        .map(|number| number.abs())
        .filter(|number| *number > 0.0)
        .fold(f64::INFINITY, f64::min);
    let (low, high) =
        numbers.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), number| {
            (low.min(*number), high.max(*number))
        });
    let span = high - low;
    // Ticks round up to a step: one digit more than the data.
    let digits = if largest < 1.0 { 1 } else { largest.log10().floor() as usize + 2 };
    let whole = numbers.iter().all(|number| number.fract() == 0.0);
    // Ticks of whole numbers spanning ten or more are whole; others may take decimals.
    let decimals = if whole && span >= 10.0 {
        0
    } else {
        let fine = if span > 0.0 { smallest.min(span) } else { smallest };
        let places = if fine.is_finite() { 2.0 - fine.log10().floor() } else { 3.0 };

        places.clamp(3.0, 15.0) as usize
    };
    let characters = 1 + digits + (digits - 1) / 3 + if decimals > 0 { 1 + decimals } else { 0 };

    characters as f64 * GLYPH_WIDTH * DEFAULT_FONT_SIZE + TEXT_SLACK
}

/// The members of a `data` attribute, bounded before it is parsed.
fn data(text: Option<&str>) -> Result<Map<String, Value>, String> {
    let Some(text) = text else {
        return Err("it needs a data attribute: a JSON object with its series or points".into());
    };

    if text.len() > MAXIMUM_DATA_BYTES {
        return Err(format!("its data attribute is longer than {} KiB", MAXIMUM_DATA_BYTES >> 10));
    }

    let data = match serde_json::from_str(text) {
        Ok(Value::Object(data)) => data,
        Ok(_) => return Err("its data attribute is not a JSON object".into()),
        Err(error) => return Err(format!("its data attribute is not valid JSON ({error})")),
    };

    if let Some(key) = data.keys().find(|key| !DATA_KEYS.contains(&key.as_str())) {
        return Err(format!(
            "its data attribute has \"{}\"; it holds only {}",
            shown(key),
            DATA_KEYS.join(", ")
        ));
    }

    Ok(data)
}

/// The chart's width or height in points from its CSS, if it sets one.
fn side(computed: &Computed, name: &str, root_size: f32) -> Result<Option<f64>, String> {
    let Some(value) = computed.get(name) else { return Ok(None) };
    let wrong = || {
        Err(format!(
            "its {name} {} is not a length from 48px to 1920px (36pt to 1440pt)",
            shown(value)
        ))
    };

    match css::length(value, computed.font_size, root_size) {
        Some(Length::Auto) => Ok(None),
        Some(Length::Points(points)) => {
            // Rounded as every other length the compiler writes.
            let points = f64::from((points * 1000.0).round() / 1000.0);

            if SIDE.contains(&points) { Ok(Some(points)) } else { wrong() }
        }
        _ => wrong(),
    }
}

/// The text of a name or value the author wrote: shortened, without control characters.
fn shown(text: &str) -> String {
    text.chars().filter(|character| !character.is_control()).take(40).collect()
}

/// The engine's checks of a chart's properties: what it refuses while reading the chart, then
/// what it refuses while drawing it.
fn check(properties: &Map<String, Value>) -> Result<(), String> {
    let kind = properties.get("kind").and_then(Value::as_str).unwrap_or_default();
    let round = matches!(kind, "pie" | "donut");
    let flag = |name: &str| properties.get(name).and_then(Value::as_bool) == Some(true);

    if flag("stacked") && !matches!(kind, "bar" | "line" | "area") {
        return Err("stacked applies to bar, line and area charts".into());
    }
    if flag("horizontal") && kind != "bar" {
        return Err("horizontal applies to bar charts".into());
    }
    if flag("valueLabels") && kind == "scatter" {
        return Err("a scatter chart has no value labels".into());
    }
    if round && flag("grid") {
        return Err(format!("a {kind} has no grid"));
    }
    if round && properties.contains_key("axis") {
        return Err(format!("a {kind} has no axis"));
    }

    let categories = match properties.get("categories") {
        None => None,
        Some(Value::Array(list)) if list.len() > MAXIMUM_CATEGORIES => {
            return Err(format!("a chart has at most {MAXIMUM_CATEGORIES} categories"));
        }
        Some(Value::Array(list)) => {
            for category in list {
                label(category, "a category")?;
            }
            Some(list.len())
        }
        Some(_) => return Err("categories is a list of strings".into()),
    };
    let axis = properties.get("axis").and_then(Value::as_object);
    let bound = |name: &str| axis.and_then(|axis| axis.get(name)).and_then(Value::as_f64);
    let (minimum, maximum) = (bound("minimum"), bound("maximum"));

    if let (Some(minimum), Some(maximum)) = (minimum, maximum)
        && minimum >= maximum
    {
        return Err("the axis minimum must be below its maximum".into());
    }

    let (low, high, include_zero) = if kind == "scatter" {
        if properties.contains_key("series") {
            return Err("a scatter chart takes points, not series".into());
        }
        if categories.is_some() {
            return Err("a scatter chart has no categories".into());
        }

        let mut heights = Vec::new();

        for entry in series_list(properties, "points")? {
            identity(entry)?;
            for pair in values(entry) {
                let Some([x, y]) = pair.as_array().map(Vec::as_slice) else {
                    return Err("a point is [x, y], two finite numbers".into());
                };
                let (Some(_), Some(y)) = (finite(x), finite(y)) else {
                    return Err("a point is [x, y], two finite numbers".into());
                };

                heights.push(y);
            }
        }

        if heights.is_empty() {
            return Err("a scatter chart needs at least one point".into());
        }

        let (low, high) = extent(&heights);

        (low, high, false)
    } else {
        if properties.contains_key("points") {
            return Err("points are for scatter charts; use series".into());
        }

        let list = series_list(properties, "series")?;

        if round {
            if list.len() != 1 {
                return Err(format!("a {kind} takes exactly one series"));
            }
            if list[0].get("color").is_some() {
                return Err(format!("the slices of a {kind} take the palette's colors"));
            }
            if categories.is_none() {
                return Err(format!("a {kind} needs categories, one per value"));
            }
        }

        let mut rows: Vec<Vec<f64>> = Vec::with_capacity(list.len());

        for entry in list {
            identity(entry)?;

            let row = values(entry)
                .iter()
                .map(|value| finite(value).ok_or("every value is a finite number"))
                .collect::<Result<Vec<f64>, _>>()?;
            let expected = categories.or(rows.first().map(Vec::len)).unwrap_or(row.len());

            if row.len() != expected {
                return Err(format!("a series has {} values where {expected} are due", row.len()));
            }
            rows.push(row);
        }

        if rows[0].is_empty() {
            return Err("a chart needs at least one value".into());
        }

        match kind {
            "pie" | "donut" => return slices(kind, &rows[0]),
            "bar" => {
                let (low, high) = bars(&rows, flag("stacked"))?;

                (low, high, true)
            }
            _ => {
                let (low, high) = extent(&lines(&rows, flag("stacked"))?);

                (low, high, kind == "area")
            }
        }
    };

    // A bound the axis is held to may pass the other end of the data, leaving no range.
    let low = minimum.unwrap_or(if include_zero { low.min(0.0) } else { low });
    let high = maximum.unwrap_or(if include_zero { high.max(0.0) } else { high });

    if (minimum.is_some() || maximum.is_some()) && low >= high {
        return Err("the axis leaves no range: its minimum must be below its maximum".into());
    }

    Ok(())
}

/// The series listed under `name`: 1 to 12 objects of known keys, each with a list of values, and
/// at most 2,000 values across them.
fn series_list<'v>(properties: &'v Map<String, Value>, name: &str) -> Result<&'v [Value], String> {
    let list = match properties.get(name) {
        Some(Value::Array(list)) if (1..=MAXIMUM_SERIES).contains(&list.len()) => list,
        _ => return Err(format!("it needs {name}: a list of 1 to {MAXIMUM_SERIES} series")),
    };
    let mut count = 0_usize;

    for entry in list {
        let Some(fields) = entry.as_object() else {
            return Err("a series is an object with name, values and color".into());
        };

        if let Some(key) = fields.keys().find(|key| !SERIES_KEYS.contains(&key.as_str())) {
            return Err(format!(
                "a series has the unknown key \"{}\"; it has name, values and color",
                shown(key)
            ));
        }

        let Some(values) = fields.get("values").and_then(Value::as_array) else {
            return Err("a series needs a list of values".into());
        };

        count += values.len();
    }

    if count > MAXIMUM_POINTS {
        return Err(format!("a chart has at most 2,000 values across its series, not {count}"));
    }

    Ok(list)
}

/// Checks a series' name and color.
fn identity(entry: &Value) -> Result<(), String> {
    if let Some(name) = entry.get("name") {
        label(name, "a series name")?;
    }

    if let Some(color) = entry.get("color") {
        let hex = color.as_str().and_then(|text| text.strip_prefix('#'));

        if !hex.is_some_and(|hex| {
            matches!(hex.len(), 3 | 6) && hex.chars().all(|digit| digit.is_ascii_hexdigit())
        }) {
            return Err("a series color is #rgb or #rrggbb".into());
        }
    }

    Ok(())
}

fn label(value: &Value, what: &str) -> Result<(), String> {
    match value.as_str() {
        Some(text) if text.chars().count() <= MAXIMUM_LABEL => Ok(()),
        _ => Err(format!("{what} is a string of at most {MAXIMUM_LABEL} characters")),
    }
}

fn values(entry: &Value) -> &[Value] {
    entry.get("values").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// The lowest and highest of `numbers`.
fn extent(numbers: &[f64]) -> (f64, f64) {
    numbers.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), number| {
        (low.min(*number), high.max(*number))
    })
}

/// A pie's or donut's slices: none negative, and a finite, positive total.
fn slices(kind: &str, values: &[f64]) -> Result<(), String> {
    if values.iter().any(|value| *value < 0.0) {
        return Err(format!("a {kind} cannot show a negative value"));
    }

    let total: f64 = values.iter().sum();

    if !total.is_finite() {
        return Err("the values are too large to add up".into());
    }
    if total <= 0.0 {
        return Err(format!("a {kind} needs a positive total"));
    }

    Ok(())
}

/// The extent of a bar chart's bars, from zero, each stacked on the bars of its sign before it
/// when `stacked`.
fn bars(rows: &[Vec<f64>], stacked: bool) -> Result<(f64, f64), String> {
    let count = rows[0].len();
    let (mut above, mut below) = (vec![0.0; count], vec![0.0; count]);
    let (mut low, mut high) = (0.0_f64, 0.0_f64);

    for row in rows {
        for (position, value) in row.iter().copied().enumerate() {
            let stack = if value >= 0.0 { &mut above[position] } else { &mut below[position] };
            let from = if stacked { *stack } else { 0.0 };
            let to = from + value;

            if !to.is_finite() {
                return Err("the values are too large to stack".into());
            }
            if stacked {
                *stack = to;
            }
            low = low.min(from.min(to));
            high = high.max(from.max(to));
        }
    }

    Ok((low, high))
}

/// The value each series of a line or area chart reaches at each place, on top of the series
/// before it when `stacked`.
fn lines(rows: &[Vec<f64>], stacked: bool) -> Result<Vec<f64>, String> {
    let mut running = vec![0.0; rows[0].len()];
    let mut tops = Vec::with_capacity(rows.len() * running.len());

    for row in rows {
        for (value, sum) in row.iter().zip(&mut running) {
            let top = if stacked {
                *sum += value;
                *sum
            } else {
                *value
            };

            if !top.is_finite() {
                return Err("the values are too large to stack".into());
            }
            tops.push(top);
        }
    }

    Ok(tops)
}
