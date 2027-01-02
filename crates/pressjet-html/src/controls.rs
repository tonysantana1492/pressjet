//! Print ordinary controls as page content. Only interactive widgets need PDF identifiers.
use crate::build::node;
use crate::diagnostics::Diagnostics;
use crate::hash::{HashMap, HashSet};
use serde_json::{Map, Value, json};

#[derive(Default)]
pub(crate) struct Names {
    used: HashSet<String>,
    next: HashMap<String, usize>,
    radios: HashMap<String, String>,
}

impl Names {
    pub fn register(&mut self, field: &mut Value, diagnostics: &mut Diagnostics) {
        let properties = &mut field["properties"];
        let name = properties["name"].as_str().unwrap_or_default();
        let radio = properties["kind"] == "radio";
        if radio && let Some(group) = self.radios.get(name) {
            properties["name"] = json!(group);
            return;
        }
        let stem: String = name
            .chars()
            .take(64)
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
            .collect();
        let mut unique = stem.clone();
        let next = self.next.entry(stem.clone()).or_insert(1);
        while !self.used.insert(unique.clone()) {
            *next += 1;
            let suffix = format!("-{next}");
            unique = format!("{}{suffix}", &stem[..stem.len().min(64 - suffix.len())]);
        }
        if radio {
            self.radios.insert(name.to_owned(), unique.clone());
        }
        if unique != name {
            let message = format!("the PDF field for {stem} is named {unique}");
            if unique != stem {
                diagnostics.warn("duplicate_field_name", message, "Use distinct field names.");
            } else {
                diagnostics.warn(
                    "invalid_field_name",
                    message,
                    "Use up to 64 ASCII letters, digits, underscores or hyphens.",
                );
            }
            properties["name"] = json!(unique);
        }
    }
}

fn rgb(value: &Value) -> String {
    let channel = |i: usize| (value[i].as_f64().unwrap_or(0.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", channel(0), channel(1), channel(2))
}

fn button(field: &Map<String, Value>, mut style: Map<String, Value>) -> Value {
    let checked = field["value"] == true;
    let radio = field["kind"] == "radio";
    let look = field.get("appearance").unwrap_or(&Value::Null);
    let accent = rgb(&look["accentColor"]);
    let border = if checked { accent.clone() } else { rgb(&look["borderColor"]) };
    let shape = if radio {
        let dot = if checked { accent.as_str() } else { "none" };
        format!(
            "<circle cx='6.5' cy='6.5' r='6' stroke='{border}' fill='white'/>
                 <circle cx='6.5' cy='6.5' r='3.7' fill='{dot}'/>"
        )
    } else {
        let fill = if checked { accent.as_str() } else { "white" };
        format!(
            "<rect x='.5' y='.5' width='12' height='12' rx='2' stroke='{border}' fill='{fill}'/>
                 <path d='M2.5 6.5 L5.5 9.5 L11 3' stroke='white' stroke-width='2' fill='none'/>"
        )
    };
    let src = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='13' height='13' viewBox='0 0 13 13'>{shape}</svg>"
    );
    style.retain(|key, _| !key.starts_with("border"));
    // The CSS box still determines line and table layout. Fit the generated
    // square glyph inside its final bounds, even after flex or grid sizing.
    style.insert("objectFit".into(), json!("contain"));
    style.remove("objectPosition");
    let mut properties = Map::new();
    properties.insert("style".into(), Value::Object(style));
    properties.insert("src".into(), json!(src));
    properties.insert(
        "alt".into(),
        json!(format!(
            "{}: {}",
            field["label"].as_str().unwrap_or_default(),
            if checked { "checked" } else { "unchecked" }
        )),
    );
    node("svg", properties, vec![])
}

// Color and range have no corresponding PDF form field. Like a printed
// checkbox, draw their current state with a generated, non-interactive SVG.
fn graphic(
    style: Map<String, Value>,
    alt: String,
    width: u32,
    height: u32,
    shape: String,
) -> Value {
    let src = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{height}' viewBox='0 0 {width} {height}'>{shape}</svg>"
    );
    node(
        "svg",
        Map::from_iter([
            ("style".into(), Value::Object(style)),
            ("src".into(), json!(src)),
            ("alt".into(), json!(alt)),
        ]),
        vec![],
    )
}

pub(crate) fn swatch(style: Map<String, Value>, label: &str, color: &str) -> Value {
    let shape = format!(
        "<rect x='.5' y='.5' width='49' height='26' rx='2' stroke='#767676' fill='#efefef'/>
        <rect x='4.5' y='4.5' width='41' height='18' stroke='#767676' fill='{color}'/>"
    );
    graphic(style, format!("{label}: {color}"), 50, 27, shape)
}

pub(crate) fn slider(
    mut style: Map<String, Value>,
    label: &str,
    value: f64,
    fraction: f64,
) -> Value {
    style.entry("margin").or_insert(json!(1.5));
    let width = 113. * fraction;
    let x = 8. + width;
    let shape = format!(
        "<rect x='8' y='5' width='113' height='6' rx='3' stroke='#aaa' fill='#efefef'/>
        <rect x='8' y='5' width='{width}' height='6' rx='3' fill='#0075ff'/>
        <circle cx='{x}' cy='8' r='7.5' fill='#0075ff'/>"
    );
    graphic(style, format!("{label}: {value}"), 129, 16, shape)
}

pub(crate) fn printed(mut field: Map<String, Value>) -> Value {
    let mut style = field
        .remove("style")
        .and_then(|s| match s {
            Value::Object(style) => Some(style),
            _ => None,
        })
        .unwrap_or_default();
    let kind = field["kind"].as_str().unwrap_or_default();
    if matches!(kind, "radio" | "checkbox") {
        return button(&field, style);
    }
    let look = field.get("appearance").unwrap_or(&Value::Null);
    let border = look["borderWidth"].as_f64().unwrap_or(0.0);
    if border > 0.0 && !style.keys().any(|key| key.starts_with("border")) {
        style.insert(
            "borderWidth".into(),
            json!(format!("{border} solid {}", rgb(&look["borderColor"]))),
        );
    }
    if matches!(kind, "multiline" | "text")
        && let Some(radius) = look.get("borderRadius")
    {
        style.insert("borderRadius".into(), radius.clone());
    }
    let value = field.get("value").unwrap_or(&Value::Null);
    let mut text = value.as_str().unwrap_or_default().to_owned();
    if let Some(options) = field.get("options").and_then(Value::as_array) {
        let indices = field.get("selectedIndices").and_then(Value::as_array);
        let selected = indices
            .and_then(|a| a.first())
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .or_else(|| options.iter().position(|o| o["value"] == *value));
        if kind == "listbox" {
            let rows = field.get("listRows").and_then(Value::as_array);
            let count = rows.map_or(options.len(), Vec::len);
            let index = |i: usize| match rows {
                Some(rows) => rows[i].as_u64().map(|v| v as usize),
                None => Some(i),
            };
            let capacity = (style["height"].as_f64().unwrap_or(12.75)
                / look["lineHeight"].as_f64().unwrap_or(12.75))
            .floor()
            .max(1.) as usize;
            let start = selected
                .and_then(|choice| (0..count).find(|&i| index(i) == Some(choice)))
                .map_or(0, |i| (i + 1).saturating_sub(capacity));
            text = (start..count)
                .take(capacity)
                .map(|row| {
                    let Some(i) = index(row) else {
                        return rows.and_then(|a| a[row].as_str()).unwrap_or_default().to_string();
                    };
                    let prefix = if options[i].get("groupLabel").is_some() {
                        "\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}"
                    } else {
                        ""
                    };
                    prefix.to_string() + options[i]["label"].as_str().unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join("\n");
        } else {
            text =
                selected.and_then(|i| options[i]["label"].as_str()).unwrap_or_default().to_owned();
        }
    }
    if text.is_empty()
        && let Some(hint) = field.get("placeholder")
    {
        text = hint.as_str().unwrap_or_default().to_owned();
        if !field.contains_key("placeholderColor") {
            style.insert("color".into(), json!("#757575"));
        }
    }
    if let Some(case) = look["textTransform"].as_str() {
        text = crate::build::transform(Some(case), &text);
    }
    if !text.is_empty() {
        style.entry("fontSize").or_insert(json!(10));
        style.entry("fontFamily").or_insert(json!(if kind == "multiline" {
            "Courier"
        } else {
            "Helvetica"
        }));
        let line = look["lineHeight"].as_f64().unwrap_or(11.25);
        if style.get("lineHeight").is_none_or(|height| height == "normal") {
            style.insert("lineHeight".into(), json!(format!("{line}pt")));
        }
        for key in ["paddingTop", "paddingLeft"] {
            let padding = look[key].as_f64().unwrap_or(0.0);
            style.entry(key).or_insert(json!((padding - border).max(0.0)));
        }
        if kind == "caption" && style.get("textAlign").is_some_and(|v| v == "center") {
            let left = style.get("paddingLeft").cloned().unwrap_or(json!(0));
            style.entry("paddingRight").or_insert(left);
        }
        if kind == "caption" && !style.contains_key("height") {
            // Let the text layout at the final width determine the button height.
            return node(
                "text",
                Map::from_iter([
                    ("style".into(), Value::Object(style)),
                    ("wrap".into(), json!(false)),
                ]),
                vec![Value::String(text)],
            );
        }
        let lines = if kind == "caption" {
            text.lines().count().clamp(1, 1000)
        } else if matches!(kind, "multiline" | "listbox") {
            (style["height"].as_f64().unwrap_or(line) / line).floor().clamp(1.0, 1000.0) as usize
        } else {
            1
        };
        // Shape one more row for the viewport edge. Only glyphs whose ink
        // reaches the inside of the border can survive the print clip.
        let edge = kind == "multiline" && style.get("textOverflow").is_some_and(|v| v == "clip");
        style.insert("maxLines".into(), json!((lines + usize::from(edge)).min(1000)));
    }
    let mut properties = Map::new();
    properties.insert("style".into(), Value::Object(style));
    properties.insert("wrap".into(), json!(false));
    if field.get("resizeGrip") == Some(&Value::Bool(true)) {
        properties.insert("resizeGrip".into(), json!(true));
    }
    if text.is_empty() {
        node("view", properties, vec![])
    } else if let Some(gap) = look["dateSegmentPadding"].as_f64() {
        let tracking = properties["style"]["letterSpacing"].as_f64().unwrap_or_default();
        let mut spans = Vec::new();
        // Reserve space on *both* sides of the separator. A single
        // double-width gap can be extracted as a spurious word break.
        for part in text.split_inclusive('/') {
            if let Some(segment) = part.strip_suffix('/')
                && let Some((index, _)) = segment.char_indices().next_back()
            {
                if index > 0 {
                    // Separating the final digit also splits a kerning
                    // pair. Retain the bundled serif face's digit kern.
                    let style = &properties["style"];
                    if segment.ends_with("11")
                        && style.get("fontFamily").unwrap_or(&Value::Null) == "serif"
                    {
                        let kern = -76. / 2048. * style["fontSize"].as_f64().unwrap_or(10.);
                        spans.push(node(
                            "text",
                            Map::from_iter([(
                                "style".into(),
                                json!({"letterSpacing":tracking+kern}),
                            )]),
                            vec![json!(&part[..index])],
                        ));
                    } else {
                        spans.push(json!(&part[..index]));
                    }
                }
                spans.push(node(
                    "text",
                    Map::from_iter([("style".into(), json!({"letterSpacing":tracking+gap}))]),
                    vec![json!(&part[index..])],
                ));
            } else {
                spans.push(json!(part));
            }
        }
        node("text", properties, spans)
    } else {
        node("text", properties, vec![Value::String(text)])
    }
}
