//! Collapses the margins of a block with those of its first and last child (CSS 2 §8.3.1).
//!
//! The engine collapses the margins of siblings but keeps a child's inside its parent, so the
//! compiler moves a margin that adjoins its parent's onto the parent before it builds the tree.

use std::collections::HashMap;

use crate::build::{Computed, Generated, is_collapsible_space, is_forced_break, is_in_flow};
use crate::css::{self, Declared, Length};
use crate::dom::{Child, Element};
use crate::{columns, float};

/// The styles the margins are read from.
pub struct Styles<'a> {
    pub elements: &'a [Element],
    pub declared: &'a [HashMap<String, Declared>],
    pub before: &'a [Option<Generated>],
    pub after: &'a [Option<Generated>],
    pub root_size: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Top,
    Bottom,
}

/// Adjoining margins: the largest positive one and the most negative one.
#[derive(Clone, Copy, Default, PartialEq)]
struct Margin {
    positive: f32,
    negative: f32,
}

impl Margin {
    fn of(points: f32) -> Self {
        Self { positive: points.max(0.0), negative: points.min(0.0) }
    }

    fn join(self, other: Self) -> Self {
        Self {
            positive: self.positive.max(other.positive),
            negative: self.negative.min(other.negative),
        }
    }

    fn points(self) -> f32 {
        self.positive + self.negative
    }
}

/// Moves each margin that collapses through the edge of its parent onto the parent.
pub fn collapse(styles: &Styles, computed: &mut [Computed]) {
    let named = named_pages(styles.elements, computed);

    for edge in [Edge::Top, Edge::Bottom] {
        let name = edge.margin();
        let mut moved: HashMap<usize, Margin> = HashMap::new();

        // Children come after their parent, so a child's margin already holds its own child's.
        for parent in (0..styles.elements.len()).rev() {
            if named[parent] || !styles.lets_margins_through(parent, edge, computed) {
                continue;
            }
            let Some(child) = styles.adjoining(parent, edge, computed) else { continue };
            let margin = |index: usize| {
                moved
                    .get(&index)
                    .copied()
                    .or_else(|| styles.length(&computed[index], name).map(Margin::of))
            };
            let (Some(outer), Some(inner)) = (margin(parent), margin(child)) else { continue };

            if inner != Margin::default() {
                moved.insert(parent, outer.join(inner));
                moved.insert(child, Margin::default());
            }
        }
        for (index, margin) in moved {
            let values = &mut computed[index].values;

            // No margin is the native default: a wrapper left with nothing else is left out.
            if margin.points() == 0.0 {
                values.remove(name);
            } else {
                values.insert(name.into(), format!("{}pt", margin.points()));
            }
        }
    }
}

/// Whether an element is taken to the page margins, where it is laid out on its own.
fn is_running(style: &Computed) -> bool {
    style.get("position").is_some_and(|value| value.starts_with("running("))
}

/// Which elements contain one with a named page: such a block is split between its pages, and
/// each part would repeat the margin moved onto it.
fn named_pages(elements: &[Element], computed: &[Computed]) -> Vec<bool> {
    let mut named = vec![false; elements.len()];

    for index in (0..elements.len()).rev() {
        named[index] |= computed[index].get("page").is_some_and(|name| name != "auto");
        if named[index]
            && let Some(parent) = elements[index].parent
        {
            named[parent] = true;
        }
    }

    named
}

impl Edge {
    fn margin(self) -> &'static str {
        match self {
            Self::Top => "margin-top",
            Self::Bottom => "margin-bottom",
        }
    }
}

impl Styles<'_> {
    /// A length of the box in points: zero when unset or `auto`, `None` for a percentage, whose
    /// basis is the width of the page or of the box around it.
    fn length(&self, style: &Computed, name: &str) -> Option<f32> {
        match style.get(name).and_then(|value| css::length(value, style.font_size, self.root_size))
        {
            Some(Length::Points(points)) => Some(points),
            Some(Length::Percent(percent)) if percent != 0.0 => None,
            _ => Some(0.0),
        }
    }

    /// Whether nothing stands between this edge of a box and its content: it is a block in block
    /// flow that makes no formatting context, with no padding, border or generated content there.
    fn lets_margins_through(&self, index: usize, edge: Edge, computed: &[Computed]) -> bool {
        let style = &computed[index];
        let element = &self.elements[index];
        let Some(parent) = element.parent else { return false };
        let (padding, border, generated) = match edge {
            Edge::Top => ("padding-top", "border-top-style", self.before),
            Edge::Bottom => ("padding-bottom", "border-bottom-style", self.after),
        };
        let unset = |name: &str, initial: &str| style.get(name).is_none_or(|v| v == initial);

        matches!(style.display(), "block" | "list-item")
            && matches!(computed[parent].display(), "block" | "flow-root" | "list-item" | "table-cell")
            && is_in_flow(style)
            && !is_running(style)
            && unset("float", "none")
            && !matches!(element.name.as_str(), "fieldset" | "button")
            && !self.makes_context(index, computed)
            && !columns::is_container(element, style)
            && style.get("column-span") != Some("all")
            && self.length(style, padding) == Some(0.0)
            && style.get(border).is_none_or(|value| matches!(value, "none" | "hidden"))
            && generated[index].is_none()
            // A bottom margin stays in a box taller than its content.
            && (edge == Edge::Top
                || (unset("height", "auto") && self.length(style, "min-height") == Some(0.0)))
    }

    /// Whether the box makes a formatting context. The viewport takes the `overflow` of the body
    /// unless the root has its own.
    fn makes_context(&self, index: usize, computed: &[Computed]) -> bool {
        let clips = |index: usize| float::makes_context(&computed[index], &self.declared[index]);

        clips(index)
            && (self.elements[index].name != "body"
                || computed[index].display() == "flow-root"
                || self.elements[index].parent.is_some_and(clips))
    }

    /// The child whose margin adjoins this edge of its parent's content.
    fn adjoining(&self, parent: usize, edge: Edge, computed: &[Computed]) -> Option<usize> {
        let content = |child: &&Child| match child {
            Child::Text(text) => !text.chars().all(is_collapsible_space),
            Child::Element(index) => {
                let style = &computed[*index];
                style.display() != "none"
                    && is_in_flow(style)
                    && style.get("float").is_none_or(|value| value == "none")
                    && !is_running(style)
                    // An empty link or span, such as an anchor, makes no line.
                    && !(style.display() == "inline"
                        && matches!(self.elements[*index].name.as_str(), "a" | "span")
                        && self.is_empty(*index, computed))
            }
        };
        let children = &self.elements[parent].children;
        let found = match edge {
            Edge::Top => children.iter().find(content),
            Edge::Bottom => children.iter().rev().find(content),
        };
        let Some(&Child::Element(child)) = found else { return None };
        let style = &computed[child];
        let preserved = matches!(
            computed[parent].get("white-space"),
            Some("pre" | "pre-wrap" | "break-spaces")
        );
        let side = if edge == Edge::Top { "break-before" } else { "break-after" };

        (matches!(style.display(), "block" | "flow-root" | "list-item" | "flex" | "grid" | "table")
            && !preserved
            && style.get("clear").is_none_or(|value| value == "none")
            && style.get("column-span") != Some("all")
            && !is_forced_break(style.get(side))
            && !self.is_empty(child, computed))
        .then_some(child)
    }

    /// Whether a block may be empty, so that its own margins adjoin each other and those of the
    /// next block too: the engine collapses those.
    fn is_empty(&self, index: usize, computed: &[Computed]) -> bool {
        let style = &computed[index];

        self.elements[index].children.iter().all(|child| match child {
            Child::Text(text) => text.chars().all(is_collapsible_space),
            Child::Element(index) => computed[*index].display() == "none",
        }) && !self.elements[index].is_image()
            && self.before[index].is_none()
            && self.after[index].is_none()
            && ["height", "min-height", "padding-top", "padding-bottom"]
                .iter()
                .all(|name| self.length(style, name) == Some(0.0))
            && ["border-top-style", "border-bottom-style"]
                .iter()
                .all(|name| style.get(name).is_none_or(|v| matches!(v, "none" | "hidden")))
    }
}
