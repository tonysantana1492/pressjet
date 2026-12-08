use serde_json::{Value, json};

use crate::build::unescape;
use crate::dom::Element;

pub fn name(value: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    let mut chars = value.chars();
    chars.next().is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
        && chars.all(|ch| ch == '-' || ch == '_' || ch.is_ascii_alphanumeric())
}

/// A token includes a whole string or function, including its nested arguments.
pub fn tokens(mut value: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        value = value.trim_start();
        let mut quote = None;
        let mut escape = false;
        let mut depth = 0_u32;
        let mut end = value.len();
        for (i, ch) in value.char_indices() {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if let Some(open) = quote {
                if ch == open {
                    quote = None;
                    if depth == 0 {
                        end = i + ch.len_utf8();
                        break;
                    }
                }
            } else {
                match ch {
                    '\'' | '"' => quote = Some(ch),
                    '(' => depth += 1,
                    ')' if depth > 0 => {
                        depth -= 1;
                        if depth == 0 {
                            end = i + 1;
                            break;
                        }
                    }
                    _ if depth == 0 && (ch.is_whitespace() || ch == ',') => {
                        end = i;
                        break;
                    }
                    _ => {}
                }
            }
        }
        if end == 0 && value.starts_with(',') {
            end = 1;
        }
        let (token, rest) = value.split_at(end);
        value = rest;
        (!token.is_empty()).then_some(token)
    })
}

pub fn literal(token: &str) -> Option<String> {
    let quote = token.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    Some(unescape(token.strip_prefix(quote)?.strip_suffix(quote)?))
}

pub fn function<'a>(token: &'a str, name: &str) -> Option<&'a str> {
    token.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')
}

pub fn margin_content(value: &str) -> Option<Vec<Value>> {
    tokens(value)
        .map(|token| {
            if let Some(text) = literal(token) {
                return Some(json!(text));
            }
            if let Some(counter) = function(token, "counter") {
                let counter = counter.trim();
                return matches!(counter, "page" | "pages").then(|| json!({ "counter": counter }));
            }
            let args = function(token, "string")?;
            let (key, mode) = args.split_once(',').unwrap_or((args, "first"));
            let (key, mode) = (key.trim(), mode.trim());
            (name(key) && matches!(mode, "first" | "start" | "last" | "first-except"))
                .then(|| json!({ "string": key, "select": mode }))
        })
        .collect()
}

pub fn target(token: &str, element: &Element) -> Option<(String, bool)> {
    let (url, text) = if let Some(args) = function(token, "target-counter") {
        let (url, counter) = args.split_once(',')?;
        if counter.trim() != "page" {
            return None;
        }
        (url, false)
    } else {
        let args = function(token, "target-text")?;
        let (url, mode) = args.split_once(',').unwrap_or((args, "content"));
        if mode.trim() != "content" {
            return None;
        }
        (url, true)
    };
    let url = url.trim();
    let fragment = if let Some(attr) = function(url, "attr") {
        element.attribute(attr.trim())?.trim().to_owned()
    } else if let Some(url) = function(url, "url") {
        let url = url.trim();
        literal(url).unwrap_or_else(|| url.to_owned())
    } else {
        literal(url)?
    };
    let id = fragment.strip_prefix('#')?;
    super::build::valid_id(id).then(|| (id.to_owned(), text))
}

pub fn note_content(value: &str, number: usize) -> Option<String> {
    let mut text = String::new();
    for token in tokens(value) {
        if token == "counter(footnote)" {
            text.push_str(&number.to_string());
        } else {
            text.push_str(&literal(token)?);
        }
        if text.len() > 256 {
            return None;
        }
    }
    Some(text)
}

pub fn footnote_area(pages: &[&crate::css::PageRule], root_size: f32) -> Value {
    use serde_json::Map;

    let mut style = Map::from_iter([
        ("position".into(), json!("absolute")),
        ("borderTopWidth".into(), json!(0.5)),
        ("borderTopColor".into(), json!("#808080")),
        ("paddingTop".into(), json!(4)),
    ]);
    for rule in pages {
        for (_, declarations) in rule.boxes.iter().filter(|(name, _)| name == "footnote") {
            for (key, value) in declarations {
                for (name, value) in crate::css::expand(key, value) {
                    let points = || match crate::css::length(&value, root_size, root_size) {
                        Some(crate::css::Length::Points(points)) if points >= 0.0 => {
                            Some(json!(points))
                        }
                        _ => None,
                    };
                    match name.as_str() {
                        "border-top-width" => {
                            style.extend(points().map(|value| ("borderTopWidth".into(), value)))
                        }
                        "border-top-style" if value == "none" => {
                            style.insert("borderTopWidth".into(), json!(0));
                        }
                        "border-top-color" => {
                            style.insert("borderTopColor".into(), json!(value));
                        }
                        "padding-top" => {
                            style.extend(points().map(|value| ("paddingTop".into(), value)))
                        }
                        "padding-bottom" => {
                            style.extend(points().map(|value| ("paddingBottom".into(), value)))
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    crate::build::native_node(
        "view",
        Map::from_iter([
            ("fixed".into(), json!(true)),
            ("footnoteArea".into(), json!(true)),
            ("style".into(), json!(style)),
        ]),
        Vec::new(),
    )
}

pub fn leader(token: &str) -> Option<char> {
    match function(token, "leader")?.trim() {
        "dotted" => Some('.'),
        "solid" => Some('_'),
        "space" => Some(' '),
        pattern => {
            let text = literal(pattern)?;
            let mut chars = text.chars();
            let first = chars.next()?;
            (first.is_ascii() && !first.is_control() && chars.next().is_none()).then_some(first)
        }
    }
}
