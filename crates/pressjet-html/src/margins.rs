//! Collapses the margins of a block with those of its first and last child (CSS 2 §8.3.1).
//!
//! The engine collapses the margins of siblings but keeps a child's inside its parent, so the
//! compiler moves a margin that adjoins its parent's onto the parent before it builds the tree.

use crate::hash::{HashMap, HashMapExt};

use crate::build::{Computed, Generated, is_collapsible_space, is_forced_break, is_in_flow};
use crate::css::{self, Declared, Length};
use crate::dom::{Child, Element};
use crate::{columns, float};

/// The styles the margins are read from.
pub struct Styles<'a> {
    pub elements: &'a [Element],
    pub declared: &'a [crate::css::Shared<Declared>],
    pub before: &'a [Option<Generated>],
    pub after: &'a [Option<Generated>],
    /// For `::before` and `::after`, whether the element's is an empty box ([`hollow`]).
    pub hollow: &'a [Vec<bool>; 2],
    pub root_size: f32,
}

/// For each element, whether its pseudo-element is an empty box that margins pass through: an
/// empty `content`, inline or block, with no size, padding, border or margin of its own. A
/// `display: table` one, as a clearfix writes, keeps them apart, as in Chromium.
pub fn hollow(styles: &[crate::css::Shared<Declared>]) -> Vec<bool> {
    const SIZED: [&str; 14] = [
        "height",
        "min-height",
        "padding",
        "padding-top",
        "padding-bottom",
        "border",
        "border-top",
        "border-bottom",
        "border-width",
        "border-top-width",
        "border-bottom-width",
        "margin",
        "margin-top",
        "margin-bottom",
    ];
    styles
        .iter()
        .map(|style| {
            let value = |name: &str| style.get(name).map(|declared| declared.value.trim());
            value("content").is_some_and(|content| matches!(content, "''" | "\"\""))
                && value("display").is_none_or(|display| matches!(display, "inline" | "block"))
                && SIZED.iter().all(|name| style.get(*name).is_none())
        })
        .collect()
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
        let mut emptied = Vec::new();

        // Children come after their parent, so a child's margin already holds its own child's.
        for parent in (0..styles.elements.len()).rev() {
            if named[parent] || !styles.lets_margins_through(parent, edge, computed) {
                continue;
            }
            let children = styles.adjoining(parent, edge, computed);
            if children.is_empty() {
                continue;
            }
            let margin = |index: usize| {
                moved
                    .get(&index)
                    .copied()
                    .or_else(|| styles.length(&computed[index], name).map(Margin::of))
            };
            let Some(outer) = margin(parent) else { continue };
            // An empty block's own two margins adjoin: both join its parent's.
            let mut inner = Margin::default();
            let mut readable = true;
            for &(child, empty) in &children {
                let other = empty.then(|| styles.length(&computed[child], edge.other().margin()));
                match (margin(child), other) {
                    (Some(own), None) => inner = inner.join(own),
                    (Some(own), Some(Some(other))) => {
                        inner = inner.join(own).join(Margin::of(other))
                    }
                    _ => readable = false,
                }
            }
            if !readable || inner == Margin::default() {
                continue;
            }
            moved.insert(parent, outer.join(inner));
            for &(child, empty) in &children {
                moved.insert(child, Margin::default());
                if empty {
                    emptied.push(child);
                }
            }
        }
        for index in emptied.drain(..) {
            computed[index].values.remove(edge.other().margin());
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
    fn other(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    fn margin(self) -> &'static str {
        match self {
            Self::Top => "margin-top",
            Self::Bottom => "margin-bottom",
        }
    }
}

/// Writes a percentage top or bottom margin in points where the width it is a share of is known
/// here: the box is in the block flow of blocks whose widths follow from the page's `width`, as
/// most of a document's boxes are. Its margin can then collapse with those around it, as in
/// Chromium; one whose basis is not known stays a percentage, for the layout to work out.
pub fn resolve_percentages(
    elements: &[Element],
    computed: &mut [Computed],
    page_width: f32,
    root_size: f32,
) {
    // The width of each element's content box, where it is known.
    let mut widths: Vec<Option<f32>> = vec![None; elements.len()];
    for index in 0..elements.len() {
        let basis = match elements[index].parent.and_then(|parent| widths[parent]) {
            Some(basis) => basis,
            None if elements[index].name == "html" => page_width,
            None => continue,
        };
        let style = &computed[index];
        let block = matches!(style.display(), "block" | "list-item" | "flow-root")
            && is_in_flow(style)
            && style.get("float").is_none_or(|float| float == "none");
        if !block {
            continue;
        }
        for name in ["margin-top", "margin-bottom"] {
            let style = &computed[index];
            if let Some(value) = style.get(name)
                && let Some(Length::Percent(percent)) =
                    css::length(value, style.font_size, root_size)
            {
                let resolved = basis * percent / 100.0;
                computed[index].values.insert(name.to_owned(), format!("{resolved}pt"));
            }
        }
        widths[index] = content_width(&computed[index], basis, root_size);
    }
}

/// The width of the content box of a block `basis` points wide inside, within its `min-width`
/// and `max-width`, if its lengths say it.
pub(crate) fn content_width(style: &Computed, basis: f32, root_size: f32) -> Option<f32> {
    let (width, inside) = unlimited_width(style, basis, root_size)?;
    let edges = if style.get("box-sizing") == Some("border-box") { inside } else { 0.0 };
    let limit = |name: &str| match style.get(name) {
        None | Some("none" | "auto") => Some(None),
        Some(value) => match css::length(value, style.font_size, root_size)? {
            Length::Points(points) => Some(Some((points - edges).max(0.0))),
            Length::Percent(percent) => Some(Some((basis * percent / 100.0 - edges).max(0.0))),
            Length::Auto => Some(None),
        },
    };
    let width = limit("max-width")?.map_or(width, |most| width.min(most));
    Some(limit("min-width")?.map_or(width, |least| width.max(least)))
}

/// The width of a block's content but for its limits, and that of its padding and borders.
fn unlimited_width(style: &Computed, basis: f32, root_size: f32) -> Option<(f32, f32)> {
    let points = |name: &str| match style.get(name) {
        None | Some("auto") => Some(0.0),
        Some(value) => match css::length(value, style.font_size, root_size) {
            Some(Length::Points(points)) => Some(points),
            Some(Length::Percent(percent)) => Some(basis * percent / 100.0),
            _ => None,
        },
    };
    let border = |side: &str| {
        if style
            .get(&format!("border-{side}-style"))
            .is_none_or(|value| matches!(value, "none" | "hidden"))
        {
            Some(0.0)
        } else {
            points(&format!("border-{side}-width"))
        }
    };
    let margins = points("margin-left")? + points("margin-right")?;
    let inside =
        points("padding-left")? + points("padding-right")? + border("left")? + border("right")?;
    let border_box = style.get("box-sizing") == Some("border-box");
    let width = match style.get("width") {
        None | Some("auto") => basis - margins - inside,
        Some(value) => {
            let width = match css::length(value, style.font_size, root_size)? {
                Length::Points(points) => points,
                Length::Percent(percent) => basis * percent / 100.0,
                _ => return None,
            };
            if border_box { width - inside } else { width }
        }
    };
    (width >= 0.0).then_some((width, inside))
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
        let (padding, border) = match edge {
            Edge::Top => ("padding-top", "border-top-style"),
            Edge::Bottom => ("padding-bottom", "border-bottom-style"),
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
            && !self.generates(index, edge == Edge::Bottom)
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

    /// The children whose margins adjoin this edge of their parent's content, with whether each
    /// is an empty block: the margins of an empty block adjoin each other, and so those of the
    /// block after it (or, at the bottom edge, before it) too.
    fn adjoining(&self, parent: usize, edge: Edge, computed: &[Computed]) -> Vec<(usize, bool)> {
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
        let preserved = matches!(
            computed[parent].get("white-space"),
            Some("pre" | "pre-wrap" | "break-spaces")
        );
        let side = if edge == Edge::Top { "break-before" } else { "break-after" };
        let children = &self.elements[parent].children;
        let ordered: Box<dyn Iterator<Item = &Child>> = match edge {
            Edge::Top => Box::new(children.iter().filter(content)),
            Edge::Bottom => Box::new(children.iter().rev().filter(content)),
        };
        let mut adjoining = Vec::new();

        for found in ordered {
            let Child::Element(child) = *found else { break };
            let style = &computed[child];
            let collapses = matches!(
                style.display(),
                "block" | "flow-root" | "list-item" | "flex" | "grid" | "table"
            ) && !preserved
                && style.get("clear").is_none_or(|value| value == "none")
                && style.get("column-span") != Some("all")
                && !is_forced_break(style.get(side));
            if !collapses {
                break;
            }
            // Only a block that makes no formatting context is passed through when empty.
            let empty = style.display() == "block"
                && !self.makes_context(child, computed)
                && self.is_empty(child, computed);
            adjoining.push((child, empty));
            if !empty {
                break;
            }
        }

        adjoining
    }

    /// Whether the element generates a box with `::before` (or, for `after`, `::after`) that
    /// keeps margins apart: one that is not an empty box ([`hollow`]).
    fn generates(&self, index: usize, after: bool) -> bool {
        let generated = if after { self.after } else { self.before };
        generated.get(index).is_some_and(Option::is_some)
            && !self.hollow[usize::from(after)].get(index).copied().unwrap_or(false)
    }

    /// Whether a block may be empty, so that its own margins adjoin each other and those of the
    /// next block too: the engine collapses those.
    fn is_empty(&self, index: usize, computed: &[Computed]) -> bool {
        let style = &computed[index];

        self.elements[index].children.iter().all(|child| match child {
            Child::Text(text) => text.chars().all(is_collapsible_space),
            Child::Element(index) => computed[*index].display() == "none",
        }) && !self.elements[index].is_image()
            && !self.generates(index, false)
            && !self.generates(index, true)
            && ["height", "min-height", "padding-top", "padding-bottom"]
                .iter()
                .all(|name| self.length(style, name) == Some(0.0))
            && ["border-top-style", "border-bottom-style"]
                .iter()
                .all(|name| style.get(name).is_none_or(|v| matches!(v, "none" | "hidden")))
    }
}
