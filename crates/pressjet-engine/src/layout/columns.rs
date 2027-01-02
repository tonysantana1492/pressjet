//! Multi-column layout, as CSS Multi-column Layout Level 1 lays it out: the `columns` view
//! property, the `columnSpan: "all"` block property and the columns' geometry (§3), filling
//! and balancing (§7).
//!
//! A columns view is a small page. Its content is laid out once, at the column width, in a
//! block view of its own ([`flow_of`]); the cut machinery of pagination
//! ([`paginate::plan_cut`], [`paginate::cut_column`]) then cuts it into column-high pieces, which
//! are placed side by side and become the view's children. `orphans`, `widows`, `keepTogether`
//! and `keepWithNext` hold between columns as they do between pages. Balancing finds the
//! lowest column height at which the pieces are no more than the columns, by cutting the same
//! laid-out content at other heights: it never lays it out again.
//!
//! Across pages (§8.1), a columns view is cut as a paragraph is: its columns are filled to the
//! room the page leaves, from the content the paginating pass kept laid out
//! ([`ColumnsView::laid`]), and the rest goes on in a new row of columns on the next page, where
//! only the last row is balanced. A block that spans the columns and a break of the page split
//! the view into rows of columns when the tree is built ([`split_rows`]), so a fill never meets one.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::Value;

use super::engine::{ChildScan, Page};
use super::paginate;
use super::style::{BOTTOM, Border, DEFAULT_FONT_SIZE, Display, LEFT, Length, RIGHT, Style, TOP};
use super::tree::{Frame, Kind, Node};

/// The most columns a view has, whether its `count` names them or its `width` fits them.
pub(super) const MAXIMUM_COLUMNS: usize = 32;

/// A view's `columns`, as the request states them: at least one of `count` and `width`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Columns {
    pub count: Option<u8>,
    /// The narrowest a column may be, in points.
    pub width: Option<f32>,
    /// The space between two columns, in points; one em of the view's font when not given.
    pub gap: Option<f32>,
    /// The line drawn in the middle of each gap between two columns that hold content.
    pub rule: Option<Border>,
    pub fill: Fill,
}

/// What a columns view keeps in its `columns`: the property, and, once the view was laid out,
/// its content as written, in the block view every later layout of it starts from
/// ([`flow_of`]), while its children are the columns that content was cut into. Kept here, not
/// in a field of every node, so that nodes without columns are no larger.
#[derive(Clone)]
pub(super) struct ColumnsView {
    pub columns: Columns,
    /// The content as written, once the view was laid out. A part that a page's cut moved on
    /// has none until it is placed: what is left of the content is in `laid`. Shared by the
    /// copies of a view that every page repeats.
    pub flow: Option<Rc<Node>>,
    /// The content while the view is still to be paginated: a page's cut fills the columns from
    /// it when they do not fit the room the page leaves them ([`paginate`]), and leaves here
    /// what goes on. A pass that lays out what is still to be paginated takes it and gives it
    /// back laid out, so it is never copied whole. Unset after any other layout.
    pub laid: RefCell<Option<Laid>>,
    /// Set on the part of a columns view that a page keeps when it cuts the view: its children
    /// are its columns, filled to the room the page left, and every later layout of it places
    /// them as they are. What did not fit went on, in another columns view, to the next page.
    pub filled: bool,
    /// The nodes copied into the view's children, its columns.
    pub charge: Charge,
}

impl ColumnsView {
    pub(super) fn new(columns: Columns, copies: &Rc<Copies>) -> Self {
        ColumnsView {
            columns,
            flow: None,
            laid: RefCell::new(None),
            filled: false,
            charge: Charge::none(copies),
        }
    }

    pub(super) fn copies(&self) -> &Rc<Copies> {
        &self.charge.copies
    }
}

/// The nodes that cutting content into columns copies, for all the columns views of a document:
/// the rows repeated in each column, and the boxes that go on from one to the next, each by its
/// [`weight`]. Those alive at once, in the pages finished, the page being cut and the columns
/// tried for it, count toward the document's `maximum_nodes` with the nodes it was written with.
#[derive(Default)]
pub(super) struct Copies {
    /// How many may be alive: what the nodes of the document leave.
    limit: Cell<usize>,
    alive: Cell<usize>,
    refused: Cell<bool>,
}

impl Copies {
    pub(super) fn set_limit(&self, limit: usize) {
        self.limit.set(limit);
    }

    /// Why the document is refused, once a fill stopped because it needed more.
    pub(super) fn check(&self) -> Result<(), String> {
        if self.refused.get() { Err(TOO_MANY_COPIES.into()) } else { Ok(()) }
    }

    fn room(&self) -> usize {
        if self.refused.get() { 0 } else { self.limit.get().saturating_sub(self.alive.get()) }
    }
}

const TOO_MANY_COPIES: &str =
    "Invalid visual layout: node budget exceeded by what the columns of a view repeat at ";

/// Copied nodes, counted as alive for as long as this is ([`Copies`]).
pub(super) struct Charge {
    copies: Rc<Copies>,
    nodes: usize,
}

impl Charge {
    pub(super) fn none(copies: &Rc<Copies>) -> Self {
        Charge { copies: Rc::clone(copies), nodes: 0 }
    }

    pub(super) fn copies(&self) -> &Rc<Copies> {
        &self.copies
    }

    fn add(&mut self, nodes: usize) {
        self.nodes += nodes;
        self.copies.alive.set(self.copies.alive.get() + nodes);
        if self.copies.alive.get() > self.copies.limit.get() {
            self.copies.refused.set(true);
        }
    }

    /// Takes over what `other` counts, which stays counted once.
    fn merge(&mut self, mut other: Charge) {
        self.nodes += std::mem::take(&mut other.nodes);
    }
}

impl Clone for Charge {
    fn clone(&self) -> Self {
        let mut charge = Charge::none(&self.copies);
        charge.add(self.nodes);
        charge
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.copies.alive.set(self.copies.alive.get() - self.nodes);
    }
}

/// The content of a columns view laid out in one column, as far as the columns of a page reach.
#[derive(Clone)]
pub(super) struct Laid {
    /// The column width it was laid out at.
    pub width: f32,
    /// The page it was laid out for.
    pub page: Page,
    pub flow: Node,
    /// What the pass left out of it starts at least this far down: at no height when it left
    /// nothing out.
    pub extent: f32,
}

impl std::ops::Deref for ColumnsView {
    type Target = Columns;

    fn deref(&self) -> &Columns {
        &self.columns
    }
}

/// How the content is shared between the columns (CSS `column-fill`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Fill {
    /// Columns of as equal a height as the content allows.
    #[default]
    Balance,
    /// Each column filled before the next, as pages are.
    Auto,
}

const KEYS: &str = "columns has only count, width, gap, rule and fill";
/// The longest `rule` read, as the schema allows.
const MAXIMUM_RULE: usize = 160;

/// Reads a view's `columns`. A refusal gives its reason and where in `columns` it is.
pub(super) fn read(value: &Value) -> Result<Columns, (&'static str, &'static str)> {
    let fields = value.as_object().ok_or(("columns is an object with a count or a width", ""))?;

    if fields.keys().any(|key| !matches!(key.as_str(), "count" | "width" | "gap" | "rule" | "fill"))
    {
        return Err((KEYS, ""));
    }

    // Checked as the f32 it is kept as: a width too small for one is 0, and no width.
    let number = |key: &str, place: &'static str, valid: fn(f32) -> bool, reason: &'static str| {
        fields
            .get(key)
            .map(|value| {
                value
                    .as_f64()
                    .filter(|number| *number <= 100_000.0)
                    .map(|number| number as f32)
                    .filter(|number| valid(*number))
                    .ok_or((reason, place))
            })
            .transpose()
    };
    let count = fields
        .get("count")
        .map(|count| {
            count
                .as_u64()
                .filter(|count| (1..=MAXIMUM_COLUMNS as u64).contains(count))
                .map(|count| count as u8)
                .ok_or(("columns count is an integer from 1 to 32", "/count"))
        })
        .transpose()?;
    let width = number(
        "width",
        "/width",
        |width| width > 0.0,
        "columns width is a number of points above 0",
    )?;
    let gap = number("gap", "/gap", |gap| gap >= 0.0, "columns gap is a number of points from 0")?;
    let rule = fields
        .get("rule")
        .map(|rule| {
            rule.as_str().filter(|rule| rule.len() <= MAXIMUM_RULE).and_then(Border::parse).ok_or((
                "columns rule is a width, a style (solid, dashed, dotted or none) and a color",
                "/rule",
            ))
        })
        .transpose()?;
    let fill = match fields.get("fill").map(Value::as_str) {
        None | Some(Some("balance")) => Fill::Balance,
        Some(Some("auto")) => Fill::Auto,
        Some(_) => return Err(("columns fill is balance or auto", "/fill")),
    };

    if count.is_none() && width.is_none() {
        return Err(("columns needs a count or a width", ""));
    }

    Ok(Columns { count, width, gap, rule, fill })
}

/// The used number of columns, their width and the gap between them in a content box
/// `content_width` wide, as CSS Multi-column §3.4 finds them, with `em` the view's font size
/// for a gap the request does not give. Never more than [`MAXIMUM_COLUMNS`], and never a
/// column narrower than nothing.
pub(super) fn used(columns: &Columns, content_width: f32, em: f32) -> (usize, f32, f32) {
    let gap = columns.gap.unwrap_or(em);
    let fitting = columns.width.map(|width| {
        let fitting = ((content_width + gap) / (width + gap)).floor();

        // A width so narrow that no number of columns holds it fills the cap.
        if fitting.is_finite() {
            fitting.clamp(1.0, MAXIMUM_COLUMNS as f32) as usize
        } else {
            MAXIMUM_COLUMNS
        }
    });
    let count = match (columns.count.map(usize::from), fitting) {
        (Some(count), Some(fitting)) => count.min(fitting),
        (Some(count), None) => count,
        (None, Some(fitting)) => fitting,
        (None, None) => 1,
    };
    let width = ((content_width - (count - 1) as f32 * gap) / count as f32).max(0.0);

    (count, width, gap)
}

/// The used number of columns, their width and the gap between them in the content box of a
/// laid-out view.
pub(super) fn used_in(view: &Node, columns: &Columns) -> (usize, f32, f32) {
    let frame = &view.frame;
    let sides = frame.padding[LEFT] + frame.padding[RIGHT] + frame.border[LEFT];
    let width = (frame.width - sides - frame.border[RIGHT]).max(0.0);

    used(columns, width, view.style.font_size.unwrap_or(DEFAULT_FONT_SIZE))
}

/// How many times balancing cuts the content, at most, to find the height of the columns.
const MAXIMUM_CUTS: usize = 12;
/// How close to the lowest height that holds the content balancing stops, in points.
pub(super) const PRECISION: f32 = 0.5;
/// How far content may reach past a column's foot, as a rounding error, and still fit.
const SLACK: f32 = 0.01;
/// What sums of the same heights in another order may differ by, in points.
const ROUNDING: f32 = 0.002;
/// The least height a column is filled to, in points: a pixel, as in Chromium, so that a box in
/// columns of no height is not cut into strips without end.
const LOWEST_COLUMN: f32 = 0.75;
/// How far to the right of the columns those past the last are still cut one by one, in points:
/// the widest a page can be, so that none of the others is on it.
const FURTHEST_OVERFLOW: f32 = 14_400.0;
/// How many columns past the last there are, at most, however narrow.
const MAXIMUM_OVERFLOW: f32 = 1_000.0;
/// How many nodes the cuts of the columns past the last look at, at most.
const MAXIMUM_WALK: usize = 1_000_000;

/// The content of a columns view as one block view of its own, which every layout of the view
/// starts from: the view's children, taken from it, in block flow whatever the view's display,
/// in a box with no edges of its own. It starts a block formatting context, so its floats stay
/// in the columns.
pub(super) fn flow_of(view: &mut Node) -> Node {
    let children = std::mem::take(&mut view.children);
    let mut flow = view.clone();

    flow.children = children;
    flow.kind = Kind::View;
    flow.style = Style {
        display: Display::Block,
        even_column_share: view.style.even_column_share,
        ..Style::default()
    };
    flow.columns = None;
    plain(&mut flow);
    flow.window_end = flow.children.len();
    flow.child_scan = ChildScan::of(&flow.children, &flow.style);
    super::float::recount(&mut flow);

    flow
}

/// Splits a columns view into rows of columns where its content cannot go on in them: around
/// each block that spans them (`columnSpan: "all"`, CSS Multi-column §6), and at each break of
/// the page (`break: "page"`) on a node of `page_breaks`, at any depth. As Chromium lays it
/// out, the view becomes a block formatting context that holds, in order, a columns view for
/// each run of content, and the spanning blocks, at its whole width. Each row has the view's
/// columns and no edges of its own, so the content before a spanning block or a page break is
/// balanced above it, and a fill never meets one. What follows a page break starts with a
/// forced break of its own, which pagination carries out as any other.
///
/// The view keeps its own box, edges, background and absolute children; a row with no children
/// is not made. Only a child of the view spans: deeper in its content, a block with
/// `columnSpan` stays in its column. A page break before all the content is the view's own.
///
/// Returns how many nodes the page breaks copied (the rows they repeat, and the views they
/// divide), or `None` when they would be more than `room`, before they are made. Spanning blocks
/// copy nothing: they make at most one row more than there are of them.
pub(super) fn split_rows(view: &mut Node, page_breaks: &[u32], room: usize) -> Option<usize> {
    if page_breaks.is_empty() && !view.children.iter().any(spans) {
        return Some(0);
    }
    let mut left = room;
    let mut sections = sections(std::mem::take(&mut view.children), page_breaks, &mut left)?;
    let copied = Some(room - left);

    if let [only] = sections.as_mut_slice()
        && !only.content.iter().any(spans)
    {
        view.children = std::mem::take(&mut only.content);
        view.page_break |= only.breaks && !view.style.absolute;
        view.breaks_inside = breaks_inside(view);
        finish(view);
        return copied;
    }
    let Some(columns) = view.columns.take() else { return copied };
    let mut parts = VecDeque::new();

    for section in sections {
        let start = parts.len();
        let mut run = VecDeque::new();

        for child in section.content {
            if spans(&child) {
                if !run.is_empty() {
                    parts.push_back(row(view, &columns, std::mem::take(&mut run)));
                }
                parts.push_back(child);
            } else if child.style.absolute {
                // Placed against the view's box, as against the columns container's in CSS.
                parts.push_back(child);
            } else {
                run.push_back(child);
            }
        }
        if !run.is_empty() {
            parts.push_back(row(view, &columns, run));
        }
        if section.breaks
            && let Some(first) = parts.range_mut(start..).find(|part| !part.style.absolute)
        {
            first.page_break = true;
        }
    }

    view.children = parts;
    view.style.display = Display::FlowRoot;
    view.breaks_inside = breaks_inside(view);
    finish(view);

    copied
}

/// The content of columns between two breaks of the page.
#[derive(Default)]
struct Section {
    /// Whether it starts with a break of the page.
    breaks: bool,
    content: VecDeque<Node>,
}

/// Divides children at the breaks of the page in them, at any depth. A view that stacks its
/// children is divided with them, as a cut would divide it: open where the break falls, and
/// with the rows it repeats (a table's header and footer) in each part. In a row of cells or a
/// grid, which a break cannot divide across, a break of the page stays one of the column.
/// `None` when that copies more than `left` nodes, which it takes the copies from.
fn sections(
    children: VecDeque<Node>,
    page_breaks: &[u32],
    left: &mut usize,
) -> Option<Vec<Section>> {
    if page_breaks.is_empty() {
        return Some(vec![Section { breaks: false, content: children }]);
    }
    let repeats = |child: &Node| child.is_fixed() && !child.style.absolute;
    let mut sections = vec![Section::default()];
    let mut header: Vec<Node> = Vec::new();
    let mut footer: Vec<Node> = Vec::new();
    let mut header_nodes = 0;

    for child in children {
        if repeats(&child) && child.repeat_at_foot {
            footer.push(child);
            continue;
        }
        if repeats(&child) {
            header_nodes += nodes(&child);
            header.push(child.clone());
        }
        for (breaks, part) in divide(child, page_breaks, left)? {
            let last = sections.last_mut().expect("a section");
            if !breaks {
                last.content.push_back(part);
            } else if last.content.iter().any(paginate::flows) {
                *left = left.checked_sub(header_nodes)?;
                let content = header.iter().cloned().chain([part]).collect();
                sections.push(Section { breaks, content });
            } else {
                last.breaks = true;
                last.content.push_back(part);
            }
        }
    }
    let footer_nodes: usize = footer.iter().map(nodes).sum();
    *left = left.checked_sub(footer_nodes.saturating_mul(sections.len() - 1))?;
    for section in &mut sections {
        section.content.extend(footer.iter().cloned());
    }

    Some(sections)
}

/// How many nodes a node is, with those inside it.
fn nodes(node: &Node) -> usize {
    1 + node.children.iter().map(nodes).sum::<usize>()
}

/// How much of a text, a drawing or a barcode a copy draws for each node it counts as besides
/// its own: glyphs, path segments or modules.
const DRAWN_PER_NODE: usize = 64;
/// How many glyphs a run of a line costs to draw besides its own: its font, color, background and
/// decorations.
const DRAWN_PER_RUN: usize = 8;

/// What the copy of a laid-out node counts as: a node, with those inside it, and more for what
/// takes long to draw, so that a long text is not repeated in thousands of columns for nothing.
fn weight(node: &Node) -> usize {
    let text = node.text.as_deref().filter(|_| !node.lines.is_empty()).map_or(0, |text| {
        let lines = node.lines.iter().map(|line| line.drawn(text.shaped()));

        lines.map(|(glyphs, runs)| glyphs + runs * DRAWN_PER_RUN).sum()
    });
    let drawn = text
        + node.vector.as_ref().map_or(0, |vector| vector.drawn())
        + node.barcode.as_ref().map_or(0, |barcode| barcode.symbol.dark.len());

    1 + drawn / DRAWN_PER_NODE + node.children.iter().map(weight).sum::<usize>()
}

/// The parts of a node between the breaks of the page in it, each with whether it starts with
/// one: the node's own, or that of its first content, as CSS carries it up.
/// `None` when that copies more than `left` nodes, as [`sections`].
fn divide(mut node: Node, page_breaks: &[u32], left: &mut usize) -> Option<Vec<(bool, Node)>> {
    let mut breaks = false;
    if node.page_break && paginate::flows(&node) && page_breaks.contains(&node.id) {
        breaks = true;
        node.page_break = false;
        // The margin after a forced break is kept, and a side asked for is found.
        node.forced_start = true;
    }
    let stacks = node.kind == Kind::View && node.table_grid.is_none() && node.style.stacks();
    if !stacks || !paginate::flows(&node) {
        return Some(vec![(breaks, node)]);
    }

    let sections = sections(std::mem::take(&mut node.children), page_breaks, left)?;
    let last = sections.len() - 1;
    *left = left.checked_sub(last)?;

    let parts = sections
        .into_iter()
        .enumerate()
        .map(|(index, section)| {
            let mut part = node.clone();
            if index < last {
                paginate::open_bottom(&mut part);
                part.keep_with_next = false;
            }
            if index > 0 {
                paginate::open_top(&mut part);
                part.style.height = None;
                part.style.min_height = None;
            }
            part.children = section.content;
            part.breaks_inside = breaks_inside(&part);
            finish(&mut part);
            (section.breaks || (breaks && index == 0), part)
        })
        .collect();

    Some(parts)
}

/// Whether a forced break falls inside a view: on a child, or inside one. The breaks between the
/// columns of a row of them count as well: when they make more columns than the row has, those go
/// on on the next page, also when the view that holds the row fits.
fn breaks_inside(view: &Node) -> bool {
    view.children.iter().any(|child| (child.page_break && !child.is_fixed()) || child.breaks_inside)
}

/// Whether a child of a columns view spans its columns.
fn spans(child: &Node) -> bool {
    child.spans_columns && !child.style.absolute && !child.is_fixed()
}

/// A row of the columns of `view`, with `children`: a columns view with no edges of its own,
/// in the view's font, so that a gap of one em is the view's.
fn row(view: &Node, columns: &ColumnsView, children: VecDeque<Node>) -> Node {
    let mut row = view.clone();

    row.style =
        Style { display: Display::Block, font_size: view.style.font_size, ..Style::default() };
    row.columns = Some(Rc::new(ColumnsView::new(columns.columns.clone(), columns.copies())));
    row.paint_index = children.front().map_or(view.paint_index, |child| child.paint_index);
    row.paged_flags = children
        .iter()
        .fold(0, |flags, child| flags | (child.paged_flags & !super::paged::FOOTNOTE_AREA));
    row.has_table_grid = children.iter().any(|child| child.has_table_grid);
    row.measures_least = children.iter().any(|child| child.measures_least);
    row.least_width = row.measures_least.then(Rc::default);
    row.numbered = children.iter().any(|child| child.numbered);
    row.children = children;
    row.breaks_inside = breaks_inside(&row);
    plain(&mut row);
    finish(&mut row);
    row
}

/// Clears what belongs to a view's own box, not to a box made from it to hold its content.
fn plain(node: &mut Node) {
    node.anchor = None;
    node.role = None;
    node.fixed = None;
    node.hide_on_first_page = false;
    node.wrap = true;
    node.keep_together = false;
    node.keep_with_next = false;
    node.repeat_at_foot = false;
    node.page_break = false;
    node.forced_start = false;
    node.spans_columns = false;
    node.paged = None;
    node.page_margin = false;
    node.measured = false;
    node.unsettled = false;
    node.frame = Frame::default();
}

/// Counts again what a view knows of the children it now holds.
fn finish(node: &mut Node) {
    let display = node.style.display;
    node.floats_held = node
        .children
        .iter()
        .fold(0_u16, |held, child| held.saturating_add(super::float::held(child, display)));
    super::float::recount(node);
    node.window_end = node.children.len();
    node.child_scan = ChildScan::of(&node.children, &node.style);
}

/// Content cut into columns ([`fill`]).
pub(super) struct Filled {
    /// The columns, each from its top.
    pub(super) pieces: Vec<Node>,
    /// What is left when the columns cannot hold it all.
    pub(super) rest: Option<Node>,
    /// How far down the content the columns looked: a column's height past its foot, where a
    /// block that a rule moves on may end.
    looked: f32,
    /// Whether a rule that keeps content together gave way in a cut
    /// ([`Plan::bent`](paginate::Plan::bent)).
    bent: bool,
    /// The nodes that the cuts copied.
    pub(super) charge: Charge,
}

/// All the columns of content that no page cuts, filled as [`fill`] does, with the nodes copied
/// into them. What the first `count` cannot hold goes on in more columns past the last, as
/// Chromium lets it overflow, each `pitch` points right of the one before. Where no page reaches
/// any more ([`FURTHEST_OVERFLOW`]), or after enough cuts ([`MAXIMUM_WALK`]), one last column holds
/// all that is left, so that a tall box in very low columns does not become thousands of pieces
/// that nobody can see.
pub(super) fn fill_all(
    content: Node,
    count: usize,
    height: f32,
    pitch: f32,
    copies: &Rc<Copies>,
) -> (Vec<Node>, Charge) {
    let room = Room { height, next: height };
    let Filled { mut pieces, rest, mut charge, .. } = fill(content, count, room, copies);
    if let Some(more) = rest {
        let overflow = (FURTHEST_OVERFLOW / pitch).ceil().clamp(1.0, MAXIMUM_OVERFLOW) as usize;
        let overflow = overflow.min((MAXIMUM_WALK / nodes(&more)).max(1));
        let more = fill(more, overflow, room, copies);

        pieces.extend(more.pieces);
        pieces.extend(more.rest);
        charge.merge(more.charge);
    }

    (pieces, charge)
}

/// Fills `count` columns `height` points high with a copy of what was laid out of the content,
/// for a page to plan its cut with: the columns, and whether they hold all the content. When
/// they reach what the pass left out (past a margin taller than a page, or a block taller than
/// the columns), or have columns left for it, the content is laid out further first.
pub(super) fn fill_copy(
    laid: &mut Laid,
    count: usize,
    room: Room,
    copies: &Rc<Copies>,
) -> (Filled, bool) {
    // Each turn lays out twice as much, until the columns need no more or nothing is left out.
    loop {
        let filled = fill(laid_copy(&mut laid.flow), count, room, copies);
        let whole = laid.extent == f32::INFINITY;
        // What was left out is not in the copy: after the last column it goes on, also when all
        // the copy fits, but before it the columns would hold it.
        let enough = filled.rest.is_some() || filled.pieces.len() >= count;
        if whole || (filled.looked <= laid.extent && enough) {
            let holds_all = whole && filled.rest.is_none();
            return (filled, holds_all);
        }
        super::engine::lay_out_further(laid);
    }
}

/// How high columns are filled.
#[derive(Clone, Copy)]
pub(super) struct Room {
    /// The height of the columns.
    pub(super) height: f32,
    /// The height of those of the next page, where what these cannot hold goes on: when no page
    /// cuts them, or the next has no more room, no higher than these.
    pub(super) next: f32,
}

/// Cuts laid-out content into pieces for up to `count` columns `room` high, the first filled
/// before the next as pages are. A column holds nothing but content: no piece is made for
/// content that is all used up. Stops when the cuts copy more nodes than the document has left
/// ([`Copies::check`]).
///
/// Where the next page has higher columns, a block that a rule keeps whole (`wrap: false`,
/// `keepTogether`, the orphans or widows of a text, a chain of `keepWithNext`) and that fits
/// those but not these goes on there with all that follows it, and the columns left here stay
/// empty, as in Chromium. The first column always takes something, so that each page uses up some
/// of the content: a view that has nothing for it moves on whole before any column is filled.
pub(super) fn fill(content: Node, count: usize, room: Room, copies: &Rc<Copies>) -> Filled {
    let Room { height, next } = room;
    let higher = next > height.max(LOWEST_COLUMN) + SLACK;
    let written = weight(&content);
    let most = written.saturating_add(copies.room());
    let mut made = 0;
    let mut pieces = Vec::new();
    let mut looked = 0.0_f32;
    // Where the column starts in the content as it was laid out.
    let mut start = 0.0;
    // Whether the column goes on with a block that had to be divided though it keeps together:
    // it fits no page, and does not wait for one.
    let mut divided = false;
    let mut bent = false;
    // How the column is planned: for the next page, 0; for it, but as a first column, 1; for
    // itself, 2; or as if no page held its first block, 3. A plan that gets no further gives way
    // to the next.
    let mut pass = 0;
    let in_order = paginate::in_order(&content);
    let mut rest = Some(content).filter(|flow| paginate::holds_content(&flow.children));

    while pieces.len() < count {
        let Some(mut flow) = rest.take() else { break };
        let plan = |height: f32, page: f32, waits: bool| {
            let (children, end) = (&flow.children, flow.window_end);
            let above =
                paginate::Above { flow: waits, in_columns: true, in_order, ..Default::default() };
            let mut plan =
                paginate::plan_cut(height, page, children, end, above, flow.style.display);
            plan.keep_absolute_with(children, || false);
            plan
        };
        // A column too low for the first line or block of what is left still holds it, and it
        // overflows the column, as in Chromium: each column takes some of the content.
        let mut foot = height.max(LOWEST_COLUMN);
        // With nothing before it in the column, a box whose first block would go on to the next
        // page cannot go there: kept whole here, it would hold all that follows too.
        let keeps = |plan: &paginate::Plan| !plan.stuck && plan.keeps_content(&flow.children);
        let mut early = None;
        if higher && pass < 2 {
            let waits = !pieces.is_empty() && !divided;
            looked = looked.max(start + foot + next);
            if pass == 0 {
                early = Some(plan(foot, next, waits)).filter(keeps);
            }
            if early.is_none() && !pieces.is_empty() && keeps(&plan(next, next, true)) {
                rest = Some(flow);
                break;
            }
            // What no page could keep whole either is divided here, by the rules of a first
            // column, or overflows it.
            if early.is_none() && waits {
                early = Some(plan(foot, next, false)).filter(keeps);
                pass = 1;
            }
        }
        // Where what is above its first block (the padding of a box, a repeated header) leaves
        // that too little room, the block is planned as one that fits no page: it overflows the
        // column, and what follows it goes on.
        let mut planned = early.unwrap_or_else(|| {
            let own = Some(plan(foot, foot, false)).filter(|plan| pass < 3 && keeps(plan));
            pass = if own.is_some() { 2 } else { 3 };
            own.or_else(|| Some(plan(foot, 0.0, false)).filter(keeps))
                .unwrap_or_else(|| plan(foot, foot, false))
        });
        while !planned.keeps_content(&flow.children) && foot < flow.frame.height {
            foot = (foot * 2.0).max(foot + 1.0);
            planned = plan(foot, foot, false);
        }
        looked = looked.max(start + foot * 2.0);

        if planned.keeps_all(flow.children.len()) {
            // The last column ends with the columns: a margin after its last block, which the
            // height of the content counts, is not part of it.
            flow.frame.height = flow.frame.height.min(foot);
            made += weight(&flow);
            pieces.push(flow);
            break;
        }

        // Each column uses up some of the content, so that the columns come to an end: a node, a
        // line or a forced break of it, or else some of the height of its boxes.
        let uses_up = planned.uses_up(&flow.children);
        let (divides, bends) = (planned.divides_kept(&flow.children), planned.bent);
        let before = flow.frame.height;
        flow.frame.top = 0.0;
        let (piece, more, moved) = paginate::cut_column(flow, foot, planned);
        let lower = before - more.frame.height >= LOWEST_COLUMN / 2.0;
        if !uses_up && !lower && pass < 3 {
            // All that is kept shows nothing, as the cell of a row that has ended: `more` is
            // what the column started with.
            pass += 1;
            rest = Some(more);
            continue;
        }
        pass = 0;
        divided = higher && divides;
        bent |= bends;
        if !uses_up && !lower {
            // All of it is still to come, and would be after any number of such columns: it
            // overflows this one.
            made += weight(&more);
            pieces.push(more);
            looked = f32::INFINITY;
            break;
        }
        start += moved;
        made += weight(&piece);
        pieces.push(piece);
        rest = Some(more).filter(|flow| paginate::goes_on(&flow.children));
        if made > most {
            break;
        }
    }

    let mut charge = Charge::none(copies);
    charge.add((made + rest.as_ref().map_or(0, weight)).saturating_sub(written));

    Filled { pieces, rest, looked, bent, charge }
}

/// A copy of laid-out content without the nodes its pass left out.
fn laid_copy(node: &mut Node) -> Node {
    let (end, foot) = super::engine::laid_range(node, true);
    let mut children = std::mem::take(&mut node.children);
    let mut copy = node.clone();

    copy.children = children.range_mut(..end).map(laid_copy).collect();
    copy.children.extend(children.range_mut(foot..).map(laid_copy));
    if copy.children.len() < children.len() {
        copy.child_scan = ChildScan::of(&copy.children, &copy.style);
    }
    copy.window_end = copy.children.len();
    node.children = children;
    copy
}

/// The height of balanced columns: the lowest at which the content cut into `count` columns
/// leaves nothing over and overflows no column, found by bisection between an even share of
/// the content and all of it, with at most [`MAXIMUM_CUTS`] cuts, to within [`PRECISION`]. A
/// block that may not be cut (`wrap: false`, `keepTogether`, an image) is never taller than
/// the columns: they grow to hold it, with what stays above it, and to keep the orphans and
/// widows of their texts. A page with no room for that height fills them, and relaxes the rules
/// where it has to. The height is that of the tallest column at the height found, or with
/// `evenColumnShare` the even share itself when the content fits it.
pub(super) fn balanced_height(content: &Node, count: usize, copies: &Rc<Copies>) -> f32 {
    let total = content.frame.height;
    if count <= 1 || total <= 0.0 {
        return total.max(0.0);
    }

    let tallest = tallest_unbreakable(content);
    // The height of the tallest column when the content fits `count` columns of `height`.
    let fits = |height: f32| {
        let Filled { pieces, rest, bent, charge: _charge, .. } =
            fill(content.clone(), count, Room { height, next: height }, copies);
        if rest.is_some() || bent {
            return None;
        }
        pieces.iter().try_fold(0.0_f32, |tallest, piece| {
            let (content, edge) = paginate::reach(piece);
            // A little above the tallest column, so that filled to this height again, with the
            // rounding of other sums, it keeps its last line.
            (content <= height + SLACK).then(|| tallest.max((edge + ROUNDING).min(height)))
        })
    };

    let even = content.style.even_column_share;
    // Chromium shares out the content with the margins of its first and last blocks, which
    // reach out of it.
    let share = if even { total + outer_margins(content) } else { total } / count as f32;
    let mut low = share.max(tallest).min(total);
    if let Some(tallest) = fits(low) {
        return if even { low } else { tallest };
    }

    // Blink stretches an even share by the space missing for a
    // line at the break. With fixed-height blocks, moving that line
    // into an earlier column also changes the next column's start.
    // Test the resulting height before searching for a tighter fit.
    let sized = even
        && content.children.iter().all(|n| {
            n.style.chromium_pagination
                && n.kind == Kind::Text
                && matches!(n.style.height, Some(Length::Points(_)))
        });
    if sized
        && low > 0.
        && content.children.iter().all(|n| {
            !n.keep_together
                && !n.page_break
                && n.lines.len() <= 1
                && n.frame.margin[TOP] == 0.
                && n.frame.margin[BOTTOM] == 0.
        })
    {
        let mut height = low;
        for _ in 1..count.min(4) {
            let mut deficit = f32::INFINITY;
            for n in &content.children {
                let Some(line) = n.lines.first() else { continue };
                let end =
                    n.frame.top + n.frame.padding[TOP] + n.frame.border[TOP] + line.y + line.height;
                let cut = ((n.frame.top / height).floor() + 1.) * height;
                if end > cut + SLACK {
                    deficit = deficit.min(end - cut);
                }
            }
            if !deficit.is_finite() || height + deficit >= total {
                break;
            }
            height += deficit + ROUNDING;
            if fits(height).is_some() {
                return height;
            }
        }
    }
    let mut high = total;
    let mut found = None;
    for _ in 1..MAXIMUM_CUTS {
        if high - low <= PRECISION {
            break;
        }
        let middle = (low + high) / 2.0;
        match fits(middle) {
            Some(tallest) => {
                high = middle;
                found = Some(tallest);
            }
            None => low = middle,
        }
    }

    // A fixed-height block can leave an empty continuation below its
    // last line. Reducing to the ink edge can force another column.
    // Ordinary paragraphs still end at the height of the tallest piece.
    if sized { high } else { found.unwrap_or(high) }
}

/// How far the top margin of the first block in laid-out content and the bottom margin of its
/// last reach out of it.
fn outer_margins(content: &Node) -> f32 {
    let mut flow = content
        .children
        .iter()
        .filter(|child| !child.style.absolute && !child.is_fixed() && !child.is_place_holder());
    let Some(first) = flow.next() else { return 0.0 };
    let last = flow.next_back().unwrap_or(first);
    let above = (first.frame.margin[TOP] - first.frame.top).max(0.0);
    let below = last.frame.top + last.frame.height + last.frame.margin[BOTTOM];

    above + (below - content.frame.height).max(0.0)
}

/// The height of the tallest block in laid-out content, at any depth, that a cut may not divide
/// (`wrap: false`, `keepTogether`, an image): the columns are never lower than it.
fn tallest_unbreakable(node: &Node) -> f32 {
    node.children
        .iter()
        .filter(|child| !child.style.absolute && !child.is_fixed() && !child.is_place_holder())
        .map(|child| {
            if !child.wrap || child.keep_together {
                child.frame.height
            } else if child.kind == Kind::View {
                tallest_unbreakable(child)
            } else {
                0.0
            }
        })
        .fold(0.0, f32::max)
}

/// Gives back the room that cutting left in the lists of a column: each part of a list keeps that
/// of the whole one, which a header in columns would otherwise hold on every page.
fn trim(node: &mut Node) {
    node.children.shrink_to_fit();
    node.children.iter_mut().filter(|child| !child.children.is_empty()).for_each(trim);
}

/// Places the pieces side by side in the content box of their view, whose frame is `view`: each
/// in its column `width` points wide, `gap` points from the one before.
pub(super) fn place(
    view: &Frame,
    pieces: Vec<Node>,
    width: f32,
    gap: f32,
    rtl: bool,
) -> VecDeque<Node> {
    let left = view.padding[LEFT] + view.border[LEFT];
    let top = view.padding[TOP] + view.border[TOP];

    pieces
        .into_iter()
        .enumerate()
        .map(|(index, mut piece)| {
            trim(&mut piece);
            let advance = index as f32 * (width + gap);
            piece.frame.left = if rtl {
                view.width - view.padding[RIGHT] - view.border[RIGHT] - width - advance
            } else {
                left + advance
            };
            if rtl && width > 0. {
                // Blink distributes fractional column pitches in layout units.
                // Snap each line relative to the inline start, then subtract
                // the cumulative pitch rather than rounding each gap.
                const UNIT: f32 = 0.75 / 64.;
                let room = view.width - left - view.padding[RIGHT] - view.border[RIGHT];
                let count = ((room + gap) / (width + gap)).round().max(1.);
                let units = (room / UNIT).round() + (gap / UNIT).round();
                let offset = (units * index as f32 / count).round() * UNIT;
                for child in &mut piece.children {
                    if child.style.chromium_pagination
                        && child.style.pixel_metrics
                        && child.style.text_align == Some(super::style::TextAlign::Right)
                        && !child.lines.is_empty()
                    {
                        child.rtl_print_column = true;
                        for line in Rc::make_mut(&mut child.lines) {
                            let x = room - width + line.x;
                            line.x += (x / UNIT).floor() * UNIT - x + (advance - offset);
                        }
                    }
                }
            }
            piece.frame.top = top;
            piece.frame.width = width;
            piece
        })
        .collect()
}

/// Where the rules of a laid-out columns view are drawn, from the left of its border box: in
/// the middle of each gap between two of its columns, which all hold content.
pub(super) fn rules(view: &Node) -> impl Iterator<Item = f32> + '_ {
    view.children
        .iter()
        .zip(view.children.iter().skip(1))
        .map(|(before, after)| (before.frame.left + before.frame.width + after.frame.left) / 2.0)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Columns, Fill, used};
    use crate::layout::tree::build;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 4,
        maximum_pixels: 1_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn columns(count: Option<u8>, width: Option<f32>, gap: Option<f32>) -> Columns {
        Columns { count, width, gap, rule: None, fill: Fill::Balance }
    }

    fn document(view: Value) -> Value {
        let page = json!({ "type": "page", "properties": {}, "children": [view] });

        json!({ "type": "document", "properties": {}, "children": [page] })
    }

    fn view(properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": "view", "properties": properties, "children": children })
    }

    fn refusal(properties: Value) -> String {
        build(Some(&document(view(properties, vec![]))), &LIMITS, None).err().expect("a refusal")
    }

    #[test]
    fn count_alone_divides_the_width() {
        assert_eq!(used(&columns(Some(3), None, Some(25.0)), 500.0, 12.0), (3, 150.0, 25.0));
    }

    #[test]
    fn width_alone_fits_as_many_as_it_can() {
        let columns = columns(None, Some(150.0), Some(25.0));

        assert_eq!(used(&columns, 500.0, 12.0), (3, 150.0, 25.0));
        assert_eq!(used(&columns, 300.0, 12.0), (1, 300.0, 25.0));
    }

    #[test]
    fn both_take_the_smaller_count() {
        let (count, width, gap) = used(&columns(Some(5), Some(150.0), Some(25.0)), 500.0, 12.0);

        assert_eq!((count, width, gap), (3, 150.0, 25.0));
        // A count smaller than what fits wins as well.
        assert_eq!(used(&columns(Some(2), Some(150.0), Some(25.0)), 500.0, 12.0).0, 2);
    }

    #[test]
    fn the_default_gap_is_one_em() {
        assert_eq!(used(&columns(Some(2), None, None), 500.0, 12.0), (2, 244.0, 12.0));
        // A width fits as many columns as the em-wide gaps leave room for.
        assert_eq!(used(&columns(None, Some(100.0), None), 500.0, 20.0).0, 4);
    }

    #[test]
    fn a_narrow_width_never_makes_more_than_32_columns_or_a_negative_one() {
        assert_eq!(used(&columns(None, Some(0.5), Some(0.0)), 500.0, 12.0).0, 32);
        let (count, width, _) = used(&columns(Some(4), None, Some(400.0)), 500.0, 12.0);
        assert_eq!((count, width), (4, 0.0));
        // The smallest width a float holds, with no gap, in no room or in some: never NaN.
        let tiny = columns(None, Some(f32::MIN_POSITIVE * f32::EPSILON), Some(0.0));
        assert_eq!(used(&tiny, 0.0, 12.0), (1, 0.0, 0.0));
        assert_eq!(used(&tiny, 320.0, 12.0), (32, 10.0, 0.0));
    }

    #[test]
    fn columns_on_a_grid_or_a_table_are_refused() {
        let columns = json!({ "count": 2 });
        let row = json!({ "type": "view", "properties": { "role": "row" }, "children": [
            { "type": "text", "properties": { "role": "cell" }, "children": ["x"] }
        ] });

        for (properties, children, reason, place) in [
            (
                json!({ "columns": columns, "style": { "display": "grid" } }),
                vec![],
                "columns lay their content out in block flow, not in a grid",
                "/properties/style/display",
            ),
            (
                json!({ "columns": columns, "tableColumns": [1], "wrap": false }),
                vec![row],
                "columns lay their content out in block flow, not on table columns",
                "/properties/tableColumns",
            ),
            (
                json!({ "columns": columns, "autoTableColumns": true }),
                vec![],
                "columns lay their content out in block flow, not on table columns",
                "/properties/autoTableColumns",
            ),
        ] {
            let refusal = build(Some(&document(view(properties, children))), &LIMITS, None)
                .err()
                .expect("a refusal");

            assert!(
                refusal.contains(&format!("{reason} at /children/0/children/0{place}")),
                "{refusal}"
            );
        }

        // A flex view (the default), a block view and a fixed absolute view may hold columns.
        for style in [json!({}), json!({ "display": "block" }), json!({ "position": "absolute" })] {
            let view = view(json!({ "columns": columns, "style": style, "fixed": true }), vec![]);
            assert!(build(Some(&document(view)), &LIMITS, None).is_ok(), "{style}");
        }
    }

    #[test]
    fn columns_past_32_or_without_count_and_width_are_refused() {
        for (columns, reason, place) in [
            (json!({ "count": 33 }), "columns count is an integer from 1 to 32", "/count"),
            (json!({ "count": 0 }), "columns count is an integer from 1 to 32", "/count"),
            (json!({ "count": 2.5 }), "columns count is an integer from 1 to 32", "/count"),
            (json!({ "gap": 10 }), "columns needs a count or a width", ""),
            (json!({}), "columns needs a count or a width", ""),
            (json!({ "width": 0 }), "columns width is a number of points above 0", "/width"),
            (json!({ "count": 2, "gap": -1 }), "columns gap is a number of points from 0", "/gap"),
            (json!({ "count": 2, "fill": "first" }), "columns fill is balance or auto", "/fill"),
            (
                json!({ "count": 2, "rule": "1pt wavy red" }),
                "columns rule is a width, a style (solid, dashed, dotted or none) and a color",
                "/rule",
            ),
            (
                json!({ "count": 2, "span": 2 }),
                "columns has only count, width, gap, rule and fill",
                "",
            ),
            (json!(3), "columns is an object with a count or a width", ""),
            (json!([3]), "columns is an object with a count or a width", ""),
            // A width too small for a 32-bit float is no width.
            (json!({ "width": 1e-50 }), "columns width is a number of points above 0", "/width"),
            (
                json!({ "count": 2, "rule": format!("1pt solid {}", "#".repeat(160)) }),
                "columns rule is a width, a style (solid, dashed, dotted or none) and a color",
                "/rule",
            ),
        ] {
            let refusal = refusal(json!({ "columns": columns }));

            assert!(
                refusal.contains(&format!(
                    "{reason} at /children/0/children/0/properties/columns{place}"
                )),
                "{refusal}"
            );
        }
    }

    #[test]
    fn nested_columns_are_refused() {
        let inner = view(json!({ "columns": { "count": 2 } }), vec![]);
        let between = view(json!({}), vec![inner]);
        let outer = view(json!({ "columns": { "count": 3 } }), vec![between]);
        let refusal = build(Some(&document(outer)), &LIMITS, None).err().expect("a refusal");

        assert!(
            refusal.contains(
                "columns do not nest: this view is inside another columns view at /children/0/children/0/children/0/children/0/properties/columns"
            ),
            "{refusal}"
        );

        // Side by side, two columns views are not nested.
        let first = view(json!({ "columns": { "count": 2 } }), vec![]);
        let second = view(json!({ "columns": { "count": 2 } }), vec![]);
        assert!(
            build(Some(&document(view(json!({}), vec![first, second]))), &LIMITS, None).is_ok()
        );
    }

    #[test]
    fn a_columns_view_keeps_every_key_it_names() {
        let columns = json!({ "count": 3, "width": 120, "gap": 18, "rule": "1.5pt dashed #ff0000", "fill": "auto" });
        let spanner =
            json!({ "type": "text", "properties": { "columnSpan": "all" }, "children": ["Title"] });
        let text = json!({ "type": "text", "properties": {}, "children": ["Text"] });
        let document = build(
            Some(&document(view(json!({ "columns": columns }), vec![text, spanner]))),
            &LIMITS,
            None,
        )
        .expect("a valid layout");
        // The spanning block splits the view: a row of columns holds the text before it.
        let view = &document.pages[0].node.children[0];
        assert!(view.columns.is_none());
        assert_eq!(view.style.display, crate::layout::style::Display::FlowRoot);
        let columns = view.children[0].columns.as_deref().expect("columns");

        assert_eq!((columns.count, columns.width, columns.gap), (Some(3), Some(120.0), Some(18.0)));
        assert_eq!(columns.fill, Fill::Auto);
        let rule = columns.rule.expect("a rule");
        assert_eq!(rule.width, 1.5);
        assert_eq!(rule.style, crate::layout::style::BorderStyle::Dashed);
        assert_eq!((rule.color.red, rule.color.green, rule.color.blue), (255, 0, 0));
        assert!(view.children[1].spans_columns && view.children[1].columns.is_none());
        assert!(!view.spans_columns && !view.children[0].spans_columns);
        assert_eq!(view.children.len(), 2);
    }

    #[test]
    fn a_rule_of_style_none_draws_nothing_and_fill_defaults_to_balance() {
        let document = build(
            Some(&document(view(
                json!({ "columns": { "count": 2, "rule": "2pt none black" } }),
                vec![],
            ))),
            &LIMITS,
            None,
        )
        .expect("a valid layout");
        let columns = document.pages[0].node.children[0].columns.clone().expect("columns");

        assert_eq!(columns.rule.expect("a rule").width, 0.0);
        assert_eq!(columns.fill, Fill::Balance);
    }

    #[test]
    fn column_span_is_all_on_a_block_and_a_number_on_a_table_cell() {
        let text = |properties: Value| json!({ "type": "text", "properties": properties, "children": ["x"] });

        for (properties, reason) in [
            (
                json!({ "columnSpan": "some" }),
                "columnSpan is all, or a table cell's number of columns",
            ),
            (json!({ "columnSpan": 2 }), "columnSpan requires a table cell node"),
            (
                json!({ "role": "cell", "columnSpan": "all" }),
                "columnSpan must be an integer from 1 to 64",
            ),
        ] {
            let refusal =
                build(Some(&document(text(properties))), &LIMITS, None).err().expect("a refusal");

            assert!(
                refusal
                    .contains(&format!("{reason} at /children/0/children/0/properties/columnSpan")),
                "{refusal}"
            );
        }
    }
}
