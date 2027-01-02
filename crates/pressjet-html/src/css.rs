//! Style sheets: the at-rules print templates use (`@page` with margin boxes, `@media`,
//! `@font-face`), the cascade, shorthand expansion and CSS values in points.

use crate::hash::{HashMap, HashMapExt};
use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use simplecss::{Declaration, Element, Rule, Selector, StyleSheet};

use crate::diagnostics::Diagnostics;
use crate::{columns, paint};

/// What a browser applies before any author rule, as far as print templates rely on it.
pub const USER_AGENT: &str = "
html, body, div, p, h1, h2, h3, h4, h5, h6, ul, ol, li, table, thead, tbody, tfoot, tr, header, footer,
main, section, article, aside, nav, address, blockquote, figure, figcaption, hr, pre, dl, dt, dd, form,
fieldset, legend, details, summary, caption, center { display: block }
head, style, script, title, meta, link, template, noscript { display: none }
li { display: list-item }
table { display: table; border-collapse: separate; border-spacing: 2px; box-sizing: border-box; text-indent: 0 }
thead { display: table-header-group }
tbody { display: table-row-group }
tfoot { display: table-footer-group }
tr { display: table-row }
td, th { display: table-cell; padding: 1px }
th { font-weight: bold; text-align: center }
caption { text-align: center }
body { margin: 8px }
p, ul, ol, dl, blockquote, figure, pre { margin-top: 1em; margin-bottom: 1em }
blockquote, figure { margin-left: 40px; margin-right: 40px }
dd { margin-left: 40px }
h1 { font-size: 2em; margin-top: 0.67em; margin-bottom: 0.67em; font-weight: bold }
h2 { font-size: 1.5em; margin-top: 0.83em; margin-bottom: 0.83em; font-weight: bold }
h3 { font-size: 1.17em; margin-top: 1em; margin-bottom: 1em; font-weight: bold }
h4 { margin-top: 1.33em; margin-bottom: 1.33em; font-weight: bold }
h5 { font-size: 0.83em; margin-top: 1.67em; margin-bottom: 1.67em; font-weight: bold }
h6 { font-size: 0.67em; margin-top: 2.33em; margin-bottom: 2.33em; font-weight: bold }
ul, ol { padding-left: 40px }
ul { list-style-type: disc }
ol { list-style-type: decimal }
ul ul { list-style-type: circle; margin-top: 0; margin-bottom: 0 }
ol ol, ol ul, ul ol { margin-top: 0; margin-bottom: 0 }
b, strong, dt { font-weight: bold }
i, em, cite, var, dfn { font-style: italic }
u, ins { text-decoration: underline }
s, strike, del { text-decoration: line-through }
code, kbd, samp, pre, tt { font-family: monospace }
pre { white-space: pre }
small, sub, sup { font-size: smaller }
big { font-size: larger }
sub { vertical-align: sub }
sup { vertical-align: super }
hr { border-top: 1px solid #808080; margin-top: 0.5em; margin-bottom: 0.5em }
fieldset { margin-left: 2px; margin-right: 2px; padding: 0.35em 0.75em 0.625em; border: 2px groove #c5c5c5 }
legend { padding-left: 2px; padding-right: 2px }
input, textarea, select, button { letter-spacing: normal; word-spacing: normal; line-height: normal;
  text-transform: none; text-indent: 0; text-align: start }
button { text-align: center }
textarea { color: #000000; font-family: monospace; font-size: 13.3333px; white-space: pre-wrap; overflow-wrap: break-word }
input[type=checkbox] { margin: 3px 3px 3px 4px }
input[type=radio] { margin: 3px 3px 0 5px }
center { text-align: center }
[hidden] { display: none }
";

/// The rules Chromium adds to its user-agent sheet in quirks mode, for a document without a
/// doctype: text fields and forms take their old sizes, and a table does not inherit its
/// parent's font.
pub const QUIRKS: &str = "
input, textarea { box-sizing: border-box }
form { margin-bottom: 1em }
img[align=left] { margin-right: 3px }
img[align=right] { margin-left: 3px }
table { white-space: normal; line-height: normal; font-weight: normal; font-size: medium;
  font-style: normal; text-align: start }
";

/// Siblings with the same matching rules share their map until a local override.
#[derive(Clone, Debug)]
pub(crate) struct Shared<T>(Rc<HashMap<String, T>>);
impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self(Rc::new(HashMap::new()))
    }
}
impl<T> std::ops::Deref for Shared<T> {
    type Target = HashMap<String, T>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Rc::make_mut(&mut self.0)
    }
}
impl<T> Shared<T> {
    pub fn is_shared(&self) -> bool {
        Rc::strong_count(&self.0) > 1
    }

    pub fn identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}
impl<T: PartialEq> Shared<T> {
    pub fn reuse(map: HashMap<String, T>, previous: Option<&Self>) -> Self {
        if let Some(other) = previous
            && *other.0 == map
        {
            return Self(other.0.clone());
        }
        Self(Rc::new(map))
    }
}
/// One author or user-agent declaration with where it stands in the cascade.
#[derive(Clone, Debug)]
pub struct Declared {
    pub value: String,
    pending: Option<Rc<Pending>>,
    user_agent: Option<String>,
    /// Importance, origin, specificity and order: the later and higher wins.
    pub rank: (bool, u8, [u8; 3], usize),
}

type Rank = (bool, u8, [u8; 3], usize);

#[derive(Debug)]
struct Pending {
    smart_pagination: bool,
    name: String,
    value: String,
}

impl Declared {
    pub(super) fn uses_variables(&self) -> bool {
        self.pending.is_some() || self.value.contains("var(")
    }

    pub fn new(value: String, rank: Rank) -> Self {
        Self { value, pending: None, user_agent: None, rank }
    }

    /// The value with its `var()` references replaced, each resolution made once per scope and
    /// text (see [`Resolutions`]).
    pub fn resolved(
        &self,
        name: &str,
        variables: &Variables<'_>,
        resolutions: &mut Resolutions,
        budget: &mut StyleBudget,
    ) -> Option<Cow<'_, str>> {
        let value = if let Some(pending) = &self.pending {
            let value = variables.resolve_once(&pending.value, resolutions, budget)?;
            expand_declaration(&pending.name, &value, pending.smart_pagination)
                .into_iter()
                .find_map(|(key, value)| (key == name).then_some(Cow::Owned(value)))?
        } else if self.value.contains("var(") {
            Cow::Owned(variables.resolve_once(&self.value, resolutions, budget)?)
        } else {
            Cow::Borrowed(self.value.as_str())
        };

        // Inline styles and style sheets share the author origin.
        match css_wide_keyword(value.trim()) {
            Some("revert" | "revert-layer") => {
                Some(Cow::Borrowed(self.user_agent.as_deref().unwrap_or("unset")))
            }
            _ => Some(value),
        }
    }
}

/// `var()` resolutions already made, by scope and text. A scope is keyed by its address, which is
/// sound because every scope whose address keys the map lives as long as the map: both are made
/// and dropped together by one style computation, which keeps every scope it creates.
#[derive(Default)]
pub struct Resolutions(HashMap<(usize, String), Option<String>>);

/// Custom properties inherit the value they have where defined. Scopes without a local
/// declaration share their parent's scope without copying the page's style tokens.
#[derive(Clone, Default)]
pub struct Variables<'a>(Option<Rc<VariableScope<'a>>>);

struct VariableScope<'a> {
    declarations: &'a HashMap<String, Declared>,
    parent: Variables<'a>,
}

impl<'a> Variables<'a> {
    pub fn with(&self, declarations: &'a HashMap<String, Declared>) -> Self {
        if declarations.keys().any(|name| name.starts_with("--")) {
            Self(Some(Rc::new(VariableScope { declarations, parent: self.clone() })))
        } else {
            self.clone()
        }
    }

    pub fn resolve(&self, value: &str) -> Option<String> {
        if !value.contains("var(") {
            return Some(value.to_owned());
        }
        let mut budget = 128;
        Self::substitute(self.0.as_deref(), value, &mut Vec::new(), &mut budget, &mut None)
    }

    /// [`Variables::resolve`], made once per scope and text: elements that share a scope (all
    /// that declare no custom property of their own) share the resolution, failed ones included.
    /// A resolution kept is charged to the budget. The scope is keyed by its address, so this
    /// scope must outlive `resolutions` (see [`Resolutions`]).
    pub fn resolve_once(
        &self,
        value: &str,
        resolutions: &mut Resolutions,
        budget: &mut StyleBudget,
    ) -> Option<String> {
        let scope = self.0.as_ref().map_or(0, |scope| Rc::as_ptr(scope) as usize);
        let key = (scope, value.to_owned());

        if let Some(resolved) = resolutions.0.get(&key) {
            return resolved.clone();
        }

        crate::work::add(1);
        let mut resolved = self.resolve(value);

        if let Some(resolved) = &mut resolved {
            resolved.shrink_to_fit();
        }
        budget.charge(
            PROPERTY_COST + value.len() + resolved.as_ref().map_or(0, |resolved| resolved.len()),
        );
        resolutions.0.insert(key, resolved.clone());
        resolved
    }

    fn substitute<'b>(
        scope: Option<&'b VariableScope<'a>>,
        mut value: &str,
        active: &mut Vec<(&'b VariableScope<'a>, String)>,
        budget: &mut usize,
        cycle: &mut Option<usize>,
    ) -> Option<String> {
        let mut output = String::new();
        while let Some(start) = variable_start(value) {
            *budget = budget.checked_sub(1)?;
            let (name, fallback, end) = variable_arguments(&value[start + 4..])?;
            let mut owner = scope;
            let mut replacement = None;
            while let Some(current) = owner {
                let declaration = current.declarations.get(name);
                match declaration.map(|declaration| declaration.value.as_str()) {
                    None | Some("inherit" | "unset" | "revert") => {
                        owner = current.parent.0.as_deref();
                    }
                    Some("initial") => break,
                    Some(value) => {
                        if let Some(depth) = active
                            .iter()
                            .position(|(prior, key)| std::ptr::eq(*prior, current) && key == name)
                        {
                            *cycle = Some(depth);
                            return None;
                        }
                        let depth = active.len();
                        active.push((current, name.to_owned()));
                        replacement = Self::substitute(owner, value, active, budget, cycle);
                        active.pop();
                        if let Some(start) = *cycle {
                            if start != depth {
                                return None;
                            }
                            *cycle = None;
                        }
                        break;
                    }
                }
            }
            let replacement = replacement
                .or_else(|| Self::substitute(scope, fallback?, active, budget, cycle))?;
            if output.len() + start + replacement.len() > 256 * 1024 {
                return None;
            }
            output.push_str(&value[..start]);
            output.push_str(&replacement);
            value = &value[start + 4 + end..];
        }
        output.push_str(value);
        Some(output)
    }
}

fn variable_start(value: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (i, byte) in value.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
        } else if quote == Some(byte) {
            quote = None;
        } else if quote.is_some() {
            continue;
        } else if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
        } else if byte == b'v'
            && value[i..].starts_with("var(")
            && !value.as_bytes().get(i.wrapping_sub(1)).is_some_and(|previous| {
                previous.is_ascii_alphanumeric() || matches!(previous, b'-' | b'_')
            })
        {
            return Some(i);
        }
    }
    None
}

fn variable_arguments(value: &str) -> Option<(&str, Option<&str>, usize)> {
    let mut depth = 0_usize;
    let mut comma = None;
    let mut quote = None;
    let mut escaped = false;
    for (i, byte) in value.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
        } else if quote == Some(byte) {
            quote = None;
        } else if quote.is_some() {
            continue;
        } else {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'(' => depth += 1,
                b')' if depth == 0 => {
                    let name = value[..comma.unwrap_or(i)].trim();
                    return name
                        .starts_with("--")
                        .then(|| (name, comma.map(|start| value[start + 1..i].trim()), i + 1));
                }
                b')' => depth -= 1,
                b',' if depth == 0 && comma.is_none() => comma = Some(i),
                _ => {}
            }
        }
    }
    None
}

/// What the styles of a document may hold: every property declared on or computed for an element,
/// every marker attribute a structural pseudo-class adds and every `var()` resolution kept costs
/// [`PROPERTY_COST`] bytes plus the bytes of its name and value. The cost stands for the memory a
/// property takes through the compiler (the declared and computed maps and the native style it
/// becomes).
pub struct StyleBudget {
    remaining: usize,
    spent: bool,
}

/// The cost of one property beyond the bytes of its name and value: measured at 200 to 250 bytes
/// for a declared or computed property (map entry, strings and the native style it becomes).
pub const PROPERTY_COST: usize = 256;

/// The style bytes a document may hold per native node the caller allows: 320 MB at the server's
/// default of 20 000 nodes. With it, the compiler peaked at 390 MiB or less on the shapes
/// measured (repeated elements with large rule sets, inline styles, generated content, custom
/// properties, structural pseudo-classes); documents measured use 3.7 to 11.3 KB per native node.
pub const STYLE_BYTES_PER_NODE: usize = 16_000;

/// The style bytes of a document at the highest node limit any renderer configuration accepts,
/// or as many as `usize` holds where it is narrower (32-bit targets).
pub const MAXIMUM_STYLE_BYTES: usize = {
    let bytes = crate::dom::MAXIMUM_ELEMENTS as u64 * STYLE_BYTES_PER_NODE as u64;

    if bytes > usize::MAX as u64 { usize::MAX } else { bytes as usize }
};

/// The style budget of a document limited to `maximum_nodes` native nodes.
pub fn style_budget(maximum_nodes: usize) -> usize {
    maximum_nodes.saturating_mul(STYLE_BYTES_PER_NODE).min(MAXIMUM_STYLE_BYTES)
}

// Pin the input while its address is a cache key. Charge logical work on every hit.
type Application = (Shared<Declared>, Shared<Declared>, usize);

impl StyleBudget {
    pub(super) fn remaining(&self) -> usize {
        self.remaining
    }

    pub fn new(bytes: usize) -> Self {
        Self { remaining: bytes, spent: false }
    }

    /// Takes `bytes` from the budget; once it runs out, [`StyleBudget::spent`] is true.
    pub fn charge(&mut self, bytes: usize) {
        match self.remaining.checked_sub(bytes) {
            Some(remaining) => self.remaining = remaining,
            None => {
                self.remaining = 0;
                self.spent = true;
            }
        }
    }

    pub fn spent(&self) -> bool {
        self.spent
    }
}

fn valid_display(value: &str) -> bool {
    if matches!(
        value,
        "inherit"
            | "initial"
            | "unset"
            | "revert"
            | "revert-layer"
            | "none"
            | "contents"
            | "inline-block"
            | "inline-flex"
            | "inline-grid"
            | "inline-table"
            | "table-row"
            | "table-row-group"
            | "table-header-group"
            | "table-footer-group"
            | "table-column"
            | "table-column-group"
            | "table-cell"
            | "table-caption"
            | "ruby-base"
            | "ruby-text"
            | "ruby-base-container"
            | "ruby-text-container"
            | "-webkit-box"
            | "-webkit-inline-box"
            | "-webkit-flex"
            | "-webkit-inline-flex"
    ) {
        return true;
    }
    let (mut outer, mut inner, mut list) = (false, None, false);
    for word in value.split_ascii_whitespace() {
        match word {
            "block" | "inline" if !outer => outer = true,
            "flow" | "flow-root" | "table" | "flex" | "grid" | "ruby" | "math"
                if inner.is_none() =>
            {
                inner = Some(word)
            }
            "list-item" if !list => list = true,
            _ => return false,
        }
    }
    if list { matches!(inner, None | Some("flow" | "flow-root")) } else { outer || inner.is_some() }
}

// The smart paginator historically accepts "always" as an extension outside
// columns. Keep it distinct from "page" so a column can still ignore it.
fn expand_declaration(name: &str, value: &str, smart_pagination: bool) -> Vec<(String, String)> {
    if smart_pagination
        && matches!(name, "break-before" | "break-after")
        && keyword(value) == "always"
    {
        return vec![(name.to_owned(), value.to_owned())];
    }
    // Break aliases share a cascade slot. Reject invalid literals before
    // they displace earlier declarations, but defer a pending substitution.
    if !value.contains("var(")
        && matches!(name, "break-before" | "break-after" | "page-break-before" | "page-break-after")
    {
        let legacy = name.starts_with("page-");
        let valid = match keyword(value).as_str() {
            "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "auto" | "avoid"
            | "left" | "right" => true,
            "always" => legacy,
            "page" | "avoid-page" | "column" | "avoid-column" | "recto" | "verso" => !legacy,
            _ => false,
        };
        if !valid {
            return Vec::new();
        }
    }
    expand(name, value)
}

fn declare(
    smart_pagination: bool,
    declared: &mut HashMap<String, Declared>,
    name: &str,
    value: &str,
    rank: Rank,
    budget: &mut StyleBudget,
) {
    let name = if name.starts_with("--") { name.to_owned() } else { name.to_ascii_lowercase() };
    // Invalid declarations cannot displace a valid earlier declaration.
    // A var() reference instead defers validation until computed-value time.
    if !value.contains("var(") {
        match name.as_str() {
            "display" if !valid_display(&keyword(value)) => return,
            "visibility" | "content-visibility" => {
                let key = keyword(value);
                let valid = match key.as_str() {
                    "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "hidden"
                    | "visible" => true,
                    "collapse" => name == "visibility",
                    "auto" => name == "content-visibility",
                    _ => false,
                };
                if !valid {
                    return;
                }
            }
            _ => {}
        }
    }
    let pending = (!name.starts_with("--") && value.contains("var(")).then(|| {
        Rc::new(Pending { smart_pagination, name: name.clone(), value: value.to_owned() })
    });

    if pending.is_some() {
        budget.charge(name.len() + value.len());
    }
    // These shorthands need a representative value to enumerate every affected longhand.
    let expansion = match (&pending, name.as_str()) {
        (Some(_), "font") => "italic bold 1pt/1 serif",
        (Some(_), "list-style") => "disc",
        _ => value,
    };
    for (name, value) in expand_declaration(&name, expansion, smart_pagination) {
        let mut next = Declared::new(value, rank);
        next.pending = pending.clone();
        if let Some(existing) = declared.get_mut(&name) {
            if existing.rank <= rank {
                // The value it replaces may stay as the user-agent value, so it is not given back.
                budget.charge(next.value.len());
                if rank.1 != 0 {
                    next.user_agent = if existing.rank.1 == 0 {
                        Some(std::mem::take(&mut existing.value))
                    } else {
                        existing.user_agent.take()
                    };
                }
                *existing = next;
            }
        } else {
            budget.charge(PROPERTY_COST + name.len() + next.value.len());
            declared.insert(name, next);
        }
    }
}

/// A `@page` rule: page size and margins, and the content of its margin boxes.
#[derive(Default, Debug, Clone)]
pub struct PageRule {
    pub selector: crate::paged::PageSelector,
    pub declarations: Vec<(String, String)>,
    /// `bottom-left`, `top-center` and so on, each with its declarations.
    pub boxes: Vec<(String, Vec<(String, String)>)>,
}

/// A `@font-face` rule.
#[derive(Default, Debug, Clone)]
pub struct FontFace {
    pub declarations: Vec<(String, String)>,
}

/// A style sheet split into ordinary rules (for simplecss) and the at-rules it does not read.
#[derive(Default)]
pub struct Split {
    pub rules: String,
    pub pages: Vec<PageRule>,
    pub fonts: Vec<FontFace>,
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    let mut quote = None;
    let mut bytes = text.bytes().enumerate().peekable();
    while let Some((index, byte)) = bytes.next() {
        if byte == b'\\' {
            bytes.next();
        } else if quote == Some(byte) {
            quote = None;
        } else if quote.is_none() {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'/' if bytes.peek().is_some_and(|&(_, next)| next == b'*') => {
                    out.push_str(&text[start..index]);
                    bytes.next();
                    start = text.len();
                    while let Some((pos, ch)) = bytes.next() {
                        if ch == b'*' && bytes.peek().is_some_and(|&(_, next)| next == b'/') {
                            bytes.next();
                            start = pos + 2;
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out.push_str(&text[start..]);
    out
}

/// Find a delimiter outside strings, escapes and nested CSS component values.
/// In particular an email address in generated content never starts an at-rule.
pub(crate) fn delimiter(text: &str, wanted: &[u8]) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0_usize;
    let mut bytes = text.bytes().enumerate();
    while let Some((index, byte)) = bytes.next() {
        if byte == b'\\' {
            bytes.next();
        } else if quote == Some(byte) {
            quote = None;
        } else if quote.is_none() {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                _ if depth == 0 && wanted.contains(&byte) => return Some(index),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    None
}

/// The text inside the block that opens at `open` (a `{`) and the index just after it.
pub(crate) fn block(text: &str, open: usize) -> (&str, usize) {
    let body = &text[open + 1..];
    match delimiter(body, b"}") {
        Some(end) => (&body[..end], open + 2 + end),
        None => (body, text.len()),
    }
}

/// CSS declaration pairs. A quoted or parenthesized semicolon stays in the value.
fn declaration_pairs(text: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut push = |start, end| {
        let part: &str = &text[start..end];
        if let Some((name, value)) = part.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if !name.is_empty() && (!value.is_empty() || name.starts_with("--")) {
                found.push((name, value));
            }
        }
    };

    for (index, byte) in text.bytes().enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if quote == Some(byte) {
            quote = None;
        } else if quote.is_none() {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b';' if depth == 0 => {
                    push(start, index);
                    start = index + 1;
                }
                _ => {}
            }
        }
    }

    push(start, text.len());
    found
}

pub(crate) fn importance(value: &str) -> (&str, bool) {
    match value.rsplit_once('!') {
        Some((value, qualifier)) if qualifier.trim().eq_ignore_ascii_case("important") => {
            (value.trim_end(), true)
        }
        _ => (value, false),
    }
}

/// Resolve generated declarations before scanning for counter references.
/// Reuse inherited scopes. A pseudo-element can override variables locally.
pub(crate) fn resolve_generated(
    elements: &[crate::dom::Element],
    declared: &[Shared<Declared>],
    [before, after, marker]: [&mut [Shared<Declared>]; 3],
    smart_pagination: bool,
    budget: &mut StyleBudget,
) {
    if before.is_empty() && after.is_empty() && marker.is_empty() {
        return;
    }
    let mut scopes: Vec<Variables<'_>> = Vec::with_capacity(elements.len());
    for (element, rules) in elements.iter().zip(declared) {
        let parent = element.parent.map(|i| scopes[i].clone()).unwrap_or_default();
        scopes.push(parent.with(rules));
    }
    let mut resolutions = Resolutions::default();
    // Chromium ignores display and visibility on ::marker.
    for (rules, is_marker) in [(before, false), (after, false), (marker, true)] {
        for (props, scope) in rules.iter_mut().zip(&scopes) {
            if budget.spent() {
                return;
            }
            if !props.contains_key("content") {
                continue;
            }
            for name in [
                "display",
                "visibility",
                "content",
                "opacity",
                "white-space",
                "text-transform",
                "content-visibility",
            ] {
                let Some(d) = props.get(name).filter(|d| d.uses_variables()) else { continue };
                let value = if props.keys().any(|name| name.starts_with("--")) {
                    // The temporary scope must never be an address key in the shared cache.
                    scope.with(props).resolve(&d.value)
                } else {
                    scope.resolve_once(&d.value, &mut resolutions, budget)
                };
                if let Some(value) = value {
                    budget.charge(value.len());
                    let rank = d.rank;
                    props.insert(name.to_owned(), Declared::new(value, rank));
                } else {
                    props.remove(name);
                }
            }
            if !is_marker
                && (props.get("display").is_some_and(|d| keyword(&d.value) == "none")
                    || smart_pagination
                        && props.get("visibility").is_some_and(|d| keyword(&d.value) == "hidden"))
            {
                props.remove("content");
            }
        }
    }
}

/// Decode escapes only for keywords, preserving literals and case-sensitive names.
pub(crate) fn keyword(value: &str) -> String {
    if value.contains('\\') {
        crate::build::unescape(value).to_ascii_lowercase()
    } else {
        value.to_ascii_lowercase()
    }
}

pub fn declarations(text: &str) -> Vec<(String, String)> {
    declaration_pairs(text)
        .into_iter()
        .map(|(name, value)| {
            let name =
                if name.starts_with("--") { name.to_owned() } else { name.to_ascii_lowercase() };
            (name, value.to_owned())
        })
        .collect()
}

/// Parse rewritten author rules with simplecss's selectors. Its value tokenizer stops
/// at the first closing parenthesis, so keep balanced declarations in the print profile.
pub fn author_stylesheet(mut text: &str) -> StyleSheet<'_> {
    let mut rules = Vec::new();
    while let Some(open) = delimiter(text, b"{") {
        let (body, end) = block(text, open);
        let declarations: Vec<_> = declaration_pairs(body)
            .into_iter()
            .map(|(name, value)| {
                let (value, important) = importance(value);
                Declaration { name, value, important }
            })
            .collect();
        for selector in
            crate::selectors::selector_list(&text[..open]).into_iter().filter_map(Selector::parse)
        {
            rules.push(Rule { selector, declarations: declarations.clone() });
        }
        text = &text[end.min(text.len())..];
    }
    StyleSheet { rules }
}

// The default headless print device reports 300 dpi and light mode.
// Keep both terms of a ratio until comparison. Blink applies its layout
// tolerance to the cross products, not to the normalized quotient.
#[derive(Clone, Copy)]
struct MediaNumber(f64, f64);

fn media_axis(axis: &str, paper: (f32, f32)) -> Option<MediaNumber> {
    let value = match axis {
        "width" => paper.0,
        "height" => paper.1,
        "aspect-ratio" => return Some(MediaNumber(paper.0.into(), paper.1.into())),
        "resolution" => 300.,
        "color" => 8.,
        "monochrome" | "color-index" => 0.,
        _ => return None,
    };
    Some(MediaNumber(value.into(), 1.))
}

fn media_limit(axis: &str, value: &str) -> Option<MediaNumber> {
    let n = match axis {
        "resolution" => {
            let (number, scale) = [("dpi", 1.), ("dpcm", 2.54), ("dppx", 96.), ("x", 96.)]
                .into_iter()
                .find_map(|(suffix, scale)| Some((value.strip_suffix(suffix)?, scale)))?;
            number.parse::<f32>().ok()? * scale
        }
        "color" | "monochrome" | "color-index" => value.parse::<u32>().ok()? as f32,
        "aspect-ratio" => {
            // A media ratio takes nonnegative numbers, never the sizing
            // property's `auto`. A positive number over zero is infinite.
            let number =
                |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.);
            let (w, h) = value.split_once('/').unwrap_or((value, "1"));
            let (w, h) = (number(w)?, number(h)?);
            return (w != 0. || h != 0.).then_some(MediaNumber(w, h));
        }
        "width" | "height" => {
            let Length::Points(points) = length(value, 12., 12.)? else { return None };
            points
        }
        _ => return None,
    };
    n.is_finite().then_some(MediaNumber(n.into(), 1.))
}

fn media_compare(axis: &str, a: MediaNumber, op: &str, b: MediaNumber) -> Option<bool> {
    let ratio = axis == "aspect-ratio";
    let (a, b) = (a.0 * b.1, b.0 * a.1);
    let equal = (a - b).abs() < if ratio { 0.75 / 64. } else { 0.001 };
    let close = ratio && equal;
    Some(match op {
        "<" => a < b && !close,
        ">" => a > b && !close,
        "<=" => a <= b || close,
        ">=" => a >= b || close,
        "=" => equal,
        _ => return None,
    })
}

fn media_range(feature: &str, paper: (f32, f32)) -> Option<bool> {
    fn split(s: &str) -> Option<(&str, &str, &str)> {
        let (left, rest) = s.split_at(s.find(['<', '>', '='])?);
        let (op, right) = rest.split_at(if rest.as_bytes().get(1) == Some(&b'=') { 2 } else { 1 });
        Some((left.trim(), op, right.trim()))
    }
    let (left, op, right) = split(feature)?;
    if let Some((axis, second, end)) = split(right) {
        if op == "=" || op.as_bytes()[0] != second.as_bytes()[0] {
            return None;
        }
        let actual = media_axis(axis, paper)?;
        return Some(
            media_compare(axis, media_limit(axis, left)?, op, actual)?
                & media_compare(axis, actual, second, media_limit(axis, end)?)?,
        );
    }
    if let Some(actual) = media_axis(left, paper) {
        media_compare(left, actual, op, media_limit(left, right)?)
    } else {
        media_compare(right, media_limit(right, left)?, op, media_axis(right, paper)?)
    }
}

/// Print media features use the requested paper, before @page changes the
/// content box. Unknown conditions must not become unconditional print rules.
fn media_feature(feature: &str, (width, height): (f32, f32)) -> Option<bool> {
    let inner = feature.strip_prefix('(')?.strip_suffix(')')?.trim();
    if let Some(value) = media_axis(inner, (width, height)) {
        return Some(value.0 != 0.);
    }
    if inner.contains(['<', '>', '=']) {
        return media_range(inner, (width, height));
    }
    match inner {
        "color-gamut"
        | "hover"
        | "pointer"
        | "any-hover"
        | "any-pointer"
        | "orientation"
        | "prefers-color-scheme"
        | "overflow-block"
        | "scripting"
        | "display-mode"
        | "dynamic-range" => return Some(true),
        "prefers-reduced-motion"
        | "forced-colors"
        | "prefers-contrast"
        | "prefers-reduced-transparency"
        | "overflow-inline"
        | "update"
        | "grid" => return Some(false),
        _ => {}
    }
    let (name, value) = inner.split_once(':')?;
    let value = value.trim();
    match (name.trim(), value) {
        ("prefers-contrast" | "prefers-reduced-transparency", "no-preference")
        | ("update" | "overflow-inline", "none")
        | ("overflow-block", "paged")
        | ("scripting", "enabled")
        | ("grid", "0")
        | ("display-mode", "browser")
        | ("dynamic-range", "standard")
        | ("hover" | "any-hover", "hover")
        | ("pointer" | "any-pointer", "fine")
        | ("forced-colors", "none")
        | ("color-gamut", "srgb")
        | ("prefers-reduced-motion", "no-preference") => return Some(true),
        ("overflow-block", "none" | "scroll")
        | ("overflow-inline", "scroll")
        | ("update", "fast" | "slow")
        | ("prefers-reduced-transparency", "reduce")
        | ("prefers-contrast", "more" | "less" | "custom")
        | ("dynamic-range", "high")
        | ("scripting", "none" | "initial-only")
        | ("display-mode", "fullscreen" | "standalone" | "minimal-ui")
        | ("hover" | "any-hover", "none")
        | ("pointer" | "any-pointer", "none" | "coarse")
        | ("forced-colors", "active")
        | ("color-gamut", "p3" | "rec2020")
        | ("prefers-reduced-motion", "reduce") => {
            return Some(false);
        }
        _ => {}
    }
    if name.trim() == "prefers-color-scheme" {
        return match value {
            "light" => Some(true),
            "dark" => Some(false),
            _ => None,
        };
    }
    let name = name.trim();
    let (comparison, axis) = if let Some(axis) = name.strip_prefix("min-") {
        ("min", axis)
    } else if let Some(axis) = name.strip_prefix("max-") {
        ("max", axis)
    } else {
        ("equal", name)
    };
    if axis == "orientation" && comparison == "equal" {
        return match value {
            "portrait" => Some(width <= height),
            "landscape" => Some(width > height),
            _ => None,
        };
    }
    let actual = media_axis(axis, (width, height))?;
    let limit = media_limit(axis, value)?;
    match comparison {
        "min" => media_compare(axis, actual, ">=", limit),
        "max" => media_compare(axis, actual, "<=", limit),
        "equal" => media_compare(axis, actual, "=", limit),
        _ => None,
    }
}

// Each pair of parentheses starts a fresh condition. Keep the recursion
// bounded and reject mixed operators at one level (Media Queries 4 §3).
fn media_operand(token: &str, paper: (f32, f32), depth: u8) -> Option<bool> {
    let inner = token.strip_prefix('(')?.strip_suffix(')')?.trim();
    if inner.starts_with('(') || crate::paged::tokens(inner).next() == Some("not") {
        return media_condition(inner, paper, depth.checked_sub(1)?);
    }
    media_feature(token, paper)
}

fn media_condition(query: &str, paper: (f32, f32), depth: u8) -> Option<bool> {
    let mut tokens = crate::paged::tokens(query);
    let first = tokens.next()?;
    if first == "not" {
        let value = media_operand(tokens.next()?, paper, depth)?;
        return tokens.next().is_none().then_some(!value);
    }
    let mut value = media_operand(first, paper, depth)?;
    let mut operator = None;
    while let Some(join) = tokens.next() {
        if join != *operator.get_or_insert(join) {
            return None;
        }
        let next = media_operand(tokens.next()?, paper, depth)?;
        match join {
            "and" => value &= next,
            "or" => value |= next,
            _ => return None,
        }
    }
    Some(value)
}

fn media_query(query: &str, paper: (f32, f32)) -> Option<bool> {
    const DEPTH: u8 = 32;
    let mut tokens = crate::paged::tokens(query);
    let mut first = tokens.next()?;
    let negate = first == "not";
    if negate || first == "only" {
        first = tokens.next()?;
    }
    let mut matches = match first {
        "print" | "all" => true,
        "screen" | "speech" => false,
        _ => return media_condition(query, paper, DEPTH),
    };
    while let Some(join) = tokens.next() {
        if join != "and" {
            return None;
        }
        matches &= media_operand(tokens.next()?, paper, DEPTH)?;
    }
    Some(matches != negate)
}

pub(crate) fn for_print(query: &str, paper: (f32, f32), diagnostics: &mut Diagnostics) -> bool {
    query.trim().is_empty()
        || query.to_ascii_lowercase().split(',').any(|part| {
            media_query(part.trim(), paper).unwrap_or_else(|| {
                diagnostics.warn(
                    "ignored_css",
                    format!("unsupported print media query {}", crate::calc::shorten(part)),
                    "Use print, screen, all or width, height, color and orientation conditions.",
                );
                false
            })
        })
}

/// Separates the at-rules from the ordinary rules of a style sheet.
pub fn split(text: &str, paper: (f32, f32), diagnostics: &mut Diagnostics) -> Split {
    let text = strip_comments(text);
    let mut split = Split { rules: String::new(), pages: Vec::new(), fonts: Vec::new() };
    let mut rest = text.as_str();

    let mut offset = 0;
    let mut start = 0;
    while let Some(at) = delimiter(rest, b"@") {
        let end = text.len() - rest.len() + at;
        offset += text[start..end].matches('\n').count() as u32;
        start = end;
        split.rules.push_str(&rest[..at]);

        let after = &rest[at + 1..];
        let name: String =
            after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let Some(open) = delimiter(after, b"{;") else { break };

        // A statement at-rule such as @import or @charset ends at its semicolon.
        if after.as_bytes()[open] == b';' {
            if name != "charset" {
                diagnostics.warn(
                    "ignored_css",
                    format!("@{name} is not read; inline what it imports"),
                    "",
                );
            }

            rest = &after[open + 1..];
            continue;
        }

        let prelude = after[name.len()..open].trim();
        let (inside, end) = block(after, open);

        match name.to_ascii_lowercase().as_str() {
            "media" => {
                if for_print(prelude, paper, diagnostics) {
                    let nested = self::split(inside, paper, diagnostics);

                    split.rules.push_str(&nested.rules);
                    split.pages.extend(nested.pages);
                    split.fonts.extend(nested.fonts);
                }
            }
            "page" => {
                if let Some(selector) = crate::paged::PageSelector::parse(prelude) {
                    let mut rule = page_rule(inside);
                    rule.selector = selector;
                    split.pages.push(rule);
                } else {
                    diagnostics.warn(
                        "ignored_css",
                        "unsupported @page selector".into(),
                        "Use a page name or :first, :left, :right or :blank.",
                    );
                }
            }
            "keyframes" | "-webkit-keyframes" | "-moz-keyframes" => {
                diagnostics.inactive("@keyframes", offset)
            }
            "supports"
                if !prelude.starts_with("not ")
                    && !matches!(
                        prelude.replace(' ', "").as_str(),
                        "(display:grid)" | "(display:flex)"
                    ) =>
            {
                diagnostics.inactive("@supports", offset)
            }
            "font-face" => split.fonts.push(FontFace { declarations: declarations(inside) }),
            other => diagnostics.warn(
                "ignored_css",
                format!("@{other} is not supported and is ignored"),
                "",
            ),
        }

        rest = &after[end.min(after.len())..];
    }

    split.rules.push_str(rest);
    split
}

/// Page selectors have already been sorted by specificity. Apply important declarations
/// last, preserving specificity and source order within each priority, including resets.
pub(crate) fn cascade_boxes(pages: &[&PageRule]) -> PageRule {
    let mut result = PageRule::default();
    for priority in [false, true] {
        for rule in pages {
            for (slot, declarations) in &rule.boxes {
                if slot == "footnote" {
                    continue;
                }
                let boxes = &mut result.boxes;
                let index = boxes.iter().position(|(name, _)| name == slot).unwrap_or_else(|| {
                    boxes.push((slot.clone(), Vec::new()));
                    boxes.len() - 1
                });
                let properties = &mut boxes[index].1;
                for (name, value) in declarations {
                    let (value, important) = importance(value);
                    if important != priority {
                        continue;
                    }
                    if name == "font" {
                        let font = expand(name, value);
                        if font.iter().any(|(key, _)| key == "font-family") {
                            properties.push(("font-weight".into(), "normal".into()));
                            properties.push(("font-style".into(), "normal".into()));
                            properties.extend(font);
                        }
                    } else {
                        properties.push((name.clone(), value.to_owned()));
                    }
                }
            }
        }
    }
    result
}

pub(crate) fn page_rule(text: &str) -> PageRule {
    let mut rule = PageRule::default();
    let mut plain = String::new();
    let mut rest = text;

    while let Some(at) = delimiter(rest, b"@") {
        plain.push_str(&rest[..at]);

        let after = &rest[at + 1..];
        let Some(open) = delimiter(after, b"{") else { break };
        let name = after[..open].trim().to_ascii_lowercase();
        let (inside, end) = block(after, open);

        rule.boxes.push((name, declarations(inside)));
        rest = &after[end.min(after.len())..];
    }

    plain.push_str(rest);
    rule.declarations = declarations(&plain);
    rule
}

/// The longhand properties a declaration sets, with their values.
pub fn expand(name: &str, value: &str) -> Vec<(String, String)> {
    // Longhands need neither a shorthand token list nor the lowercased
    // copy used by the multicolumn grammar.
    if (name.starts_with("column") || name.starts_with("-webkit-column"))
        && let Some(longhands) = columns::expand(name, value)
    {
        return longhands;
    }
    let four = |parts: &[String], prefix: &str, suffix: &str| -> Vec<(String, String)> {
        let pick = |index: usize| -> String {
            match (parts.len(), index) {
                (0, _) => String::new(),
                (1, _) => parts[0].clone(),
                (2, 0 | 2) | (3, 0) => parts[0].clone(),
                (2, _) | (3, 1 | 3) => parts[1].clone(),
                (3, _) => parts[2].clone(),
                (_, index) => parts[index].clone(),
            }
        };

        ["top", "right", "bottom", "left"]
            .iter()
            .enumerate()
            .map(|(index, side)| (format!("{prefix}-{side}{suffix}"), pick(index)))
            .collect()
    };

    match name {
        "word-wrap" => vec![("overflow-wrap".to_owned(), value.to_owned())],
        "margin" | "padding" => four(&tokens(value), name, ""),
        "border-radius" if !value.contains('/') => {
            let parts = tokens(value);
            if parts.len() > 4 {
                return vec![(name.to_owned(), value.to_owned())];
            }
            let corners = ["top-left", "top-right", "bottom-right", "bottom-left"];
            four(&parts, "border", "-radius")
                .into_iter()
                .zip(corners)
                .map(|((_, value), corner)| (format!("border-{corner}-radius"), value))
                .collect()
        }

        "border-width" | "border-style" | "border-color" => {
            let kind = &name["border".len()..];

            four(&tokens(value), "border", kind)
        }
        "border" => ["top", "right", "bottom", "left"]
            .iter()
            .flat_map(|side| expand(&format!("border-{side}"), value))
            .collect(),
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let mut width = "medium".to_owned();
            let mut style = "none".to_owned();
            let mut color = "currentcolor".to_owned();

            for part in &tokens(value) {
                if is_border_style(part) {
                    style = part.clone();
                } else if is_length(part) || matches!(part.as_str(), "thin" | "medium" | "thick") {
                    width = part.clone();
                } else {
                    color = part.clone();
                }
            }

            vec![
                (format!("{name}-width"), width),
                (format!("{name}-style"), style),
                (format!("{name}-color"), color),
            ]
        }
        "background" => {
            let parts = tokens(value);
            let images: Vec<&str> =
                parts.iter().filter(|part| paint::is_image(part)).map(String::as_str).collect();
            let gradient = images.iter().any(|image| paint::is_gradient(image));
            // The color is found as it always was; beside a gradient, the shorthand's repeat,
            // position and size keywords are not taken for it.
            let color = parts.iter().rev().find(|part| {
                !part.contains("url(")
                    && !is_length(part)
                    && !paint::is_image(part)
                    && !(gradient && (paint::is_layer_keyword(part) || part.contains('/')))
            });
            let mut longhands: Vec<(String, String)> = color
                .map(|color| ("background-color".to_owned(), color.clone()))
                .into_iter()
                .collect();

            // The shorthand sets the image too, to `none` when it names none. A layer's comma
            // after its image is not part of it, so `linear-gradient(…), #eee` is one gradient
            // over the color.
            let image = images.join(" ");
            let image = image.trim_end_matches(',').trim_end();

            longhands.push((
                "background-image".to_owned(),
                if image.is_empty() { "none" } else { image }.to_owned(),
            ));
            // A gradient's position and size, `<position> / <size>`, so a tile is not taken for
            // the whole box; repeat, attachment and box keywords do not change a gradient that
            // fills its box. Without a gradient the shorthand resets both, as CSS does, so a
            // later `background-image` is not placed by an earlier shorthand's tile.
            let rest: Vec<&str> = if gradient {
                parts
                    .iter()
                    .filter(|part| {
                        !paint::is_image(part)
                            && !color.is_some_and(|color| std::ptr::eq(color, *part))
                            && !paint::is_repeat_keyword(part)
                    })
                    .map(String::as_str)
                    .collect()
            } else {
                Vec::new()
            };
            let rest = rest.join(" ");
            let rest = rest.trim_end_matches(',').trim();
            let (position, size) = rest.split_once('/').unwrap_or((rest, ""));
            let (position, size) = (position.trim(), size.trim());

            longhands.push((
                "background-position".to_owned(),
                if position.is_empty() { "0% 0%" } else { position }.to_owned(),
            ));
            longhands.push((
                "background-size".to_owned(),
                if size.is_empty() { "auto" } else { size }.to_owned(),
            ));

            longhands
        }
        "font" => font_shorthand(value),
        "flex" => {
            let parts = tokens(value);
            let (grow, shrink, basis) =
                match parts.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                    ["none"] => ("0", "0", "auto"),
                    ["auto"] => ("1", "1", "auto"),
                    ["initial"] => ("0", "1", "auto"),
                    [one]
                        if is_length(one)
                            && !one.chars().all(|c| c.is_ascii_digit() || c == '.') =>
                    {
                        ("1", "1", *one)
                    }
                    [grow] => (*grow, "1", "0"),
                    [grow, other]
                        if is_length(other)
                            && !other.chars().all(|c| c.is_ascii_digit() || c == '.') =>
                    {
                        (*grow, "1", *other)
                    }
                    [grow, shrink] => (*grow, *shrink, "0"),
                    [grow, shrink, basis, ..] => (*grow, *shrink, *basis),
                    [] => ("0", "1", "auto"),
                };

            vec![
                ("flex-grow".into(), grow.into()),
                ("flex-shrink".into(), shrink.into()),
                ("flex-basis".into(), basis.into()),
            ]
        }
        "gap" | "grid-gap" => {
            let parts = tokens(value);
            let row = parts.first().cloned().unwrap_or_default();
            let column = parts.get(1).cloned().unwrap_or_else(|| row.clone());

            // A value that is no CSS leaves the earlier one.
            if !columns::is_gap(&row) || !columns::is_gap(&column) {
                return Vec::new();
            }
            vec![("row-gap".into(), row), ("column-gap".into(), column)]
        }
        "list-style" => {
            let mut position = "outside";
            let mut kind = "disc";
            let lower = value.to_ascii_lowercase();
            if let Some(keyword) = css_wide_keyword(value) {
                position = keyword;
                kind = keyword;
            } else {
                let mut has_position = false;
                let mut has_type = false;
                let mut none = false;
                for part in lower.split_whitespace() {
                    match part {
                        "inside" | "outside" if !has_position => {
                            position = part;
                            has_position = true;
                        }
                        "none" if !none => none = true,
                        _ if !has_type && list_marker(part).is_some() => {
                            kind = part;
                            has_type = true;
                        }
                        _ => return Vec::new(),
                    }
                }
                if none && !has_type {
                    kind = "none";
                }
            }
            vec![
                ("list-style-type".into(), kind.into()),
                ("list-style-position".into(), position.into()),
            ]
        }
        "text-decoration" | "text-decoration-line" => {
            vec![("text-decoration-line".into(), value.to_owned())]
        }
        // Validate before aliasing so invalid declarations cannot mask earlier rules.
        "break-before" | "break-after" if keyword(value) == "always" => Vec::new(),
        "page-break-before" | "page-break-after" | "page-break-inside" => {
            let kind = &name["page-".len()..];
            let value = match value {
                _ if matches!(
                    keyword(value).as_str(),
                    "column" | "avoid-column" | "page" | "avoid-page" | "recto" | "verso"
                ) =>
                {
                    return Vec::new();
                }
                _ if value.eq_ignore_ascii_case("always") && kind != "break-inside" => "page",
                other => other,
            };

            vec![(kind.to_owned(), value.to_owned())]
        }
        // A grid item's lines, as their longhands, so a later longhand overrides one of them. A
        // line left out is the start's name when that is a name, and `auto` otherwise.
        "grid-row" | "grid-column" | "grid-area" => {
            let lines: Vec<&str> = value.split('/').map(str::trim).collect();
            let named = |line: &str| {
                !line.is_empty()
                    && line != "auto"
                    && !line.starts_with("span")
                    && line.parse::<i32>().is_err()
                    && !line.contains(char::is_whitespace)
            };
            let or_name = |index: usize, of: usize| -> String {
                lines.get(index).map_or_else(
                    || if named(lines[of]) { lines[of] } else { "auto" }.to_owned(),
                    |line| (*line).to_owned(),
                )
            };
            if name == "grid-area" {
                if lines.len() > 4 {
                    return Vec::new();
                }
                vec![
                    ("grid-row-start".into(), lines[0].to_owned()),
                    ("grid-column-start".into(), or_name(1, 0)),
                    ("grid-row-end".into(), or_name(2, 0)),
                    ("grid-column-end".into(), or_name(3, 1.min(lines.len() - 1))),
                ]
            } else {
                if lines.len() > 2 {
                    return Vec::new();
                }
                vec![
                    (format!("{name}-start"), lines[0].to_owned()),
                    (format!("{name}-end"), or_name(1, 0)),
                ]
            }
        }
        "grid-column-gap" => expand("column-gap", value),
        "grid-row-gap" => vec![("row-gap".into(), value.into())],
        "place-items" => {
            vec![("align-items".into(), tokens(value).into_iter().next().unwrap_or_default())]
        }
        _ => vec![(name.to_owned(), value.to_owned())],
    }
}

const FONT_LONGHANDS: [&str; 5] =
    ["font-style", "font-weight", "font-size", "line-height", "font-family"];

pub fn css_wide_keyword(value: &str) -> Option<&'static str> {
    ["inherit", "initial", "unset", "revert", "revert-layer"]
        .into_iter()
        .find(|keyword| value.eq_ignore_ascii_case(keyword))
}

/// The most OpenType feature tags a style may set; the native style allows the same.
const MAXIMUM_FEATURES: usize = 16;

/// The tags and values of a `font-feature-settings` value, or `None` when the declaration is not
/// one the native style can hold: a tag that is not four lowercase letters or digits, a value
/// other than a whole number from 0 to 99, `on` or `off`, or more than 16 distinct tags. A tag
/// without a value is on, and a tag set twice keeps its last value. `normal` sets none.
pub fn font_feature_settings(value: &str) -> Option<Vec<(String, u8)>> {
    let value = value.trim();

    if value.eq_ignore_ascii_case("normal") {
        return Some(Vec::new());
    }

    let mut settings: Vec<(String, u8)> = Vec::new();

    for item in value.split(',') {
        let item = item.trim();
        let quote = item.chars().next().filter(|quote| matches!(quote, '"' | '\''))?;
        let (tag, setting) = item[1..].split_once(quote)?;
        let setting = setting.trim();
        let number = if setting.is_empty() || setting.eq_ignore_ascii_case("on") {
            1
        } else if setting.eq_ignore_ascii_case("off") {
            0
        } else if setting.bytes().all(|byte| byte.is_ascii_digit()) {
            setting.parse::<u8>().ok().filter(|number| *number <= 99)?
        } else {
            return None;
        };

        if tag.len() != 4
            || !tag.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        {
            return None;
        }

        match settings.iter_mut().find(|(known, _)| known == tag) {
            Some(known) => known.1 = number,
            None => settings.push((tag.to_owned(), number)),
        }
    }

    (settings.len() <= MAXIMUM_FEATURES).then_some(settings)
}

fn font_shorthand(value: &str) -> Vec<(String, String)> {
    let value = value.trim();
    let values = if let Some(keyword) = css_wide_keyword(value) {
        [keyword; 5]
    } else if let Some(values) = font_components(value) {
        values
    } else {
        return Vec::new();
    };

    FONT_LONGHANDS
        .into_iter()
        .zip(values)
        .map(|(name, value)| {
            let value =
                if name == "font-family" { value.to_owned() } else { value.to_ascii_lowercase() };
            (name.to_owned(), value)
        })
        .collect()
}

fn font_components(mut rest: &str) -> Option<[&str; 5]> {
    let mut style = None;
    let mut weight = None;
    let mut variant = false;
    let mut width = false;
    let mut normals = 0;
    let size = loop {
        let part = font_token(&mut rest);
        let keyword = part.to_ascii_lowercase();
        if size_keyword(&keyword).is_some()
            || matches!(keyword.as_str(), "smaller" | "larger")
            || nonnegative_font_length(part)
        {
            break part;
        }

        match keyword.as_str() {
            "italic" | "oblique" if style.is_none() => style = Some(part),
            "bold" | "bolder" | "lighter" if weight.is_none() => weight = Some(part),
            _ if weight.is_none() && font_weight_number(part).is_some() => weight = Some(part),
            "small-caps" if !variant => variant = true,
            "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
            | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded"
                if !width =>
            {
                width = true;
            }
            "normal" if normals < 4 => normals += 1,
            _ => return None,
        }
    };

    if normals
        + [style.is_some(), weight.is_some(), variant, width].into_iter().filter(|set| *set).count()
        > 4
    {
        return None;
    }

    let leading = if let Some(after_slash) = rest.strip_prefix('/') {
        rest = after_slash.trim_start();
        let value = font_token(&mut rest);
        if !value.eq_ignore_ascii_case("normal")
            && !value.parse::<f32>().is_ok_and(|number| number.is_finite() && number >= 0.0)
            && !nonnegative_font_length(value)
            && !(crate::calc::is_calculation(value)
                && crate::calc::text_value("line-height", value, 12.0, 12.0).is_some())
        {
            return None;
        }
        value
    } else {
        "normal"
    };

    valid_font_families(rest).then_some([
        style.unwrap_or("normal"),
        weight.unwrap_or("normal"),
        size,
        leading,
        rest,
    ])
}

fn font_token<'a>(rest: &mut &'a str) -> &'a str {
    let mut depth = 0_usize;
    let ends = |c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && (c.is_ascii_whitespace() || c == '/')
    };
    let end = rest.find(ends).unwrap_or(rest.len());
    let token = &rest[..end];
    *rest = rest[end..].trim_start();
    token
}

fn nonnegative_font_length(value: &str) -> bool {
    crate::calc::is_calculation(value) && crate::calc::font_size(value, 12.0, 12.0).is_some()
        || matches!(length(value, 12.0, 12.0),
        Some(Length::Points(points) | Length::Percent(points)) if points.is_finite() && points >= 0.0)
}

pub fn font_weight_number(value: &str) -> Option<f64> {
    value.parse::<f64>().ok().filter(|weight| (1.0..=1000.0).contains(weight))
}

/// A font family is a quoted string or a run of identifiers. Commas separate families,
/// except inside a quoted name.
fn valid_font_families(mut families: &str) -> bool {
    loop {
        let next = families.trim_start();
        if let Some(quote) = next.chars().next().filter(|c| matches!(c, '\'' | '"')) {
            let mut escaped = false;
            let end = next[1..].char_indices().find_map(|(index, c)| {
                if std::mem::take(&mut escaped) {
                    return None;
                }
                escaped = c == '\\';
                (c == quote).then_some(index + 2)
            });
            let Some(end) = end else { return false };
            families = next[end..].trim_start();
        } else {
            let end = next.find(',').unwrap_or(next.len());
            let words = next[..end].trim_end();
            if words.is_empty()
                || words.split_ascii_whitespace().any(|word| {
                    let start = word.strip_prefix('-').unwrap_or(word);
                    let name_char = |c: char| {
                        c.is_ascii_alphabetic() || matches!(c, '_' | '\\') || !c.is_ascii()
                    };
                    !start.starts_with(|c| name_char(c) || c == '-')
                        || !word.chars().all(|c| name_char(c) || c.is_ascii_digit() || c == '-')
                        || css_wide_keyword(word).is_some()
                        || word.eq_ignore_ascii_case("default")
                })
            {
                return false;
            }
            families = &next[end..];
        }

        if families.is_empty() {
            return true;
        }
        let Some(rest) = families.strip_prefix(',') else { return false };
        families = rest;
    }
}

/// The parts of a value separated by spaces, keeping functions such as `rgb(1, 2, 3)` whole.
pub fn tokens(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0;

    for character in value.chars() {
        match character {
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth -= 1;
                current.push(character);
            }
            ' ' | '\t' | '\n' | '\r' if depth == 0 => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }

    if !current.is_empty() {
        parts.push(current);
    }

    parts
}

pub fn is_border_style(value: &str) -> bool {
    matches!(
        value,
        "none"
            | "hidden"
            | "solid"
            | "dashed"
            | "dotted"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
}

fn is_length(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-')
        || value == "auto"
        || crate::calc::is_calculation(value)
}

/// The marker text of a list item, for a `list-style-type` and the item's number.
pub fn list_marker(kind: &str) -> Option<fn(usize) -> String> {
    Some(match kind {
        "disc" => |_| "\u{2022}".to_owned(),
        "circle" => |_| "\u{25E6}".to_owned(),
        "square" => |_| "\u{25AA}".to_owned(),
        "decimal" => |number| format!("{number}."),
        "decimal-leading-zero" => |number| format!("{number:02}."),
        "lower-alpha" | "lower-latin" => |number| format!("{}.", alphabetic(number, b'a')),
        "upper-alpha" | "upper-latin" => |number| format!("{}.", alphabetic(number, b'A')),
        "lower-roman" => |number| format!("{}.", roman(number).to_lowercase()),
        "upper-roman" => |number| format!("{}.", roman(number)),
        _ => return None,
    })
}

fn alphabetic(mut number: usize, base: u8) -> String {
    let mut letters = Vec::new();

    while number > 0 {
        number -= 1;
        letters.push((base + (number % 26) as u8) as char);
        number /= 26;
    }

    letters.iter().rev().collect()
}

fn roman(mut number: usize) -> String {
    let table = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut text = String::new();

    for (value, numeral) in table {
        while number >= value {
            text.push_str(numeral);
            number -= value;
        }
    }

    text
}

/// The absolute size keywords, smallest first.
const SIZE_KEYWORDS: [&str; 8] =
    ["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large"];

/// A keyword's place among the absolute size keywords.
fn size_keyword(value: &str) -> Option<usize> {
    SIZE_KEYWORDS.iter().position(|keyword| *keyword == value)
}

/// A font size with what Chromium remembers of where it comes from. Its default size is 13 px in
/// the `monospace` family, not 16 px, so a size that follows from the default changes with the
/// family, and one that follows from a length does not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSize {
    pub points: f32,
    /// The keyword it is, by its place in [`SIZE_KEYWORDS`].
    keyword: Option<usize>,
    /// Whether it follows from a length.
    fixed: bool,
    /// Whether the font family is `monospace` and nothing else.
    monospace: bool,
}

impl Default for FontSize {
    fn default() -> Self {
        Self::INITIAL
    }
}

impl FontSize {
    pub const INITIAL: Self =
        Self { points: 12.0, keyword: Some(3), fixed: false, monospace: false };

    /// The size of an element whose parent's is `self`, from its own `font-size`, if it has one,
    /// and its font family.
    pub fn child(self, size: Option<&str>, family: Option<&str>, root_size: f32) -> Self {
        let monospace = family.is_some_and(|name| name.trim().eq_ignore_ascii_case("monospace"));
        let relative = |points| Self { points, keyword: None, ..self };
        let of = |length| match length {
            Length::Points(points) => Some(points),
            Length::Percent(percent) => Some(self.points * percent / 100.0),
            Length::Auto => None,
        };
        let mut own =
            match size {
                None => self,
                Some("smaller") => relative(self.points / 1.2),
                Some("larger") => relative(self.points * 1.2),
                Some(size) if size_keyword(size).is_some() => {
                    Self { keyword: size_keyword(size), fixed: false, ..self }
                }
                Some(size) if crate::calc::is_calculation(size) => {
                    let percentage = matches!(
                        crate::calc::length(size, self.points, root_size, None),
                        Some(Length::Percent(_))
                    );
                    crate::calc::font_size(size, self.points, root_size).map_or(self, |points| {
                        Self { points, keyword: None, fixed: self.fixed || !percentage, ..self }
                    })
                }
                Some(size) => {
                    length(size, self.points, root_size).and_then(of).map_or(self, |points| {
                        let value = size.to_ascii_lowercase();
                        let of_font = value.ends_with('%')
                            || dimension(&value)
                                .is_some_and(|(_, unit)| matches!(unit, "em" | "ex" | "ch"));
                        Self { points, keyword: None, fixed: self.fixed || !of_font, ..self }
                    })
                }
            };
        if let Some(keyword) = own.keyword {
            let sizes = if monospace {
                [6.75, 7.5, 9.0, 9.75, 12.0, 15.0, 19.5, 29.25]
            } else {
                [6.75, 7.5, 9.75, 12.0, 13.5, 18.0, 24.0, 36.0]
            };
            own.points = sizes[keyword];
        } else if !own.fixed && monospace != self.monospace {
            own.points *= if monospace { 13.0 / 16.0 } else { 16.0 / 13.0 };
        }
        own.monospace = monospace;
        own
    }
}

/// A length resolved to points, or a percentage of the containing block, or `auto`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Points(f32),
    Percent(f32),
    Auto,
}

/// `value` with its lengths in units of the viewport (`vh`, `vw`, `vmin`, `svh`, `vi`, ...)
/// written in points, as a printing browser resolves them against the page area, `width` by
/// `height` points; `None` when it has none. A value with a quoted string or a `url()` is left
/// as it is.
pub fn resolve_viewport(value: &str, width: f32, height: f32) -> Option<String> {
    if !value.contains('v') || value.contains(['"', '\'']) || value.contains("url(") {
        return None;
    }
    // A number starts a length when no word runs into it: `h1` and `x-2vh` hold none.
    let word = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.');
    let bytes = value.as_bytes();
    let mut written = String::with_capacity(value.len());
    let (mut copied, mut at, mut changed) = (0, 0, false);
    while at < bytes.len() {
        let starts = (bytes[at].is_ascii_digit() || bytes[at] == b'.')
            && match at.checked_sub(1).map(|before| bytes[before]) {
                None => true,
                Some(b'-') => at < 2 || !(word(bytes[at - 2]) || bytes[at - 2] == b'-'),
                Some(before) => !word(before),
            };
        if !starts {
            at += 1;
            continue;
        }
        let digits =
            at + bytes[at..].iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
        let unit_end =
            digits + bytes[digits..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
        let unit = value[digits..unit_end].to_ascii_lowercase();
        let side = unit.strip_prefix(['s', 'l', 'd']).filter(|rest| rest.starts_with('v'));
        let size = match side.unwrap_or(&unit) {
            "vh" | "vb" => Some(height),
            "vw" | "vi" => Some(width),
            "vmin" => Some(width.min(height)),
            "vmax" => Some(width.max(height)),
            _ => None,
        };
        match (size, value[at..digits].parse::<f32>()) {
            (Some(size), Ok(number)) if number.is_finite() => {
                written.push_str(&value[copied..at]);
                let points = number * size / 100.0;
                written.push_str(&format!("{}pt", (points * 1000.0).round() / 1000.0));
                copied = unit_end;
                changed = true;
            }
            _ => {}
        }
        at = unit_end.max(at + 1);
    }
    changed.then(|| {
        written.push_str(&value[copied..]);
        written
    })
}

/// A finite number and its unit, which is empty for a bare number. `value` is in lower case.
pub fn dimension(value: &str) -> Option<(f32, &str)> {
    let split = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e'))
        .unwrap_or(value.len());
    // "1e3em" is rare; a unit that starts with e is em or ex.
    let split = if value[..split].ends_with('e') { split - 1 } else { split };
    let number: f32 = value[..split].parse().ok()?;

    number.is_finite().then_some((number, &value[split..]))
}

/// Reads a CSS length against the element's font size and the root font size (both in points).
pub fn length(value: &str, font_size: f32, root_font_size: f32) -> Option<Length> {
    let value = value.trim().to_ascii_lowercase();

    if value == "auto" {
        return Some(Length::Auto);
    }

    let (number, unit) = dimension(&value)?;

    Some(match unit {
        "" if number == 0.0 => Length::Points(0.0),
        "px" => Length::Points(number * 0.75),
        "pt" => Length::Points(number),
        "pc" => Length::Points(number * 12.0),
        "in" => Length::Points(number * 72.0),
        "cm" => Length::Points(number * 72.0 / 2.54),
        "mm" => Length::Points(number * 72.0 / 25.4),
        "q" => Length::Points(number * 72.0 / 101.6),
        "em" => Length::Points(number * font_size),
        "rem" => Length::Points(number * root_font_size),
        "ex" | "ch" => Length::Points(number * font_size * 0.5),
        "%" => Length::Percent(number),
        _ => return None,
    })
}

/// HTML's dimension-value parser: a leading nonnegative decimal, followed
/// immediately by an optional percent sign. Other suffixes are ignored.
pub fn cell_width_hint(value: &str) -> Option<Length> {
    let value = value.trim_start_matches([' ', '\t', '\n', '\r', '\u{000c}']);
    let bytes = value.as_bytes();
    let mut end = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if end == 0 {
        return None;
    }
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        end += bytes[end..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    }
    let amount = value[..end].parse::<f32>().ok()?;
    if !amount.is_finite() {
        return None;
    }
    Some(if bytes.get(end) == Some(&b'%') {
        Length::Percent(amount)
    } else {
        Length::Points(amount * 0.75)
    })
}

#[cfg(test)]
#[test]
fn legacy_dimension_values_follow_html_prefix_rules() {
    assert!(matches!(cell_width_hint(" 80.5%tail"), Some(Length::Percent(n)) if n == 80.5));
    assert!(matches!(cell_width_hint("80 %"), Some(Length::Points(n)) if n == 60.0));
    assert!(matches!(cell_width_hint("0"), Some(Length::Points(n)) if n == 0.0));
    assert!(cell_width_hint("-1%").is_none());
    assert!(cell_width_hint(".5%").is_none());
}

/// The element interface simplecss matches selectors against.
/// Which elements a selector, as the rewritten style sheets write it, matches; `None` when the
/// selector cannot be read.
pub fn matching(selector: &str, elements: &[crate::dom::Element]) -> Option<Vec<bool>> {
    let selector = Selector::parse(selector)?;
    Some(
        (0..elements.len())
            .map(|index| {
                !elements[index].name.is_empty() && selector.matches(&Matched { index, elements })
            })
            .collect(),
    )
}

#[derive(Clone)]
pub struct Matched<'a> {
    pub index: usize,
    pub elements: &'a [crate::dom::Element],
}

impl Element for Matched<'_> {
    fn parent_element(&self) -> Option<Self> {
        self.elements[self.index].parent.map(|index| Matched { index, elements: self.elements })
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.elements[self.index].previous.map(|index| Matched { index, elements: self.elements })
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.elements[self.index].name.eq_ignore_ascii_case(name)
    }

    fn attribute_matches(&self, name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        let element = &self.elements[self.index];
        if let Some(value) = element.attribute(name) {
            return operator.matches(value);
        }
        crate::selectors::marked(element, name) && operator.matches("")
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        match class {
            simplecss::PseudoClass::FirstChild => self.elements[self.index].previous.is_none(),
            simplecss::PseudoClass::Lang(lang) => self.elements[self.index]
                .attribute("lang")
                .is_some_and(|value| value.starts_with(lang)),
            _ => false,
        }
    }
}

/// The element candidates for the rightmost part of a selector.
pub struct ElementIndex<'a> {
    elements: &'a [crate::dom::Element],
    all: Vec<usize>,
    tags: HashMap<&'a str, Vec<usize>>,
    ids: HashMap<&'a str, Vec<usize>>,
    classes: HashMap<&'a str, Vec<usize>>,
}

impl<'a> ElementIndex<'a> {
    pub fn new(elements: &'a [crate::dom::Element]) -> Self {
        let mut index = Self {
            elements,
            all: Vec::new(),
            tags: HashMap::new(),
            ids: HashMap::new(),
            classes: HashMap::new(),
        };

        for (i, element) in elements.iter().enumerate().filter(|(_, e)| !e.name.is_empty()) {
            index.all.push(i);
            index.tags.entry(element.name.as_str()).or_default().push(i);
            if let Some(id) = element.attribute("id") {
                index.ids.entry(id).or_default().push(i);
            }
            if let Some(classes) = element.attribute("class") {
                // Use the same separator as simplecss's Contains operator.
                for class in classes.split(' ') {
                    let matches = index.classes.entry(class).or_default();
                    if matches.last() != Some(&i) {
                        matches.push(i);
                    }
                }
            }
        }

        index
    }

    fn candidates(&self, selector: &simplecss::Selector<'_>) -> &[usize] {
        let probe = CandidateProbe { index: self, matches: Cell::new(self.all.as_slice()) };
        let _ = selector.matches(&probe);
        probe.matches.get()
    }
}

/// Collects a necessary tag, id or class using the same matcher as the full cascade.
/// Returning no relative elements stops the probe after the rightmost compound.
struct CandidateProbe<'a, 'dom> {
    index: &'a ElementIndex<'dom>,
    matches: Cell<&'a [usize]>,
}

impl<'a> CandidateProbe<'a, '_> {
    fn narrow(&self, entries: Option<&'a Vec<usize>>) -> bool {
        let matches = entries.map_or(&[][..], Vec::as_slice);
        if matches.len() < self.matches.get().len() {
            self.matches.set(matches);
        }
        !matches.is_empty()
    }
}

impl Element for CandidateProbe<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        None
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        None
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.narrow(self.index.tags.get(name.to_ascii_lowercase().as_str()))
    }

    fn attribute_matches(&self, name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        use simplecss::AttributeOperator::{Contains, Matches};
        match (name, operator) {
            ("id", Matches(id)) => self.narrow(self.index.ids.get(id)),
            ("class", Contains(class)) => self.narrow(self.index.classes.get(class)),
            _ => true,
        }
    }

    fn pseudo_class_matches(&self, _: simplecss::PseudoClass<'_>) -> bool {
        true
    }
}

/// Applies a style sheet: `declared[index]` gets each longhand set on that element. Stops once
/// the budget is spent.
pub fn cascade(
    smart_pagination: bool,
    sheet: &StyleSheet<'_>,
    origin: u8,
    index: &ElementIndex<'_>,
    declared: &mut [crate::css::Shared<Declared>],
    order: &mut usize,
    budget: &mut StyleBudget,
) {
    // Key by identity only while holding the input alive. A rule transforms
    // each shared declaration map once, even for alternating rows and cells.
    let mut applied: HashMap<usize, Application> = HashMap::new();
    for rule in &sheet.rules {
        applied.clear();
        let specificity = rule.selector.specificity();

        // One declaration has one source position regardless of match count.
        // Even on a hit charge the full logical
        // expansion to the document's style budget.
        let start = *order;
        *order += rule.declarations.len();

        for &i in index.candidates(&rule.selector) {
            if !rule.selector.matches(&Matched { index: i, elements: index.elements }) {
                continue;
            }
            if let Some((_, result, cost)) = applied.get(&declared[i].identity()) {
                declared[i] = result.clone();
                budget.charge(*cost);
            } else {
                let input = (applied.len() < 256 && Rc::strong_count(&declared[i].0) > 1)
                    .then(|| declared[i].clone());
                let remaining = budget.remaining;
                for (offset, declaration) in rule.declarations.iter().enumerate() {
                    let rank = (declaration.important, origin, specificity, start + 1 + offset);
                    declare(
                        smart_pagination,
                        &mut declared[i],
                        declaration.name,
                        declaration.value.trim(),
                        rank,
                        budget,
                    );
                }
                if let Some(input) = input {
                    applied.insert(
                        input.identity(),
                        (input, declared[i].clone(), remaining - budget.remaining),
                    );
                }
            }
            if budget.spent() {
                return;
            }
        }
    }
}

/// Inline declarations on different nodes never compete with each other.
/// Reuse the result only when both the exact style and its input agree.
pub fn inline_styles(
    smart_pagination: bool,
    elements: &[crate::dom::Element],
    declared: &mut [Shared<Declared>],
    order: &mut usize,
    budget: &mut StyleBudget,
) {
    let mut seen: HashMap<(usize, &str), Application> = HashMap::new();
    for (element, map) in elements.iter().zip(declared) {
        if budget.spent() {
            break;
        }
        let Some(style) = element.attribute("style") else { continue };
        let key = (map.identity(), style);
        if let Some((_, result, cost)) = seen.get(&key) {
            *map = result.clone();
            budget.charge(*cost);
            continue;
        }
        let input = (seen.len() < 512 && Rc::strong_count(&map.0) > 1).then(|| map.clone());
        let remaining = budget.remaining;
        inline(smart_pagination, style, map, order, budget);
        if let Some(input) = input {
            seen.insert(key, (input, map.clone(), remaining - budget.remaining));
        }
    }
}

/// Applies an element's `style` attribute, which outranks every rule but an important one.
pub fn inline(
    smart_pagination: bool,
    text: &str,
    declared: &mut HashMap<String, Declared>,
    order: &mut usize,
    budget: &mut StyleBudget,
) {
    let cleaned;
    let text = if text.contains("/*") {
        cleaned = strip_comments(text);
        &cleaned
    } else {
        text
    };
    for (name, value) in declarations(text) {
        let (value, important) = importance(&value);

        *order += 1;

        let rank = (important, 2, [255, 255, 255], *order);
        declare(smart_pagination, declared, &name, value, rank, budget);
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_viewport;

    #[test]
    fn smart_break_extension_does_not_mask_valid_chromium_declarations() {
        for (smart, expected) in [(true, "always"), (false, "left")] {
            let mut values = super::HashMap::default();
            super::inline(
                smart,
                "break-before:left;break-before:always;break-after:right;page-break-after:recto",
                &mut values,
                &mut 0,
                &mut super::StyleBudget::new(10000),
            );
            assert_eq!(values["break-before"].value, expected);
            assert_eq!(values["break-after"].value, "right");
        }
    }

    #[test]
    fn media_conditions_keep_operators_scoped_and_nesting_bounded() {
        let matches = |q| super::media_query(q, (420., 300.));
        assert_eq!(matches("print and ((width > 500pt) or (color-index = 0))"), Some(true));
        assert_eq!(matches("not print and ((color) and (not (grid)))"), Some(false));
        assert_eq!(matches("(grid) or (color) and (width)"), None);
        assert_eq!(matches("print or (width)"), None);
        assert_eq!(matches("not print and (unknown-feature)"), None);
        assert_eq!(matches(&format!("{}color{}", "(".repeat(64), ")".repeat(64))), None);
    }

    #[test]
    fn print_ratios_use_the_requested_sheet() {
        let matches = |q| super::media_query(q, (612., 792.));
        for query in [
            "(aspect-ratio: 34/44)",
            "(min-aspect-ratio: 0)",
            "(max-aspect-ratio: 1/0)",
            "(1/2 < aspect-ratio <= 17/22)",
            "(17/22 = aspect-ratio)",
        ] {
            assert_eq!(matches(query), Some(true), "{query}");
        }
        for query in [
            "(aspect-ratio: 77274/100000)",
            "(max-aspect-ratio: 77272/100000)",
            "(aspect-ratio: 17.0001/22)",
            "(aspect-ratio: 0.773)",
            "(aspect-ratio > 17/22)",
            "(max-aspect-ratio: 3/4)",
        ] {
            assert_eq!(matches(query), Some(false), "{query}");
        }
        for query in [
            "(aspect-ratio: auto)",
            "(aspect-ratio: 0/0)",
            "(aspect-ratio: 1/-2)",
            "(aspect-ratio: 1/2/3)",
            "(aspect-ratio: 1px)",
        ] {
            assert_eq!(matches(query), None, "{query}");
        }
    }

    #[test]
    fn repeated_inline_styles_share_storage_but_pay_each_charge() {
        let (elements, _) =
            crate::dom::parse("<p style='color:red'>a<p style='color:red'>b", 100, false).unwrap();
        let mut maps = vec![super::Shared::default(); elements.len()];
        let mut budget = super::StyleBudget::new(10000);
        let mut single = budget.remaining;
        super::inline_styles(false, &elements, &mut maps, &mut 0, &mut budget);
        let indices: Vec<_> = elements
            .iter()
            .enumerate()
            .filter(|(_, el)| el.attribute("style").is_some())
            .map(|(i, _)| i)
            .collect();
        assert!(std::rc::Rc::ptr_eq(&maps[indices[0]].0, &maps[indices[1]].0));
        let mut one = super::StyleBudget::new(single);
        super::inline(false, "color:red", &mut super::Shared::default(), &mut 0, &mut one);
        single -= one.remaining;
        assert!(single > 0);
        assert_eq!(10000 - budget.remaining, 2 * single);
    }

    #[test]
    fn viewport_lengths_are_written_in_points() {
        let resolve = |value| resolve_viewport(value, 400.0, 800.0);
        assert_eq!(resolve("100vh").as_deref(), Some("800pt"));
        assert_eq!(resolve("-5vw 10svh").as_deref(), Some("-20pt 80pt"));
        assert_eq!(resolve("calc(100vh - 2px)").as_deref(), Some("calc(800pt - 2px)"));
        assert_eq!(resolve("10vmin .5vmax").as_deref(), Some("40pt 4pt"));
        // No length in a word, a string or an address, and none in other units.
        for value in ["h1vh", "x-2vh", "'5vh'", "url(a/5vh.png)", "12px", "1vx"] {
            assert_eq!(resolve(value), None, "{value}");
        }
    }

    use crate::hash::{HashMap, HashMapExt};

    use super::{Declared, ElementIndex, Matched, Resolutions, StyleBudget, Variables, expand};

    #[test]
    fn the_style_budget_fits_the_pointer_width() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(super::MAXIMUM_STYLE_BYTES, 8_000_000_000);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(super::MAXIMUM_STYLE_BYTES, usize::MAX);

        assert_eq!(super::style_budget(20_000), 320_000_000);
        assert_eq!(super::style_budget(usize::MAX), super::MAXIMUM_STYLE_BYTES);
    }

    #[test]
    fn each_variable_reference_is_resolved_once_per_scope() {
        let declare = |value: &str| {
            HashMap::from_iter([(
                "--x".to_owned(),
                Declared::new(value.to_owned(), (false, 1, [0; 3], 0)),
            )])
        };
        let (root, other, none) = (declare("red"), declare("blue"), HashMap::new());
        let root = Variables::default().with(&root);
        let other = root.with(&other);
        let inherited = root.with(&none);
        let mut resolutions = Resolutions::default();
        let mut budget = StyleBudget::new(usize::MAX);
        let mut resolve = |scope: &Variables<'_>, text: &str| {
            scope.resolve_once(text, &mut resolutions, &mut budget)
        };

        crate::work::take();
        // Elements without custom properties of their own share their parent's scope.
        for _ in 0..1_000 {
            assert_eq!(resolve(&root, "var(--x)").as_deref(), Some("red"));
            assert_eq!(resolve(&inherited, "var(--x)").as_deref(), Some("red"));
            assert_eq!(resolve(&other, "var(--x)").as_deref(), Some("blue"));
            assert_eq!(resolve(&root, "var(--x) solid").as_deref(), Some("red solid"));
            assert_eq!(resolve(&root, "var(--missing)"), None);
        }

        // Four distinct (scope, text) pairs, one of them failing, each resolved once.
        assert_eq!(crate::work::take(), 4);
    }

    #[test]
    fn font_shorthand_only_expands_valid_declarations() {
        let longs = expand("font", r#"italic small-caps 525.5 12pt / 150% "Archivo", sans-serif"#);
        let values: Vec<&str> = longs.iter().map(|(_, value)| value.as_str()).collect();
        assert_eq!(values, ["italic", "525.5", "12pt", "150%", "\"Archivo\", sans-serif"]);

        let longs = expand("font", "calc(1em + 2pt)/max(1em, 14pt) Arial");
        let values: Vec<&str> = longs.iter().map(|(_, value)| value.as_str()).collect();
        assert_eq!(values, ["normal", "normal", "calc(1em + 2pt)", "max(1em, 14pt)", "Arial"]);

        for shorthand in [
            "italic",
            "italic 12pt",
            "invalid 12pt Arial",
            "12pt / Arial",
            "12pt / -2 Arial",
            "12pt Arial,",
            "12pt \"unclosed",
            "italic oblique 12pt Arial",
            "1200 12pt Arial",
            "-12pt Arial",
            "calc(12pt + ) Arial",
            "12pt / calc(1 + 1pt) Arial",
        ] {
            assert!(expand("font", shorthand).is_empty(), "{shorthand}");
        }
    }

    #[test]
    fn indexed_selectors_match_the_same_elements_as_a_full_scan() {
        let (elements, _) = crate::dom::parse(
            "<main id='doc'><p class='note note active'>A</p><p id='same' class='note' lang='en'>B</p>
             <section id='same'><p data-pj-n0='' class='summary'>C</p></section></main>",
            crate::dom::MAXIMUM_ELEMENTS,
            false,
        )
        .expect("shallow markup");
        let index = ElementIndex::new(&elements);

        for source in [
            "*",
            "MAIN",
            "#same",
            ".note",
            ".note.active",
            ".absent",
            ".note > p",
            "#doc p",
            "main > .note",
            ".note + p",
            ".note + section p",
            "[lang|=en]",
            "P:first-child",
            "p[data-pj-n0]",
            "[class~=note]",
            "[id=same]",
        ] {
            let selector = simplecss::Selector::parse(source).expect("valid selector");
            let matches = |index| selector.matches(&Matched { index, elements: &elements });
            let from_index: Vec<_> =
                index.candidates(&selector).iter().copied().filter(|&i| matches(i)).collect();
            let full_scan: Vec<_> = (1..elements.len()).filter(|&i| matches(i)).collect();
            assert_eq!(from_index, full_scan, "{source}");
        }
    }
}
