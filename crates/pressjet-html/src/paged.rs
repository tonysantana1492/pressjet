use serde_json::{Map, Value, json};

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
    let (function, arguments) = token.split_once('(')?;
    if !function.eq_ignore_ascii_case(name) {
        return None;
    }
    arguments.strip_suffix(')')
}

pub fn margin_content(value: &str, case: Option<&str>) -> Option<Vec<Value>> {
    tokens(value)
        .map(|token| {
            if let Some(text) = literal(token) {
                return Some(json!(crate::build::transform(case, &text)));
            }
            if let Some(counter) = function(token, "counter") {
                let mut parts = arguments(counter);
                let counter = parts.next()?;
                let style = parts.next().unwrap_or("decimal");
                return (parts.next().is_none()
                    && matches!(counter, "page" | "pages")
                    && matches!(
                        style,
                        "decimal"
                            | "decimal-leading-zero"
                            | "lower-roman"
                            | "upper-roman"
                            | "lower-alpha"
                            | "upper-alpha"
                            | "lower-latin"
                            | "upper-latin"
                    ))
                .then(|| json!({ "counter": counter, "style": style }));
            }
            let args = function(token, "string")?;
            let (key, mode) = args.split_once(',').unwrap_or((args, "first"));
            let (key, mode) = (key.trim(), mode.trim());
            (name(key) && matches!(mode, "first" | "start" | "last" | "first-except"))
                .then(|| json!({ "string": key, "select": mode }))
        })
        .collect()
}

pub(crate) fn arguments(mut value: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let mut quote = None;
        let mut escape = false;
        let mut depth = 0_usize;
        if value.is_empty() {
            return None;
        }
        for (index, ch) in value.char_indices() {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if let Some(open) = quote {
                if ch == open {
                    quote = None;
                }
            } else {
                match ch {
                    '\'' | '"' => quote = Some(ch),
                    '(' => depth += 1,
                    ')' => depth = depth.saturating_sub(1),
                    ',' if depth == 0 => {
                        let result = value[..index].trim();
                        value = &value[index + 1..];
                        return Some(result);
                    }
                    _ => {}
                }
            }
        }
        Some(std::mem::take(&mut value).trim())
    })
}

pub fn target(token: &str, element: &Element) -> Option<(String, bool, Option<String>)> {
    if let Some(args) = function(token, "target-counter") {
        let mut args = arguments(args);
        let url = args.next()?;
        if args.next()? != "page" {
            return None;
        }
        let style = args.next();
        if args.next().is_some() || !style.is_none_or(valid_counter_style) {
            return None;
        }
        Some((target_id(url, element)?, false, style.map(str::to_owned)))
    } else {
        let args = function(token, "target-text")?;
        let (url, mode) = args.split_once(',').unwrap_or((args, "content"));
        if mode.trim() != "content" {
            return None;
        }
        Some((target_id(url, element)?, true, None))
    }
}

pub(crate) fn valid_counter_style(style: &str) -> bool {
    matches!(
        style,
        "decimal"
            | "decimal-leading-zero"
            | "lower-roman"
            | "upper-roman"
            | "lower-alpha"
            | "upper-alpha"
            | "lower-latin"
            | "upper-latin"
    )
}

pub(crate) fn target_id(url: &str, element: &Element) -> Option<String> {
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
    super::build::valid_id(id).then(|| id.to_owned())
}

pub fn note_content(value: &str, number: usize) -> Option<String> {
    let mut text = String::new();
    for token in tokens(value) {
        if matches!(token, "counter(footnote)" | "counter(endnote)") {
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

/// A margin's element name and optional selection mode.
pub fn running_element(value: &str) -> Option<(&str, Option<&str>)> {
    let args = function(value.trim(), "element")?;
    let (key, mode) =
        args.split_once(',').map_or((args, None), |(key, mode)| (key, Some(mode.trim())));
    let key = key.trim();
    (name(key)
        && mode.is_none_or(|mode| matches!(mode, "first" | "start" | "last" | "first-except")))
    .then_some((key, mode))
}

const RIGHT: u8 = 1;
const LEFT: u8 = 2;
const FIRST: u8 = 4;
const BLANK: u8 = 8;
// :first, with either side and with or without :blank.
pub(crate) const FIRST_PAGE_MASK: u64 = (1 << (FIRST | RIGHT))
    | (1 << (FIRST | LEFT))
    | (1 << (FIRST | RIGHT | BLANK))
    | (1 << (FIRST | LEFT | BLANK));
pub(crate) const PAGE_STATES: [u8; 8] = [1, 2, 5, 6, 9, 10, 13, 14];

#[derive(Clone, Debug, Default)]
pub(crate) struct PageSelector {
    name: Option<String>,
    classes: u8,
}

impl PageSelector {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(':');
        let key = parts.next()?.trim();
        if !key.is_empty() && !name(key) {
            return None;
        }
        let mut classes = 0;
        for part in parts {
            let flag = match part.trim() {
                "right" => RIGHT,
                "left" => LEFT,
                "first" => FIRST,
                "blank" => BLANK,
                _ => return None,
            };
            classes |= flag;
        }
        if classes & (RIGHT | LEFT) == (RIGHT | LEFT) {
            return None;
        }
        Some(Self { name: (!key.is_empty()).then(|| key.to_owned()), classes })
    }

    pub(crate) fn is_global(&self) -> bool {
        self.classes == 0 && self.name.is_none()
    }

    pub(crate) fn matches(&self, key: &str, state: u8) -> bool {
        self.name.as_deref().is_none_or(|name| name == key) && self.classes & state == self.classes
    }

    pub(crate) fn specificity(&self) -> (bool, u32, u32) {
        (
            self.name.is_some(),
            (self.classes & (FIRST | BLANK)).count_ones(),
            (self.classes & (LEFT | RIGHT)).count_ones(),
        )
    }
}

/// Drops the page names in a box out of the flow, which start no page.
pub(crate) fn remove_page_names(node: &mut Value) {
    if let Some(properties) = node.get_mut("properties").and_then(Value::as_object_mut) {
        properties.shift_remove("__pageName");
    }
    if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
        children.iter_mut().for_each(remove_page_names);
    }
}

fn holds_field(node: &Value) -> bool {
    node["type"] == "field"
        || node
            .get("children")
            .and_then(Value::as_array)
            .is_some_and(|children| children.iter().any(holds_field))
}

/// Takes the margin, padding and border of its `edge` off a box.
fn remove_edge(style: &mut Map<String, Value>, edge: &str) {
    for name in ["margin", "padding", "border"] {
        style.shift_remove(&format!("{name}{edge}"));
    }
    for side in ["Left", "Right"] {
        style.shift_remove(&format!("border{edge}{side}Radius"));
    }
}

pub(crate) fn split_named(mut node: Value, inherited: &str) -> Vec<(String, Value)> {
    let key = node
        .get_mut("properties")
        .and_then(Value::as_object_mut)
        .and_then(|properties| properties.shift_remove("__pageName"))
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| inherited.to_owned());
    if node["type"] != "view" {
        return vec![(key, node)];
    }
    let Some(children) = node.get_mut("children").map(Value::take) else {
        return vec![(key, node)];
    };
    let Value::Array(children) = children else {
        return vec![(key, node)];
    };
    if children.is_empty() {
        node["children"] = json!([]);
        return vec![(key, node)];
    }

    // Positioned boxes that left the columns beside them start no page of their own.
    let is_positioned = |child: &Value| child["properties"]["style"]["position"] == "absolute";
    let has_columns =
        |child: &Value| child["properties"].get("columns").is_some() && !is_positioned(child);
    let (mut positioned, children): (Vec<_>, Vec<_>) = match children.iter().position(has_columns) {
        Some(at) => children
            .into_iter()
            .enumerate()
            .map(|(index, child)| (index < at, child))
            .partition(|(_, child)| is_positioned(child)),
        None => (Vec::new(), children.into_iter().map(|child| (false, child)).collect()),
    };
    // In columns the page of a block that spans them lasts until the next one.
    let columns = node["properties"].get("columns").is_some();
    let mut current = key.clone();
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for (_, child) in children {
        let spans = columns && child["properties"].get("columnSpan").is_some();
        let fragments = split_named(child, if spans { &key } else { &current });

        if let Some((name, _)) = fragments.last().filter(|_| spans) {
            current.clone_from(name);
        }
        for (name, child) in fragments {
            if let Some((last_name, group)) =
                groups.last_mut().filter(|(last_name, _)| last_name == &name)
            {
                let _ = last_name;
                group.push(child);
            } else {
                groups.push((name, vec![child]));
            }
        }
    }
    for (_, child) in &mut positioned {
        remove_page_names(child);
    }
    let last = groups.len().saturating_sub(1);
    for (index, (_, group)) in groups.iter_mut().enumerate() {
        let mut at = 0;

        for (before, child) in &positioned {
            // A fixed box is on every page, an absolute one on the first or the last of its box,
            // and so is one with a form field, whose name is only once in a document.
            let fixed = child["properties"].get("fixed").is_some() && !holds_field(child);
            if !fixed && index != if *before { 0 } else { last } {
                continue;
            }
            let Some(mut child) = crate::build::copy(child) else { continue };
            if index > 0 && fixed {
                crate::build::remove_ids(&mut child);
            }
            if *before {
                group.insert(at, child);
                at += 1;
            } else {
                group.push(child);
            }
        }
    }
    groups
        .into_iter()
        .enumerate()
        .map(|(index, (key, children))| {
            let mut fragment = node.clone();
            if index > 0
                && let Some(properties) = fragment["properties"].as_object_mut()
            {
                properties.shift_remove("id");
                properties.shift_remove("break");
                properties.shift_remove("breakSide");
                properties.shift_remove("namedStrings");
            }
            // The box is cut between its pages: its first and last edges are on the first and the
            // last of them.
            if let Some(style) =
                fragment.pointer_mut("/properties/style").and_then(Value::as_object_mut)
            {
                if index > 0 {
                    remove_edge(style, "Top");
                }
                if index < last {
                    remove_edge(style, "Bottom");
                }
            }
            fragment["children"] = Value::Array(children);
            (key, fragment)
        })
        .collect()
}
