//! Discover resource references without executing markup or opening a URL.
use crate::dom::{self, Child};
use std::ops::Range;

pub struct Reference {
    pub name: String,
    pub stylesheet: bool,
    pub span: Range<usize>,
}

fn quoted(s: &str) -> Option<usize> {
    let quote = *s.as_bytes().first()?;
    let mut escape = false;
    for (i, &b) in s.as_bytes().iter().enumerate().skip(1) {
        if escape {
            escape = false
        } else if b == b'\\' {
            escape = true
        } else if b == quote {
            return Some(i + 1);
        }
    }
    None
}

/// Source spans allow relative links in a downloaded sheet to be rebased.
pub fn css(text: &str) -> impl Iterator<Item = Reference> + '_ {
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < text.len() {
            let start = i;
            let s = &text[i..];
            if s.starts_with("/*") {
                i += s.find("*/").map_or(s.len(), |n| n + 2);
                continue;
            }
            if s.starts_with(['\'', '"']) {
                i += quoted(s).unwrap_or(s.len());
                continue;
            }
            let import = s.get(..7).is_some_and(|v| v.eq_ignore_ascii_case("@import"));
            let part = if import { s[7..].trim_start() } else { s };
            let url = part.get(..4).is_some_and(|v| v.eq_ignore_ascii_case("url("));
            if !url && !import {
                i += s.chars().next()?.len_utf8();
                continue;
            }
            let part = if url { part[4..].trim_start() } else { part };
            let (name, rest) = if part.starts_with(['\'', '"']) {
                let end = quoted(part)?;
                (&part[1..end - 1], &part[end..])
            } else if url {
                let end = part.find(')')?;
                (part[..end].trim(), &part[end..])
            } else {
                i += 7;
                continue;
            };
            let rest = if url { rest.trim_start().strip_prefix(')')? } else { rest };
            let rest = if import {
                let end = rest.find(';').unwrap_or(rest.len());
                let media = rest[..end].trim();
                if !media.is_empty() && !media.contains("print") && !media.contains("all") {
                    i = text.len() - rest.len() + end;
                    continue;
                }
                &rest[(end + 1).min(rest.len())..]
            } else {
                rest
            };
            i = text.len() - rest.len();
            if !name.is_empty() && !name.starts_with('#') && !name.starts_with("data:") {
                return Some(Reference { name: name.into(), stylesheet: import, span: start..i });
            }
        }
        None
    })
}

pub fn discover(html: &str) -> Result<(Option<String>, Vec<Reference>), &'static str> {
    discover_usage(html).map(|(base, refs, _)| (base, refs))
}

/// A conservative preflight for downloads. Ambiguous selectors still go
/// through the ordinary CSS cascade. No network or renderer state is kept.
#[derive(Default)]
pub struct Usage {
    classes: crate::hash::HashSet<String>,
    styles: String,
}
impl Usage {
    pub fn styles(&mut self, text: &str) {
        // Do not mistake a font's own declaration for a use of its family.
        for block in text.split('}') {
            let (selector, decl) = block.rsplit_once('{').unwrap_or(("", block));
            if !selector.to_ascii_lowercase().contains("@font-face") {
                self.styles.push_str(&decl.to_ascii_lowercase());
                self.styles.push(';');
            }
        }
    }
    pub fn needs(&self, text: &str, start: usize) -> bool {
        let Some((before, decl)) = text.get(..start).and_then(|s| s.rsplit_once('{')) else {
            return true;
        };
        let selector = before.rsplit(['}', '{']).next().unwrap_or("").trim();
        if selector.eq_ignore_ascii_case("@font-face") {
            let Some((_, name)) =
                crate::css::declarations(decl).into_iter().find(|(k, _)| k == "font-family")
            else {
                return true;
            };
            let family = name.trim().trim_matches(['\'', '"']);
            return self.styles.contains(&family.to_ascii_lowercase());
        }
        // A selector requiring a class absent from the DOM cannot match.
        // Leave escaped names, strings and functional selectors alone.
        if selector.contains(['(', '[', '\\', '/', '@', '"', '\'']) {
            return true;
        }
        selector.split(',').any(|part| {
            part.split('.').skip(1).all(|suffix| {
                let n = suffix
                    .find(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_'))
                    .unwrap_or(suffix.len());
                n == 0 || self.classes.contains(&suffix[..n])
            })
        })
    }
}

pub fn discover_usage(html: &str) -> Result<(Option<String>, Vec<Reference>, Usage), &'static str> {
    let mut usage = Usage::default();
    let (els, _) = dom::parse(html, 100_000, false).map_err(|_| "HTML too complex")?;
    let mut refs = vec![];
    let mut base = None;
    for el in els {
        if let Some(classes) = el.attribute("class") {
            usage.classes.extend(classes.split_ascii_whitespace().map(str::to_owned));
        }
        if let Some(style) = el.attribute("style") {
            usage.styles(style);
            refs.extend(css(style).take(65))
        }
        match el.name.as_str() {
            "base" if base.is_none() => base = el.attribute("href").map(str::to_owned),
            "style" => {
                for child in &el.children {
                    if let Child::Text(s) = child {
                        usage.styles(s);
                        refs.extend(css(s).take(65))
                    }
                }
            }
            "img" | "link" => {
                let stylesheet = el.name == "link";
                if stylesheet
                    && !el.attribute("rel").is_some_and(|s| s.eq_ignore_ascii_case("stylesheet"))
                {
                    continue;
                }
                if let Some(name) = el.attribute(if stylesheet { "href" } else { "src" })
                    && !name.starts_with("data:")
                {
                    refs.push(Reference { name: name.into(), stylesheet, span: 0..0 });
                }
            }
            _ => {}
        }
        if refs.len() > 4096 {
            return Err("Too many references");
        }
    }
    Ok((base, refs, usage))
}

/// Imports in the original markup use the same names as linked sheets.
/// External sheets already have nested imports resolved by the resource loader.
pub(crate) fn expand(
    text: &str,
    sheets: &serde_json::Map<String, serde_json::Value>,
    budget: &mut usize,
) -> Option<String> {
    let mut expanded = String::new();
    let mut at = 0;
    for r in css(text).filter(|r| r.stylesheet) {
        if let Some(sheet) = sheets.get(&r.name).and_then(|v| v.as_str()) {
            *budget = budget.checked_sub(sheet.len())?;
            expanded.push_str(&text[at..r.span.start]);
            expanded.push_str(sheet);
            at = r.span.end;
        }
    }
    expanded.push_str(&text[at..]);
    Some(expanded)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovers_urls_outside_strings_and_comments() {
        let (_,refs)=discover(r#"<style>/* url(x) */ @import "print.css" print; @font-face{src:url('face.ttf')} p::after{content:'url(y)'}</style><img src="logo.png">"#).unwrap();
        assert_eq!(
            refs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["print.css", "face.ttf", "logo.png"]
        );
    }
    #[test]
    fn background_attachment_is_placed_under_the_text() {
        let body = serde_json::json!({"version":1,"html":"<div style='height:40px;background-image:url(logo.png)'>Caption</div>","images":{"logo.png":"YWJj"}});
        let result = crate::compile(body.as_object().unwrap(), &["Helvetica".to_owned()]).unwrap();
        assert!(result.body.to_string().contains("YWJj"));
    }
}

#[cfg(test)]
mod usage_tests {
    use super::*;
    #[test]
    fn inactive_background_and_unreferenced_family_do_not_need_downloads() {
        let (_, _, mut usage) =
            discover_usage("<div class='used' style='font-family: Demo'></div>").unwrap();
        let css = "@font-face{font-family:Other;src:url(no.ttf)} .absent,.x .absent:hover{background:url(no.png)} .absent,.used{background:url(yes.png)} @font-face{font-family:Demo;src:url(yes.ttf)}";
        usage.styles(css);
        assert_eq!(
            super::css(css)
                .filter(|r| usage.needs(css, r.span.start))
                .map(|r| r.name)
                .collect::<Vec<_>>(),
            ["yes.png", "yes.ttf"]
        );
    }
}
