//! Convert browser print settings to a low-priority page rule.
use crate::{
    css,
    dom::{self, Child, Element},
};
use serde_json::{Map, Value};

const KEYS: [&str; 12] = [
    "format",
    "width",
    "height",
    "landscape",
    "scale",
    "margin",
    "printBackground",
    "preferCSSPageSize",
    "displayHeaderFooter",
    "headerTemplate",
    "footerTemplate",
    "pageRanges",
];

pub struct Options {
    pub scale: f32,
    pub ranges: Vec<(usize, usize)>,
    pub(crate) paper: (f32, f32),
    pub(crate) prefer_css: bool,
    pub(crate) backgrounds: bool,
    page: css::PageRule,
    templates: Vec<(&'static str, Vec<Element>)>,
    date: String,
}

fn length(value: &Value) -> Result<f32, &'static str> {
    let s = value.as_str().unwrap_or("").trim();
    let n = if let Some(px) = value.as_f64().or_else(|| s.parse().ok()) {
        px as f32 * 0.75
    } else if let Some(css::Length::Points(n)) = css::length(s, 12., 12.) {
        n
    } else {
        return Err("Expected a print length in px, in, mm, cm or pt");
    };
    if !(0.0..=14400.0).contains(&n) {
        return Err("Print length out of range");
    }
    Ok(n)
}

fn ranges(s: &str) -> Result<Vec<(usize, usize)>, &'static str> {
    let error = "Expected one-based pageRanges such as 1,3-5,8-";
    if s.len() > 4096 {
        return Err(error);
    }
    if s.trim().is_empty() {
        return Ok(vec![]);
    }
    s.split(',')
        .map(|part| {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            let parse = |n: &str, default| {
                if n.trim().is_empty() {
                    Ok(default)
                } else {
                    n.trim().parse::<usize>().map_err(|_| error)
                }
            };
            let pair = (parse(a, 1)?, parse(b, usize::MAX)?);
            if part.trim().is_empty() || pair.0 == 0 || pair.1 < pair.0 {
                Err(error)
            } else {
                Ok(pair)
            }
        })
        .collect()
}

impl Options {
    /// Remove print settings before validating the remaining HTML request.
    pub fn take(
        fields: &mut Map<String, Value>,
        date: String,
    ) -> Result<Option<Self>, &'static str> {
        let mut opts = match fields.remove("options") {
            Some(Value::Object(map)) => map,
            Some(_) => return Err("options must be an object"),
            None if !KEYS.iter().any(|k| fields.contains_key(*k)) => return Ok(None),
            None => Map::new(),
        };
        for key in KEYS {
            if let Some(v) = fields.remove(key)
                && opts.insert(key.into(), v).is_some()
            {
                return Err("Duplicate print option");
            }
        }
        if opts.keys().any(|k| !KEYS.contains(&k.as_str())) {
            return Err("Unknown print option");
        }
        let flag = |key: &str| {
            opts.get(key)
                .map_or(Ok(false), |v| v.as_bool().ok_or("Expected a boolean print option"))
        };
        let string = |key: &str| {
            opts.get(key).map_or(Ok(""), |v| v.as_str().ok_or("Expected a string print option"))
        };
        let scale = opts
            .get("scale")
            .map_or(Some(1.), Value::as_f64)
            .filter(|s| (0.1..=2.).contains(s))
            .ok_or("scale must be between 0.1 and 2")? as f32;
        let mut page = css::PageRule::default();
        let (mut w, mut h) = match string("format")?.to_ascii_lowercase().as_str() {
            "" => (
                opts.get("width").map_or(Ok(612.), length)?,
                opts.get("height").map_or(Ok(792.), length)?,
            ),
            "letter" => (612., 792.),
            "legal" => (612., 1008.),
            "tabloid" => (792., 1224.),
            "ledger" => (1224., 792.),
            name => {
                let i = ["a0", "a1", "a2", "a3", "a4", "a5", "a6"]
                    .iter()
                    .position(|v| *v == name)
                    .ok_or("Unknown paper format")?;
                let mm = [1189., 841., 594., 420., 297., 210., 148., 105.];
                (mm[i + 1] * 72. / 25.4, mm[i] * 72. / 25.4)
            }
        };
        if w <= 0. || h <= 0. {
            return Err("Paper dimensions must be positive");
        }
        if flag("landscape")? {
            std::mem::swap(&mut w, &mut h)
        }
        page.declarations.push(("size".into(), format!("{w}pt {h}pt")));
        let sides = ["top", "right", "bottom", "left"];
        let margin = opts
            .get("margin")
            .map(|v| v.as_object().ok_or("margin must be an object"))
            .transpose()?;
        if margin.is_some_and(|m| m.keys().any(|k| !sides.contains(&k.as_str()))) {
            return Err("Unknown margin side");
        }
        for side in sides {
            let n = margin.and_then(|m| m.get(side)).map_or(Ok(0.), length)?;
            page.declarations.push((format!("margin-{side}"), format!("{n}pt")));
        }
        let mut templates = Vec::new();
        let display = flag("displayHeaderFooter")?;
        for (key, edge) in [("headerTemplate", "top"), ("footerTemplate", "bottom")] {
            let src = string(key)?;
            if src.len() > 65536 {
                return Err("Print template exceeds 64 KiB");
            }
            if display && !src.is_empty() {
                templates.push((
                    edge,
                    dom::parse(src, 4096, false).map_err(|_| "Print template too complex")?.0,
                ));
            }
        }
        Ok(Some(Self {
            scale,
            ranges: ranges(string("pageRanges")?)?,
            page,
            templates,
            date,
            paper: (w, h),
            prefer_css: flag("preferCSSPageSize")?,
            backgrounds: flag("printBackground")?,
        }))
    }

    pub(crate) fn rule(&self, title: &str) -> Result<css::PageRule, &'static str> {
        let mut rule = self.page.clone();
        for (edge, els) in &self.templates {
            let Some(mut root) = els.iter().position(|el| el.name == "body") else { continue };
            let mut size = "9pt";
            let mut align = "center";
            let mut inherited = Vec::new();
            loop {
                let el = &els[root];
                for (key, value) in css::declarations(el.attribute("style").unwrap_or("")) {
                    match key.as_str() {
                        "color" | "font-family" | "font-weight" | "font-style" => {
                            inherited.push((key, value))
                        }
                        "padding" | "padding-left" | "padding-right" => {
                            for (name, v) in css::expand(&key, &value) {
                                if matches!(name.as_str(), "padding-left" | "padding-right") {
                                    inherited.push((format!("-pressjet-template-{name}"), v));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                for decl in el.attribute("style").unwrap_or("").split(';') {
                    if let Some((key, v)) = decl.split_once(':') {
                        match key.trim() {
                            "font-size" => size = v.trim(),
                            "text-align" if matches!(v.trim(), "left" | "right" | "center") => {
                                align = v.trim()
                            }
                            _ => {}
                        }
                    }
                }
                let children: Vec<_> = el
                    .children
                    .iter()
                    .filter(|c| !matches!(c,Child::Text(s) if s.trim().is_empty()))
                    .collect();
                if let [Child::Element(i)] = children.as_slice()
                    && el.attribute("class").is_none()
                {
                    root = *i;
                    continue;
                }
                let mut groups = vec![(align, root)];
                if let [Child::Element(a), Child::Element(b), Child::Element(c)] =
                    children.as_slice()
                    && (el.attribute("style").unwrap_or("").contains("flex")
                        || [a, b, c].iter().all(|i| els[**i].name == "div"))
                {
                    groups = vec![("left", *a), ("center", *b), ("right", *c)];
                }
                for (side, index) in groups {
                    let mut content = String::new();
                    let start = Child::Element(index);
                    let mut pending = vec![&start];
                    while let Some(child) = pending.pop() {
                        let literal = match child {
                            Child::Text(s) => s.as_str(),
                            Child::Element(i) => {
                                let node = &els[*i];
                                if matches!(node.name.as_str(), "style" | "script" | "template") {
                                    continue;
                                }
                                if *i != index
                                    && !content.is_empty()
                                    && let Some(style) = node.attribute("style")
                                {
                                    // Counters are substituted into a single text run. Use its
                                    // standard space advance to preserve inline separation.
                                    for (k, v) in css::declarations(style) {
                                        if k == "margin-left"
                                            && let Some(css::Length::Points(em)) =
                                                css::length(size, 9., 12.)
                                            && let Some(css::Length::Points(gap)) =
                                                css::length(&v, em, 12.)
                                            && em > 0.
                                            && gap > 0.
                                        {
                                            let spaces = (gap / (0.278 * em)).round().clamp(1., 64.)
                                                as usize;
                                            content.push('"');
                                            content.extend(std::iter::repeat_n(' ', spaces));
                                            content.push('"');
                                        }
                                    }
                                }
                                match node
                                    .attribute("class")
                                    .unwrap_or("")
                                    .split_ascii_whitespace()
                                    .find(|v| {
                                        matches!(
                                            *v,
                                            "pageNumber" | "totalPages" | "date" | "title" | "url"
                                        )
                                    }) {
                                    Some("pageNumber") => {
                                        content.push_str(" counter(page) ");
                                        continue;
                                    }
                                    Some("totalPages") => {
                                        content.push_str(" counter(pages) ");
                                        continue;
                                    }
                                    Some("title") => title,
                                    Some("date") => &self.date,
                                    Some("url") => "about:blank",
                                    _ => {
                                        pending.extend(node.children.iter().rev());
                                        continue;
                                    }
                                }
                            }
                        };
                        if content.len() + literal.len() > 65536 {
                            return Err("Expanded print template too large");
                        }
                        content.push('"');
                        content.push_str(&literal.replace('\\', "\\\\").replace('"', "\\\""));
                        content.push('"');
                    }
                    let mut decl =
                        vec![("content".into(), content), ("font-size".into(), size.into())];
                    decl.extend(inherited.iter().cloned());
                    if index != root {
                        decl.extend(
                            css::declarations(els[index].attribute("style").unwrap_or(""))
                                .into_iter()
                                .filter(|(k, _)| {
                                    matches!(
                                        k.as_str(),
                                        "color"
                                            | "font-size"
                                            | "font-weight"
                                            | "font-style"
                                            | "font-family"
                                            | "text-align"
                                    )
                                }),
                        );
                    }
                    rule.boxes.push((format!("{edge}-{side}"), decl));
                }
                break;
            }
        }
        Ok(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn margin_template_inherits_color_and_separates_inline_text() {
        let mut fields = json!({"displayHeaderFooter":true,"footerTemplate":"<div style='color:#666;padding:5px 15px;font-size:9px'>Report<span style='margin-left:10px'>Page <span class=pageNumber></span></span></div>"});
        let opts = Options::take(fields.as_object_mut().unwrap(), String::new()).unwrap().unwrap();
        let decl = opts.rule("").unwrap().boxes.remove(0).1;
        assert!(decl.contains(&("color".into(), "#666".into())));
        assert!(crate::content_text(&decl[0].1, None).0.contains("Report "));
    }

    #[test]
    fn validates_ranges_and_duplicate_options() {
        assert_eq!(ranges("1,3-5,8-").unwrap(), [(1, 1), (3, 5), (8, usize::MAX)]);
        for bad in ["0", "3-1", "1,,2", "abc", "1-2-3"] {
            assert!(ranges(bad).is_err());
        }
        for mut value in [
            json!({"scale":1,"options":{"scale":2}}),
            json!({"width":-1}),
            json!({"options":{"path":"x"}}),
        ] {
            assert!(Options::take(value.as_object_mut().unwrap(), String::new()).is_err());
        }
    }

    #[test]
    fn translates_dimensions_and_template_text_without_interpreting_markup_as_css() {
        let mut fields = json!({"width":400,"height":"6in","displayHeaderFooter":true,
            "headerTemplate":"<span class=date></span> / <span class=url></span> / <span class=title></span>"});
        let opts =
            Options::take(fields.as_object_mut().unwrap(), "1/2/2026".into()).unwrap().unwrap();
        let rule = opts.rule("A \"title\"").unwrap();
        assert_eq!(rule.declarations[0].1, "300pt 432pt");
        assert_eq!(
            crate::content_text(&rule.boxes[0].1[0].1, None).0,
            "1/2/2026 / about:blank / A \"title\""
        );
    }
}
