//! The `<pressjet-chart>` element: its attributes and CSS size read as the properties of a native
//! `chart` node.
//!
//! An element the native node would refuse is not drawn and is reported instead, so a chart never
//! stops an HTML document. The compiler does not depend on the engine, so the engine's rules for
//! a chart's data are repeated here; a test in the engine checks that the two agree. The one rule
//! not repeated is the engine's refusal of a chart too small for its labels, which needs the
//! labels measured in their font.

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
    Ok(properties)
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
