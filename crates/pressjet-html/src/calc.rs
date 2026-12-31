//! `calc()`, `min()`, `max()` and `clamp()` in the lengths of a box, worked out before the
//! document is built.
//!
//! The native style takes points or a percentage, not a sum of both. A calculation that comes to
//! one of them is written as it; one that mixes them is worked out where the width its
//! percentages are a share of follows from the page's, as it does for most of a document's boxes.
//! Any other is left out, so that nothing after this takes the box for one with a size, and
//! reported.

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
const PROPERTIES: [(&str, bool, bool); 26] = [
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
    ("text-indent", true, false),
    ("border-top-width", false, true),
    ("border-right-width", false, true),
    ("border-bottom-width", false, true),
    ("border-left-width", false, true),
    ("flex-basis", true, true),
    ("row-gap", false, true),
    ("column-gap", true, true),
];

/// A length as a sum of points and a percentage.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sum {
    points: f32,
    percent: f32,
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
                percent: a.percent + sign * b.percent,
            })),
            _ => None,
        }
    }

    fn times(self, other: Self) -> Option<Self> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => Some(Self::Number(a * b)),
            (Self::Length(sum), Self::Number(by)) | (Self::Number(by), Self::Length(sum)) => {
                Some(Self::Length(Sum { points: sum.points * by, percent: sum.percent * by }))
            }
            _ => None,
        }
    }

    /// The less of two amounts, or the greater with `most`: `None` for a number and a length,
    /// and for points and a percentage of a width that is not known.
    fn choose(self, other: Self, most: bool) -> Option<Self> {
        let less = match (self, other) {
            (Self::Number(a), Self::Number(b)) => a <= b,
            (Self::Length(a), Self::Length(b)) if a.percent == b.percent => a.points <= b.points,
            (Self::Length(a), Self::Length(b)) if a.points == b.points => a.percent <= b.percent,
            _ => return None,
        };
        Some(if less == most { other } else { self })
    }
}

/// What the units of a calculation are of, in points.
#[derive(Clone, Copy)]
struct Units {
    font_size: f32,
    root_size: f32,
    /// What a percentage is a share of, where it is known.
    whole: Option<f32>,
}

struct Reader<'a> {
    rest: &'a str,
    units: Units,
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
        for name in ["calc(", "(", "min(", "max(", "clamp("] {
            let Some(inside) = self.rest.strip_prefix(name) else { continue };
            if self.depth == DEEPEST {
                return None;
            }
            self.depth += 1;
            self.rest = inside;
            let amount = match name {
                "min(" | "max(" => {
                    let mut chosen = self.sum()?;
                    while self.comma() {
                        chosen = chosen.choose(self.sum()?, name == "max(")?;
                    }
                    chosen
                }
                "clamp(" => {
                    let least = self.sum()?;
                    let middle = self.comma().then(|| self.sum())??;
                    let most = self.comma().then(|| self.sum())??;
                    middle.choose(most, false)?.choose(least, true)?
                }
                _ => self.sum()?,
            };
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
        let Units { font_size, root_size, whole } = self.units;
        let (points, percent) = match (css::length(word, font_size, root_size)?, whole) {
            (Length::Points(points), _) => (points, 0.0),
            (Length::Percent(percent), Some(whole)) => (whole * percent / 100.0, 0.0),
            (Length::Percent(percent), None) => (0.0, percent),
            (Length::Auto, _) => return None,
        };
        Some(Amount::Length(Sum { points, percent }))
    }

    /// Reads a comma between two amounts.
    fn comma(&mut self) -> bool {
        self.skip_space();
        let after = self.rest.strip_prefix(',');
        self.rest = after.unwrap_or(self.rest);
        after.is_some()
    }
}

/// What a calculation comes to; `None` when it is written with something this does not read, or
/// compares points with a percentage of a width that is not known.
fn evaluate(value: &str, units: Units) -> Option<Amount> {
    let value = value.trim();
    if value.len() > LONGEST {
        return None;
    }
    let value = value.to_ascii_lowercase();
    let mut reader = Reader { rest: &value, units, depth: 0 };
    let amount = reader.value().filter(|_| reader.rest.trim().is_empty())?;
    let finite = match amount {
        Amount::Number(number) => number.is_finite(),
        Amount::Length(sum) => sum.points.is_finite() && sum.percent.is_finite(),
    };
    finite.then_some(amount)
}

/// The length a calculation comes to, in points or as a percentage: one that mixes them is
/// worked out with `whole`, what its percentages are a share of.
pub fn length(value: &str, font_size: f32, root_size: f32, whole: Option<f32>) -> Option<Length> {
    let of = |whole| match evaluate(value, Units { font_size, root_size, whole })? {
        Amount::Length(Sum { points, percent: 0.0 }) => Some(Length::Points(points)),
        Amount::Length(Sum { points: 0.0, percent }) => Some(Length::Percent(percent)),
        _ => None,
    };
    of(None).or_else(|| of(Some(whole?)))
}

/// The font size a calculation comes to in an element whose parent's is `parent_size`.
pub fn font_size(value: &str, parent_size: f32, root_size: f32) -> Option<f32> {
    let units = Units { font_size: parent_size, root_size, whole: Some(parent_size) };
    match evaluate(value, units)? {
        Amount::Length(sum) => Some(sum.points.max(0.0)),
        Amount::Number(_) => None,
    }
}

/// The value of one of the [`TEXT`] properties that is a calculation, as one the native style
/// takes, in an element of this font size.
pub fn text_value(name: &str, value: &str, font_size: f32, root_size: f32) -> Option<String> {
    let spacing = |length| match length {
        Length::Points(points) => Some(format!("{points}pt")),
        Length::Percent(percent) => Some(format!("{percent}%")),
        Length::Auto => None,
    };
    if name != "line-height" {
        return length(value, font_size, root_size, None).and_then(spacing);
    }
    // A percentage is of the font size, and a number is inherited as one.
    match evaluate(value, Units { font_size, root_size, whole: Some(font_size) })? {
        Amount::Number(number) => Some(number.max(0.0).to_string()),
        Amount::Length(sum) => Some(format!("{}pt", sum.points.max(0.0))),
    }
}

/// The inherited properties of text whose calculations are worked out with the font size, so
/// that what an element's children inherit is their result.
pub const TEXT: [&str; 3] = ["line-height", "letter-spacing", "word-spacing"];

/// A calculation as a warning names it.
pub fn shorten(value: &str) -> String {
    match value.char_indices().nth(120) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_owned(),
    }
}

/// Whether a value is a function of CSS math: `calc()`, `min()`, `max()` or `clamp()`.
pub fn is_calculation(value: &str) -> bool {
    let value = value.trim_start().as_bytes();
    ["calc(", "min(", "max(", "clamp("].iter().any(|name| {
        value.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name.as_bytes()))
    })
}

/// Whether a flex container stacks its items: their bases are of its height.
fn is_column(style: &Computed) -> bool {
    matches!(style.display(), "flex" | "inline-flex")
        && style.get("flex-direction").is_some_and(|direction| direction.starts_with("column"))
}

/// Whether a box is as wide as its container leaves it, or as it states.
fn is_whole(style: &Computed) -> bool {
    let floats = style.get("float").is_some_and(|float| float != "none");
    !floats && !style.display().starts_with("inline")
        || style.get("width").is_some_and(|width| width != "auto")
}

/// Writes each calculation of a box's lengths as points or a percentage. `page_width` is the width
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

        // A block flex container with a width of 100% plus a fixed
        // length must follow its containing block on the second print
        // layout pass. Keep the constant as the unused inline-end space.
        let style = &computed[index];
        let fill = in_flow
            && style.display() == "flex"
            && parent.is_some_and(|p| computed[p].display() == "block")
            && style.get("direction") != Some("rtl")
            && style.get("float").is_none_or(|value| value == "none")
            && style.get("margin-left") != Some("auto")
            && style.get("margin-right").is_none()
            && style.get("min-width").is_none()
            && style.get("max-width").is_none()
            && style.get("width").is_some_and(|value| {
                is_calculation(value)
                    && matches!(
                        evaluate(
                            value,
                            Units { font_size: style.font_size, root_size, whole: None }
                        ),
                        Some(Amount::Length(Sum { percent: 100., .. }))
                    )
            });
        for (name, across, positive) in PROPERTIES {
            let style = &computed[index];
            let Some(value) = style.get(name).filter(|value| is_calculation(value)) else {
                continue;
            };
            let whole = match name {
                // A share of the box itself, not of the one around it.
                "column-gap" => basis
                    .filter(|_| is_whole(style))
                    .and_then(|b| content_width(style, b, root_size)),
                "flex-basis" if parent.is_some_and(|parent| is_column(&computed[parent])) => None,
                _ => basis.filter(|_| across),
            };
            let least = |amount: f32| if positive { amount.max(0.0) } else { amount };
            let written = match length(value, style.font_size, root_size, whole) {
                Some(Length::Points(points)) => Some(format!("{}pt", least(points))),
                Some(Length::Percent(percent)) => Some(format!("{}%", least(percent))),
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

        if fill
            && let Some(basis) = basis
            && let Some(target) = content_width(&computed[index], basis, root_size)
            && target > 0.
        {
            let mut fluid = computed[index].clone();
            fluid.values.remove("width");
            if let Some(available) = content_width(&fluid, basis, root_size) {
                let remainder = available - target;
                if remainder < 0. {
                    fluid.values.insert("margin-right".into(), format!("{remainder}pt"));
                    computed[index] = fluid;
                }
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
                    content_width(style, basis, root_size)
                }
                // A box as wide as its content gives no width, unless it states one.
                "block" | "flow-root" | "flex" | "inline-block" | "inline-flex"
                    if stacks && style.get("width").is_some_and(|width| width != "auto") =>
                {
                    content_width(style, basis, root_size)
                }
                _ => None,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Amount, Sum, Units, evaluate, font_size, is_calculation, text_value};

    fn at(value: &str, whole: Option<f32>) -> Option<(f32, f32)> {
        match evaluate(value, Units { font_size: 10.0, root_size: 12.0, whole })? {
            Amount::Length(Sum { points, percent }) => Some((points, percent)),
            Amount::Number(_) => None,
        }
    }

    #[test]
    fn a_calculation_adds_up_to_points_and_a_percentage() {
        let of = |value: &str| at(value, None);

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
            "calc(1px, 2px)",
            "calc()",
            "min()",
            "min(1px 2px)",
            "min(1px,)",
            "max(1, 2px)",
            "clamp(1px, 2px)",
            "clamp(1px, 2px, 3px, 4px)",
        ] {
            assert_eq!(of(refused), None, "{refused}");
        }
        let deep = format!("calc({}1px{})", "(".repeat(5000), ")".repeat(5000));
        assert_eq!(of(&deep), None);
        assert_eq!(of(&format!("calc(1px{})", " + 1px".repeat(100))), Some((75.75, 0.0)));
        assert_eq!(of(&format!("calc(1px{})", " + 1px".repeat(1000))), None);
    }

    #[test]
    fn the_least_and_the_most_are_chosen_where_they_can_be_compared() {
        assert_eq!(at("min(3pt, 2pt, 4pt)", None), Some((2.0, 0.0)));
        assert_eq!(at("MAX(3pt,1em)", None), Some((10.0, 0.0)));
        assert_eq!(at("clamp(5pt, 1em, 8pt)", None), Some((8.0, 0.0)));
        // The least wins over the most.
        assert_eq!(at("clamp(9pt, 1em, 8pt)", None), Some((9.0, 0.0)));
        assert_eq!(at("calc(2 * min(3pt, 1em) + 1pt)", None), Some((7.0, 0.0)));
        assert_eq!(at("min(50%, 20%)", None), Some((0.0, 20.0)));
        assert_eq!(at("min(200pt, 50%)", None), None);
        assert_eq!(at("min(200pt, 50%)", Some(300.0)), Some((150.0, 0.0)));
        assert_eq!(at("max(20%, 200pt)", Some(300.0)), Some((200.0, 0.0)));
    }

    #[test]
    fn a_calculation_of_text_is_of_the_font_size() {
        assert_eq!(font_size("calc(100% + 2pt)", 10.0, 12.0), Some(12.0));
        assert_eq!(font_size("max(1em, 1rem)", 10.0, 12.0), Some(12.0));
        assert_eq!(font_size("calc(1em - 20pt)", 10.0, 12.0), Some(0.0));
        assert_eq!(font_size("calc(2)", 10.0, 12.0), None);
        let line = |value| text_value("line-height", value, 10.0, 12.0);
        assert_eq!(line("calc(1.5 * 2)").as_deref(), Some("3"));
        assert_eq!(line("calc(150% + 1pt)").as_deref(), Some("16pt"));
        assert_eq!(line("calc(1 + 1pt)"), None);
        let spacing = text_value("letter-spacing", "calc(1pt - 0.2em)", 10.0, 12.0);
        assert_eq!(spacing.as_deref(), Some("-1pt"));
        assert!(is_calculation(" Clamp(1px, 2px, 3px)") && !is_calculation("minmax(1px, 1fr)"));
    }
}
