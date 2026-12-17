//! Authoring template v1. Compile the whole description before binding rows, including the
//! bodies of empty repetitions. Source and output have independent work and size budgets.
use std::{borrow::Cow, collections::HashSet};

use serde_json::{Map, Number, Value};

use crate::layout::{
    table_column_units, table_header_name,
    tree::{STYLE_KEYS, properties_of},
};

type Object = Map<String, Value>;
const MAX_TEXT: usize = 100_000;
const MAX_UNITS: usize = 16 * 1024 * 1024;
const MAX_STEPS: usize = 500_000;

struct Budget {
    steps: usize,
    units: usize,
}

impl Budget {
    fn new() -> Self {
        Self { steps: MAX_STEPS, units: MAX_UNITS }
    }

    fn step(&mut self, path: &str) -> Result<(), String> {
        self.steps = self.steps.checked_sub(1).ok_or_else(|| at(path, "work limit exceeded"))?;
        Ok(())
    }

    fn charge(&mut self, units: usize, path: &str) -> Result<(), String> {
        self.units = self
            .units
            .checked_sub(units)
            .ok_or_else(|| at(path, "text and property size limit exceeded"))?;
        Ok(())
    }
}

fn at(path: &str, reason: &str) -> String {
    format!("Pressjet template at {path}: {reason}")
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn bounded(text: &str, max: usize) -> bool {
    text.len() <= max || (text.len() <= 3 * max && units(text) <= max)
}

// Numeric bindings use the SDK's JavaScript Number semantics. serde_json supplies the
// shortest round-trip digits; ECMAScript uses fixed notation from 1e-6 up to 1e21.
fn number_text(number: &Number) -> String {
    let n = number.as_f64().expect("finite JSON number");
    if n == 0.0 {
        return "0".into();
    }
    let shortest = Number::from_f64(n).expect("finite JSON number").to_string();
    let Some((mantissa, exp)) = shortest.split_once('e') else {
        return shortest.trim_end_matches(".0").to_owned();
    };
    let exponent: i32 = exp.parse().expect("numeric exponent");
    if !(-6..21).contains(&exponent) {
        return format!("{mantissa}e{exponent:+}");
    }
    let digits = mantissa.trim_start_matches('-').replace('.', "");
    let point = exponent + 1;
    let sign = if n.is_sign_negative() { "-" } else { "" };
    if point <= 0 {
        format!("{sign}0.{}{digits}", "0".repeat((-point) as usize))
    } else if point as usize >= digits.len() {
        format!("{sign}{digits}{}", "0".repeat(point as usize - digits.len()))
    } else {
        let (whole, fraction) = digits.split_at(point as usize);
        format!("{sign}{whole}.{fraction}")
    }
}

fn scalar<'a>(value: &'a Value, path: &str) -> Result<Cow<'a, str>, String> {
    match value {
        Value::String(text) => Ok(Cow::Borrowed(text)),
        Value::Number(num) => Ok(Cow::Owned(number_text(num))),
        _ => Err(at(path, "field must be a string or finite number")),
    }
}

fn embedded_image(src: &str) -> bool {
    let payload = src
        .strip_prefix("data:image/png;base64,")
        .or_else(|| src.strip_prefix("data:image/jpeg;base64,"))
        .unwrap_or(src);
    let body = payload.trim_end_matches('=');
    (body.starts_with("iVBORw0KGgo") || body.starts_with("/9j/"))
        && payload.len().is_multiple_of(4)
        && payload.len() - body.len() <= 2
        && body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

fn field_name<'a>(value: &'a Value, path: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|name| bounded(name, 160))
        .ok_or_else(|| at(path, "expected a field name of at most 160 UTF-16 units"))
}

fn lookup<'a>(row: &'a Object, key: &str, path: &str) -> Result<&'a Value, String> {
    row.get(key).ok_or_else(|| at(path, &format!("missing JSON field {key:?}")))
}

fn integer_in(value: &Value, min: f64, max: f64) -> bool {
    value.as_f64().is_some_and(|n| n.fract() == 0.0 && (min..=max).contains(&n))
}

// Match the authoring grammar here. The engine checks the physical dimensions of emitted pages.
fn page_size_shape(size: &str) -> bool {
    let mut words = size.split_whitespace();
    let (Some(first), second, None) = (words.next(), words.next(), words.next()) else {
        return false;
    };
    if crate::PAGE_SIZES.contains(&first) {
        return matches!(second, None | Some("landscape" | "portrait"));
    }
    fn length(word: &str) -> bool {
        let digits = ["pt", "px", "in", "cm", "mm"]
            .iter()
            .find_map(|unit| word.strip_suffix(unit))
            .unwrap_or(word);
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    }
    length(first) && second.is_some_and(length)
}

/// Whether a style value is a grid's tracks: `gridTemplateColumns` or `gridTemplateRows` as an
/// array of up to 256 short track sizes.
fn grid_tracks(name: &str, value: &Value) -> bool {
    matches!(name, "gridTemplateColumns" | "gridTemplateRows")
        && value.as_array().is_some_and(|tracks| {
            tracks.len() <= 256
                && tracks.iter().all(|track| track.as_str().is_some_and(|s| bounded(s, 160)))
        })
}

fn property_units(key: &str, value: &Value, path: &str) -> Result<usize, String> {
    let invalid = || at(path, &format!("invalid {key} property"));
    match key {
        "style" | "verification" => {
            let fields = value.as_object().ok_or_else(invalid)?;
            let mut size = 0;
            for (name, scalar) in fields {
                let valid = if key == "style" {
                    STYLE_KEYS.contains(&name.as_str())
                        && (scalar.as_f64().is_some_and(|n| n.abs() <= 100_000.0)
                            || scalar.as_str().is_some_and(|s| bounded(s, 160))
                            || grid_tracks(name, scalar))
                } else {
                    match name.as_str() {
                        "id" | "url" | "format" | "position" => {
                            scalar.as_str().is_some_and(|s| bounded(s, 200))
                        }
                        "size" | "inset" => scalar.is_number(),
                        "caption" => scalar.is_boolean(),
                        _ => false,
                    }
                };
                if !valid {
                    return Err(at(
                        path,
                        &format!(
                            "invalid {key} entry {:?}",
                            name.chars().take(80).collect::<String>()
                        ),
                    ));
                }
                size += name.len()
                    + match scalar {
                        Value::Number(n) => number_text(n).len(),
                        Value::String(s) => units(s),
                        Value::Bool(true) => 4,
                        Value::Bool(false) => 5,
                        // As `String(tracks)` counts them: joined by commas.
                        Value::Array(tracks) => {
                            tracks
                                .iter()
                                .map(|track| track.as_str().map_or(0, units))
                                .sum::<usize>()
                                + tracks.len().saturating_sub(1)
                        }
                        _ => unreachable!(),
                    };
            }
            Ok(size)
        }
        // A break may also be "page": the page's, also inside columns.
        "break" if value == "page" => Ok(4),
        "fixed" | "hideOnFirstPage" | "wrap" | "break" | "keepTogether" | "keepWithNext"
        | "inlineBaseline" | "stacked" | "horizontal" | "valueLabels" | "grid" | "dataTable" => {
            value.is_boolean().then_some(0).ok_or_else(invalid)
        }
        "level" => integer_in(value, 1.0, 6.0).then_some(1).ok_or_else(invalid),
        // A block's `columnSpan` may also be "all": it spans the columns it is in.
        "columnSpan" if value == "all" => Ok(3),
        "columnSpan" | "rowSpan" => integer_in(value, 1.0, 64.0).then_some(2).ok_or_else(invalid),
        "tableColumns" => table_column_units(value).ok_or_else(invalid),
        "tableHeaderId" => table_header_name(value).map(str::len).ok_or_else(invalid),
        "headers" => {
            let entries = value
                .as_array()
                .filter(|entries| (1..=64).contains(&entries.len()))
                .ok_or_else(invalid)?;
            let mut names = HashSet::new();
            entries
                .iter()
                .map(|entry| {
                    table_header_name(entry)
                        .filter(|name| names.insert(*name))
                        .map(str::len)
                        .ok_or_else(invalid)
                })
                .sum()
        }
        "floatExclusion" => {
            let fields =
                value.as_object().filter(|fields| fields.len() == 3).ok_or_else(invalid)?;
            let dimension_units = |key| {
                fields
                    .get(key)
                    .and_then(Value::as_number)
                    .filter(|number| number.as_f64().is_some_and(|n| n > 0.0 && n <= 2000.0))
                    .map(|number| number_text(number).len())
                    .ok_or_else(invalid)
            };
            let side = fields
                .get("side")
                .and_then(Value::as_str)
                .filter(|side| matches!(*side, "left" | "right"))
                .ok_or_else(invalid)?;
            Ok(side.len() + dimension_units("width")? + dimension_units("height")?)
        }
        // A view's columns: an object of a few numbers and words, which the engine checks.
        "columns" if value.is_object() => {
            let fields =
                value.as_object().filter(|fields| fields.len() <= 5).ok_or_else(invalid)?;
            fields
                .iter()
                .map(|(name, scalar)| {
                    let scalar = match scalar {
                        Value::Number(n) if matches!(name.as_str(), "count" | "width" | "gap") => {
                            number_text(n).len()
                        }
                        Value::String(text)
                            if matches!(name.as_str(), "rule" | "fill") && bounded(text, 160) =>
                        {
                            units(text)
                        }
                        _ => return Err(invalid()),
                    };
                    Ok(name.len() + scalar)
                })
                .sum()
        }
        "columns" => integer_in(value, 1.0, 30.0).then_some(2).ok_or_else(invalid),
        "errorCorrection" if value.is_number() => {
            integer_in(value, 0.0, 8.0).then_some(1).ok_or_else(invalid)
        }
        "conformance" if value.is_array() => {
            let names = value.as_array().unwrap();
            if names.len() > 2 {
                return Err(invalid());
            }
            names
                .iter()
                .map(|name| {
                    name.as_str().filter(|s| bounded(s, 160)).map(units).ok_or_else(invalid)
                })
                .sum()
        }
        _ => {
            let text = value.as_str().filter(|s| bounded(s, MAX_UNITS)).ok_or_else(invalid)?;
            match key {
                "size" if !bounded(text, 64) || !page_size_shape(text) => Err(invalid()),
                "headerScope" if !matches!(text, "row" | "column" | "both") => Err(invalid()),
                "src" if !embedded_image(text) => {
                    Err(at(path, "image src must be embedded PNG or JPEG base64"))
                }
                "value" if text.is_empty() || !bounded(text, 4000) => Err(invalid()),
                _ => Ok(units(text)),
            }
        }
    }
}

struct Instruction<'a> {
    path: String,
    op: Op<'a>,
}

enum Op<'a> {
    Text(&'a str, usize),
    Field(&'a str),
    Each(&'a str, Box<Instruction<'a>>),
    Node { kind: &'a str, props: Properties<'a>, children: Vec<Instruction<'a>> },
}

/// Where a bound field's value goes in the node's properties.
enum Slot<'a> {
    /// The whole property: an image's `src` or a barcode's `value`.
    Scalar,
    /// A chart's `categories`: an array of strings.
    Categories,
    /// The `values` of series `index` of a chart's `series` (numbers) or `points` (`[x, y]`
    /// pairs), named by `property`.
    Values(&'a str, usize),
}

struct Binding<'a> {
    property: &'a str,
    field: &'a str,
    path: String,
    slot: Slot<'a>,
}

/// The field of a `["field", name]` tuple, or `None` when the value is anything else.
fn field_tuple(value: &Value) -> Option<&Value> {
    match value.as_array()?.as_slice() {
        [directive, field] if directive == "field" => Some(field),
        _ => None,
    }
}

fn normalize_deep(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(normalize_deep),
        Value::Object(fields) => fields.values_mut().for_each(normalize_deep),
        other => normalize_integer(other),
    }
}

/// The units a chart's `categories`, `series`, `points` or `axis` cost; fields bound in place of
/// the categories or of a series' values are added to `bindings` instead.
fn chart_property<'a>(
    key: &'a str,
    value: &'a Value,
    path: &str,
    budget: &mut Budget,
    bindings: &mut Vec<Binding<'a>>,
) -> Result<usize, String> {
    let invalid = |reason: &str| at(path, &format!("invalid {key} property: {reason}"));
    let mut bind = |bound: &'a Value, slot: Slot<'a>, place: String| -> Result<(), String> {
        let place = format!("{path}/1/{place}");
        let field = field_name(bound, &place)?;
        budget.step(&place)?;
        budget.charge(units(field), &place)?;
        bindings.push(Binding { property: key, field, path: place, slot });
        Ok(())
    };
    let label = |value: &Value| value.as_str().filter(|s| bounded(s, 200)).map(units);
    let number = |value: &Value| value.as_number().map(|n| number_text(n).len());
    let mut size = 0;
    match key {
        "categories" => {
            if let Some(field) = field_tuple(value) {
                bind(field, Slot::Categories, key.into())?;
            } else {
                let names = value.as_array().ok_or_else(|| invalid("expected an array"))?;
                for name in names {
                    size += label(name).ok_or_else(|| invalid("categories are short strings"))?;
                }
            }
        }
        "series" | "points" => {
            let list = value.as_array().ok_or_else(|| invalid("expected an array"))?;
            for (i, item) in list.iter().enumerate() {
                let item = item.as_object().ok_or_else(|| invalid("expected objects"))?;
                for (name, entry) in item {
                    size += name.len();
                    size += match name.as_str() {
                        "name" => {
                            label(entry).ok_or_else(|| invalid("a name is a short string"))?
                        }
                        "color" => entry
                            .as_str()
                            .filter(|s| bounded(s, 160))
                            .map(units)
                            .ok_or_else(|| invalid("a color is a string"))?,
                        "values" => {
                            if let Some(field) = field_tuple(entry) {
                                bind(field, Slot::Values(key, i), format!("{key}/{i}/values"))?;
                                continue;
                            }
                            let entries =
                                entry.as_array().ok_or_else(|| invalid("values are an array"))?;
                            let mut sum = 0;
                            for entry in entries {
                                sum += if key == "series" {
                                    number(entry).ok_or_else(|| invalid("values are numbers"))?
                                } else {
                                    let pair = entry.as_array().filter(|pair| pair.len() == 2);
                                    pair.and_then(|pair| {
                                        Some(number(&pair[0])? + number(&pair[1])?)
                                    })
                                    .ok_or_else(|| invalid("points are [x, y] numbers"))?
                                };
                            }
                            sum
                        }
                        _ => return Err(invalid("unknown series property")),
                    };
                }
            }
        }
        _ => {
            let fields = value.as_object().ok_or_else(|| invalid("expected an object"))?;
            for (name, entry) in fields {
                size += name.len();
                size += match name.as_str() {
                    "minimum" | "maximum" => {
                        number(entry).ok_or_else(|| invalid("a limit is a number"))?
                    }
                    "title" => label(entry).ok_or_else(|| invalid("a title is a short string"))?,
                    _ => return Err(invalid("unknown axis property")),
                };
            }
        }
    }
    Ok(size)
}

fn normalize_integer(value: &mut Value) {
    if value.is_f64()
        && let Some(n) = value.as_f64()
        && n.fract() == 0.0
        && n.abs() <= 9_007_199_254_740_991.0
    {
        *value = Value::from(n as i64);
    }
}

struct Properties<'a> {
    literals: Object,
    bindings: Vec<Binding<'a>>,
    cost: usize,
}

impl<'a> Properties<'a> {
    fn compile(
        kind: &str,
        props: Option<&'a Object>,
        path: &str,
        budget: &mut Budget,
    ) -> Result<Self, String> {
        let allowed = properties_of(kind).expect("validated node kind");
        let mut bindings = Vec::new();
        let mut cost = 0;
        for (key, value) in props.into_iter().flatten() {
            if key == "associatedFiles" || !allowed.contains(&key.as_str()) {
                return Err(at(
                    path,
                    &format!(
                        "unknown {kind} property {:?}",
                        key.chars().take(80).collect::<String>()
                    ),
                ));
            }
            cost += key.len();
            if kind == "chart"
                && matches!(key.as_str(), "categories" | "series" | "points" | "axis")
            {
                cost += chart_property(key, value, path, budget, &mut bindings)?;
            } else if matches!(key.as_str(), "src" | "value")
                && let Some(tuple) = value.as_array()
            {
                let path = format!("{path}/1/{key}");
                let [directive, field] = tuple.as_slice() else {
                    return Err(at(&path, "expected a field tuple"));
                };
                if directive != "field" {
                    return Err(at(&path, "expected a field tuple"));
                }
                let field = field_name(field, &path)?;
                budget.step(&path)?;
                budget.charge(units(field), &path)?;
                bindings.push(Binding { property: key, field, path, slot: Slot::Scalar });
            } else {
                cost += property_units(key, value, path)?;
            }
        }
        let has = |key| props.is_some_and(|p| p.contains_key(key));
        if (kind == "image" && !has("src"))
            || (kind == "barcode" && !(has("format") && has("value")))
            || (kind == "chart" && !has("kind"))
        {
            return Err(at(path, "missing required image, barcode or chart property"));
        }
        budget.charge(cost, path)?;
        let mut literals = props.cloned().unwrap_or_default();
        // A JSON integer written as 2.0 or 2e0 is serialized as 2 by the SDK.
        // Native integer-only properties must see the same representation.
        for value in literals.values_mut() {
            match value {
                Value::Object(fields) => fields.values_mut().for_each(normalize_integer),
                other => normalize_integer(other),
            }
        }
        if kind == "chart" {
            literals.values_mut().for_each(normalize_deep);
        }
        for binding in &bindings {
            // What a binding replaces, so the node is complete until the field is read.
            match binding.slot {
                Slot::Scalar => {
                    literals.insert(binding.property.into(), Value::Null);
                }
                Slot::Categories => {
                    literals.insert("categories".into(), Value::Array(Vec::new()));
                }
                Slot::Values(list, index) => {
                    if let Some(series) = literals
                        .get_mut(list)
                        .and_then(Value::as_array_mut)
                        .and_then(|series| series.get_mut(index))
                        .and_then(Value::as_object_mut)
                    {
                        series.insert("values".into(), Value::Array(Vec::new()));
                    }
                }
            }
        }
        Ok(Self { literals, bindings, cost })
    }

    fn bind(&self, row: &Object, path: &str, budget: &mut Budget) -> Result<Object, String> {
        budget.charge(self.cost, path)?;
        let mut properties = self.literals.clone();
        for Binding { property, field, path, slot } in &self.bindings {
            budget.step(path)?;
            let value = lookup(row, field, path)?;
            match slot {
                Slot::Scalar => {
                    let text = if *property == "src" {
                        let image = value
                            .as_str()
                            .ok_or_else(|| at(path, "image field must be a string"))?;
                        // Accepted base64 is ASCII, so its byte length is its unit cost.
                        budget.charge(image.len(), path)?;
                        if !embedded_image(image) {
                            return Err(at(path, "expected embedded PNG or JPEG base64"));
                        }
                        Cow::Borrowed(image)
                    } else {
                        let value = scalar(value, path)?;
                        if value.is_empty() || !bounded(&value, 4000) {
                            return Err(at(path, "barcode value must be 1 to 4000 UTF-16 units"));
                        }
                        budget.charge(units(&value), path)?;
                        value
                    };
                    properties.insert((*property).into(), Value::String(text.into_owned()));
                }
                Slot::Categories => {
                    let names = value.as_array().ok_or_else(|| {
                        at(path, &format!("field {field:?} must be an array of strings"))
                    })?;
                    let mut bound = Vec::with_capacity(names.len());
                    for (i, name) in names.iter().enumerate() {
                        // The same bound as a literal category.
                        let name =
                            name.as_str().filter(|name| bounded(name, 200)).ok_or_else(|| {
                                at(
                                    path,
                                    &format!("field {field:?} item {i} must be a short string"),
                                )
                            })?;
                        budget.charge(units(name), path)?;
                        bound.push(Value::from(name));
                    }
                    properties.insert("categories".into(), Value::Array(bound));
                }
                Slot::Values(list, index) => {
                    let entries = value.as_array().ok_or_else(|| {
                        at(path, &format!("field {field:?} must be an array of numbers"))
                    })?;
                    let mut bound = Vec::with_capacity(entries.len());
                    for (i, entry) in entries.iter().enumerate() {
                        let mut number = |entry: &Value| -> Result<Value, String> {
                            let number = entry.as_number().ok_or_else(|| {
                                at(path, &format!("field {field:?} item {i} must be a number"))
                            })?;
                            budget.charge(number_text(number).len(), path)?;
                            let mut number = Value::Number(number.clone());
                            normalize_integer(&mut number);
                            Ok(number)
                        };
                        bound.push(if *list == "series" {
                            number(entry)?
                        } else {
                            let pair = entry.as_array().filter(|pair| pair.len() == 2).ok_or_else(
                                || at(path, &format!("field {field:?} item {i} must be [x, y]")),
                            )?;
                            Value::Array(vec![number(&pair[0])?, number(&pair[1])?])
                        });
                    }
                    if let Some(series) = properties
                        .get_mut(*list)
                        .and_then(Value::as_array_mut)
                        .and_then(|series| series.get_mut(*index))
                        .and_then(Value::as_object_mut)
                    {
                        series.insert("values".into(), Value::Array(bound));
                    }
                }
            }
        }
        Ok(properties)
    }
}

impl<'a> Instruction<'a> {
    fn compile(
        value: &'a Value,
        parent: &str,
        path: String,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<Self, String> {
        budget.step(&path)?;
        if depth > 32 {
            return Err(at(&path, "nesting exceeds 32 levels"));
        }
        if parent == "text"
            && let Some(text) = value.as_str()
        {
            if !bounded(text, MAX_TEXT) {
                return Err(at(&path, "text child exceeds 100000 UTF-16 units"));
            }
            let cost = units(text);
            budget.charge(cost, &path)?;
            return Ok(Self { path, op: Op::Text(text, cost) });
        }
        let tuple =
            value.as_array().ok_or_else(|| at(&path, "expected a node or directive tuple"))?;
        let tag = tuple
            .first()
            .and_then(Value::as_str)
            .ok_or_else(|| at(&path, "expected a tuple tag"))?;
        let op = match (tag, tuple.as_slice()) {
            ("field", [_, key]) if parent == "text" => Op::Field(field_name(key, &path)?),
            ("each", [_, key, child])
                if matches!(parent, "document" | "page" | "view" | "text") =>
            {
                let key = field_name(key, &path)?;
                let child = Self::compile(child, parent, format!("{path}/2"), depth + 1, budget)?;
                Op::Each(key, Box::new(child))
            }
            _ => {
                let valid = match parent {
                    "" => tag == "document",
                    "document" => tag == "page",
                    "page" | "view" => {
                        matches!(tag, "view" | "text" | "image" | "barcode")
                            || (cfg!(feature = "charts") && tag == "chart")
                    }
                    "text" => matches!(tag, "text" | "image"),
                    _ => false,
                };
                if !valid {
                    return Err(at(&path, "unexpected node or directive"));
                }
                let props = tuple.get(1).and_then(Value::as_object);
                let compiled = Properties::compile(tag, props, &path, budget)?;
                let mut children = Vec::new();
                for (i, child) in tuple.iter().enumerate().skip(1 + usize::from(props.is_some())) {
                    children.push(Self::compile(
                        child,
                        tag,
                        format!("{path}/{i}"),
                        depth + 1,
                        budget,
                    )?);
                }
                Op::Node { kind: tag, props: compiled, children }
            }
        };
        Ok(Self { path, op })
    }

    fn emit(&self, row: &Object, out: &mut Vec<Value>, budget: &mut Budget) -> Result<(), String> {
        let path = &self.path;
        budget.step(path)?;
        match &self.op {
            Op::Each(key, body) => {
                let rows = lookup(row, key, path)?
                    .as_array()
                    .ok_or_else(|| at(path, "each field must be an array"))?;
                if rows.len() > budget.steps {
                    return Err(at(path, "work limit exceeded"));
                }
                for (i, item) in rows.iter().enumerate() {
                    let row = item
                        .as_object()
                        .ok_or_else(|| at(path, &format!("row {i} must be an object")))?;
                    body.emit(row, out, budget)?;
                }
            }
            Op::Text(literal, cost) => {
                budget.charge(*cost, path)?;
                out.push(Value::from(*literal));
            }
            Op::Field(key) => {
                let text = scalar(lookup(row, key, path)?, path)?;
                if !bounded(&text, MAX_TEXT) {
                    return Err(at(path, "text child exceeds 100000 UTF-16 units"));
                }
                budget.charge(units(&text), path)?;
                out.push(Value::String(text.into_owned()));
            }
            Op::Node { kind, props, children } => {
                let properties = props.bind(row, path, budget)?;
                let mut expanded = Vec::new();
                for child in children {
                    child.emit(row, &mut expanded, budget)?;
                }
                if *kind == "document" && expanded.is_empty() {
                    return Err(at(path, "document needs at least one page"));
                }
                out.push(Value::Object(Map::from_iter([
                    ("type".into(), Value::String((*kind).into())),
                    ("properties".into(), Value::Object(properties)),
                    ("children".into(), Value::Array(expanded)),
                ])));
            }
        }
        Ok(())
    }
}

fn compile_template(template: &Value) -> Result<Instruction<'_>, String> {
    let envelope = template
        .as_object()
        .filter(|obj| obj.len() == 2 && obj.get("v").and_then(Value::as_f64) == Some(1.0))
        .and_then(|obj| obj.get("root"))
        .ok_or_else(|| at("/", "expected exactly {v:1,root:[...]}"))?;
    Instruction::compile(envelope, "", "/root".into(), 0, &mut Budget::new())
}

/// Validate the template structure before any data becomes available.
pub fn validate_template(template: &Value) -> Result<(), String> {
    compile_template(template).map(|_| ())
}

/// Lists the field names of templates that can be filled with a simple text form.
pub fn template_text_fields(template: &Value) -> Result<Option<Vec<String>>, String> {
    fn collect<'a>(node: &Instruction<'a>, fields: &mut Vec<&'a str>) -> bool {
        match &node.op {
            Op::Text(..) => true,
            Op::Field(name) => {
                if !fields.contains(name) {
                    fields.push(name);
                }
                fields.len() <= 32
            }
            Op::Each(..) => false,
            Op::Node { props, children, .. } => {
                props.bindings.is_empty() && children.iter().all(|child| collect(child, fields))
            }
        }
    }
    let root = compile_template(template)?;
    let mut fields = Vec::new();
    Ok(collect(&root, &mut fields).then(|| fields.into_iter().map(str::to_owned).collect()))
}

/// Bind a v1 JSON template to application data and return an ordinary native layout.
pub fn expand_template(template: &Value, data: &Value) -> Result<Value, String> {
    let data = data.as_object().ok_or_else(|| at("/", "data must be a JSON object"))?;
    let root = compile_template(template)?;
    let mut output = Vec::new();
    root.emit(data, &mut output, &mut Budget::new())?;
    Ok(output.pop().expect("a document emits one root"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(child: Value) -> Value {
        json!({"v": 1, "root": ["document", ["page", child]]})
    }

    #[test]
    fn bindings_use_literal_keys_and_the_current_record() {
        let template = page(json!(["each","rows",["view",
            ["text",["field","__proto__"],["each","parts",["field","a.b"]]],
            ["barcode",{"format":"code128","value":["field","code"]}],
            ["image",{"src":["field","logo"]}]]]));
        let row = json!({"__proto__":"A","parts":[{"a.b":"B"},{"a.b":0}],"code":42,"logo":"/9j/"});
        let layout = expand_template(&template, &json!({"rows":[row]})).unwrap();
        let children = &layout["children"][0]["children"][0]["children"];
        assert_eq!(children[0]["children"], json!(["A", "B", "0"]));
        assert_eq!(children[1]["properties"]["value"], "42");
        assert_eq!(children[2]["properties"]["src"], "/9j/");
    }

    #[test]
    fn preserves_bounded_tagged_table_properties_in_templates() {
        let header = json!({"role":"headerCell","columnSpan":2.0,"rowSpan":1,
            "headerScope":"column","tableHeaderId":"subtotal","lang":"es"});
        let cell = json!({"role":"cell","headers":["subtotal"]});
        let template = page(json!(["view", {"role":"table"}, ["view", {"role":"row"},
            ["text",header,"Subtotal"],["text",cell,"42"]]]));
        let layout = expand_template(&template, &json!({})).unwrap();
        let row = &layout["children"][0]["children"][0]["children"][0]["children"];
        assert_eq!(row[0]["properties"]["columnSpan"], 2);
        assert_eq!(row[0]["properties"]["tableHeaderId"], "subtotal");
        assert_eq!(row[0]["properties"]["lang"], "es");
        assert_eq!(row[1]["properties"], cell);

        for properties in [json!({"headers":["duplicate","duplicate"]}), json!({"rowSpan":65})] {
            assert!(validate_template(&page(json!(["text", properties, "Value"]))).is_err());
        }
    }

    #[test]
    fn keeps_a_view_s_columns_and_a_block_spanning_them() {
        let columns =
            json!({"count":3,"width":120.5,"gap":18,"rule":"1pt solid #999","fill":"auto"});
        let template = page(json!(["view", {"columns": columns},
            ["text", {"columnSpan":"all"}, "Title"], ["text", {"break":"page"}, "Body"]]));
        let layout = expand_template(&template, &json!({})).unwrap();
        let view = &layout["children"][0]["children"][0];
        assert_eq!(view["properties"]["columns"], columns);
        assert_eq!(view["children"][0]["properties"]["columnSpan"], "all");
        assert_eq!(view["children"][1]["properties"]["break"], "page");
        assert!(validate_template(&page(json!(["text", {"break":"column"}, "Body"]))).is_err());

        for properties in [
            json!({"columns":{"count":"3"}}),
            json!({"columns":{"rule":1}}),
            json!({"columns":{"span":2}}),
            json!({"columns":[3]}),
            json!({"columnSpan":"some"}),
        ] {
            assert!(validate_template(&page(json!(["view", properties]))).is_err(), "{properties}");
        }
    }

    #[test]
    fn keeps_a_grid_s_tracks_and_refuses_other_arrays_in_a_style() {
        let style = json!({"display":"grid","gridTemplateColumns":["120pt","1fr","auto"],
            "gridTemplateRows":["minmax(0, 1fr)"],"gridColumn":"1 / span 2","aspectRatio":1.5});
        let template = page(json!(["view", {"style": style}, ["text", "x"]]));
        let layout = expand_template(&template, &json!({})).unwrap();
        assert_eq!(layout["children"][0]["children"][0]["properties"]["style"], style);

        for style in [
            json!({"padding":[1, 2]}),
            json!({"gridTemplateColumns":[1]}),
            json!({"gridTemplateRows":vec!["1fr"; 257]}),
        ] {
            assert!(validate_template(&page(json!(["view", {"style": style}]))).is_err());
        }
    }

    #[test]
    fn validates_before_expanding_and_rejects_unsafe_image_sources() {
        for child in [
            json!(["text",{"style":{"unknown":1}}]),
            json!(["text",{"fixed":"yes"}]),
            json!(["text", ["view"]]),
            json!(["image",{"src":"logo.png"}]),
            json!(["barcode",{"format":"qr"}]),
            json!(["image",{"src":["field","x",3]}]),
        ] {
            let template = page(json!(["each", "rows", child]));
            assert!(
                expand_template(&template, &json!({"rows":[]}))
                    .unwrap_err()
                    .contains("/root/1/1/2")
            );
        }
        let template = page(json!(["image",{"src":["field","logo"]}]));
        for data in [
            json!({}),
            json!({"logo":false}),
            json!({"logo":"file.png"}),
            json!({"logo":"https://example.com/img"}),
        ] {
            assert!(expand_template(&template, &data).unwrap_err().contains("/1/src"));
        }
        let empty = json!({"v":1,"root":["document",["each","rows",["page"]]]});
        assert!(
            expand_template(&empty, &json!({"rows":[]})).unwrap_err().contains("at least one page")
        );
    }

    #[test]
    fn a_chart_binds_its_categories_and_values_to_fields() {
        let template = page(json!(["chart", {
            "kind": "bar",
            "categories": ["field", "months"],
            "series": [
                {"name": "Fixed", "values": [1.0, 2]},
                {"name": "Sales", "values": ["field", "monthly"], "color": "#2563eb"}
            ],
            "axis": {"minimum": 0, "title": "USD"},
            "dataTable": true
        }]));
        let data = json!({"months": ["Jan", "Feb", "Mar"], "monthly": [1, 2.5, 3.0]});
        let layout = expand_template(&template, &data).unwrap();
        let chart = &layout["children"][0]["children"][0];
        assert_eq!(chart["type"], "chart");
        assert_eq!(chart["children"], json!([]));
        assert_eq!(chart["properties"]["categories"], json!(["Jan", "Feb", "Mar"]));
        assert_eq!(chart["properties"]["series"][0]["values"], json!([1, 2]));
        assert_eq!(chart["properties"]["series"][1]["values"], json!([1, 2.5, 3]));
        assert_eq!(chart["properties"]["series"][1]["color"], "#2563eb");
        assert_eq!(chart["properties"]["dataTable"], true);

        let scatter = page(json!(["chart", {"kind": "scatter",
            "points": [{"values": ["field", "xy"]}]}]));
        let layout = expand_template(&scatter, &json!({"xy": [[1, 2], [3.5, 4]]})).unwrap();
        let points = &layout["children"][0]["children"][0]["properties"]["points"];
        assert_eq!(points[0]["values"], json!([[1, 2], [3.5, 4]]));
    }

    #[test]
    fn a_chart_field_must_hold_the_right_array_and_names_its_path() {
        let template = page(json!(["chart", {"kind": "line",
            "categories": ["field", "months"],
            "series": [{"values": ["field", "monthly"]}]}]));
        let good = json!({"months": ["a"], "monthly": [1]});
        assert!(expand_template(&template, &good).is_ok());
        for (data, path) in [
            (json!({"months": ["a"]}), "/root/1/1/1/series/0/values"),
            (json!({"months": ["a"], "monthly": 5}), "/root/1/1/1/series/0/values"),
            (json!({"months": ["a"], "monthly": [1, "2"]}), "/root/1/1/1/series/0/values"),
            (json!({"months": ["a"], "monthly": [1, null]}), "/root/1/1/1/series/0/values"),
            (json!({"months": "abc", "monthly": [1]}), "/root/1/1/1/categories"),
            (json!({"months": ["a", 1], "monthly": [1]}), "/root/1/1/1/categories"),
            (json!({"months": ["x".repeat(201)], "monthly": [1]}), "/root/1/1/1/categories"),
        ] {
            let error = expand_template(&template, &data).unwrap_err();
            assert!(error.contains(path), "{error}");
        }
        let scatter = page(json!(["chart", {"kind": "scatter",
            "points": [{"values": ["field", "xy"]}]}]));
        assert!(
            expand_template(&scatter, &json!({"xy": [[1, 2, 3]]}))
                .unwrap_err()
                .contains("/points/0/values")
        );
        let mut budget = Budget { steps: MAX_STEPS, units: 4 };
        let compiled = compile_template(&template).unwrap();
        let mut out = Vec::new();
        let data = good.as_object().unwrap();
        assert!(compiled.emit(data, &mut out, &mut budget).unwrap_err().contains("size limit"));
    }

    #[test]
    fn a_chart_in_a_template_is_checked_before_expanding() {
        for child in [
            json!(["chart", {}]),
            json!(["chart", {"kind": "bar", "series": [{"values": [1, "2"]}]}]),
            json!(["chart", {"kind": "bar", "series": [{"values": [1], "extra": 1}]}]),
            json!(["chart", {"kind": "scatter", "points": [{"values": [[1]]}]}]),
            json!(["chart", {"kind": "bar", "categories": [1]}]),
            json!(["chart", {"kind": "bar", "axis": {"unknown": 1}}]),
            json!(["chart", {"kind": "bar", "stacked": "yes"}]),
            json!(["chart", {"kind": "bar", "extra": 1}]),
            json!(["chart", {"kind": "bar"}, "child"]),
        ] {
            assert!(validate_template(&page(child.clone())).is_err(), "{child}");
        }
        assert!(validate_template(&page(json!(["text", ["chart", {"kind": "bar"}]]))).is_err());
        assert!(validate_template(&page(json!(["chart", {"kind": "pie"}]))).is_ok());
    }

    #[test]
    fn uses_sdk_number_spelling_for_text_and_integral_properties() {
        for (input, expected) in [
            ("-0.0", "0"),
            ("1.1", "1.1"),
            ("1e-7", "1e-7"),
            ("-1.23e-6", "-0.00000123"),
            ("12345678901234567890", "12345678901234567000"),
            ("1e20", "100000000000000000000"),
            ("-1e21", "-1e+21"),
            ("-6.12e-150", "-6.12e-150"),
        ] {
            let number: Number = serde_json::from_str(input).unwrap();
            assert_eq!(number_text(&number), expected);
        }
        let template = page(json!(["text",{"level":2.0,"style":{"widows":3.0}}]));
        let layout = expand_template(&template, &json!({})).unwrap();
        assert_eq!(
            layout["children"][0]["children"][0]["properties"],
            json!({"level":2,"style":{"widows":3}})
        );
    }

    #[test]
    fn expansion_charges_each_row_for_repeated_work_and_size() {
        let value = json!(["each","rows",["text",{"alt":"label"},["field","x"]]]);
        let instruction =
            Instruction::compile(&value, "page", "/root/1/1".into(), 2, &mut Budget::new())
                .unwrap();
        let data = json!({"rows":[{"x":"😀"},{"x":"😀"}]});
        let row = data.as_object().unwrap();
        // Each row costs 8 literal property units and two UTF-16 units for the field.
        for (steps, units, reason) in [(4, 20, "work limit"), (5, 19, "size limit")] {
            assert!(
                instruction
                    .emit(row, &mut Vec::new(), &mut Budget { steps, units })
                    .unwrap_err()
                    .contains(reason)
            );
        }
        assert!(
            instruction.emit(row, &mut Vec::new(), &mut Budget { steps: 5, units: 20 }).is_ok()
        );
        let mut deep = json!(["text", "x"]);
        for _ in 0..32 {
            deep = json!(["view", deep]);
        }
        assert!(expand_template(&page(deep), &json!({})).unwrap_err().contains("nesting"));
        let template = page(json!(["text", ["field", "body"]]));
        assert!(
            expand_template(&template, &json!({"body":"😀".repeat(50_001)}))
                .unwrap_err()
                .contains("100000")
        );
    }
}
