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
    let value = field.get("value").unwrap_or(&Value::Null);
    let mut text = value.as_str().unwrap_or_default().to_owned();
    if let Some(options) = field.get("options").and_then(Value::as_array) {
        text = options
            .iter()
            .filter(|o| kind == "listbox" || o["value"] == *value)
            .filter_map(|o| o["label"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    if text.is_empty()
        && let Some(hint) = field.get("placeholder")
    {
        text = hint.as_str().unwrap_or_default().to_owned();
        if !field.contains_key("placeholderColor") {
            style.insert("color".into(), json!("#757575"));
        }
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
        let lines = if matches!(kind, "multiline" | "listbox") {
            (style["height"].as_f64().unwrap_or(line) / line).floor().clamp(1.0, 1000.0) as usize
        } else {
            1
        };
        style.insert("maxLines".into(), json!(lines));
    }
    let mut properties = Map::new();
    properties.insert("style".into(), Value::Object(style));
    properties.insert("wrap".into(), json!(false));
    if text.is_empty() {
        node("view", properties, vec![])
    } else {
        node("text", properties, vec![Value::String(text)])
    }
}
