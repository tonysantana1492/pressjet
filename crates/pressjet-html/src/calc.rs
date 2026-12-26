//! `calc()` in the lengths of a box, worked out before the document is built.
//!
//! The native style takes points or a percentage, not a sum of both. A calculation that comes to
//! one of them is written as it; one that mixes them is worked out where the width its
//! percentages are a share of follows from the page's, as it does for most of a document's boxes.
//! Any other is left out, so that nothing after this takes the box for one with a size, and
//! reported.

use std::collections::HashMap;

use crate::build::{Computed, is_in_flow};
use crate::columns;
use crate::css::{self, Length};
use crate::diagnostics::Diagnostics;
use crate::dom::Element;
use crate::margins::content_width;

/// The deepest a calculation may nest parentheses; none in use comes near it.
const DEEPEST: usize = 32;

/// The longest calculation read, in bytes: it bounds the work of a document that has a different
/// one on every element. None in use comes near it.
const LONGEST: usize = 1024;

/// The properties read, with whether a percentage is a share of the containing block's width
/// (and not its height), and whether a negative result counts as zero.
const PROPERTIES: [(&str, bool, bool); 18] = [
    ("width", true, true),
    ("min-width", true, true),
    ("max-width", true, true),
    ("height", false, true),
    ("min-height", false, true),
    ("max-height", false, true),
    ("margin-top", true, false),
    ("margin-right", true, false),
    ("margin-bottom", true, false),
    ("margin-left", true, false),
    ("padding-top", true, true),
    ("padding-right", true, true),
    ("padding-bottom", true, true),
    ("padding-left", true, true),
    ("left", true, false),
    ("right", true, false),
    ("top", false, false),
    ("bottom", false, false),
];

/// A length as a sum of points, font sizes and a percentage, so that a calculation is read once
/// for all the elements that have it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sum {
    points: f32,
    em: f32,
    percent: f32,
}

impl Sum {
    /// The points and the percentage in an element of this font size.
    fn at(self, font_size: f32) -> Option<(f32, f32)> {
        let points = self.points + self.em * font_size;
        (points.is_finite() && self.percent.is_finite()).then_some((points, self.percent))
    }
}

/// What a calculation comes to: a length, or a plain number.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Amount {
    Number(f32),
    Length(Sum),
}

impl Amount {
    fn add(self, other: Self, sign: f32) -> Option<Self> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Some(Self::Number(a + sign * b)),
            (Self::Length(a), Self::Length(b)) => Some(Self::Length(Sum {
                points: a.points + sign * b.points,
                em: a.em + sign * b.em,
                percent: a.percent + sign * b.percent,
            })),
            _ => None,
        }
    }

    fn times(self, other: Self) -> Option<Self> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Some(Self::Number(a * b)),
            (Self::Length(sum), Self::Number(by)) | (Self::Number(by), Self::Length(sum)) => {
                Some(Self::Length(Sum {
                    points: sum.points * by,
                    em: sum.em * by,
                    percent: sum.percent * by,
                }))
            }
            _ => None,
        }
    }
}

struct Reader<'a> {
    rest: &'a str,
    root_size: f32,
    depth: usize,
}

impl Reader<'_> {
    fn skip_space(&mut self) -> bool {
        let trimmed = self.rest.trim_start();
        let skipped = trimmed.len() < self.rest.len();
        self.rest = trimmed;
        skipped
    }

    /// Products added and subtracted; CSS asks for white space around the sign.
    fn sum(&mut self) -> Option<Amount> {
        let mut total = self.product()?;
        loop {
            let spaced = self.skip_space();
            let sign = match self.rest.as_bytes().first() {
                Some(b'+') => 1.0,
                Some(b'-') => -1.0,
                _ => return Some(total),
            };
            self.rest = &self.rest[1..];
            if !spaced || !self.skip_space() {
                return None;
            }
            total = total.add(self.product()?, sign)?;
        }
    }

    fn product(&mut self) -> Option<Amount> {
        let mut total = self.value()?;
        loop {
            let before = self.rest;
            self.skip_space();
            match self.rest.as_bytes().first() {
                Some(b'*') => {
                    self.rest = &self.rest[1..];
                    total = total.times(self.value()?)?;
                }
                Some(b'/') => {
                    self.rest = &self.rest[1..];
                    let Amount::Number(by) = self.value()? else { return None };
                    if by == 0.0 {
                        return None;
                    }
                    total = total.times(Amount::Number(1.0 / by))?;
                }
                _ => {
                    self.rest = before;
                    return Some(total);
                }
            }
        }
    }

    fn value(&mut self) -> Option<Amount> {
        self.skip_space();
        if let Some(inside) =
            self.rest.strip_prefix("calc(").or_else(|| self.rest.strip_prefix('('))
        {
            if self.depth == DEEPEST {
                return None;
            }
            self.depth += 1;
            self.rest = inside;
            let amount = self.sum()?;
            self.skip_space();
            self.rest = self.rest.strip_prefix(')')?;
            self.depth -= 1;
            return Some(amount);
        }
        let end = self
            .rest
            .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '*' | '/' | ','))
            .unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        // A bare 0 is a number here, not a length.
        if let Ok(number) = word.parse::<f32>() {
            return number.is_finite().then_some(Amount::Number(number));
        }
        // A length grows evenly with the font size: read at none and at one point of it.
        let sum = |points, em, percent| Some(Amount::Length(Sum { points, em, percent }));
        match css::length(word, 0.0, self.root_size)? {
            Length::Percent(percent) => sum(0.0, 0.0, percent),
            Length::Points(points) if word.ends_with(['m', 'x', 'h']) => {
                match css::length(word, 1.0, self.root_size)? {
                    Length::Points(at_one) => sum(points, at_one - points, 0.0),
                    _ => None,
                }
            }
            Length::Points(points) => sum(points, 0.0, 0.0),
            Length::Auto => None,
        }
    }
}

/// The length a `calc()` adds up to; `None` when it is no length, or is written with something
/// this does not read.
fn evaluate(value: &str, root_size: f32) -> Option<Sum> {
    let value = value.trim();
    if value.len() > LONGEST {
        return None;
    }
    let value = value.to_ascii_lowercase();
    let mut reader = Reader { rest: &value, root_size, depth: 0 };
    match reader.value()? {
        Amount::Length(sum) if reader.rest.trim().is_empty() => Some(sum),
        _ => None,
    }
}

/// A calculation as a warning names it.
fn shorten(value: &str) -> String {
    match value.char_indices().nth(120) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_owned(),
    }
}

fn is_calculation(value: &str) -> bool {
    value.trim_start().get(..5).is_some_and(|start| start.eq_ignore_ascii_case("calc("))
}

/// Writes each `calc()` of a box's lengths as points or a percentage. `page_width` is the width
/// of the page's content where every page has the same.
pub fn resolve(
    elements: &[Element],
    computed: &mut [Computed],
    page_width: Option<f32>,
    root_size: f32,
    diagnostics: &mut Diagnostics,
) {
    if !computed.iter().any(|style| {
        PROPERTIES.iter().any(|(name, ..)| style.get(name).is_some_and(is_calculation))
    }) {
        return;
    }

    let mut read: HashMap<String, Option<Sum>> = HashMap::new();
    // The width the percentages of an element's children are a share of, where it is known.
    let mut inside: Vec<Option<f32>> = vec![None; elements.len()];
    for index in 0..elements.len() {
        let parent = elements[index].parent;
        let in_flow = is_in_flow(&computed[index]);
        let basis = match parent.and_then(|parent| inside[parent]) {
            // A box out of the flow takes its shares of a positioned ancestor.
            Some(basis) => in_flow.then_some(basis),
            None if elements[index].name == "html" => page_width,
            None => None,
        };

        for (name, across, positive) in PROPERTIES {
            let style = &computed[index];
            let Some(value) = style.get(name).filter(|value| is_calculation(value)) else {
                continue;
            };
            let sum = match read.get(value) {
                Some(sum) => *sum,
                None => {
                    let sum = evaluate(value, root_size);
                    read.insert(value.to_owned(), sum);
                    sum
                }
            };
            let amount = sum.and_then(|sum| sum.at(style.font_size));
            let least = |amount: f32| if positive { amount.max(0.0) } else { amount };
            let written = match (amount, basis.filter(|_| across)) {
                (Some((points, 0.0)), _) => Some(format!("{}pt", least(points))),
                (Some((0.0, percent)), _) => Some(format!("{}%", least(percent))),
                (Some((points, percent)), Some(basis)) => {
                    Some(format!("{}pt", least(points + basis * percent / 100.0)))
                }
                _ => None,
            };
            let ignored = written.is_none().then(|| format!("{name}: {}", shorten(value)));
            let values = &mut computed[index].values;
            match written {
                Some(written) => {
                    values.insert(name.to_owned(), written);
                }
                None => {
                    values.remove(name);
                }
            }
            if let Some(declaration) = ignored {
                diagnostics.warn(
                    "ignored_css",
                    format!(
                        "the declaration {declaration} is not supported in print and is ignored"
                    ),
                    "Write it as one length or percentage, or put the box in a block whose \
                     width follows from the page's.",
                );
            }
        }

        inside[index] = basis.and_then(|basis| {
            let style = &computed[index];
            let holds = |display: &str| {
                matches!(display, "block" | "list-item" | "flow-root" | "inline" | "inline-block")
            };
            let stacks = parent.is_none_or(|parent| holds(computed[parent].display()));
            let floats = style.get("float").is_some_and(|float| float != "none");
            if columns::is_container(&elements[index], style) {
                return None;
            }
            match style.display() {
                // An inline box is no containing block: its content's is the block around it.
                "inline" | "contents" if !floats => Some(basis),
                "block" | "list-item" | "flow-root" | "flex" if stacks && !floats => {
                    limited_width(style, basis, root_size)
                }
                // A box as wide as its content gives no width, unless it states one.
                "block" | "flow-root" | "flex" | "inline-block" | "inline-flex"
                    if stacks && style.get("width").is_some_and(|width| width != "auto") =>
                {
                    limited_width(style, basis, root_size)
                }
                _ => None,
            }
        });
    }
}

/// The width of a box's content, where no least or largest width can change it.
fn limited_width(style: &Computed, basis: f32, root_size: f32) -> Option<f32> {
    let unset = |name: &str| {
        style.get(name).is_none_or(|value| matches!(value, "none" | "auto" | "0" | "0pt" | "0px"))
    };
    (unset("min-width") && unset("max-width"))
        .then(|| content_width(style, basis, root_size))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::evaluate;

    #[test]
    fn a_calculation_adds_up_to_points_and_a_percentage() {
        let of = |value: &str| evaluate(value, 12.0)?.at(10.0);

        assert_eq!(of("calc(100% - 1pt)"), Some((-1.0, 100.0)));
        assert_eq!(of("calc(50% + 0px)"), Some((0.0, 50.0)));
        assert_eq!(of("CALC(2 * (1em + 20px) / 4)"), Some((12.5, 0.0)));
        assert_eq!(of("calc((100% - 20px) / 2)"), Some((-7.5, 50.0)));
        assert_eq!(of("calc(calc(1rem) - -3pt)"), Some((15.0, 0.0)));
        assert_eq!(of("calc(1em + 1ex + 1ch - 1cm + 1cm)"), Some((20.0, 0.0)));
        for refused in [
            "calc(1px+2px)",
            "calc(1px +2px)",
            "calc(1 + 2px)",
            "calc(1px * 2px)",
            "calc(1px / 0)",
            "calc(1px / 2px)",
            "calc(3)",
            "calc(1px",
            "calc(1px) 2px",
            "calc(min(1px, 2px))",
            "calc()",
        ] {
            assert_eq!(of(refused), None, "{refused}");
        }
        let deep = format!("calc({}1px{})", "(".repeat(5000), ")".repeat(5000));
        assert_eq!(of(&deep), None);
        assert_eq!(of(&format!("calc(1px{})", " + 1px".repeat(100))), Some((75.75, 0.0)));
        assert_eq!(of(&format!("calc(1px{})", " + 1px".repeat(1000))), None);
    }
}
