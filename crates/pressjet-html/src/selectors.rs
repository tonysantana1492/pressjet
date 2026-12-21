//! Selectors simplecss does not read, rewritten into ones it does: structural pseudo-classes
//! become attributes the DOM is given, and `::before` and `::after` rules are set apart so their
//! `content` can be generated.

use crate::hash::{HashMap, HashMapExt};

use crate::css::{PROPERTY_COST, StyleBudget};
use crate::diagnostics::Diagnostics;
use crate::dom::Element;

/// Which siblings an `an+b` pseudo-class counts, and from which end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    Child,
    LastChild,
    OfType,
    LastOfType,
}

/// One `:nth-*(an+b)` the style sheets use; elements it matches get `data-pj-n<index>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nth {
    pub count: Count,
    pub a: i32,
    pub b: i32,
    /// Marks the elements it does not match: `:not(:first-child)` and the like.
    pub negated: bool,
}

/// The rules of a style sheet, by what they style.
#[derive(Default)]
pub struct Rewritten {
    pub element: String,
    pub before: String,
    pub after: String,
    pub footnote_call: String,
    pub footnote_marker: String,
    pub endnote_call: String,
    pub endnote_marker: String,
    pub marker: String,
    pub first_letter: String,
    pub first_line: String,
}

fn parse_nth(text: &str) -> Option<(i32, i32)> {
    let text: String =
        text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();

    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }

    match text.split_once('n') {
        None => Some((0, text.parse().ok()?)),
        Some((a, b)) => {
            let a = match a {
                "" | "+" => 1,
                "-" => -1,
                number => number.parse().ok()?,
            };
            let b = if b.is_empty() { 0 } else { b.trim_start_matches('+').parse().ok()? };

            Some((a, b))
        }
    }
}

/// The most distinct `:nth-*(an+b)` pseudo-classes, and the most distinct `:not(.class)` ones, the
/// style sheets of a document may use: each becomes an attribute on every element it marks.
pub const MAXIMUM_MARKERS: usize = 64;

/// Rewrites one selector; `None` when it uses something that cannot be matched, with `capped`
/// set when that is a structural pseudo-class past [`MAXIMUM_MARKERS`].
/// A `:has()` the style sheets use: the selectors it holds, each with whether it asks for a child
/// (`>`) rather than any descendant. The elements it matches carry `data-pj-has{index}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Has {
    pub relatives: Vec<(String, bool)>,
}

fn selector(
    text: &str,
    nths: &mut Vec<Nth>,
    excluded_classes: &mut Vec<String>,
    has: &mut Vec<Has>,
    capped: &mut bool,
) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.trim();

    if let Some(after) = rest.strip_prefix(":root") {
        out.push_str("html");
        rest = after;
    }

    while let Some(colon) = rest.find(':') {
        out.push_str(&rest[..colon]);

        let after = &rest[colon + 1..];
        let name: String =
            after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let mut consumed = name.len();
        let argument = if after[consumed..].starts_with('(') {
            let end = closing(&after[consumed..])?;
            let inside = after[consumed + 1..consumed + end].to_owned();

            consumed += end + 1;
            Some(inside)
        } else {
            None
        };
        let mut marker = |count: Count, a: i32, b: i32, negated: bool| -> Option<String> {
            let wanted = Nth { count, a, b, negated };
            let index = match nths.iter().position(|nth| *nth == wanted) {
                Some(index) => index,
                None if nths.len() < MAXIMUM_MARKERS => {
                    nths.push(wanted);
                    nths.len() - 1
                }
                None => {
                    *capped = true;
                    return None;
                }
            };

            Some(format!("[data-pj-n{index}]"))
        };
        let mut nth = |count: Count, argument: Option<&str>, negated: bool| -> Option<String> {
            let (a, b) = parse_nth(argument?)?;
            marker(count, a, b, negated)
        };

        let replacement = match name.as_str() {
            "first-child" => ":first-child".to_owned(),
            "last-child" => "[data-pj-last]".to_owned(),
            "only-child" => "[data-pj-only]".to_owned(),
            "empty" => format!("[{EMPTY}]"),
            "first-of-type" => "[data-pj-first-of-type]".to_owned(),
            "last-of-type" => "[data-pj-last-of-type]".to_owned(),
            "nth-child" => nth(Count::Child, argument.as_deref(), false)?,
            "nth-last-child" => nth(Count::LastChild, argument.as_deref(), false)?,
            "nth-of-type" => nth(Count::OfType, argument.as_deref(), false)?,
            "nth-last-of-type" => nth(Count::LastOfType, argument.as_deref(), false)?,
            // A structural pseudo-class negated: the elements it does not match are marked.
            "not" if argument.as_deref().is_some_and(|inner| inner.trim().starts_with(':')) => {
                let inner = argument.as_deref()?.trim().strip_prefix(':')?;
                let (name, rest) = inner.split_once('(').unwrap_or((inner, ""));
                let inside = rest.strip_suffix(')');
                match name.trim() {
                    "first-child" => nth(Count::Child, Some("1"), true)?,
                    "empty" => format!("[{FILLED}]"),
                    "last-child" => nth(Count::LastChild, Some("1"), true)?,
                    "first-of-type" => nth(Count::OfType, Some("1"), true)?,
                    "last-of-type" => nth(Count::LastOfType, Some("1"), true)?,
                    "nth-child" => nth(Count::Child, inside, true)?,
                    "nth-last-child" => nth(Count::LastChild, inside, true)?,
                    "nth-of-type" => nth(Count::OfType, inside, true)?,
                    "nth-last-of-type" => nth(Count::LastOfType, inside, true)?,
                    _ => return None,
                }
            }
            "not" => {
                let class = argument.as_deref()?.trim().strip_prefix('.')?;
                if class.is_empty()
                    || !class
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                {
                    return None;
                }
                let index = match excluded_classes.iter().position(|known| known == class) {
                    Some(index) => index,
                    None if excluded_classes.len() < MAXIMUM_MARKERS => {
                        excluded_classes.push(class.to_owned());
                        excluded_classes.len() - 1
                    }
                    None => {
                        *capped = true;
                        return None;
                    }
                };
                format!("[data-pj-not-class-{index}]")
            }
            "has" => {
                // Each selector inside is rewritten as a whole one is; a marker stands for the
                // elements with a child or descendant it matches.
                let mut relatives = Vec::new();
                for relative in selector_list(argument.as_deref()?) {
                    let relative = relative.trim();
                    let (child, relative) = match relative.strip_prefix('>') {
                        Some(rest) => (true, rest.trim()),
                        None => (false, relative),
                    };
                    if relative.is_empty() || relative.starts_with(['+', '~']) {
                        return None;
                    }
                    let rewritten = selector(relative, nths, excluded_classes, has, capped)?;
                    relatives.push((rewritten, child));
                }
                let wanted = Has { relatives };
                let index = match has.iter().position(|known| *known == wanted) {
                    Some(index) => index,
                    None if has.len() < MAXIMUM_MARKERS => {
                        has.push(wanted);
                        has.len() - 1
                    }
                    None => {
                        *capped = true;
                        return None;
                    }
                };
                format!("[data-pj-has{index}]")
            }
            "link" | "visited" => String::new(),
            _ => return None,
        };

        out.push_str(&replacement);
        rest = &after[consumed..];
    }

    out.push_str(rest);

    Some(out)
}

/// The index of the parenthesis that closes the one `text` starts with.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The most selectors one selector with `:is()` or `:where()` expands to.
const MAXIMUM_EXPANSION: usize = 32;

/// Expands `:is(a, b)` and `:where(a, b)` into one selector for each argument, as long as each
/// argument is a compound selector (no combinator). `None` when one is not, or the expansion is
/// too large. The arguments keep their own specificity, also under `:where()`.
fn expand_is(selector: &str) -> Option<Vec<String>> {
    let mut done = Vec::new();
    let mut pending = vec![selector.to_owned()];
    while let Some(current) = pending.pop() {
        let found = [":is(", ":where("]
            .iter()
            .filter_map(|name| current.find(name).map(|at| (at, name.len())))
            .min();
        let Some((at, length)) = found else {
            done.push(current);
            continue;
        };
        let open = at + length - 1;
        let close = open + closing(&current[open..])?;
        for alternative in selector_list(&current[open + 1..close]) {
            let alternative = alternative.trim();
            if alternative.is_empty()
                || alternative.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
            {
                return None;
            }
            pending.push(format!("{}{alternative}{}", &current[..at], &current[close + 1..]));
        }
        if done.len() + pending.len() > MAXIMUM_EXPANSION {
            return None;
        }
    }
    done.reverse();
    Some(done)
}

/// Splits a selector list at its top-level commas.
pub(super) fn selector_list(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = 0;

    for (index, character) in text.char_indices() {
        match character {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }

    parts.push(&text[start..]);
    parts
}

/// Rewrites the ordinary rules of a style sheet (at-rules already removed).
pub fn rewrite(
    rules: &str,
    nths: &mut Vec<Nth>,
    excluded_classes: &mut Vec<String>,
    has: &mut Vec<Has>,
    diagnostics: &mut Diagnostics,
) -> Rewritten {
    let mut rewritten = Rewritten::default();
    let mut rest = rules;
    let mut line = 0;

    while let Some(open) = rest.find('{') {
        let prelude = &rest[..open];
        let close = rest[open..].find('}').map_or(rest.len(), |close| open + close);
        let block = &rest[open..(close + 1).min(rest.len())];

        rest = &rest[(close + 1).min(rest.len())..];

        let offset = line
            + prelude[..prelude.len() - prelude.trim_start().len()].matches('\n').count() as u32;
        line += (prelude.matches('\n').count() + block.matches('\n').count()) as u32;
        let mut groups: [Vec<String>; 10] = Default::default();

        for part in selector_list(prelude) {
            let part = part.trim();

            if part.is_empty() {
                continue;
            }

            let lower = part.to_ascii_lowercase();
            if !lower.contains(['(', '['])
                && let Some(kind) =
                    [":hover", ":focus-visible", ":focus-within", ":focus", "::-moz-", "::-webkit-"]
                        .into_iter()
                        .find(|kind| lower.contains(kind))
            {
                diagnostics.inactive(kind, offset);
                continue;
            }
            let (base, bucket) = [
                ("::before", 1),
                (":before", 1),
                ("::after", 2),
                (":after", 2),
                ("::footnote-call", 3),
                ("::footnote-marker", 4),
                ("::endnote-call", 5),
                ("::endnote-marker", 6),
                ("::marker", 7),
                ("::first-letter", 8),
                (":first-letter", 8),
                ("::first-line", 9),
                (":first-line", 9),
            ]
            .iter()
            .find_map(|(suffix, bucket)| part.strip_suffix(suffix).map(|base| (base, *bucket)))
            .unwrap_or((part, 0));
            let base = if base.is_empty() || base.ends_with(' ') {
                format!("{base}*")
            } else {
                base.to_owned()
            };

            let mut capped = false;
            let expanded = if base.contains(":is(") || base.contains(":where(") {
                expand_is(&base)
            } else {
                Some(vec![base])
            };
            let rewritten = expanded.and_then(|selectors| {
                selectors
                    .iter()
                    .map(|base| selector(base, nths, excluded_classes, has, &mut capped))
                    .collect::<Option<Vec<_>>>()
            });

            match rewritten {
                Some(selectors) => groups[bucket].extend(selectors),
                None if capped => diagnostics.warn(
                    "ignored_css",
                    format!(
                        "the style sheets use more than {MAXIMUM_MARKERS} different :nth-* or :not() pseudo-classes; the rules past them are ignored"
                    ),
                    "Use fewer different :nth-child(), :nth-of-type() and :not(.class) selectors, or classes instead.",
                ),
                None => diagnostics.warn(
                    "ignored_css",
                    format!("the selector {} is not supported; its rule is ignored", part.chars().take(60).collect::<String>()),
                    "Use type, class, id, attribute, descendant and child selectors, and the structural pseudo-classes.",
                ),
            }
        }

        let targets = [
            &mut rewritten.element,
            &mut rewritten.before,
            &mut rewritten.after,
            &mut rewritten.footnote_call,
            &mut rewritten.footnote_marker,
            &mut rewritten.endnote_call,
            &mut rewritten.endnote_marker,
            &mut rewritten.marker,
            &mut rewritten.first_letter,
            &mut rewritten.first_line,
        ];

        for (selectors, target) in groups.iter().zip(targets) {
            if !selectors.is_empty() {
                target.push_str(&selectors.join(", "));
                target.push_str(block);
                target.push('\n');
            }
        }
    }

    rewritten
}

/// Whether position `index` (from 1) matches `an+b`.
fn matches(a: i32, b: i32, index: i32) -> bool {
    if a == 0 {
        return index == b;
    }

    let steps = index - b;

    steps % a == 0 && steps / a >= 0
}

/// Gives every element the attributes its structural pseudo-classes stand for, in one pass over
/// the children of each element.
/// Each attribute added is charged to the budget; once it is spent marking stops, and the caller
/// refuses the document.
/// Gives each element the `:has()` markers it matches: one of its children, or, for a selector
/// without `>`, one of its descendants, matches a selector the `:has()` holds. Called after the
/// structural markers, which those selectors may name, are set.
pub fn mark_has(elements: &mut [Element], has: &[Has], budget: &mut StyleBudget) {
    for (index, rule) in has.iter().enumerate() {
        let mut found = vec![false; elements.len()];
        for (relative, child) in &rule.relatives {
            let Some(matched) = crate::css::matching(relative, elements) else { continue };
            for (element, matches) in matched.into_iter().enumerate() {
                if !matches {
                    continue;
                }
                let mut ancestor = elements[element].parent;
                while let Some(parent) = ancestor {
                    if found[parent] && !child {
                        break;
                    }
                    found[parent] = true;
                    if *child {
                        break;
                    }
                    ancestor = elements[parent].parent;
                }
            }
        }
        let name = format!("data-pj-has{index}");
        for (element, matched) in elements.iter_mut().zip(found) {
            if matched {
                if budget.spent() {
                    return;
                }
                budget.charge(PROPERTY_COST + name.len());
                element.attributes.push((name.clone(), String::new()));
            }
        }
    }
}

/// The markers `:empty` and `:not(:empty)` are rewritten to.
pub const EMPTY: &str = "data-pj-empty";
pub const FILLED: &str = "data-pj-filled";

/// Marks each element as empty, with no element or text in it, not even a space, or as filled.
/// Called only when a rule asks, since every element takes a marker.
pub fn mark_empty(elements: &mut [Element], budget: &mut StyleBudget) {
    for element in elements.iter_mut().filter(|element| !element.name.is_empty()) {
        if budget.spent() {
            return;
        }
        let name = if element.children.is_empty() { EMPTY } else { FILLED };
        budget.charge(PROPERTY_COST + name.len());
        element.attributes.push((name.to_owned(), String::new()));
    }
}

pub fn mark(
    elements: &mut [Element],
    nths: &[Nth],
    excluded_classes: &[String],
    budget: &mut StyleBudget,
) {
    for (index, class) in excluded_classes.iter().enumerate() {
        for element in elements.iter_mut().filter(|element| !element.name.is_empty()) {
            if budget.spent() {
                return;
            }
            let has_class = element
                .attribute("class")
                .is_some_and(|classes| classes.split(' ').any(|known| known == class));
            if !has_class {
                let name = format!("data-pj-not-class-{index}");

                budget.charge(PROPERTY_COST + name.len());
                element.attributes.push((name, String::new()));
            }
        }
    }

    // Reused for every parent: its element children, and for each child the number of its
    // type among them, its place among those, and how many there are.
    let mut children: Vec<usize> = Vec::new();
    let mut types: Vec<usize> = Vec::new();
    let mut totals: Vec<i32> = Vec::new();
    let mut seen: Vec<i32> = Vec::new();

    for parent in 0..elements.len() {
        children.clear();
        children.extend(elements[parent].children.iter().filter_map(|child| match child {
            crate::dom::Child::Element(index) => Some(*index),
            crate::dom::Child::Text(_) => None,
        }));
        if children.is_empty() {
            continue;
        }

        // One pass numbers the types in order of appearance and counts each.
        types.clear();
        totals.clear();
        {
            let mut numbers: HashMap<&str, usize> = HashMap::new();

            for &child in &children {
                crate::work::add(1);
                let next = totals.len();
                let number = *numbers.entry(elements[child].name.as_str()).or_insert(next);

                if number == next {
                    totals.push(0);
                }
                totals[number] += 1;
                types.push(number);
            }
        }
        seen.clear();
        seen.resize(totals.len(), 0);

        let count = children.len() as i32;

        for (position, (&child, &number)) in children.iter().zip(&types).enumerate() {
            let position = position as i32 + 1;

            crate::work::add(1);
            seen[number] += 1;

            let type_position = seen[number];
            let type_count = totals[number];
            let mut added = Vec::new();

            if position == count {
                added.push("data-pj-last".to_owned());
            }

            if count == 1 {
                added.push("data-pj-only".to_owned());
            }

            if type_position == 1 {
                added.push("data-pj-first-of-type".to_owned());
            }

            if type_position == type_count {
                added.push("data-pj-last-of-type".to_owned());
            }

            for (index, nth) in nths.iter().enumerate() {
                let place = match nth.count {
                    Count::Child => position,
                    Count::LastChild => count - position + 1,
                    Count::OfType => type_position,
                    Count::LastOfType => type_count - type_position + 1,
                };

                if matches(nth.a, nth.b, place) != nth.negated {
                    added.push(format!("data-pj-n{index}"));
                }
            }

            budget.charge(added.iter().map(|name| PROPERTY_COST + name.len()).sum());
            if budget.spent() {
                return;
            }
            elements[child].attributes.extend(added.into_iter().map(|name| (name, String::new())));
        }
    }
}

/// The first implementation of [`mark`], which counts the siblings of the same type anew for
/// every child; kept to check that the one-pass version marks the same.
#[cfg(test)]
fn mark_quadratic(elements: &mut [Element], nths: &[Nth], excluded_classes: &[String]) {
    for (index, class) in excluded_classes.iter().enumerate() {
        for element in elements.iter_mut().filter(|element| !element.name.is_empty()) {
            let has_class = element
                .attribute("class")
                .is_some_and(|classes| classes.split(' ').any(|known| known == class));
            if !has_class {
                element.attributes.push((format!("data-pj-not-class-{index}"), String::new()));
            }
        }
    }

    for parent in 0..elements.len() {
        let children: Vec<usize> = elements[parent]
            .children
            .iter()
            .filter_map(|child| match child {
                crate::dom::Child::Element(index) => Some(*index),
                crate::dom::Child::Text(_) => None,
            })
            .collect();
        let count = children.len() as i32;

        for (position, child) in children.iter().enumerate() {
            let position = position as i32 + 1;
            let name = elements[*child].name.clone();
            let same: Vec<usize> =
                children.iter().copied().filter(|other| elements[*other].name == name).collect();
            let type_position =
                same.iter().position(|other| other == child).unwrap_or(0) as i32 + 1;
            let types = same.len() as i32;
            let mut added = Vec::new();

            if position == count {
                added.push("data-pj-last".to_owned());
            }

            if count == 1 {
                added.push("data-pj-only".to_owned());
            }

            if type_position == 1 {
                added.push("data-pj-first-of-type".to_owned());
            }

            if type_position == types {
                added.push("data-pj-last-of-type".to_owned());
            }

            for (index, nth) in nths.iter().enumerate() {
                let place = match nth.count {
                    Count::Child => position,
                    Count::LastChild => count - position + 1,
                    Count::OfType => type_position,
                    Count::LastOfType => types - type_position + 1,
                };

                if matches(nth.a, nth.b, place) != nth.negated {
                    added.push(format!("data-pj-n{index}"));
                }
            }

            elements[*child].attributes.extend(added.into_iter().map(|name| (name, String::new())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Count, Nth, mark, mark_quadratic};
    use crate::dom::{MAXIMUM_ELEMENTS, parse};

    #[test]
    fn marking_matches_the_quadratic_implementation() {
        let tags = ["p", "span", "b", "div", "p", "li", "span", "p"];
        let siblings: String = (0..2_000)
            .map(|number| {
                let tag = tags[number * 7 % tags.len()];
                let class = ["x", "y", "x z", ""][number % 4];
                let text = if number % 3 == 0 { " text " } else { "" };

                format!("<{tag} class='{class}'><i>a</i><i>b</i></{tag}>{text}")
            })
            .collect();
        let (elements, _) =
            parse(&format!("<body><section>{siblings}</section>"), MAXIMUM_ELEMENTS, false)
                .expect("parses");
        let mut nths = Vec::new();

        for count in [Count::Child, Count::LastChild, Count::OfType, Count::LastOfType] {
            for (a, b) in [(0, 1), (0, 3), (2, 1), (2, 0), (-1, 3), (3, -1), (1, 5)] {
                for negated in [false, true] {
                    nths.push(Nth { count, a, b, negated });
                }
            }
        }
        let classes = ["x".to_owned(), "z".to_owned()];
        let (mut linear, mut quadratic) = (elements.clone(), elements);

        mark(&mut linear, &nths, &classes, &mut crate::css::StyleBudget::new(usize::MAX));
        mark_quadratic(&mut quadratic, &nths, &classes);

        assert!(linear.len() > 6_000);
        for (linear, quadratic) in linear.iter().zip(&quadratic) {
            assert_eq!(linear.attributes, quadratic.attributes, "<{}>", linear.name);
        }
    }
}
