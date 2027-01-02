//! One flexbox layout pass over a page. The default direction is column, the minimum size
//! is zero and the default shrink factor is one. Layout coordinates stay unrounded.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use taffy::prelude::{
    AlignContent, AlignItems, AvailableSpace, Dimension, Display, FlexDirection, FlexWrap,
    JustifyContent, LengthPercentage, LengthPercentageAuto, NodeId, Position, Rect, Size,
    TaffyTree, auto, length, line, percent, span,
};
use taffy::{BoxSizing, Style as TaffyStyle, compute_leaf_layout};

use crate::layout::float::Band;
use crate::layout::style::{
    Align, BOTTOM, DEFAULT_FONT_SIZE, Direction, Display as Flow, LEFT, Length, RIGHT, Style, TOP,
    Wrap,
};
use crate::layout::table_auto::AutoTable;
use crate::layout::text::Line;
use crate::layout::tree::{Frame, Kind, Node, no_bands, no_lines};

/// Space reserved below an image when measuring it against the page height.
pub(super) const IMAGE_SAFETY_HEIGHT: f32 = 10.0;

fn dimension(value: Option<Length>) -> Dimension {
    match value {
        Some(Length::Points(points)) => length(points),
        Some(Length::Fraction(fraction)) => percent(fraction),
        Some(Length::Auto) | None => auto(),
    }
}

fn limit(value: Option<Length>, fallback: LengthPercentageAuto) -> LengthPercentageAuto {
    match value {
        Some(Length::Points(points)) => length(points),
        Some(Length::Fraction(fraction)) => percent(fraction),
        Some(Length::Auto) | None => fallback,
    }
}

fn inset(value: Length) -> LengthPercentageAuto {
    limit(Some(value), auto())
}

fn spacing(value: Length) -> LengthPercentage {
    match value {
        Length::Points(points) => length(points),
        Length::Fraction(fraction) => percent(fraction),
        Length::Auto => length(0.0),
    }
}

fn sides<T>(values: [T; 4]) -> Rect<T> {
    let [top, right, bottom, left] = values;

    Rect { left, right, top, bottom }
}

fn align_items(value: Align) -> AlignItems {
    match value {
        Align::Start => AlignItems::FLEX_START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::FLEX_END,
        Align::Baseline => AlignItems::BASELINE,
        _ => AlignItems::STRETCH,
    }
}

fn justify_content(value: Align) -> JustifyContent {
    match value {
        Align::Center => JustifyContent::CENTER,
        Align::End => JustifyContent::FLEX_END,
        Align::SpaceBetween => JustifyContent::SPACE_BETWEEN,
        Align::SpaceAround => JustifyContent::SPACE_AROUND,
        Align::SpaceEvenly => JustifyContent::SPACE_EVENLY,
        _ => JustifyContent::FLEX_START,
    }
}

fn taffy_style(style: &Style) -> TaffyStyle {
    let mut taffy = TaffyStyle {
        display: match style.display {
            Flow::Flex => Display::Flex,
            // A flow-root is Taffy's only in a BFC that holds a float (see `float::apply`):
            // elsewhere a block already starts its own, by its `align_content`.
            Flow::Block | Flow::FlowRoot => Display::Block,
            Flow::Grid => Display::Grid,
        },
        direction: if style.paragraph_rtl == Some(true) && style.display == Flow::Grid {
            taffy::style::Direction::Rtl
        } else {
            taffy::style::Direction::Ltr
        },
        aspect_ratio: style.aspect_ratio,
        position: if style.absolute { Position::Absolute } else { Position::Relative },
        box_sizing: if style.content_box { BoxSizing::ContentBox } else { BoxSizing::BorderBox },
        flex_direction: match style.direction {
            Direction::Column => FlexDirection::Column,
            Direction::ColumnReverse => FlexDirection::ColumnReverse,
            Direction::Row => FlexDirection::Row,
            Direction::RowReverse => FlexDirection::RowReverse,
        },
        flex_wrap: match style.wrap {
            Wrap::Single => FlexWrap::NoWrap,
            Wrap::Multiple => FlexWrap::Wrap,
            Wrap::Reversed => FlexWrap::WrapReverse,
        },
        align_items: align_items(style.align_items),
        align_self: style.align_self.map(align_items),
        align_content: AlignContent::FLEX_START,
        justify_content: justify_content(style.justify_content),
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        flex_basis: dimension(style.flex_basis),
        gap: Size { width: spacing(style.column_gap), height: spacing(style.row_gap) },
        size: Size { width: dimension(style.width), height: dimension(style.height) },
        // An unspecified minimum is zero, regardless of content size. `minWidth: "auto"` asks
        // for the content minimum instead: a flex item is never narrower than its longest word.
        min_size: Size {
            width: match style.min_width {
                Some(Length::Auto) => auto(),
                other => limit(other, length(0.0)),
            },
            height: if style.content_min_height {
                auto()
            } else {
                limit(style.min_height, length(0.0))
            },
        },
        max_size: Size {
            width: limit(style.max_width, auto()),
            height: limit(style.max_height, auto()),
        },
        margin: sides(style.margin.map(inset)),
        padding: sides(style.padding.map(spacing)),
        border: sides(style.border_width.map(length)),
        inset: sides(style.inset.map(|value| value.map_or(auto(), inset))),
        ..TaffyStyle::default()
    };
    if let Some(grid) = &style.grid {
        super::grid::apply(grid, &mut taffy);
    }
    if style.display == Flow::Grid {
        super::grid::contain(style, &mut taffy);
    }
    taffy
}

/// The Taffy style phase 2 (`bbf3270`) gave every node, kept to show that a document without
/// floats gets it still, field for field. It never saw a flow-root: one is a block here, as
/// [`taffy_style`] makes it outside a BFC that holds a float.
#[cfg(test)]
pub(super) fn phase_two_style(style: &Style) -> TaffyStyle {
    let mut taffy = TaffyStyle {
        display: match style.display {
            Flow::Flex => Display::Flex,
            Flow::Block | Flow::FlowRoot => Display::Block,
            Flow::Grid => Display::Grid,
        },
        aspect_ratio: style.aspect_ratio,
        position: if style.absolute { Position::Absolute } else { Position::Relative },
        box_sizing: if style.content_box { BoxSizing::ContentBox } else { BoxSizing::BorderBox },
        flex_direction: match style.direction {
            Direction::Column => FlexDirection::Column,
            Direction::ColumnReverse => FlexDirection::ColumnReverse,
            Direction::Row => FlexDirection::Row,
            Direction::RowReverse => FlexDirection::RowReverse,
        },
        flex_wrap: match style.wrap {
            Wrap::Single => FlexWrap::NoWrap,
            Wrap::Multiple => FlexWrap::Wrap,
            Wrap::Reversed => FlexWrap::WrapReverse,
        },
        align_items: align_items(style.align_items),
        align_self: style.align_self.map(align_items),
        align_content: AlignContent::FLEX_START,
        justify_content: justify_content(style.justify_content),
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        flex_basis: dimension(style.flex_basis),
        gap: Size { width: spacing(style.column_gap), height: spacing(style.row_gap) },
        size: Size { width: dimension(style.width), height: dimension(style.height) },
        min_size: Size {
            width: match style.min_width {
                Some(Length::Auto) => auto(),
                other => limit(other, length(0.0)),
            },
            height: if style.content_min_height {
                auto()
            } else {
                limit(style.min_height, length(0.0))
            },
        },
        max_size: Size {
            width: limit(style.max_width, auto()),
            height: limit(style.max_height, auto()),
        },
        margin: sides(style.margin.map(inset)),
        padding: sides(style.padding.map(spacing)),
        border: sides(style.border_width.map(length)),
        inset: sides(style.inset.map(|value| value.map_or(auto(), inset))),
        ..TaffyStyle::default()
    };
    if let Some(grid) = &style.grid {
        super::grid::apply(grid, &mut taffy);
    }
    if style.display == Flow::Grid {
        super::grid::contain(style, &mut taffy);
    }
    taffy
}

/// How much of the remaining content a pass over it lays out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Lay out every node.
    Everything,
    /// What can decide the next cut. A long column whose layout cannot depend on what follows
    /// leaves out the children that start more than a page and a content area below its top;
    /// they keep their place and are laid out by a later pass. This is the layout of the page
    /// cut there, not an estimate: a pass that cannot prove it repeats itself with everything.
    NextCut,
}

fn non_negative(value: Length) -> bool {
    match value {
        Length::Points(points) => points >= 0.0,
        Length::Fraction(fraction) => fraction >= 0.0,
        Length::Auto => true,
    }
}

/// A lower bound of a length in points, for adding up how far a column reaches.
fn points_at_least(value: Length) -> f32 {
    match value {
        Length::Points(points) => points.max(0.0),
        _ => 0.0,
    }
}

fn is_fraction(value: Option<Length>) -> bool {
    matches!(value, Some(Length::Fraction(_)))
}

fn is_set(value: Option<Length>) -> bool {
    matches!(value, Some(Length::Points(_) | Length::Fraction(_)))
}

/// Whether the child's width is fixed before its content is known: set, stretched across a
/// column, or an automatic table's, which is measured once from all its cells (see
/// [`super::table_auto::width`]). Only then can its height not depend on children a pass
/// leaves out.
fn width_is_settled(child: &Node, parent: &Style) -> bool {
    let block = parent.display.is_block() && !child.style.absolute;
    let stretched = parent.direction == Direction::Column
        && child.style.align_self.unwrap_or(parent.align_items) == Align::Stretch
        && child.style.margin[LEFT] != Length::Auto
        && child.style.margin[RIGHT] != Length::Auto;

    let auto_margins =
        child.style.margin[LEFT] == Length::Auto || child.style.margin[RIGHT] == Length::Auto;

    is_set(child.style.width)
        || stretched
        || child.auto_table.is_some()
        || (block
            && child.style.width.is_none()
            && !auto_margins
            && !matches!(child.kind, Kind::Image | Kind::Barcode))
}

/// Whether an out-of-flow child sits where it does whatever the column's height. A repeated
/// (`fixed`) child is laid out again on every page, so where a pass puts it does not matter.
fn placed_from_top(child: &Node, parent: &Style) -> bool {
    let style = &child.style;
    let sized_by_parent =
        is_fraction(style.height) || is_fraction(style.min_height) || is_fraction(style.max_height);
    let bottom_free = matches!(style.inset[BOTTOM], None | Some(Length::Auto));

    let anchored = match style.inset[TOP] {
        Some(Length::Points(_)) => bottom_free,
        None | Some(Length::Auto) => bottom_free && parent.justify_content == Align::Start,
        Some(Length::Fraction(_)) => false,
    };

    child.is_fixed() || (anchored && !sized_by_parent)
}

/// Whether a child of a plain stack is laid out the same with or without its later siblings: it
/// neither grows into nor shares the column's height, its margins never pull back up, and when
/// out of flow it hangs from the top.
fn stacks_plainly(child: &Node, parent: &Style) -> bool {
    if child.style.absolute {
        return placed_from_top(child, parent);
    }
    // A float moves no box of the flow down, and only the floats before a box decide where it
    // goes: the children above a point do not depend on a float below it.
    if super::float::is_placed(&child.style, parent.display) {
        return true;
    }

    child.style.flex_grow == 0.0
        && matches!(child.style.flex_basis, None | Some(Length::Auto))
        && non_negative(child.style.margin[TOP])
        && non_negative(child.style.margin[BOTTOM])
}

/// Whether every pass lays the child out with the children before it: it repeats, or it is out
/// of flow. A row that repeats at the foot (`repeatAtFoot`) is laid out on every pass too, but on
/// its own after the window ([`Laid`]), so it does not stretch the window to the column's end;
/// such rows are always the column's last children in flow, as the builder refuses any other
/// place.
fn pinned(child: &Node) -> bool {
    (child.is_fixed() && !child.repeat_at_foot) || child.style.absolute
}

/// Where the rows that repeat at the foot of a column (`repeatAtFoot`) start: its last children
/// that do, in flow. The column's length when none does.
pub(super) fn foot_start(children: &VecDeque<Node>) -> usize {
    children
        .iter()
        .rposition(|child| !child.repeat_at_foot || child.style.absolute)
        .map_or(0, |index| index + 1)
}

/// The children a pass lays out: the first `end`, then those from `foot` on, the rows that
/// repeat at the column's foot, which every pass lays out wherever its window ends.
#[derive(Clone, Copy)]
struct Laid {
    end: usize,
    foot: usize,
}

impl Laid {
    /// The children of `node` a window ending at `end` lays out.
    fn window(node: &Node, end: usize) -> Self {
        let len = node.children.len();
        let end = end.min(len);
        let foot = if end < len { foot_start(&node.children).max(end) } else { len };

        Laid { end, foot }
    }

    fn count(self, node: &Node) -> usize {
        self.end + node.children.len() - self.foot
    }

    /// Whether children between the window and the foot rows are left out.
    fn leaves_out(self) -> bool {
        self.end < self.foot
    }

    fn children(self, node: &Node) -> impl Iterator<Item = &Node> {
        node.children.range(..self.end).chain(node.children.range(self.foot..))
    }
}

/// What window planning needs to know about all the children of a column. It is kept with the
/// node, so that a pass looks only at the children it lays out instead of at every child of a long
/// column again on every page.
///
/// The tree build counts it ([`ChildScan::of`]). After that, only pagination changes children
/// before a pass plans its windows, and it updates the count where it does:
/// - a cut takes the first children off a column and puts what moves on back in front of the
///   rest ([`ChildScan::after_cut`]);
/// - a cut drops a child's top margin ([`ChildScan::restack`]).
///
/// What a child contributes reads only its style, `fixed` and the column's `justifyContent`, so
/// layout passes, page numbers and the `measured` flag never change it.
///
/// One change leaves the count stale: after pagination, `drop_first_copies` removes the first
/// copy of each `hideOnFirstPage` node without updating it. Nothing reads it after that: page
/// numbering lays pages out with no window room, and only a pass with a room plans windows from
/// the count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChildScan {
    /// The children after the last one that is pinned: all of them when none is. Counted from the
    /// end, it does not change when a cut replaces the children in front.
    after_pinned: usize,
    /// The children that do not stack plainly; a column with any lays out its tail.
    not_stacking: usize,
}

impl ChildScan {
    /// Looks at every child.
    pub(super) fn of(children: &VecDeque<Node>, parent: &Style) -> Self {
        Self::default().with_front(children, children.len(), parent)
    }

    /// The scan of a column after a cut took children off its front and put the first `front` of
    /// `children` in their place. `taken_not_stacking` is how many of the children taken off did
    /// not stack plainly, as they were before the cut changed them (see [`ChildScan::counts`]).
    /// The children after the first `front` are the column's own, unchanged.
    pub(super) fn after_cut(
        self,
        taken_not_stacking: usize,
        children: &VecDeque<Node>,
        front: usize,
        parent: &Style,
    ) -> Self {
        debug_assert!(front <= children.len(), "the moved front is part of the column");
        let kept = children.len() - front;
        debug_assert!(
            taken_not_stacking <= self.not_stacking,
            "a cut took more children that do not stack plainly than the column counted"
        );
        let rest = Self {
            after_pinned: self.after_pinned.min(kept),
            not_stacking: self.not_stacking - taken_not_stacking,
        };

        rest.with_front(children, front, parent)
    }

    /// One when the child does not stack plainly in its column, else zero.
    pub(super) fn counts(child: &Node, parent: &Style) -> usize {
        #[cfg(test)]
        CHILDREN_SCANNED.with(|scanned| scanned.set(scanned.get() + 1));

        usize::from(!stacks_plainly(child, parent))
    }

    /// Takes a child's change into account: `before` and `after` are what [`ChildScan::counts`]
    /// gave for it before and after the change.
    pub(super) fn restack(&mut self, before: usize, after: usize) {
        debug_assert!(before <= self.not_stacking, "a restacked child was not counted");
        self.not_stacking = self.not_stacking - before + after;
    }

    /// The scan of `children` from `self`, the scan of all of them but the first `front`.
    fn with_front(self, children: &VecDeque<Node>, front: usize, parent: &Style) -> Self {
        let kept = children.len() - front;
        let mut scan = self;
        let mut found = scan.after_pinned < kept;

        for child in children.iter().take(front).rev() {
            scan.not_stacking += Self::counts(child, parent);

            if !found {
                found = pinned(child);
                scan.after_pinned += usize::from(!found);
            }
        }

        scan
    }

    /// How many leading children hold every pinned child.
    pub(super) fn pinned_end(self, children: usize) -> usize {
        children - self.after_pinned
    }
}

/// Whether a column's children above a point are laid out the same with or without the children
/// below it. True for a plain stack: a column that sizes itself to its content, whose children
/// all stack plainly (`children_stack`) and are spaced by gaps that never pull back up.
fn can_leave_out_tail(node: &Node, children_stack: impl FnOnce() -> bool) -> bool {
    let style = &node.style;
    let root = node.kind == Kind::Page;

    let plain_stack = matches!(node.kind, Kind::Page | Kind::View)
        && style.stacks()
        && (style.display.is_block() || style.wrap == Wrap::Single)
        && has_plain_edges(node);

    plain_stack && (root || sized_by_content(style)) && children_stack()
}

/// Whether a node's height is its content's: no set height, minimum, maximum or flex basis.
fn sized_by_content(style: &Style) -> bool {
    !is_set(style.height)
        && style.min_height.is_none()
        && style.max_height.is_none()
        && matches!(style.flex_basis, None | Some(Length::Auto))
}

/// Whether a node may be cut and nothing at its top or between its children pulls what follows
/// back up: no negative padding, border or row gap. The rows above a point of such a node are
/// laid out the same without the children below it.
fn has_plain_edges(node: &Node) -> bool {
    let style = &node.style;

    node.wrap
        && non_negative(style.padding[TOP])
        && non_negative(style.padding[BOTTOM])
        && style.border_width[TOP] >= 0.0
        && style.border_width[BOTTOM] >= 0.0
        && non_negative(style.row_gap)
}

/// The number of leading children that reach `room` points down the column, at least. Heights
/// come from earlier passes and count as zero where they may have changed since, so the sum never
/// overstates the reach. Repeated and out-of-flow children, the first `pinned` ones, are always
/// in the window.
fn window_end(node: &Node, room: f32, pinned: usize) -> usize {
    let gap = points_at_least(node.style.row_gap);

    let block = node.style.display.is_block();
    let mut reached = 0.0;
    let mut previous_bottom = 0.0_f32;
    let mut first = true;

    for (index, child) in node.children.iter().enumerate() {
        // A float takes up no room in the column: it hangs beside what follows.
        if child.style.absolute || super::float::is_placed(&child.style, node.style.display) {
            continue;
        }

        if reached >= room {
            return index.max(pinned);
        }

        let known = child.measured && !child.numbered;
        let height = if known { child.frame.height } else { 0.0 };

        if block {
            // Adjoining margins collapse into the larger, and an empty child's margins may
            // collapse through it, so only margins between two children with height count.
            if height > 0.0 {
                let top = points_at_least(child.style.margin[TOP]);

                reached += if first { 0.0 } else { top.max(previous_bottom) } + height;
                previous_bottom = points_at_least(child.style.margin[BOTTOM]);
                first = false;
            }

            continue;
        }

        reached += if first { 0.0 } else { gap };
        reached += points_at_least(child.style.margin[TOP]) + height;
        reached += points_at_least(child.style.margin[BOTTOM]);
        first = false;
    }

    node.children.len()
}

/// Whether a pass may leave out some of the node's descendants: not inside a table grid or a
/// CSS grid, whose tracks are sized from all their items, but for the tail of a grid whose rows
/// above a point are laid out the same without it (see [`grid_window`]).
fn may_leave_out(node: &Node) -> bool {
    node.table_grid.is_none() && (node.style.display != Flow::Grid || grid_window(node).is_some())
}

/// The number of items in each row of a grid whose rows above a point are laid out the same with
/// or without the items below it, as is the rest of a grid a page cut left: its columns have the
/// widths they were laid out at, its rows are `auto` (or of a set size), its height is its
/// content's, and its items, none placed or spanning, fill its rows in turn. `None` for any other
/// grid, which every pass lays out whole.
fn grid_window(node: &Node) -> Option<usize> {
    let style = &node.style;
    let columns = style.grid.as_deref().and_then(super::grid::fixed_columns)?;

    (style.display == Flow::Grid
        && node.table_grid.is_none()
        && sized_by_content(style)
        && has_plain_edges(node)
        && node.children.iter().all(|child| {
            !child.is_fixed()
                && !child.style.absolute
                && child
                    .style
                    .grid
                    .as_ref()
                    .is_none_or(|grid| grid.row.is_none() && grid.column.is_none())
        }))
    .then_some(columns)
}

/// The number of leading items of a grid that `grid_window` accepts whose rows reach `room`
/// points down the grid, at least, ending with a whole row. A row reaches as far as its tallest
/// item; heights come from earlier passes and count as zero where they may have changed since.
fn grid_window_end(node: &Node, room: f32, columns: usize) -> usize {
    let gap = points_at_least(node.style.row_gap);
    let mut reached = 0.0;
    let mut start = 0;

    while start < node.children.len() {
        if reached >= room {
            return start;
        }
        let end = (start + columns).min(node.children.len());
        let tallest = node
            .children
            .range(start..end)
            .filter(|child| child.measured && !child.numbered)
            .map(|child| {
                points_at_least(child.style.margin[TOP])
                    + child.frame.height
                    + points_at_least(child.style.margin[BOTTOM])
            })
            .fold(0.0, f32::max);

        reached += if start == 0 { 0.0 } else { gap } + tallest;
        start = end;
    }

    node.children.len()
}

/// Decides, top down, which children the next pass lays out. `room` is `None` where everything
/// must be laid out.
fn plan_windows(node: &mut Node, room: Option<f32>, width_settled: bool) -> usize {
    let scan = node.child_scan;
    let room = room.filter(|_| may_leave_out(node));
    let grid = grid_window(node);
    let room = room.filter(|_| {
        width_settled && (grid.is_some() || can_leave_out_tail(node, || scan.not_stacking == 0))
    });

    node.window_end = match (room, grid) {
        (Some(room), Some(columns)) => grid_window_end(node, room, columns),
        (Some(room), None) => window_end(node, room, scan.pinned_end(node.children.len())),
        (None, _) => node.children.len(),
    };

    let laid = Laid::window(node, node.window_end);
    let parent = &node.style;
    let mut count = 1;
    let mut visit = |child: &mut Node| {
        let settled = width_is_settled(child, parent);
        // A grid item sets the height of its row: it is laid out whole.
        let inner = if child.style.absolute || grid.is_some() { None } else { room };
        count += plan_windows(child, inner, settled);
    };

    node.children.range_mut(..laid.end).for_each(&mut visit);
    node.children.range_mut(laid.foot..).for_each(&mut visit);

    count
}

/// The window plan every pass used to make, looking at every child of a column for what
/// [`ChildScan`] keeps: the `window_end` of each node it visits, in the order it visits them.
#[cfg(test)]
fn plan_windows_scanning(
    node: &Node,
    room: Option<f32>,
    width_settled: bool,
    plans: &mut Vec<usize>,
) {
    let room = room.filter(|_| may_leave_out(node));
    let grid = grid_window(node);
    let room = room.filter(|_| {
        width_settled
            && (grid.is_some()
                || can_leave_out_tail(node, || {
                    node.children.iter().all(|child| stacks_plainly(child, &node.style))
                }))
    });

    let pinned = node.children.iter().rposition(pinned).map_or(0, |index| index + 1);
    let end = match (room, grid) {
        (Some(room), Some(columns)) => grid_window_end(node, room, columns),
        (Some(room), None) => window_end(node, room, pinned),
        (None, _) => node.children.len(),
    };

    plans.push(end);

    for child in Laid::window(node, end).children(node) {
        let inner = if child.style.absolute || grid.is_some() { None } else { room };

        plan_windows_scanning(child, inner, width_is_settled(child, &node.style), plans);
    }
}

/// The `window_end` of each node a plan visits, in the order [`plan_windows`] visits them.
#[cfg(test)]
fn planned_windows(node: &Node, plans: &mut Vec<usize>) {
    plans.push(node.window_end);

    for child in Laid::window(node, node.window_end).children(node) {
        planned_windows(child, plans);
    }
}

/// Requires every node's [`ChildScan`] to equal a count of its children as they are now.
#[cfg(test)]
fn check_child_scans(node: &Node) {
    let children = &node.children;
    let expected = ChildScan {
        after_pinned: children.len()
            - children.iter().rposition(pinned).map_or(0, |index| index + 1),
        not_stacking: children.iter().filter(|child| !stacks_plainly(child, &node.style)).count(),
    };

    assert_eq!(node.child_scan, expected, "the kept scan of node {} is stale", node.id);

    for child in children {
        check_child_scans(child);
    }
}

/// Plans the windows of the next pass as [`plan_windows`] does and, in tests, requires the plan
/// the scanning implementation makes and a kept scan on every node that matches its children.
fn plan_next_cut(page: &mut Node, room: f32) -> usize {
    #[cfg(test)]
    let expected = {
        let mut plans = Vec::new();

        plan_windows_scanning(page, Some(room), true, &mut plans);
        plans
    };

    let count = plan_windows(page, Some(room), true);

    #[cfg(test)]
    {
        let mut plans = Vec::new();

        planned_windows(page, &mut plans);
        assert_eq!(plans, expected, "the window plan differs from the scanning one");
        check_child_scans(page);
        WINDOW_PLANS_CHECKED.with(|checked| checked.set(checked.get() + 1));
    }

    count
}

/// The narrowest and widest content of each column of an automatic table.
type ColumnContent = Rc<[(f32, f32)]>;

/// A group of joined rows of an automatic table, whose columns are sized for the width the
/// table turns out to have.
struct JoinedRows<'a> {
    id: NodeId,
    grid: &'a super::table_grid::Grid,
    table: Rc<AutoTable>,
    columns: ColumnContent,
    gap: f32,
    /// The content width its columns are sized for, when it is known.
    content: Option<f32>,
}

/// How many times a pass sizes the columns of joined rows again: once for each level of tables
/// nested in their cells, as the width of an inner table follows from its cell's.
const MAXIMUM_TABLE_PASSES: usize = 8;

/// What a leaf that stands for a table's content asks for (see [`Pass::stand_in`]).
#[derive(Clone, Copy)]
struct Content {
    /// The narrowest and the widest content of the table.
    least: f32,
    most: f32,
    /// The width it takes where it has the room: its widest content, or more for the columns
    /// with a share of it to hold theirs.
    filled: f32,
}

/// The width around a node, for an automatic table in it whose columns have shares of it.
#[derive(Clone, Copy, PartialEq)]
enum Room {
    /// Given by the page or by a stated width: the table widens in it for its shares to hold.
    Given,
    /// The same, in an item of a flex row or a grid or in a table's cell. Those are sized by the
    /// table's content whatever its shares, and the table widens in the room they get.
    Item,
    /// That of a float or a positioned box in such an item, which is as wide as the table's
    /// content: Chromium leaves the shares out of it.
    Content,
}

struct Pass<'a> {
    tree: TaffyTree<usize>,
    leaves: Vec<&'a Node>,
    /// Taffy ids in the order the nodes are visited, which the frame assignment repeats.
    order: Vec<NodeId>,
    windowed: bool,
    /// The automatic table whose own width this pass measures, so it is not given one.
    unpinned: Option<&'a Node>,
    /// Whether the pass measures min-content: an automatic table without a width then takes its
    /// narrowest content, as its min-content contribution, instead of its widest.
    min_content: bool,
    /// Whether the pass measures the content of a node, and lays out no page.
    measures: bool,
    /// Whether it measures it for the columns or the width of an automatic table, where a field
    /// whose width is a share of its cell has a width of its own.
    table_content: bool,
    /// Set while adding a child of a CSS grid, and taken by the node it is added for: an
    /// automatic table there fits its track instead of taking its widest content.
    grid_item: bool,
    /// Set while adding a group of joined rows of an automatic table, and taken by the node it
    /// is added for: the table, and the content of its columns.
    table: Option<(Rc<AutoTable>, ColumnContent)>,
    /// The groups of joined rows the pass added in automatic tables.
    groups: Vec<JoinedRows<'a>>,
    /// The narrowest and widest content of each automatic table with joined rows, which a leaf
    /// in its first group stands for (see [`Self::stand_in`]).
    contents: Vec<Content>,
    /// Where the node being added is, for the shares of an automatic table in it.
    room: Room,
    /// Whether the pass added a wrapping row, as a line of text and boxes is.
    lines: bool,
    /// Whether the pass placed a float, measured a text beside one, or met a root an earlier
    /// pass left unsettled: its page settles the texts' bands after it
    /// ([`super::float::settle`]).
    floats: bool,
}

/// The children a pass lays out: those before `.0`, and those from `.1` on.
pub(super) fn laid_range(node: &Node, windowed: bool) -> (usize, usize) {
    let laid = laid_out(node, windowed);
    (laid.end, laid.foot)
}

/// The children a pass lays out.
fn laid_out(node: &Node, windowed: bool) -> Laid {
    let len = node.children.len();
    if windowed { Laid::window(node, node.window_end) } else { Laid { end: len, foot: len } }
}

impl<'a> Pass<'a> {
    /// Adds `node` with its Taffy style, and its children. `holds` is whether its content is in a
    /// BFC that holds a float, which [`super::float::apply`] gave for it.
    fn add(
        &mut self,
        node: &'a Node,
        mut style: TaffyStyle,
        holds: bool,
    ) -> Result<NodeId, String> {
        #[cfg(test)]
        NODES_LAID_OUT.with(|laid| laid.set(laid.get() + 1));
        let slot = self.order.len();
        if !self.measures {
            adjusted(node, &mut style);
        }
        let grid_item = std::mem::take(&mut self.grid_item);
        let around = self.room;
        if matches!(node.style.width, Some(Length::Points(_) | Length::Fraction(_))) {
            self.room = Room::Given;
        } else if self.room == Room::Item
            && (node.style.absolute || style.float != taffy::Float::None)
        {
            self.room = Room::Content;
        }

        self.order.push(NodeId::new(0));
        if self.table_content
            && let (Some(field), Some(Length::Fraction(share))) = (&node.field, node.style.width)
        {
            style.size.width = length(field.content_width(share, self.min_content));
        }

        // A root marked unsettled by an earlier pass is settled again, which clears the mark.
        self.floats |= style.float != taffy::Float::None || node.unsettled;
        self.lines |= style.display == Display::Flex
            && style.flex_wrap != FlexWrap::NoWrap
            && matches!(style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        // A columns view is measured as a whole: its content is laid out by a pass of its own.
        // A field on the baseline is a leaf too, which reports where its baseline is.
        let id = if matches!(node.kind, Kind::Text | Kind::Image | Kind::Barcode)
            || node.columns.is_some()
            || (node.field.is_some() && style.align_self == Some(AlignItems::BASELINE))
        {
            self.floats |= !node.bands.is_empty();
            if self.min_content && node.shrinks_to_fit {
                style.size.width = length(0.0);
                style.min_size.width = length(0.0);
            }
            // A share of its track that limits it counts as none while the track is sized.
            style.item_is_replaced = grid_item && node.shrinks_to_fit;
            self.leaves.push(node);
            self.tree.new_leaf_with_context(style, self.leaves.len() - 1)
        } else if let Some(grid) = &node.table_grid {
            style.display = Display::Grid;
            let mut joined = None;
            style.grid_template_columns = match self.table.take() {
                Some((table, columns)) => {
                    let gap = super::table_auto::gap(node);
                    // A pass that measures content has no width to size the columns for.
                    let content = if self.measures { None } else { table.room.get() };
                    // Tracks that are parts of the width would be parts of its least width, where
                    // the width is not known, and so no room at all.
                    if style.min_size.width == length(0.0) {
                        style.min_size.width = auto();
                    }
                    let tracks = grid.shared_columns(&columns, content, gap);
                    joined = Some((grid, table, columns, gap, content));
                    tracks
                }
                None => grid.columns(),
            };
            style.grid_template_rows = vec![auto(); grid.rows.len()];
            let mut children = self.grid_children(node, grid)?;
            if let Some((_, _, columns, gap, _)) = joined.as_ref().filter(|_| !self.measures) {
                let style = TaffyStyle {
                    grid_row: line(1),
                    grid_column: taffy::geometry::Line {
                        start: line(1),
                        end: span(grid.column_count()),
                    },
                    ..TaffyStyle::default()
                };
                let (least, most) = grid.content(columns, *gap);
                children.push(self.stand_in(style, Content { least, most, filled: most })?);
            }
            let added = self.tree.new_with_children(style, &children);
            if let (Ok(id), Some((grid, table, columns, gap, content))) =
                (&added, joined.filter(|_| !self.measures))
            {
                self.groups.push(JoinedRows { id: *id, grid, table, columns, gap, content });
            }
            added
        } else {
            let laid = laid_out(node, self.windowed);
            let mut children = Vec::with_capacity(laid.count(node) + 1);
            let shares = node.auto_table.as_ref().is_some_and(|table| {
                let stated = table.stated.get_or_init(|| super::table_auto::stated(node));
                super::table_auto::has_shares(stated)
            });
            let mut content = None;
            if let Some(table) = &node.auto_table
                && style.size.width == Dimension::auto()
                && !self.unpinned.is_some_and(|unpinned| std::ptr::eq(unpinned, node))
            {
                // A grid item's narrowest is its least width, which its track asks for.
                let least_only = self.min_content && !grid_item;
                let most = super::table_auto::width(node, table, least_only);
                // Shares of a width that is being measured mean nothing yet.
                let filled = if self.measures || self.room == Room::Content {
                    most
                } else {
                    let columns = table.columns.get_or_init(|| super::table_auto::columns(node));
                    let stated = table.stated.get_or_init(|| super::table_auto::stated(node));
                    super::table_auto::width_for_shares(columns, stated, most)
                };
                if grid_item {
                    let least = super::table_auto::width(node, table, true);
                    super::grid::fit_table(&node.style, least, filled, &mut style);
                } else if self.measures || !shares || node.style.display == Flow::Grid {
                    style.size.width = length(most);
                } else {
                    // It is as wide as its shares ask in a room that has the width, and as its
                    // content for a box sized by it: no one width says both, so a leaf in it does.
                    let least = super::table_auto::width(node, table, true);
                    let edges =
                        if node.style.content_box { 0.0 } else { super::table_auto::edges(node) };
                    let inner = |width: f32| (width - edges).max(0.0);
                    content = Some(Content {
                        least: inner(least),
                        most: inner(most),
                        filled: inner(filled),
                    });
                    // Its rows ask for all their content, which the room around it limits: where
                    // it is stretched to that room, only its own width is left to limit.
                    let stretched = style.align_self.is_none_or(|own| own == AlignItems::STRETCH)
                        && style.float == taffy::Float::None
                        && !node.style.absolute;
                    style.max_size.width = match node.style.max_width {
                        Some(Length::Points(points)) if stretched => length(points.min(filled)),
                        Some(Length::Points(points)) => length(points),
                        Some(Length::Fraction(part)) if part < 1.0 => percent(part),
                        _ if stretched => length(filled),
                        _ => percent(1.0),
                    };
                }
            }
            // A box no narrower than its content (`minWidth: "auto"`) would take that from the
            // automatic tables in it at the widest content they are given as their width: it is
            // measured instead, with each table at its narrowest, as a browser measures it:
            // once, from all its content, as the table's columns are.
            if node.measures_least
                && !self.min_content
                && style.min_size.width == LengthPercentageAuto::auto()
            {
                let measure = || measure_width(node, AvailableSpace::MinContent, None, true, false);
                let least = match &node.least_width {
                    Some(least) => *least.get_or_init(measure),
                    None => measure(),
                };
                style.min_size.width = length(least);
            }
            let shared = node
                .shared_columns
                .as_ref()
                .map(|widths| widths.get_or_init(|| shared_widths(node)).clone());
            let table = node.auto_table.as_ref().map(|table| {
                table.columns.get_or_init(|| super::table_auto::columns(node)).clone()
            });
            let stated = node
                .auto_table
                .as_ref()
                .map(|table| table.stated.get_or_init(|| super::table_auto::stated(node)).clone());

            let min_content = self.min_content;
            let measures = self.measures;
            let tracks = table.as_deref().and_then(|columns| {
                super::table_auto::print_tracks(
                    node,
                    columns,
                    stated.as_deref().unwrap_or_default(),
                )
            });
            let grid = node.style.display == Flow::Grid;
            if grid || is_row(&node.style) {
                self.room = Room::Item;
            }
            for child in laid.children(node) {
                // Columns are no row of cells: their content has a pass of its own.
                let row = child.kind == Kind::View
                    && child.table_grid.is_none()
                    && child.columns.is_none();
                children.push(match (&shared, &table) {
                    (Some(widths), _) if row => {
                        self.add_row(node, child, holds, (0.0, None), |cell, style| {
                            if let Some(width) =
                                cell.shared_column.and_then(|column| widths.get(column as usize))
                            {
                                style.flex_basis = length(*width);
                            }
                        })?
                    }
                    (_, Some(columns)) if row => {
                        // The shares are of the row less the space between the columns.
                        let gap =
                            if shares && !measures { super::table_auto::gap(child) } else { 0.0 };
                        let gaps = gap * columns.len().saturating_sub(1) as f32;
                        // A least width of its own may be more than its columns need.
                        let (fits, most) = match (content, node.style.min_width) {
                            (Some(content), None | Some(Length::Auto)) => {
                                (true, Some(content.filled))
                            }
                            (Some(content), Some(Length::Points(least))) => {
                                (false, Some(content.filled.max(least)))
                            }
                            _ => (false, None),
                        };
                        self.add_row(node, child, holds, (gaps, most), |cell, style| {
                            let stated = stated.as_deref().unwrap_or_default();
                            super::table_auto::size_cell(
                                cell,
                                columns,
                                stated,
                                measures,
                                super::table_auto::leading_frame(node),
                                style,
                            );
                            super::table_auto::cover_gaps(cell, columns, stated, gap, fits, style);
                            if !measures
                                && !min_content
                                && let Some(tracks) = &tracks
                                && let Some(first) = cell.shared_column.map(usize::from)
                                && let Some(span) =
                                    tracks.get(first..first + usize::from(cell.span))
                            {
                                style.flex_basis = length(span.iter().sum::<f32>());
                                style.flex_grow = 0.;
                            }
                            // Measured at its widest, a table is as wide as its columns' widest
                            // content together, as in a browser, however its rows share that
                            // content out: each cell is as wide as its columns' widest, which no
                            // content of its own would tell flexbox. A stated column is at its
                            // width.
                            if measures
                                && !min_content
                                && let Some((_, most)) = super::table_auto::spanned(cell, columns)
                            {
                                style.min_size.width = length(most);
                            }
                            // At min-content each cell starts from its narrowest content, as a
                            // table's narrowest is its columns' narrowest; from its widest, flexbox
                            // would shrink the cells only part of the way.
                            if min_content
                                && let Some((least, _)) = super::table_auto::spanned(cell, columns)
                            {
                                style.flex_basis = length(least);
                            }
                        })?
                    }
                    _ => {
                        let mut style = taffy_style(&child.style);
                        let flow = Some(node.style.display);
                        let inner = super::float::apply(&mut style, child, flow, holds);
                        if grid {
                            super::grid::item(&child.style, &mut style);
                            self.grid_item = true;
                        }
                        if child.table_grid.is_some()
                            && let (Some(table), Some(columns)) = (&node.auto_table, &table)
                        {
                            self.table = Some((table.clone(), columns.clone()));
                        }
                        self.add(child, style, inner)?
                    }
                });
            }
            if let Some(content) = content {
                let mut leaf = TaffyStyle::default();
                // It is no row: the space between rows is none beside it.
                if node.style.display == Flow::Flex
                    && !children.is_empty()
                    && let Length::Points(gap) = node.style.row_gap
                {
                    leaf.margin.top = length(-gap);
                }
                children.push(self.stand_in(leaf, content)?);
            }

            self.tree.new_with_children(style, &children)
        }
        .map_err(|_| "Layout failed")?;
        self.room = around;

        self.order[slot] = id;

        Ok(id)
    }

    /// A leaf of `style`, without height, as narrow and as wide as the content of a table. It
    /// gives a box around the table the size the table asks for: the same on every page, whatever
    /// rows the page has, and whatever width the tracks of its joined rows have, which only the
    /// room the table gets sets.
    fn stand_in(&mut self, style: TaffyStyle, content: Content) -> Result<NodeId, String> {
        self.contents.push(content);

        self.tree
            .new_leaf_with_context(style, usize::MAX - (self.contents.len() - 1))
            .map_err(|_| "Table layout failed".to_owned())
    }

    /// Lays the tree out in `space`, each leaf sized by `measure`, and again while the columns of
    /// its joined rows settle for the width their tables got.
    fn compute(
        &mut self,
        root: NodeId,
        space: Size<AvailableSpace>,
        measure: impl Fn(&'a Node, NodeId, Size<Option<f32>>, Size<AvailableSpace>) -> Size<f32>,
    ) -> Result<(), String> {
        for layout in 1..=MAXIMUM_TABLE_PASSES {
            let (leaves, contents) = (&self.leaves, &self.contents);

            self.tree
                .compute_layout_with_measure(root, space, |input, id, context, style| {
                    let leaf = context.map(|leaf| *leaf);
                    let mut output = compute_leaf_layout(
                        input,
                        style,
                        |_, _| 0.0,
                        |known, available| {
                            let Some(leaf) = leaf else { return Size::ZERO };
                            let Some(node) = leaves.get(leaf) else {
                                let content = contents[usize::MAX - leaf];
                                return stand_in_size(content, known, available);
                            };
                            // A field has no content: its box is its size.
                            if node.field.is_some() {
                                return Size::ZERO;
                            }

                            measure(node, id, known, available)
                        },
                    );
                    // Only an item set on the baseline asks for it.
                    if style.align_self == Some(AlignItems::BASELINE)
                        && let Some(node) = leaf.and_then(|leaf| leaves.get(leaf))
                    {
                        let baseline = leaf_baseline(node, output.size);
                        output.baselines.first = baseline;
                        output.baselines.last = baseline;
                    }
                    output
                })
                .map_err(|_| "Layout failed")?;

            // The columns of the last layout stand, sized for it or not.
            if layout == MAXIMUM_TABLE_PASSES || !self.settle_columns()? {
                break;
            }
        }

        Ok(())
    }

    /// Sizes the columns of joined rows for the width their automatic table was laid out at. The
    /// width does not follow from the columns ([`Self::stand_in`]), so this settles. Returns
    /// whether any changed, and the pass is to be laid out again.
    fn settle_columns(&mut self) -> Result<bool, String> {
        let failed = |_| "Table layout failed".to_owned();
        let mut changed = false;

        for group in &mut self.groups {
            let layout = self.tree.layout(group.id).map_err(failed)?;
            let edges = layout.padding.left
                + layout.padding.right
                + layout.border.left
                + layout.border.right;
            let content = layout.size.width - edges;
            if group.content.is_some_and(|known| (known - content).abs() < 0.01) {
                continue;
            }
            group.table.room.set(Some(content));
            // The columns of a group of unknown width are right when their content fits.
            let shared = group.content.replace(content).is_none();
            if shared && group.grid.fits(&group.columns, content, group.gap) {
                continue;
            }
            let mut style = self.tree.style(group.id).map_err(failed)?.clone();
            style.grid_template_columns =
                group.grid.shared_columns(&group.columns, Some(content), group.gap);
            self.tree.set_style(group.id, style).map_err(failed)?;
            changed = true;
        }

        Ok(changed)
    }

    /// A row of a table whose cells `size` sizes from the table's columns: to a shared column's
    /// width, so the column lines up from row to row as a grid track does, or by automatic
    /// table layout. `gaps`, the space between the columns, is left out of the width a share of
    /// the row is of, and `most` limits what the row asks for.
    fn add_row(
        &mut self,
        table: &Node,
        row: &'a Node,
        holds: bool,
        (gaps, most): (f32, Option<f32>),
        size: impl Fn(&Node, &mut TaffyStyle),
    ) -> Result<NodeId, String> {
        let slot = self.order.len();
        self.order.push(NodeId::new(0));

        let mut row_style = taffy_style(&row.style);
        let holds = super::float::apply(&mut row_style, row, Some(table.style.display), holds);
        if let Some(most) = most.filter(|_| !row.style.content_box) {
            row_style.max_size.width = length(most);
        }
        let laid = laid_out(row, self.windowed);
        let mut children = Vec::with_capacity(laid.count(row) + 1);
        // The space goes on the row's padding, and back into it with the margin of an empty item.
        let reversed = row.style.direction == Direction::RowReverse;
        let end = if reversed { LEFT } else { RIGHT };
        let set_aside = match row.style.padding[end] {
            Length::Points(padding) if gaps > 0.0 && is_row(&row.style) => Some(padding + gaps),
            _ => None,
        };
        if let Some(padding) = set_aside {
            let sides = &mut row_style.padding;
            *(if reversed { &mut sides.left } else { &mut sides.right }) = length(padding);
        }
        let around = std::mem::replace(&mut self.room, Room::Item);

        for cell in laid.children(row) {
            let mut style = taffy_style(&cell.style);
            let inner = super::float::apply(&mut style, cell, Some(row.style.display), holds);
            size(cell, &mut style);
            children.push(self.add(cell, style, inner)?);
        }
        self.room = around;
        if set_aside.is_some()
            && let Length::Points(gap) = row.style.column_gap
        {
            // After the cells and one more space.
            let mut style = TaffyStyle { flex_shrink: 0.0, ..TaffyStyle::default() };
            style.size.width = length(0.0);
            let sides = &mut style.margin;
            *(if reversed { &mut sides.left } else { &mut sides.right }) = length(-gaps - gap);
            children.push(self.tree.new_leaf(style).map_err(|_| "Layout failed")?);
        }

        let id = self.tree.new_with_children(row_style, &children).map_err(|_| "Layout failed")?;
        self.order[slot] = id;
        Ok(id)
    }

    fn grid_children(
        &mut self,
        node: &'a Node,
        grid: &super::table_grid::Grid,
    ) -> Result<Vec<NodeId>, String> {
        let mut children = Vec::new();
        for (index, (row, positions)) in node.children.iter().zip(&grid.rows).enumerate() {
            let grid_row = (index + 1) as i16;
            let mut style = taffy_style(&row.style);
            style.grid_row = line(grid_row);
            style.grid_column =
                taffy::geometry::Line { start: line(1), end: span(grid.column_count()) };
            let id = self.tree.new_leaf(style).map_err(|_| "Table layout failed")?;
            children.push(id);
            self.order.push(id);
            for (cell, position) in row.children.iter().zip(positions) {
                let mut style = taffy_style(&cell.style);
                // A cell is an item of the table's grid, so it starts a BFC of its own.
                let inner = super::float::apply(&mut style, cell, Some(Flow::Grid), false);
                style.grid_row =
                    taffy::geometry::Line { start: line(grid_row), end: span(position.height) };
                style.grid_column = taffy::geometry::Line {
                    start: line(position.column),
                    end: span(position.width),
                };
                children.push(self.add(cell, style, inner)?);
            }
        }
        Ok(children)
    }
}

/// Sets on the Taffy style of `node` what the pass before found ([`super::adjust`]).
fn adjusted(node: &Node, style: &mut TaffyStyle) {
    if let Some(follows) = node.follows {
        let margin = |side: usize| points_or_none(node.style.margin[side]);
        // It is as wide as its row, and takes what is left of the line, a little less for the
        // rounding of the sum.
        style.margin.left = length(margin(LEFT) - follows.indent - follows.shift);
        style.margin.right = length(margin(RIGHT) - 2.0 * LAYOUT_UNIT);
        style.size.width = percent(1.0);
        style.min_size.width = length(0.0);
        style.flex_shrink = 0.0;
    }
    if node.nudge != 0.0 {
        style.margin.left = length(points_or_none(node.style.margin[LEFT]) + node.nudge);
    }
    if let Some(widest) = node.widest {
        let edges = if node.style.content_box { super::table_auto::edges(node) } else { 0.0 };
        style.max_size.width = length((widest - edges).max(0.0));
    }
}

/// A length in points, or none for a share or `auto`.
fn points_or_none(value: Length) -> f32 {
    match value {
        Length::Points(points) => points,
        _ => 0.0,
    }
}

/// Whether a node lays its children out in one row, as the items of a CSS flex container: a line of
/// text and boxes wraps.
fn is_row(style: &Style) -> bool {
    style.display == Flow::Flex
        && style.wrap == Wrap::Single
        && matches!(style.direction, Direction::Row | Direction::RowReverse)
}

/// The size of a leaf that stands for the `content` of a table (see [`Pass::stand_in`]).
fn stand_in_size(
    Content { least, most, filled }: Content,
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
) -> Size<f32> {
    let width = known.width.unwrap_or(match available.width {
        AvailableSpace::MinContent => least,
        AvailableSpace::MaxContent => most,
        AvailableSpace::Definite(room) => room.min(filled).max(least),
    });

    Size { width, height: known.height.unwrap_or(0.0) }
}

/// The widest content of each shared column across every row of `node`: the width each takes
/// laid out with no limit, as a grid sizes a content track for all its rows.
fn shared_widths(node: &Node) -> Rc<[f32]> {
    let mut widths: Vec<f32> = Vec::new();

    let rows = node.children.iter().filter(|row| row.columns.is_none());
    for cell in rows.flat_map(|row| row.children.iter()) {
        let Some(column) = cell.shared_column.map(usize::from) else { continue };
        if widths.len() <= column {
            widths.resize(column + 1, 0.0);
        }
        widths[column] = widths[column].max(content_width(cell, AvailableSpace::MaxContent));
    }

    widths.into()
}

/// The width a node takes laid out in `space` across: its narrowest content for `MinContent`,
/// its widest for `MaxContent`.
pub(super) fn content_width(node: &Node, space: AvailableSpace) -> f32 {
    measure_width(node, space, None, false, false)
}

/// The widest content of an automatic table, as its `width`: its content box's when its style
/// sizes the content box. The table is laid out as it is, but for the width the measurement
/// itself is finding.
pub(super) fn table_width(table: &Node, space: AvailableSpace) -> f32 {
    measure_width(table, space, Some(table), true, true)
}

/// The width a cell of an automatic table takes laid out in `space` across.
pub(super) fn cell_width(cell: &Node, space: AvailableSpace) -> f32 {
    measure_width(cell, space, None, false, true)
}

/// The width `node` takes laid out in `space`, all its children laid out, with `unpinned` (an
/// automatic table) left to find its own width: its border box's, or, for `own_box`, the box its
/// style sizes.
fn measure_width(
    node: &Node,
    space: AvailableSpace,
    unpinned: Option<&Node>,
    own_box: bool,
    table_content: bool,
) -> f32 {
    let mut pass = Pass {
        tree: TaffyTree::new(),
        leaves: Vec::new(),
        order: Vec::new(),
        windowed: false,
        unpinned,
        min_content: space == AvailableSpace::MinContent,
        measures: true,
        table_content,
        grid_item: false,
        table: None,
        groups: Vec::new(),
        contents: Vec::new(),
        room: Room::Given,
        lines: false,
        floats: false,
    };
    pass.tree.disable_rounding();

    let mut style = taffy_style(&node.style);
    // The shares of a table are of the width its content needs; its least width comes after.
    if unpinned.is_some()
        && let Some(table) = &node.auto_table
        && super::table_auto::has_shares(
            table.stated.get_or_init(|| super::table_auto::stated(node)),
        )
    {
        style.min_size.width = length(0.0);
    }
    let holds = super::float::apply(&mut style, node, None, false);
    let Ok(id) = pass.add(node, style, holds) else { return 0.0 };
    let none = no_bands();
    let space = Size { width: space, height: AvailableSpace::MaxContent };
    let laid = RefCell::new(Vec::new());
    // A line of text and boxes is measured as it is laid out: a fraction less than its pieces
    // take together would wrap the last one.
    let lines = pass.lines;
    // Measured without the floats beside its texts: a known limit of floats.
    let measured = pass.compute(id, space, |node, id, known, available| match node.kind {
        Kind::Image | Kind::Barcode => measure_image(node, known, available, None, 0.0),
        Kind::View => measure_columns(node, known, available, (None, 0.0), None, id, &laid),
        // Automatic table sizing distributes fractional track contributions before
        // the final content boxes are resolved. Preserve their raw widths here.
        _ => measure_text(node, known, available, &none, !table_content || lines, true),
    });

    let Ok(layout) = measured.and_then(|()| pass.tree.layout(id).map_err(|_| String::new())) else {
        return 0.0;
    };
    let width = if own_box && node.style.content_box {
        let (padding, border) = (layout.padding, layout.border);
        layout.size.width - padding.left - padding.right - border.left - border.right
    } else {
        layout.size.width
    };
    // Its pieces are added up again in the column it gives: no rounding may leave them less.
    if table_content && lines { (width / LAYOUT_UNIT).ceil() * LAYOUT_UNIT } else { width }
}

/// Where the baseline of a leaf `height` points tall is, below the top of its box, for a row
/// that aligns its items on their baselines: a text's is that of its first line, and the middle
/// of a node with `inlineMiddle` sits half its parent's x-height above the parent's baseline,
/// as CSS `vertical-align: middle` places it. A field's is where Chromium puts its control's
/// ([`Field::baseline`](super::fields::Field::baseline)); an image's is its bottom (`None`).
fn leaf_baseline(node: &Node, size: Size<f32>) -> Option<f32> {
    let points = |length: Length| match length {
        Length::Points(points) => points,
        _ => 0.0,
    };
    let style = &node.style;
    let height = size.height;
    if let Some(half_x) = node.inline_middle {
        let (above, below) = (points(style.margin[TOP]), points(style.margin[BOTTOM]));
        return Some((above + height + below) / 2.0 + half_x - above);
    }
    if let Some(field) = &node.field {
        return field.baseline(height);
    }
    if node.kind != Kind::Text {
        return None;
    }
    // A printed multiline control sits on its bottom border, just
    // like its interactive counterpart, not on its first row of text.
    if node.clips_rows() {
        return Some(height);
    }
    // The baseline the text's first line is drawn on.
    let width = size.width
        - points(style.padding[LEFT])
        - points(style.padding[RIGHT])
        - style.border_width[LEFT]
        - style.border_width[RIGHT];
    let line = text_lines(node, width.max(0.0)).first().map(|line| line.y + line.ascent)?;
    Some(points(style.padding[TOP]) + style.border_width[TOP] + line)
}

/// The lines of a text node at `width`, beside the floats of its bands. A text split across
/// pages keeps the lines it has, but for a part moved on from beside floats, which is broken
/// again from where it starts ([`Node::resume`]).
fn text_lines(node: &Node, width: f32) -> Rc<[Line]> {
    if node.lines_kept {
        return match resumed_lines(node, width, &node.bands) {
            Some(lines) => lines.into(),
            None => node.lines.clone(),
        };
    }

    node.text.as_ref().map_or_else(no_lines, |text| {
        text.lines(
            width,
            node.text_indent(width),
            node.text_align(),
            node.text_wrap(),
            node.line_clamp(),
            &node.bands,
        )
    })
}

/// The lines of the part of a text a page break moved on from beside floats, broken again at
/// `width` beside the floats `around`; `None` for any other text.
fn resumed_lines(node: &Node, width: f32, around: &[Band]) -> Option<Vec<Line>> {
    let from = node.resume.filter(|_| node.lines_kept)?;

    node.text.as_ref().map(|text| text.lines_from(width, node.text_align(), from, around))
}

/// Blink stores intrinsic sizes on a 1/64 CSS pixel grid (3/256 pt).
/// Round the measured width to a layout unit once, so nested boxes do not lose a
/// fraction of a layout unit when a parent adds and subtracts its edges.
/// Retain the original fractional advances for painting the glyphs.
fn intrinsic_text_width(width: f32) -> f32 {
    let unit = f64::from(LAYOUT_UNIT);
    ((f64::from(width) / unit).round() * unit) as f32
}

/// Blink's layout unit, 1/64 of a CSS pixel, in points.
pub(super) const LAYOUT_UNIT: f32 = 3.0 / 256.0;

/// The size of a text node, its lines beside the floats `around` describes. A pass that only
/// `measures` leaves out the item it goes on from, which it measures too.
fn measure_text(
    node: &Node,
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    around: &Rc<[Band]>,
    round_intrinsic: bool,
    measures: bool,
) -> Size<f32> {
    let measure_width = |width| if round_intrinsic { intrinsic_text_width(width) } else { width };
    // Taffy passes the known size of the border box but the space available to the content
    // box, already less padding and border: the text breaks at the latter, as break_lines
    // breaks it once the frame is known. The min-content width is the widest piece between two
    // break opportunities, so text set at it breaks between words and never inside one.
    let width = match available.width {
        AvailableSpace::Definite(width) => width,
        AvailableSpace::MaxContent => f32::INFINITY,
        AvailableSpace::MinContent if !node.lines_kept || node.resume.is_some() => {
            let before = node.follows.filter(|_| !measures).map_or(0.0, |follows| follows.indent);
            before + node.text.as_ref().map_or(0.0, |text| measure_width(text.min_content_width()))
        }
        AvailableSpace::MinContent => 0.0,
    };

    let (natural_width, natural_height) = if let Some(lines) = resumed_lines(node, width, around) {
        let widest = lines.iter().map(|line| line.width + line.inset).fold(0.0, f32::max);

        (widest, lines.last().map_or(0.0, |line| line.y + line.height))
    } else if node.lines_kept {
        let widest = node.lines.iter().map(|line| line.width).fold(0.0, f32::max);

        (widest, node.lines.last().map_or(0.0, |line| line.y + line.height))
    } else {
        node.text.as_ref().map_or((0.0, 0.0), |text| {
            text.natural_size(
                width,
                if measures { node.own_indent(width) } else { node.text_indent(width) },
                node.text_align(),
                node.text_wrap(),
                node.line_clamp(),
                around,
            )
        })
    };

    Size {
        width: if known.width.is_some() { width } else { measure_width(natural_width).min(width) },
        height: known.height.unwrap_or(natural_height),
    }
}

/// Measures an image from its specified dimensions, available space and page height.
fn measure_image(
    node: &Node,
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    page_height: Option<f32>,
    page_padding: f32,
) -> Size<f32> {
    // A barcode's natural size is one point per module, quiet zone included.
    let (natural_width, natural_height) = match (&node.picture, &node.vector, &node.barcode) {
        (Some(picture), _, _) => (picture.width, picture.height),
        (_, Some(vector), _) => vector.size(),
        (_, _, Some(barcode)) => {
            let symbol = &barcode.symbol;
            let width = (symbol.columns + 2 * symbol.quiet) as f32;

            match symbol.ratio() {
                Some(ratio) => (width, width / ratio),
                // A linear code's height is free: a fifth of its width, 18 points at least.
                None => {
                    let width = known.width.unwrap_or(width);

                    return Size { width, height: known.height.unwrap_or((width * 0.2).max(18.0)) };
                }
            }
        }
        _ => return Size::ZERO,
    };
    let ratio = natural_width / natural_height;

    let page_area = page_height.map_or(f32::INFINITY, |height| {
        let margin = |side: usize| match node.style.margin[side] {
            Length::Points(points) => points,
            _ => 0.0,
        };

        height - page_padding - margin(TOP) - margin(BOTTOM) - IMAGE_SAFETY_HEIGHT
    });

    let bound = |space: AvailableSpace| match space {
        AvailableSpace::Definite(value) => Some(value),
        _ => None,
    };

    let (at_most_width, at_most_height) = (bound(available.width), bound(available.height));

    match (known.width, known.height) {
        (Some(width), Some(height)) => Size { width, height },
        (Some(width), None) => {
            let scaled = (width / ratio).min(page_area);

            Size { width, height: at_most_height.map_or(scaled, |height| scaled.min(height)) }
        }
        (None, Some(height)) => Size {
            width: at_most_width.map_or(height * ratio, |width| (height * ratio).min(width)),
            height,
        },
        (None, None) => match (at_most_width, at_most_height) {
            (Some(width), Some(height)) if ratio > 1.0 => {
                Size { width, height: (width / ratio).min(height) }
            }
            (Some(width), Some(height)) => Size { width: (height * ratio).min(width), height },
            (Some(width), None) => Size { width, height: (width / ratio).min(page_area) },
            (None, Some(height)) => Size { width: height * ratio, height },
            (None, None) => Size { width: natural_width, height: natural_height },
        },
    }
}

/// What the frame assignment checks after a pass that left children out.
struct Reached {
    /// Where, on the page, the first child left out must start at the earliest.
    threshold: f32,
    proven: bool,
    /// The content of each columns view the pass measured, laid out at a column width.
    columns: Vec<LaidColumns>,
    /// The page the pass lays out, for the images in columns.
    page: Page,
    /// Whether the pass lays out what is still to be paginated: the content of each columns
    /// view is then kept laid out, for the page's cut ([`super::columns::ColumnsView::laid`]).
    keeps_laid: bool,
    /// Whether the pass left some children out.
    left_out: bool,
    /// Why the document is refused, when its columns copy more nodes than it may have.
    refused: Option<String>,
}

/// The height of the page a pass lays out, when it has one, and its vertical padding: what an
/// image is measured against.
pub(super) type Page = (Option<f32>, f32);

/// The content of a columns view, laid out at one column width in a pass.
struct LaidColumns {
    /// The view's place in the pass.
    id: NodeId,
    laid: super::columns::Laid,
    /// The height of the balanced columns, or an even share of the content when `cut`.
    balanced: f32,
    /// Set in a pass that lays out what is still to be paginated when an even share of the
    /// content is taller than a page: the page cuts the view, whatever its columns, so they are
    /// neither balanced nor filled here ([`super::paginate`] fills what the page holds).
    cut: bool,
    source: Source,
}

/// Where the content of a columns view came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The children it was written with.
    Children,
    /// The content it keeps in its `columns`.
    Kept,
}

#[cfg(test)]
thread_local! {
    /// Makes every pass lay the content of columns out whole, to check that leaving out what
    /// the columns of a page cannot reach changes nothing.
    pub(crate) static WHOLE_COLUMNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A copy of the content of a columns view: the one it keeps once it was laid out, whose
/// children are then its columns, or else its children.
fn columns_content(view: &Node) -> (Node, Source) {
    let columns = view.columns.as_deref();
    let kept = columns.and_then(|columns| {
        let laid = columns.laid.borrow();
        columns.flow.as_deref().cloned().or_else(|| laid.as_ref().map(|laid| laid.flow.clone()))
    });

    match kept {
        Some(flow) => (flow, Source::Kept),
        None => (super::columns::flow_of(&mut view.clone()), Source::Children),
    }
}

/// Lays out the content of a columns view in one column `width` points wide: whole, or, when
/// the pass lays out what is still to be paginated, only as far as `count` columns of an empty
/// page (`limit` points high) and the page after them reach.
fn lay_out_columns(
    mut flow: Node,
    width: f32,
    count: usize,
    page: Page,
    limit: Option<f32>,
) -> super::columns::Laid {
    #[cfg(test)]
    let limit = limit.filter(|_| !WHOLE_COLUMNS.get());
    // A page's height for each column and one past the last, and a little for the margins that
    // are dropped where a column starts: a window without it would miss on most pages.
    let extent = limit.map(|limit| limit * (count as f32 * 1.0625 + 1.0));
    let left_out = extent.is_some_and(|extent| lay_out_flow(&mut flow, width, page, Some(extent)));
    if !left_out && extent.is_none() {
        lay_out_flow(&mut flow, width, page, None);
    }
    let extent = extent.filter(|_| left_out).unwrap_or(f32::INFINITY);

    super::columns::Laid { width, page, flow, extent }
}

/// Lays out twice as far down content whose pass left some of it out. Step by step, so that a
/// column that looks a little past what was laid out never costs the rest of a long document.
pub(super) fn lay_out_further(laid: &mut super::columns::Laid) {
    // From a point at least, so that it always grows.
    let extent = laid.extent.max(1.0) * 2.0;
    let left_out = lay_out_flow(&mut laid.flow, laid.width, laid.page, Some(extent));
    laid.extent = if left_out { extent } else { f32::INFINITY };
}

/// The columns of a view whose content a pass kept laid out without filling them, because a page
/// was to cut it, as the last layout of the view makes them when the page keeps it whole after
/// all: one with a set or greatest height, or that may not be cut, or in a view that may not.
pub(super) fn unfilled_columns(view: &Node) -> VecDeque<Node> {
    let Some(columns) = view.columns.as_deref().filter(|_| view.children.is_empty()) else {
        return VecDeque::new();
    };
    let laid = columns.laid.borrow().clone();
    let Some(mut laid) = laid else { return VecDeque::new() };
    let frame = &view.frame;
    let edges = frame.padding[TOP] + frame.padding[BOTTOM] + frame.border[TOP];
    let height = (frame.height - edges - frame.border[BOTTOM]).max(0.0);
    let limited = is_set(view.style.height) || view.style.max_height.is_some();
    let (count, column, gap) = super::columns::used_in(view, columns);

    lay_out_flow(&mut laid.flow, laid.width, laid.page, None);
    let balanced = super::columns::balanced_height(&laid.flow, count, columns.copies());
    let height = if limited { height } else { balanced };
    let copies = columns.copies();
    let pitch = column + gap;
    let (pieces, _) =
        fill_all(laid.flow, view, columns.fill, count, (balanced, height), pitch, copies);

    super::columns::place(frame, pieces, column, gap, view.style.paragraph_rtl == Some(true))
}

/// All the columns of a view that no page cuts: filled first to last in a set `height`, or else
/// `balanced`, in no more than the height given.
fn fill_all(
    flow: Node,
    view: &Node,
    mode: super::columns::Fill,
    count: usize,
    (balanced, height): (f32, f32),
    pitch: f32,
    copies: &Rc<super::columns::Copies>,
) -> (Vec<Node>, super::columns::Charge) {
    let fill = match mode {
        super::columns::Fill::Auto if is_set(view.style.height) => height,
        _ => balanced.min(height),
    };
    super::columns::fill_all(flow, count, fill, pitch, copies)
}

/// The size of a columns view: the width it is given, and the height of its balanced columns.
/// A view with a set height is as tall as that, whatever this says. The content laid out to
/// find it is kept in `laid` for the frame assignment, by the view's place `id` in the pass.
/// `limit`, in a pass that lays out what is still to be paginated, is the height of an empty
/// page: columns whose even share of the content is taller are cut by the page whatever their
/// balanced height, so they are not balanced, and the share stands for it.
fn measure_columns(
    view: &Node,
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    page: Page,
    limit: Option<f32>,
    id: NodeId,
    laid: &RefCell<Vec<LaidColumns>>,
) -> Size<f32> {
    let Some(columns) = view.columns.as_deref() else { return Size::ZERO };
    if columns.filled {
        // The columns a page's cut filled keep their content, as tall as the room it left.
        let frame = &view.frame;
        let sides = frame.padding[LEFT] + frame.padding[RIGHT] + frame.border[LEFT];
        let width = match available.width {
            AvailableSpace::Definite(width) => width,
            _ => (frame.width - sides - frame.border[RIGHT]).max(0.0),
        };
        let tallest = view.children.iter().map(|piece| piece.frame.height).fold(0.0, f32::max);
        return Size { width, height: known.height.unwrap_or(tallest) };
    }
    let em = view.style.font_size.unwrap_or(DEFAULT_FONT_SIZE);
    let width = match available.width {
        AvailableSpace::Definite(width) => width,
        space => {
            // As wide as its content needs in the columns its count names: each column as
            // wide as the content, or the column width when that is wider.
            let content = content_width(&columns_content(view).0, space);
            let count = columns.count.map_or(1.0, f32::from);
            let column = columns.width.map_or(content, |width| width.max(content));

            count * column + (count - 1.0) * columns.gap.unwrap_or(em)
        }
    };
    let (count, column, _) = super::columns::used(columns, width, em);
    let same = |found: &&LaidColumns| found.id == id && (found.laid.width - column).abs() < 0.01;
    let known_balance = laid.borrow().iter().find(same).map(|found| found.balanced);
    let balanced = known_balance.unwrap_or_else(|| {
        // A pass that paginates takes the content, and the frame assignment gives it back.
        let taken = limit.and_then(|_| columns.laid.borrow_mut().take());
        let (content, source) = match taken {
            Some(taken) => (taken.flow, Source::Kept),
            None => {
                let laid = laid.borrow();
                // An earlier measurement in this pass took it, at another width.
                match laid.iter().find(|found| found.id == id) {
                    Some(found) => (found.laid.flow.clone(), found.source),
                    None => columns_content(view),
                }
            }
        };
        let content = lay_out_columns(content, column, count, page, limit);
        let share = content.flow.frame.height / count as f32;
        let cut = limit.is_some_and(|limit| share > limit);
        let balanced = if cut {
            share
        } else {
            super::columns::balanced_height(&content.flow, count, columns.copies())
        };

        laid.borrow_mut().push(LaidColumns { id, laid: content, balanced, cut, source });
        balanced
    });

    Size { width, height: known.height.unwrap_or(balanced) }
}

/// Fills a laid-out columns view with its columns, the pass's `reached` holding its content
/// laid out when the pass measured it: the content is cut into the columns, placed side by
/// side, and they become its children. The content as written is kept for the next layout, and,
/// in a pass that lays out what is still to be paginated, the content laid out as well, for the
/// page's cut; a view that the page cuts anyway is not filled. The columns a page's cut filled
/// are only placed again.
fn assign_columns(node: &mut Node, id: NodeId, reached: &mut Reached) {
    let Some(view) = node.columns.clone() else { return };
    let copies = Rc::clone(view.copies());
    let frame = node.frame;
    let inset = |side: usize| frame.padding[side] + frame.border[side];
    let width = (frame.width - inset(LEFT) - inset(RIGHT)).max(0.0);
    let height = (frame.height - inset(TOP) - inset(BOTTOM)).max(0.0);
    let em = node.style.font_size.unwrap_or(DEFAULT_FONT_SIZE);
    let (count, column, gap) = super::columns::used(&view, width, em);
    let place = |node: &mut Node, pieces: Vec<Node>| {
        // A two-column gutter can straddle an odd layout unit. Resolve
        // the track and the second column's origin independently.
        let (column, gap) = if node.style.chromium_pagination
            && node.style.pixel_metrics
            && node.style.paragraph_rtl != Some(true)
            && count == 2
            && width > gap
            && (gap / 0.75).fract() != 0.
        {
            let unit = 0.75 / 64.;
            let extent = (width / unit).round();
            let space = gap / unit;
            let track = ((extent - space.floor()) / 2.).floor() * unit;
            let next = ((extent + space.round()) / 2.).ceil() * unit;
            (track, next - track)
        } else {
            (column, gap)
        };
        node.children = super::columns::place(
            &frame,
            pieces,
            column,
            gap,
            node.style.paragraph_rtl == Some(true),
        );
        node.child_scan = ChildScan::of(&node.children, &node.style);
        node.window_end = node.children.len();
    };

    if view.filled {
        let mut pieces: Vec<Node> = std::mem::take(&mut node.children).into();
        // A page-number text filled in again is broken into lines in the frame it has.
        pieces.iter_mut().for_each(break_new_lines);
        place(node, pieces);
        return;
    }

    let fill_mode = view.fill;
    // The view's own `columns` is changed in place below, without a copy.
    drop(view);
    let paginating = reached.keeps_laid;
    let same = |found: &LaidColumns| found.id == id && (found.laid.width - column).abs() < 0.01;
    let found = reached
        .columns
        .iter()
        .position(same)
        .or_else(|| reached.columns.iter().position(|found| found.id == id));
    let found = found.map(|index| reached.columns.swap_remove(index));
    let fitted = found.as_ref().is_some_and(same);
    let LaidColumns { laid, balanced, cut, source, .. } = match found {
        Some(found) if fitted => found,
        found => {
            let (flow, source) = found
                .map_or_else(|| columns_content(node), |found| (found.laid.flow, found.source));
            let laid = lay_out_columns(flow, column, count, reached.page, None);
            let balanced = super::columns::balanced_height(&laid.flow, count, &copies);
            LaidColumns { id, laid, balanced, cut: false, source }
        }
    };

    if source == Source::Children {
        let flow = super::columns::flow_of(node);
        Rc::make_mut(node.columns.as_mut().expect("a columns view")).flow = Some(Rc::new(flow));
    }
    let view = Rc::make_mut(node.columns.as_mut().expect("a columns view"));
    if cut {
        *view.laid.get_mut() = Some(laid);
        node.children.clear();
        node.child_scan = ChildScan::of(&node.children, &node.style);
        node.window_end = 0;
        return;
    }
    if !paginating && view.flow.is_none() {
        // What a page's cut left of the content is laid out again from here on.
        view.flow = Some(Rc::new(laid.flow.clone()));
    }
    *view.laid.get_mut() = paginating.then(|| laid.clone());
    // The columns of the last layout go before the new ones are made.
    view.charge = super::columns::Charge::none(&copies);
    node.children.clear();

    let (pieces, charge) =
        fill_all(laid.flow, node, fill_mode, count, (balanced, height), column + gap, &copies);

    place(node, pieces);
    Rc::make_mut(node.columns.as_mut().expect("a columns view")).charge = charge;
}

/// Breaks into lines, in the frames they have, the texts of laid-out content that lost theirs:
/// page-number texts filled in again.
fn break_new_lines(node: &mut Node) {
    if node.kind == Kind::Text && !node.lines_kept && node.lines.is_empty() {
        break_lines(node);
    }
    node.children.iter_mut().for_each(break_new_lines);
}

/// Lays out the content of a columns view in one column `width` points wide, as tall as it
/// grows. Its floats are settled as a page's are. With `extent`, the pass leaves out what it
/// can show to start at least that far down, as a pass over a page does ([`Reach::NextCut`]):
/// returns whether it left anything out.
fn lay_out_flow(flow: &mut Node, width: f32, page: Page, extent: Option<f32>) -> bool {
    // A little more than asked, so that rounding does not spoil the proof.
    plan_windows(flow, extent.map(|extent| extent + 10.0), true);

    let cap = MAXIMUM_FLOAT_PASSES;
    #[cfg(test)]
    let cap = FLOAT_PASS_CAP.get().unwrap_or(cap);
    let mut pass = 1;

    loop {
        let Ok((floats, reached)) = flow_pass(flow, width, page, extent) else { return false };
        if !reached.proven {
            return lay_out_flow(flow, width, page, None);
        }
        let floats = floats || flow.unsettled;
        let settled = !floats || !super::float::settle(flow, extent.is_some(), pass >= cap);
        let settled = !(pass < cap && super::adjust::settle(flow, extent.is_some())) && settled;

        if settled || pass >= cap {
            if !reached.left_out {
                // The window ended at the rows that repeat at the foot: nothing is past it.
                flow.window_end = flow.children.len();
            }
            return reached.left_out;
        }
        pass += 1;
    }
}

/// One Taffy pass over the content of a columns view, over its windows when it has an `extent`.
/// Returns whether it placed a float or measured a text beside one, and what it reached.
fn flow_pass(
    flow: &mut Node,
    width: f32,
    page: Page,
    extent: Option<f32>,
) -> Result<(bool, Reached), String> {
    let (tree, order, floats) = {
        let mut pass = Pass {
            tree: TaffyTree::new(),
            leaves: Vec::new(),
            order: Vec::new(),
            windowed: extent.is_some(),
            unpinned: None,
            min_content: false,
            measures: false,
            table_content: false,
            grid_item: false,
            table: None,
            groups: Vec::new(),
            contents: Vec::new(),
            room: Room::Given,
            lines: false,
            floats: false,
        };
        pass.tree.disable_rounding();

        let mut style = taffy_style(&flow.style);
        let holds = super::float::apply(&mut style, flow, None, false);
        style.size.width = length(width);
        let root = pass.add(flow, style, holds)?;
        let space =
            Size { width: AvailableSpace::Definite(width), height: AvailableSpace::MaxContent };
        let (height, padding) = page;

        pass.compute(root, space, |node, _, known, available| match node.kind {
            Kind::Image | Kind::Barcode => measure_image(node, known, available, height, padding),
            // Columns do not nest: no view is measured in columns.
            Kind::View => Size::ZERO,
            _ => measure_text(node, known, available, &node.bands, true, false),
        })?;

        (pass.tree, pass.order, pass.floats)
    };

    let mut cursor = 0;
    let mut reached = Reached {
        threshold: extent.unwrap_or(0.0),
        proven: true,
        columns: Vec::new(),
        page,
        keeps_laid: false,
        left_out: false,
        refused: None,
    };
    assign(flow, &tree, &order, &mut cursor, extent.is_some(), 0.0, &mut reached);

    Ok((floats, reached))
}

/// The width a node's frame leaves for its text.
pub(super) fn text_width(node: &Node) -> f32 {
    let frame = &node.frame;
    let width = frame.width
        - frame.padding[LEFT]
        - frame.padding[RIGHT]
        - frame.border[LEFT]
        - frame.border[RIGHT];

    width.max(0.0)
}

/// Breaks a text node into lines at the width its frame leaves for them.
pub(super) fn break_lines(node: &mut Node) {
    node.lines = text_lines(node, text_width(node));
}

/// Whether a node is out of flow with a width its style alone sets: a `width`, or both
/// horizontal insets, which stretch it across its containing block. Its content then decides
/// only its height, and its size moves no other node.
///
/// Only a node with no `alignSelf`, or `stretch`, qualifies. Taffy 0.16 puts an absolute child
/// whose insets leave an axis free at its static position in that axis; in the cross axis it
/// reads that from `alignSelf` (else the parent's `alignItems`), and places `stretch` (and
/// `baseline`) at the start edge whatever the child's size, while `center` and the end edges
/// place it by its size. A node naming another `alignSelf` is laid out again instead of relying
/// on where Taffy would keep it.
pub(super) fn out_of_flow_with_set_width(node: &Node) -> bool {
    let style = &node.style;
    let inset =
        |side: usize| matches!(style.inset[side], Some(Length::Points(_) | Length::Fraction(_)));

    style.absolute
        && matches!(style.align_self, None | Some(Align::Stretch))
        && (is_set(style.width) || (inset(LEFT) && inset(RIGHT)))
}

fn assign(
    node: &mut Node,
    tree: &TaffyTree<usize>,
    order: &[NodeId],
    cursor: &mut usize,
    windowed: bool,
    page_top: f32,
    reached: &mut Reached,
) {
    let id = order[*cursor];
    let layout = tree.layout(id).expect("every node was laid out");

    *cursor += 1;

    if node.style.display == Flow::Grid && node.table_grid.is_none() {
        node.grid_tracks = super::grid::laid_tracks(tree.detailed_layout_info(id));
    }

    node.frame = Frame {
        left: layout.location.x,
        top: layout.location.y,
        width: layout.size.width,
        height: layout.size.height,
        padding: [
            layout.padding.top,
            layout.padding.right,
            layout.padding.bottom,
            layout.padding.left,
        ],
        border: [layout.border.top, layout.border.right, layout.border.bottom, layout.border.left],
        margin: [layout.margin.top, layout.margin.right, layout.margin.bottom, layout.margin.left],
    };

    node.measured = true;

    if node.columns.is_some() {
        assign_columns(node, id, reached);
        if let Some(Err(refused)) = node.columns.as_ref().map(|columns| columns.copies().check()) {
            reached.refused = Some(refused);
        }
        return;
    }

    if node.kind == Kind::Text && (!node.lines_kept || node.resume.is_some()) {
        break_lines(node);
    }

    let top = page_top + node.frame.top;
    let laid = laid_out(node, windowed);
    let grid = node.table_grid.is_some();
    let mut visit = |child: &mut Node| {
        assign(child, tree, order, cursor, windowed, top, reached);
        if grid {
            // Taffy lays out all grid cells relative to the grid. Painting and reading
            // order still traverse the logical rows, so keep frames relative to each row.
            for cell in &mut child.children {
                cell.frame.left -= child.frame.left;
                cell.frame.top -= child.frame.top;
            }
        }
    };

    node.children.range_mut(..laid.end).for_each(&mut visit);
    node.children.range_mut(laid.foot..).for_each(&mut visit);

    if laid.leaves_out() {
        reached.left_out = true;
        // The children left out follow the last one laid out, and nothing pulls them up.
        // A float last in the window says nothing about where the next child starts.
        let last = node.children.range(..laid.end).rev().find(|child| {
            !child.style.absolute && !super::float::is_placed(&child.style, node.style.display)
        });
        let bottom = last
            .map(|child| top + child.frame.top + child.frame.height + child.frame.margin_bottom());

        if bottom.is_none_or(|bottom| bottom < reached.threshold) {
            reached.proven = false;
        }
    }
}

/// The page's own vertical padding in points; a percentage is a share of the page height.
pub(super) fn page_padding(page: &Node, page_height: f32) -> (f32, f32) {
    let side = |side: usize| match page.style.padding[side] {
        Length::Points(points) => points,
        Length::Fraction(fraction) => fraction * page_height,
        Length::Auto => 0.0,
    };

    (side(TOP), side(BOTTOM))
}

#[cfg(test)]
thread_local! {
    /// How many layout passes this thread has run, for tests that count them.
    pub(crate) static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many children window planning has looked at to learn what holds for all the children
    /// of a column: whether they all stack plainly, and which is the last one that repeats or is
    /// out of flow.
    pub(crate) static CHILDREN_SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many children the plans of cuts have decided on.
    pub(crate) static CHILDREN_PLANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many nodes this thread's layout passes have laid out.
    pub(crate) static NODES_LAID_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many window plans this thread has compared with the scanning implementation.
    pub(crate) static WINDOW_PLANS_CHECKED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The most layout passes a page with floats takes for the lines beside them to settle.
pub(super) const MAXIMUM_FLOAT_PASSES: usize = 8;

#[cfg(test)]
thread_local! {
    /// A lower cap on the passes of a page with floats, for tests that reach it.
    pub(crate) static FLOAT_PASS_CAP: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    /// The most passes a page with floats took since it was last set, for tests that count them.
    pub(crate) static FLOAT_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Lays the page out. A page with floats is laid out again, each text measured beside the
/// floats the pass before placed ([`super::float::settle`]), until no text's bands change, at
/// most [`MAXIMUM_FLOAT_PASSES`] times; the last pass stands as it is, and the roots of the
/// block formatting contexts that had not settled are marked. Returns false when a pass left
/// children out and could not show that they start below the threshold.
fn run_pass(
    page: &mut Node,
    width: f32,
    page_height: f32,
    height: Option<f32>,
    windowed: bool,
    threshold: f32,
    planned_nodes: usize,
) -> Result<bool, String> {
    let cap = MAXIMUM_FLOAT_PASSES;
    #[cfg(test)]
    let cap = FLOAT_PASS_CAP.get().unwrap_or(cap);
    let mut pass = 1;

    loop {
        let (proven, floats) =
            one_pass(page, width, page_height, height, windowed, threshold, planned_nodes)?;
        // A window that cannot be proven is laid out again whole by the caller.
        if windowed && !proven {
            return Ok(false);
        }
        // A pass that placed no float and measured no text beside one has nothing to settle.
        let floats = floats || page.unsettled;
        let settled = !floats || !super::float::settle(page, windowed, pass >= cap);
        let settled = !(pass < cap && super::adjust::settle(page, windowed)) && settled;

        if settled || pass >= cap {
            #[cfg(test)]
            if floats {
                FLOAT_PASSES.set(FLOAT_PASSES.get().max(pass));
            }
            return Ok(proven);
        }
        pass += 1;
    }
}

/// One Taffy pass over the page. Returns whether it could show that the children it left out
/// start below the threshold, and whether it placed a float or measured a text beside one.
fn one_pass(
    page: &mut Node,
    width: f32,
    page_height: f32,
    height: Option<f32>,
    windowed: bool,
    threshold: f32,
    planned_nodes: usize,
) -> Result<(bool, bool), String> {
    #[cfg(test)]
    PASSES.with(|passes| passes.set(passes.get() + 1));

    let (padding_top, padding_bottom) = page_padding(page, page_height);
    let measured_columns = RefCell::new(Vec::new());
    let page_box = (height, padding_top + padding_bottom);

    let (tree, order, floats) = {
        // Reserved from the window plan, so the layout tree is not moved as it grows.
        let mut pass = Pass {
            tree: TaffyTree::with_capacity(planned_nodes.max(16)),
            leaves: Vec::new(),
            order: Vec::with_capacity(planned_nodes),
            windowed,
            unpinned: None,
            min_content: false,
            measures: false,
            table_content: false,
            grid_item: false,
            table: None,
            groups: Vec::new(),
            contents: Vec::new(),
            room: Room::Given,
            lines: false,
            floats: false,
        };

        pass.tree.disable_rounding();

        let mut root_style = taffy_style(&page.style);
        let holds = super::float::apply(&mut root_style, page, None, false);

        root_style.position = Position::Relative;
        root_style.size = Size { width: length(width), height: height.map_or(auto(), length) };
        root_style.min_size = Size { width: length(0.0), height: length(0.0) };
        root_style.max_size = Size { width: auto(), height: auto() };
        root_style.padding.top = length(padding_top);
        root_style.padding.bottom = length(padding_bottom);

        // A percentage height on a child of the page is a share of the page's content area.
        let content_area = page_height - padding_top - padding_bottom;
        let slot = pass.order.len();
        let laid = laid_out(page, windowed);

        pass.order.push(NodeId::new(0));

        let mut children = Vec::with_capacity(laid.count(page));

        for child in laid.children(page) {
            let mut style = taffy_style(&child.style);
            let inner = super::float::apply(&mut style, child, Some(page.style.display), holds);

            if let Some(Length::Fraction(fraction)) = child.style.height {
                style.size.height = length(fraction * content_area);
            }

            children.push(pass.add(child, style, inner)?);
        }

        let root =
            pass.tree.new_with_children(root_style, &children).map_err(|_| "Layout failed")?;

        pass.order[slot] = root;

        let space = Size {
            width: AvailableSpace::Definite(width),
            height: height.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
        };

        pass.compute(root, space, |node, id, known, available| match node.kind {
            Kind::Image | Kind::Barcode => {
                measure_image(node, known, available, height, padding_top + padding_bottom)
            }
            Kind::View => measure_columns(
                node,
                known,
                available,
                page_box,
                height.is_none().then_some(content_area),
                id,
                &measured_columns,
            ),
            _ => measure_text(node, known, available, &node.bands, true, false),
        })?;

        (pass.tree, pass.order, pass.floats)
    };

    let mut cursor = 0;
    let mut reached = Reached {
        threshold,
        proven: true,
        columns: measured_columns.into_inner(),
        page: page_box,
        keeps_laid: height.is_none(),
        left_out: false,
        refused: None,
    };

    assign(page, &tree, &order, &mut cursor, windowed, 0.0, &mut reached);
    if let Some(refused) = reached.refused {
        return Err(refused);
    }

    Ok((reached.proven, floats))
}

/// Lays the page out with every node. With `height` unset the page grows with its content; with
/// it set, the page is exactly that tall.
pub fn layout_page(
    page: &mut Node,
    width: f32,
    page_height: f32,
    height: Option<f32>,
) -> Result<(), String> {
    crate::inspect::span(crate::inspect::Phase::Layout, || {
        run_pass(page, width, page_height, height, false, 0.0, 0).map(|_| ())
    })
}

/// Lays out the content still to be paginated, with no height limit, as far as `reach` asks, and
/// fills in the page number it will carry first.
pub fn layout_remaining(
    page: &mut Node,
    width: f32,
    page_height: f32,
    page_number: usize,
    reach: Reach,
) -> Result<(), String> {
    crate::inspect::span(crate::inspect::Phase::Layout, || {
        layout_remaining_untimed(page, width, page_height, page_number, reach)
    })
}

fn layout_remaining_untimed(
    page: &mut Node,
    width: f32,
    page_height: f32,
    page_number: usize,
    reach: Reach,
) -> Result<(), String> {
    let (padding_top, padding_bottom) = page_padding(page, page_height);
    let content_area = page_height - padding_top - padding_bottom;
    // Children left out must start below the cut by more than a page's content, so that nothing
    // that decides this cut, or whether a part fits the next page, can involve them.
    let threshold = (page_height - padding_bottom) + content_area;

    if reach == Reach::Everything {
        let planned = plan_windows(page, None, true);
        page.resolve_page_numbers(page_number, page_number, false);

        return run_pass(page, width, page_height, None, false, threshold, planned).map(|_| ());
    }

    let planned = plan_next_cut(page, page_height + content_area);
    page.resolve_page_numbers(page_number, page_number, true);

    if run_pass(page, width, page_height, None, true, threshold, planned)? {
        return Ok(());
    }

    layout_remaining(page, width, page_height, page_number, Reach::Everything)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Reach, grid_window, layout_remaining, plan_windows, run_pass};
    use crate::layout::tree::build;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 10,
        maximum_pixels: 1_000_000,
        maximum_nodes: 5_000,
        maximum_response_bytes: 1 << 24,
    };

    #[test]
    fn automatic_tracks_keep_fractional_text_contributions() {
        let page = json!({"type":"page","properties":{},"children":[{
            "type":"text","properties":{"style":{"fontSize":10.17}},"children":["Fractional width"]
        }]});
        let document = json!({"type":"document","properties":{},"children":[page]});
        let page = build(Some(&document), &LIMITS, None).unwrap().pages.remove(0).node;
        let text = &page.children[0];
        let space = taffy::AvailableSpace::MaxContent;
        let raw = super::cell_width(text, space);
        let rounded = super::content_width(text, space);
        assert_eq!(rounded, super::intrinsic_text_width(raw));
        assert_ne!(raw, rounded, "the test must exercise a fractional track contribution");
    }

    /// A LETTER page holding a table of 400 short rows, about seven pages long.
    fn long_table() -> crate::layout::tree::Node {
        let rows: Vec<_> = (0..400)
            .map(|index| json!({ "type": "text", "properties": { "style": { "fontSize": 10 } }, "children": [format!("Row {index}")] }))
            .collect();

        let table = json!({ "type": "view", "properties": {}, "children": rows });
        let page = json!({ "type": "page", "properties": { "style": { "padding": 32 } }, "children": [table] });
        let document = json!({ "type": "document", "properties": {}, "children": [page] });

        build(Some(&document), &LIMITS, None).expect("a valid layout").pages.remove(0).node
    }

    #[test]
    fn a_pass_lays_out_a_long_column_only_as_far_as_the_next_cut() {
        let mut page = long_table();

        // The first pass knows no heights yet and lays out everything.
        layout_remaining(&mut page, 612.0, 792.0, 1, Reach::NextCut).expect("layout");
        assert_eq!(page.children[0].window_end, 400);

        layout_remaining(&mut page, 612.0, 792.0, 1, Reach::NextCut).expect("layout");

        let table = &page.children[0];

        // About two pages of rows: enough to decide the cut and what fits the next page.
        assert!(
            table.window_end > 100 && table.window_end < 200,
            "window ends at {}",
            table.window_end
        );
        let last = &table.children[table.window_end - 1];

        // The last row laid out reaches past the cut (760) by more than a page's content (728).
        assert!(table.frame.top + last.frame.top + last.frame.height >= 760.0 + 728.0);
    }

    #[test]
    fn a_window_that_cannot_be_proven_is_refused() {
        let mut page = long_table();

        layout_remaining(&mut page, 612.0, 792.0, 1, Reach::NextCut).expect("layout");

        // A window that stops inside the first page leaves out children the cut needs.
        let planned = plan_windows(&mut page, Some(1_520.0), true);
        page.children[0].window_end = 10;

        assert!(!run_pass(&mut page, 612.0, 792.0, None, true, 1_488.0, planned).expect("layout"));
    }
    #[test]
    fn a_tall_float_last_in_a_window_proves_nothing() {
        // Short paragraphs in a block column, a float taller than the threshold is far below
        // its top, and paragraphs after it that start beside it.
        let text = |index: usize| json!({ "type": "text", "properties": { "style": { "fontSize": 10 } }, "children": [format!("Row {index}")] });
        let mut rows: Vec<_> = (0..80).map(text).collect();
        rows.push(json!({ "type": "view", "properties": { "style": { "float": "right", "width": 100, "height": 900 } }, "children": [] }));
        rows.extend((80..160).map(text));
        let room = json!({ "type": "view", "properties": { "style": { "display": "block" } }, "children": rows });
        let page = json!({ "type": "page", "properties": { "style": { "padding": 32 } }, "children": [room] });
        let document = json!({ "type": "document", "properties": {}, "children": [page] });
        let mut page =
            build(Some(&document), &LIMITS, None).expect("a valid layout").pages.remove(0).node;

        layout_remaining(&mut page, 612.0, 792.0, 1, Reach::Everything).expect("layout");
        let room = &page.children[0];
        let (float, next) = (&room.children[80], &room.children[81]);
        let threshold = 1_488.0;
        // The float reaches past the threshold; the paragraph after it starts well above it.
        assert!(room.frame.top + float.frame.top + float.frame.height > threshold);
        assert!(room.frame.top + next.frame.top + next.frame.height < threshold);

        // A window that ends with the float proves nothing about where the next child starts.
        let planned = plan_windows(&mut page, Some(1_520.0), true);
        page.children[0].window_end = 81;

        assert!(
            !run_pass(&mut page, 612.0, 792.0, None, true, threshold, planned).expect("layout")
        );
    }

    /// The first child of a page holding `grid`, built.
    fn built(grid: serde_json::Value) -> crate::layout::tree::Node {
        let page = json!({ "type": "page", "properties": {}, "children": [grid] });
        let document = json!({ "type": "document", "properties": {}, "children": [page] });
        let mut page =
            build(Some(&document), &LIMITS, None).expect("a valid layout").pages.remove(0);

        page.node.children.remove(0).expect("the grid")
    }

    #[test]
    fn only_a_plain_grid_leaves_out_its_tail() {
        let grid = |properties: serde_json::Value| {
            let mut properties = properties;
            properties["style"]["display"] = json!("grid");
            properties["style"]["gridTemplateColumns"] = json!(["100pt", "100pt"]);
            json!({ "type": "view", "properties": properties, "children": [] })
        };

        assert_eq!(grid_window(&built(grid(json!({ "style": {} })))), Some(2));
        // The same rules as a column's: a node that may not be cut, or edges and gaps that pull
        // back up, are laid out whole.
        for properties in [
            json!({ "wrap": false, "style": {} }),
            json!({ "style": { "paddingTop": -4 } }),
            json!({ "style": { "paddingBottom": -4 } }),
            json!({ "style": { "gap": -4 } }),
        ] {
            assert_eq!(grid_window(&built(grid(properties.clone()))), None, "{properties}");
        }
    }
}
