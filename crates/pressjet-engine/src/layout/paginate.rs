//! Pagination: cutting a page that grew past its height into as many pages as it needs.
//!
//! Lay out the remaining content without a height limit and cut at the bottom of the page.
//! Lay out the part above the cut at the real page height and carry the rest to the next page.
//! `fixed` nodes repeat on every page, `break` starts a new page, `wrap: false` keeps a node whole,
//! `keepWithNext` forbids a cut between a node and the start of the next one, and text keeps at
//! least `orphans` lines before a cut and `widows` after it (two by default). A row whose cells
//! would land on different pages moves as a unit when it fits on the next page.
//!
//! A `break` before the first content of a page has no effect, as in Chromium: it would only leave
//! the page blank. The rule holds within a column, through the columns that hold it: nodes that
//! repeat and absolute nodes are not content there, so a header on every page does not make the
//! break that follows it start a page. In a row, a cell that stays counts as content before a
//! break in a later cell, where Chromium would ignore that break.
//!
//! Each rule only removes cut points. When a rule leaves no cut point on a page (a chain of
//! `keepWithNext` taller than a page, a paragraph whose orphans cannot fit an empty page), it is
//! relaxed for that page, as CSS does, so pagination always makes progress. A margin that touches
//! a cut is dropped on the next page unless a `break` forced the cut or falls on it.
//!
//! When the page break can be decided from a prefix, pagination limits the work per page:
//!
//! - Each pass over the remaining content lays out only what can decide the next cut
//!   ([`Reach::NextCut`]): long columns stop a page and a content area below the cut.
//! - A cut is first decided on the laid-out tree ([`plan_cut`]) and then carried out by moving
//!   nodes ([`apply_plan`]): what stays moves onto the page, what follows keeps its place, and
//!   nothing is copied except the nodes that repeat.
//! - A paragraph is shaped once and broken once per width, whichever page it lands on.
//!
//! During an inspected render each plan also keeps a [`Note`] of why it decided what it did, and
//! carrying the plan out reports the decision at the cut on each level, plus every rule relaxed
//! and every node left to overflow. An ordinary render keeps no notes.

use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use super::paged::{FOOTNOTE, GeneratedSpan};
use crate::inspect::{BreakEntry, Decision, Reason};
use crate::layout::columns::{Charge, Room};
use crate::layout::engine::{ChildScan, Reach, foot_start, layout_page, layout_remaining};
use crate::layout::grid::GridCut;
use crate::layout::style::{
    Align, BOTTOM, BOTTOM_LEFT, BOTTOM_RIGHT, Display, LEFT, Length, RIGHT, Style, TOP, TOP_LEFT,
    TOP_RIGHT, Wrap,
};
use crate::layout::tree::{Kind, Node, PageSource, Renumbered, no_bands};

/// Keeps a node from being cut by a rounding error.
const SAFETY_THRESHOLD: f32 = 0.001;
/// How far a last line kept whole may reach into the bottom edge it sits on, beyond that edge.
const EDGE_SLACK: f32 = 1.0;
/// How far from an edge the rounding of sums may leave a frame that is at it.
const ROUNDING: f32 = 0.001;
const DEFAULT_WIDOWS: usize = 2;
const DEFAULT_ORPHANS: usize = 2;

/// What happens to one child of a column at a cut.
enum Fate {
    /// It stays on this page.
    Stays,
    /// It is `fixed`: a copy stays and it moves on to repeat on the next page.
    Repeats,
    /// It moves on whole. `rearmed` when a break rule pushed it, which it then no longer applies.
    MovesOn { rearmed: bool },
    /// It is cut in two.
    Cut(Cut),
}

enum Cut {
    /// The first `kept` lines stay.
    /// `room` is the height from the top of the text's box to the cut.
    Text { kept: usize, room: f32 },
    /// The view's own children are cut `available` points below its top.
    View { available: f32, plan: Plan },
    /// A columns view's content is filled into columns as tall as the room the page leaves.
    Columns(Box<ColumnsCut>),
}

/// The cut of a columns view across pages, as Chromium prints one (CSS Multi-column §8.1):
/// the columns are filled to the room left on the page, first to last, and the content they
/// cannot hold goes on in a new row of columns on the next page. Only that last row is
/// balanced, when the view is laid out there.
struct ColumnsCut {
    /// Points from the top of the view to the cut.
    available: f32,
    /// The columns that stay, placed in the view: none when the room holds nothing. The cut
    /// fills them again when it is carried out, with what goes on.
    pieces: VecDeque<Node>,
    /// Whether the view is a cell of a row or of a grid's band: it keeps its place there for as
    /// long as the row goes on, also when its columns have ended.
    beside: bool,
    /// Whether the columns that the pass balanced stay as they are, as they all end above the
    /// cut: only the box, as tall as its row, goes on.
    balanced: bool,
    /// The height of the columns of the next page ([`next_room`]).
    next: f32,
    /// Whether the columns hold all the content.
    holds_all: bool,
    /// The nodes copied into `pieces`.
    _charge: Option<Charge>,
}

/// Why a plan decided the fate of one child, kept only during an inspected render.
#[derive(Clone, Copy)]
struct Note {
    reason: Reason,
    /// Points from the top of the child to the cut.
    remaining: f32,
    needed: f32,
    /// For text: the lines that stay and the lines that move on.
    lines: Option<(usize, usize)>,
}

/// What a cut knows of where the list it plans is.
#[derive(Clone, Copy, Default)]
pub(super) struct Above {
    /// Whether anything flows on this page before the list.
    pub(super) flow: bool,
    /// An unbreakable chain reaches this list from the start of the page.
    pub(super) pinned: bool,
    /// The one earlier cut is already being planned. Do not retry inside it.
    pub(super) backing_up: bool,
    /// Whether any of it is content that flows: neither `fixed` nor absolute.
    pub(super) content: bool,
    /// Whether the cut is one between columns. The size of a box out of the flow makes no cut
    /// there ([`plan_absolute`]).
    pub(super) in_columns: bool,
    /// Whether the list is laid out side by side, as the cells of a row or of a grid's band are.
    pub(super) beside: bool,
    /// The height that what repeats around the list takes from the next page as well: a header
    /// above it, a footer below it.
    pub(super) repeats: f32,
    /// Whether the flow of the page holds columns, and every page the list goes on to plans its
    /// cut again, however little is left of it: the list of the page itself, or of a box with a
    /// forced break in it, in such a list.
    pub(super) again: bool,
    /// Whether what stacks in the list, at any depth, is in order ([`in_order`]): the cut is
    /// decided at the first child below it, without a look at all that follows.
    pub(super) in_order: bool,
}

/// The cut of one list of children: a fate for each child up to where the cut was decided.
/// Every later child moves on as it is.
#[derive(Default)]
pub(super) struct Plan {
    fates: Vec<Fate>,
    /// Indices of later `fixed` children whose copies also stay on this page.
    repeated_after: Vec<usize>,
    /// Whether the node of a list in columns that a break rule moves on stays uncut
    /// (`wrap: false`) there: it fits a column, under what repeats.
    uncut: bool,
    /// Whether a rule that keeps content together gave way, as no cut could keep it: the orphans
    /// or widows of a text, a `keepTogether` block, or a chain of `keepWithNext` with nothing
    /// before it.
    pub(super) bent: bool,
    /// Whether a node stays whole here, however tall, only because its first content does not
    /// fit and nothing before it lets it move on: all that follows that content stays with it.
    pub(super) stuck: bool,
    /// Whether to keep notes: only while an inspected render runs.
    explains: bool,
    /// The reasons behind the fates, by child index. Empty unless `explains`.
    notes: Vec<(usize, Note)>,
    /// Set on the plan of a CSS grid: the row band the cut falls before or through.
    grid_cut: Option<GridCut>,
    /// Whether a forced break of an absolute box, or inside one, made the cut of a column.
    absolute_break: bool,
    /// The height that every later page has for the list ([`Above::again`]), when it is planned
    /// there again: an absolute box below that goes on to the page its offset falls on
    /// ([`bring_up`]). With it, the height of an empty page.
    again: Option<(f32, f32)>,
}

impl Plan {
    /// The cuts of columns are tried many times to fill and to balance them, and none is a break
    /// of a page: only the cut of the columns view itself is reported.
    fn new(in_columns: bool) -> Self {
        Plan { explains: !in_columns && crate::inspect::is_on(), ..Plan::default() }
    }

    /// Notes why the child at `index` met its fate, `remaining` points above the cut.
    fn note(&mut self, index: usize, reason: Reason, remaining: f32, needed: f32) {
        self.note_lines(index, reason, remaining, needed, None);
    }

    fn note_lines(
        &mut self,
        index: usize,
        reason: Reason,
        remaining: f32,
        needed: f32,
        lines: Option<(usize, usize)>,
    ) {
        if self.explains {
            self.notes.push((index, Note { reason, remaining: remaining.max(0.0), needed, lines }));
        }
    }

    /// Whether all of a list of `count` children stays on this page: nothing moves on.
    pub(super) fn keeps_all(&self, count: usize) -> bool {
        self.fates.len() >= count
            && self.repeated_after.is_empty()
            && self.fates.iter().all(|fate| matches!(fate, Fate::Stays | Fate::Repeats))
    }

    /// Whether some content that flows in a list of children stays on this page.
    pub(super) fn keeps_content(&self, nodes: &VecDeque<Node>) -> bool {
        // What is left of a text with a set height has no line, but takes its room.
        fn takes_room(child: &Node) -> bool {
            child.lines.is_empty() && child.style.height.is_some() && child.frame.height > 0.0
        }
        fn kept(fate: &Fate, child: &Node) -> bool {
            flows(child)
                && match fate {
                    Fate::Stays => {
                        has_content(child) || (child.kind == Kind::Text && takes_room(child))
                    }
                    Fate::Repeats | Fate::MovesOn { .. } => false,
                    Fate::Cut(Cut::Text { kept, .. }) => *kept > 0 || takes_room(child),
                    Fate::Cut(Cut::Columns(cut)) => !cut.pieces.is_empty(),
                    // Of a view with nothing in it that flows, the cut divides the box itself.
                    Fate::Cut(Cut::View { plan, .. }) => {
                        !child.children.iter().any(flows)
                            || plan.breaks_after_content(&child.children)
                            || plan
                                .fates
                                .iter()
                                .zip(&child.children)
                                .any(|(fate, child)| kept(fate, child))
                    }
                }
        }

        self.breaks_after_content(nodes)
            || self.fates.iter().zip(nodes).any(|(fate, child)| kept(fate, child))
    }

    /// Whether the break of a box out of the flow made the cut, with some of the list before it.
    fn breaks_after_content(&self, nodes: &VecDeque<Node>) -> bool {
        self.absolute_break && self.takes(nodes, false)
    }

    /// Whether the cut uses up some of a list of children: a node that does not repeat stays
    /// whole, a line stays, or a break is spent. What moves on then holds fewer nodes, lines and
    /// breaks than the list did, and a cut never adds any. A cut that uses up none only takes
    /// strips off boxes: what moves on is no less unless it is also lower.
    pub(super) fn uses_up(&self, nodes: &VecDeque<Node>) -> bool {
        self.takes(nodes, true)
    }

    /// Whether the cut takes a node or a line from a list, or, with `breaks`, a break.
    fn takes(&self, nodes: &VecDeque<Node>, breaks: bool) -> bool {
        self.fates.iter().zip(nodes).any(|(fate, child)| match fate {
            Fate::Stays => !child.is_fixed() && !child.is_place_holder(),
            Fate::Repeats => false,
            Fate::MovesOn { rearmed } => breaks && *rearmed && child.page_break,
            Fate::Cut(Cut::Text { kept, .. }) => *kept > 0,
            Fate::Cut(Cut::View { plan, .. }) => plan.takes(&child.children, breaks),
            Fate::Cut(Cut::Columns(cut)) => !cut.pieces.is_empty(),
        })
    }

    /// Whether the cut divides a node of a list, at any depth, that has to keep together.
    pub(super) fn divides_kept(&self, nodes: &VecDeque<Node>) -> bool {
        self.fates.iter().zip(nodes).any(|(fate, child)| match fate {
            Fate::Cut(Cut::View { plan, .. }) => {
                child.keep_together || plan.divides_kept(&child.children)
            }
            Fate::Cut(_) => child.keep_together,
            _ => false,
        })
    }

    /// Leaves the absolute boxes of a list whole where they are when the box that holds the list
    /// ends in this column: only a box that goes on takes those below the cut with it. Whether it
    /// does is for its content that flows to say, or for its own height (`goes_on`).
    pub(super) fn keep_absolute_with(
        &mut self,
        nodes: &VecDeque<Node>,
        goes_on: impl FnOnce() -> bool,
    ) {
        let moves = |fate: &Fate, child: &Node| flows(child) && !matches!(fate, Fate::Stays);
        let sized = |fate: &Fate, child: &Node| {
            child.style.absolute && !child.is_fixed() && !matches!(fate, Fate::Stays)
        };
        if self.absolute_break
            || self.fates.len() < nodes.len()
            || !self.fates.iter().zip(nodes).any(|(fate, child)| sized(fate, child))
            || self.fates.iter().zip(nodes).any(|(fate, child)| moves(fate, child))
            || goes_on()
        {
            return;
        }
        for (fate, child) in self.fates.iter_mut().zip(nodes) {
            if sized(fate, child) {
                *fate = Fate::Stays;
            }
        }
    }

    /// Whether nothing of the list stays on this page.
    fn keeps_nothing(&self) -> bool {
        self.repeated_after.is_empty()
            && self.fates.iter().all(|fate| matches!(fate, Fate::MovesOn { .. }))
    }
}

fn line_top(node: &Node, index: usize) -> f32 {
    let Some(first) = node.lines.first() else { return 0.0 };

    match node.lines.get(index) {
        Some(line) => line.y - first.y,
        None => node.lines.last().map_or(0.0, |last| last.y - first.y + last.height),
    }
}

/// Keep short, unfragmented paragraphs intact by default. Non-default line
/// limits, sized boxes and continuations use the usual line-breaking rules.
fn short_paragraph(node: &Node) -> bool {
    node.kind == Kind::Text
        && node.style.orphans.map_or(DEFAULT_ORPHANS, usize::from) == DEFAULT_ORPHANS
        && node.style.widows.map_or(DEFAULT_WIDOWS, usize::from) == DEFAULT_WIDOWS
        && !has_set_height(node)
        && node.style.min_height.is_none()
        && node.lines.len() <= DEFAULT_ORPHANS + DEFAULT_WIDOWS
        && node.lines.first().is_some_and(|line| line.glyphs.start == 0)
}

/// The number of lines that stay on the current page, and whether `orphans` and `widows` were
/// relaxed to find them. `can_move` says whether anything else flows on this page before the
/// text: when nothing does, a paragraph whose rules leave no cut point is cut where the page ends
/// instead of moving on to an identical page.
///
/// Between columns (`in_columns`) the orphans alone are a rule, as in Chromium: once they fit, the
/// widows take what lines they can without them, and the text is cut here in any case. So is it
/// in the last column of a page, whose end is one of the page as well.
fn line_break(node: &Node, height: f32, can_move: bool, in_columns: bool) -> (usize, bool) {
    let count = node.lines.len();
    // The lines start below the text's own top padding and border.
    let available = height - node.frame.top - node.frame.padding[TOP] - node.frame.border[TOP];
    let orphans = node.style.orphans.map_or(DEFAULT_ORPHANS, usize::from);
    let widows = node.style.widows.map_or(DEFAULT_WIDOWS, usize::from);

    let sliced = (0..count)
        .find(|index| line_top(node, *index) + node.lines[*index].height > available)
        .unwrap_or(count);

    if sliced == 0 || sliced == count {
        (sliced, false)
    } else if (in_columns || node.style.chromium_pagination) && sliced >= orphans {
        let least = orphans.max(1);
        let mut kept = sliced.min(count.saturating_sub(widows)).max(least);
        while resumes(node) && kept > least && lines_moved(node, kept, widows) < widows {
            kept -= 1;
        }
        // A column that could not hold the last lines the widows ask for, but for those that the
        // orphans take, is too low: balancing looks for a higher one, as Chromium does.
        let starts = node.lines[0].glyphs.start == 0;
        let together = widows.min(if starts { count.saturating_sub(orphans) } else { count });

        (kept, !can_move && sliced < together)
    } else if sliced < orphans || count < orphans + widows {
        if can_move { (0, false) } else { (sliced, true) }
    } else {
        let mut kept = sliced.min(count - widows);

        // The lines that move on from beside floats are broken again, wider: fewer of them may
        // be left for the next page, so the cut moves up until they are enough.
        if resumes(node) {
            while kept > orphans.max(1) && lines_moved(node, kept, widows) < widows {
                kept -= 1;
            }
            if lines_moved(node, kept, widows) < widows {
                return if can_move { (0, false) } else { (sliced, true) };
            }
        }

        (kept, false)
    }
}

/// Whether the part of a text that a cut moves on is broken again on the next page: the text
/// went round floats of the layout ([`Node::bands`]), which do not follow it there. A text
/// with its own `floatExclusion` or `maxLines` keeps its lines, as it always did.
fn resumes(node: &Node) -> bool {
    !node.bands.is_empty()
        && node.line_clamp().is_none()
        && node.text.as_ref().is_some_and(|text| !text.has_exclusion())
}

/// How many lines, counted up to `most`, a text cut after `kept` lines takes on the next page. A
/// part broken again there ([`resumes`]) is counted at full width: the floats it went round stay
/// on this page.
fn lines_moved(node: &Node, kept: usize, most: usize) -> usize {
    let moved = node.lines.len().saturating_sub(kept);
    let (Some(text), Some(line)) = (node.text.as_ref(), node.lines.get(kept)) else {
        return moved;
    };
    if !resumes(node) {
        return moved;
    }

    text.count_lines_from(super::engine::text_width(node), line.glyphs.start, most)
}

/// The part of a cut node that stays loses its bottom edge; the part that moves loses its top.
pub(super) fn open_bottom(node: &mut Node) {
    node.style.margin[BOTTOM] = Length::ZERO;
    node.style.padding[BOTTOM] = Length::ZERO;
    node.style.border_width[BOTTOM] = 0.0;
    node.style.radius[BOTTOM_LEFT] = Length::ZERO;
    node.style.radius[BOTTOM_RIGHT] = Length::ZERO;
}

pub(super) fn open_top(node: &mut Node) {
    node.style.margin[TOP] = Length::ZERO;
    node.style.padding[TOP] = Length::ZERO;
    node.style.border_width[TOP] = 0.0;
    node.style.radius[TOP_LEFT] = Length::ZERO;
    node.style.radius[TOP_RIGHT] = Length::ZERO;
    node.frame.top = 0.0;
    // Its size is no longer the one its frame records.
    node.measured = false;
    // What moves on starts at an unforced cut, whatever break the node started with: a break
    // re-armed when the node moved on whole was spent on the page it started on, and its side
    // (`break-before: right`) must not add a blank page before the continuation.
    node.page_break = false;
    node.forced_start = false;
}

fn has_content(node: &Node) -> bool {
    if node.is_place_holder() {
        return false;
    }
    match node.kind {
        Kind::Text => !node.lines.is_empty(),
        Kind::Image | Kind::Barcode => true,
        _ => {
            node.children.is_empty()
                || node.children.iter().any(|child| child.is_fixed() || has_content(child))
        }
    }
}

/// Whether the part of `node` that a cut keeps on this page has content.
fn kept_has_content(node: &Node, cut: &Cut) -> bool {
    match cut {
        Cut::Text { kept, .. } => *kept > 0,
        Cut::Columns(cut) => !cut.pieces.is_empty(),
        Cut::View { plan, .. } => {
            plan.keeps_nothing()
                || !plan.repeated_after.is_empty()
                || plan.fates.iter().zip(&node.children).any(|(fate, child)| match fate {
                    Fate::Stays => child.is_fixed() || has_content(child),
                    Fate::Repeats => true,
                    Fate::Cut(cut) => kept_has_content(child, cut),
                    Fate::MovesOn { .. } => false,
                })
        }
    }
}

/// Moves on, with a text that goes on from the items before it on its line
/// ([`super::adjust::Follows`]) and has no line above the cut, those items: they are one line.
fn keep_line_whole(row: &Node, cut: &mut Cut) {
    let Cut::View { plan, .. } = cut else { return };
    if !row.continues_text {
        return;
    }
    // The compiler represents whitespace-separated atomic inlines as a
    // wrapping row. At a page cut, count their visual lines, not the
    // individual boxes. Move complete lines to satisfy widows only when
    // enough lines remain for orphans.
    if row.style.chromium_pagination
        && row.style.column_gap != Length::ZERO
        && row.style.wrap == Wrap::Multiple
        && let Some(first) =
            plan.fates.iter().position(|f| matches!(f, Fate::MovesOn { rearmed: false }))
        && plan.fates[..first].iter().all(|f| matches!(f, Fate::Stays))
        && plan.fates[first..].iter().all(|f| matches!(f, Fate::MovesOn { rearmed: false }))
        && row.children.iter().all(|item| {
            !item.style.absolute && item.follows.is_none() && !starts_with_forced_break(item)
        })
    {
        let widows = row.style.widows.map_or(DEFAULT_WIDOWS, usize::from);
        let orphans = row.style.orphans.map_or(DEFAULT_ORPHANS, usize::from).max(1);
        let mut start = row.children.len();
        for _ in 0..widows {
            if start == 0 {
                break;
            }
            start = super::adjust::line_start(row, start - 1);
        }
        if start < first {
            let mut before = start;
            for _ in 0..orphans {
                if before == 0 {
                    return;
                }
                before = super::adjust::line_start(row, before - 1);
            }
            for fate in &mut plan.fates[start..first] {
                *fate = Fate::MovesOn { rearmed: false };
            }
        }
        return;
    }
    let moved = (1..plan.fates.len()).find(|index| {
        let text = &row.children[*index];
        text.follows.is_some()
            && match &plan.fates[*index] {
                Fate::MovesOn { .. } => true,
                Fate::Cut(cut) => !kept_has_content(text, cut),
                Fate::Stays | Fate::Repeats => false,
            }
    });
    if let Some(moved) = moved {
        for fate in &mut plan.fates[super::adjust::line_start(row, moved - 1)..] {
            *fate = Fate::MovesOn { rearmed: false };
        }
    }
}

/// Whether the cut of a cell shows some of its content on this page: a line, a block, or a box
/// with a height of its own. A box that is only as tall as its row shows none.
fn shows_content(cell: &Node, cut: &Cut) -> bool {
    match cut {
        Cut::Text { kept, .. } => *kept > 0,
        Cut::Columns(cut) => !cut.pieces.is_empty(),
        Cut::View { plan, .. } => {
            cell.style.min_height.is_some()
                || has_set_height(cell)
                || !plan.repeated_after.is_empty()
                || plan.fates.iter().zip(&cell.children).any(|(fate, child)| match fate {
                    Fate::Stays => {
                        has_content(child)
                            && (child.kind != Kind::View
                                || !child.children.is_empty()
                                || child.style.min_height.is_some()
                                || has_set_height(child))
                    }
                    Fate::Repeats => true,
                    Fate::Cut(cut) => shows_content(child, cut),
                    Fate::MovesOn { .. } => false,
                })
        }
    }
}

/// Cuts the cells with nothing to show that were to move on from a row: a cell after them shows
/// something on this page, and is laid out beside them.
fn keep_places(plan: &mut Plan, passed: &mut Vec<(usize, Cut)>) {
    for (index, cut) in passed.drain(..) {
        plan.fates[index] = Fate::Cut(cut);
    }
}

/// Whether the cut of a cell shows nothing of it on this page because it has nothing to show: a
/// text with no lines, or whose lines are all on earlier pages, or a view with nothing but such
/// cells, stretched as far as the row goes. The cells beside it are cut as if it were not there:
/// it would be there again, the same, on every page the row goes on to. One with a height of its
/// own is a box that gets shorter from page to page.
fn shows_nothing(cell: &Node, cut: &Cut) -> bool {
    if cell.style.min_height.is_some() || has_set_height(cell) {
        return false;
    }
    match cut {
        Cut::Text { .. } => cell.lines.is_empty(),
        Cut::View { plan, .. } => {
            plan.repeated_after.is_empty()
                && plan.fates.len() == cell.children.len()
                && plan.fates.iter().zip(&cell.children).all(|(fate, child)| match fate {
                    Fate::Stays => child.kind == Kind::Text && !has_content(child),
                    Fate::Cut(cut) => shows_nothing(child, cut),
                    Fate::Repeats => true,
                    Fate::MovesOn { .. } => child.kind == Kind::Text && !has_content(child),
                })
        }
        Cut::Columns(cut) => cut.holds_all && cut.pieces.is_empty(),
    }
}

/// The bottom padding and border at the end of a node, with those of the boxes inside it that end
/// there: what may reach past a cut when all the content is above it. A view with a set height
/// ends in space of its own, which a cut divides like content.
fn trailing_edge(node: &Node) -> f32 {
    let frame = &node.frame;
    let own = frame.padding[BOTTOM] + frame.border[BOTTOM];
    if node.kind != Kind::View || node.style.height.is_some() || node.style.min_height.is_some() {
        return own;
    }
    let inner_bottom = frame.height - own;
    let inside = node
        .children
        .iter()
        .filter(|child| flows(child))
        .map(|child| trailing_edge(child) - (inner_bottom - (child.frame.top + child.frame.height)))
        .fold(0.0, f32::max);
    own + inside
}

/// Whether a view's cut keeps all its children whole on this page, at least one of them content
/// that flows, so that nothing but the view's bottom edge would move on.
fn keeps_every_child(view: &Node, cut: &Cut) -> bool {
    let Cut::View { plan, .. } = cut else { return false };

    // A child cut below all its content (a text cut after its last line, a view by this same
    // rule) is whole as well: only its own bottom edge would move on.
    let whole = |fate: &Fate, child: &Node| match fate {
        Fate::Stays | Fate::Repeats => true,
        Fate::Cut(Cut::Text { kept, .. }) => *kept >= child.lines.len(),
        Fate::Cut(cut @ Cut::View { .. }) => keeps_every_child(child, cut),
        Fate::Cut(Cut::Columns(_)) | Fate::MovesOn { .. } => false,
    };

    plan.fates.len() >= view.children.len()
        && plan.repeated_after.is_empty()
        && plan.fates.iter().zip(&view.children).all(|(fate, child)| whole(fate, child))
        && plan
            .fates
            .iter()
            .zip(&view.children)
            .any(|(fate, child)| !matches!(fate, Fate::Repeats) && flows(child))
}

/// A row is torn when, after the cut, a cell with content keeps none of it on this page while
/// another cell does.
fn tears_row(row: &Node, cut: &Cut) -> bool {
    let Cut::View { plan, .. } = cut else { return false };

    if !row.style.is_row() {
        return false;
    }

    let flows = |node: &Node| !node.is_fixed() && !node.style.absolute;
    // Empty continuations of a rowspan contribute borders but no lines.
    // Count them consistently on both sides of the tear test.
    let content = |cell: &Node| {
        has_content(cell)
            && (!row.style.chromium_pagination
                || row.role != Some(super::tree::Role::Row)
                || cell.kind != Kind::View
                || !cell.children.is_empty()
                || cell.style.min_height.is_some()
                || has_set_height(cell))
    };
    let cells = row.children.iter().filter(|cell| flows(cell) && content(cell)).count();

    let staying = plan
        .fates
        .iter()
        .zip(&row.children)
        .filter(|(fate, cell)| {
            flows(cell)
                && match fate {
                    Fate::Stays => content(cell),
                    Fate::Cut(cut) if row.role == Some(super::tree::Role::Row) => {
                        shows_content(cell, cut)
                    }
                    Fate::Cut(cut) => kept_has_content(cell, cut),
                    Fate::Repeats | Fate::MovesOn { .. } => false,
                }
        })
        .count();

    staying > 0 && staying < cells
}

/// Whether a view's cut keeps nothing on this page but copies of repeated nodes that keep with
/// the next one, as a table's header row does in HTML, or of its footer rows: Chromium does not
/// leave a table's header alone at the foot of a page, the first body row stays with it.
fn keeps_only_leading_repeats(view: &Node, cut: &Cut) -> bool {
    let Cut::View { plan, .. } = cut else { return false };
    let (foot, _) = foot_rows(&view.children);
    let leads = |child: &Node| child.is_fixed() && !child.style.absolute && child.keep_with_next;

    plan.fates.iter().any(|fate| matches!(fate, Fate::Repeats))
        && plan.fates.iter().zip(&view.children).enumerate().all(
            |(index, (fate, child))| match fate {
                Fate::Repeats => index >= foot || leads(child),
                Fate::MovesOn { .. } => true,
                Fate::Stays | Fate::Cut(_) => false,
            },
        )
        && plan.repeated_after.iter().all(|index| *index >= foot || leads(&view.children[*index]))
}

/// The rows at the end of a column, after all its content that flows, that repeat at its foot
/// (`repeatAtFoot`, as the HTML compiler writes a table's footer): where they start and how tall
/// they are. Chromium draws a table's footer under the last row on every page the table reaches,
/// so a cut leaves room for them. A trailing node that is only `fixed` reserves nothing.
fn foot_rows(nodes: &VecDeque<Node>) -> (usize, f32) {
    let start = foot_start(nodes);

    if start == nodes.len() || !nodes.iter().take(start).any(flows) {
        return (nodes.len(), 0.0);
    }

    (start, nodes.range(start..).map(|node| node.frame.height).sum())
}

/// [`foot_rows`] of a list in columns: with the margins above the rows, such as the spacing of a
/// table's borders, which takes room as well.
fn foot_rows_in_columns(nodes: &VecDeque<Node>) -> (usize, f32) {
    let (start, height) = foot_rows(nodes);

    (start, height + nodes.range(start..).map(|node| node.frame.margin[TOP]).sum::<f32>())
}

/// Whether the node starts the next page before anything of it is placed: a forced `break`, or a
/// node that may not split and does not fit. A margin that does not fit never moves a node: as in
/// CSS, a margin that meets a page break is dropped. `content_before` says whether content that
/// flows sits on this page before the node: without it, a forced break starts no page.
fn should_break(child: &Node, height: f32, content_before: bool) -> bool {
    if child.is_fixed() {
        return false;
    }

    let bottom = child.frame.top + child.frame.height;

    (child.page_break && content_before) || (height < bottom && !splits(child))
}

/// Whether a node may be cut across pages. A columns view is cut at any height, from the
/// content the pass that laid it out kept ([`plan_columns`]).
fn splits(child: &Node) -> bool {
    child.wrap && child.columns.as_deref().is_none_or(|columns| columns.laid.borrow().is_some())
}

/// Whether a columns view with no set height holds more columns than it has: its forced breaks
/// made them. In print, they go on in a new row on the next page (CSS Multi-column §8.2).
fn overflows_columns(view: &Node) -> bool {
    let Some(columns) = view.columns.as_deref().filter(|columns| columns.laid.borrow().is_some())
    else {
        return false;
    };
    !has_set_height(view) && view.children.len() > super::columns::used_in(view, columns).0
}

/// Whether the columns a pass balanced are no taller than those filled to the room a page's cut
/// leaves them, but for balancing's precision. Rows joined by spans may not pass the room at all:
/// the document is refused for a group that passes its page ([`check_table_grid_fits`]).
fn balanced_within(view: &Node, cut: &ColumnsCut) -> bool {
    let room = cut.available - view.frame.padding[TOP] - view.frame.border[TOP];

    !view.children.is_empty()
        && view.children.iter().all(|column| {
            column.frame.height <= room + super::columns::PRECISION + EDGE_SLACK
                && check_table_grid_fits(column, -column.frame.top, room).is_ok()
        })
}

fn has_set_height(node: &Node) -> bool {
    matches!(node.style.height, Some(Length::Points(_) | Length::Fraction(_)))
}

/// The cut of a columns view whose top is `height` points above the cut in its parent, or that
/// holds more columns than it has: its content, kept laid out by the pass, filled into columns
/// as tall as the room left, by the same cut as a page's, through [`super::columns::fill`].
/// `content_area` is the height of an empty page. When something flows on the page before the
/// view (`above.flow`) and the room holds none of its content (a line, the orphans of a
/// paragraph, a block kept together that fits an empty page), no column is filled: the view
/// moves on whole, as a paragraph does.
fn plan_columns(view: &Node, height: f32, content_area: f32, above: Above) -> Cut {
    let frame = &view.frame;
    let available = height - frame.top;
    let room = (available - frame.padding[TOP] - frame.border[TOP]).max(0.0);
    let next = next_room(view, available, content_area - above.repeats);
    let cut = |pieces, holds_all, _charge| {
        let (beside, balanced) = (false, false);
        Cut::Columns(Box::new(ColumnsCut {
            available,
            pieces,
            beside,
            balanced,
            next,
            holds_all,
            _charge,
        }))
    };
    let nothing = || cut(VecDeque::new(), false, None);
    let Some(columns) = view.columns.as_deref() else { return nothing() };
    let mut laid = columns.laid.borrow_mut();
    let Some(laid) = laid.as_mut() else { return nothing() };

    // Without content that flows, nothing could wait for more room.
    let waits = |child: &Node| flows(child) && has_content(child);
    if above.flow && laid.flow.children.iter().any(waits) {
        let first = plan_cut(
            room,
            content_area,
            &laid.flow.children,
            laid.flow.window_end,
            Above { flow: true, in_columns: true, ..Above::default() },
            laid.flow.style.display,
        );
        if !first.keeps_content(&laid.flow.children) {
            return nothing();
        }
    }

    let (count, column, gap) = super::columns::used_in(view, columns);
    let (filled, holds_all) =
        super::columns::fill_copy(laid, count, Room { height: room, next }, columns.copies());

    let pieces = super::columns::place(
        &view.frame,
        filled.pieces,
        column,
        gap,
        view.style.paragraph_rtl == Some(true),
    );

    cut(pieces, holds_all, Some(filled.charge))
}

/// The height that the columns of a view cut `available` points below its top have at the top of
/// the next page, which has `page` points for them: no more than is left there of the height the
/// view is given, or than the view is tall now where its greatest height limits it.
fn next_room(view: &Node, available: f32, page: f32) -> f32 {
    let frame = &view.frame;
    let foot = frame.padding[BOTTOM] + frame.border[BOTTOM];

    if has_set_height(view) {
        page.min(frame.height - available - foot)
    } else if view.style.max_height.is_some() {
        page.min(frame.height - frame.padding[TOP] - frame.border[TOP] - foot)
    } else {
        page
    }
}

/// The cut inside a child, and whether text relaxed `orphans` and `widows` to find it.
fn plan_split(child: &Node, height: f32, content_area: f32, above: Above) -> (Cut, bool) {
    let above = Above { again: above.again && child.breaks_inside, ..above };
    let mut split = plan_child(child, height, content_area, above);

    if above.again
        && let Cut::View { plan, .. } = &mut split.0
    {
        plan.again = Some((content_area - above.repeats, content_area));
    }
    split
}

// A single automatic track has no parallel items to keep together.
// Its fixed-height items can fragment through unused space just like a column.
fn auto_column(node: &Node) -> bool {
    node.style.chromium_pagination
        && node.style.display == Display::Grid
        && node.table_grid.is_none()
        && node.style.height.is_none()
        && node.style.grid.as_ref().is_none_or(|g| {
            g.flow == super::grid::GridFlow::Row
                && g.columns.len() <= 1
                && g.rows.is_empty()
                && g.auto_rows.is_none()
        })
        && node.children.iter().all(|item| {
            item.style.grid.as_ref().is_none_or(|g| g.column.is_none() && g.row.is_none())
                && matches!(item.style.height, Some(Length::Points(_)))
                && !item.style.absolute
                && !item.is_fixed()
        })
}

fn crosses_margin(n: &Node, available: f32) -> bool {
    let bottom = n.frame.top + n.frame.height;
    bottom <= available + SAFETY_THRESHOLD
        && bottom + n.frame.margin[BOTTOM] > available + SAFETY_THRESHOLD
}

/// [`plan_split`], but for what later pages do with the child.
fn plan_child(child: &Node, height: f32, content_area: f32, above: Above) -> (Cut, bool) {
    match child.kind {
        Kind::Text => {
            let (kept, relaxed) = line_break(child, height, above.flow, above.in_columns);

            (Cut::Text { kept, room: height - child.frame.top }, relaxed)
        }
        Kind::View if child.columns.is_some() => {
            (plan_columns(child, height, content_area, above), false)
        }
        Kind::View
            if child.style.display == Display::Grid
                && child.table_grid.is_none()
                && !auto_column(child) =>
        {
            (plan_grid(child, height, content_area, above), false)
        }
        _ => {
            let available = height - child.frame.top;
            let (children, end) = (&child.children, child.window_end);
            // When a page ends in a flex item's trailing margin the
            // following gap has no break opportunity on this sheet.
            // Retry the column on a fresh page at most once.
            if above.flow
                && !above.in_columns
                && child.style.chromium_pagination
                && child.style.split_flex_margins
                && child.style.display == Display::Flex
                && !child.style.is_row()
                && available < content_area - above.repeats - SAFETY_THRESHOLD
                && matches!(child.style.row_gap, Length::Points(g) if g>0.)
                && children
                    .iter()
                    .take(end.saturating_sub(1))
                    .any(|n| flows(n) && crosses_margin(n, available))
                && !child.breaks_inside
            {
                return (Cut::View { available, plan: Plan::new(false) }, false);
            }
            let above = Above { beside: child.style.is_row(), ..above };
            // A table row contains parallel flows, not consecutive blocks (CSS Break 3
            // §2.1). A keep-with-next chain cannot cross the boundary of a table cell.
            let table_row = child.role == Some(super::tree::Role::Row);
            // A specified row height is a minimum across fragments. If all
            // cells fit without their vertical alignment space, the first
            // fragment holds their content, and only the unused height follows.
            if table_row
                && !above.in_columns
                && child.style.chromium_pagination
                && !child.keep_together
                && !child.breaks_inside
                && (matches!(child.style.min_height, Some(Length::Points(h)) if h > available)
                    || children.iter().any(|cell| {
                        matches!(cell.style.min_height, Some(Length::Points(h)) if h > available)
                    }))
                && available > 0.0
                && !children.is_empty()
            {
                let mut plan = Plan::new(false);
                if children.iter().all(|cell| simple_cell_fits(cell, available)) {
                    plan.fates.resize_with(children.len(), || Fate::Stays);
                    split_table_cell_boxes(child, available, &mut plan);
                    return (Cut::View { available, plan }, false);
                }
                // A previously fragmented span can cross another page.
                // An empty cell alone cannot start the next row when no
                // actual line fits. Move its full minimum to the next sheet.
                if above.flow && child.frame.height <= content_area
                    && children.iter().any(|cell| cell.children.is_empty())
                    && children.iter().all(|cell| simple_cell_fits(cell, child.frame.height)
                        && (cell.children.is_empty() || !simple_cell_fits(cell, available)))
                {
                    return (Cut::View { available, plan }, false);
                }
            }
            let mut plan = if table_row {
                let mut plan =
                    plan_fits(available, content_area, children, end, above, child.style.display);
                keep_table_cell_boxes(child, available, &mut plan);
                plan
            } else {
                plan_cut(available, content_area, children, end, above, child.style.display)
            };
            if above.in_columns {
                plan.keep_absolute_with(children, || {
                    child.frame.height > available + trailing_edge(child) + EDGE_SLACK
                });
            }

            (Cut::View { available, plan }, false)
        }
    }
}

fn simple_cell_fits(cell: &Node, room: f32) -> bool {
    if cell.is_fixed()
        || cell.style.absolute
        || cell.columns.is_some()
        || has_set_height(cell)
        || matches!(cell.style.min_height, Some(Length::Fraction(_)))
    {
        return false;
    }
    let frame = &cell.frame;
    let edges =
        frame.padding[TOP] + frame.padding[BOTTOM] + frame.border[TOP] + frame.border[BOTTOM];
    let height = match cell.kind {
        Kind::Text => cell.lines.last().map_or(0., |l| l.y + l.height),
        Kind::View if cell.children.len() == 1 && cell.children[0].kind == Kind::Text => {
            let t = &cell.children[0];
            t.frame.height + t.frame.margin[TOP] + t.frame.margin[BOTTOM]
        }
        Kind::View if cell.children.is_empty() => 0.,
        _ => return false,
    };
    edges + height <= room + SAFETY_THRESHOLD
}

/// CSS Tables 3 §6.1: every fragment of a broken row includes all its cells.
/// Replace a whole-cell fate with a cut of its box, keeping the contents on
/// the planned side. This retains the original cell's borders, colspan,
/// width, and shared-column index without introducing another source node.
fn keep_table_cell_boxes(row: &Node, available: f32, plan: &mut Plan) {
    if plan.keeps_nothing() || plan.keeps_all(row.children.len()) {
        return;
    }
    split_table_cell_boxes(row, available, plan);
}

fn split_table_cell_boxes(row: &Node, available: f32, plan: &mut Plan) {
    plan.fates.resize_with(row.children.len(), || Fate::MovesOn { rearmed: false });
    for (cell, fate) in row.children.iter().zip(&mut plan.fates) {
        if cell.kind != Kind::View || cell.columns.is_some() || cell.is_fixed() {
            continue;
        }
        let keeps_all = matches!(fate, Fate::Stays);
        if !keeps_all && !matches!(fate, Fate::MovesOn { .. }) {
            continue;
        }
        let mut cell_plan = Plan::new(false);
        if keeps_all {
            cell_plan.fates = cell
                .children
                .iter()
                .map(|child| if child.is_fixed() { Fate::Repeats } else { Fate::Stays })
                .collect();
        }
        let available = (available - cell.frame.top).clamp(0.0, cell.frame.height);
        *fate = Fate::Cut(Cut::View { available, plan: cell_plan });
    }
}

/// The cut of a CSS grid `height` points below the top of its parent's content: between two of
/// its row bands (see [`grid::rows`](super::grid::rows)), before the first that does not fit,
/// so no item is cut. A band too tall for a page, or one that nothing before it on the page
/// could leave room for, is cut through its items as a row's cells are, each by its own rules.
/// An item that keeps with the next keeps its band with the next band, as `keepWithNext` keeps a
/// node with the next in a column.
fn plan_grid(grid: &Node, height: f32, content_area: f32, above: Above) -> Cut {
    let Above { flow: can_move, content: content_before, .. } = above;
    let available = height - grid.frame.top;
    let bands = super::grid::rows(grid);
    let extent = |band: usize| super::grid::band_extent(grid, &bands[band]);
    let crossing = (0..bands.len()).find(|band| {
        extent(*band).is_some_and(|(_, bottom)| available + SAFETY_THRESHOLD < bottom)
    });
    // A forced break on an item of the first band, with content before the grid, is the grid's
    // own, as CSS carries it up to the container: the grid moves on whole, as a column's view
    // does when its first child breaks. At the top of a page it starts nothing.
    let first_breaks = bands.first().is_some_and(|band| {
        grid.children.range(band.clone()).any(|child| flows(child) && child.page_break)
    });
    if content_before && first_breaks {
        let laid = bands.last().map_or(0, |band| band.end);
        let mut plan = Plan::new(above.in_columns);
        plan.fates = (0..laid).map(|_| Fate::MovesOn { rearmed: false }).collect();
        let (top, bottom) = extent(0).unwrap_or((0.0, grid.frame.height));
        plan.note(0, Reason::ForcedBreak, available - top, bottom - top);
        return Cut::View { available, plan };
    }
    // The first band after the first that holds a forced break with content before it: the cut
    // falls before it when it comes no later than the band that crosses the page, as a forced
    // break between two children of a column does.
    let forced = (1..bands.len()).find(|band| {
        let start = bands[*band].start;
        grid.children.range(bands[*band].clone()).any(|child| flows(child) && child.page_break)
            && (content_before || grid.children.range(..start).any(flows))
    });
    if let Some(band) = forced.filter(|band| crossing.is_none_or(|crossing| *band <= crossing)) {
        let (top, bottom) = extent(band).expect("a band with a break has items");
        let mut plan = grid_band_cut(grid, &bands, band, top, above.in_columns);
        // The band moves on, its breaks spent on this page.
        let end = bands[band].end;
        plan.fates.extend(
            grid.children
                .range(bands[band].clone())
                .map(|child| Fate::MovesOn { rearmed: child.page_break && flows(child) }),
        );
        debug_assert_eq!(plan.fates.len(), end);
        plan.note(bands[band].start, Reason::ForcedBreak, available - top, bottom - top);
        return Cut::View { available: top, plan };
    }

    let Some(mut first) = crossing else {
        // Only the grid's own bottom edge passes the cut, or the items the pass left out.
        let laid = bands.last().map_or(0, |band| band.end);
        let mut plan = Plan::new(above.in_columns);
        plan.fates = grid
            .children
            .range(..laid)
            .map(|child| if child.is_fixed() { Fate::Repeats } else { Fate::Stays })
            .collect();
        if laid < grid.children.len() {
            let kept_bottom = bands.len().checked_sub(1).and_then(extent).map(|(_, bottom)| bottom);
            plan.grid_cut = Some(GridCut { band_top: f32::INFINITY, kept_bottom, torn_from: None });
        }
        return Cut::View { available, plan };
    };
    let (top, bottom) = extent(first).expect("a band that crosses the cut has items");

    // Fixed-height auto rows can break through the empty remainder
    // of each item after all of its line boxes have fitted.
    let may_split = grid.style.chromium_pagination
        && grid.style.grid.as_ref().is_some_and(|s| {
            s.rows.is_empty() && s.auto_rows.is_none() && s.flow == super::grid::GridFlow::Row
        })
        && grid.children.range(bands[first].clone()).all(|item| {
            !item.keep_together
                && !item.breaks_inside
                && matches!(item.style.height, Some(Length::Points(_)))
                && item.kind == Kind::Text
                && item.lines.last().is_some_and(|l| {
                    item.frame.top
                        + item.frame.padding[TOP]
                        + item.frame.border[TOP]
                        + l.y
                        + l.height
                        <= available + SAFETY_THRESHOLD
                })
        });
    if top + SAFETY_THRESHOLD >= available
        || (!may_split
            && bottom - top <= content_area + SAFETY_THRESHOLD
            && (first > 0 || can_move))
    {
        // The cut moves up before the band, and before the bands that keep with it.
        let keeps = |band: usize| {
            grid.children
                .range(bands[band].clone())
                .any(|child| flows(child) && keeps_with_next(child))
        };
        let mut chain = first;
        while chain > 0 && keeps(chain - 1) {
            chain -= 1;
        }
        let chain_top = extent(chain).map_or(top, |(top, _)| top);
        if chain != first && (chain > 0 || can_move) && bottom - chain_top <= content_area {
            first = chain;
        }

        let band_top = extent(first).map_or(top, |(top, _)| top);
        let mut plan = grid_band_cut(grid, &bands, first, band_top, above.in_columns);
        let reason =
            if Some(first) == crossing { Reason::RowKeptWhole } else { Reason::KeepWithNext };
        plan.note(bands[first].start, reason, available - band_top, bottom - band_top);
        // The gutter follows the margin. If the break is still inside
        // the last margin, none of the gutter has been consumed.
        let in_margin = grid.style.chromium_pagination
            && first > 0
            && grid.children.range(bands[first - 1].clone()).any(|n| crosses_margin(n, available));
        return Cut::View { available: if in_margin { available } else { band_top }, plan };
    }

    // The band is cut through its items, the bands above it staying whole.
    let mut plan = plan_cut(
        available,
        content_area,
        &grid.children,
        bands[first].end,
        Above { beside: true, ..above },
        grid.style.display,
    );
    plan.grid_cut =
        Some(GridCut { band_top: top, kept_bottom: None, torn_from: Some(bands[first].start) });
    Cut::View { available, plan }
}

/// The plan of a grid cut between two of its row bands, before band `first`, which starts
/// `band_top` points below the top of the grid's border box: the items written before it stay
/// whole, and the part that stays ends at the bottom of the lowest of them.
fn grid_band_cut(
    grid: &Node,
    bands: &[Range<usize>],
    first: usize,
    band_top: f32,
    in_columns: bool,
) -> Plan {
    let before = ..bands[first].start;
    let kept_bottom = grid
        .children
        .range(before)
        .filter(|child| flows(child))
        .map(|child| child.frame.top + child.frame.height + child.frame.margin_bottom())
        .fold(None, |most: Option<f32>, bottom| Some(most.map_or(bottom, |most| most.max(bottom))));
    let mut plan = Plan::new(in_columns);
    plan.fates = grid
        .children
        .range(before)
        .map(|child| if child.is_fixed() { Fate::Repeats } else { Fate::Stays })
        .collect();
    // The part that stays ends at its last row; the rest starts at the band.
    let kept_bottom = kept_bottom.unwrap_or(band_top);
    plan.grid_cut = Some(GridCut { band_top, kept_bottom: Some(kept_bottom), torn_from: None });
    plan
}

/// Decides how `height` points of a list of children divide between this page and the next.
/// `room` is the height of an empty page, or column: what a node taller than it can never fit.
/// Children from `window_end` on were left out of the last pass: they start well below the cut,
/// so they move on untouched and reach further than anything the cut compares them with.
/// `above` says what comes before the list on this page. `parent` is how the list's parent lays it out, which decides which children are floats.
pub(super) fn plan_cut(
    height: f32,
    room: f32,
    nodes: &VecDeque<Node>,
    window_end: usize,
    above: Above,
    parent: Display,
) -> Plan {
    let mut plan = plan_fits(height, room, nodes, window_end, above, parent);

    keep_with_next(&mut plan, nodes, height, room, above);

    plan
}

/// Whether a node takes part in the flow of its column, where a cut falls between siblings.
pub(super) fn flows(node: &Node) -> bool {
    !node.is_fixed()
        && !node.is_place_holder()
        && !node.style.absolute
        && (node.paged_flags & super::paged::RUNNING == 0
            || !node.paged.as_ref().is_some_and(|paged| paged.running_name.is_some()))
}

/// Whether a view that a page leaves empty would be left so by every later page: all it holds
/// is in the flow and past its own foot, shifted there by an offset, and no break is left to spend
/// or absolute box to raise ([`bring_up`]).
fn stays_below(view: &Node) -> bool {
    let shifted =
        |child: &Node| flows(child) && !child.page_break && child.frame.top >= view.frame.height;

    !view.children.is_empty() && view.children.iter().all(shifted) && !holds_absolute(view)
}

fn holds_absolute(node: &Node) -> bool {
    node.children.iter().any(|child| child.style.absolute || holds_absolute(child))
}

/// Whether the place of a child of a list, laid out as `parent` says, follows what flows before
/// it: not that of a repeated node, nor that of an absolute box with an offset, or in a box that
/// is no block.
fn follows_flow(child: &Node, parent: Display) -> bool {
    let offset = child.style.inset[TOP].or(child.style.inset[BOTTOM]);

    !child.is_fixed() && (!child.style.absolute || (parent.is_block() && offset.is_none()))
}

/// A single line inside nested boxes has no usable internal break.
/// Parallel cells share the same band, so count breaks within them.
fn has_internal_break(node: &Node) -> bool {
    if node.kind == Kind::Text {
        return node.lines.len() > 1;
    }
    if node.kind != Kind::View {
        return false;
    }
    let mut children = node.children.iter().filter(|n| flows(n));
    let Some(first) = children.next() else { return false };
    if node.style.is_row() {
        has_internal_break(first) || children.any(has_internal_break)
    } else {
        children.next().is_some() || has_internal_break(first)
    }
}

/// Find a break in preceding prose or at the last row of a table.
/// Only follow the trailing flow, never split a set of parallel cells.
fn tail_boundary(node: &Node, room: f32) -> Option<f32> {
    // LayoutNG fragmentation_utils.cc, TrySoftBreak and MovePastBreakpoint:
    // a break inside an avoided block cannot outrank a later avoided boundary.
    // Let the normal fit pass try the later break before moving a kept tail.
    if node.style.chromium_pagination && node.keep_together {
        return None;
    }
    if room <= 0.0
        || !splits(node)
        || node.columns.is_some()
        || has_set_height(node)
        || node.style.display == Display::Grid
    {
        return None;
    }
    if node.kind == Kind::Text {
        if !node.style.chromium_pagination && short_paragraph(node) {
            return None;
        }
        let widows = node.style.widows.map_or(DEFAULT_WIDOWS, usize::from).max(1);
        let orphans = node.style.orphans.map_or(DEFAULT_ORPHANS, usize::from).max(1);
        let kept = node.lines.len().checked_sub(widows)?;
        if kept < orphans {
            return None;
        }
        let end = node.frame.padding[TOP]
            + node.frame.border[TOP]
            + line_top(node, kept - 1)
            + node.lines[kept - 1].height;
        return (node.frame.height - end <= room).then_some(end + SAFETY_THRESHOLD);
    }
    if node.kind != Kind::View {
        return None;
    }
    let mut children = node.children.iter().rev().filter(|n| flows(n));
    let last = children.next()?;
    let previous = children.next();
    if node.style.is_row() && previous.is_some() {
        return None;
    }
    let head: f32 =
        node.children.iter().filter(|c| repeats_at_top(c)).map(|c| c.frame.height).sum();
    let (_, foot) = foot_rows(&node.children);
    let after = (node.frame.height - last.frame.top - last.frame.height).max(0.);
    let room = room - head - after;
    if previous.is_some() && last.frame.height <= room && has_content(last) {
        return Some(last.frame.top + foot);
    }
    tail_boundary(last, room).map(|at| last.frame.top + at + foot)
}

/// If a chain cannot move as a unit, try one earlier break in the
/// preceding block. Use the ordinary splitter to preserve repeated rows
/// and shared column widths. A failed attempt leaves the plan untouched.
fn keep_tail(
    plan: &mut Plan,
    nodes: &VecDeque<Node>,
    index: usize,
    area: f32,
    above: Above,
) -> bool {
    let Some(prev) = (0..index).rev().find(|&i| flows(&nodes[i])) else { return false };
    let before = &nodes[prev];
    if !matches!(plan.fates[prev], Fate::Stays) || !keeps_with_next(before) {
        return false;
    }
    let next = &nodes[index].frame;
    let gap = (next.top - before.frame.top - before.frame.height).max(0.);
    let room = area - above.repeats - next.height - gap;
    if before.frame.height <= room
        && ((above.flow && !above.pinned)
            || nodes.range(..prev).filter(|n| flows(n)).any(|n| !keeps_with_next(n)))
    {
        return false; // Normal keep-with-next can move the entire pair.
    }
    // In smart mode a completed table takes priority over keeping the pair together.
    // Move only the following block, even when the table is wrapped.
    if !before.style.chromium_pagination {
        let mut tail = before;
        loop {
            if tail.role == Some(super::tree::Role::Table) {
                plan.note(index, Reason::KeepTogether, area - next.top, next.height);
                return true;
            }
            let Some(last) = tail.children.iter().rev().find(|n| flows(n)) else { break };
            tail = last;
        }
    }
    let Some(boundary) = tail_boundary(before, room) else {
        return false;
    };
    let (cut, _) = plan_split(
        before,
        before.frame.top + boundary,
        area,
        Above { pinned: true, backing_up: true, flow: false, content: false, ..above },
    );
    let valid = match &cut {
        Cut::View { plan, .. } => {
            plan.keeps_content(&before.children)
                && !plan.stuck
                && !plan.keeps_all(before.children.len())
        }
        Cut::Text { kept, .. } => *kept > 0 && *kept < before.lines.len(),
        Cut::Columns(_) => false,
    };
    if !valid || keeps_only_leading_repeats(before, &cut) {
        return false;
    }
    plan.fates[prev] = Fate::Cut(cut);
    plan.note(prev, Reason::KeepWithNext, boundary, before.frame.height);
    true
}

/// Whether no cut may follow the node: its own `keepWithNext`, or that of the last child that
/// flows in a view, as CSS carries `break-after` from a last child to its parent.
fn keeps_with_next(node: &Node) -> bool {
    node.keep_with_next
        || (matches!(node.kind, Kind::View)
            && !matches!(node.role, Some(super::tree::Role::Cell | super::tree::Role::HeaderCell))
            && node.children.iter().rev().find(|child| flows(child)).is_some_and(keeps_with_next))
}

/// Count a single text run even when it is wrapped in an inline box.
fn is_leading_title(node: &Node) -> bool {
    if matches!(node.role, Some(super::tree::Role::Heading(_))) {
        return true;
    }
    if node.kind == Kind::Text {
        return node.lines.len() == 1;
    }
    if node.kind != Kind::View
        || matches!(node.role, Some(super::tree::Role::Table | super::tree::Role::Row))
    {
        return false;
    }
    let mut flow = node.children.iter().filter(|n| flows(n));
    let Some(child) = flow.next() else {
        return false;
    };
    flow.next().is_none() && is_leading_title(child)
}

/// Moves the cut of a column up when it would fall right after a node that keeps with the next.
/// The cut moves to the last earlier place no rule forbids, and the nodes after it move on
/// together. A forced `break` wins over the rule, and so does a chain with nothing before it on
/// the page, which would otherwise move on to an identical page.
fn keep_with_next(
    plan: &mut Plan,
    nodes: &VecDeque<Node>,
    height: f32,
    content_area: f32,
    above: Above,
) {
    // The cut falls before the first child that does not stay whole. A child cut with part of it
    // kept holds the cut inside itself, where its own plan applied the rule.
    let first_moving =
        plan.fates.iter().position(|fate| !matches!(fate, Fate::Stays | Fate::Repeats));

    let cut = match first_moving {
        Some(index) => match &plan.fates[index] {
            Fate::Cut(cut) if kept_has_content(&nodes[index], cut) => return,
            _ => index,
        },
        None if plan.fates.len() < nodes.len() => plan.fates.len(),
        None => return,
    };

    if nodes.get(cut).is_some_and(|node| node.page_break) {
        return;
    }

    let staying: Vec<bool> = (0..cut)
        .map(|index| matches!(plan.fates[index], Fate::Stays) && flows(&nodes[index]))
        .collect();
    let previous = |before: usize| (0..before).rev().find(|index| staying[*index]);
    let Some(mut first) = previous(cut) else { return };

    if !keeps_with_next(&nodes[first]) {
        return;
    }

    let mut earlier = previous(first);

    while let Some(index) = earlier.filter(|index| keeps_with_next(&nodes[*index])) {
        first = index;
        earlier = previous(index);
    }

    let chain_height: f32 = (first..cut).map(|index| nodes[index].frame.height).sum();
    let remaining = height - nodes[first].frame.top;

    // A chain starting at the page edge cannot move wholesale. Inside a
    // later block, however, moving just a leading title still makes progress.
    // Relax the outer boundary first, not the one after a lone title.
    let can_move = above.flow
        && (!above.pinned
            || (!nodes[first].style.chromium_pagination
                && !above.beside
                && !above.backing_up
                && cut == first + 1
                && is_leading_title(&nodes[first])));
    if (earlier.is_none() && !can_move) || chain_height > content_area {
        plan.bent = true;
        plan.note(first, Reason::KeepWithNextChainTooTall, remaining, chain_height);

        return;
    }

    for (index, stays) in staying.iter().enumerate().skip(first) {
        if *stays {
            plan.fates[index] = Fate::MovesOn { rearmed: false };
        }
    }

    // The chain's move replaces the decisions it overrides.
    plan.notes.retain(|(index, note)| *index < first || is_exception(note.reason));
    plan.note(first, Reason::KeepWithNext, remaining, chain_height);
}

/// Whether a reason is reported wherever it occurs, not only at the cut.
fn is_exception(reason: Reason) -> bool {
    matches!(reason.decision(), Decision::Relaxed | Decision::Overflowed)
}

/// The cut of a column by the size of its children and their own rules, before `keepWithNext`.
fn plan_fits(
    height: f32,
    content_area: f32,
    nodes: &VecDeque<Node>,
    window_end: usize,
    above: Above,
    parent: Display,
) -> Plan {
    let Above {
        flow: preceding_flow,
        pinned,
        backing_up,
        content: content_before,
        in_columns,
        beside,
        mut repeats,
        again,
        in_order,
    } = above;
    let end = window_end.min(nodes.len());
    let mut plan = Plan::new(in_columns);
    // A table's footer repeats under the last row that stays: the rows share what it leaves.
    // Every pass lays the footer out, also when the window ends before it.
    let (foot, foot_height) = if in_columns
        || nodes.back().is_some_and(|n| {
            n.style.chromium_pagination && n.repeat_at_foot && n.style.min_height.is_some()
        }) {
        foot_rows_in_columns(nodes)
    } else {
        foot_rows(nodes)
    };
    let height = height - foot_height;
    repeats += foot_height;
    let foot_after_window = if foot >= end { foot } else { nodes.len() };

    let repeated_from = |start: usize| -> Vec<usize> {
        (start..end)
            .filter(|index| nodes[*index].is_fixed())
            .chain(foot_after_window.max(start)..nodes.len())
            .collect()
    };

    // Overlays (fixed and absolute) sit first for layout but were written elsewhere; a node too
    // tall for any page keeps only those written before it, as in the written order.
    let is_overlay = |node: &Node| node.is_fixed() && node.style.absolute;
    let mut page_has_flow = false;
    // Whether a child that flows was already cut: the children below it move on because of that
    // cut.
    let mut cut_above = false;
    // Whether content that flows stays on this page before the child, for its forced break.
    let mut page_has_content = content_before;
    // Whether the page cut columns above: what flows below them goes after them, on the page
    // where they end, also when forced breaks, not their height, made the cut.
    let mut columns_go_on = false;
    let over = |flow: bool, content: bool, repeats: f32| Above {
        flow,
        pinned: false,
        backing_up,
        content,
        in_columns,
        beside: false,
        repeats,
        again,
        in_order,
    };
    // The cells of a row with nothing to show that are to move on ([`shows_nothing`]), with the
    // cut that each gets when it keeps its place instead.
    let mut passed_cells = Vec::new();

    for (index, child) in nodes.iter().enumerate().take(end) {
        #[cfg(test)]
        super::engine::CHILDREN_PLANNED.with(|planned| planned.set(planned.get() + 1));

        let top = child.frame.top;
        let node_height = child.frame.height;
        let remaining = height - top;

        if child.is_fixed() {
            plan.fates.push(Fate::Repeats);
            if !beside {
                repeats += repeated_height(nodes, index);
            }

            continue;
        }

        if in_columns && child.style.absolute {
            let above = over(preceding_flow || page_has_flow, page_has_content, repeats);
            let (fate, reason) = plan_absolute(child, height, content_area, above);
            let breaks = matches!(reason, Some(Reason::ForcedBreak | Reason::BreakInside));

            if let Some(reason) = reason {
                plan.note(index, reason, remaining, node_height);
            }
            plan.fates.push(fate);
            if breaks {
                // What follows the box goes where its break goes, as on pages.
                plan.absolute_break = true;
                plan.repeated_after = repeated_from(index + 1);
                return plan;
            }
            continue;
        }

        if columns_go_on && follows_flow(child, parent) {
            plan.fates.push(Fate::MovesOn { rearmed: false });

            continue;
        }

        if !backing_up
            && !beside
            && !in_columns
            && !cut_above
            && page_has_flow
            && child.keep_together
            && !child.page_break
            && flows(child)
            && child.kind == Kind::View
            && !child.style.is_row()
            && child.role != Some(super::tree::Role::Table)
            && node_height > remaining + SAFETY_THRESHOLD
            && node_height < content_area - repeats
            && keep_tail(&mut plan, nodes, index, content_area, Above { repeats, ..above })
        {
            plan.fates.push(Fate::MovesOn { rearmed: false });
            plan.repeated_after = repeated_from(index + 1);
            return plan;
        }

        if height <= top {
            if !cut_above && flows(child) {
                plan.note(index, Reason::NothingLeftHere, remaining, node_height);
            }
            plan.fates.push(Fate::MovesOn { rearmed: false });
            if in_order && !beside && flows(child) && has_content(child) {
                return plan;
            }

            continue;
        }

        // A float is kept whole, but one taller than a page is cut across pages, as Chromium
        // does: kept whole, what passes the page would be lost.
        let float = super::float::is_placed(&child.style, parent);
        let tall_float = float
            && matches!(child.kind, Kind::View | Kind::Text)
            && node_height > content_area - repeats + SAFETY_THRESHOLD;
        let splits = |child: &Node| splits(child) || tall_float;
        // A float that starts the page's flow and does not fit the room under the repeated nodes
        // would move on to the same room again: it is refused here, as one taller than a page.
        let float_short = float
            && !tall_float
            && !(preceding_flow || page_has_flow)
            && height < top + node_height;

        if (node_height > content_area || float_short) && !splits(child) {
            // It can neither be cut nor fit on any page: it stays and overflows. Only the
            // repeated nodes written before it are on this page.
            plan.note(index, Reason::TallerThanPage, remaining, node_height);
            plan.fates.push(Fate::Stays);

            for (fate, overlay) in plan.fates.iter_mut().zip(nodes) {
                if is_overlay(overlay) && overlay.paint_index > child.paint_index {
                    *fate = Fate::MovesOn { rearmed: false };
                }
            }

            return plan;
        }

        let forced = child.page_break && page_has_content;
        if should_break(child, height, page_has_content) && (forced || !tall_float) {
            // A break with no content before it is ignored: only its size can move the node.
            let reason = if child.page_break && page_has_content {
                Reason::ForcedBreak
            } else {
                Reason::Unsplittable
            };

            plan.note(index, reason, remaining, node_height);
            plan.fates.push(Fate::MovesOn { rearmed: true });
            plan.uncut = in_columns && node_height <= content_area - repeats + SAFETY_THRESHOLD;
            plan.repeated_after = repeated_from(index + 1);

            return plan;
        }

        if height + SAFETY_THRESHOLD < top + node_height
            || (child.columns.is_some() && overflows_columns(child))
        {
            let can_move = preceding_flow || page_has_flow;
            // A fixed-height block in a column can start in the next column
            // before relaxing avoidance, even when it spans multiple columns.
            let next_column = in_columns
                && page_has_flow
                && child.kind == Kind::View
                && child.style.height.is_some();
            // When moving the whole chain would make no progress, fill the
            // remaining space at a child boundary. Carry that constraint
            // through leading wrappers and the parallel flows of a row.
            let chained = !in_columns
                && (pinned || (!beside && !preceding_flow && page_has_flow))
                && (beside || nodes.range(..index).filter(|n| flows(n)).all(keeps_with_next));
            // Prefer a boundary before short prose when the keep chain
            // cannot fit, including anonymous text in a kept wrapper.
            let keep_short = !child.style.chromium_pagination
                && !in_columns
                && !beside
                && !backing_up
                && (chained || child.role == Some(super::tree::Role::Paragraph))
                && node_height <= content_area - repeats
                && short_paragraph(child);
            // In smart pagination an avoided table row takes priority over a keep
            // chain inside its cells. Move it intact if it fits under the repeated
            // header and above the footer on a fresh page.
            let keep_table_row = !child.style.chromium_pagination
                && child.role == Some(super::tree::Role::Row)
                && child.keep_together
                && node_height <= content_area - repeats + SAFETY_THRESHOLD;
            // A cut through the shared bottom rule of a collapsed row
            // would strand a border-only fragment under the next header.
            // Move the row only if it fits below the repeated content.
            // Sized rows, including fragments of a rowspan, consume
            // their minimum across pages even when a rule crosses the cut.
            let cut_through_rule = child.style.chromium_pagination
                && child.style.min_height.is_none()
                && !in_columns
                && child.role == Some(super::tree::Role::Row)
                && !child.breaks_inside
                && node_height <= content_area - repeats + SAFETY_THRESHOLD
                && !child.children.is_empty()
                && child.children.iter().all(|cell| {
                    cell.frame.border[TOP] == 0.
                        && cell.frame.border[BOTTOM] > 0.
                        && node_height - remaining <= cell.frame.border[BOTTOM]
                });
            if can_move
                && (keep_short
                    || cut_through_rule
                    || keep_table_row
                    || (child.keep_together
                        && !(chained && has_internal_break(child))
                        && (node_height <= content_area + SAFETY_THRESHOLD || next_column)))
            {
                plan.note(index, Reason::KeepTogether, remaining, node_height);
                plan.fates.push(Fate::MovesOn { rearmed: false });
                plan.repeated_after = repeated_from(index + 1);
                return plan;
            }
            // CSS Break 3 §4.4: drop orphans/widows before breaking an avoid chain.
            let pinned_text = child.kind == Kind::Text && chained;
            let (mut cut, relaxed) = plan_split(
                child,
                height,
                content_area,
                Above {
                    pinned: chained,
                    ..over(can_move && !pinned_text, page_has_content, repeats)
                },
            );

            keep_line_whole(child, &mut cut);

            // Columns that hold all their content in the room left stay as they are: their
            // balanced height passed the cut by less than balancing's precision. Those balanced
            // to a block taller than the page are cut, so that the others end with the page. A
            // cell as tall as its row passes the cut by more: its box goes on with the row.
            let balanced = matches!(&cut, Cut::Columns(columns) if columns.holds_all
                && !columns.pieces.is_empty() && !has_set_height(child)
                && balanced_within(child, columns));
            let only_edge = || {
                top + node_height - height
                    <= trailing_edge(child) + super::columns::PRECISION + EDGE_SLACK
            };
            if let Cut::Columns(columns) = &mut cut {
                columns.beside = beside;
                columns.balanced = beside && balanced;
            }
            if balanced && (!beside || only_edge()) {
                plan.note(index, Reason::ViewChildren, remaining, node_height);
                plan.fates.push(Fate::Stays);
                page_has_flow = true;
                page_has_content |= flows(child);

                continue;
            }

            // Every child stays: only the view's own bottom padding and border reach past the
            // cut. Chromium does not start a fragment for that edge alone; a piece holding no
            // content would carry a table's repeated header onto a page of its own.
            if keeps_every_child(child, &cut)
                && !(child.style.chromium_pagination
                    && child.role == Some(super::tree::Role::Row)
                    && child.style.min_height.is_some())
                && top + node_height - height <= trailing_edge(child) + EDGE_SLACK
            {
                // Right under the last row comes the table's footer: in columns, which are only
                // as high as the rows and the footer need, that edge would push it past the foot.
                if in_columns && foot_height > 0.0 && can_move {
                    plan.note(index, Reason::NothingLeftHere, remaining, node_height);
                    plan.fates.push(Fate::MovesOn { rearmed: false });
                    plan.repeated_after = repeated_from(index + 1);

                    return plan;
                }
                plan.note(index, Reason::ViewChildren, remaining, node_height);
                plan.fates.push(Fate::Stays);
                page_has_flow = true;
                page_has_content |= flows(child);

                continue;
            }

            // A cut that keeps nothing here moves the node whole: a text cut above its first
            // line, or a view whose children all move on, but for a header row that keeps with
            // them. Cutting it would leave an empty piece on this page and drop its top padding
            // and border on the next.
            if beside && shows_nothing(child, &cut) {
                // A text moves on, and with it the cells after it, unless one of them shows
                // something on this page: then they keep their places in the row.
                let text = matches!(&cut, Cut::Text { .. });
                if (text && can_move) || !passed_cells.is_empty() {
                    plan.note(index, Reason::NothingLeftHere, remaining, node_height);
                    passed_cells.push((index, cut));
                    plan.fates.push(Fate::MovesOn { rearmed: false });
                } else {
                    let (reason, lines) = if text {
                        (Reason::TextLines, Some((0, 0)))
                    } else {
                        (Reason::ViewChildren, None)
                    };
                    plan.note_lines(index, reason, remaining, node_height, lines);
                    plan.fates.push(Fate::Cut(cut));
                }
                cut_above |= flows(child);
                continue;
            }
            let nothing_left = matches!(&cut, Cut::Columns(columns) if beside && columns.holds_all);
            let emptied = (can_move
                && !nothing_left
                && matches!(&cut, Cut::Text { kept: 0, .. } | Cut::Columns(_)
                    if !kept_has_content(child, &cut)))
                || (!child.children.is_empty()
                    && matches!(&cut, Cut::View { plan, .. } if plan.keeps_nothing()))
                || keeps_only_leading_repeats(child, &cut);

            let fits_next_page = node_height <= content_area;
            let torn = !chained && tears_row(child, &cut) && fits_next_page && page_has_flow;

            if emptied || torn {
                // A node that would leave nothing of itself here stays and overflows when nothing
                // else flows on this page: moving it on would give the same page again, because
                // the repeated nodes come along.
                let (fate, reason) = if !can_move && !torn {
                    plan.stuck = true;
                    (Fate::Stays, Reason::NoRoomToMove)
                } else if torn {
                    (Fate::MovesOn { rearmed: false }, Reason::RowKeptWhole)
                } else {
                    (Fate::MovesOn { rearmed: false }, Reason::NothingLeftHere)
                };

                plan.note(index, reason, remaining, node_height);
                plan.fates.push(fate);
                plan.repeated_after = repeated_from(index + 1);

                return plan;
            }

            plan.bent |= relaxed
                || child.keep_together
                || matches!(&cut, Cut::View { plan, .. } if plan.bent);
            plan.stuck |= matches!(&cut, Cut::View { plan, .. } if plan.stuck);
            match &cut {
                Cut::Text { kept, .. } => {
                    let lines = Some((*kept, lines_moved(child, *kept, usize::MAX)));

                    plan.note_lines(index, Reason::TextLines, remaining, node_height, lines);
                    if relaxed {
                        plan.note_lines(
                            index,
                            Reason::OrphansWidows,
                            remaining,
                            node_height,
                            lines,
                        );
                    }
                }
                Cut::View { .. } | Cut::Columns(_) => {
                    plan.note(index, Reason::ViewChildren, remaining, node_height)
                }
            }
            columns_go_on |= !beside && matches!(&cut, Cut::Columns(_));
            // A cell of a row aligned to its end may have all its lines below the cut: the cells
            // beside it then have nothing above them yet, to break after or to move on from.
            let shown = !beside || shows_content(child, &cut);
            plan.fates.push(Fate::Cut(cut));
            page_has_flow |= shown;
            cut_above |= flows(child);
            page_has_content |= flows(child) && shown;
            keep_places(&mut plan, &mut passed_cells);

            continue;
        }

        // A node that fits may still hold a forced break: its own plan finds the cut there.
        if child.breaks_inside && child.kind == Kind::View && child.columns.is_none() {
            let (cut, _) = plan_split(
                child,
                height,
                content_area,
                over(preceding_flow || page_has_flow, page_has_content, repeats),
            );
            let cut_inside = matches!(&cut, Cut::View { plan, .. }
                if plan.fates.len() < child.children.len().min(child.window_end)
                    || !plan.repeated_after.is_empty()
                    || plan.fates.iter().any(|fate| !matches!(fate, Fate::Stays | Fate::Repeats)));

            if cut_inside {
                plan.bent |= matches!(&cut, Cut::View { plan, .. } if plan.bent);
                plan.stuck |= matches!(&cut, Cut::View { plan, .. } if plan.stuck);
                let emptied = matches!(&cut, Cut::View { plan, .. } if plan.keeps_nothing());
                // Nothing of it would ever come nearer: boxes shifted below the page.
                if again && emptied && !(preceding_flow || page_has_flow) && stays_below(child) {
                    plan.note(index, Reason::NoRoomToMove, remaining, node_height);
                    plan.fates.push(Fate::Stays);
                    page_has_flow = true;
                    page_has_content |= flows(child);

                    continue;
                }
                let (fate, reason) = if emptied && (preceding_flow || page_has_flow) {
                    // The view moves whole; when its own leading break is why, say so.
                    let reason = if starts_with_forced_break(child) {
                        Reason::ForcedBreak
                    } else {
                        Reason::NothingLeftHere
                    };

                    (Fate::MovesOn { rearmed: false }, reason)
                } else {
                    (Fate::Cut(cut), Reason::BreakInside)
                };

                plan.note(index, reason, remaining, node_height);
                plan.fates.push(fate);
                // A break inside the last in-flow box does not move a later
                // overlay whose position is independent of that flow.
                if !beside
                    && !in_columns
                    && index + 1 < end
                    && nodes
                        .iter()
                        .take(end)
                        .skip(index + 1)
                        .all(|item| item.style.absolute && !follows_flow(item, parent))
                {
                    cut_above = true;
                    continue;
                }
                plan.repeated_after = repeated_from(index + 1);

                return plan;
            }
        }

        plan.fates.push(Fate::Stays);
        keep_places(&mut plan, &mut passed_cells);
        let marker = child.paged_flags & super::paged::RUNNING != 0
            && child.paged.as_ref().is_some_and(|paged| paged.running_name.is_some());
        page_has_flow |= !marker;
        page_has_content |= flows(child);
    }

    // The window ended before the rows that repeat at the foot, after a child that the cut
    // divides: more rows go on, so the footer stays on this page as well.
    if end < nodes.len() {
        plan.repeated_after = repeated_from(end);
    }

    plan
}

/// The height that a repeated node takes above what follows it in its column, with the space
/// around it: none when it is out of the flow, or at the foot, whose rows [`foot_rows`] counts.
fn repeated_height(nodes: &VecDeque<Node>, index: usize) -> f32 {
    let node = &nodes[index];
    if node.style.absolute || node.repeat_at_foot {
        return 0.0;
    }
    let follows = |next: &&Node| !next.style.absolute && !next.is_place_holder();
    let below = nodes.range(index + 1..).find(follows).map_or(0.0, |next| next.frame.top);

    node.frame.margin[TOP] + node.frame.height.max(below - node.frame.top)
}

/// The fate of an absolute box at the cut of a column, and why when it does not stay whole. A
/// forced break of the box, or inside it, cuts the column as it does a page, wherever the box
/// is. Its size makes no cut: where it passes the foot of the column, or is below it, it is
/// divided or moves on only with the box that holds it, if that one goes on
/// ([`Plan::keep_absolute_with`]).
fn plan_absolute(
    child: &Node,
    height: f32,
    content_area: f32,
    above: Above,
) -> (Fate, Option<Reason>) {
    if child.page_break && above.content {
        return (Fate::MovesOn { rearmed: true }, Some(Reason::ForcedBreak));
    }
    let top = child.frame.top;
    let bottom = top + child.frame.height;

    if child.breaks_inside && child.kind == Kind::View && child.columns.is_none() {
        // With room for all the box holds, only its breaks cut it.
        let (content, edge) = reach(child);
        let room = height.max(bottom).max(top + content.max(edge)) + EDGE_SLACK;
        let (mut cut, _) = plan_split(child, room, content_area, above);

        if let Cut::View { plan, .. } = &cut
            && (plan.fates.len() < child.children.len().min(child.window_end)
                || plan.fates.iter().any(|fate| !matches!(fate, Fate::Stays | Fate::Repeats)))
        {
            if plan.keeps_nothing() {
                return (Fate::MovesOn { rearmed: false }, Some(Reason::ForcedBreak));
            }
            // As the box goes on anyway, what passes the foot of the column goes on as well.
            if top < height && height < bottom {
                let (at_foot, _) = plan_split(child, height, content_area, above);
                if matches!(&at_foot, Cut::View { plan, .. } if plan.takes(&child.children, false))
                {
                    cut = at_foot;
                }
            }
            return (Fate::Cut(cut), Some(Reason::BreakInside));
        }
    }

    if bottom <= height + SAFETY_THRESHOLD {
        return (Fate::Stays, None);
    }
    if top < height {
        if splits(child) && !child.keep_together && child.kind != Kind::Image {
            let (cut, _) = plan_split(child, height, content_area, above);
            let keeps = match &cut {
                Cut::View { plan, .. } => plan.uses_up(&child.children),
                cut => kept_has_content(child, cut),
            };
            if keeps_every_child(child, &cut) {
                return (Fate::Stays, None);
            }
            if keeps {
                return (Fate::Cut(cut), Some(Reason::ViewChildren));
            }
        }
        if child.frame.height > content_area {
            return (Fate::Stays, Some(Reason::TallerThanPage));
        }
    }
    (Fate::MovesOn { rearmed: false }, Some(Reason::NothingLeftHere))
}

/// Carries a cut out on a text node: the kept lines stay, the rest move on.
fn cut_text(mut node: Node, kept: usize, room: Option<f32>) -> (Node, Node) {
    let kept_height = line_top(&node, kept);
    let mut staying = node.clone();

    // The lines may be shared with the text block and other nodes: each part gets its own, and
    // the shared ones stay as they are.
    open_bottom(&mut staying);
    staying.frame.height = kept_height;
    staying.lines = node.lines[..kept].into();
    staying.lines_kept = true;

    let edge = node.frame.padding[TOP] + node.frame.border[TOP];
    // Of a height in the box's own measure, what the first piece takes: all the room to the
    // cut, as a view's first piece does, and never less than its lines.
    let taken = room.map(|room| {
        let room = room.max(kept_height + edge);
        if node.style.content_box { room - edge } else { room }
    });
    // A set height is divided: the first piece takes the room to the cut, and the rest of the
    // height goes on with the rest of the text, so neither piece reaches past its page.
    if let Some(set) = node.style.height {
        let used = taken.unwrap_or(kept_height + edge);
        staying.style.height = taken.map(Length::Points);
        node.style.height = match set {
            Length::Points(points) => Some(Length::Points((points - used).max(0.0))),
            _ => None,
        };
    }
    // In a document with `splitMinHeight`, the least height is used up over the pages, as a
    // view's is: the first piece takes the room to the cut.
    if let (Some(Length::Points(least)), Some(taken)) = (node.style.min_height, taken)
        && node.style.split_min_height
        && node.style.height.is_none()
    {
        staying.style.min_height = None;
        if least > taken {
            staying.style.height = Some(Length::Points(taken));
        }
        node.style.min_height = Some(Length::Points((least - taken).max(0.0)));
    }

    open_top(&mut node);
    node.frame.height -= kept_height;
    // The rest starts at the edge of its line, with nothing before it.
    node.follows = None;

    // A part moved on from beside floats is broken again from its first glyph, at first beside
    // no float: the floats it went round stay on this page.
    staying.resume = None;
    if resumes(&node) {
        node.resume = node.lines.get(kept).map(|line| line.glyphs.start);
        node.bands = no_bands();
    } else {
        node.resume = None;
    }

    // The moved lines start again at the top of their box.
    let offset = node.lines.get(kept).map_or(0.0, |line| line.y);

    node.lines = node.lines[kept..]
        .iter()
        .map(|line| {
            let mut line = line.clone();
            line.y -= offset;
            line
        })
        .collect();
    node.lines_kept = true;

    (staying, node)
}

/// Carries out the cut of laid-out content into a column `room` points high. Pagination lays
/// both parts of a cut out again ([`cut_view`]); here the frames of both are moved as a new
/// layout would place them, the part that stays filling the column and the rest starting at
/// its own top (see [`rebase_staying`] and [`rebase_rest`]). Returns also how far down the
/// content the rest starts, with what the margins dropped at the cut pulled it up by.
pub(super) fn cut_column(node: Node, room: f32, plan: Plan) -> (Node, Node, f32) {
    let shapes = shapes(&plan, &node.children);
    let left_out = left_out(&node);
    let (mut staying, mut rest) = cut_view(node, room, plan);

    rebase_staying(&mut staying, room, &shapes);
    let (start, growth) = rebase_rest(&mut rest, 0.0, room, &shapes, left_out);
    rest.frame.top = 0.0;

    (staying, rest, start + (-growth).max(0.0))
}

/// How many children at the end of a laid-out node the window of its pass ended before, when it
/// left some of them out: none when the window ended at the rows that repeat at the node's foot,
/// which every pass lays out.
fn left_out(node: &Node) -> usize {
    let (end, foot) = super::engine::laid_range(node, true);

    if end < foot { node.children.len() - end } else { 0 }
}

/// How a cut divides one laid-out child, kept before the cut is carried out: what the frames of
/// its parts are moved from.
enum Shape {
    Stays,
    Repeats,
    MovesOn,
    /// A text: its top, the padding and border above its lines, and the height of the lines
    /// that stay.
    Text {
        top: f32,
        above: f32,
        kept: f32,
    },
    /// A view: its top, where it is cut from its top, and the shapes of its children.
    View {
        top: f32,
        available: f32,
        children: Vec<Shape>,
        /// How many of its children were left out ([`left_out`]).
        left_out: usize,
    },
}

fn shapes(plan: &Plan, nodes: &VecDeque<Node>) -> Vec<Shape> {
    plan.fates
        .iter()
        .zip(nodes)
        .map(|(fate, child)| match fate {
            Fate::Stays => Shape::Stays,
            Fate::Repeats => Shape::Repeats,
            Fate::MovesOn { .. } => Shape::MovesOn,
            Fate::Cut(Cut::Text { kept, .. }) => Shape::Text {
                top: child.frame.top,
                above: child.frame.padding[TOP] + child.frame.border[TOP],
                kept: line_top(child, *kept),
            },
            Fate::Cut(Cut::View { available, plan }) => Shape::View {
                top: child.frame.top,
                available: *available,
                children: shapes(plan, &child.children),
                left_out: left_out(child),
            },
            // Columns do not nest: no columns view is cut inside a column.
            Fate::Cut(Cut::Columns(_)) => Shape::Stays,
        })
        .collect()
}

/// Gives the part of a laid-out view that a cut `available` points below its top keeps the
/// frames a layout of it would: it ends at the cut, open at the bottom, and so do the parts of
/// its children cut with it.
fn rebase_staying(node: &mut Node, available: f32, shapes: &[Shape]) {
    node.frame.height = available;
    node.frame.padding[BOTTOM] = 0.0;
    node.frame.border[BOTTOM] = 0.0;

    // Every child but those that move on whole has a part here, in the order of the plan.
    let stretches = stretches_cells(node);
    let mut kept = node.children.iter_mut();
    for shape in shapes {
        if matches!(shape, Shape::MovesOn) {
            continue;
        }
        let Some(child) = kept.next() else { break };
        match shape {
            // A cell stretched to the height of its row goes on to the foot of the part.
            Shape::Text { top, .. }
                if stretches && child.style.align_self.is_none() && !has_set_height(child) =>
            {
                child.frame.height = available - top;
                child.frame.padding[BOTTOM] = 0.0;
                child.frame.border[BOTTOM] = 0.0;
            }
            Shape::Text { above, kept, .. } => {
                child.frame.height = above + kept;
                child.frame.padding[BOTTOM] = 0.0;
                child.frame.border[BOTTOM] = 0.0;
            }
            Shape::View { available, children, .. } => rebase_staying(child, *available, children),
            Shape::Stays | Shape::Repeats | Shape::MovesOn => {}
        }
    }

    // A table's footer rows repeat under the last row that stays, as a layout of the part puts
    // them, not at the foot of the whole table.
    if node.children.iter().any(|child| child.repeat_at_foot) {
        let mut bottom = node
            .children
            .iter()
            .filter(|child| flows(child))
            .map(|child| child.frame.top + child.frame.height)
            .fold(node.frame.padding[TOP] + node.frame.border[TOP], f32::max);
        for foot in node.children.iter_mut().filter(|child| child.repeat_at_foot) {
            foot.frame.top = bottom;
            bottom += foot.frame.height;
        }
    }
}

/// Whether the children of a row are as tall as the row, but for those that say otherwise.
fn stretches_cells(node: &Node) -> bool {
    node.style.is_row() && node.style.align_items == Align::Stretch
}

/// At the join between a repeated table section and the body, Chromium paints the
/// collapsed rule from both fragments. Keep this paint-only detail off unbroken rows.
fn repeat_rule(rows: &mut VecDeque<Node>, at: usize) {
    use super::tree::Role;
    if at == 0 || at >= rows.len() {
        return;
    }
    let next = &rows[at];
    if next.role != Some(Role::Row)
        || next.children.is_empty()
        || !next.children.iter().all(|cell| cell.style.border_width[TOP] == 0.)
    {
        return;
    }
    let fixed = next.is_fixed();
    let row = &mut rows[at - 1];
    if row.role == Some(Role::Row) && row.is_fixed() != fixed {
        for cell in &mut row.children {
            cell.repeat_bottom_rule = true;
        }
    }
}

/// Whether a child repeats at the top of every part of its parent, as a table's header row
/// does: `fixed`, in the flow, and not a footer.
fn repeats_at_top(child: &Node) -> bool {
    child.is_fixed() && !child.style.absolute && !child.repeat_at_foot
}

/// Gives the part of a laid-out view that moves on from a cut `available` points below its
/// top the frames a layout of it would: open at the top, it starts where its first content
/// that flows starts (a margin at the cut is dropped), and its children are placed from there.
/// `top` is where the view's top was in its parent. Returns where the part starts there, and
/// how much taller it grew than the content it holds: the rows it repeats at its top (a
/// table's header), its own and those of the parts inside it, which push what follows down.
/// An absolute box below the cut comes up with the content it was placed over; the rest of one
/// that is cut starts where the box did, as a layout of it on a page puts it.
/// The growth is negative when a cut fell in the margin after a view's last child: that margin
/// is dropped, and what follows is pulled up. The last `left_out` children were not laid out:
/// they have no place to move from.
fn rebase_rest(
    node: &mut Node,
    top: f32,
    available: f32,
    shapes: &[Shape],
    left_out: usize,
) -> (f32, f32) {
    node.window_end = node.children.len().saturating_sub(left_out);
    let laid = node.window_end;
    let stacks = node.style.stacks();
    let mut start = f32::INFINITY;
    // How much each child grew, by its place among the children.
    let mut grown = vec![0.0_f32; laid];
    // The absolute children below the cut, by their place.
    let mut below = Vec::new();
    // The cells of a row cut beside each other, which go on from the same height.
    let stretches = stretches_cells(node);
    let mut cells = Vec::new();
    // Every child but those that stay whole has a part here, in the order of the plan, and the
    // children the plan never reached follow as they were.
    // A grid's place holders, which hold the places of the items of a torn band that stayed,
    // have no part in the plan.
    let mut moved =
        node.children.range_mut(..laid).enumerate().filter(|(_, child)| !child.is_place_holder());
    for shape in shapes {
        if matches!(shape, Shape::Stays) {
            continue;
        }
        let Some((index, child)) = moved.next() else { break };
        let starts = match shape {
            // A text cut after all its lines (a grid item stretched past them) leaves nothing
            // but its box below the cut: that part starts there.
            Shape::Text { top, kept, .. } if child.lines.is_empty() => {
                let sized = child.style.height.is_some();
                let bottom = top + child.frame.height + if sized { *kept } else { 0.0 };
                child.frame.top = available.min(bottom);
                child.frame.height = bottom - child.frame.top;
                // The next page lays it out with what is left of its height.
                if sized {
                    child.style.height = Some(Length::Points(child.frame.height));
                }
                child.frame.padding[TOP] = 0.0;
                child.frame.border[TOP] = 0.0;
                child.frame.top
            }
            Shape::Text { top, above, kept } => {
                child.frame.top = top + above + kept;
                child.frame.height -= above;
                child.frame.padding[TOP] = 0.0;
                child.frame.border[TOP] = 0.0;
                child.frame.top
            }
            Shape::View { top, available, children, left_out } => {
                let (starts, growth) = rebase_rest(child, *top, *available, children, *left_out);
                grown[index] = growth;
                // Nothing of a view as tall as its content goes on but its bottom edge: what was
                // left of its height is the margin of a child that stayed, dropped at the cut.
                let emptied = !children.is_empty() && !child.children.iter().any(flows);
                let sized = child.style.height.is_some() || child.style.min_height.is_some();
                if stacks && emptied && !sized {
                    let edge = child.frame.padding[BOTTOM] + child.frame.border[BOTTOM];
                    let dropped = (child.frame.height - edge).max(0.0);
                    child.frame.height -= dropped;
                    grown[index] -= dropped;
                }
                starts
            }
            // The margin after a forced break is kept, as at the top of a page.
            Shape::MovesOn if stacks && flows(child) && starts_with_forced_break(child) => {
                child.frame.top - margin_above(child).max(0.0)
            }
            Shape::Stays | Shape::Repeats | Shape::MovesOn => child.frame.top,
        };
        if child.style.absolute {
            match shape {
                Shape::Text { top, .. } | Shape::View { top, .. } => child.frame.top = *top,
                Shape::MovesOn if child.frame.top >= available => below.push(index),
                _ => {}
            }
            // Its place moves nothing of the flow.
            grown[index] = 0.0;
        } else if stretches
            && child.style.align_self.is_none()
            && matches!(shape, Shape::Text { .. } | Shape::View { .. })
        {
            cells.push(index);
        }
        // Empty continuations of a sized text block still occupy room.
        // Rebase the next column at the cut, not at the next line of text.
        if flows(child) && (has_content(child) || column_remainder(child)) {
            start = start.min(starts);
        }
    }
    if let Some((_, next)) = moved.find(|(_, child)| flows(child)) {
        start = start.min(next.frame.top);
    }

    // With nothing that flows going on, the part starts at the cut, or where the view ended when
    // a forced break in a box out of the flow cut it below that.
    let shift = if start.is_finite() { start } else { available.min(node.frame.height) };
    // The rows that repeat at the top of each part (a table's header) start it again, in
    // order, and the rest comes under them. An absolute child keeps its place in the box.
    let mut header = 0.0;
    for child in node.children.range_mut(..laid).filter(|child| repeats_at_top(child)) {
        child.frame.top = header;
        header += child.frame.height;
    }
    // A child that grew pushes the children after it down by as much.
    let mut pushed = 0.0;
    for (child, growth) in node.children.range_mut(..laid).zip(&grown) {
        if !repeats_at_top(child) && !child.style.absolute {
            child.frame.top += header - shift + pushed;
        }
        pushed += growth;
    }
    for index in below {
        let child = &mut node.children[index];
        child.frame.top = (child.frame.top + header - shift).max(0.0);
    }
    for index in cells {
        let cell = &mut node.children[index];
        if !has_set_height(cell) {
            cell.frame.height += cell.frame.top - header;
        }
        cell.frame.top = header;
    }
    let growth = header + pushed;
    node.frame.top = top + shift;
    node.frame.height = (node.frame.height - shift + growth).max(0.0);
    node.frame.padding[TOP] = 0.0;
    node.frame.border[TOP] = 0.0;
    if left_out == 0 {
        divide_bottom_edge(node);
    }

    (top + shift, growth)
}

/// The top margin of a laid-out node, with those of its first descendants that collapse through
/// its top edge: they stand above its frame.
fn margin_above(node: &Node) -> f32 {
    let (mut most, mut least) = (0.0_f32, 0.0_f32);
    let mut node = Some(node);

    while let Some(inner) = node {
        most = most.max(inner.frame.margin[TOP]);
        least = least.min(inner.frame.margin[TOP]);
        let open = inner.kind == Kind::View
            && inner.style.stacks()
            && inner.frame.padding[TOP] + inner.frame.border[TOP] == 0.0;
        // A margin that does not collapse with the node's is inside it, above the child.
        node = (inner.children.iter().find(|child| flows(child)))
            .filter(|child| open && child.frame.top.abs() < ROUNDING);
    }

    most + least
}

/// Leaves a box that holds nothing that flows, cut through its bottom padding or border, only
/// what is below the cut of them, so that the next page does not lay the whole edge out again.
fn divide_bottom_edge(node: &mut Node) {
    let height = node.frame.height;
    let (padding, border) = (node.frame.padding[BOTTOM], node.frame.border[BOTTOM]);
    if node.kind != Kind::View || padding + border <= height || node.children.iter().any(flows) {
        return;
    }
    let border = border.min(height);
    node.frame.border[BOTTOM] = border;
    node.frame.padding[BOTTOM] = height - border;
    node.style.border_width[BOTTOM] = border;
    node.style.padding[BOTTOM] = Length::Points(height - border);
}

/// Whether a child is shown in a column: not one that repeats, nor one that only holds a place or
/// is kept for the page's margins.
fn shown(child: &Node) -> bool {
    flows(child) || (child.style.absolute && !child.is_fixed() && !child.is_place_holder())
}

/// Whether in every list of `node` whose children stack, at any depth, each child is in the flow
/// and below the one before: after the first that is past a cut, all the others are.
/// Nodes that repeat may come before them.
pub(super) fn in_order(node: &Node) -> bool {
    let stacks = node.style.stacks();
    if !stacks && !node.style.is_row() && node.style.display != Display::Grid {
        return false;
    }
    let mut last = 0.0_f32;
    let mut starts = true;
    node.children.iter().all(|child| {
        let placed = if !stacks {
            true
        } else if child.is_fixed() {
            starts && !child.style.absolute && !child.repeat_at_foot
        } else {
            // Far down long content, a sum is rounded by more.
            let rounding = ROUNDING + last.abs() * f32::EPSILON;
            let below = starts || child.frame.top >= last - rounding;
            starts = false;
            last = child.frame.top + child.frame.height;
            below && flows(child) && !super::float::is_placed(&child.style, node.style.display)
        };

        placed && in_order(child)
    })
}

fn column_remainder(node: &Node) -> bool {
    node.style.chromium_pagination
        && node.kind == Kind::Text
        && node.lines.is_empty()
        && matches!(node.style.height,Some(Length::Points(h)) if h>SAFETY_THRESHOLD)
}

/// Whether a list of children holds content to fill a column with, in the flow or out of it.
pub(super) fn holds_content(nodes: &VecDeque<Node>) -> bool {
    nodes.iter().any(|child| shown(child) && (has_content(child) || column_remainder(child)))
}

/// Whether what a cut leaves of a column's content makes another column: content, as
/// [`holds_content`], but not a view that only the rows it repeats are left of, a table whose
/// rows all ended above the cut. One with a set height goes on as a box.
pub(super) fn goes_on(nodes: &VecDeque<Node>) -> bool {
    fn left(child: &Node) -> bool {
        match child.kind {
            Kind::View if child.style.height.is_none() && !child.children.is_empty() => {
                child.children.iter().any(|child| !child.is_fixed() && left(child))
            }
            _ => has_content(child) || column_remainder(child),
        }
    }

    nodes.iter().any(|child| shown(child) && left(child))
}

/// How far down a laid-out view its children that flow reach: to the end of their content
/// (without the bottom padding and border a cut may leave below it), and to their bottom edge.
/// The content of a view is looked for inside it, at any depth: a block that may not be cut,
/// kept whole where a cut ends its parent, reaches past that parent's frame.
pub(super) fn reach(node: &Node) -> (f32, f32) {
    let (content, edge) = node.children.iter().filter(|child| flows(child)).fold(
        (0.0, 0.0),
        |(content, edge), child| {
            let bottom = child.frame.top + child.frame.height;
            // Rows joined by spans stay whole, with the padding of their cells.
            let foot = if child.table_grid.is_some() { 0.0 } else { trailing_edge(child) };
            let inside = match child.kind {
                Kind::View if !child.children.is_empty() => child.frame.top + reach(child).0,
                _ => 0.0,
            };
            (f32::max(content, bottom - foot).max(inside), f32::max(edge, bottom))
        },
    );

    // A table's footer comes under the last row.
    match foot_rows_in_columns(&node.children) {
        (_, foot) if foot > 0.0 => (edge + foot, edge + foot),
        _ => (content, edge),
    }
}

#[cfg(test)]
thread_local! {
    /// How many children [`bring_up`] and [`put_first`] looked at.
    static RAISING_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn count_step() {
    #[cfg(test)]
    RAISING_STEPS.with(|steps| steps.set(steps.get() + 1));
}

/// Where a page's cut falls in a list, for the absolute boxes below it ([`bring_up`]).
#[derive(Clone, Copy)]
struct Below {
    /// Whether the list is that of the page itself, which is as tall on every page.
    page: bool,
    /// The cut, from the top of the list's box.
    cut: f32,
    /// The height of the list that this page uses up.
    used: f32,
}

/// Raises the absolute boxes of a list that its cut moves on, and that are too low for any later
/// page ([`Plan::again`]), by what this page uses up of the list: they go on to the page their
/// offset falls on, as in Chromium. As far down as before they would come along to every page
/// without end. Any other box keeps its place in the part that moves on. Returns the ids of the
/// boxes it raised.
fn bring_up(node: &mut Node, plan: &Plan, at: Below) -> Vec<u32> {
    let mut raised = Vec::new();
    let Some((room, area)) = plan.again.filter(|_| at.used > 0.0) else { return raised };
    // The first child in the flow that goes on, if any does.
    let first_moving = (0..node.children.len()).find(|index| {
        count_step();
        flows(&node.children[*index])
            && !matches!(plan.fates.get(*index), Some(Fate::Stays | Fate::Repeats))
    });

    for index in 0..node.child_scan.pinned_end(node.children.len()) {
        count_step();
        let child = &node.children[index];
        let whole = match plan.fates.get(index) {
            None | Some(Fate::MovesOn { .. }) => true,
            Some(Fate::Cut(cut)) => !kept_has_content(child, cut),
            Some(_) => false,
        };
        if !child.style.absolute || child.is_fixed() || child.is_place_holder() || !whole {
            continue;
        }
        let frame = &node.frame;
        let margin = child.frame.margin[TOP];
        // Where the box is here, and how far down a layout of the part that moves on puts it at
        // least, by what its place depends on. Content that goes on, or a height of the box's
        // own list that is divided, brings a box placed from the bottom nearer by itself, and
        // so does a share of a height. A cut drops the margin of what goes on, not its offset.
        let (top, next) = match (child.style.inset[TOP], child.style.inset[BOTTOM]) {
            (Some(Length::Points(_)), _) => {
                (child.frame.top, child.frame.top - if at.page { 0.0 } else { frame.border[TOP] })
            }
            (Some(Length::Fraction(_)), _) | (_, Some(Length::Fraction(_))) => continue,
            (_, Some(Length::Points(_))) => {
                if has_set_height(node) || first_moving.is_some() {
                    continue;
                }
                let above_foot = child.frame.top - frame.height;
                if at.page {
                    let foot = frame.padding[BOTTOM];
                    (above_foot + at.cut + foot, above_foot + frame.padding[TOP] + foot)
                } else {
                    (child.frame.top, above_foot)
                }
            }
            // In a box that is no block, its place without an offset does not follow the flow.
            _ => {
                if node.style.display.is_block() && first_moving.is_some_and(|first| first < index)
                {
                    continue;
                }
                (child.frame.top, margin + if at.page { at.cut - at.used } else { 0.0 })
            }
        };
        let offset = matches!(child.style.inset[TOP], Some(Length::Points(_)));
        if next < room && !(offset && comes_back(child, next, room, area)) {
            continue;
        }
        let child = &mut node.children[index];
        child.style.inset[TOP] =
            Some(Length::Points((top - at.used).max(at.cut - at.used) - margin));
        child.style.inset[BOTTOM] = None;
        child.measured = false;
        raised.push(child.id);
    }
    raised
}

/// Whether an absolute box `top` points down a page with `room` points, with nothing before it,
/// would move on from there as well, showing nothing. `area` is the height of an empty page.
fn comes_back(child: &Node, top: f32, room: f32, area: f32) -> bool {
    if top + child.frame.height <= room {
        return false;
    }
    let mut alone = child.clone();
    alone.frame.top = top;
    let mut nodes = VecDeque::from([alone]);

    loop {
        let plan = plan_fits(room, area, &nodes, 1, Above::default(), Display::Block);

        match plan.fates.first() {
            // Kept whole (`wrap: false`), it moves on once, and may be cut after that.
            Some(Fate::MovesOn { rearmed: true }) if !nodes[0].wrap => nodes[0].wrap = true,
            Some(Fate::MovesOn { .. }) => return true,
            Some(Fate::Cut(cut)) => return !kept_has_content(&nodes[0], cut),
            _ => return false,
        }
    }
}

/// Puts the boxes that [`bring_up`] raised before the others of a list that stacks, which their
/// place does not depend on: the next page then places them also when its own cut comes before
/// the end of the list. Returns the list's scan.
fn put_first(node: &mut Node, raised: &[u32]) -> ChildScan {
    if node.style.stacks() {
        let raised: HashSet<u32> = raised.iter().copied().collect();
        let (mut first, others): (VecDeque<Node>, VecDeque<Node>) =
            std::mem::take(&mut node.children).into_iter().partition(|child| {
                count_step();
                raised.contains(&child.id)
            });
        first.extend(others);
        node.children = first;
    }
    ChildScan::of(&node.children, &node.style)
}

/// The least height left for the part of a view below a cut `available` points under its top: a
/// page uses it up as it does a set height.
fn rest_of_least_height(view: &Node, available: f32) -> Option<Length> {
    let frame = &view.frame;

    match view.style.min_height? {
        Length::Points(least) => {
            let edge = frame.padding[TOP] + frame.border[TOP];
            let least = if view.style.content_box { least + edge } else { least };
            Some(Length::Points((least - available).max(0.0)))
        }
        // A share that makes the view taller than its content is all of its height.
        _ => {
            let content = reach(view).1 + frame.padding[BOTTOM] + frame.border[BOTTOM];
            (content + SAFETY_THRESHOLD < frame.height)
                .then(|| Length::Points((frame.height - available).max(0.0)))
        }
    }
}

/// Carries a cut out on a view: its children divide by their own plan. Pagination lays both
/// parts out again.
fn cut_view(mut node: Node, available: f32, plan: Plan) -> (Node, Node) {
    let place = Below { page: false, cut: available, used: available };
    let raised = bring_up(&mut node, &plan, place);
    // Pages that plan the rest again would not come to an end if it stayed as tall on each; a
    // document with `splitMinHeight` uses it up over the pages, as CSS does.
    let least = match plan.again {
        Some(_) => rest_of_least_height(&node, available),
        None if node.style.split_min_height => rest_of_least_height(&node, available),
        None => node.style.min_height,
    };
    let children = std::mem::take(&mut node.children);
    let had_height = node.style.height.is_some();
    let remaining = node.frame.height - available;
    let mut staying = node.clone();

    open_bottom(&mut staying);
    if node.style.chromium_pagination && node.role == Some(super::tree::Role::Row) {
        staying.style.min_height = None;
    }
    staying.style.height = Some(Length::Points(available));
    open_top(&mut node);
    node.style.min_height = least;

    if had_height && remaining != 0.0 {
        node.style.height = Some(Length::Points(remaining));
    }

    let grid_cut = plan.grid_cut;
    // The items of a grid's torn band that stay whole, by where they are kept: the rest holds
    // their places, so that its items keep their columns.
    let holders: Vec<(usize, Option<usize>)> = match grid_cut.and_then(|cut| cut.torn_from) {
        Some(band) => {
            let mut kept = 0;
            plan.fates
                .iter()
                .enumerate()
                .filter_map(|(index, fate)| {
                    let at = kept;
                    kept += usize::from(!matches!(fate, Fate::MovesOn { .. }));
                    match fate {
                        // An absolute child takes no cell: the rest needs no place for it.
                        Fate::Stays if index >= band && super::grid::placed(&children[index]) => {
                            Some((index, Some(at)))
                        }
                        Fate::Stays => None,
                        _ => Some((index, None)),
                    }
                })
                .collect()
        }
        None => Vec::new(),
    };
    // Whether the first child that moves on was cut, not moved on whole.
    let first_cut = plan
        .fates
        .iter()
        .zip(&children)
        .find(|(fate, child)| !matches!(fate, Fate::Stays | Fate::Repeats) && flows(child))
        .is_some_and(|(fate, _)| matches!(fate, Fate::Cut(_)));
    let (kept, mut moving, mut scan) = apply_plan(&node.style, children, node.child_scan, plan);

    if holders.iter().any(|(_, held)| held.is_some()) {
        let mut rest = VecDeque::with_capacity(moving.len() + holders.len());
        for (_, held) in &holders {
            match held {
                Some(at) => rest.push_back(super::grid::place_holder(&kept[*at])),
                None => rest.extend(moving.pop_front()),
            }
        }
        rest.append(&mut moving);
        moving = rest;
        scan = ChildScan::of(&moving, &node.style);
    }

    staying.children = kept;
    node.children = moving;
    if staying.style.chromium_pagination && staying.role == Some(super::tree::Role::Row) {
        // The first fragment of a broken row aligns its cells at the top.
        for cell in &mut staying.children {
            cell.style.justify_content = Align::Start;
        }
    }
    if staying.style.chromium_pagination && staying.role == Some(super::tree::Role::Table) {
        let head = node.children.iter().take_while(|row| repeats_at_top(row)).count();
        repeat_rule(&mut node.children, head);
        if let Some(i) = staying.children.iter().position(|row| row.repeat_at_foot) {
            repeat_rule(&mut staying.children, i);
        }
        // A footer directly follows a fragmented row without another row gap.
        if let Some(i) = staying.children.iter().position(|c| c.repeat_at_foot)
            && i > 0
            && staying.children[i - 1].style.height.is_some()
        {
            staying.children[i].style.margin[TOP] = Length::Points(0.);
        }
    }
    if auto_column(&node) {
        // An automatic row must not stretch to fill unused space at a break.
        staying.style.height = None;
    }
    split_flex_margin(&mut node, available, first_cut, &mut scan);
    // The part of a flex column without a height of its own that stays is as tall as the room
    // to the cut, which its items are not shrunk to fit, as Chromium lays out each part of a
    // column at the size its content had.
    let column = staying.style.display == Display::Flex && !staying.style.is_row();
    if column && staying.style.split_flex_margins && !had_height {
        for child in &mut staying.children {
            child.style.flex_shrink = 0.0;
            child.measured = false;
        }
    }
    if let Some(cut) = grid_cut {
        super::grid::split(&mut staying, &mut node, cut);
        if node.style.chromium_pagination
            && cut.band_top.is_finite()
            && cut.band_top > available
            && let Some(item) = node.children.front()
        {
            let carry = cut.band_top - available - item.frame.margin[TOP];
            if carry > 0. {
                node.style.padding[TOP] = Length::Points(carry);
            }
        }
    } else if !raised.is_empty() {
        scan = put_first(&mut node, &raised);
    }
    staying.child_scan = ChildScan::of(&staying.children, &staying.style);
    node.child_scan = scan;
    // A float stays whole on one side of the cut. The part that moves on is laid out afresh and
    // holds what it now holds; the part that stays keeps the layout its cut was planned on.
    super::float::recount(&mut node);

    (staying, node)
}

/// Gives the first item of the part of a flex column that moves on what is left below the cut
/// `available` points under the column's top of the space before it, as Chromium splits the
/// margin there: an item that a margin pushed below the cut starts that far down the next page,
/// and one that started above it starts at the top. An item that was `cut` goes on at the top,
/// and the margins at the top of what it holds are dropped, as in block flow. Only in a
/// document with `splitFlexMargins`; a forced break keeps the margin, as one that made the cut
/// does.
fn split_flex_margin(column: &mut Node, available: f32, cut: bool, scan: &mut ChildScan) {
    let style = &column.style;
    let grid = auto_column(column);
    if !style.split_flex_margins || (style.display != Display::Flex && !grid) {
        return;
    }
    if style.is_row() {
        if style.wrap == Wrap::Multiple && !cut {
            split_line_margin(column, available, scan);
        }
        return;
    }
    let parent = column.style.clone();
    let mut flowing = column.children.iter_mut().filter(|child| flows(child));
    let Some(first) = flowing.next() else { return };
    // A fragment boundary consumes the inter-item gutter. A real margin
    // continues, but a partial gap must not displace all subsequent items.
    let gutter = if !cut && parent.chromium_pagination && !starts_with_forced_break(first) {
        match parent.row_gap {
            Length::Points(gap) => {
                let before = first.frame.top - available - first.frame.margin[TOP];
                if grid && before > gap { 0. } else { gap.min(before.max(0.)) }
            }
            _ => 0.,
        }
    } else {
        0.
    };
    let available = available + gutter;
    // The items after the first keep at least the places they had, less the room used above
    // the cut (see `lift_to_floors`).
    for item in flowing {
        let before = ChildScan::counts(item, &parent);
        drop_lift(item);
        item.flex_floor = Some(item.flex_floor.unwrap_or(item.frame.top) - available);
        scan.restack(before, ChildScan::counts(item, &parent));
    }
    let before = ChildScan::counts(first, &parent);
    drop_lift(first);
    first.flex_floor = None;
    if starts_with_forced_break(first) {
        scan.restack(before, ChildScan::counts(first, &parent));
        return;
    }
    if cut {
        drop_margins_at_cut(first);
    } else {
        let minimum = if grid { first.frame.margin[TOP] } else { 0. };
        first.style.margin[TOP] = Length::Points((first.frame.top - available).max(minimum));
    }
    first.measured = false;
    scan.restack(before, ChildScan::counts(first, &parent));
}

/// Gives the items of the first line of the part of a wrapping flex row that moves on whole what
/// is left below the cut `available` points under the row's top, as Chromium places a line it
/// pushes to the next page: each item as far down that page as it was below the cut, or at the
/// top, and the lines after it that much further down again.
fn split_line_margin(row: &mut Node, available: f32, scan: &mut ChildScan) {
    let parent = row.style.clone();
    let mut flowing = row.children.iter_mut().filter(|child| flows(child)).peekable();
    let Some(first) = flowing.peek() else { return };
    if starts_with_forced_break(first) {
        return;
    }
    let line_end = first.frame.top + first.frame.height;
    for item in flowing.take_while(|item| item.frame.top < line_end) {
        let Length::Points(below) = item.style.margin[BOTTOM] else { continue };
        let before = ChildScan::counts(item, &parent);
        let down = (item.frame.top - available).max(0.0);
        item.style.margin[TOP] = Length::Points(down);
        item.style.margin[BOTTOM] = Length::Points(below + down);
        item.measured = false;
        scan.restack(before, ChildScan::counts(item, &parent));
    }
}

/// Takes back what [`lift_to_floors`] added to an item's top margin.
fn drop_lift(item: &mut Node) {
    if item.flex_lift != 0.0 {
        if let Length::Points(margin) = item.style.margin[TOP] {
            item.style.margin[TOP] = Length::Points(margin - item.flex_lift);
        }
        item.flex_lift = 0.0;
        item.measured = false;
    }
}

/// Moves down each item of a flex column laid out above its `flex_floor`, by adding to its top
/// margin, as Chromium places an item after a page break no higher than it was before it: the
/// margins the item before it lost at the break do not pull it up. Returns whether it moved one,
/// which the page must then be laid out again for: the first of each column in a pass, as the
/// items after it move with it, and none in a column whose items moved their own.
pub(super) fn lift_to_floors(node: &mut Node) -> bool {
    let laid = node.window_end.min(node.children.len());
    let mut lifted = false;
    for child in node.children.range_mut(..laid) {
        lifted |= lift_to_floors(child);
    }
    if !lifted {
        let item = node.children.range_mut(..laid).find(|child| {
            child.flex_floor.is_some_and(|floor| child.frame.top + SAFETY_THRESHOLD < floor)
        });
        if let Some(item) = item
            && let Length::Points(margin) = item.style.margin[TOP]
            && let Some(floor) = item.flex_floor
        {
            let lift = floor - item.frame.top;
            item.style.margin[TOP] = Length::Points(margin + lift);
            item.flex_lift += lift;
            item.measured = false;
            lifted = true;
        }
    }
    if lifted {
        node.measured = false;
    }
    lifted
}

/// Carries out the cut of a columns view across pages ([`ColumnsCut`]): the part that stays
/// holds the columns filled to the room left, which every later layout of it keeps as they
/// are; the part that moves on is a columns view of the content they could not hold, as it was
/// laid out, open at the top, which the next page goes on with. A view with a set height takes
/// what it has left of it there, as a view cut across pages does; of any other, nothing moves on
/// when the columns that stay hold all the content, but for the empty box of a cell.
fn cut_columns(mut view: Node, cut: ColumnsCut) -> (Node, Option<Node>) {
    let available = cut.available;
    let columns = view.columns.take().expect("a columns view");
    let property = columns.columns.clone();
    let columns = Rc::try_unwrap(columns).unwrap_or_else(|shared| (*shared).clone());
    let laid = columns.laid.into_inner().expect("the content laid out");
    let remaining = view.frame.height - available;
    let room = (available - view.frame.padding[TOP] - view.frame.border[TOP]).max(0.0);
    let (count, column, gap) = super::columns::used_in(&view, &property);
    let super::columns::Laid { width, page, flow, .. } = laid;
    let copies = Rc::clone(columns.charge.copies());
    let balanced = std::mem::take(&mut view.children);
    let (pieces, rest, charge) = if cut.balanced {
        (balanced, None, columns.charge)
    } else {
        // The columns the pass balanced are made again, or not at all.
        drop((balanced, columns.charge));
        let super::columns::Filled { pieces, rest, charge, .. } =
            super::columns::fill(flow, count, Room { height: room, next: cut.next }, &copies);
        let pieces = super::columns::place(
            &view.frame,
            pieces,
            column,
            gap,
            view.style.paragraph_rtl == Some(true),
        );
        (pieces, rest, charge)
    };

    let mut staying = view.clone();
    open_bottom(&mut staying);
    // A view whose height sizes its content box is given the height of that box.
    let (frame, content_box) = (view.frame, view.style.content_box);
    let edge = |side: usize| {
        if content_box { frame.padding[side] + frame.border[side] } else { 0.0 }
    };
    staying.style.height = Some(Length::Points((available - edge(TOP)).max(0.0)));
    staying.style.min_height = None;
    staying.columns = Some(Rc::new(super::columns::ColumnsView {
        filled: true,
        charge,
        ..super::columns::ColumnsView::new(property.clone(), &copies)
    }));
    staying.children = pieces;
    staying.child_scan = ChildScan::of(&staying.children, &staying.style);
    staying.window_end = staying.children.len();
    super::float::recount(&mut staying);

    if rest.is_none() && !has_set_height(&view) && !cut.beside {
        return (staying, None);
    }
    let least = rest_of_least_height(&view, available);
    open_top(&mut view);
    if has_set_height(&view) {
        view.style.height = Some(Length::Points((remaining - edge(BOTTOM)).max(0.0)));
    }
    if rest.is_none() && cut.beside {
        // An empty box, which is cut as any other on the pages that the row still takes. What is
        // left of its least height is used up too: taller than the next page, as a set height.
        view.style.min_height = least;
        if let Some(Length::Points(least)) = least
            && least > cut.next
        {
            view.style.height = Some(Length::Points(least));
            view.style.min_height = None;
        }
        view.child_scan = ChildScan::of(&view.children, &view.style);
        view.window_end = 0;
        view.breaks_inside = false;
        super::float::recount(&mut view);
        return (staying, Some(view));
    }
    let mut going_on = super::columns::ColumnsView::new(property, &copies);
    match rest {
        Some(mut flow) => {
            // A margin at the cut is dropped on the next page, unless a forced break made it.
            drop_margins_at_cut(&mut flow);
            *going_on.laid.get_mut() =
                Some(super::columns::Laid { width, page, flow, extent: 0.0 });
        }
        None => {
            going_on.flow = Some(Rc::new(super::columns::flow_of(&mut view.clone())));
        }
    }
    view.columns = Some(Rc::new(going_on));
    view.child_scan = ChildScan::of(&view.children, &view.style);
    view.window_end = 0;
    super::float::recount(&mut view);

    (staying, Some(view))
}

/// The node a break at `node` is reported at. A break of the page inside columns divides them into
/// rows that all bear the id of the columns: what moves on is then the first block of the row.
fn named(node: &Node, siblings: &VecDeque<Node>) -> u32 {
    let is_row = siblings.iter().filter(|sibling| sibling.id == node.id).nth(1).is_some();

    node.columns
        .as_ref()
        .filter(|_| is_row)
        .and_then(|view| {
            let laid = view.laid.borrow();
            let flow = laid.as_ref().map(|laid| &laid.flow).or(view.flow.as_deref());

            flow.and_then(|flow| flow.children.front()).map(|first| first.id)
        })
        .unwrap_or(node.id)
}

/// Reports the decisions of a plan on one level: the first child that flows and does not stay
/// whole, and every relaxed rule and overflowing child. The children below the cut move on only
/// because the cut is above them, and the `fixed` ones repeat; neither is a decision. A child out
/// of the flow, such as an absolute side bar, is reported only when no child that flows was
/// decided.
fn explain(plan: &Plan, nodes: &VecDeque<Node>) {
    let decided = |accepts: fn(&Node) -> bool| {
        plan.fates
            .iter()
            .zip(nodes)
            .position(|(fate, node)| !matches!(fate, Fate::Stays | Fate::Repeats) && accepts(node))
            .filter(|index| {
                plan.notes.iter().any(|(noted, note)| noted == index && !is_exception(note.reason))
            })
    };
    // A grid's place holder stands for no source: it is never reported.
    let first =
        decided(flows).or_else(|| decided(|node| !node.is_fixed() && !node.is_place_holder()));
    let rule = |rule: Option<u16>, default: usize| rule.map_or(default, usize::from);

    for (index, note) in &plan.notes {
        if Some(*index) != first && !is_exception(note.reason) {
            continue;
        }

        let Some(node) = nodes.get(*index).filter(|node| !node.is_place_holder()) else {
            continue;
        };

        crate::inspect::note_break(BreakEntry {
            page: 0,
            id: named(node, nodes),
            decision: note.reason.decision(),
            reason: note.reason,
            remaining: note.remaining,
            needed: note.needed,
            kept_lines: note.lines.map(|(kept, _)| kept),
            moved_lines: note.lines.map(|(_, moved)| moved),
            orphans: note.lines.map(|_| rule(node.style.orphans, DEFAULT_ORPHANS)),
            widows: note.lines.map(|_| rule(node.style.widows, DEFAULT_WIDOWS)),
        });
    }
}

/// Divides the children of a column as planned: what stays, and what the next page starts with,
/// returned with its [`ChildScan`]. `parent` is the column's style and `scan` the scan of `rest`.
fn apply_plan(
    parent: &Style,
    mut rest: VecDeque<Node>,
    scan: ChildScan,
    plan: Plan,
) -> (VecDeque<Node>, VecDeque<Node>, ChildScan) {
    if !plan.notes.is_empty() {
        explain(&plan, &rest);
    }

    // The last children that move on as they are stay in their list.
    let untouched = |fate: &Fate| matches!(fate, Fate::MovesOn { rearmed: false });
    let decided = plan.fates.iter().rposition(|fate| !untouched(fate)).map_or(0, |last| last + 1);
    let mut staying = VecDeque::new();
    let mut moving = Vec::new();
    let mut taken_not_stacking = 0;

    for fate in plan.fates.into_iter().take(decided) {
        let Some(mut child) = rest.pop_front() else { break };

        taken_not_stacking += ChildScan::counts(&child, parent);

        match fate {
            Fate::Stays => staying.push_back(child),
            Fate::Repeats => {
                staying.push_back(child.clone());
                moving.push(child);
            }
            Fate::MovesOn { rearmed } => {
                if rearmed {
                    child.forced_start = child.page_break;
                    // A float never splits, also on the page it moved to. In columns, balancing
                    // or another low page would cut a block that the next column holds.
                    if !plan.uncut {
                        child.wrap = !super::float::is_placed(&child.style, parent.display);
                    }
                    child.page_break = false;
                }

                moving.push(child);
            }
            Fate::Cut(Cut::Text { kept, room }) => {
                let (kept, rest) = cut_text(child, kept, Some(room));

                staying.push_back(kept);
                moving.push(rest);
            }
            Fate::Cut(Cut::View { available, plan }) => {
                let columns_end=plan.fates.iter().any(|fate|matches!(fate,Fate::Cut(Cut::Columns(cut)) if cut.holds_all && !cut.beside));
                let (kept, rest) = cut_view(child, available, plan);

                staying.push_back(kept);
                // A balanced column set may consume the last of its content on
                // this page even though its estimated height required a cut.
                // Do not paginate an empty, auto-height continuation of its parent.
                if !columns_end
                    || !rest.children.is_empty()
                    || has_set_height(&rest)
                    || rest.style.min_height.is_some()
                    || trailing_edge(&rest) > EDGE_SLACK
                {
                    moving.push(rest);
                }
            }
            Fate::Cut(Cut::Columns(cut)) => {
                let (kept, rest) = cut_columns(child, *cut);

                staying.push_back(kept);
                moving.extend(rest);
            }
        }
    }

    for index in plan.repeated_after {
        staying.push_back(rest[index - decided].clone());
    }

    // What moves on goes before the children nobody looked at, in the order it had.
    let front = moving.len();

    for node in moving.into_iter().rev() {
        rest.push_front(node);
    }

    let scan = scan.after_cut(taken_not_stacking, &rest, front, parent);

    (staying, rest, scan)
}

struct FootnoteCall {
    body: Rc<Node>,
    line_bottom: f32,
    break_at: f32,
}

/// Reads only the lines the cut kept. The shaped runs retain the span that owns each call.
fn kept_footnotes(
    node: &Node,
    cut: Option<&Cut>,
    parent_top: f32,
    seen: &mut HashSet<u32>,
    calls: &mut Vec<FootnoteCall>,
) {
    if node.paged_flags & FOOTNOTE == 0 || !flows(node) {
        return;
    }
    let top = parent_top + node.frame.top;
    if let Some(block) = &node.text {
        let count = match cut {
            Some(Cut::Text { kept, .. }) => *kept,
            _ => node.lines.len(),
        };
        let shaped = block.shaped();
        for line in node.lines.iter().take(count) {
            let (_, runs, glyphs) = line.content(shaped);
            let start = runs.partition_point(|run| run.glyphs.end <= glyphs.start);
            for run in runs[start..].iter().take_while(|run| run.glyphs.start < glyphs.end) {
                if let Some(GeneratedSpan::Footnote(body, block)) =
                    shaped.spans[run.span].generated.as_deref()
                    && seen.insert(body.id)
                {
                    let line_top = top + node.frame.padding[TOP] + node.frame.border[TOP] + line.y;
                    calls.push(FootnoteCall {
                        body: body.clone(),
                        line_bottom: line_top + line.height,
                        break_at: if *block { top } else { line_top },
                    });
                }
            }
        }
    }
    match cut {
        Some(Cut::View { plan, .. }) => plan_footnotes(plan, &node.children, top, seen, calls),
        // The calls in the columns that stay, filled to the room left, not in those the pass
        // balanced.
        Some(Cut::Columns(cut)) => {
            for piece in &cut.pieces {
                kept_footnotes(piece, None, top, seen, calls);
            }
        }
        _ => {
            for child in &node.children {
                kept_footnotes(child, None, top, seen, calls);
            }
            // Columns the page keeps whole, though the pass left them for a cut to fill.
            for piece in &super::engine::unfilled_columns(node) {
                kept_footnotes(piece, None, top, seen, calls);
            }
        }
    }
}

fn plan_footnotes(
    plan: &Plan,
    children: &VecDeque<Node>,
    top: f32,
    seen: &mut HashSet<u32>,
    calls: &mut Vec<FootnoteCall>,
) {
    for (fate, child) in plan.fates.iter().zip(children) {
        match fate {
            Fate::Stays => kept_footnotes(child, None, top, seen, calls),
            Fate::Cut(cut) => kept_footnotes(child, Some(cut), top, seen, calls),
            Fate::Repeats | Fate::MovesOn { .. } => {}
        }
    }
}

struct FootnoteArea {
    node: Node,
    remainder: Option<Node>,
}

fn measure_footnote_area(
    template: &Node,
    notes: impl IntoIterator<Item = Node>,
    width: f32,
    height: f32,
) -> Result<Node, String> {
    let mut area = template.clone();
    area.fixed = None;
    area.paged_flags = (area.paged_flags & !super::paged::FOOTNOTE_AREA) | FOOTNOTE;
    area.children = notes.into_iter().collect();
    super::float::recount(&mut area);
    area.window_end = area.children.len();
    area.child_scan = ChildScan::of(&area.children, &area.style);
    layout_page(&mut area, width, height, None)?;
    Ok(area)
}

fn position_footnote_area(area: &mut Node, left: f32, bottom: f32, width: f32) {
    let top = bottom - area.frame.height;
    area.frame.left = left;
    area.frame.top = top;
    area.style.width = Some(Length::Points(width));
    area.style.height = Some(Length::Points(area.frame.height));
    area.style.inset[TOP] = Some(Length::Points(top));
    area.style.inset[LEFT] = Some(Length::Points(left));
}

/// If this body cannot fit on one page, keep as many complete note lines as there is room
/// for. The remaining lines keep their original shaping and logical note id.
fn split_footnote(
    mut area: Node,
    available: f32,
    width: f32,
    height: f32,
) -> Result<FootnoteArea, String> {
    let child = area.children.pop_front().ok_or("Missing footnote body")?;
    let bottom_edge = area.frame.padding[BOTTOM] + area.frame.border[BOTTOM];
    let (kept, _) = line_break(&child, available - bottom_edge, false, false);
    if kept == 0 {
        return Err("A footnote and its citation do not fit together on a page".into());
    }
    let (first, rest) = cut_text(child, kept, None);
    area.children.push_back(first);
    layout_page(&mut area, width, height, None)?;
    Ok(FootnoteArea { node: area, remainder: Some(rest) })
}

fn plan_with_footnotes(
    page: &Node,
    width: f32,
    height: f32,
    template: &Node,
) -> Result<(Plan, Option<FootnoteArea>), String> {
    let top = page.frame.padding[TOP];
    let bottom = height - page.frame.padding[BOTTOM];
    let left = page.frame.padding[LEFT];
    let available_width = width - left - page.frame.padding[RIGHT];
    let mut limit = bottom;
    let mut calls = Vec::new();
    let mut seen = HashSet::new();
    // The cut only moves upward. Each retry either reserves room for the retained notes
    // or excludes the first call whose note would overlap its own line.
    for _ in 0..16 {
        let plan = plan_cut(
            limit,
            bottom - top,
            &page.children,
            page.window_end,
            Above { again: page.holds_columns, ..Above::default() },
            page.style.display,
        );
        calls.clear();
        seen.clear();
        plan_footnotes(&plan, &page.children, 0.0, &mut seen, &mut calls);
        if calls.is_empty() {
            return Ok((plan, None));
        }
        calls.sort_by_key(|call| call.body.id);
        let area = measure_footnote_area(
            template,
            calls.iter().map(|call| (*call.body).clone()),
            available_width,
            height,
        )?;
        let available_note = bottom - calls[0].line_bottom.max(top);
        let mut area = if calls.len() == 1 && area.frame.height > bottom - top {
            split_footnote(area, available_note, available_width, height)?
        } else {
            FootnoteArea { node: area, remainder: None }
        };
        let area_top = bottom - area.node.frame.height;
        let next = if let Some(call) =
            calls.iter().find(|call| call.line_bottom > area_top + SAFETY_THRESHOLD)
        {
            call.break_at - SAFETY_THRESHOLD
        } else {
            area_top
        };

        if next >= limit - SAFETY_THRESHOLD && area_top >= limit - SAFETY_THRESHOLD {
            position_footnote_area(&mut area.node, left, bottom, available_width);
            return Ok((plan, Some(area)));
        }
        if next <= top || next >= limit - SAFETY_THRESHOLD {
            return Err("A footnote and its citation do not fit together on a page".into());
        }
        limit = next;
    }
    Err("Footnote placement did not stabilize within 16 cuts of the page".into())
}

/// Whether a forced break starts the node: its own, or that of its first child that flows, as
/// CSS carries `break-before` from a first child to its parent.
fn starts_with_forced_break(node: &Node) -> bool {
    node.forced_start
        || node.page_break
        || (node.kind == Kind::View
            && node
                .children
                .iter()
                .find(|child| flows(child))
                .is_some_and(starts_with_forced_break))
}

/// Drops the top margins that touch the top of a page an unforced cut started: the first child
/// of `parent` that flows, and its first descendants while no padding or border separates them
/// from the cut. A forced break that falls on the cut keeps them, as one that made the cut does.
/// The items of a grid keep theirs, and so does what is inside them, as in Chromium: a margin
/// of a grid item is in its row, not between blocks of one flow. So do the items of a flex
/// container in a document that splits their margins (see [`split_flex_margin`]). Reports
/// whether a margin changed.
fn drop_margins_at_cut(parent: &mut Node) -> bool {
    let flex = parent.style.display == Display::Flex && parent.style.split_flex_margins;
    if parent.style.display == Display::Grid || flex {
        return false;
    }
    let Some(first) = parent.children.iter_mut().find(|child| flows(child)) else { return false };

    if starts_with_forced_break(first) {
        return false;
    }

    let before = ChildScan::counts(first, &parent.style);
    let mut changed = first.style.margin[TOP] != Length::ZERO;

    first.style.margin[TOP] = Length::ZERO;

    if first.kind == Kind::View
        && first.style.padding[TOP] == Length::ZERO
        && first.style.border_width[TOP] == 0.0
    {
        changed |= drop_margins_at_cut(first);
    }

    if changed {
        first.measured = false;
    }

    parent.child_scan.restack(before, ChildScan::counts(first, &parent.style));

    changed
}

fn required_side(node: &Node) -> Option<bool> {
    if node.paged_flags & super::paged::BREAK_SIDE == 0 {
        return None;
    }
    if (node.page_break || node.forced_start)
        && let Some(side) = node.paged.as_ref().and_then(|data| data.break_right)
    {
        return Some(side);
    }
    // Columns the last page laid out but did not fill keep their content aside.
    if let Some(columns) = node.columns.as_deref().filter(|_| node.children.is_empty()) {
        let laid = columns.laid.borrow();
        let content = laid.as_ref().map(|laid| &laid.flow).filter(|_| node.forced_start);
        return content.and_then(required_side);
    }
    node.children.iter().find(|child| flows(child)).and_then(required_side)
}

pub struct LaidPage {
    pub width: f32,
    pub height: f32,
    pub node: Node,
    /// The scale the page's content is drawn at, about the corner of its content box: below 1
    /// when the document shrinks content wider than the page to fit.
    pub scale: f32,
    /// Whether content past the page's edges is cut there, as a browser prints it, and a form
    /// field with it, which any other document refuses.
    pub cuts: bool,
    // Physical margin before rounding the layout area to CSS pixels.
    print_right: Option<f32>,
}

impl LaidPage {
    /// Convert whole-point paper dimensions to the print device's 300 dpi
    /// grid only when writing PDF coordinates. Clipping and pagination
    /// use the original CSS viewport, including its fractional margins.
    pub(super) fn media_size(&self) -> (f32, f32) {
        let dimension = |length: f32| {
            if self.node.style.chromium_pagination
                && self.node.style.pixel_metrics
                && length.fract() == 0.
            {
                ((length * 25. / 6. - 0.5).ceil() * 6.) / 25.
            } else {
                length
            }
        };
        (dimension(self.width), dimension(self.height))
    }

    /// The corner of the page's content box, which a shrunk page scales about.
    pub(crate) fn content_origin(&self) -> (f32, f32) {
        let frame = &self.node.frame;
        (frame.padding[LEFT] + frame.border[LEFT], frame.padding[TOP] + frame.border[TOP])
    }

    /// Printable horizontal edges in layout coordinates, before print scaling.
    pub(super) fn content_edges(&self) -> (f32, f32) {
        let start = self.content_origin().0;
        let end = self.width - self.node.frame.padding[RIGHT] - self.node.frame.border[RIGHT];
        (start, start + (end - start) / self.scale)
    }

    /// Printable edges in the physical coordinate system of the PDF.
    pub(super) fn print_edges(&self) -> (f32, f32) {
        let right = self.print_right.unwrap_or(self.node.frame.padding[RIGHT]);
        (self.content_origin().0, self.width - right - self.node.frame.border[RIGHT])
    }

    /// Where a point laid out on the page is drawn.
    pub fn map(&self, x: f32, y: f32) -> (f32, f32) {
        let (left, top) = self.content_origin();
        (left + (x - left) * self.scale, top + (y - top) * self.scale)
    }

    /// The matrix that draws the page's content, `[a, b, c, d, e, f]`, when it is scaled.
    pub fn content_matrix(&self) -> Option<[f32; 6]> {
        if self.scale == 1.0 {
            return None;
        }
        let (left, top) = self.content_origin();
        let scale = self.scale;
        Some([scale, 0.0, 0.0, scale, left * (1.0 - scale), top * (1.0 - scale)])
    }
}

/// Lays out one source page and returns the pages it becomes.
pub fn paginate(
    source: PageSource,
    first_page_number: usize,
    maximum_pages: usize,
) -> Result<Vec<LaidPage>, String> {
    paginate_with(source, first_page_number, maximum_pages, Reach::NextCut)
}

pub(crate) fn paginate_with(
    source: PageSource,
    first_page_number: usize,
    maximum_pages: usize,
    reach: Reach,
) -> Result<Vec<LaidPage>, String> {
    crate::inspect::span(crate::inspect::Phase::Pagination, || {
        paginate_untimed(source, first_page_number, maximum_pages, reach)
    })
}

// A row grid normally stays together. At a print cut through simple, sized
// rows we already know the column widths and row heights. Freeze those
// tracks and let the ordinary table-row fragmenter consume the minimum
// heights. Only the first fragment of a spanning cell carries its content.
fn fragment_spans(node: &mut Node, bottom: f32, area: f32) {
    if !node.has_table_grid || node.is_fixed() || node.keep_together {
        return;
    }
    let room = bottom - node.frame.top;
    if room <= 0. || room + SAFETY_THRESHOLD >= node.frame.height {
        return;
    }
    let Some(grid) = node.table_grid.as_ref() else {
        for child in node.children.iter_mut().take(node.window_end) {
            fragment_spans(child, room, area);
        }
        return;
    };
    if grid.rows.is_empty()
        || node.style.row_gap != Length::ZERO
        || node.style.column_gap != Length::ZERO
        || node.children.iter().any(|row| {
            row.keep_together
                || row.page_break
                || row.children.is_empty()
                || row.children.iter().any(|cell| {
                    cell.kind != Kind::View
                        || !simple_cell_fits(cell, row.frame.height)
                        || !matches!(cell.style.min_height, Some(Length::Points(_)))
                })
        })
    {
        return;
    }
    // Move the original grid as a unit when its first line cannot start
    // here. A taller-than-page group must be made breakable before the
    // planner decides whether it can move to a fresh page.
    if node.frame.height <= area
        && !node.children[0].children.iter().all(|cell| simple_cell_fits(cell, room))
    {
        return;
    }
    let mut carried: Vec<(usize, Node)> = Vec::new();
    for (i, row) in node.children.iter_mut().enumerate() {
        let remaining = room - row.frame.top;
        // An empty continuation of a spanning cell alone cannot start a
        // row. If none of its lines fit, carry the entire minimum forward.
        if remaining > 0.
            && !row
                .children
                .iter()
                .any(|cell| !cell.children.is_empty() && simple_cell_fits(cell, remaining))
        {
            row.keep_together = true;
        }
        let mut cells = std::mem::take(&mut row.children);
        let previous = carried.len();
        for (cell, slot) in cells.iter_mut().zip(&grid.rows[i]) {
            let style = &mut cell.style;
            style.width = Some(Length::Points(cell.frame.width));
            style.min_width = None;
            style.content_box = false;
            style.flex_shrink = 0.;
            style.min_height = None;
            if slot.height > 1 {
                let mut empty = cell.clone();
                empty.children.clear();
                empty.window_end = 0;
                empty.child_scan = ChildScan::of(&empty.children, &empty.style);
                open_top(&mut empty);
                carried.push((i + usize::from(slot.height), empty));
                open_bottom(cell);
                cell.style.justify_content = Align::Start;
                cell.frame.height = row.frame.height;
            }
        }
        for (end, cell) in &carried[..previous] {
            let mut part = cell.clone();
            part.frame.height = row.frame.height;
            part.style.min_height = None;
            if *end > i + 1 {
                open_bottom(&mut part);
            }
            cells.push_back(part);
        }
        carried.retain(|(end, _)| *end > i + 1);
        cells.make_contiguous().sort_by(|a, b| a.frame.left.total_cmp(&b.frame.left));
        // Consume the measured minimum once, on the row. A minimum on
        // each cell would expand both fragments back to the full height.
        row.style.min_height = Some(Length::Points(row.frame.height));
        row.style.display = Display::Flex;
        row.style.direction = super::style::Direction::Row;
        row.children = cells;
        row.window_end = row.children.len();
        row.child_scan = ChildScan::of(&row.children, &row.style);
    }
    node.table_grid = None;
    node.has_table_grid = false;
    node.style.display = Display::Block;
    node.wrap = true;
    node.child_scan = ChildScan::of(&node.children, &node.style);
}

// Chromium repeats header and footer groups only up to a quarter of
// the fragmentainer each. Measure once rows have their real cell heights.
fn limit_table_repeats(node: &mut Node, area: f32) {
    if node.role == Some(super::tree::Role::Table) {
        let mut changed = false;
        for foot in [false, true] {
            let is_group =
                |n: &&Node| n.is_fixed() && !n.style.absolute && n.repeat_at_foot == foot;
            let rows = if foot {
                node.children.iter().rev().take_while(is_group).count()
            } else {
                node.children.iter().take_while(is_group).count()
            };
            let start = if foot { node.children.len() - rows } else { 0 };
            let group = start..start + rows;
            let height = node.children.range(group.clone()).map(|n| n.frame.height).sum::<f32>();
            if height > area * 0.25 + SAFETY_THRESHOLD {
                for row in node.children.range_mut(group) {
                    row.fixed = None;
                    row.repeat_at_foot = false;
                    row.keep_with_next = false;
                }
                changed = true;
            }
        }
        if changed {
            node.child_scan = ChildScan::of(&node.children, &node.style);
        }
    }
    for child in node.children.iter_mut().take(node.window_end) {
        limit_table_repeats(child, area);
    }
}

// A split normally keeps the same line boxes. At a change of page width
// resume shaping at the first remaining glyph, as for text leaving a float.
// Do not revisit the unmeasured tail of a windowed document.
fn reflow_continuations(node: &mut Node) {
    if node.lines_kept
        && node.line_clamp().is_none()
        && node.text.as_ref().is_some_and(|text| !text.has_exclusion())
    {
        node.resume = node.lines.first().map(|line| line.glyphs.start);
    }
    for child in node.children.iter_mut().take(node.window_end) {
        reflow_continuations(child);
    }
}

fn paginate_untimed(
    source: PageSource,
    first_page_number: usize,
    maximum_pages: usize,
    reach: Reach,
) -> Result<Vec<LaidPage>, String> {
    let PageSource { width, height, mut node, .. } = source;
    let base_geometry = (width, height, node.style.padding);
    let template_index =
        node.children.iter().position(|child| child.paged_flags & super::paged::FOOTNOTE_AREA != 0);
    let template = template_index.and_then(|index| node.children.remove(index));
    if node.paged_flags & FOOTNOTE != 0 {
        if template.is_none() {
            return Err("Page with footnotes is missing its footnote area".into());
        }
        if !node.wrap {
            return Err("A page needs pagination to place footnotes".into());
        }
    }
    if template_index.is_some() {
        node.child_scan = ChildScan::of(&node.children, &node.style);
    }
    let mut pages = Vec::new();
    let mut pending = Some(node);
    fn transformed_bottom(node: &Node, top: f32) -> f32 {
        if node.is_fixed() || node.page_margin {
            return 0.;
        }
        let y = top + node.frame.top;
        let bottom = node
            .style
            .collapsed_extent(node.frame.width, node.frame.height)
            .map_or(0., |(_, h)| y + h);
        node.children.iter().map(|child| transformed_bottom(child, y)).fold(bottom, f32::max)
    }
    let mut overflow_pages = 0;
    let mut last_width: Option<f32> = None;

    while let Some(mut page) = pending.take() {
        if pages.len() >= maximum_pages {
            return Err("PDF page budget exceeded".into());
        }

        let mut page_number = first_page_number + pages.len();
        if let Some(right) = required_side(&page)
            && right != super::paged::is_right(page_number)
        {
            // Replace the flow before cloning so a large pending column is never copied.
            let children = std::mem::take(&mut page.children);
            let mut blank = page.clone();
            page.children = children;
            blank.paged_flags |= super::paged::BLANK_PAGE;
            let (width, height) =
                super::paged::apply_geometry(&mut blank, page_number, base_geometry);
            blank.children.extend(page.children.iter().filter(|child| child.is_fixed()).cloned());
            // It holds a float only through its fixed children, not those of the page it copies.
            super::float::recount(&mut blank);
            blank.child_scan = ChildScan::of(&blank.children, &blank.style);
            blank.resolve_page_numbers(page_number, page_number, false);
            layout_page(&mut blank, width, height, Some(height))?;
            pages.push(LaidPage {
                width,
                height,
                node: blank,
                scale: 1.0,
                cuts: false,
                print_right: None,
            });
            if pages.len() >= maximum_pages {
                return Err("PDF page budget exceeded".into());
            }
            page_number += 1;
        }

        let (width, height) = super::paged::apply_geometry(&mut page, page_number, base_geometry);

        let mut print_right = None;
        if page.style.chromium_pagination
            && let (Length::Points(left), Length::Points(right)) =
                (page.style.padding[LEFT], page.style.padding[RIGHT])
        {
            let printable = width - left - right;
            if printable > 0. && left >= 0. && right >= 0. {
                print_right = Some(right);
                let snapped = (printable / 0.75 - 0.01).ceil() * 0.75;
                page.style.padding[RIGHT] = Length::Points((width - left - snapped).max(0.));
            }
            if last_width.replace(printable).is_some_and(|old| (printable - old).abs() > 0.01) {
                reflow_continuations(&mut page);
            }
        }

        if crate::inspect::is_on() {
            crate::inspect::set_page(page_number);
        }

        if !page.wrap {
            page.resolve_page_numbers(page_number, page_number, false);
            layout_page(&mut page, width, height, Some(height))?;
            pages.push(LaidPage {
                width,
                height,
                node: page,
                scale: 1.0,
                cuts: false,
                print_right,
            });

            break;
        }

        // Page-number text is measured with the number it will carry; the total is not known yet.
        layout_remaining(&mut page, width, height, page_number, reach)?;
        if page.style.split_flex_margins {
            for _ in 0..8 {
                if !lift_to_floors(&mut page) {
                    break;
                }
                layout_remaining(&mut page, width, height, page_number, reach)?;
            }
        }

        let padding_top = page.frame.padding[TOP];
        let padding_bottom = page.frame.padding[BOTTOM];
        let wrap_area = height - padding_bottom;
        let content_area = height - padding_bottom - padding_top;
        if page.style.chromium_pagination {
            limit_table_repeats(&mut page, content_area);
            fragment_spans(&mut page, wrap_area, content_area);
        }
        let (mut plan, area) = if let Some(template) = &template {
            plan_with_footnotes(&page, width, height, template)?
        } else {
            let plan = plan_cut(
                wrap_area,
                content_area,
                &page.children,
                page.window_end,
                Above { again: page.holds_columns, ..Above::default() },
                page.style.display,
            );
            (plan, None)
        };
        plan.again = page.holds_columns.then_some((wrap_area, content_area));
        let place = Below { page: true, cut: wrap_area, used: content_area };
        let raised = bring_up(&mut page, &plan, place);
        let children = std::mem::take(&mut page.children);
        let (staying, mut moving, mut scan) =
            apply_plan(&page.style, children, page.child_scan, plan);
        if !raised.is_empty() {
            page.children = moving;
            scan = put_first(&mut page, &raised);
            moving = std::mem::take(&mut page.children);
        }
        let mut current = page.clone();

        current.child_scan = ChildScan::of(&staying, &current.style);
        current.children = staying;
        layout_page(&mut current, width, height, Some(height))?;
        let continuation = if let Some(area) = area {
            current.children.push_back(area.node);
            current.child_scan = ChildScan::of(&current.children, &current.style);
            area.remainder
        } else {
            None
        };
        if page.style.chromium_pagination && content_area > 0. {
            let bottom = transformed_bottom(&current, -padding_top);
            if bottom > content_area {
                let sheets = ((bottom - 0.01) / content_area).ceil() as usize;
                overflow_pages = overflow_pages.max(pages.len().saturating_add(sheets));
                if overflow_pages > maximum_pages {
                    return Err("PDF page budget exceeded".into());
                }
            }
        }
        pages.push(LaidPage { width, height, node: current, scale: 1.0, cuts: false, print_right });

        if let Some(mut note) = continuation {
            let template = template.as_ref().ok_or("Missing footnote area")?;
            loop {
                if pages.len() >= maximum_pages {
                    return Err("PDF page budget exceeded".into());
                }
                let mut continuation_page = page.clone();
                continuation_page
                    .children
                    .extend(moving.iter().filter(|child| child.is_fixed()).cloned());
                continuation_page.child_scan =
                    ChildScan::of(&continuation_page.children, &continuation_page.style);
                let number = first_page_number + pages.len();
                let (width, height) =
                    super::paged::apply_geometry(&mut continuation_page, number, base_geometry);
                continuation_page.resolve_page_numbers(number, number, false);
                layout_page(&mut continuation_page, width, height, Some(height))?;
                let frame = &continuation_page.frame;
                let bottom = height - frame.padding[BOTTOM];
                let left = frame.padding[LEFT];
                let box_width = width - left - frame.padding[RIGHT];
                let box_height = bottom - frame.padding[TOP];
                let measured = measure_footnote_area(template, [note], box_width, height)?;
                let mut part = if measured.frame.height > box_height {
                    split_footnote(measured, box_height, box_width, height)?
                } else {
                    FootnoteArea { node: measured, remainder: None }
                };
                position_footnote_area(&mut part.node, left, bottom, box_width);
                continuation_page.children.push_back(part.node);
                continuation_page.child_scan =
                    ChildScan::of(&continuation_page.children, &continuation_page.style);
                pages.push(LaidPage {
                    width,
                    height,
                    node: continuation_page,
                    print_right: None,
                    scale: 1.0,
                    cuts: false,
                });
                let Some(rest) = part.remainder else { break };
                note = rest;
            }
        }

        // The regular continuation path repeats fixed headers and
        // applies page-specific geometry, even after the flow ends.
        if pages.len() < overflow_pages
            || (!moving.is_empty() && !moving.iter().all(Node::is_fixed))
        {
            page.children = moving;
            page.child_scan = scan;
            super::float::recount(&mut page);
            drop_margins_at_cut(&mut page);
            pending = Some(page);
        }
    }

    Ok(pages)
}

/// Fills in the final page numbers. A page is laid out again only when a numbered node may now
/// take a different size; otherwise the texts that changed are broken into lines again in the
/// frames they have. A page that lost a node since it was laid out (a header left off the first
/// page, which leaves the page unmeasured) is laid out again when it has numbers to fill in.
#[cfg(test)]
pub fn number_pages(pages: &mut [LaidPage]) -> Result<(), String> {
    number_pages_with_labels(pages, &[])
}

pub(super) fn number_pages_with_labels(
    pages: &mut [LaidPage],
    labels: &[usize],
) -> Result<(), String> {
    crate::inspect::span(crate::inspect::Phase::Pagination, || number_pages_untimed(pages, labels))
}

fn number_pages_untimed(pages: &mut [LaidPage], labels: &[usize]) -> Result<(), String> {
    #[cfg(test)]
    if NUMBER_WITH_REFERENCE.get() {
        return number_pages_reference(pages);
    }

    let total = pages.len();

    for (index, page) in pages.iter_mut().enumerate() {
        let stale = !page.node.measured;
        let mut renumbered = Renumbered::default();

        page.node.renumber(labels.get(index).copied().unwrap_or(index + 1), total, &mut renumbered);

        if renumbered.resized || (stale && renumbered.filled) {
            layout_page(&mut page.node, page.width, page.height, Some(page.height))?;
        }
        check_table_grid_fits(&page.node, 0.0, page.height - page.node.frame.padding[BOTTOM])?;
    }

    Ok(())
}

/// The numbering every page was laid out again by, kept to check the one above against.
#[cfg(test)]
pub(crate) fn number_pages_reference(pages: &mut [LaidPage]) -> Result<(), String> {
    let total = pages.len();

    for (index, page) in pages.iter_mut().enumerate() {
        if page.node.resolve_page_numbers_reference(index + 1, total) {
            layout_page(&mut page.node, page.width, page.height, Some(page.height))?;
        }
        check_table_grid_fits(&page.node, 0.0, page.height - page.node.frame.padding[BOTTOM])?;
    }

    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Makes [`number_pages`] number with [`number_pages_reference`], to compare whole PDFs.
    pub(crate) static NUMBER_WITH_REFERENCE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

fn check_table_grid_fits(node: &Node, parent_top: f32, bottom: f32) -> Result<(), String> {
    if !node.has_table_grid {
        return Ok(());
    }
    let top = parent_top + node.frame.top;
    if node.table_grid.is_some() && top + node.frame.height > bottom + SAFETY_THRESHOLD {
        return Err(
            "A group of rows joined by table spans exceeds the printable page height".into()
        );
    }
    for child in &node.children {
        check_table_grid_fits(child, top, bottom)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use std::collections::HashSet;
    use std::rc::Rc;

    use super::RAISING_STEPS;
    use super::{LaidPage, number_pages, number_pages_reference, paginate, paginate_with};
    use crate::layout::drop_first_copies;
    use crate::layout::engine::{
        CHILDREN_PLANNED, CHILDREN_SCANNED, NODES_LAID_OUT, PASSES, Reach, WINDOW_PLANS_CHECKED,
        text_width,
    };
    use crate::layout::style::{Length, TOP};
    use crate::layout::tree::{Kind, Node, build};
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 40,
        maximum_pixels: 1_000_000,
        maximum_nodes: 5_000,
        maximum_response_bytes: 1 << 24,
    };

    fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": kind, "properties": properties, "children": children })
    }

    #[test]
    fn explicit_false_fixed_respects_a_page_break() {
        let mut second = text("second");
        second["properties"]["fixed"] = json!(false);
        second["properties"]["break"] = json!(true);
        assert_eq!(pages(vec![text("first"), second]).len(), 2);
    }

    fn text(content: &str) -> Value {
        node("text", json!({ "style": { "fontSize": 10 } }), vec![json!(content)])
    }

    /// A LETTER page with 32 points of padding: 728 points of content, cut at 760.
    fn pages(children: Vec<Value>) -> Vec<LaidPage> {
        let page = node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), children);
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");
        let source = document.pages.into_iter().next().expect("one page");

        paginate(source, 1, LIMITS.maximum_pages).expect("pagination")
    }

    fn filler(height: f32) -> Value {
        node("view", json!({ "style": { "height": height } }), vec![])
    }

    /// A text that goes on from a box is cut between its lines, the rest at the row's edge, and
    /// moves on with the box when none of its lines stays.
    #[test]
    fn a_text_that_goes_on_from_a_box_is_cut_with_it() {
        let line = || {
            let tag = node("view", json!({ "style": { "width": 30, "height": 8 } }), vec![]);
            let row = json!({ "continueText": true,
                "style": { "flexDirection": "row", "flexWrap": "wrap" } });
            node("view", row, vec![tag, text(&"some words ".repeat(60))])
        };
        let whole = pages(vec![line()]);
        let row = &whole[0].node.children[0];
        let count = row.children[1].lines.len();
        assert!(count > 5 && row.children[1].follows.is_some());
        let height = row.frame.height;

        for short in 0..=height.ceil() as usize + 4 {
            let laid = pages(vec![filler(728.0 - short as f32), line()]);
            let rows: Vec<&Node> = laid
                .iter()
                .flat_map(|page| &page.node.children)
                .filter(|child| child.continues_text)
                .collect();
            let mut lines = 0;
            for (index, row) in rows.iter().enumerate() {
                let text = row.children.iter().find(|child| child.kind == Kind::Text);
                let text = text.unwrap_or_else(|| panic!("{short}: a box without its text"));
                lines += text.lines.len();
                // The box is on the page of the text's first line, and only there.
                assert_eq!(row.children.len(), if index == 0 { 2 } else { 1 }, "{short}");
                assert_eq!(text.follows.is_some(), index == 0, "{short}");
                assert!(text.frame.left.abs() < 0.1, "{short}: {}", text.frame.left);
            }
            assert_eq!(lines, count, "{short}");
        }
    }

    #[test]
    fn signature_section_moves_together_only_when_it_fits_a_page() {
        let signer = |name: &str| {
            node("view", json!({ "wrap": false, "style": { "height": 100 } }), vec![text(name)])
        };
        let group = |count: usize| {
            node(
                "view",
                json!({ "keepTogether": true }),
                (0..count).map(|i| signer(&format!("Signer {i}"))).collect(),
            )
        };

        // Exactly enough room, one point short, and a group inside two plain wrappers.
        assert_eq!(pages(vec![filler(428.0), group(3)]).len(), 1);
        let wrap = |child| node("view", json!({}), vec![child]);
        let moved = pages(vec![filler(429.0), wrap(wrap(group(3)))]);
        assert_eq!(moved.len(), 2);
        assert_eq!(moved[0].node.children.len(), 1);
        assert_eq!(moved[1].node.children[0].children[0].children[0].children.len(), 3);

        // An oversized roster fills the remaining room, then continues in signer order.
        let spread = pages(vec![filler(128.0), group(9)]);
        assert_eq!(spread.len(), 2);
        let names = |page: &LaidPage| {
            page.node
                .children
                .back()
                .expect("section")
                .children
                .iter()
                .map(|signer| {
                    signer.children[0].text.as_ref().expect("name").spans()[0].text.clone()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&spread[0]), (0..6).map(|i| format!("Signer {i}")).collect::<Vec<_>>());
        assert_eq!(names(&spread[1]), ["Signer 6", "Signer 7", "Signer 8"]);
    }

    /// Everything a page shows: every node's kind and box, and every line's place and text.
    fn fingerprint(pages: &[LaidPage]) -> Vec<String> {
        fn walk(node: &Node, out: &mut Vec<String>) {
            let frame = &node.frame;

            out.push(format!(
                "{:?} {} {} {} {} {:?} {:?}",
                node.kind,
                frame.left,
                frame.top,
                frame.width,
                frame.height,
                frame.padding,
                frame.border
            ));

            for line in node.lines.iter() {
                // The glyphs the line draws, with their placement, as the PDF writer reads them.
                let drawn = node.text.as_ref().map(|text| {
                    let (glyphs, _, range) = line.content(text.shaped());

                    glyphs[range]
                        .iter()
                        .map(|glyph| (glyph.id, glyph.advance, glyph.x_offset, glyph.y_offset))
                        .collect::<Vec<_>>()
                });

                out.push(format!(
                    "  line {} {} {} {} {:?} {} {} {} {} {:?}",
                    line.x,
                    line.y,
                    line.width,
                    line.height,
                    line.glyphs,
                    line.ascent,
                    line.space_stretch,
                    line.broken_word,
                    line.hyphen,
                    drawn
                ));
            }

            if let Some(text) = &node.text {
                out.push(format!(
                    "  text {:?}",
                    text.spans().iter().map(|span| span.text.as_str()).collect::<Vec<_>>()
                ));
            }

            if let Some(barcode) = &node.barcode {
                let symbol = &barcode.symbol;

                out.push(format!(
                    "  barcode {:?} {} {} {} {:?}",
                    barcode.value, symbol.columns, symbol.rows, symbol.quiet, symbol.dark
                ));
            }

            for child in &node.children {
                walk(child, out);
            }
        }

        let mut out = Vec::new();

        for (index, page) in pages.iter().enumerate() {
            out.push(format!("page {index}"));
            walk(&page.node, &mut out);
        }

        out
    }

    /// Paginates with both reaches and requires the same pages, node for node.
    fn same_with_both_reaches(page_style: Value, children: Vec<Value>) -> usize {
        let render = |reach: Reach| {
            let page =
                node("page", json!({ "size": "LETTER", "style": page_style }), children.clone());
            let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
                .expect("a valid layout");
            let source = document.pages.into_iter().next().expect("one page");
            let mut pages =
                paginate_with(source, 1, LIMITS.maximum_pages, reach).expect("pagination");

            number_pages(&mut pages).expect("numbering");

            fingerprint(&pages)
        };

        let (windowed, complete) = (render(Reach::NextCut), render(Reach::Everything));

        assert_eq!(windowed.len(), complete.len());

        for (line, (left, right)) in windowed.iter().zip(&complete).enumerate() {
            assert_eq!(left, right, "first difference at fingerprint line {line}");
        }

        windowed.iter().filter(|line| line.starts_with("page ")).count()
    }

    fn lorem(index: usize) -> String {
        format!("Item {index} carries a description long enough to wrap onto a second line in a narrow cell. ").repeat(1 + index % 3)
    }

    fn row(index: usize) -> Value {
        node(
            "view",
            json!({ "style": { "flexDirection": "row", "paddingVertical": 4, "borderBottomWidth": 1 } }),
            vec![
                node(
                    "text",
                    json!({ "style": { "flex": 5, "fontSize": 9 } }),
                    vec![json!(lorem(index))],
                ),
                node(
                    "text",
                    json!({ "style": { "flex": 2, "fontSize": 9, "textAlign": "right", "paddingTop": (index % 5) * 3 } }),
                    vec![json!(format!("${index}.00"))],
                ),
            ],
        )
    }

    fn footer() -> Value {
        node(
            "text",
            json!({ "fixed": true, "pageNumberText": "Page {pageNumber} of {totalPages}", "style": { "position": "absolute", "bottom": 12, "left": 32, "fontSize": 8 } }),
            vec![],
        )
    }

    #[test]
    fn leaving_out_the_tail_of_long_columns_changes_no_page() {
        let padded = json!({ "padding": 32, "fontFamily": "Archivo" });
        let table = |rows: usize| {
            node(
                "view",
                json!({ "style": { "marginBottom": 8, "gap": 2 } }),
                (0..rows).map(row).collect(),
            )
        };

        // A long table inside the page, with a repeated header and a numbered footer.
        let header = node(
            "view",
            json!({ "fixed": true, "style": { "height": 18, "marginBottom": 6 } }),
            vec![text("Header")],
        );
        let pages = same_with_both_reaches(
            padded.clone(),
            vec![header, text("Title"), table(160), text("Totals"), footer()],
        );

        assert!(pages > 6);

        // Rows straight under the page, unbreakable blocks and forced breaks among them.
        let mut mixed: Vec<Value> = (0..150).map(row).collect();

        for index in (0..150).step_by(13) {
            mixed[index] = node(
                "view",
                json!({ "wrap": false, "break": index % 39 == 0, "style": { "padding": 6 } }),
                vec![text(&lorem(index)), text(&lorem(index + 1))],
            );
        }

        mixed.push(footer());
        assert!(same_with_both_reaches(padded.clone(), mixed) > 4);

        // Tables nested in bordered boxes, and paragraphs that split across pages.
        let nested = node(
            "view",
            json!({ "style": { "padding": 8, "borderWidth": 1 } }),
            vec![node("view", json!({ "style": { "gap": 3 } }), (0..120).map(row).collect())],
        );
        let paragraphs: Vec<Value> = (0..40)
            .map(|index| {
                node(
                    "text",
                    json!({ "style": { "marginBottom": 6, "lineHeight": 1.4 } }),
                    vec![json!(lorem(index).repeat(6))],
                )
            })
            .collect();

        assert!(
            same_with_both_reaches(
                padded.clone(),
                vec![nested, node("view", json!({}), paragraphs)]
            ) > 4
        );
    }

    #[test]
    fn a_footer_written_last_leaves_the_page_windowed_and_painted_last() {
        let footer = node(
            "text",
            json!({ "fixed": true, "pageNumberText": "{pageNumber}/{totalPages}", "style": { "position": "absolute", "bottom": 12, "left": 32, "fontSize": 8 } }),
            vec![],
        );
        let mut children: Vec<Value> = (0..300).map(row).collect();

        children.push(footer);

        let page =
            node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), children.clone());
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");
        let root = &document.pages[0].node;

        // Layout keeps the footer first; painting still finds it last.
        assert!(root.children[0].is_fixed());
        assert_eq!(root.children[0].paint_index, 300);
        assert_eq!(root.children[1].paint_index, 0);
        assert!(same_with_both_reaches(json!({ "padding": 32 }), children) > 5);
    }

    /// A footer that repeats as an overlay, written wherever the test puts it.
    fn overlay() -> Value {
        node(
            "view",
            json!({ "fixed": true, "style": { "position": "absolute", "bottom": 12, "left": 32, "width": 40, "height": 4 } }),
            vec![],
        )
    }

    #[test]
    fn repeated_nodes_never_push_a_block_onto_an_identical_page() {
        // A block that empties its column at the cut stays on the page when nothing else flows
        // there, wherever the repeated nodes were written.
        let block = node(
            "view",
            json!({ "style": { "paddingTop": 40 } }),
            vec![node("view", json!({ "wrap": false, "style": { "height": 700 } }), vec![])],
        );

        assert_eq!(pages(vec![block.clone(), overlay()]).len(), 1);
        assert_eq!(pages(vec![overlay(), block.clone()]).len(), 1);

        // The same with a header in the flow: moving the block on would repeat this page forever.
        let header = node("view", json!({ "fixed": true, "style": { "height": 20 } }), vec![]);

        assert_eq!(pages(vec![header, block]).len(), 1);

        // A node too tall for any page keeps only what was written before it.
        let tall = node("view", json!({ "wrap": false, "style": { "height": 900 } }), vec![]);
        let laid = pages(vec![tall.clone(), text("after"), overlay()]);

        assert_eq!(laid.len(), 2);
        assert_eq!(laid[0].node.children.len(), 1);
        assert_eq!(laid[1].node.children.len(), 2);
        assert_eq!(pages(vec![overlay(), tall, text("after")])[0].node.children.len(), 2);
    }

    #[test]
    fn columns_whose_layout_depends_on_their_tail_are_laid_out_whole() {
        let padded = json!({ "padding": 32 });

        // Negative margins, a box anchored to the bottom, children that grow, a fit-content
        // column, a fixed-height column, page numbers inside the flow, and a two-column row.
        let pulled: Vec<Value> = (0..120)
            .map(|index| {
                node(
                    "view",
                    json!({ "style": { "marginTop": if index % 4 == 0 { -3 } else { 2 } } }),
                    vec![text(&lorem(index))],
                )
            })
            .collect();
        let anchored = node(
            "view",
            json!({ "style": { "position": "absolute", "bottom": 40, "right": 32, "width": 30, "height": 30 } }),
            vec![],
        );
        let growing: Vec<Value> = (0..80)
            .map(|index| node("view", json!({ "style": { "flex": 1 } }), vec![text(&lorem(index))]))
            .collect();
        let fitted =
            node("view", json!({ "style": { "alignSelf": "center" } }), (0..80).map(row).collect());
        let fixed_height =
            node("view", json!({ "style": { "height": 900 } }), (0..60).map(row).collect());
        let numbered: Vec<Value> = (0..60)
            .map(|index| {
                node(
                    "view",
                    json!({}),
                    vec![
                        node(
                            "text",
                            json!({ "pageNumberText": "On {pageNumber}/{totalPages}" }),
                            vec![],
                        ),
                        text(&lorem(index)),
                    ],
                )
            })
            .collect();
        let columns = node(
            "view",
            json!({ "style": { "flexDirection": "row", "gap": 12 } }),
            vec![
                node(
                    "view",
                    json!({ "style": { "flex": 1 } }),
                    (0..90).map(|index| text(&lorem(index))).collect(),
                ),
                node(
                    "view",
                    json!({ "style": { "flex": 1, "justifyContent": "center" } }),
                    (0..40).map(|index| text(&lorem(index))).collect(),
                ),
            ],
        );

        let mut first = pulled;

        first.push(anchored);
        assert!(same_with_both_reaches(padded.clone(), first) > 2);
        assert!(same_with_both_reaches(padded.clone(), vec![node("view", json!({}), growing)]) > 1);
        assert!(same_with_both_reaches(padded.clone(), vec![fitted, fixed_height]) > 2);
        assert!(same_with_both_reaches(padded.clone(), numbered) > 1);
        assert!(same_with_both_reaches(padded, vec![columns]) > 1);
    }

    #[test]
    fn content_that_fits_stays_on_one_page_of_the_real_height() {
        let pages = pages(vec![filler(700.0), text("fits")]);

        assert_eq!(pages.len(), 1);
        assert_eq!((pages[0].node.frame.width, pages[0].node.frame.height), (612.0, 792.0));
    }

    #[test]
    fn a_node_below_the_page_moves_to_the_next_one() {
        let pages = pages(vec![filler(700.0), filler(100.0), text("after")]);

        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].node.children.len(), 2);
        // The cut view keeps what fits and continues at the top of the next page.
        assert_eq!(pages[0].node.children[1].frame.height, 28.0);
        assert_eq!(
            (pages[1].node.children[0].frame.top, pages[1].node.children[0].frame.height),
            (32.0, 72.0)
        );
    }

    #[test]
    fn an_unbreakable_node_moves_whole_and_break_starts_a_page() {
        let whole = node("view", json!({ "wrap": false, "style": { "height": 100 } }), vec![]);
        let broken = node("view", json!({ "break": true }), vec![text("new page")]);
        let pages = pages(vec![filler(700.0), whole, broken]);

        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].node.children.len(), 1);
        assert_eq!(pages[1].node.children[0].frame.height, 100.0);
        assert_eq!(pages[2].node.children.len(), 1);
    }

    fn broken(mut node: Value) -> Value {
        node["properties"]["break"] = json!(true);
        node
    }

    #[test]
    fn a_break_before_the_first_content_of_a_page_starts_no_page() {
        let laid = pages(vec![broken(text("first")), text("second")]);

        assert_eq!(laid.len(), 1);
        assert_eq!(texts(&laid[0]), ["first", "second"]);
    }

    #[test]
    fn a_break_on_the_first_child_of_the_first_view_starts_no_page() {
        let view = |children| node("view", json!({}), children);
        let nested = pages(vec![view(vec![broken(text("first")), text("second")])]);

        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].node.children[0].children.len(), 2);

        let deeper = pages(vec![view(vec![view(vec![broken(text("first"))]), text("second")])]);

        assert_eq!(deeper.len(), 1);

        // A view too tall for the page is cut where the page ends, its first child on page one.
        let tall = pages(vec![view(vec![broken(text("first")), filler(1000.0)])]);

        assert_eq!(tall.len(), 2);
        assert_eq!(tall[0].node.children[0].children.len(), 2);
        assert!(!tall[0].node.children[0].children[0].lines.is_empty());
    }

    #[test]
    fn repeated_and_absolute_nodes_are_no_content_before_a_break() {
        let header =
            node("view", json!({ "fixed": true, "style": { "height": 20 } }), vec![text("Header")]);
        let absolute = node(
            "view",
            json!({ "style": { "position": "absolute", "top": 0, "width": 10, "height": 10 } }),
            vec![],
        );

        for before in [header, overlay(), absolute] {
            let laid = pages(vec![before, broken(text("first")), text("second")]);

            assert_eq!(laid.len(), 1);
            assert_eq!(texts(&laid[0]), ["first", "second"]);
        }
    }

    #[test]
    fn a_break_after_content_still_starts_a_page() {
        let flat = pages(vec![text("first"), broken(text("second"))]);

        assert_eq!(flat.len(), 2);
        assert_eq!(texts(&flat[0]), ["first"]);
        assert_eq!(texts(&flat[1]), ["second"]);

        // Content before the view counts for the break on the view's first child.
        let nested =
            pages(vec![text("first"), node("view", json!({}), vec![broken(text("second"))])]);

        assert_eq!(nested.len(), 2);
    }

    #[test]
    fn consecutive_breaks_start_one_page_each_after_content() {
        assert_eq!(pages(vec![broken(text("a")), broken(text("b"))]).len(), 2);
        assert_eq!(pages(vec![text("x"), broken(text("a")), broken(text("b"))]).len(), 3);
    }

    /// A view 40 points tall with a 30-point top margin.
    fn spaced() -> Value {
        node("view", json!({ "style": { "height": 40, "marginTop": 30 } }), vec![])
    }

    #[test]
    fn a_break_in_a_view_that_moves_on_whole_keeps_its_margin() {
        // The view holding the break moves on whole, without being rearmed.
        let nested = pages(vec![text("first"), node("view", json!({}), vec![broken(spaced())])]);
        let holder = &nested[1].node.children[0];

        assert_eq!(nested.len(), 2);
        assert_eq!(holder.frame.top + holder.children[0].frame.top, 62.0);
    }

    #[test]
    fn a_break_pushed_below_the_cut_by_its_margin_keeps_it() {
        // Its own margin pushes the break below the cut: it moves on without being rearmed.
        let pushed = pages(vec![filler(720.0), broken(spaced())]);

        assert_eq!(pushed.len(), 2);
        assert_eq!(pushed[1].node.children[0].frame.top, 62.0);
    }

    #[test]
    fn the_rest_of_a_cut_node_whose_break_was_ignored_loses_margins_at_the_cut() {
        // The view's break is ignored on page one; the unforced cut inside it drops the margin
        // of the child that starts page two.
        let view = broken(node("view", json!({}), vec![filler(700.0), spaced()]));
        let laid = pages(vec![view]);
        let rest = &laid[1].node.children[0];

        assert_eq!(laid.len(), 2);
        assert_eq!(rest.frame.top + rest.children[0].frame.top, 32.0);
    }

    #[test]
    fn fixed_nodes_repeat_and_carry_their_page_number() {
        let footer = node(
            "text",
            json!({ "fixed": true, "pageNumberText": "{pageNumber}/{totalPages}", "style": { "fontSize": 8 } }),
            vec![],
        );
        let mut pages = pages(vec![footer, filler(700.0), filler(700.0)]);

        super::number_pages(&mut pages).expect("numbering");

        assert_eq!(pages.len(), 2);

        for (index, page) in pages.iter().enumerate() {
            let footer = &page.node.children[0];

            assert_eq!(
                footer.text.as_ref().map(|text| text.spans()[0].text.clone()),
                Some(format!("{}/2", index + 1))
            );
            assert_eq!(footer.lines.len(), 1);
        }
    }

    fn paragraph(words: usize, style: Value) -> Value {
        let mut style = style;
        style["fontSize"] = json!(10);
        style["width"] = json!(60);
        let words: Vec<String> = (0..words).map(|index| format!("w{index}")).collect();

        node("text", json!({ "style": style }), vec![json!(words.join(" "))])
    }

    fn heading(keep: bool) -> Value {
        node(
            "text",
            json!({ "keepWithNext": keep, "style": { "fontSize": 10 } }),
            vec![json!("Heading")],
        )
    }

    fn texts(page: &LaidPage) -> Vec<String> {
        page.node
            .children
            .iter()
            .filter(|child| !child.lines.is_empty())
            .filter_map(|child| child.text.as_ref())
            .map(|text| text.spans().iter().map(|span| span.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn a_heading_kept_with_next_moves_with_the_first_lines_it_introduces() {
        // The heading fits at the bottom; nothing of the paragraph does.
        let alone = pages(vec![filler(712.0), heading(false), paragraph(12, json!({}))]);
        let kept = pages(vec![filler(712.0), heading(true), paragraph(12, json!({}))]);

        assert_eq!(texts(&alone[0]), ["Heading"]);
        assert!(texts(&kept[0]).is_empty());
        assert_eq!(texts(&kept[1])[0], "Heading");
    }

    #[test]
    fn a_heading_before_a_paragraph_cut_across_pages_stays() {
        let pages =
            pages(vec![filler(690.0), heading(true), paragraph(12, json!({})), heading(false)]);

        assert_eq!(texts(&pages[0])[0], "Heading");
        assert_eq!(texts(&pages[0]).len(), 2);
    }

    #[test]
    fn a_break_inside_a_container_that_fits_still_starts_a_page() {
        let mut attachment = filler(50.0);
        attachment["properties"]["break"] = json!(true);
        let pages = pages(vec![node("view", json!({}), vec![filler(100.0), attachment])]);

        assert_eq!(pages.len(), 2);
    }

    #[test]
    fn keep_with_next_chains_and_yields_to_a_forced_break() {
        let mut next = paragraph(12, json!({}));
        next["properties"]["break"] = json!(true);
        let chained =
            pages(vec![filler(700.0), heading(true), heading(true), paragraph(12, json!({}))]);
        let forced = pages(vec![filler(600.0), heading(true), next]);

        assert!(texts(&chained[0]).is_empty());
        assert_eq!(texts(&chained[1])[..2], ["Heading", "Heading"]);
        assert_eq!(texts(&forced[0]), ["Heading"]);
    }

    #[test]
    fn a_chain_with_nothing_before_it_on_the_page_is_cut_instead_of_moving_forever() {
        let chain: Vec<Value> =
            (0..80).map(|_| heading(true)).chain([paragraph(4, json!({}))]).collect();
        let pages = pages(chain);

        assert!(pages.len() >= 2 && pages.len() < 10);
    }

    #[test]
    fn a_page_leading_chain_can_split_a_nested_kept_group_between_rows() {
        let mut first = filler(645.);
        first["properties"]["keepWithNext"] = json!(true);
        let mut row = filler(60.);
        row["properties"]["keepWithNext"] = json!(true);
        let mut last = filler(60.);
        last["properties"]["keepTogether"] = json!(true);
        let group = node("view", json!({"keepTogether":true}), vec![row, last]);
        let laid = pages(vec![first, node("view", json!({}), vec![group])]);
        assert_eq!(laid.len(), 2);
        assert_eq!(laid[0].node.children.len(), 2);
        assert_eq!(laid[0].node.children[1].children[0].children.len(), 1);
    }

    #[test]
    fn relax_orphans_before_breaking_an_unmovable_chain() {
        let mut first = filler(704.0);
        first["properties"]["keepWithNext"] = json!(true);
        let laid = pages(vec![first, paragraph(12, json!({"orphans": 3}))]);
        assert_eq!(laid.len(), 2);
        assert_eq!(laid[0].node.children.len(), 2);
        assert_eq!(laid[0].node.children[1].lines.len(), 2);
    }

    #[test]
    fn orphans_and_widows_are_inherited_styles() {
        let three = json!({ "orphans": 3, "widows": 3 });
        // About two lines of the paragraph fit under the filler.
        let default = pages(vec![filler(704.0), paragraph(12, json!({}))]);
        let strict = pages(vec![node(
            "view",
            json!({ "style": three }),
            vec![filler(704.0), paragraph(12, json!({}))],
        )]);

        assert_eq!(default[0].node.children[1].lines.len(), 2);
        // Three lines cannot stay, so the paragraph moves whole and leaves no empty piece.
        assert_eq!(strict[0].node.children[0].children.len(), 1);
        assert!(strict[1].node.children[0].children[0].lines.len() >= 3);
    }

    #[test]
    fn a_row_cut_in_its_top_padding_moves_whole_with_its_padding() {
        let row = node(
            "view",
            json!({ "style": { "flexDirection": "row", "paddingVertical": 12, "borderTopWidth": 1 } }),
            vec![text("Stop 9"), text("$316.00")],
        );
        // 8 points remain under the filler: the cut would fall inside the row's padding.
        let pages = pages(vec![filler(720.0), row]);
        let moved = &pages[1].node.children[0];

        assert_eq!(pages[0].node.children.len(), 1);
        assert_eq!(moved.style.padding[TOP], Length::Points(12.0));
        assert_eq!(moved.style.border_width[TOP], 1.0);
        assert_eq!(moved.children.len(), 2);
    }

    #[test]
    fn a_margin_at_an_unforced_cut_is_dropped_and_after_a_break_kept() {
        let spaced = |extra: Value| {
            let mut properties = json!({ "style": { "height": 40, "marginTop": 30 } });
            properties
                .as_object_mut()
                .expect("an object")
                .extend(extra.as_object().expect("an object").clone());
            node("view", properties, vec![])
        };
        let unforced = pages(vec![filler(700.0), spaced(json!({}))]);
        let forced = pages(vec![filler(100.0), spaced(json!({ "break": true }))]);

        assert_eq!(unforced[1].node.children[0].frame.top, 32.0);
        assert_eq!(forced[1].node.children[0].frame.top, 62.0);
    }

    #[test]
    fn text_keeps_two_lines_on_each_side_of_a_cut() {
        let paragraph = node(
            "text",
            json!({ "style": { "fontSize": 10, "width": 60 } }),
            vec![json!("one two three four five six seven eight nine ten eleven twelve")],
        );
        // Three of the paragraph's lines fit under the filler.
        let pages = pages(vec![filler(690.0), paragraph]);
        let (first, second) = (&pages[0].node.children[1], &pages[1].node.children[0]);

        assert_eq!(pages.len(), 2);
        assert_eq!(first.kind, Kind::Text);
        assert!(first.lines.len() >= 2 && second.lines.len() >= 2);
        assert_eq!(second.lines[0].y, 0.0);
    }

    #[test]
    fn a_clamped_text_splits_only_the_lines_it_keeps() {
        let paragraph = node(
            "text",
            json!({ "style": {
                "fontSize": 10, "width": 60, "maxLines": 5, "textOverflow": "ellipsis"
            } }),
            vec![json!("one two three four five six seven eight nine ten eleven twelve")],
        );
        let whole = pages(vec![paragraph.clone()]);
        let alone = &whole[0].node.children[0];
        let block = alone.text.as_ref().expect("a text block");
        let all = block.lines(
            text_width(alone),
            0.0,
            alone.text_align(),
            alone.text_wrap(),
            None,
            &alone.bands,
        );
        let last = alone.lines.last().expect("the kept lines");

        assert!(all.len() > 5);
        assert_eq!(alone.lines.len(), 5);
        assert!(last.ellipsis && alone.lines[..4].iter().all(|line| !line.ellipsis));
        assert_eq!(alone.frame.height, last.y + last.height);

        // Three of the kept lines fit under the filler: the other two go to the next page.
        let split = pages(vec![filler(690.0), paragraph]);
        let (first, second) = (&split[0].node.children[1], &split[1].node.children[0]);

        assert_eq!(split.len(), 2);
        assert_eq!(first.lines.len() + second.lines.len(), 5);
        assert!(first.lines.iter().all(|line| !line.ellipsis));
        assert!(second.lines.last().is_some_and(|line| line.ellipsis));
        assert_eq!(second.lines.last().map(|line| line.glyphs.clone()), Some(last.glyphs.clone()));
    }

    #[test]
    fn lines_are_shared_not_copied() {
        let paragraph = || {
            node(
                "text",
                json!({ "style": { "fontSize": 10, "width": 60 } }),
                vec![json!(
                    "Words repeated in a narrow column, long enough to wrap onto many lines."
                )],
            )
        };

        // Two copies of one paragraph at one width show the lines the text block broke once.
        let laid = pages(vec![paragraph(), paragraph()]);
        let (first, second) = (&laid[0].node.children[0], &laid[0].node.children[1]);
        let block = first.text.as_ref().expect("a text block");
        let shared = block.lines(
            text_width(first),
            0.0,
            first.text_align(),
            first.text_wrap(),
            first.line_clamp(),
            &first.bands,
        );

        assert!(shared.len() > 4);
        assert!(Rc::ptr_eq(&first.lines, &shared));
        assert!(Rc::ptr_eq(&second.lines, &shared));

        // A cut gives each part lines of its own and leaves the shared lines whole and in place.
        let laid = pages(vec![filler(690.0), paragraph(), paragraph()]);
        let (staying, moved) = (&laid[0].node.children[1], &laid[1].node.children[0]);
        let copy = &laid[1].node.children[1];
        let block = staying.text.as_ref().expect("a text block");
        let shared = block.lines(
            text_width(copy),
            0.0,
            copy.text_align(),
            copy.text_wrap(),
            copy.line_clamp(),
            &copy.bands,
        );
        let kept = staying.lines.len();

        assert!(kept >= 2 && moved.lines.len() >= 2);
        assert_eq!(kept + moved.lines.len(), shared.len());
        assert!(!Rc::ptr_eq(&staying.lines, &shared) && !Rc::ptr_eq(&moved.lines, &shared));
        assert!(Rc::ptr_eq(&copy.lines, &shared));
        assert_eq!(moved.lines[0].y, 0.0);
        assert!(shared[kept].y > 0.0);

        for (index, line) in shared.iter().enumerate() {
            let part =
                if index < kept { &staying.lines[index] } else { &moved.lines[index - kept] };
            let offset = if index < kept { 0.0 } else { shared[kept].y };

            assert_eq!(
                (part.y + offset, part.width, part.glyphs.clone()),
                (line.y, line.width, line.glyphs.clone())
            );
        }
    }

    #[test]
    fn a_row_that_would_be_torn_moves_whole() {
        let cell = |padding_top: f32, content: &str| {
            node(
                "view",
                json!({ "style": { "flex": 1, "paddingTop": padding_top } }),
                vec![text(content)],
            )
        };
        let row = node(
            "view",
            json!({ "style": { "flexDirection": "row" } }),
            vec![cell(0.0, "LINE-0112"), cell(20.0, "$238.75")],
        );
        // The first cell's line fits on the page; the second cell's does not.
        let pages = pages(vec![filler(703.0), row]);

        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].node.children.len(), 1);

        let moved = &pages[1].node.children[0];

        assert_eq!(moved.children.len(), 2);
        assert!(moved.children.iter().all(|cell| cell.children[0].lines.len() == 1));
    }

    /// A table view as the HTML compiler writes one: a repeated header row, `count` rows of
    /// `height` points that do not split, and an optional repeated footer row.
    fn html_table(count: usize, height: f32, header: Value, footer: Option<Value>) -> Value {
        let row = |index: usize| {
            node(
                "view",
                json!({ "wrap": false, "role": "row",
                        "style": { "flexDirection": "row", "height": height } }),
                vec![text(&format!("Row {index}"))],
            )
        };
        let mut rows = vec![header];
        rows.extend((1..=count).map(row));
        rows.extend(footer);
        node("view", json!({ "role": "table" }), rows)
    }

    fn band(label: &str, properties: Value) -> Value {
        let mut properties = properties;
        properties["role"] = json!("row");
        properties["fixed"] = json!(true);
        properties["wrap"] = json!(false);
        properties["style"] = json!({ "flexDirection": "row", "height": 14 });
        node("view", properties, vec![text(label)])
    }

    /// Every text of a page, depth first, in the order the nodes are written.
    fn deep_texts(page: &LaidPage) -> Vec<String> {
        fn walk(node: &Node, out: &mut Vec<String>) {
            if let Some(text) = node.text.as_ref().filter(|_| !node.lines.is_empty()) {
                out.push(text.spans().iter().map(|span| span.text.as_str()).collect());
            }
            for child in &node.children {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(&page.node, &mut out);
        out
    }

    /// The rows' labels of each page, in the order they are drawn.
    fn row_labels(pages: &[LaidPage]) -> Vec<Vec<String>> {
        pages.iter().map(deep_texts).collect()
    }

    #[test]
    fn a_table_header_is_not_left_alone_at_the_foot_of_a_page() {
        // 28 points remain under the filler: the header fits, the header and a row do not.
        let header = band("Header", json!({ "keepWithNext": true }));
        let pages = pages(vec![filler(700.0), html_table(3, 20.0, header, None)]);
        let labels = row_labels(&pages);

        assert_eq!(labels[0], Vec::<String>::new(), "{labels:?}");
        assert_eq!(labels[1], ["Header", "Row 1", "Row 2", "Row 3"], "{labels:?}");
    }

    #[test]
    fn a_header_without_keep_with_next_still_stays_alone_as_before() {
        let header = band("Header", json!({}));
        let pages = pages(vec![filler(700.0), html_table(3, 20.0, header, None)]);

        assert_eq!(row_labels(&pages)[0], ["Header"]);
    }

    /// A footer row that repeats at the foot of every page, as the HTML compiler writes a tfoot
    /// row: `repeatAtFoot` alone, which implies `fixed`.
    fn foot_band(label: &str) -> Value {
        node(
            "view",
            json!({ "role": "row", "repeatAtFoot": true, "wrap": false,
                    "style": { "flexDirection": "row", "height": 14 } }),
            vec![text(label)],
        )
    }

    #[test]
    fn a_table_footer_repeats_at_the_foot_of_every_page() {
        let table = |footer: Value| {
            html_table(60, 18.0, band("Header", json!({ "keepWithNext": true })), Some(footer))
        };
        let pages = pages(vec![table(foot_band("Footer"))]);
        let labels = row_labels(&pages);

        assert_eq!(pages.len(), 2, "{labels:?}");
        for (page, labels) in pages.iter().zip(&labels) {
            let table = &page.node.children[0];
            let footer = table.children.back().expect("rows");

            assert_eq!(labels.first().map(String::as_str), Some("Header"), "{labels:?}");
            assert_eq!(labels.last().map(String::as_str), Some("Footer"), "{labels:?}");
            // The footer sits under the last row, inside the page.
            assert!(table.frame.top + footer.frame.top + footer.frame.height <= 760.01);
        }
        // 728 points hold the header, the footer and 38 rows of 18 points.
        assert_eq!(labels[0][38], "Row 38", "{labels:?}");
        assert_eq!(labels[1][1], "Row 39", "{labels:?}");

        // Without repeatAtFoot a trailing fixed row reserves nothing, as before.
        let fixed = pages_of(table(band("Footer", json!({}))));
        assert_eq!(row_labels(&fixed)[0][39], "Row 39");
    }

    #[test]
    fn repeat_at_foot_other_than_true_or_false_is_refused() {
        let mut footer = foot_band("Footer");
        footer["properties"]["repeatAtFoot"] = json!("yes");
        let page =
            node("page", json!({}), vec![html_table(2, 18.0, band("H", json!({})), Some(footer))]);
        let error = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .err()
            .expect("refused");

        assert!(error.contains("repeatAtFoot is true or false"), "{error}");
    }

    #[test]
    fn repeat_at_foot_before_its_parents_content_is_refused() {
        let built = |rows: Vec<Value>| {
            let page = node("page", json!({}), vec![node("view", json!({}), rows)]);
            build(Some(&node("document", json!({}), vec![page])), &LIMITS, None).err()
        };
        let row = |label: &str| node("view", json!({ "role": "row" }), vec![text(label)]);
        let overlay = node("view", json!({ "style": { "position": "absolute" } }), vec![]);

        let error = built(vec![foot_band("Footer"), row("Body")]).expect("refused");
        assert!(error.contains("repeatAtFoot must follow its parent's content"), "{error}");
        assert!(error.contains("/children/0/properties/repeatAtFoot"), "{error}");
        assert!(built(vec![row("Body"), foot_band("Footer"), row("After")]).is_some());

        // Other foot rows and out-of-flow nodes may follow it.
        assert_eq!(built(vec![row("Body"), foot_band("A"), overlay, foot_band("B")]), None);
    }

    #[test]
    fn a_footer_row_leaves_a_long_table_laid_out_in_linear_time() {
        // Each page lays out only the rows that can decide its cut, and the footer: twice the
        // rows take about twice the work, not four times.
        let work = |rows: usize| {
            let before = NODES_LAID_OUT.get();
            let header = band("Header", json!({ "keepWithNext": true }));
            let laid = pages(vec![html_table(rows, 18.0, header, Some(foot_band("Footer")))]);
            assert!(laid.len() > rows / 45, "{} pages", laid.len());
            NODES_LAID_OUT.get() - before
        };
        let (single, double) = (work(400), work(800));

        assert!(double * 10 < single * 25, "{single} nodes for 400 rows, {double} for 800");
    }

    #[test]
    fn a_box_holding_a_long_automatic_table_is_measured_in_linear_time() {
        // A box no narrower than its content measures the automatic table in it at its
        // narrowest; that is measured once from the whole table, not again on every page: twice
        // the rows take about twice the work, not four times.
        let work = |rows: usize| {
            let row = |index: usize| {
                let cell = |column: usize, label: String| {
                    node(
                        "text",
                        json!({ "sharedColumn": column, "style": { "fontSize": 10 } }),
                        vec![json!(label)],
                    )
                };
                node(
                    "view",
                    json!({ "role": "row", "wrap": false,
                            "style": { "flexDirection": "row", "height": 18 } }),
                    vec![cell(0, format!("Row {index}")), cell(1, "Amount".into())],
                )
            };
            let table = node(
                "view",
                json!({ "role": "table", "autoTableColumns": true,
                        "style": { "alignSelf": "flex-start", "maxWidth": "100%" } }),
                (1..=rows).map(row).collect(),
            );
            let cell = node("view", json!({ "style": { "minWidth": "auto" } }), vec![table]);

            let before = NODES_LAID_OUT.get();
            let laid = pages(vec![cell]);
            assert!(laid.len() > rows / 45, "{} pages", laid.len());
            NODES_LAID_OUT.get() - before
        };
        let (single, double) = (work(300), work(600));

        assert!(double * 10 < single * 25, "{single} nodes for 300 rows, {double} for 600");
    }

    fn pages_of(child: Value) -> Vec<LaidPage> {
        pages(vec![child])
    }

    #[test]
    fn refuses_more_pages_than_the_budget() {
        let page = node("page", json!({}), (0..30).map(|_| filler(700.0)).collect());
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");
        let source = document.pages.into_iter().next().expect("one page");

        assert!(paginate(source, 1, 5).is_err());
    }

    /// Lays the document out as a render does before numbering: paginated, with the first copy
    /// of each `hideOnFirstPage` node removed.
    fn laid(page_style: &Value, children: &[Value]) -> Vec<LaidPage> {
        let page =
            node("page", json!({ "size": "LETTER", "style": page_style }), children.to_vec());
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");
        let mut pages = Vec::new();

        for source in document.pages {
            let remaining = LIMITS.maximum_pages - pages.len();

            pages.extend(paginate(source, pages.len() + 1, remaining).expect("pagination"));
        }

        let mut seen = HashSet::new();

        for page in &mut pages {
            drop_first_copies(&mut page.node, &mut seen);
        }

        pages
    }

    /// Numbers the pages and returns how many layout passes that took.
    fn number_counting(
        pages: &mut [LaidPage],
        number: fn(&mut [LaidPage]) -> Result<(), String>,
    ) -> usize {
        let before = PASSES.get();

        number(pages).expect("numbering");

        PASSES.get() - before
    }

    /// Numbers the same document in place and by laying every numbered page out again, and
    /// requires the same pages. Returns the pages and the passes each numbering took.
    fn numbered_both_ways(
        page_style: Value,
        children: Vec<Value>,
    ) -> (Vec<LaidPage>, usize, usize) {
        let mut pages = laid(&page_style, &children);
        let mut reference = laid(&page_style, &children);
        let passes = number_counting(&mut pages, number_pages);
        let reference_passes = number_counting(&mut reference, number_pages_reference);
        let (numbered, expected) = (fingerprint(&pages), fingerprint(&reference));

        assert_eq!(numbered.len(), expected.len());

        for (line, (left, right)) in numbered.iter().zip(&expected).enumerate() {
            assert_eq!(left, right, "first difference at fingerprint line {line}");
        }

        (pages, passes, reference_passes)
    }

    fn page_number_text(style: Value, template: &str) -> Value {
        node("text", json!({ "pageNumberText": template, "style": style }), vec![])
    }

    /// A repeated page-number text.
    fn numbered_footer(style: Value, template: &str) -> Value {
        let mut footer = page_number_text(style, template);

        footer["properties"]["fixed"] = json!(true);
        footer
    }

    #[test]
    fn an_absolute_footer_is_numbered_without_relayout() {
        let (pages, passes, reference_passes) =
            numbered_both_ways(json!({ "padding": 32 }), vec![text("The only page"), footer()]);

        assert_eq!(pages.len(), 1);
        assert_eq!(reference_passes, 1);
        assert_eq!(passes, 0);

        let footer = &pages[0].node.children[0];

        assert_eq!(footer.text.as_ref().expect("text").spans()[0].text, "Page 1 of 1");
        assert_eq!(footer.lines.len(), 1);
    }

    #[test]
    fn an_in_flow_page_number_that_grows_still_relayouts() {
        // A footer in the flow, as wide as its text and set against the right edge.
        let footer = numbered_footer(
            json!({ "alignSelf": "flex-end", "fontSize": 8 }),
            "Page {pageNumber} of {totalPages}",
        );
        let children: Vec<Value> =
            (0..10).map(|_| filler(700.0)).chain(std::iter::once(footer)).collect();
        let style = json!({ "padding": 32 });
        let footer_of = |page: &LaidPage| page.node.children.back().expect("footer").frame;
        let before: Vec<f32> =
            laid(&style, &children).iter().map(|page| footer_of(page).width).collect();
        let (pages, passes, reference_passes) = numbered_both_ways(style, children);

        assert_eq!(pages.len(), 10);
        assert_eq!(reference_passes, 10);
        // Pages 1 to 9 were measured as "Page n of n" and now read "Page n of 10".
        assert_eq!(passes, 9);

        for (index, page) in pages.iter().enumerate() {
            let footer = page.node.children.back().expect("footer");
            let expected = format!("Page {} of 10", index + 1);

            assert_eq!(footer.text.as_ref().expect("text").spans()[0].text, expected);

            if index < 9 {
                assert!(footer.frame.width > before[index], "page {index} footer did not widen");
                assert_eq!(footer.frame.left + footer.frame.width, 612.0 - 32.0);
            } else {
                assert_eq!(footer.frame.width, before[index]);
            }
        }
    }

    #[test]
    fn a_footer_across_the_page_keeps_its_frame_while_its_number_widens() {
        // Set across the page by both insets: a wider number changes only its lines.
        let across = numbered_footer(
            json!({ "position": "absolute", "bottom": 12, "left": 32, "right": 32, "textAlign": "right", "fontSize": 8 }),
            "Page {pageNumber} of {totalPages}",
        );
        let children: Vec<Value> =
            (0..12).map(|_| filler(700.0)).chain(std::iter::once(across)).collect();
        let style = json!({ "padding": 32 });
        let footer_of = |page: &LaidPage| -> Node { page.node.children[0].clone() };
        let before: Vec<Node> = laid(&style, &children).iter().map(footer_of).collect();
        let (pages, passes, reference_passes) = numbered_both_ways(style, children);

        assert_eq!(pages.len(), 12);
        assert_eq!(reference_passes, 12);
        assert_eq!(passes, 0);

        for (index, page) in pages.iter().enumerate() {
            let footer = footer_of(page);
            let line = &footer.lines[0];
            let earlier = &before[index].lines[0];

            assert_eq!(
                footer.text.as_ref().expect("text").spans()[0].text,
                format!("Page {} of 12", index + 1)
            );
            assert_eq!(footer.lines.len(), 1);
            assert_eq!(footer.frame.width, before[index].frame.width);
            assert_eq!(line.x + line.width, footer.frame.width, "set against the right edge");

            if index < 9 {
                assert!(line.width > earlier.width, "page {index}: the number widened");
            }
        }

        // A box too narrow for the wider number takes another line: the page is laid out again.
        let narrow = numbered_footer(
            json!({ "position": "absolute", "bottom": 12, "left": 32, "width": 43, "fontSize": 8 }),
            "Page {pageNumber} of {totalPages}",
        );
        let children: Vec<Value> =
            (0..12).map(|_| filler(700.0)).chain(std::iter::once(narrow)).collect();
        let style = json!({ "padding": 32 });
        let height = |page: &LaidPage| page.node.children[0].frame.height;
        let before: Vec<f32> = laid(&style, &children).iter().map(height).collect();
        let (pages, passes, _) = numbered_both_ways(style, children);

        // "Page n of n" fits one line until n reaches 10; "Page n of 12" takes two.
        assert_eq!(passes, 9);

        for (index, page) in pages.iter().enumerate() {
            assert_eq!(page.node.children[0].lines.len(), 2);
            assert_eq!(height(page) > before[index], index < 9, "page {index}");
        }
    }

    #[test]
    fn renumbering_matches_laying_every_page_out_again() {
        let absolute = |extra: Value| {
            let mut style = json!({ "position": "absolute", "bottom": 12, "fontSize": 8 });

            for (key, value) in extra.as_object().expect("style") {
                style[key] = value.clone();
            }

            style
        };
        let page_of = "Page {pageNumber} of {totalPages}";
        // As the HTML converter writes an `@page` margin box that counts pages.
        let margin_box = |align: &str| {
            node(
                "view",
                json!({ "fixed": true, "style": { "position": "absolute", "top": 752, "height": 40, "left": 36, "right": 36, "justifyContent": "center" } }),
                vec![page_number_text(json!({ "textAlign": align, "fontSize": 9 }), page_of)],
            )
        };
        let qr = node(
            "barcode",
            json!({ "fixed": true, "format": "qr", "value": "{pageNumber}/{totalPages}", "style": { "position": "absolute", "bottom": 4, "right": 8, "width": 24 } }),
            vec![],
        );
        let linear = node(
            "barcode",
            json!({ "fixed": true, "format": "code128", "value": "P-{pageNumber}-{totalPages}", "style": { "height": 12 } }),
            vec![],
        );
        let row_footer = node(
            "view",
            json!({ "fixed": true, "style": { "flexDirection": "row", "alignItems": "baseline" } }),
            vec![
                node(
                    "text",
                    json!({ "style": { "flex": 1, "fontSize": 8 } }),
                    vec![json!("Confidential")],
                ),
                page_number_text(json!({ "fontSize": 8 }), page_of),
            ],
        );
        let header = node(
            "view",
            json!({ "fixed": true, "hideOnFirstPage": true, "style": { "height": 14 } }),
            vec![page_number_text(json!({ "fontSize": 8, "textAlign": "center" }), "{pageNumber}")],
        );
        let footers: Vec<(&str, Vec<Value>)> = vec![
            ("absolute left", vec![footer()]),
            ("absolute right", vec![numbered_footer(absolute(json!({ "right": 32 })), page_of)]),
            (
                "absolute centred",
                vec![numbered_footer(
                    absolute(json!({ "left": 32, "right": 32, "textAlign": "center" })),
                    page_of,
                )],
            ),
            ("margin box right", vec![margin_box("right")]),
            ("margin box centre", vec![margin_box("center")]),
            (
                "in flow",
                vec![numbered_footer(json!({ "alignSelf": "flex-end", "fontSize": 8 }), page_of)],
            ),
            ("in flow stretched", vec![numbered_footer(json!({ "fontSize": 8 }), page_of)]),
            ("in a row", vec![row_footer]),
            (
                "justified",
                vec![numbered_footer(
                    absolute(json!({ "left": 32, "width": 90, "textAlign": "justify" })),
                    "Page {pageNumber} of {totalPages} of the agreement between the parties",
                )],
            ),
            (
                "hyphenated",
                vec![numbered_footer(
                    absolute(json!({ "left": 32, "width": 34 })),
                    "Seiten\u{ad}zahl {pageNumber}\u{ad}von\u{ad}{totalPages}",
                )],
            ),
            (
                "right to left",
                vec![numbered_footer(
                    absolute(json!({ "right": 32, "textAlign": "right" })),
                    "\u{5e2}\u{5de}\u{5d5}\u{5d3} {pageNumber} \u{5de}\u{5ea}\u{5d5}\u{5da} {totalPages}",
                )],
            ),
            (
                "proportional digits across the page",
                vec![numbered_footer(
                    absolute(
                        json!({ "left": 48, "right": 48, "textAlign": "right", "fontFamily": "Archivo" }),
                    ),
                    page_of,
                )],
            ),
            (
                "right to left across the page",
                vec![numbered_footer(
                    absolute(json!({ "left": 32, "right": 32, "textAlign": "right" })),
                    "\u{5e2}\u{5de}\u{5d5}\u{5d3} {pageNumber} \u{5de}\u{5ea}\u{5d5}\u{5da} {totalPages}",
                )],
            ),
            (
                "set width, centred by alignSelf",
                vec![numbered_footer(
                    absolute(json!({ "width": 90, "alignSelf": "center", "textAlign": "center" })),
                    page_of,
                )],
            ),
            (
                "set width, alignSelf baseline",
                vec![numbered_footer(
                    absolute(json!({ "width": 90, "alignSelf": "baseline" })),
                    page_of,
                )],
            ),
            (
                "narrow, centred by alignSelf",
                vec![numbered_footer(
                    absolute(json!({ "width": 43, "alignSelf": "center" })),
                    page_of,
                )],
            ),
            (
                "narrow, taking more lines",
                vec![numbered_footer(
                    absolute(json!({ "left": 32, "width": 43, "textAlign": "center" })),
                    page_of,
                )],
            ),
            (
                "mixed direction",
                vec![numbered_footer(
                    absolute(json!({ "left": 32, "width": 60 })),
                    "Page {pageNumber} \u{5de}\u{5ea}\u{5d5}\u{5da} {totalPages} pages",
                )],
            ),
            (
                "total only",
                vec![numbered_footer(absolute(json!({ "right": 32 })), "of {totalPages}")],
            ),
            ("no placeholder", vec![numbered_footer(absolute(json!({ "left": 32 })), "Draft")]),
            ("barcodes", vec![qr, linear]),
            ("header hidden on the first page", vec![header, footer()]),
        ];

        let mut saved = 0;

        for (name, footer) in &footers {
            for count in [1, 9, 10, 12] {
                let fillers = (0..count).map(|_| filler(640.0));

                for content in [fillers.collect::<Vec<_>>(), (0..count * 14).map(row).collect()] {
                    let children: Vec<Value> = content.into_iter().chain(footer.clone()).collect();
                    let (_, passes, reference_passes) =
                        numbered_both_ways(json!({ "padding": 32 }), children);

                    assert!(passes <= reference_passes, "{name}, {count} pages");
                    saved += reference_passes - passes;
                }
            }
        }

        assert!(saved > 0);

        // Numbered text in the flow, some of it long enough to be split across pages.
        let numbered: Vec<Value> = (0..50)
            .flat_map(|index| {
                let template = if index % 7 == 0 {
                    "Line {pageNumber} of {totalPages}. ".repeat(60)
                } else {
                    "On {pageNumber}/{totalPages}".to_owned()
                };

                [page_number_text(json!({ "fontSize": 9 }), &template), row(index)]
            })
            .collect();

        numbered_both_ways(json!({ "padding": 32 }), numbered);
    }

    /// The native invoice the speed cases time: a page-number footer and a table whose header row
    /// repeats on every page.
    fn invoice(rows: usize) -> Vec<Value> {
        let cell = |value: String, width: Option<f32>| {
            let size = width.map_or(json!({ "flex": 1 }), |width| json!({ "width": width }));

            node("text", json!({ "style": size }), vec![json!(value)])
        };
        let row = |values: [String; 3], fixed: bool| {
            node(
                "view",
                json!({ "fixed": fixed, "wrap": false,
                        "style": { "flexDirection": "row", "gap": 8, "paddingVertical": 4,
                                   "borderBottomWidth": 0.5, "borderBottomColor": "#dddddd" } }),
                vec![
                    cell(values[0].clone(), None),
                    cell(values[1].clone(), Some(40.0)),
                    cell(values[2].clone(), Some(70.0)),
                ],
            )
        };
        let footer = node(
            "text",
            json!({ "fixed": true, "pageNumberText": "Page {pageNumber} of {totalPages}",
                    "style": { "position": "absolute", "bottom": 24, "left": 48, "right": 48,
                               "textAlign": "right", "fontSize": 8 } }),
            vec![],
        );
        let mut table = vec![row(["Item".into(), "Qty".into(), "Price".into()], true)];

        table.extend((0..rows).map(|index| {
            row(
                [
                    format!("Freight charge {index}, pallet and handling"),
                    "2".into(),
                    format!("{index}.50"),
                ],
                false,
            )
        }));

        vec![footer, node("view", json!({}), table)]
    }

    #[test]
    fn window_planning_looks_at_each_child_a_bounded_number_of_times() {
        let rows = 600;
        let before = CHILDREN_SCANNED.get();
        let laid = pages(invoice(rows));
        let scanned = CHILDREN_SCANNED.get() - before;

        // The footer, the table, its header row, and each row with its three cells.
        let nodes = 3 + 4 * (rows + 1);

        assert!(laid.len() > 12, "{} pages", laid.len());
        // A node is looked at when the tree is built, and a row again when the cut of its page
        // takes it off the table and when it stays there: not once for every page before it.
        assert!(
            scanned < 2 * nodes,
            "{scanned} children looked at for {nodes} nodes on {} pages",
            laid.len()
        );
    }

    #[test]
    fn window_plans_match_the_scanning_implementation() {
        // Every pass over the remaining content requires the plan the scanning implementation
        // makes and a kept scan that matches every node's children (see `plan_next_cut`). These
        // are the documents with the most such passes.
        let checked = || WINDOW_PLANS_CHECKED.get();
        let before = checked();

        leaving_out_the_tail_of_long_columns_changes_no_page();
        a_footer_written_last_leaves_the_page_windowed_and_painted_last();
        repeated_nodes_never_push_a_block_onto_an_identical_page();
        columns_whose_layout_depends_on_their_tail_are_laid_out_whole();
        renumbering_matches_laying_every_page_out_again();

        let corpus = checked() - before;

        assert!(corpus > 500, "{corpus} plans compared");

        // Blocks that pull themselves up by a margin, each the first on its page, where the cut
        // drops that margin: on the page and inside a column.
        let pulled: Vec<Value> = (0..30)
            .map(|index| {
                let margin = if index % 7 == 0 && index > 0 { -3 } else { 0 };

                node(
                    "view",
                    json!({ "wrap": false, "style": { "height": 100, "marginTop": margin } }),
                    vec![],
                )
            })
            .collect();
        let before = checked();

        assert!(same_with_both_reaches(json!({ "padding": 32 }), pulled.clone()) > 4);
        assert!(
            same_with_both_reaches(json!({ "padding": 32 }), vec![node("view", json!({}), pulled)])
                > 4
        );
        assert!(checked() - before >= 8);

        // The speed cases' documents, smaller.
        let limits = Limits {
            maximum_pages: 200,
            maximum_pixels: 1_000_000,
            maximum_nodes: 50_000,
            maximum_response_bytes: 1 << 28,
        };
        let render = |body: Value| {
            let before = checked();

            crate::run(crate::Operation::Generate, body.to_string().as_bytes(), &limits, None)
                .map_err(|error| error.message)
                .expect("a PDF");
            checked() - before
        };
        let page = node(
            "page",
            json!({ "size": "A4", "style": { "fontFamily": "Archivo", "fontSize": 10, "lineHeight": 1.4, "padding": 48, "paddingBottom": 60 } }),
            invoice(1650),
        );
        let native = json!({ "version": 1, "layout": node("document", json!({}), vec![page]) });

        assert!(render(native) > 50);

        let rows: String = (0..500)
            .map(|index| {
                format!(
                    "<tr><td>Freight charge {index}, pallet and handling</td><td>2</td><td>{index}.50</td></tr>"
                )
            })
            .collect();
        let html = format!(
            "<meta charset='utf-8'><style>@page {{ size: A4; margin: 36pt }}
             body {{ font-family: Archivo; font-size: 10pt }}
             table {{ width: 100%; border-collapse: collapse }}
             td, th {{ padding: 4pt; text-align: left; border-bottom: 0.5pt solid #dddddd }}
             tr {{ break-inside: avoid }}</style>
             <table><thead><tr><th>Item</th><th>Qty</th><th>Price</th></tr></thead>
             <tbody>{rows}</tbody></table>"
        );
        let request = json!({ "version": 1, "html": html });
        let compiled = pressjet_html::compile(
            request.as_object().expect("an object"),
            &crate::font_families(),
        )
        .expect("compiled");

        assert!(render(compiled.body.clone()) > 10);
    }

    /// A grid of `count` cards in `columns` equal columns; card `index` is `height(index)` points
    /// tall and holds the text "Card {index}".
    fn card_grid(count: usize, columns: usize, height: impl Fn(usize) -> f32) -> Value {
        let card = |index: usize| {
            node(
                "view",
                json!({ "style": { "height": height(index), "backgroundColor": "#eeeeee" } }),
                vec![text(&format!("Card {index}"))],
            )
        };
        node(
            "view",
            json!({ "style": { "display": "grid", "gap": 10,
                               "gridTemplateColumns": vec!["1fr"; columns] } }),
            (0..count).map(card).collect(),
        )
    }

    /// The grid a page holds, the first view that is one, depth first.
    fn grid_on(page: &LaidPage) -> Option<&Node> {
        fn find(node: &Node) -> Option<&Node> {
            if node.style.display == crate::layout::style::Display::Grid {
                return Some(node);
            }
            node.children.iter().find_map(find)
        }
        find(&page.node)
    }

    /// The text of a node's first text descendant.
    fn label(node: &Node) -> String {
        match &node.text {
            Some(text) if !node.lines.is_empty() => {
                text.spans().iter().map(|span| span.text.as_str()).collect()
            }
            _ => node.children.iter().map(label).find(|text| !text.is_empty()).unwrap_or_default(),
        }
    }

    #[test]
    fn a_grid_breaks_between_its_rows() {
        // 14 rows of 60, 90 or 120 points, 10 apart: no page holds them all.
        let rows = |index: usize| 60.0 + (index / 3 % 3) as f32 * 30.0;
        let pages = pages(vec![card_grid(40, 3, rows)]);

        assert!(pages.len() >= 2, "{} pages", pages.len());

        let mut next = 0;
        for (number, page) in pages.iter().enumerate() {
            let grid = grid_on(page).expect("a grid on every page");
            let cards: Vec<&Node> = grid.children.iter().collect();

            // Whole rows only, but for the last.
            if number + 1 < pages.len() {
                assert_eq!(cards.len() % 3, 0, "page {number}: {} cards", cards.len());
            }
            for card in cards {
                assert_eq!(label(card), format!("Card {next}"), "page {number}");
                // No card is cut: each keeps its full height on its page.
                assert!((card.frame.height - rows(next)).abs() < 0.01, "page {number}");
                assert!(
                    grid.frame.top + card.frame.top + card.frame.height
                        <= page.height - 32.0 + 0.01,
                    "card {next} passes the foot of page {number}"
                );
                next += 1;
            }
        }
        assert_eq!(next, 40);
    }

    #[test]
    fn a_row_spanning_item_is_never_torn() {
        let item =
            |label: &str, style: Value| node("view", json!({ "style": style }), vec![text(label)]);
        let mut children = vec![
            item("A", json!({ "height": 100 })),
            item("B", json!({ "height": 100 })),
            item("C", json!({ "height": 100 })),
            // Rows 2 and 3, which the page's foot falls across.
            item("Tall", json!({ "gridRow": "span 2" })),
        ];
        children.extend(
            ["D", "E", "F", "G", "H", "I", "J"].map(|label| item(label, json!({ "height": 100 }))),
        );
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr", "1fr"] } }),
            children,
        );
        // The rows run 500 to 600, 600 to 700 and 700 to 800: the cut at 728 is in row 3.
        let pages = pages(vec![filler(500.0), grid]);
        let labels: Vec<Vec<String>> = pages
            .iter()
            .map(|page| {
                grid_on(page).map_or(vec![], |grid| grid.children.iter().map(label).collect())
            })
            .collect();

        assert_eq!(labels[0], ["A", "B", "C"], "{labels:?}");
        assert_eq!(labels[1][..5], ["Tall", "D", "E", "F", "G"], "{labels:?}");
        let tall = &grid_on(&pages[1]).unwrap().children[0];
        assert!((tall.frame.height - 200.0).abs() < 0.01, "{}", tall.frame.height);
    }

    #[test]
    fn the_rest_of_a_grid_keeps_its_columns_on_the_next_page() {
        let item = |label: String, style: Value| {
            node("text", json!({ "style": style }), vec![json!(label)])
        };
        let mut children = Vec::new();
        for row in 1..=30 {
            if row == 20 {
                // Placed on its own row across both columns: the auto items skip that row.
                children.push(item(
                    "Placed".into(),
                    json!({ "fontSize": 10, "height": 40, "gridRow": "20", "gridColumn": "1 / -1" }),
                ));
                continue;
            }
            let name = if row == 3 { "A much longer label".into() } else { format!("L{row}") };
            children.push(item(name, json!({ "fontSize": 10, "height": 40 })));
            children.push(item(format!("V{row}"), json!({ "fontSize": 10, "height": 40 })));
        }
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["auto", "1fr"] } }),
            children,
        );
        let pages = pages(vec![grid]);

        assert!(pages.len() >= 2, "{} pages", pages.len());
        let grids: Vec<&Node> = pages.iter().map(|page| grid_on(page).expect("a grid")).collect();
        let values: Vec<(usize, f32)> = grids
            .iter()
            .enumerate()
            .flat_map(|(number, grid)| {
                grid.children
                    .iter()
                    .filter(|item| label(item).starts_with('V'))
                    .map(move |item| (number, item.frame.left))
            })
            .collect();

        assert_eq!(values.len(), 29);
        assert!(values.iter().any(|(page, _)| *page > 0));
        // The auto column keeps the width its longest label gave it on the first page.
        assert!(values.iter().all(|(_, left)| (left - values[0].1).abs() < 0.01), "{values:?}");

        // The placed item lands on the row after row 19's, wherever row 19 went.
        let (page, grid) = grids
            .iter()
            .enumerate()
            .find(|(_, grid)| grid.children.iter().any(|item| label(item) == "Placed"))
            .expect("the placed item");
        let top = |name: &str| {
            grid.children.iter().find(|item| label(item) == name).map(|item| item.frame.top)
        };
        let placed = grid.children.iter().find(|item| label(item) == "Placed").unwrap();
        let before = top("L19").expect("row 19 on the placed item's page");
        assert!((top("Placed").unwrap() - (before + 40.0)).abs() < 0.01, "page {page}");
        assert!((top("L21").unwrap() - (before + 80.0)).abs() < 0.01, "page {page}");
        assert!((placed.frame.width - grid.frame.width).abs() < 0.01);
    }

    #[test]
    fn a_grid_with_keep_together_moves_whole_when_it_fits() {
        let grid = |keep: bool| {
            let mut grid = card_grid(12, 2, |_| 20.0);
            grid["properties"]["keepTogether"] = json!(keep);
            grid
        };
        // 128 points stay under the filler; the grid's six rows take 170.
        let kept = pages(vec![filler(600.0), grid(true)]);
        assert_eq!(kept.len(), 2);
        assert!(grid_on(&kept[0]).is_none());
        assert_eq!(grid_on(&kept[1]).unwrap().children.len(), 12);

        // Without it, the rows that fit stay.
        let broken = pages(vec![filler(600.0), grid(false)]);
        assert_eq!(broken.len(), 2);
        assert_eq!(grid_on(&broken[0]).unwrap().children.len(), 8);
        assert_eq!(grid_on(&broken[1]).unwrap().children.len(), 4);
    }

    /// The labels and left edges of a grid's items on each page.
    fn grid_places(pages: &[LaidPage]) -> Vec<Vec<(String, f32)>> {
        pages
            .iter()
            .map(|page| {
                grid_on(page).map_or(vec![], |grid| {
                    grid.children
                        .iter()
                        .filter(|item| !label(item).is_empty())
                        .map(|item| (label(item)[..2].to_string(), item.frame.left))
                        .collect()
                })
            })
            .collect()
    }

    #[test]
    fn the_items_of_a_torn_row_keep_their_columns_on_the_next_page() {
        // A short label beside a value taller than a page, then rows of short items: the value
        // goes on in its column, and the rows after it keep theirs.
        let short =
            |label: &str| node("view", json!({ "style": { "height": 14 } }), vec![text(label)]);
        let mut children = vec![short("A0"), paragraph(400, json!({}))];
        children.extend((0..6).map(|index| short(&format!("K{index}"))));
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["80", "1fr"] } }),
            children,
        );
        let pages = pages(vec![grid]);
        let places = grid_places(&pages);

        assert!(pages.len() >= 3, "{places:?}");
        for (number, page) in places.iter().enumerate() {
            for (name, left) in page {
                let column = match name.as_str() {
                    "A0" | "K0" | "K2" | "K4" => 0.0,
                    _ => 80.0,
                };
                assert!((left - column).abs() < 0.01, "page {number}: {places:?}");
            }
        }
        // No row after the value starts on a page before the value ends.
        let ends = places.iter().rposition(|page| page.iter().any(|(name, _)| name == "w0"));
        let starts = places.iter().position(|page| page.iter().any(|(name, _)| name == "K0"));
        assert!(starts >= ends && starts <= ends.map(|page| page + 1), "{places:?}");
    }

    #[test]
    fn a_break_in_a_torn_row_keeps_the_columns_of_the_items_after_it() {
        let item =
            |label: &str| node("view", json!({ "style": { "height": 14 } }), vec![text(label)]);
        let mut broken = item("B0");
        broken["properties"]["break"] = json!(true);
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["80", "1fr", "80"] } }),
            vec![item("A0"), paragraph(400, json!({})), broken, item("C0")],
        );
        let pages = pages(vec![grid]);
        let places = grid_places(&pages);
        let width = grid_on(&pages[0]).unwrap().frame.width;

        for page in &places {
            for (name, left) in page {
                let column = match name.as_str() {
                    "A0" | "C0" => 0.0,
                    "B0" => width - 80.0,
                    _ => 80.0,
                };
                assert!((left - column).abs() < 0.01, "{places:?}");
            }
        }
        assert!(places.iter().flatten().any(|(name, _)| name == "B0"), "{places:?}");
    }

    /// The labels of a grid's items on each page.
    fn grid_labels(pages: &[LaidPage]) -> Vec<Vec<String>> {
        grid_places(pages)
            .into_iter()
            .map(|page| page.into_iter().map(|(name, _)| name).collect())
            .collect()
    }

    #[test]
    fn a_forced_break_on_a_grid_item_starts_its_row_on_a_new_page() {
        let item =
            |label: &str| node("view", json!({ "style": { "height": 14 } }), vec![text(label)]);
        // A break on the first item of a row, or on one inside it: the row starts the next page.
        for broken in [3, 4] {
            let mut items: Vec<Value> = (0..6).map(|index| item(&format!("A{index}"))).collect();
            items[broken]["properties"]["break"] = json!(true);
            let grid = node(
                "view",
                json!({ "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr", "1fr"] } }),
                items,
            );
            let pages = pages(vec![grid]);

            assert_eq!(
                grid_labels(&pages),
                vec![vec!["A0", "A1", "A2"], vec!["A3", "A4", "A5"]],
                "break on A{broken}"
            );
            // The item is in the column it had.
            let places = grid_places(&pages);
            let width = grid_on(&pages[1]).unwrap().frame.width;
            assert!((places[1][1].1 - width / 3.0).abs() < 0.01, "{places:?}");
        }

        // In a grid that also crosses the page, the break wins where it comes first, and the
        // grid then breaks between its rows as before.
        let mut grid = card_grid(40, 3, |_| 60.0);
        grid["children"][6]["properties"]["break"] = json!(true);
        let pages = pages(vec![grid]);
        let counts: Vec<usize> =
            pages.iter().map(|page| grid_on(page).map_or(0, |grid| grid.children.len())).collect();
        assert_eq!(counts[0], 6, "{counts:?}");
        assert_eq!(counts.iter().sum::<usize>(), 40, "{counts:?}");
        assert!(counts[1] > 6, "the break is spent on its page: {counts:?}");
    }

    #[test]
    fn a_forced_break_on_a_first_row_grid_item_moves_the_grid_on_whole() {
        let item =
            |label: &str| node("view", json!({ "style": { "height": 14 } }), vec![text(label)]);
        let grid = |broken: Option<usize>| {
            let mut items: Vec<Value> = (0..4).map(|index| item(&format!("A{index}"))).collect();
            if let Some(broken) = broken {
                items[broken]["properties"]["break"] = json!(true);
            }
            node(
                "view",
                json!({ "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr"] } }),
                items,
            )
        };
        let all = vec![vec!["A0", "A1", "A2", "A3"]];

        // After content, as Chromium carries the break up to the grid: it starts the next page.
        for broken in [0, 1] {
            let pages = pages(vec![text("Before"), grid(Some(broken))]);
            assert_eq!(pages.len(), 2, "break on A{broken}");
            assert!(grid_on(&pages[0]).is_none(), "break on A{broken}");
            assert_eq!(grid_labels(&pages[1..]), all, "break on A{broken}");
        }
        // At the top of the page there is nothing to break from: one page, no empty one.
        for broken in [0, 1] {
            let pages = pages(vec![grid(Some(broken))]);
            assert_eq!(grid_labels(&pages), all, "break on A{broken}");
        }
        assert_eq!(grid_labels(&pages(vec![text("Before"), grid(None)])), all);
    }

    #[test]
    fn a_forced_break_on_a_first_row_html_grid_item_moves_the_grid_on_whole() {
        for broken in ["A0", "A1"] {
            let items: String = ["A0", "A1", "A2", "A3"]
                .iter()
                .map(|label| {
                    let style = if *label == broken { " style='break-before: page'" } else { "" };
                    format!("<div{style}>{label}</div>")
                })
                .collect();
            let html = format!(
                "<meta charset='utf-8'><style>@page {{ size: A4; margin: 36pt }}</style>\
                 <p>Before</p><div style='display: grid; grid-template-columns: 1fr 1fr'>{items}</div>"
            );
            let request = json!({ "version": 1, "html": html });
            let compiled = pressjet_html::compile(
                request.as_object().expect("an object"),
                &crate::font_families(),
            )
            .expect("compiled");
            let document = build(Some(&compiled.body["layout"]), &LIMITS, None).expect("a layout");
            let source = document.pages.into_iter().next().expect("one page");
            let pages = paginate(source, 1, LIMITS.maximum_pages).expect("pagination");

            assert_eq!(pages.len(), 2, "break on {broken}");
            assert!(grid_on(&pages[0]).is_none(), "break on {broken}");
            assert_eq!(grid_labels(&pages[1..]), vec![vec!["A0", "A1", "A2", "A3"]]);
        }
    }

    #[test]
    fn a_forced_break_on_an_html_grid_item_starts_its_row_on_a_new_page() {
        let html = "<meta charset='utf-8'><style>@page { size: A4; margin: 36pt }</style>\
            <div style='display: grid; grid-template-columns: 1fr 1fr'>\
            <div>A0</div><div>A1</div><div style='break-before: page'>A2</div><div>A3</div></div>";
        let request = json!({ "version": 1, "html": html });
        let compiled = pressjet_html::compile(
            request.as_object().expect("an object"),
            &crate::font_families(),
        )
        .expect("compiled");
        let document = build(Some(&compiled.body["layout"]), &LIMITS, None).expect("a layout");
        let source = document.pages.into_iter().next().expect("one page");
        let pages = paginate(source, 1, LIMITS.maximum_pages).expect("pagination");

        assert_eq!(grid_labels(&pages), vec![vec!["A0", "A1"], vec!["A2", "A3"]]);
    }

    #[test]
    fn an_absolute_item_in_a_torn_row_takes_no_cell_on_the_next_page() {
        // An absolutely placed child written inside the torn row stays on the page; the rest
        // must not give it a cell, or every item after it moves a column over.
        let short =
            |label: &str| node("view", json!({ "style": { "height": 14 } }), vec![text(label)]);
        let pinned = node(
            "view",
            json!({ "style": { "position": "absolute", "top": 0, "right": 0, "width": 8, "height": 8 } }),
            vec![],
        );
        let mut children = vec![short("A0"), pinned, paragraph(400, json!({}))];
        children.extend((0..6).map(|index| short(&format!("K{index}"))));
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["80", "1fr"] } }),
            children,
        );
        let pages = pages(vec![grid]);
        let places = grid_places(&pages);

        assert!(pages.len() >= 3, "{places:?}");
        for (number, page) in places.iter().enumerate() {
            for (name, left) in page {
                let column = match name.as_str() {
                    "A0" | "K0" | "K2" | "K4" => 0.0,
                    _ => 80.0,
                };
                assert!((left - column).abs() < 0.01, "page {number}: {places:?}");
            }
        }
    }

    #[test]
    fn the_place_of_a_torn_row_item_is_not_content() {
        // The place an item that stayed whole holds in the rest of a grid draws nothing, so it
        // is neither content nor flow on the page it lands on.
        let short = node("view", json!({ "style": { "height": 14 } }), vec![text("A0")]);
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["80", "1fr"] } }),
            vec![short, paragraph(400, json!({}))],
        );
        let pages = pages(vec![grid]);
        let rest = grid_on(&pages[1]).expect("the rest of the grid");
        let holder = rest.children.iter().find(|item| item.is_place_holder()).expect("a holder");

        assert!(!super::has_content(holder) && !super::flows(holder));
    }

    #[test]
    fn the_place_of_a_torn_row_item_is_never_reported_as_a_break() {
        // A plan whose only decided child is a place holder reports nothing: no source drew it.
        let item = text("A0");
        let document = build(
            Some(&node("document", json!({}), vec![node("page", json!({}), vec![item])])),
            &LIMITS,
            None,
        )
        .expect("a valid layout");
        let laid = &document.pages[0].node.children[0];
        let nodes: std::collections::VecDeque<Node> =
            [crate::layout::grid::place_holder(laid)].into();
        let ((), recording) = crate::inspect::record(|| {
            let mut plan = super::Plan::new(false);
            plan.fates.push(super::Fate::MovesOn { rearmed: false });
            plan.note(0, crate::inspect::Reason::NothingLeftHere, 10.0, 20.0);
            super::explain(&plan, &nodes);
        });

        assert!(recording.breaks.is_empty(), "{:?}", recording.breaks.len());
    }

    #[test]
    fn a_long_grid_is_laid_out_in_linear_time() {
        // The rest of a grid cut across pages keeps its columns' widths, so each later page lays
        // out only the rows that can decide its cut: twice the cards take about twice the work,
        // not four times.
        let work = |cards: usize| {
            let before = NODES_LAID_OUT.get();
            let laid = pages(vec![card_grid(cards, 3, |index| 20.0 + (index % 4) as f32)]);
            assert!(laid.len() >= cards / 70, "{} pages", laid.len());
            NODES_LAID_OUT.get() - before
        };
        let (single, double) = (work(600), work(1200));

        assert!(double * 10 < single * 25, "{single} nodes for 600 cards, {double} for 1200");
    }

    #[test]
    fn a_grid_row_taller_than_a_page_is_cut_as_a_row_of_views() {
        // One row of two paragraphs, each taller than a page.
        let grid = node(
            "view",
            json!({ "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr"] } }),
            vec![
                paragraph(600, json!({ "width": "auto" })),
                paragraph(500, json!({ "width": "auto" })),
            ],
        );
        let pages = pages(vec![grid]);

        assert!(pages.len() >= 2, "{} pages", pages.len());
        let lines: Vec<Vec<usize>> = pages
            .iter()
            .map(|page| {
                grid_on(page).map_or(vec![], |grid| {
                    grid.children.iter().map(|item| item.lines.len()).collect()
                })
            })
            .collect();
        // Both items are cut on the first page and go on side by side on the next.
        assert_eq!(lines[0].len(), 2, "{lines:?}");
        assert!(lines[0].iter().all(|count| *count > 0), "{lines:?}");
        let next = grid_on(&pages[1]).unwrap();
        assert_eq!(next.children.len(), 2, "{lines:?}");
        assert!(next.children[0].frame.left < next.children[1].frame.left);
        assert!((next.children[0].frame.top - next.children[1].frame.top).abs() < 0.01);
    }

    /// `children` in a block view named `room`, on a LETTER page with 32 points of padding
    /// (728 points of content, cut at 760).
    fn floats_document(children: Vec<Value>) -> Value {
        let room = node("view", json!({ "id": "room", "style": { "display": "block" } }), children);
        let page =
            node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), vec![room]);
        node("document", json!({}), vec![page])
    }

    fn float_pages(children: Vec<Value>) -> Vec<LaidPage> {
        let document =
            build(Some(&floats_document(children)), &LIMITS, None).expect("a valid layout");
        let source = document.pages.into_iter().next().expect("one page");

        paginate(source, 1, LIMITS.maximum_pages).expect("pagination")
    }

    /// A view named `id` floated with `style`, holding `children`.
    fn float_view(id: &str, style: Value, children: Vec<Value>) -> Value {
        node("view", json!({ "id": id, "style": style }), children)
    }

    /// A text named `id` with `style`.
    fn named_text(id: &str, style: Value, content: &str) -> Value {
        let mut style = style;
        style["fontSize"] = json!(10);
        node("text", json!({ "id": id, "style": style }), vec![json!(content)])
    }

    /// Every piece of the node named `id` on a page, with its border box's left and top from
    /// the page's top left corner.
    fn pieces<'a>(page: &'a LaidPage, id: &str) -> Vec<(&'a Node, f32, f32)> {
        fn walk<'a>(
            node: &'a Node,
            (x, y): (f32, f32),
            id: &str,
            found: &mut Vec<(&'a Node, f32, f32)>,
        ) {
            let at = (x + node.frame.left, y + node.frame.top);
            if node.anchor.as_deref() == Some(id) {
                found.push((node, at.0, at.1));
            }
            for child in &node.children {
                walk(child, at, id, found);
            }
        }

        let mut found = Vec::new();
        walk(&page.node, (0.0, 0.0), id, &mut found);
        found
    }

    fn sentence_text(count: usize) -> String {
        (0..count)
            .map(|index| format!("Sentence {index} of a paragraph that wraps the float beside it."))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The lines of every piece of text `id`, page by page, as glyph ranges and left edges.
    fn text_pieces(pages: &[LaidPage], id: &str) -> Vec<Vec<(std::ops::Range<usize>, f32)>> {
        pages
            .iter()
            .map(|page| {
                pieces(page, id)
                    .iter()
                    .flat_map(|(text, _, _)| {
                        text.lines.iter().map(|line| (line.glyphs.clone(), line.x))
                    })
                    .collect()
            })
            .collect()
    }

    /// The lines of all pieces together hold every glyph of the text once, in order.
    fn assert_whole_text(pages: &[LaidPage], id: &str) {
        let lines: Vec<_> = text_pieces(pages, id).into_iter().flatten().collect();
        let glyphs = pages
            .iter()
            .flat_map(|page| pieces(page, id))
            .next()
            .and_then(|(text, _, _)| text.text.as_ref().map(|block| block.shaped().glyphs.len()))
            .expect("a text");

        assert_eq!(lines.first().map(|line| line.0.start), Some(0));
        assert_eq!(lines.last().map(|line| line.0.end), Some(glyphs));
        for pair in lines.windows(2) {
            assert_eq!(pair[0].0.end, pair[1].0.start, "{lines:?}");
        }
    }

    #[test]
    fn a_float_moves_to_the_next_page_with_its_anchor_line() {
        // The float starts 78 points above the cut and is 100 tall.
        let laid = float_pages(vec![
            filler(650.0),
            float_view("float", json!({ "float": "left", "width": 100, "height": 100 }), vec![]),
            named_text("text", json!({}), &sentence_text(4)),
        ]);

        assert_eq!(laid.len(), 2);
        assert!(pieces(&laid[0], "float").is_empty() && pieces(&laid[0], "text").is_empty());
        let float = pieces(&laid[1], "float");
        let text = pieces(&laid[1], "text");
        assert_eq!(float.len(), 1);
        assert_eq!(float[0].0.frame.height, 100.0);
        // The line it is anchored to starts beside it, at its top, on the next page.
        let (paragraph, _, top) = text[0];
        assert!((top - float[0].2).abs() < 0.01, "{top} {}", float[0].2);
        assert!((paragraph.lines[0].x - 100.0).abs() < 0.01, "{:?}", paragraph.lines[0].x);
        assert_whole_text(&laid, "text");
    }

    #[test]
    fn a_float_is_never_split() {
        // A float holding text, taller than the room left on the page but not than a page.
        let inside = named_text("inside", json!({}), &sentence_text(12));
        let laid = float_pages(vec![
            filler(600.0),
            named_text("before", json!({}), "Before the float."),
            float_view("float", json!({ "float": "right", "width": 200 }), vec![inside]),
            named_text("text", json!({}), &sentence_text(30)),
        ]);

        let floats: Vec<usize> = laid.iter().map(|page| pieces(page, "float").len()).collect();
        assert_eq!(floats[0], 0, "{floats:?}");
        assert_eq!(floats.iter().sum::<usize>(), 1, "{floats:?}");
        assert_eq!(pieces(&laid[0], "before").len(), 1);
        let float = pieces(&laid[1], "float")[0];
        let lines = &pieces(&laid[1], "inside")[0].0.lines;
        assert!(float.0.frame.height > 160.0 && float.0.frame.height < 728.0);
        assert_whole_text(&laid, "inside");
        assert!(!lines.is_empty());
    }

    #[test]
    fn text_cut_at_a_page_is_full_width_on_the_next_page_when_the_float_stayed() {
        // The float ends two points above the cut: the line that crosses the cut is beside it.
        let laid = float_pages(vec![
            filler(400.0),
            float_view("float", json!({ "float": "left", "width": 100, "height": 326 }), vec![]),
            named_text("text", json!({}), &sentence_text(120)),
        ]);
        let pieces_of = text_pieces(&laid, "text");

        assert!(laid.len() >= 2);
        assert_eq!(pieces(&laid[0], "float").len(), 1);
        assert!(laid[1..].iter().all(|page| pieces(page, "float").is_empty()));
        // The part on this page goes round the float, to its last line.
        assert!(pieces_of[0].iter().all(|line| (line.1 - 100.0).abs() < 0.01), "{pieces_of:?}");
        // The part on the next page is full width.
        assert!(!pieces_of[1].is_empty());
        assert!(pieces_of[1].iter().all(|line| line.1.abs() < 0.01), "{pieces_of:?}");
        let rest = pieces(&laid[1], "text")[0].0;
        assert!(rest.lines.iter().any(|line| line.width > 420.0), "{:?}", rest.lines);
        assert_whole_text(&laid, "text");
        // The room on the next page holds no float any more.
        assert!(!pieces(&laid[1], "room")[0].0.holds_float);
    }

    #[test]
    fn orphans_and_widows_hold_beside_a_float() {
        // A float wide enough that a line beside it holds a few words: the lines that move on
        // are fewer once broken again at full width.
        let style = json!({ "orphans": 3, "widows": 3 });
        for count in 20..34 {
            let laid = float_pages(vec![
                filler(400.0),
                float_view(
                    "float",
                    json!({ "float": "left", "width": 380, "height": 326 }),
                    vec![],
                ),
                named_text("text", style.clone(), &sentence_text(count)),
            ]);
            let pieces_of = text_pieces(&laid, "text");
            if laid.len() < 2 {
                continue;
            }

            assert!(pieces_of[0].len() >= 3, "{count}: {pieces_of:?}");
            assert!(pieces_of[1].len() >= 3, "{count}: {pieces_of:?}");
            assert!(pieces_of[1].iter().all(|line| line.1.abs() < 0.01), "{count}: {pieces_of:?}");
            assert_whole_text(&laid, "text");
        }
    }

    fn checked_html_pages(html: &str) -> Vec<Vec<String>> {
        html_pages_with_mode(html, "smart")
    }

    fn html_pages_with_mode(html: &str, mode: &str) -> Vec<Vec<String>> {
        let request = json!({ "version": 1, "html": html, "pagination": mode });
        let compiled = pressjet_html::compile(
            request.as_object().expect("an object"),
            &crate::font_families(),
        )
        .expect("compiled");
        let layout = &compiled.body["layout"];
        let report = crate::layout::check_layout(Some(layout), None, &LIMITS);
        assert_eq!(report["ok"], true, "{report}");
        crate::layout::page_lines(Some(layout), None, &LIMITS).expect("laid out")
    }

    #[test]
    fn nested_inline_boxes_at_intrinsic_width_keep_their_items_on_one_line() {
        fn inspect(node: &Node, count: &mut usize) {
            if node.style.is_row()
                && node.children.len() == 2
                && node.children[0].kind == Kind::Image
            {
                *count += 1;
                let (first, second) = (&node.children[0].frame, &node.children[1].frame);
                assert!(
                    second.left >= first.left + first.width,
                    "inline box wrapped in {:?}: {first:?} {second:?}",
                    node.frame
                );
            }
            for child in &node.children {
                inspect(child, count);
            }
        }
        let render = |html: &str, expected| {
            let request = json!({"version":1,"html":html,"forms":"static"});
            let compiled =
                pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                    .unwrap();
            let doc = build(Some(&compiled.body["layout"]), &LIMITS, None).unwrap();
            let pages =
                paginate(doc.pages.into_iter().next().unwrap(), 1, LIMITS.maximum_pages).unwrap();
            let mut count = 0;
            for page in &pages {
                inspect(&page.node, &mut count);
            }
            assert_eq!(count, expected);
        };
        // Generate combinations of font metrics, box geometry and nesting.
        // The outer intrinsic box is narrower than the page, so it must fit
        // all its immediate content on the same line.
        for family in ["sans-serif", "serif", "monospace"] {
            for size in [9.0, 10.0, 11.0, 12.0, 12.8, 13.0, 14.4, 16.0, 18.0] {
                let mut html = format!(
                    "<!doctype html><style>@page{{size:A4;margin:8mm}}
                     body{{margin:0;font:{size}px {family}}}
                     *{{box-sizing:border-box}}
                     .o,.i,.n{{display:inline-block;border:1px solid #999}}
                     .o{{margin-right:8px}}.i{{margin-left:4px}}input{{margin:0;width:20px}}</style>"
                );
                for n in 0..50 {
                    let word = match n {
                        0 => "No".to_owned(),
                        1 => "Yes".to_owned(),
                        2 => "Standard".to_owned(),
                        _ => format!("Choice{n}{}", "m".repeat(n % 6)),
                    };
                    let padding = [0.0, 0.5, 1.25, 0.7][n % 4];
                    let nesting = if n % 3 == 0 {
                        format!("<span class=n style='padding:{padding}px'>{word}</span>")
                    } else {
                        word
                    };
                    html.push_str(&format!(
                        "<span class=o><input type=radio><span class=i style='padding:{padding}px'>{nesting}</span></span>"
                    ));
                }
                render(&html, 50);
            }
        }
    }

    // A generated table with uneven columns, an empty cell, wrapped content and
    // nested break preferences exercises row fragmentation without external data.
    fn table_with_avoided_rows(spacer: usize) -> String {
        let mut html = format!(
            r#"<!doctype html><style>
            @page {{size:A4;margin:10mm}}
            body {{margin:0;font:12px/20px Arial}}
            table {{width:100%;table-layout:fixed;border-collapse:collapse}}
            td {{border:1px solid;padding:4px;vertical-align:top;overflow-wrap:break-word}}
            tr {{break-inside:avoid}}
            div {{break-before:avoid;break-after:avoid}}
            </style><div style="height:{spacer}px"></div>
            <table><thead><tr><td colspan="6">Grid</td></tr>
            <tr><td colspan="2">Index</td><td>Value</td><td>Gap</td>
            <td colspan="2">Payload</td></tr></thead><tbody>"#
        );
        for n in 1..=3 {
            let payload = "0123456789abcdef".repeat(5);
            html.push_str(&format!(
                r#"<tr><td colspan="2"><div>Row-{n}</div></td>
                <td><div>Value-{n}</div></td><td><div></div></td>
                <td colspan="2"><div>{payload}</div></td></tr>"#
            ));
        }
        html.push_str("</tbody></table><p>End</p>");
        html
    }

    #[test]
    fn avoided_table_row_with_cell_break_preferences_moves_whole() {
        let html = table_with_avoided_rows(790);
        let pages = html_pages_with_mode(&html, "smart");
        assert_eq!(pages.len(), 2, "{pages:?}");
        assert!(!pages[0].iter().any(|line| line.contains("Row-3")), "{pages:?}");
        assert!(pages[1].iter().any(|line| line.contains("Row-3")), "{pages:?}");
        assert!(pages[1].iter().any(|line| line.contains("Value-3")), "{pages:?}");
    }

    #[test]
    fn avoided_rows_keep_their_columns_through_page_break_sweep() {
        for mode in ["smart", "chromium"] {
            for spacer in (0..=950).step_by(10) {
                let html = table_with_avoided_rows(spacer);
                let request = json!({"version":1,"html":html,"pagination":mode});
                let compiled =
                    pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                        .unwrap();
                let layout = &compiled.body["layout"];
                let report = crate::layout::check_layout(Some(layout), None, &LIMITS);
                assert_eq!(report["ok"], true, "{mode}/{spacer}: {report}");
                if mode == "smart" {
                    let doc = build(Some(layout), &LIMITS, None).unwrap();
                    let pages =
                        paginate(doc.pages.into_iter().next().unwrap(), 1, LIMITS.maximum_pages)
                            .unwrap();
                    fn body_rows(node: &Node, seen: &mut std::collections::HashSet<u32>) {
                        if node.role == Some(crate::layout::tree::Role::Row) && !node.is_fixed() {
                            assert!(seen.insert(node.id), "an avoided row fragmented");
                        }
                        for child in &node.children {
                            body_rows(child, seen);
                        }
                    }
                    let mut seen = std::collections::HashSet::new();
                    for page in &pages {
                        body_rows(&page.node, &mut seen);
                    }
                    assert_eq!(seen.len(), 3, "{mode}/{spacer}");
                }
            }
        }
    }

    #[test]
    fn fragmented_table_rows_preserve_every_cell_position() {
        use crate::layout::tree::Role;
        fn rows<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
            if node.role == Some(Role::Row) {
                out.push(node);
            } else {
                for child in &node.children {
                    rows(child, out);
                }
            }
        }
        let content = (0..30).map(|n| format!("<div>Line {n}</div>")).collect::<String>();
        for mode in ["smart", "chromium"] {
            for layout in ["auto", "fixed"] {
                let html = format!(
                    r#"<!doctype html><style>
                    @page {{size: 300pt 200pt; margin:20pt}}
                    body {{margin:0; font:10pt/20pt sans-serif}}
                    table {{table-layout:{layout}; width:100%; border-collapse:collapse}}
                    th,td {{padding:2pt; text-align:left; vertical-align:top}}
                    div {{break-before:avoid;break-after:avoid}}
                    </style><table><thead><tr><th colspan="2">Name</th><th>Value</th><th>End</th></tr></thead>
                    <tbody><tr><td colspan="2"><div>Label</div></td>
                    <td>{content}</td><td><div>Tail</div></td></tr></tbody></table>"#
                );
                let request = json!({"version":1,"html":html,"pagination":mode});
                let compiled =
                    pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                        .unwrap();
                let doc = build(Some(&compiled.body["layout"]), &LIMITS, None).unwrap();
                let pages =
                    paginate(doc.pages.into_iter().next().unwrap(), 1, LIMITS.maximum_pages)
                        .unwrap();
                assert!(pages.len() > 1, "{mode}/{layout}");
                for page in &pages {
                    let mut bands = Vec::new();
                    rows(&page.node, &mut bands);
                    assert_eq!(bands.len(), 2, "{mode}/{layout}");
                    let columns = |row: &Node| {
                        row.children
                            .iter()
                            .map(|cell| (cell.frame.left, cell.frame.width))
                            .collect::<Vec<_>>()
                    };
                    let header = columns(bands[0]);
                    let body = columns(bands[1]);
                    assert_eq!(body.len(), 3, "{mode}/{layout}: {body:?}");
                    for ((left, width), (expected_left, expected_width)) in body.iter().zip(&header)
                    {
                        assert!(
                            (left - expected_left).abs() < 0.75
                                && (width - expected_width).abs() < 0.75,
                            "{mode}/{layout}: {body:?} != {header:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn continued_table_headers_align_until_the_separate_approval_page() {
        use crate::layout::tree::Role;
        fn rows<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
            if node.role == Some(Role::Row) {
                out.push(node);
            } else {
                for child in &node.children {
                    rows(child, out);
                }
            }
        }
        let body: String =
            (1..=65).map(|i| format!("<tr><td>Item{i}</td><td>{i}</td></tr>")).collect();
        for mode in ["fixed", "auto"] {
            let html = format!("<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
                body{{margin:0;font:10pt/16pt sans-serif}}
                table{{table-layout:{mode};width:100%;border-collapse:collapse}}
                th,td{{height:24pt;padding:0;text-align:left}}tr{{break-inside:avoid}}
                section{{break-before:avoid-page;break-inside:avoid}}section div{{height:36pt}}</style>
                <table><thead><tr><th>Product</th><th>Qty</th></tr></thead>
                <tbody>{body}</tbody></table><section><div>Approval</div><div>Signed</div></section>");
            let request = json!({"version":1,"html":html});
            let compiled =
                pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                    .unwrap();
            let doc = build(Some(&compiled.body["layout"]), &LIMITS, None).unwrap();
            let pages =
                paginate(doc.pages.into_iter().next().unwrap(), 1, LIMITS.maximum_pages).unwrap();
            let mut columns = None;
            let mut count = 0;
            for page in &pages[..pages.len() - 1] {
                let mut bands = Vec::new();
                rows(&page.node, &mut bands);
                assert!(bands.len() >= 2 && bands[0].is_fixed());
                count += bands.len() - 1;
                for row in bands {
                    let lefts: Vec<_> = row.children.iter().map(|cell| cell.frame.left).collect();
                    assert_eq!(lefts.len(), 2);
                    assert_eq!(&lefts, columns.get_or_insert_with(|| lefts.clone()), "{mode}");
                }
            }
            assert_eq!(count, 65);
            assert_eq!(deep_texts(pages.last().unwrap()), ["Approval", "Signed"]);
        }
    }

    #[test]
    fn an_avoided_row_does_not_leave_only_its_label_under_a_repeated_header() {
        let html = "<!doctype html><style>@page{size:300pt 207pt;margin:20pt}
            body{margin:0;font:10pt/20pt sans-serif}table{border-collapse:collapse}
            td,th{padding:0}section,table,tr,td,div,label{break-after:avoid;break-inside:avoid}
            label{display:inline-block;font-weight:bold}</style>
            <section><table><thead><tr><th>Summary</th></tr></thead><tbody>
            <tr><td><div>One<br>Two<br>Three<br>Four<br>Five<br>Six</div></td></tr>
            <tr><td><div><label>Details</label><div>Description</div></div></td></tr>
            </tbody></table></section>";
        let pages = checked_html_pages(html);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].join(" "), "Summary One Two Three Four Five Six");
        assert_eq!(pages[1].join(" "), "Summary Details Description");
    }

    #[test]
    fn a_standalone_heading_or_label_starts_with_its_description() {
        for title in [
            "<h3>Title</h3>",
            "<label>Title</label>",
            "<label style='display:inline-block'>Title</label>",
            "<label style='display:block'>Title</label>",
        ] {
            let html = format!(
                "<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
              body,h3{{margin:0;font:10pt/20pt sans-serif}}</style>
              <div style='height:140pt'>Previous</div>{title}<div>Description</div>"
            );
            let pages = checked_html_pages(&html);
            assert_eq!(pages[0], ["Previous"], "{title}: {pages:?}");
            assert_eq!(pages[1], ["Title", "Description"], "{title}");
        }
    }

    #[test]
    fn chromium_keeps_avoidance_when_tracing_through_a_wrapper() {
        let html = include_str!("../../../../bench/fidelity/browser/avoid-section-tail.html")
            .replacen("<section>", "<article style='break-after:avoid'><section>", 1)
            .replacen("</section>", "</section></article>", 1);
        let pages = html_pages_with_mode(&html, "chromium");
        assert_eq!(pages[2][0], "B1");
    }

    #[test]
    fn chromium_prefers_a_later_equally_avoided_break() {
        for (body, expected) in [
            (
                include_str!("../../../../bench/fidelity/browser/avoid-sibling-chain.html"),
                vec!["Intro", "Terms", "B0"],
            ),
            (
                include_str!("../../../../bench/fidelity/browser/avoid-section-tail.html"),
                vec!["Intro", "A0", "B1"],
            ),
            (
                include_str!("../../../../bench/fidelity/browser/avoid-table-chain.html"),
                vec!["Intro", "Terms", "B0"],
            ),
            (
                include_str!("../../../../bench/fidelity/browser/avoid-nested-table.html"),
                vec!["Intro", "A6"],
            ),
        ] {
            let pages = html_pages_with_mode(body, "chromium");
            assert_eq!(pages.iter().map(|page| page[0].as_str()).collect::<Vec<_>>(), expected);
            assert_eq!(pages.iter().map(Vec::len).sum::<usize>(), 16);
        }
    }

    #[test]
    fn chromium_uses_author_breaks_without_implicit_heading_preferences() {
        for title in
            ["<h2>Title</h2>", "<label>Title</label>", "<label style='display:block'>Title</label>"]
        {
            let html = format!(
                "<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
                body,h2{{margin:0;font:10pt/20pt sans-serif}}</style>
                <div style='height:140pt'>Previous</div>{title}<div>Description</div>"
            );
            let pages = html_pages_with_mode(&html, "chromium");
            assert_eq!(pages[0].join(" "), "Previous Title");
            assert_eq!(pages[1], ["Description"]);
            let kept = html.replace("</style>", "h2,label{break-after:avoid}</style>");
            assert_eq!(html_pages_with_mode(&kept, "chromium")[1], ["Title", "Description"]);
            let forced =
                html.replace("<div>Description", "<div style='break-before:page'>Description");
            for mode in ["chromium", "smart"] {
                assert_eq!(html_pages_with_mode(&forced, mode)[1], ["Description"]);
            }
        }
    }

    #[test]
    fn heading_defaults_respect_explicit_breaks_and_inline_prose() {
        for pair in [
            "<h3 style='break-after:auto'>Title</h3><div>Description</div>",
            "<h3>Title</h3><div style='break-before:page'>Description</div>",
            "Inline <label>Title</label><div>Description</div>",
        ] {
            let html = format!(
                "<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
                body,h3{{margin:0;font:10pt/20pt sans-serif}}</style>
                <div style='height:140pt'>Previous</div>{pair}"
            );
            let pages = checked_html_pages(&html);
            assert_eq!(pages.len(), 2);
            assert!(pages[0].join(" ").ends_with("Title"), "{pair}: {pages:?}");
            assert_eq!(pages[1], ["Description"]);
        }
    }

    #[test]
    fn paragraphs_balance_at_page_breaks_and_respect_line_limits() {
        for (lines, room, css, kept) in [
            (3, 1, "", 0),
            (4, 2, "", 0),
            (5, 4, "", 3),
            (6, 2, "", 2),
            (4, 1, "orphans:1;widows:1", 1),
        ] {
            let text = vec!["Line"; lines].join("<br>");
            let height = 160 - room * 20;
            let html = format!(
                "<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
                body,p{{margin:0;font:10pt/20pt sans-serif}}p{{{css}}}
                div{{height:{height}pt}}</style><div>Before</div><p>{text}</p>"
            );
            let pages = checked_html_pages(&html);
            assert_eq!(pages.len(), 2);
            assert_eq!(pages[0].join(" ").matches("Line").count(), kept, "{html}");
            assert_eq!(pages[1].join(" ").matches("Line").count(), lines - kept);
        }
    }

    #[test]
    fn short_paragraphs_move_whole_even_after_a_kept_table() {
        for lines in [3, 4] {
            let text = vec!["Line"; lines].join("<br>");
            let html = format!(
                "<!doctype html><style>@page{{size:300pt 200pt;margin:20pt}}
                body,div{{margin:0;font:10pt/20pt sans-serif}}
                table{{border-collapse:collapse;break-after:avoid}}
                td{{padding:0;height:120pt}}div{{break-inside:avoid;orphans:2;widows:2}}</style>
                <section><table><tr><td>Last</td></tr></table><div>{text}</div></section>"
            );
            let pages = checked_html_pages(&html);
            assert_eq!(pages.len(), 2);
            assert_eq!(pages[0].join(" "), "Last");
            assert_eq!(pages[1].join(" "), vec!["Line"; lines].join(" "));
        }
    }

    #[test]
    fn kept_approval_does_not_split_a_finished_table() {
        let html = "<!doctype html><style>@page{size:300pt 200pt;margin:20pt}
            body{margin:0;font:10pt/16pt sans-serif}table{width:100%;border-collapse:collapse}
            th,td{height:24pt;padding:0}tr{break-inside:avoid}
            section{break-before:avoid;break-inside:avoid}section div{height:36pt}</style>
            <table><thead><tr><th>Item</th><th>Units</th></tr></thead>
            <tbody><tr><td>Alpha</td><td>1</td></tr><tr><td>Beta</td><td>2</td></tr>
            <tr><td>Gamma</td><td>3</td></tr><tr><td>Delta</td><td>4</td></tr></tbody></table>
            <section><div>Approval</div><div>Signed</div></section>";
        let pages = checked_html_pages(html);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].join(" "), "Item | Units Alpha | 1 Beta | 2 Gamma | 3 Delta | 4");
        assert_eq!(pages[1].join(" "), "Approval Signed");
        let browser = html_pages_with_mode(html, "chromium");
        assert_eq!(browser[0].join(" "), "Item | Units Alpha | 1 Beta | 2 Gamma | 3");
        assert_eq!(browser[1].join(" "), "Item | Units Delta | 4 Approval Signed");
        let forced = checked_html_pages(&html.replace("break-before:avoid", "break-before:page"));
        assert_eq!(forced[1].join(" "), "Approval Signed");
        let fits = checked_html_pages(&html.replace("36pt", "18pt"));
        assert_eq!(fits.len(), 1);
    }

    #[test]
    fn kept_approval_takes_context_from_the_preceding_paragraph() {
        let html = "<!doctype html><style>@page{size:300pt 200pt;margin:20pt}
            body,p{margin:0;font:10pt/20pt sans-serif}p{break-after:avoid}
            section{break-inside:avoid}section div{height:32pt}</style>
            <p>One<br>Two<br>Three<br>Four<br>Five<br>Six</p>
            <section><div>Approval</div><div>Signed</div></section>";
        let pages = checked_html_pages(html);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1].join(" "), "Five Six Approval Signed");
        let browser = html_pages_with_mode(html, "chromium");
        assert_eq!(browser, pages);
        assert_eq!(pages[0].join(" "), "One Two Three Four");
    }

    #[test]
    fn oversized_avoid_chains_continue_across_pages() {
        let rows: String = (0..120)
            .map(|i| {
                format!("<section><div><table><tr><td>Row {i}</td></tr></table></div></section>")
            })
            .collect();
        let html = format!(
            "<!doctype html><style>@page {{ size: 300pt 200pt; margin: 20pt }}
             body, section, div, table, tr, td {{
               break-before: avoid; break-inside: avoid; break-after: avoid
             }}
             td {{ padding: 5pt }}</style><body>{rows}</body>"
        );
        let pages = checked_html_pages(&html);
        assert_eq!(pages.len(), 21);
        let lines: Vec<_> = pages.into_iter().flatten().collect();
        assert_eq!(lines, (0..120).map(|i| format!("Row {i}")).collect::<Vec<_>>());
    }

    #[test]
    fn visible_overflow_of_a_percentage_height_body_continues() {
        let rows: String = (0..24).map(|i| format!("<div>Line {i}</div>")).collect();
        for selectors in ["html, body", "body"] {
            let html = format!(
                "<!doctype html><style>@page {{size: 300pt 200pt; margin: 20pt}}
                 body {{margin: 0; font: 10pt/20pt sans-serif}}
                 {selectors} {{height: 100%; overflow: visible}}</style>
                 <section>{rows}</section>"
            );
            let pages = checked_html_pages(&html);
            assert_eq!(pages.len(), 3);
            let lines: Vec<_> = pages.into_iter().flatten().collect();
            assert_eq!(lines, (0..24).map(|i| format!("Line {i}")).collect::<Vec<_>>());
        }
    }

    #[test]
    fn an_oversized_avoided_table_row_keeps_all_its_lines() {
        let rows: String = (0..24).map(|i| format!("<div>Line {i}</div>")).collect();
        let html = format!(
            "<!doctype html><style>@page {{size: 300pt 200pt; margin: 20pt}}
             body {{margin: 0; font: 10pt/20pt sans-serif}}
             table {{border-collapse: collapse}} td {{padding: 0}}
             tr {{break-inside: avoid}}</style>
             <table><tr><td>{rows}</td></tr></table>"
        );
        let pages = checked_html_pages(&html);
        assert_eq!(pages.len(), 3);
        let lines: Vec<_> = pages.into_iter().flatten().collect();
        assert_eq!(lines, (0..24).map(|i| format!("Line {i}")).collect::<Vec<_>>());
    }

    /// The `outside_page` findings of the layout check of `document`.
    fn outside_page(document: &Value) -> Vec<Value> {
        let report = crate::layout::check_layout(Some(document), None, &LIMITS);
        report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|finding| finding["code"] == "outside_page")
            .cloned()
            .collect()
    }

    #[test]
    fn a_float_taller_than_a_page_goes_on_on_the_next() {
        // As in Chromium: kept whole, what passes the page would be lost.
        let document = floats_document(vec![
            named_text("before", json!({}), "Before the float."),
            float_view("float", json!({ "float": "left", "width": 100, "height": 900 }), vec![]),
            named_text("text", json!({}), &sentence_text(4)),
        ]);
        let document_pages = {
            let built = build(Some(&document), &LIMITS, None).expect("a valid layout");
            let source = built.pages.into_iter().next().expect("one page");
            paginate(source, 1, LIMITS.maximum_pages).expect("pagination")
        };
        let floats: Vec<_> = document_pages.iter().flat_map(|page| pieces(page, "float")).collect();
        assert_eq!(floats.len(), 2);
        let height: f32 = floats.iter().map(|piece| piece.0.frame.height).sum();
        assert!((height - 900.0).abs() < 0.01, "{height}");
        assert!(outside_page(&document).is_empty());
    }

    #[test]
    fn a_tall_float_last_in_a_window_paginates_as_the_whole_column() {
        // Short paragraphs for several pages, a float taller than a page's content after each
        // stretch of them: a window may end right after one, with the next paragraph starting
        // beside it, well above where the float ends.
        let mut children = Vec::new();
        for index in 0..240 {
            children.push(named_text(
                &format!("p{index}"),
                json!({}),
                &format!("Paragraph {index}."),
            ));
            if index % 60 == 59 {
                children.push(float_view(
                    &format!("f{index}"),
                    json!({ "float": "right", "width": 120, "height": 700 }),
                    vec![],
                ));
            }
        }
        let room = node("view", json!({ "style": { "display": "block" } }), children);

        assert!(same_with_both_reaches(json!({ "padding": 32 }), vec![room]) > 2);
    }

    #[test]
    fn the_part_that_stays_is_laid_out_as_its_cut_was_planned() {
        // Block sections whose margins collapse through their edges while the room holds a
        // float, then a float that does not fit and moves on: the sections that stay keep the
        // places the cut was planned on.
        let mut children: Vec<Value> = (0..20)
            .map(|index| {
                node(
                    "view",
                    json!({ "id": format!("s{index}"), "style": { "display": "block" } }),
                    vec![named_text(
                        &format!("t{index}"),
                        json!({ "marginTop": 15, "marginBottom": 15 }),
                        &format!("Section {index}."),
                    )],
                )
            })
            .collect();
        children.push(float_view(
            "float",
            json!({ "float": "left", "width": 100, "height": 300 }),
            vec![],
        ));
        children.push(named_text("text", json!({}), &sentence_text(4)));
        let laid = float_pages(children);

        assert_eq!(laid.len(), 2);
        assert!(pieces(&laid[0], "float").is_empty());
        for index in 0..20 {
            let id = format!("s{index}");
            let found = pieces(&laid[0], &id);
            assert_eq!(found.len(), 1, "{id}");
            let (section, _, top) = found[0];
            assert!(
                top + section.frame.height <= 760.0,
                "{id} ends at {}",
                top + section.frame.height
            );
        }
    }

    #[test]
    fn a_text_float_taller_than_a_page_goes_on_with_all_its_lines() {
        // HTML compiles a float holding only text as a text node.
        let document = floats_document(vec![
            named_text("float", json!({ "float": "left", "width": 150 }), &sentence_text(120)),
            named_text("text", json!({}), "Beside the float."),
        ]);
        let laid = {
            let built = build(Some(&document), &LIMITS, None).expect("a valid layout");
            let source = built.pages.into_iter().next().expect("one page");
            paginate(source, 1, LIMITS.maximum_pages).expect("pagination")
        };
        assert!(laid.len() >= 2);
        assert!(laid.iter().filter(|page| !pieces(page, "float").is_empty()).count() >= 2);
        assert_whole_text(&laid, "float");
        assert!(outside_page(&document).is_empty());
    }

    #[test]
    fn a_float_taller_than_the_room_under_a_repeated_header_is_split() {
        // The float fits a page's content, but not the room a repeated header leaves: kept
        // whole, it would pass the foot of every page.
        let header = node("view", json!({ "fixed": true, "style": { "height": 150 } }), vec![]);
        let inside = (0..66)
            .map(|index| named_text(&format!("l{index}"), json!({}), &format!("Line {index}")))
            .collect();
        let room = node(
            "view",
            json!({ "id": "room", "style": { "display": "block" } }),
            vec![
                filler(300.0),
                float_view("float", json!({ "float": "left", "width": 200 }), inside),
                named_text("text", json!({}), &sentence_text(4)),
            ],
        );
        let page = node(
            "page",
            json!({ "size": "LETTER", "style": { "padding": 32 } }),
            vec![header, room],
        );
        let document = node("document", json!({}), vec![page]);
        let laid = {
            let built = build(Some(&document), &LIMITS, None).expect("a valid layout");
            let source = built.pages.into_iter().next().expect("one page");
            paginate(source, 1, LIMITS.maximum_pages).expect("pagination")
        };

        let floats: Vec<usize> = laid.iter().map(|page| pieces(page, "float").len()).collect();
        assert!(floats.iter().sum::<usize>() >= 2, "{floats:?}");
        for index in 0..66 {
            let id = format!("l{index}");
            let found: usize = laid.iter().map(|page| pieces(page, &id).len()).sum();
            assert_eq!(found, 1, "{id}");
        }
        assert!(outside_page(&document).is_empty());
    }

    /// `children` in a columns view named `cols` with `columns`, on [`pages`]' LETTER page: 548
    /// points wide, so two columns 20 points apart are 264 points wide, from 32 and 316.
    fn columns_view(columns: Value, children: Vec<Value>) -> Value {
        node("view", json!({ "id": "cols", "columns": columns }), children)
    }

    /// `count` one-line texts named `prefix0`, `prefix1`, ...
    fn column_lines(prefix: &str, count: usize) -> Vec<Value> {
        (0..count)
            .map(|index| {
                named_text(&format!("{prefix}{index}"), json!({}), &format!("Line {prefix}{index}"))
            })
            .collect()
    }

    /// Where the parts of the node named `id` are: page, column (of two 264 points wide, 20
    /// apart, from 32), top and bottom.
    fn column_spots(laid: &[LaidPage], id: &str) -> Vec<(usize, usize, f32, f32)> {
        laid.iter()
            .enumerate()
            .flat_map(|(index, page)| {
                pieces(page, id).into_iter().map(move |(node, left, top)| {
                    let column = ((left - 32.0) / 284.0).round() as usize;
                    (index, column, top, top + node.frame.height)
                })
            })
            .collect()
    }

    /// The one part of each line, in order.
    fn line_spots(laid: &[LaidPage], prefix: &str, count: usize) -> Vec<(usize, usize, f32, f32)> {
        (0..count)
            .map(|index| {
                let spots = column_spots(laid, &format!("{prefix}{index}"));
                assert_eq!(spots.len(), 1, "{prefix}{index}: {spots:?}");
                spots[0]
            })
            .collect()
    }

    /// The lines read down then across, page after page.
    fn assert_down_then_across(spots: &[(usize, usize, f32, f32)]) {
        for pair in spots.windows(2) {
            let ((page, column, top, _), (next_page, next_column, next_top, _)) =
                (pair[0], pair[1]);
            assert!(
                (page, column) < (next_page, next_column)
                    || ((page, column) == (next_page, next_column) && top < next_top),
                "{spots:?}"
            );
        }
    }

    /// How many lines each column of a page holds.
    fn per_column(spots: &[(usize, usize, f32, f32)], page: usize) -> Vec<usize> {
        let mut counts = vec![0; 2];
        for (_, column, _, _) in spots.iter().filter(|spot| spot.0 == page) {
            counts[*column] += 1;
        }
        counts
    }

    #[test]
    fn columns_fill_the_page_and_continue_on_the_next() {
        let laid =
            pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), column_lines("l", 200))]);
        let spots = line_spots(&laid, "l", 200);
        let line = spots[0].3 - spots[0].2;

        assert!(laid.len() >= 2, "{} pages", laid.len());
        assert_down_then_across(&spots);
        // Each column of the first page is filled to the foot of the page, and no line passes it.
        for column in 0..2 {
            let bottom = spots
                .iter()
                .filter(|spot| spot.0 == 0 && spot.1 == column)
                .map(|spot| spot.3)
                .fold(0.0, f32::max);
            assert!(bottom <= 760.01 && bottom > 760.0 - line, "column {column}: {bottom}");
        }
        assert!(spots.iter().all(|spot| spot.3 <= 760.01), "{spots:?}");
        // The rest starts at the top of the next page, in its first column.
        let next = spots.iter().find(|spot| spot.0 == 1).expect("a line on the second page");
        assert_eq!(next.1, 0, "{next:?}");
        assert!((next.2 - 32.0).abs() < 0.01, "{next:?}");
    }

    #[test]
    fn the_last_page_of_columns_is_balanced() {
        let laid =
            pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), column_lines("l", 150))]);
        let spots = line_spots(&laid, "l", 150);
        let last = laid.len() - 1;

        assert!(last >= 1, "{} pages", laid.len());
        assert_down_then_across(&spots);
        let counts = per_column(&spots, last);
        assert!(counts[0] > 0 && counts[1] > 0, "{counts:?}");
        assert!(counts[0].abs_diff(counts[1]) <= 1, "{counts:?}");
        // The pages before the last are filled, not balanced: both columns reach the foot.
        let line = spots[0].3 - spots[0].2;
        let first = per_column(&spots, 0);
        assert_eq!(first[0], first[1], "{first:?}");
        assert!(first[0] as f32 * line > 728.0 - line, "{first:?}");
    }

    #[test]
    fn columns_starting_low_on_a_page_use_the_room_left() {
        let columns = || columns_view(json!({ "count": 2, "gap": 20 }), column_lines("l", 40));
        let laid = pages(vec![filler(628.0), columns()]);
        let spots = line_spots(&laid, "l", 40);
        let line = spots[0].3 - spots[0].2;
        let room = (100.0 / line).floor() as usize;

        assert_down_then_across(&spots);
        // The columns start under the filler and fill the 100 points left in both columns.
        assert_eq!((spots[0].0, spots[0].1), (0, 0), "{spots:?}");
        assert!((spots[0].2 - 660.0).abs() < 0.01, "{spots:?}");
        assert_eq!(per_column(&spots, 0), vec![room, room], "{spots:?}");
        assert!(spots.iter().all(|spot| spot.3 <= 760.01), "{spots:?}");
        // What is left is balanced on the next page.
        let counts = per_column(&spots, 1);
        assert_eq!(counts[0] + counts[1], 40 - 2 * room, "{counts:?}");
        assert!(counts[0].abs_diff(counts[1]) <= 1, "{counts:?}");

        // Less room than a line: the columns move on whole, as a paragraph would.
        let laid = pages(vec![filler(722.0), columns()]);
        let spots = line_spots(&laid, "l", 40);
        assert_eq!((spots[0].0, spots[0].1), (1, 0), "{spots:?}");
        assert!((spots[0].2 - 32.0).abs() < 0.01, "{spots:?}");
    }

    #[test]
    fn a_spanning_block_splits_the_columns_in_two_rows() {
        let mut children = column_lines("a", 4);
        children.push(node(
            "text",
            json!({ "id": "span", "columnSpan": "all", "style": { "fontSize": 10 } }),
            vec![json!("A heading across the columns")],
        ));
        children.extend(column_lines("b", 4));
        let laid = pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), children)]);
        let before = line_spots(&laid, "a", 4);
        let after = line_spots(&laid, "b", 4);
        let (span, left, top) = pieces(&laid[0], "span")[0];

        assert_eq!(laid.len(), 1);
        // Above the block, the content before it is balanced: two lines in each column.
        assert_eq!(before.iter().map(|spot| spot.1).collect::<Vec<_>>(), [0, 0, 1, 1]);
        assert!((before[0].2 - 32.0).abs() < 0.01 && (before[2].2 - 32.0).abs() < 0.01);
        // The block takes the whole width, under the first row.
        assert!((left - 32.0).abs() < 0.01 && (span.frame.width - 548.0).abs() < 0.01);
        assert!((top - before[1].3).abs() < 0.01, "{top} {before:?}");
        // Under it, the content after it is balanced in a row of its own.
        assert_eq!(after.iter().map(|spot| spot.1).collect::<Vec<_>>(), [0, 0, 1, 1]);
        let bottom = top + span.frame.height;
        assert!((after[0].2 - bottom).abs() < 0.01 && (after[2].2 - bottom).abs() < 0.01);
        // The view named `cols` is still one box holding all three.
        let (cols, _, cols_top) = pieces(&laid[0], "cols")[0];
        assert!((cols_top - 32.0).abs() < 0.01);
        assert!((cols.frame.height - (after[1].3 - 32.0)).abs() < 0.01, "{}", cols.frame.height);
    }

    #[test]
    fn a_footnote_called_in_a_column_goes_to_the_page_once() {
        let called = |id: &str, note: &str| {
            let body = node("text", json!({}), vec![json!(note)]);
            let call =
                node("text", json!({ "footnoteCall": "*", "footnoteBlock": false }), vec![body]);
            node(
                "text",
                json!({ "id": id, "style": { "fontSize": 10 } }),
                vec![json!("Called"), call],
            )
        };
        let mut lines = column_lines("l", 200);
        lines[100] = called("first", "The first note.");
        lines[190] = called("second", "The second note.");
        let area = node(
            "view",
            json!({ "fixed": true, "footnoteArea": true, "style": { "position": "absolute" } }),
            vec![],
        );
        let laid = pages(vec![area, columns_view(json!({ "count": 2, "gap": 20 }), lines)]);

        /// The pages that show a text holding `text`, once for each time they show it.
        fn shown(laid: &[LaidPage], text: &str) -> Vec<usize> {
            fn walk(node: &Node, text: &str, page: usize, found: &mut Vec<usize>) {
                if let Some(block) = node.text.as_ref().filter(|_| !node.lines.is_empty())
                    && block.spans().iter().any(|span| span.text.contains(text))
                {
                    found.push(page);
                }
                for child in &node.children {
                    walk(child, text, page, found);
                }
            }
            let mut found = Vec::new();
            for (index, page) in laid.iter().enumerate() {
                walk(&page.node, text, index, &mut found);
            }
            found
        }

        assert!(laid.len() >= 2, "{} pages", laid.len());
        for (id, note) in [("first", "The first note."), ("second", "The second note.")] {
            let call = column_spots(&laid, id);
            assert_eq!(call.len(), 1, "{id}: {call:?}");
            assert_eq!(shown(&laid, note), vec![call[0].0], "{id}: {call:?}");
        }
        // The first call is on the first page and the second on a later one.
        assert_eq!(column_spots(&laid, "first")[0].0, 0);
        assert!(column_spots(&laid, "second")[0].0 > 0);
    }

    #[test]
    fn a_forced_break_in_columns_starts_the_next_column() {
        let broken = |id: &str| {
            node(
                "text",
                json!({ "id": id, "break": true, "style": { "fontSize": 10 } }),
                vec![json!(id)],
            )
        };
        let line = |id: &str| named_text(id, json!({}), id);

        // A break starts the next column, on the same page.
        let laid = pages(vec![columns_view(
            json!({ "count": 2, "gap": 20 }),
            vec![line("a"), line("a2"), broken("b"), line("c")],
        )]);
        assert_eq!(laid.len(), 1);
        assert_eq!(column_spots(&laid, "a2")[0].1, 0);
        assert_eq!(column_spots(&laid, "b")[0].1, 1);
        assert_eq!(column_spots(&laid, "c")[0].1, 1);

        // More breaks than columns: in print, the columns go on in a new row on the next page.
        let laid = pages(vec![columns_view(
            json!({ "count": 2, "gap": 20 }),
            vec![line("a"), broken("b"), broken("c"), broken("d")],
        )]);
        let at = |id: &str| {
            let spots = column_spots(&laid, id);
            assert_eq!(spots.len(), 1, "{id}: {spots:?}");
            (spots[0].0, spots[0].1)
        };
        assert_eq!([at("a"), at("b"), at("c"), at("d")], [(0, 0), (0, 1), (1, 0), (1, 1)]);
        let (_, _, top, _) = column_spots(&laid, "c")[0];
        assert!((top - 32.0).abs() < 0.01, "{top}");
    }

    #[test]
    fn a_columns_view_with_a_set_height_goes_on_with_the_height_left() {
        let view = node(
            "view",
            json!({ "id": "cols", "columns": { "count": 2, "gap": 20, "fill": "auto" },
                    "style": { "height": 300 } }),
            column_lines("l", 40),
        );
        let laid = pages(vec![filler(628.0), view]);
        let heights: Vec<(usize, f32)> = laid
            .iter()
            .enumerate()
            .flat_map(|(index, page)| {
                pieces(page, "cols").into_iter().map(move |(node, _, _)| (index, node.frame.height))
            })
            .collect();
        let spots = line_spots(&laid, "l", 40);

        // A hundred points of it on the first page, and the two hundred left on the next.
        assert_eq!(heights.len(), 2, "{heights:?}");
        assert!((heights[0].1 - 100.0).abs() < 0.01 && heights[0].0 == 0, "{heights:?}");
        assert!((heights[1].1 - 200.0).abs() < 0.01 && heights[1].0 == 1, "{heights:?}");
        assert_down_then_across(&spots);
        // Filled first to last on the next page too: its first column reaches its foot.
        let line = spots[0].3 - spots[0].2;
        assert_eq!(per_column(&spots, 1)[0], (200.0 / line).floor() as usize, "{spots:?}");
    }

    #[test]
    fn a_heading_kept_with_columns_that_move_on_moves_with_them() {
        let heading = node(
            "text",
            json!({ "id": "heading", "keepWithNext": true, "style": { "fontSize": 10 } }),
            vec![json!("Heading")],
        );
        let columns = columns_view(json!({ "count": 2, "gap": 20 }), column_lines("l", 10));
        let laid = pages(vec![filler(715.0), heading, columns]);
        let heading = column_spots(&laid, "heading");
        let first = line_spots(&laid, "l", 10)[0];

        assert_eq!(heading.len(), 1);
        assert_eq!(heading[0].0, 1, "{heading:?}");
        assert_eq!(first.0, 1, "{first:?}");
        assert!((first.2 - heading[0].3).abs() < 0.01, "{first:?} {heading:?}");
    }

    #[test]
    fn no_column_reaches_past_the_columns_it_is_in() {
        // Paragraphs with a bottom margin, balanced on one page and cut across two: the margin
        // after the last one is not part of any column.
        for count in [6, 120] {
            let paragraphs = (0..count)
                .map(|index| {
                    named_text(&format!("p{index}"), json!({ "marginBottom": 6 }), "Paragraph")
                })
                .collect();
            let page = node(
                "page",
                json!({ "size": "LETTER", "style": { "padding": 32 } }),
                vec![columns_view(json!({ "count": 3, "gap": 20 }), paragraphs)],
            );
            let document = node("document", json!({}), vec![page]);
            let report = crate::layout::check_layout(Some(&document), None, &LIMITS);
            let findings = report["diagnostics"].as_array().expect("diagnostics");

            assert!(findings.is_empty(), "{count}: {report}");
        }
    }

    #[test]
    fn what_follows_columns_that_go_on_after_a_break_comes_after_them() {
        let broken = |id: &str| {
            node(
                "text",
                json!({ "id": id, "break": true, "style": { "fontSize": 10 } }),
                vec![json!(id)],
            )
        };
        let mut children = column_lines("a", 2);
        children.extend(["b0", "b1", "b2", "b3", "b4"].map(broken));
        let after = named_text("after", json!({}), "After");
        let wrapped = |view: Value| node("view", json!({ "style": { "padding": 8 } }), vec![view]);

        for (index, layout) in [
            vec![columns_view(json!({ "count": 2, "gap": 20 }), children.clone()), after.clone()],
            vec![wrapped(columns_view(json!({ "count": 2, "gap": 20 }), children.clone())), after],
        ]
        .into_iter()
        .enumerate()
        {
            let laid = pages(layout);
            let last = column_spots(&laid, "b4")[0];
            let after = column_spots(&laid, "after");

            assert_eq!(after.len(), 1, "{index}: {after:?}");
            // On the page of the last column, under it.
            assert_eq!(after[0].0, last.0, "{index}: {after:?} {last:?}");
            assert!(after[0].2 >= last.3 - 0.01, "{index}: {after:?} {last:?}");
            for page in &laid {
                assert!(pieces(page, "after").iter().all(|(_, _, top)| *top <= 760.0));
            }
        }
    }

    #[test]
    fn a_footnote_call_without_footnote_block_is_inline() {
        let body = node("text", json!({}), vec![json!("The note.")]);
        let call = node("text", json!({ "footnoteCall": "*" }), vec![body]);
        let text =
            node("text", json!({ "style": { "fontSize": 10 } }), vec![json!("Called"), call]);
        let area = node(
            "view",
            json!({ "fixed": true, "footnoteArea": true, "style": { "position": "absolute" } }),
            vec![],
        );

        assert_eq!(pages(vec![area, text]).len(), 1);
    }

    /// Each page lays out the content its columns can reach, not all that is left: the nodes
    /// laid out grow with the pages, not with their square.
    #[test]
    fn long_columns_lay_out_only_what_a_page_reaches() {
        let laid_out = |count: usize, columns: usize, wrapped: bool, margin: f32| {
            let before = NODES_LAID_OUT.get();
            let mut lines = column_lines("l", count);
            for line in &mut lines {
                line["properties"]["style"]["marginBottom"] = json!(margin);
            }
            if wrapped {
                lines = vec![node("view", json!({}), lines)];
            }
            let laid = pages(vec![columns_view(json!({ "count": columns, "gap": 20 }), lines)]);
            let spots = line_spots(&laid, "l", count);
            if columns == 2 {
                assert_down_then_across(&spots);
            }
            (laid.len(), NODES_LAID_OUT.get() - before)
        };

        // Straight in the columns, and in one wrapper that holds it all, as a list does; with no
        // margins, and with those of ordinary paragraphs, which a column's foot falls in.
        for (columns, wrapped, margin) in [
            (1, false, 0.0),
            (2, false, 0.0),
            (4, false, 0.0),
            (2, true, 0.0),
            (2, false, 6.0),
            (2, false, 12.0),
            (3, false, 6.0),
            (3, false, 12.0),
            (2, true, 6.0),
        ] {
            let (pages, nodes) = laid_out(500 * columns, columns, wrapped, margin);
            let (twice, more) = laid_out(1000 * columns, columns, wrapped, margin);

            assert!(pages >= 3 && twice >= 2 * pages - 1, "{columns}: {pages} {twice}");
            assert!(
                (more as f32) < 2.5 * nodes as f32,
                "{columns} columns, wrapped {wrapped}, margin {margin}: {nodes} nodes for {pages} pages, {more} for {twice}"
            );
        }

        // Laying out all that is left on each page is what this guards against.
        crate::layout::engine::WHOLE_COLUMNS.set(true);
        let (nodes, more) = (laid_out(1000, 2, false, 0.0).1, laid_out(2000, 2, false, 0.0).1);
        crate::layout::engine::WHOLE_COLUMNS.set(false);
        assert!(more as f32 > 2.5 * nodes as f32, "{nodes} {more}");
    }

    /// Every box in order: its page, node and lines, and its place and size.
    type Placed = ((usize, u32, usize), [f32; 4]);

    fn boxes(laid: &[LaidPage]) -> Vec<Placed> {
        fn walk(node: &Node, page: usize, (x, y): (f32, f32), out: &mut Vec<Placed>) {
            let frame = &node.frame;
            let (x, y) = (x + frame.left, y + frame.top);
            out.push(((page, node.id, node.lines.len()), [x, y, frame.width, frame.height]));
            for child in &node.children {
                walk(child, page, (x, y), out);
            }
        }
        let mut out = Vec::new();
        for (page, laid) in laid.iter().enumerate() {
            walk(&laid.node, page, (0.0, 0.0), &mut out);
        }
        out
    }

    /// Paragraphs of one to several lines, with margins that a cut may fall in.
    fn spaced_paragraphs(count: usize) -> Vec<Value> {
        (0..count)
            .map(|index| {
                node(
                    "text",
                    json!({ "style": { "fontSize": 10, "marginTop": index % 4,
                                       "marginBottom": 3 + index % 5 } }),
                    vec![json!(lorem(index * 7))],
                )
            })
            .collect()
    }

    /// A table with a header, `rows` rows and a footer. Every `tall`th row holds a cell taller
    /// than half a column, which a cut divides; the others are short.
    fn footed_table(rows: usize, tall: usize) -> Value {
        let line = |properties: Value, content: &str| {
            let mut properties = properties;
            properties["style"] = json!({ "flexDirection": "row", "paddingVertical": 2 });
            let cell = |content: &str| {
                node("text", json!({ "style": { "flex": 1, "fontSize": 9 } }), vec![json!(content)])
            };
            node("view", properties, vec![cell(content), cell("b")])
        };
        let mut children = vec![line(json!({ "fixed": true, "keepWithNext": true }), "Head")];
        children.extend((0..rows).map(|index| {
            let words = if index % tall == tall - 1 { 90 + index % 40 } else { 2 + index % 9 };
            line(json!({ "wrap": index % 3 != 0 || words > 20 }), &"word ".repeat(words))
        }));
        children.push(line(json!({ "repeatAtFoot": true }), "Foot"));
        node("view", json!({ "style": { "marginTop": 5 } }), children)
    }

    /// A paragraph that calls a footnote.
    fn calling(index: usize) -> Value {
        let body = node("text", json!({}), vec![json!(format!("Note {index}."))]);
        let call = node("text", json!({ "footnoteCall": "*", "footnoteBlock": false }), vec![body]);
        node(
            "text",
            json!({ "style": { "fontSize": 10, "marginBottom": 4 } }),
            vec![json!(lorem(index)), call],
        )
    }

    fn footnote_area() -> Value {
        node(
            "view",
            json!({ "fixed": true, "footnoteArea": true, "style": { "position": "absolute" } }),
            vec![],
        )
    }

    /// The pages of `children` in columns, low on a first page, with a footnote area and content
    /// after them; or why they are refused.
    fn window_pages(children: &[Value], count: usize) -> Result<Vec<LaidPage>, String> {
        let layout = vec![
            footnote_area(),
            filler(300.0),
            columns_view(
                json!({ "count": count, "gap": 16, "rule": "1pt solid red" }),
                children.to_vec(),
            ),
            text("After"),
        ];
        let page = node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), layout);
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");

        paginate(document.pages.into_iter().next().expect("one page"), 1, LIMITS.maximum_pages)
    }

    /// Requires the pages of `children` in one to three columns to be those of laying out all
    /// that is left on each.
    fn assert_windows_change_nothing(name: &str, children: &[Value]) {
        use crate::layout::engine::WHOLE_COLUMNS;

        for count in [1, 2, 3] {
            let lay_out = || {
                window_pages(children, count)
                    .unwrap_or_else(|error| panic!("{name}, {count} columns: {error}"))
            };
            let windowed = boxes(&lay_out());
            WHOLE_COLUMNS.set(true);
            let whole = boxes(&lay_out());
            WHOLE_COLUMNS.set(false);
            let first = windowed.iter().zip(&whole).find(|(one, other)| {
                one.0 != other.0 || one.1.iter().zip(other.1).any(|(a, b)| (a - b).abs() >= 0.01)
            });

            assert!(first.is_none(), "{name}, {count} columns: {first:?}");
            assert_eq!(windowed.len(), whole.len(), "{name}, {count} columns");
        }
    }

    /// Leaving out what the columns of a page cannot reach changes nothing: the pages are those
    /// of laying out all that is left on each, for each thing columns hold.
    #[test]
    fn leaving_out_the_tail_of_columns_changes_no_page() {
        let with = |count: usize, extra: Vec<(usize, Value)>| {
            let mut children = spaced_paragraphs(count);
            for (index, child) in extra.into_iter().rev() {
                children.insert(index, child);
            }
            children
        };
        let kept = |height: f32| {
            node("view", json!({ "wrap": false, "style": { "height": height } }), vec![text("Big")])
        };
        let broken = |value: Value| {
            node(
                "text",
                json!({ "break": value, "style": { "fontSize": 10, "marginTop": 7 } }),
                vec![json!("Broken")],
            )
        };
        let across = || {
            node(
                "text",
                json!({ "columnSpan": "all", "style": { "fontSize": 18, "marginBottom": 4 } }),
                vec![json!("Across")],
            )
        };
        let float = |side: &str, height: usize| {
            node(
                "view",
                json!({ "style": { "float": side, "width": 60, "height": height, "marginRight": 4 } }),
                vec![],
            )
        };
        let wrapper = |children: Vec<Value>| node("view", json!({}), children);
        let mut gap = spaced_paragraphs(160);
        gap[20]["properties"]["style"]["marginBottom"] = json!(2500);

        let cases: Vec<(&str, Vec<Value>)> = vec![
            ("margins", spaced_paragraphs(160)),
            ("a wrapper", vec![wrapper(spaced_paragraphs(120))]),
            ("a margin taller than a page", gap),
            ("a footed table", vec![footed_table(200, 7)]),
            ("a footed table after text", with(40, vec![(25, footed_table(120, 4))])),
            ("a footed table in a wrapper", vec![wrapper(vec![footed_table(150, 5)])]),
            // After a page of content in one column, as in three.
            ("a block taller than a page", with(200, vec![(60, kept(1300.0)), (120, kept(900.0))])),
            (
                "a block taller than a page in a wrapper",
                vec![wrapper(with(200, vec![(90, kept(1300.0))]))],
            ),
            // The calls come in the columns after the block, past what a pass lays out.
            (
                "a footnote after a block taller than the window",
                with(200, vec![(60, kept(3500.0)), (61, calling(61)), (63, calling(63))]),
            ),
            (
                "a block kept together",
                with(
                    150,
                    vec![(
                        60,
                        node(
                            "view",
                            json!({ "keepTogether": true, "style": { "padding": 4 } }),
                            spaced_paragraphs(4),
                        ),
                    )],
                ),
            ),
            ("footnotes", with(140, (0..14).map(|index| (index * 10, calling(index))).collect())),
            (
                "floats",
                with(
                    140,
                    (0..14)
                        .map(|index| {
                            let side = if index % 2 == 0 { "left" } else { "right" };
                            (index * 10, float(side, 30 + index * 9))
                        })
                        .collect(),
                ),
            ),
            ("spanners", with(160, vec![(10, across()), (60, across()), (130, across())])),
            ("breaks", with(160, vec![(50, broken(json!(true))), (55, broken(json!(true)))])),
            (
                "breaks of the page",
                with(160, vec![(50, broken(json!("page"))), (130, broken(json!("page")))]),
            ),
        ];
        for (name, children) in &cases {
            let laid = window_pages(children, 2).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(laid.len() >= 3, "{name}: {} pages", laid.len());
            assert_windows_change_nothing(name, children);
        }

        // And all of them mixed, each time in another order: a fixed sequence of choices, so
        // that every run lays out the same documents. In the 35th, the rows of a table get lower
        // than the window counted them, away from a float, and the window ends at its footer.
        for seed in 0..40_u32 {
            let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(12_345);
            let mut pick = |choices: usize| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as usize % choices
            };
            let mut children = Vec::new();
            for index in 0..90 {
                children.push(match pick(24) {
                    0 => footed_table(5 + pick(60), 2 + pick(8)),
                    1 => kept((100 + pick(1300)) as f32),
                    2 | 3 => calling(index),
                    4 | 5 => float(["left", "right"][pick(2)], 10 + pick(200)),
                    6 => across(),
                    7 => broken(json!(true)),
                    8 => broken(json!("page")),
                    9 => wrapper(spaced_paragraphs(1 + pick(30))),
                    10 => filler(pick(400) as f32),
                    _ => spaced_paragraphs(20).swap_remove(pick(20)),
                });
            }
            assert_windows_change_nothing(&format!("mix {seed}"), &children);
        }
    }

    /// A text named `id` with `break` set to `value`.
    fn breaking(id: &str, value: Value) -> Value {
        node(
            "text",
            json!({ "id": id, "break": value, "style": { "fontSize": 10 } }),
            vec![json!(id)],
        )
    }

    /// The page and column of each of the named lines.
    fn page_and_column(laid: &[LaidPage], ids: &[&str]) -> Vec<(usize, usize)> {
        ids.iter()
            .map(|id| {
                let spots = column_spots(laid, id);
                assert_eq!(spots.len(), 1, "{id}: {spots:?}");
                (spots[0].0, spots[0].1)
            })
            .collect()
    }

    #[test]
    fn a_page_break_in_columns_ends_their_row_and_goes_on_on_the_next_page() {
        let columns = json!({ "count": 2, "gap": 20 });
        let mut children = column_lines("a", 4);
        children.push(breaking("p", json!("page")));
        children.extend(column_lines("b", 3));
        let after = named_text("after", json!({}), "After");
        let laid = pages(vec![columns_view(columns.clone(), children), after.clone()]);

        assert_eq!(laid.len(), 2);
        // Balanced before the break, as at the end of the columns, and after it.
        assert_eq!(
            page_and_column(&laid, &["a0", "a1", "a2", "a3"]),
            [(0, 0), (0, 0), (0, 1), (0, 1)]
        );
        assert_eq!(
            page_and_column(&laid, &["p", "b0", "b1", "b2"]),
            [(1, 0), (1, 0), (1, 1), (1, 1)]
        );
        assert!((column_spots(&laid, "p")[0].2 - 32.0).abs() < 0.01);
        assert_eq!(column_spots(&laid, "after")[0].0, 1);

        // In the first column, with room left in it: the second column stays empty.
        let laid = pages(vec![columns_view(
            columns.clone(),
            vec![named_text("a", json!({}), "a"), breaking("p", json!("page"))],
        )]);
        assert_eq!(page_and_column(&laid, &["a", "p"]), [(0, 0), (1, 0)]);

        // Inside a wrapper, whose edges stay open at the break.
        let inner = vec![
            named_text("a1", json!({}), "a1"),
            breaking("p", json!("page")),
            named_text("b0", json!({}), "b0"),
        ];
        let wrapper = node("view", json!({ "id": "wrapper", "style": { "padding": 6 } }), inner);
        let laid = pages(vec![columns_view(
            columns,
            vec![named_text("a0", json!({}), "a0"), wrapper, named_text("b1", json!({}), "b1")],
        )]);
        assert_eq!(laid.len(), 2);
        let spots = page_and_column(&laid, &["a0", "a1", "p", "b0", "b1"]);
        assert_eq!(spots.iter().map(|spot| spot.0).collect::<Vec<_>>(), [0, 0, 1, 1, 1]);
        assert!((column_spots(&laid, "p")[0].2 - 32.0).abs() < 0.01, "no padding at the break");
        assert_eq!(column_spots(&laid, "wrapper").len(), 2);
    }

    #[test]
    fn a_page_break_in_a_long_column_row_comes_where_the_row_ends() {
        // The row before the break takes two pages; the break starts the third.
        let mut children = column_lines("a", 150);
        children.push(breaking("p", json!("page")));
        let laid = pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), children)]);
        let spots = line_spots(&laid, "a", 150);

        assert_down_then_across(&spots);
        assert_eq!(laid.len(), 3);
        assert_eq!(page_and_column(&laid, &["p"]), [(2, 0)]);
        let last = per_column(&spots, 1);
        assert!(last[0].abs_diff(last[1]) <= 1, "{last:?}");
    }

    #[test]
    fn a_page_break_at_the_start_of_columns_makes_no_empty_page() {
        let columns = || {
            columns_view(
                json!({ "count": 2, "gap": 20 }),
                vec![breaking("p", json!("page")), named_text("a", json!({}), "a")],
            )
        };
        let laid = pages(vec![columns()]);
        assert_eq!(laid.len(), 1);
        assert_eq!(page_and_column(&laid, &["p", "a"]), [(0, 0), (0, 1)]);

        // With content before the columns, the break is the columns' own, as that of the first
        // child of any view.
        let laid = pages(vec![named_text("before", json!({}), "before"), columns()]);
        assert_eq!(laid.len(), 2);
        assert_eq!(page_and_column(&laid, &["p", "a"]), [(1, 0), (1, 1)]);
    }

    #[test]
    fn a_page_break_in_columns_repeats_a_table_header_and_takes_a_side() {
        let cells = |id: &str, extra: Value| {
            let mut properties = json!({ "id": id, "wrap": false, "style": { "flexDirection": "row", "height": 14 } });
            for (key, value) in extra.as_object().expect("properties") {
                properties[key] = value.clone();
            }
            node("view", properties, vec![text(id)])
        };
        let table = node(
            "view",
            json!({ "id": "table" }),
            vec![
                cells("head", json!({ "fixed": true })),
                cells("r0", json!({})),
                cells("r1", json!({ "break": "page" })),
            ],
        );
        let laid = pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), vec![table])]);
        assert_eq!(laid.len(), 2);
        assert_eq!(page_and_column(&laid, &["r0", "r1"]), [(0, 0), (1, 0)]);
        assert_eq!(column_spots(&laid, "head").iter().map(|s| s.0).collect::<Vec<_>>(), [0, 1]);

        // A side: the next right-hand page after page 1 is page 3.
        let mut side = breaking("p", json!("page"));
        side["properties"]["breakSide"] = json!("right");
        let laid = pages(vec![columns_view(
            json!({ "count": 2, "gap": 20 }),
            vec![named_text("a", json!({}), "a"), side],
        )]);
        assert_eq!(laid.len(), 3);
        assert_eq!(page_and_column(&laid, &["a", "p"]), [(0, 0), (2, 0)]);
    }

    #[test]
    fn a_page_break_outside_columns_is_a_break() {
        let layout = |value: Value| {
            let inner = node(
                "view",
                json!({ "style": { "padding": 4 } }),
                vec![text("x"), breaking("q", value.clone())],
            );
            fingerprint(&pages(vec![text("first"), breaking("p", value), inner]))
        };
        assert_eq!(layout(json!("page")), layout(json!(true)));

        let inline = |value: Value| {
            let span = node("text", json!({ "break": value }), vec![json!("b")]);
            node("text", json!({}), vec![json!("a "), span])
        };
        for (block, place) in
            [(breaking("p", json!("column")), ""), (inline(json!("column")), "/children/1")]
        {
            let page = node("page", json!({}), vec![block]);
            let refusal = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
                .err()
                .expect("a refusal");
            let expected = format!(
                "break is true, false or \"page\" at /children/0/children/0{place}/properties/break"
            );
            assert!(refusal.contains(&expected), "{refusal}");
        }
    }

    /// The height that balances columns holds them: no line of the tallest is lost to rounding
    /// and put in one column more than there are.
    #[test]
    fn balanced_columns_never_spill_into_one_more() {
        for size in [7.3, 8.1, 9.0, 9.7, 10.0, 11.3] {
            for margin in [0.0, 3.1, 5.0, 6.7] {
                for count in 2..=4 {
                    let paragraphs = (0..11)
                        .map(|index| {
                            node(
                                "text",
                                json!({ "style": { "fontSize": size, "marginBottom": margin } }),
                                vec![json!(lorem(index * 5))],
                            )
                        })
                        .collect();
                    let laid =
                        pages(vec![columns_view(json!({ "count": count, "gap": 14 }), paragraphs)]);
                    let used = pieces(&laid[0], "cols")[0].0.children.len();

                    assert!(used <= count, "{used} of {count} columns at {size} and {margin}");
                }
            }
        }
    }

    /// How many times each page shows a text that holds `content`.
    fn times_shown(laid: &[LaidPage], content: &str) -> Vec<usize> {
        fn count(node: &Node, content: &str) -> usize {
            let own = node.text.as_ref().is_some_and(|block| {
                !node.lines.is_empty() && block.spans().iter().any(|span| span.text == content)
            });
            usize::from(own)
                + node.children.iter().map(|child| count(child, content)).sum::<usize>()
        }
        laid.iter().map(|page| count(&page.node, content)).collect()
    }

    /// A table's footer is under its last row on every page, and in every column, also where the
    /// cut divides a row: with or without columns.
    #[test]
    fn a_table_footer_stays_under_a_row_the_cut_divides() {
        let plain = pages(vec![footed_table(40, 1)]);
        assert!(plain.len() >= 3, "{} pages", plain.len());
        assert_eq!(times_shown(&plain, "Foot"), vec![1; plain.len()]);

        let columns =
            pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), vec![footed_table(40, 1)])]);
        assert!(columns.len() >= 3, "{} pages", columns.len());
        assert_eq!(times_shown(&columns, "Foot"), times_shown(&columns, "Head"));
        assert_eq!(times_shown(&columns, "Foot")[0], 2);
    }

    /// Columns with a block taller than a page, after a page of content: nothing is past the
    /// right edge of the columns.
    #[test]
    fn what_follows_a_block_taller_than_a_page_stays_in_the_columns() {
        for count in [1, 2, 3] {
            // The block starts low in the last column of the second page, so that it ends past
            // what a pass lays out, and the lines after it are left out.
            let mut children = column_lines("a", 62 * (2 * count - 1) + 25);
            children.push(node(
                "view",
                json!({ "wrap": false, "style": { "height": 1300 } }),
                vec![text("Big")],
            ));
            children.extend(column_lines("b", 250 * count));
            let laid = pages(vec![columns_view(json!({ "count": count, "gap": 20 }), children)]);

            // Every box but the pages themselves, which are the first of each page.
            let placed = boxes(&laid);
            for ((page, id, _), [left, _, width, _]) in
                placed.iter().filter(|(_, [_, _, width, _])| *width < 612.0)
            {
                assert!(
                    left + width <= 580.01,
                    "{count} columns: node {id} on page {page} ends at {}",
                    left + width
                );
            }
        }
    }

    /// Columns split by a spanning block, with more forced breaks than columns in their rows: the
    /// columns that are too many go on on the next page, not past the right edge.
    #[test]
    fn rows_around_a_spanning_block_go_on_on_the_next_page() {
        let wrapped = |view: Value| node("view", json!({ "style": { "padding": 4 } }), vec![view]);
        let view = || {
            columns_view(
                json!({ "count": 2, "gap": 20 }),
                vec![
                    named_text("a0", json!({}), "a0"),
                    breaking("a1", json!(true)),
                    breaking("a2", json!(true)),
                    node("text", json!({ "id": "S", "columnSpan": "all" }), vec![json!("S")]),
                    named_text("b0", json!({}), "b0"),
                    breaking("b1", json!(true)),
                    breaking("b2", json!(true)),
                ],
            )
        };
        for (name, layout) in [("plain", view()), ("wrapped", wrapped(wrapped(view())))] {
            let laid = pages(vec![layout, named_text("after", json!({}), "After")]);
            let spots = page_and_column(&laid, &["a0", "a1", "a2", "S", "b0", "b1", "b2", "after"]);

            assert_eq!(
                spots,
                [(0, 0), (0, 1), (1, 0), (1, 0), (1, 0), (1, 1), (2, 0), (2, 0)],
                "{name}"
            );
        }
    }

    /// Every kind of node whose schema has `break` takes each value the schema gives it, and
    /// goes to the next page with `"page"` in columns.
    #[test]
    fn every_kind_with_a_break_takes_each_of_its_values() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/document.schema.json");
        let schema: Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("the schema"))
                .expect("valid JSON");
        let samples = [
            ("view", json!({}), vec![text("x")]),
            ("text", json!({}), vec![json!("x")]),
            (
                "svg",
                json!({ "src": "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>",
                        "style": { "width": 10, "height": 10 } }),
                vec![],
            ),
            (
                "image",
                json!({ "src": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
                        "style": { "width": 10, "height": 10 } }),
                vec![],
            ),
            ("barcode", json!({ "format": "qr", "value": "x", "style": { "width": 40 } }), vec![]),
            (
                "field",
                json!({ "name": "f", "kind": "text", "label": "F", "style": { "width": 80, "height": 16 } }),
                vec![],
            ),
            ("table", json!({ "columns": [{ "header": "a" }], "rows": [["1"]] }), vec![]),
            (
                "chart",
                json!({ "kind": "bar", "categories": ["a"], "series": [{ "name": "s", "values": [1] }],
                        "style": { "height": 80 } }),
                vec![],
            ),
        ];
        let mut kinds = 0;
        for (kind, definition) in schema["$defs"].as_object().expect("definitions") {
            let values = &definition["properties"]["properties"]["properties"]["break"]["enum"];
            let Some(values) = values.as_array() else { continue };
            kinds += 1;
            let (_, properties, children) = samples
                .iter()
                .find(|(name, _, _)| name == kind)
                .unwrap_or_else(|| panic!("no sample of a {kind}, which has a break"));

            for value in values {
                let mut properties = properties.clone();
                properties["break"] = value.clone();
                let mut sample = node(kind, properties, children.clone());
                if children.is_empty() && matches!(kind.as_str(), "table" | "chart") {
                    sample.as_object_mut().expect("a node").remove("children");
                }
                let columns = columns_view(json!({ "count": 2 }), vec![text("before"), sample]);
                let page = node("page", json!({ "size": "LETTER" }), vec![columns]);
                let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
                    .unwrap_or_else(|error| panic!("{kind} with {value}: {error}"));
                let source = document.pages.into_iter().next().expect("one page");
                let laid = paginate(source, 1, 10).expect("pagination");
                let expected = if value == "page" { 2 } else { 1 };
                assert_eq!(laid.len(), expected, "{kind} with {value}");
            }
        }
        assert_eq!(kinds, samples.len());
    }

    /// The rows a break of the page in columns repeats count as nodes, as do the parts it makes
    /// of the views around it: a document whose copies pass the limit is refused, not laid out.
    #[test]
    fn the_copies_a_page_break_in_columns_makes_count_as_nodes() {
        let limits = |maximum_nodes: usize| Limits { maximum_nodes, ..LIMITS };
        let refusal = |view: Value, maximum: usize| {
            let page = node("page", json!({}), vec![view]);
            build(Some(&node("document", json!({}), vec![page])), &limits(maximum), None).err()
        };
        let in_columns = |children: Vec<Value>| columns_view(json!({ "count": 2 }), children);
        let table = |repeated: Value, breaks: usize| {
            let rows = (0..breaks).map(|index| breaking(&format!("r{index}"), json!("page")));
            let header = node("view", json!({ "fixed": true }), vec![text("h"); 20]);
            let mut children: Vec<Value> = rows.collect();
            if repeated == "header" {
                children.insert(0, header);
            } else {
                let footer = node("view", json!({ "repeatAtFoot": true }), vec![text("f"); 20]);
                children.push(footer);
            }
            in_columns(vec![node("view", json!({}), children)])
        };

        for repeated in ["header", "footer"] {
            // 63 or so nodes as written; 20 sections repeat the 21 nodes of the row.
            assert_eq!(refusal(table(json!(repeated), 20), 600), None, "{repeated}");
            let refused = refusal(table(json!(repeated), 20), 300).expect("a refusal");
            assert!(refused.contains("node budget exceeded"), "{repeated}: {refused}");
        }

        // Nested views, each divided at every break.
        let mut nested = node(
            "view",
            json!({}),
            (0..20).map(|index| breaking(&format!("r{index}"), json!("page"))).collect(),
        );
        for _ in 0..20 {
            nested = node("view", json!({}), vec![nested]);
        }
        assert_eq!(refusal(in_columns(vec![nested.clone()]), 600), None);
        let refused = refusal(in_columns(vec![nested]), 300).expect("a refusal");
        assert!(refused.contains("node budget exceeded"), "{refused}");
    }

    /// Spanning blocks split columns as a break of the page does, but repeat nothing: the rows
    /// they make are never more than the blocks written.
    #[test]
    fn spanning_blocks_make_no_more_rows_than_there_are_blocks() {
        fn nodes(node: &Node) -> usize {
            1 + node.children.iter().map(nodes).sum::<usize>()
        }
        let mut children =
            vec![node("view", json!({ "fixed": true }), vec![text("h"), text("h"), text("h")])];
        for index in 0..200 {
            let span = if index % 2 == 0 { json!({ "columnSpan": "all" }) } else { json!({}) };
            children.push(node("text", span, vec![json!("x")]));
        }
        let view = columns_view(json!({ "count": 2 }), children);
        let page = node("page", json!({}), vec![view]);
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");

        // As written: the page, the view, the repeated view with 3 texts, and 200 texts.
        assert!(nodes(&document.pages[0].node) <= 206 + 101);
    }

    /// Columns that a page does not cut, and whose content is taller than a page, print the note
    /// of each call they print.
    #[test]
    fn columns_a_page_does_not_cut_keep_their_footnotes() {
        for (name, extra, wrapper) in [
            ("a set height", json!({ "style": { "height": 300 } }), json!({})),
            ("a greatest height", json!({ "style": { "maxHeight": 300 } }), json!({})),
            ("wrap false", json!({ "wrap": false }), json!({})),
            ("a parent kept whole", json!({}), json!({ "wrap": false })),
        ] {
            let mut lines = column_lines("l", 200);
            lines[3] = calling(1);
            let mut view = columns_view(json!({ "count": 2, "gap": 20 }), lines);
            for (key, value) in extra.as_object().expect("properties") {
                view["properties"][key] = value.clone();
            }
            let laid = pages(vec![footnote_area(), node("view", wrapper, vec![view])]);

            assert_eq!(times_shown(&laid, "Note 1.").iter().sum::<usize>(), 1, "{name}");
        }
    }

    /// A margin taller than a page before a call does not refuse the footnote: the same content
    /// without columns is laid out.
    #[test]
    fn a_footnote_after_a_margin_taller_than_a_page_has_its_place() {
        for (name, margin, padding) in [("in a padded view", 2886, 4), ("alone", 2886, 0)] {
            let first = node(
                "view",
                json!({ "style": { "display": "block", "padding": padding } }),
                vec![named_text("a", json!({ "marginBottom": margin }), "a")],
            );
            let children = vec![first, calling(1), footed_table(30, 9)];
            for count in [1, 2, 3] {
                let laid = window_pages(&children, count)
                    .unwrap_or_else(|error| panic!("{name}, {count} columns: {error}"));
                assert_eq!(times_shown(&laid, "Note 1.").iter().sum::<usize>(), 1, "{name}");
            }
        }
    }

    /// An empty box taller than a column is cut across columns as any view, with or without a
    /// text at its top: what follows comes after its end, in the column where it ends.
    #[test]
    fn an_empty_box_taller_than_a_column_goes_on_in_the_next() {
        for (name, inside) in [("empty", vec![]), ("with a text", vec![text("Top")])] {
            let spacer = node("view", json!({ "style": { "height": 1000 } }), inside);
            let laid = pages(vec![columns_view(
                json!({ "count": 2, "gap": 20, "fill": "auto" }),
                [vec![spacer], column_lines("l", 90)].concat(),
            )]);
            let spots = line_spots(&laid, "l", 90);

            assert_eq!((spots[0].0, spots[0].1), (0, 1), "{name}: {:?}", spots[0]);
            assert!((spots[0].2 - (32.0 + 272.0)).abs() < 0.1, "{name}: {:?}", spots[0]);
            assert_down_then_across(&spots);
        }
    }

    /// Columns with blocks taller than a page, which overflow it, are filled to the foot of the
    /// page: balanced to the taller block, lines would come under the other, past that foot.
    /// What follows them goes on on the next page.
    #[test]
    fn what_is_beside_a_block_taller_than_a_page_stays_on_the_page() {
        let block = |height: f32| {
            node("view", json!({ "wrap": false, "style": { "height": height } }), vec![text("Big")])
        };
        // In a view in block flow, which does not shrink them to the page.
        let columns = || {
            let columns = columns_view(
                json!({ "count": 2, "gap": 20 }),
                [vec![block(1000.0)], column_lines("l", 2), vec![block(1030.0)]].concat(),
            );
            node("view", json!({ "style": { "display": "block" } }), vec![columns])
        };
        let laid = pages(vec![columns()]);
        let spots = line_spots(&laid, "l", 2);

        assert!(spots.iter().all(|spot| (spot.0, spot.1) == (0, 1) && spot.3 < 60.0), "{spots:?}");

        let laid = pages(vec![columns(), named_text("after", json!({}), "After")]);
        assert_eq!(column_spots(&laid, "after").iter().map(|spot| spot.0).collect::<Vec<_>>(), [1]);
    }

    /// A column holds a table's header and footer only with a row of the table: when all the rows
    /// end in a column, its repeated rows do not make one more, wherever the cut falls.
    #[test]
    fn no_column_holds_only_the_repeated_rows_of_a_table() {
        fn check(node: &Node, place: &str) {
            let rows =
                |fixed: bool| node.children.iter().filter(move |row| row.is_fixed() == fixed);
            if node.children.iter().any(|row| row.repeat_at_foot) {
                assert!(
                    rows(false).count() > 0,
                    "{place}: {} repeated rows alone",
                    rows(true).count()
                );
            }
            node.children.iter().for_each(|child| check(child, place));
        }
        // Rows of one to a few lines over a footer of one to a few: balanced, the last row is cut
        // between its lines, and ends in the second column but for its bottom padding.
        let line = |properties: Value, words: usize| {
            let mut properties = properties;
            properties["style"] = json!({ "flexDirection": "row", "paddingVertical": 2 });
            let cell = |content: String| {
                node("text", json!({ "style": { "flex": 1, "fontSize": 9 } }), vec![json!(content)])
            };
            node("view", properties, vec![cell("cell ".repeat(words)), cell("b".into())])
        };
        for words in 1..24 {
            for foot in 1..24 {
                let table = node(
                    "view",
                    json!({}),
                    vec![line(json!({}), words), line(json!({ "repeatAtFoot": true }), foot)],
                );
                let laid = pages(vec![columns_view(json!({ "count": 3, "gap": 14 }), vec![table])]);
                for page in &laid {
                    check(&page.node, &format!("{words} words over {foot}"));
                }
            }
        }
    }

    /// A view named `id` out of the flow, with more `style`.
    fn absolute(style: Value, children: Vec<Value>) -> Value {
        let mut style = style;
        style["position"] = json!("absolute");
        node("view", json!({ "style": style }), children)
    }

    /// The document a fuzzer found, shrunk: every column took an empty strip of the absolute box
    /// and left its rest as far down as before, without end.
    #[test]
    fn a_forced_break_in_an_absolute_box_does_not_fill_columns_without_end() {
        let empty = node("text", json!({ "style": { "marginTop": 9 } }), vec![]);
        let broken = node("view", json!({ "break": true }), vec![empty]);
        let laid = pages(vec![columns_view(
            json!({ "width": 100000 }),
            vec![
                node("view", json!({}), vec![absolute(json!({}), vec![broken])]),
                node("view", json!({ "id": "after", "style": { "paddingBottom": 4 } }), vec![]),
            ],
        )]);

        assert_eq!(laid.len(), 1);
        assert_eq!(column_spots(&laid, "after"), [(0, 0, 32.0, 36.0)]);
    }

    #[test]
    fn a_forced_break_in_an_absolute_box_in_columns_breaks_as_outside_them() {
        let content = |style: Value, direct: bool| {
            let held =
                absolute(style, vec![named_text("a", json!({}), "a"), breaking("b", json!(true))]);
            let held = if direct { held } else { node("view", json!({}), vec![held]) };
            vec![held, named_text("c", json!({}), "c")]
        };
        for (style, top) in [(json!({}), 0.0), (json!({ "top": 60 }), 60.0)] {
            for direct in [true, false] {
                let name = format!("{style}, direct {direct}");
                // Outside: `b` starts the next page, where its box has the place it had, and what
                // follows the box goes there as well.
                let outside = pages(vec![node("view", json!({}), content(style.clone(), direct))]);
                let spots = ["a", "b", "c"].map(|id| {
                    let spots = column_spots(&outside, id);
                    (spots[0].0, spots[0].2)
                });
                assert_eq!(spots, [(0, 32.0 + top), (1, 32.0 + top), (1, 32.0)], "{name}");

                // In columns, the next column is what the next page is there.
                for properties in [json!({}), json!({ "height": 40 })] {
                    let columns = node(
                        "view",
                        json!({ "columns": { "count": 2, "gap": 20 }, "style": properties }),
                        content(style.clone(), direct),
                    );
                    let laid = pages(vec![columns]);
                    let spots = ["a", "b", "c"].map(|id| {
                        let spots = column_spots(&laid, id);
                        assert_eq!(spots.len(), 1, "{name}: {id} {spots:?}");
                        (spots[0].0, spots[0].1, spots[0].2)
                    });
                    assert_eq!(
                        spots,
                        [(0, 0, 32.0 + top), (0, 1, 32.0 + top), (0, 1, 32.0)],
                        "{name}"
                    );
                }
            }
        }
    }

    /// A box its forced break takes to the next column is cut at the foot of this one as well.
    #[test]
    fn an_absolute_box_with_a_break_goes_on_past_the_foot_of_a_column() {
        let mut lines = column_lines("x", 90);
        lines.push(breaking("b", json!(true)));
        let held = node("view", json!({}), vec![absolute(json!({}), lines)]);
        let children = vec![held, named_text("after", json!({}), "after")];
        for count in [1, 2] {
            let columns = json!({ "count": count, "gap": 20 });
            let laid = pages(vec![columns_view(columns, children.clone())]);
            let spots = line_spots(&laid, "x", 90);

            assert!(spots.iter().all(|spot| spot.3 < 760.01), "{count}: {spots:?}");
            assert_down_then_across(&spots);
            let (broken, after) = (column_spots(&laid, "b")[0], column_spots(&laid, "after")[0]);
            assert_eq!((broken.0, broken.1, broken.2), (after.0, after.1, 32.0), "{count}");
            assert!((broken.0, broken.1) > (spots[89].0, spots[89].1), "{count}");
        }
    }

    /// An absolute box makes no column of its own: what it holds is shown once, past the foot of
    /// its column unless the content it was placed over goes on, also when nothing else is in the
    /// columns.
    #[test]
    fn an_absolute_box_in_columns_loses_nothing_it_holds() {
        let wrapped = |child: Value| node("view", json!({}), vec![child]);
        let badge = || absolute(json!({ "bottom": 0 }), vec![named_text("x7", json!({}), "x")]);
        let held = || absolute(json!({}), column_lines("x", 8));
        let low = || absolute(json!({ "top": 60 }), column_lines("x", 8));
        let cases = [
            // Where the content it was placed over goes on, it goes on with it.
            ("direct", vec![held()], 6, 3),
            ("in a wrapper", vec![wrapped(held())], 6, 8),
            ("low", vec![low()], 6, 0),
            ("low in a wrapper", vec![wrapped(low())], 6, 8),
            ("alone", vec![held()], 0, 8),
            ("alone in a wrapper", vec![wrapped(low())], 0, 8),
        ];
        for (name, mut children, lines, first) in cases {
            children.extend(column_lines("d", lines));
            for style in [json!({}), json!({ "height": 40 })] {
                let columns = json!({ "count": 2, "gap": 20 });
                let laid = pages(vec![node(
                    "view",
                    json!({ "columns": columns, "style": style }),
                    children.clone(),
                )]);
                assert_eq!(laid.len(), 1, "{name}");
                let held = line_spots(&laid, "x", 8);
                let in_first = held.iter().take_while(|spot| spot.1 == 0).count();
                assert_eq!(in_first, first, "{name}: {held:?}");
                assert!(held[first..].iter().all(|spot| spot.1 == 1), "{name}: {held:?}");
                line_spots(&laid, "d", lines);
            }
        }

        // One below the cut of a box the columns divide goes on with it, and comes up as far.
        let mut children = column_lines("d", 8);
        children.push(badge());
        let wrapper = node("view", json!({ "id": "wrapper" }), children);
        let columns = json!({ "columns": { "count": 2, "gap": 20 }, "style": { "height": 60 } });
        let laid = pages(vec![node("view", columns, vec![wrapper])]);
        let (badge, last) = (column_spots(&laid, "x7")[0], column_spots(&laid, "d7")[0]);
        assert_eq!((badge.1, last.1), (1, 1));
        assert!((badge.2 - last.2).abs() < 0.01, "{badge:?} {last:?}");
    }

    /// A box with nothing but padding, border or a set height, in columns far lower than it, makes
    /// a bounded number of columns and pages: its edge is divided like content.
    #[test]
    fn a_box_far_taller_than_its_columns_is_cut_into_a_bounded_number() {
        for style in [
            json!({ "height": 14000 }),
            json!({ "paddingBottom": 14000 }),
            json!({ "borderBottomWidth": 14000 }),
        ] {
            let tall = node("view", json!({ "style": style }), vec![]);
            let children = vec![tall, named_text("after", json!({}), "after")];
            let columns = json!({ "columns": { "count": 2 }, "style": { "height": 0.01 } });
            let laid = pages(vec![node("view", columns, children)]);

            assert_eq!(laid.len(), 1, "{style}");
            assert!(laid[0].node.children[0].children.len() <= 10_100, "{style}");
            assert_eq!(column_spots(&laid, "after").len(), 1, "{style}");
        }

        // Across pages the rest of an edge goes on, instead of the whole edge again.
        for style in [json!({ "paddingBottom": 1700 }), json!({ "borderBottomWidth": 1700 })] {
            let tall = node("view", json!({ "id": "tall", "style": style }), vec![]);
            let laid = pages(vec![columns_view(json!({ "count": 1 }), vec![tall])]);
            let height: f32 = column_spots(&laid, "tall").iter().map(|spot| spot.3 - spot.2).sum();

            assert_eq!(laid.len(), 3, "{style}");
            assert!((height - 1700.0).abs() < 0.1, "{style}: {height}");
        }
    }

    /// The pages of `children`, or why there are none.
    fn try_pages(children: Vec<Value>) -> Result<Vec<LaidPage>, String> {
        let page = node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), children);
        let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
            .expect("a valid layout");

        paginate(document.pages.into_iter().next().expect("one page"), 1, LIMITS.maximum_pages)
    }

    /// What a cut leaves of a text with a set height, as HTML makes of a `<div>` with one, may
    /// hold no line: it still takes its height, and the block after it goes on to a column with
    /// room for it.
    #[test]
    fn the_rest_of_a_text_with_a_height_takes_room_in_a_column() {
        for count in [1, 2, 3] {
            for height in [300, 500, 1_000, 2_500] {
                for block in [200, 500, 700] {
                    let sized = named_text("a", json!({ "height": height }), "x");
                    let style = json!({ "height": block });
                    let uncut =
                        node("view", json!({ "id": "u", "wrap": false, "style": style }), vec![]);
                    let columns = columns_view(json!({ "count": count }), vec![sized, uncut]);
                    let laid = pages(vec![filler(600.0), columns]);
                    let found: Vec<f32> = laid
                        .iter()
                        .flat_map(|page| pieces(page, "u").into_iter().map(|(_, _, top)| top))
                        .collect();

                    let name = format!("{count} columns, {height} and {block}");
                    assert_eq!(found.len(), 1, "{name}");
                    assert!(found[0] + block as f32 <= 761.0, "{name}: at {}", found[0]);
                }
            }
        }
    }

    /// Columns that end the flow of a page, for the rules of a flow with columns in it.
    fn short_columns() -> Value {
        columns_view(json!({ "count": 2 }), vec![text("k")])
    }

    /// The pages and the heights at which the text `x` is shown.
    fn spots_of_x(laid: &[LaidPage]) -> Vec<(usize, f32)> {
        let on = |(page, laid)| {
            pieces(laid, "x").into_iter().map(move |(_, _, top)| (page, top)).collect::<Vec<_>>()
        };
        laid.iter().enumerate().flat_map(on).collect()
    }

    /// In a flow with columns, an absolute box below the cut goes on to the page its offset falls
    /// on, instead of coming along to every page as far down as before, until the page budget
    /// refused the document. Without columns it is still refused.
    #[test]
    fn an_absolute_box_below_the_page_goes_on_to_the_page_of_its_offset() {
        let mark = |style: Value| absolute(style, vec![named_text("x", json!({}), "x")]);
        let relative = |before: usize, style: Value, after: usize| {
            let mut children = column_lines("a", before);
            children.push(breaking("b", json!(true)));
            children.extend(column_lines("c", after));
            children.push(mark(style));
            vec![node("view", json!({}), children)]
        };
        let top = |top: f64| json!({ "top": top });
        // A page has 728 points for its content, below 32 of padding.
        for (name, children, at) in [
            ("after a forced break", relative(3, top(800.0), 3), (1, 104.0)),
            ("two pages down", relative(3, top(1_500.0), 3), (2, 76.0)),
            ("with content on three pages", relative(3, top(800.0), 100), (1, 104.0)),
            ("a line that does not fit the foot", relative(3, top(722.0), 3), (1, 32.0)),
            ("by its margin", relative(3, json!({ "marginTop": 800 }), 0), (1, 104.0)),
            (
                "by its margin, after the flow of a block",
                {
                    let mut children = relative(3, json!({ "marginTop": 800 }), 0);
                    children[0]["properties"]["style"] = json!({ "display": "block" });
                    children
                },
                (2, 115.0),
            ),
            (
                "between rows of columns",
                vec![columns_view(
                    json!({ "count": 2 }),
                    vec![
                        mark(json!({ "marginTop": 900 })),
                        node("view", json!({ "break": true }), vec![]),
                        node("view", json!({ "columnSpan": "all" }), vec![]),
                    ],
                )],
                (1, 204.0),
            ),
            ("from the bottom of its box", relative(3, json!({ "bottom": -800 }), 3), (2, 137.0)),
            (
                "below other content",
                {
                    let mut children = vec![filler(100.0)];
                    children.extend(relative(3, top(800.0), 3));
                    children
                },
                (1, 204.0),
            ),
            (
                "on the page itself",
                {
                    let mut children = column_lines("a", 3);
                    children.push(mark(top(800.0)));
                    children.extend(column_lines("c", 100));
                    children
                },
                (1, 72.0),
            ),
            (
                "at the foot of the last page, as before",
                {
                    let mut children = vec![mark(json!({ "bottom": 40 }))];
                    children.extend(column_lines("a", 100));
                    children
                },
                (1, 741.0),
            ),
            (
                "beside columns with a forced break",
                {
                    let mut lines = column_lines("a", 140);
                    lines.push(breaking("b", json!(true)));
                    let columns = columns_view(json!({ "count": 2 }), lines);
                    vec![node("view", json!({}), vec![columns, mark(top(800.0))])]
                },
                (1, 104.0),
            ),
        ] {
            // Without columns, only what looped on every page is refused, as ever.
            let holds_columns = name.contains("columns");
            if !holds_columns && !name.ends_with("as before") {
                let error = try_pages(children.clone()).err();
                let error = error.unwrap_or_else(|| panic!("{name} renders without columns"));
                assert_eq!(error, "PDF page budget exceeded", "{name}");
            }
            let mut children = children;
            if !holds_columns {
                children.push(short_columns());
            }
            let laid = try_pages(children).unwrap_or_else(|error| panic!("{name}: {error}"));
            let found = spots_of_x(&laid);
            assert_eq!(found.len(), 1, "{name}: shown {found:?}");
            assert_eq!(found[0].0, at.0, "{name}: {found:?}");
            assert!((found[0].1 - at.1).abs() < 1.0, "{name}: {found:?}");
        }
    }

    /// The same with a box in the flow that is shifted a page down: no page reaches it, so the
    /// pages end without it, as they do without columns.
    #[test]
    fn a_least_height_with_a_break_and_a_box_shifted_off_the_page_still_renders() {
        for top in [735, 800, 1_500] {
            for least in [800, 1_500] {
                let shifted = json!({ "position": "relative", "top": top });
                let held = vec![
                    text("a"),
                    breaking("b", json!(true)),
                    node(
                        "view",
                        json!({ "style": shifted }),
                        vec![named_text("x", json!({}), "x")],
                    ),
                ];
                let style = json!({ "minHeight": least });
                let view = node("view", json!({ "style": style }), held);
                let name = format!("at least {least}, shifted by {top}");

                try_pages(vec![view.clone()])
                    .unwrap_or_else(|error| panic!("{name}, no columns: {error}"));
                try_pages(vec![view, short_columns()])
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
        }
    }

    /// A box with a `minHeight` taller than a page and a forced break in it, with an absolute box
    /// below: without columns in the flow it renders as ever, the box off the last page; with
    /// them the box goes on to its page, and the pages come to an end.
    #[test]
    fn a_least_height_with_a_break_and_an_absolute_box_below_still_renders() {
        let mark =
            |top: f64| absolute(json!({ "top": top }), vec![named_text("x", json!({}), "x")]);
        for least in [800.0, 1_100.0, 1_500.0, 3_000.0] {
            for top in [735.0, 800.0, 1_000.0, 1_400.0] {
                for first in [false, true] {
                    let mut held = vec![text("a"), breaking("b", json!(true))];
                    held.insert(if first { 0 } else { 2 }, mark(top));
                    let style = json!({ "minHeight": least });
                    let view = node("view", json!({ "style": style }), held);
                    let name = format!("at least {least}, box at {top}, first: {first}");

                    let laid = try_pages(vec![view.clone()])
                        .unwrap_or_else(|error| panic!("{name}, no columns: {error}"));
                    assert_eq!(laid.len(), 3, "{name}, no columns");

                    let laid = try_pages(vec![view, short_columns()])
                        .unwrap_or_else(|error| panic!("{name}: {error}"));
                    let page = (top / 728.0) as usize;
                    let found = spots_of_x(&laid);
                    assert_eq!(found.len(), 1, "{name}: {found:?}");
                    assert_eq!(found[0].0, page, "{name}: {found:?}");
                    let at = top as f32 - page as f32 * 728.0 + 32.0;
                    assert!((found[0].1 - at).abs() < 1.0, "{name}: {found:?}");
                }
            }
        }
    }

    /// Looking for the boxes to raise takes a number of steps in proportion to the children.
    #[test]
    fn raising_absolute_boxes_takes_one_pass_over_their_list() {
        let steps = |count: usize, style: Value, after: bool| {
            let mut marks: Vec<Value> =
                (0..count).map(|_| absolute(style.clone(), vec![])).collect();
            if after {
                marks.extend(column_lines("a", count));
            }
            marks.push(short_columns());
            let before = RAISING_STEPS.get();
            let pages = try_pages(marks).map_or(LIMITS.maximum_pages, |laid| laid.len());
            (RAISING_STEPS.get() - before) / pages
        };

        for style in [
            json!({ "bottom": -5 }),
            json!({ "marginTop": 9_000 }),
            json!({ "top": 9_000 }),
            json!({ "top": 735 }),
        ] {
            for after in [false, true] {
                let (few, many) =
                    (steps(200, style.clone(), after), steps(800, style.clone(), after));
                assert!(many <= few * 5 + 50, "{style}, lines after: {after}: {few}, then {many}");
            }
        }
    }

    /// An absolute box kept whole that does not fit under its offset moves on once, and is then
    /// cut there: it gets nearer by itself, and keeps its offset.
    #[test]
    fn an_absolute_box_kept_whole_is_cut_on_the_page_after() {
        let mut low = absolute(json!({ "top": 700 }), column_lines("x", 10));
        low["properties"]["wrap"] = json!(false);
        for children in [vec![low.clone()], vec![low, short_columns()]] {
            let laid = pages(children);
            let first = laid.iter().position(|page| !pieces(page, "x0").is_empty());

            assert_eq!(first, Some(1));
            assert!((pieces(&laid[1], "x0")[0].2 - 700.0).abs() < 1.0);
        }
    }

    /// One taller than any page stays where its offset puts it, and overflows.
    #[test]
    fn an_absolute_box_taller_than_a_page_keeps_its_offset() {
        let mut tall = absolute(json!({ "top": 720 }), column_lines("x", 70));
        tall["properties"]["wrap"] = json!(false);
        let children = vec![text("a"), breaking("b", json!(true)), tall];
        let view = node("view", json!({}), children);
        for children in [vec![view.clone()], vec![view, short_columns()]] {
            let laid = pages(children);

            assert_eq!(laid.len(), 2);
            assert!((pieces(&laid[1], "x0")[0].2 - 752.0).abs() < 1.0);
        }
    }

    /// Pages that use up nothing of a box come again until the page budget refuses the document:
    /// rendered, it would miss what the box holds or repeat its edge. The same edges are refused
    /// among the parts a spanner divides columns into, which are on the page like any other.
    #[test]
    fn pages_that_use_up_nothing_are_refused() {
        let edge = |style: Value| node("view", json!({ "style": style }), vec![]);
        let wrapped = |children: Vec<Value>| node("view", json!({}), children);
        let spanner =
            |style: Value| node("view", json!({ "columnSpan": "all", "style": style }), vec![]);
        let tall = || edge(json!({ "paddingBottom": 900 }));
        let low = || absolute(json!({ "top": 2000 }), vec![text("Low")]);
        let columns = |children: Vec<Value>| columns_view(json!({ "count": 2 }), children);

        for (name, children) in [
            ("an absolute box below the page", vec![low(), text("x")]),
            ("padding", vec![tall(), text("x")]),
            ("border", vec![edge(json!({ "borderBottomWidth": 900 })), text("x")]),
            ("padding in a wrapper", vec![wrapped(vec![tall(), text("x")])]),
            (
                "a spanner's padding",
                vec![columns(vec![text("x"), spanner(json!({ "paddingBottom": 900 })), text("y")])],
            ),
        ] {
            let error = try_pages(children).err().unwrap_or_else(|| panic!("{name} renders"));
            assert_eq!(error, "PDF page budget exceeded", "{name}");
        }
    }

    /// Pages with little or nothing on them are no reason to refuse a document.
    #[test]
    fn near_empty_pages_that_use_something_up_all_render() {
        let wrapped = |children: Vec<Value>| node("view", json!({}), children);
        let broken = || node("view", json!({ "break": true }), vec![]);
        let mut texts = vec![text("a")];
        texts.extend((0..12).map(|index| breaking(&format!("b{index}"), json!(true))));
        let mut empty = vec![text("a")];
        empty.extend((0..12).map(|_| broken()));
        empty.push(text("z"));

        for (name, children, count) in [
            ("breaks in a row", texts, 13),
            ("empty views that break", empty, 13),
            ("a tall empty box", vec![filler(7_280.0), text("x")], 11),
            ("a tall empty box in a wrapper", vec![wrapped(vec![filler(7_280.0), text("x")])], 11),
        ] {
            assert_eq!(pages(children).len(), count, "{name}");
        }
    }

    /// A text named `id` of `count` one-line paragraphs, 11 points each: 66 fill a page.
    fn lined(id: &str, count: usize, style: Value) -> Value {
        let mut style = style;
        if style.get("flex").is_none() && style.get("width").is_none() {
            style["flex"] = json!(1);
        }
        named_text(id, style, &vec!["w"; count].join("\n"))
    }

    fn row_of(style: Value, cells: Vec<Value>) -> Value {
        let mut style = style;
        style["flexDirection"] = json!("row");
        node("view", json!({ "style": style }), cells)
    }

    /// Requires every line of the named texts once and above the foot of its page, and returns
    /// on which pages each text has some.
    fn pages_of_lines(name: &str, laid: &[LaidPage], texts: &[(&str, usize)]) -> Vec<Vec<usize>> {
        texts
            .iter()
            .map(|(id, count)| {
                let mut shown = 0;
                let mut on = Vec::new();
                for (index, page) in laid.iter().enumerate() {
                    for (node, _, top) in pieces(page, id) {
                        for line in node.lines.iter() {
                            let foot = top + node.frame.padding[TOP] + line.y + 10.0;
                            assert!(foot < 761.0, "{name}: {id} at {foot} on page {index}");
                        }
                        shown += node.lines.len();
                        if !node.lines.is_empty() && on.last() != Some(&index) {
                            on.push(index);
                        }
                    }
                }
                assert_eq!(shown, *count, "{name}: lines of {id} on pages {on:?}");
                on
            })
            .collect()
    }

    /// The text cells of a row go on to their ends, each at its own pace: one whose lines are
    /// all on earlier pages, or that never had any, neither ends the cut of the row before the
    /// cells after it nor counts as content on the page.
    #[test]
    fn every_text_cell_of_a_row_is_cut_to_its_end() {
        let cell = |id: &str, count: usize| lined(id, count, json!({}));
        let plain = |cells: Vec<Value>| row_of(json!({}), cells);
        let view = |children: Vec<Value>| node("view", json!({ "style": { "flex": 1 } }), children);
        let (a, b, long) = (("a", 1), ("b", 1), ("long", 160));
        let abl = || vec![cell("a", 1), cell("b", 1), cell("long", 160)];
        let boxed = json!({ "flex": 1, "padding": 5, "borderWidth": 1, "borderColor": "#ff0000", "backgroundColor": "#eeeeee" });
        let header = node("view", json!({ "fixed": true, "style": { "height": 22 } }), vec![]);
        // What is laid out, the texts in it, and the pages the last of them is on.
        type Case<'a> = (&'a str, Vec<Value>, Vec<(&'a str, usize)>, Vec<usize>);
        let cases: Vec<Case> = vec![
            ("long last", vec![plain(abl())], vec![a, b, long], vec![0, 1, 2]),
            (
                "long in the middle",
                vec![plain(vec![cell("a", 1), cell("long", 160), cell("b", 1)])],
                vec![a, b, long],
                vec![0, 1, 2],
            ),
            (
                "long first",
                vec![plain(vec![cell("long", 160), cell("a", 1), cell("b", 1)])],
                vec![a, b, long],
                vec![0, 1, 2],
            ),
            (
                "after an empty cell",
                vec![plain(vec![node("text", json!({}), vec![]), cell("long", 160)])],
                vec![long],
                vec![0, 1, 2],
            ),
            (
                "between empty cells",
                vec![plain(vec![
                    cell("a", 1),
                    node("text", json!({}), vec![]),
                    cell("long", 160),
                    node("text", json!({}), vec![]),
                ])],
                vec![a, long],
                vec![0, 1, 2],
            ),
            (
                "several that end on different pages",
                vec![plain(vec![
                    cell("c", 100),
                    cell("a", 1),
                    cell("d", 230),
                    cell("b", 1),
                    cell("long", 290),
                ])],
                vec![("c", 100), a, ("d", 230), b, ("long", 290)],
                vec![0, 1, 2, 3, 4],
            ),
            (
                "the same the other way round",
                vec![plain(vec![
                    cell("c", 290),
                    cell("a", 1),
                    cell("d", 230),
                    cell("b", 1),
                    cell("long", 100),
                ])],
                vec![("c", 290), a, ("d", 230), b, ("long", 100)],
                vec![0, 1],
            ),
            (
                "padding, borders and backgrounds",
                vec![plain(vec![
                    lined("a", 1, boxed.clone()),
                    lined("b", 1, boxed.clone()),
                    lined("long", 160, boxed),
                ])],
                vec![a, b, long],
                vec![0, 1, 2],
            ),
            (
                "from its first line, after content on the page",
                vec![filler(500.0), plain(abl())],
                vec![a, b, long],
                vec![0, 1, 2, 3],
            ),
            (
                "under a header that repeats",
                vec![header, plain(abl())],
                vec![a, b, long],
                vec![0, 1, 2],
            ),
            (
                "a row in a wrapper, and text after it",
                vec![node("view", json!({}), vec![plain(abl()), lined("after", 3, json!({}))])],
                vec![a, b, long, ("after", 3)],
                vec![2],
            ),
            (
                "rows in a row",
                vec![plain(vec![
                    row_of(json!({ "flex": 1 }), vec![cell("a", 1), cell("b", 1)]),
                    row_of(
                        json!({ "flex": 1 }),
                        vec![cell("c", 1), cell("d", 1), cell("long", 160)],
                    ),
                ])],
                vec![a, b, ("c", 1), ("d", 1), long],
                vec![0, 1, 2],
            ),
            (
                "a grid",
                vec![node(
                    "view",
                    json!({ "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr", "1fr"] } }),
                    abl(),
                )],
                vec![a, b, long],
                vec![0, 1, 2],
            ),
            (
                "orphans and widows",
                vec![plain(vec![
                    cell("a", 1),
                    cell("b", 1),
                    lined("long", 160, json!({ "orphans": 40, "widows": 40 })),
                ])],
                vec![a, b, long],
                vec![0, 1, 2],
            ),
            (
                // It moves on once, to a page of its own, and only there is the rule relaxed.
                "more orphans than a page holds",
                vec![plain(vec![cell("a", 1), lined("long", 160, json!({ "orphans": 90 }))])],
                vec![a, long],
                vec![1, 2, 3],
            ),
            (
                "views that hold text",
                vec![plain(vec![
                    view(vec![cell("a", 1)]),
                    view(vec![cell("b", 1)]),
                    cell("c", 1),
                    view(vec![cell("long", 160)]),
                ])],
                vec![a, b, ("c", 1), long],
                vec![0, 1, 2],
            ),
        ];
        for (name, children, texts, last) in cases {
            let laid = try_pages(children).unwrap_or_else(|error| panic!("{name}: {error}"));
            let on = pages_of_lines(name, &laid, &texts);
            assert_eq!(on.last(), Some(&last), "{name}");
            assert!(
                on.iter().all(|pages| pages.windows(2).all(|two| two[0] + 1 == two[1])),
                "{name}: {on:?}"
            );
            assert_eq!(laid.len(), on.iter().flatten().max().unwrap() + 1, "{name}");
        }

        for align in ["flex-start", "center", "flex-end", "stretch"] {
            let laid = try_pages(vec![row_of(json!({ "alignItems": align }), abl())])
                .unwrap_or_else(|error| panic!("{align}: {error}"));
            pages_of_lines(align, &laid, &[a, b, long]);
            assert_eq!(laid.len(), 3, "{align}");
        }
    }

    /// A break at the start of a cell falls once, when a cell beside it shows something on its
    /// page, and not again beside the rest of one that is used up.
    #[test]
    fn a_break_in_a_cell_beside_a_used_up_one_falls_once() {
        let cell = |children: Vec<Value>| node("view", json!({ "style": { "flex": 1 } }), children);
        let broken = |count: usize| {
            cell(vec![node(
                "view",
                json!({ "break": true }),
                vec![named_text("long", json!({}), &vec!["w"; count].join("\n"))],
            )])
        };
        let side = || lined("a", 1, json!({}));
        for (name, first, count, last) in [
            ("a text cell", side(), 160, 4),
            ("a view that holds a text", cell(vec![named_text("a", json!({}), "w")]), 160, 4),
            (
                "a row of them",
                row_of(json!({ "flex": 1 }), vec![side(), lined("b", 1, json!({}))]),
                160,
                4,
            ),
            ("less than a page", side(), 20, 2),
        ] {
            let laid = try_pages(vec![row_of(json!({}), vec![first, broken(count)])])
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let on = pages_of_lines(name, &laid, &[("a", 1), ("long", count)]);
            assert_eq!(on, [vec![0], (1..last).collect()], "{name}");
        }

        // An empty view is no content to break after, when it only reaches as far as the row.
        let laid = try_pages(vec![row_of(json!({}), vec![cell(vec![]), broken(160)])])
            .expect("it renders");
        pages_of_lines("an empty view", &laid, &[("long", 160)]);
        assert!(laid.len() <= 4);
    }

    /// A cell whose first line does not fit the room left moves on whole, and the row goes on.
    #[test]
    fn a_text_cell_whose_first_line_does_not_fit_moves_whole() {
        let mut big = named_text("big", json!({ "flex": 1 }), "w\nw");
        big["properties"]["style"]["fontSize"] = json!(40);
        for cells in [
            vec![lined("a", 1, json!({})), big.clone(), lined("long", 160, json!({}))],
            vec![lined("long", 160, json!({})), lined("a", 1, json!({})), big.clone()],
            vec![big.clone(), lined("a", 1, json!({})), lined("long", 160, json!({}))],
        ] {
            let laid =
                try_pages(vec![filler(700.0), row_of(json!({}), cells)]).expect("it renders");
            let texts = [("a", 1), ("big", 2), ("long", 160)];
            let on = pages_of_lines("a big first line", &laid, &texts);
            assert_eq!(on[1], [1], "{on:?}");
            assert_eq!(laid.len(), 4);
        }
    }

    /// In columns a row of text cells is cut as on pages of the height of the columns: every
    /// line, and the boxes of the cells, stretched to the foot.
    #[test]
    fn a_row_of_text_cells_in_columns_is_cut_as_on_pages() {
        let cells = || {
            let style = json!({ "backgroundColor": "#eeeeee", "paddingLeft": 3 });
            vec![
                lined("a", 1, style.clone()),
                lined("b", 1, style.clone()),
                lined("long", 160, style),
            ]
        };
        let laid = pages(vec![columns_view(
            json!({ "count": 2, "gap": 20 }),
            vec![row_of(json!({}), cells()), named_text("after", json!({}), "after")],
        )]);
        let texts = [("a", 1), ("b", 1), ("long", 160), ("after", 1)];
        pages_of_lines("columns", &laid, &texts);
        assert_eq!(laid.len(), 2);

        let outside = pages(vec![row_of(json!({}), cells())]);
        let boxes = |laid: &[LaidPage], id: &str| -> Vec<(f32, f32)> {
            column_spots(laid, id).iter().map(|spot| (spot.2, spot.3)).collect()
        };
        // The first two columns are as high as a page.
        for id in ["a", "b", "long"] {
            let (inside, outside) = (boxes(&laid, id), boxes(&outside, id));
            assert_eq!(inside[..2], outside[..2], "{id}");
        }
    }

    /// A native document of one page with `children`.
    fn one_page(children: Vec<Value>) -> Value {
        let page = node("page", json!({ "size": "LETTER", "style": { "padding": 32 } }), children);

        node("document", json!({}), vec![page])
    }

    fn paginated(document: &Value, nodes: usize, pages: usize) -> Result<Vec<LaidPage>, String> {
        let limits = Limits { maximum_nodes: nodes, ..LIMITS };
        let built = build(Some(document), &limits, None).expect("a valid document");

        paginate(built.pages.into_iter().next().expect("one page"), 1, pages)
    }

    fn count_nodes(node: &Node) -> usize {
        1 + node.children.iter().map(count_nodes).sum::<usize>()
    }

    /// A columns view 1 point high around a box `height` points high inside `wrappers` views.
    fn low_columns(columns: Value, wrappers: usize, height: f32) -> Value {
        let mut content = node("view", json!({ "style": { "height": height } }), vec![]);
        for _ in 0..wrappers {
            let style = json!({ "backgroundColor": "#eeeeee" });
            content = node("view", json!({ "style": style }), vec![content]);
        }

        node("view", json!({ "columns": columns, "style": { "height": 1 } }), vec![content])
    }

    /// A tall box in low columns is cut as far right as a page can reach, and the rest of it
    /// stays whole in one last column, however many such views there are.
    #[test]
    fn columns_past_any_page_are_one() {
        let views = (0..50).map(|_| low_columns(json!({ "count": 2 }), 0, 14_000.0)).collect();
        let laid = paginated(&one_page(views), 10_000, 4).expect("a page");

        for view in &laid[0].node.children {
            let columns = &view.children;
            let last = columns.back().expect("columns");
            let before = columns[columns.len() - 2].frame.left;

            assert!(columns.len() < 60, "{} columns", columns.len());
            assert!((14_400.0..15_100.0).contains(&before), "cut as far as {before}");
            // All the height there was is still there.
            let height: f32 = columns.iter().map(|column| column.frame.height).sum();
            assert!((13_990.0..14_010.0).contains(&height), "{height} points of it");
            assert!(last.frame.height > 13_900.0, "the last holds {}", last.frame.height);
        }
        assert!(count_nodes(&laid[0].node) < 8_000);
    }

    /// The text past the last column is cut line by line as far as a page reaches, and none of
    /// it is lost in the column that holds the rest.
    #[test]
    fn the_last_column_past_any_page_keeps_its_text() {
        let lines = 120;
        let content = named_text("long", json!({}), &vec!["w"; lines].join("\n"));
        let columns = json!({ "count": 1, "gap": 100 });
        let view =
            node("view", json!({ "columns": columns, "style": { "height": 11 } }), vec![content]);
        let laid = paginated(&one_page(vec![view]), 10_000, 4).expect("a page");
        let shown: Vec<usize> =
            pieces(&laid[0], "long").iter().map(|(node, ..)| node.lines.len()).collect();

        assert_eq!(shown.iter().sum::<usize>(), lines);
        assert!(shown.len() > 20, "{} columns", shown.len());
        assert!(shown[..shown.len() - 1].iter().all(|lines| *lines == 1), "{shown:?}");
    }

    /// What the columns copy counts toward the document's nodes, for all its columns views
    /// together: the rows they repeat and the boxes they divide.
    #[test]
    fn copies_in_columns_count_toward_the_nodes() {
        let narrow = json!({ "width": 1, "gap": 0 });
        let refused = |children: Vec<Value>, nodes: usize| {
            let error = paginated(&one_page(children), nodes, 8).err();
            error.map(|error| {
                assert!(error.contains("node budget exceeded"), "{error}");
                error
            })
        };
        // A row of 200 empty cells repeated in each of a thousand columns.
        let cells = (0..200).map(|_| node("view", json!({}), vec![])).collect();
        let header = node("view", json!({ "fixed": true }), cells);
        let row = node("view", json!({ "style": { "height": 14_000 } }), vec![]);
        let table = node("view", json!({}), vec![header, row]);
        let properties = json!({ "columns": narrow, "style": { "height": 1, "width": 1 } });
        let view = node("view", properties, vec![table]);
        assert!(refused(vec![view], 20_000).is_some());

        // About 48 columns of 23 nodes each: two of them fit where three do not.
        let deep = || low_columns(json!({ "count": 2 }), 21, 14_000.0);
        assert!(refused(vec![deep(), deep()], 3_000).is_none());
        assert!(refused(vec![deep(), deep(), deep()], 3_000).is_some());

        // A long text repeated in each column counts by what it draws.
        let long = named_text("long", json!({ "height": 1 }), &"word ".repeat(2_000));
        let header = node("view", json!({ "fixed": true }), vec![long]);
        let row = node("view", json!({ "style": { "height": 2_000 } }), vec![]);
        let table = node("view", json!({}), vec![header, row]);
        let view = node(
            "view",
            json!({ "columns": { "count": 1, "gap": 0 }, "style": { "height": 40, "width": 50 } }),
            vec![table],
        );
        assert!(refused(vec![view], 5_000).is_some());

        // One long text in many styles is cut across columns, and no part of it is a copy.
        let styled = |index: usize| {
            let color = if index.is_multiple_of(2) { "#cc0000" } else { "#00cc00" };
            node("text", json!({ "style": { "color": color } }), vec![json!("word ")])
        };
        let spans = (0..2_000).map(styled).collect();
        let text = node("text", json!({ "style": { "fontSize": 10 } }), spans);
        let view = node("view", json!({ "columns": { "count": 8 } }), vec![text]);
        let written = 2_010;
        assert!(refused(vec![view], written + 60).is_none());
    }

    /// What the pages already finished repeat in their columns stays alive, and counts; what
    /// the columns of a page were tried with does not once it is gone.
    #[test]
    fn copies_of_finished_pages_count_and_tried_ones_do_not() {
        let cells = (0..20).map(|_| node("view", json!({}), vec![])).collect();
        let header = node("view", json!({ "fixed": true }), cells);
        let body = node("view", json!({ "style": { "height": 728 * 4 * 20 } }), vec![]);
        let table = node("view", json!({}), vec![header, body]);
        let view = node("view", json!({ "columns": { "count": 4 } }), vec![table]);
        let document = one_page(vec![view]);

        // 20 pages of 4 columns of 23 nodes, more or less.
        let laid = paginated(&document, 2_500, 40).expect("20 pages");
        assert_eq!(laid.len(), 20);
        let error = paginated(&document, 1_200, 40).err().expect("a refusal");
        assert!(error.contains("node budget exceeded"), "{error}");

        // A long text copies a box per column, and every page tries its columns several times.
        let text = named_text("long", json!({}), &vec!["w"; 60 * 3 * 30].join("\n"));
        let view = node("view", json!({ "columns": { "count": 3 } }), vec![text]);
        let laid = paginated(&one_page(vec![view]), 400, 40).expect("30 pages or so");
        assert!(laid.len() > 20, "{} pages", laid.len());
    }

    /// Random rows of text cells that cross pages, the same on every run: each ends, and shows
    /// every line of its cells once.
    #[test]
    fn random_rows_of_text_cells_end_and_lose_nothing() {
        struct Mix {
            state: u32,
            texts: Vec<(String, usize)>,
        }
        impl Mix {
            fn pick(&mut self, choices: usize) -> usize {
                self.state = self.state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (self.state >> 16) as usize % choices
            }

            /// Some padding, borders and a background, most often none.
            fn edges(&mut self) -> Value {
                let mut style = json!({});
                if self.pick(5) == 0 {
                    style["padding"] = json!([2, 5, 12][self.pick(3)]);
                }
                if self.pick(5) == 0 {
                    style["borderWidth"] = json!(1);
                    style["borderColor"] = json!("#cc0000");
                }
                if self.pick(6) == 0 {
                    style["backgroundColor"] = json!("#eeeeee");
                }
                style
            }

            fn text(&mut self) -> Value {
                let id = format!("text{}", self.texts.len());
                let count = [0, 1, 1, 2, 5, 40, 90, 150, 220][self.pick(9)];
                let mut style = self.edges();
                for rule in ["orphans", "widows"] {
                    if self.pick(10) == 0 {
                        style[rule] = json!([1, 4, 30][self.pick(3)]);
                    }
                }
                let mut text = lined(&id, count, style);
                match self.pick(25) {
                    0 => text["properties"]["break"] = json!(true),
                    1 => text["properties"]["keepTogether"] = json!(true),
                    2 => text["properties"]["keepWithNext"] = json!(true),
                    _ => {}
                }
                self.texts.push((id, count));
                text
            }

            fn cell(&mut self, depth: usize) -> Value {
                match self.pick(if depth == 0 { 7 } else { 11 }) {
                    0..=6 => self.text(),
                    7 => self.row(depth - 1),
                    _ => {
                        let mut style = self.edges();
                        style["flex"] = json!(1);
                        let children = (0..self.pick(4)).map(|_| self.child(depth - 1)).collect();
                        node("view", json!({ "style": style }), children)
                    }
                }
            }

            fn row(&mut self, depth: usize) -> Value {
                let mut style = self.edges();
                style["flex"] = json!(1);
                if self.pick(4) == 0 {
                    style["alignItems"] = json!(["flex-start", "center", "flex-end"][self.pick(3)]);
                }
                let cells = (0..=self.pick(5)).map(|_| self.cell(depth)).collect();
                let mut row = row_of(style, cells);
                if self.pick(20) == 0 {
                    row["properties"]["break"] = json!(true);
                }
                row
            }

            fn child(&mut self, depth: usize) -> Value {
                let mut child = match self.pick(10) {
                    0..=1 => self.text(),
                    2 => node("view", json!({ "style": { "height": 300 } }), vec![]),
                    _ => self.row(depth),
                };
                // Only the cells of a row share its width.
                child["properties"]["style"].as_object_mut().expect("a style").remove("flex");
                child
            }
        }

        for seed in 0..400_u32 {
            let state = seed.wrapping_mul(2_654_435_761).wrapping_add(12_345);
            let mut mix = Mix { state, texts: Vec::new() };
            let children: Vec<Value> = (0..=mix.pick(3)).map(|_| mix.child(2)).collect();
            let properties = json!({ "size": "LETTER", "style": { "padding": 32 } });
            let page = node("page", properties, children);
            let document = node("document", json!({}), vec![page]);
            let built = build(Some(&document), &LIMITS, None)
                .unwrap_or_else(|error| panic!("seed {seed}: {error}\n{document}"));
            let mut source = built.pages.into_iter().next().expect("one page");
            // Wide enough that no cell breaks a line.
            source.width = 8000.0;
            let laid = paginate(source, 1, 100)
                .unwrap_or_else(|error| panic!("seed {seed}: {error}\n{document}"));

            for (id, count) in &mix.texts {
                let shown: usize = laid
                    .iter()
                    .flat_map(|page| pieces(page, id))
                    .map(|(node, ..)| node.lines.len())
                    .sum();
                assert_eq!(shown, *count, "seed {seed}: lines of {id}\n{document}");
            }
        }
    }

    /// Rows with padding above a table's footer are shared between balanced columns as without it:
    /// the columns are no higher than the rows and the footer need, and no page follows.
    #[test]
    fn padded_rows_above_a_footer_balance() {
        for padding in [0.0, 2.0, 4.0, 6.0] {
            let cell = |content: &str| {
                let style = json!({ "flex": 1, "paddingTop": padding, "paddingBottom": padding });
                node("view", json!({ "role": "cell", "style": style }), vec![text(content)])
            };
            let row = |name: String| {
                let properties =
                    json!({ "id": name, "role": "row", "style": { "flexDirection": "row" } });
                node("view", properties, vec![cell("a"), cell("b")])
            };
            for count in 4..24_usize {
                for after in 0..3 {
                    let name = format!("{count} rows with {padding}, {after} lines after");
                    let mut rows: Vec<Value> =
                        (0..count).map(|index| row(format!("r{index}"))).collect();
                    rows.push(node(
                        "view",
                        json!({ "id": "foot", "wrap": false, "repeatAtFoot": true }),
                        vec![row("f".into())],
                    ));
                    let mut content = vec![node("view", json!({ "role": "table" }), rows)];
                    content.extend(column_lines("p", after));
                    let laid = pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), content)]);

                    assert_eq!(laid.len(), 1, "{name}");
                    let height = column_spots(&laid, "r0")[0].3 - 32.0;
                    let foot =
                        column_spots(&laid, "foot").iter().map(|spot| spot.3).fold(0.0, f32::max);
                    let tallest = pieces(&laid[0], "cols")[0].0.frame.height;
                    // The lowest columns: the first holds `first` rows, the second the others.
                    let lines = after as f32 * 11.0;
                    let lowest = (1..=count)
                        .map(|first| {
                            let rest = count - first;
                            let second =
                                if rest == 0 { lines } else { (rest + 1) as f32 * height + lines };
                            ((first + 1) as f32 * height).max(second)
                        })
                        .fold(f32::INFINITY, f32::min);
                    assert!(tallest <= lowest + 1.0, "{name}: {tallest}, not {lowest}");
                    assert!(foot <= 32.0 + tallest + 0.1, "{name}: the footer ends at {foot}");
                }
            }
        }
    }

    /// A cut of a column looks at what the column holds, not at all that is left.
    #[test]
    fn the_cut_of_a_column_looks_only_at_what_it_holds() {
        for wrapped in [false, true] {
            let planned = |count: usize| {
                let mut lines = column_lines("p", count);
                if wrapped {
                    lines = vec![node("view", json!({}), lines)];
                }
                let columns = json!({ "count": 30, "gap": 0 });
                let before = CHILDREN_PLANNED.get();
                let laid = pages(vec![node(
                    "view",
                    json!({ "columns": columns, "style": { "height": 1 } }),
                    lines,
                )]);
                assert_eq!(laid.len(), 1, "{count}, wrapped: {wrapped}");
                CHILDREN_PLANNED.get() - before
            };
            let (few, many) = (planned(1_000), planned(4_000));

            assert!(many < few * 3 / 2, "{few} and {many}, wrapped: {wrapped}");
        }
    }

    /// The last of the columns past a view's own holds all that is left.
    #[test]
    fn the_last_column_past_the_view_holds_the_rest() {
        const COUNT: usize = 20_000;
        // The absolute box may be in any column, so that every cut looks for it.
        let mut content = column_lines("p", COUNT);
        content.push(absolute(json!({}), vec![text("x")]));
        let view = node(
            "view",
            json!({ "id": "cols", "columns": { "count": 2, "gap": 0 }, "style": { "height": 1 } }),
            content,
        );
        let limits = Limits { maximum_nodes: 100_000, ..LIMITS };
        let page = node("page", json!({ "size": "LETTER" }), vec![view]);
        let document = node("document", json!({}), vec![page]);
        let built = build(Some(&document), &limits, None).expect("a valid layout");
        let source = built.pages.into_iter().next().expect("one page");
        let laid = paginate(source, 1, limits.maximum_pages).expect("pagination");
        let columns = &pieces(&laid[0], "cols")[0].0.children;
        let lines =
            |column: &Node| column.children.iter().filter(|line| !line.style.absolute).count();

        assert_eq!(laid.len(), 1);
        assert!((4..=53).contains(&columns.len()), "{} columns", columns.len());
        assert_eq!(columns.iter().map(lines).sum::<usize>(), COUNT);
    }

    /// A cell named `id` with `count` one-line texts named after `prefix`, in two columns.
    fn columns_cell(id: &str, prefix: &str, count: usize) -> Value {
        node(
            "view",
            json!({ "id": id, "columns": { "count": 2, "gap": 10 }, "style": { "flex": 1 } }),
            column_lines(prefix, count),
        )
    }

    /// The cells in a flex row, and in a grid with a track for each.
    fn rows_and_grids(cells: &[Value]) -> [(&'static str, Value); 2] {
        let grid = json!({
            "style": { "display": "grid", "gridTemplateColumns": vec!["1fr"; cells.len()] }
        });
        [
            ("a row", node("view", json!({ "style": { "flexDirection": "row" } }), cells.to_vec())),
            ("a grid", node("view", grid, cells.to_vec())),
        ]
    }

    /// The pages on which the lines named after `prefix` are, each shown once.
    fn pages_with(laid: &[LaidPage], prefix: &str, count: usize, name: &str) -> Vec<usize> {
        let mut on: Vec<usize> = (0..count)
            .map(|index| {
                let spots = column_spots(laid, &format!("{prefix}{index}"));
                assert_eq!(spots.len(), 1, "{name}: {prefix}{index} at {spots:?}");
                assert!(spots[0].3 <= 761.0, "{name}: {prefix}{index} at {spots:?}");
                spots[0].0
            })
            .collect();
        on.dedup();
        on
    }

    /// Where the parts of a cell start across, on each page that has one.
    fn lefts(laid: &[LaidPage], id: &str) -> Vec<f32> {
        laid.iter().flat_map(|page| pieces(page, id)).map(|(_, left, _)| left).collect()
    }

    /// The cells of a row or of a grid's band go on beside columns that a page cuts, each from
    /// where it was cut, and a cell that has ended keeps its place.
    #[test]
    fn cells_beside_columns_do_not_wait_for_them() {
        // A page holds 132 lines in two columns.
        let side =
            || node("view", json!({ "id": "side", "style": { "flex": 1 } }), column_lines("s", 4));
        let one = || columns_cell("one", "p", 300);
        let two = || columns_cell("two", "q", 150);
        for (order, cells) in [
            ("the side last", vec![one(), side()]),
            ("the side first", vec![side(), one()]),
            ("two columns", vec![one(), two()]),
            ("the shorter first", vec![two(), one()]),
            ("the side between", vec![two(), side(), one()]),
            ("the side after both", vec![one(), two(), side()]),
        ] {
            let count = cells.len();
            let has = |id: &str| cells.iter().any(|cell| cell["properties"]["id"] == id);
            for (kind, whole) in rows_and_grids(&cells) {
                let nested =
                    node("view", json!({}), vec![node("view", json!({}), vec![whole.clone()])]);
                let headed = node(
                    "view",
                    json!({}),
                    vec![node("view", json!({ "fixed": true }), vec![text("Head")]), whole.clone()],
                );
                for (held, document) in [("", whole), ("nested", nested), ("headed", headed)] {
                    let name = format!("{order} in {kind} {held}");
                    let laid = pages(vec![document, named_text("after", json!({}), "after")]);

                    assert_eq!(laid.len(), 3, "{name}");
                    assert_eq!(pages_with(&laid, "p", 300, &name), [0, 1, 2], "{name}");
                    assert_eq!(column_spots(&laid, "after")[0].0, 2, "{name}");
                    if has("side") {
                        assert_eq!(pages_with(&laid, "s", 4, &name), [0], "{name}");
                    }
                    if has("two") {
                        assert_eq!(pages_with(&laid, "q", 150, &name), [0, 1], "{name}");
                    }
                    for (index, cell) in cells.iter().enumerate() {
                        let id = cell["properties"]["id"].as_str().expect("an id");
                        let lefts = lefts(&laid, id);
                        assert!(
                            lefts.iter().all(|left| (left - lefts[0]).abs() < 0.1),
                            "{name}: cell {index} of {count} at {lefts:?}"
                        );
                    }
                }
            }
        }
    }

    /// Columns that end in the first of the pages that their row takes stay balanced there.
    #[test]
    fn short_columns_beside_a_long_cell_stay_balanced() {
        for short_first in [true, false] {
            let long = node(
                "view",
                json!({ "id": "long", "style": { "flex": 1 } }),
                column_lines("t", 150),
            );
            let mut cells = vec![columns_cell("one", "p", 20), long];
            if !short_first {
                cells.reverse();
            }
            for (kind, whole) in rows_and_grids(&cells) {
                let name = format!("{kind}, the short first: {short_first}");
                let laid = pages(vec![whole]);
                let top = |id: &str| column_spots(&laid, id)[0].2;

                assert_eq!(laid.len(), 3, "{name}");
                assert_eq!(pages_with(&laid, "p", 20, &name), [0], "{name}");
                assert!(
                    (top("p0") - top("p10")).abs() < 0.1,
                    "{name}: {} {}",
                    top("p0"),
                    top("p10")
                );
                assert_eq!(pages_with(&laid, "t", 150, &name), [0, 1, 2], "{name}");
                let lefts = lefts(&laid, "long");
                assert!(
                    lefts.iter().all(|left| (left - lefts[0]).abs() < 0.1),
                    "{name}: {lefts:?}"
                );
            }
        }
    }

    /// A cell whose columns have ended goes on for what is left of its least height, and no
    /// further, however tall that is.
    #[test]
    fn a_cell_of_ended_columns_uses_up_its_least_height() {
        for (least, count) in [(400, 1), (1_000, 2), (1_600, 3)] {
            for lines in [0, 10] {
                let cell = node(
                    "view",
                    json!({
                        "id": "cell",
                        "columns": { "count": 2 },
                        "style": { "flex": 1, "minHeight": least }
                    }),
                    column_lines("p", lines),
                );
                for (kind, whole) in rows_and_grids(&[cell]) {
                    let name = format!("{kind}, at least {least}, {lines} lines");
                    let laid = try_pages(vec![whole, named_text("after", json!({}), "after")])
                        .unwrap_or_else(|error| panic!("{name}: {error}"));
                    let tall: f32 = laid
                        .iter()
                        .flat_map(|page| pieces(page, "cell"))
                        .map(|(part, _, _)| part.frame.height)
                        .sum();

                    assert_eq!(laid.len(), count, "{name}");
                    assert!((tall - least as f32).abs() < 1.0, "{name}: {tall}");
                    pages_with(&laid, "p", lines, &name);
                }
            }
        }
    }

    /// A cell of columns with nothing in the flow does not hold up its row.
    #[test]
    fn columns_with_nothing_in_the_flow_do_not_move_their_row() {
        let held = [
            ("nothing", vec![]),
            ("an empty box", vec![node("view", json!({}), vec![])]),
            ("an absolute box", vec![absolute(json!({}), vec![text("x")])]),
        ];
        for (first, above) in &held {
            for (second, content) in &held {
                let cell = |content: &[Value]| {
                    let properties = json!({ "columns": { "count": 2 }, "style": { "flex": 1, "minHeight": 40 } });
                    node("view", properties, content.to_vec())
                };
                let long = node("view", json!({ "style": { "flex": 1 } }), column_lines("t", 100));
                for (kind, whole) in rows_and_grids(&[cell(above), cell(content), long]) {
                    let name = format!("{kind} with {first} and {second}");
                    let laid = try_pages(vec![text("above"), whole])
                        .unwrap_or_else(|error| panic!("{name}: {error}"));

                    assert_eq!(pages_with(&laid, "t", 100, &name), [0, 1], "{name}");
                    assert_eq!(laid.len(), 2, "{name}");
                }
            }
        }
    }

    /// Of what is written after columns in a block, only the flow waits for them to end. An
    /// absolute box is where its offset says, and one without an offset is where the flow goes on.
    #[test]
    fn only_the_flow_waits_for_the_columns_above_it() {
        let badge = |id: &str, style: Value| absolute(style, vec![named_text(id, json!({}), id)]);
        for wrapped in [false, true] {
            let mut children = vec![
                columns_cell("one", "p", 300),
                badge("top", json!({ "top": 10, "right": 0 })),
                badge("flowing", json!({})),
                node("view", json!({ "fixed": true }), vec![named_text("foot", json!({}), "foot")]),
                named_text("after", json!({}), "after"),
                badge("late", json!({ "top": 20, "right": 0 })),
            ];
            if wrapped {
                children = vec![node("view", json!({ "style": { "display": "block" } }), children)];
            }
            let laid = pages(children);
            let on = |id: &str| -> Vec<usize> {
                column_spots(&laid, id).into_iter().map(|spot| spot.0).collect()
            };

            assert_eq!(laid.len(), 3, "wrapped: {wrapped}");
            assert_eq!(pages_with(&laid, "p", 300, "blocks"), [0, 1, 2], "wrapped: {wrapped}");
            assert_eq!(on("top"), [0], "wrapped: {wrapped}");
            assert_eq!(on("late"), [0], "wrapped: {wrapped}");
            assert_eq!(on("foot"), [0, 1, 2], "wrapped: {wrapped}");
            assert_eq!(on("after"), [2], "wrapped: {wrapped}");
            if wrapped {
                assert_eq!(on("flowing"), [2]);
            }
        }
    }

    /// Random rows, grids and absolute boxes with columns among them, the same on every run: what
    /// a cell shows on each page does not depend on the others, an absolute box is where its
    /// offset says, and only what follows waits.
    #[test]
    fn random_neighbours_of_columns_do_not_wait_for_them() {
        let mut state = 0_u32;
        let mut pick = |choices: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as usize % choices
        };
        for seed in 0..40 {
            let above = [0, 0, 3, 30][pick(4)];
            let wrappers = pick(3);
            let badge_after = pick(2) == 0;
            let grid = pick(2) == 0;
            let cells: Vec<(usize, usize)> =
                (0..2 + pick(3)).map(|_| (pick(4), [1, 4, 30, 80, 150, 290][pick(6)])).collect();
            // The document with the content of every cell, or with that of one only.
            let document = |only: Option<usize>| {
                let cells: Vec<Value> = cells
                    .iter()
                    .enumerate()
                    .map(|(index, &(columns, count))| {
                        let shown = only.is_none_or(|only| only == index);
                        let lines =
                            column_lines(&format!("c{index}l"), if shown { count } else { 0 });
                        let mut properties = json!({ "style": { "flex": 1 } });
                        if columns > 1 {
                            properties["columns"] = json!({ "count": columns, "gap": 6 });
                        }
                        node("view", properties, lines)
                    })
                    .collect();
                let mut whole = rows_and_grids(&cells)[usize::from(grid)].1.clone();
                let badge = absolute(
                    json!({ "top": 5, "right": 0 }),
                    vec![named_text("badge", json!({}), "badge")],
                );
                let mut held = vec![whole, badge];
                if !badge_after {
                    held.reverse();
                }
                held.push(named_text("after", json!({}), "after"));
                whole = node("view", json!({ "style": { "display": "block" } }), held);
                for _ in 0..wrappers {
                    whole = node("view", json!({}), vec![whole]);
                }
                let mut children = column_lines("h", above);
                children.push(whole);
                pages(children)
            };
            let name = format!("{seed}: {above} above, {wrappers} around, grid {grid}, {cells:?}");
            let together = document(None);
            let on = |laid: &[LaidPage], id: &str| -> Vec<usize> {
                column_spots(laid, id).into_iter().map(|spot| spot.0).collect()
            };
            let mut last = 0;
            for (index, &(_, count)) in cells.iter().enumerate() {
                let alone = document(Some(index));
                for line in 0..count {
                    let id = format!("c{index}l{line}");
                    let found = on(&together, &id);
                    assert_eq!(found.len(), 1, "{name}: {id} on {found:?}");
                    assert_eq!(found, on(&alone, &id), "{name}: {id}");
                    last = last.max(found[0]);
                }
            }
            assert_eq!(on(&together, "badge"), [0], "{name}");
            let after = on(&together, "after");
            assert_eq!(after.len(), 1, "{name}: after on {after:?}");
            assert!(after[0] == last || after[0] == last + 1, "{name}: {after:?}, not {last}");
            assert_eq!(together.len(), after[0] + 1, "{name}");
        }
    }

    /// Random small contents of columns, the same on every run: each comes to an end, and shows
    /// every line it holds that does not repeat once. Only what is on the page itself may be
    /// refused for pages that use up nothing: what a spanner or a break of the page divides the
    /// columns into, or an edge of the columns view taller than a page.
    #[test]
    fn random_contents_of_columns_end_and_lose_nothing() {
        struct Mix {
            state: u32,
            lines: Vec<String>,
        }
        impl Mix {
            fn pick(&mut self, choices: usize) -> usize {
                self.state = self.state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (self.state >> 16) as usize % choices
            }

            fn line(&mut self, shown: bool) -> Value {
                let id = format!("line{}", self.lines.len());
                let text = named_text(&id, json!({}), "W");
                if shown {
                    self.lines.push(id);
                    return text;
                }
                node("text", json!({ "style": { "fontSize": 10 } }), vec![json!("Words")])
            }

            /// Some margins, padding and borders, most often none.
            fn edges(&mut self) -> Value {
                let mut style = json!({});
                for name in [
                    "marginTop",
                    "marginBottom",
                    "paddingTop",
                    "paddingBottom",
                    "borderBottomWidth",
                ] {
                    if self.pick(5) == 0 {
                        style[name] = json!([0.5, 4.0, 9.0, 30.0, 120.0, 900.0][self.pick(6)]);
                    }
                }
                style
            }

            fn children(&mut self, depth: usize, shown: bool) -> Vec<Value> {
                (0..self.pick(5)).map(|_| self.child(depth, shown)).collect()
            }

            fn child(&mut self, depth: usize, shown: bool) -> Value {
                let mut properties = json!({ "style": self.edges() });
                let kind = self.pick(if depth == 0 { 5 } else { 12 });
                match kind {
                    0..=2 => {
                        let mut line = self.line(shown);
                        match self.pick(8) {
                            0 => line["properties"]["break"] = json!(true),
                            1 => line["properties"]["style"]["marginTop"] = json!(9),
                            _ => {}
                        }
                        return line;
                    }
                    3 => return node("text", properties, vec![]),
                    4 => {
                        if self.pick(3) == 0 {
                            properties["style"]["height"] = json!([0, 3, 60, 800][self.pick(4)]);
                        }
                        properties["break"] = json!(self.pick(4) == 0);
                        return node("view", properties, vec![]);
                    }
                    5..=7 => {
                        properties["style"]["position"] = json!("absolute");
                        match self.pick(5) {
                            0 => properties["style"]["top"] = json!([5, 50, 1500][self.pick(3)]),
                            1 => properties["style"]["bottom"] = json!(0),
                            _ => {}
                        }
                    }
                    8 => {
                        properties["fixed"] = json!(true);
                        properties["style"] = json!({});
                        return node("view", properties, vec![self.line(false)]);
                    }
                    9 => properties["columnSpan"] = json!("all"),
                    _ => {}
                }
                match self.pick(6) {
                    0 => properties["break"] = json!(true),
                    1 if kind > 9 => properties["break"] = json!("page"),
                    2 => properties["wrap"] = json!(false),
                    3 => properties["keepTogether"] = json!(true),
                    _ => {}
                }
                node("view", properties, self.children(depth - 1, shown))
            }
        }

        let mut refused = 0;
        for seed in 0..400_u32 {
            let state = seed.wrapping_mul(2_654_435_761).wrapping_add(12_345);
            let mut mix = Mix { state, lines: Vec::new() };
            let columns =
                [json!({ "width": 100000 }), json!({ "count": 2 }), json!({ "count": 3 })]
                    [mix.pick(3)]
                .clone();
            let mut properties = json!({ "columns": columns, "style": mix.edges() });
            if mix.pick(3) == 0 {
                properties["style"]["height"] = json!([0, 4, 40, 300][mix.pick(4)]);
            }
            let mut children = mix.children(3, true);
            children.extend(mix.children(3, true));
            let document = node("view", properties, children);
            let page = node(
                "page",
                json!({ "size": "LETTER", "style": { "padding": 32 } }),
                vec![text("Before"), document.clone(), text("After")],
            );
            let built = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
                .unwrap_or_else(|error| panic!("seed {seed}: {error}\n{document}"));
            let source = built.pages.into_iter().next().expect("one page");
            let laid = match paginate(source, 1, LIMITS.maximum_pages) {
                Ok(laid) => laid,
                Err(error) => {
                    let written = document.to_string();
                    let style = &document["properties"]["style"];
                    let edge = |name: &str| style[name].as_f64().is_some_and(|edge| edge > 728.0);
                    let on_the_page = written.contains(r#""columnSpan":"all""#)
                        || written.contains(r#""break":"page""#)
                        || edge("paddingBottom")
                        || edge("borderBottomWidth");
                    assert_eq!(error, "PDF page budget exceeded", "seed {seed}\n{document}");
                    assert!(on_the_page, "seed {seed} is refused\n{document}");
                    refused += 1;
                    continue;
                }
            };

            for id in &mix.lines {
                let shown: usize = laid
                    .iter()
                    .flat_map(|page| pieces(page, id))
                    .map(|(node, ..)| node.lines.len())
                    .sum();
                assert_eq!(shown, 1, "seed {seed}: {id}\n{document}");
            }
        }
        assert!(refused < 80, "{refused} of 400 refused");
    }

    /// A text of `count` lines of 11 points named `id`, with `properties`.
    fn block_of(id: &str, count: usize, properties: Value) -> Value {
        let mut text = named_text(id, json!({}), &vec!["w"; count].join("\n"));
        for (name, value) in properties.as_object().expect("properties") {
            if name == "style" {
                for (name, value) in value.as_object().expect("a style") {
                    text["properties"]["style"][name] = value.clone();
                }
            } else {
                text["properties"][name] = value.clone();
            }
        }
        text
    }

    /// On which pages the node named `id` has a piece, each with the piece's top and bottom.
    fn page_spots(laid: &[LaidPage], id: &str) -> Vec<(usize, f32, f32)> {
        laid.iter()
            .enumerate()
            .flat_map(|(index, page)| {
                pieces(page, id)
                    .into_iter()
                    .map(move |(node, _, top)| (index, top, top + node.frame.height))
            })
            .collect()
    }

    /// Requires the node named `id` whole, at `top` on page `page`.
    fn assert_whole(name: &str, laid: &[LaidPage], id: &str, page: usize, top: f32) {
        let spots = page_spots(laid, id);
        assert!(
            spots.len() == 1 && spots[0].0 == page && (spots[0].1 - top).abs() < 0.02,
            "{name}: {id} at {spots:?}, not at {top} on page {page}"
        );
    }

    /// The contents of columns with `before` lines, then `blocks`, then two lines.
    fn around(before: usize, blocks: Vec<Value>) -> Vec<Value> {
        let mut children = column_lines("a", before);
        children.extend(blocks);
        children.extend(column_lines("c", 2));
        children
    }

    /// A block that does not fit the low columns a page has left, but fits a column of the next
    /// page, goes on there with all that follows it, from any column, as it does outside
    /// columns and as in Chromium.
    #[test]
    fn a_kept_block_waits_for_the_next_page_in_low_columns() {
        let view = |properties: Value, id: &str| {
            let mut properties = properties;
            properties["id"] = json!(id);
            node("view", properties, (0..8).map(|_| text("w")).collect())
        };
        let blocks = [
            ("a kept text", block_of("b", 8, json!({ "keepTogether": true }))),
            ("a kept view", view(json!({ "keepTogether": true }), "b")),
            ("an uncut text", block_of("b", 8, json!({ "wrap": false }))),
            ("an uncut view", view(json!({ "wrap": false }), "b")),
            (
                "an uncut box",
                node(
                    "view",
                    json!({ "id": "b", "wrap": false, "style": { "height": 88 } }),
                    vec![],
                ),
            ),
        ];

        // 50 points are left on the page: four lines in each column.
        for (name, block) in blocks {
            for (count, before) in [(2, 5), (2, 2), (2, 4), (3, 5), (3, 2), (3, 9), (4, 1)] {
                let name = format!("{name} after {before} lines in {count} columns");
                let columns = json!({ "count": count, "gap": 20 });
                let content = around(before, vec![block.clone()]);
                let laid = pages(vec![filler(678.0), columns_view(columns, content), text("z")]);

                assert_eq!(laid.len(), 2, "{name}");
                for line in 0..before {
                    let top = 710.0 + (line % 4) as f32 * 11.0;
                    assert_whole(&name, &laid, &format!("a{line}"), 0, top);
                }
                assert_whole(&name, &laid, "b", 1, 32.0);
                // The columns there are as high as the block, so what follows is beside it.
                assert_whole(&name, &laid, "c0", 1, 32.0);
                assert_whole(&name, &laid, "c1", 1, 43.0);
            }
        }
    }

    /// Where no column of the next page could hold a block either, it does not wait for it: it
    /// is cut, or overflows, where it is, and the columns beside it are not left empty.
    #[test]
    fn a_block_too_tall_for_any_page_does_not_wait_in_low_columns() {
        for (count, before) in [(2, 5), (2, 2), (3, 2), (3, 5)] {
            let name = format!("after {before} lines in {count} columns");
            let columns = || json!({ "count": count, "gap": 20 });
            let laid = |block: Value| {
                pages(vec![filler(678.0), columns_view(columns(), around(before, vec![block]))])
            };

            // 70 lines are 770 points: the page has 728.
            let kept = laid(block_of("b", 70, json!({ "keepTogether": true })));
            let spots = page_spots(&kept, "b");
            let filled = count - before / 4;
            assert_eq!(
                spots.iter().filter(|spot| spot.0 == 0).count(),
                filled,
                "{name}: {spots:?}"
            );
            assert!(spots.iter().all(|spot| spot.2 <= 760.01), "{name}: {spots:?}");
            // 68 lines were 748: what is left of them after the cut fits a page, and is cut on.
            let kept = laid(block_of("b", 68, json!({ "keepTogether": true })));
            let spots = page_spots(&kept, "b");
            assert_eq!(
                spots.iter().filter(|spot| spot.0 == 0).count(),
                filled,
                "{name}: {spots:?}"
            );

            let uncut = laid(block_of("b", 70, json!({ "wrap": false })));
            assert_whole(&name, &uncut, "b", 0, 710.0 + (before % 4) as f32 * 11.0);
        }
    }

    /// The orphans of a paragraph hold in low columns when the next page has the room for them,
    /// and are relaxed, as before, when no page has it; the widows hold where the orphans let
    /// them.
    #[test]
    fn orphans_wait_for_the_next_page_in_low_columns() {
        let columns = || json!({ "count": 2, "gap": 20 });
        let lines = |before: usize, count: usize, orphans: usize, widows: usize| {
            let style = json!({ "style": { "orphans": orphans, "widows": widows } });
            let content = around(before, vec![block_of("b", count, style)]);
            let laid = pages(vec![filler(678.0), columns_view(columns(), content)]);
            let shown = laid.iter().map(|page| {
                pieces(page, "b").iter().map(|(node, ..)| node.lines.len()).collect::<Vec<_>>()
            });
            shown.collect::<Vec<_>>()
        };
        let total = |pieces: &[Vec<usize>]| pieces.iter().flatten().sum::<usize>();

        // Five lines have to stay together, and a column holds four.
        for before in [3, 4, 5] {
            let shown = lines(before, 6, 5, 1);
            assert!(shown[0].is_empty() && total(&shown) == 6, "after {before}: {shown:?}");
        }
        // The last five lines have to: the cut would leave fewer.
        let shown = lines(4, 6, 1, 5);
        assert_eq!(shown[0], [1], "{shown:?}");
        // Two lines stay in the first column, and the last two have to go on together.
        assert_eq!(lines(2, 7, 2, 2), [vec![2, 3], vec![2]]);
        // No page holds 70 lines: the rule is relaxed where the paragraph is.
        let shown = lines(4, 80, 70, 1);
        assert_eq!(shown[0], [4], "{shown:?}");
    }

    /// A heading goes on with the block it keeps with; one that no page can hold with its
    /// block stays, and the block still waits for a page that holds it.
    #[test]
    fn a_chain_waits_for_the_next_page_in_low_columns() {
        let heading = |id: &str| block_of(id, 1, json!({ "keepWithNext": true }));
        for (count, before) in [(2, 2), (2, 4), (2, 5), (3, 5)] {
            let name = format!("after {before} lines in {count} columns");
            let columns = || json!({ "count": count, "gap": 20 });
            let chain = |lines: usize| {
                let block = block_of("b", lines, json!({ "keepTogether": true }));
                let content = around(before, vec![heading("h"), heading("i"), block]);
                pages(vec![filler(678.0), columns_view(columns(), content)])
            };

            let laid = chain(8);
            assert_whole(&name, &laid, "h", 1, 32.0);
            assert_whole(&name, &laid, "i", 1, 43.0);
            assert_whole(&name, &laid, "b", 1, 54.0);
            assert_whole(
                &name,
                &laid,
                &format!("a{}", before - 1),
                0,
                699.0 + { ((before - 1) % 4 + 1) as f32 * 11.0 },
            );

            // 65 lines and the two headings are 737 points: the block alone fits a page.
            let laid = chain(65);
            assert_eq!(page_spots(&laid, "h").len(), 1, "{name}");
            assert_whole(&name, &laid, "b", 1, 32.0);
        }
    }

    /// What repeats on the next page takes its room there: a block that fits the page but not
    /// under a repeated header, or over a repeated footer, does not wait for it.
    #[test]
    fn a_kept_block_counts_what_repeats_on_the_next_page() {
        let repeated = |height: f32| {
            let style = json!({ "height": height, "marginBottom": 10 });
            node("view", json!({ "fixed": true, "style": style }), vec![])
        };
        let columns = |block: usize| {
            let block = block_of("b", block, json!({ "keepTogether": true }));
            columns_view(json!({ "count": 2, "gap": 20 }), around(5, vec![block]))
        };
        // A header of the page, and one of a table in it, each with its margin: 540 and 10
        // points leave 178, which hold 16 lines.
        let on_the_page = |block: usize, height: f32| {
            pages(vec![repeated(height), filler(668.0 - height), columns(block)])
        };
        let in_a_table = |block: usize, height: f32| {
            let foot =
                node("view", json!({ "repeatAtFoot": true, "style": { "height": 40 } }), vec![]);
            let row = node("view", json!({}), vec![columns(block)]);
            let table = vec![repeated(height), filler(628.0 - height), row, foot];
            pages(vec![node("view", json!({ "style": { "display": "block" } }), table)])
        };

        for (name, laid) in
            [("the page's", on_the_page(16, 540.0)), ("a table's", in_a_table(16, 500.0))]
        {
            let top = if name == "the page's" { 582.0 } else { 542.0 };
            assert_whole(name, &laid, "a4", 0, if name == "the page's" { 710.0 } else { 670.0 });
            assert_whole(name, &laid, "b", 1, top);
        }
        for (name, laid) in
            [("the page's", on_the_page(17, 540.0)), ("a table's", in_a_table(17, 500.0))]
        {
            // Cut where it is, as before: three lines under the fifth.
            let spots = page_spots(&laid, "b");
            assert!(spots.len() > 1 && spots[0].0 == 0, "{name}: {spots:?}");
        }
        // Columns at the top of their page, under the header that every page has: no page gives
        // more room, so nothing waits and the pages come to an end.
        for (height, first) in [(600.0, 0), (668.0, 0), (700.0, 2)] {
            let laid = pages(vec![repeated(height), columns(30)]);
            let shown: usize = laid
                .iter()
                .flat_map(|page| pieces(page, "b"))
                .map(|(node, ..)| node.lines.len())
                .sum();
            assert_eq!(shown, 30, "under {height}");
            assert_eq!(page_spots(&laid, "b")[0].0, first, "under {height}");
        }
    }

    /// What a spanning block divides goes on as one: the spanner after a block that waits comes
    /// after it, and the columns after a spanner wait like any other.
    #[test]
    fn a_kept_block_waits_beside_a_spanning_block() {
        let span = || block_of("s", 1, json!({ "columnSpan": "all" }));
        let block = || block_of("b", 8, json!({ "keepTogether": true }));
        let columns =
            |children: Vec<Value>| columns_view(json!({ "count": 2, "gap": 20 }), children);

        let laid = pages(vec![filler(678.0), columns(around(5, vec![block(), span()]))]);
        assert_whole("a spanner after", &laid, "a4", 0, 710.0);
        assert_whole("a spanner after", &laid, "b", 1, 32.0);
        assert_whole("a spanner after", &laid, "s", 1, 120.0);
        assert_whole("a spanner after", &laid, "c0", 1, 131.0);

        let mut content = vec![text("Before"), span()];
        content.extend(around(5, vec![block()]));
        let laid = pages(vec![filler(656.0), columns(content)]);
        assert_whole("a spanner before", &laid, "s", 0, 699.0);
        assert_whole("a spanner before", &laid, "a4", 0, 710.0);
        assert_whole("a spanner before", &laid, "b", 1, 32.0);
    }

    /// Columns in a cell of a row or of a grid wait as those of the page do, beside cells that
    /// go on; those of repeated content, which no page cuts, hold the block as before.
    #[test]
    fn a_kept_block_waits_in_columns_wherever_they_are() {
        let columns = || {
            let block = block_of("b", 8, json!({ "keepTogether": true }));
            columns_view(json!({ "count": 2, "gap": 20 }), around(5, vec![block]))
        };
        let beside = || lined("r", 12, json!({}));
        let cell = |content: Value| node("view", json!({ "style": { "flex": 1 } }), vec![content]);
        let grid = json!({ "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr"] } });

        for (name, holder) in [
            ("a row", row_of(json!({}), vec![cell(columns()), cell(beside())])),
            ("a row, second", row_of(json!({}), vec![cell(beside()), cell(columns())])),
            ("views", node("view", json!({}), vec![node("view", json!({}), vec![columns()])])),
        ] {
            let laid = pages(vec![filler(678.0), holder]);
            assert_eq!(laid.len(), 2, "{name}");
            assert_whole(name, &laid, "a4", 0, 710.0);
            assert_whole(name, &laid, "b", 1, 32.0);
            assert_whole(name, &laid, "c0", 1, 32.0);
        }
        // A band of a grid that fits a page is never cut: it moves on whole. A taller one is cut
        // in its items.
        let laid =
            pages(vec![filler(678.0), node("view", grid.clone(), vec![columns(), beside()])]);
        assert_whole("a grid's band", &laid, "a0", 1, 32.0);
        let tall = lined("r", 80, json!({}));
        let laid = pages(vec![filler(678.0), node("view", grid, vec![columns(), tall])]);
        assert_whole("a tall grid's band", &laid, "a4", 0, 710.0);
        assert_whole("a tall grid's band", &laid, "b", 1, 32.0);

        let low = node(
            "view",
            json!({ "fixed": true, "style": { "height": 50, "marginBottom": 50 } }),
            vec![columns()],
        );
        let laid = pages(vec![low, filler(600.0), filler(600.0)]);
        assert_eq!(laid.len(), 2);
        for page in &laid {
            let lines: usize = pieces(page, "b").iter().map(|(node, ..)| node.lines.len()).sum();
            assert_eq!(lines, 8, "repeated on each page");
        }
    }

    /// The room of the next page's columns is no more than the view has there: what its height
    /// leaves, or its greatest height. Its top padding stays on this page.
    #[test]
    fn a_kept_block_counts_the_height_of_its_columns() {
        let columns = |style: Value| {
            let block = block_of("b", 8, json!({ "keepTogether": true }));
            let columns = json!({ "count": 2, "gap": 20 });
            let properties = json!({ "id": "cols", "columns": columns, "style": style });
            node("view", properties, around(5, vec![block]))
        };
        for (name, style, waits) in [
            ("50 points of its height left", json!({ "height": 100 }), false),
            ("90 points of its height left", json!({ "height": 140 }), true),
            ("a low greatest height", json!({ "maxHeight": 70 }), false),
            ("a greatest height", json!({ "maxHeight": 100 }), true),
        ] {
            let laid = pages(vec![filler(678.0), columns(style), text("z")]);
            let spots = page_spots(&laid, "b");
            if waits {
                assert_whole(name, &laid, "b", 1, 32.0);
            } else {
                assert!(spots.len() > 1 && spots[0].0 == 0, "{name}: {spots:?}");
            }
        }

        let laid = pages(vec![columns(json!({ "paddingTop": 678 }))]);
        assert_whole("under a padding", &laid, "a4", 0, 710.0);
        assert_whole("under a padding", &laid, "b", 1, 32.0);
    }

    /// Random contents of columns that start anywhere on a page, the same on every run, in the
    /// page, a row or a table with a repeated header: they come to an end, show every line once,
    /// and divide or overflow no block that has to stay whole.
    #[test]
    fn random_kept_blocks_in_low_columns_stay_whole() {
        struct Mix {
            state: u32,
            /// Each text, its lines, and whether it has to stay whole.
            texts: Vec<(String, usize, bool)>,
        }
        impl Mix {
            fn pick(&mut self, choices: usize) -> usize {
                self.state = self.state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (self.state >> 16) as usize % choices
            }

            fn text(&mut self, count: usize, whole: bool, properties: Value) -> Value {
                let id = format!("t{}", self.texts.len());
                let text = block_of(&id, count, properties);
                self.texts.push((id, count, whole));
                text
            }

            fn child(&mut self, depth: usize, whole: bool) -> Value {
                let count = 1 + self.pick(if whole { 3 } else { 25 });
                match self.pick(if depth == 0 { 7 } else { 10 }) {
                    0..=1 => self.text(1, whole, json!({})),
                    2 => {
                        let style =
                            json!({ "orphans": 1 + self.pick(6), "widows": 1 + self.pick(6) });
                        self.text(count, whole, json!({ "style": style }))
                    }
                    3 => self.text(1, whole, json!({ "keepWithNext": true })),
                    4 | 5 => self.text(count, true, json!({ "keepTogether": true })),
                    6 => self.text(count, true, json!({ "wrap": false })),
                    kind => {
                        let edge = [0, 0, 3, 14][self.pick(4)];
                        let style = json!({ "paddingTop": edge, "marginBottom": edge });
                        let mut properties = json!({ "style": style });
                        if kind == 8 {
                            properties["keepTogether"] = json!(true);
                        }
                        let children = (0..1 + self.pick(4))
                            .map(|_| self.child(depth - 1, whole || kind == 8))
                            .collect();
                        node("view", properties, children)
                    }
                }
            }
        }

        let mut waited = 0;
        for seed in 0..400_u32 {
            let state = seed.wrapping_mul(2_654_435_761).wrapping_add(54_321);
            let mut mix = Mix { state, texts: Vec::new() };
            let mut children: Vec<_> = (0..3 + mix.pick(12)).map(|_| mix.child(2, false)).collect();
            if mix.pick(4) == 0 {
                let at = mix.pick(children.len());
                children[at]["properties"]["columnSpan"] = json!("all");
            }
            let fill = if mix.pick(3) == 0 { "auto" } else { "balance" };
            let columns = json!({ "count": 2 + mix.pick(3), "gap": 10, "fill": fill });
            let view = node("view", json!({ "columns": columns }), children);
            let header = json!({ "fixed": true, "style": { "height": 100 + mix.pick(100) } });
            let header = node("view", header, vec![]);
            let used = mix.pick(500) as f32;
            let content = match mix.pick(4) {
                0 => vec![
                    filler(used + 200.0),
                    row_of(
                        json!({}),
                        vec![
                            node("view", json!({ "style": { "flex": 1 } }), vec![view]),
                            lined("beside", 12, json!({})),
                        ],
                    ),
                ],
                1 => vec![node("view", json!({}), vec![header, filler(used), view])],
                _ => vec![filler(used + 200.0), view, text("After")],
            };
            let written = one_page(content);
            let laid = paginated(&written, 5_000, LIMITS.maximum_pages)
                .unwrap_or_else(|error| panic!("seed {seed}: {error}\n{written}"));

            for (id, count, whole) in &mix.texts {
                let parts: Vec<_> = laid.iter().flat_map(|page| pieces(page, id)).collect();
                let shown: usize = parts.iter().map(|(node, ..)| node.lines.len()).sum();
                assert_eq!(shown, *count, "seed {seed}: {id}\n{written}");
                for (node, _, top) in &parts {
                    let foot = top + node.frame.height;
                    assert!(foot <= 760.02, "seed {seed}: {id} ends at {foot}\n{written}");
                }
                assert!(
                    !whole || parts.len() == 1,
                    "seed {seed}: {id} is in {} parts\n{written}",
                    parts.len()
                );
                waited += usize::from(*whole && page_spots(&laid, id)[0].0 > 0);
            }
        }
        assert!(waited > 100, "{waited} blocks on a later page");
    }

    /// Balanced columns hold a kept block with what stays above it: its headings, the padding of
    /// the view it starts, and the repeated header of its table. A block that a full page moved
    /// on is as whole on the next page as one written there.
    #[test]
    fn balanced_columns_hold_what_stays_above_a_kept_block() {
        let columns = |count: usize, children: Vec<Value>| {
            pages(vec![columns_view(json!({ "count": count, "gap": 20 }), children)])
        };
        let block = |id: &str, lines: usize| block_of(id, lines, json!({ "keepTogether": true }));
        let heading = |id: &str| block_of(id, 1, json!({ "keepWithNext": true }));

        let mut chain = vec![heading("h"), heading("i"), block("b", 8)];
        chain.extend(column_lines("c", 2));
        let laid = columns(3, chain);
        assert_whole("a chain", &laid, "i", 0, 43.0);
        assert_whole("a chain", &laid, "b", 0, 54.0);
        assert_whole("a chain", &laid, "c0", 0, 32.0);

        let mut padded =
            vec![node("view", json!({ "style": { "paddingTop": 14 } }), vec![block("b", 8)])];
        padded.extend(column_lines("c", 2));
        let laid = columns(3, padded);
        assert_whole("a padding", &laid, "b", 0, 46.0);
        assert_whole("a padding", &laid, "c0", 0, 32.0);

        let header = node("view", json!({ "fixed": true, "style": { "height": 12 } }), vec![]);
        let table = node("view", json!({}), vec![header, block("b", 6), block("d", 6)]);
        let laid = columns(2, vec![table]);
        assert_whole("a header", &laid, "b", 0, 44.0);
        assert_whole("a header", &laid, "d", 0, 44.0);

        // Each column of the first page holds 66 lines: the block moves on from the second.
        for properties in [json!({ "wrap": false }), json!({ "keepTogether": true })] {
            let laid = columns(2, around(130, vec![block_of("b", 8, properties)]));
            assert_whole("a full page", &laid, "b", 1, 32.0);
            assert_whole("a full page", &laid, "c0", 1, 32.0);
        }
    }

    /// Columns directly in a table whose columns are sized by their content are a row of their
    /// own, with no cells: their content is measured as theirs, not as cells side by side.
    #[test]
    fn columns_in_a_table_sized_by_its_content_keep_their_own_height() {
        let cells = |text: &str| {
            let cell = |column: usize| {
                let mut cell = named_text(&format!("cell{column}"), json!({}), text);
                cell["properties"]["sharedColumn"] = json!(column);
                cell
            };
            row_of(json!({}), vec![cell(0), cell(1)])
        };
        for property in ["autoTableColumns", "sharedColumns"] {
            let laid = |caption: Value| {
                let mut table = node(
                    "view",
                    json!({ "id": "table" }),
                    vec![caption, cells("x"), text("After")],
                );
                table["properties"][property] = json!(true);
                table["properties"]["style"] = json!({ "width": 548 });
                pages(vec![table, text("z")])
            };
            let columns = columns_view(json!({ "count": 2, "gap": 20 }), column_lines("a", 6));
            let direct = laid(columns.clone());
            let inside = laid(node("view", json!({}), vec![columns]));

            for id in ["cols", "a0", "a3", "a5", "cell1", "table"] {
                assert_eq!(
                    column_spots(&direct, id),
                    column_spots(&inside, id),
                    "{property}: {id}"
                );
            }
            assert_eq!(column_spots(&direct, "cols"), [(0, 0, 32.0, 65.0)], "{property}");
            assert_eq!(column_spots(&direct, "a3"), [(0, 1, 32.0, 43.0)], "{property}");
        }
        // With no width of its own, the table is as wide as its widest content in one line.
        let columns = columns_view(json!({ "count": 2, "gap": 20 }), column_lines("a", 6));
        let table = node("view", json!({ "autoTableColumns": true }), vec![columns, cells("x")]);
        let laid = pages(vec![table]);
        let (_, top, bottom) = page_spots(&laid, "cols")[0];
        assert!((bottom - top - 33.0).abs() < 0.02, "{top} to {bottom}");
    }

    /// A table with a repeated header, if `header`, and three groups of `size` rows that a cell
    /// joins, named `group0` to `group2`, as the HTML compiler writes one.
    fn joined_rows(size: usize, height: f32, header: bool) -> Value {
        let cell = |span: usize| {
            let properties = json!({ "role": "cell", "rowSpan": span, "style": { "fontSize": 10, "height": height } });
            node("text", properties, vec![json!("x")])
        };
        let mut children = Vec::new();
        if header {
            let style = json!({ "height": 13 });
            children.push(node("view", json!({ "fixed": true, "style": style }), vec![]));
        }
        for group in 0..3 {
            let rows = (0..size)
                .map(|row| {
                    let cells = if row == 0 { vec![cell(size), cell(1)] } else { vec![cell(1)] };
                    node("view", json!({ "role": "row" }), cells)
                })
                .collect();
            let id = format!("group{group}");
            let properties = json!({ "id": id, "wrap": false, "tableColumns": [1, 1] });
            children.push(node("view", properties, rows));
        }

        node("view", json!({ "style": { "display": "block" } }), children)
    }

    /// A table kept together that is taller than a page by less than balancing's slack is cut
    /// between its groups of joined rows, like any taller one: no group passes the page.
    #[test]
    fn a_kept_table_a_little_taller_than_a_page_is_cut_between_its_joined_rows() {
        for step in 0..=12 {
            let over = step as f32 * 0.25;
            let mut table = joined_rows(2, (728.0 + over - 13.0) / 6.0, true);
            table["properties"]["keepTogether"] = json!(true);
            let empty = node("view", json!({ "break": true }), vec![]);
            let content =
                vec![named_text("a", json!({}), "a"), breaking("b", json!(true)), empty, table];
            let columns = columns_view(json!({ "count": 2 }), content);
            let page = node(
                "page",
                json!({ "size": "LETTER", "style": { "padding": 32, "display": "block" } }),
                vec![columns],
            );
            let document = build(Some(&node("document", json!({}), vec![page])), &LIMITS, None)
                .expect("a valid layout");
            let source = document.pages.into_iter().next().expect("one page");
            let mut laid = paginate(source, 1, LIMITS.maximum_pages).expect("pages");

            number_pages(&mut laid).unwrap_or_else(|error| panic!("{over} over: {error}"));
        }
    }

    /// Rows joined by a cell that spans them move on to a column that holds them, wherever on
    /// the page their columns start: the document is refused only for a group that no page holds.
    #[test]
    fn joined_rows_in_columns_are_refused_only_when_no_page_holds_them() {
        for size in 2..=8 {
            for (count, header, before) in [
                (2, false, 3),
                (2, true, 3),
                (3, false, 3),
                (3, true, 0),
                (2, false, 0),
                (3, true, 5),
            ] {
                for used in (0..728).step_by(29) {
                    let name = format!(
                        "{size} rows after {before} lines in {count} columns {used} points down, \
                         header: {header}"
                    );
                    let mut content = column_lines("a", before);
                    content.push(joined_rows(size, 11.0, header));
                    content.extend(column_lines("c", 4));
                    let columns = columns_view(json!({ "count": count, "gap": 20 }), content);
                    let mut laid = pages(vec![filler(used as f32), columns]);

                    number_pages(&mut laid).unwrap_or_else(|error| panic!("{name}: {error}"));
                    for group in 0..3 {
                        let spots = page_spots(&laid, &format!("group{group}"));
                        assert_eq!(spots.len(), 1, "{name}: {spots:?}");
                        assert!(spots[0].2 <= 760.01, "{name}: {spots:?}");
                    }
                }
            }
        }

        // 40 rows of 19 points are 760, more than a page, in columns or not.
        let table = || joined_rows(40, 19.0, false);
        for content in [table(), columns_view(json!({ "count": 2 }), vec![table()])] {
            let error =
                number_pages(&mut pages(vec![filler(600.0), content])).expect_err("refused");
            assert!(error.contains("exceeds the printable page height"), "{error}");
        }
    }

    /// The padding at the foot of joined rows is part of their group: columns in which it alone
    /// passes the foot of the page do not hold the group, which goes on to a page that does.
    #[test]
    fn joined_rows_go_on_when_only_their_padding_passes_the_foot() {
        fn pad(value: &mut Value, padding: f32) {
            if value["properties"]["role"] == "cell" {
                value["properties"]["style"] = json!({ "fontSize": 10, "padding": padding });
            }
            let children = value.get_mut("children").and_then(Value::as_array_mut);
            children.into_iter().flatten().for_each(|child| pad(child, padding));
        }
        for (size, padding) in [(2, 3.0), (2, 6.0), (4, 6.0), (3, 0.0)] {
            for (groups, header) in [(1, false), (1, true), (3, true)] {
                for step in 0..60 {
                    let used = 728.0 - step as f32 * 2.0;
                    let name = format!(
                        "{groups} groups of {size} rows, {padding} of padding, {used} points \
                         down, header: {header}"
                    );
                    let mut table = joined_rows(size, 11.0, header);
                    pad(&mut table, padding);
                    let rows = table["children"].as_array_mut().expect("rows");
                    rows.truncate(groups + usize::from(header));
                    let columns = columns_view(json!({ "count": 2, "gap": 20 }), vec![table]);
                    let mut laid = pages(vec![filler(used), columns]);

                    number_pages(&mut laid).unwrap_or_else(|error| panic!("{name}: {error}"));
                    for group in 0..groups {
                        let spots = page_spots(&laid, &format!("group{group}"));
                        assert_eq!(spots.len(), 1, "{name}: {spots:?}");
                        assert!(spots[0].2 <= 760.01, "{name}: {spots:?}");
                    }
                }
            }
        }
    }

    /// Balanced columns are high enough for a table's footer under the block that ends its last
    /// one: a footer whose cells make a grid of their own refused the document where it passed
    /// the foot of the page.
    #[test]
    fn balanced_columns_hold_the_footer_of_a_table() {
        let cell = |content: &str| {
            let style = json!({ "paddingTop": 4, "paddingBottom": 4 });
            node("view", json!({ "role": "cell", "style": style }), vec![text(content)])
        };
        let row = |content: &str| node("view", json!({ "role": "row" }), vec![cell(content)]);
        for before in [0, 1, 2] {
            for (count, grid, gap) in [(2, false, 0), (2, true, 0), (1, true, 3), (2, true, 3)] {
                for step in 0..100 {
                    let used = 728.0 - step as f32;
                    let name = format!(
                        "{before} lines, {count} columns {used} points down, a grid: {grid}, {gap}"
                    );
                    let mut foot = json!({ "id": "foot", "wrap": false, "repeatAtFoot": true });
                    foot["style"] = json!({ "marginTop": gap });
                    if grid {
                        foot["tableColumns"] = json!([1]);
                    }
                    let kept = json!({ "id": "kept", "wrap": false });
                    let table = vec![
                        node("view", kept, vec![row("a"), row("b")]),
                        node("view", foot, vec![row("F")]),
                    ];
                    let mut content = column_lines("p", before);
                    content.push(node("view", json!({}), table));
                    let columns = columns_view(json!({ "count": count, "gap": 12 }), content);
                    let mut laid = pages(vec![filler(used), columns]);

                    number_pages(&mut laid).unwrap_or_else(|error| panic!("{name}: {error}"));
                    assert_eq!(page_spots(&laid, "kept").len(), 1, "{name}");
                    for spot in page_spots(&laid, "foot") {
                        assert!(spot.2 <= 760.01, "{name}: the footer at {spot:?}");
                    }
                }
            }
        }
    }

    /// Balanced columns are as high as the orphans of their texts need, and no higher for the
    /// widows alone, as in Chromium; only a page with no room for the orphans relaxes them.
    #[test]
    fn balanced_columns_keep_the_orphans_of_their_texts() {
        let lines = |count: usize, style: Value, lines: usize, used: f32| {
            let text = block_of("b", lines, json!({ "style": style }));
            let columns = columns_view(json!({ "count": count, "gap": 20 }), vec![text]);
            let laid =
                if used > 0.0 { pages(vec![filler(used), columns]) } else { pages(vec![columns]) };
            let shown = laid.iter().map(|page| {
                pieces(page, "b").iter().map(|(node, ..)| node.lines.len()).collect::<Vec<_>>()
            });
            shown.collect::<Vec<_>>()
        };
        let rules = |orphans: usize, widows: usize| json!({ "orphans": orphans, "widows": widows });

        for style in [json!({}), rules(2, 2)] {
            for count in [2, 3] {
                assert_eq!(lines(count, style.clone(), 2, 0.0), [[2]], "{count} {style}");
                assert_eq!(lines(count, style.clone(), 3, 0.0), [[2, 1]], "{count} {style}");
            }
            assert_eq!(lines(2, style.clone(), 4, 0.0), [[2, 2]], "{style}");
            assert_eq!(lines(3, style.clone(), 4, 0.0), [[2, 2]], "{style}");
            assert_eq!(lines(3, style.clone(), 7, 0.0), [[3, 2, 2]], "{style}");
        }
        // A text that asks for neither is divided line by line.
        assert_eq!(lines(3, rules(1, 1), 2, 0.0), [[1, 1]]);
        assert_eq!(lines(3, rules(1, 1), 3, 0.0), [[1, 1, 1]]);
        assert_eq!(lines(2, rules(3, 4), 7, 0.0), [[3, 4]]);
        assert_eq!(lines(2, rules(3, 4), 6, 0.0), [[3, 3]]);
        assert_eq!(lines(2, rules(4, 1), 4, 0.0), [[4]]);
        // Room for one line: both lines go on to the next page, as a text does outside columns.
        assert_eq!(lines(2, rules(2, 2), 2, 713.0), [vec![], vec![2]]);
        // No page holds the 70 lines that have to stay together: it is filled, and cut where it
        // ends.
        assert_eq!(lines(2, rules(70, 1), 80, 0.0), [[66, 14]]);
    }

    /// The top margin of a block after a forced break of the column is kept, as after one of the
    /// page; after any other end of a column it is dropped.
    #[test]
    fn a_margin_after_a_forced_column_break_is_kept() {
        let broken = |margin: Value| {
            let mut text = block_of("b", 2, json!({ "break": true }));
            text["properties"]["style"]["marginTop"] = margin;
            text
        };
        let inside =
            |style: Value, text: Value| node("view", json!({ "style": style }), vec![text]);
        let block = |margin: f32| json!({ "display": "block", "marginTop": margin });
        let before = || block_of("a", 1, json!({ "style": { "marginBottom": 6 } }));

        for (name, text, kept) in [
            ("its own", broken(json!(10)), 10.0),
            ("none", broken(json!(0)), 0.0),
            ("in a block", inside(block(0.0), broken(json!(10))), 10.0),
            ("under that of its block", inside(block(4.0), broken(json!(10))), 14.0),
            (
                "under a padding",
                inside(
                    json!({ "display": "block", "marginTop": 3, "paddingTop": 5 }),
                    broken(json!(10)),
                ),
                18.0,
            ),
            (
                "in a block that goes on",
                node(
                    "view",
                    json!({ "style": { "display": "block" } }),
                    vec![block_of("d", 1, json!({})), broken(json!(10))],
                ),
                10.0,
            ),
        ] {
            let columns = |content: Vec<Value>| {
                node(
                    "view",
                    json!({ "id": "cols", "columns": { "count": 2, "gap": 20 },
                    "style": { "display": "block" } }),
                    content,
                )
            };
            let laid = pages(vec![columns(vec![before(), text.clone()])]);
            let spots = column_spots(&laid, "b");
            assert_eq!(spots.len(), 1, "{name}: {spots:?}");
            assert_eq!((spots[0].0, spots[0].1), (0, 1), "{name}: {spots:?}");
            assert!((spots[0].2 - 32.0 - kept).abs() < 0.02, "{name}: {spots:?}");
            // The columns are as high as the margin and the text, but for balancing's precision.
            let (_, _, top, bottom) = column_spots(&laid, "cols")[0];
            let high = (kept + 22.0_f32).max(11.0);
            assert!((bottom - top - high).abs() < 0.51, "{name}: {top} to {bottom}");

            // The break of the last column starts the next page: the margin is as there.
            let mut content = vec![before(), block_of("e", 1, json!({ "break": true }))];
            content.push(text);
            let laid = pages(vec![columns(content)]);
            let spots = column_spots(&laid, "b");
            assert_eq!(spots.len(), 1, "{name}, next page: {spots:?}");
            assert_eq!((spots[0].0, spots[0].1), (1, 0), "{name}, next page: {spots:?}");
            assert!((spots[0].2 - 32.0 - kept).abs() < 0.02, "{name}, next page: {spots:?}");
        }

        // 66 lines fill a column: no break is forced before the text, and its margin is dropped.
        let mut content = column_lines("l", 66);
        content.push(block_of("b", 100, json!({ "style": { "marginTop": 10 } })));
        let laid = pages(vec![columns_view(json!({ "count": 2, "gap": 20 }), content)]);
        assert_eq!(column_spots(&laid, "b")[0].1, 1);
        assert!((column_spots(&laid, "b")[0].2 - 32.0).abs() < 0.02);
    }

    /// Between columns a text keeps its orphans, and its widows give way where both cannot
    /// hold, also in the last column of a page, whose end is one of the page: the parts here are
    /// those of Chromium. Outside columns both hold, as before.
    #[test]
    fn widows_give_way_between_columns_and_orphans_do_not() {
        // How many lines each piece of one text has, page after page. `room` is how many lines
        // the columns hold on the first page, where something is above them; 0 for a whole page.
        let parts = |count: usize, room: usize, lines: usize, orphans: usize, widows: usize| {
            let style = json!({ "orphans": orphans, "widows": widows });
            let text = block_of("b", lines, json!({ "style": style }));
            let columns = columns_view(json!({ "count": count, "gap": 10 }), vec![text]);
            let laid = match room {
                0 => pages(vec![columns]),
                room => pages(vec![filler(724.0 - 11.0 * room as f32), columns]),
            };
            let shown = laid.iter().map(|page| {
                pieces(page, "b").iter().map(|(node, ..)| node.lines.len()).collect::<Vec<_>>()
            });
            shown.collect::<Vec<_>>()
        };

        for (count, room, lines, orphans, widows, expected) in [
            // Balanced on a page with room for more.
            (2, 0, 2, 2, 2, vec![vec![2]]),
            (2, 0, 3, 2, 2, vec![vec![2, 1]]),
            (3, 0, 5, 2, 2, vec![vec![2, 2, 1]]),
            (4, 0, 7, 2, 2, vec![vec![2, 2, 2, 1]]),
            (2, 0, 4, 2, 2, vec![vec![2, 2]]),
            // Low on a page: no column is left empty and no page added for the widows.
            (2, 2, 3, 2, 2, vec![vec![2, 1]]),
            (4, 2, 7, 2, 2, vec![vec![2, 2, 2, 1]]),
            (2, 3, 5, 3, 3, vec![vec![3, 2]]),
            (2, 5, 13, 2, 2, vec![vec![5, 5], vec![2, 1]]),
            // The last column ends with the page, and is cut like the others.
            (2, 2, 5, 2, 2, vec![vec![2, 2], vec![1]]),
            (3, 2, 7, 2, 2, vec![vec![2, 2, 2], vec![1]]),
            // Where both can hold, they do.
            (2, 3, 7, 2, 2, vec![vec![3, 2], vec![2]]),
            (2, 3, 4, 2, 2, vec![vec![2, 2]]),
            // More widows than orphans: balanced columns are high enough for them.
            (3, 0, 3, 1, 2, vec![vec![1, 2]]),
            (2, 0, 2, 1, 2, vec![vec![1, 1]]),
            (2, 3, 8, 1, 2, vec![vec![3, 3], vec![2]]),
            (3, 0, 5, 2, 3, vec![vec![2, 3]]),
            (3, 0, 6, 2, 3, vec![vec![3, 3]]),
            (3, 0, 4, 1, 3, vec![vec![1, 3]]),
            (3, 3, 13, 1, 3, vec![vec![3, 3, 3], vec![1, 3]]),
            // Less room than the orphans need: the text goes on to the next page.
            (2, 1, 3, 2, 2, vec![vec![], vec![2, 1]]),
            (2, 2, 5, 3, 1, vec![vec![], vec![3, 2]]),
        ] {
            let name = format!("{lines} lines in {count} columns, room {room}, {orphans}/{widows}");
            assert_eq!(parts(count, room, lines, orphans, widows), expected, "{name}");
        }

        let style = json!({ "orphans": 2, "widows": 2 });
        let laid = pages(vec![filler(702.0), block_of("b", 3, json!({ "style": style }))]);
        assert_whole("outside columns", &laid, "b", 1, 32.0);
    }

    /// A block at the start of columns, inside other boxes, that is taller than the columns but
    /// no taller than those of the next page, cannot be moved there when nothing is above it: it
    /// overflows its column, and what follows it goes on. No text ends off the page.
    #[test]
    fn what_follows_a_block_too_tall_for_the_first_column_goes_on() {
        let flow =
            |style: Value, children: Vec<Value>| node("view", json!({ "style": style }), children);
        let plain = || json!({ "display": "block" });
        let columns = |style: Value, children: Vec<Value>| {
            let columns = json!({ "count": 2, "gap": 20 });
            node("view", json!({ "id": "cols", "columns": columns, "style": style }), children)
        };
        // The page is 728 points high, the columns 698 or less.
        let uncut = || node("view", json!({ "wrap": false, "style": { "height": 710 } }), vec![]);
        let kept = || block_of("k", 64, json!({ "keepTogether": true }));
        let text = || block_of("t", 90, json!({}));
        let inside = |block: Value| flow(plain(), vec![block, text()]);
        let wrapped = |deep: usize, block: Value| {
            (0..deep).fold(inside(block), |inner, _| flow(plain(), vec![inner]))
        };
        let span = |child: Value| {
            let mut child = child;
            child["properties"]["columnSpan"] = json!("all");
            child
        };
        let header = |height: f32| {
            node("view", json!({ "fixed": true, "style": { "height": height } }), vec![])
        };
        let padded = || json!({ "paddingTop": 30 });
        let grid = json!({ "display": "grid", "gridTemplateColumns": ["1fr", "1fr"] });

        let cases = vec![
            ("a padding", vec![columns(padded(), vec![inside(uncut())])]),
            ("a margin", vec![columns(json!({ "marginTop": 30 }), vec![inside(uncut())])]),
            ("a border", vec![columns(json!({ "borderTopWidth": 30 }), vec![inside(uncut())])]),
            (
                "a padding of its parent",
                vec![flow(
                    json!({ "display": "block", "paddingTop": 30 }),
                    vec![columns(json!({}), vec![inside(uncut())])],
                )],
            ),
            ("three boxes", vec![columns(padded(), vec![wrapped(2, uncut())])]),
            ("six boxes", vec![columns(padded(), vec![wrapped(5, uncut())])]),
            ("a kept text", vec![columns(padded(), vec![wrapped(1, kept())])]),
            (
                "a box with a padding",
                vec![columns(
                    padded(),
                    vec![flow(
                        json!({ "display": "block", "paddingTop": 3 }),
                        vec![inside(uncut())],
                    )],
                )],
            ),
            (
                "a repeated header in the box",
                vec![columns(padded(), vec![flow(plain(), vec![header(5.0), inside(uncut())])])],
            ),
            (
                "a repeated header that leaves the block no room",
                vec![columns(json!({}), vec![flow(plain(), vec![header(30.0), uncut(), text()])])],
            ),
            (
                "what follows the box",
                vec![columns(padded(), vec![flow(plain(), vec![uncut()]), text()])],
            ),
            (
                "a row",
                vec![columns(
                    padded(),
                    vec![row_of(
                        json!({}),
                        vec![
                            flow(json!({ "flex": 1 }), vec![uncut(), text()]),
                            flow(json!({ "flex": 1 }), vec![block_of("r", 3, json!({}))]),
                        ],
                    )],
                )],
            ),
            (
                "a row under a repeated header in its cell",
                vec![columns(
                    padded(),
                    vec![row_of(
                        json!({}),
                        vec![
                            flow(
                                json!({ "flex": 1 }),
                                vec![flow(
                                    plain(),
                                    vec![
                                        header(10.0),
                                        node(
                                            "view",
                                            json!({ "wrap": false, "style": { "height": 700 } }),
                                            vec![],
                                        ),
                                        text(),
                                    ],
                                )],
                            ),
                            flow(json!({ "flex": 1 }), vec![block_of("r", 1, json!({}))]),
                        ],
                    )],
                )],
            ),
            (
                "a row of two",
                vec![columns(
                    padded(),
                    vec![row_of(
                        json!({}),
                        vec![
                            flow(json!({ "flex": 1 }), vec![uncut(), text()]),
                            flow(json!({ "flex": 1 }), vec![uncut()]),
                        ],
                    )],
                )],
            ),
            (
                "a grid",
                vec![columns(
                    padded(),
                    vec![flow(
                        grid.clone(),
                        vec![
                            flow(json!({}), vec![uncut(), text()]),
                            flow(json!({}), vec![uncut()]),
                        ],
                    )],
                )],
            ),
            (
                "after a spanner",
                vec![columns(json!({}), vec![span(block_of("s", 3, json!({}))), inside(uncut())])],
            ),
            (
                "before a spanner",
                vec![columns(padded(), vec![inside(uncut()), span(block_of("s", 3, json!({})))])],
            ),
            (
                "under a repeated header",
                vec![header(10.0), columns(padded(), vec![inside(uncut())])],
            ),
            ("in the second child", vec![filler(20.0), columns(json!({}), vec![inside(uncut())])]),
            (
                "in the second child of a box",
                vec![flow(
                    plain(),
                    vec![
                        filler(20.0),
                        flow(plain(), vec![columns(padded(), vec![wrapped(2, uncut())])]),
                    ],
                )],
            ),
            (
                "in a cell",
                vec![row_of(
                    json!({}),
                    vec![
                        flow(
                            json!({ "flex": 1, "paddingTop": 30 }),
                            vec![columns(json!({}), vec![inside(uncut())])],
                        ),
                        flow(json!({ "flex": 1 }), vec![block_of("r", 3, json!({}))]),
                    ],
                )],
            ),
            (
                "in a later column",
                vec![
                    filler(600.0),
                    columns(json!({}), vec![block_of("a", 15, json!({})), wrapped(2, uncut())]),
                ],
            ),
        ];
        for (name, content) in cases {
            let laid = pages(content);
            let mut shown = 0;
            for (index, page) in laid.iter().enumerate() {
                for (node, _, top) in pieces(page, "t") {
                    for line in node.lines.iter() {
                        let foot = top + node.frame.padding[TOP] + line.y + line.height;
                        assert!(foot < 761.0, "{name}: a line at {foot} on page {index}");
                        shown += 1;
                    }
                }
            }
            assert_eq!(shown, 90, "{name}");
            assert!(laid.len() <= 4, "{name}: {} pages", laid.len());
        }
    }
}
