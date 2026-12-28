//! Counters created by elements. The engine resolves physical page numbers after pagination.
use crate::hash::{HashMap, HashMapExt, HashSet};

use crate::build::Computed;
use crate::css::{Declared, StyleBudget};
use crate::diagnostics::Diagnostics;
use crate::dom::{Child, Element};
use crate::paged;

const OPERATIONS: [(&str, i32); 3] =
    [("counter-reset", 0), ("counter-increment", 1), ("counter-set", 0)];

type Requests = HashMap<usize, HashSet<String>>;
type Values = HashMap<String, Vec<i32>>;

#[derive(Default)]
pub(crate) struct Counters {
    before: HashMap<usize, Values>,
    after: HashMap<usize, Values>,
    targets: HashMap<usize, Values>,
    ids: HashMap<String, usize>,
}

enum Query {
    Local,
    Target(String),
}

struct Format<'a> {
    query: Query,
    name: &'a str,
    separator: Option<String>,
    style: &'a str,
}

fn format_call<'a>(token: &'a str, element: &Element) -> Option<Format<'a>> {
    let (function, target, plural) = [
        ("counter", false, false),
        ("counters", false, true),
        ("target-counter", true, false),
        ("target-counters", true, true),
    ]
    .into_iter()
    .find(|(function, _, _)| paged::function(token, function).is_some())?;
    let mut args = paged::arguments(paged::function(token, function)?);
    let query =
        if target { Query::Target(paged::target_id(args.next()?, element)?) } else { Query::Local };
    let name = args.next()?;
    if !paged::name(name) || matches!(name, "page" | "pages") {
        return None;
    }
    let separator = if plural { Some(paged::literal(args.next()?)?) } else { None };
    let style = args.next().unwrap_or("decimal");
    if args.next().is_some() || crate::css::list_marker(style).is_none() {
        return None;
    }
    Some(Format { query, name, separator, style })
}

pub(crate) fn format_number(number: i32, style: &str) -> Option<String> {
    if style == "decimal-leading-zero" {
        return Some(format!("{number:02}"));
    }
    if style == "decimal" || number <= 0 || (style.ends_with("roman") && number > 3999) {
        return Some(number.to_string());
    }
    let format = crate::css::list_marker(style)?;
    let mut value = format(usize::try_from(number).ok()?);
    value.pop();
    Some(value)
}

impl Counters {
    pub(crate) fn collect(
        elements: &[Element],
        styles: &[Computed],
        [before, marker, after]: [&[crate::css::Shared<Declared>]; 3],
        budget: &mut StyleBudget,
        diagnostics: &mut Diagnostics,
    ) -> Self {
        let ordinals = std::cell::OnceCell::new();
        let mut counters = Self::default();
        let mut local_before = Requests::new();
        let mut local_after = Requests::new();
        let mut requested_ids: HashMap<String, HashSet<String>> = HashMap::new();
        for (declarations, end) in [(before, false), (marker, false), (after, true)] {
            let local = if end { &mut local_after } else { &mut local_before };
            for (index, props) in declarations.iter().enumerate() {
                let Some(content) =
                    props.get("content").filter(|content| content.value.contains("counter"))
                else {
                    continue;
                };
                for item in paged::tokens(&content.value) {
                    let Some(format) = format_call(item, &elements[index]) else { continue };
                    if !charge(budget, format.name.len()) {
                        return counters;
                    }
                    if format.name == "list-item" {
                        ordinals
                            .get_or_init(|| crate::build::list_sequence(elements, styles, true));
                    }
                    match format.query {
                        Query::Local => {
                            local.entry(index).or_default().insert(format.name.to_owned());
                        }
                        Query::Target(id) => {
                            requested_ids.entry(id).or_default().insert(format.name.to_owned());
                        }
                    }
                }
            }
        }

        let mut targets = Requests::new();
        if !requested_ids.is_empty() {
            for (index, element) in elements.iter().enumerate() {
                if let Some(id) = element.attribute("id")
                    && let Some(names) = requested_ids.remove(id)
                {
                    counters.ids.insert(id.to_owned(), index);
                    targets.insert(index, names);
                }
            }
        }

        if local_before.is_empty() && local_after.is_empty() && targets.is_empty() {
            return counters;
        }
        let mut state = Traversal {
            elements,
            styles,
            ordinals: ordinals.get().map(Vec::as_slice),
            local_before,
            local_after,
            targets,
            active: HashMap::new(),
            scopes: Vec::new(),
            counters: &mut counters,
            budget,
            diagnostics,
        };
        for (index, element) in elements.iter().enumerate() {
            if element.parent.is_none() {
                state.walk(index, 0);
            }
        }
        counters
    }

    pub(crate) fn render(
        &self,
        token: &str,
        element: &Element,
        index: usize,
        after: bool,
    ) -> Option<String> {
        let format = format_call(token, element)?;
        let values = match format.query {
            Query::Local => (if after { &self.after } else { &self.before }).get(&index)?,
            Query::Target(id) => self.targets.get(self.ids.get(&id)?)?,
        };
        let values = values.get(format.name).map_or(&[0][..], Vec::as_slice);
        if let Some(separator) = format.separator {
            values
                .iter()
                .map(|&value| format_number(value, format.style))
                .collect::<Option<Vec<_>>>()
                .map(|values| values.join(&separator))
        } else {
            format_number(*values.last()?, format.style)
        }
    }
}

struct Traversal<'a> {
    elements: &'a [Element],
    styles: &'a [Computed],
    ordinals: Option<&'a [i32]>,
    local_before: Requests,
    local_after: Requests,
    targets: Requests,
    active: HashMap<String, Vec<(usize, i32)>>,
    scopes: Vec<Vec<String>>,
    counters: &'a mut Counters,
    budget: &'a mut StyleBudget,
    diagnostics: &'a mut Diagnostics,
}

impl Traversal<'_> {
    fn walk(&mut self, index: usize, depth: usize) {
        if self.budget.spent() || self.styles[index].get("display") == Some("none") {
            return;
        }

        while self.scopes.len() <= depth {
            self.scopes.push(Vec::new());
        }
        // Use the generated sequence. A nested list appends a level until its
        // parent goes out of scope, just like a nested author counter reset.
        if let Some(numbers) = self.ordinals
            && self.styles[index].display() == "list-item"
        {
            let stack = self.active.entry("list-item".into()).or_default();
            if let Some(top) = stack.last_mut().filter(|top| top.0 == depth) {
                top.1 = numbers[index];
            } else {
                stack.push((depth, numbers[index]));
                self.scopes[depth].push("list-item".into());
            }
        }
        for (operation, default) in OPERATIONS {
            let Some(value) = self.styles[index].get(operation) else { continue };
            let Some(entries) = entries(value, default) else {
                self.diagnostics.warn(
                    "ignored_css",
                    format!("invalid {operation} value"),
                    "Use counter names with optional integer values.",
                );
                continue;
            };
            for (name, value) in entries {
                // The list ordinal already includes the container reset and each
                // item's set/increment. Do not create a second level for the reset.
                if name == "list-item" && self.ordinals.is_some()
                    && (self.styles[index].display() == "list-item"
                        || self.elements[index].children.iter().any(|child| {
                            matches!(*child, Child::Element(i) if self.styles[i].display() == "list-item")
                        }))
                {
                    continue;
                }
                if !charge(self.budget, name.len()) {
                    return;
                }
                let stack = self.active.entry(name.to_owned()).or_default();
                if operation == "counter-reset" || stack.is_empty() {
                    if let Some(top) = stack.last_mut().filter(|top| top.0 == depth) {
                        top.1 = value;
                    } else {
                        stack.push((depth, value));
                        self.scopes[depth].push(name.to_owned());
                    }
                } else if let Some(top) = stack.last_mut() {
                    top.1 = if operation == "counter-increment" {
                        top.1.saturating_add(value)
                    } else {
                        value
                    };
                }
            }
        }

        if let Some(values) =
            Self::snapshot(&self.active, &mut self.local_before, index, self.budget)
        {
            self.counters.before.insert(index, values);
        }
        if let Some(values) = Self::snapshot(&self.active, &mut self.targets, index, self.budget) {
            self.counters.targets.insert(index, values);
        }

        for child in &self.elements[index].children {
            if let Child::Element(child) = *child {
                self.walk(child, depth + 1);
            }
        }

        if let Some(values) =
            Self::snapshot(&self.active, &mut self.local_after, index, self.budget)
        {
            self.counters.after.insert(index, values);
        }
        // Descendant resets leave scope here. This node's counters stay active for siblings.
        if self.scopes.len() > depth + 1 {
            let names = self.scopes.pop().expect("the child scope exists");
            for name in names {
                if let Some(stack) = self.active.get_mut(&name) {
                    stack.pop();
                }
            }
        }
    }

    fn snapshot(
        active: &HashMap<String, Vec<(usize, i32)>>,
        requests: &mut Requests,
        index: usize,
        budget: &mut StyleBudget,
    ) -> Option<Values> {
        Some(
            requests
                .remove(&index)?
                .into_iter()
                .map(|name| {
                    let levels = active.get(&name).map_or(&[][..], Vec::as_slice);
                    charge(budget, name.len() + 32 * levels.len())
                        .then(|| (name, levels.iter().map(|(_, value)| *value).collect::<Vec<_>>()))
                })
                .filter_map(|values| {
                    values.map(
                        |(name, levels)| {
                            if levels.is_empty() { (name, vec![0]) } else { (name, levels) }
                        },
                    )
                })
                .collect(),
        )
    }
}

/// Read the built-in counter with the same grammar as custom counters. The
/// ordinal pass applies these operations once for both native and CSS labels.
pub(crate) fn list_value(style: &Computed, operation: &str) -> Option<i32> {
    let increment = operation == "counter-increment";
    entries(style.get(operation)?, i32::from(increment))?
        .into_iter()
        .filter_map(|(name, value)| (name == "list-item").then_some(value))
        .reduce(|a, b| if increment { a.saturating_add(b) } else { b })
}

fn entries(value: &str, default: i32) -> Option<Vec<(&str, i32)>> {
    if value == "none" {
        return Some(Vec::new());
    }
    let mut parts = value.split_whitespace().peekable();
    let mut entries = Vec::new();
    while let Some(name) = parts.next() {
        if !paged::name(name) || matches!(name, "none" | "page" | "pages") || entries.len() >= 64 {
            return None;
        }
        let value = if let Some(number) = parts.peek().and_then(|number| number.parse::<i32>().ok())
        {
            parts.next();
            number
        } else {
            default
        };
        entries.push((name, value));
    }
    Some(entries)
}

fn charge(budget: &mut StyleBudget, bytes: usize) -> bool {
    budget.charge(64 + bytes);
    !budget.spent()
}
