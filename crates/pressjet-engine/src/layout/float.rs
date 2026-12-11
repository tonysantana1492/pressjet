//! CSS 2 floats (§9.5): a box with `float: "left"` or `"right"` in block flow is taken out of
//! the flow and placed against that side of its container, as far up as it fits; `clear` moves a
//! box below the earlier floats of a side. Taffy places floats, and the boxes beside them, in a
//! block formatting context (BFC); this module decides which engine nodes share one, sets the
//! Taffy style that puts them there, and reads the placed floats back as the bands lines wrap
//! around.
//!
//! A BFC is started by the page, by every box that is not block flow (flex and grid
//! containers, images, text measured as a whole), by every box whose parent is not block flow (a
//! flex or grid item), by a float, by an absolutely positioned box and by `display:
//! "flow-root"`. A float counts only where its parent is block flow: a flex or grid item ignores
//! `float`, as in CSS. A BFC that holds no float keeps the Taffy style the engine always gave its
//! nodes, so a document without floats lays out as before.

use taffy::Style as TaffyStyle;
use taffy::prelude::{AlignContent, Display as TaffyDisplay};

use super::style::{Clear, Display, Float, Style};
use super::tree::{Kind, Node, no_bands};

/// A box in points: its left and top edges, its width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    fn right(&self) -> f32 {
        self.left + self.width
    }

    fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

/// A float's margin box and the side it floats to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Floated {
    pub side: Float,
    pub rect: Rect,
}

/// Over `top..bottom` from the top of a text box, how far floats take its lines in from its left
/// and right edges, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Band {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

/// How far a float may reach over a text box and still be taken to end where the text starts
/// (or start where it ends), in points: the rounding of the layout's sums, as when a box cleared
/// below a float is followed by a paragraph.
const ROUNDING: f32 = 0.01;

/// The bands the floats (margin boxes, in the coordinates of `text`) take out of the text box
/// `text`: sorted by `top`, not overlapping, the stretches with no float left out, and two
/// adjoining stretches with the same insets merged into one. Each float takes the lines in from
/// its own side, however far across the text box it reaches.
pub(super) fn bands(floats: &[Floated], text: Rect) -> Vec<Band> {
    let bottom = if text.height.is_finite() { text.height } else { f32::INFINITY };
    // Each float over the text box, from the text box's top.
    let over: Vec<(Float, Rect)> = floats
        .iter()
        .map(|float| (float.side, Rect { top: float.rect.top - text.top, ..float.rect }))
        .filter(|(side, float)| {
            *side != Float::None
                && float.bottom() > ROUNDING
                && float.top < bottom - ROUNDING
                && float.width > 0.0
        })
        .collect();

    let mut edges: Vec<f32> = over
        .iter()
        .flat_map(|(_, float)| [float.top.max(0.0), float.bottom().min(bottom)])
        .collect();
    edges.sort_by(f32::total_cmp);
    edges.dedup();

    let mut bands: Vec<Band> = Vec::new();

    for pair in edges.windows(2) {
        let (top, end) = (pair[0], pair[1]);
        let (mut left, mut right) = (0.0_f32, 0.0_f32);

        for (side, float) in
            over.iter().filter(|(_, float)| float.top <= top && float.bottom() >= end)
        {
            if *side == Float::Left {
                left = left.max(float.right() - text.left);
            } else {
                right = right.max(text.right() - float.left);
            }
        }

        if left <= 0.0 && right <= 0.0 {
            continue;
        }

        match bands.last_mut() {
            Some(last) if last.bottom == top && last.left == left && last.right == right => {
                last.bottom = end;
            }
            _ => bands.push(Band { top, bottom: end, left, right }),
        }
    }

    bands
}

/// How far `bands` take a line over `top..top + height` in from the left and right edges of
/// its text box: the widest inset of each side among the bands the line reaches into. A line
/// with no height is in the band its top is in.
pub(super) fn insets(bands: &[Band], top: f32, height: f32) -> (f32, f32) {
    let bottom = top + height.max(0.0);

    bands
        .iter()
        .take_while(|band| band.top < bottom || band.top <= top)
        .filter(|band| band.bottom > top)
        .fold((0.0, 0.0), |(left, right), band| (left.max(band.left), right.max(band.right)))
}

/// The first place below `top` where `bands` change: the next band's top or bottom.
pub(super) fn next_edge(bands: &[Band], top: f32) -> Option<f32> {
    bands
        .iter()
        .flat_map(|band| [band.top, band.bottom])
        .filter(|edge| *edge > top)
        .reduce(f32::min)
}

/// The bands of `first` and `second` together: over each stretch, the wider inset of each side.
pub(super) fn combine(first: &[Band], second: &[Band]) -> Vec<Band> {
    if first.is_empty() || second.is_empty() {
        return if first.is_empty() { second.to_vec() } else { first.to_vec() };
    }

    let mut edges: Vec<f32> =
        first.iter().chain(second).flat_map(|band| [band.top, band.bottom]).collect();
    edges.sort_by(f32::total_cmp);
    edges.dedup();

    let mut bands: Vec<Band> = Vec::new();

    for pair in edges.windows(2) {
        let (top, end) = (pair[0], pair[1]);
        let (left, right) = first
            .iter()
            .chain(second)
            .filter(|band| band.top <= top && band.bottom >= end)
            .fold((0.0_f32, 0.0_f32), |(left, right), band| {
                (left.max(band.left), right.max(band.right))
            });

        if left <= 0.0 && right <= 0.0 {
            continue;
        }

        match bands.last_mut() {
            Some(last) if last.bottom == top && last.left == left && last.right == right => {
                last.bottom = end;
            }
            _ => bands.push(Band { top, bottom: end, left, right }),
        }
    }

    bands
}

/// Whether `child` is a float Taffy places: it floats, is not absolutely positioned (CSS
/// computes `float` to `none` on such a box, and Taffy places it out of flow), and its parent
/// lays it out as block flow.
pub(super) fn is_placed(child: &Style, parent: Display) -> bool {
    child.float != Float::None && !child.absolute && parent.is_block()
}

/// Counts again whether `node`'s BFC holds a float through its children ([`Node::holds_float`]),
/// for a node whose children changed after the tree was built.
pub(super) fn recount(node: &mut Node) {
    node.holds_float = node.children.iter().any(|child| holds(child, node.style.display));
}

/// Whether `child`, in a parent laid out as `parent`, starts a BFC of its own instead of taking
/// part in its parent's. Only a plain block view in block flow takes part.
fn starts_context(child: &Node, parent: Display) -> bool {
    !(parent.is_block()
        && child.kind == Kind::View
        && child.style.display == Display::Block
        && child.style.float == Float::None
        && !child.style.absolute
        && child.table_grid.is_none())
}

/// Whether the BFC `child`'s parent takes part in holds a float through `child`: `child` is a
/// placed float, or takes part in that BFC and holds one ([`Node::holds_float`]).
pub(super) fn holds(child: &Node, parent: Display) -> bool {
    is_placed(&child.style, parent) || (!starts_context(child, parent) && child.holds_float)
}

/// Sets what floats change in the Taffy style of `node`, whose parent is laid out as `parent`
/// (`None` for the node a pass starts from) and whose content is in a BFC that holds a float
/// when `parent_holds` is set. Returns that for `node`'s own content, for its children.
///
/// In a BFC that holds a float, a block view and a text take part in it: Taffy reads an
/// `align-content` other than `normal` as starting a new BFC, and a text leaf must be a block to
/// wrap the floats beside it. A flow-root is Taffy's `flow-root` there. Everywhere else the style
/// is left as it was, field for field.
pub(super) fn apply(
    taffy: &mut TaffyStyle,
    node: &Node,
    parent: Option<Display>,
    parent_holds: bool,
) -> bool {
    #[cfg(test)]
    let before = APPLIED.with_borrow(Option::is_some).then(|| taffy.clone());
    let style = &node.style;
    let starts = parent.is_none_or(|parent| starts_context(node, parent));
    let own = if starts { node.holds_float } else { parent_holds };
    // Whether `node` is an item of a BFC that holds a float.
    let item = parent_holds && parent.is_some_and(Display::is_block);

    if parent.is_some_and(|parent| is_placed(style, parent)) {
        taffy.float = match style.float {
            Float::Left => taffy::Float::Left,
            Float::Right => taffy::Float::Right,
            Float::None => taffy::Float::None,
        };
    }

    if item {
        taffy.clear = match style.clear {
            Clear::None => taffy::Clear::None,
            Clear::Left => taffy::Clear::Left,
            Clear::Right => taffy::Clear::Right,
            Clear::Both => taffy::Clear::Both,
        };

        let in_flow = style.float == Float::None && !style.absolute;

        if !starts {
            taffy.align_content = AlignContent::NORMAL;
        } else if node.kind == Kind::Text && in_flow {
            taffy.display = TaffyDisplay::Block;
            taffy.align_content = AlignContent::NORMAL;
        }
    }

    if style.display == Display::FlowRoot && (item || own) {
        taffy.display = TaffyDisplay::FlowRoot;
    }

    #[cfg(test)]
    if let Some(before) = before {
        let phase_two = super::engine::phase_two_style(style);
        APPLIED.with_borrow_mut(|applied| {
            let applied = applied.as_mut().expect("recording");
            applied.calls += 1;
            if before != *taffy || before != phase_two {
                applied.changed.push(node.id);
            }
        });
    }

    own
}

/// What [`APPLIED`] records.
#[cfg(test)]
#[derive(Debug, Default)]
pub(super) struct Applied {
    /// How many Taffy styles [`apply`] was given.
    pub calls: usize,
    /// The nodes whose Taffy style differs from the one phase 2 gave them: `apply` changed it,
    /// or the engine's own style for it is not phase 2's.
    pub changed: Vec<u32>,
}

#[cfg(test)]
thread_local! {
    /// Set to record, on this thread, what [`apply`] does to each style.
    pub(super) static APPLIED: std::cell::RefCell<Option<Applied>> =
        const { std::cell::RefCell::new(None) };
}

/// The floats Taffy placed in one BFC.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Context {
    /// The node that starts the BFC, by its place from the page: `/children/3/children/1`, or
    /// empty for the page itself.
    pub root: String,
    /// The margin box of each float, in the order written, from the top left corner of the
    /// root's border box.
    pub floats: Vec<Floated>,
}

/// Reads back, after a layout pass, the floats placed in each BFC of `page` that holds any, in
/// the order the BFCs start.
#[cfg(test)]
pub(super) fn contexts(page: &Node) -> Vec<Context> {
    fn visit(
        node: &Node,
        holds: bool,
        origin: (f32, f32),
        path: &mut String,
        current: usize,
        found: &mut Vec<Context>,
    ) {
        for (index, child) in node.children.iter().enumerate() {
            let length = path.len();
            path.push_str("/children/");
            path.push_str(&index.to_string());

            let frame = &child.frame;
            let at = (origin.0 + frame.left, origin.1 + frame.top);

            if holds && is_placed(&child.style, node.style.display) {
                found[current].floats.push(Floated {
                    side: child.style.float,
                    rect: Rect {
                        left: at.0 - frame.margin[3],
                        top: at.1 - frame.margin[0],
                        width: frame.margin[3] + frame.width + frame.margin[1],
                        height: frame.margin[0] + frame.height + frame.margin[2],
                    },
                });
            }

            if starts_context(child, node.style.display) {
                if child.holds_float {
                    found.push(Context { root: path.clone(), floats: Vec::new() });
                    let current = found.len() - 1;
                    visit(child, true, (0.0, 0.0), path, current, found);
                } else {
                    visit(child, false, (0.0, 0.0), path, current, found);
                }
            } else {
                visit(child, holds, at, path, current, found);
            }

            path.truncate(length);
        }
    }

    let mut found = Vec::new();
    let mut path = String::new();

    if page.holds_float {
        found.push(Context { root: String::new(), floats: Vec::new() });
    }
    visit(page, page.holds_float, (0.0, 0.0), &mut path, 0, &mut found);

    found
}

/// After a layout pass, gives each text in a BFC that holds a float the bands of the floats
/// written before it in that BFC, translated into its content box, and empties the bands of
/// every other text. Returns whether any text's bands changed, so its page must be laid out
/// again with them.
///
/// On the `last` pass the bands are left as they were, so the lines the pass broke stand, and
/// each node that starts a BFC whose texts' bands would still change is marked
/// [`Node::unsettled`]. A text split across pages keeps the lines and bands it has, but for the
/// part moved on from beside floats ([`Node::resume`]), which is broken again.
pub(super) fn settle(page: &mut Node, windowed: bool, last: bool) -> bool {
    let mut settling = Settling { windowed, last, changed: false };
    let holds = page.holds_float;
    let own = visit(page, holds, (0.0, 0.0), &mut Vec::new(), &mut settling);

    page.unsettled = last && own;
    settling.changed
}

/// What [`settle`] keeps across the BFCs of a page.
struct Settling {
    windowed: bool,
    last: bool,
    /// Whether any text's bands changed.
    changed: bool,
}

/// Settles the bands of the texts in `node`, whose content is in a BFC that holds a float when
/// `holds`, with `node`'s border box at `origin` from the BFC's root and the floats of the BFC
/// met so far in `floats`. Returns whether a text of this BFC changed; a nested BFC marks its
/// own root.
fn visit(
    node: &mut Node,
    holds: bool,
    origin: (f32, f32),
    floats: &mut Vec<Floated>,
    settling: &mut Settling,
) -> bool {
    let parent = node.style.display;

    if node.table_grid.is_some() {
        // A table's rows are not laid out as boxes, and each cell starts a BFC of its own.
        for cell in node.children.iter_mut().flat_map(|row| row.children.iter_mut()) {
            let own = cell.holds_float;
            let inner = visit(cell, own, (0.0, 0.0), &mut Vec::new(), settling);
            cell.unsettled = settling.last && inner;
        }
        return false;
    }

    let (end, foot) = super::engine::laid_range(node, settling.windowed);
    let mut changed = false;
    let mut each = |child: &mut Node| {
        let frame = child.frame;
        let at = (origin.0 + frame.left, origin.1 + frame.top);

        if holds && is_placed(&child.style, parent) {
            floats.push(Floated {
                side: child.style.float,
                rect: Rect {
                    left: at.0 - frame.margin[3],
                    top: at.1 - frame.margin[0],
                    width: frame.margin[3] + frame.width + frame.margin[1],
                    height: frame.margin[0] + frame.height + frame.margin[2],
                },
            });
        }

        if child.kind == Kind::Text && (!child.lines_kept || child.resume.is_some()) {
            let in_flow = child.style.float == Float::None && !child.style.absolute;
            let mut found = no_bands();
            if holds && in_flow && parent.is_block() && !floats.is_empty() {
                let text = Rect {
                    left: at.0 + frame.border[3] + frame.padding[3],
                    top: at.1 + frame.border[0] + frame.padding[0],
                    width: super::engine::text_width(child),
                    height: f32::INFINITY,
                };
                let around = bands(floats, text);
                if !around.is_empty() {
                    found = around.into();
                }
            }

            if *found != *child.bands {
                changed = true;
                settling.changed = true;
                if !settling.last {
                    child.bands = found;
                }
            }
        }

        if child.children.is_empty() {
            return;
        }
        if starts_context(child, parent) {
            let own = child.holds_float;
            let inner = visit(child, own, (0.0, 0.0), &mut Vec::new(), settling);
            child.unsettled = settling.last && inner;
        } else {
            changed |= visit(child, holds, at, floats, settling);
        }
    };

    node.children.range_mut(..end).for_each(&mut each);
    node.children.range_mut(foot..).for_each(&mut each);

    changed
}
